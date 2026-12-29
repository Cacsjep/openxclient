// XRules, the form of one node, which its dialog shows (xdialog.js): its parameters, in parts where a kind has several,
// and the names it is labelled with (the service looks no names up). The events and their sources are read by rule
// look-aheads, which make nothing; who sees it and what is shown go by the one picker.
import { h, icon, fill, when, choiceChips, byName, debounce, copyText } from './util.js';
import { unfilled } from './ui.js';
import { get, post } from './api.js';
import { S, onReset } from './state.js';
import { control, names as linkNames, learn, choiceWords, thingsOf, pickLinks, filler, formRow, chooser, ALL_GROUPS } from './fields.js';
import { pickEvent, pickDialog, topicOf, userItems } from './picker.js';
import { nodeWords, SIGN_INS, ICONS } from './xcanvas.js';
import { lower, ruleDay, nodeKind, pickNames, RELATIONS } from './xwords.js';
import { connectorName, kindOf, pickPoint, shownName } from './xpoints.js';
import { keeps } from './xsecret.js';
import { problems, META, MQTT } from './xcheck.js';
import { pickFromRecordings } from './xmeta.js';
import { xconnectorsList, xconnectorsError, whenXConnectorsChange } from './xstore.js';
import { addressOf, editConnector } from './xconnectors.js';

export const LABEL_AT_MOST = 60;
const cut = (text) => String(text || '').replace(/\s+/g, ' ').trim().slice(0, LABEL_AT_MOST);
const nameById = (id) => linkNames.get(lower(id)) || '';

// ---------- the names of what a node has chosen
//
// The service looks none up: a node has the `label` the page gave it when something was chosen, and a rule made another
// way has none. The lists the page has say the name of now; the label stands in while a list is not there or the thing
// is gone.

let points = []; // the data points, as the page last had them
let eventNames = new Map(); // id → { name, group }
let viewNames = new Map(); // id → { name, sub }
export const usePoints = (list) => { points = list; };
const pointOf = (id) => points.find((p) => lower(p.id) === lower(id));
const connectorOf = (id) => (xconnectorsList() || []).find((c) => lower(c.id) === lower(id));
/** { kind, unit } of the data point a node names, or null. */
export const pointSays = (node) => { const p = node?.point && pointOf(node.point); return p ? { kind: kindOf(p), unit: p.unit || '' } : null; };

/** Who sees what a wall node shows, in short. */
function whoWords(who) {
  const users = who?.users || [];
  const groups = who?.groups || [];
  const one = users.length === 1 && (S.data.users || []).find((u) => lower(u.sid) === lower(users[0]));
  return [users.length ? (one ? one.displayName : `${users.length} ${users.length === 1 ? 'user' : 'users'}`) : '',
    groups.length ? `${groups.length} ${groups.length === 1 ? 'group' : 'groups'}` : ''].filter(Boolean).join(' and ');
}

/** What the list knows of the data point a node names; nothing while it is not there. Never stored. */
function pointFacts(node) {
  const p = node.point && pointOf(node.point);
  return p ? { pointName: p.name, connectorName: connectorName(p), of: kindOf(p), sourced: !!p.source, built: p.source?.what } : {};
}

/** The node with the names the lists have, for the canvas and the menus; never stored. */
export function named(node) {
  const as = (name, label = name) => (name ? { ...node, label: cut(label) } : node);
  switch (node.kind) {
    case 'event': return as(eventNames.get(lower(node.event))?.name);
    case 'bookmark': { const name = node.camera && nameById(node.camera); return as(name, `Bookmark on ${name}`); }
    case 'trigger': return as(node.event && nameById(node.event));
    case 'output': return as(node.output && nameById(node.output));
    case 'record': return as(node.camera && nameById(node.camera));
    case 'modbus': case 'modbusWrite': case 'mqtt': case 'mqttSend': { const c = node.connector && connectorOf(node.connector); return c ? { ...node, connectorName: c.name } : node; }
    case 'metadata': { const name = node.device && nameById(node.device); return name ? { ...node, deviceName: name } : node; }
    case 'compare': case 'point': { const p = node.point && pointOf(node.point); return p ? { ...as(shownName(p)), ...pointFacts(node) } : node; }
    case 'changed': return { ...node, ...pointFacts(node) };
    case 'wall': {
      const s = node.show || {};
      const view = s.kind === 'xview' ? viewNames.get(lower(s.id))?.name || node.label?.replace(/^Show /, '') || '' : '';
      const what = view || (s.kind === 'cameras' ? (s.cameras || []).map(nameById).filter(Boolean).join(', ') : '');
      return { ...node, label: what ? cut(`Show ${what}`) : node.label, shown: { view, to: whoWords(node.who) } };
    }
    default: return node;
  }
}

/** Reads the lists that name what these nodes have chosen; `arrived()` after each. What was read is not read again. */
export function learnNames(nodes, arrived) {
  const has = (test) => nodes.some(test);
  const say = (p) => p.then(arrived, () => {});
  if (has((n) => n.kind === 'event' && n.event && !eventNames.has(lower(n.event)))) say(events().names());
  const unknown = (id) => id && !nameById(id);
  if (has((n) => ((n.kind === 'bookmark' || n.kind === 'record') && unknown(n.camera)) || (n.kind === 'wall' && (n.show?.cameras || []).some(unknown)))) say(thingsOf('cameras'));
  if (has((n) => n.kind === 'trigger' && unknown(n.event))) say(thingsOf('userDefinedEvents'));
  if (has((n) => n.kind === 'output' && unknown(n.output))) say(thingsOf('outputs'));
  if (has((n) => n.kind === 'metadata' && unknown(n.device))) say(thingsOf('metadata'));
  if (has((n) => n.kind === 'wall' && n.show?.kind === 'xview' && n.show.id && !viewNames.has(lower(n.show.id)))) say(readViews());
}

/** What a node is called in menus, toasts and the log: its name, else its own words. */
export const titleOf = (node) => { const n = named(node); return n.label || nodeWords(n).title; };

/** The words of a node on the canvas: a schedule's label would say its times twice. `nodes` are all of the rule. */
export const describe = (node, nodes) => nodeWords(node.kind === 'schedule' ? { ...node, label: '' } : named(node), nodes);

// ---------- the events of Milestone, by group, read once for a user

let catalogue = null;
onReset(() => { catalogue = null; views = null; points = []; eventNames = new Map(); viewNames = new Map(); });

/**
 * { groups(), eventsOf(group), cache (group → promise of its events, as `pickEvent` keeps them), names() → Map of an
 * event's id in small letters to { name, group } }.
 */
export function events() {
  if (catalogue) return catalogue;
  const cache = new Map();
  const draft = (values) => post('rules/draft', { values: { name: 'XRules', startRuleType: 'Event', ...values } });
  let groups = null;
  let all = null;
  const made = {
    cache,
    draft,
    groups() {
      groups ||= draft({}).then((r) => (r.definitions?.startEventGroup?.options || []).map((o) => ({ value: String(o.value), label: choiceWords(o) })));
      groups.catch(() => { groups = null; });
      return groups;
    },
    eventsOf: async (g) => (await draft({ startEventGroup: g })).definitions?.startEventType?.options?.map((o) => ({ value: String(o.value), label: choiceWords(o) })) || [],
    names() {
      all ||= (async () => {
        const out = new Map();
        // One after another, as the picker reads them.
        for (const g of await made.groups()) {
          if (!cache.has(g.value)) { const p = made.eventsOf(g.value); cache.set(g.value, p); p.catch(() => cache.delete(g.value)); }
          for (const e of await cache.get(g.value).catch(() => [])) out.set(lower(e.value), { name: topicOf(e.label).name, group: g.value });
        }
        if (catalogue === made) eventNames = out;
        return out;
      })();
      all.catch(() => { all = null; });
      return all;
    },
  };
  catalogue = made;
  return made;
}

