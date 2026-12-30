// Forums under Visuals in the Configuration, for administrators (api\forums.rs): the node of the tree with the forums in
// folders by group, the list as cards, the page of one with its settings, and new, rename and delete. What is written in
// them is read in the Viewing mode (forumview.js). Who reads and writes is chosen by Milestone's roles; write includes read.
import { h, fill, icon, toast, byName, byNameOf, matches, findToggle, plural } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset } from './state.js';
import { go } from './nav.js';
import { readForums } from './forumnews.js';
import { askName, confirmDialog, menuAt, rowKeys, suggest, tag, tags, said } from './ui.js';
import { pageEdits } from './rules.js';
import { roleName, learnRoles, whoSees } from './viewitems.js';

const KEEP_FIRST = 90; // days offered when a forum stops keeping its threads for good
const rolesWords = (ids) => ids.map(roleName).join(', ');

// ---------- the list as last read: read when the tree first shows it and after every change

let list = null;
let error = '';
let asked = 0;
let busy = false;
const listeners = new Set();
onReset(() => { asked++; list = null; error = ''; busy = false; });
export const whenForumsChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };

/** After a change made here: also the Viewing mode reads them again, which has no socket while its user reads none. */
const reload = () => { readForums(); return loadForums(); };

/** Reads the forums again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadForums() {
  const mine = ++asked;
  busy = true;
  try {
    const r = await get('viewitems/forums');
    if (mine !== asked) return;
    list = (r.items || []).sort(byNameOf);
    learnRoles(r.names);
    error = '';
  } catch (e) {
    if (mine === asked) error = e.message;
  } finally {
    if (mine === asked) { busy = false; tell(); }
  }
}
export const needForums = () => { if (S.admin && !list && !busy && !error) loadForums(); };
/** The forums as last read, or null before. */
export const forumList = () => list;
const groupsOf = () => [...new Set((list || []).map((f) => f.group).filter(Boolean))].sort(byName);

/** Who reads and writes a forum, as the chips of its card. */
export const forumRoles = (f) => (f.read.length || f.write.length ? tags(...f.write.map((r) => tag('edit', roleName(r))), ...f.read.map((r) => tag('eye', roleName(r))))
  : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));

// ---------- the tree

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });
const tipOf = (f) => [f.name, f.write.length ? `Written by ${rolesWords(f.write)}` : null, f.read.length ? `Read by ${rolesWords(f.read)}` : null,
  f.write.length || f.read.length ? null : 'Administrators only'].filter(Boolean).join('\n');
const leaf = (f) => ({ key: `forum:${f.id}`, kind: 'forum', forum: f, title: f.name, icon: 'forum', tip: tipOf(f) });

export function forumsNode() {
  const kids = list ? (list.length ? [...groupsOf().map((g) => ({ key: `forumgroup:${g}`, kind: 'forumgroup', title: g, icon: 'folder', kids: list.filter((f) => f.group === g).map(leaf) })),
    ...list.filter((f) => !f.group).map(leaf)] : [note('forums/none', 'No forums')])
    : [error ? note('forums/failed', 'Could not read them. Press F5 to try again.', error) : note('forums/wait', 'Reading…')];
  return { key: 'forums', kind: 'forums', title: 'Forums', icon: 'forums', kids };
}
/** The folder of the tree above the page of a forum, if it stands in one. */
export const forumWay = (id) => { const group = list?.find((f) => f.id === id)?.group; return group ? [`forumgroup:${group}`] : []; };

const forumActions = (f) => [
  { label: 'Rename…', icon: 'edit', run: () => renameForum(f) },
  { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteForum(f) },
];
/** What the menu of a row offers. */
export const forumItemActions = (n) => (n.kind === 'forums' ? [{ label: 'New forum…', icon: 'plus', run: newForum }] : forumActions(n.forum));

// ---------- actions

export function newForum() {
  return askName('New forum', '', 'Create', async (name) => {
    const made = await post('viewitems/forums', { name });
    await reload();
    go(`forum:${made.id}`);
  });
}

export function renameForum(f) {
  return askName(`Rename “${f.name}”`, f.name, 'Rename', async (name) => {
    if (name === f.name) return;
    await put(`viewitems/forums/${f.id}`, { name, modified: f.modified });
    await reload();
    renamed(f.id);
  });
}

