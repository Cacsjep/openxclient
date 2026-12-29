// XRules, the log below the canvas: a table like those of the other logs, newest first, of the events that come in
// (nothing of them is kept by the service) and the runs of the rules as the log of the service has them. A run says what
// started it (`detail.cause`, xengine.rs); where the event that did is listed, pointing at either marks both.
import { h, fill, when, matches, plural, dated, icon, toast } from './util.js';
import { get, del } from './api.js';
import { confirmDialog, chip, tableComfort, recordDialog } from './ui.js';
import { thingsOf, names as linkNames, kindIcon } from './fields.js';
import { events as catalogueOf, titleOf } from './xnode.js';
import { ICONS } from './xcanvas.js';
import { runFailed, lower } from './xwords.js';

const KEPT = 500; // events held in the page, and runs that came in (what "Show older" read is on top)
const KINDS = { cameras: 'Camera', microphones: 'Microphone', speakers: 'Speaker', metadata: 'Metadata', inputEvents: 'Input', outputs: 'Output', hardware: 'Hardware', recordingServers: 'Recording server', userDefinedEvents: 'User-defined event', genericEvents: 'Generic event', analyticsEvents: 'Analytics event' };
const BY_NODE = { hook: 'HTTP request', button: 'Button', point: 'Data point', mqtt: 'MQTT message', metadata: 'Metadata' };
// What arrives at a node itself, by the kind of the node.
const AT_NODE = { hook: 'HTTP request', mqtt: 'MQTT message' };

/**
 * `use({ group, event, label, source: { type, id } })` puts an incoming event into a rule. `onRulePage()` is whether a
 * rule is open, `rule()` the open rule as stored (`{id}` or null), `rules()` all of them, `open(row)` shows a run on the
 * canvas of its rule, which is opened first where it is another. `told(rows)` hears the runs that were read, `emptied()`
 * that the run log was cleared, here or elsewhere.
 */
