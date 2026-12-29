// XRules, the two panels below the canvas: the events that come in (nothing of them is kept by the service) and the
// runs of the rules as the log of the service has them.
import { h, fill, when, matches, plural, dated, icon, toast } from './util.js';
import { get, del } from './api.js';
import { formDialog, confirmDialog } from './ui.js';
import { facts, pair } from './sheet.js';
import { thingsOf, names as linkNames } from './fields.js';
import { events, titleOf } from './xnode.js';
import { runFailed, lower } from './xwords.js';

const KEPT = 500; // events held in the page
const KINDS = { cameras: 'Camera', microphones: 'Microphone', speakers: 'Speaker', metadata: 'Metadata', inputEvents: 'Input', outputs: 'Output', hardware: 'Hardware', recordingServers: 'Recording server', userDefinedEvents: 'User-defined event', genericEvents: 'Generic event', analyticsEvents: 'Analytics event' };

/** `use({ group, event, label, source: { type, id } })` puts an incoming event into a rule. */
export function feedPanel({ use }) {
  let rows = []; // newest first
  let held = []; // what came while paused, newest first
  let pending = []; // to be drawn
  let paused = false;
  let leftOut = 0;
  let full = false;
  let term = '';
  let gone = false;
  let catalogue = new Map();
  const asked = new Set(); // kinds of sources whose list was read
  let timer = 0;

  const list = h('div', { class: 'xr-list', role: 'log', 'aria-live': 'off', 'aria-label': 'Events coming in' });
  const note = h('p', { class: 'xr-note', role: 'status', hidden: true });
  const search = h('ak-field', { type: 'search', placeholder: 'Filter…', 'aria-label': 'Filter events by name and source', class: 'xr-filter' });
  const pause = h('button', { class: 'pill tiny icon', type: 'button', onclick: () => { paused = !paused; if (!paused) { rows = [...held, ...rows].slice(0, KEPT); held = []; draw(); } paint(); } });
  const clear = h('button', { class: 'pill tiny icon', type: 'button', title: 'Clear', 'aria-label': 'Clear', onclick: () => { rows = []; held = []; pending = []; leftOut = 0; draw(); paint(); } }, icon('trash'));
  let shownPaused = null; // what the button of Pause shows: an icon is written only when it changes
  search.addEventListener('input', () => { term = String(search.value || ''); draw(); });
  const el = h('section', { class: 'xr-box' }, h('div', { class: 'xr-head' }, h('span', { class: 'cap' }, 'Events coming in'), search, pause, clear), note, list);

  // A request that arrived at a node is no event of Milestone: its source is the node's name.
  const isHook = (r) => r.sourceKind === 'hook';
  const eventName = (r) => (isHook(r) ? 'HTTP request' : catalogue.get(lower(r.event))?.name || 'Unknown event');
  const sourceName = (r) => (isHook(r) ? r.sourceId : linkNames.get(lower(r.sourceId)) || 'unknown');
  const sourceWords = (r) => `${isHook(r) ? 'Node' : KINDS[r.sourceKind] || 'Source'} ${sourceName(r) === 'unknown' ? 'unknown' : `“${sourceName(r)}”`}`;
  const shows = (r) => !term || matches(`${eventName(r)} ${sourceName(r)} ${KINDS[r.sourceKind] || ''}`, term);

  const line = (r) => h('button', { class: 'xr-row xr-run', type: 'button', onclick: () => details(r) },
    h('span', { class: 'xr-at' }, when(r.time, 'time')),
    h('span', { class: 'xr-what', title: eventName(r) }, eventName(r)),
    h('span', { class: 'sec xr-from', title: sourceWords(r) }, sourceWords(r)));

  /** All the page knows of one event, the one that was pressed however the list goes on. */
  async function details(r) {
    const hook = isHook(r);
    const id = { cls: 'sec xr-id' };
    const body = facts(pair('Time', when(r.time)), pair('Event', eventName(r)), pair('Source', sourceName(r)), pair('Kind', hook ? 'Node' : KINDS[r.sourceKind] || r.sourceKind),
      r.leftOut ? pair('Left out before it', String(r.leftOut)) : null,
      hook ? null : [pair('Event id', r.event, id), pair('Source id', r.sourceId, id)]);
    // A request at a node is no event a rule could start at.
    const said = await formDialog({ title: eventName(r), body: [body], enter: false, cancel: hook ? null : 'Close', primary: { label: hook ? 'Close' : 'Use in a rule', run: () => {} } });
    if (said === 'saved' && !hook && !gone) take(r);
  }

  /** The group of an event is in the list of the events: that is read first. */
  async function take(r) {
    const all = catalogue.size ? catalogue : await events().names().catch(() => catalogue);
    if (gone) return;
    const known = all.get(lower(r.event));
    use({ group: known?.group || '', event: lower(r.event), label: known?.name || '', source: { type: r.sourceKind, id: lower(r.sourceId) } });
  }

  function paint() {
    if (shownPaused !== paused) {
      shownPaused = paused;
      const word = paused ? 'Resume' : 'Pause';
      pause.title = word;
      pause.setAttribute('aria-label', word);
      pause.classList.toggle('primary', paused); // stays marked while the list is held
      fill(pause, icon(paused ? 'play' : 'pause'));
    }
    const words = [full ? 'The service follows too many pages at once, so no events show here.' : null,
      paused ? `Paused. ${plural(held.length, 'event')} came meanwhile.` : null,
      leftOut ? `${plural(leftOut, 'event')} left out, too many came at once.` : null].filter(Boolean).join(' ');
    note.textContent = words;
    note.hidden = !words;
  }

  function draw() {
    pending = [];
    fill(list, rows.filter(shows).map(line));
    if (!list.childElementCount) fill(list, h('p', { class: 'sec xr-none' }, rows.length ? 'Nothing matches.' : 'No events yet.'));
  }

  /** New rows at the top, without moving what is being read further down. */
  function flush() {
    timer = 0;
    if (gone || !pending.length) return;
    const add = pending.filter(shows).map(line);
    pending = [];
    if (add.length) {
      list.querySelector('.xr-none')?.remove();
      const before = list.scrollHeight;
      const at = list.scrollTop;
      list.prepend(...add);
      if (at > 0) list.scrollTop = at + (list.scrollHeight - before);
      while (list.childElementCount > KEPT) list.lastElementChild.remove();
    }
    paint();
  }

  function learnSource(r) {
    if (linkNames.has(lower(r.sourceId)) || asked.has(r.sourceKind) || !KINDS[r.sourceKind]) return;
    asked.add(r.sourceKind);
    thingsOf(r.sourceKind).then(() => { if (!gone) draw(); }, () => {});
  }

  events().names().then((all) => { if (gone) return; catalogue = all; draw(); }, () => {});
  draw();
  paint();

  return {
    el,
    add(r) {
      full = false;
      leftOut += r.leftOut || 0;
      learnSource(r);
      if (paused) { held.unshift(r); if (held.length > KEPT) held.length = KEPT; paint(); return; }
      rows.unshift(r);
      if (rows.length > KEPT) rows.length = KEPT;
      pending.unshift(r);
      if (!timer) timer = setTimeout(flush, 250);
    },
    feedFull() { full = true; paint(); },
    stop() { gone = true; clearTimeout(timer); },
  };
}

