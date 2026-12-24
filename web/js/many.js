// Several cameras set at once (key "many:<ids>"): the property sheet of a camera (device.js) over all of them. A value they share is
// shown, another says "Different"; only what is touched is written, to each camera that does not have it yet, through the
// routes of one camera (so each has its own entries in Activity). The settings of a driver and the streams go by model.
import { h, fill, icon, pool, plural, toast, byName, truth, boolAs } from './util.js';
import { get, put } from './api.js';
import { can, sameId } from './state.js';
import { confirmDialog, progressDialog } from './ui.js';
import { go } from './nav.js';
import { cameraById } from './status.js';
import { MIXED, HIDDEN, LEFT, shown, chosen, rowsOf, section, cards, grouped, groupTables } from './sheet.js';
import { pane, split, bodiesOf, cameraSettings, recordCard, CAMERA_FIELDS, MOTION_FIELDS, CAMERA_GROUPS, CLIENT_FIELDS } from './device.js';
import { streamTable, streamEntries, streamChanges, useWords } from './streams.js';

const TABS = [['settings', 'Settings'], ['record', 'Record'], ['motion', 'Motion'], ['client', 'Client']];
// What belongs to one camera alone is not here: name, address, exclude regions, privacy masks, shortcut, related devices.
// Not here: fetching recordings from the camera, which only some of the chosen cameras may be able to do.
const FIELDS = [...CAMERA_FIELDS.filter(([tab, , key]) => tab === 'Record' && key !== 'edgeStorageEnabled'), ...MOTION_FIELDS.filter(([, , key]) => key !== 'useExcludeRegions'), ...CLIENT_FIELDS.filter(([, , key]) => key === 'multicastEnabled')];
const PART = { Record: 'camera', Motion: 'motionDetections', Client: 'clientSettings' };

export const manyKey = (ids) => `many:${[...new Set(ids)].join(',')}`;

// ---------- one sheet out of several

const number = (x) => { const n = x === undefined || x === null || x === '' ? NaN : Number(String(x).replace(',', '.')); return Number.isFinite(n) ? n : null; };
/** What every one of them takes: the choices all have, the tightest limits. */
function commonDef(defs) {
  const all = defs.filter(Boolean);
  if (!all.length) return undefined;
  const out = { ...all[0], canSet: all.length === defs.length && all.every((d) => d.canSet && d.valueType === all[0].valueType) };
  if (Array.isArray(out.options)) out.options = out.options.filter((o) => all.every((d) => (d.options || []).some((p) => String(p.value) === String(o.value))));
  const [least, most] = ['MinValue', 'MaxValue'].map((k) => all.map((d) => number(d[k])).filter((n) => n !== null));
  if (least.length) out.MinValue = Math.max(...least);
  if (most.length) out.MaxValue = Math.min(...most);
  return out;
}
/** One value of several cameras: `items` are { v, d, name }. */
function leaf(items) {
  const def = commonDef(items.map((i) => i.d));
  const by = new Map();
  for (const i of items) { const key = String(i.v ?? ''); if (!by.has(key)) by.set(key, { value: i.v, names: [] }); by.get(key).names.push(i.name); }
  if (by.size < 2) return [items[0].v, def];
  const values = [...by.values()].sort((a, b) => b.names.length - a.names.length);
  // A document of the driver is no setting, whatever Milestone says of it.
  const xml = values.some((x) => typeof x.value === 'string' && x.value.trim().startsWith('<'));
  return [MIXED, { ...def, canSet: !!def?.canSet && !xml, common: values[0].value, differ: (text, d) => choose(text, values.map((x) => ({ ...x, label: shown(x.value, d) })), d.valueType !== 'bool' && typeof values[0].value !== 'boolean') }];
}
/** The same object of several cameras as one, with its definitions: `items` are { o, d, name }. */
function merged(items) {
  const [out, defs] = [{}, {}];
  for (const k of new Set(items.flatMap((i) => Object.keys(i.o)))) {
    const have = items.filter((i) => i.o[k] !== undefined).map((i) => ({ v: i.o[k], d: i.d?.[k], name: i.name }));
    const one = have[0].v;
    if (HIDDEN.has(k) || k === 'name') { out[k] = one; if (have[0].d) defs[k] = k === 'name' ? { ...have[0].d, canSet: false } : have[0].d; }
    else if (Array.isArray(one)) {
      const lists = have.filter((x) => Array.isArray(x.v));
      const size = Math.max(...lists.map((x) => x.v.length));
      [out[k], defs[k]] = [[], []];
      for (let i = 0; i < size; i++) {
        const here = lists.filter((x) => x.v[i] && typeof x.v[i] === 'object').map((x) => ({ o: x.v[i], d: Array.isArray(x.d) ? x.d[i] || x.d[0] : x.d, name: x.name }));
        if (here.length) [out[k][i], defs[k][i]] = merged(here);
      }
    } else if (one && typeof one === 'object') [out[k], defs[k]] = merged(have.filter((x) => x.v && typeof x.v === 'object').map((x) => ({ o: x.v, d: x.d, name: x.name })));
    else [out[k], defs[k]] = leaf(have);
  }
  return [out, defs];
}
/** A list of one object per camera (a part of the configuration) as one such list with its definitions. */
function part(cams, key, pick = (cfg) => [cfg[key]?.[0], cfg.definitions?.[key]?.[0]]) {
  const items = cams.map((c) => { const [o, d] = pick(c.cfg); return { o, d, name: c.name }; }).filter((i) => i.o && typeof i.o === 'object');
  return items.length ? merged(items) : [null, null];
}

