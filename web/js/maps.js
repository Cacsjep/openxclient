// Maps in the Configuration, for administrators: floor plans and geographic maps, OpenXClient's own (api\maps.rs). The list as
// last read, the nodes of the tree under Visuals > Maps, new, rename, copy and delete, the list as cards and the page of one map
// with its editor (floorplan.js): the picture of a plan (or a part of a DXF drawing, drawing.js), cameras dragged in from the tree, links to other maps, Save and Discard. Who sees a
// map is chosen by Milestone's roles, as for dashboards; administrators see all. Viewing: mapview.js.
import { h, fill, icon, toast, byNameOf, matches, findToggle, pool } from './util.js';
import { get, post, put, del, putFile, postFile } from './api.js';
import { S, onReset, isAdminRole } from './state.js';
import { go } from './nav.js';
import { askName, confirmDialog, formDialog, menuAt, rowKeys, tag, tags, said } from './ui.js';
import { pickDialog } from './picker.js';
import { pageEdits } from './rules.js';
import { pickThings, THINGS } from './mapthings.js';
import { pickPoint } from './xpoints.js';
import { floorPlan } from './floorplan.js';
import { pictureOf } from './mapview.js';
import { choosePart, prepared } from './drawing.js';
import { camerasToTell, locationsToTell, sharedAs, thingsToTell, PLACED } from './mapmath.js';
import { cameraList, cameraName, cameraState, learnCamera, loadCameraNames, watchStates } from './mapdata.js';

/** As api\maps.rs takes it. */
export const PICTURE_AT_MOST = 6 * 1024 * 1024;
const DRAWING_AT_MOST = 32 * 1024 * 1024;

// ---------- the list as last read: read when the tree first shows it and after every change

let list = null; // [{ id, name, kind, roles }]
let names = {}; // role id (small letters) -> name, as the service read them with the list
let limits = {}; // the most items of each kind a map holds, as the service says with the list and with a map
let error = '';
let asked = 0;
let busy = false;
const listeners = new Set();
onReset(() => { asked++; list = null; names = {}; error = ''; busy = false; });
export const whenMapsChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };

/** Reads the maps again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadMaps() {
  const mine = ++asked;
  busy = true;
  try {
    const r = await get('viewitems/maps');
    if (mine !== asked) return;
    list = (r.items || []).map((m) => ({ ...m, id: String(m.id).toLowerCase() })).sort(byNameOf);
    names = r.names || {};
    limits = r.limits || limits;
    error = '';
  } catch (e) {
    if (mine === asked) error = e.message;
  } finally {
    if (mine === asked) { busy = false; tell(); }
  }
}
/** Reads the list when the tree first shows the node open. */
export const needMaps = () => { if (S.admin && !list && !busy && !error) loadMaps(); };
export const mapList = () => list;
export const mapsError = () => error;
export const roleName = (id) => names[id] || S.data?.roles?.find((r) => r.id.toLowerCase() === id)?.name || 'Unknown role';
export const seenBy = (m) => (m.roles.length ? m.roles.map(roleName).join(', ') : 'Administrators only');
export const kindWord = (m) => (m.kind === 'geo' ? 'Geographic map' : 'Floor plan');
export const kindIcon = (m) => (m.kind === 'geo' ? 'map' : 'floorplan');

// ---------- the tree

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

/** Visuals > Maps: Tile Servers first, then the folder of the maps themselves. */
export function mapsNode() {
  const kids = list ? (list.length ? list.map((m) => ({ key: `map:${m.id}`, kind: 'map', map: m, title: m.name, icon: kindIcon(m), tip: `${m.name}\n${kindWord(m)}\nSeen by ${seenBy(m)}` })) : [note('maps/none', 'No maps')])
    : [error ? note('maps/failed', 'Could not read them. Press F5 to try again.', error) : note('maps/wait', 'Reading…')];
  return { key: 'maps', kind: 'mapsroot', title: 'Maps', icon: 'map', kids: [
    { key: 'tiles', kind: 'tiles', title: 'Tile Servers', icon: 'tiles' },
    { key: 'maplist', kind: 'maplist', title: 'Maps', icon: 'floorplan', kids },
  ] };
}

