// Visuals in the Configuration, for administrators: what a cell of the Viewing mode shows besides a camera. For now the
// dashboards, OpenXClient's own (api\dashboards.rs): the node of the tree, the list as cards, the page of one with its editor
// (dashboard.js), and new, rename, copy and delete. Who sees a dashboard is chosen by Milestone's roles; administrators see all.
import { h, fill, icon, toast, byNameOf, matches, findToggle, plural } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset, isAdminRole } from './state.js';
import { go } from './nav.js';
import { askName, confirmDialog, menuAt, rowKeys, tag, tags, said } from './ui.js';
import { pickDialog } from './picker.js';
import { dashboardEditor } from './dashboard.js';
import { pageEdits } from './rules.js';
import { mapsNode, mapItemActions } from './maps.js';
import { newTileServer } from './tileservers.js';
import { alarmViewsNode, alarmViewItemActions } from './alarmviews.js';
import { forumsNode, forumItemActions } from './forums.js';
import { overlaysNode, overlayItemActions } from './overlays.js';

// ---------- the list as last read: read when the tree first shows it and after every change

let list = null;
let names = {}; // role id (small letters) -> name, as the service read them with the list
let error = '';
let asked = 0;
let busy = false;
const listeners = new Set();
onReset(() => { asked++; list = null; names = {}; error = ''; busy = false; });
export const whenDashboardsChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };

/** Reads the dashboards again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadDashboards() {
  const mine = ++asked;
  busy = true;
  try {
    const r = await get('viewitems/dashboards');
    if (mine !== asked) return;
    list = (r.items || []).sort(byNameOf);
    names = r.names || {};
    error = '';
  } catch (e) {
    if (mine === asked) error = e.message;
  } finally {
    if (mine === asked) { busy = false; tell(); }
  }
}
/** Reads the list when the tree first shows the node open (as the kinds of "Rules and events"). */
export const needDashboards = () => { if (S.admin && !list && !busy && !error) loadDashboards(); };

/** The dashboards as last read, or null before. */
export const dashboardList = () => list;
export const dashboardsError = () => error;
export const roleName = (id) => names[id] || S.data?.roles?.find((r) => r.id.toLowerCase() === id)?.name || 'Unknown role';
/** Who sees a dashboard (or an alarm view), in words: its roles, or administrators only. */
export const seenBy = (d) => (d.roles.length ? d.roles.map(roleName).join(', ') : 'Administrators only');
/** The names of roles as another list of the area read them with it. */
export const learnRoles = (more) => Object.assign(names, more || {});

/** "Who sees it" on the page of a dashboard or an alarm view (a forum asks who reads and who writes, with its own words):
 *  the roles as chips and the picker of them, without the Administrators role, who see everything. `set(ids)` gets what was chosen. */
export function whoSees(name, roles, set, { title = 'Who sees', none = 'Administrators only' } = {}) {
  const el = h('div', { class: 'dash-who' });
  let now = roles;
  const draw = () => fill(el, now.length ? tags(...now.map((r) => tag('shield', roleName(r)))) : said('lock', none, 'off'),
    h('button', { class: 'pill', type: 'button', onclick: choose }, 'Choose roles…'));
  async function choose() {
    const all = (S.data?.roles || []).filter((r) => !isAdminRole(r));
    const got = await pickDialog({ title: `${title} “${name}”`, primary: 'Use', placeholder: 'Search roles…', empty: 'No role matches.', label: 'Roles', picked: new Set(now),
      items: all.map((r) => ({ id: r.id.toLowerCase(), name: r.name, icon: 'shield', sub: r.description || '' })) });
    if (!got) return;
    now = got.map((r) => r.id);
    set(now);
    draw();
  }
  draw();
  return el;
}

// ---------- the tree

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

/** "Visuals", an area of its own for administrators; Dashboards in it, and Maps (maps.js) beside them. */
export function viewItemsNode() {
  const kids = list ? (list.length ? list.map((d) => ({ key: `dash:${d.id}`, kind: 'dash', dash: d, title: d.name, icon: 'widgets', tip: `${d.name}\nSeen by ${seenBy(d)}` })) : [note('dashboards/none', 'No dashboards')])
    : [error ? note('dashboards/failed', 'Could not read them. Press F5 to try again.', error) : note('dashboards/wait', 'Reading…')];
  return { key: 'viewitems', kind: 'category', title: 'Visuals', icon: 'eye', kids: [{ key: 'dashboards', kind: 'dashboards', title: 'Dashboards', icon: 'widgets', kids }, alarmViewsNode(), overlaysNode(), forumsNode(), mapsNode()] };
}

