// Tile Servers under Visuals > Maps, for administrators: where the maps get their pictures from (api\tileservers.rs). An entry is a raster
// address (with {z}/{x}/{y}) or a vector style; one is active, and a light entry may have a dark one for the dark theme. The service
// calls the addresses, never the browser. The key of an entry is written here and never read back: the page only learns that there
// is one. A geographic map draws from the active entry (geomap.js); a preset only fills the form, nothing is called by it.
import { h, fill, icon, toast, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { onReset } from './state.js';
import { confirmDialog, formDialog, said, tag, tags } from './ui.js';

let list = null;
let error = '';
let asked = 0;
const listeners = new Set();
onReset(() => { asked++; list = null; error = ''; });
export const whenTileServersChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };
export const tileServers = () => list;
export const tileServersError = () => error;

/** Reads the entries again; the last reading started counts, and what was read stays after a failure. */
export async function loadTileServers() {
  const mine = ++asked;
  try {
    const r = await get('viewitems/tileservers');
    if (mine !== asked) return;
    list = (r.items || []).sort(byNameOf);
    error = '';
  } catch (e) {
    if (mine === asked) error = e.message;
  } finally {
    if (mine === asked) tell();
  }
}

/** What a preset fills in. Nothing is called by choosing one; the provider's terms are the customer's own (see the page Tile servers in the docs). */
const PRESETS = [
  ['', 'Custom'],
  ['osm', 'OpenStreetMap (public server, light use only)'],
  ['self-raster', 'Own server, raster tiles'],
  ['self-vector', 'Own server, vector style'],
];
const PRESET_FILLS = {
  osm: { name: 'OpenStreetMap', kind: 'raster', url: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png', attribution: '© OpenStreetMap contributors' },
  'self-raster': { kind: 'raster', url: '', attribution: '' },
  'self-vector': { kind: 'vector', url: '', attribution: '' },
};

const KIND = { raster: 'Raster address', vector: 'Vector style' };

/** The host of an address for the list: never the whole address, which may be long and names a path of the provider. */
const hostOf = (raw) => { try { return new URL(String(raw).replace(/\{[^}]*\}/g, 'x')).host; } catch { return ''; } };

// ---------- the dialog of one entry

/** Adds an entry (`t` null) or changes one. Resolves when the dialog is over. */
export function tileServerDialog(t = null) {
  const others = (list || []).filter((o) => o.id !== t?.id);
  const field = (label, value, props = {}) => h('ak-field', { label, value: value || '', ...props });
  const name = field('Name', t?.name, { maxlength: '256' });
  const kind = h('ak-seg', { label: 'Kind', value: t?.kind || 'raster' }, h('option', { value: 'raster' }, KIND.raster), h('option', { value: 'vector' }, KIND.vector));
  const url = field('Tile address', t?.url, { placeholder: 'https://tiles.example/{z}/{x}/{y}.png' });
  const style = field('Style address', t?.styleUrl, { placeholder: 'https://tiles.example/style.json' });
  const glyphs = field('Glyphs address', t?.glyphsUrl, { placeholder: 'https://tiles.example/fonts/{fontstack}/{range}.pbf' });
  const sprite = field('Sprite address', t?.spriteUrl, { placeholder: 'https://tiles.example/sprites/sprite' });
  const vector = h('div', { class: 'dash-col dash-gap' }, style, glyphs, sprite);
  const attribution = field('Attribution', t?.attribution, { maxlength: '300', placeholder: '© The map provider' });
  // The key goes out and never comes back: this field is empty whenever the dialog opens.
  const key = h('ak-field', { label: 'Key', type: 'password', value: '', placeholder: t?.keySet ? 'Key set. Type a new one to replace it.' : 'Write {key} in an address where the provider wants it', autocomplete: 'off' });
  const clear = t?.keySet ? h('ak-switch', {}, 'Remove the key') : null;
  const dark = h('ak-select', { label: 'Dark theme uses', value: t?.dark || '' }, h('option', { value: '' }, 'The same entry'),
    others.filter((o) => !o.dark && !(list || []).some((x) => x.dark === o.id) || o.id === t?.dark).map((o) => h('option', { value: o.id }, o.name)));
  const untrusted = h('ak-switch', { checked: t?.allowUntrusted || null }, 'Allow untrusted certificate');
  const geocoder = field('Search address (geocoder)', t?.geocoder, { placeholder: 'https://geocoder.example/search?q={q}' });
  const active = h('ak-switch', { checked: t ? (t.active || null) : (!(list || []).some((o) => o.active) || null) }, 'Active: the maps draw from this entry');
  const showKind = () => { vector.hidden = kind.value !== 'vector'; };
  // Presets are for a new entry: they set the form and nothing else.
  const preset = t ? null : h('ak-select', { label: 'Start from', value: '' }, PRESETS.map(([v, text]) => h('option', { value: v }, text)));
  // The tile servers the Smart Client profiles name come when they are read; without them the list is as it was.
  const fills = { ...PRESET_FILLS };
  if (preset) {
    get('viewitems/smartmap/servers').then((r) => {
      const found = (r.items || []).map((s, i) => {
        const of = s.profiles.filter(Boolean).join(', ') || 'Smart Client';
        fills[`profile-${i}`] = { name: `Smart Client: ${of}`.slice(0, 256), kind: 'raster', url: s.url, attribution: '© OpenStreetMap contributors' };
        return { value: `profile-${i}`, label: `Smart Client profile ${of}: ${hostOf(s.url)}` };
      });
      if (found.length) preset.options = [...PRESETS.map(([value, label]) => ({ value, label })), ...found];
    }, () => { /* Milestone did not say: the other starts are there */ });
  }
  preset?.addEventListener('change', () => {
    const fill = fills[preset.value];
    if (!fill) return;
    for (const [field, value] of [[name, fill.name], [url, fill.url], [attribution, fill.attribution]]) if (value !== undefined && (value || !field.value)) field.value = value;
    kind.value = fill.kind;
    showKind();
  });
  kind.addEventListener('change', showKind);
  showKind();
  return formDialog({
    title: t ? `Tile server “${t.name}”` : 'New tile server', wide: true,
    body: [h('div', { class: 'dash-col dash-gap' }, preset, name, kind, url, vector, attribution, untrusted, key, clear, dark, geocoder, active,
      h('div', { class: 'mp-note' }, 'The service calls these addresses; the browser never does. Where an address has {key}, the service writes the key there. In the search address {q} is the text to look for. PMTiles files are not supported.'))],
    ready: () => setTimeout(() => name.focus?.(), 60),
    primary: { label: t ? 'Save' : 'Add', run: async () => {
      const body = { name: String(name.value || '').trim(), kind: kind.value, url: String(url.value || '').trim(), attribution: String(attribution.value || '').trim(), dark: dark.value || '', geocoder: String(geocoder.value || '').trim(), active: !!active.checked, allowUntrusted: !!untrusted.checked,
        styleUrl: kind.value === 'vector' ? String(style.value || '').trim() : '', glyphsUrl: kind.value === 'vector' ? String(glyphs.value || '').trim() : '', spriteUrl: kind.value === 'vector' ? String(sprite.value || '').trim() : '' };
      if (key.value) body.key = String(key.value);
      if (clear?.checked) body.clearKey = true;
      if (t) await put(`viewitems/tileservers/${t.id}`, { ...body, modified: t.modified }); else await post('viewitems/tileservers', body);
      await loadTileServers();
    } },
  });
}
export const newTileServer = () => tileServerDialog(null);

