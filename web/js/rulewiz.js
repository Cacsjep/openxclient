// Rules: the wizard of a new rule (and of one part of a rule), the page of one rule as a card When → If → Then → Until with a button per part, copy,
// delete, and removing a rule that Milestone cannot read back. What a step asks is what Milestone asks: the service sends the start
// part so far as a look-ahead (never with a stop, so Milestone never takes it for a whole rule) and the step shows what came back.
// A rule is written whole by the service, after it checked it (AGENTS.md section 6.17).
import { h, fill, toast, icon, plural, byName, byNameOf, matches, choiceChips, keep, kept, moreLine } from './util.js';
import { get, post, put, del } from './api.js';
import { S, can, onReset } from './state.js';
import { go } from './nav.js';
import { confirmDialog, formDialog, progressDialog, menuAt, said, tag, tags, working } from './ui.js';
import { pickEvent, pickDialog, topicOf } from './picker.js';
import { control, learn, learnWhy, tipOf, nameOf, shown, label, wizard, filler, linkTypes, choiceWords, pickLinks, isGone, EVENT_DEVICE, ALL_GROUPS } from './fields.js';
import { hooks, loadKind, unreadableOf, isOpen, itemsOf, eventsOf, whyOf, namingTrouble, pageEdits, offMark, rowMenu, exportRules } from './rules.js';
import { card as formCard, columns } from './sheet.js';
import './rxlists.js'; // the lists of the plain kinds, which draw rules with `hooks.strip`

const KIND = 'rules';
const CONDITIONS = ['always', 'withinTimeProfile', 'outsideTimeProfile', 'timeOfDayBetween', 'daysOfWeek', 'withinWindow', 'failoverActive', 'failoverInactive'];
const STOP_KEYS = ['stopRuleType', 'stopEventGroup', 'stopEventType', 'stopEventSources', 'timerTime', 'stopActions'];
const condOf = (k) => { const p = String(k).split('.')[0]; return CONDITIONS.includes(p) ? p : null; };
const isStop = (k) => STOP_KEYS.includes(k) || k.startsWith('stop.');
const isStart = (k) => ['name', 'description', 'startRuleType', 'startEventGroup', 'startEventType', 'startEventSources', 'startActions'].includes(k) || !!condOf(k) || k.startsWith('start.') || k.startsWith('schedule.');
const partOf = (k) => (k === 'startRuleType' ? 'kind' : k.startsWith('startEvent') ? 'event' : k.startsWith('schedule.') ? 'schedule' : condOf(k) ? 'conditions'
  : k === 'startActions' || k.startsWith('start.') ? 'actions' : isStop(k) ? 'stop' : 'general');
/** What the stop may hold, by the way it stops. */
const STOP_ALLOWS = { None: ['stopRuleType'], Timer: ['stopRuleType', 'timerTime', 'stopActions'], Event: ['stopRuleType', 'stopEventGroup', 'stopEventType', 'stopEventSources', 'stopActions'], TimeInterval: ['stopRuleType', 'stopActions'] };
const stopAllows = (v, k) => (STOP_ALLOWS[v.stopRuleType] || ['stopRuleType']).includes(k) || (k.startsWith('stop.') && v.stopRuleType && v.stopRuleType !== 'None');

const PART_WORDS = { rule: 'the name', event: 'the event', schedule: 'the schedule', conditions: 'the conditions', actions: 'the actions', stop: 'the stop', finish: 'the rule' };
const andList = (a) => (a.length > 1 ? `${a.slice(0, -1).join(', ')} and ${a[a.length - 1]}` : a[0] || '');
const STEPS = { rule: 0, event: 1, schedule: 2, conditions: 3, actions: 4, stop: 5, finish: 6 };
const KIND_WORDS = { Event: 'On an event', TimeInterval: 'In a time interval', RecurringTime: 'On a recurring time' };
const STOP_WORDS = { None: 'No actions when it ends', Event: 'On an event', Timer: 'After a time', TimeInterval: 'At the end of the interval' };
const COND_WORDS = { withinTimeProfile: 'Within a time profile', outsideTimeProfile: 'Outside a time profile', timeOfDayBetween: 'Within a time of day', daysOfWeek: 'On days of the week',
  withinWindow: 'Within a time window', failoverActive: 'While failover is active', failoverInactive: 'While failover is inactive' };
const WORDS = { name: 'Name', description: 'Description', startRuleType: 'It starts', startEventGroup: 'Event group', startEventType: 'Event', startEventSources: 'Sources', stopEventGroup: 'Event group', stopEventType: 'Event',
  stopEventSources: 'Sources', startActions: 'Actions', stopActions: 'Actions', timerTime: 'Seconds', stopRuleType: 'It stops', 'schedule.Frequency': 'Repeats', 'schedule.DailyFrequency': 'In a day',
  'schedule.DailyFrequency.Once.StartTime': 'At', 'schedule.Frequency.Monthly.Day': 'Day of the month', 'schedule.Frequency.Daily.Every': 'Every … days',
  'schedule.Frequency.Weekly.Every': 'Every … weeks', 'schedule.Frequency.Monthly.Every': 'Every … months', 'schedule.Frequency.MonthlyRelative.Every': 'Every … months' };
/** What is asked for when one of these is still empty; event group and event are one control. */
const CHOOSE = { startEventGroup: 'Choose the event.', startEventType: 'Choose the event.', startEventSources: 'Choose at least one source.', startActions: 'Choose what the rule does.' };
const wordOf = (k) => WORDS[k] || COND_WORDS[k] || label(k);

/** What an action does to the world, said before a rule with it is made: everything but a log entry and a bookmark acts on something. An action of a plug-in is named, as one. */
const EFFECTS = [
  [/^SetDeviceOutputState/, 'switches outputs of devices (doors, sirens, lights)'],
  [/^(PtzMove|StartPatrolling|PausePatrolling|ResumePatrolling|StopPatrolling)/, 'moves PTZ cameras'],
  [/^(StartRecording|StopRecording|StartSetRecordingFramerate|StopSetRecordingFramerate|StartRecordAllFrames|StopRecordAllFrames|ActivateArchiving)/, 'changes what is recorded'],
  [/^(StartFeed|StopFeed|StartSetFramerate|StopSetFramerate|RetrieveEdgeStorage)/, 'changes what devices send'],
  [/^DeviceChangeSettings/, 'changes the settings of devices'],
  [/^(SendNotification|MailNotification)/, 'sends e-mails'],
  [/^(VideoWall|SetMatrixView)/, 'changes what video walls and Matrix show'],
  [/^TriggerEventOnRemoteSite/, 'triggers an event on another site'],
  [/^(StartPluginOnDevices|StopPluginOnDevices)/, 'starts or stops plug-ins on devices'],
];
const HARMLESS = new Set(['CreateLogEntry', 'SetBookmark']);
/** An action of a plug-in ("MIPAction:<id>"): its id is that of one system, so Milestone's look-ahead says what it asks. */
const ofPlugin = (a) => /^MIPAction/.test(a);
const listOf = (x) => String(x || '').split(';').filter(Boolean);
/**
 * What the actions do to the world, each thing said once: "When it runs and when it stops, this rule changes what is recorded." or
 * "When it runs, this rule moves PTZ cameras. When it stops, it runs the plug-in action “Activate relay”, which …", or ''.
 */
function effects(st) {
  const v = st.v;
  const of = (acts, side) => {
    const said = new Set();
    const plugins = acts.filter(ofPlugin).map((a) => `“${strip(actionName(st, side, a))}”`);
    for (const a of acts) if (!HARMLESS.has(a) && !ofPlugin(a)) said.add((EFFECTS.find(([re]) => re.test(a)) || [null, 'acts on devices or other systems'])[1]);
    if (plugins.length) said.add(`runs the plug-in ${plugins.length === 1 ? 'action' : 'actions'} ${andList(plugins)}, which can act on devices or other systems`);
    return said;
  };
  const start = of(listOf(v.startActions), 'start');
  const stop = v.stopRuleType && v.stopRuleType !== 'None' ? of(listOf(v.stopActions), 'stop') : new Set();
  const both = [...start].filter((x) => stop.has(x));
  const first = [...start].filter((x) => !stop.has(x));
  const last = [...stop].filter((x) => !start.has(x));
  return [both.length ? `When it runs and when it stops, this rule ${andList(both)}.` : '',
    first.length ? `When it runs, ${both.length ? 'it also' : 'this rule'} ${andList(first)}.` : '',
    last.length ? `When it stops, ${both.length ? 'it also' : first.length ? 'it' : 'this rule'} ${andList(last)}.` : ''].filter(Boolean).join(' ');
}

/** "External", the one source of an external event (measured on 2026 R2: the same id in every rule of a user-defined event). */
const EXTERNAL = 'e8bd6cee-1119-4296-ba91-e3803e2c591e';
const externals = (def) => (linkTypes(def).includes('externals') ? [{ type: 'externals', id: EXTERNAL }] : []);
const empty = (x) => x === null || x === undefined || (typeof x === 'string' && !x.trim()) || (Array.isArray(x) && !x.length);
const strip = (t) => String(t || '').replace(/[<>]/g, '').replace(/\s+/g, ' ').trim();

// ---------- the state of a rule while it is edited

let stopTable = null;
const stopsOf = async () => (stopTable ||= await get('rules/stops').catch((e) => { stopTable = null; throw e; }));
/** A stop action as the table holds one, `{display, params}`; one of a plug-in as the service asked Milestone for it (`plugins`). */
const stopEntry = (st, a) => stopTable?.[a] || st.plugins?.[a];
/** The stop actions of plug-ins: those the start offers (Milestone offers the same at both ends, 2026 R2). */
const pluginStops = (st) => (st.defs.startActions?.options || []).filter((o) => ofPlugin(o.value));
/** Asks the service for the stop actions of plug-ins that are chosen and not yet known. */
async function learnPluginStops(st) {
  const values = {};
  for (const [k, x] of Object.entries(st.v)) if (isStart(k)) values[k] = x;
  for (const a of listOf(st.v.stopActions).filter((x) => ofPlugin(x) && !st.plugins?.[x])) (st.plugins ||= {})[a] = await post('rules/draft/stop', { values, action: a });
}
/** Gives what the chosen stop actions ask its default where it has no value yet. */
async function fillStops(st) {
  await learnPluginStops(st);
  for (const a of listOf(st.v.stopActions)) for (const [k, p] of Object.entries(stopEntry(st, a)?.params || {})) if (!(k in st.v)) st.v[k] = p.default;
}
/** The words of an action Milestone offers, at the start or at the stop. */
function actionName(st, side, a) {
  return st.defs[`${side}Actions`]?.options?.find((o) => o.value === a)?.displayName || (side === 'stop' ? stopEntry(st, a)?.display : '')
    || st.defs.startActions?.options?.find((o) => o.value === a)?.displayName || actionWord(a);
}

