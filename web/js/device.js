// One camera and one hardware: the live pictures on the left, on the right the tabs Management
// Client has for it. What Milestone lets be set is a field right in its tab; the changes are kept
// until "Save" (a bar at the bottom), also while another tab or the search is shown. The fields are
// built from Milestone's own "?definitions": whether a value can be set, its kind, its choices.
import { h, fill, bytes, debounce, toast, labelled, findToggle, arrow, icon, kept, keep, byName, byNameOf } from './util.js';
import { get, post, put } from './api.js';
import { presetsPane } from './presets.js';
import { can as allowed, sameId } from './state.js';
import { formDialog, confirmDialog, divider, enabledWord, keepFocus } from './ui.js';
import { pickDialog, topicOf } from './picker.js';
import { go, view as openViewing } from './nav.js';
import { HIDDEN, LEFT, label, yes, day, plain, pair, facts, copyId, shownId, control, chosen, walked, rowsOf, sentence, found, section, cards, grouped, groupRows, groupCard, groupCards, groupTables } from './sheet.js';
import { streamTable, streamEntries, streamChanges } from './streams.js';
import { liveView, liveTiles, stateWord, figures } from './live.js';
import { EVERY, poll, tell, keeps, lastStatus, rereadTree, hardwareById, starting, startingHardware, notStarting } from './status.js';
import { painter, twoMasks, masksXml, SOLID, regionsParse, regionsText, resample, GRIDS, gridOf, gridName } from './regions.js';
import { threadsAbout } from './forumview.js';

// ---------- events, as Management Client has them: the ones in use, "Add…", and a way to take one out

export const EVENT_LIST = 'hardwareDeviceEvent';
const eventAt = (i, key) => [0, EVENT_LIST, i, key];
const eventUsed = (e, i, edit) => edit.get(eventAt(i, 'eventUsed')) ?? !!e.eventUsed;
const eventName = (e, i) => e.displayName || e.name || `Event ${i + 1}`;

/** The entries of the events in use, for the search: whether each is enabled, and what else can be set of it. */
export function eventEntries(tab, part, data, defs, x) {
  const list = data?.[0]?.[EVENT_LIST];
  if (!Array.isArray(list)) return [];
  const edit = x.edit(part);
  const dk = defs?.[0]?.[EVENT_LIST] || [];
  return list.flatMap((e, i) => (!eventUsed(e, i, edit) ? [] : Object.entries(e).filter(([k, v]) => k !== 'eventUsed' && !HIDDEN.has(k) && (v === null || typeof v !== 'object') && !(dk[i] || dk[0] || {})[k]?.hidden)
    .map(([k, v]) => ({ tab, group: eventName(e, i), part, path: eventAt(i, k), k, text: label(k), v, def: k === 'enabled' ? { canSet: true, valueType: 'bool' } : (dk[i] || dk[0] || {})[k] }))));
}

/** The dialog that offers the events not in use yet. Resolves to the places of the chosen ones. */
async function pickEvents(unused) {
  const r = await pickDialog({ title: 'Add events', primary: 'Add', need: 'Tick at least one event.', placeholder: 'Search events…', empty: 'No event matches.', label: 'Events', tickAll: false,
    // An ONVIF event under the heading of its topic, named by the camera's own words, as where a rule chooses its event (`topicOf`).
    items: unused.map(([e, i]) => { const name = eventName(e, i); return { id: String(i), icon: 'bolt', tip: name.length > 48 ? name : null, ...topicOf(name) }; }) });
  return r ? r.map((x) => Number(x.id)) : [];
}

export function eventsTab(part, data, defs, x) {
  if (data === null || data === undefined) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the events to the service.' });
  const list = data[0]?.[EVENT_LIST];
  if (!Array.isArray(list) || !list.length) return h('ak-empty', { heading: 'No events' });
  const edit = x.edit(part);
  const dk = defs?.[0]?.[EVENT_LIST] || [];
  const all = list.map((e, i) => [e, i]);
  const mine = all.filter(([e, i]) => eventUsed(e, i, edit)).sort((a, b) => byName(eventName(...a), eventName(...b)));
  const unused = all.filter(([e, i]) => !eventUsed(e, i, edit)).sort((a, b) => byName(eventName(...a), eventName(...b)));
  const add = edit.can && unused.length ? h('button', { class: 'pill tiny', type: 'button', onclick: async () => {
    for (const i of await pickEvents(unused)) {
      edit.set(eventAt(i, 'eventUsed'), true, !!list[i].eventUsed);
      edit.set(eventAt(i, 'enabled'), true, !!list[i].enabled); // a new event is on, as in Management Client
    }
    x.redraw();
  } }, 'Add…') : null;
  const remove = (e, i) => {
    edit.set(eventAt(i, 'eventUsed'), false, !!e.eventUsed);
    for (const k of Object.keys(e)) if (k !== 'eventUsed') edit.set(eventAt(i, k), e[k], e[k]); // what was changed of it is dropped
    if (e.enabled) edit.set(eventAt(i, 'enabled'), false, true); // an event that is out is off too, as before it was added
    x.redraw();
  };
  const row = ([e, i]) => {
    const d = dk[i] || dk[0] || {};
    const more = Object.entries(e).filter(([k, v]) => !['eventUsed', 'enabled'].includes(k) && !HIDDEN.has(k) && !d[k]?.hidden && (v === null || typeof v !== 'object'));
    // The event with whether it is enabled and the way out; what else can be set of it on rows of its own below.
    return [h('div', { class: 'row' },
      h('span', { class: 'grow cam-key wide' }, eventName(e, i), e.eventUsed ? null : h('span', { class: 'badge on cam-new' }, 'new')),
      'enabled' in e ? h('span', { class: 'cam-pair', 'data-tip': 'Enabled' }, control('enabled', e.enabled, { canSet: true, valueType: 'bool' }, eventAt(i, 'enabled'), edit, `${eventName(e, i)} enabled`)) : null,
      edit.can ? h('button', { class: 'pill tiny cam-pair', type: 'button', 'data-confirm': 'Press again', 'aria-label': `Remove ${eventName(e, i)}`, onclick: () => remove(e, i) }, 'Remove') : null),
      more.map(([k, v]) => h('div', { class: 'row cam-under' }, h('span', { class: 'sec cam-key' }, label(k)), control(k, v, d[k], eventAt(i, k), edit)))];
  };
  return [h('div', { class: 'caprow' }, h('span', { class: 'cap' }, mine.length ? 'Events in use' : 'Events'), add),
    mine.length ? h('div', { class: 'group' }, mine.map(row)) : h('ak-empty', { heading: 'No events configured' })];
}

// ---------- the right column: tabs, search, the chosen tab, the save bar

/** The changes ({ part, path, value }) as one body per part. In a list the place counts: the ones before are empty objects. */
export function bodiesOf(changes) {
  const bodies = {};
  for (const { part, path, value } of changes) {
    let at = (bodies[part] ||= {});
    const steps = path.slice(1); // the first step is the part itself (there is one of each)
    steps.forEach((step, i) => {
      if (i === steps.length - 1) { at[step] = value; return; }
      if (at[step] === undefined) at[step] = typeof steps[i + 1] === 'number' ? [] : {};
      at = at[step];
    });
  }
  const fix = (v) => (Array.isArray(v) ? Array.from(v, (one) => (one === undefined ? {} : fix(one))) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, one]) => [k, fix(one)])) : v);
  return fix(bodies);
}

