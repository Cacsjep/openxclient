// Tile Servers under Visuals > Maps, for administrators: where the maps get their pictures from (api\tileservers.rs). An entry is a raster
// address (with {z}/{x}/{y}) or a vector style; one is active, the base map everybody starts with, and those users may choose are the others. The service
// calls the addresses, never the browser. The key of an entry is written here and never read back: the page only learns that there
// is one. The first entry, Local, is the service itself: it serves one MBTiles file that is uploaded here (api\localtiles.rs); it has no
// address and no Edit, and cannot be deleted. Behind a switch its file is also read by Milestone's Smart Client, at an address with a key
// (api\smarttiles.rs). The search address of an entry (`geocoder`) has no field: the service can do it, the product does
// not offer it yet. A geographic map draws from the entry its user chose (geomap.js). A new entry is made in a wizard, which has the service
// test it.
import { h, fill, icon, toast, byNameOf, bytes, copyText } from './util.js';
import { get, post, put, del } from './api.js';
import { onReset } from './state.js';
import { confirmDialog, formDialog, keepFocus, loading, said, tag, tags, unfilled, uploadDialog } from './ui.js';
import { wizard } from './fields.js';

let list = null;
let local = null; // what the service says of the Local file: { entry, file, maxGb, freeBytes, external }
let error = '';
let asked = 0;
const listeners = new Set();
onReset(() => { asked++; list = null; local = null; error = ''; });
export const whenTileServersChange = (fn) => { listeners.add(fn); return () => listeners.delete(fn); };
const tell = () => { for (const fn of [...listeners]) fn(); };
export const tileServers = () => list;
export const tileServersError = () => error;

/** Reads the entries again; the last reading started counts, and what was read stays after a failure. */
export async function loadTileServers() {
  const mine = ++asked;
  try {
    const [r, own] = await Promise.all([get('viewitems/tileservers'), get('viewitems/tileservers/local')]);
    if (mine !== asked) return;
    local = own;
    list = (r.items || []).sort((a, b) => !!b.local - !!a.local || byNameOf(a, b));
    error = '';
  } catch (e) {
    if (mine === asked) error = e.message;
  } finally {
    if (mine === asked) tell();
  }
}

/** Shows what a change of the Local file answered, without reading again. */
function take(answer) {
  if (!list) return; // signed out meanwhile
  asked++; // a reading started before the change is older than this
  local = answer;
  list = list.map((t) => (t.local ? answer.entry : t));
  error = '';
  tell();
}

const KIND = { raster: 'Raster address', vector: 'Vector style' };

/** The host of an address for the list: never the whole address, which may be long and names a path of the provider. */
const hostOf = (raw) => { try { return new URL(String(raw).replace(/\{[^}]*\}/g, 'x')).host; } catch { return ''; } };

// ---------- the fields of an entry, one set for the wizard and the dialog

const asksKey = (...fields) => fields.some((f) => String(f.value || '').includes('{key}'));

function fieldsOf(t = null) {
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
    key: unfilled(h('ak-field', { label: 'Key', type: 'password', value: '', placeholder: t?.keySet ? 'Key set. Type a new one to replace it.' : '', hint: 'Sent where an address has {key}.' })),
    untrusted: h('ak-switch', { checked: t?.allowUntrusted || null }, 'Allow untrusted certificate'),
    offered: h('ak-switch', { checked: t ? (t.offered || null) : true }, 'Users can choose it as base map'),
    active: h('ak-switch', { checked: t ? (t.active || null) : (!(list || []).some((o) => o.active) || null) }, 'Active: the base map everybody starts with'),
  };
  return f;
}

const textOf = (f) => String(f.value || '').trim();

/** What the server is asked with; the rest of an entry (`restOf`) says how it is used. */
function serverOf(f) {
  const vector = f.kind.value === 'vector';
  return { kind: f.kind.value, url: textOf(f.url), styleUrl: vector ? textOf(f.style) : '', glyphsUrl: vector ? textOf(f.glyphs) : '', spriteUrl: vector ? textOf(f.sprite) : '', allowUntrusted: !!f.untrusted.checked };
}
const restOf = (f) => ({ name: textOf(f.name), attribution: textOf(f.attribution), offered: !!f.offered.checked, active: !!f.active.checked });

// ---------- the dialog of an entry there is

