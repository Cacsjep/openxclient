// The alarms of Milestone in the Viewing mode: the panel that slides up over the camera tree,
// the reading of what changed every 5 s (for the strip at the foot of the side and the toast of a new
// alarm), the dialog of one alarm, and what is done to one or several of them. What a user sees
// and may change is Milestone's decision: the service asks with the user's own login.
// The alerts of Object watch (objectalerts.js) are listed, counted and opened among them; they are this browser's own, so
// nothing of them goes to the service, to `watch` or to the statistics.
//
//   alarmCenter({ cameras, onCount, onPanel, onStats, onGiven, onChanged, onArchive })
//     .el            the panel (search, state filter, list)
//     .open(id)      opens the dialog of an alarm: its cameras play inside it, the grid of the Viewing mode stays as it is
//     .focus()       puts the cursor into the search
//     .focusList()   puts the focus on the first alarm of the list (or the list)
//     .shown(on)     the panel is in sight (or not); the page that holds it shows and hides it
//     .watch(fn)     fn({ open, loaded, readAt, trouble, cut }) at once and after every reading (the alarm view, alarmwall.js):
//                    the open alarms, when they were last read, why the last reading failed ('' when it did not). Answers the stop
//     .act(alarm, action, extra), .clear(alarm), .assign(alarm), .priorityMenu(alarm), .playable(alarm), .toArchive(alarm)
//                    what the panel does to an alarm, for a tile of an alarm view
//   onCount({ count, newest, top }): the New alarms: how many, the newest of them, and the highest priority among them
//     ({ level: 'high' | 'medium' | 'low', name }), each null when there is none
//     .give(what)    { title, alarms }: the panel lists these (a bar of the statistics, alarmstats.js) until they are let go
//                    (onGiven), null: its own list again. onChanged(alarms) gets what was read anew; onStats: the chart icon
//   onArchive(ids, at): "Open in the Archive" of the dialog, with the cameras of the alarm the user may play back
//   quiet(alarm): true when this new alarm needs no toast (an alarm view has a tile for it); the sound is played all the same
//     .destroy()
import { h, fill, toast, when, matches, plural, ic, icon, keep, kept, moreLine, alarmToast } from './util.js';
import { get, post } from './api.js';
import { liveView, NO_LIVE } from './live.js';
import { archiveSession, momentTimeline } from './archive.js';
import { askReason } from './reasons.js';
import { client, onClient } from './client.js';
import { chimeFor } from './chime.js';
import { pickDialog } from './picker.js';
import { confirmDialog, formDialog, menuAt, isMenuKey, keepFocus, working } from './ui.js';
import { EYE, isAlertId, objectAlerts, onObjectAlerts, closeAlerts } from './objectalerts.js';

// Milestone writes a person as "name ([basic]\\name)" or "name (DOMAIN\\name)"; the name alone is enough.
export const person = (v) => (v || '').replace(/ \((\[[^\]]*\]|[^\\()]+)\\[^()]*\)$/, '');

const EVERY = 5000;
const ROWS = 1000; // of what the statistics give
const AT_ONCE = 100; // alarms the service takes in one request
const MOMENT = 60000; // a picture further from the time of the recordings asked for is not of it
const inParts = (ids) => Array.from({ length: Math.ceil(ids.length / AT_ONCE) }, (_, i) => ids.slice(i * AT_ONCE, (i + 1) * AT_ONCE));
const FILTERS = [['open', 'Open'], ['new', 'New'], ['inprogress', 'In progress'], ['onhold', 'On hold'], ['closed', 'Closed']];
const LEVEL = { new: 1, inprogress: 4, onhold: 9, closed: 11 };
export const PRIORITY = { 1: 'high', 2: 'medium', 3: 'low' };
export const STATE_ICON = { 1: 'bell', 4: 'tick', 9: 'pause', 11: 'done' }; // New, In progress, On hold, Closed
const thisYear = new Date().getFullYear();
const rowTime = (t) => when(t, new Date(t).getFullYear() === thisYear ? 'stamp' : 'near');
const ACTS = { acknowledge: 'Acknowledge', hold: 'Put on hold', close: 'Close…', assign: 'Assign to me' };
const NOBODY = { id: '', name: 'Nobody' };
/** Somebody in Milestone's form as an item of the picker. */
function personItem(who) {
  const account = /\(([^()]*)\)$/.exec(who)?.[1] || '';
  const basic = /^\[basic\]/i.test(account);
  return { id: who, name: person(who), sub: basic ? 'Basic user' : account, icon: basic ? 'user' : 'windows' };
}
/** An alert of Object watch as a line of the panel: what an alarm has, and `alert` with what it says of itself. */
function alertRow(x) {
  const name = x.use === 'count' ? `${x.count} in ${x.name || 'the area'}` : `${x.kindName} in ${x.name || 'the area'}`;
  const state = x.state === 'new' ? { level: 1, name: 'New' } : { level: 11, name: 'Closed' };
  return { id: x.id, alert: x, name, message: '', source: x.cameraName, localId: '', time: new Date(x.time).toISOString(), state, priority: null, assignedTo: '', cameras: [x.camera] };
}
const alertRows = () => objectAlerts().map(alertRow);
const newer = (a, b) => (Date.parse(a.time) || 0) - (Date.parse(b.time) || 0);
/** What an action may be done to: not to what it would leave as it is. An alert is only closed, which Acknowledge does too. */
const fits = (act, a) => (a.alert ? (act === 'acknowledge' || act === 'close') && a.state.level === 1
  : act === 'acknowledge' ? ![4, 11].includes(a.state.level) : act === 'hold' ? ![9, 11].includes(a.state.level) : a.state.level !== 11); // close, assign, priority: a closed alarm stays as it is

