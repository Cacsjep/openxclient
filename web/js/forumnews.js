// What the forums say to the page that is open (AGENTS.md 4.5.18): the forums this user reads, the socket that tells
// what is new in them (without it they are asked every 30 seconds while the page is seen), the bell of the corner with its
// card (News, My to-dos), and the note at the top right for somebody who is mentioned. Runs from the sign-in to the sign-out.
//
//   startForums() / stopForums()   after the sign-in, at sign-out
//   forumList()                    the forums this user reads ([{ id, name, group, tags, write, fresh }]); [] until read
//   forumsReady()                  resolves to forumList() once it was read
//   readForums()                   reads them again (after something was read or written here)
//   notesSeen(thread)              a thread was read: the bell is asked again where it still counts notes of it
//   onForums(fn)                   { list: true } the forums changed, { word } a word of the socket, { poll: true } asked again
//                                  without the socket; returns what ends it
//   watching(thread)               the thread that is looked at now (null: none): no note for what happens in it
//   forumsButton()                 the button of the corner, there while something is unread or to do
import { h, fill, ic, when, toast } from './util.js';
import { get, post, socketUrl } from './api.js';
import { onReset } from './state.js';
import { initials } from './ui.js';
import { view } from './nav.js';
import { openPopup } from '../kit/kit.js';

const SIGNED_OUT = 4401;
const POLL = 30000;
const NONE_AGAIN = 10; // polls: who reads no forum is asked again this seldom

let running = false;
let gen = 0; // grows when the user changes: what was asked before is dropped
let forums = null;
let notes = null; // { news, todos, unread }
let known = null; // ids of the notes seen here: only what arrives while the page is open is said
let watched = null;
let ready = [];
let socket = null;
let wait = 2000;
let retry = 0;
let ticker = 0;
let ticks = 0;
let soon = 0;
let notesSoon = 0;
let asked = 0;
let askedNotes = 0;
let shut = null; // closes the card
let repaint = null; // the card while it is open
const toasts = new Set();
const listeners = new Set();
const buttons = new Set();

export const forumList = () => forums || [];
export const forumsReady = () => (forums ? Promise.resolve(forums) : new Promise((done) => ready.push(done)));
export function onForums(fn) { listeners.add(fn); return () => listeners.delete(fn); }
export function watching(thread) { watched = thread; }
const emit = (what) => { for (const fn of [...listeners]) { try { fn(what); } catch (e) { console.error(e); } } };

const short = (n) => (n > 99 ? '99+' : String(n));
const paintButtons = () => {
  for (const b of buttons) {
    if (!b.isConnected && b.dataset.placed) { buttons.delete(b); continue; }
    if (b.isConnected) b.dataset.placed = '1';
    const n = notes?.unread || 0;
    const todo = notes?.todos.length || 0;
    b.hidden = !forums?.length || (!n && !todo && !shut); // while its card is open it stays
    const [count, open] = b.querySelectorAll('.dial-count');
    count.textContent = short(n);
    count.hidden = !n;
    open.textContent = short(todo);
    open.hidden = !todo;
    const said = [n && `${n} not read`, todo && `${short(todo)} open to-do${todo === 1 ? '' : 's'}`].filter(Boolean).join(', ');
    b.setAttribute('aria-label', said ? `News, ${said}` : 'News');
    b.dataset.tip = said || 'News';
    if (!forums?.length) shut?.();
  }
};

export async function readForums() {
  const mine = gen;
  const n = (asked += 1);
  let next;
  try { next = (await get('viewing/forums')).items || []; } catch (e) {
    if (e.status !== 403 && e.status !== 404) return; // what was read stays; asked again in a while
    next = [];
  }
  if (mine !== gen || n !== asked) return;
  const changed = JSON.stringify(next) !== JSON.stringify(forums);
  forums = next;
  for (const done of ready.splice(0)) done(forums);
  if (forums.length) connect(); else { close(); notes = null; known = null; }
  // The bell is filled by whichever reading of the forums is the first that works, not only by the one at the sign-in.
  if (forums.length && !notes) readNotes();
  paintButtons();
  if (changed) emit({ list: true });
}

