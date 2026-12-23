// Alarm views under Visuals in the Configuration, for administrators (api\alarmviews.rs): a wall of tiles of the open
// alarms, which the Viewing mode draws (alarmwall.js). Here: the node of the tree, the list as cards, the page of one
// with its settings, and new, rename and delete. Who sees one is chosen by Milestone's roles, as for a dashboard.
import { h, fill, icon, toast, byNameOf, matches, findToggle } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset } from './state.js';
import { go } from './nav.js';
import { askName, confirmDialog, menuAt, rowKeys, tag, tags, said } from './ui.js';
import { pickDialog } from './picker.js';
import { pageEdits } from './rules.js';
import { roleName, seenBy, learnRoles, whoSees } from './viewitems.js';

const ORDERS = [['free', 'Free alarms first'], ['priority', 'Priority first'], ['newest', 'Newest first']];
const PLACINGS = [['calm', 'Wait while I work'], ['instant', 'Come in at once']];
const GRIDS = [2, 3, 4, 5];
const wordOf = (list, value) => list.find(([v]) => v === value)?.[1] || value;
/** An alarm view in words: its order and its largest grid. */
export const alarmViewWords = (v) => `${wordOf(ORDERS, v.order)} · up to ${v.grid}×${v.grid}`;

// ---------- the list as last read: read when the tree first shows it and after every change

let list = null;
let error = '';
let asked = 0;
let busy = false;
const listeners = new Set();
onReset(() => { asked++; list = null; error = ''; busy = false; });
export const whenAlarmViewsChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };

/** Reads the alarm views again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadAlarmViews() {
  const mine = ++asked;
  busy = true;
  try {
    const r = await get('viewitems/alarmviews');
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
export const needAlarmViews = () => { if (S.admin && !list && !busy && !error) loadAlarmViews(); };
/** The alarm views as last read, or null before. */
export const alarmViewList = () => list;

// ---------- the tree

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

export function alarmViewsNode() {
  const kids = list ? (list.length ? list.map((v) => ({ key: `alarmview:${v.id}`, kind: 'alarmview', alarmview: v, title: v.name, icon: 'siren', tip: `${v.name}\nSeen by ${seenBy(v)}` })) : [note('alarmviews/none', 'No alarm views')])
    : [error ? note('alarmviews/failed', 'Could not read them. Press F5 to try again.', error) : note('alarmviews/wait', 'Reading…')];
  return { key: 'alarmviews', kind: 'alarmviews', title: 'Alarm views', icon: 'siren', kids };
}

const viewActions = (v) => [
  { label: 'Open', icon: 'siren', run: () => go(`alarmview:${v.id}`) },
  { label: 'Rename…', icon: 'edit', run: () => renameAlarmView(v) },
  { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteAlarmView(v) },
];
/** What the menu of a row offers. */
export const alarmViewItemActions = (n) => (n.kind === 'alarmviews' ? [{ label: 'New alarm view…', icon: 'plus', run: newAlarmView }] : viewActions(n.alarmview));

// ---------- actions

export function newAlarmView() {
  return askName('New alarm view', '', 'Create', async (name) => {
    const made = await post('viewitems/alarmviews', { name });
    await loadAlarmViews();
    go(`alarmview:${made.id}`);
  });
}

export function renameAlarmView(v) {
  return askName(`Rename “${v.name}”`, v.name, 'Rename', async (name) => {
    if (name === v.name) return;
    await put(`viewitems/alarmviews/${v.id}`, { name, modified: v.modified });
    await loadAlarmViews();
    renamed(v.id);
  });
}

