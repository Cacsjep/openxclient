// The ground of a geographic map: MapLibre GL JS (web\vendor\maplibre, the build for pages with a strict CSP) drawing the tiles of
// the base map the user chose, or of the active tile-server entry. The page never talks to a provider: every tile, style, glyph and sprite is asked of the service
// (api\tiles.rs), which holds the address and the key. The base maps are learned from `viewing/mapbase`, the active one first; the
// choice is kept in this browser and holds for every geographic map in it. floorplan.js lays its markers, cones and clusters over this.
import { h, keep, kept } from './util.js';
import { get } from './api.js';
import { S } from './state.js';
import { theme } from './client.js';
import { go } from './nav.js';
import { emptyStyle, rasterStyle, restyle, withNoMap, hatch, NO_MAP, glyphAddress, metresPerPixel, niceLength, wheelSlides, ZOOM_AT_MOST, LATITUDE_AT_MOST, wrapLongitude } from './mapmath.js';

const FLAT = { dark: '#1d1d22', light: '#e4e4ea' };
let loading = null;
const CHOSEN = 'oxc.basemap';
let chosen = kept(CHOSEN); // the id of the base map this browser chose; none is the active one
const drawn = new Set(); // what draws the maps on the page anew after a choice

/** Loads MapLibre once, from this service (script, worker and style sheet are all files of the page: the CSP stays 'self'). */
function loadMapLibre() {
  if (globalThis.maplibregl) return Promise.resolve(globalThis.maplibregl);
  loading ||= new Promise((resolve, reject) => {
    const css = h('link', { rel: 'stylesheet', href: 'vendor/maplibre/maplibre-gl.css' });
    const script = h('script', { src: 'vendor/maplibre/maplibre-gl-csp.js' });
    script.addEventListener('load', () => {
      if (!globalThis.maplibregl) { loading = null; return reject(new Error('The map library did not load.')); }
      globalThis.maplibregl.setWorkerUrl(new URL('vendor/maplibre/maplibre-gl-csp-worker.js', document.baseURI).href);
      resolve(globalThis.maplibregl);
    });
    script.addEventListener('error', () => { loading = null; script.remove(); reject(new Error('The map library did not load.')); });
    document.head.append(css, script);
  });
  return loading;
}

/** The address of the service for a part of a map, absolute (the worker that reads tiles has no page to resolve it against). */
const root = () => new URL('api/viewing/', document.baseURI).href;

/**
 * What a drawn style depends on: the entry, and the theme for the flat colour. Of the Local entry also its file (`tag`: a new file is
 * another ground) and, for a vector file, the theme, for which the service has styles of its own.
 */
const keyOf = (entry) => (!entry ? `none:${theme()}` : entry.local !== true ? entry.id : `${entry.id}:${entry.tag}${entry.kind === 'vector' ? `:${theme()}` : ''}`);

/** The style of one entry of `viewing/mapbase`: the entry's id and kind say all that is needed, never an address. */
async function styleOf(entry) {
  if (!entry) return emptyStyle(FLAT[theme()]);
  const id = encodeURIComponent(entry.id);
  const own = entry.local === true;
  // The browser may keep a tile of the local file for an hour: the tag in the address keeps those of an earlier file out.
  const tiles = `${root()}maptiles/${id}/{z}/{x}/{y}${own ? `?v=${encodeURIComponent(entry.tag)}` : ''}`;
  if (entry.kind !== 'vector') return own ? withNoMap(rasterStyle(tiles, entry), entry) : rasterStyle(tiles);
  const given = await get(`viewing/mapassets/${id}/style${own ? `?theme=${theme()}` : ''}`);
  const style = restyle(given, { tiles, glyphs: `${root()}mapassets/${id}/glyphs/{fontstack}/{range}.pbf`, sprite: `${root()}mapassets/${id}/sprite` });
  return own ? withNoMap(style, entry) : style;
}

const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/**
 * The map under a stage. `moved()` is called while the map moves (once a frame at most) and when it is drawn first.
 * `based()` is called when the base maps to choose from are known or others.
 * Answers { el, attribution, notice, ready, ... }: `el` goes into the stage, `attribution` and `notice` are panels the stage places.
 */
