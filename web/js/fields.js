// Fields built from Milestone's own definitions (`valueType`, `options`, bounds, the kinds a link may name):
// one control per key, for the pages and wizards of rules, alarm definitions, time profiles and events.
// What a link names (cameras, groups, events, time profiles…) is chosen in a picker that lists what Milestone has.
import { h, fill, dayWord, byNameOf } from './util.js';
import { keepFocus, typedIn, confirmDialog } from './ui.js';
import { get } from './api.js';
import { pickDialog } from './picker.js';
import { cameraById } from './status.js';
import { label as keyLabel, numberError } from './sheet.js';
import { CAM_TONE } from './state.js';

/** The names of what links point at, by id in small letters: filled by every list read here and by the service's answers. */
export const names = new Map();
export const nameOf = (link) => {
  if (!link || typeof link !== 'object') return '';
  if (!link.id) return ALL_OF[link.type] || `All ${KIND_WORDS[link.type] || link.type}`;
  // The built-in ids mean the same in every rule: a name the service gave one of them ("Unknown source" of a link Milestone calls `unknown`) does not hide it.
  return SPECIAL[String(link.id).toLowerCase()] || names.get(String(link.id).toLowerCase()) || 'Unknown';
};
export const learn = (map) => { for (const [id, name] of Object.entries(map || {})) if (name) names.set(id.toLowerCase(), name); };
/** Why Milestone cannot name an id (deleted, a plug-in that lists no events), by id in small letters, as the service said it. */
const whyNot = new Map();
export const learnWhy = (map) => { for (const [id, why] of Object.entries(map || {})) if (why) whyNot.set(id.toLowerCase(), why); };
/** The tip of a link or an id: why it has no name where that is known, else its name. */
export const tipOf = (x) => { const id = String(typeof x === 'object' && x ? x.id : x ?? '').toLowerCase(); return (!SPECIAL[id] && whyNot.get(id)) || (typeof x === 'object' ? nameOf(x) : ''); };
/** Whether a link names what no longer exists: Milestone calls it `unknown` and the service says why it has no name (a built-in id and what a plug-in has are not). */
export const isGone = (l) => { const id = String(l?.id ?? '').toLowerCase(); return l?.type === 'unknown' && !SPECIAL[id] && whyNot.has(id); };
const GUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
/** A value that may be an id, as words: never the id itself. The zero id is "None" (Milestone's "not set"), a named one its name, else "Unknown". */
export const valueWords = (v) => {
  const t = String(v ?? '');
  if (!GUID.test(t)) return t;
  if (t === EVENT_DEVICE) return 'None';
  return SPECIAL[t.toLowerCase()] || names.get(t.toLowerCase()) || 'Unknown';
};

/** The built-in groups "All cameras" and the like (hidden in Milestone's lists; measured on 2026 R2, the same ids in the default rules). */
export const ALL_GROUPS = {
  cameraGroups: ['0e1b0ad3-f67c-4d5f-b792-4bd6c3cf52f8', 'All cameras'],
  microphoneGroups: ['76d123cb-1e0e-4a2a-bdd5-e4b4b2894614', 'All microphones'],
  speakerGroups: ['d92e5c68-f712-49d7-a99d-f88256645d5a', 'All speakers'],
  metadataGroups: ['875b442c-9e07-4359-8a70-4b64f21e356e', 'All metadata'],
};
/** Ids that mean something of their own in a rule's action: the device the event came from (the default rules use it). */
export const EVENT_DEVICE = '00000000-0000-0000-0000-000000000000';
const SPECIAL = { [EVENT_DEVICE]: 'the device of the event', '11111111-1111-1111-1111-111111111111': 'the devices of the metadata', 'e8bd6cee-1119-4296-ba91-e3803e2c591e': 'external' };
for (const [id, name] of Object.values(ALL_GROUPS)) SPECIAL[id] = name;
const ALL_OF = { cameras: 'All cameras', microphones: 'All microphones', speakers: 'All speakers', metadata: 'All metadata', inputEvents: 'All inputs', userDefinedEvents: 'All user-defined events', genericEvents: 'All generic events' };

