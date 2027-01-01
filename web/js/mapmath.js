// The arithmetic of a geographic map, with nothing of the page in it (no import, no document), so that it can be run by itself:
// how long a metre is on the screen, which cameras gather into a cluster, the style of MapLibre built from an entry of the tile
// servers (geomap.js draws with it). Positions are `x` = longitude and `y` = latitude, as api\maps.rs keeps them.

/** The width of one pixel at the equator at zoom 0, in metres: MapLibre draws tiles of 512 pixels. */
const METRES_AT_ZERO = 78271.51696402048;
export const LATITUDE_AT_MOST = 85.0511;
/** From this zoom on cameras are never gathered: they are apart, or they lie on one place. */
export const CLUSTER_ENDS_AT = 17;
/** The most zoom the map takes, and the deepest the service passes tiles for (api\tiles.rs). */
export const ZOOM_AT_MOST = 22;
/** Where a raster entry is asked for tiles at the most; deeper the map enlarges the tiles it has. */
export const RASTER_TILES_TO = 19;

/** Metres across one pixel at this latitude and zoom. */
export const metresPerPixel = (lat, zoom) => (METRES_AT_ZERO * Math.cos((Math.max(-LATITUDE_AT_MOST, Math.min(LATITUDE_AT_MOST, lat)) * Math.PI) / 180)) / 2 ** zoom;

/**
 * Whether a wheel event is of a mouse wheel (it zooms) or of two fingers that slide on a touchpad (they move the map). A wheel turns
 * in steps of 120 of the old `wheelDelta`, whatever the zoom of the browser, or speaks in lines; a touchpad in small steps, often
 * sideways too. `slid` is when a touchpad was last told from a wheel: a step of 120 in the middle of a slide is still the slide.
 * A pinch comes as a wheel with Ctrl and zooms.
 */
export function wheelSlides(e, slid = -Infinity) {
  if (e.ctrlKey) return false;
  if (e.deltaMode !== 0) return false;
  if (e.timeStamp - slid < 250) return true;
  if (!e.deltaX && e.deltaY && e.deltaY % 4.000244140625 === 0) return false; // the steps of a mouse wheel on a Mac, as MapLibre knows them
  if (Math.abs(e.deltaX) < 20 && Math.abs(e.deltaY) < 20) return true; // no wheel turns by so little
  const steps = [e.wheelDeltaX || 0, e.wheelDeltaY || 0];
  if (!steps[0] && !steps[1]) return !!e.deltaX || Math.abs(e.deltaY) < 50;
  return steps.every(Boolean) || steps.some((s) => s % 120 !== 0);
}

/** A length for a scale bar: the longest of 1, 2, 5 times a power of ten that fits in `most` pixels. Gives { metres, pixels, text }. */
export function niceLength(perPixel, most = 120) {
  if (!(perPixel > 0) || !Number.isFinite(perPixel)) return { metres: 0, pixels: 0, text: '' };
  const limit = perPixel * most;
  const power = 10 ** Math.floor(Math.log10(limit));
  const metres = [5, 2, 1].map((m) => m * power).find((m) => m <= limit) || power;
  return { metres, pixels: metres / perPixel, text: metres >= 1000 ? `${metres / 1000} km` : `${metres} m` };
}

/**
 * Gathers points that lie within `cell` pixels of each other on the screen (a point joins a group when it is that near to
 * one member of it). `points` are { id, px, py }; the ids in `keep` are never gathered (a chosen camera). Answers
 * { clusters: [{ x, y, ids }] }: x and y the middle of the members in pixels, and only groups of two or more; the others stay
 * as they are. Every point is in at most one cluster.
 */
