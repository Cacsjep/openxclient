// The areas of a map (api\maps.rs, the arithmetic in mapmath.js) as the stage draws and changes them: the shape with its name inside, the
// drawing in progress, and the edits of a shape that are plain numbers (moved, a corner pulled). No state of its own; floorplan.js holds
// the items and the pointer. A colour is only ever one of the palette (never a text of a map's choosing); a name reaches the page as text.
import { AREA_COLOURS, RADIUS_AT_MOST_PLAN, RADIUS_AT_MOST_GEO, LATITUDE_AT_MOST } from './mapmath.js';

const SVG = 'http://www.w3.org/2000/svg';
const sv = (tag, attrs = {}) => { const e = document.createElementNS(SVG, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v)); return e; };

/** The colour of an area as it is drawn: the palette's own, the first when the map holds another. */
export const colourOf = (a) => (AREA_COLOURS.includes(a.colour) ? a.colour : AREA_COLOURS[0]);
export const shapeWord = (a) => (a.shape === 'circle' ? 'circle' : a.shape === 'rect' ? 'rectangle' : 'polygon');

/** The four corners of a rectangle area, from the top left round: [[x, y]…] in the map's own places. */
export const rectCorners = (a) => [[a.a[0], a.a[1]], [a.b[0], a.a[1]], [a.b[0], a.b[1]], [a.a[0], a.b[1]]];

/** The corners of a polygon or rectangle area on the screen: [[px, py]…]. `ctx.pt(x, y)` is the pixel (units of the overlay) of a place. */
export const screenCorners = (a, ctx) => (a.shape === 'rect' ? rectCorners(a) : a.points || []).map(([x, y]) => ctx.pt(x, y));

/** The radius of a circle area in the units of the overlay: a share of the picture's width on a plan, metres over the metres of a pixel on a map. */
export const radiusUnits = (a, ctx) => (ctx.geo ? a.r / ctx.metresPerPixel(a.y) : a.r * ctx.side);

/** The element of one area: its shape in its colour (translucent) with its name inside. `ctx.k` is how many units of the overlay a pixel of the screen is. */
export function areaNode(a, ctx, { selected = false, movable = false } = {}) {
  const g = sv('g', { class: `mp-area${selected ? ' sel' : ''}`, 'data-id': a.id });
  g.style.setProperty('--ac', colourOf(a));
  const cls = `mp-ashape${movable ? ' mp-areadrag' : ''}`;
  let shape;
  if (a.shape === 'circle') {
    const [cx, cy] = ctx.pt(a.x, a.y);
    shape = sv('circle', { class: cls, cx, cy, r: Math.max(0.5, radiusUnits(a, ctx)) });
  } else shape = sv('polygon', { class: cls, points: screenCorners(a, ctx).map((p) => p.join(',')).join(' ') });
  g.append(shape);
  const [mx, my] = ctx.pt(...ctx.centre(a));
  const extent = a.shape === 'circle' ? 2 * radiusUnits(a, ctx) : Math.max(...screenCorners(a, ctx).map((p) => p[0])) - Math.min(...screenCorners(a, ctx).map((p) => p[0]));
  if (extent < 36 * ctx.k) return g; // too small to hold its name
  const label = sv('text', { x: mx, y: my, 'text-anchor': 'middle', 'dominant-baseline': 'central', 'font-size': 12 * ctx.k, 'stroke-width': 3.5 * ctx.k });
  label.textContent = a.name; // text, whatever the name holds
  g.append(label);
  return g;
}

/** What is being drawn: { shape, points: [[x, y]…] (the corners put down), cur: [x, y] | null (where the pointer is) } as a dashed outline. */
export function draftNode(d, ctx) {
  const g = sv('g', { class: 'mp-draft' });
  const pts = d.points.map(([x, y]) => ctx.pt(x, y));
  const cur = d.cur ? ctx.pt(d.cur[0], d.cur[1]) : null;
  if (d.shape === 'polygon') {
    const all = cur ? [...pts, cur] : pts;
    g.append(all.length > 2 ? sv('polygon', { class: 'mp-dshape', points: all.map((p) => p.join(',')).join(' ') }) : sv('polyline', { class: 'mp-dshape', points: all.map((p) => p.join(',')).join(' ') }));
  } else if (d.shape === 'rect' && pts[0] && cur) {
    g.append(sv('rect', { class: 'mp-dshape', x: Math.min(pts[0][0], cur[0]), y: Math.min(pts[0][1], cur[1]), width: Math.abs(cur[0] - pts[0][0]), height: Math.abs(cur[1] - pts[0][1]) }));
  } else if (d.shape === 'circle' && pts[0] && cur) {
    g.append(sv('circle', { class: 'mp-dshape', cx: pts[0][0], cy: pts[0][1], r: Math.hypot(cur[0] - pts[0][0], cur[1] - pts[0][1]) }));
  }
  pts.forEach((p, i) => g.append(sv('circle', { class: `mp-dvert${i === 0 && d.shape === 'polygon' && d.points.length > 2 ? ' first' : ''}`, cx: p[0], cy: p[1], r: (i === 0 && d.shape === 'polygon' ? 7 : 5) * ctx.k })));
  return g;
}

/** The places an area may have: 0 to 1 on a plan, the earth on a map. */
export const placeRange = (geo) => (geo ? { x: [-180, 180], y: [-LATITUDE_AT_MOST, LATITUDE_AT_MOST] } : { x: [0, 1], y: [0, 1] });
const clamp = (v, [a, b]) => Math.max(a, Math.min(b, v));
export const clampPlace = (x, y, geo) => { const r = placeRange(geo); return [clamp(x, r.x), clamp(y, r.y)]; };
export const radiusMost = (geo) => (geo ? RADIUS_AT_MOST_GEO : RADIUS_AT_MOST_PLAN);

/** A copy of an area moved by (dx, dy) places, no further than its corners (or its middle) may go. */
export function moved(a, dx, dy, geo) {
  const r = placeRange(geo);
  const pts = a.shape === 'circle' ? [[a.x, a.y]] : a.shape === 'rect' ? [a.a, a.b] : a.points;
  const lim = (d, i, range) => { const vs = pts.map((p) => p[i]); return Math.max(range[0] - Math.min(...vs), Math.min(range[1] - Math.max(...vs), d)); };
  const mx = lim(dx, 0, r.x);
  const my = lim(dy, 1, r.y);
  const copy = JSON.parse(JSON.stringify(a));
  if (a.shape === 'circle') { copy.x += mx; copy.y += my; } else if (a.shape === 'rect') { copy.a = [a.a[0] + mx, a.a[1] + my]; copy.b = [a.b[0] + mx, a.b[1] + my]; } else copy.points = a.points.map(([x, y]) => [x + mx, y + my]);
  return copy;
}

/** The rectangle between a corner that stays (`fixed`) and the place the opposite one was pulled to; null when that leaves no width or height. */
export function rectBetween(fixed, x, y) {
  if (x === fixed[0] || y === fixed[1]) return null;
  return { a: [Math.min(x, fixed[0]), Math.min(y, fixed[1])], b: [Math.max(x, fixed[0]), Math.max(y, fixed[1])] };
}