/** `v` the values, `defs` what Milestone said of them, `params` the start part it asked last (in its order). */
const stateOf = (values = {}, defs = {}, plugins = {}) => ({ v: { ...values }, defs: { ...defs }, plugins: { ...plugins }, kept: {}, params: {}, order: [], complete: false, line: Promise.resolve() });
/** Forgets a value for good (another event group has other events). */
const forget = (st, k) => { delete st.v[k]; delete st.kept[k]; };

/**
 * Asks Milestone what follows from the start part so far. Keys it no longer asks are put aside (while an earlier key is empty it asks
 * nothing after it) and come back when it asks them again; new ones come with its defaults.
 */
async function ask(st) {
  const values = {};
  for (const [k, x] of Object.entries(st.v)) if (isStart(k)) values[k] = x;
  const r = await post('rules/draft', { values });
  Object.assign(st.defs, r.definitions || {});
  learnGroups(st.defs.startEventGroup);
  st.params = r.params || {};
  st.said = typeof r.said === 'string' ? r.said.trim() : ''; // why Milestone stopped asking, when it said
  for (const k of Object.keys(st.v)) if (isStart(k) && !(k in st.params) && k !== 'name' && k !== 'description') { st.kept[k] = st.v[k]; delete st.v[k]; }
  for (const k of r.asks || []) if (k !== 'stopRuleType' && !(k in st.v)) st.v[k] = k in st.kept ? st.kept[k] : st.params[k];
  if ('always' in st.params) st.v.always = !CONDITIONS.slice(1).some((c) => st.v[c] === true);
  st.order = Object.keys(st.params);
  st.complete = 'stopRuleType' in st.params;
  // Another kind of rule stops in other ways: a stop it does not offer is chosen anew.
  const stops = st.complete && st.defs.stopRuleType?.options;
  if (stops?.length && st.v.stopRuleType && !stops.some((o) => o.value === st.v.stopRuleType)) for (const k of Object.keys(st.v)) if (isStop(k)) delete st.v[k];
}
/** One question at a time, in the order they were asked; one that failed does not hold up the next. */
const asked = (st) => (st.line = st.line.catch(() => {}).then(() => ask(st)));

/** The stop event's choices: Milestone is asked about it as about a start event. */
async function askStopEvent(st) {
  const values = { name: st.v.name || 'rule', startRuleType: 'Event' };
  if (st.v.stopEventGroup) values.startEventGroup = st.v.stopEventGroup;
  if (st.v.stopEventGroup && st.v.stopEventType) values.startEventType = st.v.stopEventType;
  const r = await post('rules/draft', { values });
  learnGroups(r.definitions?.startEventGroup);
  for (const [from, to] of [['startEventGroup', 'stopEventGroup'], ['startEventType', 'stopEventType'], ['startEventSources', 'stopEventSources']]) if (r.definitions?.[from]) st.defs[to] = r.definitions[from];
}

/** The rule as it is written: the start part Milestone asked, the stop part its way of stopping holds. */
function whole(st) {
  const out = {};
  for (const [k, x] of Object.entries(st.v)) {
    if (k === 'enabled') continue;
    if (isStart(k) && (k in st.params || k === 'name' || k === 'description')) out[k] = x;
    else if (isStop(k) && stopAllows(st.v, k)) out[k] = x;
  }
  return out;
}

/**
 * The first field of `test` that cannot be taken as it is. A field that is no longer asked (another event, an action taken away,
 * another way to stop) is forgotten first: its value went with it, so it holds nothing up.
 */
function badOne(st, test = () => true) {
  for (const k of [...(st.bad || [])]) {
    const gone = !(k in st.v) || (isStart(k) && k !== 'name' && k !== 'description' && !(k in st.params)) || (isStop(k) && !stopAllows(st.v, k));
    if (gone) st.bad.delete(k);
  }
  return [...(st.bad || [])].find(test);
}

/** A list without what no longer exists: the service takes that out on save. */
const alive = (x) => (Array.isArray(x) ? x.filter((l) => !isGone(l)) : x);
/** A single link to what no longer exists holds up the step: another is chosen. */
function noneGone(st, test) {
  const k = Object.keys(whole(st)).find((x) => test(x) && isGone(st.v[x]));
  if (k) throw new Error(`“${wordOf(k)}” names what no longer exists: choose another.`);
}

/** The keys of a part that still need a value. */
function missing(st, part) {
  return st.order.filter((k) => partOf(k) === part && k !== 'description' && st.defs[k]?.valueType !== 'bool' && !k.endsWith('.Delay') && empty(alive(st.v[k])));
}

// ---------- the words of a rule

/** Events of stored rules that Milestone's definitions do not offer, by their id in lower case, as the service named them. */
const eventNames = new Map();
onReset(() => eventNames.clear());
function opt(st, k, x = st.v[k]) {
  const o = st.defs[k]?.options?.find((y) => String(y.value) === String(x));
  if (o) return strip(choiceWords(o));
  const ev = (k === 'startEventType' || k === 'stopEventType') && eventNames.get(String(x ?? '').toLowerCase());
  return ev ? strip(ev) : names(x);
}
/** The words of event groups as Milestone's look-aheads offered them (the event tree's words), by id in small letters: the list of rules has only the ids. */
const groupWords = new Map();
onReset(() => groupWords.clear());
const learnGroups = (def) => { for (const o of def?.options || []) groupWords.set(String(o.value).toLowerCase(), strip(choiceWords(o))); };
const names = (x) => (typeof x === 'string' && /^[0-9a-f-]{36}$/i.test(x) ? nameOf({ id: x }) : String(x ?? ''));
const links = (x) => shown(x, { valueType: Array.isArray(x) ? 'pathList' : 'path' });

function scheduleWords(st) {
  const v = st.v;
  const f = v['schedule.Frequency'];
  const n = (k, word) => { const e = Number(v[k]) || 1; return e === 1 ? `every ${word}` : `every ${e} ${word}s`; };
  const days = (k) => String(v[k] || '').split(';').filter(Boolean).map((d) => d.trim()).join(', ');
  const parts = [];
  if (f === 'Daily') parts.push(n('schedule.Frequency.Daily.Every', 'day'));
  else if (f === 'Weekly') parts.push(`${n('schedule.Frequency.Weekly.Every', 'week')}${days('schedule.Frequency.Weekly.Days') ? ` on ${days('schedule.Frequency.Weekly.Days')}` : ''}`);
  else if (f === 'Monthly') parts.push(`on day ${v['schedule.Frequency.Monthly.Day'] ?? '?'} of ${n('schedule.Frequency.Monthly.Every', 'month')}`);
  else if (f === 'MonthlyRelative') parts.push(`on ${opt(st, 'schedule.Frequency.MonthlyRelative.Offset').toLowerCase()} ${opt(st, 'schedule.Frequency.MonthlyRelative.Day').toLowerCase()} of ${n('schedule.Frequency.MonthlyRelative.Every', 'month')}`);
  else parts.push('on a schedule not yet chosen');
  if (v['schedule.DailyFrequency'] === 'Once') parts.push(`at ${hm(v['schedule.DailyFrequency.Once.StartTime'])}`);
  else if (v['schedule.DailyFrequency'] === 'Recurring') {
    const unit = Object.keys(v).find((k) => k.startsWith('schedule.DailyFrequency.Recurring.') && !/(Every|StartTime|EndTime)$/.test(k));
    parts.push(`every ${v['schedule.DailyFrequency.Recurring.Every'] ?? '?'}${unit ? ` ${opt(st, unit).toLowerCase()}` : ''} from ${hm(v['schedule.DailyFrequency.Recurring.StartTime'])} to ${hm(v['schedule.DailyFrequency.Recurring.EndTime'])}`);
  }
  return parts.join(' ');
}

/** "08:00:00" as 08:00. */
const hm = (t) => (t ? String(t).replace(/^(\d\d:\d\d):00$/, '$1') : '?');

function conditionWords(st) {
  const v = st.v;
  const on = CONDITIONS.slice(1).filter((c) => v[c] === true);
  if (!on.length) return 'always';
  return on.map((c) => {
    const sub = (s) => v[`${c}.${s}`];
    if (c === 'withinTimeProfile' || c === 'outsideTimeProfile') return `${c === 'withinTimeProfile' ? 'within' : 'outside'} the time profile ${links(sub('TimeProfile'))}`;
    if (c === 'timeOfDayBetween') return `between ${hm(sub('StartTime'))} and ${hm(sub('EndTime'))}`;
    if (c === 'daysOfWeek') return `on ${String(sub('Days') || '?').split(';').join(', ')}`;
    if (c === 'withinWindow') return `within ${String(sub('Window') ?? '?')}`;
    return COND_WORDS[c].toLowerCase();
  }).join(' and ');
}

/** What one action names: its words, a delay in seconds (negative: from before the event, as the Management Client's "start recording 3 seconds before" of the default rule on motion), the links it acts on and its texts; other numbers and switches are the wizard's. */
function actionParts(st, side, a) {
  let delay = 0;
  const targets = [];
  const texts = [];
  for (const k of Object.keys(st.v)) {
    if (!k.startsWith(`${side}.${a}.`) || empty(st.v[k])) continue;
    const d = st.defs[k] || stopEntry(st, a)?.params?.[k]?.def;
    if (k.endsWith('.Delay')) { delay = Number(st.v[k]) || 0; continue; }
    if (d?.valueType === 'path' || d?.valueType === 'pathList') { targets.push(...(Array.isArray(st.v[k]) ? st.v[k] : [st.v[k]]).filter((l) => l && (l.id !== undefined || l.type))); continue; }
    if (['int', 'double', 'bool', 'slider'].includes(d?.valueType) || typeof st.v[k] === 'number' || typeof st.v[k] === 'boolean') continue;
    texts.push(shown(st.v[k], d));
  }
  return { display: strip(actionName(st, side, a)), delay, targets, texts };
}



// ---------- the steps

/** The control of one field of the rule; a change sets it and, for what shapes the next questions, asks Milestone again and draws anew. */
function fieldControl(st, k, redraw, o = {}) {
  const def = o.def || st.defs[k] || { canSet: true, valueType: 'string' };
  return control(k, def, st.v[k], async (x, ok) => {
    st.v[k] = x;
    if (ok) st.bad?.delete(k); else (st.bad ||= new Set()).add(k);
    if (o.after) await o.after(k, x);
    if (!o.quiet) await redraw(k);
  }, { label: wordOf(k), extra: o.extra, of: o.of, removesGone: true });
}
/** A row of one field of the rule: its words and its control. */
function fieldRow(st, k, redraw, o = {}) {
  return h('div', { class: 'row', 'data-key': k }, h('span', { class: 'sec cam-key' }, wordOf(k)), h('span', { class: 'grow cam-ctl' }, fieldControl(st, k, redraw, o)));
}