export function clusterPoints(points, cell, keep = new Set()) {
  const list = points.filter((p) => !keep.has(p.id) && Number.isFinite(p.px) && Number.isFinite(p.py));
  const parent = list.map((_, i) => i);
  const root = (i) => { while (parent[i] !== i) { parent[i] = parent[parent[i]]; i = parent[i]; } return i; };
  // Squares whose diagonal is shorter than `cell`: what lies in one is near to all of it, however many there are. Only between
  // two squares is each point asked, and no longer once they are one group.
  const side = cell / 1.5;
  const squares = new Map();
  list.forEach((p, i) => {
    const key = `${Math.floor(p.px / side)}:${Math.floor(p.py / side)}`;
    const there = squares.get(key);
    if (there) { parent[root(i)] = root(there[0]); there.push(i); } else squares.set(key, [i]);
  });
  for (const [key, here] of squares) {
    const [cx, cy] = key.split(':').map(Number);
    for (let dx = 0; dx <= 2; dx++) {
      for (let dy = dx ? -2 : 1; dy <= 2; dy++) {
        const there = squares.get(`${cx + dx}:${cy + dy}`);
        if (!there || root(here[0]) === root(there[0])) continue;
        if (here.some((i) => there.some((j) => Math.hypot(list[j].px - list[i].px, list[j].py - list[i].py) <= cell))) parent[root(here[0])] = root(there[0]);
      }
    }
  }
  const groups = new Map();
  list.forEach((p, i) => { const k = root(i); if (groups.has(k)) groups.get(k).push(p); else groups.set(k, [p]); });
  const clusters = [];
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    clusters.push({ x: group.reduce((t, p) => t + p.px, 0) / group.length, y: group.reduce((t, p) => t + p.py, 0) / group.length, ids: group.map((p) => p.id) });
  }
  return { clusters };
}

/** The south-west and north-east corners of some { x, y } places, or null for none. */
export function boundsOf(places) {
  const ok = places.filter((p) => Number.isFinite(p.x) && Number.isFinite(p.y));
  if (!ok.length) return null;
  return [[Math.min(...ok.map((p) => p.x)), Math.min(...ok.map((p) => p.y))], [Math.max(...ok.map((p) => p.x)), Math.max(...ok.map((p) => p.y))]];
}

/** Where a position data point ({ fields: [latitude, longitude] }) lies on a geographic map, as { x, y }; null while it has no value. */
export function positionOf(point) {
  const [lat, lon] = point?.fields || [];
  return Number.isFinite(lat) && Number.isFinite(lon) ? { x: lon, y: lat } : null;
}

/**
 * The style of a raster entry: its tiles, as the service passes them on (`tiles` is an absolute address with {z}, {x}, {y}). `file` is
 * { minZoom, maxZoom } of what has tiles only there (the local file): deeper the map enlarges its deepest ones.
 */
export function rasterStyle(tiles, file = {}) {
  const base = { type: 'raster', tiles: [tiles], tileSize: 256, maxzoom: number(file.maxZoom) ?? RASTER_TILES_TO };
  if (number(file.minZoom) !== undefined) base.minzoom = file.minZoom;
  return { version: 8, sources: { base }, layers: [{ id: 'base', type: 'raster', source: 'base' }] };
}

/** The picture of the hatch that says "no map here" (`hatch`), by the name the styles of the local file use. */
export const NO_MAP = 'oxc-nomap';

/** The hatch as a picture for MapLibre: thin grey lines that rise to the right, to be seen on a dark and on a light ground. */
export function hatch() {
  const size = 16;
  const data = new Uint8ClampedArray(size * size * 4);
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      const off = (x + y) % 8; // a line every 8 pixels, soft at its two sides
      const alpha = off === 0 ? 56 : off === 1 || off === 7 ? 20 : 0;
      data.set([128, 128, 128, alpha], (y * size + x) * 4);
    }
  }
  return { width: size, height: size, data };
}

/**
 * How many levels above a tile that is not there MapLibre looks for one that is (its `maxUnderzooming`): the local file answers 404
 * for a tile it does not have, and the map then draws the nearest coarser tile it has, enlarged.
 */
const LEVELS_ABOVE = 10;

