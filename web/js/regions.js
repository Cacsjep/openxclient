// Areas of a camera picture as a grid of cells that is painted with the mouse: where motion is not
// detected, and what a privacy mask covers. Milestone keeps both as cells of a grid (8x8 to 64x64).
import { h } from './util.js';

export const GRIDS = [8, 16, 32, 64];
/** "Grid16X16" -> 16, and back. */
export const gridOf = (name) => Number(/(\d+)/.exec(name || '')?.[1]) || 8;
export const gridName = (n) => `Grid${n}X${n}`;

/** The excluded regions of motion detection: one character per cell from the top left, row by row; 1 is excluded. */
export function regionsParse(text, n) {
  const cells = new Uint8Array(n * n);
  for (let i = 0; i < cells.length; i++) cells[i] = text?.[i] === '1' ? 1 : 0;
  return cells;
}
export const regionsText = (cells) => Array.from(cells, (c) => (c ? '1' : '0')).join('');

/** The same picture areas on another grid. On a coarser grid a cell is marked when any part of it was: rather too much covered than too little. */
export function resample(cells, from, to) {
  const out = new Uint8Array(to * to);
  if (to >= from) { for (let y = 0; y < to; y++) for (let x = 0; x < to; x++) out[y * to + x] = cells[Math.floor((y * from) / to) * from + Math.floor((x * from) / to)]; return out; }
  for (let y = 0; y < from; y++) for (let x = 0; x < from; x++) { const v = cells[y * from + x]; const i = Math.floor((y * to) / from) * to + Math.floor((x * to) / from); if (v && !out[i]) out[i] = v; }
  return out;
}

/**
 * A privacy mask as Milestone writes it:
 *   <mask><methods><solid id="0" motionDetection="false" removable="false" /><blur id="1" level="3" … /></methods>
 *   <grid size="8x8"><cells><cell x="1" y="2" methodId="0" /></cells></grid></mask>
 * Read as { size, methods: [{ kind, level, removable, motion }], cells } where a cell holds 0 (free) or
 * the place of its method plus one. No mask at all is an empty text.
 */
export function maskParse(xml) {
  const none = { size: 8, methods: [], cells: new Uint8Array(64) };
  if (!xml) return none;
  const doc = new DOMParser().parseFromString(xml, 'application/xml');
  if (doc.querySelector('parsererror') || !doc.querySelector('mask')) return none;
  const size = Number(/^(\d+)x\1$/.exec(doc.querySelector('grid')?.getAttribute('size') || '')?.[1]) || 8;
  const ids = new Map();
  const methods = [...(doc.querySelector('methods')?.children || [])].map((m, i) => {
    ids.set(m.getAttribute('id'), i + 1);
    return { kind: m.tagName === 'blur' ? 'blur' : 'solid', level: Number(m.getAttribute('level')) || 3, removable: m.getAttribute('removable') === 'true', motion: m.getAttribute('motionDetection') === 'true' };
  });
  const cells = new Uint8Array(size * size);
  for (const c of doc.querySelectorAll('cell')) {
    const x = Number(c.getAttribute('x')), y = Number(c.getAttribute('y'));
    if (x >= 0 && x < size && y >= 0 && y < size) cells[y * size + x] = ids.get(c.getAttribute('methodId')) || 0;
  }
  return { size, methods, cells };
}

/** The text for Milestone; empty when nothing is covered (it refuses a mask without cells). Methods nobody uses are left out. */
export function maskXml({ size, methods, cells }) {
  const used = methods.map((m, i) => [m, i + 1]).filter(([, n]) => cells.includes(n));
  if (!used.length) return '';
  const id = new Map(used.map(([, n], i) => [n, i]));
  const how = used.map(([m, n]) => `<${m.kind}${` id="${id.get(n)}"`}${m.kind === 'blur' ? ` level="${m.level}"` : ''} motionDetection="${!!m.motion}" removable="${!!m.removable}" />`).join('');
  let out = '';
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) if (id.has(cells[y * size + x])) out += `<cell x="${x}" y="${y}" methodId="${id.get(cells[y * size + x])}" />`;
  return `<mask><methods>${how}</methods><grid size="${size}x${size}"><cells>${out}</cells></grid></mask>`;
}

// Measured on 2026 R2: <blur> takes the levels 1 to 10 (0, 11 and more, and none at all are refused
// as "out of range"), <solid> takes no level, and either may be permanent or liftable. Management
// Client's slider runs from light to solid; here it is the ten levels and solid as the eleventh step.
export const SOLID = 11;

/**
 * A mask of Milestone as the two masks Management Client has: the cells hold 1 (permanent) or 2
 * (liftable). `mem` ({ size, blur }) is what a mask nothing is painted with yet starts from. Each of
 * the two takes its blurring and its motion detection from the first method of its kind that covers
 * cells; `simplified` says that Milestone has more kinds than these two, so a change here loses some.
 */
