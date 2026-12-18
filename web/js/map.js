// The map of the Viewing mode (AGENTS.md 4.5, 6.19): a tab of its own with the tiles of the tile server the user's
// Smart Client profile names (none: the plain surface, and why in its corner), the cameras the user may see where
// Milestone places them, each with what it covers, and the saved locations of Smart Map to go to. Drawn here: a raster
// map in Web Mercator, no library. Only read; a press on a camera opens it in a tab of its own.
//
//   mapView({ cameras, states, open })
//     .el            the page
//     .shown(on)     it is in sight (read then, and again every five minutes while it is)
//     .paint()       how the cameras are changed (states of view.js)
//     .destroy()
import { h, icon, kept, keep } from './util.js';
import { menuAt } from './ui.js';
import { get } from './api.js';
import { CAM_TONE, onReset } from './state.js';
import { liveView } from './live.js';

const TILE = 256;
const ZOOM_MIN = 1;
const ZOOM_MAX = 20;
const AGAIN = 300_000;
const EARTH = 6_378_137; // metres, the sphere of Web Mercator
const WORD = { online: 'Online', offline: 'Offline', unlicensed: 'Not licensed', disabled: 'Disabled', unknown: 'State unknown' };
const SVG = 'http://www.w3.org/2000/svg';
const SHARED_FOR = 30_000;
const LAYER_KEY = 'oxc.map.layer'; // the layer chosen in this browser: its address, or 'none'
const GROUP = 40; // px: cameras closer than this on the screen are one mark with their number
const PEEK_AFTER = 250; // ms the pointer rests on a camera before its picture is shown
const PEEK_W = 240;
const PEEK_H = 135 + 24; // the picture in 16:9 and a line of name and state
let shared = null; // { at, reading }: one reading of viewing/map for every map of the page, kept 30 s

function readShared() {
  if (!shared || Date.now() - shared.at > SHARED_FOR) {
    const mine = { at: Date.now(), reading: get('viewing/map') };
    mine.reading.catch(() => { if (shared === mine) shared = null; });
    shared = mine;
  }
  return shared.reading;
}
onReset(() => { shared = null; });

/** Where a place lies on the whole world at zoom z, in pixels. */
const worldX = (lon, z) => ((lon + 180) / 360) * TILE * 2 ** z;
function worldY(lat, z) {
  const s = Math.sin((Math.max(-85.0511, Math.min(85.0511, lat)) * Math.PI) / 180);
  return (0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI)) * TILE * 2 ** z;
}
const lonOf = (x, z) => (x / (TILE * 2 ** z)) * 360 - 180;
const latOf = (y, z) => (Math.atan(Math.sinh(Math.PI * (1 - (2 * y) / (TILE * 2 ** z)))) * 180) / Math.PI;
/** Metres one pixel covers at a latitude and zoom. */
const metres = (lat, z) => (Math.cos((lat * Math.PI) / 180) * 2 * Math.PI * EARTH) / (TILE * 2 ** z);

