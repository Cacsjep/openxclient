// The stage of a map, for the editor on its page (maps.js) and for the tab of the Viewing mode (mapview.js): the ground, the cameras
// with the colour of their state and their view cone, the links to other maps, zoom, the card that stands over a camera, and in the
// editor the placing, moving and removing of cameras and links, the handles of the cone and the panel of numbers. Two kinds of ground,
// one code: a floor plan (a picture; a place is 0 to 1 across and down it, a range a fraction of its width) and a geographic map
// (MapLibre, geomap.js; a place is x = longitude and y = latitude, a range in metres; cameras that lie close together are gathered
// into a bubble with their number). Both as api\maps.rs keeps them. Names reach the page as text through `h()` only. `stop()` ends the
// observers, the timers and the pointer listeners.
import { h, fill, icon, toast } from './util.js';
import { mi, camGlyph, CAMERA_KINDS, LINK_ICONS, STATE_WORDS } from './mapicons.js';
import { dragged } from './tree.js';
import { get } from './api.js';
import { geoSurface } from './geomap.js';
import { searchBox } from './mapsearch.js';
import { clusterPoints, boundsOf, CLUSTER_ENDS_AT } from './mapmath.js';

const SIDE = 1000; // the plan's own width in the units of the overlay
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const round = (v, n = 4) => Math.round(v * 10 ** n) / 10 ** n;
const newId = () => { const b = new Uint8Array(4); crypto.getRandomValues(b); return [...b].map((x) => x.toString(16).padStart(2, '0')).join(''); };
const polar = (cx, cy, r, deg) => [cx + r * Math.sin((deg * Math.PI) / 180), cy - r * Math.cos((deg * Math.PI) / 180)];
const SVG = 'http://www.w3.org/2000/svg';
const sv = (tag, attrs = {}) => { const e = document.createElementNS(SVG, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v)); return e; };
const kindWord = (k) => CAMERA_KINDS.find(([v]) => v === k)?.[1] || 'Camera';
const defaultAngle = (k) => CAMERA_KINDS.find(([v]) => v === k)?.[2] || 90;
const copyOf = (x) => JSON.parse(JSON.stringify(x));
export const START_RANGE = 0.15;
/** The view cone a camera gets on a geographic map, in metres. */
export const START_RANGE_GEO = 40;
/** Pixels across which cameras on a geographic map are gathered. */
const CLUSTER_CELL = 56;
const worstOf = (states) => (states.includes('down') ? 'down' : states.includes('warn') ? 'warn' : '');

/**
 * Builds the stage. `map`: { id, name, picture, items: { cameras, links } }. Options:
 *   editing   the editor: markers move, handles show, a drop from the tree places a camera
 *   pictureUrl(map) the address of the picture, or '' for none
 *   cameraName(id) the name of a camera, state(id) 'ok' | 'warn' | 'down', learn(id, name) a camera that was dropped from the tree
 *   changed(items) the editor's items after a change (copies)
 *   pressCamera(camera, marker) the viewer's press on a camera; follow(link) a press on a link
 *   still(camera) { el, destroy } for the card over a camera, or null
 *   maps() the maps the editor may link to, [{ id, name, kind }]; null while not read
 *   search { maps() the maps to jump to [{ id, name, kind }] or null, open(id) } the search panel's way to other maps; null: none
 */
