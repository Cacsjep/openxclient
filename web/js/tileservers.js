// Tile Servers under Visuals > Maps, for administrators: where the maps get their pictures from (api\tileservers.rs). An entry is a raster
// address (with {z}/{x}/{y}) or a vector style; one is active, and a light entry may have a dark one for the dark theme. The service
// calls the addresses, never the browser. The key of an entry is written here and never read back: the page only learns that there
// is one. A geographic map draws from the active entry (geomap.js). A new entry is made in a wizard, which has the service test it.
import { h, fill, icon, toast, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { onReset } from './state.js';
import { confirmDialog, formDialog, loading, said, tag, tags } from './ui.js';
import { wizard } from './fields.js';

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

const KIND = { raster: 'Raster address', vector: 'Vector style' };

/** The host of an address for the list: never the whole address, which may be long and names a path of the provider. */
const hostOf = (raw) => { try { return new URL(String(raw).replace(/\{[^}]*\}/g, 'x')).host; } catch { return ''; } };

// ---------- the fields of an entry, one set for the wizard and the dialog

const asksKey = (...fields) => fields.some((f) => String(f.value || '').includes('{key}'));

function fieldsOf(t = null) {
  const others = (list || []).filter((o) => o.id !== t?.id);
  const field = (label, value, props = {}) => h('ak-field', { label, value: value || '', ...props });
  const f = {
    name: field('Name', t?.name, { maxlength: '256' }),
    kind: h('ak-seg', { label: 'Kind', value: t?.kind || 'raster' }, h('option', { value: 'raster' }, KIND.raster), h('option', { value: 'vector' }, KIND.vector)),
    url: field('Tile address', t?.url, { placeholder: 'https://tiles.example/{z}/{x}/{y}.png', hint: '{z}, {x} and {y} stand for zoom, column and row.' }),
    style: field('Style address', t?.styleUrl, { placeholder: 'https://tiles.example/style.json', hint: 'The JSON file that says how the map is drawn.' }),
    glyphs: field('Glyphs address (optional)', t?.glyphsUrl, { placeholder: 'https://tiles.example/fonts/{fontstack}/{range}.pbf', hint: 'The letters of the names on the map.' }),
    sprite: field('Sprite address (optional)', t?.spriteUrl, { placeholder: 'https://tiles.example/sprites/sprite', hint: 'The symbols of the map, without .json or .png at the end.' }),
    attribution: field('Attribution', t?.attribution, { maxlength: '300', placeholder: '© The map provider' }),
    // The key goes out and never comes back: this field is empty whenever the dialog opens.
    key: h('ak-field', { label: 'Key', type: 'password', value: '', placeholder: t?.keySet ? 'Key set. Type a new one to replace it.' : '', hint: 'Sent where an address has {key}.' }),
    dark: h('ak-select', { label: 'Dark theme uses', value: t?.dark || '' }, h('option', { value: '' }, 'The same entry'),
      others.filter((o) => !o.dark && !(list || []).some((x) => x.dark === o.id) || o.id === t?.dark).map((o) => h('option', { value: o.id }, o.name))),
    untrusted: h('ak-switch', { checked: t?.allowUntrusted || null }, 'Allow untrusted certificate'),
    geocoder: field('Search address (optional)', t?.geocoder, { placeholder: 'https://geocoder.example/search?format=jsonv2&q={q}', hint: '{q} stands for the text to look for.' }),
    active: h('ak-switch', { checked: t ? (t.active || null) : (!(list || []).some((o) => o.active) || null) }, 'Active: the maps draw from this entry'),
    latitude: field('Latitude', '', { placeholder: '48.2082' }),
    longitude: field('Longitude', '', { placeholder: '16.3738' }),
    zoom: h('ak-number', { label: 'Zoom', value: '12', min: '0', max: '22' }),
  };
  // Shown once the server had no tile of the whole world.
  f.place = h('div', { class: 'wiz-part', hidden: true }, h('div', { class: 'cap' }, 'A place the server has a map of'), h('div', { class: 'wiz-three' }, f.latitude, f.longitude, f.zoom));
  return f;
}

const textOf = (f) => String(f.value || '').trim();

/** The place for the test, or nothing while none is named. Nothing of it is kept. */
function placeOf(f) {
  const [latitude, longitude] = [f.latitude, f.longitude].map((x) => textOf(x).replace(',', '.'));
  if (!latitude && !longitude) return null;
  if (!latitude || !longitude || Number.isNaN(Number(latitude)) || Number.isNaN(Number(longitude))) throw new Error('The place needs a latitude and a longitude, as numbers.');
  return { latitude: Number(latitude), longitude: Number(longitude), zoom: f.zoom.value ?? 0 };
}