/** What Milestone writes in place of these when the rule runs: the Management Client's "Add system information" of a log entry's text (seen there, 2026 R2). */
const LOG_VARS = [['Device name', '$DeviceName$'], ['Event name', '$EventName$'], ['Triggering time', '$TriggerTime$'], ['Rule name', '$RuleName$']];
const isLogText = (k) => /\.CreateLogEntry\.Text$/.test(k);
/** The row of a field, and under the text of a log entry the names to put into it: one goes where the cursor is. */
function actionRow(st, k, redraw, o) {
  const row = fieldRow(st, k, redraw, o);
  if (!isLogText(k)) return row;
  const add = (text) => {
    const i = row.querySelector('input, textarea');
    if (!i) return;
    i.setRangeText(text, i.selectionStart ?? i.value.length, i.selectionEnd ?? i.value.length, 'end');
    i.dispatchEvent(new Event('input', { bubbles: true }));
    i.focus();
  };
  return [row, h('div', { class: 'row', 'data-vars': k }, h('span', { class: 'sec cam-key' }, 'Add to the text'),
    h('span', { class: 'grow cam-ctl' }, h('div', { class: 'chips', role: 'group', 'aria-label': 'Add to the text' },
      LOG_VARS.map(([word, text]) => h('button', { class: 'pill tiny', type: 'button', title: text, onclick: () => add(text) }, word)))))];
}

/** A step panel that is drawn anew after each answer of Milestone, keeping the focus where it was. */
function panel(st, draw) {
  const box = h('div', { class: 'group' });
  const put = filler(box);
  const paint = () => put(draw(redraw));
  const redraw = async () => {
    try { await asked(st); } catch (e) { toast(e.message, { kind: 'bad' }); }
    paint();
  };
  paint();
  return box;
}
const TYPED = new Set(['string', 'int', 'double']); // typed: not asked again with every key

function keysOf(st, part) { return st.order.filter((k) => partOf(k) === part && st.defs[k] && !st.defs[k].hidden); }

/** The device a preset or patrolling profile belongs to: the camera chosen in the same action. */
function ownerOf(st, k) {
  const action = k.split('.').slice(0, 2).join('.');
  for (const [key, x] of Object.entries(st.v)) {
    if (!key.startsWith(`${action}.`) || key === k || !x || typeof x !== 'object' || Array.isArray(x)) continue;
    if (x.type === 'cameras' || x.type === 'videoWalls') return `${x.type}/${x.id}`;
  }
  return '';
}

function ruleStep(st) {
  return () => panel(st, () => [
    fieldRow(st, 'name', null, { def: { canSet: true, valueType: 'string' }, quiet: true }),
    fieldRow(st, 'description', null, { def: { canSet: true, valueType: 'string' }, quiet: true }),
    st.edit ? null : fieldRow(st, 'startRuleType', null, { def: { canSet: true, valueType: 'enum', options: Object.entries(KIND_WORDS).map(([value, displayName]) => ({ value, displayName })) }, quiet: true }),
  ]);
}

/**
 * The event of the start (`side` 'start') or of the stop in one tree: a folder per event group, its events read with a look-ahead of
 * that group when the folder is opened or a search needs it, each group once while the wizard lives. `chosen(group, type)` sets them.
 */
function eventRow(st, side, chosen) {
  const [gk, tk] = [`${side}EventGroup`, `${side}EventType`];
  const groups = (st.defs[gk]?.options || []).map((o) => ({ value: String(o.value), label: strip(choiceWords(o)) }));
  const cache = (st.eventCache ||= new Map());
  const eventsOf = async (g) => {
    const r = await post('rules/draft', { values: { name: st.v.name || 'rule', startRuleType: 'Event', startEventGroup: g } });
    return (r.definitions?.startEventType?.options || []).map((o) => ({ value: String(o.value), label: strip(choiceWords(o)) }));
  };
  const v = st.v;
  const said = h('span', { class: 'grow link-said' }, v[tk] ? opt(st, tk) : 'None', v[gk] && v[tk] ? h('span', { class: 'pk-in' }, ` · ${opt(st, gk)}`) : null);
  const choose = async () => {
    const r = await pickEvent({ title: 'Event', groups, eventsOf, cache, now: { group: v[gk], type: v[tk] } });
    if (r && !(r.group === String(v[gk] ?? '') && r.type === String(v[tk] ?? ''))) await chosen(r.group, r.type);
  };
  return h('div', { class: 'row', 'data-key': tk }, h('span', { class: 'sec cam-key' }, 'Event'),
    h('span', { class: 'grow cam-ctl' }, h('span', { class: 'link-ctl' }, said, h('button', { class: 'pill tiny', type: 'button', 'aria-label': 'Choose the event', onclick: choose }, 'Choose…'))));
}

function eventStep(st) {
  return () => panel(st, (redraw) => keysOf(st, 'event').map((k) => {
    if (k === 'startEventType') return null;
    if (k === 'startEventGroup') {
      return eventRow(st, 'start', async (g, t) => {
        if (g !== String(st.v.startEventGroup ?? '')) forget(st, 'startEventType');
        forget(st, 'startEventSources');
        st.v.startEventGroup = g;
        st.v.startEventType = t;
        st.bad?.delete('startEventGroup'); st.bad?.delete('startEventType');
        await redraw('startEventType');
      });
    }
    return fieldRow(st, k, redraw, { quiet: TYPED.has(st.defs[k]?.valueType), extra: externals(st.defs[k]) });
  }));
}

/** The schedule of a recurring rule in two cards: how often it repeats and when in a day, each with what its choice asks under it. */
const SCHEDULE_CARDS = [['schedule.Frequency', 'calendar'], ['schedule.DailyFrequency', 'clock']];
function scheduleStep(st) {
  return () => panel(st, (redraw) => {
    const keys = keysOf(st, 'schedule');
    const quiet = (k) => TYPED.has(st.defs[k]?.valueType) && !k.endsWith('.Every');
    const heads = SCHEDULE_CARDS.filter(([k]) => keys.includes(k));
    const under = (k) => keys.filter((x) => x.startsWith(`${k}.`));
    return [
      h('div', { class: 'rcards' }, heads.map(([k, i]) => card(k, wordOf(k), i, !empty(st.v[k]), fieldControl(st, k, redraw, { quiet: quiet(k) }),
        under(k).map((x) => fieldPair(st, x, redraw, { quiet: quiet(x) }))))),
      // A key of the schedule that no card holds stands as a row of its own.
      keys.filter((k) => !heads.some(([x]) => k === x || k.startsWith(`${x}.`))).map((k) => fieldRow(st, k, redraw, { quiet: quiet(k) })),
    ];
  });
}

/** An icon per condition, and the block it stands in (2026 R2); one not named here is under Time with a plain icon. */
const COND_ICONS = { always: 'infinity', withinTimeProfile: 'calendarclock', outsideTimeProfile: 'calendaroff', timeOfDayBetween: 'clock', daysOfWeek: 'calendarweek', withinWindow: 'hourglass',
  failoverActive: 'serverswap', failoverInactive: 'serveroff' };
/** Controls that need no words beside them when they are the one field of a card: a choice of links, chips. */
const SAYS_ITSELF = new Set(['path', 'pathList', 'separator']);
const COND_BLOCKS = [['Time', (c) => !/^failover/.test(c)], ['Failover', (c) => /^failover/.test(c)]];

/**
 * One field of the rule as a label and its control, side by side (inside a card): a change sets it and, for what shapes the next
 * questions, asks Milestone again and draws anew.
 */
function fieldPair(st, k, redraw, o = {}) {
  const row = fieldRow(st, k, redraw, o);
  row.className = `rcard-field${o.alone ? ' alone' : ''}`; // the one field of a card: the card's name says what it is
  return row;
}

/**
 * A card: icon, name and its control (a switch, a choice) in its head; while it is on, what it asks for under it. A press on the head is
 * a press on its switch. `o.quiet` dims it (another choice holds).
 */
function card(key, words, iconName, on, ctl, body, o = {}) {
  const sw = ctl.matches('ak-switch') ? ctl : null;
  const head = h('div', { class: 'rcard-head', onclick: (e) => { if (sw && !sw.disabled && !e.target.closest('ak-switch')) sw.click(); } },
    icon(iconName, 'rcard-i'), h('span', { class: 'rcard-name' }, words), ctl);
  const kids = on ? (body || []).flat().filter(Boolean) : [];
  return h('div', { class: `rcard${on ? ' on' : ''}${o.quiet ? ' quiet' : ''}`, 'data-key': key }, head, kids.length ? h('div', { class: 'rcard-body' }, kids) : null);
}

function conditionsStep(st) {
  return () => panel(st, (redraw) => {
    const offered = CONDITIONS.slice(1).filter((c) => c in st.params);
    const always = 'always' in st.params && !offered.some((c) => st.v[c] === true);
    const sub = (c) => st.order.filter((k) => k.startsWith(`${c}.`)).map((k, _, all) => fieldPair(st, k, redraw, { quiet: TYPED.has(st.defs[k]?.valueType), alone: all.length === 1 && SAYS_ITSELF.has(st.defs[k]?.valueType) }));
    const toggle = (c, words, on, change) => control(c, { canSet: true, valueType: 'bool' }, on, change, { label: words });
    const one = (c) => card(c, COND_WORDS[c] || wordOf(c), COND_ICONS[c] || 'filter', st.v[c] === true, toggle(c, COND_WORDS[c] || wordOf(c), st.v[c] === true, async (x) => {
      st.v[c] = x;
      // Milestone keeps one profile per rule: within and outside cannot both hold (a rule made off uses both, held back).
      if (x && c === 'withinTimeProfile') st.v.outsideTimeProfile = false;
      if (x && c === 'outsideTimeProfile') st.v.withinTimeProfile = false;
      await redraw(c);
    }), st.v[c] === true ? sub(c) : null, { quiet: always });
    const lock = (el) => { if (always) el.setAttribute('disabled', ''); return el; };
    return [
      // Always is no condition of its own: it holds while no other does, so it is switched on by switching the others off.
      'always' in st.params ? h('div', { class: 'rcards' }, card('always', 'Always', COND_ICONS.always, always, lock(toggle('always', 'Always', always, async () => {
        for (const c of offered) st.v[c] = false;
        await redraw('always');
      })))) : null,
      COND_BLOCKS.map(([title], i) => {
        const these = offered.filter((c) => Math.max(0, COND_BLOCKS.findIndex(([, x]) => x(c))) === i);
        return these.length ? [h('div', { class: 'cap' }, title), h('div', { class: 'rcards' }, these.map(one))] : null;
      }),
    ];
  });
}

