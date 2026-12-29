// XRules, the settings of one node beside the canvas: what it does in a sentence, its parameters, and the names it is
// labelled with (the service looks no names up). The events and their sources are read by rule look-aheads, which make
// nothing; who sees it and what is shown go by the one picker.
import { h, icon, choiceChips, byName, toast, debounce } from './util.js';
import { unfilled } from './ui.js';
import { get, post } from './api.js';
import { S, onReset } from './state.js';
import { control, names as linkNames, learn, choiceWords, thingsOf, pickLinks, filler, formRow, chooser, ALL_GROUPS } from './fields.js';
import { pickEvent, pickDialog, topicOf, userItems } from './picker.js';
import { nodeWords, kindName, kindHelp, familyName, SIGN_INS } from './xcanvas.js';
import { lower, ruleDay, nodeKind, pickNames, RELATIONS } from './xwords.js';
import { kindOf } from './xpoints.js';
import { keeps } from './xsecret.js';
import { problems } from './xcheck.js';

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

/** The node with the names the lists have, for the canvas and the menus; never stored. */
export function named(node) {
  const as = (name, label = name) => (name ? { ...node, label: cut(label) } : node);
  switch (node.kind) {
    case 'event': return as(eventNames.get(lower(node.event))?.name);
    case 'bookmark': { const name = node.camera && nameById(node.camera); return as(name, `Bookmark on ${name}`); }
    case 'trigger': return as(node.event && nameById(node.event));
    case 'output': return as(node.output && nameById(node.output));
    case 'compare': case 'point': { const p = node.point && pointOf(node.point); return p ? { ...as(p.name), of: kindOf(p) } : node; }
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
  if (has((n) => (n.kind === 'bookmark' && unknown(n.camera)) || (n.kind === 'wall' && (n.show?.cameras || []).some(unknown)))) say(thingsOf('cameras'));
  if (has((n) => n.kind === 'trigger' && unknown(n.event))) say(thingsOf('userDefinedEvents'));
  if (has((n) => n.kind === 'output' && unknown(n.output))) say(thingsOf('outputs'));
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

// ---------- the pieces of a panel
//
// A row is a label and its controls, in one grid for all (app.css). `ui.mark(field, control)` shows what is wrong with a
// field below it (`problems` of xcheck.js), `ui.noted(field)` is the place of that sentence where the control has none.

const row = (label, ...controls) => formRow(label, h('div', { class: 'xr-control' }, ...controls));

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

/** One of several of a kind: its fields below each other, the first with the button that takes it out. */
const item = (what, remove, ...fields) => h('div', { class: 'xr-item' }, fields,
  h('button', { class: 'pill tiny icon', type: 'button', title: `Remove ${what}`, 'aria-label': `Remove ${what}`, onclick: remove }, icon('close')));

/** The button below the last of them. */
const addOne = (text, add) => h('button', { class: 'pill tiny xr-add', type: 'button', onclick: add }, text);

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
      row('Event', chooser(name, 'Choose the event', async () => {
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
      failed ? h('p', { class: 'xr-note bad' }, failed) : null);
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
      row('Users', chooser(w.users.map(userName).join(', ') || 'None', 'Choose the users', async () => {
        const items = userItems(users);
        const r = await pickDialog({ title: 'Users', many: true, picked: spelled(w.users, items), items, placeholder: 'Search users…', label: 'Users', sort: false });
        if (r) { who({ users: r.map((x) => x.id) }); draw(); }
      })),
      row('User groups', chooser(w.groups.map(groupName).join(', ') || 'None', 'Choose the user groups', async () => {
        const items = userGroups.map((g) => ({ id: String(g.id), name: g.name, icon: 'group' }));
        const r = await pickDialog({ title: 'User groups', many: true, picked: spelled(w.groups, items), items, placeholder: 'Search user groups…', label: 'User groups' });
        if (r) { who({ groups: r.map((x) => x.id) }); draw(); }
      }), ui.noted('who')),
      row('Shows', choiceChips(SHOWS, s.kind, (k) => { if (k === now().show.kind) return; show({ kind: k, id: '', cameras: [], cell: null }); draw(); }, 'What it shows')),
      more,
      number(ui, 'For', 'for', node.for, (n) => set({ for: n }), { min: 5, max: 86400, unit: 's', empty: true }));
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

/** "Modbus value" and "Write to Modbus"; `names` are the values the rule names. */
function modbusRows(kind, now, set, put, names, ui) {
  const reads = kind === 'modbus';
  const draw = () => {
    const node = now();
    const bits = node.table === 'coil' || node.table === 'input';
    const wide = ['uint32', 'int32', 'float32'].includes(node.type);
    const whole = (label, key, min, max, unit) => number(ui, label, key, node[key], (v) => set({ [key]: v }), { min, max, unit });
    const table = choice('Table', reads ? READ_TABLES : WRITE_TABLES, node.table, (v) => {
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
      nameRow(ui, now, set),
      row('Host', ui.mark('host', field('Host', node.host, (v) => set({ host: v }), { maxlength: '253', placeholder: '192.0.2.10' }))),
      whole('Port', 'port', 1, 65535),
      whole('Unit', 'unit', 0, 255),
      table,
      whole('Address', 'address', 0, 65535),
      h('p', { class: 'xr-note sec' }, 'The address as it is sent: the first is 0. Many manuals count from 1, or write 40001 for holding register 0.'),
      registers,
      more);
  };
  draw();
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

function hookRows(now, set, put, stored, ui) {
  const draw = () => {
    const key = stored()?.key;
    const address = key && now().key !== 'new' ? `${location.origin}/api/hook/${key}` : '';
    const copy = () => navigator.clipboard.writeText(address).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' }));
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
      nameRow(ui, now, set),
      row('Address', address ? h('code', { class: 'xr-url' }, address) : h('span', { class: 'sec xr-url' }, key ? 'A new address is made when you save.' : 'The address is made when you save.'),
        address ? h('div', { class: 'xr-buttons' },
          navigator.clipboard ? h('button', { class: 'pill tiny', type: 'button', onclick: copy }, 'Copy') : null,
          h('button', { class: 'pill tiny', type: 'button', 'data-tip': 'The address there is stops working when the rule is saved.', onclick: () => { set({ key: 'new' }); draw(); } }, 'New address')) : null),
      signRows('hook', now, set, INCOMING, draw, stored, ui),
      row('Values', picks.map((x, i) => item(`value ${i + 1}`, () => { change(now().picks.filter((_, at) => at !== i)); draw(); },
        ui.mark(`pickName:${i}`, field(`Name of value ${i + 1}`, x.name, (v) => alter(i, { name: v }), { maxlength: '24', placeholder: 'Name' })),
        source(x, i),
        x.from === 'text' ? null : ui.mark(`pickPath:${i}`, field(x.from === 'json' ? `JSON path of value ${i + 1}` : `Field of value ${i + 1}`, x.path, (v) => alter(i, { path: v }), { maxlength: x.from === 'json' ? '200' : '100', placeholder: x.from === 'json' ? 'sensors.temp' : 'Field' })))),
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
    const secure = h('ak-switch', { checked: !!node.anyCertificate || null, 'aria-label': 'Accept any certificate' });
    secure.addEventListener('change', () => {
      const anyCertificate = !!secure.checked;
      const is = now();
      // A stored secret is not for a server whose certificate is no longer checked: type it again.
      set({ anyCertificate, secret: is.secret?.value ? is.secret : keeps(stored(), { ...is, anyCertificate }) ? { set: true } : {} });
      draw();
    });
    put(
      nameRow(ui, now, set),
      choice('Method', [['GET', 'GET'], ['POST', 'POST']], node.method, (method) => { set({ method }); draw(); }),
      row('Address', ui.mark('url', field('Address', node.url, (v) => set({ url: v }), { maxlength: '2000', placeholder: 'https://vms.example/path?rule={rule}' }))),
      row('Headers', headers.map((x, i) => item(`header ${i + 1}`, () => { change(now().headers.filter((_, at) => at !== i)); draw(); },
        ui.mark(`headerName:${i}`, field(`Name of header ${i + 1}`, x.name, (v) => alter(i, { name: v }), { maxlength: '64', placeholder: 'Name' })),
        ui.mark(`headerValue:${i}`, field(`Value of header ${i + 1}`, x.value, (v) => alter(i, { value: v }), { maxlength: '500', placeholder: 'Value' })))),
      headers.length < HEADERS_AT_MOST ? addOne('Add a header', () => { change([...(now().headers || []), { name: '', value: '' }]); draw(); }) : null),
      node.method === 'POST' ? [choice('Body is', BODIES, node.content || 'json', (content) => set({ content })),
        row('Body', ui.mark('body', field('Body', node.body, (v) => set({ body: v || undefined }), { rows: '5', maxlength: '8192' })))] : null,
      signRows('http', now, set, OUTGOING, draw, stored, ui),
      row('Accept any certificate', secure),
      places('in the address, headers and body', names));
  };
  draw();
}

/** The rows of one kind; `put(...rows)` fills the card, keeping the focus where it was. */
function editor(kind, { now, set, put, points, nodes, alive, stored, ui }) {
  if (kind === 'modbus' || kind === 'modbusWrite') return modbusRows(kind, now, set, put, pickNames(nodes()), ui);
  if (kind === 'hook') return hookRows(now, set, put, stored, ui);
  if (kind === 'http') return httpRows(now, set, put, stored, pickNames(nodes()), ui);
  if (kind === 'button') return put(nameRow(ui, now, set));
  if (kind === 'event') return eventRows(now, set, put, alive, ui);
  if (kind === 'wall') return wallRows(now, set, put, alive, ui);
  if (kind === 'time') {
    const draw = () => {
      const n = now();
      const at = n.at !== undefined && n.at !== null;
      put(row('Runs', choiceChips([['every', 'Every so often'], ['at', 'At a time']], at ? 'at' : 'every', (v) => {
        set(v === 'at' ? { at: '07:00', every: undefined, days: [] } : { every: 60, at: undefined, days: undefined });
        draw();
      }, 'When it runs')),
      at ? [time('At', n.at, (t) => set({ at: t })), days(n.days, (d) => set({ days: d }))] : number(ui, 'Every', 'every', n.every, (v) => set({ every: v }), { min: 1, max: 1440, unit: 'min' }));
    };
    return draw();
  }
  if (kind === 'schedule') {
    const relabel = (patch) => { const n = { ...now(), ...patch }; set({ ...patch, label: cut(`${n.from} to ${n.to}`) }); };
    const n = now();
    return put(time('From', n.from, (t) => relabel({ from: t })), time('To', n.to, (t) => relabel({ to: t })), days(n.days, (d) => set({ days: d })));
  }
  if (kind === 'compare' || kind === 'point') {
    const draw = () => {
      const n = now();
      const list = points();
      const known = list.map((p) => [String(p.id), p.unit ? `${p.name} (${p.unit})` : p.name]);
      const chosen = known.find(([id]) => lower(id) === lower(n.point))?.[0];
      const picked = list.find((p) => String(p.id) === chosen);
      const of = picked ? kindOf(picked) : nodeKind(n); // the kind of the point decides what may be done with it
      const pointRow = choice('Data point', [['', 'Choose…'], ...(n.point && !chosen ? [[n.point, 'Gone']] : []), ...known], chosen || n.point, (id) => {
        const p = list.find((x) => String(x.id) === id);
        set({ point: id, label: cut(p?.name), ...(p && kindOf(p) !== nodeKind(now()) ? FRESH[kind][kindOf(p)] : {}) });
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
          return put(subject, pickRow(n.pick, 'pick'), is, n.is === 'missing' ? null : n.is === 'exactly' ? textRow('Text') : number(ui, 'Value', 'value', n.value, (v) => set({ value: v })));
        }
        if (of === 'switch') return put(subject, pointRow, choice('Is', [['on', 'On'], ['off', 'Off']], n.is, (v) => set({ is: v })));
        if (of === 'text') return put(subject, pointRow, textRow('Is exactly'));
        return put(subject, pointRow, choice('Is', Object.entries(RELATIONS), n.is, (v) => set({ is: v })),
          number(ui, 'Value', 'value', n.value, (v) => set({ value: v })));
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
        return put(pointRow, choice('Does', ops, n.op, (v) => { set({ op: v, from: v === 'set' ? now().from ?? '' : undefined }); draw(); }),
          n.op === 'set' ? pickRow(n.from, 'from') : null);
      }
      if (of === 'text') {
        return put(pointRow, takes({ text: '' }), fromPick ? pickRow(n.from, 'from') : [textRow('Set to'), places('in the text', names)]);
      }
      return put(pointRow, choice('Does', [['up', 'Count up'], ['down', 'Count down'], ['set', 'Set to']], n.op, (v) => { set({ op: v, value: v === 'set' ? 0 : 1, from: undefined }); draw(); }),
        n.op === 'set' ? takes({ value: 0 }) : null,
        fromPick ? pickRow(n.from, 'from') : number(ui, n.op === 'set' ? 'Value' : 'By', 'value', n.value ?? (n.op === 'set' ? 0 : 1), (v) => set({ value: v })));
    };
    return draw();
  }
  const n = now();
  if (kind === 'all' || kind === 'order') return put(number(ui, 'Within', 'within', n.within, (v) => set({ within: v }), { min: 1, max: 3600, unit: 's' }));
  if (kind === 'once') return put(number(ui, 'Once in', 'in', n.in, (v) => set({ in: v }), { min: 1, max: 86400, unit: 's' }));
  if (kind === 'wait') return put(number(ui, 'Wait', 'for', n.for, (v) => set({ for: v }), { min: 1, max: 3600, unit: 's' }));
  if (kind === 'bookmark') {
    return put(oneThing({ label: 'Camera', type: 'cameras', id: n.camera, pick: (id, name) => set({ camera: id, label: cut(`Bookmark on ${name}`) }), alive }),
      row('Headline', ui.mark('header', field('Headline', n.header, (v) => set({ header: v.slice(0, 100) }), { maxlength: '100' }))),
      places('in the headline', pickNames(nodes())),
      number(ui, 'Before', 'before', n.before, (v) => set({ before: v }), { min: 0, max: 3600, unit: 's' }),
      number(ui, 'After', 'after', n.after, (v) => set({ after: v }), { min: 0, max: 3600, unit: 's' }));
  }
  if (kind === 'trigger') return put(oneThing({ label: 'User-defined event', type: 'userDefinedEvents', id: n.event, pick: (id, name) => set({ event: id, label: cut(name) }), alive, more: [ui.noted('event')] }));
  if (kind === 'output') {
    return put(oneThing({ label: 'Output', type: 'outputs', id: n.output, pick: (id, name) => set({ output: id, label: cut(name) }), alive }),
      choice('Does', [['on', 'Switch on'], ['off', 'Switch off']], n.on ? 'on' : 'off', (v) => set({ on: v === 'on' })));
  }
  return put(); // "Any of" and "Only if" have nothing to set
}

/**
 * The panel of a node. `ctx`: `node(id)` (as the canvas has it now), `nodes()` (all of the rule), `update(node)`, `points()`, `test(id, act)`,
 * `runNow(id)`, `readNow(id)` (what a "Modbus value" node reads now: { ok, said }), `press(id)` (a "Button" node),
 * `blocked` (why none of them runs now, or ''), `pressBlocked` (the same for a press). `end()` once the panel is replaced: what a picker or a list
 * answers after that changes nothing.
 */
export function nodePanel(node, ctx) {
  const rows = h('div', { class: 'group set-rows xr-rows' });
  const fillRows = filler(rows);
  let ended = false;
  const alive = () => !ended;
  let last = node;
  const now = () => ctx.node(node.id) || last;
  // What is wrong with a field is said below it: at once where it holds something as the panel is drawn, else once it
  // was left or the typing rests. A field that is empty and was never left says nothing: the node says what is missing.
  let marks = []; // { key, el, value(), local(), show(sentence) }
  const touched = new Set();
  /** With `add` false only what has been put right goes away. */
  const paint = (add = true) => {
    if (ended) return;
    const found = problems(now(), ctx.nodes(), ctx.stored(node.id));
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
    fillRows(...x);
    marks = marks.filter((m) => rows.contains(m.el));
    paint();
  };
  const set = (patch) => {
    if (!alive()) return;
    const next = { ...now(), ...patch };
    for (const key of Object.keys(next)) if (next[key] === undefined) delete next[key];
    last = next;
    ctx.update(next);
    paint(false);
    later();
  };
  editor(node.kind, { now, set, put, points: ctx.points, nodes: ctx.nodes, alive, stored: () => ctx.stored(node.id), ui });
  const family = familyName(node.kind);
  const action = family === 'Action';
  const source = ['event', 'time', 'hook', 'modbus', 'button'].includes(node.kind);
  const tips = new Map(); // button → { tip, what its tip says while it may be pressed; blocked }
  const run = (text, act, tip = '', blocked = ctx.blocked) => {
    const button = h('button', { class: 'pill small', type: 'button', disabled: !!blocked(), 'data-tip': blocked() || tip || null, onclick: act }, text);
    tips.set(button, { tip, blocked });
    return button;
  };
  const got = h('p', { class: 'xr-note', hidden: true });
  const say = (ok, text) => {
    got.className = ok ? 'xr-note sec' : 'xr-note bad';
    got.textContent = text;
    got.hidden = false;
  };
  let asked = 0; // only the answer to the last question is shown
  let reading = null; // the "Read now" button while its answer is waited for
  const readNow = (e) => {
    const mine = ++asked;
    reading = e.currentTarget;
    reading.disabled = true;
    const done = (ok, text) => {
      if (mine !== asked || !alive()) return;
      reading.disabled = !!ctx.blocked();
      reading = null;
      say(ok, text);
    };
    ctx.readNow(node.id).then((r) => done(r.ok, r.ok ? `Read: ${r.said}` : r.said), (err) => done(false, err.message));
  };
  const bar = h('div', { class: 'xr-runbar' }, action ? run('Run now', () => ctx.runNow(node.id)) : null,
    node.kind === 'modbus' ? run('Read now', readNow) : null,
    node.kind === 'button' ? run('Press', () => ctx.press(node.id), '', ctx.pressBlocked) : null,
    source ? run('Test', () => ctx.test(node.id, false), 'Shows what would happen now and changes nothing.') : null);
  const el = h('div', { class: 'xr-panel' },
    // A family that is called as the kind is would say the same word twice.
    family.toLowerCase() === kindName(node.kind).toLowerCase() ? null : h('div', { class: 'cap' }, family),
    h('h3', {}, kindName(node.kind)),
    h('p', { class: 'sec' }, kindHelp(node.kind)),
    rows.childElementCount ? rows : null,
    bar.childElementCount ? bar : null,
    got);
  const refresh = () => {
    for (const b of bar.children) {
      const why = tips.get(b).blocked();
      const tip = why || tips.get(b).tip;
      b.disabled = !!why || b === reading;
      if (tip) b.dataset.tip = tip; else delete b.dataset.tip;
    }
  };
  return { el, focus: () => el.querySelector('input, button, [tabindex="0"]')?.focus(), refresh, end: () => { ended = true; later.cancel(); } };
}