/** What the menu of a row offers. */
export function viewItemActions(n) {
  if (n.kind === 'dashboards') return [{ label: 'New dashboard…', icon: 'plus', run: newDashboard }];
  if (n.kind === 'mapsroot' || n.kind === 'maplist' || n.kind === 'map' || n.kind === 'tiles') return mapItemActions(n, newTileServer);
  if (n.kind === 'overlays' || n.kind === 'overlay') return overlayItemActions(n);
  if (n.kind === 'alarmviews' || n.kind === 'alarmview') return alarmViewItemActions(n);
  if (n.kind === 'forums' || n.kind === 'forum') return forumItemActions(n);
  if (n.kind !== 'dash') return [];
  return dashActions(n.dash);
}
const dashActions = (d) => [
  { label: 'Rename…', icon: 'edit', run: () => renameDashboard(d) },
  { label: 'Copy…', icon: 'copy', run: () => copyDashboard(d) },
  { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteDashboard(d) },
];

// ---------- actions

export function newDashboard() {
  return askName('New dashboard', '', 'Create', async (name) => {
    const made = await post('viewitems/dashboards', { name });
    await loadDashboards();
    go(`dash:${made.id}`);
  });
}

/** F2 and Rename…: the name alone, by the state the list read. */
export function renameDashboard(d) {
  return askName(`Rename “${d.name}”`, d.name, 'Rename', async (name) => {
    if (name === d.name) return;
    await put(`viewitems/dashboards/${d.id}`, { name, modified: d.modified });
    await loadDashboards();
    renamed(d.id);
  });
}

function copyDashboard(d) {
  return askName(`Copy “${d.name}”`, `${d.name} copy`, 'Copy', async (name) => {
    const made = await post(`viewitems/dashboards/${d.id}/copy`, { name });
    await loadDashboards();
    go(`dash:${made.id}`);
  });
}

/** Delete, after a question that names it; from its own page the list comes next. */
export async function deleteDashboard(d) {
  const done = await confirmDialog('The cells of views that show it then say it is gone. It cannot be brought back.', { title: `Delete dashboard “${d.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`viewitems/dashboards/${d.id}`); await loadDashboards(); } });
  if (!done) return;
  toast(`Deleted dashboard “${d.name}”`, { kind: 'ok' });
  if (shownId === d.id) go('dashboards');
}

let shownId = null; // the dashboard whose page is open
let renamed = () => {}; // that page reads its dashboard again after a rename from the tree

// ---------- the list

/** The page of the node Dashboards: a card per dashboard with who sees it. */
export function dashboardsPage(main, { chrome }) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search dashboards…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, 'Search dashboards');
  chrome({ title: 'Dashboards', icon: 'widgets', actions: [find, h('button', { class: 'pill primary', type: 'button', onclick: newDashboard }, 'New dashboard')] });
  const box = h('div', { class: 'lc-cards' });
  let chosenId = null;
  const card = (d) => h('button', { class: `lc-card${d.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: d.id } },
    h('span', { class: 'lc-head' }, icon('widgets', 'go lc-go'), h('span', { class: 'grow' }, h('span', { class: 'title' }, d.name), h('span', { class: 'sub' }, plural(d.widgets.length, 'widget')))),
    d.roles.length ? tags(...d.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));
  const paint = () => {
    if (!list) { fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); find.hidden = true; return; }
    const rows = list.filter((d) => matches([d.name, seenBy(d)].join(' '), term));
    fill(box, rows.length ? rows.map(card) : h('ak-empty', { heading: list.length ? 'No dashboard matches' : 'No dashboards yet' }));
    find.hidden = !list.length;
  };
  const dashOf = (el) => list?.find((d) => d.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => { const d = dashOf(c); if (!d) return; choose(c); menuAt(x, y, dashActions(d).map((it) => (it.label === 'Open' ? { ...it, key: 'Enter' } : it.label === 'Delete…' ? { ...it, key: 'Del' } : it)), d.name); };
  box.addEventListener('click', (e) => { const c = e.target.closest('.lc-card'); if (c) go(`dash:${c.dataset.id}`); });
  rowKeys(box, '.lc-card', { across: true, menu, moved: choose, del: (c) => { const d = dashOf(c); if (d) deleteDashboard(d); } });
  const off = whenDashboardsChange(paint);
  fill(main, box);
  paint();
  loadDashboards(); // whoever opens the list sees it as it is now
  return { update: () => true, stop: off };
}