// ---------- the views of XProtect

let views = null; // a promise of Map id → { name, sub }
function readViews() {
  if (!views) {
    views = get('viewing/xprotect').then((r) => {
      const out = new Map();
      const walk = (list, path) => { for (const g of list || []) { const at = [...path, g.name]; for (const v of g.views || []) out.set(lower(v.id), { id: String(v.id), name: v.name, sub: at.join(' / ') }); walk(g.groups, at); } };
      walk(r.groups, []);
      viewNames = out;
      return out;
    }, () => { views = null; return new Map(); });
  }
  return views;
}

// ---------- the pieces of the form
//
// A part is a caption over rows; a row is a label and its controls, in one grid for all (app.css); what there is
// several of is a table. `ui.mark(field, control)` shows what is wrong with a field below it (`problems` of xcheck.js),
// `ui.noted(field)` is the place of that sentence where the control has none.

const row = (label, ...controls) => formRow(label, h('div', { class: 'xr-control' }, ...controls));

/** One part of the form, with its caption where a kind has several; nothing where it has no rows. */
function sect(caption, ...rows) {
  const list = rows.flat(Infinity).filter(Boolean);
  return list.length ? h('section', { class: 'xr-sect' }, caption ? h('div', { class: 'cap' }, caption) : null, h('div', { class: 'set-rows xr-rows' }, list)) : null;
}

/** A table of what there are several of: `rows` are { key, cells }, the last cell the button that takes one out. */
const table = (heads, rows) => (rows.length ? h('table', { class: 'xr-table' },
  h('thead', {}, h('tr', {}, heads.map((t) => h('th', {}, t)), h('th', {}))),
  h('tbody', {}, rows.map((r) => h('tr', { 'data-key': r.key }, r.cells.map((c) => h('td', {}, c)))))) : null);

/** A line of text; `set` is told every change. */
function field(label, value, set, more = {}) {
  const el = h('ak-field', { 'aria-label': label, value: value || '', ...more });
  el.addEventListener('input', () => set(String(el.value || '')));
  return el;
}

/** A number with its unit. An empty field is `null` where `empty` says it may be, else it is not taken. */
function number(ui, label, key, value, set, { min, max, unit = null, empty = false } = {}) {
  const el = field(label, String(value ?? ''), (text) => {
    if (text === '') { if (empty) set(null); return; }
    if (Number.isFinite(Number(text))) set(Number(text));
  }, { type: 'number', unit, 'data-tip': min !== undefined && max !== undefined ? `${min} to ${max}` : null });
  return row(label, ui.mark(key, el, () => (!empty && (el.value === '' || !Number.isFinite(Number(el.value))) ? 'Type a number.' : '')));
}

/** A choice of a few, as a select; `more` stands below it. */
function choice(label, options, value, set, ...more) {
  const select = h('ak-select', { value: String(value ?? ''), 'aria-label': label }, options.map(([v, text]) => h('option', { value: v }, text)));
  select.addEventListener('change', (e) => { if (e.target === select) set(String(e.detail ?? select.value)); });
  return row(label, select, ...more);
}

function time(label, value, set) {
  const el = h('ak-date', { type: 'time', value, label });
  el.addEventListener('change', () => { const t = String(el.value || '').slice(0, 5); if (/^\d\d:\d\d$/.test(t)) set(t); });
  return row(label, el);
}

/** The name the node has on the canvas. */
const nameRow = (ui, now, set) => row('Name', ui.mark('label', field('Name', now().label, (v) => set({ label: v.slice(0, LABEL_AT_MOST) || undefined }), { maxlength: String(LABEL_AT_MOST) })));

/** The button that takes one of several out. */
const removeButton = (what, remove) => h('button', { class: 'pill tiny icon', type: 'button', title: `Remove ${what}`, 'aria-label': `Remove ${what}`, onclick: remove }, icon('close'));

/** The button below the last of them. */
const addOne = (text, add) => h('button', { class: 'pill tiny xr-add-one', type: 'button', onclick: add }, text);

/** The seven days as toggles; none pressed is every day. */
function days(list, set) {
  const on = new Set(list || []);
  return row('Days', h('span', { class: 'chips days', role: 'group', 'aria-label': 'Days, none pressed is every day' }, [1, 2, 3, 4, 5, 6, 7].map((d) => {
    const b = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': String(on.has(d)), 'aria-label': ruleDay(d, 'long') }, ruleDay(d));
    b.addEventListener('click', () => {
      if (on.has(d)) on.delete(d); else on.add(d);
      b.setAttribute('aria-pressed', String(on.has(d)));
      set([...on].sort((a, b) => a - b));
    });
    return b;
  })));
}

/** One link ({type, id}) chosen in the one picker, with its name. */
function oneThing({ label, type, id, pick, alive, more = [] }) {
  const said = () => (id ? nameById(id) || 'Gone' : 'None');
  const box = chooser(said(), `Choose the ${label.toLowerCase()}`, async () => {
    const r = await pickLinks({ title: label, types: [type], many: false, picked: id ? [{ type, id }] : [] });
    if (!alive() || !r?.[0]?.id) return;
    id = lower(r[0].id);
    box.querySelector('.link-said').textContent = said();
    pick(id, nameById(id));
  });
  // The names are learned from the list of its kind.
  if (id && !nameById(id)) thingsOf(type).then(() => { box.querySelector('.link-said').textContent = said(); }, () => {});
  return row(label, box, ...more);
}

/** What a "Compare" or "Data point" node holds when a data point of another kind is chosen. */
const FRESH = {
  compare: { number: { is: 'atleast', value: 1, text: undefined }, switch: { is: 'on', value: undefined, text: undefined }, text: { is: 'exactly', text: '', value: undefined } },
  point: { number: { op: 'up', value: 1, text: undefined, from: undefined }, switch: { op: 'on', value: undefined, text: undefined, from: undefined }, text: { op: 'set', text: '', value: undefined, from: undefined } },
};

// ---------- the editors, by kind. `now()` is the node as the canvas has it, `set(patch)` changes it.

const SHOWS = [['cameras', 'Cameras', 'cctv'], ['xview', 'View', 'dashboard'], ['blank', 'Nothing', 'square'], ['back', 'What showed before', 'history']];

