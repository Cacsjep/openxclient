// What Milestone's "?definitions" become on a page: a label, a control for one value, the entries of a
// part, and the two looks they are shown in: cards side by side, and a table to read whose value
// becomes a field when it is pressed. Used by the pages of devices and servers.
import { h, fill, truth, boolAs, numAs, labelled, when, icon, byName, toast } from './util.js';
import { go } from './nav.js';

export const HIDDEN = new Set(['id', 'relations', 'displayName', 'lastModified', 'createdDate', 'streamReferenceId', 'edgeTrackId']);
// Short words that are written in capitals wherever a key has them ("ptzCOMPort" is "PTZ COM port").
const ACRONYMS = ['PTZ', 'FPS', 'COM', 'OSD', 'GOP', 'TTL', 'SSM', 'HTTPS', 'HTTP', 'MAC', 'IP', 'ID', 'URL', 'TCP', 'UDP', 'RTSP', 'RTP', 'TLS', 'SRTP', 'NTP', 'DNS', 'IR', 'WDR', 'JPEG', 'MJPEG', 'MPEG', 'H264', 'H265', 'PIR', 'LED', 'API', 'XML', 'GUID', 'SD', 'HDMI', 'USB', 'ONVIF', 'DHCP'];
const UPPER = new Map(ACRONYMS.map((a) => [a.toLowerCase(), a]));
/**
 * A key of Milestone as a label: "ptzEnabled" is "PTZ enabled", "zFpsMode" is "Zipstream FPS mode",
 * "maxGOPSize" is "Max GOP size". A key that starts with an abbreviation has its first letter
 * small ("hTTPSPort", "mACAddress", "fPS"): that letter belongs to the capitals after it. Only
 * the keys of Zipstream start with a "z" that means it; "zOrder" is "Z order".
 */
export function label(key) {
  const words = key.replace(/^([a-z])(?=[A-Z]{2})/, (c) => c.toUpperCase()).replace(/^httpS(?=[A-Z])/, 'HTTPS').replace(/^z(?=Fps|Gop|Strength|Profile)/, 'Zipstream')
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/([A-Z]+)([A-Z][a-z])/g, '$1 $2').split(/[\s_]+/).filter(Boolean);
  return words.map((w, i) => UPPER.get(w.toLowerCase()) || (/^[A-Z0-9]+$/.test(w) ? w : i === 0 ? w[0].toUpperCase() + w.slice(1).toLowerCase() : w.toLowerCase())).join(' ');
}
/** The value of several things that do not have the same one. Its definition brings `differ(text, def)`, which asks for one, and `common`, the value most of them have. */
export const MIXED = '≠ different';
export const yes = (v) => (v === undefined || v === null ? '' : v ? 'Yes' : 'No');
export const day = (iso) => when(iso, 'near');
// A value of Milestone as a short text: what is nested or empty is left out.
/** What a device does while a failover server stands in for its recording server. */
export const DURING = [['FullSupport', 'Full support'], ['LiveOnly', 'Live only'], ['Disabled', 'Disabled']];
export const plain = (v) => (v === null || v === undefined || v === '' || typeof v === 'object' ? '' : typeof v === 'boolean' ? yes(v) : String(v));
export const fact = (text, value, cls = '') => (value === null || value === undefined || value === '' ? null : h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, text), h('span', { class: `grow cam-value ${cls}` }, value)));
/** What is only read, in two columns (`facts`): the name small above the value. `to`: the key of the page a press on the value opens. */
export const pair = (text, value, { to = '', cls = '' } = {}) => (value === null || value === undefined || value === '' ? null
  : h('div', {}, h('dt', {}, text), h('dd', { class: cls }, to ? h('button', { class: 'link', type: 'button', onclick: () => go(to) }, value) : value)));