/** What the menu of a row of the maps offers. */
export function mapItemActions(n, newTileServer) {
  if (n.kind === 'mapsroot' || n.kind === 'maplist') return [{ label: 'New floor plan…', icon: 'plus', run: newFloorPlan }, { label: 'New geographic map…', icon: 'plus', run: newGeoMap }];
  if (n.kind === 'tiles') return [{ label: 'New tile server…', icon: 'plus', run: newTileServer }];
  if (n.kind === 'map') return mapActions(n.map);
  return [];
}
const mapActions = (m) => [
  { label: 'Rename…', icon: 'edit', run: () => renameMap(m) },
  { label: 'Copy…', icon: 'copy', run: () => copyMap(m) },
  { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteMap(m) },
];

// ---------- actions

export function newFloorPlan() {
  return askName('New floor plan', '', 'Create', async (name) => {
    const made = await post('viewitems/maps', { name, kind: 'floorplan' });
    await loadMaps();
    go(`map:${made.id}`);
  });
}

/** The cameras Milestone has a place for: id -> { id, name, enabled, x, y, cone }. */
const placesInMilestone = async () => new Map(((await get('viewitems/smartmap/cameras')).items || []).map((c) => [c.id, c]));
/** The same of microphones, speakers, inputs and outputs: id -> { id, x, y }. */
const devicesInMilestone = async () => new Map(((await get('viewitems/smartmap/devices')).items || []).map((d) => [d.id, d]));

/** A new geographic map has every camera that is on and that Milestone has a place for, with its view cone. */
export function newGeoMap() {
  return askName('New geographic map', '', 'Create', async (name) => {
    const all = [...(await placesInMilestone()).values()].filter((c) => c.enabled);
    if (!limits.cameras) await loadMaps();
    const cameras = all.slice(0, limits.cameras).map((c) => ({ camera: c.id, kind: 'default', x: c.x, y: c.y, ...(c.cone ? { cone: c.cone } : {}) }));
    const made = await post('viewitems/maps', { name, kind: 'geo', ...(cameras.length ? { items: { v: 1, cameras, links: [] } } : {}) });
    await loadMaps();
    go(`map:${made.id}`);
    if (all.length > cameras.length) toast(`${all.length} cameras have a position in Milestone. A map holds at most ${limits.cameras}: the first ${limits.cameras} were added.`, { kind: 'warn' });
    else if (cameras.length) toast(cameras.length === 1 ? 'One camera was added at its position in Milestone.' : `${cameras.length} cameras were added at their positions in Milestone.`, { kind: 'ok' });
  });
}

/** F2 and Rename…: the name alone, by the state the list read. */
export async function renameMap(m) {
  const now = await get(`viewitems/maps/${m.id}`).then((r) => r.map, () => null); // `modified` as it is now: the list does not carry it
  return askName(`Rename “${m.name}”`, m.name, 'Rename', async (name) => {
    if (name === m.name) return;
    await put(`viewitems/maps/${m.id}`, { name, modified: now?.modified });
    await loadMaps();
    renamed(m.id);
  });
}

function copyMap(m) {
  return askName(`Copy “${m.name}”`, `${m.name} copy`, 'Copy', async (name) => {
    const made = await post(`viewitems/maps/${m.id}/copy`, { name });
    await loadMaps();
    go(`map:${made.id}`);
  });
}