/** Delete, after a question that says how much goes with it. */
export async function deleteForum(f) {
  let has;
  try { has = await get(`viewitems/forums/${f.id}`); } catch (e) { toast(e.message, { kind: 'bad' }); return; }
  const goes = has.threads ? `${plural(has.threads, 'thread')} with ${plural(has.posts, 'post')} ${has.threads === 1 ? 'goes' : 'go'} with it.` : 'It has no threads.';
  const done = await confirmDialog(`${goes} It cannot be brought back.`, { title: `Delete forum “${f.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`viewitems/forums/${f.id}`); await reload(); } });
  if (!done) return;
  toast(`Deleted forum “${f.name}”`, { kind: 'ok' });
  if (shownId === f.id) go('forums');
}

let shownId = null; // the forum whose page is open
let renamed = () => {}; // that page reads its forum again after a rename from the tree

// ---------- the list

export function forumsPage(main, { chrome }) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search forums…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, 'Search forums');
  chrome({ title: 'Forums', icon: 'forums', actions: [find, h('button', { class: 'pill primary', type: 'button', onclick: newForum }, 'New forum')] });
  const box = h('div', { class: 'lc-cards' });
  let chosenId = null;
  const card = (f) => h('button', { class: `lc-card${f.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: f.id } },
    h('span', { class: 'lc-head' }, icon('forum', 'go lc-go'), h('span', { class: 'grow' }, h('span', { class: 'title' }, f.name), h('span', { class: 'sub' }, f.group || 'No group'))),
    forumRoles(f));
  const paint = () => {
    if (!list) { fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); find.hidden = true; return; }
    const rows = list.filter((f) => matches([f.name, f.group, rolesWords(f.write), rolesWords(f.read)].join(' '), term));
    fill(box, rows.length ? rows.map(card) : h('ak-empty', { heading: list.length ? 'No forum matches' : 'No forums yet' }));
    find.hidden = !list.length;
  };
  const of = (el) => list?.find((f) => f.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => { const f = of(c); if (!f) return; choose(c); menuAt(x, y, forumActions(f).map((it) => (it.label === 'Delete…' ? { ...it, key: 'Del' } : it)), f.name); };
  box.addEventListener('click', (e) => { const c = e.target.closest('.lc-card'); if (c) go(`forum:${c.dataset.id}`); });
  rowKeys(box, '.lc-card', { across: true, menu, moved: choose, del: (c) => { const f = of(c); if (f) deleteForum(f); } });
  const off = whenForumsChange(paint);
  fill(main, box);
  paint();
  loadForums(); // whoever opens the list sees it as it is now
  return { update: () => true, stop: off };
}

// ---------- one forum

const WORDS = { name: 'The name', group: 'Group', keep: 'Threads are kept', tags: 'Tags', write: 'Who can write', read: 'Who can read' };