async function readNotes() {
  if (!forums?.length) return;
  const mine = gen;
  const n = (askedNotes += 1);
  let got;
  try { got = await get('viewing/forums/notes'); } catch { return; }
  if (mine !== gen || n !== askedNotes) return;
  notes = { news: got.news || [], todos: got.todos || [], unread: got.unread || 0 };
  const arrived = known ? notes.news.filter((x) => !known.has(x.id)) : []; // none at the sign-in
  known = new Set([...(known || []), ...notes.news.map((x) => x.id)]); // a forum that comes back brings its old ones
  for (const x of arrived.reverse()) if (x.kind === 'mention' && !x.read && !(x.thread === watched && !document.hidden)) say(x);
  paintButtons();
  repaint?.();
}
export function notesSeen(thread) { if (notes?.news.some((n) => !n.read && n.thread === thread)) readNotes(); }
const laterNotes = () => { clearTimeout(notesSoon); notesSoon = setTimeout(readNotes, 300); };
const laterForums = () => { clearTimeout(soon); soon = setTimeout(readForums, 1000); };

// ---------- the socket

function close() {
  clearTimeout(retry);
  retry = 0;
  const s = socket;
  socket = null;
  try { s?.close(1000); } catch { /* gone already */ }
}

function connect() {
  if (socket || retry || !running) return;
  let s;
  try { s = new WebSocket(socketUrl('viewing/forums/live')); } catch { again(); return; }
  socket = s;
  s.onopen = () => {
    if (socket !== s) return;
    const lost = wait !== 2000;
    wait = 2000;
    // What was said meanwhile is lost: read what there is.
    if (lost) { readForums(); readNotes(); emit({ poll: true }); }
  };
  s.onmessage = (m) => {
    if (socket !== s) return;
    let word;
    try { word = JSON.parse(m.data); } catch { return; }
    if (word.forums) { readForums(); laterNotes(); }
    else if (word.note !== undefined) laterNotes();
    else if (word.thread !== undefined) { laterForums(); laterNotes(); } // a to-do of mine came, was ticked or went: no note says so
    emit({ word });
  };
  s.onclose = (e) => {
    if (socket !== s) return;
    socket = null;
    // The session is over: the next request says so.
    if (e.code !== SIGNED_OUT) again();
  };
}

function again() {
  if (!running || retry) return;
  retry = setTimeout(() => { retry = 0; if (forums?.length) connect(); }, wait * (1 + Math.random() / 2));
  wait = Math.min(wait * 2, 60000);
}

function tick() {
  if (!running || document.hidden || socket?.readyState === 1) return;
  if (forums && !forums.length && (ticks += 1) % NONE_AGAIN) return;
  readForums();
  readNotes();
  if (forums?.length) emit({ poll: true });
}
const seen = () => { if (!document.hidden && socket?.readyState !== 1) tick(); };

export function startForums() {
  stopForums();
  running = true;
  readForums();
  ticker = setInterval(tick, POLL);
  document.addEventListener('visibilitychange', seen);
}

export function stopForums() {
  running = false;
  gen += 1;
  close();
  clearInterval(ticker);
  clearTimeout(soon);
  clearTimeout(notesSoon);
  document.removeEventListener('visibilitychange', seen);
  shut?.();
  for (const leave of toasts) leave?.();
  toasts.clear();
  forums = null;
  notes = null;
  known = null;
  watched = null;
  wait = 2000;
  ready = [];
}
onReset(stopForums);

// ---------- what is for me

const VERB = { mention: 'mentioned you', reply: 'replied', tick: 'ticked a to-do' };

/** Opens the post a note or a to-do is about, and the note is read. */
function jump(n) {
  if (n.id !== undefined && !n.read) {
    n.read = true;
    if (notes?.unread) notes.unread -= 1;
    paintButtons();
    post('viewing/forums/notes/read', { ids: [n.id] }).then(readNotes, () => {});
  }
  view(`forum/${n.forum}/${n.thread}/${n.post}`);
}

/** A mention is said at once, wherever I am, as an alert of Object watch is. */
function say(n) {
  const leave = toast(`${n.by} mentioned you: ${n.text}`, { kind: 'alarm', stay: 10000, action: { label: 'Show', run: () => jump(n) } });
  toasts.add(leave);
  setTimeout(() => toasts.delete(leave), 11000);
  const box = document.querySelector('.ak-toasts > .ak-toast:last-child');
  if (!box) return;
  box.classList.add('al-toast');
  box.querySelector(':scope > i')?.replaceWith(h('span', { class: 'face' }, initials(n.by)));
  box.addEventListener('click', (e) => { if (e.target.closest('button')) return; leave?.(); jump(n); });
}

