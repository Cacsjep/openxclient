// Data point overlays under Visuals in the Configuration, for administrators (api\overlays.rs): the value of a data point
// over the live picture of cameras, which the Viewing mode draws (overlaylive.js). Here: the node of the tree, the list as
// cards, the page of one, and new, rename and delete. Who sees one is chosen by Milestone's roles, as for a dashboard.
import { h, fill, icon, toast, byNameOf, matches, findToggle, plural } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset } from './state.js';
import { go } from './nav.js';
import { askName, confirmDialog, menuAt, rowKeys, tag, tags, said } from './ui.js';
import { pickDialog } from './picker.js';
import { pageEdits } from './rules.js';
import { share } from './dashboard.js';
import { asOld } from './xwords.js';
import { mapLookFields } from './xlooks.js';
import { POINT_GONE, kindOf, pickPoint, pointsById, shownName } from './xpoints.js';
import { cameraList, cameraName, loadCameraNames } from './mapdata.js';
import { PLACES, overlayPill } from './overlaylive.js';
import { roleName, seenBy, learnRoles, whoSees } from './viewitems.js';

const CAMERAS = 200; // of one overlay, as the service takes
const placeWord = (place) => PLACES.find(([v]) => v === place)?.[1] || place;
/** An overlay in words: its cameras, its place and when it shows. */
export const overlayWords = (o) => [o.point ? plural(o.cameras.length, 'camera') : 'No data point yet', placeWord(o.place), o.hover ? 'On hover' : 'Always'].join(' · ');

// ---------- the list as last read: read when the tree first shows it and after every change

let list = null;
let error = '';
let asked = 0;
let busy = false;
const listeners = new Set();
onReset(() => { asked++; list = null; error = ''; busy = false; });
export const whenOverlaysChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };

/** Reads the overlays again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadOverlays() {
  const mine = ++asked;
  busy = true;
  try {
    const r = await get('viewitems/overlays');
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
export const needOverlays = () => { if (S.admin && !list && !busy && !error) loadOverlays(); };
/** The overlays as last read, or null before. */
export const overlayList = () => list;

// ---------- the tree

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

export function overlaysNode() {
  const kids = list ? (list.length ? list.map((o) => ({ key: `overlay:${o.id}`, kind: 'overlay', overlay: o, title: o.name, icon: 'database', tip: `${o.name}\nSeen by ${seenBy(o)}` })) : [note('overlays/none', 'No overlays')])
    : [error ? note('overlays/failed', 'Could not read them. Press F5 to try again.', error) : note('overlays/wait', 'Reading…')];
  return { key: 'overlays', kind: 'overlays', title: 'Overlays', icon: 'database', kids };
}

const actions = (o) => [
  { label: 'Rename…', icon: 'edit', run: () => renameOverlay(o) },
  { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteOverlay(o) },
];
/** What the menu of a row offers. */
export const overlayItemActions = (n) => (n.kind === 'overlays' ? [{ label: 'New overlay…', icon: 'plus', run: newOverlay }] : actions(n.overlay));

// ---------- actions

export function newOverlay() {
  return askName('New overlay', '', 'Create', async (name) => {
    const made = await post('viewitems/overlays', { name });
    await loadOverlays();
    go(`overlay:${made.id}`);
  });
}

export function renameOverlay(o) {
  return askName(`Rename “${o.name}”`, o.name, 'Rename', async (name) => {
    if (name === o.name) return;
    await put(`viewitems/overlays/${o.id}`, { name, modified: o.modified });
    await loadOverlays();
    renamed(o.id);
  });
}