/**
 * `o.tabs` [[value, title, shown(cfg)]] (a tab with the third is there only while it answers yes), `o.store` (where the chosen tab is kept), `o.base` ("cameras/<id>"),
 * `o.own` (the name of the part that is the item itself, saved with PUT base), `o.parts` (the parts
 * that are saved with PUT base/part), `o.read()` (the configuration), `o.draw(tab, cfg, x)` (the
 * rows of a tab), `o.entries(cfg, x)` (every value, for the search), `o.changed()` (after the item
 * itself was saved), `o.linked(part, path, value, was, cfg, raw)` (after a value was set: sets what
 * follows from it with `raw.set` and answers whether anything did). `x` is { edit(part), redraw(),
 * reload(), changed(part) }. `o.clear()` is called before every drawing. A save that answers with a
 * `note` has it shown. `o.many(change)` says how many changes one of them is. `o.asks(changes)` answers a sentence when saving these changes ({ part, path,
 * value }) has a consequence to agree to first: it is asked before anything is sent. `o.write(changes)` saves
 * them in the pane's place (several cameras at once) and answers whether all of it went well: else they stay changes.
 */
export function pane(o) {
  let cfg = null;
  let error = '';
  let term = '';
  let tab = kept(o.store, o.tabs[0][0]);
  const tabsNow = () => o.tabs.filter(([, , there]) => !there || (cfg && there(cfg)));
  const dirty = new Map(); // "part|path as JSON" -> { part, path, value, original }
  const flight = new Set(); // the keys a running save has sent: until it answered, nobody knows what "unchanged" is for them
  const invalid = new Map(); // the same keys, of number fields that show no number or one out of its range: nothing is saved while there is one
  let saving = null; // the save that is running
  const conf = h('div', { class: 'cam-conf' });
  const seg = h('ak-seg', { value: tab, label: 'Properties', class: 'cam-tabs' }, tabsNow().map(([v, t]) => h('option', { value: v }, t)));
  // Tabs that do not fit are scrolled: the side that has more is marked (it fades out), and the open tab is brought into view.
  const more = () => { seg.classList.toggle('more-left', seg.scrollLeft > 2); seg.classList.toggle('more-right', seg.scrollLeft + seg.clientWidth < seg.scrollWidth - 2); };
  seg.addEventListener('scroll', more, { passive: true });
  seg.addEventListener('change', () => seg.querySelector('[aria-checked="true"], [aria-selected="true"]')?.scrollIntoView({ block: 'nearest', inline: 'center' }));
  if ('ResizeObserver' in window) new ResizeObserver(more).observe(seg);
  const find = labelled(h('ak-field', { type: 'search', placeholder: 'Search settings…', class: 'cam-find' }), 'Search settings');
  const changes = h('span', { class: 'grow' });
  const saveButton = h('button', { class: 'pill primary', type: 'button' }, 'Save');
  const drop = h('button', { class: 'pill', type: 'button' }, 'Discard');
  const bar = h('div', { class: 'cam-save', hidden: true }, changes, drop, saveButton);
  const count = () => {
    bar.hidden = !dirty.size && !invalid.size;
    const n = [...dirty.values()].reduce((sum, d) => sum + (o.many?.(d) ?? 1), 0); // one value may hold several changes (the list of streams)
    const text = [n === 1 ? 'One change not saved' : n ? `${n} changes not saved` : null, invalid.size === 1 ? 'one field cannot be saved as it is' : invalid.size ? `${invalid.size} fields cannot be saved as they are` : null].filter(Boolean).join(' · ');
    changes.textContent = text.replace(/^./, (ch) => ch.toUpperCase());
  };
  const edit = (part) => {
    const raw = {
      get: (path) => dirty.get(`${part}|${JSON.stringify(path)}`)?.value,
      // A value put back to what it was is no change, except while a save with this key runs: then
      // Milestone is getting the value that was sent, and the old one is a change again.
      set: (path, value, original) => { const key = `${part}|${JSON.stringify(path)}`; if (value === original && !flight.has(key)) dirty.delete(key); else dirty.set(key, { part, path, value, original }); },
    };
    return { can: !o.locked && (part === o.own || o.parts.has(part)), get: raw.get,
      // What was typed into a number field and is no number it takes stays as typed, also when the fields are built again.
      bad: (path, on, typed = '') => { const key = `${part}|${JSON.stringify(path)}`; if (on) invalid.set(key, typed); else invalid.delete(key); count(); },
      typed: (path) => invalid.get(`${part}|${JSON.stringify(path)}`),
      set: (path, value, original) => {
        const was = raw.get(path) ?? original;
        raw.set(path, value, original);
        const more = o.linked?.(part, path, value, was, cfg, raw);
        count();
        if (more) draw(); // the fields that followed show their new value
      } };
  };
  // Drawn when the configuration was read, a tab or a search was chosen, or changes were saved or
  // dropped: never by the reading of the state every 5 s, so a field somebody types in stays as it is.
  const x = { edit, redraw: () => draw(), reload: () => reload(), changed: (part) => [...dirty.values()].some((d) => d.part === part) };
  function draw() {
    if (!cfg && !error) return;
    const top = conf.closest('.scroll')?.scrollTop;
    o.clear?.(); // what a tab put outside the column goes with it
    fill(conf, error ? h('ak-banner', { kind: 'warn' }, `The configuration could not be read: ${error}`) : null,
      !cfg ? null : term ? found(o.entries(cfg, x), term, x) : o.draw(tab, cfg, x));
    if (top !== undefined) conf.closest('.scroll').scrollTop = top;
  }
  const reload = async () => {
    const before = tabsNow().length;
    try { cfg = await o.read(); error = ''; } catch (e) { error = e.message; }
    const now = tabsNow();
    if (cfg && !now.some(([v]) => v === tab)) tab = seg.value = now[0][0];
    if (now.length !== before) { seg.options = now.map(([value, label]) => ({ value, label })); seg.querySelector('[aria-checked="true"]')?.scrollIntoView({ block: 'nearest', inline: 'center' }); }
    // A field that is no longer there cannot be put right: what was typed into it wrongly is forgotten with it.
    if (!error && invalid.size) {
      let there = null;
      try { there = new Set(o.entries(cfg, x).map((e) => `${e.part}|${JSON.stringify(e.path)}`)); } catch { /* the fields are not known: nothing is forgotten */ }
      if (there?.size) for (const key of [...invalid.keys()]) if (!there.has(key)) invalid.delete(key);
      count();
    }
    if (el.isConnected) draw();
    return cfg;
  };
  seg.addEventListener('change', (e) => { if (e.target !== seg) return; tab = e.detail; keep(o.store, tab); if (find.value) { term = ''; find.value = ''; } draw(); });
  const search = debounce(() => { const now = find.value.trim(); if (now !== term) { term = now; draw(); } }, 250);
  find.addEventListener('input', search);
  find.addEventListener('keydown', (e) => { if (e.key === 'Escape' && find.value) { e.preventDefault(); e.stopPropagation(); find.value = ''; term = ''; draw(); } });
  const discard = () => { dirty.clear(); invalid.clear(); count(); };
  drop.addEventListener('click', () => { discard(); draw(); });

  /** Saves what was changed: per part one request in the shape of the part. Answers whether all of it went well. */
  async function saveNow() {
    if (invalid.size) { toast(`${invalid.size === 1 ? 'The marked field has' : `${invalid.size} marked fields have`} a value that cannot be saved. Put it right, or discard the changes.`, { kind: 'warn' }); return false; }
    // What is sent now. A value that is changed again while the request runs stays a change.
    const sent = [...dirty].map(([key, d]) => [key, { ...d }]);
    if (!sent.length) return true;
    const consequence = o.asks?.(sent.map(([, d]) => d));
    if (consequence && !(await confirmDialog(consequence, { title: 'Save these changes?', ok: 'Save' }))) return false;
    if (o.write) {
      const ok = await o.write(sent.map(([, d]) => d));
      if (ok === null) return false; // not agreed to
      if (ok) for (const [key] of sent) dirty.delete(key);
      await reload();
      count();
      return ok;
    }
    for (const [key] of sent) flight.add(key);
    const saved = new Set();
    const bodies = bodiesOf(sent.map(([, d]) => d));
    // The button turns until Milestone has answered and the page and the tree show what it has now.
    saveButton.disabled = drop.disabled = true;
    saveButton.classList.add('busy');
    let ok = true;
    let own = false;
    try {
      for (const [part, body] of Object.entries(bodies)) {
        const said = await put(part === o.own ? o.base : `${o.base}/${part}`, body);
        if (said?.note) toast(said.note, { kind: 'warn' });
        own = own || part === o.own;
        // Switched on: shown as starting until the recording server runs it, not as the "disabled" of a moment ago.
        if (part === o.own && typeof body.enabled === 'boolean') o.switched?.(body.enabled);
        // Saved is what was sent. A field that shows another value now (also the one from before
        // the save) is a change to what Milestone has since this answer.
        for (const [key, d] of sent) {
          if (d.part !== part) continue;
          saved.add(key);
          const now = dirty.get(key);
          if (now?.value === d.value) dirty.delete(key); else if (now) now.original = d.value;
        }
      }
      toast('Saved to Milestone', { kind: 'ok' });
    } catch (e) { ok = false; toast(e.message, { kind: 'bad' }); }
    if (own) {
      // The name or whether it is on may have changed: the status and the tree follow.
      try { await post('status/refresh'); } catch { /* the next reading shows it */ }
      try { await rereadTree(); } catch { /* the next reading shows it */ }
      o.changed?.();
    }
    await reload();
    saveButton.disabled = drop.disabled = false;
    saveButton.classList.remove('busy');
    // Settled now that the fields show what Milestone has: a key that was saved is unchanged when
    // it has the value that was sent, one that was not saved (its part failed) when it was put back.
    for (const [key, d] of sent) { const now = dirty.get(key); if (now && now.value === (saved.has(key) ? d.value : now.original)) dirty.delete(key); }
    flight.clear();
    count();
    keepFocus(saveButton);
    return ok;
  }
  /** One save at a time: a second press while one runs waits for that one. */
  const save = () => { if (!saving) saving = saveNow().finally(() => { saving = null; }); return saving; };
  /** For leaving the page: also what was changed while a save ran is saved before it answers. */
  const saveAll = async () => { let ok = await save(); if (ok && (dirty.size || invalid.size)) ok = await save(); return ok && !dirty.size; };
  saveButton.addEventListener('click', save);
  // A pane of one tab is one page: no tabs and no search of its few fields.
  const el = h('div', { class: 'cam-side' }, o.tabs.length > 1 ? h('div', { class: 'cam-head' }, seg, findToggle(find, 'Search settings')) : null, conf, bar);
  return { el, reload, save: saveAll, discard, redraw: draw, dirty: () => dirty.size > 0 || invalid.size > 0, cfg: () => cfg };
}