export const KIND_WORDS = {
  cameras: 'cameras', cameraGroups: 'camera groups', microphones: 'microphones', microphoneGroups: 'microphone groups', speakers: 'speakers', speakerGroups: 'speaker groups',
  metadata: 'metadata', metadataGroups: 'metadata groups', inputEvents: 'inputs', inputEventGroups: 'input groups', outputs: 'outputs', outputGroups: 'output groups',
  recordingServers: 'recording servers', hardware: 'hardware', timeProfiles: 'time profiles', userDefinedEvents: 'user-defined events', genericEvents: 'generic events',
  analyticsEvents: 'analytics events', mailNotificationProfiles: 'notification profiles', ptzPresets: 'presets', patrollingProfiles: 'patrolling profiles', videoWalls: 'video walls',
  monitors: 'monitors', videoWallPresets: 'video wall presets', childSites: 'sites', archiveStorages: 'archives', mipItems: 'plug-in items', mipKinds: 'plug-in kinds', layouts: 'layouts', matrix: 'Matrix recipients',
};
const title = (k) => { const w = KIND_WORDS[k] || k; return w[0].toUpperCase() + w.slice(1); };

/** "start.SetBookmark.TimeBefore" is "Time before"; a few words of Milestone's keys read better as words of ours. */
const WORDS = { DeviceIds: 'Devices', DeviceId: 'Device', PresetId: 'Preset', TimeProfile: 'Time profile', StartTime: 'From', EndTime: 'To', Days: 'Days', Text: 'Text', Delay: 'Delay (seconds)',
  TimeBefore: 'Seconds before', TimeAfter: 'Seconds after', RetrieveSecondsBefore: 'Seconds before', Every: 'Every', Day: 'Day', Offset: 'Which', timerTime: 'Seconds', VideoWallId: 'Video wall', MonitorId: 'Monitor',
  LayoutId: 'Layout', SiteId: 'Site', UserDefinedEvent: 'User-defined event', PluginIds: 'Plug-ins', ArchiveIds: 'Archives', Items: 'Items', Items2: 'Items', PatrollingSchemaId: 'Patrolling profile', MatrixId: 'Matrix',
  messageText: 'Message', timeBetweenMails: 'Seconds between e-mails', timeBeforeEvent: 'Seconds before the event', timeAfterEvent: 'Seconds after the event', timeBetweenImages: 'Milliseconds between images',
  includeAVI: 'Include AVI', sunclockGPSCoordinate: 'GPS coordinates', sunclockSunRise: 'Sunrise offset (minutes)', sunclockSunSet: 'Sunset offset (minutes)', sunclockTimeZone: 'Time zone', timeProfileType: 'Kind',
  dataSource: 'Data source', expressionType: 'Expression type', sourceArray: 'Sources' };
export const label = (key) => { const last = String(key).split('.').pop(); return WORDS[last] || keyLabel(last); };

const MULTILINE = /^(messageText|description|Text|Description|Settings)$/;
const listOf = (v) => (Array.isArray(v) ? v : v && typeof v === 'object' ? [v] : []);
/** Whether a value can be shown as a control here. */
export const KNOWN = new Set(['bool', 'int', 'double', 'string', 'enum', 'separator', 'time', 'path', 'pathList', 'array']);
export const linkTypes = (def) => (Array.isArray(def?.type) ? def.type : def?.type ? [def.type] : []);