const usedOf = (cfg) => cfg.streams?.[0]?.stream || [];
const settingsAt = (list, ref) => { const at = list.findIndex((s) => sameId(s?.streamReferenceId, ref)); return at < 0 && list.length === 1 ? 0 : at; };
/** The streams and driver settings of the cameras of one model. `refs` are its streams in an order that stays, so that a change keeps its place. */
function modelSheet(m) {
  const { cams, refs } = m;
  for (const c of cams) for (const s of usedOf(c.cfg)) if (!refs.some((r) => sameId(r, s.streamReferenceId))) refs.push(s.streamReferenceId);
  for (const c of cams) for (const s of (c.cfg.settings || []).flatMap((p) => p?.stream || [])) if (s?.streamReferenceId && !refs.some((r) => sameId(r, s.streamReferenceId))) refs.push(s.streamReferenceId);
  const nobody = (ref) => !cams.some((c) => usedOf(c.cfg).some((s) => sameId(s.streamReferenceId, ref)));
  const parts = Math.max(0, ...cams.map((c) => (Array.isArray(c.cfg.settings) ? c.cfg.settings.length : 0)));
  const [settings, settingDefs] = [[], []];
  for (let p = 0; p < parts; p++) {
    // The settings of a stream stand at the place of the stream: of the cameras that use it, of all when none does (it can be added).
    [settings[p], settingDefs[p]] = part(cams, 'settings', (cfg) => {
      const [o, d] = [cfg.settings?.[p], cfg.definitions?.settings?.[p]];
      if (!Array.isArray(o?.stream)) return [o, d];
      const places = refs.map((ref) => (nobody(ref) || usedOf(cfg).some((s) => sameId(s.streamReferenceId, ref)) ? settingsAt(o.stream, ref) : -1));
      return [{ ...o, stream: places.map((i, place) => (i < 0 ? null : { ...o.stream[i], streamReferenceId: refs[place] })) }, { ...d, stream: places.map((i) => (i < 0 ? null : d?.stream?.[i] || d?.stream?.[0])) }];
    });
  }
  // How the streams are used: one list when all have the same, else each kind of it with its cameras.
  const ways = new Map();
  for (const c of cams) {
    const key = JSON.stringify(usedOf(c.cfg).map((s) => [String(s.streamReferenceId).toLowerCase(), s.liveMode, !!s.liveDefault, String(s.recordTo || '').toLowerCase(), !!s.defaultPlayback, !!s.useEdge]).sort());
    if (!ways.has(key)) ways.set(key, { value: usedOf(c.cfg), names: [] });
    ways.get(key).names.push(c.name);
  }
  const first = cams.find((c) => Array.isArray(c.cfg.streams?.[0]?.stream))?.cfg;
  const all = cams.flatMap((c) => usedOf(c.cfg));
  const named = (ref) => { const names = new Set(all.filter((s) => sameId(s.streamReferenceId, ref)).map((s) => s.name)); return names.size === 1 ? [...names][0] : ''; };
  const there = refs.filter((ref) => all.some((s) => sameId(s.streamReferenceId, ref)));
  const stream = (ways.size > 1 ? there.map((ref) => ({ ...all.find((s) => sameId(s.streamReferenceId, ref)), liveMode: MIXED })) : first ? usedOf(first) : []).map((s) => ({ ...s, name: named(s.streamReferenceId) }));
  const defs = cams.map((c) => c.cfg.definitions?.streams?.[0]?.stream?.[0]).filter(Boolean);
  const streamDef = Object.fromEntries(Object.keys(defs[0] || {}).map((k) => [k, commonDef(defs.map((d) => d[k]))]));
  const cfg = { settings, streams: first ? [{ stream }] : null, definitions: { settings: settingDefs, streams: [{ stream: [streamDef] }] } };
  if (ways.size > 1) {
    const list = [...ways.values()].sort((a, b) => b.names.length - a.names.length);
    cfg.uses = { differ: async () => {
      const r = await choose('Streams', list.map((x) => ({ ...x, label: x.value.map((s) => h('span', { class: 'many-line' }, `${s.name || 'Stream'}: ${useWords(cfg, s)}`)) })), false);
      return r && r.value.map((s) => Object.fromEntries(Object.entries(s).filter(([k]) => ['streamReferenceId', 'name', 'liveMode', 'liveDefault', 'recordTo', 'defaultPlayback', 'useEdge'].includes(k)).map(([k, v]) => [k, v ?? ''])));
    } };
  }
  return cfg;
}