export async function deleteAlarmView(v) {
  const done = await confirmDialog('Whoever has it open is told that it is gone. The alarms stay as they are. It cannot be brought back.', { title: `Delete alarm view “${v.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`viewitems/alarmviews/${v.id}`); await loadAlarmViews(); } });
  if (!done) return;
  toast(`Deleted alarm view “${v.name}”`, { kind: 'ok' });
  if (shownId === v.id) go('alarmviews');
}

let shownId = null; // the alarm view whose page is open
let renamed = () => {}; // that page reads its alarm view again after a rename from the tree

// ---------- the list

export function alarmViewsPage(main, { chrome }) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search alarm views…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, 'Search alarm views');
  chrome({ title: 'Alarm views', icon: 'siren', actions: [find, h('button', { class: 'pill primary', type: 'button', onclick: newAlarmView }, 'New alarm view')] });
  const box = h('div', { class: 'lc-cards' });
  let chosenId = null;
  const card = (v) => h('button', { class: `lc-card${v.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: v.id } },
    h('span', { class: 'lc-head' }, icon('siren', 'go lc-go'), h('span', { class: 'grow' }, h('span', { class: 'title' }, v.name), h('span', { class: 'sub' }, alarmViewWords(v)))),
    v.roles.length ? tags(...v.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));
  const paint = () => {
    if (!list) { fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); find.hidden = true; return; }
    const rows = list.filter((v) => matches([v.name, seenBy(v)].join(' '), term));
    fill(box, rows.length ? rows.map(card) : h('ak-empty', { heading: list.length ? 'No alarm view matches' : 'No alarm views yet' }));
    find.hidden = !list.length;
  };
  const of = (el) => list?.find((v) => v.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => { const v = of(c); if (!v) return; choose(c); menuAt(x, y, viewActions(v).map((it) => (it.label === 'Open' ? { ...it, key: 'Enter' } : it.label === 'Delete…' ? { ...it, key: 'Del' } : it)), v.name); };
  box.addEventListener('click', (e) => { const c = e.target.closest('.lc-card'); if (c) go(`alarmview:${c.dataset.id}`); });
  rowKeys(box, '.lc-card', { across: true, menu, moved: choose, del: (c) => { const v = of(c); if (v) deleteAlarmView(v); } });
  const off = whenAlarmViewsChange(paint);
  fill(main, box);
  paint();
  loadAlarmViews(); // whoever opens the list sees it as it is now
  return { update: () => true, stop: off };
}

// ---------- one alarm view

const WORDS = { name: 'The name', roles: 'Who sees it', order: 'Order', placing: 'New alarms', allDefinitions: 'Alarm definitions', definitions: 'Alarm definitions', grid: 'Largest grid' };