/** The kinds of actions, by their identifier (2026 R2); one not named here is under Other, a plug-in's under its plug-in. */
const ACTION_KINDS = [
  ['Recording', 'database', /^(Start|Stop)(Recording|SetRecordingFramerate|RecordAllFrames)|^RetrieveEdgeStorage/],
  ['Live feed', 'cctv', /^(Start|Stop)(Feed|SetFramerate)$/],
  ['PTZ', 'pin', /^Ptz|Patrolling$/],
  ['Outputs', 'output', /^SetDeviceOutputState/],
  ['Notifications', 'mail', /Notification|^SendSNMPTrap/],
  ['Bookmarks', 'tag', /^SetBookmark/],
  ['Log entries', 'edit', /^CreateLogEntry/],
  ['Video walls and Smart Client', 'dashboard', /^VideoWall|^SetMatrixView/],
  ['Devices', 'chip', /^DeviceChangeSettings|PluginOnDevices$/],
  ['Archives', 'database', /^ActivateArchiving/],
];
/**
 * The actions in one tree to tick: a folder per kind, the actions of a plug-in under its plug-in ("Commend ICX: …"), every action
 * Milestone offers somewhere. Resolves to the chosen ones as Milestone stores them (the order of the rule kept, new ones after it), or null.
 */
async function pickActions(options, now) {
  const before = listOf(now);
  const folders = new Map();
  const put = (name, icn, o) => { if (!folders.has(name)) folders.set(name, { id: `kind\n${name}`, name, icon: icn, kids: [] }); folders.get(name).kids.push(o); };
  for (const o of options) {
    const words = strip(choiceWords(o));
    const item = { id: String(o.value), name: words };
    if (ofPlugin(o.value)) {
      const m = /^([^:<]{2,60}):\s*(.+)$/.exec(words);
      put(m ? m[1].trim() : 'Plug-ins', 'shapes', m ? { ...item, name: m[2], search: m[1] } : item);
      continue;
    }
    const kind = ACTION_KINDS.find(([, , re]) => re.test(o.value));
    put(kind ? kind[0] : 'Other', kind ? kind[1] : 'bolt', item);
  }
  const order = [...ACTION_KINDS.map(([n]) => n), 'Other'];
  const items = [...folders.values()].sort((a, b) => {
    const [x, y] = [order.indexOf(a.name), order.indexOf(b.name)];
    return (x < 0 ? order.length : x) - (y < 0 ? order.length : y) || byNameOf(a, b);
  });
  for (const f of items) if (f.icon === 'shapes' && f.name !== 'Plug-ins') f.sub = 'Plug-in';
  const picked = new Set(before);
  const r = await pickDialog({ title: 'Actions', items, picked, many: true, tickAll: false, sort: false, placeholder: 'Search actions…', empty: 'No action matches.', label: 'Actions',
    open: items.filter((f) => f.kids.some((k) => picked.has(k.id))).map((f) => f.id) });
  if (!r) return null;
  const ids = r.map((x) => x.id);
  return [...before.filter((a) => ids.includes(a)), ...options.map((o) => String(o.value)).filter((a) => ids.includes(a) && !before.includes(a))].join(';');
}

/** The actions of the start or the stop as words, with the button that opens their tree. `chosen(value)` sets them. */
function actionsRow(st, side, options, chosen) {
  const k = `${side}Actions`;
  const acts = listOf(st.v[k]);
  const said = h('span', { class: 'grow link-said' }, acts.length ? acts.map((a) => strip(options.find((o) => String(o.value) === a) ? choiceWords(options.find((o) => String(o.value) === a)) : actionName(st, side, a))).join(', ') : 'None');
  const choose = async () => { const x = await pickActions(options, st.v[k]); if (x !== null && x !== String(st.v[k] || '')) await chosen(x); };
  return h('div', { class: 'row', 'data-key': k }, h('span', { class: 'sec cam-key' }, 'Actions'),
    h('span', { class: 'grow cam-ctl' }, h('span', { class: 'link-ctl' }, said, h('button', { class: 'pill tiny', type: 'button', 'aria-label': 'Choose the actions', onclick: choose }, 'Choose…'))));
}

function actionsStep(st) {
  return () => panel(st, (redraw) => {
    const acts = listOf(st.v.startActions);
    const event = st.v.startRuleType === 'Event';
    return [
      st.params.startActions !== undefined ? actionsRow(st, 'start', st.defs.startActions?.options || [], async (x) => { st.v.startActions = x; st.bad?.delete('startActions'); await redraw('startActions'); }) : null,
      acts.map((a) => {
        const keys = st.order.filter((k) => k.startsWith(`start.${a}.`));
        if (!keys.length) return null;
        return [h('div', { class: 'row rule-act' }, h('span', { class: 'sec' }, strip(actionName(st, 'start', a)))),
          keys.map((k) => actionRow(st, k, redraw, { quiet: TYPED.has(st.defs[k]?.valueType),
            of: () => ownerOf(st, k),
            extra: event && linkTypes(st.defs[k]).some((t) => ['cameras', 'microphones', 'speakers', 'metadata', 'outputs', 'hardware'].includes(t)) ? [{ type: linkTypes(st.defs[k])[0], id: EVENT_DEVICE }] : [] }))];
      }),
    ];
  });
}

function stopStep(st) {
  return () => {
    const box = h('div', { class: 'group' });
    const put = filler(box);
    const paint = () => {
      const v = st.v;
      const kinds = (st.defs.stopRuleType?.options || []).map((o) => ({ value: o.value, displayName: STOP_WORDS[o.value] || strip(o.displayName) }));
      const rows = [fieldRow(st, 'stopRuleType', async () => {
        for (const k of Object.keys(v)) if (isStop(k) && !stopAllows(v, k)) delete v[k];
        if (v.stopRuleType === 'Event') await askStopEvent(st).catch((e) => toast(e.message, { kind: 'bad' }));
        paint();
      }, { def: { canSet: true, valueType: 'enum', options: kinds } })];
      if (v.stopRuleType === 'Timer') rows.push(fieldRow(st, 'timerTime', paint, { def: { canSet: true, valueType: 'int', MinValue: '1', MaxValue: '86400' }, quiet: true }));
      if (v.stopRuleType === 'Event') {
        rows.push(eventRow(st, 'stop', async (g, t) => {
          v.stopEventGroup = g;
          v.stopEventType = t;
          delete v.stopEventSources;
          await askStopEvent(st).catch((e) => toast(e.message, { kind: 'bad' }));
          paint();
        }));
        if (v.stopEventType && st.defs.stopEventSources) rows.push(fieldRow(st, 'stopEventSources', paint, { extra: externals(st.defs.stopEventSources) }));
      }
      if (v.stopRuleType && v.stopRuleType !== 'None' && stopTable) {
        const options = [...Object.entries(stopTable).map(([value, x]) => ({ value, displayName: x.display })), ...pluginStops(st)];
        rows.push(actionsRow(st, 'stop', options, async (x) => {
          v.stopActions = x;
          st.bad?.delete('stopActions');
          const chosen = listOf(v.stopActions);
          for (const k of Object.keys(v)) if (k.startsWith('stop.') && !chosen.includes(k.slice(5, k.lastIndexOf('.')))) delete v[k];
          try { await fillStops(st); } catch (e) { toast(e.message, { kind: 'bad' }); }
          paint();
        }));
        for (const a of listOf(v.stopActions)) {
          const params = Object.entries(stopEntry(st, a)?.params || {});
          if (!params.length) continue;
          rows.push(h('div', { class: 'row rule-act' }, h('span', { class: 'sec' }, strip(stopEntry(st, a).display))));
          for (const [k, p] of params) rows.push(actionRow(st, k, paint, { def: p.def, quiet: TYPED.has(p.def?.valueType), of: () => ownerOf(st, k) }));
        }
      }
      put(rows);
    };
    paint();
    return box;
  };
}

function finishStep(st) {
  return () => {
    const said = effects(st);
    return h('div', { class: 'group' },
      st.edit ? ruleCard(st) : ruleCard(st, { title: st.v.name, sub: st.v.description }), // a change names the rule in the dialog's title
      said ? h('p', { class: 'ak-ask' }, said) : null,
      st.edit ? null : h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Switch the rule on'),
        h('span', { class: 'grow cam-ctl' }, control('enabled', { canSet: true, valueType: 'bool' }, st.on, (x) => { st.on = x; }, { label: 'Switch the rule on' }))));
  };
}

