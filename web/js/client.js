// What this browser shows and how: the theme of the page and how the cells of the Viewing mode look.
// Kept in the browser, for whoever signs in at it, and changed from the "Client Settings" button in the corner.
//
//   client.stats | name | dots | fit | sound | adaptive | boxes | searchBoxes | hideOffline     how it is now
//   client.keys                          the key that opens the smart bar ("Ctrl+K"), comboOf(event) writes a key press the same way
//   theme() / setTheme(value)            the theme of the page
//   onClient(fn)                         told after a change; answers how to end that
//   setClient(key, value)                a change from elsewhere (the smart bar), as the dialog makes it
//   openSettings({ install })            opens the settings as a dialog
//   closeSettings()
import { h, toast, keep, kept } from './util.js';
import { chime } from './chime.js';

const KEY = 'oxc.client';
const THEME = 'oxc.theme'; // read by web\theme.js before the page is drawn
const VALUES = { stats: [false, true], name: ['always', 'hover'], dots: [false, true], fit: ['keep', 'fill'], sound: [false, true], adaptive: [true, false], boxes: [false, true], searchBoxes: [true, false], hideOffline: [false, true] }; // the first is the default

const KEYS = 'Ctrl+K'; // the smart bar's key unless another was chosen

export const client = { ...Object.fromEntries(Object.entries(VALUES).map(([k, v]) => [k, v[0]])), keys: KEYS };

// ---------- a key and its modifiers, written as a person reads it: "Ctrl+Shift+K"