export function alarmViewPage(main, { chrome, param: id }) {
  const listed = list?.find((v) => v.id === id);
  chrome({ title: listed?.name || 'Alarm view', icon: 'siren' });
  let item = null;
  let gone = false;
  let over = false;
  let asks = 0;
  let nameField = null;
  let defs = null; // [{ id, name }] of Milestone's alarm definitions; null: not read
  let defsError = '';
  let drawDefs = () => {};
  shownId = id;
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => paint(), word: (key) => WORDS[key] || key,
    async write(changes, saved) {
      const sent = { ...changes };
      // The service reads the definitions only with "not all of them": the two go together.
      if ('allDefinitions' in sent || 'definitions' in sent) { const now = { ...item, ...changes }; sent.allDefinitions = now.allDefinitions; sent.definitions = now.allDefinitions ? [] : now.definitions; }
      const r = await put(`viewitems/alarmviews/${id}`, { ...sent, modified: item.modified });
      saved();
      item = r;
      paint();
      loadAlarmViews();
    } });
  const read = async () => {
    try {
      const r = await get(`viewitems/alarmviews/${id}`);
      if (over || !main.isConnected) return;
      learnRoles(r.names);
      item = r.alarmView;
      paint();
    } catch (e) {
      if (over || !main.isConnected) return;
      gone = true;
      fill(body, h('ak-empty', { heading: e.message }));
    }
  };
  const readDefs = async () => {
    try {
      const r = await get('alarmdefs');
      if (over) return;
      defs = (r.items || []).filter((d) => d.id).map((d) => ({ id: String(d.id).toLowerCase(), name: d.name || '(no name)' })).sort(byNameOf);
      defsError = '';
    } catch (e) { if (over) return; defsError = e.message; }
    drawDefs();
  };
  renamed = async (changed) => {
    if (changed !== id || !main.isConnected) return;
    if (!edits.dirty()) { read(); return; }
    // As on a dashboard: the changes stay, and `modified` is taken over only when what a save writes over is as it was.
    const mine = ++asks;
    try {
      const r = await get(`viewitems/alarmviews/${id}`);
      if (over || mine !== asks || !main.isConnected || !item) return;
      const rest = ({ name, modified, ...others }) => JSON.stringify(others);
      item = { ...item, name: r.alarmView.name, ...(rest(item) === rest(r.alarmView) ? { modified: r.alarmView.modified } : {}) };
      head();
      if (nameField && !('name' in edits.changes)) nameField.value = item.name;
    } catch { /* read again at the next save or open */ }
  };
  const head = () => chrome({ title: item.name, icon: 'siren', actions: [h('button', { class: 'pill', type: 'button', onclick: () => deleteAlarmView(item) }, 'Delete')] });

  const select = (label, key, options, value) => {
    const el = h('ak-select', { 'aria-label': label, value }, options.map(([v, text]) => h('option', { value: v }, text)));
    el.addEventListener('change', (e) => { if (e.target === el) edits.set(key, el.value); });
    return el;
  };

  function paint() {
    if (gone || !item) return;
    const now = { ...item, ...edits.changes };
    head();
    const name = h('ak-field', { label: 'Name', value: now.name, maxlength: '256' });
    nameField = name;
    name.addEventListener('input', () => edits.set('name', String(name.value || '').trim(), !!String(name.value || '').trim()));
    const who = whoSees(now.name, now.roles, (ids) => edits.set('roles', ids));
    const grid = h('ak-seg', { value: String(now.grid), 'aria-label': 'Largest grid' }, GRIDS.map((n) => h('option', { value: String(n) }, `${n}×${n}`)));
    grid.addEventListener('change', (e) => { if (e.target === grid) edits.set('grid', Number(e.detail)); });
    const some = h('ak-seg', { value: now.allDefinitions ? 'all' : 'some', 'aria-label': 'Alarm definitions' }, h('option', { value: 'all' }, 'All'), h('option', { value: 'some' }, 'Chosen ones'));
    const chosen = h('div', { class: 'dash-who' });
    some.addEventListener('change', (e) => { if (e.target !== some) return; edits.set('allDefinitions', e.detail === 'all'); drawDefs(); });
    drawDefs = () => {
      const is = { ...item, ...edits.changes };
      chosen.hidden = is.allDefinitions;
      if (is.allDefinitions) return;
      const named = new Map((defs || []).map((d) => [d.id, d.name]));
      const ids = is.definitions;
      const words = ids.map((d) => named.get(d) || (defs ? 'An alarm definition that is gone' : 'Alarm definition'));
      fill(chosen, defsError ? said('warn', defsError, 'warn') : null,
        ids.length ? tags(...words.slice(0, 12).map((w) => tag('siren', w)), ids.length > 12 ? tag('siren', `${ids.length - 12} more`) : null) : said('warn', 'None chosen', 'off'),
        h('button', { class: 'pill', type: 'button', disabled: !defs, onclick: pick }, 'Choose…'));
    };
    async function pick() {
      const before = ({ ...item, ...edits.changes }).definitions;
      const got = await pickDialog({ title: `Alarm definitions of “${now.name}”`, primary: 'Use', placeholder: 'Search alarm definitions…', empty: 'No alarm definition matches.', label: 'Alarm definitions', picked: new Set(before),
        items: defs.map((d) => ({ id: d.id, name: d.name, icon: 'siren' })) });
      if (!got || over) return;
      edits.set('definitions', got.map((d) => d.id));
      drawDefs();
    }
    const card = (title, ...kids) => h('section', { class: 'set-card' }, h('div', { class: 'set-head' }, h('div', { class: 'cap' }, title)), h('div', { class: 'set-rows' }, ...kids));
    const row = (text, ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, text), h('span', { class: 'grow cam-ctl avs-ctl' }, ctl));
    fill(body,
      h('div', { class: 'dash-head' }, name, h('div', { class: 'dash-col' }, h('label', { class: 'ak-fl' }, 'Who sees it'), who)),
      h('div', { class: 'set-cards' },
        card('The wall', row('Order', select('Order', 'order', ORDERS, now.order)), row('New alarms', select('New alarms', 'placing', PLACINGS, now.placing)), row('Largest grid', grid)),
        card('Alarm definitions', row('Shown', some), chosen)),
      edits.bar);
    drawDefs();
    edits.mark();
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  read();
  readDefs();
  return { dirty: edits.dirty, save: edits.save, update: () => true, stop: () => { over = true; if (shownId === id) shownId = null; renamed = () => {}; } };
}