export function twoMasks(xml, mem) {
  const m = maskParse(xml);
  const blur = { ...mem.blur }, motion = { 1: false, 2: true }, met = new Map();
  const brush = m.methods.map((k) => (k.removable ? 2 : 1));
  const how = (k) => `${k.kind}|${k.kind === 'blur' ? k.level : ''}|${k.motion}`;
  let simplified = false;
  m.methods.forEach((k, i) => {
    if (!m.cells.includes(i + 1)) return;
    if (met.has(brush[i])) { simplified = simplified || met.get(brush[i]) !== how(k); return; }
    met.set(brush[i], how(k));
    blur[brush[i]] = k.kind === 'solid' ? SOLID : Math.min(10, Math.max(1, k.level));
    motion[brush[i]] = k.motion;
  });
  return { size: met.size ? m.size : mem.size, cells: met.size ? Uint8Array.from(m.cells, (c) => (c ? brush[c - 1] || 0 : 0)) : new Uint8Array(mem.size * mem.size), blur, motion, simplified };
}
/** The two masks as Milestone's text. */
export const masksXml = (size, cells, blur, motion) => maskXml({ size, cells, methods: [1, 2].map((b) => ({ kind: blur[b] >= SOLID ? 'solid' : 'blur', level: blur[b], removable: b === 2, motion: motion[b] })) });

/**
 * The picture with the grid on top. Dragging paints cells with the brush, or clears them when the
 * drag began on a cell that already had it. `colors[v]` is the fill of cell value v; `source()` gives
 * the canvas or video of the live picture (or nothing: a plain ground); the canvas takes its shape.
 * `pen` is how many cells wide the pen is; `can: false` only shows.
 */
export function painter({ size, cells, colors, brush = 1, pen = 1, can = true, source = () => null, change = () => {} }) {
  const canvas = h('canvas', { class: 'paint', width: 1280, height: 720, tabindex: '0', role: 'img', 'aria-label': 'Picture areas: drag to mark cells' });
  const g = canvas.getContext('2d');
  let n = size, grid = cells, now = brush, wide = pen, drag = null;
  const draw = () => {
    const src = source();
    const sw = src ? src.videoWidth || src.width : 0, sh = src ? src.videoHeight || src.height : 0;
    const has = sw > 16 && sh > 9; // the live view's canvas is 16 x 9 until its first picture
    const tall = has ? Math.round((canvas.width * sh) / sw) : canvas.height;
    if (canvas.height !== tall && tall >= 360 && tall <= 1920) canvas.height = tall;
    const w = canvas.width, hgt = canvas.height;
    // Black only behind a picture: without one the canvas is clear and the page's own surface shows.
    g.clearRect(0, 0, w, hgt);
    if (has) { g.fillStyle = '#000'; g.fillRect(0, 0, w, hgt); }
    try { if (has) g.drawImage(src, 0, 0, w, hgt); } catch { /* a picture that is not ready */ }
    const cw = w / n, ch = hgt / n;
    for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) { const v = grid[y * n + x]; if (v && colors[v]) { g.fillStyle = colors[v]; g.fillRect(x * cw, y * ch, cw + 0.5, ch + 0.5); } }
    g.strokeStyle = 'rgba(255,255,255,.16)'; g.lineWidth = 2; g.beginPath();
    for (let i = 1; i < n; i++) { g.moveTo(Math.round(i * cw) + 0.5, 0); g.lineTo(Math.round(i * cw) + 0.5, hgt); g.moveTo(0, Math.round(i * ch) + 0.5); g.lineTo(w, Math.round(i * ch) + 0.5); }
    g.stroke();
  };
  const at = (e) => { const r = canvas.getBoundingClientRect(); const x = Math.floor(((e.clientX - r.left) / r.width) * n), y = Math.floor(((e.clientY - r.top) / r.height) * n); return x >= 0 && y >= 0 && x < n && y < n ? y * n + x : -1; };
  // The pen covers `wide` cells each way, with the pointer in its middle.
  const put = (e) => {
    const i = at(e);
    if (i < 0) return;
    const x0 = (i % n) - Math.floor((wide - 1) / 2), y0 = Math.floor(i / n) - Math.floor((wide - 1) / 2);
    let any = false;
    for (let y = Math.max(0, y0); y < Math.min(n, y0 + wide); y++) for (let x = Math.max(0, x0); x < Math.min(n, x0 + wide); x++) if (grid[y * n + x] !== drag.to) { grid[y * n + x] = drag.to; any = true; }
    if (any) { drag.changed = true; draw(); }
  };
  canvas.addEventListener('pointerdown', (e) => { const i = at(e); if (!can || i < 0 || e.button) return; canvas.setPointerCapture(e.pointerId); drag = { to: grid[i] === now ? 0 : now, changed: false }; put(e); });
  canvas.addEventListener('pointermove', (e) => { if (drag) put(e); });
  const end = () => { if (drag?.changed) change(grid); drag = null; };
  canvas.addEventListener('pointerup', end);
  canvas.addEventListener('pointercancel', end);
  // The picture behind moves on while the page shows it: drawn again with every frame of the screen (the
  // browser holds frames back while the tab is hidden), until the canvas leaves the page.
  // At most about 30 times a second: the live picture under it comes no faster, and a 144 Hz screen would draw it five times over.
  let drawn = 0;
  const tick = (t) => { if (!canvas.isConnected) return; if (!drag && t - drawn >= 33) { drawn = t; draw(); } requestAnimationFrame(tick); };
  queueMicrotask(() => { draw(); requestAnimationFrame(tick); });
  return {
    el: canvas,
    cells: () => grid,
    brush: (v) => { now = v; },
    pen: (v) => { wide = v; },
    set: (next, nextSize = n) => { grid = next; n = nextSize; draw(); },
    all: (v) => { grid.fill(v); draw(); change(grid); },
  };
}
