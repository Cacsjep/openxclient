// The forums in the Viewing mode (AGENTS.md 4.5.18): a tab that shows the threads of all forums or of one, or one thread.
// The text of a post is editor.js, what is new is told by forumnews.js. A reply that is being typed is kept here while the
// page lives, whatever the tab shows meanwhile; view.js asks before it is lost with its tab.
//
//   forumPage({ forum, thread, post }, { go(next), title(text) })  { el, destroy() }; forum is 'all' or an id
//   openLink(e, name, el)         a press on a link of a post
//   draftOf(thread) / dropDraft(thread)   the reply that waits, { title } or undefined
//   draftWaits()                  the place of a reply that waits, or ''
//   threadsAbout(kind, id)        the card "Threads about this" of a camera or a hardware, hidden while there is none
import { h, fill, ic, when, toast, debounce, byName } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset, sameId } from './state.js';
import { tag, tags, said, initials, menuAt, formDialog, confirmDialog, rowKeys } from './ui.js';
import { pickDialog } from './picker.js';
import { formRow } from './fields.js';
import { view, go } from './nav.js';
import { editor, drawBlocks, quoteRuns, hasKept, PICTURE, PICTURE_WAIT } from './editor.js';
import { forumList, forumsReady, readForums, onForums, watching, notesSeen } from './forumnews.js';

const DAY = 86400000;
const PINNED_FOR = [[1, 'For a day'], [7, 'For a week'], [30, 'For 30 days']];
const drafts = new Map(); // thread → { doc, title, list }
const filters = new Map(); // forum → { q, tag } of its list
const onWay = new Map(); // thread → the reply being sent, resolving to the answer or null; a page opened meanwhile waits for it
onReset(() => { drafts.clear(); filters.clear(); onWay.clear(); });

export const draftOf = (thread) => drafts.get(thread);
export const dropDraft = (thread) => { drafts.delete(thread); };
export const draftWaits = () => { const [id, d] = drafts.entries().next().value || []; return id ? `forum/${d.list}/${id}` : ''; };
// Leaving the browser's page takes a reply with it: the browser asks.
window.addEventListener('beforeunload', (e) => { if (drafts.size) e.preventDefault(); });

const forumOf = (id) => forumList().find((f) => sameId(f.id, id));
const tagName = (forum, id) => forum?.tags?.find((t) => t.id === id)?.name;
const tagChips = (forum, ids) => tags(...(ids || []).map((id) => tagName(forum, id)).filter(Boolean).map((n) => tag('tag', n)));
const fail = (e) => toast(e.message, { kind: 'bad' });
/** What a row shows by its icon and weight alone, said to a screen reader. */
const state = (t) => h('span', { class: 'st-read' }, [t.fresh && 'New', t.pinned && 'Pinned', t.closed && 'Closed'].filter(Boolean).map((w) => `${w}. `));

// ---------- links

/** What opens in the Viewing mode, and so for who is signed in for viewing only as well. */
const VIEWABLE = { dashboard: 'dashboard', alarmview: 'alarmview', map: 'map' };
const mayOpen = (e) => (e.kind === 'camera' ? !!e.live || !S.viewingOnly : !!VIEWABLE[e.kind] || !S.viewingOnly);

/** The page of the Configuration of a thing. A device and a hardware say themselves where they are, as for "Go to
 *  hardware": the tree may not have read them yet. */
async function pageOf(e) {
  const id = String(e.id);
  const plural = { microphone: 'microphones', speaker: 'speakers', input: 'inputs', output: 'outputs', metadata: 'metadata' }[e.kind];
  if (plural) {
    const cfg = await get(`devices/${plural}/${id}`);
    return cfg.recorder?.id && cfg.hardware?.id ? `status/recorder:${cfg.recorder.id}/hw:${cfg.hardware.id}/dev:${plural}:${id}` : null;
  }
  if (e.kind === 'camera' || e.kind === 'hardware') {
    const { hardware } = await get(`${e.kind === 'camera' ? 'cameras' : 'hardware'}/${id}`);
    const parent = hardware?.relations?.parent;
    return parent?.type === 'recordingServers' ? `status/recorder:${parent.id}/hw:${hardware.id}${e.kind === 'camera' ? `/cam:${id}` : ''}` : null;
  }
  return { user: `user:${id}`, role: `role:${id}`, xrule: `xrules/${id}`, usergroup: 'groups', recorder: `status/recorder:${id}` }[e.kind] || null;
}
async function settings(e, name) {
  let key;
  try { key = await pageOf(e); } catch (x) { fail(x); return; }
  if (key) go(key);
  else toast(`The page of “${name}” is not to be found.`, { kind: 'warn' });
}
export function openLink(e, name, el) {
  if (VIEWABLE[e.kind]) { view(`${VIEWABLE[e.kind]}/${e.id}`); return; }
  if (e.kind !== 'camera') { if (!S.viewingOnly) settings(e, name); return; }
  const live = () => view(`cam/${e.id}`);
  if (e.live && !S.viewingOnly) {
    const box = el.getBoundingClientRect();
    menuAt(box.left, box.bottom, [{ label: 'Live', icon: 'camera', run: live }, { label: 'Settings', icon: 'cog', run: () => settings(e, name) }], name);
  } else if (e.live) live();
  else if (!S.viewingOnly) settings(e, name);
}