/** The tiles of one level that touch `bounds` ([west, south, east, north]), as their own [west, south, east, north]. */
function tilesAround(bounds, level) {
  const n = 2 ** level;
  const column = (lon) => Math.max(0, Math.min(n - 1, Math.floor(((lon + 180) / 360) * n)));
  const row = (lat) => {
    const r = (Math.max(-LATITUDE_AT_MOST, Math.min(LATITUDE_AT_MOST, lat)) * Math.PI) / 180;
    return Math.max(0, Math.min(n - 1, Math.floor(((1 - Math.log(Math.tan(r) + 1 / Math.cos(r)) / Math.PI) / 2) * n)));
  };
  const lon = (x) => (x / n) * 360 - 180;
  const lat = (y) => (Math.atan(Math.sinh(Math.PI * (1 - (2 * y) / n))) * 180) / Math.PI;
  return [lon(column(bounds[0])), lat(row(bounds[1]) + 1), lon(column(bounds[2]) + 1), lat(row(bounds[3]))];
}

/**
 * The style of the local file (`file`: { minZoom, maxZoom, bounds } as `viewing/mapbase` says them) with a hatch where it has nothing
 * to draw. A raster file: the hatch lies under its pictures. A vector file has no ground of its own, so the hatch lies over the ground
 * colour of the style, and the ground is drawn again as a box where the file has tiles: around its bounds at its lowest level, and
 * further in, where that level is more than `LEVELS_ABOVE` above the tiles asked for, at the lowest level MapLibre still reaches.
 * Without bounds a vector file gets no hatch: where it has tiles is not known. Answers a new object.
 */
export function withNoMap(style, file = {}) {
  const hatched = { id: 'nomap', type: 'background', paint: { 'background-pattern': NO_MAP } };
  const ground = style.layers.findIndex((l) => l.type === 'background');
  const vector = Object.values(style.sources).some((s) => s.type === 'vector');
  if (!vector) return { ...style, layers: [hatched, ...style.layers] };
  const [low, deep] = [number(file.minZoom), number(file.maxZoom)];
  if (ground < 0 || !isBounds(file.bounds) || low === undefined || deep === undefined) return style;
  const colour = style.layers[ground].paint?.['background-color'] ?? '#000';
  const last = Math.max(low, deep - LEVELS_ABOVE);
  const boxes = [];
  const fills = [];
  for (let level = low; level <= last; level += 1) {
    const [w, s, e, n] = tilesAround(file.bounds, level);
    boxes.push({ type: 'Feature', properties: { level }, geometry: { type: 'Polygon', coordinates: [[[w, s], [e, s], [e, n], [w, n], [w, s]]] } });
    // A vector tile of 512 pixels is asked for at the whole number of the map's zoom: this level is the lowest reached while that is `level + LEVELS_ABOVE`.
    const fill = { id: `nomap-not-${level}`, type: 'fill', source: 'nomap', filter: ['==', ['get', 'level'], level], paint: { 'fill-color': colour, 'fill-antialias': false } };
    if (level > low) fill.minzoom = level + LEVELS_ABOVE;
    else if (low > 0) fill.minzoom = low;
    if (level < last) fill.maxzoom = level + LEVELS_ABOVE + 1;
    fills.push(fill);
  }
  return { ...style, sources: { ...style.sources, nomap: { type: 'geojson', data: { type: 'FeatureCollection', features: boxes } } }, layers: [...style.layers.slice(0, ground + 1), hatched, ...fills, ...style.layers.slice(ground + 1)] };
}

/** A style with nothing in it but a flat colour: where no entry is set, so that cameras and links can still be placed. */
export const emptyStyle = (colour) => ({ version: 8, sources: {}, layers: [{ id: 'flat', type: 'background', paint: { 'background-color': colour } }] });

const number = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);
const isBounds = (v) => Array.isArray(v) && v.length === 4 && v.every((n) => number(n) !== undefined);