// ---------- one dashboard

/** The page of one dashboard: name, who sees it and the editor's buttons in one row, the editor below, Save and Discard. */
export function dashboardPage(main, { chrome, param: id }) {
  const listed = list?.find((d) => d.id === id);
  chrome({ title: listed?.name || 'Dashboard', icon: 'widgets' });
  let item = null;
  let editor = null;
  let gone = false;
  shownId = id;
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => paint(), word: (key) => ({ name: 'The name', roles: 'Who sees it', widgets: 'A widget' }[key] || key),
    async write(changes, saved) {
      const why = 'widgets' in changes ? editor.check() : '';
      if (why) throw new Error(why);
      const r = await put(`viewitems/dashboards/${id}`, { ...changes, modified: item.modified });
      saved();
      item = r;
      paint();
      loadDashboards();
    } });
  const read = async () => {
    try {
      const r = await get(`viewitems/dashboards/${id}`);
      if (!main.isConnected) return;
      Object.assign(names, r.names || {});
      item = r.dashboard;
      paint();
    } catch (e) {
      if (!main.isConnected) return;
      gone = true;
      chrome({ title: listed?.name || 'Dashboard', icon: 'widgets' });
      fill(body, h('ak-empty', { heading: e.message }));
    }
  };
  let over = false;
  let asked = 0;
  let nameField = null;
  renamed = async (changed) => {
    if (changed !== id || !main.isConnected) return;
    if (!edits.dirty()) { read(); return; }
    // The changes stay (as on a map, maps.js). `modified` is the new one, so that Save does not meet a conflict, but only when
    // what a save writes over is as it was: what somebody else changed of the dashboard meanwhile meets the conflict.
    const mine = ++asked;
    try {
      const r = await get(`viewitems/dashboards/${id}`);
      if (over || mine !== asked || !main.isConnected || !item) return;
      const rest = ({ name, modified, ...others }) => JSON.stringify(others);
      item = { ...item, name: r.dashboard.name, ...(rest(item) === rest(r.dashboard) ? { modified: r.dashboard.modified } : {}) };
      head();
      if (nameField && !('name' in edits.changes)) nameField.value = item.name;
    } catch { /* the dashboard is read again at the next save or open */ }
  };
  const head = () => chrome({ title: item.name, icon: 'widgets', actions: [
    h('button', { class: 'pill', type: 'button', onclick: () => copyDashboard(item) }, 'Copy'),
    h('button', { class: 'pill', type: 'button', onclick: () => deleteDashboard(item) }, 'Delete'),
  ] });

  function paint() {
    if (gone || !item) return;
    const now = { ...item, ...edits.changes };
    head();
    const name = h('ak-field', { label: 'Name', value: now.name, maxlength: '256' });
    nameField = name;
    name.addEventListener('input', () => edits.set('name', String(name.value || '').trim(), !!String(name.value || '').trim()));
    const who = whoSees(now.name, now.roles, (ids) => edits.set('roles', ids));
    editor?.stop(); // the one drawn before (a save or a discard draws the page anew)
    editor = dashboardEditor(now.widgets, { changed: (widgets) => edits.set('widgets', widgets) });
    fill(body, h('div', { class: 'dash-head' }, name, h('div', { class: 'dash-col' }, h('label', { class: 'ak-fl' }, 'Who sees it'), who), h('span', { class: 'grow' }), ...editor.tools), editor.el, edits.bar);
    edits.mark();
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  read();
  return { dirty: edits.dirty, save: edits.save, update: () => true, stop: () => { over = true; if (shownId === id) shownId = null; renamed = () => {}; editor?.stop(); } };
}