function eventRows(now, set, put, alive, ui) {
  const cat = events();
  let def = null; // the definition of the sources this event may have
  const sourcesOf = async () => {
    const node = now();
    def = null;
    if (!node.event) return;
    // A rule made another way names no group: the list of the events has it.
    const group = node.group || (await cat.names()).get(lower(node.event))?.group;
    if (!group) return;
    const r = await cat.draft({ startEventGroup: group, startEventType: node.event });
    learn(r.names);
    def = r.definitions?.startEventSources || null;
    // Names of what is chosen already.
    await Promise.all([...new Set((now().sources || []).map((s) => s.type))].map((t) => thingsOf(t).catch(() => null)));
  };
  let failed = '';
  const draw = () => {
    const node = now();
    const name = eventNames.get(lower(node.event))?.name || node.label || (node.event ? 'Unknown event' : 'None');
    put(
      sect(null, row('Event', chooser(name, 'Choose the event', async () => {
        try {
          const r = await pickEvent({ title: 'Event', groups: await cat.groups(), eventsOf: cat.eventsOf, cache: cat.cache, now: { group: node.group, type: node.event } });
          if (!alive() || !r || (r.group === node.group && lower(r.type) === lower(node.event))) return;
          linkNames.set(lower(r.type), r.label);
          set({ group: r.group, event: lower(r.type), sources: [], label: cut(r.label) });
          await sourcesOf();
          failed = '';
        } catch (e) { failed = e.message; }
        draw();
      })),
      node.event && def ? row('Sources', control('startEventSources', def, node.sources, (x) => { set({ sources: (Array.isArray(x) ? x : x ? [x] : []).map(({ type, id }) => (id === undefined ? { type } : { type, id: lower(id) })) }); }, { none: 'Any', label: 'Sources' }), ui.noted('sources')) : null,
      failed ? h('p', { class: 'xr-note bad' }, failed) : null));
  };
  draw();
  if (now().event) sourcesOf().then(draw, (e) => { failed = e.message; draw(); });
}

function wallRows(now, set, put, alive, ui) {
  const users = S.data.users || [];
  const userGroups = S.data.groups || [];
  const userName = (id) => users.find((u) => lower(u.sid) === lower(id))?.displayName || 'A user that is gone';
  const groupName = (id) => userGroups.find((g) => lower(g.id) === lower(id))?.name || 'A user group that is gone';
  // The pickers mark what is chosen by their own spelling of an id.
  const spelled = (ids, items) => new Set(ids.map((id) => items.find((x) => lower(x.id) === lower(id))?.id ?? id));
  let shown = viewNames;
  const viewName = (id) => shown.get(lower(id))?.name || '…';
  const relabel = () => {
    const s = now().show;
    const what = s.kind === 'xview' ? (s.id ? viewName(s.id) : '') : s.kind === 'cameras' ? s.cameras.map((c) => nameById(c) || 'a camera').join(', ') : '';
    set({ label: what && what !== '…' ? cut(`Show ${what}`) : '' });
  };
  const show = (patch) => { set({ show: { ...now().show, ...patch } }); relabel(); };
  const who = (patch) => set({ who: { ...now().who, ...patch } });
  const draw = () => {
    const node = now();
    const w = node.who;
    const s = node.show;
    let more = null;
    if (s.kind === 'cameras') {
      more = [row('Cameras', control('cameras', { valueType: 'pathList', type: ['cameras'], canSet: true }, s.cameras.map((id) => ({ type: 'cameras', id })), (x) => {
        show({ cameras: (Array.isArray(x) ? x : x ? [x] : []).filter((l) => l.id && !Object.values(ALL_GROUPS).some(([g]) => g === l.id)).map((l) => lower(l.id)) });
      }, { label: 'Cameras' }), ui.noted('cameras')),
      number(ui, 'Into cell', 'cell', s.cell, (n) => show({ cell: n }), { min: 1, max: 64, empty: true })];
    } else if (s.kind === 'xview') {
      more = row('View', chooser(s.id ? viewName(s.id) : 'None', 'Choose the view', async () => {
        views = null;
        shown = await readViews();
        if (!alive()) return;
        const items = [...shown.values()].map((v) => ({ id: v.id, name: v.name, sub: v.sub, icon: 'dashboard' })).sort((a, b) => byName(a.name, b.name));
        const p = await pickDialog({ title: 'View', many: false, picked: spelled(s.id ? [s.id] : [], items), items, placeholder: 'Search views…', label: 'Views', need: 'Choose a view.' });
        if (p?.[0]) { show({ id: lower(p[0].id) }); draw(); }
      }));
    }
    put(
      sect('Who sees it', row('Users', chooser(w.users.map(userName).join(', ') || 'None', 'Choose the users', async () => {
        const items = userItems(users);
        const r = await pickDialog({ title: 'Users', many: true, picked: spelled(w.users, items), items, placeholder: 'Search users…', label: 'Users', sort: false });
        if (r) { who({ users: r.map((x) => x.id) }); draw(); }
      })),
      row('User groups', chooser(w.groups.map(groupName).join(', ') || 'None', 'Choose the user groups', async () => {
        const items = userGroups.map((g) => ({ id: String(g.id), name: g.name, icon: 'group' }));
        const r = await pickDialog({ title: 'User groups', many: true, picked: spelled(w.groups, items), items, placeholder: 'Search user groups…', label: 'User groups' });
        if (r) { who({ groups: r.map((x) => x.id) }); draw(); }
      }), ui.noted('who'))),
      sect('What it shows', row('Shows', choiceChips(SHOWS, s.kind, (k) => { if (k === now().show.kind) return; show({ kind: k, id: '', cameras: [], cell: null }); draw(); }, 'What it shows')),
      more,
      number(ui, 'For', 'for', node.for, (n) => set({ for: n }), { min: 5, max: 86400, unit: 's', empty: true })));
  };
  draw();
  const s = now().show;
  if (s.kind === 'xview') readViews().then((all) => { shown = all; draw(); });
  if (s.kind === 'cameras' && s.cameras.some((c) => !nameById(c))) thingsOf('cameras').then(draw, () => {});
}

/** A choice among the values the rule names. */
const pickChoice = (ui, key, names, name, set) => choice('Picked value', [['', 'Choose…'], ...(name && !names.includes(name) ? [[name, 'Gone']] : []), ...names.map((x) => [x, x])], name, set, ui.noted(key));

// ---------- the two Modbus nodes

const READ_TABLES = [['coil', 'Coil'], ['input', 'Discrete input'], ['holding', 'Holding register'], ['inputRegister', 'Input register']];
const WRITE_TABLES = [['coil', 'Coil'], ['holding', 'Holding register']];
const TYPES = ['uint16', 'int16', 'uint32', 'int32', 'float32'].map((t) => [t, t]);
const ORDERS = [['high', 'High word first'], ['low', 'Low word first']];
const NEW_CONNECTOR = 'new';

/** The connector of the node, one of a `kind`, and the way to make one over this dialog. */
function connectorRows(kind, now, set, connectors, alive, draw) {
  const id = now().connector;
  const all = connectors();
  const list = (all || []).filter((c) => c.kind === kind);
  const chosen = list.find((c) => lower(c.id) === lower(id));
  const options = [['', 'Choose…'], ...(id && !chosen ? [[id, all ? 'Gone' : '…']] : []), ...list.map((c) => [c.id, c.enabled ? c.name : `${c.name} (off)`]), [NEW_CONNECTOR, 'New connector…']];
  return [choice('Connector', options, chosen?.id || id, async (v) => {
    if (v !== NEW_CONNECTOR) { set({ connector: v }); draw(); return; }
    draw(); // the choice stays as it was until one is made
    const made = await editConnector(null, kind);
    if (made && alive()) { set({ connector: made.id }); draw(); }
  }),
  chosen ? (addressOf(chosen) === chosen.name ? null : h('p', { class: 'xr-note sec' }, addressOf(chosen))) : !all && xconnectorsError() ? h('p', { class: 'xr-note bad' }, xconnectorsError()) : null];
}