/**
 * The largest zoom of a vector source whose style does not say one: it stands in a file of the provider (TileJSON) that is not read (5.9).
 * Tiles of the common schemas end here. Asked for deeper, such a server gives empty tiles and the map is blank; ended here, MapLibre draws
 * these larger, and a server that has deeper ones only shows less detail.
 */
const VECTOR_ZOOM = 14;

/**
 * The style of a vector entry as the page may use it: every address in it leads to the service. `where` has the absolute addresses
 * of the service: { tiles, glyphs, sprite } (`glyphs` with {fontstack} and {range}, `sprite` without an ending). The entry has one tile
 * address, so every vector source is drawn from it; a source of any other kind that is not data written into the style is left out
 * with the layers that use it, as are terrain and light of the provider. Answers a new object; the style it was given is not changed.
 */
export function restyle(style, where) {
  const given = style && typeof style === 'object' ? style : {};
  const out = { version: 8, sources: {}, layers: [] };
  if (typeof given.name === 'string') out.name = given.name.slice(0, 100);
  const sources = given.sources && typeof given.sources === 'object' ? given.sources : {};
  // Which ids were kept is a Set: `in` on an object also finds "constructor", and a source called "__proto__" would set the prototype.
  const kept = new Set();
  for (const [id, s] of Object.entries(sources)) {
    if (!s || typeof s !== 'object' || id === '__proto__') continue;
    if (s.type === 'vector') {
      out.sources[id] = { type: 'vector', tiles: [where.tiles], maxzoom: VECTOR_ZOOM };
      for (const key of ['minzoom', 'maxzoom']) if (number(s[key]) !== undefined) out.sources[id][key] = s[key];
    } else if (s.type === 'geojson' && s.data && typeof s.data === 'object') {
      out.sources[id] = { type: 'geojson', data: JSON.parse(JSON.stringify(s.data)) };
    } else continue;
    kept.add(id);
  }
  for (const l of Array.isArray(given.layers) ? given.layers : []) {
    if (!l || typeof l !== 'object' || typeof l.id !== 'string') continue;
    if (l.source !== undefined && !kept.has(l.source)) continue;
    out.layers.push(l);
  }
  if (typeof given.glyphs === 'string' && given.glyphs) out.glyphs = where.glyphs;
  if (given.sprite && (typeof given.sprite === 'string' || Array.isArray(given.sprite))) out.sprite = where.sprite;
  return out;
}

/** What the glyph address of a style becomes in a request: a font's name has spaces, the service wants a "+" there. */
export const glyphAddress = (url) => url.replace(/%20| /g, '+');

/** A longitude brought into -180 to 180 (a map that was moved around the world). */
export const wrapLongitude = (lon) => ((((lon + 180) % 360) + 360) % 360) - 180;

// ---------- areas (api\maps.rs): { id, name, colour, shape: 'polygon', points: [[x, y]…] } | { shape: 'rect', a: [x0, y0], b: [x1, y1] } (a the smaller
// corner) | { shape: 'circle', x, y, r }. Places are as the map keeps them: 0 to 1 across and down a plan, longitude and latitude on a map.
// The radius is a fraction of the width of the picture on a plan and metres on a map. Every test below is on these plain numbers.

/** The colours an area may have: a fixed palette, as the service allows them. */
export const AREA_COLOURS = ['#4aa3ff', '#2ec4b6', '#b07cff', '#ff7ab8', '#ffb347', '#8bd450'];
/** The most corners of a polygon, as the service takes them. */
export const AREA_VERTICES_AT_MOST = 64;
export const RADIUS_AT_MOST_PLAN = 1;
export const RADIUS_AT_MOST_GEO = 100000;
/** Metres in a degree of latitude, and of longitude at the equator: the circle of a map is measured on a flat earth, which is exact enough for the sizes of an area. */
const METRES_A_DEGREE = 111320;
const EDGE = 1e-9;