export function forumPage(main, { chrome, param: id }) {
  const listed = list?.find((f) => f.id === id);
  chrome({ title: listed?.name || 'Forum', icon: 'forum' });
  let item = null;
  let gone = false;
  let over = false;
  let asks = 0;
  let nameField = null;
  let unsuggest = () => {};
  shownId = id;
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => paint(), word: (key) => WORDS[key] || key,
    async write(changes, saved) {
      // Fewer days than before: the threads that are too old now go with the next tidy, so the number is said first.
      const { keep } = changes;
      if (keep && (!item.keep || keep < item.keep)) {
        const { old } = await get(`viewitems/forums/${id}?keep=${keep}`);
        if (old && !(await confirmDialog(`${plural(old, 'thread')} older than ${keep} days will be deleted. ${old === 1 ? 'It' : 'They'} cannot be brought back.`,
          { title: `Delete old threads of “${item.name}”?`, ok: 'Save', danger: true }))) return;
      }
      const r = await put(`viewitems/forums/${id}`, { ...changes, modified: item.modified });
      saved();
      item = r;
      paint();
      reload();
    } });
  const read = async () => {
    try {
      const r = await get(`viewitems/forums/${id}`);
      if (over || !main.isConnected) return;
      learnRoles(r.names);
      item = r.forum;
      paint();
    } catch (e) {
      if (over || !main.isConnected) return;
      gone = true;
      fill(body, h('ak-empty', { heading: e.message }));
    }
  };
  renamed = async (changed) => {
    if (changed !== id || !main.isConnected) return;
    if (!edits.dirty()) { read(); return; }
    // As on a dashboard: the changes stay, and `modified` is taken over only when what a save writes over is as it was.
    const mine = ++asks;
    try {
      const r = await get(`viewitems/forums/${id}`);
      if (over || mine !== asks || !main.isConnected || !item) return;
      const rest = ({ name, modified, ...others }) => JSON.stringify(others);
      item = { ...item, name: r.forum.name, ...(rest(item) === rest(r.forum) ? { modified: r.forum.modified } : {}) };
      head();
      if (nameField && !('name' in edits.changes)) nameField.value = item.name;
    } catch { /* read again at the next save or open */ }
  };
  const head = () => chrome({ title: item.name, icon: 'forum', actions: [h('button', { class: 'pill danger', type: 'button', onclick: () => deleteForum(item) }, icon('trash'), 'Delete…')] });
  const now = () => ({ ...item, ...edits.changes });

  /** The tags as chips, each with its menu. A tag keeps its id through a new name; a new one has none until it is saved. */
  function tagsPart() {
    const el = h('div', { class: 'dash-who' });
    const set = (next) => { edits.set('tags', next); draw(); };
    const ask = (title, start, label, take) => askName(title, start, label, (name) => {
      if (!name) throw new Error('A tag needs a name.');
      if (name.length > 30) throw new Error('A tag name has at most 30 characters.');
      if (name !== start && now().tags.some((t) => t.name !== start && t.name.toLowerCase() === name.toLowerCase())) throw new Error('This forum has a tag with that name.');
      take(name);
    });
    const chip = (t, at) => h('button', { class: 'tag-chip', type: 'button', 'aria-haspopup': 'menu', style: 'border:0;font-family:inherit;color:var(--text);cursor:pointer',
      onclick: (e) => {
        const b = e.currentTarget.getBoundingClientRect();
        menuAt(b.left, b.bottom, [
          { label: 'Rename…', icon: 'edit', run: () => ask(`Rename “${t.name}”`, t.name, 'Rename', (name) => set(now().tags.map((x, i) => (i === at ? { ...x, name } : x)))) },
          { label: 'Remove', icon: 'trash', danger: true, run: () => set(now().tags.filter((_, i) => i !== at)) },
        ], t.name);
      } }, icon('tag'), h('span', {}, t.name));
    const draw = () => fill(el, now().tags.map(chip),
      h('button', { class: 'pill', type: 'button', onclick: () => ask('New tag', '', 'Add', (name) => set([...now().tags, { name }])) }, 'Add a tag…'));
    draw();
    return el;
  }

  /** For good, or a number of days after the last post. */
  function keepPart() {
    const is = now().keep;
    const how = h('ak-select', { 'aria-label': 'Threads are kept', value: is ? 'days' : 'good' }, h('option', { value: 'good' }, 'For good'), h('option', { value: 'days' }, 'Days after the last post'));
    const days = h('ak-number', { class: 'cam-in', value: is || KEEP_FIRST, min: 7, max: 3650, step: 1, unit: 'days', 'aria-label': 'Days after the last post' });
    days.hidden = !is;
    const take = () => { const n = Number(days.value); edits.set('keep', n, Number.isInteger(n) && n >= 7 && n <= 3650); };
    days.addEventListener('input', take);
    days.addEventListener('change', take);
    how.addEventListener('change', (e) => {
      if (e.target !== how) return;
      days.hidden = how.value === 'good';
      if (days.hidden) edits.set('keep', 0); else take();
    });
    return [how, days];
  }

  function paint() {
    if (gone || !item) return;
    unsuggest();
    const is = now();
    head();
    const name = h('ak-field', { class: 'cam-in text', 'aria-label': 'Name', value: is.name, maxlength: '256' });
    nameField = name;
    name.addEventListener('input', () => edits.set('name', String(name.value || '').trim(), !!String(name.value || '').trim()));
    const group = h('ak-field', { class: 'cam-in text', 'aria-label': 'Group', value: is.group, placeholder: 'No group', maxlength: '60' });
    group.addEventListener('input', () => edits.set('group', String(group.value || '').trim()));
    const who = (key, title, none) => whoSees(is.name, is[key], (ids) => edits.set(key, ids), { title, none });
    const card = (title, ...kids) => h('section', { class: 'set-card' }, h('div', { class: 'set-head' }, h('div', { class: 'cap' }, title)), h('div', { class: 'set-rows' }, ...kids));
    const row = (text, ...ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, text), h('span', { class: 'grow cam-ctl', style: 'gap:8px' }, ...ctl));
    fill(body,
      h('div', { class: 'set-cards', style: 'columns:2 420px' },
        card('Forum', row('Name', name), row('Group', group), row('Threads are kept', ...keepPart())),
        card('Tags', tagsPart()),
        card('Who can write', who('write', 'Who can write in', 'Administrators only')),
        card('Who can read', who('read', 'Who can read', 'Only who can write'))),
      edits.bar);
    unsuggest = suggest(group, () => groupsOf().map((text) => ({ text })));
    edits.mark();
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  read();
  needForums(); // the groups that are offered
  return { dirty: edits.dirty, save: edits.save, update: () => true, stop: () => { over = true; unsuggest(); if (shownId === id) shownId = null; renamed = () => {}; } };
}