/**
 * The page: the pictures on the left, the properties on the right, and between them a handle that
 * drags the properties wider or narrower. The width is kept, one for cameras and hardware; a double
 * click gives the 400 px of the start back.
 */
export function split(left, right) {
  const KEY = 'oxc.device.width'; // a new key: the default became 400 px
  const handle = h('div', { class: 'cam-split', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': 'Width of the properties', tabindex: '0', 'data-tip': 'Drag to resize, double-click to reset' });
  const box = h('div', { class: 'cam' }, left, handle, right);
  const set = (px, store = true) => {
    const all = box.getBoundingClientRect().width;
    if (!all) return;
    const width = Math.round(Math.min(Math.max(px, 360), Math.max(360, all * 0.7)));
    box.style.setProperty('--side', `${width}px`);
    if (store) keep(KEY, width);
  };
  divider(handle, { move: (e) => set(box.getBoundingClientRect().right - e.clientX), step: (by) => set(right.getBoundingClientRect().width - by),
    reset: () => { box.style.removeProperty('--side'); keep(KEY, null); } });
  const was = Number(kept(KEY, 0));
  if (was) requestAnimationFrame(() => set(was, false)); // once it is in the page and has a width
  return box;
}

// ---------- the page that is open, for what acts on a hardware at once from a menu (devadmin.js)

let openPage = null; // { main, side, covers(hardwareId) }
/** Says that a page with properties of this hardware or of something on it is open. */
export const pageOpened = (page) => { openPage = page; };
const openOn = (hardwareId) => (openPage?.main.isConnected && openPage.covers(hardwareId) ? openPage.side : null);
/** Whether the open page shows this hardware or one of its cameras and has changes that are not saved. */
export const unsavedOn = (hardwareId) => !!openOn(hardwareId)?.dirty();
/** Drops the changes of the open page of this hardware or of one of its cameras: after the hardware is gone. */
export const forgetChanges = (hardwareId) => openOn(hardwareId)?.discard();

// ---------- one camera

/** The longest name of a hardware or a device: Milestone cuts a longer one off without a word. The service refuses more. */
export const NAME_AT_MOST = 256;
const CAMERA_TABS = [['info', 'General'], ['settings', 'Streams'], ['record', 'Recording'], ['motion', 'Motion'], ['events', 'Events'], ['client', 'Client'], ['privacy', 'Privacy'], ['presets', 'Presets', (cfg) => cfg.camera?.ptzEnabled === true]];
// [tab, group, key, text, what to add to Milestone's definition]: the camera's own properties, as fields.
export const CAMERA_FIELDS = [
  ['Info', 'General', 'name', 'Name', { maxLength: NAME_AT_MOST }], ['Info', 'General', 'shortName', 'Short name', { maxLength: 400 }], ['Info', 'General', 'description', 'Description', { maxLength: 400 }], ['Info', 'General', 'enabled', 'Enabled'],
  ['Record', 'Recording', 'recordingEnabled', 'Recording'], ['Record', 'Recording', 'recordOnRelatedDevices', 'Record on related devices'],
  ['Record', 'Recording', 'manualRecordingTimeoutEnabled', 'Stop manual recording by itself'], ['Record', 'Recording', 'manualRecordingTimeoutMinutes', 'Stop manual recording after (minutes)', { MinValue: 1, MaxValue: 1440, whole: true }],
  ['Record', 'Recording', 'edgeStorageEnabled', 'Fetch recordings from the camera'],
  ['Record', 'Recording', 'prebufferEnabled', 'Pre-buffer'], ['Record', 'Recording', 'prebufferSeconds', 'Pre-buffer seconds', { MinValue: 0, MaxValue: 3600, whole: true }],
];
/**
 * The card "Recording" of the Record tab, of one device and of several: its switch in the head, the rest as sentences (4.5.1),
 * dimmed while that switch is off.
 * The recording frame rate, key frames only and where the pre-buffer is kept are not offered (9).
 */
export function recordCard(entries, x, ...more) {
  const e = (k) => entries.find((o) => o.tab === 'Record' && o.k === k);
  const card = section('Recording', rowsOf(entries.filter((o) => o.k === 'recordingEnabled'), 'Record', 'Recording', x),
    sentence(['Keep the', e('prebufferSeconds'), 'seconds before'], e('prebufferEnabled'), x),
    sentence(['Stop a manual recording after', e('manualRecordingTimeoutMinutes'), 'minutes'], e('manualRecordingTimeoutEnabled'), x),
    sentence(['Record on related devices too'], e('recordOnRelatedDevices'), x),
    sentence(['Fetch recordings from the camera when the connection is back'], e('edgeStorageEnabled'), x), more);
  // Recording off: its sentences are dimmed (they stay to read and to change), so that a switch that is on under it does not read as "active".
  const head = card?.querySelector('.set-head ak-switch');
  const tell = () => card.classList.toggle('rec-off', !head.checked);
  if (head) { card.addEventListener('change', tell); tell(); }
  return card;
}
/**
 * The storage of a device as the last line of that card (owner's choice of a draft, 2026-12-24): the word, how long the storage
 * keeps and how large it gets, then `el`, its name or the choice. Its path and what the device uses there are the tip.
 */
/** How long a storage keeps and how large it gets: "3 days · up to 20.0 GB". */
const keptWords = (st) => [st?.retainMinutes ? keeps(st.retainMinutes) : '', st?.maxSize ? `up to ${bytes(st.maxSize * 1048576)}` : ''].filter(Boolean).join(' · ');
export function storageLine(st, used, el) {
  const words = keptWords(st);
  const tip = [st?.diskPath, used ? `${bytes(used)} used by this device` : ''].filter(Boolean).join(' · ');
  return h('div', { class: 'row sto-line' }, h('span', { class: 'sec cam-key' }, 'Storage'), words ? h('span', { class: 'sto-info', 'data-tip': tip || null }, words) : h('span', { class: 'grow' }), el);
}
const named = (...pairs) => ({ options: pairs.map(([value, displayName]) => ({ value, displayName })) });
// Motion detection as Management Client's Motion tab has it. Milestone's Fast, Optimized and Normal
// are the detection resolutions Management Client calls 12 %, 25 % and 100 %.
export const MOTION_FIELDS = [['Motion', 'Motion detection', 'enabled', 'Motion detection'], ['Motion', 'Motion detection', 'hardwareAccelerationMode', 'Hardware acceleration'],
  ['Motion', 'Sensitivity', 'manualSensitivityEnabled', 'Manual sensitivity', { tip: 'Off: Milestone finds the sensitivity itself' }],
  ['Motion', 'Sensitivity', 'manualSensitivity', 'Sensitivity', { slider: true, MinValue: 0, MaxValue: 765, tip: 'How much a pixel must change to count. Used when manual sensitivity is on.' }],
  ['Motion', 'Sensitivity', 'threshold', 'Threshold', { slider: true, MinValue: 0, MaxValue: 10000, tip: 'How much of the picture must change to count as motion' }],
  ['Motion', 'Detection', 'keyframesOnly', 'Key frames only (MPEG-4, H.264, H.265)'],
  ['Motion', 'Detection', 'processTime', 'Process image every', named(...[100, 250, 500, 750, 1000].map((ms) => [`Ms${ms}`, `${ms} ms`]))],
  ['Motion', 'Detection', 'detectionMethod', 'Detection resolution', named(['Fast', '12 % (fast)'], ['Optimized', '25 % (optimized)'], ['Normal', '100 % (normal)'])],
  ['Motion', 'Detection', 'generateMotionMetadata', 'Generate motion data for smart search'],
  ['Motion', 'Exclude regions', 'useExcludeRegions', 'Use exclude regions']];
const PRIVACY_FIELDS = [['Privacy', 'Privacy masking', 'enabled', 'Privacy masking']];
// The shortcut may be left out: Milestone keeps none as null.
export const CLIENT_FIELDS = [['Client', 'Client settings', 'shortcut', 'Shortcut (number)', { MinValue: 0, whole: true, optional: true, tip: 'Empty for none' }], ['Client', 'Client settings', 'multicastEnabled', 'Live multicast']];
const KINDS = { cameras: 'Cameras', microphones: 'Microphones', speakers: 'Speakers', metadata: 'Metadata', inputEvents: 'Inputs', outputs: 'Outputs' };

// How the settings of a driver are put together: by what their keys are like. The rest stays under the name Milestone gives.
const IN_CAMERA = 'Recording in the camera';
const PTZ_GROUP = 'Pan, tilt, zoom';
export const CAMERA_GROUPS = [[IN_CAMERA, 'database', /^edgeStorage/i], ['Connection', 'repeat', /^(rtsp|transport|delivery|keepAlive|retrieval|connection)/i], [PTZ_GROUP, 'search', /ptz/i]];
const HARDWARE_GROUPS = [['Edge recordings', 'database', /^edge/i], ['Sound', 'mic', /^audio/i], ['Metadata', 'tag', /metadata/i], ['Video', 'cctv', /^(video|syncFirstStream|rotation|fps$)/i], ['Inputs', 'input', /^input/i], ['HTTPS', 'lock', /^(https|authentication)/i], ['Management', 'shield', /^(user|network|firmwareUpgrade)/i]];
/** The settings that are not those of a stream: these are in the table of the streams. */
export const cameraSettings = (cfg) => walked('Settings', 'settings', cfg.settings, cfg.definitions?.settings, LEFT.camera).filter((e) => e.path[1] !== 'stream');

/** Whether the camera can record in itself: its driver says so of a stream (6.8). Without it the switch for fetching those recordings is not offered. */
const recordsInItself = (cfg) => (cfg.settings?.[0]?.stream || []).some((s) => /^true$/i.test(String(s?.edgeStorageSupported)));
function cameraEntries(cfg, x) {
  const d = cfg.definitions || {};
  return [...chosen(recordsInItself(cfg) ? CAMERA_FIELDS : CAMERA_FIELDS.filter(([, , key]) => key !== 'edgeStorageEnabled'), 'camera', cfg.camera, d.camera), ...streamEntries(cfg, x, LEFT.camera), ...cameraSettings(cfg),
    ...chosen(MOTION_FIELDS, 'motionDetections', cfg.motionDetections?.[0], d.motionDetections?.[0]), ...eventEntries('Events', 'hardwareDeviceEvents', cfg.hardwareDeviceEvents, d.hardwareDeviceEvents, x),
    ...chosen(CLIENT_FIELDS, 'clientSettings', cfg.clientSettings?.[0], d.clientSettings?.[0]), ...chosen(PRIVACY_FIELDS, 'privacyProtections', cfg.privacyProtections?.[0], d.privacyProtections?.[0])];
}

// ---------- picture areas: where motion is not detected, and the privacy masks

const PENS = [[1, 'Fine'], [2, 'Medium'], [4, 'Broad']];
const penPicker = (mem, p) => {
  const seg = h('ak-seg', { value: String(mem.pen), label: 'Pen', class: 'area-pen' }, PENS.map(([v, t]) => h('option', { value: String(v) }, t)));
  seg.addEventListener('change', (e) => { if (e.target !== seg) return; mem.pen = Number(e.detail) || 1; p.pen(mem.pen); });
  return seg;
};
const gridPicker = (n, to, can = true) => {
  if (!can) return h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Grid size'), h('span', { class: 'grow cam-value' }, `${n} × ${n}`));
  const el = h('ak-select', { value: String(n), 'aria-label': 'Grid size', class: 'cam-in' }, GRIDS.map((g) => h('option', { value: String(g) }, `${g} × ${g}`)));
  el.addEventListener('change', (e) => { if (e.target === el) to(Number(e.detail ?? el.value)); });
  return h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Grid size'), h('span', { class: 'grow cam-ctl' }, el));
};
const EXCLUDED = 'rgba(64,156,255,.55)';
const dot = (color) => h('i', { class: 'area-dot', style: `background:${color}` });
/**
 * The exclude regions of motion detection: the grid on the live picture, painted with the mouse. Gives
 * { rows, canvas, bar }: the rows for the tab, the picture and what goes under it (as privacyAreas does).
 * The grid size and the cells are saved together (Milestone wants one character per cell); the
 * cells are one change.
 */
function motionAreas(m, x, mem, source) {
  const edit = x.edit('motionDetections');
  const GRID = [0, 'gridSize'], CELLS = [0, 'excludeRegions'];
  let n = gridOf(edit.get(GRID) ?? m.gridSize);
  const tell = (cells) => { edit.set(GRID, gridName(n), m.gridSize); edit.set(CELLS, regionsText(cells), m.excludeRegions); };
  const p = painter({ size: n, cells: regionsParse(edit.get(CELLS) ?? m.excludeRegions, n), colors: { 1: EXCLUDED }, pen: mem.pen, can: edit.can, source, change: tell });
  const regrid = (to) => { if (to === n) return; const next = resample(p.cells(), n, to); n = to; p.set(next, n); tell(next); };
  return { rows: [gridPicker(n, regrid, edit.can)], canvas: p.el, bar: [h('span', { class: 'grow' }), edit.can ? [penPicker(mem, p), h('button', { class: 'pill tiny', type: 'button', onclick: () => p.all(0) }, 'Clear')] : null] };
}

const MASKS = [[1, 'Permanent mask', 'rgba(168,85,247,.62)'], [2, 'Liftable mask', 'rgba(52,199,89,.55)']];
const blurName = (v) => (v >= SOLID ? 'Solid' : `${v <= 3 ? 'Light' : v <= 6 ? 'Medium' : 'Heavy'} · ${v}`);

/** The privacy masks: two brushes on the live picture, each with its blurring. The whole mask is one change. */
function privacyAreas(pp, x, mem, source) {
  const edit = x.edit('privacyProtections');
  const PATH = [0, 'privacyMaskXml'];
  const saved = pp.privacyMaskXml ?? '';
  const was = twoMasks(saved, mem);
  const base = masksXml(was.size, was.cells, was.blur, was.motion);
  const now = twoMasks(edit.get(PATH) ?? saved, mem);
  let n = now.size;
  const tell = (cells = p.cells()) => { const xml = masksXml(n, cells, now.blur, now.motion); edit.set(PATH, xml === base ? saved : xml, saved); };
  const p = painter({ size: n, cells: now.cells, colors: Object.fromEntries(MASKS.map(([v, , color]) => [v, color])), brush: mem.brush, pen: mem.pen, can: edit.can, source, change: tell });
  const regrid = (to) => { if (to === n) return; const next = resample(p.cells(), n, to); mem.size = n = to; p.set(next, n); tell(next); };
  const which = h('ak-seg', { value: String(mem.brush), label: 'Paint with' }, MASKS.map(([v, text]) => h('option', { value: String(v) }, text)));
  which.addEventListener('change', (e) => { if (e.target !== which) return; mem.brush = Number(e.detail) || 1; p.brush(mem.brush); });
  const blurring = ([v, text, color]) => {
    const name = h('span', { class: 'area-level' }, blurName(now.blur[v]));
    const el = labelled(h('ak-slider', { value: String(now.blur[v]), min: '1', max: String(SOLID), 'no-value': true, class: 'cam-slide', disabled: !edit.can }), `${text}: blurring`);
    el.addEventListener('input', (e) => { name.textContent = blurName(Number(e.target.value)); });
    el.addEventListener('change', (e) => { if (e.target !== el) return; mem.blur[v] = now.blur[v] = Number(e.detail ?? el.value); name.textContent = blurName(now.blur[v]); tell(); });
    return h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, dot(color), `${text}: blurring`), h('span', { class: 'grow cam-ctl' }, name, el));
  };
  // Said before the first change: what Milestone has in more kinds than the two here is not kept apart.
  const note = was.simplified && edit.can ? h('ak-banner', { kind: 'warn' }, 'Milestone has this mask in more kinds than the two here. It stays as it is until you change it; a change saves it as one permanent and one liftable mask, each with one blurring.') : null;
  return { note, rows: [gridPicker(n, regrid, edit.can), MASKS.map(blurring)], canvas: p.el, bar: [edit.can ? which : null, h('span', { class: 'grow' }), edit.can ? [penPicker(mem, p), h('button', { class: 'pill tiny', type: 'button', onclick: () => p.all(0) }, 'Clear')] : null] };
}