export async function deleteOverlay(o) {
  const done = await confirmDialog('It goes from the live pictures. The data point stays. It cannot be brought back.', { title: `Delete overlay “${o.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`viewitems/overlays/${o.id}`); await loadOverlays(); } });
  if (!done) return;
  toast(`Deleted overlay “${o.name}”`, { kind: 'ok' });
  if (shownId === o.id) go('overlays');
}

let shownId = null; // the overlay whose page is open
let renamed = () => {}; // that page reads its overlay again after a rename from the tree

// ---------- the list

export function overlaysPage(main, { chrome }) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search overlays…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, 'Search overlays');
  chrome({ title: 'Overlays', icon: 'database', actions: [find, h('button', { class: 'pill primary', type: 'button', onclick: newOverlay }, 'New overlay')] });
  const box = h('div', { class: 'lc-cards' });
  let chosenId = null;
  const card = (o) => h('button', { class: `lc-card${o.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: o.id } },
    h('span', { class: 'lc-head' }, icon('database', 'go lc-go'), h('span', { class: 'grow' }, h('span', { class: 'title' }, o.name), h('span', { class: 'sub' }, overlayWords(o)))),
    o.roles.length ? tags(...o.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));
  const paint = () => {
    if (!list) { fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); find.hidden = true; return; }
    const rows = list.filter((o) => matches([o.name, seenBy(o)].join(' '), term));
    fill(box, rows.length ? rows.map(card) : h('ak-empty', { heading: list.length ? 'No overlay matches' : 'No overlays yet. One shows the value of a data point on live pictures.' }));
    find.hidden = !list.length;
  };
  const of = (el) => list?.find((o) => o.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => { const o = of(c); if (!o) return; choose(c); menuAt(x, y, actions(o).map((it) => (it.label === 'Delete…' ? { ...it, key: 'Del' } : it)), o.name); };
  box.addEventListener('click', (e) => { const c = e.target.closest('.lc-card'); if (c) go(`overlay:${c.dataset.id}`); });
  rowKeys(box, '.lc-card', { across: true, menu, moved: choose, del: (c) => { const o = of(c); if (o) deleteOverlay(o); } });
  const off = whenOverlaysChange(paint);
  fill(main, box);
  paint();
  loadOverlays(); // whoever opens the list sees it as it is now
  return { update: () => true, stop: off };
}

// ---------- one overlay

const WORDS = { name: 'The name', roles: 'Who sees it', point: 'The data point', cameras: 'Cameras', place: 'Position', hover: 'Shown', style: 'Look' };
/** The keys in one order, as the service answers them: a look changed and changed back is no change. */
const ordered = (style) => Object.fromEntries(Object.entries(style).sort(([a], [b]) => (a < b ? -1 : 1)));