/** "Modbus value" and "Write to Modbus"; `names` are the values the rule names, `connectors()` the connectors as read. */
function modbusRows(kind, now, set, put, names, ui, connectors, alive) {
  const reads = kind === 'modbus';
  const draw = () => {
    const node = now();
    const bits = node.table === 'coil' || node.table === 'input';
    const wide = ['uint32', 'int32', 'float32'].includes(node.type);
    const whole = (label, key, min, max, unit) => number(ui, label, key, node[key], (v) => set({ [key]: v }), { min, max, unit });
    const tableRow = choice('Table', reads ? READ_TABLES : WRITE_TABLES, node.table, (v) => {
      // What a write takes goes with its table.
      set(reads ? { table: v } : { table: v, type: 'uint16', order: 'high', factor: 1, from: undefined, ...(v === 'coil' ? { to: 'on', value: undefined } : { to: undefined, value: 0 }) });
      draw();
    });
    const registers = bits ? null : [
      choice('Type', TYPES, node.type, (type) => { set({ type }); draw(); }),
      wide ? choice('Word order', ORDERS, node.order, (order) => set({ order })) : null,
      number(ui, 'Factor', 'factor', node.factor, (factor) => set({ factor })),
    ];
    let more;
    if (reads) {
      const always = node.fires === 'always';
      more = [whole('Every', 'every', always ? 2 : 1, 3600, 's'),
        always ? h('p', { class: 'xr-note sec' }, 'At every reading: every 2 s or more.') : null,
        choice('Starts', [['change', 'When the value changes'], ['always', 'At every reading']], node.fires, (fires) => {
          set({ fires, ...(fires === 'always' && now().every < 2 ? { every: 2 } : {}) });
          draw();
        }),
        row('Value name', ui.mark('valueName', field('Value name', node.name, (v) => set({ name: v }), { maxlength: '24' })))];
    } else if (bits) {
      const from = names.length || node.from !== undefined ? [['from', 'A picked value']] : [];
      more = [choice('Writes', [['on', 'On'], ['off', 'Off'], ...from], node.to || 'on', (to) => { set({ to, from: to === 'from' ? now().from ?? '' : undefined }); draw(); }),
        node.to === 'from' ? pickChoice(ui, 'from', names, node.from, (v) => { set({ from: v }); draw(); }) : null];
    } else {
      const picked = node.from !== undefined;
      more = [names.length || picked ? choice('Takes', [['fixed', 'A fixed value'], ['pick', 'A picked value']], picked ? 'pick' : 'fixed', (v) => {
        if ((v === 'pick') === (now().from !== undefined)) return;
        set(v === 'pick' ? { from: '', value: undefined } : { from: undefined, value: 0 });
        draw();
      }) : null,
      picked ? pickChoice(ui, 'from', names, node.from, (v) => { set({ from: v }); draw(); }) : number(ui, 'Value', 'value', node.value, (value) => set({ value }))];
    }
    put(
      sect('Node', nameRow(ui, now, set)),
      sect('Device', connectorRows('modbus', now, set, connectors, alive, draw), whole('Unit', 'unit', 0, 255)),
      sect('Register', tableRow,
        whole('Address', 'address', 0, 65535),
        h('p', { class: 'xr-note sec' }, 'The address as it is sent: the first is 0. Many manuals count from 1, or write 40001 for holding register 0.'),
        registers),
      sect(reads ? 'Reading' : 'Value', more));
  };
  draw();
  return { redraw: draw };
}

// ---------- the two MQTT nodes

const MQTT_PICKED_FROM = [['json', 'JSON path'], ['text', 'Whole message'], ['topic', 'Topic level']];
const QOS = [['0', '0: at most once'], ['1', '1: at least once']];
const MQTT_BODIES = [['text', 'Text'], ['json', 'JSON']];

/** A switch in a row of the form. */
function toggle(label, on, set) {
  const el = h('ak-switch', { checked: on ? true : null, 'aria-label': label });
  el.addEventListener('change', () => set(!!el.checked));
  return row(label, el);
}

/** "MQTT message arrives" and "Send MQTT message". */
function mqttRows(kind, now, set, put, names, ui, connectors, alive) {
  const topicRow = (placeholder) => row('Topic', ui.mark('topic', field('Topic', now().topic, (v) => set({ topic: v }), { maxlength: String(MQTT.topic), placeholder })));
  const qosRow = () => choice('QoS', QOS, String(now().qos || 0), (v) => set({ qos: Number(v) }));
  const draw = () => {
    const node = now();
    const broker = sect('Broker', connectorRows('mqtt', now, set, connectors, alive, draw));
    if (kind === 'mqttSend') {
      put(
        sect('Node', nameRow(ui, now, set)),
        broker,
        sect('Message', topicRow('site/alarm'),
          choice('Message is', MQTT_BODIES, node.content || 'text', (content) => set({ content })),
          row('Message', ui.mark('body', field('Message', node.body, (v) => set({ body: v }), { rows: '5', maxlength: '8192' }))),
          places('in the topic and the message', names),
          qosRow(),
          toggle('Retain', node.retain, (retain) => set({ retain }))));
      return;
    }
    const picks = node.picks || [];
    const change = (list) => set({ picks: list.length ? list : undefined });
    const alter = (i, patch) => change((now().picks || []).map((x, at) => (at === i ? { ...x, ...patch } : x)));
    const source = (x, i) => {
      const select = tableSelect(`Where value ${i + 1} is taken from`, MQTT_PICKED_FROM, x.from, (from) => {
        // A path into the message and the number of a level are not the same thing.
        alter(i, { from, path: '' });
        draw();
      });
      return select;
    };
    put(
      sect('Node', nameRow(ui, now, set)),
      broker,
      sect('Message', topicRow('site/+/door'),
        h('p', { class: 'xr-note sec' }, '+ stands for one level, # at the end for all below.'),
        qosRow()),
      sect('Values', table(['Name', 'Taken from', 'Path'], picks.map((x, i) => ({
        key: `value-${i}`,
        cells: [ui.mark(`pickName:${i}`, field(`Name of value ${i + 1}`, x.name, (v) => alter(i, { name: v }), { maxlength: '24', placeholder: 'Name' })),
          source(x, i),
          x.from === 'text' ? null : ui.mark(`pickPath:${i}`, field(x.from === 'json' ? `JSON path of value ${i + 1}` : `Topic level of value ${i + 1}`, x.path, (v) => alter(i, { path: v }),
            x.from === 'json' ? { maxlength: '200', placeholder: 'sensors.temp' } : { maxlength: '3', placeholder: 'All' })),
          removeButton(`value ${i + 1}`, () => { change(now().picks.filter((_, at) => at !== i)); draw(); })],
      }))), ui.noted('picks'),
      picks.length < PICKS_AT_MOST ? addOne('Add a value', () => { change([...(now().picks || []), { name: '', from: 'json', path: '' }]); draw(); }) : null));
  };
  draw();
  return { redraw: draw };
}

// ---------- "Metadata arrives"

const WHATS = [['object', 'Object'], ['event', 'Event']];
const WHERE_IS = [['is', 'Is'], ['not', 'Is not'], ['contains', 'Contains'], ['above', 'Above'], ['below', 'Below'], ['there', 'Is there']];
const STARTS_WHEN = [['begins', 'When it begins'], ['change', 'When a value changes'], ['always', 'At every match']];
const TRY_TIMES = [['10', 'Last 10 minutes'], ['60', 'Last hour'], ['1440', 'Last 24 hours']];
/** An object starts a rule once when it shows, an event every time it is said. */
const firesOf = (what) => (what === 'event' ? 'always' : 'begins');