/** Words of choices that Milestone names by an identifier ("EventTriggered" for when an alarm definition is active, measured on 2026 R2). Kept in step with `CHOICE_WORDS` in `src\api\events.rs`. */
const CHOICE_WORDS = { TimeProfile: 'Time profile', EventTriggered: 'Event triggered', MonthlyRelative: 'Monthly on a weekday', WeekDay: 'Weekday', WeekendDay: 'Weekend day', Sunclock: 'Day length' };
const CAMEL = /^[A-Za-z][A-Za-z0-9]*$/;
/** "EarlyFireDetection" as "Early fire detection"; "HTTPRequest" as "HTTP request"; "PtzMoveToDefault" as "PTZ move to default". */
const apart = (t) => t.replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/([A-Z]+)([A-Z][a-z])/g, '$1 $2').split(' ').map((w, i) => (/^ptz$/i.test(w) ? 'PTZ' : i && !/^[A-Z0-9]+$/.test(w) ? w.toLowerCase() : w)).join(' ');
/** The words of one choice `{value, displayName}`: Milestone's own name when that is words, else ours; never an identifier in CamelCase. */
export function choiceWords(o) {
  const t = String(o?.displayName ?? '').trim() || String(o?.value ?? '').trim();
  if (CHOICE_WORDS[t]) return CHOICE_WORDS[t];
  return CAMEL.test(t) && /[a-z]/.test(t) && /.[A-Z]/.test(t) ? apart(t) : t;
}

/** A value as words: the name of what a link names, the choice's own word, Yes and No. */
export function shown(v, def) {
  if (def?.valueType === 'path') return v && v.id !== undefined ? nameOf(v) : 'None';
  if (def?.valueType === 'pathList') return listOf(v).length ? listOf(v).map(nameOf).join(', ') : 'None';
  if (typeof v === 'boolean') return v ? 'Yes' : 'No';
  if (def?.valueType === 'separator') return String(v || '').split(';').filter(Boolean).map((x) => choiceWords(def.options?.find((o) => o.value === x) || { value: valueWords(x) })).join(', ') || 'None';
  const o = def?.options?.find((x) => String(x.value) === String(v));
  if (o) return choiceWords(o);
  if (Array.isArray(v)) return v.map((x) => choiceWords({ value: valueWords(x) })).join(', ') || 'None';
  return v === null || v === undefined || v === '' ? 'None' : CHOICE_WORDS[v] || valueWords(v);
}

/** Milestone names the days of the week in English (2026 R2: "Sunday" to "Saturday"). */
const WEEK = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const isWeek = (options) => options?.length === 7 && options.every((o) => WEEK.includes(String(o.value)));
/** The first day of the week in the browser's language (0 Sunday to 6 Saturday); Monday where the browser does not say. */
export function firstDay() {
  try { const l = new Intl.Locale(navigator.language); const w = l.getWeekInfo?.() || l.weekInfo; return w?.firstDay ? w.firstDay % 7 : 1; } catch { return 1; }
}
/** Day `i` (0 Sunday) as the browser's language writes it: "Mon", "Mo." or "lun." short, "M" narrow, "Monday" long (2026-01-04 is a Sunday). */
export { dayWord };

/** A row of a form: its label and its control. */
export const formRow = (label, ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, label), h('span', { class: 'grow cam-ctl' }, ctl));
/** What is chosen, in words, with the button that chooses anew; `label` names the button. */
export const chooser = (said, label, run) => h('span', { class: 'link-ctl' }, h('span', { class: 'grow link-said', 'data-tip': said }, said), h('button', { class: 'pill tiny', type: 'button', 'aria-label': label, onclick: run }, 'Choose…'));

/** Whether Milestone's bounds of a number say something: both given, and not the ends of a 32-bit number it names for "any" (measured: -2147482800 to 2147482800 for a delay). */
const bounded = (def) => [def.MinValue, def.MaxValue].every((v) => v !== undefined && v !== null && v !== '' && Math.abs(Number(String(v).replace(',', '.'))) < 2e9);
/**
 * One control for `key` as `def` says, starting at `value`. `change(value, ok)` is told every change (`ok` false while a typed
 * number cannot be taken). `o.of` names the camera a preset belongs to; `o.extra` are links offered first ("the device of the event"), `o.none` what it says while nothing is chosen;
 * `o.removesGone`: the save takes what no longer exists out of a list, which the field says.
 */