export const facts = (...pairs) => { const list = pairs.flat(9).filter(Boolean); return list.length ? h('dl', { class: 'set-facts' }, list) : null; };
/** An id is not shown: this button copies it. Among the rows of `section` it stands at the end of the card's head. A page without a clipboard (not served over HTTPS) has `shownId` for it. */
export const copyId = (id) => (id && navigator.clipboard ? h('button', { class: 'pill tiny set-side', type: 'button', onclick: () => navigator.clipboard.writeText(id).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' })) }, 'Copy Id') : null);
export const shownId = (id) => (navigator.clipboard ? null : pair('Id', id, { cls: 'mono' }));

// ---------- cards: what belongs together, with an icon and a name; the switch it is about stands in its head

// The icon of a card by its title (of Milestone or ours); a title that is not here has the plain one.
const CARD_ICONS = { General: 'tune', Hardware: 'chip', Device: 'chip', Recording: 'play', Storage: 'database', Network: 'repeat',
  'Motion detection': 'pulse', Sensitivity: 'tune', Detection: 'search', 'Exclude regions': 'square', 'Privacy masking': 'lock', 'Client settings': 'camera', 'Related cameras': 'cctv',
  'Public address': 'shapes', Multicast: 'repeat', 'Address range': 'repeat', 'Port range': 'repeat', Datagrams: 'repeat', 'Failover groups': 'serverswap', 'Hot standby': 'serverswap', Port: 'repeat', Failover: 'serverswap',
  'Mobile server': 'server', Features: 'dashboard', 'Internet access': 'shapes', 'Video streaming': 'play', Logging: 'comment', Investigations: 'search', 'Export formats': 'output', 'Video Push': 'cctv', Notifications: 'bell',
  'Two-step verification': 'shield', 'Email provider': 'mail', 'Verification code': 'clock' };
/** A value that counts only while another is on, and that other one: it is hidden while it is off. */
const UNDER = { prebufferSeconds: 'prebufferEnabled', manualRecordingTimeoutMinutes: 'manualRecordingTimeoutEnabled', manualSensitivity: 'manualSensitivityEnabled',
  ptzDeviceID: 'ptzEnabled', ptzCOMPort: 'ptzEnabled', ptzProtocol: 'ptzEnabled', manualPTZTimeout: 'ptzEnabled', pausePatrollingTimeout: 'ptzEnabled', reservedPTZTimeout: 'ptzEnabled',
  httpSPort: 'httpSEnabled', httpSValidateCertificate: 'httpSEnabled', httpSValidateHostname: 'httpSEnabled', publicWebserverHostName: 'publicAccessEnabled', publicWebserverPort: 'publicAccessEnabled',
  AccessServerHttp: 'AccessCustomConfigEnabled', AccessServerHttps: 'AccessCustomConfigEnabled', AccessServerPort: 'AccessCustomConfigEnabled', AccessDynamicIpEnabled: 'AccessCustomConfigEnabled', AccessDisableDefaultAddress: 'AccessCustomConfigEnabled',
  AdaptiveStreamingMode: 'AdaptiveStreamingEnabled', ExportsViewOtherUsers: 'ExportsEnabled', ExportsLimitSizeEnabled: 'ExportsEnabled', ExportsLimitSizeMbValue: 'ExportsLimitSizeEnabled', ExportsRetentionPolicyEnabled: 'ExportsEnabled', ExportsRetentionTime: 'ExportsRetentionPolicyEnabled',
  ExportsIncludeTimestamps: 'ExportsEnableAvi', ExportsAviCodec: 'ExportsEnableAvi', ExportsAviBitrate: 'ExportsEnableAvi', MaintainDeviceRegistration: 'NotificationsEnabled' };
const LEADS = new Set(Object.values(UNDER));
/** The switches a whole card is about, where the switch is not called like the card. */
const HEADS = new Set(['ptzEnabled', 'httpSEnabled', 'publicAccessEnabled', 'AccessCustomConfigEnabled', 'ExportsEnabled', 'TwoStepsVerificationEnabled']);
/** Shows the rows of `box` whose switch is on, now and whenever one is changed. `all`: the rows, also one that gave its control to the head. */
function follow(box, all) {
  const leads = new Map(all.filter((r) => LEADS.has(r.dataset.k)).map((r) => [r.dataset.k, r]));
  if (!leads.size) return;
  const off = (r) => { const lead = leads.get(UNDER[r.dataset.k]); return !!lead && (!lead.isOn() || off(lead)); };
  const tell = () => { for (const r of all) if (leads.has(UNDER[r.dataset.k])) { r.hidden = off(r); if (r.hidden) r.forget(); } };
  box.addEventListener('change', tell);
  tell();
}
/** What a row of a value (`line`, or one of a table) says of itself, for `follow`. */
const known = (row, e, x) => {
  const edit = x.edit(e.part);
  row.dataset.k = e.k;
  if (UNDER[e.k]) row.classList.add('is-under');
  row.isOn = () => !/^(no|off|false|0)$/i.test(String(shown(edit.get(e.path) ?? e.v, e.def)));
  row.forget = () => edit.bad?.(e.path, false); // a field out of sight that shows no number must not hold the save up
  return row;
};
/** A card. `side`: what stands at the end of its head. */
export function card(title, body, { icon: name = CARD_ICONS[title] || 'tune', side = null, cls = '' } = {}) {
  return h('section', { class: `set-card ${cls}` }, h('div', { class: 'set-head' }, icon(name), h('span', { class: 'cap' }, title), h('span', { class: 'grow' }), side), h('div', { class: 'set-rows' }, body));
}
/** The cards of a form in two columns, each half the page, with thin lines between the rows (4.5.1): every argument is a column. */
export const columns = (...cols) => h('div', { class: 'conn-cols form-cols' }, cols.map((c) => h('div', {}, c)));
/** Cards beside each other, as many as there is room for. */
export const cards = (...list) => h('div', { class: 'set-cards' }, list);
/** A card of rows, or nothing without rows. The switch the rest goes by is in its head (not one marked `set-line`: that card is about more), and so is what is marked `set-side`. */
export const section = (title, ...rows) => rowCard(title, rows);
function rowCard(title, rows, name) {
  const list = rows.flat(9).filter(Boolean);
  if (!list.length) return null;
  const all = list.filter((r) => r.dataset.k);
  const lead = all.find((r) => !r.classList.contains('set-line') && (HEADS.has(r.dataset.k) || r.querySelector('.cam-key').textContent === title) && r.querySelector('ak-switch'));
  const side = list.filter((r) => r.classList.contains('set-side'));
  if (side.length === list.length) return null;
  const el = card(title, list.filter((r) => r !== lead && !side.includes(r)), { icon: name, side: [lead?.querySelector('.cam-ctl'), side] });
  follow(el, all);
  return el;
}
/** The entries of a tab in groups of their own: `rules` are [title, icon, what the key is like]; what none takes stays under the name Milestone gives. */
export function grouped(entries, rules = []) {
  const groups = new Map();
  for (const e of entries) {
    const [title, name] = rules.find(([, , like]) => like.test(e.k)) || [e.group || 'General'];
    if (!groups.has(title)) groups.set(title, { title, icon: name, list: [] });
    groups.get(title).list.push(e);
  }
  const place = (g) => (g.title === 'General' ? -1 : rules.findIndex(([t]) => t === g.title) + 1 || 99);
  // A value that goes by another one stands right after it.
  for (const g of groups.values()) {
    const under = (e) => g.list.find((o) => o.k === UNDER[e.k]);
    const way = (e) => (under(e) ? `${way(under(e))}\u0001${e.text}` : e.text);
    const head = (e) => (under(e) ? head(under(e)) : Number(HEADS.has(e.k)));
    g.list.sort((a, b) => head(b) - head(a) || byName(way(a), way(b)));
  }
  return [...groups.values()].sort((a, b) => place(a) - place(b) || byName(a.title, b.title));
}
/** The values of a group as rows, and a group as a card of them. */
export const groupRows = (g, x) => (g?.list || []).map((e) => line(e, x));
export const groupCard = (g, x) => (g ? rowCard(g.title, groupRows(g, x), g.icon) : null);
/** Groups as cards. */
export const groupCards = (groups, x) => cards(groups.map((g) => groupCard(g, x)));

// ---------- a table to read: a value is pressed to become a field

/**
 * The cell of one value: its words, and once pressed its control, until something was chosen, Enter or
 * the focus left it. Escape puts back what it was. A switch is always one. `after()` follows a change.
 */
export function cell(e, x, after = () => {}) {
  const edit = x.edit(e.part);
  const at = () => { const now = edit.get(e.path); return now === undefined ? e.v : now; };
  if (!edit.can || !settable(e.v, e.def)) return h('span', { class: 'set-said' }, e.def?.secret ? 'Not shown' : shown(e.v, e.def));
  if (e.def.valueType === 'bool' || typeof e.v === 'boolean') return control(e.k, e.v, e.def, e.path, edit, e.text);
  const box = h('span', { class: 'set-cell' });
  const button = () => h('button', { class: `set-val${at() === MIXED ? ' set-mixed' : edit.get(e.path) === undefined ? '' : ' changed'}`, type: 'button', 'aria-label': `${e.text}: ${shown(at(), e.def)}`, 'data-tip': e.def?.tip || null, onclick: () => (at() === MIXED ? ask() : open()) }, shown(at(), e.def));
  async function ask() {
    const r = await e.def.differ(e.text, e.def);
    if (!r) return;
    if (r.other) return void show(open());
    edit.set(e.path, r.value, e.v);
    fill(box, button());
    box.firstChild.focus();
    after();
  }
  function open() {
    const before = edit.get(e.path);
    const el = control(e.k, e.v, { ...e.def, open: true }, e.path, edit, e.text);
    const close = (focus) => {
      if (!box.contains(el) || edit.typed?.(e.path) !== undefined) return; // a number it does not take stays in sight
      fill(box, button());
      if (focus) box.firstChild.focus();
      after();
    };
    const typed = el.querySelector('ak-field, ak-slider'); // a choice is made with one press, these are not
    el.addEventListener('change', (ev) => { if (!typed && ev.target !== el) close(el.contains(document.activeElement)); });
    el.addEventListener('keydown', (ev) => {
      if (ev.key === 'Escape') {
        if (el.querySelector('ak-select')?.isOpen) return; // it closes its list first
        ev.preventDefault(); ev.stopPropagation();
        edit.bad?.(e.path, false);
        edit.set(e.path, before === undefined ? e.v : before, e.v);
        close(true);
      } else if (ev.key === 'Enter' && typed) { ev.preventDefault(); close(true); }
    });
    el.addEventListener('focusout', (ev) => { if (!el.contains(ev.relatedTarget)) setTimeout(() => { if (!el.contains(document.activeElement) && document.hasFocus()) close(false); }); });
    fill(box, el);
    return el;
  }
  const show = (el) => requestAnimationFrame(() => { const list = el.querySelector('ak-select'); (el.querySelector('input, button, [tabindex]') || el).focus(); list?.open?.(); });
  box.addEventListener('click', (ev) => { if (ev.target.closest('.set-val')) show(box.firstChild); });
  if (edit.typed?.(e.path) !== undefined) open(); else fill(box, button());
  return box;
}
/** Groups as small tables, name and value. */
export const groupTables = (groups, x) => h('div', { class: 'set-tables' }, groups.map((g) => {
  const rows = g.list.map((e) => known(h('tr', {}, h('th', { scope: 'row' }, e.text), h('td', {}, cell(e, x))), e, x));
  const el = h('section', {}, h('div', { class: 'cap' }, g.title), h('table', { class: 'set-table kv' }, h('tbody', {}, rows)));
  follow(el, rows);
  return el;
}));
const SETTABLE = ['enum', 'bool', 'int', 'double', 'slider', 'string'];
/**
 * Whether a value is a document of the driver (what a PTZ camera can do, its presets): a text
 * that starts with "<" and ends with ">", however short or odd. Milestone marks those as not
 * settable; one it does not mark stays read-only all the same, never a one-line field. A text
 * with a "<" somewhere in it ("Gate <north>") is none, and a property of the item itself (its
 * name, its description: `def.own`) never is, whatever it holds.
 */
function driverXml(v, def) {
  if (def?.own || typeof v !== 'string') return false;
  const t = v.trim();
  return t.length > 1 && t.startsWith('<') && t.endsWith('>');
}
const settable = (v, def) => !!def?.canSet && SETTABLE.includes(def.valueType) && !driverXml(v, def);
/** "true" and "false" as a choice of the driver are Yes and No, whatever it calls them. */
const optionName = (o) => (/^(true|false)$/i.test(String(o.displayName ?? o.value)) ? yes(truth(String(o.value))) : o.displayName || String(o.value) || 'None');
export const shown = (v, def) => {
  if (v === MIXED) return 'Different';
  if (typeof v === 'boolean') return yes(v);
  if (v === null || v === '' || v === undefined) return '–';
  if (driverXml(v, def)) return v.trim().length < 40 ? v.trim() : '(set by the driver)';
  const option = def?.options?.find((o) => String(o.value) === String(v));
  return option ? optionName(option) : def?.valueType === 'enum' && /^(true|false)$/i.test(String(v)) ? yes(truth(String(v))) : String(v);
};
/** Why a typed number cannot be saved, as a sentence, or nothing: the definition's least and largest value (text in the server's language too: "0,01"), and whole numbers where it takes only those. */
export function numberError(text, def, typed) {
  const n = Number(typed);
  if (String(typed).trim() === '' || !Number.isFinite(n)) return 'Type a number.';
  const [min, max] = [def?.MinValue, def?.MaxValue].map((x) => { const b = x === undefined || x === null || x === '' ? NaN : Number(String(x).replace(',', '.')); return Number.isFinite(b) ? b : null; });
  if ((min !== null && n < min) || (max !== null && n > max)) return min !== null && max !== null ? `${text} must be between ${min} and ${max}.` : min !== null ? `${text} must be at least ${min}.` : `${text} must be at most ${max}.`;
  if ((def?.whole || def?.valueType === 'int') && !Number.isInteger(n)) return `${text} takes whole numbers only.`;
  return '';
}

/**
 * One value: a field when Milestone lets it be set and this page saves its part, else a text.
 * `edit.get(path)` and `edit.set(path, value, original)` keep what was changed; `edit.bad(path, on)`
 * says that a field shows no number. A value goes back as it came: "30" as a text, "False" as "True".
 */
export function control(k, v, def, path, edit, text = label(k)) {
  if (!edit.can || !settable(v, def)) return h('span', { class: 'grow cam-value' }, def?.secret ? 'Not shown' : shown(v, def));
  if (v === MIXED) {
    if (!def.open && edit.get(path) === undefined && edit.typed?.(path) === undefined) return different(k, def, path, edit, text);
    return control(k, def.common, def, path, { ...edit, set: (p, value) => edit.set(p, value, MIXED) }, text);
  }
  const kind = def.valueType;
  const now = edit.get(path);
  const cur = now === undefined ? v : now;
  if (def.slider) {
    const el = labelled(h('ak-slider', { value: String(cur ?? def.MinValue), min: String(def.MinValue), max: String(def.MaxValue), step: String(def.StepValue || 1), class: 'cam-slide', 'data-tip': `${def.MinValue} to ${def.MaxValue}` }), text);
    el.addEventListener('change', (e) => { if (e.target === el) edit.set(path, numAs(v, Number(e.detail ?? el.value)), v); });
    return h('span', { class: 'grow cam-ctl' }, el);
  }
  if (kind === 'bool' || typeof v === 'boolean') {
    const el = h('ak-switch', { checked: truth(cur), 'aria-label': text });
    el.addEventListener('change', () => edit.set(path, boolAs(v, !!el.checked), v));
    return h('span', { class: 'grow cam-ctl' }, el);
  }
  if (kind === 'enum') {
    const options = [...(def.options || [])];
    // A value that is none of the choices is one more choice; no value at all (null) is "Not set".
    const unset = v === null || v === undefined;
    if (!options.some((o) => String(o.value) === String(cur))) options.unshift({ value: cur, displayName: cur === null || cur === undefined ? 'Not set' : String(cur) });
    const el = h('ak-select', { value: String(cur), 'aria-label': text, class: 'cam-in' }, options.map((o) => h('option', { value: String(o.value) }, optionName(o))));
    el.addEventListener('change', (e) => {
      if (e.target !== el) return;
      const picked = String(e.detail ?? el.value);
      // "Not set" chosen again is the value as it came (null), not the text "null".
      edit.set(path, unset && picked === String(v) ? v : typeof v === 'number' ? Number(picked) : picked, v);
    });
    return h('span', { class: 'grow cam-ctl' }, el);
  }
  const numeric = kind !== 'string';
  const none = v === null || v === undefined || v === '';
  const el = labelled(h('ak-field', { type: numeric ? 'number' : def.secret ? 'password' : 'text', autocomplete: def.secret ? 'new-password' : null, placeholder: def.secret ? 'Leave empty to keep' : null, value: String(cur ?? ''), 'aria-label': text, class: `cam-in${numeric ? '' : ' text'}`, min: def.MinValue ?? null, max: def.MaxValue ?? null, step: numeric ? (kind === 'double' ? 'any' : def.StepValue || '1') : null,
    maxlength: numeric ? null : def.maxLength ?? null, 'data-tip': def.tip || (numeric && def.MinValue !== undefined && def.MaxValue !== undefined ? `${def.MinValue} to ${def.MaxValue}` : null) }), text);
  el.addEventListener('input', () => {
    const t = String(el.value ?? '');
    if (!numeric || (none && t.trim() === '')) { el.error = ''; edit.bad?.(path, false); edit.set(path, none && t === '' ? v : t, v); return; }
    // A number that may be left out (`def.optional`) is taken away by emptying its field: sent as null.
    if (def.optional && t.trim() === '') { el.error = ''; edit.bad?.(path, false); edit.set(path, null, v); return; }
    // An emptied field is not the old number, and a number Milestone would refuse is not sent: the
    // field is marked and says why, and nothing is saved until it is put right.
    const why = numberError(text, def, t);
    el.error = why;
    edit.bad?.(path, !!why, t);
    if (!why) edit.set(path, numAs(v, t), v);
  });
  const half = numeric ? edit.typed?.(path) : undefined;
  if (half !== undefined) { el.value = half; el.error = numberError(text, def, half); }
  return h('span', { class: 'grow cam-ctl' }, el);
}

/** "Different": a press shows who has what, and takes one of these values or opens the field for another. */
function different(k, def, path, edit, text) {
  const box = h('span', { class: 'grow cam-ctl' }, h('button', { class: 'set-val set-mixed', type: 'button', 'aria-label': `${text}: Different`, onclick: async () => {
    const r = await def.differ(text, def);
    if (!r) return;
    if (!r.other) edit.set(path, r.value, MIXED);
    const next = control(k, MIXED, r.other ? { ...def, open: true } : def, path, edit, text);
    box.replaceWith(next);
    next.dispatchEvent(new Event('change', { bubbles: true })); // the rows that go by this one
    requestAnimationFrame(() => next.querySelector('input, button, [tabindex]')?.focus());
  } }, 'Different'));
  return box;
}

// What is not shown at all, per kind of page: values few people need. A text matches the key or its
// label, whatever the case; a pattern matches a part of either (both in small letters). Nothing is
// written for them and the search does not find them.
const among = (list) => (k) => { const key = k.toLowerCase(), text = label(k).toLowerCase(); return list.some((m) => (m instanceof RegExp ? m.test(key) || m.test(text) : key === m.toLowerCase() || text === m.toLowerCase())); };
// What a driver says its PTZ can do ("PTZ home support": yes or no) is no setting: PTZ control reads it from Milestone itself.
const PTZ_CAN = [/^ptzcenteronpositioninview$/, /^ptzcenterandzoomtorectangle$/, /^ptz\w*support$/, /^ptzipix$/, /^ptzuseptzdeviceid$/];
export const LEFT = {
  hardware: among([...PTZ_CAN, /multicast/, 'Absolute time', 'Zipstream Supported Type', 'OSD Metadata Type', 'Bandwidth', 'Serial number', 'Detected Model Name']),
  device: among([/multicast/]),
  camera: among([/^brightness$/, /^sharpness$/, /^contrast$/, /^saturation$/, /^white ?balance/, /^black ?and ?white ?mode$/, /^osd/, /multicast/, /^recorder/, /^camera ?name$/, ...PTZ_CAN]), // recorder…: the camera's own recorder; the name the driver keeps beside Milestone's (owner, 2026-12-26)
};
const NONE_LEFT = () => false;

// ---------- every value as an entry { tab, group, part, path, k, text, v, def }: what the purpose-made tabs and the search are built from

/** The entries of chosen properties: `spec` rows are [tab, group, key, text, what to add to the definition]. */
export function chosen(spec, part, o, defs, path = [0]) {
  return spec.filter(([, , key]) => o && o[key] !== undefined).map(([tab, group, key, text, over]) => ({ tab, group, part, path: [...path, key], k: key, text, v: o[key], def: { ...(defs || {})[key], own: true, ...over } }));
}

/** The entries of a whole part, however it is nested: the group is the way to the value. */
export function walked(tab, part, data, defs, left = NONE_LEFT) {
  const out = [];
  const walk = (o, d, path, group) => {
    for (const [k, v] of Object.entries(o || {})) {
      const def = (d || {})[k];
      if (HIDDEN.has(k) || def?.hidden || left(k)) continue;
      const under = (x, i) => [group, x.displayName || x.name || (i === undefined ? label(k) : `${label(k)} ${i + 1}`)].filter(Boolean).join(' › ');
      if (v === null || typeof v !== 'object') out.push({ tab, group, part, path: [...path, k], k, text: label(k), v, def });
      else if (!Array.isArray(v)) walk(v, def, [...path, k], under(v));
      else v.forEach((x, i) => { if (x && typeof x === 'object' && !('type' in x && 'id' in x && Object.keys(x).length === 2)) walk(x, (Array.isArray(def) ? def[i] || def[0] : null), [...path, k, i], under(x, i)); });
    }
  };
  (Array.isArray(data) ? data : []).forEach((o, i) => walk(o, Array.isArray(defs) ? defs[i] || defs[0] : defs, [i], ''));
  return out;
}

/** The label with the part that matches the search marked. */
function marked(text, low) {
  const at = low ? text.toLowerCase().indexOf(low) : -1;
  return at < 0 ? text : [text.slice(0, at), h('mark', {}, text.slice(at, at + low.length)), text.slice(at + low.length)];
}

/** A value as a row. An entry may bring its own control (`e.ctl()`). */
const line = (e, x, low = '') => known(h('div', { class: 'row' }, h('span', { class: 'sec cam-key', 'data-tip': e.def?.tip || null }, marked(e.text, low)), e.ctl ? h('span', { class: 'grow cam-ctl' }, e.ctl()) : control(e.k, e.v, e.def, e.path, x.edit(e.part), e.text)), e, x);
/**
 * A setting as a sentence: the switch it goes by (`lead`, an entry), then words with the field of a value among them (`parts`:
 * texts and entries): "[on] Keep the [3] seconds before" (4.5.1). Field and switch are those of `control`. While the switch is
 * off the value is dimmed and cannot be changed, and a field that shows no number does not hold the save up; the sentence stays
 * to read. Nothing without the entry of the switch; without the entry of a value the switch is a row like any other.
 */
export function sentence(parts, lead, x) {
  if (!lead) return null;
  if (parts.some((p) => !p)) return line(lead, x);
  const values = parts.filter((p) => typeof p !== 'string').map((e) => ({ e, el: h('span', { class: 'stc-val' }, control(e.k, e.v, e.def, e.path, x.edit(e.part), e.text)) }));
  const row = h('div', { class: 'row stc' }, control(lead.k, lead.v, lead.def, lead.path, x.edit(lead.part), lead.text),
    h('span', { class: 'stc-words' }, parts.map((p) => (typeof p === 'string' ? h('span', {}, p) : values.find((v) => v.e === p).el))));
  const edit = x.edit(lead.part);
  const tell = () => {
    const off = /^(no|off|false|0)$/i.test(String(shown(edit.get(lead.path) ?? lead.v, lead.def)));
    for (const { e, el } of values) {
      const field = el.querySelector('ak-field');
      const was = el.inert;
      el.classList.toggle('off', off); el.inert = off;
      if (off) { x.edit(e.part).bad?.(e.path, false); if (field) field.error = ''; } else if (was) field?.dispatchEvent(new Event('input')); // what it shows is looked at again
    }
  };
  row.addEventListener('change', tell);
  tell();
  return row;
}
/** The entries of one group of a tab as rows. */
export const rowsOf = (entries, tab, group, x) => entries.filter((e) => e.tab === tab && e.group === group).map((e) => line(e, x));
/** What the search found over all tabs: one list, grouped by tab and group, every hit still a field. */
export function found(entries, term, x) {
  const low = term.toLowerCase();
  const hits = entries.filter((e) => [e.text, e.k, shown(x.edit(e.part).get(e.path) ?? e.v, e.def)].some((t) => String(t).toLowerCase().includes(low)));
  if (!hits.length) return h('p', { class: 'hint cam-none' }, 'No setting matches');
  const groups = new Map();
  for (const e of hits.slice(0, 200)) { const where = [e.tab, e.group].filter(Boolean).join(' › '); if (!groups.has(where)) groups.set(where, []); groups.get(where).push(e); }
  return [cards([...groups].map(([where, list]) => card(where, list.map((e) => line(e, x, low)), { icon: 'search' }))),
    hits.length > 200 ? h('p', { class: 'hint' }, `${hits.length - 200} more. Narrow the search.`) : null];
}
