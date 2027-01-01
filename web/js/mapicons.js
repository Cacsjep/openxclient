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
const PTZ = '<path d="M8 1.6V3.6"/><circle cx="8" cy="8.8" r="5.2"/><path d="M2.8 8.8h10.4"/><circle cx="8" cy="11.4" r="1.2" fill="currentColor" stroke="none"/>';
const PLAIN = '<rect x="1.5" y="4.5" width="9" height="7" rx="1.6"/><path d="m10.5 7 4-2v6l-4-2"/>';

const DRAW = {
  'zoom-reset': '<circle cx="7" cy="7" r="5"/><path d="m10.7 10.7 3.5 3.5M6 5.7l1.3-.9v4.4"/>',
  'view-set': '<path d="M2 6V3.4A1.4 1.4 0 0 1 3.4 2H6M10 2h2.6A1.4 1.4 0 0 1 14 3.4V6M14 10v2.6a1.4 1.4 0 0 1-1.4 1.4H10M6 14H3.4A1.4 1.4 0 0 1 2 12.6V10"/><path d="m5.4 8.2 1.8 1.8 3.4-3.8"/>',
  globe: '<circle cx="8" cy="8" r="6"/><path d="M2 8h12M8 2c2.2 2 2.2 10 0 12M8 2c-2.2 2-2.2 10 0 12"/>',
  basemap: '<path d="M1.8 4 6 2.4l4 1.6 4.2-1.6v9.6L10 13.6 6 12l-4.2 1.6zM6 2.4V12M10 4v9.6"/>',
  ruler: '<rect x="1.4" y="5" width="13.2" height="6" rx="1.2"/><path d="M4.4 5v2.4M7.2 5v3.2M10 5v2.4M12.4 5v2.4"/>',
  fit: '<path d="M2 6V3.4A1.4 1.4 0 0 1 3.4 2H6M10 2h2.6A1.4 1.4 0 0 1 14 3.4V6M14 10v2.6a1.4 1.4 0 0 1-1.4 1.4H10M6 14H3.4A1.4 1.4 0 0 1 2 12.6V10"/><rect x="5.5" y="5.5" width="5" height="5" rx="1"/>',
  plus: '<path d="M8 3v10M3 8h10"/>',
  link: '<path d="M6.6 9.4 9.4 6.6M7.2 4.6l.9-.9a3 3 0 0 1 4.2 4.2l-.9.9M8.8 11.4l-.9.9a3 3 0 0 1-4.2-4.2l.9-.9"/>',
  'link-off': '<path d="M7.2 4.6l.9-.9a3 3 0 0 1 4.2 4.2l-.9.9M8.8 11.4l-.9.9a3 3 0 0 1-4.2-4.2l.9-.9"/><path d="m3 3 10 10"/>',
  back: '<path d="M6 3.5 2.5 7 6 10.5"/><path d="M3 7h6.2a3.8 3.8 0 0 1 0 7.5H7"/>',
  building: '<rect x="3.5" y="2" width="9" height="12.2" rx="1.2"/><path d="M6.2 5h.1M9.7 5h.1M6.2 7.6h.1M9.7 7.6h.1"/><path d="M6.8 14.2v-3h2.4v3"/>',
  floors: '<path d="m8 2 6 3-6 3-6-3z"/><path d="m2 8 6 3 6-3"/><path d="m2 11 6 3 6-3"/>',
  'floor-up': '<path d="M8 6.4V1.6M5.6 3.8 8 1.4l2.4 2.4"/><path d="m2.4 9.2 5.6 2.8 5.6-2.8M2.4 12.4 8 15.2l5.6-2.8"/>',
  'floor-down': '<path d="m2.4 1.2 5.6 2.8 5.6-2.8M2.4 4.4 8 7.2l5.6-2.8"/><path d="M8 9.6v4.8M5.6 12.2 8 14.6l2.4-2.4"/>',
  stairs: '<path d="M2 13.5h3.5V10H9V6.5h3.5V3H14"/>',
  map: '<path d="m1.8 3.8 4-1.6 4.4 1.8 4-1.6v10l-4 1.6-4.4-1.8-4 1.6z"/><path d="M5.8 2.2v10M10.2 4v10"/>',
  close: '<path d="m4 4 8 8M12 4l-8 8"/>',
  lock: '<rect x="3" y="7" width="10" height="7" rx="1.6"/><path d="M5.2 7V5a2.8 2.8 0 0 1 5.6 0v2"/>',
  select: '<path d="M3.5 2.5 12.5 7l-4.2 1.3L6.9 12.7z"/><path d="m8.6 8.6 3.4 3.6"/>',
  polygon: '<path d="m3 6.2 5-3.7 5 3.6-1.8 6.6H4.8z"/><circle cx="3" cy="6.2" r=".9" fill="currentColor" stroke="none"/><circle cx="8" cy="2.5" r=".9" fill="currentColor" stroke="none"/><circle cx="13" cy="6.1" r=".9" fill="currentColor" stroke="none"/><circle cx="11.2" cy="12.7" r=".9" fill="currentColor" stroke="none"/><circle cx="4.8" cy="12.7" r=".9" fill="currentColor" stroke="none"/>',
  rectangle: '<rect x="2.5" y="4" width="11" height="8" rx="1"/><circle cx="2.5" cy="4" r=".9" fill="currentColor" stroke="none"/><circle cx="13.5" cy="4" r=".9" fill="currentColor" stroke="none"/><circle cx="2.5" cy="12" r=".9" fill="currentColor" stroke="none"/><circle cx="13.5" cy="12" r=".9" fill="currentColor" stroke="none"/>',
  'circle-area': '<circle cx="8" cy="8" r="5.6"/><path d="M8 8h5.6"/><circle cx="8" cy="8" r=".9" fill="currentColor" stroke="none"/><circle cx="13.6" cy="8" r=".9" fill="currentColor" stroke="none"/>',
  grid: '<rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/>',
  search: '<circle cx="7" cy="7" r="4.6"/><path d="m10.4 10.4 3.8 3.8"/>',
  pin: '<path d="M8 14.4S3.2 10.4 3.2 6.8a4.8 4.8 0 0 1 9.6 0c0 3.6-4.8 7.6-4.8 7.6z"/><circle cx="8" cy="6.8" r="1.7"/>',
  area: '<path d="M3 4.4 11.2 2.8 14 8l-3 5.2-7.4-1.4z" stroke-dasharray="2.4 2.2"/><circle cx="3" cy="4.4" r="1.2" fill="currentColor" stroke="none"/><circle cx="11.2" cy="2.8" r="1.2" fill="currentColor" stroke="none"/><circle cx="14" cy="8" r="1.2" fill="currentColor" stroke="none"/><circle cx="11" cy="13.2" r="1.2" fill="currentColor" stroke="none"/><circle cx="3.6" cy="11.8" r="1.2" fill="currentColor" stroke="none"/>',
  input: '<path d="M1.8 8h6.6M5.8 5.4 8.4 8l-2.6 2.6"/><rect x="10" y="3" width="4.2" height="10" rx="1.4"/>',
  output: '<circle cx="3.2" cy="11.4" r="1.2"/><circle cx="12.8" cy="11.4" r="1.2"/><path d="M4 10.2 11.2 4.6"/>',
  microphone: '<rect x="6" y="1.8" width="4" height="7.4" rx="2"/><path d="M3.6 7.6a4.4 4.4 0 0 0 8.8 0M8 12v2.4M5.6 14.4h4.8"/>',
  speaker: '<path d="M2 6.2h2.6L8 3v10l-3.4-3.2H2z"/><path d="M10.4 5.8a3.2 3.2 0 0 1 0 4.4M12.2 4a5.6 5.6 0 0 1 0 8"/>',
  server: '<rect x="2" y="2.4" width="12" height="4.6" rx="1.2"/><rect x="2" y="9" width="12" height="4.6" rx="1.2"/><path d="M4.8 4.7h.01M4.8 11.3h.01M8 4.7h4M8 11.3h4"/>',
  camera: PLAIN,
  event: '<path d="M9.2 1.8 3.6 9h3.8l-.8 5.2L12.4 7H8.5z"/>',
  database: '<ellipse cx="8" cy="3.8" rx="5" ry="1.8"/><path d="M3 3.8v8.4c0 1 2.2 1.8 5 1.8s5-.8 5-1.8V3.8M3 8c0 1 2.2 1.8 5 1.8S13 9 13 8"/>',
  plugin: '<path d="M3 5.6h2.6a1.7 1.7 0 1 1 3.2 0h2.6v2.7a1.7 1.7 0 1 1 0 3.1v2.4H3z"/>',
  home: '<path d="M2.2 7.6 8 2.6l5.8 5"/><path d="M3.8 6.6v7h8.4v-7M6.6 13.6v-3.8h2.8v3.8"/>',
  door: '<path d="M4 14V2.6h8V14M2.2 14h11.6"/><circle cx="9.8" cy="8.4" r=".8" fill="currentColor" stroke="none"/>',
  barrier: '<path d="M3.4 14V7.2M1.8 14h3.4M3.4 8.4 14 5.2M3.4 10.6 14 7.4M14 5.2v2.2"/>',
  light: '<path d="M6 11.4a4.4 4.4 0 1 1 4 0v1.2H6zM6.6 14.6h2.8"/>',
  alarm: '<path d="M4.2 12V8a3.8 3.8 0 0 1 7.6 0v4M2.6 12h10.8v2H2.6zM8 1.4v1.4M2.4 3.4l1 1M13.6 3.4l-1 1"/>',
  note: '<path d="M3 2.5h10v7.5l-3.5 3.5H3z"/><path d="M9.5 13.5V10H13M5.5 5.6h5M5.5 8h3"/>',
  // The icons of an on/off data point (`LOOK_ICONS` of xlooks.js) that no drawing above serves.
  bell: '<path d="M3.2 11.6h9.6l-1.4-1.8V7a3.4 3.4 0 0 0-6.8 0v2.8zM6.6 13.8h2.8M8 3.6V2"/>',
  power: '<path d="M8 1.8v6.4M5 3.8a5.6 5.6 0 1 0 6 0"/>',
  shield: '<path d="M8 1.8 13.2 3.6v4.2c0 3.2-2.2 5.3-5.2 6.4-3-1.1-5.2-3.2-5.2-6.4V3.6z"/>',
  person: '<circle cx="8" cy="4.8" r="2.8"/><path d="M2.8 14.2c0-3.2 2.3-4.8 5.2-4.8s5.2 1.6 5.2 4.8"/>',
  car: '<path d="M2 11.6V8.4l1.8-4h8.4l1.8 4v3.2zM2 8.4h12M4 11.6v2M12 11.6v2M4.4 10h.1M11.5 10h.1"/>',
  fan: '<circle cx="8" cy="8" r="1.3"/><path d="M8 6.7C6.4 4.6 6.6 2 8.6 1.8s2.6 2.7.4 5.1M9.1 8.7c2.6-.3 4.800 1.100 4 3s-3.7 1-4.7-1.9M6.9 8.7c-1 2.400-3.3 3.600-4.500 2s1.1-3.700 4.200-3.300"/>',
  flame: '<path d="M8 14.4c-2.700 0-4.4-1.7-4.4-4.1 0-3.2 3.2-4.4 3.4-8.5 2.9 1.700 5.4 4.9 5.4 8.300 0 2.6-1.7 4.300-4.4 4.300zM8 14.4c-1.2 0-1.9-.8-1.9-1.9 0-1.5 1.3-2.1 1.9-3.5.6 1.4 1.900 2 1.9 3.5 0 1.1-.7 1.9-1.9 1.900z"/>',
  thermometer: '<path d="M6.4 9.4V3.2a1.6 1.6 0 0 1 3.2 0v6.2a3.2 3.2 0 1 1-3.2 0zM8 7v4.8"/><circle cx="8" cy="11.9" r="1" fill="currentColor" stroke="none"/>',
  drop: '<path d="M8 1.8c2.6 3.2 4.4 5.700 4.4 8a4.4 4.4 0 0 1-8.8 0c0-2.3 1.8-4.800 4.4-8z"/>',
  gauge: '<path d="M2.700 12.400a6.2 6.2 0 1 1 10.600 0zM8 9l3-3"/><circle cx="8" cy="9" r="1" fill="currentColor" stroke="none"/>',
  drone: '<circle cx="3.6" cy="3.6" r="2.1"/><circle cx="12.4" cy="3.6" r="2.1"/><circle cx="3.6" cy="12.4" r="2.1"/><circle cx="12.4" cy="12.4" r="2.1"/><path d="m5.1 5.1 5.8 5.8M10.9 5.1l-5.8 5.8"/>',
  // The choice of no icon.
  none: '<circle cx="8" cy="8" r="5.4"/><path d="m4.2 11.8 7.6-7.6"/>',
  cam: PLAIN,
  'cam-warn': `${PLAIN}${STATE.warn}`,
  'cam-down': `${PLAIN}${STATE.down}`,
};
DRAW.lamp = DRAW.light;
for (const [state, mark] of Object.entries(STATE)) DRAW[`cam-ptz-${state}`] = `${PTZ}${mark}`;