/** What the server is asked with; the rest of an entry (`restOf`) says how it is used. */
function serverOf(f) {
  const vector = f.kind.value === 'vector';
  return { kind: f.kind.value, url: textOf(f.url), styleUrl: vector ? textOf(f.style) : '', glyphsUrl: vector ? textOf(f.glyphs) : '', spriteUrl: vector ? textOf(f.sprite) : '', allowUntrusted: !!f.untrusted.checked, place: placeOf(f) };
}
const restOf = (f) => ({ name: textOf(f.name), attribution: textOf(f.attribution), dark: f.dark.value || '', geocoder: textOf(f.geocoder), active: !!f.active.checked });

/** Sends an entry; where the server has no tile of the whole world, the fields of a place are shown with the sentence. */
async function send(f, job) {
  try { await job(); } catch (e) { if (e.body?.place) { f.place.hidden = false; f.latitude.focus(); setTimeout(() => f.place.closest('ak-dialog')?.querySelector('.form-error')?.scrollIntoView({ block: 'nearest' }), 0); } throw e; }
  await loadTileServers();
}

// ---------- the dialog of an entry there is

export function tileServerDialog(t) {
  const f = fieldsOf(t);
  const vector = h('div', { class: 'dash-col dash-gap' }, f.style, f.glyphs, f.sprite);
  const clear = t.keySet ? h('ak-switch', {}, 'Remove the key') : null;
  const showKind = () => { vector.hidden = f.kind.value !== 'vector'; };
  f.kind.addEventListener('change', showKind);
  showKind();
  return formDialog({
    title: `Tile server “${t.name}”`, wide: true,
    body: [h('div', { class: 'dash-col dash-gap' }, f.name, f.kind, f.url, vector, f.attribution, f.untrusted, f.key, clear, f.dark, f.geocoder, f.active, f.place)],
    ready: () => setTimeout(() => f.name.focus?.(), 60),
    primary: { label: 'Save', run: () => send(f, () => {
      const body = { ...serverOf(f), ...restOf(f), modified: t.modified };
      if (f.key.value) body.key = String(f.key.value);
      if (clear?.checked) body.clearKey = true;
      return put(`viewitems/tileservers/${t.id}`, body);
    }) },
  });
}

// ---------- the wizard of a new entry: Source, Address, Test, Entry