export function overlayPage(main, { chrome, param: id }) {
  const listed = list?.find((o) => o.id === id);
  chrome({ title: listed?.name || 'Overlay', icon: 'database' });
  let item = null;
  let gone = false;
  let over = false;
  let asks = 0;
  let nameField = null;
  let values = null; // the data points by id; null: not read
  let sync = () => {}; // draws anew what depends on the values
  shownId = id;
  const body = h('div', {});
  const now = () => ({ ...item, ...edits.changes });
  const edits = pageEdits({ item: () => item, undo: () => paint(), word: (key) => WORDS[key] || key,
    async write(changes, saved) {
      const r = await put(`viewitems/overlays/${id}`, { ...changes, modified: item.modified });
      saved();
      item = r;
      paint();
      loadOverlays();
    } });
  const read = async () => {
    try {
      const [r] = await Promise.all([get(`viewitems/overlays/${id}`), loadCameraNames()]);
      if (over || !main.isConnected) return;
      learnRoles(r.names);
      item = r.overlay;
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
      const r = await get(`viewitems/overlays/${id}`);
      if (over || mine !== asks || !main.isConnected || !item) return;
      const rest = ({ name, modified, ...others }) => JSON.stringify(others);
      item = { ...item, name: r.overlay.name, ...(rest(item) === rest(r.overlay) ? { modified: r.overlay.modified } : {}) };
      head();
      if (nameField && !('name' in edits.changes)) nameField.value = item.name;
    } catch { /* read again at the next save or open */ }
  };
  const head = () => chrome({ title: item.name, icon: 'database', actions: [h('button', { class: 'pill danger', type: 'button', onclick: () => deleteOverlay(item) }, icon('trash'), 'Delete…')] });
  const pointNow = () => { const of = now().point; return of ? values?.get(String(of).toLowerCase()) : null; };

  function paint() {
    if (gone || !item) return;
    head();
    const name = h('ak-field', { label: 'Name', value: now().name, maxlength: '256' });
    nameField = name;
    name.addEventListener('input', () => edits.set('name', String(name.value || '').trim(), !!String(name.value || '').trim()));
    const who = whoSees(now().name, now().roles, (ids) => edits.set('roles', ids));

    const pointText = h('span', { class: 'grow' });
    const pointButton = h('button', { class: 'pill small', type: 'button', onclick: async () => {
      const got = await pickPoint(String(now().point || '').toLowerCase());
      if (!got || over) return;
      values ||= new Map();
      values.set(got.id, got);
      edits.set('point', got.id);
      looksOf = '';
      sync();
    } }, 'Choose…');
    const looks = h('div', { class: 'ovl-looks' });
    let looksOf = ''; // the kind the fields were drawn for
    const drawLooks = (p) => {
      if (!p || looksOf === kindOf(p)) return;
      looksOf = kindOf(p);
      const style = structuredClone(now().style || {});
      const keep = () => { edits.set('style', ordered(style)); drawPlaces(); };
      const before = JSON.stringify(ordered(style));
      fill(looks, mapLookFields(style, looksOf, keep, { words: true }));
      if (JSON.stringify(ordered(style)) !== before) keep(); // a lamp of an on/off value that is a number now
    };

    const cams = h('div', { class: 'dash-who' });
    const drawCams = () => {
      const ids = now().cameras;
      fill(cams, ids.length ? tags(...ids.slice(0, 12).map((c) => tag('cctv', cameraName(c))), ids.length > 12 ? tag('cctv', `${ids.length - 12} more`) : null) : said('warn', 'None chosen', 'off'));
    };
    async function pickCams() {
      await loadCameraNames();
      const before = now().cameras;
      const known = cameraList();
      const got = await pickDialog({ title: `Cameras of “${now().name}”`, primary: 'Use', placeholder: 'Search cameras…', empty: 'No camera matches.', label: 'Cameras', many: true, picked: new Set(before),
        items: known.map((c) => ({ id: c.id, name: c.name || c.id, icon: 'cctv' })) });
      if (!got || over) return;
      // One this login does not see is not in the picker and stays.
      const next = [...before.filter((c) => !known.some((k) => k.id === c)), ...got.map((c) => c.id)];
      if (next.length > CAMERAS) { toast(`An overlay is on at most ${CAMERAS} cameras.`, { kind: 'bad' }); return; }
      edits.set('cameras', next);
      drawCams();
    }

    const shown = h('ak-seg', { value: now().hover ? 'hover' : 'always', 'aria-label': 'Shown' }, h('option', { value: 'always' }, 'Always'), h('option', { value: 'hover' }, 'On hover'));
    shown.addEventListener('change', (e) => { if (e.target === shown) edits.set('hover', e.detail === 'hover'); });

    const places = h('div', { class: 'ovl-places', role: 'radiogroup', 'aria-label': 'Position' });
    const spots = PLACES.map(([place, word]) => h('button', { class: 'ovl-spot', type: 'button', role: 'radio', 'aria-label': word, 'data-tip': word, dataset: { place }, onclick: () => { edits.set('place', place); drawPlaces(); } }));
    fill(places, icon('cctv'), ...spots);
    // One stop of the Tab key; the arrows go through the places in the order of reading.
    places.addEventListener('keydown', (e) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const next = spots[(spots.findIndex((s) => s.dataset.place === now().place) + step + spots.length) % spots.length];
      next.click();
      next.focus();
    });
    const drawPlaces = () => {
      const { place, style } = now();
      const p = pointNow();
      for (const s of spots) {
        const on = s.dataset.place === place;
        s.setAttribute('aria-checked', String(on));
        s.tabIndex = on ? 0 : -1;
        fill(s, on ? (p ? overlayPill(p, style || {}) : h('span', { class: 'dpo-pill' }, h('span', {}, 'Value'))) : null);
      }
    };

    sync = () => {
      const p = pointNow();
      const of = now().point;
      fill(pointText, !of ? said('warn', 'None chosen', 'off') : p ? shownName(p) : values ? said('warn', POINT_GONE, 'warn') : 'Reading…');
      drawLooks(p);
      drawPlaces();
    };

    const card = (title, ...kids) => h('section', { class: 'set-card' }, h('div', { class: 'set-head' }, h('div', { class: 'cap' }, title)), h('div', { class: 'set-rows' }, ...kids));
    const row = (text, ...ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key ovl-key' }, text), ...ctl);
    fill(body,
      h('div', { class: 'dash-head' }, name, h('div', { class: 'dash-col' }, h('label', { class: 'ak-fl' }, 'Who sees it'), who)),
      h('div', { class: 'ovl-cards' },
        card('What is shown', row('Data point', pointText, pointButton), looks, row('Cameras', cams, h('button', { class: 'pill small', type: 'button', onclick: pickCams }, 'Choose…')), row('Shown', shown)),
        card('Position', places, h('p', { class: 'hint' }, 'Values in one place stand under each other.'))),
      edits.bar);
    drawCams();
    sync();
    edits.mark();
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  read();
  const stopValues = share('points', 5000, (got, why, stale) => { if (over || !got) return; values = stale ? asOld(pointsById(got), stale) : pointsById(got); if (item && !gone) sync(); }, body);
  return { dirty: edits.dirty, save: edits.save, update: () => true, stop: () => { over = true; stopValues(); if (shownId === id) shownId = null; renamed = () => {}; } };
}