// ---------- the Client tab: the devices that belong to the camera in the clients

const RELATED = [['microphones', 'Related microphones', 'microphone'], ['speakers', 'Related speakers', 'speaker'], ['metadata', 'Related metadata', 'metadata device']];

/** The related devices by name, with a way out and a list to add from. The whole list is one change (Milestone replaces it, measured). */
function relatedDevices(cs, cfg, x, def) {
  const edit = x.edit('clientSettings');
  const PATH = [0, 'related'];
  const saved = cs.related || [];
  const list = edit.get(PATH) ?? saved;
  const can = edit.can && !!def?.canSet;
  const key = (r) => `${r.type}|${String(r.id).toLowerCase()}`;
  const put = (next) => { const same = next.length === saved.length && next.every((r) => saved.some((s) => key(s) === key(r))); edit.set(PATH, same ? saved : next, saved); x.redraw(); };
  return RELATED.map(([kind, title, word]) => {
    const all = cfg.related?.[kind] || [];
    const mine = list.filter((r) => r.type === kind);
    const rest = all.filter((dev) => !mine.some((r) => sameId(r.id, dev.id))).sort((a, b) => Number(b.hardware === cfg.hardware?.id) - Number(a.hardware === cfg.hardware?.id) || byNameOf(a, b));
    const add = can && rest.length ? h('ak-select', { placeholder: 'Add…', 'aria-label': `Add a ${word}`, class: 'cam-in rel-add' }, rest.map((dev) => h('option', { value: dev.id }, dev.name || dev.id))) : null;
    add?.addEventListener('change', (e) => { const id = String(e.detail ?? add.value); if (e.target === add && id) put([...list, { type: kind, id }]); });
    const rows = mine.map((r) => {
      const dev = all.find((one) => sameId(one.id, r.id));
      return h('div', { class: 'row' }, h('span', { class: 'grow cam-key wide' }, dev?.name || `Unknown ${word} ${r.id}`, saved.some((s) => key(s) === key(r)) ? null : h('span', { class: 'badge on cam-new' }, 'new')),
        dev && dev.enabled === false ? h('span', { class: 'badge cam-pair' }, 'Disabled') : null,
        can ? h('button', { class: 'pill tiny cam-pair', type: 'button', 'aria-label': `Remove ${dev?.name || word}`, onclick: () => put(list.filter((one) => key(one) !== key(r))) }, 'Remove') : null);
    });
    return [h('div', { class: 'caprow' }, h('span', { class: 'cap' }, title), add), h('div', { class: 'group' }, rows.length ? rows : h('div', { class: 'row' }, h('span', { class: 'grow cam-value rel-none' }, 'None')))];
  });
}