export function floorPlan({ map, editing = false, pictureUrl = () => '', cameraName = () => 'Camera', state = () => 'ok', learn = () => {}, changed = () => {}, pressCamera = () => {}, follow = () => {}, still = () => null, maps = () => null, search = null }) {
  const geo = map.kind === 'geo';
  let items = copyOf(map.items || { cameras: [], links: [] });
  items.cameras ||= [];
  items.links ||= [];
  let aspect = 1000 / 640; // width over height of the picture, once it is known
  let hasPicture = false;
  let zoom = 1;
  let selected = null; // { type: 'camera' | 'link', id }
  let dead = false;
  let cardTimer = 0;
  let card = null;
  let dragging = false;
  let lastDrag = 0;
  const ending = new Set(); // what ends a drag that is under way, for stop()

  const stage = h('div', { class: `mp-stage${editing ? ' editing' : ''}${geo ? ' geo' : ''}`, tabindex: '-1' });
  const wrap = h('div', { class: geo ? 'mp-wrap mp-geo' : 'mp-wrap' });
  const canvas = geo ? wrap : h('div', { class: 'mp-canvas' }); // the plan scrolls in its canvas; the map fills the stage itself
  let surface = null; // geo: the ground under the markers (geomap.js)
  let clusterSig = ''; // geo: which cameras the bubbles hold now
  let inBubble = new Set(); // geo: the cameras that are in a bubble and so not drawn
  const bubbles = h('div', { class: 'mp-clusters' });
  const scaleEl = h('div', { class: 'mp-scale', 'aria-hidden': 'true' });
  const img = h('img', { class: 'mp-pic', alt: '', draggable: 'false', hidden: true });
  const blank = h('div', { class: 'mp-blank' });
  const overlay = sv('svg', { class: 'mp-svg', 'aria-hidden': 'true' });
  const coneLayer = sv('g');
  const handleLayer = sv('g');
  overlay.append(coneLayer, handleLayer);
  const markers = h('div', { class: 'mp-markers' });
  if (geo) {
    surface = geoSurface({ moved: () => layout() });
    wrap.append(surface.el, overlay, bubbles, markers);
  } else wrap.append(blank, img, overlay, markers);
  if (!geo) canvas.append(wrap);
  const rcol = h('div', { class: 'mp-rcol' });
  const hint = h('div', { class: 'mp-panel mp-hint', hidden: true });
  const toolsEl = h('div', { class: 'mp-panel mp-tools', role: 'toolbar', 'aria-label': 'Plan tools', 'aria-orientation': 'vertical' });
  rcol.append(hint);
  stage.append(canvas, toolsEl, rcol);
  if (geo) stage.append(h('div', { class: 'mp-foot' }, scaleEl, surface.attribution), surface.notice);

  // ---------- size and zoom

  const size = () => {
    if (!stage.clientWidth) return;
    if (geo) { surface.resize(); layout(); return; }
    // The plan has the room the canvas has: beside the tools, under the search row, and beside the column of the panel when there is one.
    const base = Math.max(240, Math.min(canvas.clientWidth - 80, (canvas.clientHeight - 68) * aspect));
    wrap.style.width = `${Math.round(base * zoom)}px`;
    wrap.style.aspectRatio = String(aspect);
    overlay.setAttribute('viewBox', `0 0 ${SIDE} ${SIDE / aspect}`);
    stage.classList.toggle('far', zoom < 0.8);
    drawCones();
  };
  const watch = new ResizeObserver(size);
  watch.observe(stage);
  if (!geo) watch.observe(canvas);
  // The column on the right (the panel of the chosen item, the live picture) takes its room from the plan instead of lying over it.
  const sideSync = () => stage.classList.toggle('side', !geo && !!rcol.querySelector(':scope > :not([hidden])'));
  const sideWatch = new MutationObserver(sideSync);
  sideWatch.observe(rcol, { childList: true, attributes: true, attributeFilter: ['hidden'], subtree: true });
  const setZoom = (z) => { if (geo) return surface.zoomBy(z > zoom ? 1 : -1); zoom = clamp(z, 0.5, 4); size(); return undefined; };
  /** Shows a place at the middle, with a zoom: where a link to this map begins (a plan: 0 to 1 and a factor; a map: longitude, latitude, zoom). */
  const look = ({ x, y, zoom: z } = {}) => {
    if (geo) { surface.ready.then(() => { if (!dead) surface.look({ x, y, zoom: z }); }); return; }
    if (Number.isFinite(z)) zoom = clamp(z, 0.5, 4);
    size();
    if (Number.isFinite(x) && Number.isFinite(y)) {
      requestAnimationFrame(() => { canvas.scrollLeft = x * wrap.offsetWidth - canvas.clientWidth / 2 + wrap.offsetLeft; canvas.scrollTop = y * wrap.offsetHeight - canvas.clientHeight / 2 + wrap.offsetTop; });
    }
  };

  const setPicture = () => {
    if (geo) return;
    const url = pictureUrl(map);
    hasPicture = !!url;
    img.hidden = !url;
    blank.hidden = !!url;
    blank.replaceChildren(...(url ? [] : [h('span', {}, editing ? 'No picture yet. Choose one to draw the plan on.' : 'This plan has no picture.')]));
    if (!url) { aspect = 1000 / 640; size(); return; }
    img.onload = () => { if (dead) return; if (img.naturalWidth && img.naturalHeight) aspect = img.naturalWidth / img.naturalHeight; size(); };
    img.onerror = () => { if (dead) return; hasPicture = false; img.hidden = true; blank.hidden = false; blank.replaceChildren(h('span', {}, 'The picture could not be loaded.')); };
    img.src = url;
  };

  // ---------- cones and handles

  const cameraOf = (id) => items.cameras.find((c) => c.id === id);
  const linkOf = (id) => items.links.find((l) => l.id === id);
  const selCamera = () => (selected?.type === 'camera' ? cameraOf(selected.id) : null);
  const at = (c) => (geo ? surface.project(c.x, c.y) : [c.x * SIDE, (c.y * SIDE) / aspect]);
  /** How far a view cone reaches, in the units of the overlay (pixels on a map). */
  const reach = (c) => (geo ? c.cone.range / surface.metresPerPixel(c.y) : c.cone.range * SIDE);
  /** The pixel a pointer is at, in the units of the overlay. */
  const toUnits = (m) => {
    const box = overlay.getBoundingClientRect();
    return geo ? [m.clientX - box.left, m.clientY - box.top] : [((m.clientX - box.left) / box.width) * SIDE, ((m.clientY - box.top) / box.height) * (SIDE / aspect)];
  };
  const rd = (v) => round(v, geo ? 6 : 4);

  const coneEl = (c, sel) => {
    const [cx, cy] = at(c);
    const r = reach(c);
    if (geo && (r < 3 || inBubble.has(c.id))) return null; // a cone too small to see, or of a camera that is in a bubble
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

  /** The handles of the chosen camera: range at the middle of the arc, width at its end, a stick beyond it that turns (none of the last two at 360). */
  function handlesEl(c) {
    const g = sv('g', { class: 'mp-hands' });
    const k = geo ? 1 : SIDE / Math.max(240, wrap.offsetWidth || 700);
    const [cx, cy] = at(c);
    const r = Math.max(reach(c), geo ? 12 : 0);
    const full = c.cone.angle >= 360;
    const dir = full ? 0 : c.cone.dir || 0;
    const make = (which, p, label, cursor) => {
      const e = sv('circle', { class: `mp-hand ${which}`, cx: p[0], cy: p[1], r: 6.5 * k, role: 'img', 'aria-label': label });
      e.style.cursor = cursor;
      e.addEventListener('pointerdown', (ev) => {
        if (ev.button !== 0) return;
        ev.preventDefault();
        ev.stopPropagation();
        dragging = true;
        // The handles are drawn again at every move, so the listeners are the window's, not the handle's.
        const move = (m) => {
          const [px, py] = toUnits(m);
          const vx = px - cx;
          const vy = py - cy;
          const dist = Math.hypot(vx, vy);
          const a = (Math.atan2(vx, -vy) * 180) / Math.PI;
          if (which === 'rng') c.cone.range = geo ? Math.round(clamp(dist * surface.metresPerPixel(c.y), 1, 10000)) : round(clamp(dist / SIDE, 0.01, 1), 3);
          else if (which === 'rot') c.cone.dir = Math.round((a + 360) % 360);
          else c.cone.angle = clamp(Math.round(2 * Math.abs(((a - (c.cone.dir || 0) + 540) % 360) - 180)), 5, 359);
          changedCone();
        };
        const up = () => { window.removeEventListener('pointermove', move); window.removeEventListener('pointerup', up); window.removeEventListener('pointercancel', up); dragging = false; lastDrag = performance.now(); ending.delete(up); };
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
    if (!full) g.append(make('wid', polar(cx, cy, r, dir + c.cone.angle / 2), 'Widen the view angle', 'nesw-resize'), make('rot', polar(cx, cy, r + 26 * k, dir), 'Rotate the view direction', 'grab'));
    return g;
  }

  function drawCones() {
    coneLayer.replaceChildren();
    handleLayer.replaceChildren();
    const chosen = selCamera();
    for (const c of items.cameras) {
      const cone = c.cone && (!geo || surface.isReady()) ? coneEl(c, editing && chosen === c) : null;
      if (cone) coneLayer.append(cone);
    }
    if (editing && chosen?.cone && (!geo || surface.isReady())) handleLayer.append(handlesEl(chosen));
  }
  const changedCone = () => { drawCones(); panel?.sync(); tell(); };
  const tell = () => changed(copyOf(items));

  // ---------- markers

  const cameraLabel = (c) => `${cameraName(c.camera)}, ${kindWord(c.kind)}, ${STATE_WORDS[state(c.camera)]}`;
  /** Puts a marker where its item is: a share of the picture, or a pixel of the map now. */
  const put = (el, item) => {
    if (geo) {
      if (!surface.isReady()) return;
      const [px, py] = surface.project(item.x, item.y);
      el.style.left = `${px}px`;
      el.style.top = `${py}px`;
    } else { el.style.left = `${item.x * 100}%`; el.style.top = `${item.y * 100}%`; }
  };

  /** What is in a camera marker: the kind's drawing, a small sign when the camera is not well (so that colour is not the only sign), the name. */
  const markerParts = (c, st) => [mi(camGlyph(c.kind, 'unknown')), st === 'warn' || st === 'down' ? h('span', { class: `mp-sg ${st}`, 'aria-hidden': 'true' }, mi(`st-${st}`)) : null, h('span', { class: 'mp-cn', 'aria-hidden': 'true' }, cameraName(c.camera))];

  function cameraMarker(c) {
    const st = state(c.camera);
    const b = h('button', { type: 'button', class: `mp-cam ${st}${selected?.id === c.id ? ' selcam' : ''}`, dataset: { id: c.id }, 'aria-label': cameraLabel(c) }, ...markerParts(c, st));
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, c);
    bindHover(b, c);
    b.addEventListener('click', () => {
      if (performance.now() - lastDrag < 250) return;
      hideCard();
      if (editing) choose({ type: 'camera', id: c.id });
      else pressCamera(c, b);
    });
    if (editing) bindMove(box, b, c, 'camera');
    return box;
  }

  function linkMarker(l) {
    const maplist = editing ? maps() : null;
    const broken = editing ? !!maplist && !maplist.some((m) => m.id === l.target) : !!l.gone;
    const denied = !editing && l.open === false && !l.gone;
    const st = broken ? 'broken' : denied ? 'denied' : '';
    const label = denied ? 'No access' : l.name;
    const b = h('button', { type: 'button', class: `mp-lk ${st}${selected?.id === l.id ? ' sel' : ''}`, dataset: { id: l.id },
      'aria-label': denied ? `${l.name}, no access` : broken ? `${l.name}: this map is gone` : editing ? `Link ${l.name}` : `Open ${l.name}` },
    h('span', { class: 'mp-ico' }, mi(broken ? 'link-off' : denied ? 'lock' : l.icon || 'map')),
    h('span', { class: 'mp-lbl' }, label, broken ? h('small', {}, 'This map is gone.') : null));
    const box = h('div', { class: 'mp-pm' }, b);
    put(box, l);
    b.addEventListener('click', () => {
      if (performance.now() - lastDrag < 250) return;
      if (editing) choose({ type: 'link', id: l.id });
      else follow(l);
    });
    if (editing) bindMove(box, b, l, 'link');
    return box;
  }

  function drawMarkers() {
    hideCard();
    markers.replaceChildren(...items.cameras.map(cameraMarker), ...items.links.map(linkMarker));
    clusterSig = '';
    if (geo) layout();
  }

  /** A geographic map: every marker where its place is on the screen now, the cameras that lie close together as a bubble with their number. */
  function layout() {
    if (dead || !surface?.isReady()) return;
    overlay.setAttribute('viewBox', `0 0 ${stage.clientWidth} ${stage.clientHeight}`);
    const zoomNow = surface.zoom();
    stage.classList.toggle('far', zoomNow < 13);
    const points = zoomNow < CLUSTER_ENDS_AT ? items.cameras.map((c) => { const [px, py] = surface.project(c.x, c.y); return { id: c.id, px, py }; }) : [];
    const { clusters } = clusterPoints(points, CLUSTER_CELL, new Set(selected ? [selected.id] : []));
    inBubble = new Set(clusters.flatMap((g) => g.ids));
    for (const box of markers.children) {
      const id = box.firstElementChild?.dataset.id;
      const item = cameraOf(id) || linkOf(id);
      if (!item) continue;
      box.hidden = inBubble.has(id);
      if (!box.hidden) put(box, item);
    }
    const sig = clusters.map((g) => g.ids.join(',')).join('|');
    if (sig !== clusterSig) {
      clusterSig = sig;
      hideCard();
      bubbles.replaceChildren(...clusters.map(bubble));
    }
    [...bubbles.children].forEach((b, i) => { b.style.left = `${clusters[i].x}px`; b.style.top = `${clusters[i].y}px`; });
    const sc = surface.scale();
    scaleEl.replaceChildren(h('i', { style: `width:${Math.round(sc.pixels)}px` }), sc.text);
    drawPin();
    drawCones();
  }

  /** The bubble of some cameras: their number, a mark when one is not well, and a press zooms in on them. */
  function bubble(g) {
    const members = g.ids.map(cameraOf).filter(Boolean);
    const worst = worstOf(members.map((c) => state(c.camera)));
    const d = 34 + Math.min(members.length, 12) * 1.6;
    const b = h('button', { type: 'button', class: 'mp-cl', title: 'Press to zoom in', style: `width:${d}px;height:${d}px`, 'aria-label': `${members.length} cameras${worst === 'down' ? ', one has no connection' : worst === 'warn' ? ', one is not fully online' : ''}, press to zoom in` },
      String(members.length), worst ? h('i', { class: `mp-pip ${worst}` }) : null);
    const box = h('div', { class: 'mp-pm' }, b);
    b.addEventListener('click', () => { hideCard(); surface.fit(boundsOf(members), { max: 19 }); });
    return box;
  }

  /** A press on a marker moves it when the hand drags; a small slip is a press. */
  function bindMove(box, button, item) {
    button.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;
      const start = { x: e.clientX, y: e.clientY };
      let moved = false;
      button.setPointerCapture(e.pointerId);
      const move = (m) => {
        if (!moved && Math.hypot(m.clientX - start.x, m.clientY - start.y) < 5) return;
        if (!moved) { moved = true; dragging = true; hideCard(); choose({ type: item.camera ? 'camera' : 'link', id: item.id }); }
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
        if (geo) { const [px, py] = surface.project(item.x, item.y); [item.x, item.y] = surface.unproject(px + by[0], py + by[1]).map((v) => rd(v)); } else {
          item.x = round(clamp(item.x + by[0], 0, 1));
          item.y = round(clamp(item.y + by[1], 0, 1));
        }
        put(box, item);
        if (geo) layout(); else drawCones();
        panel?.sync();
        tell();
      } else if (e.key === 'Delete') { e.preventDefault(); remove(); }
    });
  }

  // ---------- the card over a camera

  function hideCard() {
    clearTimeout(cardTimer);
    if (card) { card.still?.destroy(); card.el.remove(); card = null; }
  }
  function showCard(anchor, c) {
    hideCard();
    if (dead || dragging) return;
    const st = state(c.camera);
    const picture = editing ? null : still(c);
    const el = h('div', { class: 'mp-panel mp-hcard', role: 'tooltip' },
      picture ? h('div', { class: 'mp-hpic' }, h('span', { class: 'mp-hph' }, mi('cam')), picture.el) : null,
      h('div', { class: 'mp-hb' }, h('b', {}, cameraName(c.camera)), h('span', { class: `mp-st ${st}` }, h('i', { class: 'mp-dot' }), STATE_WORDS[st]),
        h('small', {}, editing ? 'Press to choose it' : st === 'down' ? 'Press to see the last known state' : 'Press for the live picture')));
    stage.append(el);
    card = { el, still: picture };
    const sr = stage.getBoundingClientRect();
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
  function bindHover(el, c) {
    const show = () => { if (dragging) return; clearTimeout(cardTimer); cardTimer = setTimeout(() => showCard(el, c), 300); };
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
      b.classList.toggle('sel', b.classList.contains('mp-lk') && b.dataset.id === next?.id);
    }
    if (geo) layout(); else drawCones(); // a chosen camera is not in a bubble
    if (same && panel) panel.sync(); else drawPanel();
    onSelect(selected);
  }
  let onSelect = () => {};

  function remove() {
    if (!selected) return;
    if (selected.type === 'camera') items.cameras = items.cameras.filter((c) => c.id !== selected.id);
    else items.links = items.links.filter((l) => l.id !== selected.id);
    selected = null;
    drawMarkers();
    drawCones();
    drawPanel();
    tell();
  }

  /** The place of the i-th of some cameras dropped at (x, y): a little apart, so that none hides another. */
  function spot(x, y, i) {
    if (!geo) return [round(clamp(x + i * 0.03, 0, 1)), round(clamp(y + i * 0.03, 0, 1))];
    const [px, py] = surface.project(x, y);
    return surface.unproject(px + i * 30, py + i * 30).map((v) => rd(v));
  }

  function addCameras(devices, x, y) {
    const have = new Set(items.cameras.map((c) => c.camera));
    const fresh = devices.filter((d) => !have.has(d.id));
    if (!fresh.length) { toast(devices.length === 1 ? 'This camera is on the plan already.' : 'These cameras are on the plan already.', { kind: 'warn' }); return; }
    if (geo && !surface.isReady()) return;
    if (items.cameras.length + fresh.length > 500) { toast('A map holds at most 500 cameras.', { kind: 'bad' }); return; }
    fresh.forEach((d, i) => {
      const [px, py] = spot(x, y, i);
      const c = { id: newId(), camera: d.id, kind: 'default', x: px, y: py };
      items.cameras.push(c);
      learn(d.id, d.name);
    });
    if (fresh.length < devices.length) toast('Some of these cameras are on the plan already.', { kind: 'warn' });
    drawMarkers();
    choose({ type: 'camera', id: items.cameras[items.cameras.length - 1].id });
    tell();
  }

  function addLink(link) {
    if (items.links.length >= 50) { toast('A map holds at most 50 links.', { kind: 'bad' }); return null; }
    if (geo) {
      if (!surface.isReady()) return null;
      const here = surface.view(); // where the map looks now, as the plan's link goes to its middle
      [link.x, link.y] = [rd(here.x), rd(here.y)];
    }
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
      addCameras(dragged().devices.slice(0, 50), lon, lat);
    } else addCameras(dragged().devices.slice(0, 50), clamp((e.clientX - r.left) / r.width, 0, 1), clamp((e.clientY - r.top) / r.height, 0, 1));
  });
  stage.addEventListener('click', (e) => {
    if (!editing || performance.now() - lastDrag < 300 || (geo && surface.justPanned()) || e.target.closest('.mp-panel, button, .mp-hand')) return;
    if (selected) choose(null);
  });

  // ---------- the panel of the chosen camera or link, and the list when none is chosen

  const numberField = (label, min, max, step, get, set) => {
    const input = h('input', { class: 'mp-num', type: 'number', min: String(min), max: String(max), step: String(step), 'aria-label': label });
    input.addEventListener('input', () => { const v = parseFloat(input.value); if (!Number.isFinite(v)) return; set(clamp(v, min, max)); changedCone(); });
    return { input, get, el: h('label', { class: 'mp-f' }, h('span', {}, label), input) };
  };

  function cameraPanel(c) {
    const kind = h('ak-select', { label: 'Kind', value: c.kind }, CAMERA_KINDS.map(([v, t]) => h('option', { value: v }, t)));
    const cone = c.cone;
    const showCone = h('ak-switch', { checked: cone ? true : null }, 'Show the view cone');
    const fd = numberField('Direction (degrees)', 0, 359, 1, () => Math.round(c.cone?.dir || 0), (v) => { c.cone.dir = Math.round(v); });
    const fa = numberField('Angle (degrees)', 1, 360, 1, () => Math.round(c.cone?.angle || 90), (v) => { c.cone.angle = Math.round(v); });
    const fr = geo ? numberField('Range (metres)', 1, 10000, 1, () => Math.round(c.cone?.range || START_RANGE_GEO), (v) => { c.cone.range = Math.round(v); })
      : numberField('Range (% of the width)', 1, 100, 0.5, () => round((c.cone?.range || START_RANGE) * 100, 1), (v) => { c.cone.range = round(v / 100, 3); });
    const note = h('div', { class: 'mp-note' });
    const sync = (skip) => {
      for (const f of [fd, fa, fr]) if (f.input !== skip && f.input !== document.activeElement) f.input.value = String(f.get());
      const on = !!c.cone;
      for (const f of [fd, fa, fr]) f.input.disabled = !on;
      if (on && c.cone.angle >= 360) fd.input.disabled = true;
      note.textContent = !on ? 'Without a cone only the camera is drawn.' : c.cone.angle >= 360 ? 'A 360 degree camera draws a full circle: range only, no direction.' : c.cone.angle === 180 ? 'A 180 degree camera draws a half circle.' : `Drag the handles on the ${geo ? 'map' : 'plan'}, or type the numbers.`;
    };
    kind.addEventListener('change', () => {
      const was = defaultAngle(c.kind);
      c.kind = kind.value;
      if (c.cone && c.cone.angle === was) c.cone.angle = defaultAngle(c.kind);
      drawMarkers();
      drawCones();
      sync();
      tell();
    });
    showCone.addEventListener('change', () => {
      c.cone = showCone.checked ? { dir: 0, angle: defaultAngle(c.kind), range: geo ? START_RANGE_GEO : START_RANGE } : undefined;
      if (!showCone.checked) delete c.cone;
      drawCones();
      sync();
      tell();
    });
    const del = h('button', { type: 'button', class: 'pill small', onclick: remove }, icon('trash'), geo ? 'Remove from the map' : 'Remove from the plan');
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `View cone of ${cameraName(c.camera)}` },
      h('h4', {}, mi(camGlyph(c.kind, state(c.camera))), h('span', { class: 'grow' }, cameraName(c.camera)), close), kind, showCone, h('div', { class: 'mp-cf' }, fd.el, fa.el, fr.el), note, del);
    // The widgets of the kit give their value when the element is in the page: the first sync follows.
    sync();
    return { el, sync: () => { sync(); }, focus: () => kind.focus?.() };
  }

  function linkPanel(l) {
    const name = h('ak-field', { label: 'Name', value: l.name, maxlength: '100' });
    name.addEventListener('input', () => { l.name = String(name.value || '').trim() || l.name; relabel(); tell(); });
    const icons = h('ak-select', { label: 'Icon', value: l.icon || 'map' }, LINK_ICONS.map(([v, t]) => h('option', { value: v }, t)));
    icons.addEventListener('change', () => { l.icon = icons.value; drawMarkers(); tell(); });
    const list = maps() || [];
    const targets = list.filter((m) => m.id !== map.id);
    const target = h('ak-select', { label: 'Opens', value: l.target || '', placeholder: 'Choose a map…' }, targets.map((m) => h('option', { value: m.id }, m.name)),
      l.target && !list.some((m) => m.id === l.target) ? h('option', { value: l.target }, 'A map that is gone') : null);
    target.addEventListener('change', () => { l.target = target.value; drawMarkers(); tell(); drawPanel(); });
    const startOn = h('ak-switch', { checked: l.start ? true : null }, 'Open at a place');
    // What the place means is decided by the map it opens: a share of a picture, or a longitude and latitude.
    const toMap = list.find((m) => m.id === l.target)?.kind === 'geo';
    const fx = toMap ? numberField('Longitude', -180, 180, 0.0001, () => l.start?.x ?? 0, (v) => { l.start.x = round(v, 6); }) : numberField('Across (%)', 0, 100, 1, () => Math.round((l.start?.x ?? 0.5) * 100), (v) => { l.start.x = round(v / 100); });
    const fy = toMap ? numberField('Latitude', -85, 85, 0.0001, () => l.start?.y ?? 0, (v) => { l.start.y = round(v, 6); }) : numberField('Down (%)', 0, 100, 1, () => Math.round((l.start?.y ?? 0.5) * 100), (v) => { l.start.y = round(v / 100); });
    const fz = toMap ? numberField('Zoom (0 to 22)', 0, 22, 0.5, () => l.start?.zoom ?? 14, (v) => { l.start.zoom = v; }) : numberField('Zoom (times)', 0.5, 4, 0.25, () => l.start?.zoom ?? 1, (v) => { l.start.zoom = v; });
    const syncStart = () => { for (const f of [fx, fy, fz]) { f.input.disabled = !l.start; if (f.input !== document.activeElement) f.input.value = String(f.get()); } };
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
    const del = h('button', { type: 'button', class: 'pill small', onclick: remove }, icon('trash'), 'Remove the link');
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const gone = l.target && maps() && !list.some((m) => m.id === l.target);
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `Link ${l.name}` },
      h('h4', {}, mi(l.icon || 'map'), h('span', { class: 'grow' }, l.name), close), name, icons, target,
      gone ? h('div', { class: 'mp-note bad' }, 'This map is gone. Choose another one or remove the link.') : null,
      startOn, h('div', { class: 'mp-cf' }, fx.el, fy.el, fz.el), h('div', { class: 'mp-note' }, toMap ? 'The place and zoom are those of the geographic map it opens.' : 'The place and zoom are those of the plan it opens: the middle of the picture, as it looks at that zoom.'), del);
    return { el, sync: syncStart, focus: () => name.focus?.() };
  }

  /** Nothing chosen: every camera and link in a list, to reach one with the keyboard, and the links whose map is gone. */
  function overview() {
    const list = maps();
    const broken = list ? items.links.filter((l) => !list.some((m) => m.id === l.target)) : [];
    const row = (type, item, text, sub, glyph, bad) => h('button', { type: 'button', class: `mp-row${bad ? ' bad' : ''}`, onclick: () => choose({ type, id: item.id }) }, glyph, h('span', { class: 'grow' }, h('span', { class: 'mp-rt' }, text), sub ? h('small', {}, sub) : null));
    const el = h('div', { class: 'mp-panel mp-ap mp-list', role: 'region', 'aria-label': geo ? 'Cameras and links on the map' : 'Cameras and links on the plan' },
      h('h4', {}, h('span', { class: 'grow' }, geo ? 'On this map' : 'On this plan')),
      broken.length ? h('div', { class: 'mp-note bad', role: 'status' }, broken.length === 1 ? 'One link opens a map that is gone.' : `${broken.length} links open a map that is gone.`) : null,
      items.cameras.length || items.links.length ? h('div', { class: 'mp-rows' },
        items.cameras.map((c) => row('camera', c, cameraName(c.camera), kindWord(c.kind), mi(camGlyph(c.kind, state(c.camera))))),
        items.links.map((l) => row('link', l, l.name, broken.includes(l) ? 'This map is gone.' : '', mi(broken.includes(l) ? 'link-off' : l.icon || 'map'), broken.includes(l))))
        : h('div', { class: 'mp-note' }, `Drag cameras from the tree onto the ${geo ? 'map' : 'plan'}, or add a link.`));
    return { el, sync() {}, focus() {} };
  }

  function drawPanel() {
    if (!editing) return;
    panel?.el.remove();
    const c = selected?.type === 'camera' ? cameraOf(selected.id) : null;
    const l = selected?.type === 'link' ? linkOf(selected.id) : null;
    panel = c ? cameraPanel(c) : l ? linkPanel(l) : overview();
    rcol.prepend(panel.el);
    hint.hidden = !(c?.cone);
    if (c?.cone) hint.replaceChildren(icon('info'), 'The middle of the arc lengthens, its end widens, the dot beyond turns.');
  }

  // ---------- tools

  const tool = (name, label, run, extra = {}) => h('button', { type: 'button', class: 'mp-tb', 'data-tip': label, 'aria-label': label, onclick: run, ...extra }, mi(name));
  const zoomIn = tool('zoom-in', 'Zoom in', () => setZoom(zoom + 0.25));
  const zoomOut = tool('zoom-out', 'Zoom out', () => setZoom(zoom - 0.25));
  /** A map: every camera and link in view, or the world where there is none. */
  const fitAll = (animate = true) => {
    if (!surface.isReady()) return;
    const box = boundsOf([...items.cameras, ...items.links]);
    if (box) surface.fit(box, { max: 17, animate }); else surface.look({ x: 10, y: 30, zoom: 1.5 });
  };
  const fit = tool('fit', geo ? 'Show everything' : 'Fit the plan', () => { if (geo) return fitAll(); zoom = 1; size(); canvas.scrollLeft = canvas.scrollTop = 0; return undefined; });
  fill(toolsEl, zoomIn, zoomOut, h('hr'), fit);
  // Ctrl and the wheel zoom the plan, as on a map; the wheel alone scrolls it. A map zooms with the wheel itself.
  if (!geo) canvas.addEventListener('wheel', (e) => { if (e.ctrlKey) { e.preventDefault(); setZoom(zoom + (e.deltaY < 0 ? 0.15 : -0.15)); } }, { passive: false });

  // ---------- search: what is on this map by name, the other maps, and (a geographic map with a search address) places

  const timers = new Set();
  const later = (fn, ms) => { const t = setTimeout(() => { timers.delete(t); fn(); }, ms); timers.add(t); };
  const pinLayer = h('div', { class: 'mp-clusters' });
  let pin = null; // { x, y, name }: the place that was found, for a while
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
    const target = item.type === 'camera' ? cameraOf(item.id) : linkOf(item.id);
    if (!target) return;
    if (editing) choose({ type: item.type, id: item.id });
    if (geo) surface.flyTo(target.x, target.y, 17);
    else look({ x: target.x, y: target.y, zoom: 2 });
    later(() => { if (!dead) found(item.id); }, geo ? 700 : 100);
  };
  const lookUp = async (text) => {
    const r = await get(`viewing/mapsearch?q=${encodeURIComponent(text)}`);
    if (!r.available) throw new Error('No search address is set under Tile Servers, so places cannot be looked up.');
    return (r.results || []).map((p) => ({ label: p.name, sub: `${Math.abs(p.lat).toFixed(4)}° ${p.lat < 0 ? 'S' : 'N'}, ${Math.abs(p.lon).toFixed(4)}° ${p.lon < 0 ? 'W' : 'E'}`, icon: 'place', data: p }));
  };
  const finder = searchBox({
    note: geo ? 'Places come from the search address set under Visuals > Maps > Tile Servers.' : 'This box finds the cameras and links of this plan.',
    groups: () => [
      { title: 'Cameras', icon: 'cam', items: items.cameras.map((c) => ({ label: cameraName(c.camera), sub: STATE_WORDS[state(c.camera)], icon: camGlyph(c.kind, state(c.camera)), data: { type: 'camera', id: c.id } })) },
      { title: 'Links', icon: 'link', items: items.links.map((l) => ({ label: l.name, sub: 'Link', icon: l.icon || 'map', data: { type: 'link', id: l.id } })) },
      ...(geo && search?.maps?.() ? [{ title: 'Maps', icon: 'map', items: search.maps().filter((m) => m.id !== map.id).map((m) => ({ label: m.name, sub: m.kind === 'geo' ? 'Geographic map' : 'Floor plan', icon: m.kind === 'geo' ? 'map' : 'building', data: { type: 'map', id: m.id } })) }] : []),
    ],
    onPick: (item, kind) => {
      if (kind === 'places') {
        const p = item.data;
        pin = { x: p.lon, y: p.lat, name: item.label.split(',')[0] };
        drawPin();
        if (p.box) surface.fit([[p.box[0], p.box[1]], [p.box[2], p.box[3]]], { max: 17 }); else surface.flyTo(p.lon, p.lat, 14);
        later(() => { pin = null; drawPin(); }, 12000);
      } else if (item.data.type === 'map') search?.open(item.data.id);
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
      if (surface.canSearch()) finder.usePlaces(lookUp);
    });
  }

  setPicture();
  drawMarkers();
  drawCones();
  if (editing) drawPanel();

  return {
    el: stage, rcol, tools: toolsEl, canvas,
    /** What the editor holds now (a copy). */
    items: () => copyOf(items),
    /** The chosen item: { type, id } or null. */
    selected: () => selected,
    onSelect: (fn) => { onSelect = fn; },
    addTool: (button) => toolsEl.insertBefore(button, zoomIn),
    addCameras, addLink, newId, look,
    remove: () => remove(),
    /** Draws what the editor holds as `next`: after Discard, or when the page took another version. */
    load(next) { items = copyOf(next); items.cameras ||= []; items.links ||= []; if (selected && !(cameraOf(selected.id) || linkOf(selected.id))) selected = null; drawMarkers(); drawCones(); drawPanel(); },
    /** A new picture (the token of the map changed). */
    pictureChanged(next) { map = next; setPicture(); },
    /** The states of the cameras changed: the colours of markers and cones. */
    refreshStates() {
      for (const c of items.cameras) {
        const b = markers.querySelector(`.mp-cam[data-id="${CSS.escape(c.id)}"]`);
        if (!b) continue;
        const st = state(c.camera);
        b.className = `mp-cam ${st}${selected?.id === c.id ? ' selcam' : ''}`;
        b.replaceChildren(...markerParts(c, st).filter(Boolean));
        b.setAttribute('aria-label', cameraLabel(c));
      }
      if (geo) { clusterSig = ''; layout(); } else drawCones();
    },
    /** Names became known: the labels again. */
    redraw() { drawMarkers(); drawCones(); drawPanel(); },
    hasPicture: () => hasPicture,
    stop() { dead = true; watch.disconnect(); sideWatch.disconnect(); hideCard(); surface?.stop(); finder.stop(); for (const t of timers) clearTimeout(t); timers.clear(); for (const up of [...ending]) up(); },
  };
}