export function alarmCenter({ cameras = () => new Map(), onCount = () => {}, onPanel = () => {}, onStats = () => {}, onGiven = () => {}, onChanged = () => {}, onArchive = () => {}, onDenied = () => {}, quiet = () => false } = {}) {
  let dead = false;
  const open = new Map(); // id → alarm: the open ones, as read and then followed
  let given = null; // { title, alarms }: what a bar of the statistics counts, listed instead of the panel's own
  let closed = null; // the closed ones while the filter asks for them
  let cursor = null;
  let priorities = []; // [{ id, level, name }]: what Milestone has, as the list of alarms says
  let first = true; // the alarms there are when the page comes are no news
  let since = Date.now();
  let error = '';
  let denied = false; // Milestone does not let this user see alarms
  let filter = FILTERS.some(([v]) => v === kept('oxc.alarms.filter')) ? kept('oxc.alarms.filter') : 'open';
  let term = '';
  let picked = new Set();
  let anchor = null;
  let inSight = false;
  let timer = null;
  let readingClosed = false;
  let cutOpen = false; // the service had more open (closed) alarms than it gives: the list, its search and "all" hold the newest only
  let cutClosed = false;
  let begun = 0; // readings of the changes, and the latest of them that was answered
  let answered = 0;
  let asked = 0; // alarms asked for to be opened: the last one is shown, whatever answers first
  const watchers = new Set();
  let readAt = 0; // when the open alarms were last read
  let trouble = ''; // why the last reading of them failed
  const told = new Set(); // the toasts of new alarms that may still stand: they go with the Viewing mode

  // ---------- the panel

  const search = h('ak-field', { type: 'search', placeholder: 'Search alarms…' });
  const state = h('ak-select', { value: filter, 'aria-label': 'State', class: 'al-filter' }, FILTERS.map(([v, text]) => h('option', { value: v }, text)));
  const stats = h('button', { class: 'pill icon', type: 'button', 'aria-label': 'Alarm statistics', 'data-tip': 'Alarm statistics', onclick: () => onStats() }, icon('chart'));
  const chip = h('button', { class: 'pill tiny al-given', type: 'button', hidden: true, onclick: () => { give(null); onGiven(); search.querySelector('input')?.focus(); } });
  // For everything the list holds as it is filtered and searched now.
  const ackAll = h('button', { class: 'pill tiny', type: 'button', onclick: () => ackAsk(rows().filter((a) => fits('acknowledge', a)), cut()) }, icon('tick'), 'Acknowledge all');
  const closeAll = h('button', { class: 'pill tiny', type: 'button', onclick: () => closeAsk(rows().filter((a) => fits('close', a)), { listed: cut() }) }, icon('done'), 'Close all…');
  const allBar = h('div', { class: 'al-all', hidden: true }, ackAll, closeAll);
  const list = h('div', { class: 'tree al-list', role: 'listbox', 'aria-label': 'Alarms', 'aria-multiselectable': 'true', tabindex: '-1' });
  const el = h('div', { class: 'al-panel' }, h('div', { class: 'al-head' }, search, state, stats), chip, allBar, list);

  // What a bar of the statistics gives is Milestone's alone; the other lists have the alerts of their state.
  const all = () => (given ? given.alarms : filter === 'closed' ? [...(closed || []), ...alertRows().filter((a) => a.state.level === 11)]
    : [...open.values(), ...alertRows().filter((a) => a.state.level === 1)].filter((a) => filter === 'open' || a.state.level === LEVEL[filter]));
  const cut = () => !given && (filter === 'closed' ? cutClosed : cutOpen);
  const hit = (a) => !term || matches(`${a.name} ${a.message} ${a.source} ${a.localId}`, term);
  const rows = () => all().filter(hit).sort((x, y) => newer(y, x));
  const byId = (id) => (isAlertId(id) ? alertRows().find((a) => a.id === id) : open.get(id) || closed?.find((a) => a.id === id) || given?.alarms.find((a) => a.id === id)) || null;

  function row(a) {
    const level = PRIORITY[a.priority?.level] || 'low';
    // One line: the icon says the state in the colour of the priority; the words are in the tip and for a screen reader.
    const words = a.alert ? ['Object watch', a.source, a.alert.name].filter(Boolean).join(' · ') : [a.priority?.name ? `${a.priority.name} priority` : '', a.state?.name, a.source].filter(Boolean).join(' · ');
    const r = h('div', { class: `tn al-row${picked.has(a.id) ? ' sel' : ''}${a.state?.level === 1 ? ' fresh' : ''}`, role: 'option', tabindex: '-1', 'aria-selected': String(picked.has(a.id)), 'aria-label': `${a.name || ''}, ${words}${a.alert ? ` · ${a.state.name}` : ''}`, 'data-tip': words, dataset: { id: a.id } },
      a.alert ? h('span', { class: 'al-i low', prop: { innerHTML: EYE } }) : icon(STATE_ICON[a.state?.level] || 'bell', `al-i ${level}`), h('span', { class: 'al-name' }, a.name || ''), h('span', { class: 'al-time' }, rowTime(a.time)));
    r.style.setProperty('--d', 0);
    return r;
  }

  let painted = '';
  function paint() {
    if (dead) return;
    const shown = rows();
    ackAll.hidden = !shown.some((a) => fits('acknowledge', a));
    closeAll.hidden = !shown.some((a) => fits('close', a));
    allBar.hidden = ackAll.hidden && closeAll.hidden;
    // The same rows as before are left as they are: nothing is built anew under the pointer.
    const rest = cut() ? h('p', { class: 'pk-note' }, 'Only the newest alarms are here.') : null;
    const sign = JSON.stringify([error, filter, term, given?.title, closed === null, first && !cursor, !!rest, shown.map((a) => [a.id, a.state.level, a.priority?.level, a.assignedTo, a.name, a.source])]);
    // Only the selection changed: the rows there are marked anew.
    if (sign === painted) {
      for (const r of list.querySelectorAll('.al-row')) { const on = picked.has(r.dataset.id); r.classList.toggle('sel', on); r.setAttribute('aria-selected', String(on)); }
      return;
    }
    painted = sign;
    const had = list.contains(document.activeElement) ? document.activeElement.dataset?.id : null;
    const top = list.scrollTop;
    if (given) fill(list, ...(shown.length ? shown.slice(0, ROWS).map(row) : [h('ak-empty', { heading: 'No alarm matches the search' })]), moreLine(shown.length - ROWS));
    // The alerts are listed also while Milestone's alarms are not there.
    else if (error) fill(list, h('ak-empty', { kind: 'error', heading: error }), ...shown.filter((a) => a.alert).map(row));
    else if (filter === 'closed' && closed === null) fill(list, h('ak-empty', { kind: 'loading', heading: 'Reading the closed alarms' }), ...shown.map(row));
    else if (first && !cursor) fill(list, h('ak-empty', { kind: 'loading', heading: 'Reading the alarms' }), ...shown.map(row));
    else if (!shown.length) fill(list, h('ak-empty', { heading: term ? 'No alarm matches the search' : filter === 'open' ? 'No open alarms' : `No alarms ${FILTERS.find(([v]) => v === filter)[1].toLowerCase()}` }), term ? null : h('p', { class: 'sec al-none' }, 'Milestone shows you an alarm when you may read what raised it: its camera or its event.'), rest);
    else fill(list, ...shown.map(row), rest);
    list.scrollTop = top;
    const stop = (had && list.querySelector(`[data-id="${CSS.escape(had)}"]`)) || list.querySelector('.al-row.sel') || list.querySelector('.al-row');
    stop?.setAttribute('tabindex', '0');
    if (had) stop?.focus({ preventScroll: true });
  }

  function give(what) {
    if (!what && !given) return;
    given = what;
    picked = new Set();
    chip.hidden = !what;
    state.hidden = !!what;
    if (what) { fill(chip, what.title, icon('close')); chip.setAttribute('aria-label', `Show all alarms again, not only “${what.title}”`); }
    paint();
  }

  search.addEventListener('input', () => { term = search.value.trim(); paint(); });
  state.addEventListener('change', () => {
    filter = state.value;
    keep('oxc.alarms.filter', filter);
    picked = new Set();
    if (filter === 'closed') readClosed(); else closed = null;
    paint();
  });

  async function readClosed() {
    closed = null;
    readingClosed = true;
    paint();
    try {
      const r = await get('alarms?state=closed');
      if (filter === 'closed' && !dead) { closed = r.alarms; cutClosed = !!r.more; error = ''; }
    } catch (e) { if (filter === 'closed') error = e.message; }
    readingClosed = false;
    paint();
  }

  const idsShown = () => [...list.querySelectorAll('.al-row')].map((r) => r.dataset.id);
  const pickedList = () => idsShown().filter((id) => picked.has(id)).map(byId).filter(Boolean);
  function choose(id, { ctrl = false, shift = false } = {}) {
    if (ctrl) { if (picked.has(id)) picked.delete(id); else picked.add(id); } else if (shift && anchor) {
      const order = idsShown();
      const [x, y] = [order.indexOf(anchor), order.indexOf(id)].sort((p, q) => p - q);
      picked = new Set(x < 0 ? [id] : order.slice(x, y + 1));
    } else picked = new Set([id]);
    if (!shift) anchor = id;
    paint();
    const t = list.querySelector(`[data-id="${CSS.escape(id)}"]`);
    if (t) { for (const x of list.querySelectorAll('.al-row')) x.tabIndex = -1; t.tabIndex = 0; t.focus({ preventScroll: true }); }
  }
  list.addEventListener('click', (e) => { const r = e.target.closest('.al-row'); if (r) choose(r.dataset.id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey }); });
  list.addEventListener('dblclick', (e) => { const r = e.target.closest('.al-row'); if (r) openAlarm(r.dataset.id); });
  list.addEventListener('contextmenu', (e) => {
    const r = e.target.closest('.al-row');
    if (!r) return;
    e.preventDefault();
    if (!picked.has(r.dataset.id)) choose(r.dataset.id);
    menu(e.clientX, e.clientY);
  });
  list.addEventListener('keydown', (e) => {
    const r = e.target.closest?.('.al-row');
    const order = [...list.querySelectorAll('.al-row')];
    const at = order.indexOf(r);
    const to = (n) => { const t = order[n]; if (!t) return; if (e.shiftKey) choose(t.dataset.id, { shift: true }); else { for (const x of order) x.tabIndex = -1; t.tabIndex = 0; t.focus(); } };
    if (e.key === 'ArrowDown') to(at + 1);
    else if (e.key === 'ArrowUp') to(at - 1);
    else if (e.key === 'Home') to(0);
    else if (e.key === 'End') to(order.length - 1);
    else if (e.key === ' ' && r) choose(r.dataset.id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey });
    else if (e.key === 'Enter' && r) { if (e.ctrlKey || e.shiftKey) choose(r.dataset.id, { ctrl: e.ctrlKey, shift: e.shiftKey }); else openAlarm(r.dataset.id); }
    else if (e.key === 'Escape' && picked.size) { picked = new Set(); paint(); }
    else if (r && (isMenuKey(e))) { if (!picked.has(r.dataset.id)) choose(r.dataset.id); const b = r.getBoundingClientRect(); menu(b.left + 40, b.bottom); }
    else if (e.key === 'Delete') { /* nothing is deleted here */ }
    else return;
    e.preventDefault();
    e.stopPropagation(); // the arrows and Space are the Archive's elsewhere
  });

  function menu(x, y) {
    const chosen = pickedList();
    if (!chosen.length) return;
    const one = chosen.length === 1 ? chosen[0] : null;
    const theirs = chosen.filter((a) => !a.alert && fits('assign', a)); // Milestone's and not closed: only they are assigned and have a priority
    const item = (act) => (!chosen.some((a) => fits(act, a)) ? null
      : act === 'close' && !theirs.length ? { label: 'Close', run: () => closeAlerts(chosen.map((a) => a.id)) } // no reason, no comment: nothing to ask
        : { label: ACTS[act], run: () => (act === 'close' ? closeAsk(chosen) : act_(chosen, act)) });
    menuAt(x, y, [one ? { label: 'Open', key: 'Enter', run: () => openAlarm(one.id) } : null, { sep: true }, item('acknowledge'), item('hold'), item('close'), item('assign'),
      theirs.length ? { label: 'Assign to…', run: () => assignAsk(theirs).catch((e) => toast(e.message, { kind: 'bad' })) } : null,
      priorities.length && theirs.length ? { label: 'Priority', items: priorityItems(theirs, (p) => act_(theirs, 'priority', { priority: p.id })) } : null], one ? one.name : plural(chosen.length, 'alarm'));
  }

  /** The priorities as entries of a menu; what all of the alarms have already cannot be chosen. */
  const priorityItems = (alarms, run) => priorities.map((p) => ({ label: p.name, icon: 'bell', tone: PRIORITY[p.level] || 'low', disabled: alarms.every((a) => a.priority?.id === p.id), run: () => run(p) }));

  // ---------- doing something to alarms

  /** Sends one action for some alarms, and reads what changed before it is over. Throws the sentence of a failure. */
  async function send(alarms, action, extra = {}) {
    // An alert is closed here and never named to the service.
    if (action === 'acknowledge' || action === 'close') closeAlerts(alarms.filter((a) => a.alert).map((a) => a.id));
    alarms = alarms.filter((a) => !a.alert);
    const ids = alarms.filter((a) => (action === 'priority' ? a.priority?.id !== extra.priority : action === 'comment' || fits(action, a))).map((a) => a.id);
    if (!ids.length) return;
    const r = { done: 0, errors: [] };
    for (const part of inParts(ids)) {
      try {
        const one = await post('alarms/act', { ids: part, action, ...extra });
        r.done += one.done;
        r.errors.push(...(one.errors || []));
      } catch (e) {
        // Nothing of this part was done, and nothing after it is sent.
        // Refused because it is otherwise than shown, or done by half: what there is now is read before it is said.
        if (ids.length === 1) { if (e.status === 409 || e.status === 502) await readChanges(true); throw e; }
        r.errors = Array.from({ length: ids.length - r.done }, () => ({ error: r.errors[0]?.error || e.message }));
        break;
      }
    }
    await readChanges(true);
    if (filter === 'closed') await readClosed();
    if (r.errors?.length) {
      const why = r.errors[0].error || '';
      throw new Error(ids.length === 1 ? why : `${plural(r.errors.length, 'alarm')} of ${ids.length} ${r.errors.length === 1 ? 'was' : 'were'} not changed: ${why}`);
    }
  }
  /** From the menu: nothing else is started while it runs, a small dialog says what is being done, and what went wrong is said. */
  const DOING = { acknowledge: 'Acknowledging', hold: 'Putting on hold', assign: 'Assigning', priority: 'Changing the priority of' };
  const act_ = (alarms, action, extra = {}) => alarms.every((a) => a.alert) ? send(alarms, action, extra) : working(`${DOING[action]} ${alarms.length === 1 ? `“${alarms[0].name}”` : plural(alarms.length, 'alarm')}…`, () => send(alarms, action, extra), '', 'alarms');

  /** Whom the alarms are assigned to: somebody who may see all of them, or nobody. True once it is done. */
  async function assignAsk(alarms, comment = null) {
    let people = null; // who may see all of them
    for (const part of inParts(alarms.map((a) => a.id))) { const r = await get(`alarms/people?ids=${part.join(',')}`); people = people ? people.filter((p) => r.people.includes(p)) : r.people; }
    if (dead) return false;
    const now = alarms[0].assignedTo || '';
    const same = alarms.every((a) => (a.assignedTo || '') === now) && (!now || people.includes(now));
    return !!await pickDialog({
      title: alarms.length === 1 ? `Assign alarm “${alarms[0].name}”` : `Assign ${plural(alarms.length, 'alarm')}`,
      items: people.map(personItem), top: () => [NOBODY], many: false, picked: new Set(same ? [now] : []), placeholder: 'Search users…', empty: 'Nobody matches.', label: 'Users',
      primary: 'Assign', need: 'Choose a person.', run: ([who]) => send(alarms, 'assign', { to: who.id, comment }),
    });
  }

  /** `listed`: the list is cut, so these are the alarms listed here, not all there are. */
  function ackSays(alarms, listed) {
    const own = alarms.filter((a) => a.alert).length;
    const what = alarms.length === 1 ? `“${alarms[0].name}” is` : `${listed ? 'The ' : ''}${plural(alarms.length, own === alarms.length ? 'alert' : 'alarm')}${listed ? ' listed here' : ''} are`;
    const done = own === alarms.length ? 'closed.' : own ? 'set to In progress. The alerts of Object watch among them are closed.' : 'set to In progress.';
    return `${what} ${done}${listed ? ' There are further ones.' : ''}`;
  }
  const ackAsk = (alarms, listed = false) => confirmDialog(ackSays(alarms, listed), { title: listed ? 'Acknowledge the alarms listed' : 'Acknowledge all', ok: 'Acknowledge', run: () => send(alarms, 'acknowledge') });

  /** The question before alarms are closed: a reason (when Milestone has reasons for closing) and a comment. */
  async function closeAsk(alarms, { comment = '', after = null, listed = false } = {}) {
    const one = alarms.length === 1 ? alarms[0] : null;
    const theirs = alarms.filter((a) => !a.alert);
    // Alerts alone: Milestone has no reason and no comment for them.
    if (!theirs.length) return confirmDialog(one ? `“${one.name}” is closed.` : `${listed ? 'The ' : ''}${plural(alarms.length, 'alert')}${listed ? ' listed here' : ''} are closed.`, { title: one ? 'Close the alert' : 'Close all', ok: 'Close', run: () => send(alarms, 'close') });
    let about = null;
    try { about = await get(`alarms/${theirs[0].id}`); } catch { /* asked for by Milestone, if at all, when it is sent */ }
    const reasons = about?.reasons || [];
    const reason = reasons.length ? h('ak-select', { label: 'Reason for closing', value: '' }, h('option', { value: '' }, about.reasonRequired ? 'Choose a reason…' : 'No reason'), reasons.map((r) => h('option', { value: r }, r))) : null;
    const note = h('ak-field', { label: 'Comment', rows: '3', maxlength: '1000', value: comment });
    const done = await formDialog({
      title: one ? `Close alarm “${one.name}”` : listed ? `Close the ${plural(alarms.length, 'alarm')} listed here` : `Close ${plural(alarms.length, 'alarm')}`,
      body: [reason, note],
      primary: { label: one ? 'Close alarm' : 'Close alarms', run: async () => {
        if (reason && about.reasonRequired && !reason.value) throw new Error('Choose the reason for closing first.');
        if (theirs.length === 1 && about?.commentRequired && !note.value.trim()) throw new Error('Write a comment first: Milestone asks for one when this alarm is closed.');
        await send(alarms, 'close', { comment: note.value.trim() || null, reason: reason?.value || null });
        await after?.();
      } },
    });
    return done === 'saved';
  }

  /** The cameras of an alarm this user may play back. */
  const playable = (a) => { const known = cameras(); return (a.cameras || []).filter((c) => known.has(c) && known.get(c).playback !== false); };

  // ---------- one alarm

  let dialog = null;
  let picsOf = null; // ends the open dialog's pictures and lets it go
  function shutDialog() {
    if (!dialog) return;
    const end = picsOf;
    dialog.dataset.gone = '1';
    dialog.removeAttribute('fixed');
    dialog.close();
    end?.(); // also when no close event comes (closed already, or taken out of the page)
  }
  /** Puts a dialog up with its pictures. While `busy` it stays, unless it is taken down. */
  function standDialog(d, pics, busy = () => false) {
    // While an action is on its way the dialog stays, unless it is taken down (another alarm, closeDialogs, the end of the mode): then its pictures end with it.
    const gone = () => { pics?.destroy(); if (dialog === d) { dialog = null; picsOf = null; } setTimeout(() => d.remove(), 400); };
    d.addEventListener('close', (e) => { if (e.target !== d) return; if (busy() && !dead && !d.dataset.gone) { d.open(); return; } gone(); });
    d.addEventListener('keydown', (e) => { if (e.key === 'Escape' && busy()) e.preventDefault(); });
    dialog = d;
    picsOf = gone;
    document.body.append(d);
    d.open();
  }
  function archiveButton(a, busy = () => false) {
    const b = h('button', { class: 'pill al-go', type: 'button' }, 'Open in the Archive');
    b.addEventListener('click', () => {
      const ids = playable(a);
      if (busy() || !ids.length) return;
      shutDialog(); // its players stop before those of the Archive start
      onArchive(ids, Date.parse(a.time)); // where "At the alarm" begins
    });
    return b;
  }
  const factOf = (label, value, cls = '', tool = null) => [h('dt', {}, label), h('dd', { class: cls }, value || '–', tool)];
  /** The next New line below `a` in the list as it is filtered and searched now. */
  const nextNew = (a) => rows().find((x) => x.id !== a.id && x.state.level === 1 && newer(x, a) <= 0);
  function noFurther() {
    shutDialog();
    toast('There is no further new alarm.');
  }

  /** The dialog of an alert of Object watch: the camera as an alarm's dialog has it, the picture of the hit, Close. */
  function openAlert(id) {
    let a = byId(id);
    if (!a) { toast('This alert is gone.', { kind: 'warn' }); return false; }
    shutDialog();
    const x = a.alert;
    const facts = h('dl', { class: 'al-facts' });
    let hitPic = h('p', { class: 'sec' }, x.read ? 'The picture of the hit is gone since the page was loaded again.' : 'There is no picture of this hit.');
    if (x.picture) {
      const box = x.box ? h('span', { class: 'al-box' }) : null;
      if (box) Object.assign(box.style, { left: `${(x.box[0] / x.w) * 100}%`, top: `${(x.box[1] / x.h) * 100}%`, width: `${((x.box[2] - x.box[0]) / x.w) * 100}%`, height: `${((x.box[3] - x.box[1]) / x.h) * 100}%` });
      hitPic = h('div', { class: 'al-hit' }, h('img', { src: x.picture, alt: 'The picture of the hit' }), box);
    }
    const close = h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: () => { closeAlerts([id]); paintOne(); } }, 'Close');
    const onward = h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: async () => {
      closeAlerts([id]);
      paintOne();
      const next = nextNew(a);
      if (next) await openAlarm(next.id, d); else noFurther();
    } }, 'Close and next');
    const pics = alarmPictures(a, playable(a).length ? archiveButton(a) : null);
    const d = h('ak-dialog', { label: a.name, class: `wide al-dialog${pics ? ' with-cams' : ''}` }, pics?.el, hitPic, facts, close, onward);
    function paintOne() {
      a = byId(id) || a;
      fill(facts, ...[
        factOf('Camera', a.source),
        factOf('Watch', x.name || 'An area'),
        factOf('Seen', x.use === 'count' ? `${x.count} in the area` : x.kindName),
        factOf('Time', when(a.time)),
        x.use === 'count' ? [] : factOf('How sure', `${Math.round(x.sure * 100)} %`),
        factOf('State', a.state.name),
      ].flat());
      close.disabled = onward.disabled = a.state.level !== 1;
    }
    paintOne();
    standDialog(d, pics);
    return true;
  }

  /** `from`: the dialog that moves on to this alarm; taken down meanwhile, nothing is opened. Answers true once it is shown. */
  async function openAlarm(id, from = null) {
    const turnOf = ++asked;
    if (isAlertId(id)) return (!from || dialog === from) && openAlert(id); // ours: the service is not asked
    let a;
    try { a = await get(`alarms/${encodeURIComponent(id)}`); } catch (e) { if (!dead) toast(e.message, { kind: 'bad' }); return; }
    if (dead || turnOf !== asked || (from && dialog !== from)) return;
    shutDialog();
    const facts = h('dl', { class: 'al-facts' });
    const history = h('div', { class: 'al-history' });
    const note = h('ak-field', { label: 'Comment', rows: '3', maxlength: '1000' });
    const error = h('p', { class: 'form-error', hidden: true, role: 'alert' });
    const far = h('p', { class: 'form-busy', hidden: true, role: 'status' });
    const button = (label, run, cls = '') => { const b = h('button', { slot: 'foot', class: `pill${cls}`, type: 'button' }, label); b.addEventListener('click', () => doing(b, run)); return b; };
    const ack = button('Acknowledge', () => send([a], 'acknowledge', { comment: typed() }));
    const hold = button('Put on hold', () => send([a], 'hold', { comment: typed() }));
    const closeHere = async () => { const done = await closeAsk([a], { comment: note.value.trim() }); if (done) note.value = ''; return done; };
    const end = button('Close…', async () => { await closeHere(); });
    // The same close, then the next New alarm below this one in the list as it is filtered and searched now.
    const onward = button('Close and next…', async () => {
      const turnOf = asked;
      if (!await closeHere() || dead || dialog !== d || turnOf !== asked) return;
      const next = nextNew(a);
      if (next) return await openAlarm(next.id, d) ? 'gone' : undefined; // not read: this one stays, as it is now
      noFurther();
      return 'gone';
    });
    const mine = button('Assign to me', () => send([a], 'assign', { comment: typed() }));
    const say = button('Comment', () => send([a], 'comment', { comment: typed() }), ' primary');
    const inline = (label, run) => { const b = h('button', { class: 'pill tiny', type: 'button' }, label); b.addEventListener('click', () => run(b)); return b; };
    const other = inline('Assign to…', (b) => doing(b, async () => { if (await assignAsk([a], typed())) note.value = ''; }));
    const level = inline('Change…', (b) => { const r = b.getBoundingClientRect(); menuAt(r.left, r.bottom, priorityItems([a], (p) => doing(b, () => send([a], 'priority', { priority: p.id, comment: typed() }))), 'Priority'); });
    const typed = () => note.value.trim() || null;
    const toArchive = archiveButton(a, () => working);
    const pics = alarmPictures(a, Number.isFinite(Date.parse(a.time)) && playable(a).length ? toArchive : null);
    const d = h('ak-dialog', { label: a.name || 'Alarm', class: `wide al-dialog${pics ? ' with-cams' : ''}` }, pics?.el, facts, h('div', { class: 'cap' }, 'History'), history, note, far, error, ack, hold, end, onward, mine, say);
    let working = false;
    async function doing(b, run) {
      if (working) return;
      working = true;
      error.hidden = true;
      const all = [ack, hold, end, onward, mine, say, other, level, toArchive];
      for (const x of all) x.disabled = true;
      b.classList.add('busy');
      d.toggleAttribute('fixed', true);
      try {
        if (await run() === 'gone') return; // the dialog was left
        if (b !== end && b !== onward && b !== other) note.value = '';
        a = await get(`alarms/${encodeURIComponent(a.id)}`);
        if (!dead) paintOne();
      } catch (e) {
        error.textContent = e.message;
        error.hidden = false;
      } finally {
        working = false;
        b.classList.remove('busy');
        d.toggleAttribute('fixed', false);
        paintButtons();
        if (!dead && dialog === d) keepFocus(b.disabled ? mine : b, b.disabled && mine.disabled ? d : null);
      }
    }
    const cams = () => { const known = cameras(); return a.cameras.filter((c) => known.has(c)).map((c) => known.get(c).name); };
    const fact = factOf;
    function paintButtons() {
      ack.disabled = !fits('acknowledge', a);
      hold.disabled = !fits('hold', a);
      end.disabled = onward.disabled = !fits('close', a);
      mine.disabled = other.disabled = level.disabled = !fits('assign', a);
      toArchive.disabled = false;
      say.disabled = !note.value.trim();
    }
    function paintOne() {
      fill(facts, ...[
        fact('Number', String(a.localId ?? '')),
        fact('Message', a.message),
        a.description ? fact('Instructions', a.description) : [],
        fact('Source', a.source),
        fact('Time', when(a.time)),
        fact('Priority', a.priority?.name, `al-pri ${PRIORITY[a.priority?.level] || 'low'}`, priorities.length ? level : null),
        fact('State', a.state?.name),
        fact('Assigned to', person(a.assignedTo), '', other),
        pics ? [] : fact('Cameras', cams().join(', ')), // the pictures name them
      ].flat());
      fill(history, ...(a.history?.length ? a.history.map((x) => h('div', { class: 'al-step' },
        h('div', { class: 'al-when' }, h('span', {}, when(x.time)), x.by ? h('span', { class: 'sec' }, person(x.by)) : null),
        x.changes?.length ? h('div', {}, x.changes.join(', ')) : null,
        x.comment ? h('div', { class: 'al-comment' }, x.comment) : null)) : [h('p', { class: 'sec' }, a.historyError || 'No history')]));
      paintButtons();
    }
    note.addEventListener('input', () => { say.disabled = working || !note.value.trim(); });
    paintOne();
    standDialog(d, pics, () => working);
    return true;
  }

  /**
   * The cameras of an alarm inside its dialog (those the user may see, four at most): Live, or the recordings from the
   * moment of the alarm (owner's decision). They are the dialog's own players: the grid of the Viewing mode is not touched.
   */
  function alarmPictures(a, toArchive) {
    const known = cameras();
    const list = (a.cameras || []).filter((id) => known.has(id)).map((id) => known.get(id)).slice(0, 4);
    if (!list.length) return null;
    const from = Date.parse(a.time);
    const mayPlay = Number.isFinite(from) && list.some((c) => c.playback !== false);
    const seg = h('ak-seg', { value: 'live', label: 'Live or at the alarm' }, h('option', { value: 'live' }, 'Live'), mayPlay ? h('option', { value: 'archive' }, 'At the alarm') : null);
    const playIcon = (on) => ic(on ? 'pause' : 'play');
    const playBtn = h('button', { class: 'pill icon', type: 'button', 'aria-label': 'Pause', prop: { innerHTML: playIcon(true) } });
    const again = h('button', { class: 'pill', type: 'button' }, 'From the alarm');
    const clock = h('span', { class: 'al-clock' });
    const tools = h('div', { class: 'al-play', hidden: true }, playBtn, again, clock);
    const grid = h('div', { class: `al-cams n${list.length}` });
    const scrub = h('div', { class: 'al-scrub', hidden: true });
    const el = h('div', { class: 'al-pics' }, grid, scrub, h('div', { class: 'al-picbar' }, seg, tools, toArchive));
    let lives = [];
    let session = null;
    let strip = null; // the short timeline round the alarm, while its recordings play
    let timer = 0;
    let playing = true;
    let meant = from; // where the clock is meant to be: the alarm, a place chosen on the timeline, or what was played on to from there
    let ended = false; // the dialog is gone: an answer to the question that comes after it opens nothing
    const here = () => !ended && !dead && el.isConnected;
    const stopAll = () => {
      for (const v of lives) v.destroy();
      lives = [];
      session?.close();
      session = null;
      strip?.destroy();
      strip = null;
      scrub.hidden = true;
      scrub.replaceChildren();
      clearInterval(timer);
    };
    const live = () => {
      stopAll();
      tools.hidden = true;
      // A camera the user may not watch live says so, as a cell of the grid does: no picture is asked for.
      const shown = list.map((c) => (c.live === false ? null : liveView({ cameraId: c.id, name: c.name, size: 'tile', open: false })));
      lives = shown.filter(Boolean);
      fill(grid, ...shown.map((v, i) => h('div', { class: 'al-cell' }, v ? v.el : h('div', { class: 'vw-empty' }, h('strong', {}, list[i].name), NO_LIVE))));
      for (const v of lives) { v.sharpen(1, client.fit === 'fill'); v.start(); }
    };
    let why = null; // the reason given in this dialog, when one is asked (reasons.js): asked once
    // The service refused the recordings for want of a reason (asked since the dialog was opened): Live, and the question.
    const owed = (text) => {
      if (!session) return;
      why = null;
      seg.value = 'live';
      grid.className = `al-cams n${list.length}`;
      live();
      askReason({ refused: true }).then((given) => {
        if (!here()) return;
        // No question came: the session says no reason is asked now, so the service's sentence is said (as the Viewing mode does).
        if (given === '') { toast(text || 'Give a reason for opening the recordings first.', { kind: 'bad' }); return; }
        if (!given) return;
        why = given; seg.value = 'archive'; recorded();
      });
    };
    const recorded = () => {
      stopAll();
      tools.hidden = false;
      const played = list.filter((c) => c.playback !== false);
      session = archiveSession({ cameras: played.map((c) => ({ id: c.id, name: c.name })), time: from, play: 1, reason: why || '', onEnd: (text, state) => { if (state === 'reason') setTimeout(() => owed(text)); } });
      playing = true;
      fill(grid, ...played.map((c, i) => h('div', { class: 'al-cell' }, session.cells[i].el)));
      grid.className = `al-cams n${played.length}`;
      const s = session;
      // Where no camera recorded, the service takes the clock on to the next recording, days later perhaps: a step nobody asked for
      // goes back and stands, and a picture more than a minute from the clock is covered.
      const none = played.map((c) => h('div', { class: 'vw-empty' }, h('strong', {}, c.name), 'No recording of this moment'));
      meant = from;
      let tickAt = performance.now();
      strip = momentTimeline({ moment: from, cameras: played, now: () => s.now(), seek: (to, exact) => { meant = to; s.seek(to, exact); } });
      scrub.replaceChildren(strip.el);
      scrub.hidden = false;
      const paint = () => {
        if (!session) return;
        const at = performance.now();
        if (Math.abs(s.now() - meant) > MOMENT + at - tickAt) { s.seek(meant, true); s.pause(); } else meant = s.now();
        tickAt = at;
        s.cells.forEach((cell, i) => {
          if (cell.shownAt && Math.abs(cell.shownAt - s.now()) > MOMENT) { if (!none[i].isConnected) grid.children[i]?.append(none[i]); } else none[i].remove();
        });
        const on = !!session.clock.playing;
        if (on !== playing) { playing = on; playBtn.innerHTML = playIcon(on); playBtn.setAttribute('aria-label', on ? 'Pause' : 'Play'); }
        const text = when(session.now(), 'stamp');
        if (clock.textContent !== text) clock.textContent = text;
      };
      timer = setInterval(paint, 250);
      paint();
    };
    playBtn.addEventListener('click', () => { if (!session) return; if (session.clock.playing) session.pause(); else session.play(1); });
    again.addEventListener('click', () => { if (!session) return; strip?.home(); meant = from; session.seek(from, true); session.play(1); });
    seg.addEventListener('change', (e) => { if (e.target !== seg) return; grid.className = `al-cams n${list.length}`; if (e.detail !== 'archive') { live(); return; }
      if (why !== null) { recorded(); return; }
      askReason().then((given) => { if (!here()) return; if (given === null) { seg.value = 'live'; return; } why = given; if (seg.value === 'archive') recorded(); });
    });
    // The settings of this browser for the cells of the Viewing mode (client.js), as classes: no player is touched.
    const dress = () => {
      el.classList.toggle('dots', client.dots); el.classList.toggle('fills', client.fit === 'fill'); el.classList.toggle('name-hover', client.name === 'hover');
      for (const v of lives) v.sharpen(1, client.fit === 'fill'); // a filled picture needs more pixels, and asks for them
    };
    const undress = onClient(dress);
    dress();
    live();
    return { el, destroy() { ended = true; undress(); stopAll(); } };
  }

  // ---------- what changed

  const snapshot = () => ({ open: [...open.values()], loaded: !!cursor, readAt, trouble, cut: cutOpen });
  const announce = () => { if (!watchers.size) return; const s = snapshot(); for (const fn of [...watchers]) fn(s); };

  function count() {
    onDenied(denied && !alertRows().length); // the finds of an object watch are listed here too
    let n = 0;
    let newest = null;
    let top = null;
    for (const a of [...open.values(), ...alertRows()]) {
      if (a.state.level !== 1) continue;
      n++;
      if (!newest || newer(a, newest) > 0) newest = a;
      const level = a.priority?.level;
      if (PRIORITY[level] && (!top || level < top.priority.level)) top = a;
    }
    onCount({ count: n, more: cutOpen, newest, top: top ? { level: PRIORITY[top.priority.level], name: top.priority.name || '' } : null });
  }

  /** Takes changed alarms in: open ones are kept, closed ones go (and join the closed list while it is shown). Answers the new ones. */
  function takeIn(alarms) {
    if (given && alarms.length) { const now = new Map(alarms.map((a) => [a.id, a])); given.alarms = given.alarms.map((a) => now.get(a.id) || a); }
    if (alarms.length) onChanged(alarms);
    const fresh = [];
    for (const a of alarms) {
      const known = open.has(a.id) || closed?.some((c) => c.id === a.id);
      if (a.state.level >= 11) {
        open.delete(a.id);
        if (closed && !closed.some((c) => c.id === a.id)) closed.push(a);
      } else {
        if (closed) closed = closed.filter((c) => c.id !== a.id);
        open.set(a.id, a);
      }
      if (!known && !first && a.state.level === 1 && Date.parse(a.time) >= since - 60000) fresh.push(a);
    }
    return fresh;
  }

  function tell(fresh) {
    if (!fresh.length) return;
    if (client.sound) chimeFor(fresh.map((a) => a.id));
    fresh = fresh.filter((a) => !quiet(a)); // one with a tile on the alarm view that shows is said by the wall
    if (!fresh.length) return;
    const one = fresh.length === 1 ? fresh[0] : null;
    const go = () => (one ? openAlarm(one.id) : onPanel());
    alarmToast(one ? `New alarm: ${one.name} – ${one.source || 'unknown source'}` : `${fresh.length} new alarms`, one ? 'Open' : 'Show', go, told);
  }

  async function readAll() {
    try {
      const r = await get('alarms?state=open');
      if (dead) return;
      open.clear();
      for (const a of r.alarms) open.set(a.id, a);
      cutOpen = !!r.more;
      cursor = r.cursor;
      priorities = r.priorities || [];
      error = '';
      trouble = '';
      denied = false;
      readAt = Date.now();
    } catch (e) { error = trouble = e.message; denied = e.status === 403; }
  }

  async function readChanges(now = false) {
    if (dead || (!now && document.hidden)) return;
    if (!cursor) { await readAll(); first = false; since = Date.now(); count(); paint(); announce(); return; }
    const turnOf = ++begun;
    let news = [];
    try {
      const r = await get(`alarms/changes?since=${encodeURIComponent(cursor)}`);
      // An answer overtaken by that of a later reading is older than what is shown: the later one had all of it.
      if (dead || turnOf < answered) return;
      answered = turnOf;
      const before = cursor;
      if (r.cursor) cursor = r.cursor;
      error = '';
      const fresh = takeIn(r.alarms);
      // A reading that was full may have passed changes over: the open list is read again and taken in the same way (a new alarm
      // of the window passed over gets its toast, with the others in one), what left it is closed or gone, and the cursor goes on
      // from the later of the two. When that reading fails, the changes are asked again from where they were.
      if (r.more) {
        const went = cursor;
        let all;
        try { all = await get('alarms?state=open'); } catch (e) { cursor = before; throw e; }
        if (dead) return;
        const still = new Set(all.alarms.map((a) => a.id));
        const left = [...open.keys()].filter((id) => !still.has(id));
        for (const id of left) open.delete(id);
        for (const a of takeIn(all.alarms)) if (!fresh.some((f) => f.id === a.id)) fresh.push(a);
        cutOpen = !!all.more;
        if (all.priorities?.length) priorities = all.priorities;
        if (all.cursor) cursor = all.cursor;
        if (went && (!cursor || cursor < went)) cursor = went;
        if (left.length && filter === 'closed') { // the closed list learns them as they are now, without a reading shown in between
          const c = await get('alarms?state=closed').catch(() => null);
          if (c && filter === 'closed' && !dead) { closed = c.alarms; cutClosed = !!c.more; }
        }
      }
      trouble = '';
      readAt = Date.now();
      news = fresh;
    } catch (e) {
      // A limit of the service or a Milestone that does not answer: asked again with the next turn.
      const passing = e.status === 429 || e.status === 503;
      if (!passing) error = e.message;
      // One turn that was passed over is no news; an alarm view says so once what it shows is getting old.
      if (!passing || Date.now() - readAt > 20000) trouble = e.message;
    }
    count();
    paint();
    announce();
    tell(news); // after the watchers: an alarm view has placed its tiles by now
  }

  async function turn() {
    clearTimeout(timer);
    if (dead) return;
    await readChanges();
    // The closed ones could not be read: asked for again as long as they are wanted.
    if (!dead && !document.hidden && filter === 'closed' && closed === null && !readingClosed) await readClosed();
    // Alarms Milestone does not give this user (no permission, no Alarm Manager) are asked for once a minute only.
    if (!dead) timer = setTimeout(turn, error && !cursor ? 60000 : EVERY);
  }
  const onVisible = () => { if (!document.hidden) turn(); };
  document.addEventListener('visibilitychange', onVisible);
  const unalert = onObjectAlerts(() => { count(); paint(); });
  turn();

  return {
    el,
    open: openAlarm,
    give,
    focus: () => search.querySelector('input')?.focus(),
    focusList() { const r = list.querySelector('.al-row[tabindex="0"]') || list.querySelector('.al-row'); if (r) { r.tabIndex = 0; r.focus(); } else list.focus(); },
    shown(on) { inSight = on; if (on) paint(); },
    watch(fn) { watchers.add(fn); fn(snapshot()); return () => watchers.delete(fn); },
    act: (a, action, extra = {}) => send([a], action, extra),
    clear: (a) => closeAsk([a]),
    assign: (a) => assignAsk([a]).catch((e) => toast(e.message, { kind: 'bad' })),
    priorityMenu: (a) => priorityItems([a], (p) => act_([a], 'priority', { priority: p.id })),
    playable,
    toArchive: (a) => { const ids = playable(a); if (ids.length) onArchive(ids, Date.parse(a.time)); },
    get inSight() { return inSight; },
    destroy() {
      dead = true;
      unalert();
      watchers.clear();
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', onVisible);
      shutDialog();
      for (const leave of told) leave();
      el.remove();
    },
  };
}