async function removeEntry(t) {
  const done = await confirmDialog('Its key is deleted with it. Maps that draw from it show no map until another entry is active.', { title: `Delete “${t.name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`viewitems/tileservers/${t.id}`); await loadTileServers(); } });
  if (done) toast(`Deleted “${t.name}”`, { kind: 'ok' });
}

// ---------- the page

/** The page of the node Tile Servers: the entries, who is active, and the way to add one. */
export function tileServersPage(main, { chrome }) {
  chrome({ title: 'Tile Servers', icon: 'tiles', actions: [h('button', { class: 'pill primary', type: 'button', onclick: newTileServer }, 'New tile server')] });
  const box = h('div', { class: 'mp-tile' });
  const entry = (t) => {
    const on = h('ak-switch', { checked: t.active || null, 'aria-label': `${t.name}: active` });
    on.addEventListener('change', async () => {
      try { await put(`viewitems/tileservers/${t.id}`, { active: !!on.checked, modified: t.modified }); } catch (e) { toast(e.message, { kind: 'bad' }); }
      loadTileServers();
    });
    const darkOf = t.dark ? list.find((o) => o.id === t.dark) : null;
    return h('div', { class: 'row' },
      icon('tiles', 'go'),
      h('span', { class: 'grow' }, h('span', { class: 'title' }, t.name), h('span', { class: 'sub' }, [KIND[t.kind] || t.kind, hostOf(t.url), darkOf ? `dark: ${darkOf.name}` : ''].filter(Boolean).join(' · '))),
      tags(...[t.allowUntrusted ? tag('warn', 'Untrusted certificate allowed') : null, t.keySet ? tag('lock', 'Key set') : null, t.geocoder ? tag('search', 'Search') : null].filter(Boolean)),
      on,
      h('button', { class: 'pill small', type: 'button', onclick: () => tileServerDialog(t) }, 'Edit'),
      h('button', { class: 'pill small', type: 'button', 'aria-label': `Delete ${t.name}`, onclick: () => removeEntry(t) }, icon('trash')));
  };
  const paint = () => {
    if (!list) return fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    return fill(box,
      h('div', { class: 'ov-calm' }, icon('info', 'ov-i is-idle'), 'The service calls these addresses, never the browser. With one entry set it is used for both themes; with a light and a dark entry the map follows the theme. The service stores no tiles.'),
      list.length ? h('div', { class: 'group' }, list.map(entry)) : h('ak-empty', { heading: 'No tile server set. Add one to draw a map.' }),
      list.length && !list.some((t) => t.active) ? h('div', { class: 'mp-note' }, said('warn', 'No entry is active.', 'warn')) : null);
  };
  const off = whenTileServersChange(paint);
  fill(main, box);
  paint();
  loadTileServers();
  return { update: () => true, stop: off };
}