export function tileServerDialog(t) {
  const f = fieldsOf(t);
  const vector = h('div', { class: 'wiz-part' }, f.style, f.glyphs, f.sprite);
  const clear = t.keySet ? h('ak-switch', {}, 'Remove the key') : null;
  const showKind = () => { vector.hidden = f.kind.value !== 'vector'; };
  f.kind.addEventListener('change', showKind);
  showKind();
  return formDialog({
    title: `Tile server “${t.name}”`, wide: true,
    body: [h('div', { class: 'wiz-part' }, f.name, f.kind, f.url, vector, f.attribution, f.untrusted, f.key, clear, f.offered, f.active)],
    ready: () => setTimeout(() => f.name.focus?.(), 60),
    primary: { label: 'Save', run: async () => {
      const body = { ...serverOf(f), ...restOf(f), modified: t.modified };
      if (f.key.value) body.key = String(f.key.value);
      if (clear?.checked) body.clearKey = true;
      await put(`viewitems/tileservers/${t.id}`, body);
      await loadTileServers();
    } },
  });
}

// ---------- the wizard of a new entry: Source, Address, Test, Entry

/** An entry for a style of OpenFreeMap. Its tiles are named by date, and one that is not there leads to the newest: "latest" stays right. */
const openFreeMap = (style) => ({
  ready: true, kind: 'vector', url: 'https://tiles.openfreemap.org/planet/latest/{z}/{x}/{y}.pbf', style: `https://tiles.openfreemap.org/styles/${style}`,
  glyphs: 'https://tiles.openfreemap.org/fonts/{fontstack}/{range}.pbf', sprite: 'https://tiles.openfreemap.org/sprites/ofm_f384/ofm',
  attribution: 'OpenFreeMap © OpenMapTiles Data from OpenStreetMap',
});

/** Where a map may come from; one that is `ready` needs nothing typed, so the step Address is left out. Nothing is called by choosing one; the provider's terms are the customer's own (see the page Tile servers in the docs). */
const SOURCES = {
  osm: { label: 'OpenStreetMap (public server, light use only)', name: 'OpenStreetMap', ready: true, kind: 'raster', url: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png', attribution: '© OpenStreetMap contributors' },
  dark: { label: 'OpenFreeMap, dark (public server, free)', name: 'Dark', ...openFreeMap('dark') },
  streets: { label: 'OpenFreeMap, streets (public server, free)', name: 'Streets', ...openFreeMap('liberty') },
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
    const more = h('div', { class: 'wiz-part' }); // the button stands here only while it is wanted: what is hidden takes no focus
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
      fill(out, h('div', { class: 'group' }, parts.map((p) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, PART[p.part] || p.part), said(p.ok ? 'done' : 'warn', p.text, p.ok ? 'on' : 'bad', 'grow wraps')))), tile?.picture ? picture : null);
      fill(more, passed ? null : retry);
      again();
    };
    run();
    return [out, more];
  };

  const entry = h('div', { class: 'wiz-part' }, f.name, f.attribution, f.offered, f.active);

  const made = await wizard({ title: 'New tile server', steps: [
    { title: 'Source', build: () => choice, leave: async () => {
      if (source === choice.value) return;
      source = choice.value;
      const s = sources[source];
      for (const [field, value] of [[f.name, s.name], [f.url, s.url], [f.attribution, s.attribution], [f.style, s.style], [f.glyphs, s.glyphs], [f.sprite, s.sprite], [f.key]]) field.value = value || '';
      f.kind.value = s.kind;
      f.untrusted.checked = wants.checked = false;
    } },
    { title: 'Address', skip: () => !!sources[choice.value].ready, build: () => { address.append(f.key); showAddress(); return address; }, leave: async () => {
      if (!textOf(f.url)) throw new Error('The tile address is empty.');
      if (f.kind.value === 'vector' && !textOf(f.style)) throw new Error('The style address is empty.');
      if (asksKey(...called()) && !f.key.value) throw new Error('An address has {key}, and the key is empty.');
      if (wants.checked && f.key.value && !asksKey(...called())) throw new Error('Write {key} into the address where the server wants the key.');
    } },
    { title: 'Test', build: testStep, ready: () => passed },
    { title: 'Entry', build: () => entry },
  ], finish: { label: 'Add', run: async () => {
    const body = { ...serverOf(f), ...restOf(f), ...keyFor(...called()) };
    await post('viewitems/tileservers', body);
    await loadTileServers();
    return body;
  } } });
  if (made) toast(`Added “${made.name}”`, { kind: 'ok' });
}

