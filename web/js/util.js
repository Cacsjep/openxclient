// Small helpers every view uses: building DOM, icons, dates, search.
import { icon as kitIcon, toast as kitToast } from '../kit/kit.js';

// The icon of a toast by its kind: done, a new alarm, a warning, a failure; anything else is information.
const TOAST_ICONS = { ok: 'done', alarm: 'bell', warn: 'warn', bad: 'error' };

/**
 * A short message at the top right (app.css places the kit's toasts), with the icon of its kind:
 * `kind` "ok", "alarm", "warn", "bad", or none. The same message that is still shown is replaced,
 * not stacked: a refusal that comes three times stands there once.
 */
export function toast(text, options = {}) {
  const cls = options.kind || '';
  for (const t of document.querySelectorAll('.ak-toasts > .ak-toast:not(.out)')) {
    if (t.querySelector(':scope > span')?.textContent === String(text) && (cls ? t.classList.contains(cls) : true)) t.remove();
  }
  const leave = kitToast(text, options);
  const made = document.querySelector('.ak-toasts > .ak-toast:last-child > i');
  if (made && !made.firstChild) made.innerHTML = ic(TOAST_ICONS[cls] || 'infofill');
  return leave;
}

/**
 * The toast of what came by itself (an alarm, an alert of Object watch, a mention): it stands 10 s, and a press anywhere on
 * it does what its button does. `told` holds what takes it away while it stands. Answers its box, for a sign of its own.
 */
export function alarmToast(text, label, go, told) {
  const leave = toast(text, { kind: 'alarm', stay: 10000, action: { label, run: go } });
  told.add(leave);
  setTimeout(() => told.delete(leave), 11000);
  const box = document.querySelector('.ak-toasts > .ak-toast:last-child');
  box?.classList.add('al-toast');
  box?.addEventListener('click', (e) => { if (e.target.closest('button')) return; leave?.(); go(); });
  return box;
}

/**
 * Names the control inside a kit element that has no caption (a field in a row whose label stands
 * beside it) for screen readers. The kit would call it "Text" or "Value", and says so again
 * whenever it paints: the name is put back then.
 */
export function labelled(el, text) {
  const set = () => { for (const i of el.querySelectorAll('input, textarea')) if (i.getAttribute('aria-label') !== text) i.setAttribute('aria-label', text); };
  new MutationObserver(set).observe(el, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-label'] });
  set();
  return el;
}

/**
 * Builds an element. `props`: class, dataset, on<event> handlers, attributes (a false or null
 * value leaves the attribute out) and properties given as { prop: { name: value } }.
 */
export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props || {})) {
    if (value === null || value === undefined || value === false) continue;
    if (key === 'class') el.className = value;
    else if (key === 'dataset') Object.assign(el.dataset, value);
    else if (key === 'prop') Object.assign(el, value);
    else if (key.startsWith('on') && typeof value === 'function') el.addEventListener(key.slice(2), value);
    else el.setAttribute(key, value === true ? '' : value);
  }
  add(el, kids);
  return el;
}

function add(el, kids) {
  for (const kid of kids) {
    if (kid === null || kid === undefined || kid === false) continue;
    if (Array.isArray(kid)) add(el, kid);
    else el.append(kid instanceof Node ? kid : String(kid));
  }
}