export function mapView({ cameras = () => new Map(), states = () => null, open = () => {} } = {}) {
  let dead = false;
  let inSight = false;
  let timer = null;
  let asked = 0;
  let data = null; // { background: { address } | { why }, layers: [{ name, address }], cameras, locations }
  let error = '';
  let view = null; // { lon, lat, z }: the middle of the map and its zoom
  let drag = null;
  const tiles = new Map(); // "z/x/y" → img, those in sight
  let peek = null; // { id, card, live }: the card of the camera under the pointer or with the focus
  let peekTimer = null;

  const tileBox = h('div', { class: 'mp-tiles' });
  const shapes = document.createElementNS(SVG, 'svg');
  shapes.setAttribute('class', 'mp-shapes');
  shapes.setAttribute('aria-hidden', 'true');
  const marks = h('div', { class: 'mp-marks' });
  const host = h('span', { class: 'mp-host' });
  const peekBox = h('div', { class: 'mp-peeks' });
  const pane = h('div', { class: 'mp-pane', tabindex: '0', role: 'application', 'aria-label': 'Map. Arrow keys move it, plus and minus zoom.' }, tileBox, shapes, marks, peekBox, host);
  // Go to (top left): all cameras and the locations saved in Smart Map, as a menu. Zoom (bottom right): + over −.
  const go = h('button', { class: 'mp-go', type: 'button', 'aria-haspopup': 'menu' }, icon('pin', 'mp-i'), h('span', {}, 'Go to'), icon('chevron', 'mp-i mp-down'));
  const zoomIn = h('button', { class: 'mp-z', type: 'button', 'aria-label': 'Zoom in', 'data-tip': 'Zoom in' }, '+');
  const zoomOut = h('button', { class: 'mp-z', type: 'button', 'aria-label': 'Zoom out', 'data-tip': 'Zoom out' }, '−');
  const zoomBox = h('div', { class: 'mp-zoom' }, zoomIn, zoomOut);
  // Layers (beside Go to): the tile servers of the Smart Client profiles of the user's roles, and None.
  const layersBtn = h('button', { class: 'mp-go mp-layers', type: 'button', 'aria-haspopup': 'menu' }, icon('map', 'mp-i'), h('span', {}, 'Layers'), icon('chevron', 'mp-i mp-down'));
  const bar = h('div', { class: 'mp-bar' }, go, layersBtn, zoomBox);
  const said = h('ak-empty', { hidden: true });
  const el = h('div', { class: 'mp', density: 'compact' }, pane, bar, said);

  const size = () => ({ w: pane.clientWidth || 1, h: pane.clientHeight || 1 });

  // ---------- reading

  async function read() {
    if (dead || !inSight) return;
    const mine = ++asked;
    try {
      const got = await readShared();
      if (dead || mine !== asked) return;
      data = got;
      error = '';
    } catch (e) {
      if (dead || mine !== asked) return;
      error = e.message || 'The map could not be read.';
    }
    paintAll();
  }
  function again() {
    clearTimeout(timer);
    timer = inSight && !dead ? setTimeout(() => { read().finally(again); }, AGAIN) : null;
  }

  // ---------- where the map looks

  /** The view that holds these places, or the whole world without any. */
  function fit(places = [...(data?.cameras || []), ...(data?.locations || [])]) {
    if (!places.length) { view = { lon: 0, lat: 20, z: 2 }; return; }
    const { w, h: ht } = size();
    const lons = places.map((p) => p.lon);
    const lats = places.map((p) => p.lat);
    const [w0, e0, s0, n0] = [Math.min(...lons), Math.max(...lons), Math.min(...lats), Math.max(...lats)];
    let z = ZOOM_MAX - 2;
    while (z > ZOOM_MIN && (worldX(e0, z) - worldX(w0, z) > w - 80 || worldY(s0, z) - worldY(n0, z) > ht - 80)) z--;
    view = { lon: (w0 + e0) / 2, lat: latOf((worldY(s0, z) + worldY(n0, z)) / 2, z), z };
  }
  /** A saved location: its middle, at the zoom its scale asks for (a scale of 1:n, a pixel of 0.28 mm). */
  function goTo(place) {
    const per = place.scale > 0 ? place.scale * 0.00028 : null;
    const z = per ? Math.round(Math.log2((Math.cos((place.lat * Math.PI) / 180) * 2 * Math.PI * EARTH) / (TILE * per))) : 17;
    still();
    view = { lon: place.lon, lat: place.lat, z: clampZ(z) };
    paintAll();
  }
  // Zoom is a number between the levels of the tile server: the tiles of the nearest level are drawn larger or smaller.
  // A change of zoom glides: `aim` is where it goes, and each frame takes a part of the way, keeping the place under
  // the pointer where it is.
  let aim = null; // { z, x, y, lon, lat }: the zoom wanted and the place that stays under (x, y) of the pane
  let frame = 0;
  const clampZ = (z) => Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, z));
  /** The view at zoom z with the place (lon, lat) at (x, y) of the pane. */
  function around(z, x, y, lon, lat) {
    const { w, h: ht } = size();
    view = { lon: lonOf(worldX(lon, z) - (x - w / 2), z), lat: latOf(worldY(lat, z) - (y - ht / 2), z), z };
  }
  function glide() {
    frame = 0;
    if (dead || !aim || !view) { aim = null; return; }
    const d = aim.z - view.z;
    const z = Math.abs(d) < 0.002 ? aim.z : view.z + d * 0.28;
    // A group pressed: its middle also travels to the middle of the pane.
    if (aim.tx !== undefined) { aim.x += (aim.tx - aim.x) * 0.28; aim.y += (aim.ty - aim.y) * 0.28; if (Math.hypot(aim.tx - aim.x, aim.ty - aim.y) < 0.5) { aim.x = aim.tx; aim.y = aim.ty; } }
    around(z, aim.x, aim.y, aim.lon, aim.lat);
    paintAll();
    if (z === aim.z && (aim.tx === undefined || (aim.x === aim.tx && aim.y === aim.ty))) aim = null; else frame = requestAnimationFrame(glide);
  }
  /** Zoom by dz levels (a part of one too), keeping the place under (x, y) of the pane where it is. */
  function zoomBy(dz, x = size().w / 2, y = size().h / 2) {
    if (!view) return;
    const z = clampZ((aim ? aim.z : view.z) + dz);
    const { w, h: ht } = size();
    const lon = lonOf(worldX(view.lon, view.z) + x - w / 2, view.z);
    const lat = latOf(worldY(view.lat, view.z) + y - ht / 2, view.z);
    aim = { z, x, y, lon, lat };
    if (!frame) frame = requestAnimationFrame(glide);
  }
  /** A whole step in or out, to the next level of the tile server: where the tiles are sharpest. */
  const step = (dir, x, y) => { if (view) zoomBy((dir > 0 ? Math.floor((aim ? aim.z : view.z) + 1e-6) + 1 : Math.ceil((aim ? aim.z : view.z) - 1e-6) - 1) - (aim ? aim.z : view.z), x, y); };
  function still() { cancelAnimationFrame(frame); frame = 0; aim = null; }
  function panBy(dx, dy) {
    if (!view) return;
    const n = TILE * 2 ** view.z;
    const x = Math.max(0, Math.min(n, worldX(view.lon, view.z) - dx));
    const y = Math.max(0, Math.min(n, worldY(view.lat, view.z) - dy));
    view = { lon: lonOf(x, view.z), lat: latOf(y, view.z), z: view.z };
    paintAll();
  }

  // ---------- drawing

  /** Where a place is in the pane. */
  function at(lon, lat) {
    const { w, h: ht } = size();
    return [worldX(lon, view.z) - worldX(view.lon, view.z) + w / 2, worldY(lat, view.z) - worldY(view.lat, view.z) + ht / 2];
  }

  /** Puts a tile of level tz where it lies at the zoom shown, its edges on whole pixels so that tiles meet. */
  function placeTile(img, tz, x, y) {
    const { w, h: ht } = size();
    const k = 2 ** (view.z - tz);
    const left = worldX(view.lon, tz) * k - w / 2;
    const top = worldY(view.lat, tz) * k - ht / 2;
    const [x0, y0] = [Math.round(x * TILE * k - left), Math.round(y * TILE * k - top)];
    const [x1, y1] = [Math.round((x + 1) * TILE * k - left), Math.round((y + 1) * TILE * k - top)];
    img.style.transform = `translate(${x0}px, ${y0}px)`;
    img.style.width = `${x1 - x0}px`;
    img.style.height = `${y1 - y0}px`;
    return x1 > 0 && y1 > 0 && x0 < w && y0 < ht;
  }

  /** The layers offered, and the one shown: the one chosen in this browser while it is still offered, else the first. */
  const layers = () => data?.layers || (data?.background?.address ? [{ name: 'Smart Client profile', address: data.background.address }] : []);
  function layer() {
    const all = layers();
    const want = kept(LAYER_KEY);
    if (want === 'none') return null;
    return all.find((l) => l.address === want) || all[0] || null;
  }

  let tilesOf = null; // the address the tiles in `tiles` came from: another layer starts afresh
  function paintTiles() {
    const address = layer()?.address;
    if (!address || !view || address !== tilesOf) { for (const img of tiles.values()) img.remove(); tiles.clear(); tilesOf = address || null; if (!address || !view) return; }
    const { w, h: ht } = size();
    const tz = Math.max(0, Math.min(ZOOM_MAX, Math.round(view.z))); // the level whose tiles are drawn
    const n = 2 ** tz;
    const k = 2 ** (view.z - tz);
    const [left, top] = [worldX(view.lon, tz) - w / 2 / k, worldY(view.lat, tz) - ht / 2 / k];
    const wanted = new Set();
    let ready = true; // every tile of this level in sight has come (or is not there)
    for (let y = Math.max(0, Math.floor(top / TILE)); y <= Math.min(n - 1, Math.floor((top + ht / k) / TILE)); y++) {
      for (let x = Math.max(0, Math.floor(left / TILE)); x <= Math.min(n - 1, Math.floor((left + w / k) / TILE)); x++) {
        const key = `${tz}/${x}/${y}`;
        wanted.add(key);
        let img = tiles.get(key);
        if (!img) {
          img = h('img', { class: 'mp-tile', alt: '', draggable: 'false', referrerpolicy: 'no-referrer', decoding: 'async', 'data-unreported': '' });
          img.dataset.z = tz;
          img.dataset.x = x;
          img.dataset.y = y;
          const done = () => { img.dataset.done = '1'; if (!frame && inSight) paintTiles(); };
          img.addEventListener('load', done);
          img.addEventListener('error', () => { img.style.visibility = 'hidden'; done(); });
          img.src = `${address}${tz}/${x}/${y}.png`;
          tiles.set(key, img);
          tileBox.append(img);
        }
        img.style.zIndex = '1';
        placeTile(img, tz, x, y);
        if (!img.dataset.done) ready = false;
      }
    }
    // Tiles of the levels before stay beneath, at their size now, until the new ones have come: no empty map meanwhile.
    for (const [key, img] of tiles) {
      if (wanted.has(key)) continue;
      const z = Number(img.dataset.z);
      const keep = !ready && img.dataset.done && Math.abs(z - tz) <= 3 && placeTile(img, z, Number(img.dataset.x), Number(img.dataset.y));
      if (keep) img.style.zIndex = '0'; else { img.remove(); tiles.delete(key); }
    }
  }

  // ---------- the card of a camera: its name, state and live picture, while the pointer rests on it

  function unpeek() {
    clearTimeout(peekTimer);
    peekTimer = null;
    if (!peek) return;
    peek.live?.destroy();
    peek.card.remove();
    peek = null;
  }
  function placePeek() {
    if (!peek) return;
    const c = data?.cameras?.find((x) => x.id === peek.id);
    if (!c || !view) { unpeek(); return; }
    const { w, h: ht } = size();
    const [x, y] = at(c.lon, c.lat);
    if (x < 0 || y < 0 || x > w || y > ht) { unpeek(); return; }
    const left = Math.max(6, Math.min(w - PEEK_W - 6, x - PEEK_W / 2));
    const top = y - 14 - PEEK_H >= 6 ? y - 14 - PEEK_H : Math.min(ht - PEEK_H - 6, y + 14);
    peek.card.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
  }
  function showPeek(c) {
    if (peek?.id === c.id) return;
    unpeek();
    const { word, why, tone } = stateOf(c.id);
    const words = [word, why && why.toLowerCase() !== word.toLowerCase() ? why : ''].filter(Boolean).join(', ');
    // A live picture only where the user may see the camera live; it starts as a tile and ends when the card goes.
    const live = c.live ? liveView({ cameraId: c.id, name: c.name, size: 'tile', open: false }) : null;
    const card = h('div', { class: `mp-peek is-${tone}`, role: 'tooltip' },
      h('div', { class: 'mp-peek-pic' }, live ? live.el : null),
      h('div', { class: 'mp-peek-line' }, h('b', {}, c.name), words ? h('span', {}, words) : null));
    peekBox.append(card);
    peek = { id: c.id, card, live };
    placePeek();
    live?.start();
  }
  function peekSoon(c) {
    clearTimeout(peekTimer);
    peekTimer = setTimeout(() => { peekTimer = null; if (!dead && inSight && !drag?.moved) showPeek(c); }, PEEK_AFTER);
  }

  /** A camera's state: its tone and its word, as the trees say it. */
  function stateOf(id) {
    const s = states()?.get(id);
    return { tone: s ? CAM_TONE[s.state] || 'off' : 'off', word: s ? WORD[s.state] || '' : '', why: s?.reason || '' };
  }

  // Cameras closer than GROUP pixels at a zoom are one group: a round mark with their number. Greedy, in the order of
  // the list, so a group stays the same while nothing moves.
  function groupsAt(list, z) {
    const groups = [];
    for (const c of list) {
      const [x, y] = [worldX(c.lon, z), worldY(c.lat, z)];
      const g = groups.find((q) => Math.hypot(q.x - x, q.y - y) < GROUP);
      if (g) { g.list.push(c); g.x += (x - g.x) / g.list.length; g.y += (y - g.y) / g.list.length; } else groups.push({ x, y, list: [c] });
    }
    return groups;
  }
  /** The zoom at which a group comes apart into two or more marks, or none up to the deepest zoom. */
  function splitsAt(list) {
    for (let z = Math.floor(view.z) + 1; z <= ZOOM_MAX; z++) if (groupsAt(list, z).length > 1) return z;
    return null;
  }
  /** A press on a group: glide in, its middle to the middle of the pane, until it comes apart; or, when its cameras
   *  stand on one spot, a menu of them. */
  function openGroup(list, mark) {
    const z = splitsAt(list);
    if (z === null) {
      const b = mark.getBoundingClientRect();
      menuAt(b.left, b.bottom, [...list].sort((a, c) => a.name.localeCompare(c.name, undefined, { numeric: true })).map((c) => ({ label: c.name, icon: 'camera', run: () => open(c.id) })), `${list.length} cameras`);
      return;
    }
    const lon = list.reduce((t, c) => t + c.lon, 0) / list.length;
    const lat = list.reduce((t, c) => t + c.lat, 0) / list.length;
    const [x, y] = at(lon, lat);
    const { w, h: ht } = size();
    aim = { z: clampZ(z), x, y, lon, lat, tx: w / 2, ty: ht / 2 };
    if (!frame) frame = requestAnimationFrame(glide);
  }

  function cone(c, x, y, tone) {
    if (!c.fov || !c.depth || c.direction === null || c.direction === undefined) return null;
    const r = Math.min(4000, c.depth / metres(c.lat, view.z));
    if (r < 4) return null;
    const fov = Math.min(359.9, c.fov);
    const a = ((c.direction - fov / 2) * Math.PI) / 180;
    const b = ((c.direction + fov / 2) * Math.PI) / 180;
    const p = (t) => `${(x + r * Math.sin(t)).toFixed(1)},${(y - r * Math.cos(t)).toFixed(1)}`;
    const path = document.createElementNS(SVG, 'path');
    path.setAttribute('d', `M${x.toFixed(1)},${y.toFixed(1)} L${p(a)} A${r.toFixed(1)},${r.toFixed(1)} 0 ${fov > 180 ? 1 : 0} 1 ${p(b)} Z`);
    path.setAttribute('class', `mp-cone is-${tone}`);
    return path;
  }

  function paintCameras() {
    const { w, h: ht } = size();
    shapes.setAttribute('viewBox', `0 0 ${w} ${ht}`);
    const cones = [];
    const seen = new Set();
    const [left, top] = [worldX(view.lon, view.z) - w / 2, worldY(view.lat, view.z) - ht / 2];
    for (const g of groupsAt(data?.cameras || [], view.z)) {
      const [x, y] = [g.x - left, g.y - top];
      if (x < -400 || y < -400 || x > w + 400 || y > ht + 400) continue;
      if (g.list.length === 1) {
        const c = g.list[0];
        const { tone, word, why } = stateOf(c.id);
        const [cx, cy] = at(c.lon, c.lat);
        const path = cone(c, cx, cy, tone);
        if (path) cones.push(path);
        const key = c.id;
        seen.add(key);
        let m = marks.querySelector(`[data-key="${key}"]`);
        if (!m) {
          m = h('button', { class: 'mp-cam', type: 'button', 'data-key': key });
          m.addEventListener('click', () => { if (!drag?.moved) { unpeek(); open(c.id); } });
          m.addEventListener('pointerenter', () => { const now = data?.cameras?.find((q) => q.id === c.id); if (now) peekSoon(now); });
          m.addEventListener('focus', () => { const now = data?.cameras?.find((q) => q.id === c.id); if (now) showPeek(now); });
          m.addEventListener('pointerleave', unpeek);
          m.addEventListener('blur', unpeek);
          marks.append(m);
        }
        const label = [c.name, word, why && why.toLowerCase() !== word.toLowerCase() ? why : ''].filter(Boolean).join(', ');
        if (m.getAttribute('aria-label') !== label) m.setAttribute('aria-label', label);
        m.className = `mp-cam is-${tone}`;
        m.style.transform = `translate(${Math.round(cx)}px, ${Math.round(cy)}px)`;
        continue;
      }
      // A group: on black, the number of its cameras that work in green and of those that do not (offline, not licensed,
      // disabled) in red; one whose state is not read yet in white.
      const known = (c) => !!states()?.get(c.id);
      const good = g.list.filter((c) => known(c) && stateOf(c.id).tone === 'ok').length;
      const down = g.list.filter((c) => known(c) && stateOf(c.id).tone !== 'ok').length;
      const unread = g.list.length - good - down;
      const key = `g:${g.list.map((c) => c.id).sort().join(',')}`;
      seen.add(key);
      let m = [...marks.children].find((q) => q.dataset.key === key);
      if (!m) {
        const list = g.list;
        m = h('button', { class: 'mp-group', type: 'button', 'data-key': key });
        m.addEventListener('click', () => { if (!drag?.moved) { unpeek(); openGroup(list, m); } });
        marks.append(m);
      }
      const names = [...g.list].map((c) => c.name).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
      const label = `${g.list.length} cameras${good ? `, ${good} online` : ''}${down ? `, ${down} not working` : ''}: ${names.slice(0, 8).join(', ')}${names.length > 8 ? ` and ${names.length - 8} more` : ''}`;
      if (m.getAttribute('aria-label') !== label) { m.setAttribute('aria-label', label); m.dataset.tip = label; }
      const counts = `${good}/${down}/${unread}`;
      if (m.dataset.counts !== counts) {
        m.dataset.counts = counts;
        m.replaceChildren(...[[good, 'ok'], [down, 'bad'], [unread, 'off']].filter(([k]) => k).map(([k, t]) => h('span', { class: `is-${t}`, 'aria-hidden': 'true' }, String(k))));
      }
      m.style.transform = `translate(${Math.round(x)}px, ${Math.round(y)}px)`;
    }
    for (const m of [...marks.children]) if (!seen.has(m.dataset.key)) m.remove();
    shapes.replaceChildren(...cones);
    if (peek && !seen.has(peek.id)) unpeek(); else placePeek();
  }

  function paintGo() {
    go.hidden = !data?.cameras?.length && !data?.locations?.length;
  }

  function paintAll() {
    if (dead) return;
    const nothing = !data ? error : !data.cameras.length && !data.locations.length && !layers().length ? 'Milestone places none of your cameras on a map.' : '';
    said.hidden = !nothing;
    if (nothing) said.setAttribute('heading', nothing);
    pane.hidden = bar.hidden = !!nothing || !data;
    if (!data || nothing) return;
    // The first view is fitted to the pane only once it has a size: hidden or not yet in the page it is 0 wide,
    // and a fit to that is the whole world at the smallest zoom.
    if (!view) { if (pane.clientWidth < 2 || pane.clientHeight < 2) return; fit(); }
    const address = layer()?.address;
    pane.classList.toggle('bare', !address);
    host.textContent = address ? new URL(address).host : layers().length ? '' : data.background.why || '';
    paintTiles();
    paintCameras();
    paintGo();
  }

  // ---------- hands and keys

  layersBtn.addEventListener('click', () => {
    const b = layersBtn.getBoundingClientRect();
    const now = layer();
    const pick = (value) => { keep(LAYER_KEY, value); paintAll(); };
    menuAt(b.left, b.bottom, [
      ...layers().map((l) => ({ label: l.name, icon: now?.address === l.address ? 'check' : '', run: () => pick(l.address) })),
      { sep: true },
      { label: 'None', icon: now ? '' : 'check', run: () => pick('none') },
    ], 'Layers');
  });
  go.addEventListener('click', () => {
    const b = go.getBoundingClientRect();
    const all = data?.cameras || [];
    const places = data?.locations || [];
    menuAt(b.left, b.bottom, [
      all.length ? { label: 'All cameras', icon: 'camera', run: () => { still(); fit(all); paintAll(); } } : null,
      all.length && places.length ? { sep: true } : null,
      ...places.map((p) => ({ label: p.name, icon: 'pin', run: () => goTo(p) })),
    ].filter(Boolean), 'Go to');
  });
  zoomIn.addEventListener('click', () => step(1));
  zoomOut.addEventListener('click', () => step(-1));
  // A mouse wheel zooms; on a touchpad two fingers that slide move the map and a pinch (the browser sends it as a wheel
  // with Ctrl) zooms. A wheel's notch comes as lines, or as a whole number of pixels from 50 up without a sideways part;
  // a touchpad sends small and broken steps, often sideways too.
  pane.addEventListener('wheel', (e) => {
    e.preventDefault();
    const b = pane.getBoundingClientRect();
    const notch = e.deltaMode !== 0 || (e.deltaX === 0 && Math.abs(e.deltaY) >= 50 && Number.isInteger(e.deltaY));
    if (!e.ctrlKey && !notch) { unpeek(); still(); panBy(-e.deltaX, -e.deltaY); return; }
    const px = e.deltaY * (e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 400 : 1);
    if (!px) return;
    // A pinch sends small steps: each counts more than a pixel of a wheel.
    zoomBy(Math.max(-1, Math.min(1, -px / (e.ctrlKey && !notch ? 60 : 250))), e.clientX - b.left, e.clientY - b.top);
  }, { passive: false });
  pane.addEventListener('pointerdown', (e) => {
    if (e.button) return;
    drag = { x: e.clientX, y: e.clientY, moved: false, id: e.pointerId };
  });
  pane.addEventListener('pointermove', (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const [dx, dy] = [e.clientX - drag.x, e.clientY - drag.y];
    if (!drag.moved && Math.hypot(dx, dy) < 4) return;
    if (!drag.moved) { unpeek(); still(); drag.moved = true; try { pane.setPointerCapture(e.pointerId); } catch { /* no capture */ } pane.classList.add('moving'); }
    drag.x = e.clientX;
    drag.y = e.clientY;
    panBy(dx, dy);
  });
  const letGo = () => { if (!drag) return; const d = drag; pane.classList.remove('moving'); setTimeout(() => { if (drag === d) drag = null; }); };
  pane.addEventListener('pointerup', letGo);
  pane.addEventListener('pointercancel', letGo);
  pane.addEventListener('lostpointercapture', letGo);
  pane.addEventListener('dblclick', (e) => { if (e.target.closest('.mp-cam')) return; const b = pane.getBoundingClientRect(); step(e.shiftKey ? -1 : 1, e.clientX - b.left, e.clientY - b.top); });
  pane.addEventListener('keydown', (e) => {
    if (e.target !== pane) return;
    const by = 80;
    const k = { ArrowLeft: [by, 0], ArrowRight: [-by, 0], ArrowUp: [0, by], ArrowDown: [0, -by] }[e.key];
    if (k) { e.preventDefault(); panBy(...k); } else if (e.key === '+' || e.key === '=') { e.preventDefault(); step(1); } else if (e.key === '-') { e.preventDefault(); step(-1); }
  });
  const sized = new ResizeObserver(() => { if (inSight) paintAll(); });
  sized.observe(pane);

  return {
    el,
    shown(on) {
      if (dead || inSight === on) return;
      inSight = on;
      if (on) { paintAll(); read().finally(again); } else { clearTimeout(timer); timer = null; still(); unpeek(); }
    },
    paint() { if (inSight && data && view) paintCameras(); },
    destroy() {
      dead = true;
      inSight = false;
      clearTimeout(timer);
      still();
      unpeek();
      sized.disconnect();
      for (const img of tiles.values()) img.src = '';
      tiles.clear();
    },
  };
}
