// The icons of the maps (floorplan.js): the camera markers, one per kind and state, the view cone, the tools and the links.
// Drawn as lines on a 16 by 16 square in the text colour (`.mi` in app.css gives the stroke); the drawings are our own and
// only these go in as markup, never a name or a text. A state is "ok", "warn" or "down": the marker takes its colour, the
// drawing says it again (a tick, a mark, a stroke through) so that colour is not the only sign.
import { h } from './util.js';

const STATE = {
  ok: '<path d="m4 8.1 1.5 1.5L8 6.8"/>',
  warn: '<path d="M13 1.6v3M13 6.3v.1"/>',
  down: '<path d="m2.5 2.5 11 11"/>',
  unknown: '',
};
const FIXED = '<rect x="1.8" y="3.2" width="11" height="5" rx="1.8"/><path d="M10 3.2v5M6.4 8.2v3.2M3.8 13h5.2"/>';
const DOME = '<path d="M2 3h12"/><path d="M3.2 3a4.8 4.8 0 0 0 9.6 0"/><circle cx="8" cy="8.4" r="1.3" fill="currentColor" stroke="none"/>';
const PANO = '<circle cx="8" cy="8" r="4.6"/><circle cx="8" cy="8" r="1.6"/><path d="M8 1.4v1.2M8 13.4v1.2M1.4 8h1.2M13.4 8h1.2"/>';
const PLAIN = '<rect x="1.5" y="4.5" width="9" height="7" rx="1.6"/><path d="m10.5 7 4-2v6l-4-2"/>';