// Icons the kit does not have. Paths are from Material Design Icons (Apache 2.0).
const PATHS = {
  dropper: 'M20.71 5.63l-2.34-2.34a1 1 0 0 0-1.41 0l-3.12 3.12-1.93-1.91-1.41 1.41 1.42 1.42L3 16.25V21h4.75l8.92-8.92 1.42 1.42 1.41-1.41-1.92-1.92 3.12-3.12a1 1 0 0 0 .01-1.42zM6.92 19L5 17.08l8.06-8.06 1.92 1.92L6.92 19z',
  wall: 'M21,17H3V5H21M21,3H3A2,2 0 0,0 1,5V17A2,2 0 0,0 3,19H8V21H16V19H21A2,2 0 0,0 23,17V5A2,2 0 0,0 21,3ZM5,7V11H11V7ZM13,7V11H19V7ZM5,12V15H11V12ZM13,12V15H19V12Z',
  user: 'M12,4A4,4 0 0,1 16,8A4,4 0 0,1 12,12A4,4 0 0,1 8,8A4,4 0 0,1 12,4M12,14C16.42,14 20,15.79 20,18V20H4V18C4,15.79 7.58,14 12,14Z',
  group: 'M16,13C15.71,13 15.38,13 15.03,13.05C16.19,13.89 17,15 17,16.5V19H23V16.5C23,14.17 18.33,13 16,13M8,13C5.67,13 1,14.17 1,16.5V19H15V16.5C15,14.17 10.33,13 8,13M8,11A3,3 0 0,0 11,8A3,3 0 0,0 8,5A3,3 0 0,0 5,8A3,3 0 0,0 8,11M16,11A3,3 0 0,0 19,8A3,3 0 0,0 16,5A3,3 0 0,0 13,8A3,3 0 0,0 16,11Z',
  shield: 'M12,1L3,5V11C3,16.55 6.84,21.74 12,23C17.16,21.74 21,16.55 21,11V5L12,1Z',
  timelapse: 'M16.24,7.76C15.07,6.59 13.54,6 12,6V12L7.76,16.24C10.1,18.58 13.9,18.58 16.24,16.24C18.59,13.9 18.59,10.1 16.24,7.76M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2M12,20A8,8 0 0,1 4,12A8,8 0 0,1 12,4A8,8 0 0,1 20,12A8,8 0 0,1 12,20Z',
  clock: 'M12,20A8,8 0 0,0 20,12A8,8 0 0,0 12,4A8,8 0 0,0 4,12A8,8 0 0,0 12,20M12,2A10,10 0 0,1 22,12A10,10 0 0,1 12,22C6.47,22 2,17.5 2,12A10,10 0 0,1 12,2M12.5,7V12.25L17,14.92L16.25,16.15L11,13V7H12.5Z',
  windows: 'M3,12V6.75L9,5.43V11.91L3,12M20,3V11.75L10,11.9V5.21L20,3M3,13L9,13.09V19.9L3,18.75V13M20,13.25V22L10,20.09V13.1L20,13.25Z',
  history: 'M13.5,8H12V13L16.28,15.54L17,14.33L13.5,12.25V8M13,3A9,9 0 0,0 4,12H1L4.96,16.03L9,12H6A7,7 0 0,1 13,5A7,7 0 0,1 20,12A7,7 0 0,1 13,19C11.07,19 9.32,18.21 8.06,16.94L6.64,18.36C8.27,20 10.5,21 13,21A9,9 0 0,0 22,12A9,9 0 0,0 13,3',
  install: 'M3,3H21A2,2 0 0,1 23,5V15A2,2 0 0,1 21,17H17V15H21V5H3V15H7V17H3A2,2 0 0,1 1,15V5A2,2 0 0,1 3,3M11,8H13V14H16L12,18L8,14H11V8M7,20H17V22H7V20Z',
  help: 'M11,18H13V16H11V18M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2M12,20C7.59,20 4,16.41 4,12C4,7.59 7.59,4 12,4C16.41,4 20,7.59 20,12C20,16.41 16.41,20 12,20M12,6A4,4 0 0,0 8,10H10A2,2 0 0,1 12,8A2,2 0 0,1 14,10C14,12 11,11.75 11,15H13C13,12.75 16,12.5 16,10A4,4 0 0,0 12,6Z',
  login: 'M11,7L9.6,8.4L12.2,11H2V13H12.2L9.6,15.6L11,17L16,12L11,7M20,19H12V21H20A2,2 0 0,0 22,19V5A2,2 0 0,0 20,3H12V5H20V19Z',
  logout: 'M16,17V14H9V10H16V7L21,12L16,17M14,2A2,2 0 0,1 16,4V6H14V4H5V20H14V18H16V20A2,2 0 0,1 14,22H5A2,2 0 0,1 3,20V4A2,2 0 0,1 5,2H14Z',
  edit: 'M20.71,7.04C21.1,6.65 21.1,6 20.71,5.63L18.37,3.29C18,2.9 17.35,2.9 16.96,3.29L15.12,5.12L18.87,8.87M3,17.25V21H6.75L17.81,9.93L14.06,6.18L3,17.25Z',
  map: 'M15,19L9,16.89V5L15,7.11M20.5,3C20.44,3 20.39,3 20.34,3L15,5.1L9,3L3.36,4.9C3.15,4.97 3,5.15 3,5.38V20.5A0.5,0.5 0 0,0 3.5,21C3.55,21 3.61,21 3.66,20.97L9,18.9L15,21L20.64,19.1C20.85,19.03 21,18.85 21,18.62V3.5A0.5,0.5 0 0,0 20.5,3Z',
  floorplan: 'M3,3H21V5H3ZM3,19H21V21H3ZM3,5H5V19H3ZM19,5H21V19H19ZM11,5H13V13H11ZM5,11H11V13H5ZM13,15H19V17H13Z',
  tiles: 'M4,4H11V11H4ZM13,4H20V11H13ZM4,13H11V20H4ZM15,13H18V15H20V18H18V20H15V18H13V15H15Z',
  dashboard: 'M13,3V9H21V3M13,21H21V11H13M3,21H11V15H3M3,13H11V3H3V13Z',
  eye: 'M12,9A3,3 0 0,0 9,12A3,3 0 0,0 12,15A3,3 0 0,0 15,12A3,3 0 0,0 12,9M12,17A5,5 0 0,1 7,12A5,5 0 0,1 12,7A5,5 0 0,1 17,12A5,5 0 0,1 12,17M12,4.5C7,4.5 2.73,7.61 1,12C2.73,16.39 7,19.5 12,19.5C17,19.5 21.27,16.39 23,12C21.27,7.61 17,4.5 12,4.5Z',
  toggleon: 'M17,7H7A5,5 0 0,0 2,12A5,5 0 0,0 7,17H17A5,5 0 0,0 22,12A5,5 0 0,0 17,7M17,15A3,3 0 0,1 14,12A3,3 0 0,1 17,9A3,3 0 0,1 20,12A3,3 0 0,1 17,15Z',
  toggleoff: 'M7,7H17A5,5 0 0,1 22,12A5,5 0 0,1 17,17H7A5,5 0 0,1 2,12A5,5 0 0,1 7,7M7,15A3,3 0 0,0 10,12A3,3 0 0,0 7,9A3,3 0 0,0 4,12A3,3 0 0,0 7,15Z',
  radioon: 'M12,20A8,8 0 0,1 4,12A8,8 0 0,1 12,4A8,8 0 0,1 20,12A8,8 0 0,1 12,20M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2M12,7A5,5 0 0,0 7,12A5,5 0 0,0 12,17A5,5 0 0,0 17,12A5,5 0 0,0 12,7Z',
  unavailable: 'M12,2C17.5,2 22,6.5 22,12C22,17.5 17.5,22 12,22C6.5,22 2,17.5 2,12C2,6.5 6.5,2 12,2M12,4C10.1,4 8.4,4.6 7.1,5.7L18.3,16.9C19.3,15.5 20,13.8 20,12C20,7.6 16.4,4 12,4M16.9,18.3L5.7,7.1C4.6,8.4 4,10.1 4,12C4,16.4 7.6,20 12,20C13.9,20 15.6,19.4 16.9,18.3Z',
  radiooff: 'M12,20A8,8 0 0,1 4,12A8,8 0 0,1 12,4A8,8 0 0,1 20,12A8,8 0 0,1 12,20M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2Z',
  widgets: 'M3,3H11V7.34L16.66,1.69L22.31,7.34L16.66,13H21V21H13V13H16.66L11,7.34V11H3V3M3,13H11V21H3V13Z',
  open: 'M14,3V5H17.59L7.76,14.83L9.17,16.24L19,6.41V10H21V3M19,19H5V5H12V3H5C3.89,3 3,3.9 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V12H19V19Z',
  chevron: 'M8.59,16.58L13.17,12L8.59,7.41L10,6L16,12L10,18L8.59,16.58Z',
  forums: 'M17,12V3A1,1 0 0,0 16,2H3A1,1 0 0,0 2,3V17L6,13H16A1,1 0 0,0 17,12M21,6H19V15H6V17A1,1 0 0,0 7,18H18L22,22V7A1,1 0 0,0 21,6Z', // two bubbles: all forums
  tack: 'M16,12V4H17V2H7V4H8V12L6,14V16H11.2V22H12.8V16H18V14L16,12Z',
  forum: 'M14,17H7V15H14M17,13H7V11H17M17,9H7V7H17M19,3H5C3.89,3 3,3.89 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V5C21,3.89 20.1,3 19,3Z', // a page with lines: one forum
  hash: 'M5.41,21L6.12,17H2.12L2.47,15H6.47L7.53,9H3.53L3.88,7H7.88L8.59,3H10.59L9.88,7H15.88L16.59,3H18.59L17.88,7H21.88L21.53,9H17.53L16.47,15H20.47L20.12,17H16.12L15.41,21H13.41L14.12,17H8.12L7.41,21H5.41M9.53,9L8.47,15H14.47L15.53,9H9.53Z',
  comment: 'M9,22A1,1 0 0,1 8,21V18H4A2,2 0 0,1 2,16V4C2,2.89 2.9,2 4,2H20A2,2 0 0,1 22,4V16A2,2 0 0,1 20,18H13.9L10.2,21.71C10,21.9 9.75,22 9.5,22H9Z',
  calendar: 'M19,19H5V8H19M16,1V3H8V1H6V3H5C3.89,3 3,3.89 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V5C21,3.89 20.1,3 19,3H18V1M17,12H12V17H17V12Z',
  star: 'M12,17.27L18.18,21L16.54,13.97L22,9.24L14.81,8.62L12,2L9.19,8.62L2,9.24L7.45,13.97L5.82,21L12,17.27Z',
  lock: 'M12,17A2,2 0 0,0 14,15C14,13.89 13.1,13 12,13A2,2 0 0,0 10,15A2,2 0 0,0 12,17M18,8A2,2 0 0,1 20,10V20A2,2 0 0,1 18,22H6A2,2 0 0,1 4,20V10C4,8.89 4.9,8 6,8H7V6A5,5 0 0,1 12,1A5,5 0 0,1 17,6V8H18M12,3A3,3 0 0,0 9,6V8H15V6A3,3 0 0,0 12,3Z',
  server: 'M4,1H20A1,1 0 0,1 21,2V6A1,1 0 0,1 20,7H4A1,1 0 0,1 3,6V2A1,1 0 0,1 4,1M4,9H20A1,1 0 0,1 21,10V14A1,1 0 0,1 20,15H4A1,1 0 0,1 3,14V10A1,1 0 0,1 4,9M4,17H20A1,1 0 0,1 21,18V22A1,1 0 0,1 20,23H4A1,1 0 0,1 3,22V18A1,1 0 0,1 4,17M9,5H10V3H9V5M9,13H10V11H9V13M9,21H10V19H9V21M5,3V5H7V3H5M5,11V13H7V11H5M5,19V21H7V19H5Z',
  image: 'M8.5,13.5L11,16.5L14.5,12L19,18H5M21,19V5C21,3.89 20.1,3 19,3H5A2,2 0 0,0 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19Z',
  pulse: 'M3,13H5.79L10.1,4.79L11.28,13.75L14.5,9.66L17.83,13H21V15H17L14.67,12.67L9.92,18.73L8.94,11.31L7,15H3V13Z',
  // Our own drawing: two boxes joined to a third, a rule of XRules.
  flow: 'M2,4H8V9H2V4M2,15H8V20H2V15M16,9.5H22V14.5H16V9.5M8,5.75H12.75V11.25H16V12.75H12.75V18.25H8V16.75H11.25V7.25H8V5.75Z',
  link: 'M3.9,12C3.9,10.29 5.29,8.9 7,8.9H11V7H7A5,5 0 0,0 2,12A5,5 0 0,0 7,17H11V15.1H7C5.29,15.1 3.9,13.71 3.9,12M8,13H16V11H8V13M17,7H13V8.9H17C18.71,8.9 20.1,10.29 20.1,12C20.1,13.71 18.71,15.1 17,15.1H13V17H17A5,5 0 0,0 22,12A5,5 0 0,0 17,7Z',
  cctv: 'M8,5H18.5A1.5,1.5 0 0,1 20,6.5V10.5A1.5,1.5 0 0,1 18.5,12H8A2,2 0 0,1 6,10V7A2,2 0 0,1 8,5M20.5,7L23,6V11L20.5,10ZM12,12H14V16H12ZM5,15H14V17H5ZM2,12H5V20H2Z', // a camera on its wall arm
  cameraoff: 'M3.27,2L2,3.27L4.73,6H4A1,1 0 0,0 3,7V17A1,1 0 0,0 4,18H16C16.2,18 16.39,17.92 16.54,17.82L19.73,21L21,19.73M21,6.5L17,10.5V7A1,1 0 0,0 16,6H9.82L21,17.18V6.5Z',
  chip: 'M17,17H7V7H17M21,11V9H19V7C19,5.89 18.1,5 17,5H15V3H13V5H11V3H9V5H7C5.89,5 5,5.89 5,7V9H3V11H5V13H3V15H5V17A2,2 0 0,0 7,19H9V21H11V19H13V21H15V19H17A2,2 0 0,0 19,17V15H21V13H19V11M13,13H11V11H13M15,9H9V15H15V9Z',
  shapes: 'M11,13.5V21.5H3V13.5H11M12,2L17.5,11H6.5L12,2M17.5,13C20,13 22,15 22,17.5C22,20 20,22 17.5,22C15,22 13,20 13,17.5C13,15 15,13 17.5,13Z',
  mic: 'M12,2A3,3 0 0,1 15,5V11A3,3 0 0,1 12,14A3,3 0 0,1 9,11V5A3,3 0 0,1 12,2M19,11C19,14.53 16.39,17.44 13,17.93V21H11V17.93C7.61,17.44 5,14.53 5,11H7A5,5 0 0,0 12,16A5,5 0 0,0 17,11H19Z',
  tag: 'M5.5,7A1.5,1.5 0 0,1 4,5.5A1.5,1.5 0 0,1 5.5,4A1.5,1.5 0 0,1 7,5.5A1.5,1.5 0 0,1 5.5,7M21.41,11.58L12.41,2.58C12.05,2.22 11.55,2 11,2H4C2.89,2 2,2.89 2,4V11C2,11.55 2.22,12.05 2.59,12.41L11.58,21.41C11.95,21.77 12.45,22 13,22C13.55,22 14.05,21.77 14.41,21.41L21.41,14.41C21.78,14.05 22,13.55 22,13C22,12.44 21.77,11.94 21.41,11.58Z',
  input: 'M14,12L10,8V11H2V13H10V16M20,18V6C20,4.89 19.1,4 18,4H6A2,2 0 0,0 4,6V9H6V6H18V18H6V15H4V18A2,2 0 0,0 6,20H18A2,2 0 0,0 20,18Z',
  inbound: 'M11,3H13V12.2L16.6,8.6L18,10L12,16L6,10L7.4,8.6L11,12.2V3ZM3,15H5V19H19V15H21V21H3V15Z',
  send: 'M2,21L23,12L2,3V10L17,12L2,14V21Z',
  output: 'M23,12L19,8V11H10V13H19V16M1,18V6C1,4.89 1.9,4 3,4H15A2,2 0 0,1 17,6V9H15V6H3V18H15V15H17V18A2,2 0 0,1 15,20H3A2,2 0 0,1 1,18Z',
  braces: 'M8,3A2,2 0 0,0 6,5V9A2,2 0 0,1 4,11H3V13H4A2,2 0 0,1 6,15V19A2,2 0 0,0 8,21H10V19H8V14A2,2 0 0,0 6,12A2,2 0 0,0 8,10V5H10V3M16,3A2,2 0 0,1 18,5V9A2,2 0 0,0 20,11H21V13H20A2,2 0 0,0 18,15V19A2,2 0 0,1 16,21H14V19H16V14A2,2 0 0,1 18,12A2,2 0 0,1 16,10V5H14V3H16Z',
  database: 'M12,3C7.58,3 4,4.79 4,7C4,9.21 7.58,11 12,11C16.42,11 20,9.21 20,7C20,4.79 16.42,3 12,3M4,9V12C4,14.21 7.58,16 12,16C16.42,16 20,14.21 20,12V9C20,11.21 16.42,13 12,13C7.58,13 4,11.21 4,9M4,14V17C4,19.21 7.58,21 12,21C16.42,21 20,19.21 20,17V14C20,16.21 16.42,18 12,18C7.58,18 4,16.21 4,14Z',
  close: 'M19,6.41L17.59,5L12,10.59L6.41,5L5,6.41L10.59,12L5,17.59L6.41,19L12,13.41L17.59,19L19,17.59L13.41,12L19,6.41Z',
  chart: 'M22,21H2V3H4V19H6V10H10V19H12V6H16V19H18V14H22V21Z',
  filter: 'M6,13H18V11H6M3,6V8H21V6M10,18H14V16H10V18Z',
  bell: 'M21,19V20H3V19L5,17V11C5,7.9 7.03,5.17 10,4.29C10,4.19 10,4.1 10,4A2,2 0 0,1 12,2A2,2 0 0,1 14,4C14,4.1 14,4.19 14,4.29C16.97,5.17 19,7.9 19,11V17L21,19M14,21A2,2 0 0,1 12,23A2,2 0 0,1 10,21',
  tick: 'M21,7L9,19L3.5,13.5L4.91,12.09L9,16.17L19.59,5.59L21,7Z',
  pause: 'M14,19H18V5H14M6,19H10V5H6V19Z',
  play: 'M8,5.14V19.14L19,12.14L8,5.14Z',
  done: 'M12 2C6.5 2 2 6.5 2 12S6.5 22 12 22 22 17.5 22 12 17.5 2 12 2M10 17L5 12L6.41 10.59L10 14.17L17.59 6.58L19 8L10 17Z',
  camera: 'M17,10.5V7A1,1 0 0,0 16,6H4A1,1 0 0,0 3,7V17A1,1 0 0,0 4,18H16A1,1 0 0,0 17,17V13.5L21,17.5V6.5L17,10.5Z',
  tune: 'M3,17V19H9V17H3M3,5V7H13V5H3M13,21V19H21V17H13V15H11V21H13M7,9V11H3V13H7V15H9V9H7M21,13V11H11V13H21M15,9H17V7H21V5H17V3H15V9Z',
  search: 'M9.5,3A6.5,6.5 0 0,1 16,9.5C16,11.11 15.41,12.59 14.44,13.73L14.71,14H15.5L20.5,19L19,20.5L14,15.5V14.71L13.73,14.44C12.59,15.41 11.11,16 9.5,16A6.5,6.5 0 0,1 3,9.5A6.5,6.5 0 0,1 9.5,3M9.5,5C7,5 5,7 5,9.5C5,12 7,14 9.5,14C12,14 14,12 14,9.5C14,7 12,5 9.5,5Z',
  bolt: 'M7,2V13H10V22L17,10H13L17,2H7Z',
  mail: 'M20,4H4C2.89,4 2,4.89 2,6V18A2,2 0 0,0 4,20H20A2,2 0 0,0 22,18V6C22,4.89 21.1,4 20,4M20,18H4V8L12,13L20,8V18M20,6L12,11L4,6V6H20V6Z',
  error: 'M13,13H11V7H13M13,17H11V15H13M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2Z',
  infofill: 'M13,9H11V7H13M13,17H11V11H13M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2Z',
  siren: 'M6,6.9L3.87,4.78L5.28,3.37L7.4,5.5L6,6.9M13,1V4H11V1H13M20.13,4.78L18,6.9L16.6,5.5L18.72,3.37L20.13,4.78M4.5,10.5V12.5H1.5V10.5H4.5M19.5,10.5H22.5V12.5H19.5V10.5M6,20H18A2,2 0 0,1 20,22H4A2,2 0 0,1 6,20M12,5A6,6 0 0,1 18,11V19H6V11A6,6 0 0,1 12,5Z',
  sync: 'M12,18A6,6 0 0,1 6,12C6,11 6.25,10.03 6.7,9.2L5.24,7.74C4.46,8.97 4,10.43 4,12A8,8 0 0,0 12,20V23L16,19L12,15M12,4V1L8,5L12,9V6A6,6 0 0,1 18,12C18,13 17.75,13.97 17.3,14.8L18.76,16.26C19.54,15.03 20,13.57 20,12A8,8 0 0,0 12,4Z',
  repeat: 'M17,17H7V14L3,18L7,22V19H19V13H17M7,7H17V10L21,6L17,2V5H5V11H7V7Z',
  square: 'M18,18H6V6H18V18Z',
  minuscircle: 'M12,2A10,10 0 1,1 2,12A10,10 0 0,1 12,2M7,11V13H17V11H7Z',
  folderopen: 'M19,20H4C2.89,20 2,19.1 2,18V6C2,4.89 2.89,4 4,4H10L12,6H19A2,2 0 0,1 21,8H21L4,8V18L6.14,10H23.21L20.93,18.5C20.7,19.37 19.92,20 19,20Z',
  undo: 'M12.5,8C9.85,8 7.45,9 5.6,10.6L2,7V16H11L7.38,12.38C8.77,11.22 10.54,10.5 12.5,10.5C16.04,10.5 19.05,12.81 20.1,16L22.47,15.22C21.08,11.03 17.15,8 12.5,8Z',
  arrow: 'M4,11V13H16L10.5,18.5L11.92,19.92L19.84,12L11.92,4.08L10.5,5.5L16,11H4Z',
  up2: 'M7.41,18.41L6,17L12,11L18,17L16.59,18.41L12,13.83L7.41,18.41M7.41,12.41L6,11L12,5L18,11L16.59,12.41L12,7.83L7.41,12.41Z',
  equal: 'M19,10H5V8H19V10M19,16H5V14H19V16Z',
  down1: 'M7.41,8.58L12,13.17L16.59,8.58L18,10L12,16L6,10L7.41,8.58Z',
  up1: 'M7.41,15.41L12,10.83L16.59,15.41L18,14L12,8L6,14L7.41,15.41Z',
  calendarclock: 'M19,19H5V8H19V19M16,1V3H8V1H6V3H5C3.89,3 3,3.89 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V5C21,3.89 20.1,3 19,3H18V1H16ZM12,8.9A4.6,4.6 0 1,0 12,18.1A4.6,4.6 0 1,0 12,8.9ZM12,10.3A3.2,3.2 0 1,1 12,16.7A3.2,3.2 0 1,1 12,10.3ZM11.3,11.3V14.2H14.2V12.9H12.7V11.3Z',
  calendaroff: 'M19,19H5V8H19V19M16,1V3H8V1H6V3H5C3.89,3 3,3.89 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V5C21,3.89 20.1,3 19,3H18V1H16ZM6.5,10.6L16.5,18.6L17.5,17.4L7.5,9.4Z',
  calendarweek: 'M19,19H5V8H19V19M16,1V3H8V1H6V3H5C3.89,3 3,3.89 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V5C21,3.89 20.1,3 19,3H18V1H16ZM7,11.5V14.5H17V11.5Z',
  hourglass: 'M6,2H18V4H17V7.5L13.5,12L17,16.5V20H18V22H6V20H7V16.5L10.5,12L7,7.5V4H6V2ZM9,4V7L12,10.5L15,7V4H9ZM12,13.5L9,17V20H15V17L12,13.5ZM10,19V18.2L12,16.3L14,18.2V19ZM10,5H14V6.4L12,8.6L10,6.4Z',
  serverswap: 'M4,2H20A1,1 0 0,1 21,3V6A1,1 0 0,1 20,7H4A1,1 0 0,1 3,6V3A1,1 0 0,1 4,2M5,3.8V5.2H7V3.8H5M4,9H20A1,1 0 0,1 21,10V13A1,1 0 0,1 20,14H4A1,1 0 0,1 3,13V10A1,1 0 0,1 4,9M5,10.8V12.2H7V10.8H5ZM3.5,19L7,16V18.2H17V16L20.5,19L17,22V19.8H7V22Z',
  serveroff: 'M4,2H20A1,1 0 0,1 21,3V6A1,1 0 0,1 20,7H4A1,1 0 0,1 3,6V3A1,1 0 0,1 4,2M5,3.8V5.2H7V3.8H5M4,9H20A1,1 0 0,1 21,10V13A1,1 0 0,1 20,14H4A1,1 0 0,1 3,13V10A1,1 0 0,1 4,9M5,10.8V12.2H7V10.8H5ZM12,15A4,4 0 1,0 12,23A4,4 0 1,0 12,15ZM12,16.4A2.6,2.6 0 1,1 12,21.6A2.6,2.6 0 1,1 12,16.4ZM9.5,17.4L13.6,21.5L14.5,20.6L10.4,16.5Z',
  infinity: 'M18.6,6.62C17.16,6.62 15.8,7.18 14.83,8.15L7.8,14.39C7.16,15.03 6.31,15.38 5.4,15.38C3.53,15.38 2,13.87 2,12C2,10.13 3.53,8.62 5.4,8.62C6.31,8.62 7.16,8.97 7.84,9.65L8.97,10.65L10.5,9.31L9.22,8.2C8.2,7.18 6.84,6.62 5.4,6.62C2.42,6.62 0,9.04 0,12C0,14.96 2.42,17.38 5.4,17.38C6.84,17.38 8.2,16.82 9.17,15.85L16.2,9.61C16.84,8.97 17.69,8.62 18.6,8.62C20.47,8.62 22,10.13 22,12C22,13.87 20.47,15.38 18.6,15.38C17.7,15.38 16.84,15.03 16.16,14.35L15,13.34L13.5,14.68L14.78,15.8C15.8,16.81 17.15,17.37 18.6,17.37C21.58,17.37 24,14.96 24,12C24,9 21.58,6.62 18.6,6.62Z',
};