export function logPanel({ use, onRulePage, rule, rules, open, told, emptied }) {
  let events = []; // newest first
  let held = []; // events that came while not following, newest first
  let runs = []; // newest first
  let paused = false;
  let mark = 0; // while paused, the newest run that shows
  let newest = 0; // the highest id a run has had
  let leftOut = 0;
  let full = false;
  let term = '';
  let chosen = 'all'; // 'all', 'events' or 'runs'
  let only = false;
  let shown = null; // id of the run the canvas shows
  let kin = null; // the event whose rows are marked: that of the row pointed at or chosen
  let down = false; // the pointer is held on the table: it is not drawn anew, so that the press lands
  let more = false;
  let error = '';
  let saidError = '';
  let asked = 0;
  let gone = false;
  let timer = 0;
  let count = 0; // numbers the events: the table knows its rows by these
  let further = 0; // runs read with "Show older": they are not pushed out by new ones
  let shownOf = ''; // the rule whose runs `runs` are, '' for all
  let shownSign = '';
  let catalogue = new Map();
  const asks = new Set(); // kinds of sources whose list was read

  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Events and rule runs', selectable: true, class: 'mslog' });
  const comfort = tableComfort(table, { hidden: 'oxc.xrules.log.hidden', widths: 'oxc.xrules.log.widths', fixed: ['time', 'canvas'] });
  const cell = (text, tip = text, cls = '') => h('span', { class: cls, 'data-tip': tip && (tip !== text || text.length > 40) ? tip : null }, text);
  comfort.show([
    { key: 'time', label: 'Time', width: '170px' },
    { key: 'kind', label: 'Kind', width: '64px', narrow: 64, render: (x) => h('span', { class: `lvl ${x.tone}`, role: 'img', 'aria-label': x.kind, 'data-tip': x.kind }, icon(x.icon)) },
    { key: 'what', label: 'What', width: '220px', render: (x) => h('span', { 'data-tip': x.what.length > 30 ? x.what : null }, x.what, x.test ? [' ', h('span', { class: 'badge' }, 'test')] : null) },
    { key: 'source', label: 'Source / started by', width: '240px', render: (x) => cell(x.source, x.sourceTip) },
    { key: 'outcome', label: 'Outcome', render: (x) => cell(x.outcome, x.outcome, x.bad ? 'bad' : '') },
    { key: 'canvas', label: 'Canvas', width: '90px', narrow: 90, render: (x) => (x.there ? h('button', { class: 'link', type: 'button', 'data-tip': 'Show this run on the canvas', 'aria-label': `Show the run of ${x.what} at ${x.time} on the canvas`, onclick: () => open(x.run) }, 'Show') : h('span', {})) },
  ]);

  const search = h('ak-field', { type: 'search', placeholder: 'Search…', class: 'xr-find', oninput: (e) => { term = e.currentTarget.value; draw(); } });
  const seg = h('ak-seg', { value: chosen, label: 'What the log shows' }, h('option', { value: 'all' }, 'All'), h('option', { value: 'events' }, 'Events'), h('option', { value: 'runs' }, 'Runs'));
  seg.addEventListener('change', (e) => { if (e.target === seg) { chosen = e.detail; draw(); } });
  const onlyChip = chip('Only this rule', false, (on) => { only = on; load(); draw(); });
  const follow = chip('Follow', true, (on) => {
    paused = !on;
    if (paused) mark = newest;
    else { events = [...held, ...events].slice(0, KEPT); held = []; }
    draw();
  });
  const wipe = h('button', { class: 'pill icon', type: 'button', onclick: () => clear() }, icon('trash'));
  // Icons alone at the right end (owner's choice for this bar): the shared button of the columns keeps its work.
  comfort.button.classList.add('icon');
  comfort.button.dataset.tip = 'Columns';
  comfort.button.setAttribute('aria-label', 'Columns');
  fill(comfort.button, icon('tune'));
  const olderButton = h('button', { class: 'pill', type: 'button', hidden: true, onclick: () => older() }, 'Show older');
  const failed = h('div', {});
  const note = h('p', { class: 'xr-note', role: 'status', hidden: true });
  const el = h('section', { class: 'xr-bottom' }, h('div', { class: 'bar' }, search, seg, onlyChip, follow, olderButton, h('span', { class: 'bar-gap' }), wipe, comfort.button), failed, note, table);

  // What arrived at a node is no event of Milestone: its source is the node's name.
  const atNode = (e) => Object.hasOwn(AT_NODE, e.sourceKind);
  const eventName = (e) => (atNode(e) ? AT_NODE[e.sourceKind] : catalogue.get(lower(e.event))?.name || 'Unknown event');
  const sourceName = (e) => (atNode(e) ? e.sourceId : linkNames.get(lower(e.sourceId)) || 'unknown');
  const sourceWords = (e) => `${atNode(e) ? 'Node' : KINDS[e.sourceKind] || 'Source'} ${sourceName(e) === 'unknown' ? 'unknown' : `“${sourceName(e)}”`}`;
  const eventText = (e) => `${eventName(e)} ${sourceName(e)} ${KINDS[e.sourceKind] || ''}`;

  /** The event of a cause, as a row of the feed has it. */
  const eventOf = (c) => ({ event: c.event, sourceKind: c.sourceKind, sourceId: c.source });
  /** What started a run, in words; '' for a row that does not say. */
  function causeWords(c) {
    if (!c) return '';
    if (c.kind === 'event') return `${eventName(eventOf(c))} · ${sourceName(eventOf(c))}`;
    if (c.kind === 'time') return 'Its time';
    if (c.kind === 'test') return 'By hand';
    const by = BY_NODE[c.kind];
    if (!by) return '';
    return !c.source || c.source === by ? by : `${by} · ${c.source}`;
  }
  const runText = (r) => `${r.name} ${r.outcome} ${causeWords(r.detail?.cause)}`;
  const isOnly = () => only && onRulePage();

  // ---------- the rows

  const eventRow = (e) => ({ key: `e${e.n}`, event: e, ms: e.ms, time: when(e.ms, 'stamp'), kind: 'Event', tone: 'sec',
    icon: atNode(e) ? ICONS[e.sourceKind] : kindIcon(e.sourceKind) || ICONS.event, what: eventName(e), source: sourceName(e), sourceTip: sourceWords(e), outcome: '', link: e.id });

  function runRow(r) {
    const d = r.detail || {};
    const stopped = !d.actions?.length && !!d.stops?.length;
    const cause = causeWords(d.cause);
    // The icon is that of the node that started it.
    const drawing = d.cause?.kind === 'test' ? 'play' : ICONS[d.cause?.kind] || ICONS.event;
    return { key: `r${r.id}`, run: r, ms: r.time, time: when(r.time, 'stamp'), kind: 'Run', tone: runFailed(r) ? 'bad' : stopped ? 'sec' : 'noted', icon: drawing,
      what: r.name, test: r.test, source: cause, sourceTip: cause && `Started by: ${cause}`, outcome: dated(r.outcome), bad: runFailed(r), there: rules().some((x) => x.id === r.rule), link: d.cause?.id };
  }

  /** What the table shows, newest first; of equal times a run stands above the event that started it. */
  function entries() {
    const seen = paused ? runs.filter((r) => r.id <= mark) : runs;
    // "Only this rule": of the events those that started one of its runs.
    const started = isOnly() ? new Set(seen.map((r) => r.detail?.cause?.id)) : null;
    const list = [];
    if (chosen !== 'events') list.push(...seen.filter((r) => !term || matches(runText(r), term)).map(runRow));
    if (chosen !== 'runs') list.push(...events.filter((e) => (!started || started.has(e.id)) && (!term || matches(eventText(e), term))).map(eventRow));
    return list.sort((a, b) => b.ms - a.ms);
  }

  const rowOf = (tr) => (tr ? table.rows[Number(tr.dataset.at)] : null);
  const lines = () => [...table.querySelectorAll('tbody tr[data-at]')];

  /** The run on the canvas, and the rows that belong to one event: an event and the runs it started. */
  function paintMarks() {
    const pair = !!kin && table.rows.filter((x) => x.link === kin).length > 1;
    for (const tr of lines()) {
      const x = rowOf(tr);
      const current = shown !== null && x?.run?.id === shown;
      tr.classList.toggle('xr-shown', current);
      tr.classList.toggle('xr-kin', pair && x?.link === kin);
      if (current) tr.setAttribute('aria-current', 'true');
      else tr.removeAttribute('aria-current');
    }
  }

  /**
   * The table is written again only when its rows changed. What is read further down stays where it is, and the focus
   * stays on its row.
   */
  function put(list) {
    const sign = JSON.stringify(list.map((x) => [x.key, x.what, x.source, x.sourceTip, x.outcome, x.tone, x.icon, x.there]));
    if (sign !== shownSign) {
      shownSign = sign;
      const top = table.scrollTop;
      const from = () => table.getBoundingClientRect().top;
      const head = table.querySelector('thead')?.getBoundingClientRect().bottom;
      const anchor = top > 0 ? lines().find((tr) => tr.getBoundingClientRect().bottom > head) : null;
      const anchorKey = rowOf(anchor)?.key;
      const off = anchor ? anchor.getBoundingClientRect().top - from() : 0;
      const focused = table.contains(document.activeElement) ? document.activeElement : null;
      const focusKey = rowOf(focused?.closest('tr[data-at]'))?.key;
      const onButton = focused?.tagName === 'BUTTON';
      table.rows = list;
      const lineOf = (key) => (key ? lines().find((tr) => rowOf(tr)?.key === key) : null);
      table.scrollTop = top;
      const same = lineOf(anchorKey);
      if (same) table.scrollTop += same.getBoundingClientRect().top - from() - off;
      const again = lineOf(focusKey);
      (onButton ? again?.querySelector('button') : again)?.focus({ preventScroll: true });
    }
    paintMarks();
  }

  function draw() {
    clearTimeout(timer);
    timer = 0;
    if (gone) return;
    paint();
    if (down) return;
    const none = term ? 'Nothing matches' : chosen === 'events' ? 'No events yet' : chosen === 'runs' ? 'No runs yet' : 'Nothing yet';
    if (table.getAttribute('empty') !== none) { table.setAttribute('empty', none); shownSign = ''; }
    put(entries());
  }

  /** Many may come at once: the table is written a moment later. */
  const later = () => { if (!timer && !gone) timer = setTimeout(draw, 250); };

  /** The bar and the lines above the table. */
  function paint() {
    onlyChip.hidden = !onRulePage();
    olderButton.hidden = !more || chosen === 'events';
    const tip = chosen === 'events' ? 'Clear the events' : chosen === 'runs' ? 'Clear the run log…' : 'Clear the events and the run log…';
    if (wipe.dataset.tip !== tip) { wipe.dataset.tip = tip; wipe.setAttribute('aria-label', tip); }
    const someEvents = events.length > 0 || held.length > 0 || leftOut > 0;
    // With "Only this rule" others may have runs though this list is empty.
    const someRuns = runs.length > 0 || isOnly();
    wipe.disabled = !(chosen === 'events' ? someEvents : chosen === 'runs' ? someRuns : someEvents || someRuns);
    if (saidError !== error) { saidError = error; fill(failed, error ? h('ak-banner', { kind: 'bad' }, error) : null); }
    const waiting = paused ? runs.filter((r) => r.id > mark).length : 0;
    const words = [full ? 'The service follows too many pages at once, so no events show here.' : null,
      paused ? `Paused. ${plural(held.length, 'event')} and ${plural(waiting, 'run')} came meanwhile.` : null,
      leftOut ? `${plural(leftOut, 'event')} left out, too many came at once.` : null].filter(Boolean).join(' ');
    if (note.textContent !== words) note.textContent = words;
    note.hidden = !words;
  }

  // ---------- one row

  /** All the page knows of one event, the one that was pressed however the table goes on. */
  function eventDialog(e) {
    const node = atNode(e);
    const id = (v) => h('span', { class: 'xr-id' }, v);
    // What arrived at a node is no event a rule could start at.
    const button = node ? null : h('button', { slot: 'foot', class: 'pill primary', type: 'button', onclick: () => { d.close(); if (!gone) take(e); } }, 'Use in a rule');
    const d = recordDialog(`${eventName(e)} · ${when(e.time, 'ms')}`, [
      ['Time', when(e.time, 'ms')], ['Event', eventName(e)], ['Source', sourceName(e)], ['Kind', node ? 'Node' : KINDS[e.sourceKind] || e.sourceKind],
      ...(e.leftOut ? [['Left out before it', String(e.leftOut)]] : []),
      ...(node ? [] : [['Event id', id(e.event)], ['Source id', id(e.sourceId)]]),
    ], button);
  }

  /** The group of an event is in the list of the events: that is read first. */
  async function take(e) {
    const all = catalogue.size ? catalogue : await catalogueOf().names().catch(() => catalogue);
    if (gone) return;
    const known = all.get(lower(e.event));
    use({ group: known?.group || '', event: lower(e.event), label: known?.name || '', source: { type: e.sourceKind, id: lower(e.sourceId) } });
  }

  const nodeName = (r, id) => { const n = rules().find((x) => x.id === r.rule)?.nodes.find((x) => x.id === id); return n ? titleOf(n) : 'A node that is gone'; };

  /** What was kept of a run. */
  function runDialog(r) {
    const d = r.detail || {};
    const x = runRow(r);
    const values = d.values || [];
    const stops = (d.stops || []).map((s) => `${nodeName(r, s.node)}: ${dated(s.said)}`);
    const actions = (d.actions || []).map((a) => h('div', { class: a.ok ? '' : 'bad' }, `${nodeName(r, a.node)}: ${dated(a.said) || (a.ok ? 'Done' : 'Failed')}`));
    const button = x.there ? h('button', { slot: 'foot', class: 'pill primary', type: 'button', onclick: () => { box.close(); if (!gone) open(r); } }, rule()?.id === r.rule ? 'Show on the canvas' : 'Open this rule') : null;
    const box = recordDialog(`${r.name} · ${when(r.time, 'ms')}`, [
      ['Time', when(r.time, 'ms')], ['Rule', x.there ? r.name : `${r.name} (this rule is gone)`],
      ...(x.source ? [['Started by', x.source]] : []),
      ['Outcome', h('span', { class: x.bad ? 'bad' : '' }, x.outcome)],
      ...(values.length ? [['Values', values.join('\n')]] : []),
      ...(stops.length ? [['Stopped', stops.join('\n')]] : []),
      ...(actions.length ? [['Actions', actions]] : []),
      ...(!values.length && !stops.length && !actions.length ? [['Details', 'Nothing more was kept of this run.']] : []),
    ], button);
  }

  table.addEventListener('rowclick', (e) => { if (e.detail.event) eventDialog(e.detail.event); else runDialog(e.detail.run); });
  const pointed = (e) => {
    const link = rowOf(e.target.closest?.('tbody tr[data-at]'))?.link || null;
    if (link !== kin) { kin = link; paintMarks(); }
  };
  const left = () => { kin = null; paintMarks(); };
  table.addEventListener('pointerover', pointed);
  table.addEventListener('focusin', pointed);
  table.addEventListener('pointerleave', left);
  table.addEventListener('focusout', left);
  table.addEventListener('pointerdown', () => { down = true; });
  const release = () => { if (down) { down = false; later(); } };
  window.addEventListener('pointerup', release);
  window.addEventListener('pointercancel', release);

  // ---------- names

  function learnSource(e) {
    if (linkNames.has(lower(e.sourceId)) || asks.has(e.sourceKind) || !KINDS[e.sourceKind]) return;
    asks.add(e.sourceKind);
    thingsOf(e.sourceKind).then(() => draw(), () => {});
  }
  const learnCauses = (rows) => { for (const r of rows) if (r.detail?.cause?.kind === 'event') learnSource(eventOf(r.detail.cause)); };

  // ---------- clearing

  function clearEvents() {
    events = [];
    held = [];
    leftOut = 0;
    draw();
  }

  /** The run log was emptied: what was read before that does not come back. */
  function cleared() {
    asked += 1;
    runs = [];
    further = 0;
    shown = null;
    more = false;
    error = '';
    draw();
    emptied();
  }

  /** Of events only what the page holds; of runs what the service stores, so that asks first. */
  async function clear() {
    if (chosen === 'events') { clearEvents(); return; }
    const all = chosen === 'all';
    const words = all ? 'The events shown on this page are removed, and the runs of all rules are deleted for everybody and cannot be brought back.' : 'The runs of all rules are deleted for everybody and cannot be brought back.';
    await confirmDialog(words, { title: all ? 'Clear the log?' : 'Clear the run log?', ok: 'Clear', danger: true, run: async () => {
      await del('xrules/log');
      if (gone) return;
      if (all) clearEvents();
      cleared();
      toast(all ? 'Cleared the log' : 'Cleared the run log', { kind: 'ok' });
    } });
  }

  // ---------- reading

  const filtered = () => (isOnly() ? rule()?.id || '' : '');
  const read = (before) => get(`xrules/log?take=100${filtered() ? `&rule=${encodeURIComponent(filtered())}` : ''}${before ? `&before=${before}` : ''}`);

  /** Newest first, one of each: a row may come by the socket and by the log, in either order. */
  const merged = (a, b) => [...new Map([...a, ...b].map((r) => [r.id, r])).values()].sort((x, y) => y.id - x.id);
  const heardOf = (rows) => { for (const r of rows) if (r.id > newest) newest = r.id; learnCauses(rows); };

  async function load() {
    const mine = ++asked;
    // "Only this rule" without a stored rule: nothing, not everything.
    if (isOnly() && !rule()) { runs = []; further = 0; more = false; error = ''; draw(); return; }
    const of = filtered();
    if (of !== shownOf) { runs = []; further = 0; shownOf = of; }
    try {
      const r = await read();
      if (gone || mine !== asked) return;
      const got = r.rows || [];
      const top = got[0]?.id || 0;
      // What came by the socket while this was read stays.
      runs = merged(runs.filter((x) => x.id > top), got);
      further = 0; // what was read further down is gone with it
      heardOf(got);
      more = got.length >= 100;
      error = '';
      told(runs);
    } catch (e) {
      if (gone || mine !== asked) return;
      error = e.message;
    }
    draw();
  }

  async function older() {
    const mine = ++asked;
    try {
      const r = await read(runs[runs.length - 1]?.id);
      if (gone || mine !== asked) return;
      const got = r.rows || [];
      runs = runs.concat(got);
      further += got.length; // the service keeps 2000 runs, so this ends
      heardOf(got);
      more = got.length >= 100;
      error = '';
    } catch (e) {
      if (gone || mine !== asked) return;
      error = e.message;
    }
    draw();
  }

  catalogueOf().names().then((all) => { if (gone) return; catalogue = all; draw(); }, () => {});
  draw();

  return {
    el,
    load,
    /** The open rule changed: a list of "only this rule" is read anew, the rows follow. */
    ruleChanged() { shown = null; if (only) load(); draw(); },
    addEvent(e) {
      full = false;
      leftOut += e.leftOut || 0;
      learnSource(e);
      const row = { ...e, n: ++count, ms: Date.parse(e.time) || Date.now() };
      const into = paused ? held : events;
      into.unshift(row);
      if (into.length > KEPT) into.length = KEPT;
      later();
    },
    addRun(r) {
      if (isOnly() && r.rule !== rule()?.id) return;
      if (runs.some((x) => x.id === r.id)) return;
      runs = merged([r], runs);
      heardOf([r]);
      // While paused what shows is not pushed out by what waits.
      const most = (paused ? 4 * KEPT : KEPT) + further;
      if (runs.length > most) { runs.length = most; more = true; }
      later();
    },
    feedFull() { full = true; draw(); },
    /** The run the canvas shows, or null: its row is marked. */
    showing(id) { shown = id; paintMarks(); },
    cleared,
    stop() {
      gone = true;
      clearTimeout(timer);
      window.removeEventListener('pointerup', release);
      window.removeEventListener('pointercancel', release);
    },
  };
}
