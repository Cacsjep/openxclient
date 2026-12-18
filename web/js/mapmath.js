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

/** A length for a scale bar: the longest of 1, 2, 5 times a power of ten that fits in `most` pixels. Gives { metres, pixels, text }. */
export function niceLength(perPixel, most = 120) {
  if (!(perPixel > 0) || !Number.isFinite(perPixel)) return { metres: 0, pixels: 0, text: '' };
  const limit = perPixel * most;
  const power = 10 ** Math.floor(Math.log10(limit));
  const metres = [5, 2, 1].map((m) => m * power).find((m) => m <= limit) || power;
  return { metres, pixels: metres / perPixel, text: metres >= 1000 ? `${metres / 1000} km` : `${metres} m` };
}

/**
 * Gathers points that lie within one `cell` (pixels) of each other on the screen. `points` are { id, px, py }; the ids in `keep`
 * are never gathered (a chosen camera). Answers { clusters: [{ x, y, ids }] }: x and y the middle of the members in pixels, and
 * only groups of two or more; the others stay as they are. Every point is in at most one cluster.
 */
export function clusterPoints(points, cell, keep = new Set()) {
  const grid = new Map();
  for (const p of points) {
    if (keep.has(p.id) || !Number.isFinite(p.px) || !Number.isFinite(p.py)) continue;
    const key = `${Math.floor(p.px / cell)}:${Math.floor(p.py / cell)}`;
    const group = grid.get(key);
    if (group) group.push(p); else grid.set(key, [p]);
  }
  const clusters = [];
  for (const group of grid.values()) {
    if (group.length < 2) continue;
    clusters.push({ x: group.reduce((a, p) => a + p.px, 0) / group.length, y: group.reduce((a, p) => a + p.py, 0) / group.length, ids: group.map((p) => p.id) });
  }
  return { clusters };
}

/** The south-west and north-east corners of some { x, y } places, or null for none. */
export function boundsOf(places) {
  const ok = places.filter((p) => Number.isFinite(p.x) && Number.isFinite(p.y));
  if (!ok.length) return null;
  return [[Math.min(...ok.map((p) => p.x)), Math.min(...ok.map((p) => p.y))], [Math.max(...ok.map((p) => p.x)), Math.max(...ok.map((p) => p.y))]];
}

/** The style of a raster entry: its tiles, as the service passes them on (`tiles` is an absolute address with {z}, {x}, {y}). */
export const rasterStyle = (tiles) => ({
  version: 8,
  sources: { base: { type: 'raster', tiles: [tiles], tileSize: 256, maxzoom: RASTER_TILES_TO } },
  layers: [{ id: 'base', type: 'raster', source: 'base' }],
});

/** A style with nothing in it but a flat colour: where no entry is set, so that cameras and links can still be placed. */
export const emptyStyle = (colour) => ({ version: 8, sources: {}, layers: [{ id: 'flat', type: 'background', paint: { 'background-color': colour } }] });

const number = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);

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
  for (const [id, s] of Object.entries(sources)) {
    if (!s || typeof s !== 'object') continue;
    if (s.type === 'vector') {
      out.sources[id] = { type: 'vector', tiles: [where.tiles] };
      for (const key of ['minzoom', 'maxzoom']) if (number(s[key]) !== undefined) out.sources[id][key] = s[key];
    } else if (s.type === 'geojson' && s.data && typeof s.data === 'object') {
      out.sources[id] = { type: 'geojson', data: JSON.parse(JSON.stringify(s.data)) };
    }
  }
  for (const l of Array.isArray(given.layers) ? given.layers : []) {
    if (!l || typeof l !== 'object' || typeof l.id !== 'string') continue;
    if (l.source !== undefined && !(l.source in out.sources)) continue;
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