/** A select in a table, with no caption. */
function tableSelect(label, options, value, set) {
  const select = h('ak-select', { value, 'aria-label': label }, options.map(([v, text]) => h('option', { value: v }, text)));
  select.addEventListener('change', (e) => { if (e.target === select) set(String(e.detail ?? select.value)); });
  return select;
}

function metadataRows(now, set, put, alive, ui) {
  let minutes = '60';
  let asked = 0; // an answer to an earlier "Try it", or to a node that was changed since, writes nothing
  const tried = h('div', { class: 'xr-tried', role: 'status' });
  const forget = () => { asked += 1; fill(tried); };
  const change = (patch) => { set(patch); forget(); };
  let picking = null;
  const tryIt = async (button) => {
    forget();
    const mine = asked;
    button.disabled = true;
    fill(tried, h('span', { class: 'sec' }, 'Reading…'));
    try {
      const got = await post('xrules/metadata/try', { node: now(), minutes: Number(minutes) });
      if (!alive() || mine !== asked) return;
      const sinceToday = new Date(got.from).toDateString() === new Date().toDateString();
      const line = `${got.starts ? `Would have started ${got.starts === 1 ? 'once' : `${got.starts.toLocaleString()} times`}` : 'Would not have started'} since ${when(got.from, sinceToday ? 'minute' : 'short')}`;
      const times = got.times || [];
      if (!times.length) { fill(tried, h('span', { class: 'sec' }, line)); return; }
      const list = h('ul', { class: 'xr-times', hidden: true }, times.map((t) => h('li', {}, h('span', { class: 'mono' }, when(t.time, 'ms')), h('span', {}, (t.values || []).join(', ')))));
      const more = h('button', { class: 'link sec', type: 'button', 'aria-expanded': 'false', onclick: () => { list.hidden = !list.hidden; more.setAttribute('aria-expanded', String(!list.hidden)); } }, line);
      fill(tried, more, list);
    } catch (e) {
      if (alive() && mine === asked) fill(tried, h('span', { class: 'bad' }, e.message));
    } finally {
      button.disabled = false;
    }
  };
  const draw = () => {
    const node = now();
    const what = node.what || 'object';
    const where = node.where || [];
    const picks = node.picks || [];
    const changeWhere = (list) => change({ where: list });
    const changePicks = (list) => change({ picks: list });
    const alterWhere = (i, patch) => changeWhere((now().where || []).map((x, at) => {
      if (at !== i) return x;
      const next = { ...x, ...patch };
      if (next.is === 'there') delete next.value;
      return next;
    }));
    const alterPick = (i, patch) => changePicks((now().picks || []).map((x, at) => (at === i ? { ...x, ...patch } : x)));
    /** The dialog for the whole node, or for one `row` of the two tables. */
    const pick = (row) => {
      picking = pickFromRecordings({ node: now(), row, apply: (got) => {
        if (!alive()) return;
        change({ what: got.what, topic: got.what === 'event' ? got.topic : undefined, where: got.where, picks: got.picks, ...(got.what !== (now().what || 'object') ? { fires: firesOf(got.what) } : {}) });
        draw();
      } });
    };
    const fromRecordings = h('button', { class: 'pill small', type: 'button', disabled: !node.device, 'data-tip': node.device ? null : 'Choose the device first', onclick: () => pick(null) }, 'Pick from recordings…');
    const rowButtons = (what, list, at, remove) => h('span', { class: 'xr-two' },
      h('button', { class: 'pill tiny icon', type: 'button', disabled: !node.device, title: node.device ? 'Pick from recordings' : 'Choose the device first', 'aria-label': `Pick ${what} from recordings`, onclick: () => pick({ list, at }) }, icon('dropper')),
      removeButton(what, remove));
    const whereTable = table(['Path', 'Is', 'Value'], where.map((x, i) => ({
      key: `where-${i}`,
      cells: [ui.mark(`wherePath:${i}`, field(`Path of condition ${i + 1}`, x.path, (v) => alterWhere(i, { path: v }), { maxlength: String(META.path), placeholder: 'Appearance/Class/Type', title: x.path || null })),
        tableSelect(`Relation of condition ${i + 1}`, WHERE_IS, x.is || 'is', (is) => { alterWhere(i, { is }); draw(); }),
        x.is === 'there' ? null : ui.mark(`whereValue:${i}`, field(`Value of condition ${i + 1}`, x.value, (v) => alterWhere(i, { value: v }), { maxlength: String(META.value) })),
        rowButtons(`condition ${i + 1}`, 'where', i, () => { changeWhere(now().where.filter((_, at) => at !== i)); draw(); })],
    })));
    const pickTable = table(['Name', 'Path'], picks.map((x, i) => ({
      key: `value-${i}`,
      cells: [ui.mark(`pickName:${i}`, field(`Name of value ${i + 1}`, x.name, (v) => alterPick(i, { name: v }), { maxlength: '24', placeholder: 'Name' })),
        ui.mark(`pickPath:${i}`, field(`Path of value ${i + 1}`, x.path, (v) => alterPick(i, { path: v }), { maxlength: String(META.path), title: x.path || null })),
        rowButtons(`value ${i + 1}`, 'picks', i, () => { changePicks(now().picks.filter((_, at) => at !== i)); draw(); })],
    })));
    if (whereTable) whereTable.classList.add('xr-where');
    if (pickTable) pickTable.classList.add('xr-picks');
    const time = tableSelect('Time to try', TRY_TIMES, minutes, (v) => { minutes = v; forget(); });
    const go = h('button', { class: 'pill small', type: 'button', onclick: () => tryIt(go) }, 'Try');
    put(
      sect('Node', nameRow(ui, now, set)),
      sect('Metadata', oneThing({ label: 'Device', type: 'metadata', id: node.device, pick: (id, name) => { change({ device: id, deviceName: name.slice(0, 200) }); draw(); }, alive }),
        choice('What', WHATS, what, (v) => {
          if (v === (now().what || 'object')) return;
          change({ what: v, topic: v === 'event' ? '' : undefined, fires: firesOf(v) });
          draw();
        }, fromRecordings),
        what === 'event' ? row('Topic', ui.mark('topic', field('Topic', node.topic, (v) => change({ topic: v }), { maxlength: String(META.topic), title: node.topic || null }))) : null),
      sect('Only when', whereTable, ui.noted('where'),
        where.length < META.where ? addOne('Add a condition', () => { changeWhere([...(now().where || []), { path: '', is: 'is', value: '' }]); draw(); }) : null),
      sect('Values', pickTable, ui.noted('picks'),
        picks.length < META.picks ? addOne('Add a value', () => { changePicks([...(now().picks || []), { name: '', path: '' }]); draw(); }) : null),
      sect('Starts', choice('When', STARTS_WHEN, node.fires || firesOf(what), (fires) => change({ fires })),
        row('Try it', h('div', { class: 'xr-try' }, time, go), tried)));
  };
  draw();
  if (now().device && !nameById(now().device)) thingsOf('metadata').then(draw, () => {});
  return () => picking?.end();
}

// ---------- the two HTTP nodes