/** Who has what: each value with its cameras. Resolves to the pressed one ({ value }), { other: true } for "Another value…", or null. */
function choose(title, rows, other) {
  return new Promise((resolve) => {
    let r = null;
    const take = (x) => { r = x; d.close(); };
    const d = h('ak-dialog', { label: title, class: 'wide' },
      h('div', { class: 'group many-values' }, rows.map((x) => h('button', { class: 'row', type: 'button', onclick: () => take({ value: x.value }) },
        h('span', { class: 'grow' }, h('span', { class: 'title' }, x.label), h('span', { class: 'sub' }, x.names.sort(byName).join(', '))), h('span', { class: 'sec' }, 'Use for all')))),
      other ? h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: () => take({ other: true }) }, 'Another value…') : null,
      h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true }, 'Cancel'));
    d.addEventListener('close', (e) => { if (e.target !== d) return; resolve(r); setTimeout(() => d.remove(), 400); });
    document.body.append(d);
    d.open();
  });
}

// ---------- what a change means for one camera

/** A chosen value the way this camera writes it: "30" stays a text, "True" a text, a number a number. */
function like(own, value, def) {
  if (value === null || value === undefined) return value;
  if (typeof own === 'boolean' || def?.valueType === 'bool' || typeof value === 'boolean') return boolAs(own, truth(value));
  if (typeof own === 'number') return value === '' ? value : Number(value);
  return typeof own === 'string' ? String(value) : value;
}
const at = (o, path) => path.reduce((x, step) => x?.[step], o);

/** The requests for one camera: [[path, body]], nothing for what it has already. */
function requests(c, model, changes) {
  const own = [];
  const out = [];
  for (const ch of changes) {
    const [m, name] = ch.part.includes(':') ? ch.part.split(':') : ['', ch.part];
    if (m && m !== model.key) continue;
    if (name === 'streams') {
      const list = streamsOf(c.cfg, ch.value.streams, ch.original.streams);
      if (list) out.push(['streams', { use: { streams: list, was: usedOf(c.cfg).map((s) => s.streamReferenceId) } }]);
      continue;
    }
    let { path } = ch;
    if (m && path[1] === 'stream') { // the place of the stream on this camera
      const ref = model.refs[path[2]];
      const i = settingsAt(c.cfg.settings?.[path[0]]?.stream || [], ref);
      const uses = changes.find((o) => o.part === `${model.key}:streams`)?.value.streams || usedOf(c.cfg); // also the streams it gets with this save
      if (i < 0 || !uses.some((s) => sameId(s.streamReferenceId, ref))) continue;
      path = [path[0], 'stream', i, path[3]];
    }
    const from = name === 'camera' ? [c.cfg.camera] : c.cfg[name];
    const was = at(from, path);
    if (was === undefined) continue;
    const value = like(was, ch.value, name === 'camera' ? c.cfg.definitions?.camera?.[path[1]] : at(c.cfg.definitions?.[name], path));
    if (String(value ?? '') !== String(was ?? '')) own.push({ part: name, path, value });
  }
  return [...out, ...Object.entries(bodiesOf(own))];
}
/** The list of streams for one camera, or nothing when it has it: a stream keeps the name it has there unless the name was changed. */
function streamsOf(cfg, list, before) {
  const now = usedOf(cfg);
  const find = (l, s) => l.find((o) => sameId(o.streamReferenceId, s.streamReferenceId));
  const next = list.map((s) => { const mine = find(now, s); const was = find(before, s); return { ...s, name: mine && (!was || s.name === was.name || !s.name) ? mine.name : s.name }; });
  const key = (l) => JSON.stringify(l.map((s) => [String(s.streamReferenceId).toLowerCase(), s.name, s.liveMode, !!s.liveDefault, String(s.recordTo || '').toLowerCase(), !!s.defaultPlayback, !!s.useEdge]).sort());
  return key(next) === key(now) ? null : next;
}

