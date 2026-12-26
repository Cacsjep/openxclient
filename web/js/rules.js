// "Rules and events" in the Configuration: the node of the tree, the lists of its seven kinds as last read, and the pages of
// the plain kinds (user-defined events, time profiles, notification profiles, analytics events, generic events). Rules and
// alarm definitions have pages of their own (rulewiz.js, alarmdefs.js). Everything is read and written with the user's own
// login: Milestone decides who may see and change what.
import { h, fill, toast, findToggle, byNameOf, when, plural } from './util.js';
import { get, post, put, del, download } from './api.js';
import { S, can, onReset } from './state.js';
import { go } from './nav.js';
import { confirmDialog, formDialog, keepFocus, menuAt, said, working } from './ui.js';
import { rows, label, choiceWords, names as linkNames, forgetThings, rereadThings, learnWhy } from './fields.js';
import { calendarPart, ONE, SERIES } from './timeprofiles.js';
import { card, columns } from './sheet.js';

/** The kinds, in the order of the tree. `api` is where the service lists them; `may` the right that lets one change them. */
export const KINDS = [
  { key: 'rules', title: 'Rules', icon: 'bolt', word: 'rule', api: 'rules', may: 'rules' },
  { key: 'timeprofiles', title: 'Time profiles', icon: 'calendar', word: 'time profile', api: 'events/timeprofiles', may: 'management' },
  { key: 'notificationprofiles', title: 'Notification profiles', icon: 'mail', word: 'notification profile', api: 'events/notificationprofiles', may: 'management' },
  { key: 'userevents', title: 'User-defined events', icon: 'bell', word: 'user-defined event', api: 'events/userevents', may: 'userEvents' },
  { key: 'analyticsevents', title: 'Analytics events', icon: 'pulse', word: 'analytics event', api: 'events/analyticsevents', may: 'management' },
  { key: 'genericevents', title: 'Generic events', icon: 'input', word: 'generic event', api: 'events/genericevents', may: 'management' },
  { key: 'alarmdefs', title: 'Alarm definitions', icon: 'siren', word: 'alarm definition', api: 'alarmdefs', may: 'alarmDefinitions' },
  // OpenXClient's own (walls.js): administrators only, also to see.
  { key: 'walls', title: 'XVideo-Wall', icon: 'wall', word: 'XVideo-Wall entry', many: 'XVideo-Wall entries', api: 'walls', admin: true },
];
export const kindOf = (key) => KINDS.find((k) => k.key === key);
/** Whether the user may make and change things of a kind. */
export const canKind = (k) => (k.admin ? !!S.admin : can(k.may));
/** The kind in a sentence ("No rules", "Search XVideo-Wall entries…"). */
const many = (k) => k.many || k.title.toLowerCase();
export const kindsShown = () => KINDS.filter((k) => !k.admin || S.admin);
const PLAIN = new Set(['timeprofiles', 'notificationprofiles', 'userevents', 'analyticsevents', 'genericevents']);

// ---------- the lists as last read, per kind: read when a kind is first opened and after every change

const cache = new Map(); // kind -> { items: [...] | null, error, asked, busy }
const listeners = new Set();
onReset(() => { for (const c of cache.values()) c.asked++; cache.clear(); forgetThings(); });
const slot = (kind) => { if (!cache.has(kind)) cache.set(kind, { items: null, error: '', asked: 0, busy: 0 }); return cache.get(kind); };
export const itemsOf = (kind) => cache.get(kind)?.items || null;
export const errorOf = (kind) => cache.get(kind)?.error || '';
export function whenRulesChange(fn) { listeners.add(fn); return () => listeners.delete(fn); }
const tell = () => { for (const fn of [...listeners]) fn(); };