/**
 * The storage the camera records to, among the ones of its recording server. What was recorded so far stays in the old
 * one: Milestone's switch to move it does nothing (measured), so none is shown.
 */
function storagePicker(cfg, x, used) {
  const edit = x.edit('storage');
  const PATH = [0, 'to'];
  const now = cfg.storage?.id || '';
  const list = [...(cfg.storages || [])].sort(byNameOf);
  if (!cfg.storage?.name) return null;
  if (!edit.can || !now || !list.some((s) => sameId(s.id, now))) return storageLine(cfg.storage, used, h('span', { class: 'cam-value' }, cfg.storage.name));
  const to = edit.get(PATH);
  const set = (storage) => { edit.set(PATH, sameId(storage, now) ? undefined : { storage }, undefined); x.redraw(); };
  const pick = h('ak-select', { value: to?.storage || list.find((s) => sameId(s.id, now)).id, 'aria-label': 'Storage', class: 'cam-in' }, list.map((s) => h('option', { value: s.id }, s.name || s.id)));
  pick.addEventListener('change', (e) => { if (e.target === pick) set(String(e.detail ?? pick.value)); });
  // Of a storage chosen but not saved the page knows what the list says of it.
  return [to ? storageLine(list.find((s) => sameId(s.id, to.storage)), 0, h('span', { class: 'cam-ctl' }, pick)) : storageLine(cfg.storage, used, h('span', { class: 'cam-ctl' }, pick)), to ? h('p', { class: 'hint' }, `What was recorded so far stays in “${cfg.storage?.name || 'the old storage'}”, as long as that keeps it.`) : null];
}