/** An icon as an SVG string: one of the app's own, else one of the kit. */
export const ic = (name, cls = '') => (PATHS[name] ? svg(PATHS[name], cls) : kitIcon(name, cls));
/** A drawn path (24 by 24, in the text colour) as an SVG string: for icons only one module has. */
export const svg = (d, cls = '') => `<svg${cls ? ` class="${cls}"` : ''} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="${d}"/></svg>`;

/** An icon as an element. */
export function icon(name, cls = 'i') {
  return h('span', { class: cls, prop: { innerHTML: ic(name) } });
}
/** The round icon at the start of a row, and the arrow at its end that says it opens something. */
export const disc = (name) => h('span', { class: 'cut start' }, icon(name, 'go'));
export const arrow = () => h('span', { class: 'cut end' }, icon('next', 'go'));

/** Puts a text on the clipboard and says so. Only where there is a `navigator.clipboard` (HTTPS or this computer): the button is left out else. */
export const copyText = (text) => navigator.clipboard.writeText(text).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' }));

/** A small choice of this browser, as text. `keep` without a value forgets it; a browser that keeps nothing gives the fallback. */
export const kept = (key, fallback = '') => { try { return localStorage.getItem(key) || fallback; } catch { return fallback; } };
export const keep = (key, value) => { try { if (value === null || value === undefined) localStorage.removeItem(key); else localStorage.setItem(key, String(value)); } catch { /* not kept */ } };