/** Where a map may come from. Nothing is called by choosing one; the provider's terms are the customer's own (see the page Tile servers in the docs). */
const SOURCES = {
  osm: { label: 'OpenStreetMap (public server, light use only)', name: 'OpenStreetMap', kind: 'raster', url: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png', attribution: '© OpenStreetMap contributors' },
  raster: { label: 'Own server with raster tiles', kind: 'raster' },
  vector: { label: 'Own server with a vector style', kind: 'vector' },
  other: { label: 'Other', kind: 'raster' },
};
const PART = { tile: 'Tile', style: 'Style', sprite: 'Sprite' };

let wizardOn = false; // a second press while the wizard is open opens no second one
export async function newTileServer() {
  if (wizardOn) return;
  wizardOn = true;
  try { await openWizard(); } finally { wizardOn = false; }
}

async function openWizard() {
  const f = fieldsOf();
  const sources = { ...SOURCES };
  let source = ''; // what the fields were filled from: chosen again, what was typed stays
  const choice = h('ak-radio', { label: 'Where the map comes from', value: 'osm' }, Object.entries(sources).map(([value, s]) => h('option', { value }, s.label)));
  // The servers the Smart Client profiles name come when they are read; without them the list is as it was.
  get('viewitems/smartmap/servers').then((r) => {
    const { other, ...first } = SOURCES;
    const found = (r.items || []).map((s, i) => {
      const of = s.profiles.filter(Boolean).join(', ') || 'Smart Client';
      return [`profile-${i}`, { label: `Smart Client profile ${of}: ${hostOf(s.url)}`, name: `Smart Client: ${of}`.slice(0, 256), kind: 'raster', url: s.url, attribution: '© OpenStreetMap contributors' }];
    });
    if (!found.length) return;
    Object.assign(sources, Object.fromEntries(found));
    choice.options = [...Object.entries(first), ...found, ['other', other]].map(([value, s]) => ({ value, label: s.label }));
  }, () => { /* Milestone did not say: the other sources are there */ });

  const vector = h('div', { class: 'wiz-part' }, f.style, f.glyphs, f.sprite);
  const wants = h('ak-switch', {}, 'The server wants a key');
  const address = h('div', { class: 'wiz-part' }, f.kind, f.url, vector, f.untrusted, wants, f.key);
  const called = () => [f.url, ...(f.kind.value === 'vector' ? [f.style, f.glyphs, f.sprite] : [])];
  const showAddress = () => {
    f.kind.hidden = source !== 'other';
    vector.hidden = f.kind.value !== 'vector';
    wants.disabled = asksKey(...called());
    if (wants.disabled) wants.checked = true;
    f.key.hidden = !wants.checked;
  };
  for (const type of ['input', 'change']) address.addEventListener(type, showAddress);
  // The key goes only where an address has a place for it: one typed and then not wanted stays here.
  const keyFor = (...fields) => (f.key.value && asksKey(...fields) ? { key: String(f.key.value) } : {});

  let passed = false;
  let turn = 0;
  const testStep = (again) => {
    const out = h('div', { class: 'wiz-part', role: 'status' });
    const more = h('div', { class: 'wiz-part' }); // the place and the button stand here only while they are wanted: what is hidden takes no focus
    const retry = h('button', { class: 'pill wiz-narrow', type: 'button', onclick: () => run() }, 'Try again');
    const run = async () => {
      const mine = ++turn;
      passed = false;
      retry.remove();
      again();
      fill(out, loading('Asking the server').el);
      let parts;
      try {
        const r = await post('viewitems/tileservers/test', { ...serverOf(f), ...keyFor(...called()) });
        parts = r.parts;
        passed = r.ok;
      } catch (e) { parts = [{ part: 'tile', ok: false, text: e.message }]; passed = false; }
      const tile = parts.find((p) => p.picture);
      const picture = tile ? h('img', { class: 'mp-tried', src: tile.picture, alt: 'The tile of the server' }) : null;
      if (picture) await picture.decode().catch(() => { passed = false; Object.assign(tile, { ok: false, text: 'The browser cannot show the picture the server gave.', picture: null }); });
      if (mine !== turn || !out.isConnected) { if (mine === turn) passed = false; return; }
      if (parts.some((p) => p.place)) f.place.hidden = false;
      fill(out, h('div', { class: 'group' }, parts.map((p) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, PART[p.part] || p.part), said(p.ok ? 'done' : 'warn', p.text, p.ok ? 'on' : 'bad', 'grow wraps')))), tile?.picture ? picture : null);
      fill(more, f.place.hidden ? null : f.place, passed ? null : retry);
      again();
    };
    if (!f.place.hidden) more.append(f.place);
    run();
    return [out, more];
  };

  const entryKey = h('div', { class: 'wiz-part' }); // the key of a search address, where the addresses before it need none
  const entry = h('div', { class: 'wiz-part' }, f.name, f.attribution, f.dark, f.geocoder, entryKey, f.active);
  const showEntry = () => {
    const here = asksKey(f.geocoder) && !asksKey(...called());
    if (here !== entryKey.contains(f.key)) { if (here) { f.key.hidden = false; entryKey.append(f.key); } else address.append(f.key); }
  };
  f.geocoder.addEventListener('input', showEntry);

  const made = await wizard({ title: 'New tile server', steps: [
    { title: 'Source', build: () => choice, leave: async () => {
      if (source === choice.value) return;
      source = choice.value;
      const s = sources[source];
      for (const [field, value] of [[f.name, s.name], [f.url, s.url], [f.attribution, s.attribution], [f.style], [f.glyphs], [f.sprite], [f.key], [f.latitude], [f.longitude]]) field.value = value || '';
      f.kind.value = s.kind;
      f.untrusted.checked = wants.checked = false;
      f.place.hidden = true;
    } },
    { title: 'Address', skip: () => choice.value === 'osm', build: () => { address.append(f.key); showAddress(); return address; }, leave: async () => {
      if (!textOf(f.url)) throw new Error('The tile address is empty.');
      if (f.kind.value === 'vector' && !textOf(f.style)) throw new Error('The style address is empty.');
      if (asksKey(...called()) && !f.key.value) throw new Error('An address has {key}, and the key is empty.');
      if (wants.checked && f.key.value && !asksKey(...called(), f.geocoder)) throw new Error('Write {key} into the address where the server wants the key.');
    } },
    { title: 'Test', build: testStep, ready: () => passed },
    { title: 'Entry', build: () => { showEntry(); return entry; } },
  ], finish: { label: 'Add', run: async () => {
    const body = { ...serverOf(f), ...restOf(f), ...keyFor(...called(), f.geocoder) };
    await send(f, () => post('viewitems/tileservers', body));
    return body;
  } } });
  if (made) toast(`Added “${made.name}”`, { kind: 'ok' });
}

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
