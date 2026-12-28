// XRules, the settings of one node beside the canvas: what it does in a sentence, its parameters, and the names it is
// labelled with (the service looks no names up). The events and their sources are read by rule look-aheads, which make
// nothing; who sees it and what is shown go by the one picker.
import { h, choiceChips, byName } from './util.js';
import { get, post } from './api.js';
import { S, onReset } from './state.js';
import { control, names as linkNames, learn, choiceWords, thingsOf, pickLinks, filler, dayWord, ALL_GROUPS } from './fields.js';
import { pickEvent, pickDialog, topicOf, userItems } from './picker.js';
import { nodeWords, kindName } from './xcanvas.js';

export const LABEL_AT_MOST = 60;
const cut = (text) => String(text || '').replace(/\s+/g, ' ').trim().slice(0, LABEL_AT_MOST);
const lower = (id) => String(id).toLowerCase();
const nameById = (id) => linkNames.get(lower(id)) || linkNames.get(String(id)) || '';

export const KIND_HELP = {
  event: 'Starts when Milestone reports the chosen event.',
  time: 'Starts every so many minutes, or at a time of day.',
  schedule: 'True between two times of day, on the chosen days.',
  compare: 'True while a data point compares with a number as said.',
  all: 'Passes once every input came within the time.',
  any: 'Passes whenever one of its inputs comes.',
  order: 'Passes when the inputs come one after the other within the time.',
  once: 'Lets one event through, then blocks for a while.',
  wait: 'Holds an event for a while, then passes it on.',
  only: 'Passes an event only while its conditions are true.',
  wall: 'Shows cameras or a view in the Viewing mode of chosen users.',
  bookmark: 'Adds a bookmark on a camera.',
  trigger: 'Triggers a user-defined event of Milestone.',
  output: 'Switches an output on or off.',
  point: 'Counts a data point up or down, or sets it.',
};
export const FAMILIES = [['Event', ['event', 'time']], ['State', ['schedule', 'compare']], ['Logic', ['all', 'any', 'order', 'once', 'wait', 'only']], ['Action', ['wall', 'bookmark', 'trigger', 'output', 'point']]];

/** What a node is called in menus, toasts and the log: its label, else its own words. */
export const titleOf = (node) => node.label || nodeWords(node).title;

/** The words of a node on the canvas: a schedule's label would say its times twice. */
export const describe = (node) => nodeWords(node.kind === 'schedule' ? { ...node, label: '' } : node);

// ---------- the events of Milestone, by group, read once for a user

let catalogue = null;
onReset(() => { catalogue = null; views = null; });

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
      const walk = (list, path) => { for (const g of list || []) { const at = [...path, g.name]; for (const v of g.views || []) out.set(String(v.id), { name: v.name, sub: at.join(' / ') }); walk(g.groups, at); } };
      walk(r.groups, []);
      return out;
    }, () => { views = null; return new Map(); });
  }
  return views;
}

// ---------- the pieces of a panel

const row = (label, ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, label), h('span', { class: 'grow cam-ctl' }, ctl));
const chooser = (said, label, run) => h('span', { class: 'link-ctl' }, h('span', { class: 'grow link-said', title: said }, said), h('button', { class: 'pill tiny', type: 'button', 'aria-label': label, onclick: run }, 'Choose…'));

/** A number with its unit. An empty field is `null` where `empty` says it may be, else it is not taken. */
function number(label, value, set, { min, max, unit = '', empty = false, whole = true } = {}) {
  const def = { valueType: whole ? 'int' : 'double', canSet: true, MinValue: min, MaxValue: max };
  const field = control(label, def, value ?? '', (x, ok) => {
    if (x === '') { if (empty) set(null); return; }
    if (ok) set(Number(x));
  }, { label });
  return row(label, unit ? h('span', { class: 'xr-unit' }, field, h('span', { class: 'sec' }, unit)) : field);
}

/** A choice of a few, as a select. */
function choice(label, options, value, set) {
  const select = h('ak-select', { value: String(value ?? ''), 'aria-label': label }, options.map(([v, text]) => h('option', { value: v }, text)));
  select.addEventListener('change', (e) => { if (e.target === select) set(String(e.detail ?? select.value)); });
  return row(label, select);
}