const two = (n) => String(n).padStart(2, '0');

/** A local time of the server ("2026-12-05T14:30:00") as a Date with the same wall-clock figures. */
export function wall(text) {
  if (!text) return null;
  const m = /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d)(?::(\d\d))?/.exec(text);
  return m ? new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +(m[6] || 0)) : null;
}

// ---------- dates and times: one way to write them, everywhere, in the manner of the browser's language
// (the order of day and month, 24 hours or a.m. and p.m.). Every page, the timeline and the dialogs use `when`.
const D2 = '2-digit';
const FORMS = {
  date: { year: 'numeric', month: D2, day: D2 }, // 21.10.2026
  day: { month: D2, day: D2 }, // 21.10.
  weekshort: { weekday: 'short', day: 'numeric' }, // Wed 21
  time: { hour: D2, minute: D2, second: D2 }, // 06:00:05
  minute: { hour: D2, minute: D2 }, // 06:00
  full: { year: 'numeric', month: D2, day: D2, hour: D2, minute: D2, second: D2 }, // 21.10.2026, 06:00:05
  ms: { year: 'numeric', month: D2, day: D2, hour: D2, minute: D2, second: D2, fractionalSecondDigits: 3 },
  stamp: { month: D2, day: D2, hour: D2, minute: D2, second: D2 }, // 21.10., 06:00:05: a row of a list of this year
  near: { year: 'numeric', month: D2, day: D2, hour: D2, minute: D2 }, // 21.10.2026, 06:00
  short: { weekday: 'short', month: D2, day: D2, hour: D2, minute: D2 }, // Wed, 21.10., 06:00
  long: { weekday: 'long', year: 'numeric', month: D2, day: D2, hour: D2, minute: D2 },
  weekday: { weekday: 'long', day: 'numeric', month: 'long' }, // Wednesday, 21 October
  month: { month: 'long', year: 'numeric' }, // October 2026
  monthonly: { month: 'short' }, // Oct
  year: { year: 'numeric' }, // 2026
  dayLong: { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }, // Wednesday, 21 October 2026
};
const made = {};
/**
 * A moment as text. `v` is a Date, milliseconds or a text a Date reads; `how` is one of the forms
 * above. Nothing for what is no moment (and for the year 1 Milestone gives when it has none).
 */