// ---------- the page

export function manyPage(main, { chrome, param }) {
  const ids = param.split(',').filter(Boolean);
  const cams = ids.map((id) => ({ id, name: cameraById(id)?.name || '', cfg: null, error: '' }));
  const models = new Map(); // the hardware model -> { key, title, refs, cams }
  let at = ''; // the model whose settings show
  let gone = false;
  chrome({ title: plural(ids.length, 'camera'), icon: 'cctv', actions: [] });

  const list = h('div', { class: 'group many-list' });
  const paintList = () => fill(list, [...cams].sort((a, b) => byName(a.name, b.name)).map((c) => {
    const row = cameraById(c.id);
    return h('button', { class: 'row', type: 'button', disabled: !row, onclick: () => go(`status/recorder:${row.recorderId}/cam:${c.id}`) }, icon('cctv'),
      h('span', { class: 'grow' }, h('span', { class: 'title' }, c.name || 'Unknown camera'), h('span', { class: `sub${c.error ? ' bad' : ''}` }, c.error || c.cfg?.hardware?.model || '')));
  }));
  const reading = h('ak-empty', { kind: 'loading', heading: 'Reading the cameras' });

  /** Reads the cameras that were not read yet, or were written to, and lays them over each other. */
  async function read() {
    const todo = cams.filter((c) => !c.cfg);
    await pool(todo, 4, async (c) => {
      try { c.cfg = await get(`cameras/${encodeURIComponent(c.id)}?many`); c.name = c.cfg.camera?.name || c.name; } catch (e) { c.error = e.message; }
    }, (done, of) => { if (todo.length > 1) reading.setAttribute('heading', `Reading ${done} of ${of} cameras`); }, () => gone);
    const there = cams.filter((c) => c.cfg);
    if (!there.length) throw new Error(cams[0]?.error || 'No camera was read.');
    for (const m of models.values()) m.cams = [];
    for (const c of there) {
      const title = c.cfg.hardware?.model || 'Unknown model';
      if (!models.has(title)) models.set(title, { key: `m${models.size}`, title, refs: [], cams: [] });
      models.get(title).cams.push(c);
    }
    const byModel = [...models.values()].filter((m) => m.cams.length).sort((a, b) => b.cams.length - a.cams.length || byName(a.title, b.title));
    for (const m of byModel) m.cfg = modelSheet(m);
    if (!byModel.some((m) => m.key === at)) at = byModel[0].key;
    const [camera, cameraDefs] = part(there, 'camera', (cfg) => [cfg.camera, cfg.definitions?.camera]);
    const cfg = { models: byModel, camera, definitions: { camera: cameraDefs } };
    for (const key of ['motionDetections', 'clientSettings']) { const [o, d] = part(there, key); cfg[key] = [o]; cfg.definitions[key] = [d]; }
    paintList();
    reading.remove();
    return cfg;
  }

  /** `x` for the parts of one model. */
  const own = (m, x) => ({ ...x, edit: (name) => x.edit(`${m.key}:${name}`) });
  const common = (cfg) => FIELDS.flatMap((f) => (f[0] === 'Record' ? chosen([f], 'camera', cfg.camera, cfg.definitions.camera) : chosen([f], PART[f[0]], cfg[PART[f[0]]]?.[0], cfg.definitions[PART[f[0]]]?.[0])));
  const entries = (cfg, x) => [...cfg.models.flatMap((m) => [...streamEntries(m.cfg, own(m, x), LEFT.camera), ...cameraSettings(m.cfg)].map((e) => ({ ...e, part: `${m.key}:${e.part}`, group: [cfg.models.length > 1 ? m.title : '', e.group].filter(Boolean).join(' › ') }))), ...common(cfg)];

  function draw(tab, cfg, x) {
    if (tab === 'settings') {
      const m = cfg.models.find((one) => one.key === at);
      const which = cfg.models.length < 2 ? null : h('ak-select', { value: at, 'aria-label': 'Model', class: 'many-model' }, cfg.models.map((one) => h('option', { value: one.key }, `${one.title} · ${plural(one.cams.length, 'camera')}`)));
      which?.addEventListener('change', (e) => { if (e.target !== which) return; at = String(e.detail ?? which.value); x.redraw(); });
      return [which, streamTable(m.cfg, own(m, x), LEFT.camera), groupTables(grouped(cameraSettings(m.cfg), CAMERA_GROUPS), own(m, x))];
    }
    const all = common(cfg);
    const name = TABS.find(([v]) => v === tab)[1];
    const groups = [...new Set(all.filter((e) => e.tab === name).map((e) => e.group))];
    if (!groups.length) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give these settings to the service.' });
    return cards(tab === 'record' ? recordCard(all, x) : groups.map((g) => section(g, rowsOf(all, name, g, x))));
  }

  /** Asks once, then one camera after the other. What a camera did not take stays a change: "Save" again sends it to that one only. */
  async function write(changes) {
    const cfg = side.cfg();
    const todo = cfg.models.flatMap((m) => m.cams.map((c) => ({ c, model: m, send: requests(c, m, changes) }))).filter((j) => j.send.length);
    if (!todo.length) return true;
    const known = new Map(entries(cfg, { edit: (name) => ({ can: true, get: (path) => changes.find((ch) => ch.part === name && JSON.stringify(ch.path) === JSON.stringify(path))?.value }), redraw() {} }).map((e) => [`${e.part}|${JSON.stringify(e.path)}`, e]));
    const lines = changes.map((ch) => {
      const m = cfg.models.find((one) => ch.part.startsWith(`${one.key}:`));
      const on = (m ? [m] : cfg.models).flatMap((one) => one.cams.filter((c) => requests(c, one, ch.part.endsWith(':streams') ? [ch] : [ch, ...changes.filter((o) => o.part.endsWith(':streams'))]).some(([name]) => (name === 'streams') === ch.part.endsWith(':streams')))).length;
      const e = known.get(`${ch.part}|${JSON.stringify(ch.path)}`);
      const [what, to] = ch.part.endsWith(':streams') ? ['Streams', ch.value.streams.map((s, i) => `${s.name || `Stream ${i + 1}`}: ${useWords(m.cfg, s)}`).join(' · ')] : [[e?.path[1] === 'stream' ? e.group : '', e?.text].filter(Boolean).join(' › '), shown(ch.value, e?.def)];
      return { what, to, on };
    }).filter((l) => l.on);
    const n = plural(todo.length, 'camera');
    if (!(await confirmDialog('', { title: `Save to ${n}?`, ok: 'Save', wide: true, body: h('div', { class: 'group' }, lines.map((l) => h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, l.what), h('span', { class: 'sub' }, l.to)), h('span', { class: 'sec' }, plural(l.on, 'camera'))))) }))) return null;
    for (const c of cams) c.error = c.cfg ? '' : c.error;
    const { done, failed, left } = await progressDialog({ title: `Saving to ${n}`, items: todo, name: (j) => j.c.name,
      job: async (j) => {
        j.c.cfg = null; // whatever comes of it, it is read again
        const notes = [];
        for (const [name, body] of j.send) try { await put(`cameras/${encodeURIComponent(j.c.id)}${name === 'camera' ? '' : `/${name}`}`, body); } catch (e) { notes.push(e.message); }
        if (notes.length) throw new Error([...new Set(notes)].join(' '));
      } });
    for (const f of failed) f.item.c.error = f.error;
    if (done.length) toast(`Saved to ${plural(done.length, 'camera')}`, { kind: 'ok' });
    if (!failed.length && !left) return true;
    // What nobody is left to take (a camera that is gone) is no change any more.
    try { const now = await read(); return !now.models.some((m) => m.cams.some((c) => requests(c, m, changes).length)); } catch { return false; }
  }

  const side = pane({ tabs: TABS, store: 'oxc.many.tab', base: '', own: '', parts: { has: () => true }, locked: !can('cameras'), read, draw, entries, write,
    many: (d) => (d.part.endsWith(':streams') && !side.cfg()?.models.find((m) => d.part.startsWith(`${m.key}:`))?.cfg.uses ? streamChanges(d.value, d.original) : 1) });
  paintList();
  fill(main, split(h('div', { class: 'cam-stage many-stage' }, list), h('div', {}, reading, side.el)));
  side.reload().then(() => reading.remove());
  return { update: () => true, dirty: side.dirty, save: side.save, stop: () => { gone = true; } };
}