const MAC = /^Mac/.test(navigator.platform || '');
const MODS = ['Control', 'Alt', 'Shift', 'Meta', 'AltGraph', 'OS', 'Hyper', 'Super'];
/** The key of a press as it is written, or '' while only modifiers are held. */
export function comboOf(e) {
  if (MODS.includes(e.key)) return '';
  const code = e.code || '';
  const key = /^Key[A-Z]$/.test(code) ? code.slice(3) : /^Digit\d$/.test(code) ? code.slice(5) : /^F\d{1,2}$/.test(code) ? code
    : code === 'Space' ? 'Space' : e.key?.length === 1 ? e.key.toUpperCase() : e.key || code;
  return [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && (MAC ? 'Cmd' : 'Win'), key].filter(Boolean).join('+');
}
// What the page itself, the browser or a text field needs: never the smart bar's key.
const PAGE_KEYS = new Set(['Escape', 'Tab', 'Enter', 'Space', 'Delete', 'Backspace', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown', 'F2', 'F5']);
const BROWSER = new Set(['W', 'T', 'N', 'F11', 'F12']);
const EDITING = new Set(['A', 'C', 'V', 'X', 'Y', 'Z']);
/** Why a key cannot open the smart bar, or ''. */
function refused(combo) {
  const parts = combo.split('+');
  const key = parts.pop();
  const held = new Set(parts);
  const mod = held.has('Ctrl') || held.has('Alt') || held.has('Win') || held.has('Cmd');
  if (!key) return 'Press a key.';
  if (PAGE_KEYS.has(key) || ((held.has('Ctrl') || held.has('Cmd')) && key === 'F')) return `${combo} is used by the page. Choose another key.`;
  if (BROWSER.has(key) && (mod || key.startsWith('F'))) return `${combo} is kept by the browser. Choose another key.`;
  // Alt with a digit chooses a tab of the Viewing mode and a chip of the smart bar (AltGr is Ctrl+Alt and is left).
  if (held.has('Alt') && !held.has('Ctrl') && !held.has('Cmd') && /^\d$/.test(key)) return `${combo} chooses a tab or a chip of the smart bar. Choose another key.`;
  if (combo === 'Alt+A') return 'Alt+A opens the alarms of the Viewing mode. Choose another key.';
  if ((held.has('Ctrl') || held.has('Cmd')) && !held.has('Alt') && EDITING.has(key)) return `${combo} is used to edit text. Choose another key.`;
  if (!mod && !/^F\d{1,2}$/.test(key)) return 'The key needs Ctrl, Alt or the Windows key with it, or is one of F1 to F12.';
  return '';
}

try {
  const had = JSON.parse(kept(KEY) || '{}');
  for (const [k, v] of Object.entries(VALUES)) if (v.includes(had?.[k])) client[k] = had[k];
  if (typeof had?.keys === 'string' && !refused(had.keys)) client.keys = had.keys;
} catch { /* nothing that can be read */ }

const told = new Set();
export function onClient(fn) { told.add(fn); return () => told.delete(fn); }
function change(key, value) {
  if (key === 'keys' ? refused(value) : !VALUES[key].includes(value)) return;
  if (client[key] === value) return;
  client[key] = value;
  keep(KEY, JSON.stringify(client));
  for (const fn of told) fn(key);
}

/** A setting changed from outside the dialog; the sound is heard once when it is switched on, as in the dialog. */
export function setClient(key, value) {
  change(key, value);
  if (key === 'sound' && value) chime();
}

export const theme = () => (document.documentElement.dataset.theme === 'light' ? 'light' : 'dark');
export function setTheme(value) {
  if (value === 'light') document.documentElement.dataset.theme = 'light'; else delete document.documentElement.dataset.theme;
  keep(THEME, value);
}

let dialog = null;
export const closeSettings = () => dialog?.close();
/**
 * The settings act at once, so the dialog has no button to save. They are opened from the Viewing mode; what is only of the
 * Viewing mode has its own heading. `install` is given while the browser offers the page as an app.
 */
export function openSettings({ install = null } = {}) {
  if (dialog) return;
  const oneOf = (label, value, options, set) => {
    const seg = h('ak-seg', { value, label }, options.map(([v, text]) => h('option', { value: v }, text)));
    seg.addEventListener('change', (e) => { if (e.target === seg) set(e.detail); });
    return h('div', { class: 'cl-row' }, h('span', {}, label), seg);
  };
  const onOff = (label, key) => {
    const sw = h('ak-switch', { checked: client[key] || null, 'aria-label': label });
    sw.addEventListener('change', () => { change(key, !!sw.checked); if (key === 'sound' && sw.checked) chime(); }); // heard once when it is switched on
    return h('div', { class: 'cl-row' }, h('span', {}, label), sw);
  };
  // The smart bar's key: a press of the button listens for the next key, Escape or leaving it keeps the one there was.
  const keys = h('button', { class: 'pill cl-keys', type: 'button', 'aria-label': `Key of the smart bar: ${client.keys}` }, client.keys);
  const listen = (on) => { keys.toggleAttribute('data-recording', on); keys.textContent = on ? 'Press a key' : client.keys; keys.setAttribute('aria-label', `Key of the smart bar: ${client.keys}`); };
  keys.addEventListener('click', () => listen(!keys.hasAttribute('data-recording')));
  keys.addEventListener('blur', () => listen(false));
  keys.addEventListener('keydown', (e) => {
    if (!keys.hasAttribute('data-recording')) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape' && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) { listen(false); return; }
    const combo = comboOf(e);
    if (!combo) return; // only modifiers so far
    const why = refused(combo);
    if (why) { toast(why, { kind: 'bad' }); return; }
    change('keys', combo);
    listen(false);
  });
  const app = install && h('div', { class: 'cl-row' }, h('span', {}, 'Install as app'), h('button', { class: 'pill', type: 'button', onclick: async () => { app.remove(); await install(); } }, 'Install'));
  const d = h('ak-dialog', { label: 'Client Settings', class: 'client' },
    oneOf('Theme', theme(), [['dark', 'Dark'], ['light', 'Light']], setTheme),
    h('div', { class: 'cl-row' }, h('span', {}, 'Smart bar'), keys),
    app,
    h('div', { class: 'cap' }, 'Viewing'),
    onOff('Hide offline cameras in the Live tree', 'hideOffline'),
    oneOf('Camera name', client.name, [['always', 'Always'], ['hover', 'On hover']], (v) => change('name', v)),
    oneOf('Picture', client.fit, [['keep', 'Keep aspect ratio'], ['fill', 'Fill the pane']], (v) => change('fit', v)),
    onOff('Recording and motion dots', 'dots'),
    onOff('Adaptive streaming', 'adaptive'),
    onOff('Stream statistics', 'stats'),
    onOff('Bounding boxes in the Archive', 'boxes'),
    onOff('Bounding boxes in search results', 'searchBoxes'),
    onOff('Sound for a new alarm', 'sound'));
  d.addEventListener('close', (e) => {
    if (e.target !== d) return;
    dialog = null;
    setTimeout(() => d.remove(), 400);
  });
  dialog = d;
  document.body.append(d);
  d.open();
}