export function control(key, def, value, change, o = {}) {
  const text = o.label || label(key);
  const kind = def?.valueType;
  if (!def?.canSet || !KNOWN.has(kind)) return h('span', { class: 'grow cam-value' }, shown(value, def));
  if (kind === 'bool') {
    const el = h('ak-switch', { checked: !!value, 'aria-label': text });
    el.addEventListener('change', () => change(!!el.checked, true));
    return el;
  }
  if (kind === 'enum' || (kind === 'string' && def.On && def.Off)) {
    const options = kind === 'enum' ? [...(def.options || [])] : [{ value: 'On', displayName: 'On' }, { value: 'Off', displayName: 'Off' }];
    if (!options.some((x) => String(x.value) === String(value))) options.unshift({ value: value ?? '', displayName: value ? valueWords(value) : 'Choose…' });
    const el = h('ak-select', { value: String(value ?? ''), 'aria-label': text, class: 'cam-in' }, options.map((x) => h('option', { value: String(x.value) }, choiceWords(x))));
    el.addEventListener('change', (e) => { if (e.target === el) change(String(e.detail ?? el.value), true); });
    return el;
  }
  if (kind === 'separator') {
    let on = new Set(String(value || '').split(';').filter(Boolean));
    // Days of the week are short chips in the browser's language, from its first day of the week; written in Milestone's order all the same.
    const week = isWeek(def.options);
    const box = h('div', { class: `chips${week ? ' days' : ''}`, role: 'group', 'aria-label': text });
    const first = week ? firstDay() : 0;
    const order = week ? [...def.options].sort((a, b) => (WEEK.indexOf(a.value) - first + 7) % 7 - (WEEK.indexOf(b.value) - first + 7) % 7) : def.options || [];
    for (const x of order) {
      const b = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': String(on.has(x.value)), 'aria-label': week ? choiceWords(x) : null },
        week ? dayWord(WEEK.indexOf(x.value)) : choiceWords(x.displayName ? x : { value: valueWords(x.value) }));
      b.addEventListener('click', () => {
        if (on.has(x.value)) on.delete(x.value); else on.add(x.value);
        b.setAttribute('aria-pressed', String(on.has(x.value)));
        // In the order of the choices, as Milestone writes them; what it stores and does not offer stays, after them.
        const offered = (def.options || []).map((y) => y.value);
        on = new Set([...offered.filter((v) => on.has(v)), ...[...on].filter((v) => !offered.includes(v))]);
        change([...on].join(';'), true);
      });
      box.append(b);
    }
    return box;
  }
  if (kind === 'time') {
    const seconds = /^\d\d:\d\d:\d\d$/.test(String(value || ''));
    const el = h('ak-date', { type: 'time', value: String(value || '00:00').slice(0, 5), label: text });
    el.addEventListener('change', () => { const t = String(el.value || '').slice(0, 5); if (/^\d\d:\d\d$/.test(t)) change(seconds ? `${t}:00` : t, true); });
    return el;
  }
  if (kind === 'path' || kind === 'pathList') {
    const many = kind === 'pathList';
    let now = listOf(value).filter((l) => !(l.id === EVENT_DEVICE && l.type === 'ptzPresets'));
    if (!many && now.length && now[0].id === EVENT_DEVICE && !o.extra?.some((x) => x.id === EVENT_DEVICE)) now = [];
    const said = h('span', { class: 'grow link-said' });
    const paint = () => {
      const there = many && o.removesGone ? now.filter((l) => !isGone(l)) : now;
      const lost = now.length - there.length;
      const words = there.length ? there.map(nameOf).join(', ') : o.none || 'None';
      const all = lost ? `${words} (${lost} that no longer ${lost === 1 ? 'exists is' : 'exist are'} removed on save)` : words;
      fill(said, all);
      // A long list is cut off at its end, where the note stands: then the tip says all of it.
      said.setAttribute('data-tip', [lost ? all : '', ...there.map(tipOf).filter((t, i) => t !== nameOf(there[i]))].filter(Boolean).join('\n'));
    };
    paint();
    const b = h('button', { class: 'pill tiny', type: 'button', 'aria-label': `Choose ${text.toLowerCase()}`, onclick: async () => {
      const picked = await pickLinks({ title: text, types: linkTypes(def), many, picked: now, of: typeof o.of === 'function' ? o.of() : o.of, extra: o.extra || [], allowAll: !!def.allowAllItems, pluginKinds: def.kinds });
      if (!picked) return;
      now = picked;
      paint();
      change(many ? now.map(({ type, id }) => (id === undefined ? { type } : { type, id })) : now[0] ? { type: now[0].type, id: now[0].id } : '', true);
    } }, 'Choose…');
    return h('span', { class: 'link-ctl' }, said, b);
  }
  if (kind === 'array') {
    const el = h('ak-field', { rows: 3, label: text, value: listOf(value).join('\n'), class: 'cam-in text' });
    el.addEventListener('input', () => change(String(el.value || '').split(/\r?\n/).map((x) => x.trim()).filter(Boolean), true));
    return el;
  }
  const numeric = kind === 'int' || kind === 'double';
  const multi = !numeric && MULTILINE.test(String(key).split('.').pop());
  const el = h('ak-field', { type: numeric ? 'number' : 'text', rows: multi ? 3 : null, value: String(value ?? ''), 'aria-label': text, class: `cam-in${numeric ? '' : ' text'}`, min: def.MinValue ?? null, max: def.MaxValue ?? null,
    step: numeric ? (kind === 'double' ? 'any' : '1') : null, 'data-tip': numeric && bounded(def) ? `${def.MinValue} to ${def.MaxValue}` : null });
  el.addEventListener('input', () => {
    const t = String(el.value ?? '');
    if (!numeric) return change(t, true);
    const why = numberError(text, def, t);
    el.error = why;
    change(why ? t : Number(t), !why);
  });
  return el;
}