/** The vertical place of a latitude on the Web Mercator map: straight lines of the screen are straight lines in (longitude, this). */
const mercator = (lat) => Math.log(Math.tan(Math.PI / 4 + (Math.max(-LATITUDE_AT_MOST, Math.min(LATITUDE_AT_MOST, lat)) * Math.PI) / 360));

/** The corners of a polygon or rectangle area as a list of [x, y]; a map's latitude goes through Mercator so that the edges are those drawn on the screen. */
function cornersOf(area, geo) {
  const flat = geo ? ([x, y]) => [x, mercator(y)] : (p) => p;
  if (area.shape === 'rect') return [[area.a[0], area.a[1]], [area.b[0], area.a[1]], [area.b[0], area.b[1]], [area.a[0], area.b[1]]].map(flat);
  return (area.points || []).map(flat);
}

/** Whether (px, py) lies on the segment (ax, ay)-(bx, by), within a hair. */
function onSegment(px, py, ax, ay, bx, by) {
  const cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
  const scale = Math.hypot(bx - ax, by - ay) || 1;
  if (Math.abs(cross) / scale > EDGE) return false;
  return px >= Math.min(ax, bx) - EDGE && px <= Math.max(ax, bx) + EDGE && py >= Math.min(ay, by) - EDGE && py <= Math.max(ay, by) + EDGE;
}

/** Whether a point is in a polygon given as [[x, y]…] (any shape, also one that bends in); a point on an edge or a corner is inside. */
export function inPolygon(x, y, points) {
  let inside = false;
  for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
    const [ax, ay] = points[i];
    const [bx, by] = points[j];
    if (onSegment(x, y, ax, ay, bx, by)) return true;
    if ((ay > y) !== (by > y) && x < ((bx - ax) * (y - ay)) / (by - ay) + ax) inside = !inside;
  }
  return inside;
}

/**
 * Whether the place (x, y) is in the area. `geo` is a geographic map; `aspect` the width over the height of the picture of a plan (a circle
 * of a plan is round on the picture, so its height counts for 1 / aspect widths). The edge of every shape is inside.
 */
export function inArea(area, x, y, { geo = false, aspect = 1 } = {}) {
  if (!area || !Number.isFinite(x) || !Number.isFinite(y)) return false;
  if (area.shape === 'circle') {
    const dx = x - area.x;
    const dy = y - area.y;
    const d = geo ? Math.hypot(dx * Math.cos((area.y * Math.PI) / 180) * METRES_A_DEGREE, dy * METRES_A_DEGREE) : Math.hypot(dx, dy / (aspect > 0 ? aspect : 1));
    return d <= area.r * (1 + EDGE);
  }
  if (area.shape !== 'polygon' && area.shape !== 'rect') return false;
  const corners = cornersOf(area, geo);
  return corners.length >= 3 && inPolygon(x, geo ? mercator(y) : y, corners);
}

/** The ids of the cameras of a list [{ id, x, y }] that lie in the area. */
export const camerasIn = (area, cameras, how) => cameras.filter((c) => inArea(area, c.x, c.y, how));

/** The south-west and north-east corners of an area ([[x0, y0], [x1, y1]]), a circle on a map by its metres. */
export function areaBounds(area, { geo = false, aspect = 1 } = {}) {
  if (area.shape === 'circle') {
    const ry = geo ? area.r / METRES_A_DEGREE : area.r * (aspect > 0 ? 1 / aspect : 1);
    const rx = geo ? area.r / (METRES_A_DEGREE * Math.max(0.01, Math.cos((area.y * Math.PI) / 180))) : area.r;
    return [[area.x - rx, area.y - ry], [area.x + rx, area.y + ry]];
  }
  const pts = area.shape === 'rect' ? [area.a, area.b] : area.points || [];
  return [[Math.min(...pts.map((p) => p[0])), Math.min(...pts.map((p) => p[1]))], [Math.max(...pts.map((p) => p[0])), Math.max(...pts.map((p) => p[1]))]];
}