const DRAW = {
  cone: '<path d="M8 13.2 2.2 4.6a6.5 6.5 0 0 1 11.6 0z"/><circle cx="8" cy="12.6" r=".9" fill="currentColor" stroke="none"/>',
  'zoom-in': '<circle cx="7" cy="7" r="4.6"/><path d="m10.4 10.4 3.8 3.8M5 7h4M7 5v4"/>',
  'zoom-out': '<circle cx="7" cy="7" r="4.6"/><path d="m10.4 10.4 3.8 3.8M5 7h4"/>',
  fit: '<path d="M2 6V3.4A1.4 1.4 0 0 1 3.4 2H6M10 2h2.6A1.4 1.4 0 0 1 14 3.4V6M14 10v2.6a1.4 1.4 0 0 1-1.4 1.4H10M6 14H3.4A1.4 1.4 0 0 1 2 12.6V10"/><rect x="5.5" y="5.5" width="5" height="5" rx="1"/>',
  link: '<path d="M6.6 9.4 9.4 6.6M7.2 4.6l.9-.9a3 3 0 0 1 4.2 4.2l-.9.9M8.8 11.4l-.9.9a3 3 0 0 1-4.2-4.2l.9-.9"/>',
  'link-off': '<path d="M7.2 4.6l.9-.9a3 3 0 0 1 4.2 4.2l-.9.9M8.8 11.4l-.9.9a3 3 0 0 1-4.2-4.2l.9-.9"/><path d="m3 3 10 10"/>',
  back: '<path d="M6 3.5 2.5 7 6 10.5"/><path d="M3 7h6.2a3.8 3.8 0 0 1 0 7.5H7"/>',
  building: '<rect x="3.5" y="2" width="9" height="12.2" rx="1.2"/><path d="M6.2 5h.1M9.7 5h.1M6.2 7.6h.1M9.7 7.6h.1"/><path d="M6.8 14.2v-3h2.4v3"/>',
  floor: '<path d="m8 2 6 3-6 3-6-3z"/><path d="m2 8 6 3 6-3"/><path d="m2 11 6 3 6-3"/>',
  stairs: '<path d="M2 13.5h3.5V10H9V6.5h3.5V3H14"/>',
  gate: '<path d="M3 14V3.5M13 14V3.5M3 6h10M3 10h10"/>',
  map: '<path d="m1.8 3.8 4-1.6 4.4 1.8 4-1.6v10l-4 1.6-4.4-1.8-4 1.6z"/><path d="M5.8 2.2v10M10.2 4v10"/>',
  live: '<circle cx="8" cy="8" r="1.7" fill="currentColor" stroke="none"/><path d="M5 5a4.2 4.2 0 0 0 0 6M11 5a4.2 4.2 0 0 1 0 6M3 3a7 7 0 0 0 0 10M13 3a7 7 0 0 1 0 10"/>',
  expand: '<path d="M9.5 2.5h4v4M6.5 13.5h-4v-4M13.5 2.5 9 7M2.5 13.5 7 9"/>',
  shrink: '<path d="M13.5 6.5h-4v-4M2.5 9.5h4v4M9.5 6.5 14 2M6.5 9.5 2 14"/>',
  close: '<path d="m4 4 8 8M12 4l-8 8"/>',
  lock: '<rect x="3" y="7" width="10" height="7" rx="1.6"/><path d="M5.2 7V5a2.8 2.8 0 0 1 5.6 0v2"/>',
  select: '<path d="M3.5 2.5 12.5 7l-4.2 1.3L6.9 12.7z"/><path d="m8.6 8.6 3.4 3.6"/>',
  polygon: '<path d="m3 6.2 5-3.7 5 3.6-1.8 6.6H4.8z"/><circle cx="3" cy="6.2" r=".9" fill="currentColor" stroke="none"/><circle cx="8" cy="2.5" r=".9" fill="currentColor" stroke="none"/><circle cx="13" cy="6.1" r=".9" fill="currentColor" stroke="none"/><circle cx="11.2" cy="12.7" r=".9" fill="currentColor" stroke="none"/><circle cx="4.8" cy="12.7" r=".9" fill="currentColor" stroke="none"/>',
  rectangle: '<rect x="2.5" y="4" width="11" height="8" rx="1"/><circle cx="2.5" cy="4" r=".9" fill="currentColor" stroke="none"/><circle cx="13.5" cy="4" r=".9" fill="currentColor" stroke="none"/><circle cx="2.5" cy="12" r=".9" fill="currentColor" stroke="none"/><circle cx="13.5" cy="12" r=".9" fill="currentColor" stroke="none"/>',
  'circle-area': '<circle cx="8" cy="8" r="5.6"/><path d="M8 8h5.6"/><circle cx="8" cy="8" r=".9" fill="currentColor" stroke="none"/><circle cx="13.6" cy="8" r=".9" fill="currentColor" stroke="none"/>',
  grid: '<rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/>',
  search: '<circle cx="7" cy="7" r="4.6"/><path d="m10.4 10.4 3.8 3.8"/>',
  place: '<path d="M8 14.4S3.2 10.4 3.2 6.8a4.8 4.8 0 0 1 9.6 0c0 3.6-4.8 7.6-4.8 7.6z"/><circle cx="8" cy="6.8" r="1.7"/>',
  'st-warn': '<path d="M8 4.6v4M8 11.2v.1"/>',
  'st-down': '<path d="m5.4 5.4 5.2 5.2M10.6 5.4l-5.2 5.2"/>',
  cam: PLAIN,
  'cam-ok': `${PLAIN}${STATE.ok}`,
  'cam-warn': `${PLAIN}${STATE.warn}`,
  'cam-down': `${PLAIN}${STATE.down}`,
};
for (const [kind, drawing] of [['fixed', FIXED], ['dome', DOME], ['panoramic', PANO]]) for (const [state, mark] of Object.entries(STATE)) DRAW[`cam-${kind}-${state}`] = `${drawing}${mark}`;

/** An icon as an element: our own drawing only goes into the markup. */
export const mi = (name, cls = '') => h('span', { class: 'mic', prop: { innerHTML: `<svg class="mi${cls ? ` ${cls}` : ''}" viewBox="0 0 16 16" aria-hidden="true">${DRAW[name] || ''}</svg>` } });

/** The name of the drawing of a camera of this kind in this state ("ok", "warn", "down", "unknown"). */
export const camGlyph = (kind, state) => (kind === 'fixed' || kind === 'dome' || kind === 'panoramic' ? `cam-${kind}-${state}` : state === 'ok' || state === 'unknown' ? 'cam' : `cam-${state}`);

/** The kinds of a camera, as the editor names them, and the angle each begins with. */
export const CAMERA_KINDS = [
  ['fixed', 'Fixed (box or bullet)', 90],
  ['dome', 'Dome or PTZ', 90],
  ['panoramic', 'Panoramic or fisheye', 360],
  ['default', 'Camera (default)', 90],
];
/** The icons a link may have, and how the editor names them. */
export const LINK_ICONS = [['map', 'Map'], ['building', 'Building'], ['floor', 'Floor'], ['stairs', 'Stairs'], ['gate', 'Gate']];
export const STATE_WORDS = { ok: 'Online', warn: 'Not fully online', down: 'No connection', unknown: 'State not known yet' };