export function geoSurface({ moved = () => {}, based = () => {} }) {
  const el = h('div', { class: 'mp-gl' });
  const attribution = h('div', { class: 'mp-panel mp-attr', hidden: true });
  const notice = h('div', { class: 'mp-panel mp-notice', role: 'status', hidden: true });
  let map = null;
  let dead = false;
  let round = false; // drawn as a globe: only where nothing is edited, the editor reckons with a flat map
  const project = () => { try { map?.setProjection({ type: round ? 'globe' : 'mercator' }); } catch { /* a style that is not there yet: `style.load` sets it */ } };
  let usedKey = null; // what the style of the map was made from (keyOf)
  let base = null;
  let frame = 0;
  let climbing = 0; // the frame in which the map looks for coarser tiles of the local file
  let asked = 0;
  let panned = 0;
  let failed = 0; // requests of the tile server that failed since a tile last came (a missing tile, 404, is no failure)
  let failing = false; // the sentence about it is shown
  let panning = true; // the drag moves the map; off while an area is drawn by a drag
  let doubles = true; // a double-click zooms; off while an area is drawn
  let doublesTimer = 0;
  let baseRead = 0; // when `viewing/mapbase` was last asked

  const say = (...children) => { notice.hidden = !children.length; notice.replaceChildren(...children); };
  const noEntry = () => say(h('b', {}, base?.off ? 'The map is turned off: no tile server is active.' : 'No tile server set. Add one to draw a map.'),
    S.admin ? h('button', { type: 'button', class: 'pill small', onclick: () => go('tiles') }, 'Tile Servers') : h('small', {}, `An administrator ${base?.off ? 'turns one on' : 'sets one'} under Visuals > Maps > Tile Servers.`));

  const noStyle = (e) => say(h('b', {}, 'The map style could not be read.'), h('small', {}, e.message));

  const entryNow = () => base?.items.find((t) => t.id === chosen) || base?.items[0] || null;
  /** Draws the style of the entry now, when it is another than the one drawn. */
  async function restyleFor() {
    const entry = entryNow();
    const wanted = keyOf(entry);
    if (!map) return;
    const mine = ++asked; // before the way out: the style of an entry that was left again is not drawn when it comes late
    if (wanted === usedKey) {
      failed = 0;
      failing = false;
      if (entry) say(); else noEntry();
      return;
    }
    try {
      const style = await styleOf(entry);
      if (dead || mine !== asked) return;
      usedKey = wanted;
      failed = 0;
      failing = false;
      map.setStyle(style, { diff: false });
      attribution.hidden = !entry?.attribution;
      attribution.replaceChildren(h('span', {}, entry?.attribution || ''));
      if (entry) say(); else noEntry();
    } catch (e) {
      if (!dead && mine === asked) noStyle(e);
    }
  }
  /**
   * Another tile server may have been made active since, or the chosen one be gone: tiles are then asked of an entry that is not in use, which the service
   * answers with 404, and MapLibre says nothing of a 404. So while tiles are asked for, the entry is read again, once a minute at most,
   * and the map drawn anew only when it is another one.
   */
  async function readBaseAgain() {
    if (performance.now() - baseRead < 60000) return;
    baseRead = performance.now();
    const learned = await get('viewing/mapbase').catch(() => null); // what was known stays
    if (dead || !learned) return;
    const before = JSON.stringify(entryNow());
    base = learned;
    based();
    if (JSON.stringify(entryNow()) === before) return;
    usedKey = null;
    restyleFor();
  }
  drawn.add(restyleFor);
  const themed = new MutationObserver(() => restyleFor());
  themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });

  const tell = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; if (!dead) moved(); }); };

  const ready = Promise.all([loadMapLibre(), get('viewing/mapbase')]).then(async ([ml, learned]) => {
    if (dead) return false;
    base = learned;
    baseRead = performance.now();
    const entry = entryNow();
    // A style that cannot be read leaves a map without ground: its cameras are there, and another base map can be chosen.
    let unread = null;
    const key = keyOf(entry); // taken before the wait: the theme may change while the style is read
    const style = await styleOf(entry).catch((e) => { unread = e; return emptyStyle(FLAT[theme()]); });
    if (dead) return false;
    usedKey = unread ? null : key;
    try {
      map = new ml.Map({
        container: el, style, center: [10, 30], zoom: 1.5, maxZoom: ZOOM_AT_MOST, attributionControl: false, dragRotate: false, pitchWithRotate: false, touchPitch: false,
        renderWorldCopies: false, maxPitch: 0, fadeDuration: reduced() ? 0 : 150,
        // A font's name has spaces, which the service wants as "+" (api\tiles.rs): the only thing that is changed of a request.
        transformRequest: (url, kind) => (kind === 'Glyphs' ? { url: glyphAddress(url) } : { url }),
      });
    } catch {
      say(h('b', {}, 'This browser cannot draw the map.'), h('small', {}, 'It needs WebGL, which is turned off or missing.'));
      return false;
    }
    if (!panning) map.dragPan.disable();
    if (!doubles) map.doubleClickZoom.disable();
    map.touchZoomRotate.disableRotation();
    map.keyboard.disableRotation();
    map.on('move', tell);
    // Another style starts flat again, and without pictures: the hatch of the local file's styles (a background asks for none by itself).
    map.on('style.load', () => { project(); if (!map.hasImage(NO_MAP)) map.addImage(NO_MAP, hatch()); tell(); });
    map.on('dragend', () => { panned = performance.now(); });
    map.on('resize', tell);
    // A tile that is not there is a hole in the map, not a reason to stop; several requests that fail are said once.
    map.on('error', (e) => {
      // The local file has no such tile: the coarser one above it is asked for when the sources are looked at again, which a tile
      // that failed does not cause (MapLibre 5.24.1). Setting what is set does, once a frame, level by level until a tile is there.
      if (e?.error?.status === 410 && entryNow()?.local === true && !climbing) climbing = requestAnimationFrame(() => { climbing = 0; if (!dead) map.setRenderWorldCopies(false); });
      if ([404, 410].includes(e?.error?.status) || !entryNow() || failing || ++failed < 3) return;
      failing = true;
      say(h('b', {}, 'The tile server did not answer. Check it under Tile Servers.'));
      // Why, in the service's own words (a certificate that is not trusted, a key refused): asked once.
      const entry = entryNow().id;
      fetch(`${root()}maptiles/${encodeURIComponent(entry)}/0/0/0`).then((r) => (r.ok || r.status === 404 ? null : r.json())).then((r) => { if (r?.error && failing && !dead && entry === entryNow()?.id) say(h('b', {}, r.error)); }, () => { /* the sentence above stays */ });
    });
    map.on('dataloading', (e) => { if (e.tile) readBaseAgain(); });
    map.on('data', (e) => {
      if (e.dataType !== 'source' || !e.tile) return;
      failed = 0;
      if (failing) { failing = false; say(); }
    });
    attribution.hidden = !entry?.attribution;
    attribution.replaceChildren(h('span', {}, entry?.attribution || ''));
    if (unread) noStyle(unread); else if (entry) say(); else noEntry();
    if (keyOf(entryNow()) !== key) restyleFor(); // another base map was chosen, or the theme changed, while this one was made
    based();
    moved();
    return true;
    // What goes wrong in the code (a TypeError) is said in the console; the rest are sentences of ours.
  }).catch((e) => { if (!dead) { console.error(e); say(h('b', {}, 'The map could not be drawn.'), h('small', {}, e instanceof TypeError ? 'Reload the page to try again.' : e.message)); } return false; });

  const lonLat = (x, y) => [Math.max(-180, Math.min(180, x)), Math.max(-LATITUDE_AT_MOST, Math.min(LATITUDE_AT_MOST, y))];
  const duration = () => (reduced() ? 0 : 600);

  return {
    el, attribution, notice, ready,
    isReady: () => !!map,
    /** Whether a drag moves the map (not while a rectangle or a circle is drawn by dragging). */
    panning(on) { panning = on; if (map) { if (on) map.dragPan.enable(); else map.dragPan.disable(); } },
    /** Whether a double-click zooms (not while an area is drawn, which it ends). On again a moment later: the click that closes a polygon may be the first of two. */
    doubleClicks(on) {
      doubles = on;
      clearTimeout(doublesTimer);
      if (!on) map?.doubleClickZoom.disable();
      else doublesTimer = setTimeout(() => map?.doubleClickZoom.enable(), 500);
    },
    /**
     * The wheel over `ground`, the map with the markers that lie on it: two fingers that slide on a touchpad move the map, a mouse wheel
     * and a pinch are MapLibre's, which zooms. Over a marker MapLibre would not hear of it: it is told.
     */
    wheelOver(ground) {
      let slid = -Infinity;
      ground.addEventListener('wheel', (e) => {
        if (!map || !e.isTrusted) return;
        const slides = wheelSlides(e, slid);
        if (!slides && el.contains(e.target)) return;
        e.preventDefault();
        e.stopPropagation();
        if (slides) {
          slid = e.timeStamp;
          map.panBy([e.deltaX, e.deltaY], { duration: 0 });
        } else map.getCanvasContainer().dispatchEvent(new WheelEvent('wheel', e));
      }, { capture: true, passive: false });
    },
    /** A pan has just ended: the click that follows it is no press on the map. */
    justPanned: () => performance.now() - panned < 300,
    /** The base maps to choose from, the active one first, and which is drawn. */
    baseMaps: () => ({ items: base?.items || [], now: entryNow()?.id }),
    /** Another base map for every geographic map of this browser; the active one is kept as no choice, so it stays whichever is active. */
    chooseBase(id) {
      chosen = id === base?.items[0]?.id ? '' : id;
      keep(CHOSEN, chosen || null);
      for (const again of drawn) again();
    },
    /** Whether a search address is set, for the places of the search box. */
    canSearch: () => !!base?.search,
    /** Pixels of a place, from the top left of the map. */
    /** The map as a globe or flat. */
    globe(on) { round = !!on; project(); tell(); },
    isGlobe: () => round,
    /** Pixels of a place; on a globe a place on the far side is nowhere in sight. */
    project(x, y) {
      const at = lonLat(x, y);
      if (round && map.transform?.isLocationOccluded?.({ lng: at[0], lat: at[1] })) return [-1e6, -1e6];
      const p = map.project(at);
      return [p.x, p.y];
    },
    /** The place of a pixel: [longitude, latitude]. */
    unproject(px, py) { const p = map.unproject([px, py]); return [wrapLongitude(p.lng), Math.max(-LATITUDE_AT_MOST, Math.min(LATITUDE_AT_MOST, p.lat))]; },
    zoom: () => (map ? map.getZoom() : 0),
    view() { const c = map.getCenter(); return { x: c.lng, y: c.lat, zoom: map.getZoom() }; },
    /** Metres across one pixel at this latitude, at the zoom now. */
    metresPerPixel: (lat) => metresPerPixel(lat, map ? map.getZoom() : 0),
    scale() { if (!map) return { text: '', pixels: 0 }; return niceLength(metresPerPixel(map.getCenter().lat, map.getZoom())); },
    size: () => [el.clientWidth, el.clientHeight],
    resize() { map?.resize(); },
    zoomBy(by) { map?.easeTo({ zoom: Math.max(0, Math.min(ZOOM_AT_MOST, map.getZoom() + by)), duration: duration() }); },
    /** Shows a place: at the middle, with a zoom when given. */
    look({ x, y, zoom } = {}) {
      if (!map || !Number.isFinite(x) || !Number.isFinite(y)) return;
      map.jumpTo({ center: lonLat(x, y), ...(Number.isFinite(zoom) ? { zoom: Math.max(0, Math.min(ZOOM_AT_MOST, zoom)) } : {}) });
    },
    flyTo(x, y, zoom) { map?.easeTo({ center: lonLat(x, y), zoom: Math.max(map.getZoom(), Math.min(ZOOM_AT_MOST, zoom)), duration: duration() }); },
    /** Fits a box [[west, south], [east, north]] in the room the panels leave. */
    fit(box, { max = 17, animate = true } = {}) {
      if (!map || !box) return;
      const [[w, s], [e, n]] = box;
      const room = Math.min(el.clientWidth, el.clientHeight);
      const pad = Math.max(10, Math.min(70, room / 6));
      map.fitBounds([lonLat(w, s), lonLat(e, n)], { padding: { top: pad + 40, bottom: pad, left: pad + 40, right: Math.min(pad + 300, el.clientWidth / 3) }, maxZoom: max, duration: animate ? duration() : 0 });
    },
    stop() {
      dead = true;
      themed.disconnect();
      drawn.delete(restyleFor);
      cancelAnimationFrame(frame);
      cancelAnimationFrame(climbing);
      clearTimeout(doublesTimer);
      try { map?.remove(); } catch { /* the map was gone with its page */ }
      map = null;
    },
  };
}
