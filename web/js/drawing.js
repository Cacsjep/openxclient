// A CAD drawing as the ground of a floor plan, as the service keeps it (src\dxf.rs, `Plan`): `readDrawing` fetches one, `drawingGround`
// draws the part that is in sight on a canvas, sharp at every zoom, in the quiet colours of the theme, and `choosePart` is the dialog
// that shows a DXF file and gives the part of it that was chosen. Names of layers and texts reach the page through the canvas only.
import { h } from './util.js';
import { getKept } from './api.js';
import { formDialog } from './ui.js';

/** The nearest a drawing is shown, in times the size that fits (api\maps.rs, PLAN_ZOOM_AT_MOST). */
export const DRAWING_ZOOM = 32;
/** Pixels drawn round what is in sight, so that a small step of scrolling draws nothing. */
const ROUND = 200;
/** Texts smaller than this many pixels are not drawn. */
const SMALLEST_TEXT = 4;
/** Points of one stroke: a browser takes long over one path of all of them. */
const POINTS_AT_ONCE = 4000;
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));

/** A drawing the service sent, with the box of every line beside it. */
export function prepared(plan) {
  for (const line of plan.lines) {
    const p = line[2];
    let [l, t, r, b] = [Infinity, Infinity, -Infinity, -Infinity];
    for (let i = 0; i < p.length; i += 2) { l = Math.min(l, p[i]); r = Math.max(r, p[i]); t = Math.min(t, p[i + 1]); b = Math.max(b, p[i + 1]); }
    line.box = [l, t, r, b];
  }
  return plan;
}
export const readDrawing = async (url) => prepared(await getKept(url.replace(/^api\//, '')));

/** The lines of a text no wider than `width` pixels (0: as they are). */
function wrapped(ctx, text, width) {
  const out = [];
  for (const line of text.split('\n')) {
    let now = '';
    for (const word of line.split(' ')) {
      const more = now ? `${now} ${word}` : word;
      if (width && now && ctx.measureText(more).width > width) { out.push(now); now = word; } else now = more;
    }
    out.push(now);
  }
  return out;
}

/** Draws of `plan` what lies in the box [x, y, w, h] of pixels, where the whole plan is `across` pixels wide. */
function paint(canvas, plan, across, [x, y, w, tall]) {
  const dpr = window.devicePixelRatio || 1;
  const [pw, ph] = [Math.max(1, Math.round(w * dpr)), Math.max(1, Math.round(tall * dpr))];
  if (canvas.width !== pw || canvas.height !== ph) { canvas.width = pw; canvas.height = ph; }
  const ctx = canvas.getContext('2d');
  const css = getComputedStyle(canvas);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, tall);
  const k = across / plan.w;
  const [l, t, r, b] = [x / k, y / k, (x + w) / k, (y + tall) / k];
  ctx.strokeStyle = css.getPropertyValue('--plan-line').trim();
  ctx.lineWidth = 1;
  ctx.lineJoin = 'round';
  let points = 0;
  ctx.beginPath();
  const off = plan.layers.map(([, on]) => !on); // off or frozen when the drawing was saved
  for (const { 0: layer, 1: closed, 2: p, box } of plan.lines) {
    if (off[layer] || box[0] > r || box[2] < l || box[1] > b || box[3] < t) continue;
    if ((box[2] - box[0]) * k < 0.4 && (box[3] - box[1]) * k < 0.4) continue; // less than can be seen
    ctx.moveTo(p[0] * k - x, p[1] * k - y);
    for (let i = 2; i < p.length; i += 2) ctx.lineTo(p[i] * k - x, p[i + 1] * k - y);
    if (closed) ctx.closePath();
    points += p.length / 2;
    if (points > POINTS_AT_ONCE) { ctx.stroke(); ctx.beginPath(); points = 0; }
  }
  ctx.stroke();
  ctx.fillStyle = css.getPropertyValue('--plan-text').trim();
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  const face = css.fontFamily;
  const away = 600 / k; // a text reaches this far from its place at the most, or is cut at the edge
  for (const [layer, tx, ty, height, angle, ax, ay, width, text] of plan.texts) {
    const px = height * k * 1.35; // the height of a drawing is that of a capital
    if (off[layer] || px < SMALLEST_TEXT || tx < l - away || tx > r + away || ty < t - away || ty > b + away) continue;
    ctx.font = `${px}px ${face}`;
    const lines = wrapped(ctx, text, width * k);
    const step = px * 1.2;
    const whole = height * k + (lines.length - 1) * step;
    ctx.save();
    ctx.translate(tx * k - x, ty * k - y);
    ctx.rotate((-angle * Math.PI) / 180);
    lines.forEach((line, i) => ctx.fillText(line, ax ? -ax * ctx.measureText(line).width : 0, ay * whole - whole + height * k + i * step));
    ctx.restore();
  }
}

/** The ground in `wrap`, which scrolls in `room`. `sync()` after every zoom, scroll and change of size. */
export function drawingGround(room, wrap) {
  const el = h('canvas', { class: 'mp-draw', hidden: true, 'aria-hidden': 'true' });
  let plan = null;
  let drawn = null; // { across, box } of what the canvas holds
  let frame = 0;
  const now = () => {
    frame = 0;
    if (!plan || !room.clientWidth) return;
    const across = wrap.offsetWidth;
    const down = wrap.offsetHeight;
    const cut = (from, seen, most, round) => { const a = clamp(from - round, 0, most); return [a, clamp(from + seen + round, 0, most) - a]; };
    const box = (round) => { const [x, w] = cut(room.scrollLeft - wrap.offsetLeft, room.clientWidth, across, round); const [y, t] = cut(room.scrollTop - wrap.offsetTop, room.clientHeight, down, round); return [x, y, w, t]; };
    const [x, y, w, t] = box(0);
    if (drawn && drawn.across === across && x >= drawn.box[0] && y >= drawn.box[1] && x + w <= drawn.box[0] + drawn.box[2] && y + t <= drawn.box[1] + drawn.box[3]) return;
    drawn = { across, box: box(ROUND) };
    Object.assign(el.style, { left: `${drawn.box[0]}px`, top: `${drawn.box[1]}px`, width: `${drawn.box[2]}px`, height: `${drawn.box[3]}px` });
    paint(el, plan, across, drawn.box);
  };
  const sync = () => { if (plan && !frame) frame = requestAnimationFrame(now); };
  const themed = new MutationObserver(() => { drawn = null; sync(); });
  themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
  return {
    el, sync,
    set(next) { plan = next; drawn = null; el.hidden = !next; sync(); },
    stop() { cancelAnimationFrame(frame); themed.disconnect(); },
  };
}

/** The place of the plan that is shown now in a newer version of its drawing, as a part of it: what stands on it stays where it is. */
export function samePart(whole, old) {
  const all = [0, 0, 1, 1];
  if (!old || old.unit !== whole.unit) return all;
  const high = (p) => (p.width * p.h) / p.w;
  const part = [(old.at[0] - whole.at[0]) / whole.width, (whole.at[1] - old.at[1]) / high(whole), 0, 0];
  part[2] = part[0] + old.width / whole.width;
  part[3] = part[1] + high(old) / high(whole);
  const near = 0.001;
  return part[0] > -near && part[1] > -near && part[2] < 1 + near && part[3] < 1 + near ? part.map((v) => clamp(v, 0, 1)) : all;
}

/**
 * Shows a whole drawing; a rectangle drawn on it is the part the floor plan shows, a click takes the whole again. `use(part)` sets it
 * while the dialog turns; `old` is the drawing the plan has now.
 */
export async function choosePart(whole, old, use) {
  let part = samePart(whole, old);
  let zoom = 1;
  const mark = h('div', { class: 'pp-mark' });
  const sheet = h('div', { class: 'pp-sheet', tabindex: '0', role: 'group', 'aria-label': 'The part of the drawing to show. Arrow keys move it, with Shift they change its size.' });
  const room = h('div', { class: 'pp' }, sheet);
  const ground = drawingGround(room, sheet);
  sheet.append(ground.el, mark);
  ground.set(whole);
  const place = () => Object.assign(mark.style, { left: `${part[0] * 100}%`, top: `${part[1] * 100}%`, width: `${(part[2] - part[0]) * 100}%`, height: `${(part[3] - part[1]) * 100}%` });
  const size = () => {
    const across = Math.min(room.offsetWidth, (room.offsetHeight * whole.w) / whole.h) * zoom;
    Object.assign(sheet.style, { width: `${Math.floor(across)}px`, height: `${Math.floor((across * whole.h) / whole.w)}px` });
    room.classList.toggle('pan', zoom > 1);
    ground.sync();
  };
  const sized = new ResizeObserver(size);
  const at = (e) => { const r = sheet.getBoundingClientRect(); return [clamp((e.clientX - r.left) / r.width, 0, 1), clamp((e.clientY - r.top) / r.height, 0, 1)]; };
  let from = null;
  room.addEventListener('scroll', ground.sync, { passive: true });
  room.addEventListener('wheel', (e) => {
    e.preventDefault();
    const [x, y] = at(e);
    zoom = clamp(zoom * Math.exp(-clamp(e.deltaY * (e.deltaMode ? 33 : 1), -100, 100) * 0.0015), 1, 8);
    size();
    const r = sheet.getBoundingClientRect(); // what is under the pointer stays there
    room.scrollLeft += r.left + x * r.width - e.clientX;
    room.scrollTop += r.top + y * r.height - e.clientY;
  }, { passive: false });
  sheet.addEventListener('pointerdown', (e) => { if (e.button !== 0) return; from = at(e); sheet.setPointerCapture(e.pointerId); });
  sheet.addEventListener('pointermove', (e) => {
    if (!from) return;
    const to = at(e);
    const next = [Math.min(from[0], to[0]), Math.min(from[1], to[1]), Math.max(from[0], to[0]), Math.max(from[1], to[1])];
    part = next[2] - next[0] > 0.01 && next[3] - next[1] > 0.01 ? next : [0, 0, 1, 1];
    place();
  });
  sheet.addEventListener('pointerup', (e) => { const to = at(e); if (from && Math.hypot(to[0] - from[0], to[1] - from[1]) < 0.01) { part = [0, 0, 1, 1]; place(); } from = null; });
  sheet.addEventListener('pointercancel', () => { from = null; });
  sheet.addEventListener('keydown', (e) => {
    const [dx, dy] = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[e.key] || [];
    if (dx === undefined) return;
    e.preventDefault();
    if (e.shiftKey) part = [part[0], part[1], clamp(part[2] + dx, part[0] + 0.02, 1), clamp(part[3] + dy, part[1] + 0.02, 1)];
    else { const [mx, my] = [clamp(dx, -part[0], 1 - part[2]), clamp(dy, -part[1], 1 - part[3])]; part = [part[0] + mx, part[1] + my, part[2] + mx, part[3] + my]; }
    place();
  });
  place();
  const missing = Object.entries(whole.leftOut).sort((a, b) => b[1] - a[1]).map(([kind, n]) => `${n} ${kind}`).join(', ');
  try {
    return await formDialog({ title: 'Draw a rectangle round the part to show', body: [room, missing ? h('p', { class: 'pp-note' }, `Not shown: ${missing}`) : null].filter(Boolean),
      ready: () => sized.observe(room), primary: { label: 'Use', run: () => use(part.map((v) => Math.round(v * 1e6) / 1e6)) } });
  } finally { sized.disconnect(); ground.stop(); }
}