/** The wizard over a rule state: new (`id` empty) or one part of a rule (`start`). Resolves to the answer of the write, or null. */
let wizardOn = false; // a second press while the wizard is being opened (or open) opens no second one
async function ruleWizard(st, o = {}) {
  if (wizardOn) return null;
  wizardOn = true;
  try { return await openWizard(st, o); } finally { wizardOn = false; }
}
async function openWizard(st, { id = '', start = 0 } = {}) {
  try { await stopsOf(); } catch (e) { toast(e.message, { kind: 'bad' }); return null; }
  st.edit = !!id;
  const leaveWith = (part, more) => async () => {
    await asked(st);
    const wrong = badOne(st, (k) => partOf(k) === part);
    if (wrong) throw new Error(`${wordOf(wrong)} cannot be taken as it is.`);
    noneGone(st, (k) => partOf(k) === part);
    const need = missing(st, part);
    if (need.length) throw new Error(CHOOSE[need[0]] || `“${wordOf(need[0])}” is empty.`);
    await more?.();
  };
  const steps = [
    { title: 'Rule', build: ruleStep(st), leave: async () => {
      if (!String(st.v.name || '').trim()) throw new Error('A name is needed.');
      if (!st.v.startRuleType) throw new Error('Choose when the rule acts.');
      await asked(st);
    } },
    { title: 'Event', skip: () => st.v.startRuleType !== 'Event', build: eventStep(st), leave: leaveWith('event') },
    { title: 'Schedule', skip: () => st.v.startRuleType !== 'RecurringTime', build: scheduleStep(st), leave: leaveWith('schedule') },
    { title: 'Conditions', build: conditionsStep(st), leave: leaveWith('conditions') },
    { title: 'Actions', build: actionsStep(st), leave: leaveWith('actions', async () => {
      if (!st.v.startActions) throw new Error(CHOOSE.startActions);
      if (!st.complete) throw new Error(`Milestone needs ${wordOf((missing(st, 'actions')[0]) || 'startActions').toLowerCase()} too.`);
    }) },
    { title: 'Stop', build: stopStep(st), leave: async () => {
      const v = st.v;
      const wrong = badOne(st, isStop);
      if (wrong) throw new Error(`${wordOf(wrong)} cannot be taken as it is.`);
      if (!v.stopRuleType) throw new Error('Choose how the rule stops.');
      if (v.stopRuleType === 'Timer' && !(Number(v.timerTime) >= 1 && Number(v.timerTime) <= 86400)) throw new Error('The rule stops after 1 to 86400 seconds.');
      noneGone(st, isStop);
      if (v.stopRuleType === 'Event' && empty(alive(v.stopEventSources))) throw new Error('Choose the event that ends the rule and its sources.');
      if (v.stopRuleType !== 'None' && !v.stopActions) throw new Error('Choose what is done when the rule stops.');
      if (v.stopRuleType !== 'None') await fillStops(st); // also when Next was pressed before their parameters were there
      const blank = Object.keys(v).find((k) => k.startsWith('stop.') && !k.endsWith('.Delay') && empty(alive(v[k])));
      if (blank) throw new Error(`“${wordOf(blank)}” is empty.`);
    } },
    { title: 'Finish', build: finishStep(st) },
  ];
  // A part of a rule opens at its step, with what Milestone asks for the rule as it is.
  if (id) { try { await asked(st); if (st.v.stopRuleType === 'Event') await askStopEvent(st); await learnPluginStops(st); } catch (e) { toast(e.message, { kind: 'bad' }); return null; } }
  return wizard({ title: id ? `Change “${st.v.name}”` : 'New rule', steps, start, finish: { label: id ? 'Save' : 'Create', run: async () => {
    const wrong = badOne(st);
    if (wrong) throw new Error(`${wordOf(wrong)} cannot be taken as it is.`);
    const rule = whole(st);
    if (!id) { try { const r = await post('rules', { values: rule, enabled: !!st.on }); await loadKind(KIND); return r; } catch (e) { return madeAfterAll(e); } }
    try { await put(`rules/${id}`, { rule }); await loadKind(KIND); return { id }; } catch (e) {
      if (!e.body?.replace) throw e;
      let made = null;
      let said = ''; // what the service answered to the last try: part of it may have been done (the new rule made, the old one kept)
      const ok = await confirmDialog(`${e.message} The old rule is deleted once the new one stands.`, { title: `Make “${st.v.name}” anew?`, ok: 'Make anew',
        run: async () => {
          try { made = await post(`rules/${id}/replace`, { rule }).catch(madeAfterAll); said = ''; } catch (x) { said = x.message; throw x; } finally { await loadKind(KIND); }
        } });
      if (!ok) throw new Error(said || 'Nothing was saved.');
      return { ...made, anew: true };
    }
  } } });
}

// ---------- new, copy, delete, the unreadable one

/** A failure after Milestone made the rule: the answer says what exists now (`made`); it is said, and the rule is opened, so that nobody makes it again. */
async function madeAfterAll(e) {
  if (!e.body?.made?.id) throw e;
  toast(e.message, { kind: 'bad' });
  await loadKind(KIND);
  return { ...e.body.made, partly: true };
}

async function createRule() {
  const st = stateOf({ name: '', description: '', startRuleType: 'Event' });
  st.on = true;
  const made = await ruleWizard(st);
  if (made) { if (!made.partly) toast(`Created rule “${made.name}”`); go(`rx:${KIND}/${made.id}`); }
}

async function copyRule(x) {
  const field = h('ak-field', { label: 'Name of the copy', value: `${x.name} (copy)` });
  let made = null;
  const how = await formDialog({ title: `Copy “${x.name}”`, body: [h('p', { class: 'ak-ask' }, 'The copy is made switched off.'), field], primary: { label: 'Copy', async run() {
    made = await post(`rules/${x.id}/copy`, { name: String(field.value || '').trim() }).catch(madeAfterAll);
    await loadKind(KIND);
  } } });
  if (how === 'saved' && made) { if (!made.partly) toast(`Copied rule “${x.name}” as “${made.name}”`); go(`rx:${KIND}/${made.id}`); }
}

// Milestone does not make a rule of its installation again: said in the question, where one is among those deleted.
const builtInNote = (list) => (!list.some((x) => /^Default /.test(x.name || '')) ? '' : list.length > 1 ? 'Milestone made the rules named “Default …” at its installation and does not make them again.' : 'Milestone made this rule at its installation and does not make it again.');