// The tab a value is on, as the search over all tabs says it.
const TAB_OF = { Info: 'General', Settings: 'Streams', Record: 'Recording' };
/** Whether the camera has PTZ: the settings of PTZ are shown only then (it is switched on on the tab PTZ of its hardware). */
const hasPtz = (cfg) => cfg.camera?.ptzEnabled === true || cameraSettings(cfg).some((e) => /^ptzenabled$/i.test(e.k) && String(e.v).toLowerCase() === 'true');
/**
 * The driver's settings that are not of a stream, by where the page of one camera shows them: its group General in the card General of the
 * first tab, what the camera records in itself on Recording, PTZ only with a PTZ camera, the rest under the streams.
 */
function driverGroups(cfg) {
  const groups = grouped(cameraSettings(cfg), CAMERA_GROUPS).filter((g) => g.title !== PTZ_GROUP || hasPtz(cfg));
  const of = (title) => groups.find((g) => g.title === title);
  return { general: of('General'), inCamera: of(IN_CAMERA), rest: groups.filter((g) => g.title !== 'General' && g.title !== IN_CAMERA) };
}
/** Every value of a camera as the search shows it: under the tab and the card it stands in, without what the page does not show. */
function searched(cfg, x) {
  const ptz = hasPtz(cfg);
  return cameraEntries(cfg, x).flatMap((e) => {
    if (e.tab !== 'Settings' || e.path[1] === 'stream') return [{ ...e, tab: TAB_OF[e.tab] || e.tab }];
    const group = CAMERA_GROUPS.find(([, , like]) => like.test(e.k))?.[0] || e.group || 'General';
    if (group === PTZ_GROUP && !ptz) return [];
    return [{ ...e, group, tab: group === 'General' ? 'General' : group === IN_CAMERA ? 'Recording' : 'Streams' }];
  });
}
export function cameraPage(main, { chrome, param }) {
  const id = param;
  // Recordings, the timeline, snapshots and PTZ of this camera are in the Viewing mode.
  const toViewing = [h('button', { class: 'pill', type: 'button', onclick: () => openViewing(`cam/${id}`) }, 'Open in Viewing mode')];
  chrome({ title: 'Camera', icon: 'cctv', actions: toViewing });
  let view = null;
  let named = '';
  let row = null;
  // On Motion and Privacy the picture that is painted on takes the place of the live picture. The
  // live view stays in the page behind it and goes on: it is where the painter takes its picture from.
  const holder = h('div', { class: 'cam-live' });
  const easel = h('div', { class: 'cam-easel', hidden: true });
  const stage = h('div', { class: 'cam-view' }, holder, easel);
  const figuresLine = h('div', { class: 'live-facts cam-line' });
  const toolsLine = h('div', { class: 'live-facts cam-line area-bar', hidden: true });
  const under = h('div', { class: 'cam-under' }); // what is only read, under the picture on every tab
  const about = threadsAbout('camera', id);
  const failed = h('ak-banner', { kind: 'bad', class: 'status-box', hidden: true });
  const paintOn = (a) => { fill(easel, a.canvas); fill(toolsLine, a.bar); easel.hidden = toolsLine.hidden = false; figuresLine.hidden = true; stage.classList.add('painting'); return a; };
  const paintOff = () => { if (easel.hidden) return; fill(easel); fill(toolsLine); easel.hidden = toolsLine.hidden = true; figuresLine.hidden = false; stage.classList.remove('painting'); };
  // What the tabs keep while the page is open: the pen, the brush, the grid and blurring of a mask nothing is painted with yet, and whether recordings move with a new storage.
  const mem = { pen: 1, brush: 1, size: 8, blur: { 1: SOLID, 2: 3 } };
  const picture = () => view?.el.querySelector('canvas.live-pic') || null;

  function draw(tab, cfg, x) {
    const c = cfg.camera || {};
    const hw = cfg.hardware || null;
    const d = cfg.definitions || {};
    const entries = cameraEntries(cfg, x);
    const recorderId = hw?.relations?.parent?.type === 'recordingServers' ? hw.relations.parent.id : row?.recorderId || '';
    const recorderName = lastStatus()?.recorders?.find((r) => r.id === recorderId)?.name || row?.recorderName || '';
    // The storage is said by its line in the card Recording while that tab shows.
    fill(under, section('Hardware', facts(pair('Hardware', hw?.name || row?.hardwareName, { to: hw?.id && recorderId ? `status/recorder:${recorderId}/hw:${hw.id}` : '' }),
      pair('Recording server', recorderName, { to: recorderId ? `status/recorder:${recorderId}` : '' }),
      pair('Model', hw?.model), pair('Address', hw?.address || row?.address), hw?.enabled === false ? pair('Enabled', yes(false)) : null,
      tab === 'record' ? null : [pair('Storage', cfg.storage?.name), pair('Kept for', keptWords(cfg.storage))], shownId(c.id || id))), about);
    const driver = driverGroups(cfg);
    if (tab === 'info') return cards(section('General', rowsOf(entries, 'Info', 'General', x), groupRows(driver.general, x), copyId(c.id || id)));
    if (tab === 'settings') return [streamTable(cfg, x, LEFT.camera), groupTables(driver.rest, x)];
    if (tab === 'record') return cards(recordCard(entries, x, storagePicker(cfg, x, row?.usedBytes)), groupCard(driver.inCamera, x));
    if (tab === 'motion') {
      const m = cfg.motionDetections?.[0];
      if (!m) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the motion detection to the service.' });
      // While motion detection is off only its card with the switch stands there: the rest, and the grid over the picture, come with it.
      const lead = rowsOf(entries, 'Motion', 'Motion detection', x);
      const on = lead.find((r) => r.dataset.k === 'enabled')?.isOn() !== false;
      const areas = on && typeof m.excludeRegions === 'string' ? paintOn(motionAreas(m, x, mem, picture)) : null;
      const motion = section('Motion detection', on ? lead : lead.filter((r) => r.dataset.k === 'enabled'));
      motion?.querySelector('.set-head ak-switch')?.addEventListener('change', () => { x.redraw(); side.el.querySelector('.cam-conf .set-card.motion-lead .set-head ak-switch')?.focus(); });
      motion?.classList.add('motion-lead');
      return cards(motion, on ? [['Sensitivity', 'Detection'].map((g) => section(g, rowsOf(entries, 'Motion', g, x))), section('Exclude regions', rowsOf(entries, 'Motion', 'Exclude regions', x), areas?.rows)] : null);
    }
    if (tab === 'events') return eventsTab('hardwareDeviceEvents', cfg.hardwareDeviceEvents, d.hardwareDeviceEvents, x);
    if (tab === 'client') {
      const cs = cfg.clientSettings?.[0];
      if (!cs) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the client settings to the service.' });
      return [section('Client settings', rowsOf(entries, 'Client', 'Client settings', x)), relatedDevices(cs, cfg, x, d.clientSettings?.[0]?.related)];
    }
    if (tab === 'presets') return (mem.presets ||= presetsPane({ id, name: c.name || '' }));
    const pp = cfg.privacyProtections?.[0];
    if (!pp) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the privacy masking to the service.' });
    const masks = paintOn(privacyAreas(pp, x, mem, picture));
    return [masks.note, cards(section('Privacy masking', rowsOf(entries, 'Privacy', 'Privacy masking', x), masks.rows))];
  }

  const side = pane({ tabs: CAMERA_TABS, store: 'oxc.camera.tab', base: `cameras/${encodeURIComponent(id)}`, own: 'camera', parts: new Set(['settings', 'streams', 'clientSettings', 'hardwareDeviceEvents', 'motionDetections', 'privacyProtections', 'storage']),
    locked: !allowed('cameras'), read: () => get(`cameras/${encodeURIComponent(id)}`), draw, entries: searched, many: (d) => (d.part === 'streams' ? streamChanges(d.value, d.original) : 1), clear: paintOff, changed: () => loop?.now(),
    switched: (on) => (on ? starting([{ id, name: named, hardware: side.cfg()?.hardware?.id || '' }]) : notStarting([id])) });

  const show = (r) => {
    row = r;
    if (r.name !== named) { named = r.name; chrome({ title: r.name, icon: 'cctv', actions: toViewing }); }
    if (!view) {
      view = liveView({ cameraId: id, name: r.name, size: 'full', state: r, open: false });
      fill(holder, view.el);
      view.start();
    } else view.setState(r);
    // One line under the picture, as the enlarged view has it.
    fill(figuresLine, stateWord(r), h('span', { class: 'live-fig' }, r.state === 'online' ? figures(r) || 'No figures yet' : r.reason || ''));
  };
  openPage = { main, side, covers: (hid) => sameId(side.cfg()?.hardware?.id ?? '', hid) || (hardwareById(hid)?.cameraIds || []).includes(id) };
  fill(main, failed, split(h('div', { class: 'cam-stage' }, stage, figuresLine, toolsLine, under), side.el));
  fill(holder, h('ak-empty', { kind: 'loading', heading: 'Reading the camera' }));
  side.reload();
  const loop = poll(main, async () => {
    try {
      const r = await get(`status/devices/${encodeURIComponent(id)}`);
      if (!main.isConnected) return EVERY;
      tell(failed, '');
      show(r);
    } catch (e) {
      if (!view) fill(holder, h('ak-empty', { kind: 'error', heading: 'No camera', text: e.message }));
      else tell(failed, e.message);
      return e.status === 404 ? 2000 : EVERY; // right after the start the service may not know it yet
    }
    return EVERY;
  });
  return { update: () => true, dirty: side.dirty, save: side.save, stop: () => { loop.stop(); view?.destroy(); } };
}