export function when(v, how = 'full') {
  if (v === null || v === undefined || v === '') return '';
  const d = v instanceof Date ? v : new Date(v);
  if (Number.isNaN(d.getTime()) || d.getFullYear() < 1971) return '';
  // Always on a 24-hour clock, whatever the language (owner's decision, 2026-12-17).
  made[how] ||= new Intl.DateTimeFormat(undefined, { ...(FORMS[how] || FORMS.full), ...((FORMS[how] || FORMS.full).hour ? { hourCycle: 'h23' } : {}) });
  return made[how].format(d);
}
/** A sentence of the service with the moments in it (written as ISO with an offset) shown as every other moment of the page. */
export const dated = (text) => String(text ?? '').replace(/\b\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)/g, (iso) => when(iso) || iso);
/** "Wed, 21.10., 06:00" */
export const short = (d) => when(d, 'short');
/** "Wednesday, 21.10.2026, 06:00" */
export const long = (d) => when(d, 'long');
/** A time of day as it is stored ("08:00", "08:00:00") in minutes; nothing is midnight. */
export const minutes = (t) => { const [hh, mm] = String(t || '').split(':').map(Number); return (hh || 0) * 60 + (mm || 0); };
/** The same as the page writes a time of day: "08:00" or "8:00 AM". */
export const clock = (t) => { const m = minutes(t); return when(new Date(2000, 0, 1, Math.floor(m / 60), m % 60), 'minute'); };
/** "2026-12-05" of a Date */
export const isoDay = (d) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;