/** Where the name of an area is written: the middle of a circle or rectangle, the centre of mass of a polygon (its corners' average when it has no area). */
export function areaCentre(area) {
  if (area.shape === 'circle') return [area.x, area.y];
  if (area.shape === 'rect') return [(area.a[0] + area.b[0]) / 2, (area.a[1] + area.b[1]) / 2];
  // Measured from the first corner: the products of whole longitudes and latitudes leave no digits for a polygon of a few metres.
  const all = area.points || [];
  const [ox, oy] = all[0] || [0, 0];
  const p = all.map(([x, y]) => [x - ox, y - oy]);
  const span = Math.max(0, ...p.map((q) => Math.max(Math.abs(q[0]), Math.abs(q[1]))));
  let twice = 0;
  let cx = 0;
  let cy = 0;
  for (let i = 0, j = p.length - 1; i < p.length; j = i++) {
    const f = p[j][0] * p[i][1] - p[i][0] * p[j][1];
    twice += f;
    cx += (p[j][0] + p[i][0]) * f;
    cy += (p[j][1] + p[i][1]) * f;
  }
  if (Math.abs(twice) <= 1e-12 * span * span) return [ox + p.reduce((a, q) => a + q[0], 0) / (p.length || 1), oy + p.reduce((a, q) => a + q[1], 0) / (p.length || 1)];
  return [ox + cx / (3 * twice), oy + cy / (3 * twice)];
}

/**
 * Places for `n` new items round (x, y), in rows: the cells of a grid through that place which lie in `box` [x0, y0, x1, y1] and on none
 * of `others` [[x, y]…], the nearest ones, in reading order. A cell is `dx` by `dy`; where so many do not fit, the cells are made smaller.
 */
export function placesInRows(n, x, y, dx, dy, box, others = []) {
  const [x0, y0, x1, y1] = box;
  const cx = Math.max(x0, Math.min(x1, x));
  const cy = Math.max(y0, Math.min(y1, y));
  for (let k = 1; ; k *= 0.8) {
    const [w, h] = [dx * k, dy * k];
    const cells = [];
    for (let row = Math.ceil((y0 - cy) / h); cy + row * h <= y1; row++) {
      for (let col = Math.ceil((x0 - cx) / w); cx + col * w <= x1; col++) {
        const px = cx + col * w;
        const py = cy + row * h;
        if (!others.some(([ox, oy]) => Math.abs(ox - px) < w * 0.7 && Math.abs(oy - py) < h * 0.7)) cells.push({ row, col, px, py, ring: Math.max(Math.abs(row), Math.abs(col)) });
      }
    }
    if (cells.length < n && k > 1e-3) continue; // (a box without any room ends here, with fewer)
    return cells.sort((a, b) => a.ring - b.ring || a.row - b.row || a.col - b.col).slice(0, n).sort((a, b) => a.row - b.row || a.col - b.col).map((c) => [c.px, c.py]);
  }
}

/** How far (x, y) is from the middle (cx, cy) of a circle area, in the unit of its radius: a fraction of the width of a plan, metres on a map. */
export function radiusBetween(cx, cy, x, y, { geo = false, aspect = 1 } = {}) {
  const dx = x - cx;
  const dy = y - cy;
  return geo ? Math.hypot(dx * Math.cos((cy * Math.PI) / 180) * METRES_A_DEGREE, dy * METRES_A_DEGREE) : Math.hypot(dx, dy / (aspect > 0 ? aspect : 1));
}

const six = (v) => Math.round(v * 1e6);
const samePlace = (a, b) => !!a && six(a.x) === six(b.x) && six(a.y) === six(b.y);
const turns = (degrees) => Math.round((degrees / 360) * 1e6) / 1e6;
/** The parts of a view cone as Milestone keeps them: fractions of a whole turn, and metres. */
const CONE = [['dir', 'coverageDirection', (v) => turns((v || 0) % 360)], ['angle', 'coverageFieldOfView', turns], ['range', 'coverageDepth', (v) => v]];