/** An icon as an element: our own drawing only goes into the markup. */
export const mi = (name, cls = '') => h('span', { class: 'mic', prop: { innerHTML: `<svg class="mi${cls ? ` ${cls}` : ''}" viewBox="0 0 16 16" aria-hidden="true">${DRAW[name] || ''}</svg>` } });

/** The name of the drawing of a camera of this kind in this state ("ok", "warn", "down", "unknown"). */
export const camGlyph = (kind, state) => (kind === 'ptz' ? `cam-ptz-${state}` : state === 'ok' || state === 'unknown' ? 'cam' : `cam-${state}`);

/** The kinds of a camera, as the editor names them, and the angle each begins with (the cone may be any angle up to 360 for both). */
export const CAMERA_KINDS = [
  ['default', 'Camera (default)', 90],
  ['ptz', 'PTZ dome', 90],
];
/** The icons a link may have, and how the editor names them. */
export const LINK_ICONS = [['link', 'Link'], ['building', 'Building'], ['floor-up', 'Floor up'], ['floor-down', 'Floor down'], ['floors', 'Floors'], ['stairs', 'Stairs'], ['pin', 'Pin'], ['home', 'Home'], ['back', 'Back']];
export const STATE_WORDS = { ok: 'Online', warn: 'Not fully online', down: 'No connection', unknown: 'State not known yet' };
/** The icon of a link as it is stored: names of earlier versions and anything unknown give the plain link. */
export const linkIcon = (name) => (LINK_ICONS.some(([v]) => v === name) ? name : name === 'floor' ? 'floors' : 'link');
/** The kind of a camera as it is stored: "dome" of earlier versions is the PTZ dome, any other kind (and anything unknown) the default. */
export const cameraKind = (k) => (k === 'ptz' || k === 'dome' ? 'ptz' : 'default');