// ---------- one hardware: its cameras as small live pictures, and its properties

const HARDWARE_TABS = [['info', 'Info'], ['settings', 'Settings'], ['ptz', 'PTZ'], ['events', 'Events'], ['devices', 'Devices']];
const HARDWARE_FIELDS = [['Info', 'General', 'name', 'Name', { maxLength: NAME_AT_MOST }], ['Info', 'General', 'description', 'Description', { maxLength: 400 }], ['Info', 'General', 'enabled', 'Enabled'],
  ['Info', 'Network', 'address', 'Address', { tip: 'http://… or https://…, with the port when it is not the usual one' }], ['Info', 'Network', 'userName', 'User name']];

const hardwareEntries = (cfg, x) => {
  const d = cfg.definitions || {};
  return [...chosen(HARDWARE_FIELDS, 'hardware', cfg.hardware, d.hardware), ...walked('Settings', 'hardwareDriverSettings', cfg.hardwareDriverSettings, d.hardwareDriverSettings, LEFT.hardware),
    ...walked('PTZ', 'hardwarePtzSettings', cfg.hardwarePtzSettings, d.hardwarePtzSettings, LEFT.hardware), ...eventEntries('Events', 'hardwareDeviceEvents', cfg.hardwareDeviceEvents, d.hardwareDeviceEvents, x)];
};

/** The dialog below for the menu of a hardware: says so when it was changed. */
export async function changeHardwarePassword(id, name) {
  if (await changePassword(id, name)) toast(`Changed the password of “${name}”`, { kind: 'ok' });
}

/**
 * The dialog for a new password of a hardware. It acts at once: by itself only what Milestone logs in
 * with is changed, on request the password on the device too. Answers whether it was changed.
 * The fields are emptied when it closes (formDialog).
 */
async function changePassword(id, name) {
  const pass = h('ak-field', { type: 'password', label: 'New password', autocomplete: 'new-password' });
  const again = h('ak-field', { type: 'password', label: 'Repeat password', autocomplete: 'new-password' });
  const where = h('ak-radio', { value: 'milestone', label: 'Change it' }, h('option', { value: 'milestone' }, 'Only in Milestone (the device already has this password)'), h('option', { value: 'device' }, 'Also set it on the device'));
  const warn = h('ak-banner', { kind: 'warn', hidden: true }, 'This changes the password on the camera itself. All other systems that use the old one lose access.');
  where.addEventListener('change', (e) => { if (e.target === where) warn.hidden = where.value !== 'device'; });
  const how = await formDialog({ title: `Password of ${name || 'the hardware'}`, body: [pass, again, where, warn],
    primary: { label: 'Change password', async run() {
      if (!pass.value) throw new Error('Type the new password.');
      if (pass.value !== again.value) throw new Error('The two passwords are not the same.');
      await put(`hardware/${encodeURIComponent(id)}/password`, { password: pass.value, onDevice: where.value === 'device' });
    } } });
  return how === 'saved';
}