/**
 * What a save of a geographic map gives to Milestone: [{ camera, changes }], the place and the view cone of the cameras that are new
 * on the map or were changed since `before`, of it what Milestone has otherwise or not at all. `known` is what Milestone has, camera
 * id -> { x, y, cone }. Places are compared to six digits, as the editor keeps them, cones to a tenth, as they are read. A camera
 * without a cone on the map leaves Milestone's as it is.
 */
export function camerasToTell(before, after, known) {
  const was = new Map(before.map((c) => [c.camera, c]));
  const tenth = (v) => Math.round((v || 0) * 10);
  return after.map((c) => {
    const [old, there] = [was.get(c.camera), known.get(c.camera)];
    const changes = {};
    if (!samePlace(old, c) && !samePlace(there, c)) changes.gisPoint = `POINT (${c.x} ${c.y})`;
    // A changed cone: the parts Milestone has otherwise, and all of them where it has none, which is no cone without each.
    if (c.cone && CONE.some(([key]) => !old?.cone || tenth(old.cone[key]) !== tenth(c.cone[key]))) {
      for (const [key, name, as] of CONE) if (!there?.cone || (tenth(there.cone[key]) !== tenth(c.cone[key]) && (!old?.cone || tenth(old.cone[key]) !== tenth(c.cone[key])))) changes[name] = as(c.cone[key]);
    }
    return { camera: c.camera, changes };
  }).filter((t) => Object.keys(t.changes).length);
}

/**
 * What a save of a geographic map does to the locations of Smart Map, which are its saved positions (`shared`): { made, changed,
 * gone }. `made` are the positions Milestone does not have yet, `changed` [{ id, name, changes }]. Only what the editor showed is
 * looked at: a location that could not be read is in neither list, so it is never deleted.
 */
export function locationsToTell(before, after) {
  const was = new Map(before.filter((p) => p.shared).map((p) => [p.id, p]));
  const there = new Set(after.map((p) => p.id));
  const changed = after.filter((p) => p.shared && was.has(p.id)).map((p) => ({ id: p.id, name: p.name, changes: Object.fromEntries(['name', 'x', 'y', 'zoom'].filter((k) => p[k] !== was.get(p.id)[k]).map((k) => [k, p[k]])) }));
  return { made: after.filter((p) => !p.shared), changed: changed.filter((c) => Object.keys(c.changes).length), gone: [...was.values()].filter((p) => !there.has(p.id)) };
}

/** The items of the map `mapId` with the saved positions of `ids` (old id -> new one) as locations of Smart Map, and its own links to them. */
export const sharedAs = (items, ids, mapId) => {
  const places = items.places.map((p) => (ids[p.id] ? { ...p, id: ids[p.id], shared: true } : p));
  return { ...items, places: places.filter((p, i) => places.findIndex((o) => o.id === p.id) === i),
    links: items.links.map((l) => (l.target === mapId && ids[l.start?.place] ? { ...l, start: { place: ids[l.start.place] } } : l)) };
};

/** The other items of a map that have a place in Milestone, as cameras have (api\maps.rs `PLACED`), and their name in `devices/<kind>`. */
export const PLACED = { microphones: 'microphones', speakers: 'speakers', inputEvents: 'inputs', outputs: 'outputs' };
/** The same of these items: [{ thing, changes }], their place alone. `known`: item id -> { x, y }. */
export function thingsToTell(before, after, known) {
  const was = new Map(before.map((t) => [t.item, t]));
  return after.filter((t) => PLACED[t.type] && !samePlace(was.get(t.item), t) && !samePlace(known.get(t.item), t)).map((thing) => ({ thing, changes: { gisPoint: `POINT (${thing.x} ${thing.y})` } }));
}