/** The picture in its real size, or as large as the window lets it be. */
const openPicture = (id) => formDialog({ title: 'Picture', body: [h('img', { src: PICTURE(id), alt: 'Picture', class: 'fm-large' })], primary: { label: 'Close', run: () => {} }, cancel: null });
const readers = { may: mayOpen, onLink: openLink, onPicture: openPicture };

// ---------- what is done to a thread

async function chooseTags(forum, picked, title) {
  const got = await pickDialog({ title, primary: 'Use', placeholder: 'Search tags…', empty: 'No tag matches.', label: 'Tags', picked: new Set(picked), items: (forum?.tags || []).map((t) => ({ id: t.id, name: t.name, icon: 'tag' })) });
  return got && got.map((t) => t.id);
}

/** A change of a thread. A change somebody else made meanwhile: it is read anew and said, what was chosen is to be chosen again. */
async function change(t, what, done) {
  try { done(await put(`viewing/forums/threads/${t.id}`, { ...what, rev: t.rev })); readForums(); } catch (e) {
    fail(e);
    if (e.status === 409) done(null);
  }
}

function pinUntil(t, done) {
  const until = h('ak-select', { label: 'Pinned', value: '7' }, PINNED_FOR.map(([v, s]) => h('option', { value: String(v) }, s)));
  return formDialog({ title: `Pin “${t.title}”`, body: [until], primary: { label: 'Pin', icon: 'tack', run: async () => { done(await put(`viewing/forums/threads/${t.id}`, { pinned: { until: Date.now() + Number(until.value) * DAY }, rev: t.rev })); } } });
}

function rename(t, done) {
  const field = h('ak-field', { label: 'Title', value: t.title, maxlength: '200' });
  return formDialog({ title: 'Rename the thread', body: [field], primary: { label: 'Rename', run: async () => {
    const title = String(field.value || '').trim();
    if (!title) throw new Error('A thread needs a title.');
    done(await put(`viewing/forums/threads/${t.id}`, { title, rev: t.rev }));
  } } });
}

async function moveTo(t, done) {
  const got = await pickDialog({ title: `Move “${t.title}”`, primary: 'Move', many: false, need: 'Choose a forum.', placeholder: 'Search forums…', empty: 'No forum matches.', label: 'Forums',
    items: forumList().filter((f) => f.write && !sameId(f.id, t.forum)).map((f) => ({ id: f.id, name: f.name, sub: f.group, icon: 'forum' })) });
  if (got?.[0]) await change(t, { forum: got[0].id }, done);
}

/** The entries of the menu of a thread for who may; `done(thread)` after a change (null: read it anew), `gone()` after it was deleted. */
function threadMenu(t, done, gone) {
  const writes = !!forumOf(t.forum)?.write;
  const remove = async () => {
    const said = t.mine ? 'All its replies go with it. It cannot be brought back.' : `${t.name} wrote it. All its replies go with it. It cannot be brought back, and Activity says who deleted it.`;
    if (await confirmDialog(said, { title: `Delete thread “${t.title}”?`, ok: 'Delete', danger: true, run: async () => { await del(`viewing/forums/threads/${t.id}`); } })) { dropDraft(t.id); readForums(); gone(); }
  };
  const author = (t.mine && writes) || S.admin;
  return [
    writes && !t.pinned && { label: 'Pin', icon: 'tack', run: () => change(t, { pinned: { until: null } }, done) },
    writes && { label: 'Pin until…', icon: 'tack', run: () => pinUntil(t, done) },
    writes && t.pinned && { label: 'Unpin', icon: 'tack', run: () => change(t, { pinned: null }, done) },
    writes && { label: t.closed ? 'Open again' : 'Close', icon: 'lock', run: () => change(t, { closed: !t.closed }, done) },
    writes && { label: 'Tags…', icon: 'tag', run: async () => { const got = await chooseTags(forumOf(t.forum), t.tags, `Tags of “${t.title}”`); if (got) await change(t, { tags: got }, done); } },
    author && { label: 'Rename…', icon: 'edit', run: () => rename(t, done) },
    writes && { label: 'Move…', icon: 'arrow', run: () => moveTo(t, done) },
    writes && { label: 'Delete…', icon: 'trash', danger: true, run: remove },
  ].filter(Boolean);
}