/** Delete, after a question that names it; from its own page the list comes next. */
export async function deleteMap(m) {
  const done = await confirmDialog('Links on other maps that lead to it then say it is gone. Its picture goes too. It cannot be brought back.', { title: `Delete “${m.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`viewitems/maps/${m.id}`); await loadMaps(); } });
  if (!done) return;
  toast(`Deleted “${m.name}”`, { kind: 'ok' });
  if (shownId === m.id) { forgetEdits(); go('maplist'); }
}

let shownId = null; // the map whose page is open
let renamed = () => {}; // that page reads its map again after a rename from the tree
let forgetEdits = () => {}; // that page drops its unsaved changes: its map is gone, so nobody is asked to save them

// ---------- the list

/** The page of the node Maps: a card per map with who sees it. */
export function mapListPage(main, { chrome }) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search maps…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, 'Search maps');
  chrome({ title: 'Maps', icon: 'floorplan', actions: [find, h('button', { class: 'pill', type: 'button', onclick: newGeoMap }, 'New geographic map'), h('button', { class: 'pill primary', type: 'button', onclick: newFloorPlan }, 'New floor plan')] });
  const box = h('div', { class: 'lc-cards' });
  let chosenId = null;
  const card = (m) => h('button', { class: `lc-card${m.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: m.id } },
    h('span', { class: 'lc-head' }, icon(kindIcon(m), 'go lc-go'), h('span', { class: 'grow' }, h('span', { class: 'title' }, m.name), h('span', { class: 'sub' }, kindWord(m)))),
    m.roles.length ? tags(...m.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));
  const paint = () => {
    if (!list) { fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); find.hidden = true; return; }
    const rows = list.filter((m) => matches([m.name, seenBy(m), kindWord(m)].join(' '), term));
    fill(box, rows.length ? rows.map(card) : h('ak-empty', { heading: list.length ? 'No map matches' : 'No maps yet', text: list.length ? '' : 'Make a floor plan or a geographic map, and drag the cameras onto it.' }));
    find.hidden = !list.length;
  };
  const mapOf = (el) => list?.find((m) => m.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => { const m = mapOf(c); if (!m) return; choose(c); menuAt(x, y, mapActions(m).map((it) => (it.label === 'Open' ? { ...it, key: 'Enter' } : it.label === 'Delete…' ? { ...it, key: 'Del' } : it)), m.name); };
  box.addEventListener('click', (e) => { const c = e.target.closest('.lc-card'); if (c) go(`map:${c.dataset.id}`); });
  rowKeys(box, '.lc-card', { across: true, menu, moved: choose, open: (c) => go(`map:${c.dataset.id}`), del: (c) => { const m = mapOf(c); if (m) deleteMap(m); } });
  const off = whenMapsChange(paint);
  fill(main, box);
  paint();
  loadMaps();
  return { update: () => true, stop: off };
}

// ---------- one map