function time(label, value, set) {
  const el = h('ak-date', { type: 'time', value, label });
  el.addEventListener('change', () => { const t = String(el.value || '').slice(0, 5); if (/^\d\d:\d\d$/.test(t)) set(t); });
  return row(label, el);
}

/** The seven days as toggles; none pressed is every day. */
function days(list, set) {
  const on = new Set(list || []);
  return row('Days', h('span', { class: 'chips days', role: 'group', 'aria-label': 'Days, none pressed is every day' }, [1, 2, 3, 4, 5, 6, 7].map((d) => {
    const b = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': String(on.has(d)), 'aria-label': dayWord(d % 7, 'long') }, dayWord(d % 7));
    b.addEventListener('click', () => {
      if (on.has(d)) on.delete(d); else on.add(d);
      b.setAttribute('aria-pressed', String(on.has(d)));
      set([...on].sort((a, b) => a - b));
    });
    return b;
  })));
}

/** One link ({type, id}) chosen in the one picker, with its name. */
function oneThing({ label, type, id, pick }) {
  const said = () => (id ? nameById(id) || 'Gone' : 'None');
  const box = chooser(said(), `Choose the ${label.toLowerCase()}`, async () => {
    const r = await pickLinks({ title: label, types: [type], many: false, picked: id ? [{ type, id }] : [] });
    if (!r?.[0]?.id) return;
    id = lower(r[0].id);
    box.querySelector('.link-said').textContent = said();
    pick(id, nameById(id));
  });
  // The names are learned from the list of its kind.
  if (id && !nameById(id)) thingsOf(type).then(() => { box.querySelector('.link-said').textContent = said(); }, () => {});
  return row(label, box);
}

// ---------- the editors, by kind. `now()` is the node as the canvas has it, `set(patch)` changes it.

const SHOWS = [['cameras', 'Cameras', 'cctv'], ['xview', 'View', 'dashboard'], ['blank', 'Nothing', 'square'], ['back', 'What showed before', 'history']];

function eventRows(now, set, put) {
  const cat = events();
  let def = null; // the definition of the sources this event may have
  const sourcesOf = async () => {
    const node = now();
    def = null;
    if (!node.group || !node.event) return;
    const r = await cat.draft({ startEventGroup: node.group, startEventType: node.event });
    learn(r.names);
    def = r.definitions?.startEventSources || null;
    // Names of what is chosen already.
    await Promise.all([...new Set((now().sources || []).map((s) => s.type))].map((t) => thingsOf(t).catch(() => null)));
  };
  let failed = '';
  const draw = () => {
    const node = now();
    const name = node.label || nameById(node.event) || (node.event ? 'Unknown event' : 'None');
    put(
      row('Event', chooser(name, 'Choose the event', async () => {
        try {
          const r = await pickEvent({ title: 'Event', groups: await cat.groups(), eventsOf: cat.eventsOf, cache: cat.cache, now: { group: node.group, type: node.event } });
          if (!r || (r.group === node.group && lower(r.type) === node.event)) return;
          linkNames.set(lower(r.type), r.label);
          set({ group: r.group, event: lower(r.type), sources: [], label: cut(r.label) });
          await sourcesOf();
          failed = '';
        } catch (e) { failed = e.message; }
        draw();
      })),
      node.event && def ? row('Sources', control('startEventSources', def, node.sources, (x) => { set({ sources: (Array.isArray(x) ? x : x ? [x] : []).map(({ type, id }) => (id === undefined ? { type } : { type, id: lower(id) })) }); }, { none: 'Any', label: 'Sources' })) : null,
      failed ? h('p', { class: 'xr-note bad' }, failed) : null);
  };
  draw();
  if (now().event) sourcesOf().then(draw, (e) => { failed = e.message; draw(); });
}