const INCOMING = ['none', 'basic', 'digest', 'bearer', 'apikey', 'query'];
const OUTGOING = ['none', 'basic', 'digest', 'bearer', 'apikey'];
const BODIES = [['json', 'JSON'], ['text', 'Text'], ['form', 'Form'], ['xml', 'XML']];
const HEADERS_AT_MOST = 10;
const PICKS_AT_MOST = 8;
const PICKED_FROM = [['json', 'JSON path'], ['field', 'Field'], ['text', 'Whole body']];

/** The places a text of a rule takes, with the values its "HTTP request arrives" nodes pick. */
const places = (where, names) => h('div', { class: 'xr-note xr-places' }, h('span', {}, `Filled ${where}:`),
  ['rule', 'time', 'event', 'source', 'eventId', 'sourceId', 'sourceType', 'point:Name', ...names].map((n) => h('code', { class: 'tag-chip' }, `{${n}}`)));

/** How somebody signs in, with what that way asks for. A secret is never shown: only whether one is set. */
function signRows(kind, now, set, schemes, draw, stored, ui) {
  const node = now();
  const out = [choice('Sign-in', schemes.map((s) => [s, SIGN_INS[s]]), node.auth || 'none', (auth) => {
    set({ auth, user: undefined, name: undefined, secret: keeps(stored(), { ...now(), auth }) ? { set: true } : {} });
    draw();
  })];
  if (node.auth === 'basic' || node.auth === 'digest') out.push(row('User name', ui.mark('user', field('User name', node.user, (v) => set({ user: v || undefined }), { maxlength: '100' }))));
  if (node.auth === 'apikey' || node.auth === 'query') {
    const what = node.auth === 'query' ? 'Parameter' : 'Header';
    out.push(row(what, ui.mark('name', field(what, node.name, (v) => set({ name: v || undefined }), { maxlength: '64' }))));
  }
  if (node.auth && node.auth !== 'none') {
    const word = node.auth === 'bearer' ? 'Token' : node.auth === 'apikey' || node.auth === 'query' ? 'Key' : 'Password';
    const kept = () => keeps(stored(), now());
    out.push(row(word, ui.mark('secret', unfilled(field(word, node.secret?.value, (v) => set({ secret: v ? { value: v } : kept() ? { set: true } : {} }), { type: 'password', maxlength: '500', placeholder: kept() ? 'Set. Type a new one to replace it.' : '' })))));
  }
  return out;
}

/** The address a stored "HTTP request arrives" node is called at, or ''. */
export const hookAddress = (node) => (node?.key ? `${location.origin}/api/hook/${node.key}` : '');

function hookRows(now, set, put, stored, ui) {
  const draw = () => {
    const address = hookAddress(stored());
    const picks = now().picks || [];
    const change = (list) => set({ picks: list.length ? list : undefined });
    const alter = (i, patch) => change((now().picks || []).map((x, at) => (at === i ? { ...x, ...patch } : x)));
    const source = (x, i) => {
      const select = h('ak-select', { value: x.from, 'aria-label': `Where value ${i + 1} is taken from` }, PICKED_FROM.map(([v, text]) => h('option', { value: v }, text)));
      select.addEventListener('change', (e) => {
        if (e.target !== select) return;
        const from = String(e.detail ?? select.value);
        alter(i, from === 'text' ? { from, path: '' } : { from });
        draw();
      });
      return select;
    };
    put(
      sect('Node', nameRow(ui, now, set)),
      sect('Address', row('Address', address ? h('div', { class: 'xr-address' }, h('code', { class: 'xr-url' }, address),
        navigator.clipboard ? h('button', { class: 'pill small icon', type: 'button', title: 'Copy the address', 'aria-label': 'Copy the address', onclick: () => copyText(address) }, icon('copy')) : null)
        : h('span', { class: 'sec' }, 'The address is made when the rule is saved.'))),
      sect('Sign-in', signRows('hook', now, set, INCOMING, draw, stored, ui)),
      sect('Values', table(['Name', 'Taken from', 'Path'], picks.map((x, i) => ({
        key: `value-${i}`,
        cells: [ui.mark(`pickName:${i}`, field(`Name of value ${i + 1}`, x.name, (v) => alter(i, { name: v }), { maxlength: '24', placeholder: 'Name' })),
          source(x, i),
          x.from === 'text' ? null : ui.mark(`pickPath:${i}`, field(x.from === 'json' ? `JSON path of value ${i + 1}` : `Field of value ${i + 1}`, x.path, (v) => alter(i, { path: v }), { maxlength: x.from === 'json' ? '200' : '100', placeholder: x.from === 'json' ? 'sensors.temp' : 'Field' })),
          removeButton(`value ${i + 1}`, () => { change(now().picks.filter((_, at) => at !== i)); draw(); })],
      }))),
      picks.length < PICKS_AT_MOST ? addOne('Add a value', () => { change([...(now().picks || []), { name: '', from: 'json', path: '' }]); draw(); }) : null));
  };
  draw();
}

function httpRows(now, set, put, stored, names, ui) {
  const draw = () => {
    const node = now();
    const headers = node.headers || [];
    const change = (list) => set({ headers: list.length ? list : undefined });
    const alter = (i, patch) => change((now().headers || []).map((x, at) => (at === i ? { ...x, ...patch } : x)));
    const secure = h('ak-switch', { checked: !!node.anyCertificate || null, 'aria-label': 'Allow untrusted certificate' });
    secure.addEventListener('change', () => {
      const anyCertificate = !!secure.checked;
      const is = now();
      // A stored secret is not for a server whose certificate is no longer checked: type it again.
      set({ anyCertificate, secret: is.secret?.value ? is.secret : keeps(stored(), { ...is, anyCertificate }) ? { set: true } : {} });
      draw();
    });
    const headerTable = table(['Name', 'Value'], headers.map((x, i) => ({
      key: `header-${i}`,
      cells: [ui.mark(`headerName:${i}`, field(`Name of header ${i + 1}`, x.name, (v) => alter(i, { name: v }), { maxlength: '64', placeholder: 'Name' })),
        ui.mark(`headerValue:${i}`, field(`Value of header ${i + 1}`, x.value, (v) => alter(i, { value: v }), { maxlength: '500', placeholder: 'Value' })),
        removeButton(`header ${i + 1}`, () => { change(now().headers.filter((_, at) => at !== i)); draw(); })],
    })));
    const filled = places('in the address, headers and body', names);
    put(
      sect('Node', nameRow(ui, now, set)),
      sect('Request', choice('Method', [['GET', 'GET'], ['POST', 'POST']], node.method, (method) => { set({ method }); draw(); }),
        row('Address', ui.mark('url', field('Address', node.url, (v) => set({ url: v }), { maxlength: '2000', placeholder: 'https://vms.example/path?rule={rule}' }))),
        row('Allow untrusted certificate', secure),
        node.anyCertificate ? h('p', { class: 'xr-note sec' }, 'Self-signed, expired and wrong certificates are accepted: whoever is on the way can read and change what is sent.') : null,
        row('Headers', headerTable, headers.length < HEADERS_AT_MOST ? addOne('Add a header', () => { change([...(now().headers || []), { name: '', value: '' }]); draw(); }) : null),
        node.method === 'POST' ? null : filled),
      node.method === 'POST' ? sect('Body', choice('Body is', BODIES, node.content || 'json', (content) => set({ content })),
        row('Body', ui.mark('body', field('Body', node.body, (v) => set({ body: v || undefined }), { rows: '5', maxlength: '8192' }))),
        filled) : null,
      sect('Sign-in', signRows('http', now, set, OUTGOING, draw, stored, ui)));
  };
  draw();
}