/** Reads one kind again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadKind(kind) {
  const k = kindOf(kind);
  const c = slot(kind);
  const mine = ++c.asked;
  rereadThings(); // read again because something was changed, or somebody looks: what can be chosen goes along
  c.busy += 1;
  try {
    const r = await get(k.api);
    // Milestone that cannot read its rules answers no list (the service says why): what was read before stays, as after a failure.
    if (mine === c.asked && r.error) { c.error = r.error; c.unreadable = r.unreadable || null; } else if (mine === c.asked) {
      c.items = (r.items || []).sort(byNameOf);
      c.error = '';
      c.unreadable = r.unreadable || null;
      for (const x of c.items) if (x.id) linkNames.set(String(x.id).toLowerCase(), x.name);
      // What the items name (sources, time profiles, events, priorities), when the service names them with the list.
      for (const [id, name] of Object.entries(r.names || {})) if (name) linkNames.set(id.toLowerCase(), name);
      learnWhy(r.why);
      c.why = r.why || {};
      c.events = r.events || {};
    }
  } catch (e) {
    if (mine === c.asked) c.error = e.message;
  }
  c.busy -= 1;
  tell();
}
export function needKind(kind) { const c = slot(kind); if (!c.items && !c.busy && !c.error) loadKind(kind); }
export const reloadKinds = () => Promise.all([...cache.keys()].map(loadKind));
export const unreadableOf = (kind) => cache.get(kind)?.unreadable || null;
/** The names of events the list's items name, by id in small letters, as the service gave them with the list. */
export const eventsOf = (kind) => cache.get(kind)?.events || {};
/** Why Milestone cannot name an id the list's items name, by id in small letters, as the service gave it with the list. */
export const whyOf = (kind) => cache.get(kind)?.why || {};
/** Why a rule cannot be read or named whole, in the service's words: the ids of it Milestone cannot name, its event it does not know. */
export function namingTrouble(rule, why, events) {
  const text = JSON.stringify(rule).toLowerCase();
  const said = Object.entries(why).filter(([id]) => text.includes(id)).map(([, w]) => w);
  for (const k of ['startEventType', 'stopEventType']) if (rule[k] && events[String(rule[k]).toLowerCase()] === 'Unknown event') said.push(`${k === 'startEventType' ? 'Its event' : 'Its stop event'} is not known to Milestone.`);
  return [...new Set(said)];
}

// ---------- the tree

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

/** The kinds of events, under one folder "Events" of the tree; their keys stay `rx:<kind>`. */
export const EVENT_KINDS = new Set(['userevents', 'analyticsevents', 'genericevents']);
export const EVENTS_KEY = 'rx-events';

/** "Rules and events": a node per kind, the kinds of events in the folder "Events"; the items of a kind are read when it is first opened. */
export function rulesNode() {
  const kids = kindsShown().map(kindNode);
  const events = kids.filter((n) => EVENT_KINDS.has(n.rxKind));
  const at = kids.indexOf(events[0]);
  const rest = kids.filter((n) => !EVENT_KINDS.has(n.rxKind));
  rest.splice(at, 0, { key: EVENTS_KEY, kind: 'category', title: 'Events', icon: 'folder', kids: events });
  return { key: 'rx', kind: 'category', title: 'Rules and events', icon: 'bolt', kids: rest };
}
function kindNode(k) {
  const items = itemsOf(k.key);
  const key = `rx:${k.key}`;
  const off = (x) => x.enabled === false;
  return { key, kind: 'rxkind', rxKind: k.key, title: k.title, icon: k.icon,
    kids: items ? (items.length ? items.map((x) => ({ key: `${key}/${x.id}`, kind: 'rxitem', rxKind: k.key, item: x, title: nameWords(x), icon: k.icon, tone: off(x) ? 'off' : '',
      tip: [nameWords(x), off(x) ? 'Switched off' : null, x.description].filter(Boolean).join('\n') }))
      : [note(`${key}/none`, `No ${many(k)}`)])
      : [errorOf(k.key) ? note(`${key}/failed`, 'Could not read them. Press F5 to try again.', errorOf(k.key)) : note(`${key}/wait`, 'Reading…')] };
}

/** What the context menu of a row offers. */
export function rxActions(n) {
  const k = kindOf(n.rxKind);
  if (n.kind === 'rxkind') return [canKind(k) && { label: `New ${k.word}…`, icon: 'plus', run: () => create(k.key) }];
  if (n.kind !== 'rxitem') return [];
  const x = n.item;
  return [
    k.key === 'userevents' && can('trigger') && { label: 'Trigger', icon: 'bolt', run: () => trigger(x) },
    ...(hooks.more[k.key]?.(x) || []),
    hooks.copy[k.key] && canKind(k) && { label: 'Copy…', icon: 'copy', run: () => hooks.copy[k.key](x) },
    canKind(k) && !builtIn(x) && { label: 'Delete…', icon: 'trash', danger: true, run: () => remove(k.key, x) },
  ];
}
/** The right mouse button and the menu key on a row of a list open the menu the same thing has in the tree. */
export const rowMenu = (kind, item) => (e) => { e.preventDefault(); menuAt(e.clientX, e.clientY, rxActions({ kind: 'rxitem', rxKind: kind, item }), item.name); };
/**
 * Rules and alarm definitions hang their own new, copy and delete in here (rulewiz.js, alarmdefs.js). `chosen()` gives the rules
 * chosen in the tree with Ctrl or Shift (tree.js).
 */