function wallRows(now, set, put) {
  const users = S.data.users || [];
  const userGroups = S.data.groups || [];
  for (const u of users) linkNames.set(u.sid.toUpperCase(), u.displayName);
  for (const g of userGroups) linkNames.set(String(g.id), g.name);
  const userName = (u) => nameById(u) || 'A user that is gone';
  const groupName = (g) => nameById(g) || 'A user group that is gone';
  let shown = new Map();
  const viewName = (id) => shown.get(String(id))?.name || '…';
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
      }, { label: 'Cameras' })),
      number('Into cell', s.cell, (n) => show({ cell: n }), { min: 1, max: 64, empty: true })];
    } else if (s.kind === 'xview') {
      more = row('View', chooser(s.id ? viewName(s.id) : 'None', 'Choose the view', async () => {
        views = null;
        shown = await readViews();
        const p = await pickDialog({ title: 'View', many: false, picked: new Set(s.id ? [s.id] : []), items: [...shown].map(([id, v]) => ({ id, name: v.name, sub: v.sub, icon: 'dashboard' })).sort((a, b) => byName(a.name, b.name)), placeholder: 'Search views…', label: 'Views', need: 'Choose a view.' });
        if (p?.[0]) { show({ id: p[0].id }); draw(); }
      }));
    }
    put(
      row('Users', chooser(w.users.map(userName).join(', ') || 'None', 'Choose the users', async () => {
        const r = await pickDialog({ title: 'Users', many: true, picked: new Set(w.users), items: userItems(users), placeholder: 'Search users…', label: 'Users', sort: false });
        if (r) { who({ users: r.map((x) => x.id) }); draw(); }
      })),
      row('User groups', chooser(w.groups.map(groupName).join(', ') || 'None', 'Choose the user groups', async () => {
        const r = await pickDialog({ title: 'User groups', many: true, picked: new Set(w.groups.map(String)), items: userGroups.map((g) => ({ id: String(g.id), name: g.name, icon: 'group' })), placeholder: 'Search user groups…', label: 'User groups' });
        if (r) { who({ groups: r.map((x) => x.id) }); draw(); }
      })),
      row('Shows', choiceChips(SHOWS, s.kind, (k) => { if (k === now().show.kind) return; show({ kind: k, id: '', cameras: [], cell: null }); draw(); }, 'What it shows')),
      more,
      number('For', node.for, (n) => set({ for: n }), { min: 5, max: 86400, unit: 's', empty: true }));
  };
  draw();
  const s = now().show;
  if (s.kind === 'xview') readViews().then((all) => { shown = all; draw(); });
  if (s.kind === 'cameras' && s.cameras.some((c) => !nameById(c))) thingsOf('cameras').then(draw, () => {});
}