const THINGS_FOR = 60000;
const things = new Map(); // "type|of" -> { at, list: Promise of [{ id, name, sub }] }, kept a minute
/** What Milestone has of one kind, as the service lists it (names learned on the way). */
export function thingsOf(type, of = '') {
  const key = `${type}|${of}`;
  const had = things.get(key);
  if (!had || Date.now() - had.at > THINGS_FOR) {
    const mine = era;
    const p = get(`rules/things/${encodeURIComponent(type)}${of ? `?of=${encodeURIComponent(of)}` : ''}`).then((r) => { if (mine === era) for (const x of r.items || []) names.set(String(x.id).toLowerCase(), x.name); return r.items || []; });
    const entry = { at: Date.now(), list: p };
    p.catch(() => { if (things.get(key) === entry) things.delete(key); });
    things.set(key, entry);
  }
  return things.get(key).list;
}
/** After a change: the lists to choose from are read anew, the names learned stay. */
export const rereadThings = () => things.clear();
let era = 0; // a reading that answers after a sign-out teaches no names
/** Forgets what was read and the names learned from it: at sign-out (the next user may see other things). */
export const forgetThings = () => { era += 1; things.clear(); names.clear(); whyNot.clear(); };

const KIND_ICONS = { cameras: 'cctv', microphones: 'mic', speakers: 'sound', metadata: 'tag', inputEvents: 'input', outputs: 'output', hardware: 'chip', recordingServers: 'server',
  userDefinedEvents: 'bolt', genericEvents: 'bolt', analyticsEvents: 'bolt', timeProfiles: 'calendar', mailNotificationProfiles: 'mail', ptzPresets: 'pin', externals: 'bolt', layouts: 'dashboard', archiveStorages: 'database', videoWalls: 'wall' };
export const kindIcon = (k) => KIND_ICONS[k] || (/Groups$/.test(k) ? 'folder' : '');