async function removeRule(x) {
  const ok = await confirmDialog(builtInNote([x]), { title: `Delete rule “${x.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`rules/${x.id}`); await loadKind(KIND); } });
  if (!ok) return;
  toast(`Deleted rule “${x.name}”`);
  if (isOpen(`${KIND}/${x.id}`)) go(`rx:${KIND}`);
}

/** Administrators remove a rule that Milestone can no longer read (it then answers no reading of its rules at all). */
/** Several rules deleted after one question that names them. */
async function removeRules(list) {
  if (list.length === 1) return removeRule(list[0]);
  const body = h('div', { class: 'group ask-list' }, list.map((x) => h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, x.name)))));
  if (!(await confirmDialog(builtInNote(list), { title: `Delete ${list.length} rules?`, ok: `Delete ${list.length} rules`, danger: true, body }))) return;
  const { failed, left } = await progressDialog({ title: `Deleting ${list.length} rules`, items: list, name: (x) => x.name, doing: 'deleting',
    job: (x) => del(`rules/${x.id}`),
    after: async ({ done }) => { await loadKind(KIND); if (done.some((x) => isOpen(`${KIND}/${x.id}`))) go(`rx:${KIND}`); } });
  if (!failed.length && !left) toast(`Deleted ${list.length} rules`, { kind: 'ok' });
}
hooks.removeMany[KIND] = removeRules;

async function removeUnreadable(x) {
  const ok = await confirmDialog('Milestone answers no reading of its rules while this rule is stored. It is removed through Milestone\'s configuration interface and cannot be brought back.', {
    title: `Remove the unreadable rule “${x.name || x.id}”?`, ok: 'Remove', danger: true,
    run: async () => { await post(`rules/${x.id}/remove-unreadable`); await loadKind(KIND); } });
  if (ok) { toast(`Removed the unreadable rule “${x.name || x.id}”`); go(`rx:${KIND}`); }
}
/** The buttons for the rules Milestone cannot read, where a page says so. */
export function unreadableButtons(list = unreadableOf(KIND)) {
  if (!S.admin || !list?.length) return null;
  return h('div', { class: 'rule-unreadable' }, list.map((x) => h('button', { class: 'pill danger', type: 'button', onclick: () => removeUnreadable(x) }, `Remove the unreadable rule “${x.name || x.id}”`)));
}

// ---------- the page of one rule

function rulePage(main, { chrome }, id) {
  let st = null;
  let held = null; // the parts whose stored keys Milestone's look-ahead did not ask, and what it said
  let item = null;
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => paint(), async write(changes, saved) {
    await put(`rules/${id}`, { changes });
    saved();
    loadKind(KIND);
    await reload();
  } });
  const editable = () => can('rules');
  const top = columns(formCard('General', []));
  const general = top.querySelector('.set-rows');
  const cap = h('div', { class: 'cap' });
  const words = h('div', { class: 'group' });
  // The title of the page before stays not a moment longer: the name as the list read it, no actions until it is read.
  chrome({ title: itemsOf(KIND)?.find((x) => x.id === id)?.name || 'Rule', icon: 'bolt' });

  async function reload() {
    try {
      const r = await get(`rules/${id}`);
      if (!main.isConnected) return; // another page shows by now
      item = r.item;
      learn(r.names);
      learnWhy(r.why);
      for (const [k, n] of Object.entries(r.events || {})) if (typeof n === 'string' && n) eventNames.set(k.toLowerCase(), n);
      const values = {};
      for (const [k, x] of Object.entries(item)) if (isStart(k) || isStop(k)) values[k] = x;
      st = stateOf(values, r.definitions || {});
      held = null;
      const mine = st;
      await stopsOf().catch(() => null);
      if (!main.isConnected || st !== mine) return;
      paint();
      // What Milestone asks for this rule now, for the words of its choices and for the parts to open (the page stands meanwhile):
      // only the card is drawn anew, the fields above it stay as they are typed into. The look-ahead runs on a copy and
      // only its definitions are taken: the page says the rule as it is stored, also where Milestone stops asking before a
      // stored key (a rule made in the Management Client with an event the look-ahead does not know), and says why there.
      const look = stateOf(values, r.definitions || {});
      try {
        await asked(look);
        if (look.v.stopRuleType === 'Event') await askStopEvent(look);
        await learnPluginStops(look);
      } catch { /* the stored words stay */ }
      if (!main.isConnected || st !== mine) return;
      Object.assign(st.defs, look.defs);
      Object.assign(st.plugins, look.plugins);
      // Only a kept key that counts for this rule: a stored rule keeps the keys of conditions that are off, of an event or a schedule
      // of another kind of rule and of actions not chosen, and Milestone rightly does not ask them.
      const acts = listOf(values.startActions);
      const counts = (k) => {
        if (empty(values[k])) return false;
        const c = condOf(k);
        if (c) return k === c || values[c] === true;
        if (k.startsWith('startEvent')) return values.startRuleType === 'Event';
        if (k.startsWith('schedule.')) return values.startRuleType === 'RecurringTime';
        if (k.startsWith('start.')) return acts.includes(k.split('.')[1]);
        return true;
      };
      const parts = [...new Set(Object.keys(look.kept).filter(counts).map(partOf))].filter((p) => p in STEPS);
      // Milestone gives no reason for most stops (measured on 2026 R2: none for an empty event group, only its generic "parameters
      // missing"); then the empty key it stopped at is named.
      const blank = look.order.find((k) => k !== 'description' && empty(values[k]));
      const why = /parameters missing/i.test(look.said || '') ? '' : look.said;
      // Measured on 2026 R2: a rule with an event of a plug-in that lists no events, or of a deleted user-defined event, is stored
      // without an event group; the look-ahead stops there and never reaches the conditions and actions, which are fine as they are.
      const noGroup = !why && /^(start|stop)EventGroup$/.test(blank || '') && parts.includes(partOf(blank));
      held = !parts.length ? null : noGroup ? { parts: [partOf(blank)], text: `Milestone does not offer the ${blank.startsWith('stop') ? 'stop event' : 'event'} of this rule: the rule names no event group. To change the rule here, choose another event first.` }
        : { parts, text: `Milestone does not offer ${andList(parts.map((p) => PART_WORDS[p]))} as stored${why ? `: ${strip(why).replace(/\.$/, '')}` : blank ? `: the stored rule has no ${wordOf(blank).toLowerCase()}` : ''}.` };
      paintWords();
    } catch (e) {
      if (!main.isConnected) return;
      chrome({ title: item?.name || 'Rule', icon: 'bolt' });
      fill(body, h('ak-empty', { heading: e.message }), unreadableButtons(e.body?.unreadable));
    }
  }
  async function openPart(step) {
    if (!editable()) return;
    if (edits.dirty()) { toast('Save or discard the changes of the name first.', { kind: 'bad' }); return; }
    const copy = stateOf(st.v, st.defs, st.plugins); // the rule as stored: the page's look-ahead took nothing out of it
    const r = await ruleWizard(copy, { id, start: STEPS[step] });
    if (!r) return;
    if (r.anew) { if (!r.partly) toast(`Made rule “${copy.v.name}” anew`); go(`rx:${KIND}/${r.id}`); return; }
    toast(`Saved rule “${copy.v.name}”`);
    reload();
  }
  function paint() {
    const ed = editable();
    chrome({ title: item.name, icon: 'bolt', actions: ed ? [
      h('button', { class: 'pill', type: 'button', onclick: () => copyRule(item) }, 'Copy'),
      h('button', { class: 'pill danger', type: 'button', onclick: () => removeRule(item) }, icon('trash'), 'Delete…'),
    ] : [] });
    const v = { ...item, ...edits.changes };
    const row = (k, words, def) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, words), h('span', { class: 'grow cam-ctl' }, control(k, { ...def, canSet: ed }, v[k], (x, ok) => edits.set(k, x, ok), { label: words })));
    fill(general, row('name', 'Name', { valueType: 'string' }), row('description', 'Description', { valueType: 'string' }), row('enabled', 'Enabled', { valueType: 'bool' }));
    paintWords();
    if (body.firstChild !== top) fill(body, top, cap, words, edits.bar);
    edits.mark();
  }
  /** The rule as a card, each block a button that opens its step of the wizard. */
  function paintWords() {
    cap.textContent = KIND_WORDS[item.startRuleType] || 'Rule';
    const note = held ? h('p', { class: 'form-error', id: `rule-held-${id}` }, held.text) : null;
    fill(words, ruleCard(st, { open: editable() ? openPart : null, held: note ? { parts: held.parts, id: note.id } : null }), note);
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  reload();
  return { dirty: edits.dirty, save: edits.save, update: () => true };
}

// ---------- the rule as a card: When → If → Then → Until, with room for long names

/** The event of the start or the stop: its words, a grey line (the topic, else the event group) and the whole name for the tip. */
function eventOf(st, side) {
  const raw = opt(st, `${side}EventType`);
  const t = topicOf(raw);
  const g = `${side}EventGroup`;
  const o = st.defs[g]?.options?.find((y) => String(y.value) === String(st.v[g]));
  return { name: strip(choiceWords({ displayName: t.name })) || 'No event chosen', sub: t.group || (o ? strip(choiceWords(o)) : ''), tip: tipOf(st.v[`${side}EventType`]) || raw };
}
const LINK_ICONS = { cameras: 'cctv', microphones: 'mic', speakers: 'sound', metadata: 'tag', inputEvents: 'input', outputs: 'output', hardware: 'chip', recordingServers: 'server', userDefinedEvents: 'bell',
  genericEvents: 'input', analyticsEvents: 'pulse', timeProfiles: 'clock' };
const linkIcon = (l) => (String(l.id) === EVENT_DEVICE || Object.values(ALL_GROUPS).some(([g]) => g === String(l.id).toLowerCase()) ? 'shapes'
  : LINK_ICONS[l.type] || (/Groups$/.test(l.type) ? 'folder' : 'shapes'));
/** Chips [{icon, text, tip}]; a list of more than eight shows its first six and "and N more" (the rest in the tip). */
const FOLD = 8;
export function chips(list) {
  if (!list.length) return null;
  const n = list.length > FOLD ? FOLD - 2 : list.length;
  return tags(list.slice(0, n).map((x) => tag(x.icon, x.text, x)),
    list.length > n ? h('span', { class: 'tag-chip more', title: list.slice(n).map((x) => x.text).join('\n') }, `and ${list.length - n} more`) : null);
}
function linkChips(list) {
  return chips((Array.isArray(list) ? list : list ? [list] : []).filter((x) => x && (x.id !== undefined || x.type) && x.type !== 'externals') // `{type}` alone is all of that kind
    .map((x) => ({ icon: linkIcon(x), text: nameOf(x), tip: tipOf(x) })));
}
/** One line of a block: an icon, its words, a grey line under them and what more belongs to it (chips, texts). */
function cardLine(iconName, main, sub = '', more = [], tip = '') {
  return h('div', { class: 'rc-line', title: tip || null }, typeof iconName === 'string' ? icon(iconName) : iconName,
    h('div', { class: 'rc-words' }, h('span', { class: 'm' }, main), sub ? h('span', { class: 's' }, sub) : null, more));
}
const lineOf = (iconName, main, ...more) => cardLine(iconName, cap1(main), ...more);
/** A block of a card: its head and its lines; with `press` it is a button. */
function cardBlock(head, lines, press = null, attrs = {}) {
  const el = h('div', { class: `rc-block${press ? ' open' : ''}`, ...(press ? { role: 'button', tabindex: '0' } : {}), ...attrs }, h('span', { class: 'rc-head' }, head), h('div', { class: 'rc-body' }, lines));
  if (press) {
    el.addEventListener('click', press);
    el.addEventListener('keydown', (e) => { if (e.target === el && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); press(); } });
  }
  return el;
}
/** The blocks side by side, an arrow between each two. */
const cardFlow = (blocks) => h('div', { class: 'rc-flow' }, blocks.flatMap((b, i) => (i ? [icon('arrow', 'i rc-arrow'), b] : [b])));
const noLine = (text) => h('div', { class: 'rc-none' }, text);
const actionLines = (st, side) => listOf(st.v[`${side}Actions`]).map((a) => {
  const { display, delay, targets, texts } = actionParts(st, side, a);
  return lineOf(h('span', { class: 'rx-act' }, icon(actionIcon(a))), display, delay > 0 ? `After ${span(delay)}` : delay < 0 ? `From ${span(-delay)} before` : '', [...texts.map((t) => h('span', { class: 'rc-text' }, `“${t}”`)), linkChips(targets)]);
});

/**
 * The rule as a card of four blocks, When → If → Then → Until. With `open(step)` each block is a button that opens the wizard at
 * its step (the rule page); without it the blocks are only read (Finish, where the steps stand above). `held` ({parts, id}) are the
 * parts Milestone's look-ahead stops before, described by the line of that id; `title` and `sub` head the card.
 */
function ruleCard(st, { open = null, held = null, title = '', sub = '' } = {}) {
  const v = st.v;
  learnEvents();
  const block = (key, head, step, lines) => cardBlock(head, lines, open && step ? () => open(step) : null,
    { 'data-part': key, ...(step && held?.parts.includes(step) ? { 'aria-describedby': held.id } : {}) });
  let when;
  if (v.startRuleType === 'Event') { const e = eventOf(st, 'start'); when = block('when', 'When', 'event', lineOf(GROUP_ICONS[v.startEventGroup] || 'bolt', e.name, e.sub, [linkChips(v.startEventSources)], e.tip)); }
  else if (v.startRuleType === 'RecurringTime') when = block('when', 'When', 'schedule', lineOf('repeat', scheduleWords(st)));
  else when = block('when', 'When', null, lineOf('clock', 'In a time interval'));
  const conds = CONDITIONS.slice(1).filter((c) => v[c] === true);
  const iff = block('if', 'If', 'conditions', conds.length ? conds.map((c) => {
    const one = stateOf({ [c]: true, ...Object.fromEntries(Object.entries(v).filter(([k]) => k.startsWith(`${c}.`))) }, st.defs);
    return lineOf(COND_ICONS[c] || 'filter', conditionWords(one));
  }) : noLine('Always'));
  const acts = actionLines(st, 'start');
  const then = block('then', 'Then', 'actions', acts.length ? acts : noLine('No action'));
  const stop = v.stopRuleType;
  let until;
  if (!stop || stop === 'None') until = [noLine('No actions when it ends')];
  else {
    const e = stop === 'Event' ? eventOf(st, 'stop') : null;
    const how = stop === 'Timer' ? lineOf('hourglass', `After ${span(v.timerTime)}`) : e ? lineOf('square', e.name, e.sub, [linkChips(v.stopEventSources)], e.tip) : lineOf('square', 'The interval ends');
    const after = actionLines(st, 'stop');
    until = [how, after.length ? h('div', { class: 'rc-then' }, h('span', { class: 'rc-head' }, 'Then'), after) : null];
  }
  return h('div', { class: 'rule-card' },
    title ? h('div', { class: 'rc-title' }, h('b', {}, title), sub ? h('span', {}, sub) : null) : null,
    cardFlow([when, iff, then, block('until', 'Until', 'stop', until)]));
}

// ---------- the list of rules: each rule as one strip, When → If → Then, and how it stops

const GROUP_ICONS = { DevicePredefined: 'cctv', DeviceConfigurable: 'tune', HardwarePredefined: 'chip', RecordingServers: 'server', PredefinedEvents: 'bolt', GenericEvents: 'input',
  UserDefinedEvents: 'bell', 'Analytics Events': 'pulse' };
const TYPES = [['Event', 'Event', 'bolt'], ['TimeInterval', 'Time interval', 'clock'], ['RecurringTime', 'Recurring', 'repeat']];
const cap1 = (t) => String(t || '').replace(/^./, (c) => c.toUpperCase());
/** Seconds as the larger unit when it is whole: "2 minutes", "90 seconds". */
const span = (s) => { const n = Number(s) || 0; return n && n % 3600 === 0 ? plural(n / 3600, 'hour') : n && n % 60 === 0 ? plural(n / 60, 'minute') : plural(n, 'second'); };
const actionIcon = (a) => (ofPlugin(a) ? 'shapes' : ACTION_KINDS.find(([, , re]) => re.test(a))?.[1] || 'bolt');
const actionWord = (a) => (ofPlugin(a) ? 'Plug-in action' : strip(choiceWords({ value: a })));
/** An event's name in words (a built-in one is named by an identifier, "RequestStartRecording"), an ONVIF event by its words, as the card and the event tree name it ("Object Count In Area", not "CameraApplicationPlatform/…"). */
const eventWord = (st, k) => { const raw = opt(st, k); return strip(choiceWords({ displayName: raw ? topicOf(String(raw)).name : raw })); };

/** One part of a strip: an icon, a main line and a grey one under it. */
function stripStep(iconName, main, sub = '', cls = '') {
  return h('span', { class: `rx-step ${cls}`, title: [main, sub].filter(Boolean).join('\n') }, icon(iconName),
    h('span', { class: 'grow' }, h('span', { class: 'm' }, main), sub ? h('span', { class: 's' }, sub) : null));
}
const stepOf = (iconName, main, ...more) => stripStep(iconName, cap1(main), ...more);
const noStep = (text) => h('span', { class: 'rx-step none' }, text);
const arrowOf = (cls = '') => icon('arrow', `i rx-arrow ${cls}`);

/** The names of events the list of rules came with, learned once per reading (strips are also drawn outside the list). */
let eventsLearned = null;
function learnEvents() {
  const said = eventsOf(KIND);
  if (said === eventsLearned) return;
  eventsLearned = said;
  for (const [id, n] of Object.entries(said)) if (typeof n === 'string' && n) eventNames.set(id.toLowerCase(), n);
}

/** The parts of a rule (when, if, then, until) whose stored keys name `id`: a condition counts only while it is on, an action only while chosen. */
function partsNaming(v, id) {
  const out = new Set();
  const acts = (side) => listOf(v[`${side}Actions`]);
  for (const [k, x] of Object.entries(v)) {
    if (!id || !JSON.stringify(x ?? '').toLowerCase().includes(id)) continue;
    const c = condOf(k);
    if (c) { if (v[c] === true) out.add('if'); } else if (k.startsWith('startEvent') || k.startsWith('schedule.')) out.add('when');
    else if (k.startsWith('start.')) { if (acts('start').includes(k.split('.')[1])) out.add('then'); } else if (isStop(k)) out.add('until');
  }
  return out;
}

/**
 * A rule of the list as one strip. The list carries the whole stored rule when the service hands it over; else only its kind.
 * `mark` (an id) frames the parts that name it; `short` leaves the stop out (a strip under something the rule uses).
 */
function ruleStrip(x, whole, { mark = '', short = false } = {}) {
  const st = stateOf(x);
  const v = st.v;
  const off = x.enabled === false;
  learnEvents();
  const marks = whole ? partsNaming(v, String(mark).toLowerCase()) : new Set();
  const hit = (el, part) => { if (marks.has(part)) el.classList.add('hit'); return el; };
  const type = TYPES.find(([t]) => t === v.startRuleType);
  const sources = (side) => (Array.isArray(v[`${side}EventSources`]) && v[`${side}EventSources`].length ? links(v[`${side}EventSources`]) : '');
  const when = !whole ? stepOf(type?.[2] || 'bolt', type?.[1] || 'Rule')
    : v.startRuleType === 'Event' ? stepOf(GROUP_ICONS[v.startEventGroup] || 'bolt', eventWord(st, 'startEventType'), sources('start'))
      : v.startRuleType === 'RecurringTime' ? stepOf('repeat', scheduleWords(st)) : stepOf('clock', 'Time interval');
  const name = h('span', { class: 'rx-name' }, h('span', { class: 'title', title: x.description ? `${x.name}\n${x.description}` : x.name }, x.name || '(no name)'),
    off ? offMark() : null);
  if (!whole) return h('button', { class: `rx-flow thin${off ? ' is-off' : ''}`, type: 'button', onclick: () => go(`rx:${KIND}/${x.id}`) }, name, when);
  const cond = conditionWords(st);
  const acts = listOf(v.startActions);
  const stop = v.stopRuleType;
  return h('button', { class: `rx-flow${off ? ' is-off' : ''}`, type: 'button', onclick: () => go(`rx:${KIND}/${x.id}`) },
    name, hit(when, 'when'), arrowOf(),
    cond === 'always' ? noStep('Always') : hit(stepOf('filter', cond, '', 'quiet'), 'if'),
    arrowOf('a2'),
    acts.length ? hit(h('span', { class: 'rx-step then', title: acts.map(actionWord).join('\n') }, h('span', { class: 'rx-acts' }, [...new Set(acts.map(actionIcon))].map((n) => h('span', { class: 'rx-act' }, icon(n)))),
      h('span', { class: 'grow m' }, acts.map(actionWord).join(', '))), 'then') : noStep('No action'),
    short ? null : !stop || stop === 'None' ? noStep('–')
      : stop === 'Timer' ? stepOf('hourglass', span(v.timerTime), '', 'quiet')
        : hit(stop === 'Event' ? stepOf('square', eventWord(st, 'stopEventType'), sources('stop'), 'quiet') : stepOf('square', 'The interval ends', '', 'quiet'), 'until'));
}

// ---------- the list grouped, by everything the stored rules say (AGENTS.md 4.5): from what the list hands over, nothing read for it

const GROUPINGS = [['none', 'None'], ['start', 'How it starts'], ['group', 'Event group'], ['event', 'Event'], ['source', 'Source'], ['action', 'Action'], ['condition', 'Condition'], ['state', 'State']];
const GROUP_KEY = 'oxc.rules.group';
const START_WORDS = { Event: 'On an event', TimeInterval: 'In a time interval', RecurringTime: 'Recurring' };
const NOT_EVENT = 'Not started by an event';
const isId = (t) => /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(t);
/**
 * The groups one rule stands in, `{key, words, tip, rank}`: one per source, kind of action or condition it has. `rank` puts a group
 * before (below 0) or after (above 0) those sorted by their words; what a rule does not have ("No source") is last. Things Milestone
 * cannot name are one group per wording ("Unknown source"), not one per id.
 */
function groupsOf(by, x, ctx) {
  const st = stateOf(x);
  const v = st.v;
  const event = v.startRuleType === 'Event';
  const one = (key, words, tip = '', rank = 0) => ({ key, words, tip, rank });
  const lacking = (words) => [one(`\n${words}`, words, '', 2)];
  const named = (key, words, tip = '') => one(/^unknown/i.test(words) ? `\n${words}` : key, words, tip);
  if (by === 'start') return [START_WORDS[v.startRuleType] ? one(v.startRuleType, START_WORDS[v.startRuleType]) : one('\nother', 'Other', '', 1)];
  if (by === 'group') {
    if (!event) return lacking(NOT_EVENT);
    const g = String(v.startEventGroup ?? '');
    if (!g) return lacking('No event group');
    const words = groupWords.get(g.toLowerCase()) || (isId(g) ? '' : strip(choiceWords({ value: g })));
    return [words ? one(g.toLowerCase(), words) : one('\nplug-in', 'An event group of a plug-in', '', 1)];
  }
  if (by === 'event') {
    if (!event) return lacking(NOT_EVENT);
    const t = String(v.startEventType ?? '');
    return t ? [named(t.toLowerCase(), eventWord(st, 'startEventType') || 'Unknown event', tipOf(t))] : lacking('No event');
  }
  if (by === 'source') {
    const list = (event && Array.isArray(v.startEventSources) ? v.startEventSources : []).filter((l) => l && (l.id !== undefined || l.type) && l.type !== 'externals');
    return list.length ? list.map((l) => named(l.id ? `${l.type}/${l.id}`.toLowerCase() : `\n${l.type}`, cap1(nameOf(l)), tipOf(l))) : lacking('No source');
  }
  if (by === 'action') {
    const acts = [...listOf(v.startActions), ...(v.stopRuleType && v.stopRuleType !== 'None' ? listOf(v.stopActions) : [])];
    if (!acts.length) return lacking('No action');
    return acts.map((a) => { const kind = ofPlugin(a) ? 'Plug-ins' : ACTION_KINDS.find(([, , re]) => re.test(a))?.[0]; return kind ? one(kind, kind) : one('\nother', 'Other', '', 1); });
  }
  if (by === 'condition') {
    const on = CONDITIONS.slice(1).filter((c) => v[c] === true);
    if (!on.length) return [one('always', 'Always', '', -1)];
    return on.map((c) => {
      const p = v[`${c}.TimeProfile`];
      if (!/TimeProfile$/.test(c) || !p || p.id === undefined) return one(c, COND_WORDS[c] || cap1(label(c)));
      return named(`${c}/${p.id}`.toLowerCase(), `${c === 'withinTimeProfile' ? 'Within' : 'Outside'} the time profile “${nameOf(p)}”`, tipOf(p));
    });
  }
  if (by === 'state') {
    const off = x.enabled === false;
    const trouble = ctx.unreadable.has(String(x.id)) || namingTrouble(x, ctx.why, ctx.events).length;
    return [off ? one('off', 'Off', '', -1) : one('on', 'On', '', -2), ...(trouble ? [one('\ncannot', 'Milestone cannot read or name it', '', 1)] : [])];
  }
  return [];
}

hooks.list[KIND] = ({ repaint, search, term }) => {
  let only = 'all';
  let by = GROUPINGS.some(([k]) => k === kept(GROUP_KEY)) ? kept(GROUP_KEY) : 'none';
  const folded = new Set(); // the keys of the groups folded while this list lives
  let made = null; // the strips of the items last shown: [{x, el, text}]
  let of = null;
  const under = new Map(); // a strip per group and rule: a rule in several groups is drawn under each
  const box = h('div', {});
  const more = h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': 'More for the rules', onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(); menuAt(r.left, r.bottom + 4, fileEntries(), 'Rules'); } }, '⋯');
  const grouping = h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', onclick: (e) => {
    const r = e.currentTarget.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, GROUPINGS.map(([k, words]) => ({ label: words, icon: k === by ? 'check' : '', run: () => { by = k; keep(GROUP_KEY, k === 'none' ? null : k); folded.clear(); sayGrouping(); repaint(); } })), 'Group by');
  } });
  const sayGrouping = () => {
    const words = GROUPINGS.find(([k]) => k === by)[1];
    fill(grouping, icon('folder'), by === 'none' ? 'Group by' : `By ${words.toLowerCase()}`);
    grouping.setAttribute('aria-label', `Group by: ${words}`);
  };
  sayGrouping();
  const bar = h('div', { class: 'bar rx-bar' }, box, grouping, h('span', { class: 'bar-gap' }), more, search);
  const stripOf = (key, s) => {
    const at = `${key}\n${s.x.id}`;
    if (!under.has(at)) { const el = ruleStrip(s.x, made.whole); el.oncontextmenu = rowMenu(KIND, s.x); under.set(at, el); }
    return under.get(at);
  };
  return {
    bar,
    show(items) {
      if (of !== items) {
        of = items;
        learnEvents();
        under.clear();
        // The service hands over the whole stored rule (event, conditions, actions, stop) or only its kind.
        const whole = items.some((x) => 'startActions' in x || 'stopRuleType' in x);
        made = items.map((x) => { const el = ruleStrip(x, whole); el.oncontextmenu = rowMenu(KIND, x); return { x, el, text: `${x.name} ${x.description || ''} ${el.textContent}` }; });
        const kinds = TYPES.filter(([t]) => items.some((x) => x.startRuleType === t));
        if (!kinds.some(([t]) => t === only) && !(only === 'off' && items.some((x) => x.enabled === false))) only = 'all';
        fill(box, choiceChips([['all', 'All'], ...kinds, ...(items.some((x) => x.enabled === false) ? [['off', 'Off', 'minuscircle']] : [])], only, (to) => { only = to; repaint(); }, 'Rules'));
        made.whole = whole;
      }
      const hits = made.filter(({ x, text }) => (only === 'all' || (only === 'off' ? x.enabled === false : x.startRuleType === only)) && matches(text, term()));
      if (!hits.length) return null;
      // The search and the chips look through every rule; what is drawn has an upper end, and says so.
      const shown = hits.slice(0, 500);
      const more = moreLine(hits.length - shown.length);
      const head = made.whole ? h('div', { class: 'rx-flowhead', 'aria-hidden': 'true' }, h('span', {}, 'Rule'), h('span', {}, 'When'), h('span', {}, 'If'), h('span', {}, 'Then'), h('span', {}, 'Until')) : null;
      const cls = `rx-flows${made.whole ? '' : ' thin'}`;
      // Grouping needs the whole rule; a list of kinds only is shown as it is.
      if (by === 'none' || !made.whole) return [h('div', { class: cls }, head, shown.map((s) => s.el)), more];
      const ctx = { why: whyOf(KIND), events: eventsOf(KIND), unreadable: new Set((unreadableOf(KIND) || []).map((u) => String(u.id))) };
      const groups = new Map();
      for (const s of shown) {
        for (const g of groupsOf(by, s.x, ctx)) {
          if (!groups.has(g.key)) groups.set(g.key, { ...g, rules: [] });
          const rules = groups.get(g.key).rules;
          if (!rules.includes(s)) rules.push(s); // the items come sorted by name
        }
      }
      const sorted = [...groups.values()].sort((a, b) => a.rank - b.rank || byName(a.words, b.words));
      return [h('div', { class: `${cls} rx-grouped` }, head, sorted.map((g) => h('details', { class: 'cam-fold rx-group', open: !folded.has(g.key), ontoggle: (e) => { if (e.currentTarget.open) folded.delete(g.key); else folded.add(g.key); } },
        h('summary', { title: g.tip || null }, icon('chevron', 'tw'), h('span', {}, g.words)), h('div', { class: 'rx-group-in' }, g.rules.map((s) => stripOf(g.key, s)))))), more];
    },
  };
};

// ---------- a file of rules: export and import (AGENTS.md 6.17)

/** Export and import, in the ⋯ menu of the list: the rules chosen in the tree, else all. */
function fileEntries() {
  const chosen = hooks.chosen();
  return [
    { label: chosen.length > 1 ? `Export ${plural(chosen.length, 'rule')}` : 'Export', icon: 'download', run: () => exportRules(chosen.length > 1 ? chosen.map((x) => x.id) : []) },
    can('rules') && { label: 'Import…', icon: 'upload', run: importRules },
  ];
}

const FILE_AT_MOST = 2 * 1024 * 1024; // what the service takes as the body of a request
const LOOK_WORDS = { new: ['plus', 'New', 'acc'], replaces: ['edit', 'Replaces', 'work'], needs: ['arrow', 'Needs a choice', 'work'], unchanged: ['equal', 'Unchanged', 'off'], refused: ['error', 'Not imported', 'bad'] };
const DONE_WORDS = { created: ['done', 'Created', 'on'], changed: ['done', 'Changed', 'on'], 'made anew': ['done', 'Made anew', 'on'], unchanged: ['equal', 'Unchanged', 'off'],
  refused: ['error', 'Not imported', 'bad'], failed: ['error', 'Failed', 'bad'], 'not done': ['minuscircle', 'Not done', 'off'] };
/** What the import may write: the rules of the file that are ticked at first. */
const TAKEN = ['new', 'replaces', 'needs'];
/** Kinds whose list belongs to a camera or a video wall: what takes their place is not chosen here. */
const OWNED = ['ptzPresets', 'patrollingProfiles', 'monitors', 'videoWallPresets'];
/** The rules of a file, each with what becomes or became of it; with `tick(i)`, a tick before each. */
const outcomeRows = (list, words, tick = null) => h('div', { class: 'group ask-list' }, list.map((r, i) => h('div', { class: 'row' }, tick?.(i, r),
  h('span', { class: 'grow' }, h('span', { class: 'title' }, r.name), r.was && r.was !== r.name ? h('span', { class: 'sub' }, `Now “${r.was}”`) : null, r.said ? h('span', { class: 'sub' }, r.said) : null),
  said(...(words[r.outcome] || ['infofill', r.outcome, ''])))));

/** A file of rules as the export writes it: the service says first what would become of each rule, then writes them after a question. */
function importRules() {
  const input = h('input', { type: 'file', accept: '.json,application/json' });
  input.addEventListener('change', () => { const f = input.files?.[0]; if (f) importFile(f); });
  input.click();
}
let importing = false; // one import at a time
async function importFile(f) {
  if (importing) return;
  if (f.size > FILE_AT_MOST) return void toast('This file is larger than 2 MB: it is not imported.', { kind: 'bad' });
  let file;
  try { file = JSON.parse(await f.text()); } catch { return void toast('This file is not JSON: it is not imported.', { kind: 'bad' }); }
  importing = true;
  try {
    let looked = null;
    if (!(await working('Checking the rules of the file…', async () => { looked = await post('rules/import?look', file); }))) return;
    const rules = looked.rules || [];
    const missing = looked.missing || [];
    const ticked = new Set(rules.map((r, i) => (TAKEN.includes(r.outcome) ? i : -1)).filter((i) => i >= 0));
    if (!ticked.size) {
      await formDialog({ title: 'Nothing to import', wide: true, cancel: null, body: outcomeRows(rules, LOOK_WORDS), primary: { label: 'Close', run: () => {} } });
      return;
    }
    // What takes the place of each thing this system lacks: the one of the same name here, until another is chosen.
    const chosen = new Map(missing.filter((m) => m.suggested).map((m) => [m.id, { id: m.suggested, name: m.suggestedName, found: true }]));
    const called = (m) => m.name || `Unknown ${m.what}`;
    const lacks = h('div');
    let save = null;
    const choose = async (m) => {
      const types = m.kind === 'unknown' ? ['mipItems', 'mipKinds'] : [m.kind];
      const now = chosen.get(m.id);
      const r = await pickLinks({ title: `In place of the ${m.what} “${called(m)}”`, types, many: false, picked: now ? [{ type: types[0], id: now.id }] : [] });
      if (!r?.[0]?.id) return;
      chosen.set(m.id, { id: r[0].id, name: nameOf(r[0]), found: false });
      redraw();
    };
    const lackRow = (m) => {
      const now = chosen.get(m.id);
      const users = m.rules.filter((i) => ticked.has(i)).map((i) => `“${rules[i].name}”`).join(', ');
      return h('div', { class: 'row' },
        h('span', { class: 'grow' }, h('span', { class: 'title' }, called(m)), h('span', { class: 'sub' }, `${m.what[0].toUpperCase()}${m.what.slice(1)}, used by ${users}`)),
        OWNED.includes(m.kind) ? h('span', { class: 'sub' }, 'Not chosen here: its rules are not imported')
          : h('button', { class: 'pill', type: 'button', 'aria-label': `In place of the ${m.what} “${called(m)}”: ${now ? now.name : 'nothing chosen'}`, onclick: () => choose(m) },
            now ? (now.found ? `${now.name} (same name)` : now.name) : 'Choose…'));
    };
    const redraw = () => {
      const needed = missing.filter((m) => m.rules.some((i) => ticked.has(i)));
      fill(lacks, needed.length ? [h('div', { class: 'cap' }, 'What this system lacks'), h('div', { class: 'group ask-list' }, needed.map(lackRow)), h('div', { class: 'cap' }, 'Rules')] : null);
      if (save) { save.textContent = `Import ${plural(ticked.size, 'rule')}`; save.disabled = !ticked.size; }
    };
    const tick = (i, r) => {
      const can = TAKEN.includes(r.outcome);
      const c = h('ak-check', { checked: can || null, disabled: can ? null : true, label: `Import “${r.name}”` });
      c.addEventListener('change', () => { if (c.checked) ticked.add(i); else ticked.delete(i); redraw(); });
      return c;
    };
    redraw();
    let done = null;
    let sent = 0;
    const how = await formDialog({ title: `Import rules from “${f.name}”`, wide: true,
      body: [h('p', { class: 'ak-ask' }, 'Every rule is imported switched off. A rule that replaces another switches that one off first.'), lacks, outcomeRows(rules, LOOK_WORDS, tick)],
      ready: (x) => { save = x.save; redraw(); },
      primary: { label: `Import ${plural(ticked.size, 'rule')}`, async run({ say }) {
        if (!ticked.size) return false;
        const map = Object.fromEntries([...chosen].filter(([id]) => missing.some((m) => m.id === id && m.rules.some((i) => ticked.has(i)))).map(([id, x]) => [id, x.id]));
        const only = (file.rules || []).filter((_, i) => ticked.has(i));
        sent = only.length;
        say('Writing the rules one after the other…');
        done = await post('rules/import', { ...file, rules: only, map });
        await loadKind(KIND);
      } } });
    if (how !== 'saved' || !done) return;
    const list = done.rules || [];
    const good = list.filter((r) => DONE_WORDS[r.outcome]?.[2] === 'on').length;
    if (good === sent && !done.stopped) return void toast(`Imported ${plural(good, 'rule')}, switched off`, { kind: 'ok' });
    await formDialog({ title: done.stopped ? 'The import stopped' : `Imported ${good} of ${plural(sent, 'rule')}`, wide: true, cancel: null,
      body: [done.stopped ? h('p', { class: 'ak-ask' }, done.stopped) : null, outcomeRows(list, DONE_WORDS)], primary: { label: 'Close', run: () => {} } });
  } finally { importing = false; }
}

hooks.create[KIND] = createRule;
hooks.more[KIND] = (x) => [{ label: 'Export', icon: 'download', run: () => exportRules([x.id]) }];
hooks.copy[KIND] = copyRule;
hooks.remove[KIND] = (x) => removeRule(x);
hooks.page[KIND] = rulePage;
hooks.unreadable = unreadableButtons;
hooks.strip = ruleStrip;