/** What is wired into a "Any of" or an "Only if", each with its words; `empty` says so where there is none. */
function wiredRows(nodes, wires, id, pick, empty) {
  const inputs = wires.filter((w) => w.to === id && pick(w)).sort((a, b) => a.slot - b.slot).map((w) => nodes.find((n) => n.id === w.from)).filter(Boolean);
  if (!inputs.length) return h('p', { class: 'xr-note sec' }, empty);
  return h('ul', { class: 'xr-wired' }, inputs.map((n) => {
    const words = describe(n, nodes);
    return h('li', {}, icon(ICONS[n.kind]), h('span', {}, [words.title, ...words.lines].filter(Boolean).join(' · ')));
  }));
}

/** The rows of one kind; `put(...rows)` fills the card, keeping the focus where it was. */
function editor(kind, { now, set, put, points, connectors, nodes, wires, alive, stored, ui }) {
  if (kind === 'modbus' || kind === 'modbusWrite') return modbusRows(kind, now, set, put, pickNames(nodes()), ui, connectors, alive);
  if (kind === 'mqtt' || kind === 'mqttSend') return mqttRows(kind, now, set, put, pickNames(nodes()), ui, connectors, alive);
  if (kind === 'metadata') return metadataRows(now, set, put, alive, ui);
  if (kind === 'hook') return hookRows(now, set, put, stored, ui);
  if (kind === 'http') return httpRows(now, set, put, stored, pickNames(nodes()), ui);
  if (kind === 'button') return put(sect(null, nameRow(ui, now, set)));
  if (kind === 'any') return put(sect(null, wiredRows(nodes(), wires(), now().id, () => true, 'Nothing is wired into it yet.')));
  if (kind === 'only') return put(sect('Conditions', wiredRows(nodes(), wires(), now().id, (w) => w.slot > 0, 'No condition yet. Add one with “+ condition” beside the node.')));
  if (kind === 'event') return eventRows(now, set, put, alive, ui);
  if (kind === 'wall') return wallRows(now, set, put, alive, ui);
  if (kind === 'time') {
    const draw = () => {
      const n = now();
      const at = n.at !== undefined && n.at !== null;
      put(sect(null, row('Runs', choiceChips([['every', 'Every so often'], ['at', 'At a time']], at ? 'at' : 'every', (v) => {
        set(v === 'at' ? { at: '07:00', every: undefined, days: [] } : { every: 60, at: undefined, days: undefined });
        draw();
      }, 'When it runs')),
      at ? [time('At', n.at, (t) => set({ at: t })), days(n.days, (d) => set({ days: d }))] : number(ui, 'Every', 'every', n.every, (v) => set({ every: v }), { min: 1, max: 1440, unit: 'min' })));
    };
    return draw();
  }
  if (kind === 'schedule') {
    const relabel = (patch) => { const n = { ...now(), ...patch }; set({ ...patch, label: cut(`${n.from} to ${n.to}`) }); };
    const n = now();
    return put(sect(null, time('From', n.from, (t) => relabel({ from: t })), time('To', n.to, (t) => relabel({ to: t })), days(n.days, (d) => set({ days: d }))));
  }
  if (kind === 'changed') {
    const draw = () => {
      const n = now();
      const p = points().find((x) => lower(x.id) === lower(n.point));
      /** Whether what is waited for fits the point; unknown, all of them are offered. */
      const offered = (on, pt) => (on === 'on' || on === 'off' ? !pt || kindOf(pt) === 'switch' : on === 'value' || !pt || !!pt.source);
      const choose = async () => {
        const got = await pickPoint(lower(n.point));
        if (!got || !alive()) return;
        set({ point: got.id, on: offered(now().on, got) ? now().on : 'value' });
        draw();
      };
      const ons = [['value', 'The value changes'], ['on', 'It goes on'], ['off', 'It goes off'], ['lost', 'Its value is no longer current'], ['back', 'Its value is current again']];
      put(sect(null, nameRow(ui, now, set),
        row('Data point', chooser(p ? shownName(p) : n.point ? 'Gone' : 'None', 'Choose the data point', choose)),
        choice('Starts when', ons.filter(([on]) => offered(on, p)), n.on || 'value', (on) => set({ on })),
        ui.noted('on'),
        row('Value name', ui.mark('valueName', field('Value name', n.name, (v) => set({ name: v }), { maxlength: '24' })))));
    };
    draw();
    return { redraw: draw };
  }
  if (kind === 'compare' || kind === 'point') {
    const draw = () => {
      const n = now();
      // One of a connector is only read: it is not offered to be changed.
      const list = points().filter((p) => kind === 'compare' || !p.source || lower(p.id) === lower(n.point));
      const known = list.map((p) => [String(p.id), p.unit ? `${shownName(p)} (${p.unit})` : shownName(p)]);
      const chosen = known.find(([id]) => lower(id) === lower(n.point))?.[0];
      const picked = list.find((p) => String(p.id) === chosen);
      const of = picked ? kindOf(picked) : nodeKind(n); // the kind of the point decides what may be done with it
      const pointRow = choice('Data point', [['', 'Choose…'], ...(n.point && !chosen ? [[n.point, 'Gone']] : []), ...known], chosen || n.point, (id) => {
        const p = list.find((x) => String(x.id) === id);
        set({ point: id, label: cut(shownName(p)), ...(p && kindOf(p) !== nodeKind(now()) ? FRESH[kind][kindOf(p)] : {}) });
        draw();
      });
      const textRow = (label) => row(label, ui.mark('text', field(label, n.text, (v) => set({ text: v.slice(0, 200) }), { maxlength: '200' })));
      // What a picked value may stand in for, once the rule picks one.
      const names = pickNames(nodes());
      const pickRow = (name, key) => pickChoice(ui, key, names, name, (v) => { set({ [key]: v }); draw(); });
      if (kind === 'compare') {
        const picked = n.pick !== undefined;
        const subject = names.length || picked ? choice('Compares', [['point', 'A data point'], ['pick', 'A picked value']], picked ? 'pick' : 'point', (v) => {
          if ((v === 'pick') === (now().pick !== undefined)) return;
          set({ pick: v === 'pick' ? '' : undefined, point: '', is: 'atleast', value: 1, text: undefined, label: undefined });
          draw();
        }) : null;
        if (picked) {
          const is = choice('Is', [...Object.entries(RELATIONS), ['exactly', 'Exactly'], ['missing', 'Missing']], n.is, (v) => {
            set({ is: v, value: v === 'exactly' || v === 'missing' ? undefined : now().value ?? 1, text: v === 'exactly' ? now().text ?? '' : undefined });
            draw();
          });
          return put(sect(null, subject, pickRow(n.pick, 'pick'), is, n.is === 'missing' ? null : n.is === 'exactly' ? textRow('Text') : number(ui, 'Value', 'value', n.value, (v) => set({ value: v }))));
        }
        if (of === 'switch') return put(sect(null, subject, pointRow, choice('Is', [['on', 'On'], ['off', 'Off']], n.is, (v) => set({ is: v }))));
        if (of === 'text') return put(sect(null, subject, pointRow, textRow('Is exactly')));
        return put(sect(null, subject, pointRow, choice('Is', Object.entries(RELATIONS), n.is, (v) => set({ is: v })),
          number(ui, 'Value', 'value', n.value, (v) => set({ value: v }))));
      }
      const fromPick = n.from !== undefined;
      /** "Set" takes what is written here, or a picked value. */
      const takes = (fixed) => (names.length || fromPick ? choice('Takes', [['fixed', 'A fixed value'], ['pick', 'A picked value']], fromPick ? 'pick' : 'fixed', (v) => {
        if ((v === 'pick') === (now().from !== undefined)) return;
        set(v === 'pick' ? { from: '', value: undefined, text: undefined } : { from: undefined, ...fixed });
        draw();
      }) : null);
      if (of === 'switch') {
        const ops = [['on', 'Switch on'], ['off', 'Switch off'], ['toggle', 'Switch over'], ...(names.length || fromPick ? [['set', 'Set from a picked value']] : [])];
        return put(sect(null, pointRow, ui.noted('point'), choice('Does', ops, n.op, (v) => { set({ op: v, from: v === 'set' ? now().from ?? '' : undefined }); draw(); }),
          n.op === 'set' ? pickRow(n.from, 'from') : null));
      }
      if (of === 'text') {
        return put(sect(null, pointRow, ui.noted('point'), takes({ text: '' }), fromPick ? pickRow(n.from, 'from') : [textRow('Set to'), places('in the text', names)]));
      }
      return put(sect(null, pointRow, ui.noted('point'), choice('Does', [['up', 'Count up'], ['down', 'Count down'], ['set', 'Set to']], n.op, (v) => { set({ op: v, value: v === 'set' ? 0 : 1, from: undefined }); draw(); }),
        n.op === 'set' ? takes({ value: 0 }) : null,
        fromPick ? pickRow(n.from, 'from') : number(ui, n.op === 'set' ? 'Value' : 'By', 'value', n.value ?? (n.op === 'set' ? 0 : 1), (v) => set({ value: v }))));
    };
    return draw();
  }
  const n = now();
  if (kind === 'all' || kind === 'order') return put(sect(null, number(ui, 'Within', 'within', n.within, (v) => set({ within: v }), { min: 1, max: 3600, unit: 's' })));
  if (kind === 'once') return put(sect(null, number(ui, 'Once in', 'in', n.in, (v) => set({ in: v }), { min: 1, max: 86400, unit: 's' })));
  if (kind === 'quiet') return put(sect(null, number(ui, 'Quiet for', 'for', n.for, (v) => set({ for: v }), { min: 1, max: 86400, unit: 's' })));
  if (kind === 'wait') return put(sect(null, number(ui, 'Wait', 'for', n.for, (v) => set({ for: v }), { min: 1, max: 3600, unit: 's' })));
  if (kind === 'bookmark') {
    return put(sect('Bookmark', oneThing({ label: 'Camera', type: 'cameras', id: n.camera, pick: (id, name) => set({ camera: id, label: cut(`Bookmark on ${name}`) }), alive }),
      row('Headline', ui.mark('header', field('Headline', n.header, (v) => set({ header: v.slice(0, 100) }), { maxlength: '100' }))),
      places('in the headline', pickNames(nodes()))),
      sect('Time', number(ui, 'Before', 'before', n.before, (v) => set({ before: v }), { min: 0, max: 3600, unit: 's' }),
        number(ui, 'After', 'after', n.after, (v) => set({ after: v }), { min: 0, max: 3600, unit: 's' })));
  }
  if (kind === 'trigger') return put(sect(null, oneThing({ label: 'User-defined event', type: 'userDefinedEvents', id: n.event, pick: (id, name) => set({ event: id, label: cut(name) }), alive, more: [ui.noted('event')] })));
  if (kind === 'record') {
    const draw = () => {
      const n = now();
      return put(sect(null, oneThing({ label: 'Camera', type: 'cameras', id: n.camera, pick: (id, name) => set({ camera: id, label: cut(name) }), alive }),
        choice('Does', [['for', 'Record for a while'], ['start', 'Start recording'], ['stop', 'Stop recording']], n.on ? ((n.for ?? null) === null ? 'start' : 'for') : 'stop', (v) => {
          set({ on: v !== 'stop', for: v === 'for' ? now().for ?? 30 : undefined });
          draw();
        }),
        n.on && (n.for ?? null) !== null ? number(ui, 'For', 'for', n.for, (v) => set({ for: v }), { min: 1, max: 86400, unit: 's' }) : null));
    };
    return draw();
  }
  if (kind === 'output') {
    return put(sect(null, oneThing({ label: 'Output', type: 'outputs', id: n.output, pick: (id, name) => set({ output: id, label: cut(name) }), alive }),
      choice('Does', [['on', 'Switch on'], ['off', 'Switch off']], n.on ? 'on' : 'off', (v) => set({ on: v === 'on' }))));
  }
  return put();
}