/**
 * A dialog to choose what a link names: a tab per kind it may name, a search, ticks (or one choice). A kind of group has no
 * tab of its own where its kind of device may be named too: its groups stand on top of that tab. Resolves to the chosen
 * links ([{ type, id }]) or null when it was closed; a link to what no longer exists is not among them. `extra` are links
 * offered on top ("the device of the event"); "All …" of a kind (where Milestone allows all items) and the built-in
 * "All cameras" groups come first. `pluginKinds` (the plug-in kinds an event can come from, as the service names them)
 * keeps plug-in items and kinds to those.
 */
export async function pickLinks({ title: heading, types, many, picked = [], of = '', extra = [], allowAll = false, pluginKinds = [] }) {
  const key = (l) => `${l.type}|${l.id ?? ''}`;
  // What no longer exists has no row, so it is not ticked either.
  const links = new Map(listOf(picked).filter((l) => !isGone(l)).map((l) => [key(l), l]));
  const item = (l, name, sub = '') => { links.set(key(l), l); return { id: key(l), name, sub, icon: l.id === undefined || Object.values(ALL_GROUPS).some(([g]) => g === l.id) ? 'shapes' : kindIcon(l.type) }; };
  const groupsOf = (kind) => { const g = `${kind.replace(/s$/, '')}Groups`; return types.includes(g) ? g : ''; };
  const tabs = types.filter((t) => !types.some((k) => groupsOf(k) === t));
  const top = (kind) => {
    const sub = groupsOf(kind); // the kind of group whose groups stand on this tab
    const out = extra.filter((x) => x.type === kind || x.type === sub || types.length === 1 && kind === types[0]).map((x) => item(x, x.name || nameOf(x)));
    if (allowAll) out.push({ ...item({ type: kind }, ALL_OF[kind] || `All ${KIND_WORDS[kind] || kind}`), all: true });
    // "All cameras" is a group of Milestone's own: offered also where the cameras are, when the link may name the group.
    const group = ALL_GROUPS[kind] || (!allowAll && ALL_GROUPS[sub]);
    if (group) out.push({ ...item({ type: ALL_GROUPS[kind] ? kind : sub, id: group[0] }, group[1]), all: true });
    // Beside "All …" of the devices, "All …" of their groups is offered only when it is what is chosen.
    if (sub && allowAll) for (const l of [{ type: sub }, ...(ALL_GROUPS[sub] ? [{ type: sub, id: ALL_GROUPS[sub][0] }] : [])]) if (links.has(key(l))) out.push({ ...item(l, nameOf(l)), all: true });
    return out;
  };
  const fitting = new Set(listOf(pluginKinds).map((k) => String(k).toLowerCase()));
  const narrow = fitting.size && types.some((t) => t === 'mipItems' || t === 'mipKinds');
  const had = new Set(listOf(picked).map((l) => `${l.type}|${String(l.id).toLowerCase()}`));
  // What is chosen already stays, whatever its kind, so it can be taken out.
  const misfit = (kind, x) => narrow && (kind === 'mipItems' || kind === 'mipKinds') && !fitting.has(String(kind === 'mipKinds' ? x.id : x.kind).toLowerCase());
  const read = async (kind) => (await thingsOf(kind, of)).filter((x) => !misfit(kind, x) || had.has(`${kind}|${String(x.id).toLowerCase()}`)).map((x) => {
    const wrong = misfit(kind, x);
    const it = item({ type: kind, id: x.id }, x.name, wrong ? 'Cannot be the source of this event' : x.sub);
    if (wrong) it.tone = 'bad';
    if (x.off) { it.off = true; it.tone = 'off'; }
    // A camera says how it is, as in the trees, when the system status knows it.
    if (kind === 'cameras' && !x.off) { const c = cameraById(x.id) || cameraById(String(x.id).toLowerCase()); it.tone = CAM_TONE[c?.state] || ''; if (c?.state === 'disabled') it.off = true; }
    return it;
  }).sort(byNameOf);
  /** A tab's rows: the groups of its devices under "Groups", then the devices; one list, so a search finds both. */
  const items = async (kind) => {
    const sub = groupsOf(kind);
    // Groups that cannot be read hide no device.
    const [groups, own] = await Promise.all([sub ? read(sub).catch(() => []) : [], read(kind)]);
    if (!groups.length) return own;
    return [...groups.map((x) => ({ ...x, group: 'Groups' })), ...own.map((x) => ({ ...x, group: title(kind) }))];
  };
  let before = null;
  if (narrow) {
    const words = (await thingsOf('mipKinds').catch(() => [])).filter((k) => fitting.has(String(k.id).toLowerCase()))
      .map((k) => (k.sub && k.sub !== k.name ? `${k.name} items of ${k.sub}` : `${k.name} items`));
    before = h('p', { class: 'sec' }, words.length ? `Only ${words.join(' and ')} can be the source of this event.` : 'Only items of the plug-in this event comes from are listed.');
  }
  const r = await pickDialog({ title: heading, before, kinds: tabs.map((t) => ({ value: t, label: title(t) })), items, top, many, tickAll: false, sort: false,
    picked: new Set(links.keys()), placeholder: 'Search…', label: heading, need: many ? '' : 'Choose one.' });
  return r ? r.map((x) => links.get(x.id)).filter(Boolean).map(({ type, id }) => (id === undefined ? { type } : { type, id })) : null;
}