export const hooks = { create: {}, copy: {}, remove: {}, removeMany: {}, page: {}, list: {}, more: {}, chosen: () => [] };

/** The rules as one JSON file, as the service hands it over: `ids` some of them, else all (AGENTS.md 6.17). */
export async function exportRules(ids = []) {
  try { await download(`rules/export${ids.length ? `?ids=${ids.join(',')}` : ''}`); } catch (e) { toast(e.message, { kind: 'bad' }); }
}

/** The mark of something that is switched off. */
export const offMark = () => said('minuscircle', 'Off', 'off');
export const builtIn = (x) => typeof x.subtype === 'string' && x.subtype !== 'UserDefined';
/** The name a person reads: Milestone names its built-in events by an identifier ("RequestStartRecording"). */
export const nameWords = (x) => (builtIn(x) ? choiceWords({ displayName: x.name }) : x.name) || '(no name)';

// ---------- actions

/** The rules, alarm definitions and patrolling profiles that name a thing, as words. */
export const usedWords = (used) => (used || []).map((u) => `${{ rule: 'the rule', patrol: 'the patrolling profile' }[u.kind] || 'the alarm definition'} “${u.name}”`);
/** What the question before a delete says about who names the thing; `used` is null when that could not be read. */
export const usedQuestion = (used) => (!used ? 'Whether a rule uses it could not be read. It cannot be brought back.' : used.length ? `It is named by ${usedWords(used).join(', ')}, which then ${used.length === 1 ? 'misses' : 'miss'} it.` : 'It cannot be brought back.');

let creating = false; // a second press while a new one is being opened (or open) opens no second one
export async function create(kind) {
  if (creating) return undefined;
  creating = true;
  try { return await createOne(kind); } finally { creating = false; }
}
async function createOne(kind) {
  if (hooks.create[kind]) return hooks.create[kind]();
  const k = kindOf(kind);
  const tpl = await get(`${k.api}/template`).catch((e) => { toast(e.message, { kind: 'bad' }); return null; });
  if (!tpl) return;
  const defs = tpl.definitions || {};
  // What a new one asks for, in Milestone's order: settable keys of its template, nothing that is hidden.
  const keys = Object.keys(tpl.params || {}).filter((key) => defs[key]?.canSet && !defs[key]?.hidden);
  const values = {};
  for (const key of keys) values[key] = tpl.params[key];
  if (kind === 'notificationprofiles' && Array.isArray(values.recipients)) values.recipients = values.recipients.filter(Boolean);
  const bad = new Set();
  let made = null;
  const how = await formDialog({ title: `New ${k.word}`, wide: keys.length > 3,
    body: h('div', { class: 'group' }, rows(keys, values, defs, (key, v, ok) => { values[key] = v; if (ok) bad.delete(key); else bad.add(key); })),
    primary: { label: 'Create', async run() {
      if (!String(values.name || '').trim()) throw new Error('A name is needed.');
      if (bad.size) throw new Error(`${label([...bad][0])} cannot be taken as it is.`);
      // A choice the template leaves empty (the data source of a generic event) is the user's to make.
      const unchosen = keys.find((key) => defs[key].valueType === 'enum' && (values[key] ?? '') === '' && (defs[key].options || []).length);
      if (unchosen) throw new Error(`Choose the ${label(unchosen).toLowerCase()}.`);
      made = await post(k.api, { values });
      await loadKind(kind);
    } } });
  if (how === 'saved' && made) { toast(`Created ${k.word} “${made.name}”`); go(`rx:${kind}/${made.id}`); }
}