/**
 * The form of one node. `ctx`: `node()` (the copy the dialog edits), `update(node)`, `nodes()` and `wires()` (all of the
 * rule), `stored()` (the node as saved), `points()` and `connectors()`. `end()` once the dialog is gone: what a picker or a list answers
 * after that changes nothing. `redraw()` draws the form of a Modbus or MQTT kind again, as its list of connectors changed.
 */
export function nodeForm(ctx) {
  const form = h('div', { class: 'xr-form' });
  const fillForm = filler(form);
  let ended = false;
  const alive = () => !ended;
  const now = ctx.node;
  // What is wrong with a field is said below it: at once where it holds something as the form is drawn, else once it
  // was left or the typing rests. A field that is empty and was never left says nothing: the node says what is missing.
  let marks = []; // { key, el, value(), local(), show(sentence) }
  const touched = new Set();
  /** With `add` false only what has been put right goes away. */
  const paint = (add = true) => {
    if (ended) return;
    const found = problems({ ...now(), ...pointFacts(now()) }, ctx.nodes(), ctx.stored());
    for (const m of marks) {
      const said = m.value() !== '' || touched.has(m.key) ? m.local?.() || found.find((p) => p.field === m.key)?.said || '' : '';
      if (add || !said) m.show(said);
    }
  };
  const later = debounce(() => paint(), 700);
  const ui = {
    mark(key, el, local) {
      marks.push({ key, el, local, value: () => el.value, show: (said) => { el.error = said; } });
      el.addEventListener('input', () => { paint(false); later(); });
      const left = (e) => { if (el.contains(e.relatedTarget)) return; touched.add(key); paint(); };
      el.addEventListener('focusout', left);
      el.addEventListener('change', left);
      return el;
    },
    noted(key) {
      const el = h('span', { class: 'ak-fh bad', role: 'alert', hidden: true });
      marks.push({ key, el, value: () => key, show: (said) => { el.textContent = said; el.hidden = !said; } });
      return el;
    },
  };
  const put = (...x) => {
    if (!alive()) return;
    fillForm(...x);
    marks = marks.filter((m) => form.contains(m.el));
    paint();
  };
  const set = (patch) => {
    if (!alive()) return;
    const next = { ...now(), ...patch };
    for (const key of Object.keys(next)) if (next[key] === undefined) delete next[key];
    ctx.update(next);
    paint(false);
    later();
  };
  const ending = editor(now().kind, { now, set, put, points: ctx.points, connectors: ctx.connectors, nodes: ctx.nodes, wires: ctx.wires, alive, stored: ctx.stored, ui });
  return { el: form, end: () => { ended = true; later.cancel(); if (typeof ending === 'function') ending(); }, redraw: () => ending?.redraw?.() };
}
