// The tasks Milestone is working on (the Management Client's "Current tasks"): a round button of their own left of the
// round button of the corner, in the same cut-out, there only while there are any, with their number; under the mouse or
// at a press a card of them comes out below it. Read every 10 s while the tab is in sight, for the whole session, with
// the user's own login: Milestone decides who sees which. After a refusal it is not asked again until the next sign-in.
//
//   startTasks() / stopTasks()   after the sign-in, at sign-out
//   taskButton()                 the button for the corner, hidden while there are no tasks
import { openPopup } from '../kit/kit.js';
import { get, post } from './api.js';
import { h, fill, ic, dated, toast } from './util.js';
import { confirmDialog, shareBar } from './ui.js';

// Milestone writes a task's kind and state as identifiers ("HardwareScan", "InProgress"): said as words.
const words = (t) => { const w = String(t || '').replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase(); return w.charAt(0).toUpperCase() + w.slice(1); };

const EVERY = 10000;
let timer = null;
let asking = false;
let refused = false;
let shown = { count: 0, tasks: [] };
const drawn = new Set(); // (state) => void of the elements in the page

const tell = () => {
  for (const draw of drawn) draw(shown);
};

async function read() {
  if (asking || refused || document.hidden) return;
  asking = true;
  try {
    const round = generation;
    const now = await get('tasks');
    if (timer === null || round !== generation) return; // signed out meanwhile, or somebody else signed in
    shown = { count: now.count || 0, tasks: now.tasks || [] };
    tell();
  } catch (e) {
    if (e.status === 403 || e.status === 404) {
      refused = true;
      shown = { count: 0, tasks: [] };
      tell();
    }
  } finally {
    asking = false;
  }
}

const seen = () => { if (!document.hidden) read(); };

let generation = 0; // raised at every start and stop: an answer of before is not drawn
export function startTasks() {
  if (timer !== null) return;
  generation++;
  refused = false;
  timer = setInterval(read, EVERY);
  document.addEventListener('visibilitychange', seen);
  read();
}

export function stopTasks() {
  generation++;
  clearInterval(timer);
  timer = null;
  document.removeEventListener('visibilitychange', seen);
  shown = { count: 0, tasks: [] };
  tell();
  drawn.clear();
}

// An element is drawn while it is in the page; one that left it is forgotten at the next reading.
function follow(el, draw) {
  const once = (state) => { if (!el.isConnected && el.dataset.placed) { drawn.delete(once); return; } el.dataset.placed = '1'; draw(state); };
  drawn.add(once);
  draw(shown);
  return el;
}

const percent = (p) => (typeof p === 'number' ? `${Math.round(p)} %` : '');

export function taskButton() {
  const count = h('span', { class: 'dial-count' });
  const button = h('button', { class: 'pill icon task-btn', type: 'button', hidden: true, 'aria-haspopup': 'dialog', 'aria-expanded': 'false', prop: { innerHTML: ic('sync') } }, count);
  let shut = null;
  let byHover = false;
  let timer = null;
  const later = (fn, ms) => { clearTimeout(timer); timer = setTimeout(fn, ms); };
  const stay = () => clearTimeout(timer);
  const leave = (e) => { if (e.pointerType === 'mouse' && byHover) later(() => { if (byHover) shut?.(); }, 350); };
  const open = (hover) => {
    byHover = hover;
    const card = taskCard();
    card.addEventListener('pointerenter', stay);
    card.addEventListener('pointerleave', leave);
    document.body.append(card);
    const gone = () => { shut = null; byHover = false; clearTimeout(timer); card.remove(); button.setAttribute('aria-expanded', 'false'); };
    const close = openPopup(card, button, { align: 'end', gap: 8, onClose: gone });
    shut = () => { close(); gone(); };
    button.setAttribute('aria-expanded', 'true');
  };
  button.addEventListener('click', () => { if (shut && byHover) { byHover = false; stay(); } else if (shut) shut(); else open(false); });
  button.addEventListener('pointerenter', (e) => { if (e.pointerType !== 'mouse' || e.buttons) return; if (shut) stay(); else later(() => { if (!shut && !button.hidden) open(true); }, 80); });
  button.addEventListener('pointerleave', (e) => { if (shut) leave(e); else stay(); });
  button.addEventListener('keydown', (e) => { if (e.key === 'Escape' && shut) { e.stopPropagation(); shut(); } });
  return follow(button, ({ count: n }) => {
    button.hidden = !n;
    if (!n) shut?.();
    count.textContent = n > 99 ? '99+' : String(n);
    button.setAttribute('aria-label', n === 1 ? '1 task Milestone is working on' : `${n} tasks Milestone is working on`);
  });
}

async function stop(t) {
  const name = t.name || words(t.kind) || 'Task';
  let done = false;
  const ok = await confirmDialog('What it has done so far may stay.', { title: `Stop “${name}”?`, ok: 'Stop', danger: true, body: t.about ? h('p', { class: 'hint' }, dated(t.about)) : null, run: async () => { done = (await post(`tasks/${encodeURIComponent(t.id)}/stop`)).stopped; await read(); } });
  if (ok) toast(done ? `Stopped “${name}”` : `Milestone was told to stop “${name}”, but it has not ended yet`, { kind: done ? 'ok' : 'warn' });
}

function taskCard() {
  const list = h('div', { class: 'task-list' });
  const el = h('div', { class: 'task-card', role: 'dialog', 'aria-label': 'Current tasks' }, h('div', { class: 'cap' }, 'Current tasks'), list);
  return follow(el, ({ count, tasks }) => {
    fill(list, ...tasks.map((t) => h('div', { class: 'task-row' },
      h('div', { class: 'task-head' }, h('span', { class: 'task-name' }, t.name || words(t.kind) || 'Task'), h('span', { class: 'sec' }, percent(t.progress) || words(t.state) || 'Working'),
        t.stop ? h('button', { class: 'pill tiny icon', type: 'button', 'data-tip': 'Stop…', 'aria-label': `Stop ${t.name || words(t.kind) || 'the task'}…`, onclick: () => stop(t), prop: { innerHTML: ic('square') } }) : null),
      // What it is about (a camera and its span), where the service started it for this user; moments as `when` writes them.
      t.about ? h('div', { class: 'sec task-about', 'data-tip': dated(t.about) }, dated(t.about)) : null,
      shareBar([[typeof t.progress === 'number' ? t.progress : 0, 'fill', 'Done'], [typeof t.progress === 'number' ? 100 - t.progress : 100, '', 'Left']]))),
      count > tasks.length ? h('div', { class: 'sec' }, `${count - tasks.length} more`) : null);
  });
}