function card() {
  const list = h('div', { class: 'fm-news-list' });
  const tasks = () => `My to-dos${notes?.todos.length ? ` (${short(notes.todos.length)})` : ''}`;
  let which = !notes?.unread && notes?.todos.length ? 'tasks' : 'news';
  const seg = h('ak-seg', { value: which, 'aria-label': 'Show' }, h('option', { value: 'news' }, 'News'), h('option', { value: 'tasks' }, tasks()));
  const item = (cls, first, what, time, sub, run) => h('button', { class: `fm-item${cls}`, type: 'button', onclick: () => { shut?.(); run(); } }, first, h('span', { class: 'fm-what' }, what), h('span', { class: 'small' }, when(time, 'short')), h('span', { class: 'fm-sub' }, sub));
  // A to-do is ticked here as in its post, by who may write there; a press on its words goes to the post.
  const task = (t) => h('div', { class: 'fm-task' },
    h('button', { class: 'fm-tick', type: 'button', role: 'checkbox', 'aria-checked': 'false', 'aria-label': t.text, disabled: !forumList().find((f) => f.id === t.forum)?.write, onclick: async (e) => {
      const box = e.currentTarget;
      if (box.getAttribute('aria-checked') === 'true') return; // not `disabled`: the focus stays on it for the next paint
      box.setAttribute('aria-checked', 'true');
      try { await post(`viewing/forums/posts/${t.post}/tick`, { block: t.block, item: t.item, done: true, rev: t.rev }); } catch (x) { toast(x.message, { kind: 'bad' }); }
      readNotes();
    } }), item(' is-new', null, t.text, t.time, `${t.by} · ${t.title}`, () => jump(t)));
  const all = h('button', { class: 'pill', type: 'button', onclick: async () => {
    try { await post('viewing/forums/notes/read', { all: true }); } catch (e) { toast(e.message, { kind: 'bad' }); return; }
    if (notes) { for (const n of notes.news) n.read = true; notes.unread = 0; }
    paintButtons();
    paint();
    readNotes();
  } }, 'Mark all as read');
  const foot = h('div', { class: 'ow-foot' }, h('span', { class: 'sec' }), all);
  const paint = () => {
    const had = [...list.children].findIndex((c) => c.contains(document.activeElement));
    const news = notes?.news || [];
    const todos = notes?.todos || [];
    const tab = seg.querySelectorAll('button')[1];
    if (tab && tab.textContent !== tasks()) { tab.textContent = tasks(); seg.place(); }
    if (!notes) fill(list, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    else if (which === 'news') fill(list, news.length ? news.map((n) => item(n.read ? '' : ' is-new', h('span', { class: 'face' }, initials(n.by)), `${n.by} ${VERB[n.kind] || ''}`, n.time, `${n.title}: ${n.text}`, () => jump(n))) : h('ak-empty', { heading: 'Nothing new' }));
    else fill(list, todos.length ? todos.map(task) : h('ak-empty', { heading: 'Nothing to do' }));
    if (had >= 0) {
      const row = list.children[Math.min(had, list.children.length - 1)];
      (row?.matches('button') ? row : row?.querySelector('button:not(:disabled)'))?.focus();
    }
    foot.hidden = which !== 'news' || !news.some((n) => !n.read);
  };
  seg.addEventListener('change', (e) => { if (e.target === seg) { which = e.detail; paint(); } });
  paint();
  repaint = paint;
  return h('div', { class: 'ak-list ms ow-pop fm-news', role: 'dialog', 'aria-label': 'News' }, seg, list, foot);
}

export function forumsButton() {
  const count = h('span', { class: 'dial-count' });
  const button = h('button', { class: 'pill icon news-btn', type: 'button', 'aria-haspopup': 'dialog', 'aria-expanded': 'false', 'data-tip': 'News', prop: { innerHTML: ic('bell') } });
  button.prepend(count, h('span', { class: 'dial-count todo' }));
  button.addEventListener('click', () => {
    if (shut) { shut(); return; }
    const box = card();
    document.body.append(box);
    const gone = () => {
      const back = box.contains(document.activeElement) || document.activeElement === document.body;
      shut = null;
      repaint = null;
      box.remove();
      button.setAttribute('aria-expanded', 'false');
      paintButtons();
      if (back && button.isConnected && !button.hidden) button.focus({ preventScroll: true });
    };
    const done = openPopup(box, button, { align: 'end', gap: 8, onClose: gone });
    shut = () => { done(); gone(); };
    button.setAttribute('aria-expanded', 'true');
    box.querySelector('ak-seg button, ak-seg [tabindex="0"]')?.focus();
    readNotes();
  });
  buttons.add(button);
  paintButtons();
  return button;
}