/** The rows of one kind; `put(...rows)` fills the card, keeping the focus where it was. */
function editor(kind, { now, set, put, points }) {
  if (kind === 'event') return eventRows(now, set, put);
  if (kind === 'wall') return wallRows(now, set, put);
  if (kind === 'time') {
    const draw = () => {
      const n = now();
      const at = n.at !== undefined && n.at !== null;
      put(row('Runs', choiceChips([['every', 'Every so often'], ['at', 'At a time']], at ? 'at' : 'every', (v) => {
        set(v === 'at' ? { at: '07:00', every: undefined, days: [] } : { every: 60, at: undefined, days: undefined });
        draw();
      }, 'When it runs')),
      at ? [time('At', n.at, (t) => set({ at: t })), days(n.days, (d) => set({ days: d }))] : number('Every', n.every, (v) => set({ every: v }), { min: 1, max: 1440, unit: 'min' }));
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
      const pointRow = choice('Data point', [['', 'Choose…'], ...(n.point && !known.some(([id]) => id === n.point) ? [[n.point, 'Gone']] : []), ...known], n.point, (id) => set({ point: id, label: cut(list.find((p) => String(p.id) === id)?.name) }));
      if (kind === 'compare') {
        return put(pointRow, choice('Is', [['above', 'Above'], ['below', 'Below'], ['equal', 'Equal to'], ['atleast', 'At least'], ['atmost', 'At most']], n.is, (v) => set({ is: v })),
          number('Value', n.value, (v) => set({ value: v }), { whole: false }));
      }
      return put(pointRow, choice('Does', [['up', 'Count up'], ['down', 'Count down'], ['set', 'Set to']], n.op, (v) => { set({ op: v, value: v === 'set' ? 0 : 1 }); draw(); }),
        number(n.op === 'set' ? 'Value' : 'By', n.value ?? (n.op === 'set' ? 0 : 1), (v) => set({ value: v }), { whole: false }));
    };
    return draw();
  }
  const n = now();
  if (kind === 'all' || kind === 'order') return put(number('Within', n.within, (v) => set({ within: v }), { min: 1, max: 3600, unit: 's' }));
  if (kind === 'once') return put(number('Once in', n.in, (v) => set({ in: v }), { min: 1, max: 86400, unit: 's' }));
  if (kind === 'wait') return put(number('Wait', n.for, (v) => set({ for: v }), { min: 1, max: 3600, unit: 's' }));
  if (kind === 'bookmark') {
    const header = control('header', { valueType: 'string', canSet: true }, n.header, (v) => set({ header: v.slice(0, 100) }), { label: 'Headline' });
    header.setAttribute('maxlength', '100');
    return put(oneThing({ label: 'Camera', type: 'cameras', id: n.camera, pick: (id, name) => set({ camera: id, label: cut(`Bookmark on ${name}`) }) }),
      row('Headline', header),
      number('Before', n.before, (v) => set({ before: v }), { min: 0, max: 3600, unit: 's' }),
      number('After', n.after, (v) => set({ after: v }), { min: 0, max: 3600, unit: 's' }));
  }
  if (kind === 'trigger') return put(oneThing({ label: 'User-defined event', type: 'userDefinedEvents', id: n.event, pick: (id, name) => set({ event: id, label: cut(name) }) }));
  if (kind === 'output') {
    return put(oneThing({ label: 'Output', type: 'outputs', id: n.output, pick: (id, name) => set({ output: id, label: cut(name) }) }),
      choice('Does', [['on', 'Switch on'], ['off', 'Switch off']], n.on ? 'on' : 'off', (v) => set({ on: v === 'on' })));
  }
  return put(); // "Any of" and "Only if" have nothing to set
}

/**
 * The panel of a node. `ctx`: `node(id)` (as the canvas has it now), `update(node)`, `points()`, `test(id, act)`,
 * `runNow(id)`, `blocked` (why neither runs now, or '').
 */
export function nodePanel(node, ctx) {
  const rows = h('div', { class: 'group set-rows xr-rows' });
  const put = filler(rows);
  let last = node;
  const now = () => ctx.node(node.id) || last;
  const set = (patch) => {
    const next = { ...now(), ...patch };
    for (const key of Object.keys(next)) if (next[key] === undefined) delete next[key];
    last = next;
    ctx.update(next);
  };
  editor(node.kind, { now, set, put, points: ctx.points });
  const family = FAMILIES.find(([, k]) => k.includes(node.kind))?.[0] || '';
  const action = family === 'Action';
  const source = node.kind === 'event' || node.kind === 'time';
  const run = (text, act) => h('button', { class: 'pill small', type: 'button', disabled: !!ctx.blocked(), 'data-tip': ctx.blocked() || null, onclick: act }, text);
  const bar = h('div', { class: 'xr-runbar' }, action ? run('Run now', () => ctx.runNow(node.id)) : null, source ? run('Test', () => ctx.test(node.id, false)) : null);
  const el = h('div', { class: 'xr-panel' },
    h('div', { class: 'cap' }, family),
    h('h3', {}, kindName(node.kind)),
    h('p', { class: 'sec' }, KIND_HELP[node.kind]),
    rows.childElementCount ? rows : null,
    bar.childElementCount ? bar : null);
  return { el, focus: () => el.querySelector('input, button, [tabindex="0"]')?.focus(), refresh: () => { for (const b of bar.children) { b.disabled = !!ctx.blocked(); if (ctx.blocked()) b.dataset.tip = ctx.blocked(); else delete b.dataset.tip; } } };
}
