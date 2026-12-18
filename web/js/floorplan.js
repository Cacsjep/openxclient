// The stage of a floor plan, for the editor on its page (maps.js) and for the tab of the Viewing mode (mapview.js): the picture,
// the cameras with the colour of their state and their view cone, the links to other maps, zoom, the card that stands over a
// camera, and in the editor the placing, moving and removing of cameras and links, the handles of the cone and the panel of
// numbers. A place is 0 to 1 across and down the picture, a range a fraction of its width (api\maps.rs). Names reach the page
// as text through `h()` only. `stop()` ends the observer, the timers and the pointer listeners.
import { h, fill, icon, toast } from './util.js';
import { mi, camGlyph, CAMERA_KINDS, LINK_ICONS, STATE_WORDS } from './mapicons.js';
import { dragged } from './tree.js';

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

/**
 * Builds the stage. `map`: { id, name, picture, items: { cameras, links } }. Options:
 *   editing   the editor: markers move, handles show, a drop from the tree places a camera
 *   pictureUrl(map) the address of the picture, or '' for none
 *   cameraName(id) the name of a camera, state(id) 'ok' | 'warn' | 'down', learn(id, name) a camera that was dropped from the tree
 *   changed(items) the editor's items after a change (copies)
 *   pressCamera(camera, marker) the viewer's press on a camera; follow(link) a press on a link
 *   still(camera) { el, destroy } for the card over a camera, or null
 *   maps() the maps the editor may link to, [{ id, name }]; null while not read
 */