/** Every word of `term` is somewhere in `text`, whatever the case. An empty term matches. */
export function matches(text, term) {
  const hay = text.toLowerCase();
  return term.toLowerCase().split(/\s+/).filter(Boolean).every((word) => hay.includes(word));
}

/** The name of a weekday, 0 being Sunday, in the browser's language. */
export const dayWord = (i, how = 'short') => new Intl.DateTimeFormat(navigator.language, { weekday: how }).format(new Date(2026, 0, 4 + i));

export const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
/** The one order of names, everywhere a list has no order of its own: "Camera 2" before "Camera 10", capitals and accents aside. */
const NATURAL = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
export const byName = (a, b) => NATURAL.compare(a ?? '', b ?? '');
/** The same for things with a `name`. */
export const byNameOf = (a, b) => NATURAL.compare(a?.name ?? '', b?.name ?? '');

/** "Anna, Ben, Carl +4": the first names of a list, and how many more there are. */
export function names(list, most = 8) {
  const all = [...new Set(list)].sort(byName);
  return all.slice(0, most).join(', ') + (all.length > most ? ` +${all.length - most}` : '');
}

/** "757 MB", "29.3 GB", "1.2 TB": a size in bytes. */
export function bytes(n) {
  if (!Number.isFinite(n)) return '';
  const units = ['B', 'kB', 'MB', 'GB', 'TB', 'PB'];
  let at = 0;
  let v = Math.max(0, n);
  while (v >= 1024 && at < units.length - 1) { v /= 1024; at += 1; }
  return `${v >= 100 || at === 0 ? Math.round(v) : v.toFixed(1)} ${units[at]}`;
}