export function hardwarePage(main, { chrome, param }) {
  const id = param;
  chrome({ title: 'Hardware', icon: 'chip' });
  let named = '';
  const tiles = new Map(); // camera id: its live view
  const grid = h('div', { class: 'live-grid hw-grid' });
  const stage = h('div', { class: 'cam-view' });
  const summary = h('div', { class: 'live-facts cam-line' });
  const under = h('div', { class: 'cam-under' }); // what is only read, under the pictures on every tab
  const about = threadsAbout('hardware', id);
  const failed = h('ak-banner', { kind: 'bad', class: 'status-box', hidden: true });
  let rows = null; // its cameras as the status has them

  function draw(tab, cfg, x) {
    const hw = cfg.hardware || {};
    const d = cfg.definitions || {};
    const entries = hardwareEntries(cfg, x);
    const general = cfg.hardwareDriverSettings?.[0]?.hardwareDriverSettings || {};
    const driver = cfg.driver || null;
    fill(under, section('Device', facts(pair('Model', hw.model), pair('MAC address', plain(general.macAddress)), pair('Firmware version', plain(general.firmwareVersion)), pair('Driver', driver?.name),
      pair('Recording server', cfg.recorder?.id ? cfg.recorder.name || lastStatus()?.recorders?.find((r) => r.id === cfg.recorder.id)?.name || '' : '', { to: `status/recorder:${cfg.recorder?.id}` }),
      pair('Password last changed', day(hw.passwordLastModified)), pair('Changed', day(hw.lastModified)), shownId(hw.id || id))), about);
    if (tab === 'info') {
      const network = rowsOf(entries, 'Info', 'Network', x);
      // A button at the end of the row of a value, where its field stands, so the fields of the card end in one line; without that row a row of its own.
      const beside = (k, text, el) => {
        const line = el && network.find((r) => r.dataset.k === k);
        if (line) (line.querySelector('.cam-ctl') || line).append(el);
        return el && !line ? h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, text), h('span', { class: 'grow cam-ctl' }, el)) : null;
      };
      const web = /^https?:\/\//i.test(hw.address || '') ? h('a', { class: 'pill tiny icon', href: hw.address, target: '_blank', rel: 'noopener noreferrer', 'aria-label': 'Open the web page of the device', 'data-tip': 'Open the web page of the device' }, icon('open')) : null;
      const password = allowed('hardware') ? h('button', { class: 'pill tiny', type: 'button', onclick: async () => { if (await changePassword(id, hw.name)) { toast(`Changed the password of “${hw.name}”`, { kind: 'ok' }); x.reload(); } } }, 'Change password…') : null;
      return cards(section('General', rowsOf(entries, 'Info', 'General', x), copyId(hw.id || id)),
        section('Network', network, beside('address', 'Web page of the device', web), beside('userName', 'Password', password)));
    }
    if (tab === 'settings' || tab === 'ptz') {
      const list = entries.filter((e) => e.tab === (tab === 'ptz' ? 'PTZ' : 'Settings'));
      return list.length ? groupCards(grouped(list, tab === 'ptz' ? [] : HARDWARE_GROUPS), x) : h('ak-empty', { heading: tab === 'ptz' ? 'No PTZ on this hardware' : 'No settings' });
    }
    if (tab === 'events') return eventsTab('hardwareDeviceEvents', cfg.hardwareDeviceEvents, d.hardwareDeviceEvents, x);
    const devices = cfg.devices || {};
    const state = new Map((rows || []).map((r) => [r.id, r]));
    const groups = Object.entries(KINDS).map(([kind, title]) => {
      const list = [...(devices[kind] || [])].sort((a, b) => (a.channel ?? 0) - (b.channel ?? 0) || byNameOf(a, b));
      if (!list.length) return null;
      return [h('div', { class: 'cap' }, title), h('div', { class: 'group' }, list.map((dev) => {
        const inner = [h('span', { class: 'grow' }, h('span', { class: 'title' }, dev.name || ''), dev.channel !== undefined && dev.channel !== null ? h('span', { class: 'sub' }, `Port ${dev.channel + 1}`) : null),
          kind === 'cameras' && state.get(dev.id) ? stateWord(state.get(dev.id)) : enabledWord(dev.enabled)];
        const page = kind === 'cameras' ? 'cam' : `dev:${kind === 'inputEvents' ? 'inputs' : kind}`;
        return cfg.recorder?.id ? h('button', { class: 'row', type: 'button', onclick: () => go(`status/recorder:${cfg.recorder.id}/hw:${id}/${page}:${dev.id}`) }, inner, arrow()) : h('div', { class: 'row' }, inner);
      }))];
    }).filter(Boolean);
    return groups.length ? groups : h('ak-empty', { heading: 'No devices' });
  }

  const side = pane({ tabs: HARDWARE_TABS, store: 'oxc.hardware.tab', base: `hardware/${encodeURIComponent(id)}`, own: 'hardware', parts: new Set(['hardwareDriverSettings', 'hardwarePtzSettings', 'hardwareDeviceEvents']),
    locked: !allowed('hardware'), read: async () => { const cfg = await get(`hardware/${encodeURIComponent(id)}`); title(cfg.hardware?.name); return cfg; }, draw, entries: hardwareEntries, changed: () => loop?.now(),
    switched: (on) => (on ? startingHardware(id) : notStarting(hardwareById(id)?.cameraIds || [])) });
  const title = (name) => { if (name && name !== named) { named = name; chrome({ title: name, icon: 'chip', actions: !allowed('hardware') ? [] : [h('button', { class: 'pill', type: 'button', 'aria-haspopup': 'menu', onclick: (e) => { const b = e.currentTarget; import('./devadmin.js').then((m) => m.hardwareMenu(id, b)); } }, 'Actions ⋯')] }); } };

  /** The tiles follow the cameras: one that stays keeps its picture and is only told its new state. */
  function showTiles(list) {
    liveTiles({ tiles, grid, rows: list, columns: list.length <= 1 ? 1 : list.length <= 4 ? 2 : list.length <= 9 ? 3 : 4, into: stage });
  }

  openPage = { main, side, covers: (hid) => sameId(hid, id) };
  fill(main, failed, split(h('div', { class: 'cam-stage' }, stage, summary, under), side.el));
  fill(stage, h('ak-empty', { kind: 'loading', heading: 'Reading the hardware' }));
  side.reload();
  const loop = poll(main, async () => {
    try {
      const r = await get(`status/devices?hardware=${encodeURIComponent(id)}&take=200&sort=name`);
      if (!main.isConnected) return EVERY;
      tell(failed, '');
      const first = rows === null;
      rows = [...r.rows].sort(byNameOf);
      const hw = side.cfg()?.hardware;
      const shown = rows.filter((c) => c.state !== 'disabled'); // a disabled camera has no picture: it is on the tab Devices
      if (shown.length) showTiles(shown);
      else { for (const v of tiles.values()) v.destroy(); tiles.clear(); fill(stage, h('ak-empty', { heading: rows.length ? 'No enabled cameras' : 'No cameras' })); }
      fill(summary, hw ? enabledWord(hw.enabled) : null, h('span', { class: 'live-where' }, [hw?.model, hw?.address].filter(Boolean).join(' · ')));
      if (first && rows.length && !side.dirty()) side.redraw(); // the list of devices shows their state
    } catch (e) { tell(failed, e.message); }
    return EVERY;
  });
  return { update: () => true, dirty: side.dirty, save: side.save, stop: () => { loop.stop(); for (const v of tiles.values()) v.destroy(); } };
}