/**
 * The runs of the rules. `rule()` is the rule that is open (`{id}` or null), `rules()` all of them, `show(row)` lights
 * a run of the open rule, `open(row)` opens its rule first. `told(rows)` hears what was read, `emptied()` that the log
 * was cleared, here or elsewhere.
 */
export function runsPanel({ rule, rules, show, open, told, emptied }) {
  let rows = []; // newest first
  let only = false;
  let opened = null; // id of the row that shows its details
  let more = false;
  let error = '';
  let asked = 0;
  let gone = false;
  let shownOf = ''; // the rule whose runs the rows are, '' for all

  const list = h('div', { class: 'xr-list' });
  const chip = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': 'false', onclick: () => { only = !only; chip.setAttribute('aria-pressed', String(only)); load(); } }, 'Only this rule');
  const wipe = h('button', { class: 'pill tiny icon', type: 'button', title: 'Clear the run log…', 'aria-label': 'Clear the run log…', disabled: true, onclick: () => clearLog() }, icon('trash'));
  const el = h('section', { class: 'xr-box' }, h('div', { class: 'xr-head' }, h('span', { class: 'cap' }, 'Rule runs'), h('span', { class: 'grow' }), chip, wipe), list);

  const nodeName = (r, id) => { const n = rules().find((x) => x.id === r.rule)?.nodes.find((x) => x.id === id); return n ? titleOf(n) : 'A node that is gone'; };
  const filtered = () => (only ? rule()?.id || '' : '');

  function details(r) {
    const d = r.detail || {};
    const mine = rule()?.id === r.rule;
    const there = rules().some((x) => x.id === r.rule);
    return h('div', { class: 'xr-detail' },
      (d.values || []).map((v) => h('p', { class: 'sec' }, v)),
      (d.stops || []).map((s) => h('p', { class: 'sec' }, `${nodeName(r, s.node)}: ${dated(s.said)}`)),
      (d.actions || []).map((a) => h('p', { class: a.ok ? '' : 'bad' }, `${nodeName(r, a.node)}: ${dated(a.said) || (a.ok ? 'Done' : 'Failed')}`)),
      !(d.values || []).length && !(d.stops || []).length && !(d.actions || []).length ? h('p', { class: 'sec' }, 'Nothing more was kept of this run.') : null,
      mine ? null : there ? h('button', { class: 'pill tiny', type: 'button', onclick: () => open(r) }, 'Open this rule') : h('p', { class: 'sec' }, 'This rule is gone.'));
  }

  function line(r) {
    const open_ = opened === r.id;
    const head = h('button', { class: 'xr-row xr-run', type: 'button', 'aria-expanded': String(open_), 'aria-current': open_ && rule()?.id === r.rule ? 'true' : null, dataset: { id: r.id }, onclick: () => {
      opened = open_ ? null : r.id;
      paint();
      list.querySelector(`[data-id="${r.id}"]`)?.focus();
      if (!open_ && rule()?.id === r.rule) show(r);
      else if (open_) show(null);
    } },
    h('span', { class: 'xr-at' }, when(r.time, new Date(r.time).toDateString() === new Date().toDateString() ? 'time' : 'stamp')),
    h('span', { class: 'xr-what', title: r.name }, r.name),
    h('span', { class: `xr-out-said${runFailed(r) ? ' bad' : ' sec'}`, title: r.outcome }, dated(r.outcome)),
    r.test ? h('span', { class: 'badge' }, 'test') : null);
    return [head, open_ ? details(r) : null];
  }

  /** The log was emptied: what was read before that does not come back. */
  function cleared() {
    asked += 1;
    rows = [];
    opened = null;
    more = false;
    error = '';
    paint();
    emptied();
  }

  async function clearLog() {
    await confirmDialog('The runs of all rules are deleted for everybody and cannot be brought back.', { title: 'Clear the run log?', ok: 'Clear', danger: true, run: async () => {
      await del('xrules/log');
      if (gone) return;
      cleared();
      toast('Cleared the run log', { kind: 'ok' });
    } });
  }

  function paint() {
    // With "Only this rule" others may have runs though this list is empty.
    wipe.disabled = !rows.length && !only;
    const top = list.scrollTop;
    fill(list, error ? h('p', { class: 'bad xr-none' }, error) : null,
      rows.map(line),
      more ? h('button', { class: 'pill tiny xr-older', type: 'button', onclick: older }, 'Show older') : null,
      !rows.length && !error ? h('p', { class: 'sec xr-none' }, 'No runs yet.') : null);
    list.scrollTop = top;
  }

  const read = (before) => get(`xrules/log?take=100${filtered() ? `&rule=${encodeURIComponent(filtered())}` : ''}${before ? `&before=${before}` : ''}`);

  /** Newest first, one of each: a row may come by the socket and by the log, in either order. */
  const merged = (a, b) => [...new Map([...a, ...b].map((r) => [r.id, r])).values()].sort((x, y) => y.id - x.id);

  async function load() {
    const mine = ++asked;
    // "Only this rule" without a stored rule: nothing, not everything.
    if (only && !rule()) { rows = []; more = false; error = ''; paint(); return; }
    const of = filtered();
    if (of !== shownOf) { rows = []; shownOf = of; }
    try {
      const r = await read();
      if (gone || mine !== asked) return;
      const read_ = r.rows || [];
      const newest = read_[0]?.id || 0;
      // What came by the socket while this was read stays.
      rows = merged(rows.filter((x) => x.id > newest), read_);
      more = read_.length >= 100;
      error = '';
      told(rows);
    } catch (e) {
      if (gone || mine !== asked) return;
      error = e.message;
    }
    paint();
  }

  async function older() {
    const mine = ++asked;
    try {
      const r = await read(rows[rows.length - 1]?.id);
      if (gone || mine !== asked) return;
      rows = rows.concat(r.rows || []);
      more = (r.rows || []).length >= 100;
      error = '';
    } catch (e) {
      if (gone || mine !== asked) return;
      error = e.message;
    }
    paint();
  }

  return {
    el,
    load,
    paint,
    /** The open rule changed: a list of "only this rule" is read anew, the details follow. */
    ruleChanged() { if (only) load(); else paint(); },
    add(r) {
      if (only && r.rule !== rule()?.id) return;
      if (rows.some((x) => x.id === r.id)) return;
      rows = merged([r], rows);
      if (rows.length > 500) { rows.length = 500; more = true; }
      // A row that arrives does not move what is being read.
      const at = list.scrollTop;
      const before = list.scrollHeight;
      const focused = list.contains(document.activeElement) ? document.activeElement.dataset.id : null;
      paint();
      if (at > 0) list.scrollTop = at + (list.scrollHeight - before);
      if (focused) list.querySelector(`[data-id="${focused}"]`)?.focus({ preventScroll: true });
    },
    close() { if (opened !== null) { opened = null; paint(); } },
    cleared,
    stop() { gone = true; },
  };
}