/** "6.2 Mbit/s" from bytes per second. */
export function bitrate(perSecond) {
  const bits = (perSecond || 0) * 8;
  if (bits >= 1e9) return `${(bits / 1e9).toFixed(2)} Gbit/s`;
  if (bits >= 1e6) return `${(bits / 1e6).toFixed(bits >= 1e8 ? 0 : 1)} Mbit/s`;
  return `${Math.round(bits / 1e3)} kbit/s`;
}

/** How a list that is cut says how many it leaves out; `then` where a narrower search would not bring them. */
export const moreWords = (more, then = 'Narrow the search to see them.') => `${more.toLocaleString()} more. ${then}`;
/** The one line at the end of a list that is cut. Nothing when it leaves out none. */
export const moreLine = (more, then) => (more > 0 ? h('p', { class: 'pk-note' }, moreWords(more, then)) : null);

/**
 * A wait before a connection is tried again, a quarter shorter or longer by chance: the pages that lost the service in the
 * same moment do not all come back in the same one.
 */
export const spread = (ms) => ms * (0.75 + Math.random() / 2);

export const clamp = (v, low, high) => Math.max(low, Math.min(high, v));

/** A line of the tree that is only said: "No forums", "Reading…". */
export const treeNote = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

/** A picture chosen to upload, drawn anew on a canvas of at most `side` pixels on its longer side: nothing of the file
 * but the picture goes on. */
export async function pictureCanvas(file, side) {
  if (!/^image\/(png|jpeg|webp|gif)$/.test(file.type)) throw new Error('Choose a PNG, JPEG, WebP or GIF picture.');
  let bitmap;
  try { bitmap = await createImageBitmap(file); } catch { throw new Error('This picture cannot be read.'); }
  const scale = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
  const c = document.createElement('canvas');
  c.width = Math.max(1, Math.round(bitmap.width * scale));
  c.height = Math.max(1, Math.round(bitmap.height * scale));
  c.getContext('2d').drawImage(bitmap, 0, 0, c.width, c.height);
  bitmap.close();
  return c;
}