/**
 * Rows to edit `keys` of `values` by `defs`, in a `.group`: label on the left, control on the right. `change(key, value, ok)` is told
 * every change. `o.extra(key)` and `o.of(key)` go to `control`.
 */
export function rows(keys, values, defs, change, o = {}) {
  return keys.filter((k) => defs[k] && !defs[k].hidden).map((k) => h('div', { class: 'row' },
    h('span', { class: 'sec cam-key' }, o.label?.(k) || label(k)),
    h('span', { class: 'grow cam-ctl' }, control(k, defs[k], values[k], (v, ok) => change(k, v, ok), { extra: o.extra?.(k), of: o.of?.(k), label: o.label?.(k) }))));
}

/**
 * Draws the rows of `box` anew whenever it is called. The control that had the focus is gone with them: the same one of the
 * row of the same key or label gets it, at once and after a list that closes has given the focus to the one that is gone.
 */
export function filler(box) {
  const ROW = '[data-key], .row';
  const keyOf = (row) => row.dataset.key || row.querySelector('.cam-key')?.textContent || '';
  const controls = (row) => [...row.querySelectorAll('button, input, textarea, [tabindex="0"]')].filter((x) => !x.closest('[role="listbox"]'));
  const nowhere = () => !document.activeElement || document.activeElement === document.body;
  let last = null;
  box.addEventListener('focusin', (e) => { const row = e.target.closest(ROW); const n = row ? controls(row).indexOf(e.target) : -1; if (n >= 0) last = { key: keyOf(row), n }; });
  const back = () => {
    const row = nowhere() && last && [...box.querySelectorAll(ROW)].find((x) => keyOf(x) === last.key);
    if (row) { const all = controls(row); (all[last.n] || all[0])?.focus(); }
  };
  return (...rows) => { const had = !nowhere(); fill(box, ...rows); if (had) { back(); setTimeout(back, 0); } };
}

/**
 * A wizard in the frame of "Add hardware": numbered steps above, one panel, Cancel / Back / Next below. `steps` are
 * [{ title, build(again): node (built anew whenever the step is shown), leave?: async () => void (throws an Error whose message is said),
 * skip?: () => bool (a step that does not apply now), ready?: () => bool (Next is off until it says so; the step calls `again` when that changed) }].
 * The last step's button is `finish.label` and runs `finish.run()`; the dialog stays, turning, until it is done, and stays open with the
 * sentence should it fail. `start` opens it at that step. Resolves to what `finish.run` answered, or null when it was closed.
 * Cancel and Escape close it at once while nothing was typed or chosen in it (`typedIn`, as a form dialog counts it), and ask first
 * from then on; while it works it does not close.
 */