/** The editor of a post in a dialog; Ctrl+Enter is the button. */
function inDialog(options, open) {
  let save = null;
  const own = editor({ ...options, onSend: () => save?.click() });
  return open(own, (button) => { save = button; }).finally(() => own.stop());
}

function newThread(at, started) {
  const writable = forumList().filter((f) => f.write);
  if (!writable.length) return;
  const into = h('ak-select', { 'aria-label': 'Forum', value: writable.some((f) => sameId(f.id, at)) ? at : writable[0].id }, writable.map((f) => h('option', { value: f.id }, f.name)));
  const title = h('ak-field', { class: 'cam-in text', 'aria-label': 'Title', maxlength: '200' });
  let picked = [];
  const tagBox = h('div', { class: 'dash-who' });
  const tagRow = formRow('Tags', tagBox);
  const paintTags = () => {
    tagRow.hidden = !forumOf(into.value)?.tags.length;
    fill(tagBox, tagChips(forumOf(into.value), picked), h('button', { class: 'pill small', type: 'button', 'aria-label': 'Choose tags', onclick: async () => { const got = await chooseTags(forumOf(into.value), picked, 'Tags'); if (got) { picked = got; paintTags(); } } }, 'Choose…'));
  };
  into.addEventListener('change', (e) => { if (e.target === into) { picked = []; paintTags(); } });
  paintTags();
  let id = null;
  inDialog({ placeholder: 'Text', least: 220, forum: () => into.value }, (own, ready) => formDialog({ title: 'New thread', wide: true, enter: false, body: [h('div', { class: 'set-rows' }, formRow('Title', title), formRow('Forum', into), tagRow), own.el], ready: ({ save }) => ready(save),
    discard: { title: 'Discard the new thread?', changed: () => !!String(title.value || '').trim() || own.value().length > 0 || own.busy() },
    primary: { label: 'Start thread', run: async () => {
      const name = String(title.value || '').trim();
      const doc = own.value();
      if (!name) throw new Error('A thread needs a title.');
      if (own.busy()) throw new Error(PICTURE_WAIT);
      if (!doc.length) throw new Error('A thread needs a text.');
      id = (await post('viewing/forums/threads', { forum: into.value, title: name, tags: picked, doc })).id;
    } } })).then(() => { if (id !== null) { readForums(); started(into.value, id); } });
}

// ---------- the list of threads