async function removeEntry(t) {
  const done = await confirmDialog(`Its key is deleted with it. ${t.active ? 'No map is drawn until another entry is active.' : 'Who chose it as base map sees the active one again.'}`, { title: `Delete “${t.name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`viewitems/tileservers/${t.id}`); await loadTileServers(); } });
  if (done) toast(`Deleted “${t.name}”`, { kind: 'ok' });
}

// ---------- the Local file

const LOCAL = 'viewitems/tileservers/local';

/** "Vector · Austria · zoom 0 to 12 · 111 MB"; the name is the uploaded file's own. */
const fileWords = (f) => [f.kind === 'vector' ? 'Vector' : 'Raster', f.name, `zoom ${f.minZoom} to ${f.maxZoom}`, bytes(f.bytes)].filter(Boolean).join(' · ');

/** Sends the file; `end` cancels it, as Cancel and leaving the page do. */
async function uploadFile(file, end, shows) {
  try {
    const answer = await uploadDialog({ title: 'Uploading the map file', path: `${LOCAL}/file`, file, end, checking: 'Checking the file…' });
    take(answer);
    if (shows()) toast('Map file uploaded', { kind: 'ok' });
  } catch (e) {
    if (!end.signal.aborted) toast(e.message, { kind: 'bad' });
    if (shows()) loadTileServers();
  }
}

async function sizeLimit() {
  const gb = h('ak-number', { label: 'Largest map file', value: local.maxGb, min: 1, max: 1000, step: 1, unit: 'GB' });
  // `enter: false`: the number is taken when the field is left, which Enter does not do.
  const saved = await formDialog({ title: 'Size limit', enter: false, body: [gb, h('p', { class: 'mp-note' }, `Free on the disk: ${bytes(local.freeBytes)}`)],
    primary: { label: 'Save', run: async () => take(await put(`${LOCAL}/limit`, { maxGb: gb.value })) } });
  if (saved === 'saved') toast('Size limit saved', { kind: 'ok' });
  return saved === 'saved';
}

/** The address Smart Client is given: our own, with the key of the switch. The look is that of a vector file. */
async function smartClient() {
  const under = h('div', { class: 'wiz-part' });
  let look = 'light';
  const ask = async (body) => take(await put(`${LOCAL}/external`, body));
  const on = h('ak-switch', { checked: local.external?.on || null }, 'Allow use in Smart Client');
  const paint = () => {
    if (!local?.external?.on) return fill(under);
    const address = () => `${location.origin}/api/tiles/${local?.external?.key}/${look}/`;
    const field = h('ak-field', { label: 'Address', value: address(), readonly: true, hint: `Enter it in Management Client under Smart Client Profiles > Smart map > OpenStreetMap server. Whoever has the address can load the map.${location.protocol === 'https:' ? ' The computer of the Smart Client must trust the certificate of OpenXClient.' : ''}` });
    let seg = null;
    if (local.file?.kind === 'vector') {
      seg = h('ak-seg', { label: 'Look', value: look }, h('option', { value: 'light' }, 'Light'), h('option', { value: 'dark' }, 'Dark'));
      seg.addEventListener('change', () => { look = seg.value; field.value = address(); });
    }
    const renew = async () => {
      if (await confirmDialog('The address in use stops working.', { title: 'New address?', ok: 'New address', danger: true, run: () => ask({ newKey: true }) })) field.value = address();
    };
    return fill(under, seg, field, h('div', {},
      navigator.clipboard ? h('button', { class: 'pill small', type: 'button', onclick: () => copyText(address()) }, 'Copy') : null, ' ',
      h('button', { class: 'pill small', type: 'button', onclick: renew }, 'New address…')));
  };
  on.addEventListener('change', async () => {
    on.disabled = true;
    try { await ask({ on: !!on.checked }); } catch (e) { toast(e.message, { kind: 'bad' }); }
    on.checked = !!local?.external?.on;
    on.disabled = false;
    paint();
  });
  paint();
  // Everything is saved at once: the one button closes.
  await formDialog({ title: 'Use in Smart Client', wide: true, cancel: null, body: [h('div', { class: 'wiz-part' }, on, under)], primary: { label: 'Close', run: () => {} } });
}

async function deleteFile(t) {
  const gone = 'The file is deleted from the computer of the service.';
  const lost = t.active ? 'Local is the base map of all geographic maps. They show no background until a file is uploaded again.'
    : t.offered ? 'Users who chose Local as their base map get the active one instead.'
      : '';
  // A file that cannot be read gives no map that could be lost: that it is deleted is said first.
  const asked = local.file ? lost || gone : [gone, lost].filter(Boolean).join(' ');
  const done = await confirmDialog(asked, { title: 'Delete the map file?', ok: 'Delete file', danger: true, run: async () => take(await del(`${LOCAL}/file`)) });
  if (done) toast('Map file deleted', { kind: 'ok' });
  return done;
}

// ---------- the page

/** The page of the node Tile Servers: the entries, who is active, and the way to add one. */
export function tileServersPage(main, { chrome }) {
  chrome({ title: 'Tile Servers', icon: 'tiles', actions: [h('button', { class: 'pill primary', type: 'button', onclick: newTileServer }, 'New tile server')] });
  const box = h('div', { class: 'mp-tile' });
  let sending = null; // ends the upload that runs
  // Every painting makes the rows anew: the focus goes back to the control with the same `data-at`.
  const control = (at) => (at ? box.querySelector(`[data-at="${CSS.escape(at)}"]`) : null);
  const back = (at) => { const el = control(at); if (el) keepFocus(el); };
  const change = async (t, patch) => {
    try { await put(`viewitems/tileservers/${t.id}`, { ...patch, modified: t.modified }); } catch (e) { toast(e.message, { kind: 'bad' }); }
    loadTileServers();
  };
  const upload = async (t, file) => {
    if (file.size > local.maxGb * 1024 ** 3) return toast(`This file has ${bytes(file.size)}; the limit is ${local.maxGb} GB. Change the size limit first.`, { kind: 'bad' });
    sending = new AbortController();
    await uploadFile(file, sending, () => box.isConnected);
    sending = null;
    return back(`${t.id}:upload`);
  };
  const choose = (t) => {
    const input = h('input', { type: 'file', accept: '.mbtiles' });
    input.addEventListener('change', () => { const file = input.files[0]; if (file && box.isConnected && !sending) upload(t, file); });
    input.click();
  };
  const button = (t, at, label, run, cls = '') => h('button', { class: `pill small ${cls}`, type: 'button', dataset: { at: `${t.id}:${at}` }, onclick: run }, label);
  const entry = (t) => {
    const file = t.local ? local?.file : null;
    const unread = !!t.local && !file && !!t.fileSet; // the file is on the disk and cannot be read
    // Such a file can still be switched off, never on.
    const on = h('ak-switch', { checked: t.active || null, disabled: !!t.local && !file && !(unread && t.active), label: `${t.name}: active`, 'data-tip': 'Active: the base map everybody starts with', dataset: { at: `${t.id}:on` } });
    on.addEventListener('change', () => change(t, { active: !!on.checked }));
    // Local has no Edit: whether users can choose it is set by a switch in its row. The other rows only report it, with a tag.
    const offer = file || (unread && t.offered) ? h('ak-switch', { class: 'ts-offer', checked: t.offered || null, 'data-tip': 'Users can choose it as base map', dataset: { at: `${t.id}:offered` } }, 'Users can choose it') : null;
    offer?.addEventListener('change', () => change(t, { offered: !!offer.checked }));
    const words = t.local ? (file ? fileWords(file) : 'No map file yet') : [KIND[t.kind] || t.kind, hostOf(t.url)].filter(Boolean).join(' · ');
    return h('div', { class: 'row' },
      icon(t.local ? 'server' : 'tiles', 'go'),
      h('span', { class: 'grow' }, h('span', { class: 'title' }, t.name), unread ? h('span', { class: 'sub bad' }, 'The map file cannot be read') : h('span', { class: 'sub' }, words)),
      t.local && local?.external?.on ? tags(tag('link', 'Smart Client')) : null,
      t.local ? offer : tags(...[t.allowUntrusted ? tag('warn', 'Untrusted certificate allowed') : null, t.keySet ? tag('lock', 'Key set') : null, t.offered ? tag('user', 'Users can choose it') : null].filter(Boolean)),
      on,
      t.local ? [
        // A file that cannot be read cannot be switched on; it can still be switched off.
        file || (unread && local?.external?.on) ? button(t, 'smart', 'Smart Client…', async () => { await smartClient(); back(`${t.id}:smart`); }) : null,
        button(t, 'limit', 'Size limit…', async () => { if (await sizeLimit()) back(`${t.id}:limit`); }),
        button(t, 'upload', file || unread ? 'Replace…' : 'Upload…', () => choose(t)),
        file || unread ? button(t, 'delete', 'Delete file…', async () => { if (await deleteFile(t)) back(`${t.id}:upload`); }, 'danger') : null,
      ] : [
        button(t, 'edit', 'Edit', () => tileServerDialog(t)),
        h('button', { class: 'pill small danger', type: 'button', 'aria-label': `Delete ${t.name}`, 'data-tip': 'Delete', onclick: () => removeEntry(t) }, icon('trash')),
      ]);
  };
  const paint = () => {
    if (!list) return fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    const had = box.contains(document.activeElement) ? document.activeElement.closest('[data-at]')?.dataset.at : null;
    fill(box,
      h('div', { class: 'group' }, list.map(entry)),
      list.some((t) => t.active) ? null : h('div', { class: 'mp-note' }, said('warn', 'No entry is active: geographic maps have no ground.', 'warn')));
    return control(had)?.focus();
  };
  const off = whenTileServersChange(paint);
  fill(main, box);
  paint();
  loadTileServers();
  // An upload counts as unsaved: Back, and closing the tab, ask before they end it.
  return { update: () => true, dirty: () => !!sending, stop: () => { off(); sending?.abort(); } };
}