export function wizard({ title, steps, finish, start = 0 }) {
  return new Promise((resolve) => {
    let at = start;
    let busy = false;
    let result = null;
    const error = h('p', { class: 'form-error', hidden: true, role: 'alert' });
    const say = (text) => { error.textContent = text || ''; error.hidden = !text; };
    const list = h('ol', { class: 'wiz-steps', 'aria-label': 'Steps' }, steps.map((s, i) => h('li', {}, h('b', {}, String(i + 1)), h('span', {}, s.title))));
    const panel = h('div', { class: 'wiz-panel' });
    new MutationObserver(() => say('')).observe(panel, { childList: true, subtree: true }); // something was chosen since: what was said of it before no longer holds
    const cancel = h('button', { slot: 'foot', class: 'pill at-start', type: 'button' }, 'Cancel');
    const back = h('button', { slot: 'foot', class: 'pill', type: 'button' }, 'Back');
    const next = h('button', { slot: 'foot', class: 'pill primary', type: 'button' }, 'Next');
    const d = h('ak-dialog', { label: title, class: 'wiz wiz-short', fixed: true }, h('div', { class: 'wiz-top' }, list), panel, error, cancel, back, next);
    const foot = () => {
      [...list.children].forEach((li, i) => { li.className = steps[i].skip?.() ? 'skip' : i < at ? 'done' : i === at ? 'now' : ''; if (i === at) li.setAttribute('aria-current', 'step'); else li.removeAttribute('aria-current'); });
      back.hidden = at === 0 || steps.slice(0, at).every((s) => s.skip?.());
      back.disabled = cancel.disabled = busy;
      next.disabled = busy || steps[at].ready?.() === false;
      next.textContent = at === steps.length - 1 ? finish.label : 'Next';
      next.classList.toggle('busy', busy && at === steps.length - 1);
    };
    const show = (i) => { at = i; say(''); fill(panel, steps[at].build(() => { if (steps[i] === steps[at]) { foot(); keepFocus(next, next.disabled ? panel : null); } })); foot(); setTimeout(() => { const f = panel.querySelector('ak-field'); if (f && f.getAttribute('type') !== 'number') f.querySelector('input, textarea')?.focus(); else keepFocus(next, panel); }, 50); }; // a number first (a delay) is not focused: its bounds would show at once
    next.addEventListener('click', async () => {
      if (busy) return;
      busy = true; foot(); say('');
      try {
        await steps[at].leave?.();
        if (at < steps.length - 1) { let n = at + 1; while (n < steps.length - 1 && steps[n].skip?.()) n += 1; busy = false; show(n); return; }
        result = await finish.run();
        busy = false;
        d.close();
      } catch (e) { say(e.message); keepFocus(next); } finally { busy = false; foot(); }
    });
    back.addEventListener('click', () => { if (busy) return; let n = at - 1; while (n > 0 && steps[n].skip?.()) n -= 1; show(n); });
    const typed = typedIn(d);
    let asking = false;
    const leave = async () => {
      if (busy || asking) return;
      if (!typed()) { d.close(); return; }
      asking = true;
      try { if (await confirmDialog('What you entered here is lost.', { title: 'Close without finishing?', ok: 'Close', danger: true }) && !busy) d.close(); } finally { asking = false; }
    };
    cancel.addEventListener('click', leave);
    // An Escape that something inside took for itself (a calendar that gives up what is half typed) is not the wizard's; a list or a menu of the kit keeps its own.
    d.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !e.defaultPrevented) { e.preventDefault(); leave(); } });
    d.addEventListener('close', (e) => {
      if (e.target !== d || d.querySelector('dialog')?.open) return;
      setTimeout(() => d.remove(), 400);
      resolve(result);
    });
    document.body.append(d);
    show(start);
    d.open();
  });
}