function listPage(shown, host) {
  const at = shown.forum;
  let gone = false;
  let asked = 0;
  let rows = [];
  let pinned = [];
  let more = false;
  let read = ''; // the query `rows` were read with
  let loading = false;
  let failed = '';
  const kept = filters.get(at) || { q: '', tag: '' };
  filters.set(at, kept);
  const box = h('div', {});
  const further = h('button', { class: 'pill fm-more', type: 'button', hidden: true, onclick: () => load(false) }, 'Show more');
  const search = h('ak-field', { class: 'grow', type: 'search', placeholder: 'Search threads and posts…', value: kept.q });
  const typed = debounce(() => { if (!gone) load(true); }, 300);
  search.addEventListener('input', () => { kept.q = search.value; typed(); });
  const tagBox = h('span', { class: 'fm-tagpick' });
  const mark = h('button', { class: 'pill', type: 'button', onclick: async () => {
    try { await post('viewing/forums/seen', at === 'all' ? {} : { forum: at }); } catch (e) { fail(e); return; }
    readForums();
    if (!gone) load(true);
  } }, 'Mark as read');
  const fresh = h('button', { class: 'pill primary', type: 'button', onclick: () => newThread(at, (forum, id) => host.go({ forum: at === 'all' ? at : forum, thread: id })) }, 'New thread');
  const el = h('div', { class: 'fm' }, h('div', { class: 'page' }, h('div', { class: 'bar' }, search, tagBox, mark, fresh), box, further));
  const scope = () => (at === 'all' ? forumList() : forumList().filter((f) => sameId(f.id, at)));

  let offered = '';
  function paintBar() {
    fresh.hidden = !scope().some((f) => f.write);
    host.title(at === 'all' ? 'Forums' : forumOf(at)?.name || 'Forum');
    const all = scope().flatMap((f) => f.tags.map((t) => ({ id: t.id, name: t.name, forum: f.name })));
    const twice = new Set(all.filter((t, i) => all.findIndex((x) => x.name === t.name) !== i).map((t) => t.name));
    const next = all.map((t) => ({ id: t.id, word: twice.has(t.name) ? `${t.name} · ${t.forum}` : t.name })).sort((a, b) => byName(a.word, b.word));
    const sign = JSON.stringify(next);
    if (sign === offered) return;
    offered = sign;
    if (kept.tag && !next.some((t) => t.id === kept.tag)) kept.tag = '';
    const pick = h('ak-select', { 'aria-label': 'Tag', value: kept.tag }, h('option', { value: '' }, 'All tags'), next.map((t) => h('option', { value: t.id }, t.word)));
    pick.addEventListener('change', (e) => { if (e.target !== pick) return; kept.tag = pick.value; load(true); });
    fill(tagBox, pick);
  }

  const query = (before) => {
    const q = new URLSearchParams();
    if (at !== 'all') q.set('forum', at);
    if (kept.tag) q.set('tag', kept.tag);
    if (kept.q.trim()) q.set('q', kept.q.trim());
    if (before) q.set('before', before);
    return `viewing/forums/threads?${q}`;
  };

  /** Reads the next page, or (`reset`) from the start: for the same query as far as was read before. */
  async function load(reset) {
    if (!reset && (loading || !more)) return;
    const mine = (asked += 1);
    loading = true;
    const want = query(0);
    // After a new search failed, "Show more" would go on below the rows of the old one.
    const anew = reset || want !== read;
    try {
      let got = await get(anew ? want : query(rows[rows.length - 1]?.latestPost));
      const first = got;
      let next = anew ? got.items : [...rows, ...got.items];
      // What was read further down stays in sight over a change.
      for (let n = 0; anew && want === read && got.more && next.length < rows.length && n < 20; n += 1) {
        got = await get(query(next[next.length - 1].latestPost));
        next = [...next, ...got.items];
      }
      if (gone || mine !== asked) return;
      if (anew) pinned = first.pinned || [];
      rows = next;
      more = got.more;
      read = want;
      failed = '';
    } catch (e) {
      if (gone || mine !== asked) return;
      failed = e.message;
    } finally { if (mine === asked) loading = false; }
    paint();
  }

  const open = (t) => host.go({ forum: at, thread: t.id });
  const changed = () => { if (!gone) load(true); };
  const menu = (row, x, y) => {
    const t = [...pinned, ...rows].find((r) => String(r.id) === row.dataset.id);
    const items = t ? threadMenu(t, changed, changed) : [];
    if (items.length) menuAt(x, y, items, t.title);
  };
  const line = (t) => h('button', { class: `row fm-row${t.fresh ? ' is-new' : ''}`, type: 'button', dataset: { id: t.id }, onclick: () => open(t) },
    h('span', { class: 'i', prop: { innerHTML: ic(t.closed ? 'lock' : t.pinned ? 'tack' : 'comment') } }),
    h('span', { class: 'grow' }, state(t), h('span', { class: 'title' }, t.title), h('span', { class: 'sub' }, at === 'all' ? `${t.name} · ${forumOf(t.forum)?.name || ''}` : t.name)),
    tagChips(forumOf(t.forum), t.tags),
    h('span', { class: 'fm-n', 'data-tip': 'Replies' }, h('span', { class: 'i', prop: { innerHTML: ic('comment') } }), String(t.replies)),
    h('span', { class: 'fm-last' }, h('b', {}, when(t.latest, 'short')), t.latestBy));
  function paint() {
    const had = box.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    const part = (cap, list) => (list.length ? [h('div', { class: 'cap' }, cap), h('div', { class: 'group' }, list.map(line))] : null);
    // A pinned thread stands above, and not a second time below.
    const rest = rows.filter((t) => !pinned.some((p) => p.id === t.id));
    fill(box, failed ? h('ak-banner', { kind: 'bad' }, failed) : null,
      !failed && !pinned.length && !rest.length ? h('ak-empty', { heading: kept.q.trim() || kept.tag ? 'No thread matches' : 'No threads yet' }) : null,
      part('Pinned', pinned), part('Threads', rest));
    further.hidden = !more;
    if (had) box.querySelector(`.fm-row[data-id="${CSS.escape(had)}"]`)?.focus({ preventScroll: true });
  }
  rowKeys(box, '.fm-row', { menu });

  const watcher = new IntersectionObserver((seen) => { if (seen.some((s) => s.isIntersecting)) load(false); }, { root: el, rootMargin: '200px' });
  watcher.observe(further);
  const again = debounce(() => { if (!gone) load(true); }, 800);
  const off = onForums((what) => {
    if (what.list) { paintBar(); again(); } else if (what.poll) again();
    else if (what.word?.thread !== undefined && (at === 'all' || sameId(what.word.forum, at))) again();
  });
  fill(box, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  forumsReady().then(() => { if (gone) return; paintBar(); load(true); });
  return { el, destroy: () => { gone = true; off(); watcher.disconnect(); } };
}

// ---------- one thread

function threadPage(shown, host) {
  const id = shown.thread;
  let gone = false;
  let thread = null;
  let forum = null;
  let posts = [];
  let earlier = false;
  let later = false;
  let writer = null; // the editor of the reply, made once
  let sent = 0; // the last post the service was told is read
  let reading = null; // the read of further posts that runs
  let once = false; // something new was said while it ran
  let loading = false;
  let isLost = false;
  const els = new Map(); // post id → element
  const head = h('div', { class: 'fm-head' });
  const before = h('button', { class: 'pill fm-more', type: 'button', hidden: true, onclick: () => more('before') }, 'Show earlier posts');
  const list = h('div', {});
  const after = h('button', { class: 'pill fm-more', type: 'button', hidden: true, onclick: () => more('after') }, 'Show later posts');
  const foot = h('div', {});
  const page = h('div', { class: 'page' }, head, before, list, after, foot);
  const el = h('div', { class: 'fm' }, page);
  const writes = () => !!forum?.write;
  const back = () => host.go({ forum: shown.forum });

  function makeWriter() {
    const own = editor({ doc: drafts.get(id)?.doc || [], placeholder: 'Write a reply…', forum: () => thread?.forum || '', onInput: () => keepDraft(), onSend: reply });
    // Its text is on the way from the page before this one: it cannot be sent again, and goes once it arrived.
    const job = onWay.get(id);
    if (job) {
      own.el.inert = true;
      job.then((got) => {
        if (gone) return;
        own.el.inert = false;
        if (got) { own.reset([]); catchUp(); }
      });
    }
    return own;
  }

  /** A typed reply stays to be copied; it goes with Back. */
  function lost(text) {
    if (gone || isLost) return;
    const typed = (writer ? writer.value() : drafts.get(id)?.doc)?.length;
    thread = null;
    isLost = true;
    if (typed) writer ||= makeWriter();
    else dropDraft(id);
    fill(page, h('ak-empty', { heading: text }), typed ? writer.el : null, h('button', { class: 'pill fm-more', type: 'button', onclick: () => { dropDraft(id); back(); } }, 'Back'));
  }

  const address = (query) => `viewing/forums/threads/${id}${query}`;
  function take(got) {
    thread = got.thread;
    forum = got.forum;
    host.title(thread.title);
  }

  async function load(at) {
    let got;
    loading = true;
    try { got = await get(address(at ? `?at=${at}` : '')); } catch (e) {
      if (e.status === 404) lost('This thread is gone, or not yours to read.');
      else if (!gone && thread) fail(e); // what is shown stays
      else if (!gone) fill(list, h('ak-banner', { kind: 'bad' }, e.message));
      return;
    } finally { loading = false; }
    if (gone || isLost) return;
    take(got);
    posts = got.posts;
    earlier = got.earlier;
    later = got.later;
    els.clear();
    fill(list, posts.map(made));
    paint();
    const found = at && els.get(Number(at));
    if (found) {
      found.scrollIntoView({ block: 'center' });
      found.classList.add('is-at');
    }
    told();
  }

  /** The posts before the first or after the last one shown. One read at a time; what was said during it is read after it. */
  function more(which) {
    if (reading) { once ||= which === 'after'; return reading; }
    reading = further(which).then(() => {
      reading = null;
      if (!once) return undefined;
      once = false;
      return catchUp();
    });
    return reading;
  }
  async function further(which) {
    if (!posts.length) return;
    const edge = which === 'before' ? posts[0].id : posts[posts.length - 1].id;
    try {
      const got = await get(address(`?${which}=${edge}`));
      if (gone || isLost) return;
      take(got);
      const news = got.posts.filter((p) => !els.has(p.id));
      if (which === 'before') {
        const height = el.scrollHeight;
        posts = [...news, ...posts];
        earlier = got.earlier;
        list.prepend(...news.map(made));
        el.scrollTop += el.scrollHeight - height;
      } else {
        posts = [...posts, ...news];
        later = got.later;
        list.append(...news.map(made));
      }
      paint();
      told();
    } catch (e) {
      if (e.status === 404) lost('This thread is gone, or not yours to read.');
      else if (!gone) fail(e);
    }
  }

  /** What is new: the head of the thread, and the posts after the last one when the end is shown. */
  async function catchUp() {
    if (gone || !thread || !posts.length) return;
    if (later) {
      try { const got = await get(address(`?after=${posts[posts.length - 1].id}`)); if (!gone && !isLost) { take(got); paint(); } } catch (e) { if (e.status === 404) lost('This thread is gone.'); }
      return;
    }
    await more('after');
  }

  /** What is shown read again: without the socket, nobody said what was edited, ticked or deleted. */
  async function reread() {
    if (!posts.length) return;
    const [from, to] = [posts[0].id, posts[posts.length - 1].id];
    const found = new Map();
    try {
      let got = await get(address(`?at=${from}`));
      if (gone || isLost) return;
      take(got);
      for (;;) {
        for (const p of got.posts) found.set(p.id, p);
        const end = got.posts[got.posts.length - 1]?.id;
        if (!got.later || !end || end >= to) break;
        got = await get(address(`?after=${end}`));
      }
    } catch (e) { if (e.status === 404) lost('This thread is gone, or not yours to read.'); return; }
    if (gone || isLost) return;
    for (const p of posts.filter((x) => x.id >= from && x.id <= to)) {
      if (found.has(p.id)) replace(found.get(p.id));
      else drop(p.id);
    }
  }

  /** One post read anew: it was edited or ticked. */
  async function again(postId) {
    if (!els.has(postId)) return;
    let got;
    try { got = await get(`viewing/forums/posts/${postId}`); } catch (e) { if (e.status === 404) drop(postId); return; }
    if (!gone) replace(got.post);
  }
  function replace(p) {
    const i = posts.findIndex((x) => x.id === p.id);
    if (i < 0) return;
    const had = posts[i];
    posts[i] = p;
    if (had.rev === p.rev && had.ticks === p.ticks && JSON.stringify(had.doc) === JSON.stringify(p.doc)) return;
    const old = els.get(p.id);
    const focus = old.contains(document.activeElement) ? [...old.querySelectorAll('button')].indexOf(document.activeElement) : -1;
    old.replaceWith(made(p));
    if (focus >= 0) els.get(p.id).querySelectorAll('button')[focus]?.focus({ preventScroll: true });
  }
  function drop(postId) {
    els.get(postId)?.remove();
    els.delete(postId);
    posts = posts.filter((p) => p.id !== postId);
    if (!posts.length) load(); // the only one of its page
  }

  const redraw = () => { for (const p of posts) { const old = els.get(p.id); old.replaceWith(made(p)); } };

  async function tick(p, block, item, done, button) {
    button.disabled = true;
    try {
      const got = await post(`viewing/forums/posts/${p.id}/tick`, { block, item, done, rev: p.rev });
      if (gone) return;
      // As it is now: another tick may have been answered meanwhile.
      const now = posts.find((x) => x.id === p.id);
      if (!now) return;
      // An edit that was read meanwhile may have moved or taken away the list: `block` and `item` say nothing of it.
      if (now.rev !== p.rev) {
        toast('This post was changed meanwhile. It is shown as it is now.', { kind: 'warn' });
        again(p.id);
        return;
      }
      const doc = structuredClone(now.doc);
      doc[block].i[item].done = done;
      replace({ ...now, doc, ticks: Math.max(now.ticks, got.ticks) });
      els.get(p.id)?.querySelectorAll('.fm-todo')[[...doc.keys()].filter((i) => doc[i].t === 'todo').indexOf(block)]?.querySelectorAll('.fm-tick')[item]?.focus({ preventScroll: true });
    } catch (e) {
      button.disabled = false;
      fail(e);
      if (e.status === 409) again(p.id);
    }
  }

  function quote(p) {
    if (!writer || onWay.has(id)) return;
    writer.reset([{ t: 'quote', r: [{ s: `${p.name}: `, b: true }, ...quoteRuns(p.doc, 300)] }, { t: 'p', r: [] }, ...writer.value()]);
    keepDraft();
    writer.el.scrollIntoView({ block: 'nearest' });
    writer.focusEnd();
  }

  function edit(p) {
    let now = p;
    let first = '';
    inDialog({ doc: p.doc, placeholder: 'Text', least: 220, forum: () => thread?.forum || '' }, (own, ready) => formDialog({ title: 'Edit post', wide: true, enter: false, body: [own.el], ready: ({ save }) => { first = JSON.stringify(own.value()); ready(save); setTimeout(own.focusEnd, 60); },
      discard: { title: 'Discard the changes?', changed: () => JSON.stringify(own.value()) !== first || own.busy() },
      primary: { label: 'Save', run: async () => {
        const doc = own.value();
        if (own.busy()) throw new Error(PICTURE_WAIT);
        if (!doc.length) throw new Error('A post needs a text.');
        try {
          const got = await put(`viewing/forums/posts/${now.id}`, { doc, rev: now.rev, ticks: now.ticks });
          if (!gone) replace(got);
        } catch (e) {
          if (e.status !== 409) throw e;
          const other = (await get(`viewing/forums/posts/${now.id}`)).post;
          if (other.rev === now.rev && other.ticks === now.ticks) throw e; // refused for another reason, such as a closed thread
          // A kept link is a number in the text that was opened: in another text it may be another link.
          if (other.rev !== now.rev && hasKept(doc)) throw new Error('This post was changed by somebody else meanwhile. Copy your text, close this and edit the post again.');
          now = other;
          throw new Error('This post was changed by somebody else meanwhile. Save again to put yours in its place.');
        }
      } } }));
  }

  async function remove(p) {
    const text = p.mine ? 'It cannot be brought back.' : `${p.name} wrote it. It cannot be brought back, and Activity says who deleted it.`;
    if (await confirmDialog(text, { title: 'Delete this post?', ok: 'Delete', danger: true, run: async () => { await del(`viewing/forums/posts/${p.id}`); } }) && !gone) { drop(p.id); catchUp(); }
  }

  function made(p) {
    const items = () => [
      writes() && !thread.closed && { label: 'Quote', icon: 'comment', run: () => quote(p) },
      p.mine && writes() && !thread.closed && { label: 'Edit…', icon: 'edit', run: () => edit(p) },
      writes() && !p.first && { label: 'Delete…', icon: 'trash', danger: true, run: () => remove(p) },
    ].filter(Boolean);
    const node = h('section', { class: 'fm-post' },
      h('div', { class: 'fm-who' }, h('span', { class: 'face' }, initials(p.name)), h('b', {}, p.name), h('span', { class: 'sec small' }, when(p.created, 'short')), p.edited ? h('span', { class: 'sec small', 'data-tip': when(p.edited) }, 'edited') : null, h('span', { class: 'grow' }),
        items().length ? h('button', { class: 'pill tiny icon', type: 'button', 'aria-label': 'More', 'data-tip': 'More', 'aria-haspopup': 'menu', prop: { innerHTML: ic('more') }, onclick: (e) => { const b = e.currentTarget.getBoundingClientRect(); menuAt(b.right, b.bottom, items(), 'Post', { end: true }); } }) : null),
      h('div', { class: 'sy fm-text' }, drawBlocks(p.doc, { ...readers, ticks: writes() && !thread.closed, onTick: (block, item, done, button) => tick(p, block, item, done, button) })));
    els.set(p.id, node);
    return node;
  }

  const keepDraft = () => {
    const doc = writer.value();
    if (doc.length) drafts.set(id, { doc, title: thread?.title ?? drafts.get(id)?.title, list: shown.forum });
    else drafts.delete(id);
  };

  async function reply() {
    if (!thread || onWay.has(id)) return;
    const doc = writer.value();
    if (writer.busy()) { toast(PICTURE_WAIT, { kind: 'bad' }); return; }
    if (!doc.length) { toast('A post needs a text.', { kind: 'bad' }); return; }
    const typing = writer.el.contains(document.activeElement);
    writer.el.inert = true; // what is typed on the way would go with the reset
    const job = post(`viewing/forums/threads/${id}/posts`, { doc }).catch((e) => { fail(e); return null; });
    onWay.set(id, job);
    const got = await job;
    onWay.delete(id);
    writer.el.inert = false;
    if (got) drafts.delete(id);
    if (gone) return;
    if (got) writer.reset([]);
    if (typing) writer.focusEnd();
    if (!got) return;
    readForums();
    if (later) await load(got.id);
    else await catchUp();
    if (!gone) els.get(got.id)?.scrollIntoView({ block: 'nearest' });
  }

  let footFor = '';
  function paintFoot() {
    const now = thread.closed ? 'closed' : writes() ? 'write' : 'read';
    if (now === footFor) return;
    footFor = now;
    // A reply typed before the thread was closed or the right taken stays to be copied.
    if (now !== 'write' && drafts.has(id)) writer ||= makeWriter();
    const held = now !== 'write' && writer?.value().length ? writer.el : null;
    if (now === 'closed') fill(foot, said('lock', 'Closed', 'off'), held);
    else if (now === 'read') fill(foot, held);
    else {
      writer ||= makeWriter();
      fill(foot, h('div', { class: 'fm-reply' }, writer.el, h('div', { class: 'bar end' }, h('button', { class: 'pill primary', type: 'button', onclick: reply }, 'Reply'))));
    }
  }

  let headFor = '';
  function paintHead() {
    const items = () => threadMenu(thread, (next) => { if (next) { thread = next; if (!sameId(next.forum, forum.id)) { load(); return; } paint(); } else load(); }, () => { writer?.reset([]); back(); });
    const chips = tagChips(forumOf(thread.forum) || forum, thread.tags);
    const sign = JSON.stringify([thread.title, thread.tags, thread.pinned, thread.follow, items().length, chips.textContent]);
    if (sign === headFor) return;
    headFor = sign;
    const had = head.contains(document.activeElement) ? document.activeElement.getAttribute('aria-label') : null;
    fill(head,
      h('button', { class: 'pill icon', type: 'button', 'aria-label': 'Back', 'data-tip': shown.forum === 'all' ? 'All forums' : forumOf(shown.forum)?.name || 'Back', prop: { innerHTML: ic('back') }, onclick: back }),
      h('h1', {}, thread.title), chips,
      thread.pinned ? h('span', { class: 'sec', 'data-tip': thread.pinned.until ? `Pinned until ${when(thread.pinned.until, 'short')}` : 'Pinned' }, h('span', { class: 'i', prop: { innerHTML: ic('tack') } })) : null,
      h('span', { class: 'grow' }),
      h('button', { class: 'pill', type: 'button', 'aria-label': 'Follow', 'aria-pressed': String(!!thread.follow), 'data-tip': 'Replies are told in the bell', onclick: async () => {
        const on = !thread.follow;
        try { await post(`viewing/forums/threads/${id}/follow`, { on }); } catch (e) { fail(e); return; }
        if (gone) return;
        thread.follow = on;
        paintHead();
      } }, thread.follow ? 'Following' : 'Follow'),
      items().length ? h('button', { class: 'pill icon', type: 'button', 'aria-label': 'More', 'data-tip': 'More', 'aria-haspopup': 'menu', prop: { innerHTML: ic('more') }, onclick: (e) => { const b = e.currentTarget.getBoundingClientRect(); menuAt(b.right, b.bottom, items(), thread.title, { end: true }); } }) : null);
    if (had) head.querySelector(`[aria-label="${CSS.escape(had)}"]`)?.focus({ preventScroll: true });
  }

  let drawnFor = '';
  function paint() {
    paintHead();
    before.hidden = !earlier;
    after.hidden = !later;
    paintFoot();
    // What can be done to the posts follows the rights and whether the thread is closed.
    const now = `${writes()} ${thread.closed}`;
    if (drawnFor && now !== drawnFor) redraw();
    drawnFor = now;
  }

  /** What was read is told, while the page is seen. */
  function told() {
    const last = posts[posts.length - 1]?.id;
    if (gone || document.hidden || !last || last <= sent) return;
    sent = last;
    post('viewing/forums/seen', { thread: id, post: last }).then(() => { readForums(); notesSeen(id); }, () => { sent = 0; });
  }
  const seen = () => { if (!document.hidden) told(); };
  document.addEventListener('visibilitychange', seen);

  let jumpTo = shown.post; // read now: the caller forgets it, a jump is made once
  const off = onForums((what) => {
    if (gone) return;
    // A thread that could not be read is asked for again.
    if (!thread) { if ((what.list || what.poll) && !isLost && !loading) load(jumpTo); return; }
    // A word of a thread is not passed on while the rights are read again after a change of the forums.
    if (what.poll || what.word?.forums) { reread().then(catchUp); return; }
    if (what.list) { catchUp(); return; } // also after a change of rights: the head and the forum are read again
    const w = what.word;
    if (w?.thread !== id) return;
    if (w.what === 'gone') { if (w.post) drop(w.post); else lost('This thread is gone.'); } else if (w.what === 'edit' || w.what === 'tick') again(w.post);
    else catchUp();
  });
  watching(id);
  fill(list, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  forumsReady().then(() => { if (!gone) load(jumpTo); });
  return {
    el,
    destroy: () => {
      if (writer && thread && footFor === 'write') keepDraft();
      gone = true;
      watching(null);
      off();
      writer?.stop();
      document.removeEventListener('visibilitychange', seen);
    },
  };
}

export function forumPage(shown, host) {
  return shown.thread ? threadPage(shown, host) : listPage(shown, host);
}

// ---------- "Threads about this"

export function threadsAbout(kind, id) {
  const rows = h('div', { class: 'set-rows' });
  const el = h('section', { class: 'set-card fm-about', hidden: true }, h('div', { class: 'set-head' }, h('div', { class: 'cap' }, 'Threads about this')), rows);
  forumsReady().then(async (list) => {
    if (!list.length) return;
    let got;
    try { got = await get(`viewing/forums/about?kind=${kind}&id=${encodeURIComponent(id)}`); } catch { return; }
    if (!got.items?.length) return;
    fill(rows, got.items.map((t) => h('button', { class: `row fm-row${t.fresh ? ' is-new' : ''}`, type: 'button', onclick: () => view(`forum/${t.forum}/${t.id}`) },
      h('span', { class: 'i', prop: { innerHTML: ic('comment') } }),
      h('span', { class: 'grow' }, state(t), h('span', { class: 'title' }, t.title), h('span', { class: 'sub' }, forumOf(t.forum)?.name || '')),
      h('span', { class: 'sec small' }, when(t.latest, 'short')))));
    el.hidden = false;
  });
  return el;
}