export function floorPlan({ map, editing = false, pictureUrl = () => '', cameraName = () => 'Camera', state = () => 'ok', learn = () => {}, changed = () => {}, pressCamera = () => {}, follow = () => {}, still = () => null, maps = () => null }) {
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

  const stage = h('div', { class: `mp-stage${editing ? ' editing' : ''}`, tabindex: '-1' });
  const canvas = h('div', { class: 'mp-canvas' });
  const wrap = h('div', { class: 'mp-wrap' });
  const img = h('img', { class: 'mp-pic', alt: '', draggable: 'false', hidden: true });
  const blank = h('div', { class: 'mp-blank' });
  const overlay = sv('svg', { class: 'mp-svg', 'aria-hidden': 'true' });
  const coneLayer = sv('g');
  const handleLayer = sv('g');
  overlay.append(coneLayer, handleLayer);
  const markers = h('div', { class: 'mp-markers' });
  wrap.append(blank, img, overlay, markers);
  canvas.append(wrap);
  const rcol = h('div', { class: 'mp-rcol' });
  const hint = h('div', { class: 'mp-panel mp-hint', hidden: true });
  const toolsEl = h('div', { class: 'mp-panel mp-tools', role: 'toolbar', 'aria-label': 'Plan tools', 'aria-orientation': 'vertical' });
  stage.append(canvas, toolsEl, rcol, hint);

  // ---------- size and zoom

  const size = () => {
    const w = stage.clientWidth;
    const hh = stage.clientHeight;
    if (!w) return;
    const base = Math.max(240, Math.min(w - 120, (hh - 80) * aspect));
    wrap.style.width = `${Math.round(base * zoom)}px`;
    wrap.style.aspectRatio = String(aspect);
    overlay.setAttribute('viewBox', `0 0 ${SIDE} ${SIDE / aspect}`);
    stage.classList.toggle('far', zoom < 0.8);
    drawCones();
  };
  const watch = new ResizeObserver(size);
  watch.observe(stage);
  const setZoom = (z) => { zoom = clamp(z, 0.5, 4); size(); };
  /** Shows a place at the middle, with a zoom: where a link to this plan begins. */
  const look = ({ x, y, zoom: z } = {}) => {
    if (Number.isFinite(z)) zoom = clamp(z, 0.5, 4);
    size();
    if (Number.isFinite(x) && Number.isFinite(y)) {
      requestAnimationFrame(() => { canvas.scrollLeft = x * wrap.offsetWidth - canvas.clientWidth / 2 + wrap.offsetLeft; canvas.scrollTop = y * wrap.offsetHeight - canvas.clientHeight / 2 + wrap.offsetTop; });
    }
  };

  const setPicture = () => {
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
  const at = (c) => [c.x * SIDE, (c.y * SIDE) / aspect];

  const coneEl = (c, sel) => {
    const [cx, cy] = at(c);
    const r = c.cone.range * SIDE;
    const cls = `mp-cone ${state(c.camera)}${sel ? ' sel' : ''}`;
    if (c.cone.angle >= 360) return sv('circle', { class: cls, cx, cy, r });
    const d0 = (c.cone.dir || 0) - c.cone.angle / 2;
    const d1 = (c.cone.dir || 0) + c.cone.angle / 2;
    const [x0, y0] = polar(cx, cy, r, d0);
    const [x1, y1] = polar(cx, cy, r, d1);
    return sv('path', { class: cls, d: `M${cx} ${cy}L${x0} ${y0}A${r} ${r} 0 ${c.cone.angle > 180 ? 1 : 0} 1 ${x1} ${y1}Z` });
  };

  /** The handles of the chosen camera: range at the middle of the arc, width at its end, a stick beyond it that turns (none of the last two at 360). */
  function handlesEl(c) {
    const g = sv('g', { class: 'mp-hands' });
    const k = SIDE / Math.max(240, wrap.offsetWidth || 700);
    const [cx, cy] = at(c);
    const r = c.cone.range * SIDE;
    const full = c.cone.angle >= 360;
    const dir = full ? 0 : c.cone.dir || 0;
    const make = (which, p, label, cursor) => {
      const e = sv('circle', { class: `mp-hand ${which}`, cx: p[0], cy: p[1], r: 6.5 * k, role: 'img', 'aria-label': label });
      e.style.cursor = cursor;
      e.addEventListener('pointerdown', (ev) => {
        if (ev.button !== 0) return;
        ev.preventDefault();
        ev.stopPropagation();
        e.setPointerCapture(ev.pointerId);
        const move = (m) => {
          const box = overlay.getBoundingClientRect();
          const vx = ((m.clientX - box.left) / box.width) * SIDE - cx;
          const vy = ((m.clientY - box.top) / box.height) * (SIDE / aspect) - cy;
          const dist = Math.hypot(vx, vy);
          const a = (Math.atan2(vx, -vy) * 180) / Math.PI;
          if (which === 'rng') c.cone.range = round(clamp(dist / SIDE, 0.01, 1), 3);
          else if (which === 'rot') c.cone.dir = Math.round((a + 360) % 360);
          else c.cone.angle = clamp(Math.round(2 * Math.abs(((a - (c.cone.dir || 0) + 540) % 360) - 180)), 5, 359);
          changedCone();
        };
        const up = () => { e.removeEventListener('pointermove', move); e.removeEventListener('pointerup', up); e.removeEventListener('pointercancel', up); lastDrag = performance.now(); };
        e.addEventListener('pointermove', move);
        e.addEventListener('pointerup', up);
        e.addEventListener('pointercancel', up);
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
    for (const c of items.cameras) if (c.cone) coneLayer.append(coneEl(c, editing && chosen === c));
    if (editing && chosen?.cone) handleLayer.append(handlesEl(chosen));
  }
  const changedCone = () => { drawCones(); panel?.sync(); tell(); };
  const tell = () => changed(copyOf(items));

  // ---------- markers

  const cameraLabel = (c) => `${cameraName(c.camera)}, ${kindWord(c.kind)}, ${STATE_WORDS[state(c.camera)]}`;
  const place = (el, x, y) => { el.style.left = `${x * 100}%`; el.style.top = `${y * 100}%`; };

  function cameraMarker(c, n) {
    const st = state(c.camera);
    const b = h('button', { type: 'button', class: `mp-cam ${st}${selected?.id === c.id ? ' selcam' : ''}`, dataset: { id: c.id }, 'aria-label': cameraLabel(c) },
      mi(camGlyph(c.kind, st)), h('span', { class: 'mp-nb', 'aria-hidden': 'true' }, String(n)), h('span', { class: 'mp-cn', 'aria-hidden': 'true' }, cameraName(c.camera)));
    const box = h('div', { class: 'mp-pm' }, b);
    place(box, c.x, c.y);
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
    place(box, l.x, l.y);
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
    markers.replaceChildren(...items.cameras.map((c, i) => cameraMarker(c, i + 1)), ...items.links.map(linkMarker));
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
        item.x = round(clamp((m.clientX - r.left) / r.width, 0, 1));
        item.y = round(clamp((m.clientY - r.top) / r.height, 0, 1));
        place(box, item.x, item.y);
        drawCones();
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
      const step = e.shiftKey ? 0.05 : 0.01;
      const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
      if (by) {
        e.preventDefault();
        item.x = round(clamp(item.x + by[0], 0, 1));
        item.y = round(clamp(item.y + by[1], 0, 1));
        place(box, item.x, item.y);
        drawCones();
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
      picture ? h('div', { class: 'mp-hpic' }, picture.el) : null,
      h('div', { class: 'mp-hb' }, h('b', {}, cameraName(c.camera)), h('span', { class: `mp-st ${st}` }, h('i', { class: 'mp-dot' }), STATE_WORDS[st]),
        h('small', {}, editing ? 'Press to choose it' : st === 'down' ? 'Press to see the last known state' : 'Press for the live picture')));
    stage.append(el);
    card = { el, still: picture };
    const sr = stage.getBoundingClientRect();
    const ar = anchor.getBoundingClientRect();
    const w = el.offsetWidth;
    const ht = el.offsetHeight;
    let top = ar.top - sr.top - ht - 12;
    if (top < 8) top = ar.bottom - sr.top + 12;
    el.style.left = `${clamp(ar.left - sr.left + ar.width / 2 - w / 2, 8, Math.max(8, sr.width - w - 8))}px`;
    el.style.top = `${top}px`;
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
    drawCones();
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

  function addCameras(devices, x, y) {
    const have = new Set(items.cameras.map((c) => c.camera));
    const fresh = devices.filter((d) => !have.has(d.id));
    if (!fresh.length) { toast(devices.length === 1 ? 'This camera is on the plan already.' : 'These cameras are on the plan already.', { kind: 'warn' }); return; }
    if (items.cameras.length + fresh.length > 500) { toast('A map holds at most 500 cameras.', { kind: 'bad' }); return; }
    fresh.forEach((d, i) => {
      const c = { id: newId(), camera: d.id, kind: 'default', x: round(clamp(x + i * 0.03, 0, 1)), y: round(clamp(y + i * 0.03, 0, 1)) };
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
    addCameras(dragged().devices.slice(0, 50), clamp((e.clientX - r.left) / r.width, 0, 1), clamp((e.clientY - r.top) / r.height, 0, 1));
  });
  stage.addEventListener('click', (e) => {
    if (!editing || performance.now() - lastDrag < 300 || e.target.closest('.mp-panel, button, .mp-hand')) return;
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
    const fr = numberField('Range (% of the width)', 1, 100, 0.5, () => round((c.cone?.range || START_RANGE) * 100, 1), (v) => { c.cone.range = round(v / 100, 3); });
    const note = h('div', { class: 'mp-note' });
    const sync = (skip) => {
      for (const f of [fd, fa, fr]) if (f.input !== skip && f.input !== document.activeElement) f.input.value = String(f.get());
      const on = !!c.cone;
      for (const f of [fd, fa, fr]) f.input.disabled = !on;
      if (on && c.cone.angle >= 360) fd.input.disabled = true;
      note.textContent = !on ? 'Without a cone only the camera is drawn.' : c.cone.angle >= 360 ? 'A 360 degree camera draws a full circle: range only, no direction.' : c.cone.angle === 180 ? 'A 180 degree camera draws a half circle.' : 'Drag the handles on the plan, or type the numbers.';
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
      c.cone = showCone.checked ? { dir: 0, angle: defaultAngle(c.kind), range: START_RANGE } : undefined;
      if (!showCone.checked) delete c.cone;
      drawCones();
      sync();
      tell();
    });
    const del = h('button', { type: 'button', class: 'pill small', onclick: remove }, icon('trash'), 'Remove from the plan');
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
    const fx = numberField('Across (%)', 0, 100, 1, () => Math.round((l.start?.x ?? 0.5) * 100), (v) => { l.start.x = round(v / 100); });
    const fy = numberField('Down (%)', 0, 100, 1, () => Math.round((l.start?.y ?? 0.5) * 100), (v) => { l.start.y = round(v / 100); });
    const fz = numberField('Zoom (times)', 0.5, 4, 0.25, () => l.start?.zoom ?? 1, (v) => { l.start.zoom = v; });
    const syncStart = () => { for (const f of [fx, fy, fz]) { f.input.disabled = !l.start; if (f.input !== document.activeElement) f.input.value = String(f.get()); } };
    startOn.addEventListener('change', () => { if (startOn.checked) l.start = { x: 0.5, y: 0.5, zoom: 1 }; else delete l.start; syncStart(); tell(); });
    for (const f of [fx, fy, fz]) f.input.addEventListener('input', () => { syncStart(); tell(); });
    syncStart();
    const relabel = () => { const b = markers.querySelector(`.mp-lk[data-id="${CSS.escape(l.id)}"] .mp-lbl`); if (b) b.firstChild.textContent = l.name; };
    const del = h('button', { type: 'button', class: 'pill small', onclick: remove }, icon('trash'), 'Remove the link');
    const close = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close', title: 'Close', onclick: () => choose(null) }, mi('close'));
    const gone = l.target && maps() && !list.some((m) => m.id === l.target);
    const el = h('div', { class: 'mp-panel mp-ap', role: 'region', 'aria-label': `Link ${l.name}` },
      h('h4', {}, mi(l.icon || 'map'), h('span', { class: 'grow' }, l.name), close), name, icons, target,
      gone ? h('div', { class: 'mp-note bad' }, 'This map is gone. Choose another one or remove the link.') : null,
      startOn, h('div', { class: 'mp-cf' }, fx.el, fy.el, fz.el), h('div', { class: 'mp-note' }, 'The place and zoom are those of the plan it opens: the middle of the picture, as it looks at that zoom.'), del);
    return { el, sync: syncStart, focus: () => name.focus?.() };
  }

  /** Nothing chosen: every camera and link in a list, to reach one with the keyboard, and the links whose map is gone. */
  function overview() {
    const list = maps();
    const broken = list ? items.links.filter((l) => !list.some((m) => m.id === l.target)) : [];
    const row = (type, item, text, sub, glyph, bad) => h('button', { type: 'button', class: `mp-row${bad ? ' bad' : ''}`, onclick: () => choose({ type, id: item.id }) }, glyph, h('span', { class: 'grow' }, h('span', { class: 'mp-rt' }, text), sub ? h('small', {}, sub) : null));
    const el = h('div', { class: 'mp-panel mp-ap mp-list', role: 'region', 'aria-label': 'Cameras and links on the plan' },
      h('h4', {}, h('span', { class: 'grow' }, 'On this plan')),
      broken.length ? h('div', { class: 'mp-note bad', role: 'status' }, broken.length === 1 ? 'One link opens a map that is gone.' : `${broken.length} links open a map that is gone.`) : null,
      items.cameras.length || items.links.length ? h('div', { class: 'mp-rows' },
        items.cameras.map((c) => row('camera', c, cameraName(c.camera), kindWord(c.kind), mi(camGlyph(c.kind, state(c.camera))))),
        items.links.map((l) => row('link', l, l.name, broken.includes(l) ? 'This map is gone.' : '', mi(broken.includes(l) ? 'link-off' : l.icon || 'map'), broken.includes(l))))
        : h('div', { class: 'mp-note' }, 'Drag cameras from the tree onto the plan, or add a link.'));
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
  const fit = tool('fit', 'Fit the plan', () => { zoom = 1; size(); canvas.scrollLeft = canvas.scrollTop = 0; });
  const extra = [];
  fill(toolsEl, ...extra, zoomIn, zoomOut, h('hr'), fit);
  // Ctrl and the wheel zoom the plan, as on a map; the wheel alone scrolls it.
  canvas.addEventListener('wheel', (e) => { if (e.ctrlKey) { e.preventDefault(); setZoom(zoom + (e.deltaY < 0 ? 0.15 : -0.15)); } }, { passive: false });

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
        b.replaceChildren(mi(camGlyph(c.kind, st)), h('span', { class: 'mp-nb', 'aria-hidden': 'true' }, String(items.cameras.indexOf(c) + 1)), h('span', { class: 'mp-cn', 'aria-hidden': 'true' }, cameraName(c.camera)));
        b.setAttribute('aria-label', cameraLabel(c));
      }
      drawCones();
    },
    /** Names became known: the labels again. */
    redraw() { drawMarkers(); drawCones(); drawPanel(); },
    hasPicture: () => hasPicture,
    stop() { dead = true; watch.disconnect(); hideCard(); },
  };
}
