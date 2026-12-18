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
import { h, fill, plural } from './util.js';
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
  let data = null; // { background: { address } | { why }, cameras, locations }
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
  const go = h('ak-select', { class: 'mp-go', 'aria-label': 'Go to', placeholder: 'Go to' });
  const zoomIn = h('button', { class: 'ak-btn mp-z', type: 'button', 'aria-label': 'Zoom in', 'data-tip': 'Zoom in' }, '+');
  const zoomOut = h('button', { class: 'ak-btn mp-z', type: 'button', 'aria-label': 'Zoom out', 'data-tip': 'Zoom out' }, '−');
  const bar = h('div', { class: 'mp-bar' }, go, zoomIn, zoomOut);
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
    view = { lon: place.lon, lat: place.lat, z: Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, z)) };
    paintAll();
  }
  /** Zoom one step, keeping the place under (x, y) of the pane where it is. */
  function zoomBy(step, x = size().w / 2, y = size().h / 2) {
    if (!view) return;
    const z = Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, view.z + step));
    if (z === view.z) return;
    const { w, h: ht } = size();
    const [cx, cy] = [worldX(view.lon, view.z), worldY(view.lat, view.z)];
    const [px, py] = [cx + x - w / 2, cy + y - ht / 2];
    const k = 2 ** (z - view.z);
    view = { lon: lonOf(px * k - (x - w / 2), z), lat: latOf(py * k - (y - ht / 2), z), z };
    paintAll();
  }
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

  function paintTiles() {
    const address = data?.background?.address;
    if (!address || !view) { for (const img of tiles.values()) img.remove(); tiles.clear(); return; }
    const { w, h: ht } = size();
    const z = view.z;
    const n = 2 ** z;
    const [cx, cy] = [worldX(view.lon, z), worldY(view.lat, z)];
    const [left, top] = [cx - w / 2, cy - ht / 2];
    const wanted = new Set();
    for (let ty = Math.max(0, Math.floor(top / TILE)); ty <= Math.min(n - 1, Math.floor((top + ht) / TILE)); ty++) {
      for (let x = Math.max(0, Math.floor(left / TILE)); x <= Math.min(n - 1, Math.floor((left + w) / TILE)); x++) {
        const key = `${z}/${x}/${ty}`;
        wanted.add(key);
        let img = tiles.get(key);
        if (!img) {
          img = h('img', { class: 'mp-tile', alt: '', draggable: 'false', referrerpolicy: 'no-referrer', decoding: 'async' });
          img.addEventListener('error', () => { img.style.visibility = 'hidden'; });
          img.src = `${address}${z}/${x}/${ty}.png`;
          tiles.set(key, img);
          tileBox.append(img);
        }
        img.style.transform = `translate(${Math.round(x * TILE - left)}px, ${Math.round(ty * TILE - top)}px)`;
      }
    }
    for (const [key, img] of tiles) if (!wanted.has(key)) { img.remove(); tiles.delete(key); }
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

  function paintCameras() {
    const { w, h: ht } = size();
    shapes.setAttribute('viewBox', `0 0 ${w} ${ht}`);
    const cones = [];
    const seen = new Set();
    for (const c of data?.cameras || []) {
      const [x, y] = at(c.lon, c.lat);
      const inside = x > -400 && y > -400 && x < w + 400 && y < ht + 400;
      const { tone, word, why } = stateOf(c.id);
      if (inside && c.fov && c.depth && c.direction !== null && c.direction !== undefined) {
        const r = Math.min(4000, c.depth / metres(c.lat, view.z));
        if (r >= 4) {
          const fov = Math.min(359.9, c.fov);
          const a = ((c.direction - fov / 2) * Math.PI) / 180;
          const b = ((c.direction + fov / 2) * Math.PI) / 180;
          const p = (t) => `${(x + r * Math.sin(t)).toFixed(1)},${(y - r * Math.cos(t)).toFixed(1)}`;
          const cone = document.createElementNS(SVG, 'path');
          cone.setAttribute('d', `M${x.toFixed(1)},${y.toFixed(1)} L${p(a)} A${r.toFixed(1)},${r.toFixed(1)} 0 ${fov > 180 ? 1 : 0} 1 ${p(b)} Z`);
          cone.setAttribute('class', `mp-cone is-${tone}`);
          cones.push(cone);
        }
      }
      let m = marks.querySelector(`[data-id="${c.id}"]`);
      if (!inside) { m?.remove(); continue; }
      seen.add(c.id);
      if (!m) {
        m = h('button', { class: 'mp-cam', type: 'button', 'data-id': c.id });
        m.addEventListener('click', () => { if (!drag?.moved) { unpeek(); open(c.id); } });
        m.addEventListener('pointerenter', () => { const now = data?.cameras?.find((x) => x.id === c.id); if (now) peekSoon(now); });
        m.addEventListener('focus', () => { const now = data?.cameras?.find((x) => x.id === c.id); if (now) showPeek(now); });
        m.addEventListener('pointerleave', unpeek);
        m.addEventListener('blur', unpeek);
        marks.append(m);
      }
      const label = [c.name, word, why && why.toLowerCase() !== word.toLowerCase() ? why : ''].filter(Boolean).join(', ');
      if (m.getAttribute('aria-label') !== label) m.setAttribute('aria-label', label);
      m.className = `mp-cam is-${tone}`;
      m.style.transform = `translate(${Math.round(x)}px, ${Math.round(y)}px)`;
    }
    for (const m of [...marks.children]) if (!seen.has(m.dataset.id)) m.remove();
    shapes.replaceChildren(...cones);
    if (peek && !seen.has(peek.id)) unpeek(); else placePeek();
  }

  function paintGo() {
    const places = data?.locations || [];
    const n = data?.cameras?.length || 0;
    const want = JSON.stringify([n, places.map((p) => p.name)]);
    if (go.dataset.made === want) return;
    go.dataset.made = want;
    fill(go, n ? h('option', { value: 'all' }, `All ${plural(n, 'camera')}`) : null, ...places.map((p, i) => h('option', { value: String(i) }, p.name)));
    go.hidden = !n && !places.length;
  }

  function paintAll() {
    if (dead) return;
    const nothing = !data ? error : !data.cameras.length && !data.locations.length && !data.background.address ? 'Milestone places none of your cameras on a map.' : '';
    said.hidden = !nothing;
    if (nothing) said.setAttribute('heading', nothing);
    pane.hidden = bar.hidden = !!nothing || !data;
    if (!data || nothing) return;
    // The first view is fitted to the pane only once it has a size: hidden or not yet in the page it is 0 wide,
    // and a fit to that is the whole world at the smallest zoom.
    if (!view) { if (pane.clientWidth < 2 || pane.clientHeight < 2) return; fit(); }
    const address = data.background.address;
    pane.classList.toggle('bare', !address);
    host.textContent = address ? new URL(address).host : data.background.why || '';
    paintTiles();
    paintCameras();
    paintGo();
  }

  // ---------- hands and keys

  go.addEventListener('change', () => {
    const v = go.value;
    if (v === 'all') { fit(data?.cameras || []); paintAll(); } else if (data?.locations?.[Number(v)]) goTo(data.locations[Number(v)]);
  });
  zoomIn.addEventListener('click', () => zoomBy(1));
  zoomOut.addEventListener('click', () => zoomBy(-1));
  let wheeled = 0; // a touchpad sends many wheel events for one gesture: one step of zoom at most every 200 ms
  pane.addEventListener('wheel', (e) => {
    e.preventDefault();
    if (Math.abs(e.deltaY) < 1 || e.timeStamp - wheeled < 200) return;
    wheeled = e.timeStamp;
    const b = pane.getBoundingClientRect();
    zoomBy(e.deltaY < 0 ? 1 : -1, e.clientX - b.left, e.clientY - b.top);
  }, { passive: false });
  pane.addEventListener('pointerdown', (e) => {
    if (e.button) return;
    drag = { x: e.clientX, y: e.clientY, moved: false, id: e.pointerId };
  });
  pane.addEventListener('pointermove', (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const [dx, dy] = [e.clientX - drag.x, e.clientY - drag.y];
    if (!drag.moved && Math.hypot(dx, dy) < 4) return;
    if (!drag.moved) { unpeek(); drag.moved = true; try { pane.setPointerCapture(e.pointerId); } catch { /* no capture */ } pane.classList.add('moving'); }
    drag.x = e.clientX;
    drag.y = e.clientY;
    panBy(dx, dy);
  });
  const letGo = () => { if (!drag) return; const d = drag; pane.classList.remove('moving'); setTimeout(() => { if (drag === d) drag = null; }); };
  pane.addEventListener('pointerup', letGo);
  pane.addEventListener('pointercancel', letGo);
  pane.addEventListener('lostpointercapture', letGo);
  pane.addEventListener('dblclick', (e) => { if (e.target.closest('.mp-cam')) return; const b = pane.getBoundingClientRect(); zoomBy(e.shiftKey ? -1 : 1, e.clientX - b.left, e.clientY - b.top); });
  pane.addEventListener('keydown', (e) => {
    if (e.target !== pane) return;
    const step = 80;
    const k = { ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] }[e.key];
    if (k) { e.preventDefault(); panBy(...k); } else if (e.key === '+' || e.key === '=') { e.preventDefault(); zoomBy(1); } else if (e.key === '-') { e.preventDefault(); zoomBy(-1); }
  });
  const sized = new ResizeObserver(() => { if (inSight) paintAll(); });
  sized.observe(pane);

  return {
    el,
    shown(on) {
      if (dead || inSight === on) return;
      inSight = on;
      if (on) { paintAll(); read().finally(again); } else { clearTimeout(timer); timer = null; unpeek(); }
    },
    paint() { if (inSight && data && view) paintCameras(); },
    destroy() {
      dead = true;
      inSight = false;
      clearTimeout(timer);
      unpeek();
      sized.disconnect();
      for (const img of tiles.values()) img.src = '';
      tiles.clear();
    },
  };
}