/** Deletes after a question; `known` is who names it, when the page has read that already. */
export async function remove(kind, x, known) {
  if (hooks.remove[kind]) return hooks.remove[kind](x);
  const k = kindOf(kind);
  const one = known ? { usedBy: known } : await get(`${k.api}/${x.id}`).catch(() => null);
  const ok = await confirmDialog(usedQuestion(one?.usedBy || []), {
    title: `Delete ${k.word} “${x.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`${k.api}/${x.id}`); await loadKind(kind); },
  });
  if (!ok) return;
  toast(`Deleted ${k.word} “${x.name}”`);
  if (opened === `${kind}/${x.id}`) go(`rx:${kind}`);
}

export async function trigger(x) {
  await working(`Triggering “${nameWords(x)}”`, () => post(`events/userevents/${x.id}/trigger`), `Triggered “${nameWords(x)}”`, `trigger:${x.id}`);
}

// ---------- pages

/** The page of a key under "Rules and events": `rx:<kind>` is the list, `rx:<kind>/<id>` one of them. */
let opened = ''; // the param of the page that shows
/** Whether the page of `param` (`<kind>/<id>`) is the one that shows: a delete leads to the list only from there. */
export const isOpen = (param) => opened === param;
export function rxPage(main, ctx) {
  const page = pageOf(main, ctx);
  opened = ctx.param;
  return { ...(page || {}), stop: () => { if (opened === ctx.param) opened = ''; page?.stop?.(); } };
}
function pageOf(main, ctx) {
  const [kind, id] = ctx.param.split('/');
  const k = kindOf(kind);
  if (!k || (k.admin && !S.admin)) return null;
  if (!id) return listPage(main, ctx, k);
  if (hooks.page[kind]) return hooks.page[kind](main, ctx, id);
  if (PLAIN.has(kind)) return thingPage(main, ctx, k, id);
  fill(main, h('ak-empty', { heading: 'Not available here' }));
  return null;
}

function listPage(main, { chrome }, k) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: `Search ${many(k)}…`, oninput: (e) => { term = e.currentTarget.value; paint(); } });
  // Every kind draws its own list (rulewiz.js, alarmdefs.js, walls.js, rxlists.js), with the search in its own row.
  const own = hooks.list[k.key]({ repaint: () => paint(), search: findToggle(search, `Search ${many(k)}`), term: () => term });
  chrome({ title: k.title, icon: k.icon, actions: [canKind(k) ? h('button', { class: 'pill primary', type: 'button', onclick: () => create(k.key) }, `New ${k.word}`) : null] });
  const box = h('div', {});
  const paint = () => {
    const items = itemsOf(k.key);
    const error = errorOf(k.key);
    const shown = items?.length ? own.show(items) : null;
    fill(box, error ? h('ak-banner', { kind: 'bad' }, error) : null, k.key === 'rules' ? hooks.unreadable?.() : null,
      !items ? (error ? null : h('ak-empty', { kind: 'loading', heading: 'Reading' })) : items.length ? [own.bar, shown || h('ak-empty', { heading: 'Nothing matches' })] : h('ak-empty', { heading: `No ${many(k)}` }));
  };
  const off = whenRulesChange(() => (main.isConnected ? paint() : off()));
  fill(main, box);
  paint();
  loadKind(k.key);
  return { update: () => true, stop: () => { off(); own.stop?.(); } };
}

/**
 * What is typed on a page and not saved yet, with its save bar: `{ changes, bar, dirty, mark, set, save }`. `item()` is what Milestone
 * has, `write(changes)` saves and reads it again, `undo()` draws the page after Discard, `word(key)` names a field that cannot be
 * taken. What is typed while a save runs stays a change, and a second save waits for the one that runs.
 */
export function pageEdits({ item, write, undo, word = label }) {
  const changes = {};
  const bad = new Set();
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const said = h('span', { class: 'grow' });
  const saveButton = h('button', { class: 'pill primary', type: 'button', onclick: () => save() }, 'Save');
  const drop = h('button', { class: 'pill', type: 'button', onclick: () => { for (const key of Object.keys(changes)) delete changes[key]; bad.clear(); mark(); undo(); } }, 'Discard');
  const bar = h('div', { class: 'cam-save', hidden: true }, said, drop, saveButton);
  const dirty = () => Object.keys(changes).length > 0;
  const mark = () => { bar.hidden = !dirty(); said.textContent = dirty() ? plural(Object.keys(changes).length, 'change') : ''; };
  let flight = {}; // what a running save has sent: the value from before it is a change again
  const set = (key, v, ok = true) => {
    if (ok && !(key in flight) && same(v, item()[key])) delete changes[key]; else changes[key] = v;
    if (ok) bad.delete(key); else bad.add(key);
    mark();
  };
  let saving = null;
  async function saveNow() {
    const sent = flight = { ...changes };
    saveButton.disabled = drop.disabled = true;
    try {
      await write(sent, () => { for (const [key, v] of Object.entries(sent)) if (same(changes[key], v)) delete changes[key]; mark(); });
      return !dirty();
    } catch (e) {
      toast(e.message, { kind: 'bad' });
      return false;
    } finally {
      flight = {};
      for (const key of Object.keys(changes)) if (!bad.has(key) && same(changes[key], item()[key])) delete changes[key];
      mark();
      saveButton.disabled = drop.disabled = false;
      keepFocus(saveButton);
    }
  }
  const save = async () => {
    if (saving) return saving;
    if (!dirty()) return true;
    if (bad.size) { toast(`${word([...bad][0])} cannot be taken as it is.`, { kind: 'bad' }); return false; }
    saving = saveNow().finally(() => { saving = null; });
    return saving;
  };
  return { changes, bar, dirty, mark, set, save };
}

// Keys a page of a plain thing does not show: ids, Milestone's own bookkeeping, what is said elsewhere.
const SKIP = new Set(['id', 'displayName', 'relations', 'createdDate', 'shadowId', 'subtype', 'usedBy', 'lastModified', ONE, SERIES]);

/** The page of one plain thing: its values as a sheet, Save and Discard, who names it, Trigger and Delete. */
function thingPage(main, { chrome }, k, id) {
  // The title of the page before stays not a moment longer: the name as the list read it, no actions until it is read.
  const listed = itemsOf(k.key)?.find((x) => x.id === id);
  chrome({ title: listed ? nameWords(listed) : k.word, icon: k.icon });
  let item = null;
  let defs = {};
  let used = null;
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => paint(), async write(changes, saved) {
    await put(`${k.api}/${id}`, { changes });
    saved();
    await load();
    loadKind(k.key);
  } });

  async function load() {
    try {
      const r = await get(`${k.api}/${id}`);
      if (!main.isConnected) return; // another page shows by now
      item = r.item; defs = r.definitions || {}; used = r.usedBy;
      paint();
    } catch (e) {
      if (!main.isConnected) return;
      chrome({ title: item ? nameWords(item) : k.word, icon: k.icon });
      fill(body, h('ak-empty', { heading: e.message }));
    }
  }
  function paint() {
    const editable = canKind(k) && !builtIn(item);
    // The calendar of a time profile of the kind Calendar: its appointments and series (timeprofiles.js).
    const calendar = k.key === 'timeprofiles' && item.timeProfileType === 'Calendar' ? calendarPart({ profile: { ...item, id }, used, editable, reload: () => load() }) : null;
    chrome({ title: nameWords(item), icon: k.icon, actions: [
      ...(calendar?.actions || []),
      k.key === 'userevents' && can('trigger') ? h('button', { class: 'pill', type: 'button', onclick: () => trigger(item) }, 'Trigger') : null,
      editable ? h('button', { class: 'pill', type: 'button', onclick: () => remove(k.key, item, used || []) }, 'Delete') : null,
    ] });
    const keys = Object.keys(item).filter((key) => !SKIP.has(key) && defs[key] && !defs[key].hidden);
    const values = { ...item, ...edits.changes };
    const set = editable ? defs : Object.fromEntries(keys.map((key) => [key, { ...defs[key], canSet: false }]));
    // What a notification profile sends as pictures is a card of its own, beside what the e-mail says.
    const cut = keys.indexOf('includeImages');
    const lines = (list) => rows(list, values, set, edits.set);
    fill(body,
      columns([
        card('General', [lines(cut > 0 ? keys.slice(0, cut) : keys),
          item.lastModified ? h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Last changed'), h('span', { class: 'grow cam-value' }, when(item.lastModified))) : null]),
      ], [
        cut > 0 ? card('Pictures', lines(keys.slice(cut)), { icon: 'image' }) : null,
        used && used.length ? card('Named by', used.map((u) => h('button', { class: 'row', type: 'button', onclick: () => go(`rx:${u.kind === 'rule' ? 'rules' : 'alarmdefs'}/${u.id}`) },
          h('span', { class: 'grow' }, h('span', { class: 'title' }, u.name), h('span', { class: 'sub' }, u.kind === 'rule' ? 'Rule' : 'Alarm definition')))), { icon: 'bolt' }) : null,
      ]),
      calendar?.el,
      edits.bar);
    edits.mark();
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  load();
  return { dirty: edits.dirty, save: edits.save, update: () => true };
}
