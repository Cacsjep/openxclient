// The stage of a map, for the editor on its page (maps.js) and for the tab of the Viewing mode (mapview.js): the ground, the cameras
// with the colour of their state and their view cone, the links to other maps, data points with their live value, the items of a geographic map that move with a position, zoom, the card that stands over a camera, and in the
// editor the placing, moving and removing of cameras and links, the handles of the cone and the panel of numbers. Two kinds of ground,
// one code: a floor plan (a picture, or a drawing: drawing.js; a place is 0 to 1 across and down it, a range a fraction of its width) and a geographic map
// (MapLibre, geomap.js; a place is x = longitude and y = latitude, a range in metres; cameras that lie close together are gathered
// into a bubble with their number). Both as api\maps.rs keeps them. Areas (mapareas.js, the arithmetic in mapmath.js) are drawn translucent under the
// cameras; in the editor they are drawn by clicking corners or dragging and changed with handles, a click in the Viewing mode on one lists the cameras inside. Names reach the page as text through `h()` only. `stop()` ends the
// observers, the timers and the pointer listeners.
import { h, fill, icon, toast, byNameOf, keep, kept, when, clamp } from './util.js';
import { confirmDialog, formDialog, menuAt } from './ui.js';
import { pickDialog } from './picker.js';
import { mi, camGlyph, cameraKind, linkIcon, CAMERA_KINDS, LINK_ICONS, STATE_WORDS } from './mapicons.js';
import { dragged } from './tree.js';
import { get } from './api.js';
import { share, once } from './dashboard.js';
import { lookBack } from './timebar.js';
import { record, trim, spotAt, pathsOf } from './maptracks.js';
import { asOld } from './xwords.js';
import { POINT_GONE, kindOf, pointsById, valueWords, markOld, oldSays, shownName } from './xpoints.js';
import { colourVar, iconOf, mapLookFields, valueLook } from './xlooks.js';
import { geoSurface } from './geomap.js';
import { drawingGround, keepOwnLayers, layerPanel, metreGuess, ownLayers, readDrawing, usedLayers, DRAWING_ZOOM } from './drawing.js';
import { searchBox } from './mapsearch.js';
import { ITEM_ICONS, MOVER_ICONS, iconField, ioWord, sameKind, thingActions, thingIcon, thingWord } from './mapthings.js';
import { clusterPoints, boundsOf, CLUSTER_ENDS_AT, AREA_COLOURS, AREA_VERTICES_AT_MOST, inArea, camerasIn, areaBounds, areaCentre, niceLength, radiusBetween, placesInRows, sharedAs, positionOf, PLACED } from './mapmath.js';
import { sv, areaNode, draftNode, colourOf, shapeWord, rectCorners, rectBetween, moved, placeRange, radiusMost, radiusUnits } from './mapareas.js';

const SIDE = 1000; // the plan's own width in the units of the overlay
const round = (v, n = 4) => Math.round(v * 10 ** n) / 10 ** n;
const newId = () => { const b = new Uint8Array(4); crypto.getRandomValues(b); return [...b].map((x) => x.toString(16).padStart(2, '0')).join(''); };
const polar = (cx, cy, r, deg) => [cx + r * Math.sin((deg * Math.PI) / 180), cy - r * Math.cos((deg * Math.PI) / 180)];
const kindWord = (k) => CAMERA_KINDS.find(([v]) => v === k)?.[1] || 'Camera';
const defaultAngle = (k) => CAMERA_KINDS.find(([v]) => v === k)?.[2] || 90;
/** A copy to edit; a camera kind or link icon an earlier version stored is read as the one that replaced it. */
const copyOf = (x) => {
  const o = JSON.parse(JSON.stringify(x));
  for (const k of ['cameras', 'links', 'areas', 'things', 'places', 'points', 'movers']) o[k] ||= [];
  for (const c of o.cameras || []) c.kind = cameraKind(c.kind);
  for (const l of o.links || []) l.icon = linkIcon(l.icon);
  return o;
};
export const START_RANGE = 0.15;
/** The view cone a camera gets on a geographic map, in metres. */
export const START_RANGE_GEO = 40;
/** With more saved positions than this their list is a dialog with a search. */
const PLACES_IN_MENU = 15;
/** Pixels across which cameras on a geographic map are gathered. */
const CLUSTER_CELL = 56;
/** Pixels round what is in sight in which items are drawn too: the room of a name, and what the next movement brings. */
const ROUND_SIGHT = 240;
/** A marker of a moving item that has further than this to go on the screen is put there at once, without gliding. */
const GLIDE_AT_MOST = 300;
/** How far back the tail of a moving item reaches, in minutes. */
const TAILS = [[0, 'No tail'], [1, '1 minute'], [5, '5 minutes'], [15, '15 minutes'], [60, '1 hour']];
const MINUTE = 60_000;
/** Live readings further apart than this do not join into a tail: it is read again. They come every second. */
const TAIL_PAUSE = 15_000;
/** The longest stretch of tracks the service reads at once, how long it keeps them, and the fixes asked of a tail and of a window. */
const TRACK_AT_MOST = 24 * 60 * MINUTE;
const TRACKS_KEPT = 30 * TRACK_AT_MOST;
const TAIL_FIXES = 1000;
const WINDOW_FIXES = 2000;
/** With more markers than this the names find their sides when the movement rests, not at every frame. */
const LABELS_AT_ONCE = 300;
const worstOf = (states) => (states.includes('down') ? 'down' : states.includes('warn') ? 'warn' : '');

/**
 * Builds the stage. `map`: { id, name, picture, items: { cameras, links } }; of a geographic map, whose saved positions are the locations
 * of Smart Map (`shared`), also { left } how many are not shown and { unread } why none is. Options:
 *   editing   the editor: markers move, handles show, a drop from the tree places a camera
 *   pictureUrl(map) the address of the picture, or '' for none
 *   cameraName(id) the name of a camera, state(id) 'ok' | 'warn' | 'down', learn(id, name) a camera that was dropped from the tree
 *   changed(items) the editor's items after a change (copies)
 *   known()   the cameras Milestone has a place for, a promise of Map(id -> { id, name, x, y, cone }) (a geographic map)
 *   knownDevices()   the same of microphones, speakers, inputs and outputs: a promise of Map(id -> { id, x, y })
 *   pressCamera(camera, marker) the viewer's press on a camera; follow(link) a press on a link
 *   still(camera) { el, start, destroy } for the card over a camera (started once it has its size), or null
 *   openGrid(ids, area) the viewer's press on "Open as live grid" of an area: the ids of the cameras inside, or none (the button is not shown)
 *   limits { cameras, links, areas, things, places, points, movers } the most of each, as the service gives them (the editor)
 *   choosePoint(now) the editor's choice of a position data point, a promise of it ({ id, fields, ... }) or null
 *   chooseCamera(now) the editor's choice of one camera, a promise of { id, name } or null
 *   adds the entries of the editor's plus, for `menuAt` ([{ label, icon, run }]); the areas to draw come after them
 *   placesOf(mapId) the saved positions of another map [{ id, name }], or a promise of them (the editor)
 *   maps() the maps the editor may link to, [{ id, name, kind }]; null while not read
 *   search { maps() the maps to jump to [{ id, name, kind }] or null, open(id) } the search panel's way to other maps; null: none
 */