/** Calls `fn` once things have been quiet for `ms`. */
export function debounce(fn, ms = 200) {
  let timer = null;
  let waiting = null;
  const run = (...args) => {
    clearTimeout(timer);
    waiting = args;
    timer = setTimeout(() => { waiting = null; fn(...args); }, ms);
  };
  /** What still waits is done now: before the page that asked for it goes. */
  run.flush = () => { if (!waiting) return; clearTimeout(timer); const args = waiting; waiting = null; fn(...args); };
  /** What still waits is not done: the page that asked for it is gone. */
  run.cancel = () => { clearTimeout(timer); waiting = null; };
  return run;
}

/** Runs `job(item)` for every item, at most `limit` at a time, calling `step` after each. */
export async function pool(items, limit, job, step = () => {}, stop = () => false) {
  let next = 0;
  let done = 0;
  const work = async () => {
    while (next < items.length && !stop()) {
      const item = items[next++];
      await job(item);
      step(++done, items.length);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, work));
}

/** Makes `old` what `next` is, keeping every node that can stay: a text or an attribute changes, the element does not. */
export function morph(old, next) {
  if (old.nodeType !== next.nodeType || old.nodeName !== next.nodeName) { old.replaceWith(next); return; }
  if (old.nodeType !== 1) { if (old.data !== next.data) old.data = next.data; return; }
  for (const a of [...old.attributes]) if (!next.hasAttribute(a.name)) old.removeAttribute(a.name);
  for (const a of [...next.attributes]) if (old.getAttribute(a.name) !== a.value) old.setAttribute(a.name, a.value);
  const [had, now] = [[...old.childNodes], [...next.childNodes]];
  now.forEach((kid, i) => { if (had[i]) morph(had[i], kid); else old.append(kid); });
  for (const kid of had.slice(now.length)) kid.remove();
}

/** Replaces what is in an element. Takes what h() takes: nodes, text, lists, and nothing for null. */
export function fill(el, ...kids) {
  el.replaceChildren();
  add(el, kids);
}

// ---------- values Milestone gives as text ("30", "False", "yes"): shown as what they are, sent back as they came

const BOOL_WORDS = [['true', 'false'], ['yes', 'no'], ['on', 'off'], ['1', '0']];
/** Whether a value says yes: true, a number that is not 0, or a text such as "True", "yes", "on", "1". */
export const truth = (v) => (typeof v === 'string' ? BOOL_WORDS.some(([on]) => on === v.trim().toLowerCase()) : !!v);
/** On or off written the way `like` was: a text stays a text in the same words and case, a number a number. */
export function boolAs(like, on) {
  if (truth(like) === !!on && like !== null && like !== undefined) return like; // as it came
  if (typeof like === 'number') return on ? 1 : 0;
  if (typeof like !== 'string') return !!on;
  const was = like.trim();
  const word = (BOOL_WORDS.find((pair) => pair.includes(was.toLowerCase())) || BOOL_WORDS[0])[on ? 0 : 1];
  return was.length > 1 && was === was.toUpperCase() && was !== was.toLowerCase() ? word.toUpperCase() : /^[A-Z]/.test(was) ? word[0].toUpperCase() + word.slice(1) : word;
}
/** A typed number the way `like` was given: a text stays a text, and the same figure stays exactly what it was. */
export function numAs(like, typed) {
  const n = Number(typed);
  if (like !== null && like !== undefined && like !== '' && typeof like !== 'boolean' && n === Number(like)) return like;
  return typeof like === 'string' ? String(typed).trim() : n;
}

/**
 * One of several chips (`[[value, label, icon]]`, the first one "All"): a press chooses it, a press on the chosen one goes back to the
 * first. `change(value)` hears every choice.
 */
export function choiceChips(options, value, change, label = 'Show') {
  const box = h('div', { class: 'chips', role: 'toolbar', 'aria-label': label });
  const mark = () => { for (const b of box.children) b.setAttribute('aria-pressed', String(b.dataset.v === value)); };
  for (const [v, text, iconName] of options) {
    box.append(h('button', { class: 'pill tiny chip', type: 'button', dataset: { v }, onclick: () => { value = value === v ? options[0][0] : v; mark(); change(value); } },
      iconName ? icon(iconName) : null, text));
  }
  mark();
  return box;
}

/**
 * A search that is an icon until it is wanted: the button shows the field and puts the cursor into
 * it; pressed again (or Escape in the field) it empties the field, which tells its `input`, and
 * hides it. Put it into a row with other controls; a list whose whole point is the search (a picker
 * in a dialog, the tree) keeps its field in view.
 */
export function findToggle(field, label = 'Search') {
  const button = h('button', { class: 'pill icon find-button', type: 'button', 'aria-label': label, 'data-tip': label, 'aria-expanded': 'false', prop: { innerHTML: ic('search') } });
  const box = h('span', { class: 'find-toggle' }, button, field);
  field.hidden = true;
  const input = () => field.querySelector('input') || field;
  const show = (on) => {
    field.hidden = !on;
    box.classList.toggle('open', on);
    button.setAttribute('aria-expanded', String(on));
    if (on) { setTimeout(() => input().focus(), 0); return; }
    if (field.value) { field.value = ''; field.dispatchEvent(new Event('input', { bubbles: true })); }
  };
  button.addEventListener('click', () => show(field.hidden));
  field.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !field.hidden) { e.stopPropagation(); show(false); button.focus(); } });
  box.open = () => show(true);
  return box;
}