/** The page of one map: name, who sees it and the buttons in one row, the map and its editor below, Save and Discard. */
export function mapPage(main, { chrome, param: id }) {
  const listed = list?.find((m) => m.id === id);
  chrome({ title: listed?.name || 'Map', icon: listed ? kindIcon(listed) : 'floorplan' });
  let item = null;
  let more = {}; // of the locations of Smart Map: { left } how many are not shown, { unread } why none is
  let newIds = {}; // saved positions that became locations, old id to new one, until a save of the map has told the service
  let plan = null;
  let stopStates = null;
  let gone = false;
  let over = false;
  shownId = id;
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => paint(), word: (key) => ({ name: 'The name', roles: 'Who sees it', items: 'The plan' }[key] || key),
    async write(changes, saved) {
      if ('items' in changes) {
        const open = (plan?.items().links || []).find((l) => !l.target && !l.to);
        if (open) throw new Error(`Choose the map the link “${open.name}” opens, or remove the link.`);
      }
      const shares = 'items' in changes && item.kind === 'geo';
      const tell = shares ? await placesChanged(changes.items) : [];
      const notMade = shares ? await makeLocations(changes) : [];
      const shown = item.items;
      const own = shares ? { items: { ...changes.items, places: changes.items.places.filter((p) => !p.shared) } } : {};
      const r = await put(`viewitems/maps/${id}`, { ...changes, ...own, renamed: newIds, modified: item.modified });
      newIds = {};
      saved();
      // The locations of Smart Map are not the map's: the answer has none of them, the page goes on with those it shows.
      if (shares) r.items.places = changes.items.places;
      // A save of something else keeps the cameras where the page shows them: the answer has the places of the last save of the plan.
      item = 'items' in changes ? r : { ...r, items: item.items };
      // As the service kept it, unless the plan was changed meanwhile (or something is being dragged): that stays and is the next save's.
      if ('items' in changes && plan && same(plan.items(), changes.items)) plan.load(r.items);
      chrome({ title: item.name, icon: kindIcon(item), actions: actions() });
      loadMaps();
      await tellMilestone(tell);
      if (shares) await tellLocations(shown.places || [], changes.items.places, notMade);
    } });
  // On a geographic map a device stands where it stands, and a camera looks where it looks: both are Milestone's too (the Smart Map of
  // everybody). What Milestone does not have is given to it with the save, and what it has otherwise is changed.
  async function placesChanged({ cameras, things }) {
    const was = { things: [], ...item.items };
    // Where none is new or changed there is nothing to ask Milestone.
    const [cams, others] = await Promise.all([
      camerasToTell(was.cameras, cameras, new Map()).length ? placesInMilestone() : null,
      thingsToTell(was.things, things, new Map()).length ? devicesInMilestone() : null]);
    return [
      ...(cams ? camerasToTell(was.cameras, cameras, cams) : []).map((c) => ({ path: `cameras/${c.camera}`, name: cameraName(c.camera), changes: c.changes })),
      ...(others ? thingsToTell(was.things, things, others) : []).map((t) => ({ path: `devices/${PLACED[t.thing.type]}/${t.thing.item}`, name: t.thing.name, changes: t.changes })),
    ];
  }
  /**
   * The saved positions of a geographic map are locations of Smart Map: those Milestone does not have yet are made first, as links go
   * to them by the id it gives. One like it that is there already (of a copied map) is taken. Answers what was not made; that stays the map's own.
   * A map somebody else changed meanwhile is refused here already, as its save would be: nothing is made for it.
   */
  async function makeLocations(changes) {
    const { made } = locationsToTell([], changes.items.places);
    if (!made.length) return [];
    const { map: now } = await get(`viewitems/maps/${id}`);
    if (now.modified !== item.modified) throw new Error('This map was changed by somebody else meanwhile. Open it again to see it as it is now.');
    const there = [...(now.items.places || []), ...changes.items.places].filter((p) => p.shared);
    const failed = [];
    const ids = {};
    const like = (a, b) => a.name === b.name && ['x', 'y', 'zoom'].every((k) => Math.abs(a[k] - b[k]) < 1e-6);
    await pool(made, 4, async (p) => {
      const twin = there.find((o) => like(o, p));
      try { ids[p.id] = twin ? twin.id : (await post('viewitems/smartmap/locations', { name: p.name, x: p.x, y: p.y, zoom: p.zoom })).id; } catch (e) { failed.push(`${p.name}: ${e.message}`); }
    });
    if (!Object.keys(ids).length) return failed;
    Object.assign(newIds, ids);
    const next = sharedAs(changes.items, ids, id);
    // They are there now, whatever becomes of the save: the map the page goes by has them too.
    item = { ...item, items: { ...item.items, places: [...(item.items.places || []).filter((p) => !ids[p.id]), ...next.places.filter((p) => Object.values(ids).includes(p.id) && !(item.items.places || []).some((o) => o.id === p.id))] } };
    changes.items = next;
    if (!over) plan?.shared(ids);
    return failed;
  }
  async function tellLocations(before, after, notMade) {
    const { changed, gone } = locationsToTell(before, after);
    const failed = [...notMade];
    const path = (p) => `viewitems/smartmap/locations/${p.id}`;
    await pool([...changed.map((p) => [p, () => put(path(p), p.changes)]), ...gone.map((p) => [p, () => del(path(p))])], 4, async ([p, run]) => {
      try { await run(); } catch (e) { if (e.status !== 404 || !gone.includes(p)) failed.push(`${p.name}: ${e.message}`); } // gone already is what was wanted
    });
    if (failed.length) toast(`The map is saved, but Milestone did not take ${failed.length === 1 ? 'one saved position' : `${failed.length} saved positions`}. Open the map again to see them as they are. ${failed[0]}`, { kind: 'bad' });
  }
  async function tellMilestone(devices) {
    const failed = [];
    await pool(devices, 4, async (d) => { try { await put(d.path, d.changes); } catch (e) { failed.push(`${d.name}: ${e.message}`); } });
    if (failed.length) toast(`The map is saved, but Milestone did not take the position or view cone of ${failed.length === 1 ? 'one device' : `${failed.length} devices`}. Change it again to try once more. ${failed[0]}`, { kind: 'bad' });
  }
  const read = async () => {
    try {
      const [r] = await Promise.all([get(`viewitems/maps/${id}`), loadCameraNames()]);
      if (over || !main.isConnected) return;
      Object.assign(names, r.names || {});
      limits = r.limits || limits;
      item = r.map;
      more = { left: r.left, unread: r.unread };
      paint();
      if (r.unread) toast(`The locations of Smart Map could not be read and are not shown. ${r.unread}`, { kind: 'warn' });
    } catch (e) {
      if (over || !main.isConnected) return;
      gone = true;
      chrome({ title: listed?.name || 'Map', icon: 'floorplan' });
      fill(body, h('ak-empty', { heading: e.message }));
    }
  };
  renamed = async (changed) => {
    if (changed !== id || !main.isConnected) return;
    if (!edits.dirty()) return read();
    // The changes stay. `modified` is the new one, so that Save does not meet a conflict, but only when what a save
    // writes over is as it was: what somebody else changed on the map or of its roles meanwhile meets the conflict.
    try {
      const r = await get(`viewitems/maps/${id}`);
      if (over || !item) return undefined;
      const another = r.map.picture !== item.picture;
      // The locations of Smart Map among the saved positions are not the map's, and stand in another order after a save.
      const kept = ({ items: { places = [], ...rest }, roles }) => [rest, places.filter((p) => !p.shared), roles];
      const ours = same(kept(item), kept(r.map));
      item = { ...item, name: r.map.name, ...(ours ? { modified: r.map.modified, picture: r.map.picture, drawing: r.map.drawing } : {}) };
      if (ours && another) { plan?.pictureChanged(item); drawTools(); }
      chrome({ title: item.name, icon: kindIcon(item), actions: actions() });
    } catch { /* the map is read again at the next save or open */ }
    return undefined;
  };
  forgetEdits = () => { for (const key of Object.keys(edits.changes)) delete edits.changes[key]; edits.mark(); };
  const actions = () => [
    h('button', { class: 'pill', type: 'button', onclick: () => copyMap(item) }, 'Copy'),
    h('button', { class: 'pill', type: 'button', onclick: () => deleteMap(item) }, 'Delete'),
  ];

  // The picture is its own request: it takes effect at once, names the map it was made from as a save does, and the `modified` it
  // gives is the one the next save names.
  const pictureAt = () => `viewitems/maps/${id}/picture?modified=${encodeURIComponent(item.modified)}`;
  const file = h('input', { type: 'file', accept: 'image/png,image/jpeg,.dxf', hidden: true });
  file.addEventListener('change', async () => {
    const f = file.files?.[0];
    file.value = '';
    if (!f) return;
    const drawn = /\.dxf$/i.test(f.name); // which way it goes; what it is the service tells by its content
    const most = drawn ? DRAWING_AT_MOST : PICTURE_AT_MOST;
    if (f.size > most) return toast(`${drawn ? 'A DXF drawing' : 'A floor plan picture'} is at most ${most / 1024 / 1024} MB.`, { kind: 'bad' });
    const set = async (part = '') => {
      const r = await putFile(pictureAt() + part, f);
      if (over) return;
      item = { ...item, picture: r.picture, drawing: r.drawing, modified: r.modified };
      plan?.pictureChanged(item);
      drawTools();
      toast(r.drawing ? 'The drawing is set' : 'The picture is set', { kind: 'ok' });
    };
    try {
      if (!drawn) { await set(); return undefined; }
      choose.classList.add('busy');
      const whole = prepared(await postFile('viewitems/maps/drawing', f).finally(() => choose.classList.remove('busy')));
      if (!over) await choosePart(whole, plan?.drawing(), (part) => set(`&part=${part.join(',')}`));
    } catch (e) { toast(e.message, { kind: 'bad' }); }
    return undefined;
  });
  let choose = null; // the button of the file
  const tools = h('div', { class: 'mp-gap' });
  function drawTools() {
    if (!item || item.kind !== 'floorplan') return;
    choose = h('button', { class: 'pill', type: 'button', onclick: () => file.click() }, icon('image'), item.picture ? 'Another file…' : 'Choose a file…');
    fill(tools, file,
      choose,
      item.picture ? h('button', { class: 'pill danger', type: 'button', onclick: removePicture }, icon('trash'), item.drawing ? 'Remove the drawing' : 'Remove the picture') : null);
  }
  const removePicture = () => confirmDialog('It goes at once, without Save, and cannot be brought back. What is on the plan stays.', { title: item.drawing ? 'Remove the drawing?' : 'Remove the picture?', ok: 'Remove', danger: true,
    run: async () => {
      const r = await del(pictureAt());
      if (over) return;
      item = { ...item, picture: r.picture, drawing: r.drawing, modified: r.modified };
      plan?.pictureChanged(item);
      drawTools();
    } });

  function paint() {
    if (gone || !item) return;
    const now = { ...item, ...edits.changes };
    chrome({ title: item.name, icon: kindIcon(item), actions: actions() });
    const name = h('ak-field', { label: 'Name', value: now.name, maxlength: '256' });
    name.addEventListener('input', () => edits.set('name', String(name.value || '').trim(), !!String(name.value || '').trim()));
    const who = h('div', { class: 'dash-who' });
    const drawWho = (roles) => fill(who, roles.length ? tags(...roles.map((r) => tag('shield', roleName(r)))) : said('lock', 'Administrators only', 'off'),
      h('button', { class: 'pill', type: 'button', onclick: chooseRoles }, 'Choose roles…'));
    async function chooseRoles() {
      const roles = (S.data?.roles || []).filter((r) => !isAdminRole(r));
      const picked = new Set(({ ...item, ...edits.changes }).roles);
      const got = await pickDialog({ title: `Who sees “${now.name}”`, primary: 'Use', placeholder: 'Search roles…', empty: 'No role matches.', label: 'Roles', picked,
        items: roles.map((r) => ({ id: r.id.toLowerCase(), name: r.name, icon: 'shield', sub: r.description || '' })) });
      if (!got) return;
      const ids = got.map((r) => r.id);
      edits.set('roles', ids);
      drawWho(ids);
    }
    drawWho(now.roles);
    drawTools();
    plan?.stop();
    stopStates?.();
    const addCameras = async () => {
      await loadCameraNames();
      const got = await pickDialog({ title: 'Add cameras', primary: 'Add', need: 'Tick at least one camera.', placeholder: 'Search cameras…', empty: 'No camera matches.', label: 'Cameras', many: true,
        items: cameraList().map((c) => ({ id: c.id, name: c.name || c.id, icon: 'cctv' })) });
      if (got?.length && !over) plan.addHere(got.map((c) => ({ id: c.id, name: c.name })));
    };
    const addOther = async (type) => {
      const have = plan.items().things;
      const got = await pickThings(type, new Set(have.filter((t) => t.type === type).map((t) => t.item)), limits.things - have.length, limits.things);
      if (got && !over) plan.addThings(got);
    };
    const addPoint = async () => {
      const got = await pickPoint();
      if (got && !over) plan.addPoint(got);
    };
    const savePosition = () => {
      const field = h('ak-field', { label: 'Name', maxlength: '100', placeholder: 'Vienna' });
      return formDialog({ title: 'Save this position', body: [field], ready: () => setTimeout(() => field.focus?.(), 60),
        primary: { label: 'Save', run: async () => { const text = String(field.value || '').trim(); if (!text) throw new Error('A saved position needs a name.'); if (!over) plan.savePlace(text); } } });
    };
    // The saved positions of another map, for a link that leads to one; read once while the editor is open.
    const positions = new Map();
    const placesOf = (mapId) => {
      if (!positions.has(mapId)) positions.set(mapId, get(`viewitems/maps/${mapId}`).then((r) => r.map.items.places || [], () => { positions.delete(mapId); return []; }));
      return positions.get(mapId);
    };
    // What the plus in the left bar of the map offers.
    const adds = [
      { label: 'Add cameras…', icon: 'cctv', run: addCameras },
      { label: 'Add a link', icon: 'link', run: () => plan.addLink({ id: plan.newId(), name: 'Link', icon: 'link', target: '', x: 0.5, y: 0.5 }) },
      { label: 'Add other item', icon: 'shapes', items: THINGS.map(([type, , many, , glyph]) => ({ label: `${many}…`, icon: glyph, run: () => addOther(type) })) },
      { label: 'Data point…', icon: 'database', run: addPoint },
      { label: 'Save this position…', icon: 'star', run: savePosition },
    ];
    plan = floorPlan({
      map: { ...item, ...more, items: now.items || item.items }, editing: true, limits, adds, placesOf, pictureUrl: pictureOf, cameraName: (cid) => cameraName(cid), state: (cid) => cameraState(cid), learn: learnCamera,
      known: placesInMilestone, knownDevices: devicesInMilestone, changed: (items) => edits.set('items', items), maps: () => (list ? list.map((m) => ({ id: m.id, name: m.name, kind: m.kind })) : null),
    });
    stopStates = watchStates(() => { if (!over) plan.refreshStates(); });
    fill(body, h('div', { class: 'mp-bar' }, name, h('div', { class: 'dash-col' }, h('label', { class: 'ak-fl' }, 'Who sees it'), who), h('span', { class: 'grow' }), tools),
      h('div', { class: 'mp-editor' }, plan.el), edits.bar);
    edits.mark();
  }
  const offList = whenMapsChange(() => { if (!over && plan && item && !edits.dirty()) plan.redraw(); });
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  needMaps();
  read();
  return { dirty: edits.dirty, save: edits.save, update: () => true, stop: () => { over = true; if (shownId === id) shownId = null; renamed = () => {}; forgetEdits = () => {}; offList(); stopStates?.(); plan?.stop(); } };
}