export function floorPlan({ map, editing = false, limits = {}, adds = [], pictureUrl = () => '', cameraName = () => 'Camera', state = () => 'ok', learn = () => {}, changed = () => {}, known = async () => new Map(), knownDevices = async () => new Map(), pressCamera = () => {}, follow = () => {}, still = () => null, maps = () => null, placesOf = () => [], search = null, openGrid = null, cardSize = () => 1, choosePoint = async () => null, chooseCamera = async () => null }) {
  const geo = map.kind === 'geo';
  let items = copyOf(map.items || {});
  let aspect = 1000 / 640; // width over height of the picture, once it is known
  let zoom = 1;
  let selected = null; // { type: 'camera' | 'link' | 'area' | 'thing' | 'place' | 'point' | 'mover', id }
  let dead = false;
  let ioStates = new Map(); // the inputs and outputs: id -> 'active' | 'inactive' | 'unavailable'
  let pointValues = null; // the data points: id -> { name, unit, value }; null until they are read
  let pointsRead = 0; // when
  let stopPoints = null; // ends the reading, which there is only while the map shows a data point
  let moverValues = null; // the same of the points of the moving items, read apart and often; in the editor they are in `pointValues`
  let moversRead = 0;
  let stopMovers = null;
  let moversSaid = ''; // what their markers showed at the last reading: one that brings nothing new draws nothing
  const tails = new Map(); // data point id -> the fixes of the way it came lately (maptracks.js)
  let tailsAsked = 0; // which reading of them counts
  let tailsWait = false; // it is under way: live readings add once it is there
  let grown = 0; // when a live reading last added to the tails
  let past = null; // { from, to, span, end, moment } of the time bar; null: live
  let pastTracks = new Map(); // data point id -> the fixes of the window looked back at
  let trackReach = 0; // until when they were read
  let trackKey = ''; // what was asked last
  let trackAsked = 0;
  let atStops = []; // what ends the readings of the values at the moment
  let atMoment = null; // the moment they are of
  let turning = false; // its answers have not all come
  let moversAt = null; // the moment the moving items were last answered for
  let lookedBack = null; // the button "Look back" at work
  let glideFrame = 0;
  let glideUntil = 0;
  let opened = ''; // geo: the view the map opened with while nothing on it had a place yet; the first positions are brought into it
  let cardTimer = 0;
  let card = null;
  let dragging = false;
  let lastDrag = 0;
  const ending = new Set(); // what ends a drag that is under way, for stop()
  let drawTool = null; // the area tool in use: null | 'polygon' | 'rect' | 'circle'
  let draft = null; // the area being drawn: { shape, points, cur }
  let hotId = null; // the area the pointer is over
  let moveFrame = 0;

  const stage = h('div', { class: `mp-stage${editing ? ' editing' : ''}${geo ? ' geo' : ''}`, tabindex: '-1' });
  const wrap = h('div', { class: geo ? 'mp-wrap mp-geo' : 'mp-wrap' });
  const canvas = geo ? wrap : h('div', { class: 'mp-canvas' }); // the plan scrolls in its canvas; the map fills the stage itself
  const drawing = geo ? null : drawingGround(canvas, wrap); // a plan that is a drawing: its ground
  let plan = null; // that drawing, once it is read
  let layers = null; // the list of its layers, while it is open
  let texts = null; // what the search box finds in it
  let own = new Map(); // the Viewing mode: the layers this browser shows other than the administrator set them, by number
  let surface = null; // geo: the ground under the markers (geomap.js)
  let clusterSig = ''; // geo: which cameras the bubbles hold now
  let inBubble = new Set(); // geo: the items that are in a bubble and so not drawn
  const boxes = new Map(); // item id -> its marker, of the items that are drawn: those in and near sight
  const cones = new Map(); // item id -> { sig, g }: the cones that are drawn, and what they were drawn from
  const bubbles = h('div', { class: 'mp-clusters' });
  const scaleEl = h('div', { class: 'mp-scale', 'aria-hidden': 'true' });
  const img = h('img', { class: 'mp-pic', alt: '', draggable: 'false', hidden: true });
  const blank = h('div', { class: 'mp-blank' });
  const overlay = sv('svg', { class: 'mp-svg', 'aria-hidden': 'true' });
  const areaLayer = sv('g');
  const trackLayer = sv('g'); // the ways the moving items came, under the cones and the markers
  const coneLayer = sv('g');
  const draftLayer = sv('g');
  const handleLayer = sv('g');
  overlay.append(areaLayer, trackLayer, coneLayer, draftLayer, handleLayer);
  const markers = h('div', { class: 'mp-markers', hidden: geo }); // of a geographic map: shown by the first layout, without which no marker has a place
  if (geo) {
    // A map that is moved takes its markers with it at once: a glide is only for a position that changed.
    surface = geoSurface({ moved: () => { for (const b of markers.querySelectorAll('.glide')) b.classList.remove('glide'); layout(); }, based: () => { baseBtn.hidden = surface.baseMaps().items.length < 2; } });
    wrap.append(surface.el, overlay, bubbles, markers);
    surface.wheelOver(wrap);
  } else wrap.append(blank, img, drawing.el, overlay, markers);
  if (!geo) canvas.append(wrap);
  markers.addEventListener('transitionend', (e) => { if (e.target.classList.contains('glide')) queueLabels(); }); // the names find their sides again where it arrived
  const rcol = h('div', { class: 'mp-rcol' });
  const hint = h('div', { class: 'mp-panel mp-hint', hidden: true });
  const toolsEl = h('div', { class: 'mp-panel mp-tools', role: 'toolbar', 'aria-label': 'Plan tools', 'aria-orientation': 'vertical' });
  rcol.append(hint);
  stage.append(canvas, toolsEl, rcol);
  if (geo) stage.append(h('div', { class: 'mp-foot' }, scaleEl, surface.attribution), surface.notice);
  else stage.append(h('div', { class: 'mp-foot' }, scaleEl));

  // ---------- size and zoom

  let fitBtn = { disabled: false }; // the button of the left bar, once it is made
  // The default view of a plan (`items.view`, none is the whole plan): how it opens, and what the button of the zoom goes back to.
  let atHome = !geo; // it has that view now, and keeps it when its room changes
  /** How far a plan is scrolled with the place (x, y) at the middle, as far as it can be. */
  const scrollTo = ({ x, y }) => [
    clamp(x * wrap.offsetWidth - canvas.clientWidth / 2 + wrap.offsetLeft, 0, Math.max(0, canvas.scrollWidth - canvas.clientWidth)),
    clamp(y * wrap.offsetHeight - canvas.clientHeight / 2 + wrap.offsetTop, 0, Math.max(0, canvas.scrollHeight - canvas.clientHeight))];
  function homeSync() {
    if (geo) return;
    atHome = Math.abs(zoom - (items.view?.zoom ?? 1)) < 0.006; // a saved zoom has two decimals
    if (atHome && items.view && zoom > 1) { const [l, t] = scrollTo(items.view); atHome = Math.abs(l - canvas.scrollLeft) < 3 && Math.abs(t - canvas.scrollTop) < 3; }
    fitBtn.disabled = atHome;
  }
  function goHome() { look(items.view || { x: 0.5, y: 0.5, zoom: 1 }); atHome = true; }
  const size = () => {
    if (!stage.clientWidth) return;
    if (geo) { surface.resize(); layout(); return; }
    // The plan has the room the canvas has (with its scroll bars, which come and go with the zoom): beside the tools, under the search row, and beside the column of the panel when there is one.
    const base = Math.max(1, Math.min(canvas.offsetWidth - 72, (canvas.offsetHeight - 64) * aspect));
    wrap.style.width = `${Math.round(base * zoom)}px`;
    wrap.style.aspectRatio = String(aspect);
    overlay.setAttribute('viewBox', `0 0 ${SIDE} ${SIDE / aspect}`);
    canvas.classList.toggle('pan', zoom > 1); // at the fitted size (and smaller) nothing scrolls
    placeMarkers();
    drawCones();
    drawing.sync();
    drawScale();
    queueLabels();
    homeSync();
  };
  /** How many metres a drawing is wide: 0 while its scale is not set (`items.metre`, the metres in one of its units). */
  const metresAcross = () => (plan && items.metre ? plan.width * items.metre : 0);
  function drawScale() {
    const across = metresAcross();
    const sc = across ? niceLength(across / wrap.offsetWidth) : null;
    scaleEl.replaceChildren(...(sc ? [h('i', { style: `width:${Math.round(sc.pixels)}px` }), sc.text] : []));
  }

  // ---------- names that would be cut at the edge

  let labelFrame = 0;
  /**
   * Where the names stand: on the side chosen for the item, else the opposite one, and where none was chosen on any side that is
   * free (right, left, below, above). A name that would lie on a marker or another name everywhere is kept back until the item is
   * rested on (`crowded`); the one of the chosen item always shows. One above or below slides back in at the edge of the ground.
   */
  function fitLabels() {
    labelFrame = 0;
    if (dead) return;
    const room = (geo ? stage : canvas).getBoundingClientRect();
    // What is taken, by squares of the screen, so that a name asks only what lies near to it.
    const squares = new Map();
    const over = (b) => { const keys = []; for (let x = Math.floor(b.l / 64); x <= Math.floor(b.r / 64); x++) for (let y = Math.floor(b.t / 64); y <= Math.floor(b.b / 64); y++) keys.push(`${x}:${y}`); return keys; };
    const take = (b) => { for (const k of over(b)) { if (squares.has(k)) squares.get(k).push(b); else squares.set(k, [b]); } };
    const offs = new Map(); // the distance of a name from its marker is the kind's and the state's
    const offOf = (n) => { const of = n.parentElement.className; if (!offs.has(of)) offs.set(of, parseFloat(getComputedStyle(n).getPropertyValue('--off')) || 6); return offs.get(of); };
    const names = [];
    for (const n of markers.querySelectorAll('.mp-lbl')) {
      const m = n.parentElement.getBoundingClientRect();
      if (!m.width || m.right < room.left || m.left > room.right || m.bottom < room.top || m.top > room.bottom) continue;
      const r = n.getBoundingClientRect();
      const own = { l: m.left - 2, t: m.top - 2, r: m.right + 2, b: m.bottom + 2 };
      take(own);
      names.push({ n, m, own, w: r.width, h: r.height, off: offOf(n), sel: n.parentElement.matches('.sel, .selcam') });
    }
    for (const b of markers.querySelectorAll('.mp-pt')) { const r = b.getBoundingClientRect(); take({ l: r.left - 2, t: r.top - 2, r: r.right + 2, b: r.bottom + 2 }); } // no name moves over a data point
    for (const b of bubbles.querySelectorAll('.mp-cl')) { const r = b.getBoundingClientRect(); take({ l: r.left - 4, t: r.top - 4, r: r.right + 4, b: r.bottom + 4 }); }
    names.sort((a, b) => b.sel - a.sel);
    const pad = 6;
    const other = { right: 'left', left: 'right', top: 'bottom', bottom: 'top' };
    const done = names.map(({ n, m, own, w, h: tall, off, sel }) => {
      const at = (side) => {
        const flat = side === 'left' || side === 'right';
        let x = side === 'right' ? m.right + off : side === 'left' ? m.left - off - w : (m.left + m.right - w) / 2;
        const y = side === 'top' ? m.top - off - tall : side === 'bottom' ? m.bottom + off : (m.top + m.bottom - tall) / 2;
        const dx = flat ? 0 : x < room.left + pad ? room.left + pad - x : x + w > room.right - pad ? room.right - pad - x - w : 0;
        x += dx;
        const inside = x >= room.left + pad - 1 && x + w <= room.right - pad + 1 && y >= room.top + pad && y + tall <= room.bottom - pad;
        return { side, dx, inside, l: x, t: y, r: x + w, b: y + tall };
      };
      const first = n.dataset.side;
      const ways = (first === 'right' ? ['right', 'left', 'bottom', 'top'] : [first, other[first]]).map(at);
      const free = ways.find((p) => p.inside && !over(p).some((k) => squares.get(k)?.some((t) => t !== own && p.l < t.r && p.r > t.l && p.t < t.b && p.b > t.t)));
      const way = free || ways.find((p) => p.inside) || ways[0];
      if (free || sel) take(way);
      return { n, way, crowded: !free && !sel };
    });
    for (const { n, way, crowded } of done) {
      setSide(n, way.side);
      n.classList.toggle('crowded', crowded);
      if (way.dx) n.style.setProperty('--sh', `${Math.round(way.dx)}px`); else n.style.removeProperty('--sh');
    }
  }
  const setSide = (n, side) => { for (const s of ['top', 'left', 'bottom']) n.classList.toggle(s, s === side); };
  /** The name of an item beside its marker, on the side chosen for it (right when none is). */
  const nameEl = (item, text, ...more) => h('span', { class: `mp-lbl ${item.label || ''}`, dataset: { side: item.label || 'right' } }, text, ...more);
  let labelTimer = 0;
  const queueLabels = () => {
    clearTimeout(labelTimer);
    if (boxes.size > LABELS_AT_ONCE) labelTimer = setTimeout(() => { if (!labelFrame) labelFrame = requestAnimationFrame(fitLabels); }, 150);
    else if (!labelFrame) labelFrame = requestAnimationFrame(fitLabels);
  };
  let sightFrame = 0;
  if (!geo) canvas.addEventListener('scroll', () => {
    if (!sightFrame) sightFrame = requestAnimationFrame(() => { sightFrame = 0; if (!dead) { placeMarkers(); drawCones(); queueLabels(); } });
    drawing.sync();
    homeSync();
  }, { passive: true });
  const watch = new ResizeObserver(() => { const keep = atHome && !geo && items.view; size(); if (keep) goHome(); });
  watch.observe(stage);
  if (!geo) watch.observe(canvas);
  // The column on the right (the panel of the chosen item, the live picture) takes its room from the plan instead of lying over it.
  const sideSync = () => stage.classList.toggle('side', !geo && !!rcol.querySelector(':scope > :not([hidden])'));
  const sideWatch = new MutationObserver(sideSync);
  sideWatch.observe(rcol, { childList: true, attributes: true, attributeFilter: ['hidden'], subtree: true });
  const zoomMost = () => (map.drawing ? DRAWING_ZOOM : 4); // a picture has no more to show
  /** Zooms; a plan keeps what is at `at` (a pointer), or at the middle of what is in sight, where it is. */
  const setZoom = (z, at = null) => {
    start = null;
    const room = canvas.getBoundingClientRect();
    const px = at ? at.clientX : room.left + canvas.clientWidth / 2;
    const py = at ? at.clientY : room.top + canvas.clientHeight / 2;
    const was = wrap.getBoundingClientRect();
    zoom = clamp(z, 0.5, zoomMost());
    size();
    const now = wrap.getBoundingClientRect();
    canvas.scrollLeft += now.left + ((px - was.left) / (was.width || 1)) * now.width - px;
    canvas.scrollTop += now.top + ((py - was.top) / (was.height || 1)) * now.height - py;
  };
  let shaped = true; // a plan: the shape of its picture is known
  let start = null; // the place asked for before that, shown again once it is known unless the user has moved by then
  if (!geo) for (const type of ['pointerdown', 'wheel', 'keydown']) stage.addEventListener(type, () => { start = null; }, { capture: true, passive: true });
  /** Shows a place at the middle, with a zoom: where a link to this map begins (a plan: 0 to 1 and a factor; a map: longitude, latitude, zoom). */
  const look = ({ x, y, zoom: z } = {}) => {
    if (geo) { surface.ready.then(() => { if (!dead) surface.look({ x, y, zoom: z }); }); return; }
    start = shaped ? null : { x, y, zoom: z };
    if (Number.isFinite(z)) zoom = clamp(z, 0.5, zoomMost());
    size();
    if (Number.isFinite(x) && Number.isFinite(y)) {
      requestAnimationFrame(() => { [canvas.scrollLeft, canvas.scrollTop] = scrollTo({ x, y }); homeSync(); });
    }
  };

  const setPicture = (another = false) => {
    if (geo) return;
    const url = pictureUrl(map);
    img.hidden = !url || !!map.drawing;
    const before = plan;
    plan = null;
    drawing.set(null);
    planChanged();
    blank.hidden = !!url;
    blank.replaceChildren(...(url ? [] : [h('span', {}, editing ? 'Nothing here yet. Choose a picture or a DXF drawing.' : 'This plan has no picture.')]));
    shaped = !url;
    if (!url) { aspect = 1000 / 640; size(); return; }
    img.onload = () => { if (dead) return; if (img.naturalWidth && img.naturalHeight) aspect = img.naturalWidth / img.naturalHeight; shaped = true; if (start) look(start); else size(); };
    const failed = () => { if (dead) return; start = null; img.hidden = true; blank.hidden = false; blank.replaceChildren(h('span', {}, `The ${map.drawing ? 'drawing' : 'picture'} could not be loaded.`)); };
    img.onerror = failed;
    if (!map.drawing) { img.src = url; return; }
    const of = map.picture;
    readDrawing(url).then((read) => {
      if (dead || map.picture !== of) return;
      plan = read;
      aspect = read.w / read.h;
      shaped = true;
      drawing.set(read);
      own = editing ? new Map() : ownLayers(of);
      planChanged();
      // The scale stays with another version or another part of the same drawing; whether it is one nobody can say but the administrator.
      if (another && items.metre && before?.unit !== read.unit) toast('The scale is that of the drawing before. Check it.', { kind: 'warn' });
      if (start) look(start); else size();
    }).catch(() => { if (map.picture === of) failed(); });
  };

  // ---------- cones and handles

  const cameraOf = (id) => items.cameras.find((c) => c.id === id);
  const linkOf = (id) => items.links.find((l) => l.id === id);
  const areaOf = (id) => items.areas.find((a) => a.id === id);
  const LISTS = { camera: 'cameras', link: 'links', area: 'areas', thing: 'things', place: 'places', point: 'points', mover: 'movers' };
  const itemOf = (of) => (of ? items[LISTS[of.type]].find((x) => x.id === of.id) || null : null);
  const selArea = () => (selected?.type === 'area' ? areaOf(selected.id) : null);
  const selCamera = () => (selected?.type === 'camera' ? cameraOf(selected.id) : null);
  const at = (c) => (geo ? surface.project(c.x, c.y) : [c.x * SIDE, (c.y * SIDE) / aspect]);
  /** How far a view cone reaches, in the units of the overlay (pixels on a map). */
  const reach = (c) => (geo ? c.cone.range / surface.metresPerPixel(c.y) : c.cone.range * SIDE);
  /** Whether the cone of a camera reaches out of its marker, so that its handles can be taken: on a geographic map only from near. */
  const coneInReach = (c) => !geo || (surface.isReady() && reach(c) >= 24);
  /** The pixel a pointer is at, in the units of the overlay. */
  const toUnits = (m) => {
    const box = overlay.getBoundingClientRect();
    return geo ? [m.clientX - box.left, m.clientY - box.top] : [((m.clientX - box.left) / box.width) * SIDE, ((m.clientY - box.top) / box.height) * (SIDE / aspect)];
  };
  const rd = (v) => round(v, geo ? 6 : 4);

  const coneEl = (c, sel, cx, cy, r) => {
    // Two copies of one shape: the outline in the colour of the ground under the cone (so it shows on any picture or map) and the cone itself.
    const g = sv('g', { class: `mp-cone ${state(c.camera)}${sel ? ' sel' : ''}` });
    const shape = (cls) => {
      if (c.cone.angle >= 360) return sv('circle', { class: cls, cx, cy, r });
      const d0 = (c.cone.dir || 0) - c.cone.angle / 2;
      const d1 = (c.cone.dir || 0) + c.cone.angle / 2;
      const [x0, y0] = polar(cx, cy, r, d0);
      const [x1, y1] = polar(cx, cy, r, d1);
      return sv('path', { class: cls, d: `M${cx} ${cy}L${x0} ${y0}A${r} ${r} 0 ${c.cone.angle > 180 ? 1 : 0} 1 ${x1} ${y1}Z` });
    };
    g.append(shape('mp-ce'), shape('mp-cb'));
    return g;
  };

  /** The handles of the chosen camera: range at the middle of the arc, width at its end, a stick beyond it that turns (no stick at 360). */
  function handlesEl(c) {
    const g = sv('g', { class: 'mp-hands' });
    const k = geo ? 1 : SIDE / (wrap.offsetWidth || 700);
    const [cx, cy] = at(c);
    const r = Math.max(reach(c), geo ? 12 : 0);
    const full = c.cone.angle >= 360;
    const dir = c.cone.dir || 0;
    const make = (which, p, label, cursor) => {
      const e = sv('circle', { class: `mp-hand ${which}`, cx: p[0], cy: p[1], r: 6.5 * k, role: 'img', 'aria-label': label });
      e.style.cursor = cursor;
      e.addEventListener('pointerdown', (ev) => {
        if (ev.button !== 0) return;
        ev.preventDefault();
        ev.stopPropagation();
        dragging = coneHeld = true;
        // The handles are drawn again at every move, so the listeners are the window's, not the handle's.
        const move = (m) => {
          const [px, py] = toUnits(m);
          const vx = px - cx;
          const vy = py - cy;
          const dist = Math.hypot(vx, vy);
          const a = (Math.atan2(vx, -vy) * 180) / Math.PI;
          if (which === 'rng') c.cone.range = geo ? Math.round(clamp(dist * surface.metresPerPixel(c.y), 1, 10000)) : round(clamp(dist / SIDE, 0.01, 1), 3);
          else if (which === 'rot') c.cone.dir = Math.round((a + 360) % 360);
          else {
            const wide = clamp(Math.round(2 * Math.abs(((a - (c.cone.dir || 0) + 540) % 360) - 180)), 5, 360);
            c.cone.angle = wide > 350 ? 360 : wide; // the last bit closes the circle, which nobody meets exactly by hand
          }
          drawCones();
          if (which === 'rng' && metresAcross()) setHint();
        };
        const up = () => { window.removeEventListener('pointermove', move); window.removeEventListener('pointerup', up); window.removeEventListener('pointercancel', up); dragging = coneHeld = false; lastDrag = performance.now(); ending.delete(up); if (!dead) { drawCones(); tell(); } };
        window.addEventListener('pointermove', move);
        window.addEventListener('pointerup', up);
        window.addEventListener('pointercancel', up);
        ending.add(up);
      });
      return e;
    };
    if (!full) {
      const [a, b] = polar(cx, cy, r, dir);
      const [a2, b2] = polar(cx, cy, r + 26 * k, dir);
      g.append(sv('line', { class: 'mp-stick', x1: a, y1: b, x2: a2, y2: b2 }));
    }
    g.append(make('rng', polar(cx, cy, r, dir), 'Lengthen the view range', 'ew-resize'));
    g.append(make('wid', polar(cx, cy, r, dir + c.cone.angle / 2), 'Widen the view angle', 'nesw-resize'));
    if (!full) g.append(make('rot', polar(cx, cy, r + 26 * k, dir), 'Rotate the view direction', 'grab'));
    return g;
  }

  let coneHeld = false; // a handle is being dragged: it stays while the cone is made short
  let coneNear = false; // whether the handles of the chosen cone can be taken: the hint goes by it
  function drawCones() {
    drawAreas();
    handleLayer.replaceChildren();
    const ready = !geo || surface.isReady();
    const chosen = selCamera();
    const sight = ready ? inSight() : null;
    const still = new Set();
    for (const c of sight ? items.cameras : []) {
      if (!c.cone || inBubble.has(c.id)) continue;
      const [cx, cy] = at(c);
      const r = reach(c);
      if ((geo && r < 3) || !sight(cx, cy, r)) continue; // too small to see, or beyond the edge
      const sel = editing && chosen === c;
      still.add(c.id);
      // One that is as it was drawn stays: on a plan that is every cone but the one that is changed.
      const sig = `${cx} ${cy} ${r} ${c.cone.angle} ${c.cone.dir || 0} ${state(c.camera)} ${sel}`;
      const was = cones.get(c.id);
      if (was?.sig === sig) continue;
      const g = coneEl(c, sel, cx, cy, r);
      if (was) was.g.replaceWith(g); else coneLayer.append(g);
      cones.set(c.id, { sig, g });
    }
    for (const [id, { g }] of cones) if (!still.has(id)) { g.remove(); cones.delete(id); }
    const near = !!chosen?.cone && ready && coneInReach(chosen);
    if (editing && chosen?.cone && ready && (near || coneHeld)) handleLayer.append(handlesEl(chosen));
    if (near !== coneNear) { coneNear = near; setHint(); }
    const area = selArea();
    if (editing && area && !drawTool && ready) handleLayer.append(areaHandles(area));
  }
  const tell = () => changed(copyOf(items));

  // ---------- markers

  const cameraLabel = (c) => `${cameraName(c.camera)}, ${kindWord(c.kind)}, ${STATE_WORDS[state(c.camera)]}`;
  /** Puts a marker where its item is: a share of the picture, or a pixel of the map now. */
  const put = (el, item, pixel = null) => {
    if (geo) {
      if (!surface.isReady()) return;
      const [px, py] = pixel || surface.project(item.x, item.y);
      el.style.left = `${px}px`;
      el.style.top = `${py}px`;
    } else { el.style.left = `${item.x * 100}%`; el.style.top = `${item.y * 100}%`; }
  };

  /** What is in a camera marker: the kind's drawing and the name. How the camera is says the ring, by its colour and its shape. */
  const markerParts = (c) => [mi(c.icon || camGlyph(c.kind, 'unknown')), nameEl(c, cameraName(c.camera))];

  function cameraMarker(c) {
    const st = state(c.camera);
    const b = h('button', { type: 'button', class: `mp-cam ${st}${selected?.id === c.id ? ' selcam' : ''}`, dataset: { id: c.id }, 'aria-label': cameraLabel(c) }, ...markerParts(c));
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, c);
    bindHover(b, () => showCard(b, c));
    b.addEventListener('click', (ev) => {
      if (performance.now() - lastDrag < 250) return;
      hideCard();
      if (editing && drawTool) drawClick(ev); // an area is being drawn: the marker is only a place on the picture
      else if (editing) choose({ type: 'camera', id: c.id });
      else pressCamera(c, b);
    });
    if (editing) bindMove(box, b, c, 'camera');
    return box;
  }

  /** Whether a link leads to a map that is not there (the editor). */
  const brokenLink = (l, list) => !l.to && !!list && !list.some((m) => m.id === l.target);
  function linkMarker(l) {
    const broken = editing ? brokenLink(l, maps()) : !!l.gone;
    const denied = !editing && !l.to && l.open === false && !l.gone;
    const st = broken ? 'broken' : denied ? 'denied' : '';
    const label = denied ? 'No access' : l.name;
    const b = h('button', { type: 'button', class: `mp-lk ${st}${selected?.id === l.id ? ' sel' : ''}`, dataset: { id: l.id },
      'aria-label': denied ? `${l.name}, no access` : broken ? `${l.name}: this map is gone` : editing ? `Link ${l.name}` : `Open ${l.name}` },
    h('span', { class: 'mp-ico' }, mi(broken ? 'link-off' : denied ? 'lock' : linkIcon(l.icon))),
    nameEl(l, label, broken ? h('small', {}, 'This map is gone.') : null));
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, l);
    b.addEventListener('click', (ev) => {
      if (performance.now() - lastDrag < 250) return;
      if (editing && drawTool) drawClick(ev);
      else if (editing) choose({ type: 'link', id: l.id });
      else follow(l);
    });
    if (editing) bindMove(box, b, l, 'link');
    return box;
  }

  /** Another item: a link's shape in a colour of its own; an input or output that is active shows it. */
  function thingMarker(t) {
    const io = ioStates.get(t.item);
    const says = [thingWord(t), ioWord(io)].filter(Boolean).join(', ');
    const b = h('button', { type: 'button', class: `mp-lk mp-th ${io || ''}${selected?.id === t.id ? ' sel' : ''}`, dataset: { id: t.id }, title: says, 'aria-label': `${t.name}, ${says}` },
      h('span', { class: 'mp-ico' }, mi(thingIcon(t))), nameEl(t, t.name));
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, t);
    b.addEventListener('click', (ev) => {
      if (performance.now() - lastDrag < 250) return;
      if (editing && drawTool) { drawClick(ev); return; }
      if (editing) { choose({ type: 'thing', id: t.id }); return; }
      const acts = thingActions(t);
      if (!acts.length) return;
      const r = b.getBoundingClientRect();
      menuAt(r.left, r.bottom + 6, acts, t.name);
    });
    if (editing) bindMove(box, b, t, 'thing');
    return box;
  }

  // ---------- data points: a pill with the value (an icon before it, the name after it), or for on/off a lamp or an icon; values read every 5 s in sight

  const pointOf = (i) => pointValues?.get(String(i.point).toLowerCase());
  function paintPoint(b, i) {
    const p = pointOf(i);
    const lost = !!pointValues && !p;
    const said = p ? [shownName(p), valueWords(p), oldSays(p)].filter(Boolean).join(', ') : lost ? POINT_GONE : 'Data point';
    // A lamp or icon only for on/off; before the first reading it is drawn as neither on nor off.
    const sym = (i.look === 'lamp' || i.look === 'icon') && !lost && (!p || kindOf(p) === 'switch') ? i.look : '';
    const sig = JSON.stringify([said, sym, i.onColour, i.offColour, i.icon, i.hideName, i.look, i.least, i.most, i.ranges, p?.value]);
    if (b.dataset.sig === sig) return;
    b.dataset.sig = sig;
    b.setAttribute('aria-label', said);
    b.classList.toggle('gone', lost);
    b.classList.toggle('sym', !!sym);
    b.classList.toggle('off', !!sym && !p?.value);
    b.classList.toggle('unknown', p?.state === 'unknown'); // nothing is known of it at the moment looked back at
    markOld(b, p || {});
    const { colour, bar } = p && !sym ? valueLook(i, p) : { colour: '', bar: null };
    b.classList.toggle('ranged', !!colour);
    b.classList.toggle('barred', !!bar);
    b.style.setProperty('--lc', colour || colourVar(!p || p.state === 'waiting' || p.state === 'unknown' ? 'grey' : p.value ? i.onColour || 'green' : i.offColour || 'grey'));
    if (sym) b.replaceChildren(sym === 'icon' ? mi(iconOf(i.icon), 'mp-pico') : h('i', { class: 'mp-lamp' }), ...(i.hideName ? [] : [nameEl({}, shownName(p) || 'Data point')]));
    else {
      const words = p ? [h('b', {}, valueWords(p), bar), ...(i.hideName ? [] : [h('span', {}, shownName(p))])] : [h('span', {}, lost ? POINT_GONE : '…')];
      b.replaceChildren(...(i.icon ? [mi(iconOf(i.icon), 'mp-pbi')] : []), ...words);
    }
  }
  function pointMarker(i) {
    const b = h('button', { type: 'button', class: `mp-pt${selected?.id === i.id ? ' sel' : ''}`, dataset: { id: i.id } });
    paintPoint(b, i);
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, i);
    if (!editing) bindHover(b, () => showPointCard(b, i));
    b.addEventListener('click', (ev) => {
      if (performance.now() - lastDrag < 250) return;
      if (editing && drawTool) drawClick(ev);
      else if (editing) choose({ type: 'point', id: i.id });
      else showPointCard(b, i); // a press does nothing more than resting on it
    });
    if (editing) bindMove(box, b, i, 'point');
    return box;
  }
  function takePoints(got, why, stale) {
    if (dead || !got) return; // refused before the first reading: the pills stay as they are
    pointValues = stale ? asOld(pointsById(got), stale) : pointsById(got);
    pointsRead = stale ? stale.since : Date.now();
    for (const i of items.points) { const b = boxes.get(i.id)?.firstElementChild; if (b) paintPoint(b, i); }
    if (selected?.type === 'point') panel?.sync();
    if (editing) { grow(); moversChanged(); drawTracks(); }
    card?.sync?.();
    queueLabels();
  }
  /** Reads the values while there is a data point on the map. The editor reads the list: one just added is not in the saved map. */
  function watchPoints() {
    if (past) return; // what is looked back at is read for its moment (readThen)
    const wanted = items.points.length || (editing && items.movers.length);
    if (wanted && !stopPoints) stopPoints = share(editing ? 'points' : `viewing/maps/${encodeURIComponent(map.id)}/points`, 5000, takePoints, stage);
    else if (!wanted && stopPoints) { stopPoints(); stopPoints = null; }
    // What a moving item stands on is asked every second, and only here: the editor takes it from its list.
    if (!editing && items.movers.length && !stopMovers) stopMovers = share(`viewing/maps/${encodeURIComponent(map.id)}/points?moving`, 1000, takeMovers, stage);
  }

  // ---------- moving items: a round badge where a position data point says; without a value there is no marker

  const moverValuesNow = () => (editing ? pointValues : moverValues);
  const moverPoint = (i) => moverValuesNow()?.get(String(i.point).toLowerCase());
  /** Where a moving item stands: where its data point says, or, looked back at, where its track says it was at the moment. */
  const spotOf = (i) => {
    const p = moverPoint(i);
    if (!past) return positionOf(p);
    const onTrack = () => spotAt(pastTracks.get(String(i.point).toLowerCase()), past.moment);
    // What was read of this moment is exact; a track of a long window holds only some of its positions.
    if (moversAt === past.moment) return p?.state === 'unknown' ? null : positionOf(p) || onTrack();
    return onTrack() || positionOf(p); // a drag goes along the track without a reading
  };
  /** The moving items that have a position, each with it as `x` and `y`, as the other items have theirs. */
  const moving = () => items.movers.flatMap((i) => { const s = spotOf(i); return s ? [{ ...i, ...s }] : []; });

  function paintMover(b, i) {
    const p = moverPoint(i);
    const name = shownName(p);
    b.setAttribute('aria-label', [name, oldSays(p)].filter(Boolean).join(', '));
    markOld(b, p || {});
    const n = b.querySelector('.mp-lbl');
    if (n && n.textContent !== name) n.textContent = name;
  }
  function moverMarker(i) {
    const b = h('button', { type: 'button', class: `mp-lk mp-th mp-mv${selected?.id === i.id ? ' sel' : ''}`, dataset: { id: i.id } },
      h('span', { class: 'mp-ico' }, mi(i.icon || 'pin')), i.hideName ? null : nameEl(i, ''));
    paintMover(b, i);
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, i);
    const rest = () => (i.camera ? showCard(b, i) : showPointCard(b, i, moverPoint, () => moversRead, moverValuesNow));
    if (!editing) bindHover(b, rest);
    b.addEventListener('click', (ev) => {
      if (performance.now() - lastDrag < 250) return;
      hideCard();
      if (editing && drawTool) drawClick(ev);
      else if (editing) choose({ type: 'mover', id: i.id });
      else if (i.camera) pressCamera(i, b);
      else rest();
    });
    // Its place is the data point's, so there is nothing to drag; Delete takes it off as it does the others.
    if (editing) b.addEventListener('keydown', (e) => { if (e.key === 'Delete' && !drawTool) { e.preventDefault(); e.stopPropagation(); choose({ type: 'mover', id: i.id }); remove(); } });
    return box;
  }
  /** After a reading: a marker with another place glides there, unless that is far on the screen; one with a first or a lost position comes or goes. */
  function moversChanged() {
    if (!items.movers.length) return;
    if (selected?.type === 'mover') panel?.sync();
    const said = JSON.stringify(items.movers.map((i) => { const p = moverPoint(i); return [i.id, spotOf(i), shownName(p), oldSays(p)]; }));
    if (said === moversSaid) return;
    moversSaid = said;
    for (const i of items.movers) {
      const box = boxes.get(i.id);
      const s = box && spotOf(i);
      if (!s) continue;
      const [px, py] = surface.project(s.x, s.y);
      const far = Math.hypot(px - parseFloat(box.style.left), py - parseFloat(box.style.top));
      if (far > 0.5) box.classList.toggle('glide', !past && far <= GLIDE_AT_MOST); // a moment that jumps is no movement
      if (far > 0.5 && box.classList.contains('glide')) glideUntil = performance.now() + 1100;
      paintMover(box.firstElementChild, i);
    }
    layout();
    followGlide();
    if (opened && surface.isReady() && moving().length) {
      if (JSON.stringify(viewNow()) === opened) fitAll(false); // not after the user went somewhere else
      opened = '';
    }
  }
  function takeMovers(got, why, stale) {
    if (dead || !got) return;
    moverValues = stale ? asOld(pointsById(got), stale) : pointsById(got);
    moversRead = stale ? stale.since : Date.now();
    grow();
    moversChanged();
    drawTracks(); // a tail gets shorter also where nothing moved
    card?.sync?.();
  }

  // ---------- the ways the moving items came: a tail behind each while live, the track of the window while looked back

  const readTracks = (from, to, fixes) => get(`viewing/maps/${encodeURIComponent(map.id)}/tracks?from=${from}&to=${to}&points=${fixes}`)
    .then((r) => new Map(Object.entries(r.tracks || {}).map(([id, fixes]) => [id.toLowerCase(), fixes])));

  /** The tails as they are so far, read once; without an answer they grow from now. The editor reads the longest: any may be chosen. */
  function readTails() {
    const minutes = !items.movers.length ? 0 : editing ? TAILS[TAILS.length - 1][0] : Math.max(...items.movers.map((i) => i.tail || 0));
    const mine = ++tailsAsked;
    tails.clear();
    grown = 0;
    tailsWait = !!minutes;
    if (!minutes) return;
    const now = Date.now();
    readTracks(now - minutes * MINUTE, now, TAIL_FIXES).then((read) => {
      if (dead || mine !== tailsAsked) return;
      for (const [id, fixes] of read) tails.set(id, fixes);
      tailsWait = false;
      grow();
      drawTracks();
    }, () => { if (mine === tailsAsked) tailsWait = false; });
  }

  /** A live reading adds where each moving item is now, and what is older than the longest tail falls off. */
  function grow() {
    if (past || tailsWait) return;
    const now = Date.now();
    // Readings rest while the tab is hidden and after a refusal: which way an item went meanwhile the service knows.
    if (grown && now - grown > TAIL_PAUSE) { readTails(); return; }
    grown = now;
    for (const i of items.movers) {
      const id = String(i.point).toLowerCase();
      const p = moverPoint(i);
      if (!p) continue;
      if (!tails.has(id)) tails.set(id, []);
      record(tails.get(id), p.state === 'old' ? null : positionOf(p), now);
      trim(tails.get(id), now - TAILS[TAILS.length - 1][0] * MINUTE);
    }
  }

  function drawTracks() {
    if (!geo || dead || !surface.isReady()) return;
    const pixel = (f) => surface.project(f[2], f[1]);
    const now = Date.now();
    const drawn = [];
    for (const i of items.movers) {
      const fixes = (past ? pastTracks : tails).get(String(i.point).toLowerCase());
      if (!fixes?.length) continue;
      let paths;
      if (past) paths = pathsOf(fixes, pixel, (a, b) => (b < past.from || a > past.to ? null : b <= past.moment ? 'done' : 'ahead'));
      else {
        const long = (i.tail || 0) * MINUTE;
        const spot = long && spotOf(i);
        if (!spot) continue;
        const box = boxes.get(i.id);
        const head = box?.classList.contains('glide') ? [parseFloat(getComputedStyle(box).left), parseFloat(getComputedStyle(box).top)] : surface.project(spot.x, spot.y); // under the marker on its way
        paths = pathsOf(fixes, pixel, (a, b) => (now - b > long ? null : `a${clamp(Math.floor((1 - (now - b) / long) * 4), 0, 3)}`), head);
      }
      for (const [band, d] of paths) {
        const g = sv('g', { class: `mp-trk ${band}` });
        g.append(sv('path', { class: 'mp-trk-e', d }), sv('path', { class: 'mp-trk-l', d }));
        drawn.push(g);
      }
    }
    trackLayer.replaceChildren(...drawn);
  }

  /** While a marker glides, the end of its tail goes with it. */
  function followGlide() {
    if (glideFrame || !trackLayer.firstChild || performance.now() >= glideUntil) return;
    glideFrame = requestAnimationFrame(() => { glideFrame = 0; if (!dead) { drawTracks(); followGlide(); } });
  }

  // ---------- looking back (timebar.js): values and positions as they were at a moment, the tracks of its window

  function stopReadings() {
    for (const end of atStops) end();
    atStops = [];
    atMoment = null;
    turning = false;
    stage.classList.remove('mp-turning');
  }

  /** The values of the data points and of those the moving items stand on, at the moment. */
  function readThen() {
    const at = past.moment;
    if (at === atMoment) return;
    stopReadings();
    atMoment = at;
    const path = `viewing/maps/${encodeURIComponent(map.id)}/points`;
    let waits = (items.points.length ? 1 : 0) + (items.movers.length ? 1 : 0);
    turning = waits > 0;
    stage.classList.add('mp-turning'); // what the badges say is of another moment until the answer has come
    const take = (use) => {
      let first = true;
      return (got, why) => {
        if (why) { toast(why, { kind: 'bad' }); return; }
        use(got);
        if (first && !--waits) { turning = false; stage.classList.remove('mp-turning'); }
        first = false;
      };
    };
    if (items.points.length) atStops.push(share(`${path}?at=${at}`, once, take(takePoints), stage));
    if (items.movers.length) atStops.push(share(`${path}?moving&at=${at}`, once, take((got) => { moversAt = at; takeMovers(got); }), stage));
  }

  /** The tracks of the window, of a window longer than a day those of the day that ends at the moment; none read twice. */
  function readWindow() {
    if (!items.movers.length) return;
    const long = past.span > TRACK_AT_MOST;
    const [from, to] = long ? [past.moment - TRACK_AT_MOST, past.moment] : [past.from, past.to];
    const key = long ? `at/${past.moment}` : `${past.end}/${past.span}`;
    // A window that ends now has moved on since: a moment after what was read is read anew.
    if (key === trackKey && (long || past.moment <= trackReach)) return;
    trackKey = key;
    trackReach = to;
    const mine = ++trackAsked;
    const kept = Math.max(from, Date.now() - TRACKS_KEPT); // the service refuses what is older than it keeps
    if (kept >= to) { pastTracks = new Map(); moversChanged(); drawTracks(); return; }
    readTracks(kept, to, WINDOW_FIXES).then((read) => {
      if (dead || mine !== trackAsked) return;
      pastTracks = read;
      moversChanged();
      drawTracks();
    }, (e) => {
      if (dead || mine !== trackAsked) return;
      trackKey = '';
      toast(e.message, { kind: 'bad' });
    });
  }

  /** The moment or the window changed: what is read already follows at once. */
  function momentIs(value) {
    past = value;
    if (atMoment !== null && value.moment !== atMoment) stage.classList.add('mp-turning'); // the badges are of the moment before
    else if (value.moment === atMoment && !turning) stage.classList.remove('mp-turning'); // dragged back to it
    moversChanged();
    drawTracks();
    card?.sync?.();
  }

  /** The window and moment of the time bar, read; null: live again. */
  function showAt(value) {
    if (value) {
      if (!past) {
        stopPoints?.();
        stopMovers?.();
        stopPoints = stopMovers = null;
        tailsAsked += 1;
        tails.clear();
        moverValues = null; // where they are now is not where they were
      }
      momentIs(value);
      readThen();
      readWindow();
      return;
    }
    past = null;
    stopReadings();
    trackAsked += 1;
    trackKey = '';
    pastTracks = new Map();
    pointValues = moverValues = moversAt = null;
    moversSaid = '';
    trackLayer.replaceChildren();
    readTails();
    drawMarkers();
  }

  /**
   * The test whether something at (x, y), in the units of the overlay, that reaches `r` round itself is in or near sight: only that is
   * drawn, so a map of thousands of cameras costs what is seen of it. Null while the stage has no size.
   */
  function inSight() {
    if (!stage.clientWidth) return null;
    let box = [0, 0, stage.clientWidth, stage.clientHeight];
    let k = 1;
    if (!geo) {
      k = SIDE / (wrap.offsetWidth || 1);
      const [l, t] = [canvas.scrollLeft - wrap.offsetLeft, canvas.scrollTop - wrap.offsetTop];
      box = [l, t, l + canvas.clientWidth, t + canvas.clientHeight].map((v) => v * k);
    }
    const [l, t, r, b] = box;
    const round1 = ROUND_SIGHT * k;
    return (x, y, reaches = 0) => x + reaches > l - round1 && x - reaches < r + round1 && y + reaches > t - round1 && y - reaches < b + round1;
  }

  let holding = ''; // the item whose marker had the keyboard while all are made anew
  /** Makes the markers of what came into sight, takes those away that left it, and leaves the others in their order. `pixels` (geo): id -> where each item is now. */
  function placeMarkers(pixels = null) {
    const sight = inSight();
    if (!sight || (geo && !pixels)) return;
    const active = document.activeElement;
    const held = holding || (markers.contains(active) ? active.dataset.id : ''); // the one with the keyboard keeps it, and the chosen one its drag
    const want = new Map();
    for (const [list, make] of [[items.cameras, cameraMarker], [items.links, linkMarker], [items.things, thingMarker], [items.points, pointMarker], [moving(), moverMarker]]) {
      for (const item of list) {
        if (inBubble.has(item.id)) continue;
        if (item.id === held || item.id === selected?.id || sight(...(pixels ? pixels.get(item.id) : at(item)))) want.set(item.id, [item, make]);
      }
    }
    for (const [id, box] of boxes) if (!want.has(id)) { if (card?.id === id) hideCard(); box.remove(); boxes.delete(id); }
    let next = markers.firstElementChild;
    for (const [id, [item, make]] of want) {
      let box = boxes.get(id);
      if (!box) { box = make(item); boxes.set(id, box); } else if (geo) put(box, item, pixels.get(id));
      if (box === next) next = box.nextElementSibling; else markers.insertBefore(box, next);
    }
  }

  function drawMarkers() {
    hideCard();
    watchPoints();
    // The markers are made anew: the one that had the keyboard gets it back (a bubble's is kept by `layout`).
    const active = document.activeElement;
    const had = markers.contains(active) ? active.dataset?.id : '';
    boxes.clear();
    markers.replaceChildren();
    holding = had || '';
    if (geo) layout(); else { placeMarkers(); queueLabels(); }
    holding = '';
    if (!had) return;
    const again = markers.querySelector(`[data-id="${CSS.escape(had)}"]`);
    const target = again && !markers.hidden ? again : stage;
    target.focus({ preventScroll: true });
  }

  /** The bubbles made anew: the keyboard goes from one that had it to where its first item is now, in a bubble or by itself. */
  function drawBubbles(clusters) {
    const active = bubbles.contains(document.activeElement) ? document.activeElement : null;
    const first = active?.dataset.first;
    const keys = active?.matches(':focus-visible'); // not after a press of the mouse: a camera with the focus shows its card
    bubbles.replaceChildren(...clusters.map(bubble));
    if (!active) return;
    const i = clusters.findIndex((g) => g.ids.includes(first));
    const target = !keys ? null : i >= 0 ? bubbles.children[i].firstElementChild : markers.querySelector(`[data-id="${CSS.escape(first)}"]`);
    (target || stage).focus({ preventScroll: true });
  }

  /** A geographic map: every marker where its place is on the screen now, what lies close together (cameras, links, other items) as a bubble with its number. */
  function layout() {
    if (dead || !surface?.isReady()) return;
    overlay.setAttribute('viewBox', `0 0 ${stage.clientWidth} ${stage.clientHeight}`);
    markers.hidden = false;
    const zoomNow = surface.zoom();
    const all = new Map(); // item id -> the item
    const pixels = new Map(); // item id -> where it is on the screen now
    for (const item of [...items.cameras, ...items.links, ...items.things, ...items.points]) { all.set(item.id, item); pixels.set(item.id, surface.project(item.x, item.y)); }
    const points = zoomNow < CLUSTER_ENDS_AT ? [...pixels].map(([id, [px, py]]) => ({ id, px, py })) : [];
    for (const m of moving()) pixels.set(m.id, surface.project(m.x, m.y)); // after the points above: what moves is never gathered into a bubble
    const gathered = clusterPoints(points, CLUSTER_CELL, new Set(selected ? [selected.id] : [])).clusters;
    inBubble = new Set(gathered.flatMap((g) => g.ids));
    placeMarkers(pixels);
    // The bubbles are made anew only when their members or their colour mark changed: one that has the keyboard keeps it.
    const sight = inSight();
    const clusters = gathered.filter((g) => !sight || sight(g.x, g.y)).map((g) => {
      const members = g.ids.map((id) => all.get(id));
      return { ...g, members, worst: worstOf(members.filter((c) => c.camera).map((c) => state(c.camera))) };
    });
    const sig = clusters.map((g) => `${g.ids.join(',')}:${g.worst}`).join('|');
    if (sig !== clusterSig) {
      clusterSig = sig;
      hideCard();
      drawBubbles(clusters);
    }
    [...bubbles.children].forEach((b, i) => { b.style.left = `${clusters[i].x}px`; b.style.top = `${clusters[i].y}px`; });
    const sc = surface.scale();
    scaleEl.replaceChildren(h('i', { style: `width:${Math.round(sc.pixels)}px` }), sc.text);
    drawPin();
    drawTracks();
    drawCones();
    queueLabels();
  }

  /** The bubble of some items: their number, a mark when a camera among them is not well, and a press zooms in on them. */
  function bubble({ ids, members, worst }) {
    const d = 34 + Math.min(members.length, 12) * 1.6;
    const b = h('button', { type: 'button', class: 'mp-cl', dataset: { first: ids[0] }, title: 'Press to zoom in', style: `width:${d}px;height:${d}px`, 'aria-label': `${members.length} items${worst === 'down' ? ', a camera has no connection' : worst === 'warn' ? ', a camera is not fully online' : ''}, press to zoom in` },
      String(members.length), worst ? h('i', { class: `mp-pip ${worst}` }) : null);
    const box = h('div', { class: 'mp-pm' }, b);
    b.addEventListener('click', () => { hideCard(); leave(); surface.fit(boundsOf(members), { max: 19 }); });
    return box;
  }

  /** A press on a marker moves it when the hand drags; a small slip is a press. */
  function bindMove(box, button, item, type = item.camera ? 'camera' : 'link') {
    button.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || drawTool) return;
      const start = { x: e.clientX, y: e.clientY };
      let moved = false;
      button.setPointerCapture(e.pointerId);
      const move = (m) => {
        if (geo && !surface.isReady()) return;
        if (!moved && Math.hypot(m.clientX - start.x, m.clientY - start.y) < 5) return;
        if (!moved) { moved = true; dragging = true; hideCard(); choose({ type, id: item.id }); }
        const r = wrap.getBoundingClientRect();
        if (geo) [item.x, item.y] = surface.unproject(m.clientX - r.left, m.clientY - r.top).map((v) => rd(v));
        else { item.x = round(clamp((m.clientX - r.left) / r.width, 0, 1)); item.y = round(clamp((m.clientY - r.top) / r.height, 0, 1)); }
        put(box, item);
        if (geo) layout(); else drawCones();
      };
      const up = () => {
        button.removeEventListener('pointermove', move);
        button.removeEventListener('pointerup', up);
        button.removeEventListener('pointercancel', up);
        dragging = false;
        if (moved) { lastDrag = performance.now(); tell(); panel?.sync(); }
      };
      button.addEventListener('pointermove', move);
      button.addEventListener('pointerup', up);
      button.addEventListener('pointercancel', up);
    });
    button.addEventListener('keydown', (e) => {
      const step = e.shiftKey ? (geo ? 40 : 0.05) : geo ? 8 : 0.01; // a map moves by pixels, a plan by a share of the picture
      const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
      if (by) {
        e.preventDefault();
        if (geo && !surface.isReady()) return;
        if (geo) { const [px, py] = surface.project(item.x, item.y); [item.x, item.y] = surface.unproject(px + by[0], py + by[1]).map((v) => rd(v)); } else {
          item.x = round(clamp(item.x + by[0], 0, 1));
          item.y = round(clamp(item.y + by[1], 0, 1));
        }
        put(box, item);
        if (geo) layout(); else drawCones();
        panel?.sync();
        tell();
      } else if (e.key === 'Delete' && !drawTool) { e.preventDefault(); e.stopPropagation(); choose({ type, id: item.id }); remove(); } // the one with the keyboard, whatever was chosen; the stage does not ask again
    });
  }

  // ---------- the card over a camera

  function hideCard() {
    clearTimeout(cardTimer);
    if (card) { card.still?.destroy(); card.el.remove(); card = null; }
  }
  function showCard(anchor, c) {
    hideCard();
    if (dead || dragging || !anchor.isConnected) return; // its marker may have left the sight meanwhile
    const st = state(c.camera);
    const picture = editing ? null : still(c);
    const el = h('div', { class: 'mp-panel mp-hcard', role: 'tooltip' },
      picture ? h('div', { class: 'mp-hpic' }, h('span', { class: 'mp-hph' }, mi('cam')), picture.el)
        : h('div', { class: 'mp-hb' }, h('b', {}, cameraName(c.camera)), h('span', { class: `mp-st ${st}` }, h('i', { class: 'mp-dot' }), STATE_WORDS[st])));
    const sr = stage.getBoundingClientRect();
    // The picture is large, but the map stays in sight round it.
    if (picture) el.style.width = `${Math.round(Math.max(220, Math.min(660, sr.width * 0.6, (sr.height * 0.6 * 16) / 9)) * cardSize())}px`; // `cardSize`: smaller where the page shows the camera elsewhere too
    stage.append(el);
    card = { id: c.id, el, still: picture };
    picture?.start();
    const ar = anchor.getBoundingClientRect();
    const w = el.offsetWidth;
    const ht = el.offsetHeight;
    // Beside the marker, where the card covers the least of the cone it points at: the places round the marker are tried and the one
    // that hides the fewest sample points of the cone wins (the first of equals: right, left, above, below).
    const mx = ar.left - sr.left + ar.width / 2;
    const my = ar.top - sr.top + ar.height / 2;
    const gap = ar.width / 2 + 16;
    const reachPx = c.cone ? reach(c) * (geo ? 1 : wrap.getBoundingClientRect().width / SIDE) : 0;
    const hits = (x, y) => {
      if (!c.cone) return false;
      const dx = x - mx;
      const dy = y - my;
      if (Math.hypot(dx, dy) > reachPx) return false;
      return c.cone.angle >= 360 || Math.abs((((Math.atan2(dx, -dy) * 180) / Math.PI - (c.cone.dir || 0) + 540) % 360) - 180) <= c.cone.angle / 2;
    };
    const inside = (l, t) =>  [clamp(l, 8, Math.max(8, sr.width - w - 8)), clamp(t, 8, Math.max(8, sr.height - ht - 8))];
    const tries = [[mx + gap, my - ht / 2], [mx - gap - w, my - ht / 2], [mx + gap, my - ht + 24], [mx - gap - w, my - ht + 24], [mx + gap, my - 24], [mx - gap - w, my - 24], [mx - w / 2, my - gap - ht], [mx - w / 2, my + gap + 6]];
    let best = null;
    for (const t of tries) {
      const [l, tp] = inside(t[0], t[1]);
      let covered = 0;
      for (let i = 0; i <= 8; i++) for (let j = 0; j <= 6; j++) if (hits(l + (w * i) / 8, tp + (ht * j) / 6)) covered += 1;
      if (Math.abs(l - t[0]) + Math.abs(tp - t[1]) > 0) covered += 4; // pushed back in by an edge: slightly worse
      if (l < mx + 14 && l + w > mx - 14 && tp < my + 14 && tp + ht > my - 14) covered += 100; // would sit on the marker
      if (!best || covered < best.covered) best = { covered, l, tp };
    }
    el.style.left = `${best.l}px`;
    el.style.top = `${best.tp}px`;
  }
  /** The card of a data point: its name, the value and when it was read; over its pill, or under it where there is no room. */
  function showPointCard(anchor, i, of = pointOf, readAt = () => pointsRead, read = () => pointValues) {
    hideCard();
    if (dead || dragging || !anchor.isConnected) return;
    const body = h('div', { class: 'mp-hb' });
    const el = h('div', { class: 'mp-panel mp-hcard', role: 'tooltip' }, body);
    const sync = () => {
      const p = of(i);
      fill(body, ...(p ? [h('b', {}, shownName(p)), h('span', { class: oldSays(p) ? 'pt-old' : null }, valueWords(p)), oldSays(p) ? h('span', { class: 'mp-note' }, oldSays(p)) : null, h('span', { class: 'mp-note' }, past ? when(past.moment, 'short') : `Read ${when(readAt(), 'time')}`)] : [h('span', {}, read() ? POINT_GONE : 'Reading…')]));
    };
    sync();
    stage.append(el);
    card = { id: i.id, el, sync };
    const sr = stage.getBoundingClientRect();
    const ar = anchor.getBoundingClientRect();
    const above = ar.top - sr.top - el.offsetHeight - 8;
    el.style.left = `${clamp(ar.left - sr.left + (ar.width - el.offsetWidth) / 2, 8, Math.max(8, sr.width - el.offsetWidth - 8))}px`;
    el.style.top = `${above >= 8 ? above : ar.bottom - sr.top + 8}px`;
  }
  function bindHover(el, open) {
    const show = () => { if (dragging || drawTool) return; clearTimeout(cardTimer); cardTimer = setTimeout(open, 300); };
    el.addEventListener('mouseenter', show);
    el.addEventListener('focus', show);
    el.addEventListener('mouseleave', hideCard);
    el.addEventListener('blur', hideCard);
    el.addEventListener('pointerdown', hideCard);
  }

  // ---------- choosing, changing, removing (the editor)

  let panel = null;
  function choose(next) {
    const same = !!next && next.id === selected?.id;
    selected = next;
    for (const b of markers.querySelectorAll('[data-id]')) {
      b.classList.toggle('selcam', b.classList.contains('mp-cam') && b.dataset.id === next?.id);
      b.classList.toggle('sel', b.matches('.mp-lk, .mp-pt') && b.dataset.id === next?.id);
    }
    if (geo) layout(); else drawCones(); // a chosen camera is not in a bubble
    if (same && panel) panel.sync(); else drawPanel();
    // The keys of an area are the stage's, and so are those of a moving item that has no marker.
    if (next?.type === 'area' || (next?.type === 'mover' && !spotOf(itemOf(next) || {}))) stage.focus({ preventScroll: true });
  }

  /** Takes the chosen item off the map, after a question: the button of its panel and the Delete key. */
  async function remove() {
    const { type, id } = selected || {};
    const item = itemOf(selected);
    if (!item) return;
    const sure = await confirmDialog(`${type === 'place' && geo ? 'It is a location of Smart Map too and goes for everyone who uses Smart Map. ' : ''}${type === 'place' ? 'Links to it then open the map where it begins. ' : ''}It is gone for everyone when you press Save.`,
      { title: `Remove ${type === 'mover' ? (moverPoint(item) ? `“${shownName(moverPoint(item))}”` : 'the moving item') : type === 'point' && !pointOf(item) ? 'the data point' : `“${type === 'camera' ? cameraName(item.camera) : type === 'point' ? pointOf(item).name : item.name}”`} from the ${geo ? 'map' : 'plan'}?`, ok: 'Remove', danger: true });
    if (!sure || dead) return;
    items[LISTS[type]] = items[LISTS[type]].filter((x) => x.id !== id);
    if (selected?.id === id) selected = null;
    drawMarkers();
    drawCones();
    drawPanel();
    placesChanged();
    tell();
    stage.focus({ preventScroll: true });
  }

  /** The places of `n` new items at (x, y): in rows a little apart, on the plan or in what is in sight of the map, and (`free`) on no other item. */
  function spots(x, y, n, free = true) {
    const all = free ? [...items.cameras, ...items.links, ...items.things, ...items.points] : [];
    if (!geo) return placesInRows(n, x, y, 0.03, 0.03 * aspect, [0, 0, 1, 1], all.map((o) => [o.x, o.y])).map((p) => p.map((v) => round(v)));
    const [w, ht] = surface.size();
    const [left, top] = surface.project(-180, 90); // the edge of the world, which may lie in sight
    const [right, bottom] = surface.project(180, -90);
    const box = [Math.max(0, left), Math.max(0, top), Math.min(w, right), Math.min(ht, bottom)];
    return placesInRows(n, ...surface.project(x, y), 30, 30, box, all.map((o) => surface.project(o.x, o.y))).map((p) => surface.unproject(...p).map((v) => rd(v)));
  }

  /** The icon all cameras of a kind have been given, for one that is added. */
  const iconOfKind = (kind) => { const same = items.cameras.filter((c) => c.kind === kind); return same.length && same[0].icon && same.every((c) => c.icon === same[0].icon) ? { icon: same[0].icon } : {}; };

  /** Cameras put at (x, y); one that was dropped lies exactly where it was let go (`exact`), several in rows round it. */
  async function addCameras(devices, x, y, exact = false) {
    let places = new Map();
    if (geo) {
      if (!surface.isReady()) return;
      // Without knowing where Milestone has them nothing is placed: a camera would be put where it does not stand.
      try { places = await known(); } catch (e) { if (!dead) toast(e.message, { kind: 'bad' }); return; }
      if (dead) return;
    }
    const have = new Set(items.cameras.map((c) => c.camera));
    const fresh = devices.filter((d) => !have.has(d.id));
    if (!fresh.length) { toast(devices.length === 1 ? 'This camera is on the plan already.' : 'These cameras are on the plan already.', { kind: 'warn' }); return; }
    if (items.cameras.length + fresh.length > limits.cameras) { toast(`A map holds at most ${limits.cameras} cameras.`, { kind: 'bad' }); return; }
    const placed = fresh.filter((d) => places.has(d.id));
    const loose = fresh.filter((d) => !places.has(d.id));
    const free = loose.length ? spots(x, y, loose.length, !exact || loose.length > 1) : [];
    loose.forEach((d, i) => {
      const [px, py] = free[i];
      items.cameras.push({ id: newId(), camera: d.id, kind: 'default', x: px, y: py, ...iconOfKind('default') });
      learn(d.id, d.name);
    });
    // One Milestone has a place for goes there with its view cone, wherever it was let go, and the whole map comes into view.
    for (const { id, name } of placed) {
      const p = places.get(id);
      items.cameras.push({ id: newId(), camera: id, kind: 'default', x: rd(p.x), y: rd(p.y), ...(p.cone ? { cone: { ...p.cone } } : {}), ...iconOfKind('default') });
      learn(id, name);
    }
    if (fresh.length < devices.length) toast('Some of these cameras are on the plan already.', { kind: 'warn' });
    drawMarkers();
    choose({ type: 'camera', id: items.cameras[items.cameras.length - 1].id });
    tell();
    if (!placed.length) return;
    leave();
    fitAll();
    toast(placed.length === 1 ? `“${placed[0].name || cameraName(placed[0].id)}” has a position in Milestone and was put there.` : `${placed.length} cameras have a position in Milestone and were put there.`, { kind: 'ok' });
  }

  /** Other items ([{ type, item, name, sub }]) put at the middle of what is in sight, or where Milestone has them, with the icon their kind has on this map. */
  async function addThings(list) {
    let there = new Map();
    // As for cameras: without knowing where Milestone has them nothing is placed.
    if (geo && list.some((d) => PLACED[d.type])) {
      try { there = await knownDevices(); } catch (e) { if (!dead) toast(e.message, { kind: 'bad' }); return; }
      if (dead) return;
    }
    const here = viewNow();
    if (!here) { toast('The map is not drawn yet.', { kind: 'warn' }); return; }
    if (items.things.length + list.length > limits.things) { toast(`A map holds at most ${limits.things} other items.`, { kind: 'bad' }); return; }
    const places = spots(here.x, here.y, list.filter((d) => !there.has(d.item)).length);
    list.forEach((d) => {
      const own = there.get(d.item);
      const [x, y] = own ? [rd(own.x), rd(own.y)] : places.shift();
      const same = items.things.filter((o) => sameKind(o, d));
      const glyph = same.length && same.every((o) => o.icon === same[0].icon) ? same[0].icon : '';
      items.things.push({ id: newId(), type: d.type, item: d.item, name: d.name, ...(d.sub ? { sub: d.sub } : {}), ...(glyph ? { icon: glyph } : {}), x, y });
    });
    drawMarkers();
    choose({ type: 'thing', id: items.things[items.things.length - 1].id });
    tell();
    const placed = list.filter((d) => there.has(d.item));
    if (!placed.length) return;
    leave();
    fitAll();
    toast(placed.length === 1 ? `“${placed[0].name}” has a position in Milestone and was put there.` : `${placed.length} items have a position in Milestone and were put there.`, { kind: 'ok' });
  }

  /** A data point ({ id, name, unit, value }) put at the middle of what is in sight. */
  function addPoint(point) {
    const here = viewNow();
    if (!here) { toast('The map is not drawn yet.', { kind: 'warn' }); return; }
    const most = limits.points ?? 50;
    if (items.points.length >= most) { toast(`A map holds at most ${most} data points.`, { kind: 'bad' }); return; }
    const [[x, y]] = spots(here.x, here.y, 1);
    const item = { id: newId(), point: point.id, x, y };
    pointValues?.set(point.id, point);
    items.points.push(item);
    drawMarkers();
    choose({ type: 'point', id: item.id });
    tell();
  }

  /** A moving item for a position data point ({ id, fields, ... }); it stands where the point says, not where one puts it. */
  function addMover(point) {
    const most = limits.movers ?? 50;
    if (items.movers.length >= most) { toast(`A map holds at most ${most} moving items.`, { kind: 'bad' }); return; }
    const item = { id: newId(), point: point.id, tail: 5 };
    pointValues?.set(point.id, point);
    items.movers.push(item);
    drawMarkers();
    choose({ type: 'mover', id: item.id });
    tell();
    const s = positionOf(point);
    if (s && surface.isReady()) { leave(); surface.flyTo(s.x, s.y, 17); }
  }

  /** Where the map looks now: the place at its middle and the zoom, as `look` takes it; null while a map is not drawn. */
  function viewNow() {
    if (geo) {
      if (!surface.isReady()) return null;
      const v = surface.view();
      return { x: rd(v.x), y: rd(v.y), zoom: round(v.zoom, 2) };
    }
    const part = (from, seen, start, whole) => round(clamp((from + seen / 2 - start) / (whole || 1), 0, 1));
    return { x: part(canvas.scrollLeft, canvas.clientWidth, wrap.offsetLeft, wrap.offsetWidth), y: part(canvas.scrollTop, canvas.clientHeight, wrap.offsetTop, wrap.offsetHeight), zoom: round(zoom, 2) };
  }
  /** Keeps what is in sight under a name, to go back to it or to lead a link to it. */
  function savePlace(name) {
    const here = viewNow();
    if (!here) { toast('The map is not drawn yet.', { kind: 'warn' }); return; }
    if (items.places.filter((p) => !p.shared).length >= limits.places) { toast(`A map holds at most ${limits.places} saved positions.`, { kind: 'bad' }); return; }
    const p = { id: newId(), name, ...here };
    items.places.push(p);
    placesChanged();
    choose({ type: 'place', id: p.id });
    tell();
  }

  function addLink(link) {
    if (items.links.length >= limits.links) { toast(`A map holds at most ${limits.links} links.`, { kind: 'bad' }); return null; }
    if (geo) {
      if (!surface.isReady()) return null;
      const here = surface.view(); // where the map looks now, as the plan's link goes to its middle
      [link.x, link.y] = [rd(here.x), rd(here.y)];
    }
    [[link.x, link.y]] = spots(link.x, link.y, 1);
    items.links.push(link);
    drawMarkers();
    choose({ type: 'link', id: link.id });
    tell();
    return link;
  }

  // The drop from the tree puts the camera where it was let go.
  const takes = (e) => editing && [...(e.dataTransfer?.types || [])].includes('application/x-openxclient') && dragged()?.devKind === 'cameras' && !!dragged()?.devices?.length;
  wrap.addEventListener('dragover', (e) => { if (takes(e)) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; stage.classList.add('drop'); } });
  wrap.addEventListener('dragleave', () => stage.classList.remove('drop'));
  wrap.addEventListener('drop', (e) => {
    stage.classList.remove('drop');
    if (!takes(e)) return;
    e.preventDefault();
    const r = wrap.getBoundingClientRect();
    if (geo) {
      if (!surface.isReady()) return;
      const [lon, lat] = surface.unproject(e.clientX - r.left, e.clientY - r.top);
      addCameras(dragged().devices, lon, lat, true);
    } else addCameras(dragged().devices, clamp((e.clientX - r.left) / r.width, 0, 1), clamp((e.clientY - r.top) / r.height, 0, 1), true);
  });
  stage.addEventListener('click', (e) => {
    if (performance.now() - lastDrag < 300 || (geo && surface.justPanned()) || e.target.closest('.mp-panel, button, .mp-hand, .mp-foot, .mp-areadrag')) return;
    if (editing && drawTool) return drawClick(e);
    const hit = areaAt(e);
    if (hit) { if (selected?.id !== hit.id) choose({ type: 'area', id: hit.id }); } else if (selected) choose(null);
    return undefined;
  });

  // ---------- the panel of the chosen camera or link, and the list when none is chosen

  const numberField = (label, min, max, step, get, set) => {
    const input = h('input', { class: 'mp-num', type: 'number', min: String(min), max: String(max), step: String(step), 'aria-label': label });
    input.addEventListener('input', () => { const v = parseFloat(input.value); if (!Number.isFinite(v)) return; set(clamp(v, min, max)); drawCones(); tell(); });
    return { input, get, el: h('label', { class: 'mp-f' }, h('span', {}, label), input) };
  };

  /** Where the name of an item stands: on the right unless another side is chosen. */
  function sideField(item) {
    const seg = h('ak-seg', { value: item.label || 'right', label: 'Where the name stands' }, [['top', 'Top'], ['left', 'Left'], ['bottom', 'Bottom'], ['right', 'Right']].map(([v, t]) => h('option', { value: v }, t)));
    seg.addEventListener('change', (e) => {
      const side = String(e.detail ?? seg.value);
      if (side === 'right') delete item.label; else item.label = side;
      drawMarkers();
      tell();
    });
    return h('div', { class: 'mp-f' }, h('span', {}, 'Name'), seg);
  }

  function cameraPanel(c) {
    const kind = h('ak-select', { label: 'Kind', value: c.kind }, CAMERA_KINDS.map(([v, t]) => h('option', { value: v }, t)));
    const showCone = h('ak-check', { checked: c.cone ? true : null }, geo ? 'Show the view cone (zoom in to see it)' : 'Show the view cone'); // metres on a map: too small to see from far
    kind.addEventListener('change', () => {
      const was = defaultAngle(c.kind);
      c.kind = kind.value;
      if (c.cone && c.cone.angle === was) c.cone.angle = defaultAngle(c.kind);
      drawMarkers();
      drawCones();
      drawPanel(); // the standard icon is the kind's
      tell();
    });
    showCone.addEventListener('change', async () => {
      if (!showCone.checked) delete c.cone;
      else {
        // On a geographic map it is the cone Milestone has: a new one would take its place there with the save.
        let there = null;
        if (geo) try { there = (await known()).get(c.camera)?.cone; } catch (e) { showCone.checked = false; if (!dead) toast(e.message, { kind: 'bad' }); return; }
        if (dead || !showCone.checked) return;
        c.cone = there ? { ...there } : { dir: 0, angle: defaultAngle(c.kind), range: geo ? START_RANGE_GEO : START_RANGE };
      }
      drawCones();
      setHint();
      tell();
    });
    const plain = camGlyph(c.kind, 'unknown');
    const icons = iconField([[plain, 'Standard'], ...ITEM_ICONS.filter(([v]) => v !== 'camera')], c.icon || plain, (v, all) => {
      for (const o of all ? items.cameras.filter((x) => x.kind === c.kind) : [c]) { if (v === plain) delete o.icon; else o.icon = v; }
      head.replaceChildren(mi(v));
      drawMarkers();
      tell();
    }, { all: true });
    icons.append(showCone); // below the box of the icons
    const head = h('span', { class: 'mp-hic' }, mi(c.icon || camGlyph(c.kind, state(c.camera))));
    const del = h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), geo ? 'Remove from the map' : 'Remove from the plan');
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `View cone of ${cameraName(c.camera)}` },
      h('h4', {}, head, h('span', { class: 'grow' }, cameraName(c.camera)), close), kind, icons, sideField(c), del);
    return { el, sync() {}, focus: () => kind.focus?.() };
  }

  function linkPanel(l) {
    const name = h('ak-field', { label: 'Name', value: l.name, maxlength: '100' });
    name.addEventListener('input', () => { l.name = String(name.value || '').trim() || l.name; relabel(); tell(); });
    const icons = iconField(LINK_ICONS, linkIcon(l.icon), (v) => { l.icon = v; head.replaceChildren(mi(v)); drawMarkers(); tell(); });
    const head = h('span', { class: 'mp-hic' }, mi(linkIcon(l.icon)));
    const list = maps() || [];
    // The saved positions of this map stand beside the maps: a link to one opens it here.
    const here = l.target === map.id ? l.start?.place || '' : '';
    const goes = [
      { id: 'back', name: 'Back: the map before', icon: 'back', group: 'Back and home' }, { id: 'home', name: 'Home: the first map', icon: 'home', group: 'Back and home' },
      { id: map.id, name: 'This map', icon: geo ? 'map' : 'floorplan', group: 'This map' },
      ...[...items.places].sort(byNameOf).map((p) => ({ id: `place:${p.id}`, name: p.name, sub: 'Saved position', icon: 'star', group: 'This map' })),
      ...list.filter((m) => m.id !== map.id).sort(byNameOf).map((m) => ({ id: m.id, name: m.name, icon: m.kind === 'geo' ? 'map' : 'floorplan', group: 'Other maps' })),
    ];
    const goneWord = map.unread ? 'A position that could not be read' : 'A position that is gone';
    const now = l.to || (here ? `place:${here}` : l.target) || '';
    const opens = goes.find((g) => g.id === now)?.name || (here ? goneWord : l.target ? 'A map that is gone' : 'Nothing yet');
    const chooseTarget = async () => {
      const got = await pickDialog({ title: 'What the link opens', items: goes, many: false, sort: false, picked: new Set(now ? [now] : []), placeholder: 'Search maps and positions…', empty: 'Nothing matches.', label: 'Maps and positions', need: 'Choose what the link opens.' });
      const v = got?.[0]?.id;
      if (!v || v === now || dead || !items.links.includes(l)) return;
      const was = l.to;
      delete l.to;
      delete l.start;
      if (v === 'back' || v === 'home') {
        l.to = v;
        l.target = '';
        if (linkIcon(l.icon) === 'link' || l.icon === was) l.icon = v;
        if (['Link', 'Back', 'Home'].includes(l.name)) l.name = v === 'back' ? 'Back' : 'Home';
      } else if (v.startsWith('place:')) {
        l.target = map.id;
        l.start = { place: v.slice(6) };
        if (linkIcon(l.icon) === 'link' || l.icon === was) l.icon = 'pin';
        if (['Link', 'Back', 'Home'].includes(l.name)) l.name = got[0].name;
      } else { l.target = v; if (was && l.icon === was) l.icon = 'link'; }
      drawMarkers();
      tell();
      if (selected?.type === 'link' && selected.id === l.id) drawPanel();
    };
    const target = h('div', { class: 'mp-f' }, h('span', {}, 'Opens'), h('span', { class: 'link-ctl' }, h('span', { class: 'grow link-said', title: opens }, opens), h('button', { class: 'pill tiny', type: 'button', 'aria-label': 'Choose what the link opens', onclick: chooseTarget }, 'Choose…')));
    // A saved position of another map it opens: named, so that the link follows when the position is changed there.
    const saved = h('ak-select', { label: 'Saved position', value: l.start?.place || '' }, h('option', { value: '' }, 'None'));
    const savedRow = h('div', { hidden: true }, saved);
    Promise.resolve(l.to || !l.target || l.target === map.id ? [] : placesOf(l.target)).then((all) => {
      if (dead || l.target === map.id || (!all.length && !l.start?.place)) return;
      const own = [{ value: '', label: 'None' }, ...all.map((p) => ({ value: p.id, label: p.name }))];
      if (l.start?.place && !all.some((p) => p.id === l.start.place)) own.push({ value: l.start.place, label: goneWord });
      saved.options = own;
      saved.value = l.start?.place || '';
      savedRow.hidden = false;
    }, () => {});
    const startOn = h('ak-switch', { checked: l.start && !l.start.place ? true : null }, 'Open at a place');
    saved.addEventListener('change', () => { if (saved.value) l.start = { place: saved.value }; else delete l.start; tell(); drawPanel(); });
    // What the place means is decided by the map it opens: a share of a picture, or a longitude and latitude.
    const toMap = list.find((m) => m.id === l.target)?.kind === 'geo';
    const fx = toMap ? numberField('Longitude', -180, 180, 0.0001, () => l.start?.x ?? 0, (v) => { l.start.x = round(v, 6); }) : numberField('Across (%)', 0, 100, 1, () => Math.round((l.start?.x ?? 0.5) * 100), (v) => { l.start.x = round(v / 100); });
    const fy = toMap ? numberField('Latitude', -85, 85, 0.0001, () => l.start?.y ?? 0, (v) => { l.start.y = round(v, 6); }) : numberField('Down (%)', 0, 100, 1, () => Math.round((l.start?.y ?? 0.5) * 100), (v) => { l.start.y = round(v / 100); });
    const fz = toMap ? numberField('Zoom (0 to 22)', 0, 22, 0.5, () => l.start?.zoom ?? 14, (v) => { l.start.zoom = v; }) : numberField('Zoom (times)', 0.5, DRAWING_ZOOM, 0.25, () => l.start?.zoom ?? 1, (v) => { l.start.zoom = v; });
    const syncStart = () => { for (const f of [fx, fy, fz]) { f.input.disabled = !l.start || !!l.start.place; if (f.input !== document.activeElement) f.input.value = String(f.get()); } };
    startOn.addEventListener('change', () => {
      if (!startOn.checked) delete l.start;
      else if (toMap) { const here = geo && surface.isReady() ? surface.view() : { x: 0, y: 0, zoom: 2 }; l.start = { x: round(here.x, 6), y: round(here.y, 6), zoom: Math.round(here.zoom * 2) / 2 }; } // where this map looks now, to begin with
      else l.start = { x: 0.5, y: 0.5, zoom: 1 };
      syncStart();
      tell();
    });
    for (const f of [fx, fy, fz]) f.input.addEventListener('input', () => { syncStart(); tell(); });
    syncStart();
    const relabel = () => { const b = markers.querySelector(`.mp-lk[data-id="${CSS.escape(l.id)}"] .mp-lbl`); if (b) b.firstChild.textContent = l.name; };
    const del = h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), 'Remove the link');
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const gone = l.target && brokenLink(l, maps());
    const own = !l.to && !!l.target && !l.start?.place; // the fields of a place of its own
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `Link ${l.name}` },
      h('h4', {}, head, h('span', { class: 'grow' }, l.name), close), name, icons, sideField(l), target,
      gone ? h('div', { class: 'mp-note bad' }, 'This map is gone. Choose another one or remove the link.') : null,
      savedRow, own ? [startOn, h('div', { class: 'mp-cf' }, fx.el, fy.el, fz.el)] : null, !own ? null : h('div', { class: 'mp-note' }, toMap ? 'The place and zoom are those of the geographic map it opens.' : 'The place and zoom are those of the plan it opens: the middle of the picture, as it looks at that zoom.'), del);
    return { el, sync: syncStart, focus: () => name.focus?.() };
  }

  function thingPanel(t) {
    const name = h('ak-field', { label: 'Name', value: t.name, maxlength: '256' });
    name.addEventListener('input', () => { t.name = String(name.value || '').trim() || t.name; title.textContent = t.name; const b = markers.querySelector(`[data-id="${CSS.escape(t.id)}"] .mp-lbl`); if (b) b.textContent = t.name; tell(); });
    const title = h('span', { class: 'grow' }, t.name);
    const icons = iconField(ITEM_ICONS, thingIcon(t), (v, all) => {
      for (const o of all ? items.things.filter((x) => sameKind(x, t)) : [t]) { delete o.icon; if (v !== thingIcon(o)) o.icon = v; }
      head.replaceChildren(mi(v));
      drawMarkers();
      tell();
    }, { all: true });
    const head = h('span', { class: 'mp-hic' }, mi(thingIcon(t)));
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': t.name }, h('h4', {}, head, title, close), h('div', { class: 'mp-note' }, thingWord(t)), name, icons, sideField(t),
      h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), geo ? 'Remove from the map' : 'Remove from the plan'));
    return { el, sync() {}, focus: () => name.focus?.() };
  }

  function pointPanel(i) {
    const title = h('span', { class: 'grow' });
    const value = h('div', {});
    let looks = null; // the fields of its look, once its kind is known
    const holder = h('div', {});
    const sync = () => {
      const p = pointOf(i);
      title.textContent = shownName(p) || 'Data point';
      value.className = !p && pointValues ? 'mp-note bad' : 'mp-ptv';
      value.textContent = p ? valueWords(p) : pointValues ? POINT_GONE : 'Reading…';
      markOld(value, p || {});
      if (!looks && p) {
        looks = mapLookFields(i, kindOf(p), () => { drawMarkers(); tell(); });
        holder.append(looks);
      }
    };
    sync();
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': 'Data point' }, h('h4', {}, h('span', { class: 'mp-hic' }, mi('database')), title, close), value, holder,
      h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), geo ? 'Remove from the map' : 'Remove from the plan'));
    return { el, sync, focus: () => {} };
  }

  function moverPanel(i) {
    const title = h('span', { class: 'grow' });
    const value = h('div', {});
    const source = h('span', { class: 'grow link-said' });
    const camera = h('span', { class: 'grow link-said' });
    const head = h('span', { class: 'mp-hic' }, mi(i.icon || 'pin'));
    const sync = () => {
      const p = moverPoint(i);
      const read = !!moverValuesNow();
      title.textContent = shownName(p) || 'Moving item';
      source.textContent = p ? shownName(p) : read ? 'Gone' : 'Reading…';
      source.dataset.tip = source.textContent;
      value.className = !p && read ? 'mp-note bad' : 'mp-ptv';
      value.textContent = p ? (spotOf(i) ? valueWords(p) : 'No position yet') : read ? POINT_GONE : 'Reading…';
      markOld(value, p || {});
    };
    const row = (label, said, ...buttons) => h('div', { class: 'mp-f' }, h('span', {}, label), h('span', { class: 'link-ctl' }, said, ...buttons));
    const small = (text, label, run) => h('button', { class: 'pill tiny', type: 'button', 'aria-label': label, onclick: run }, text);
    const there = () => !dead && items.movers.includes(i); // the dialog may outlive the editor, or what it was opened for
    const choosePosition = small('Choose…', 'Choose the data point', async () => {
      const got = await choosePoint(String(i.point).toLowerCase());
      if (!got || !there()) return;
      i.point = got.id;
      pointValues?.set(got.id, got);
      drawMarkers();
      tell();
      if (selected?.id === i.id) panel?.sync();
    });
    const noCamera = small('Remove', 'Remove the camera', () => { delete i.camera; syncCamera(); drawMarkers(); tell(); otherCamera.focus(); });
    const otherCamera = small('Choose…', 'Choose the camera', async () => {
      const got = await chooseCamera(i.camera);
      if (!got || !there()) return;
      i.camera = got.id;
      learn(got.id, got.name);
      syncCamera();
      drawMarkers();
      tell();
    });
    const syncCamera = () => {
      camera.textContent = i.camera ? cameraName(i.camera) : 'None';
      camera.dataset.tip = camera.textContent;
      noCamera.hidden = !i.camera;
    };
    const icons = iconField(MOVER_ICONS, i.icon || 'pin', (v) => { if (v === 'pin') delete i.icon; else i.icon = v; head.replaceChildren(mi(v)); drawMarkers(); tell(); });
    const named = h('ak-check', { checked: i.hideName ? null : true }, 'Show the name');
    named.addEventListener('change', () => { if (named.checked) delete i.hideName; else i.hideName = true; drawMarkers(); tell(); });
    const tail = h('ak-select', { 'aria-label': 'Tail', value: String(i.tail || 0) }, TAILS.map(([v, t]) => h('option', { value: String(v) }, t)));
    tail.addEventListener('change', () => { i.tail = Number(tail.value); drawTracks(); tell(); });
    sync();
    syncCamera();
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', 'data-tip': 'Close', onclick: () => choose(null) }, mi('close'));
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': 'Moving item' }, h('h4', {}, head, title, close), value,
      row('Data point', source, choosePosition), icons, row('Camera', camera, otherCamera, noCamera), sideField(i), h('div', { class: 'mp-f' }, h('span', {}, 'Tail'), tail), h('div', { class: 'mp-f' }, named),
      h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), 'Remove from the map'));
    return { el, sync, focus: () => {} };
  }

  function placePanel(p) {
    const name = h('ak-field', { label: 'Name', value: p.name, maxlength: '100' });
    const title = h('span', { class: 'grow' }, p.name);
    name.addEventListener('input', () => { p.name = String(name.value || '').trim() || p.name; title.textContent = p.name; tell(); });
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const again = h('button', { type: 'button', class: 'pill small', onclick: () => { const here = viewNow(); if (here) { Object.assign(p, here); tell(); toast(`“${p.name}” is what is in sight now`, { kind: 'ok' }); } } }, 'Use what is in sight');
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `Saved position ${p.name}` }, h('h4', {}, h('span', { class: 'mp-hic' }, mi('pin')), title, close), name,
      h('div', { class: 'mp-acts' }, h('button', { type: 'button', class: 'pill small', onclick: () => go(p) }, 'Go there'), again),
      h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), 'Remove the position'));
    return { el, sync() {}, focus: () => name.focus?.() };
  }

  function drawPanel() {
    panel?.el.remove();
    panel = null;
    const c = selected?.type === 'camera' ? cameraOf(selected.id) : null;
    const l = selected?.type === 'link' ? linkOf(selected.id) : null;
    const a = selected?.type === 'area' ? areaOf(selected.id) : null;
    const t = selected?.type === 'thing' ? itemOf(selected) : null;
    const p = selected?.type === 'place' ? itemOf(selected) : null;
    const d = selected?.type === 'point' ? itemOf(selected) : null;
    const m = selected?.type === 'mover' ? itemOf(selected) : null;
    if (selected) closeLayers();
    if (!editing && !a) { hint.hidden = true; return; }
    panel = m ? moverPanel(m) : d ? pointPanel(d) : t ? thingPanel(t) : p ? placePanel(p) : a ? (editing ? areaPanel(a) : areaViewPanel(a)) : c ? cameraPanel(c) : l ? linkPanel(l) : null;
    if (panel) rcol.prepend(panel.el);
    setHint();
  }

  // ---------- areas: drawn under the cameras, drawn and changed in the editor, listed and opened as a live grid in the Viewing mode

  const countWords = (n) => (n === 1 ? '1 camera' : `${n} cameras`);
  const camsIn = (a) => camerasIn(a, items.cameras, { geo, aspect });
  const swatch = (a) => { const e = h('span', { class: 'mp-sw', 'aria-hidden': 'true' }); e.style.setProperty('--ac', colourOf(a)); return e; };
  /** What the drawing needs of the stage: the pixel of a place, the length of a metre, the size of a screen pixel in the units of the overlay. */
  const areaCtx = () => ({ geo, side: SIDE, k: geo ? 1 : SIDE / (wrap.offsetWidth || 700), pt: (x, y) => at({ x, y }), metresPerPixel: (lat) => surface.metresPerPixel(lat), centre: areaCentre });
  /** The place a pointer is at: a share of the picture, or longitude and latitude; null outside the picture (unless `keep`, which holds it to the edge). */
  const dataAt = (m, keep = false) => {
    const r = wrap.getBoundingClientRect();
    if (geo) return surface.isReady() ? surface.unproject(m.clientX - r.left, m.clientY - r.top).map((v) => rd(v)) : null;
    const x = (m.clientX - r.left) / (r.width || 1);
    const y = (m.clientY - r.top) / (r.height || 1);
    if (!keep && (x < 0 || x > 1 || y < 0 || y > 1)) return null;
    return [round(clamp(x, 0, 1)), round(clamp(y, 0, 1))];
  };
  /** The area on top at the pointer, or none: the last drawn lies on top. */
  const areaAt = (m) => {
    const p = dataAt(m);
    if (!p) return null;
    for (let i = items.areas.length - 1; i >= 0; i--) if (inArea(items.areas[i], p[0], p[1], { geo, aspect })) return items.areas[i];
    return null;
  };

  function drawAreas() {
    areaLayer.replaceChildren();
    draftLayer.replaceChildren();
    if (geo && !surface.isReady()) return;
    const ctx = areaCtx();
    for (const a of items.areas) {
      const g = areaNode(a, ctx, { selected: selected?.id === a.id, movable: editing && !drawTool && selected?.id === a.id });
      g.classList.toggle('hot', hotId === a.id);
      g.querySelector('.mp-areadrag')?.addEventListener('pointerdown', (e) => beginMove(e, a));
      areaLayer.append(g);
    }
    if (draft) draftLayer.append(draftNode(draft, ctx));
  }
  const areaChanged = () => { drawCones(); panel?.sync(); };

  /** A drag that changes the chosen area: `on(x, y)` at every move, the items told when the hand lets go. */
  function startDrag(on) {
    dragging = true;
    hideCard();
    const move = (m) => { const p = dataAt(m, true); if (p) { on(p[0], p[1]); areaChanged(); } };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      dragging = false;
      lastDrag = performance.now();
      ending.delete(up);
      if (!dead) tell();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
    ending.add(up);
  }

  function beginMove(e, a) {
    if (e.button !== 0 || !editing) return;
    const from = dataAt(e);
    if (!from) return;
    e.preventDefault();
    const before = copyOf(a);
    startDrag((x, y) => { const m = moved(before, x - from[0], y - from[1], geo); for (const k of ['x', 'y', 'a', 'b', 'points']) if (k in m) a[k] = m[k]; });
  }

  /** The dots of the chosen area: a polygon's corners (and a dot between two to add one), a rectangle's corners, a circle's edge. */
  function areaHandles(a) {
    const ctx = areaCtx();
    const g = sv('g', { class: 'mp-hands' });
    const grip = (p, label, cursor, cls, down, extra = {}) => {
      const e = sv('circle', { class: `mp-hand mp-vtx ${cls}`, cx: p[0], cy: p[1], r: (cls === 'mid' ? 4.5 : 6.5) * ctx.k, role: 'img', 'aria-label': label });
      e.style.cursor = cursor;
      e.addEventListener('pointerdown', (ev) => { if (ev.button !== 0) return; ev.preventDefault(); ev.stopPropagation(); down(); });
      if (extra.dbl) e.addEventListener('dblclick', (ev) => { ev.stopPropagation(); extra.dbl(); });
      return e;
    };
    if (a.shape === 'polygon') {
      const n = a.points.length;
      a.points.forEach((p, i) => g.append(grip(ctx.pt(...p), `Corner ${i + 1}, drag to move it, double-click to remove it`, 'move', 'vtx', () => startDrag((x, y) => { a.points[i] = [x, y]; }), {
        dbl: () => { if (a.points.length <= 3) return toast('A polygon has at least three corners.', { kind: 'warn' }); a.points.splice(i, 1); areaChanged(); tell(); return undefined; } })));
      for (let i = 0; i < n; i++) {
        const q = a.points[(i + 1) % n];
        const mid = [rd((a.points[i][0] + q[0]) / 2), rd((a.points[i][1] + q[1]) / 2)];
        g.append(grip(ctx.pt(...mid), 'Drag to add a corner here', 'copy', 'mid', () => {
          if (a.points.length >= AREA_VERTICES_AT_MOST) return toast(`A polygon has at most ${AREA_VERTICES_AT_MOST} corners.`, { kind: 'bad' });
          a.points.splice(i + 1, 0, mid);
          return startDrag((x, y) => { a.points[i + 1] = [x, y]; });
        }));
      }
    } else if (a.shape === 'rect') {
      rectCorners(a).forEach((p, i) => g.append(grip(ctx.pt(...p), `Corner ${i + 1} of the rectangle`, i % 2 ? 'nesw-resize' : 'nwse-resize', 'vtx', () => {
        const fixed = rectCorners(a)[(i + 2) % 4];
        startDrag((x, y) => { const r = rectBetween(fixed, x, y); if (r) { a.a = r.a; a.b = r.b; } });
      })));
    } else {
      const [cx, cy] = ctx.pt(a.x, a.y);
      g.append(grip([cx + Math.max(4, radiusUnits(a, ctx)), cy], 'Drag to change the radius', 'ew-resize', 'vtx', () => startDrag((x, y) => {
        const r = radiusBetween(a.x, a.y, x, y, { geo, aspect });
        a.r = geo ? Math.round(clamp(r, 1, radiusMost(true))) : round(clamp(r, 0.005, radiusMost(false)), 4);
      })));
    }
    return g;
  }

  // Drawing: a polygon by clicking corners (a click on the first, a double-click or Enter ends it), a rectangle and a circle by dragging.
  let selectBtn = null;
  let plusBtn = null;
  function setTool(next) {
    if (!editing) return;
    drawTool = next;
    draft = next ? { shape: next === 'scale' ? 'polygon' : next, points: [], cur: null } : null; // a length is measured as the first side of a polygon
    stage.classList.toggle('drawing', !!next);
    surface?.panning(!(next === 'rect' || next === 'circle'));
    surface?.doubleClicks(!next); // it ends a polygon
    selectBtn?.setAttribute('aria-pressed', String(!next));
    plusBtn?.setAttribute('aria-pressed', String(!!next && next !== 'scale')); // what is drawn was chosen there
    scaleBtn?.setAttribute('aria-pressed', String(next === 'scale'));
    if (next && selected) choose(null);
    setHint();
    drawCones();
    if (next) stage.focus({ preventScroll: true });
  }
  const ITEM_LISTS = ['cameras', 'links', 'things', 'places', 'areas', 'points', 'movers'];
  /** What to do next, in a line: for the tool or the item in hand, and on a map with nothing on it. */
  function setHint() {
    const text = drawTool === 'polygon' ? 'Click to put down corners. Click the first corner, double-click or press Enter to finish. Esc cancels.'
      : drawTool === 'rect' ? 'Drag from one corner to the opposite one. Esc cancels.'
        : drawTool === 'scale' ? 'Click the two ends of something whose length you know, for example a wall. Esc cancels.'
        : drawTool === 'circle' ? 'Drag from the middle to the edge. Esc cancels.'
          : selected?.type === 'area' && editing ? 'Drag the shape to move it, the dots to change it. The arrow keys move it, Delete removes it.'
            : selCamera()?.cone && !coneInReach(selCamera()) ? 'Zoom in on the camera to see and change its view cone.'
              : selCamera()?.cone ? `${metresAcross() ? `Reaches ${round(selCamera().cone.range * metresAcross(), 1)} m. ` : ''}The middle of the arc lengthens, its end widens, the dot beyond turns.`
              : editing && !selected && !ITEM_LISTS.some((k) => items[k].length) ? `Drag cameras from the tree onto the ${geo ? 'map' : 'plan'}, or add something with the plus on the left.` : '';
    hint.hidden = !text;
    hint.replaceChildren(...(text ? [icon('info'), text] : []));
  }
  function addArea(shape) {
    if (items.areas.length >= limits.areas) { toast(`A map holds at most ${limits.areas} areas.`, { kind: 'bad' }); return; }
    const n = items.areas.length;
    const a = { id: newId(), name: `Area ${n + 1}`, colour: AREA_COLOURS[n % AREA_COLOURS.length], ...shape };
    items.areas.push(a);
    setTool(null);
    choose({ type: 'area', id: a.id });
    tell();
    panel?.focus();
  }
  function finishPolygon() {
    if (!draft || draft.shape !== 'polygon') return;
    const points = draft.points.filter((p, i, all) => i === 0 || p[0] !== all[i - 1][0] || p[1] !== all[i - 1][1]); // the second click of a double-click puts down the same corner
    if (points.length < 3) { toast('A polygon needs at least three corners.', { kind: 'warn' }); return; }
    addArea({ shape: 'polygon', points });
  }
  function drawClick(e) {
    if ((drawTool !== 'polygon' && drawTool !== 'scale') || !draft) return;
    const p = dataAt(e);
    if (!p) return;
    if (drawTool === 'scale' && draft.points.length) {
      const [x, y] = draft.points[0];
      const units = Math.hypot(p[0] - x, (p[1] - y) / aspect) * plan.width;
      if (units > 0) { setTool(null); askScale(units); }
      return;
    }
    if (draft.points.length >= 3) {
      const ctx = areaCtx();
      const [fx, fy] = ctx.pt(...draft.points[0]);
      const [px, py] = ctx.pt(...p);
      if (Math.hypot(fx - px, fy - py) < 10 * ctx.k) { finishPolygon(); return; }
    }
    if (draft.points.length >= AREA_VERTICES_AT_MOST) { toast(`A polygon has at most ${AREA_VERTICES_AT_MOST} corners.`, { kind: 'bad' }); return; }
    draft.points.push(p);
    draft.cur = p;
    drawAreas();
  }
  wrap.addEventListener('pointerdown', (e) => {
    if (!editing || (drawTool !== 'rect' && drawTool !== 'circle') || e.button !== 0 || e.target.closest('.mp-panel, .mp-hand')) return;
    const first = dataAt(e);
    if (!first) return;
    e.preventDefault();
    draft.points = [first];
    draft.cur = first;
    let far = false;
    const move = (m) => {
      if (!draft?.points.length) return; // Esc took the drawing back while the hand still drags
      const p = dataAt(m, true);
      if (!p) return;
      draft.cur = p;
      far ||= Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) > 4;
      drawAreas();
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      ending.delete(up);
      lastDrag = performance.now();
      if (dead || !draft?.points.length) return;
      const to = draft.cur;
      if (!far || !to) { draft.points = []; draft.cur = null; drawAreas(); return; }
      if (drawTool === 'rect') {
        const r = rectBetween(first, to[0], to[1]);
        if (r) addArea({ shape: 'rect', ...r }); else { draft.points = []; drawAreas(); }
      } else {
        const r = radiusBetween(first[0], first[1], to[0], to[1], { geo, aspect });
        addArea({ shape: 'circle', x: first[0], y: first[1], r: geo ? Math.round(clamp(r, 1, radiusMost(true))) : round(clamp(r, 0.005, radiusMost(false)), 4) });
      }
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
    ending.add(up);
  });
  // The rubber band of a polygon being drawn, and the area under the pointer (a pointer cursor, a stronger fill) where nothing is drawn.
  wrap.addEventListener('pointermove', (e) => {
    if (dragging || moveFrame) return;
    const at2 = { clientX: e.clientX, clientY: e.clientY };
    const onItem = !!e.target.closest('button, .mp-hand, .mp-areadrag');
    moveFrame = requestAnimationFrame(() => {
      moveFrame = 0;
      if (dead) return;
      if (editing && (drawTool === 'polygon' || drawTool === 'scale') && draft?.points.length) { draft.cur = dataAt(at2, true); drawAreas(); return; }
      const hit = drawTool || onItem ? null : areaAt(at2);
      if ((hit?.id || null) === hotId) return;
      hotId = hit?.id || null;
      for (const g of areaLayer.children) g.classList.toggle('hot', g.dataset.id === hotId);
      wrap.classList.toggle('over-area', !!hit);
    });
  });
  wrap.addEventListener('pointerleave', () => { if (hotId) { hotId = null; for (const g of areaLayer.children) g.classList.remove('hot'); wrap.classList.remove('over-area'); } });
  stage.addEventListener('dblclick', (e) => { if (editing && drawTool === 'polygon' && !e.target.closest('.mp-panel, button')) finishPolygon(); });
  stage.addEventListener('keydown', (e) => {
    const typing = e.target.closest?.('input, textarea, ak-field, ak-select, ak-switch, ak-seg');
    if (typing) return;
    const closer = { '+': 1, '=': 1, '-': -1 }[e.key];
    if (closer && !e.ctrlKey && !e.metaKey && !e.altKey) { e.preventDefault(); e.stopPropagation(); if (geo) surface.zoomBy(closer); else setZoom(zoom + closer * (map.drawing ? Math.max(0.25, zoom / 4) : 0.25)); return; }
    if (!editing && e.key !== 'Escape') return;
    if (e.key === 'Escape' && (draft?.points.length || drawTool)) { e.preventDefault(); e.stopPropagation(); if (draft?.points.length) { draft.points = []; draft.cur = null; drawAreas(); } else setTool(null); return; }
    if (e.key === 'Escape' && selected?.type === 'area') { e.stopPropagation(); choose(null); return; }
    if (e.key === 'Enter' && drawTool === 'polygon') { e.preventDefault(); finishPolygon(); return; }
    if (e.key === 'Backspace' && drawTool === 'polygon' && draft?.points.length) { e.preventDefault(); draft.points.pop(); drawAreas(); return; }
    if (editing && e.key === 'Delete' && selected?.type === 'mover' && !drawTool) { e.preventDefault(); remove(); return; }
    const a = selArea();
    if (!editing || !a || drawTool) return;
    if (e.key === 'Delete') { e.preventDefault(); remove(); return; }
    const step = e.shiftKey ? 5 : 1;
    const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
    if (!by || e.target !== stage || (geo && !surface.isReady())) return;
    e.preventDefault();
    const [cx, cy] = areaCentre(a);
    let dx;
    let dy;
    if (geo) { // a map moves by pixels of the screen
      const [px, py] = surface.project(cx, cy);
      const [nx, ny] = surface.unproject(px + by[0] * 8, py + by[1] * 8);
      [dx, dy] = [nx - cx, ny - cy];
    } else [dx, dy] = [by[0] * 0.01, by[1] * 0.01];
    const m = moved(copyOf(a), dx, dy, geo);
    for (const k of ['x', 'y', 'a', 'b', 'points']) if (k in m) a[k] = k === 'points' ? m[k].map(([x, y]) => [rd(x), rd(y)]) : Array.isArray(m[k]) ? m[k].map((v) => rd(v)) : rd(m[k]);
    areaChanged();
    tell();
  });

  /** The panel of an area in the editor: its name, its colour, how many cameras lie in it. */
  function areaPanel(a) {
    const name = h('ak-field', { label: 'Name', value: a.name, maxlength: '100' });
    name.addEventListener('input', () => { a.name = String(name.value || '').trim() || a.name; drawAreas(); title.firstChild.textContent = a.name; tell(); });
    const colours = h('div', { class: 'mp-sws', role: 'radiogroup', 'aria-label': 'Colour' }, AREA_COLOURS.map((c, i) => {
      const b = h('button', { type: 'button', class: 'mp-swb', role: 'radio', 'aria-checked': String(colourOf(a) === c), 'aria-label': `Colour ${i + 1}`, title: `Colour ${i + 1}` });
      b.style.setProperty('--ac', c);
      b.addEventListener('click', () => { a.colour = c; for (const o of colours.children) o.setAttribute('aria-checked', String(o === b)); swatchEl.style.setProperty('--ac', c); drawAreas(); tell(); });
      return b;
    }));
    const swatchEl = swatch(a);
    const title = h('span', { class: 'grow' }, a.name);
    const count = h('div', { class: 'mp-note' });
    const sync = () => { const n = camsIn(a).length; count.textContent = `${n ? countWords(n) : 'No cameras'} inside. ${a.shape === 'circle' ? (geo ? `Radius ${Math.round(a.r)} m.` : `Radius ${round(a.r * 100, 1)} % of the width.`) : `${shapeWord(a)[0].toUpperCase()}${shapeWord(a).slice(1)}.`}`; };
    sync();
    const del = h('button', { type: 'button', class: 'pill small danger', onclick: remove }, icon('trash'), 'Remove the area');
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `Area ${a.name}` }, h('h4', {}, swatchEl, title, close), name,
      h('div', { class: 'mp-f' }, h('span', {}, 'Colour'), colours), count, del);
    return { el, sync, focus: () => { name.focus?.(); name.select?.(); } };
  }

  /** The panel of an area in the Viewing mode: the cameras inside with their state, and a button that opens them as a live grid. */
  function areaViewPanel(a) {
    const inside = camsIn(a);
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close the area', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const parts = inside.map((c) => ({ c, dot: h('span', {}, h('i', { class: 'mp-dot' })), word: h('small', {}) }));
    const rows = parts.map(({ c, dot, word }) => h('button', { type: 'button', class: 'mp-row', onclick: () => jump({ type: 'camera', id: c.id }) }, dot,
      h('span', { class: 'grow' }, h('span', { class: 'mp-rt' }, cameraName(c.camera)), word)));
    const sync = () => { for (const { c, dot, word } of parts) { const st = state(c.camera); dot.className = `mp-st ${st}`; word.textContent = STATE_WORDS[st]; } };
    sync();
    const ids = [...new Set(inside.map((c) => c.camera))];
    const show = h('button', { type: 'button', class: 'pill small', onclick: () => fitArea(a) }, mi('fit'), 'Show');
    const grid = openGrid ? h('button', { type: 'button', class: 'pill primary', disabled: ids.length ? null : true, onclick: () => openGrid(ids, a) }, mi('grid'), 'Open as live grid') : null;
    const el = h('div', { class: 'mp-panel mp-ap mp-area-view', role: 'region', 'aria-label': `Area ${a.name}` }, h('h4', {}, swatch(a), h('span', { class: 'grow' }, a.name), close),
      h('div', { class: 'mp-note' }, inside.length ? `${countWords(inside.length)} inside` : 'No cameras in this area.'),
      rows.length ? h('div', { class: 'mp-rows' }, rows) : null, h('div', { class: 'mp-acts' }, grid, show));
    return { el, sync, focus: () => {} };
  }
  /** Brings an area into view: the map fits its box, a plan scrolls to its middle. */
  function fitArea(a) {
    if (geo) { if (surface.isReady()) surface.fit(areaBounds(a, { geo, aspect }), { max: 19 }); return; }
    const [x, y] = areaCentre(a);
    look({ x, y });
  }

  // ---------- tools

  const tool = (name, label, run, extra = {}) => h('button', { type: 'button', class: 'mp-tb', 'data-tip': label, 'aria-label': label, onclick: run, ...extra }, mi(name));
  /** A map: every camera and link in view, or the world where there is none. */
  const fitAll = (animate = true) => {
    if (!surface.isReady()) return;
    const box = boundsOf([...items.cameras, ...items.links, ...items.things, ...items.points, ...moving()]);
    if (box) surface.fit(box, { max: 17, animate }); else surface.look({ x: 10, y: 30, zoom: 1.5 });
  };
  const fit = tool(geo ? 'fit' : 'zoom-reset', geo ? 'Show everything' : 'Default zoom', () => { leave(); if (geo) fitAll(); else goHome(); });
  fitBtn = fit;
  homeSync();
  // The editor of a plan: what is in sight becomes the default view, or the whole plan is it again.
  const viewBtn = geo ? null : tool('view-set', 'Default view', () => {
    const b = viewBtn.getBoundingClientRect();
    const set = (view, said) => { if (view) items.view = view; else delete items.view; homeSync(); tell(); toast(said, { kind: 'ok' }); };
    menuAt(b.right + 8, b.top, [
      { label: 'Use what is in sight as the default', icon: 'check', disabled: atHome, run: () => set(zoom === 1 ? null : viewNow(), 'The plan opens like this once it is saved') },
      items.view ? { label: 'Use the whole plan as the default', icon: 'image', run: () => { set(null, 'The plan opens as a whole once it is saved'); goHome(); } } : null,
    ], 'Default view');
  }, { 'aria-haspopup': 'menu' });
  // Where the map looked before each jump (a saved position, a find, a bubble, a link to a place of this map, everything): one step back each.
  const left = [];
  const backBtn = tool('back', 'Back to the last position', () => {
    const here = JSON.stringify(viewNow());
    let p = left.pop();
    while (p && left.length && JSON.stringify(p) === here) p = left.pop(); // a jump to where it was already is no step
    backBtn.hidden = !left.length;
    if (p) look(p);
  });
  backBtn.hidden = true;
  function leave() {
    const here = viewNow();
    if (!here) return;
    left.push(here);
    if (left.length > 20) left.shift();
    backBtn.hidden = false;
  }
  function go(p) { leave(); look(p); }
  // The base map of a geographic map (streets, satellite …); there only when there is more than one to choose from.
  const baseBtn = geo ? tool('basemap', 'Base map', () => {
    const b = baseBtn.getBoundingClientRect();
    const { items: all, now } = surface.baseMaps();
    menuAt(b.right + 8, b.top, all.map((t) => ({ label: t.name, icon: t.id === now ? 'check' : '', run: () => surface.chooseBase(t.id) })), 'Base map');
  }, { 'aria-haspopup': 'menu', hidden: true }) : null;
  // The map as a globe, kept in this browser; never in the editor, which reckons with a flat map.
  const globeBtn = geo && !editing ? tool('globe', 'Globe', () => { const on = !surface.isGlobe(); surface.globe(on); keep('oxc.map.globe', on ? '1' : null); globeBtn.setAttribute('aria-pressed', String(on)); }, { 'aria-pressed': 'false' }) : null;
  // The layers of a drawing: the administrator sets which show, each user may show others in this browser.
  const shownLayers = () => { const set = new Map(items.layers || []); return plan.layers.map(([name, on], i) => own.get(i) ?? set.get(name) ?? on); };
  function layersChanged() { texts = null; drawing.layers(shownLayers()); layers?.sync(); }
  function closeLayers() { layers?.el.remove(); layers = null; drawing?.light(-1); layersBtn.setAttribute('aria-pressed', 'false'); }
  const setLayers = (all) => {
    if (editing) {
      const set = new Map(items.layers || []);
      for (const [i, on] of all) { const [name, there] = plan.layers[i]; if (on === there) set.delete(name); else set.set(name, on); }
      if (set.size) items.layers = [...set]; else delete items.layers;
      tell();
    } else {
      const set = new Map(items.layers || []);
      for (const [i, on] of all) { const [name, there] = plan.layers[i]; if (on === (set.get(name) ?? there)) own.delete(i); else own.set(i, on); }
      keepOwnLayers(map.picture, own);
    }
    layersChanged();
  };
  const layersBtn = tool('floors', 'Layers', () => {
    if (layers) { closeLayers(); return; }
    choose(null);
    layers = layerPanel(plan, { shown: shownLayers, set: setLayers, light: drawing.light, close: () => { closeLayers(); layersBtn.focus(); },
      reset: editing ? { label: 'As in the file', there: () => !!items.layers, run: () => { delete items.layers; tell(); layersChanged(); } }
        : { label: 'As it was set', there: () => own.size > 0, run: () => { own.clear(); keepOwnLayers(map.picture, own); layersChanged(); } } });
    rcol.prepend(layers.el);
    layersBtn.setAttribute('aria-pressed', 'true');
  }, { 'aria-pressed': 'false', hidden: true });
  // The scale of a drawing: a length one knows says how many metres one of its units is.
  function setScale(metre) { if (metre) items.metre = metre; else delete items.metre; drawScale(); setHint(); tell(); }
  function askScale(units) {
    const guess = units * (items.metre || metreGuess(plan));
    const field = h('ak-field', { label: 'Length in metres', value: guess ? String(round(guess, 2)) : '', inputmode: 'decimal', maxlength: '20' });
    return formDialog({ title: 'How long is this line?', body: [field], primary: { label: 'Use', run: () => {
      const metres = Number(String(field.value || '').trim().replace(',', '.'));
      if (!(metres > 0 && metres <= 100000)) throw new Error('The length is a number of metres above 0.');
      if (!dead) setScale(Number((metres / units).toPrecision(8)));
    } } });
  }
  const scaleBtn = editing && !geo ? tool('ruler', 'Scale', () => {
    if (drawTool === 'scale') { setTool(null); return; }
    if (!items.metre) { setTool('scale'); return; }
    const b = scaleBtn.getBoundingClientRect();
    menuAt(b.right + 8, b.top, [{ label: 'Measure again', icon: 'edit', run: () => setTool('scale') }, { label: 'Remove the scale', icon: 'trash', run: () => setScale(0) }], 'Scale');
  }, { 'aria-pressed': 'false', hidden: true }) : null;
  /** There is another drawing, or none. */
  function planChanged() {
    closeLayers();
    if (drawTool === 'scale') setTool(null);
    layersBtn.hidden = !plan || usedLayers(plan).length < 2;
    if (scaleBtn) scaleBtn.hidden = !plan;
    if (plan) layersChanged();
  }
  // The saved positions of this map, to go to one; there only when there is one.
  const spotsBtn = tool('pin', 'Saved positions', async () => {
    const show = (p) => { go(p); if (editing) choose({ type: 'place', id: p.id }); };
    if (items.places.length > PLACES_IN_MENU) {
      const got = await pickDialog({ title: 'Saved positions', primary: 'Go there', need: 'Choose a position.', many: false, placeholder: 'Search positions…', empty: 'No position matches.', label: 'Saved positions',
        before: map.left ? h('div', { class: 'mp-note' }, `${map.left} more locations of Smart Map are not shown: there are too many.`) : null, items: items.places.map((p) => ({ id: p.id, name: p.name, icon: 'star' })) });
      const p = !dead && got?.[0] && items.places.find((x) => x.id === got[0].id);
      if (p) show(p);
      return;
    }
    const b = spotsBtn.getBoundingClientRect();
    menuAt(b.right + 8, b.top, items.places.map((p) => ({ label: p.name, run: () => show(p) })), 'Saved positions');
  }, { 'aria-haspopup': 'menu' });
  const placesChanged = () => { spotsBtn.hidden = !items.places.length; };
  placesChanged();
  const historyBtn = h('button', { type: 'button', class: 'mp-tb', hidden: true }, icon('history'));
  if (editing) {
    selectBtn = tool('select', 'Select', () => setTool(null), { 'aria-pressed': 'true' });
    plusBtn = tool('plus', 'Add', () => {
      setTool(null);
      const b = plusBtn.getBoundingClientRect();
      menuAt(b.right + 8, b.top, [...adds, { label: 'Draw an area', icon: 'edit', items: [
        { label: 'Polygon', run: () => setTool('polygon') }, { label: 'Rectangle', run: () => setTool('rect') }, { label: 'Circle', run: () => setTool('circle') }] }], 'Add');
    }, { 'aria-haspopup': 'menu' });
    fill(toolsEl, selectBtn, plusBtn, h('hr'), fit, viewBtn, scaleBtn, layersBtn, baseBtn, spotsBtn, backBtn);
  } else fill(toolsEl, fit, layersBtn, baseBtn, globeBtn, spotsBtn, backBtn, historyBtn);
  if (globeBtn && kept('oxc.map.globe')) surface.ready.then((ok) => { if (ok) { surface.globe(true); globeBtn.setAttribute('aria-pressed', 'true'); } });
  // The wheel zooms a plan towards the pointer and a drag of the empty ground moves it, as on a map, which does both itself.
  if (!geo) {
    canvas.addEventListener('wheel', (e) => { e.preventDefault(); if (e.deltaY) setZoom(zoom * Math.exp(-clamp(e.deltaY * (e.deltaMode ? 33 : 1), -100, 100) * 0.0015), e); }, { passive: false });
    canvas.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || e.pointerType === 'touch' || drawTool || zoom <= 1 || e.target.closest('button, .mp-hand, .mp-areadrag')) return;
      const box = canvas.getBoundingClientRect();
      if (e.clientX - box.left > canvas.clientWidth || e.clientY - box.top > canvas.clientHeight) return; // its scroll bars
      const from = { x: e.clientX, y: e.clientY, left: canvas.scrollLeft, top: canvas.scrollTop };
      let far = false;
      const move = (m) => {
        far ||= Math.hypot(m.clientX - from.x, m.clientY - from.y) > 4;
        if (far) { canvas.scrollLeft = from.left + from.x - m.clientX; canvas.scrollTop = from.top + from.y - m.clientY; }
      };
      const up = () => { window.removeEventListener('pointermove', move); window.removeEventListener('pointerup', up); window.removeEventListener('pointercancel', up); ending.delete(up); if (far) lastDrag = performance.now(); };
      window.addEventListener('pointermove', move);
      window.addEventListener('pointerup', up);
      window.addEventListener('pointercancel', up);
      ending.add(up);
    });
  }

  // ---------- search: what is on this map by name, the other maps, and (a geographic map with a search address) places

  const timers = new Set();
  const later = (fn, ms) => { const t = setTimeout(() => { timers.delete(t); fn(); }, ms); timers.add(t); return t; };
  const pinLayer = h('div', { class: 'mp-clusters' });
  let pin = null; // { x, y, name }: the place that was found, for a while
  let pinTimer = 0;
  const drawPin = () => {
    pinLayer.replaceChildren();
    if (!pin || !surface?.isReady()) return;
    const [px, py] = surface.project(pin.x, pin.y);
    const box = h('div', { class: 'mp-pm', style: `left:${px}px;top:${py}px` }, h('div', { class: 'mp-pin', role: 'img', 'aria-label': `Place: ${pin.name}` }, mi('place'), h('span', {}, pin.name)));
    pinLayer.append(box);
  };
  const found = (id) => {
    const b = markers.querySelector(`[data-id="${CSS.escape(id)}"]`);
    if (!b) return;
    b.classList.add('found');
    later(() => b.classList.remove('found'), 2400);
  };
  const jump = (item) => {
    if (item.type === 'area') {
      const a = areaOf(item.id);
      if (!a) return;
      leave();
      choose({ type: 'area', id: a.id });
      fitArea(a);
      return;
    }
    let target = itemOf(item);
    if (!target) return;
    if (item.type === 'mover') {
      target = spotOf(target);
      if (!target) { if (editing) choose({ type: 'mover', id: item.id }); return; } // no position yet: only its panel
    }
    leave();
    if (item.type === 'place') { look(target); if (editing) choose({ type: 'place', id: target.id }); return; }
    if (editing) choose({ type: item.type, id: item.id });
    if (geo) surface.flyTo(target.x, target.y, 17);
    else look({ x: target.x, y: target.y, zoom: 2 });
    later(() => { if (!dead) found(item.id); }, geo ? 700 : 100);
  };
  const lookUp = async (text) => {
    const r = await get(`viewing/mapsearch?q=${encodeURIComponent(text)}`);
    if (!r.available) throw new Error('No search address is set under Tile Servers, so places cannot be looked up.');
    return (r.results || []).map((p) => ({ label: p.name, sub: `${Math.abs(p.lat).toFixed(4)}° ${p.lat < 0 ? 'S' : 'N'}, ${Math.abs(p.lon).toFixed(4)}° ${p.lon < 0 ? 'W' : 'E'}`, icon: 'pin', data: p }));
  };
  /** The texts of the layers that show (rooms, for the most part), by name; there can be many, so they are kept until the layers change. */
  const drawnTexts = () => {
    const shown = shownLayers();
    return texts ??= plan.texts.filter((t) => shown[t[0]]).map((t) => ({ label: t[8].replace(/\s+/g, ' ').trim(), icon: 'note', data: { type: 'text', x: t[1] / plan.w, y: t[2] / plan.h } })).filter((t) => t.label).sort((a, b) => a.label.localeCompare(b.label));
  };
  const finder = searchBox({
    groups: () => [
      { title: 'Cameras', icon: 'cam', items: items.cameras.map((c) => ({ label: cameraName(c.camera), icon: camGlyph(c.kind, state(c.camera)), data: { type: 'camera', id: c.id } })) },
      { title: 'Links', icon: 'link', items: items.links.map((l) => ({ label: l.name, icon: (editing ? brokenLink(l, maps()) : l.gone) ? 'link-off' : linkIcon(l.icon), data: { type: 'link', id: l.id } })) },
      { title: 'Other items', icon: 'plugin', items: items.things.map((t) => ({ label: t.name, icon: thingIcon(t), data: { type: 'thing', id: t.id } })) },
      { title: 'Data points', icon: 'database', items: items.points.map((i) => { const p = pointOf(i); return { label: shownName(p) || (pointValues ? POINT_GONE : 'Data point'), icon: !p && pointValues ? 'link-off' : 'database', data: { type: 'point', id: i.id } }; }) },
      { title: 'Moving items', icon: 'pin', items: items.movers.filter((i) => editing || spotOf(i)).map((i) => { const p = moverPoint(i); const read = !!moverValuesNow(); return { label: shownName(p) || (read ? POINT_GONE : 'Moving item'), sub: p && !spotOf(i) ? 'no position yet' : '', icon: !p && read ? 'link-off' : i.icon || 'pin', data: { type: 'mover', id: i.id } }; }) },
      { title: 'Saved positions', icon: 'pin', items: items.places.map((p) => ({ label: p.name, icon: 'pin', data: { type: 'place', id: p.id } })) },
      { title: 'Areas', icon: 'area', items: items.areas.map((a) => ({ label: a.name, icon: 'area', data: { type: 'area', id: a.id } })) },
      ...(plan ? [{ title: 'Texts of the drawing', icon: 'note', typed: 30, items: drawnTexts() }] : []),
      ...(geo && search?.maps?.() ? [{ title: 'Maps', icon: 'map', items: search.maps().filter((m) => m.id !== map.id).map((m) => ({ label: m.name, icon: m.kind === 'geo' ? 'map' : 'building', data: { type: 'map', id: m.id } })) }] : []),
    ],
    onPick: (item, kind) => {
      if (kind === 'places') {
        const p = item.data;
        pin = { x: p.lon, y: p.lat, name: item.label.split(',')[0] };
        drawPin();
        leave();
        if (p.box) surface.fit([[p.box[0], p.box[1]], [p.box[2], p.box[3]]], { max: 17 }); else surface.flyTo(p.lon, p.lat, 14);
        clearTimeout(pinTimer);
        timers.delete(pinTimer);
        pinTimer = later(() => { pin = null; drawPin(); }, 12000);
      } else if (item.data.type === 'text') go({ x: item.data.x, y: item.data.y, zoom: Math.max(zoom, 4) });
      else if (item.data.type === 'map') search?.open(item.data.id);
      else jump(item.data);
    },
  });
  stage.append(finder.el);
  if (geo) {
    wrap.append(pinLayer);
    surface.ready.then((ok) => {
      if (dead || !ok) return;
      layout();
      fitAll(false);
      if (items.movers.length && !boundsOf([...items.cameras, ...items.links, ...items.things, ...items.points, ...moving()])) opened = JSON.stringify(viewNow());
      if (surface.canSearch()) finder.usePlaces(lookUp);
    });
  }

  setPicture();
  readTails();
  drawMarkers();
  drawCones();
  if (editing) drawPanel();
  if (!geo && items.view) goHome();

  return {
    el: stage,
    /** What the editor holds now (a copy). */
    items: () => copyOf(items),
    addLink, addThings, addPoint, addMover, savePlace, newId, look, go,
    /** The Viewing mode, a map in a tab of its own: with a data point on it, it can be looked back at; the bar goes into `host`. */
    history(host, kept) {
      if (editing || !(items.points.length || items.movers.length)) return;
      historyBtn.hidden = false;
      lookedBack = lookBack(historyBtn, host, kept, { moment: momentIs, show: showAt });
    },
    /** The states of the inputs and outputs, by id. */
    showIo(states) {
      ioStates = states;
      for (const t of items.things) {
        const b = boxes.get(t.id)?.firstElementChild;
        const io = states.get(t.item);
        if (!b || !io) continue;
        b.classList.remove('active', 'inactive', 'unavailable');
        b.classList.add(io);
        const says = `${thingWord(t)}, ${ioWord(io)}`;
        b.title = says;
        b.setAttribute('aria-label', `${t.name}, ${says}`);
      }
    },
    /** Cameras put at the middle of the plan, or of what a map shows now (the keyboard's way to place them). */
    addHere(devices) {
      const here = geo ? (surface.isReady() ? surface.view() : null) : { x: 0.5, y: 0.5 };
      if (here) addCameras(devices, here.x, here.y);
    },
    /** Draws what the editor holds as `next`: after Discard, or when the page took another version. */
    load(next) { items = copyOf(next); if (selected && !itemOf(selected)) selected = null; if (drawTool) setTool(null); placesChanged(); drawMarkers(); drawCones(); drawPanel(); homeSync(); if (plan) layersChanged(); if (!geo) drawScale(); },
    /** A new picture (the token of the map changed). */
    pictureChanged(next) { map = next; setPicture(true); goHome(); }, // where one looked, and how near, was of the one before
    /** The drawing that is its ground; null when that is a picture, or is not read yet. */
    drawing: () => plan,
    /** The states of the cameras changed: the colours of markers and cones. */
    refreshStates() {
      for (const c of items.cameras) {
        const b = boxes.get(c.id)?.firstElementChild;
        if (!b) continue;
        const st = state(c.camera);
        b.className = `mp-cam ${st}${selected?.id === c.id ? ' selcam' : ''}`;
        b.replaceChildren(...markerParts(c));
        b.setAttribute('aria-label', cameraLabel(c));
      }
      if (geo) layout(); else { drawCones(); queueLabels(); }
      if (!editing && selected?.type === 'area') panel?.sync(); // the states in the list of the area
    },
    /** Saved positions became locations of Smart Map: old id -> the id Milestone gave. */
    shared(ids) {
      items = sharedAs(items, ids, map.id);
      if (ids[selected?.id]) selected = { ...selected, id: ids[selected.id] };
      drawMarkers(); // the links are others now
      drawCones();
      if (selected) drawPanel();
      tell();
    },
    /** Names became known: the labels again. */
    redraw() { drawMarkers(); drawCones(); drawPanel(); },
    stop() { dead = true; stopPoints?.(); stopMovers?.(); stopReadings(); lookedBack?.stop(); cancelAnimationFrame(glideFrame); drawing?.stop(); cancelAnimationFrame(moveFrame); cancelAnimationFrame(labelFrame); cancelAnimationFrame(sightFrame); clearTimeout(labelTimer); watch.disconnect(); sideWatch.disconnect(); hideCard(); surface?.stop(); finder.stop(); for (const t of timers) clearTimeout(t); timers.clear(); for (const up of [...ending]) up(); },
  };
}
