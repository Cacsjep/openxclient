// XRules, the log below the canvas: one list, newest first, of the events that come in (nothing of them is kept by the
// service) and the runs of the rules as the log of the service has them. A run stands under the row of the event that
// started it, else alone by its time with its cause (`detail.cause`, xengine.rs).
import { h, fill, when, matches, plural, dated, icon, toast } from './util.js';
import { get, del } from './api.js';
import { formDialog, confirmDialog } from './ui.js';
import { facts, pair } from './sheet.js';
import { thingsOf, names as linkNames } from './fields.js';
import { events as catalogueOf, titleOf } from './xnode.js';
import { runFailed, lower } from './xwords.js';

const KEPT = 500; // events held in the page, and runs that came in (what "Show older" read is on top)
const KINDS = { cameras: 'Camera', microphones: 'Microphone', speakers: 'Speaker', metadata: 'Metadata', inputEvents: 'Input', outputs: 'Output', hardware: 'Hardware', recordingServers: 'Recording server', userDefinedEvents: 'User-defined event', genericEvents: 'Generic event', analyticsEvents: 'Analytics event' };
const BY_NODE = { hook: 'HTTP request', button: 'Button', modbus: 'Modbus value' };

/**
 * `use({ group, event, label, source: { type, id } })` puts an incoming event into a rule. `onRulePage()` is whether a
 * rule is open, `rule()` the open rule as stored (`{id}` or null), `rules()` all of them, `show(row)` lights a run of
 * the open rule, `open(row)` opens its rule first. `told(rows)` hears the runs that were read, `emptied()` that the run
 * log was cleared, here or elsewhere.
 */
export function logPanel({ use, onRulePage, rule, rules, show, open, told, emptied }) {
  let events = []; // newest first
  let held = []; // events that came while paused, newest first
  let runs = []; // newest first
  let paused = false;
  let mark = 0; // while paused, the newest run that shows
  let newest = 0; // the highest id a run has had
  let leftOut = 0;
  let full = false;
  let term = '';
  let chosen = 'all'; // 'all', 'events' or 'runs'
  let only = false;
  let opened = null; // id of the run that shows its details
  let more = false;
  let error = '';
  let asked = 0;
  let gone = false;
  let timer = 0;
  let count = 0; // numbers the events: the list knows its rows by these
  let shownOf = ''; // the rule whose runs `runs` are, '' for all
  let catalogue = new Map();
  let drawn = new Map(); // key → { sig, el } of what stands in the list
  let named = 0; // counts the names that arrived: rows are written again
  const asks = new Set(); // kinds of sources whose list was read

  const list = h('div', { class: 'xr-list', role: 'log', 'aria-live': 'off', 'aria-label': 'Events and rule runs' });
  const note = h('p', { class: 'xr-note', role: 'status', hidden: true });
  const search = h('ak-field', { type: 'search', placeholder: 'Filter…', 'aria-label': 'Filter the log by event, source, rule and outcome', class: 'xr-filter' });
  const seg = h('ak-seg', { value: chosen, 'aria-label': 'What the log shows' }, h('option', { value: 'all' }, 'All'), h('option', { value: 'events' }, 'Events'), h('option', { value: 'runs' }, 'Runs'));
  const chip = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': 'false', hidden: true, onclick: () => { only = !only; chip.setAttribute('aria-pressed', String(only)); load(); draw(); } }, 'Only this rule');
  const pause = h('button', { class: 'pill tiny icon', type: 'button', onclick: () => {
    paused = !paused;
    if (paused) mark = newest;
    else { events = [...held, ...events].slice(0, KEPT); held = []; }
    draw();
  } });
  const wipe = h('button', { class: 'pill tiny icon', type: 'button', onclick: () => clear() }, icon('trash'));
  let shownPaused = null; // what the button of Pause shows: an icon is written only when it changes
  search.addEventListener('input', () => { term = String(search.value || ''); draw(); });
  seg.addEventListener('change', (e) => { chosen = String(e.detail ?? seg.value); draw(); });
  const el = h('section', { class: 'xr-bottom' }, h('div', { class: 'xr-head' }, h('span', { class: 'cap' }, 'Log'), search, seg, chip, h('span', { class: 'grow' }), pause, wipe), note, list);

  // A request that arrived at a node is no event of Milestone: its source is the node's name.
  const isHook = (e) => e.sourceKind === 'hook';
  const eventName = (e) => (isHook(e) ? 'HTTP request' : catalogue.get(lower(e.event))?.name || 'Unknown event');
  const sourceName = (e) => (isHook(e) ? e.sourceId : linkNames.get(lower(e.sourceId)) || 'unknown');
  const sourceWords = (e) => `${isHook(e) ? 'Node' : KINDS[e.sourceKind] || 'Source'} ${sourceName(e) === 'unknown' ? 'unknown' : `“${sourceName(e)}”`}`;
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

  /** All the page knows of one event, the one that was pressed however the list goes on. */
  async function eventDialog(e) {
    const hook = isHook(e);
    const id = { cls: 'sec xr-id' };
    const body = facts(pair('Time', when(e.time)), pair('Event', eventName(e)), pair('Source', sourceName(e)), pair('Kind', hook ? 'Node' : KINDS[e.sourceKind] || e.sourceKind),
      e.leftOut ? pair('Left out before it', String(e.leftOut)) : null,
      hook ? null : [pair('Event id', e.event, id), pair('Source id', e.sourceId, id)]);
    // A request at a node is no event a rule could start at.
    const said = await formDialog({ title: eventName(e), body: [body], enter: false, cancel: hook ? null : 'Close', primary: { label: hook ? 'Close' : 'Use in a rule', run: () => {} } });
    if (said === 'saved' && !hook && !gone) take(e);
  }

  /** The group of an event is in the list of the events: that is read first. */
  async function take(e) {
    const all = catalogue.size ? catalogue : await catalogueOf().names().catch(() => catalogue);
    if (gone) return;
    const known = all.get(lower(e.event));
    use({ group: known?.group || '', event: lower(e.event), label: known?.name || '', source: { type: e.sourceKind, id: lower(e.sourceId) } });
  }

  const eventRow = (e) => h('button', { class: 'xr-row xr-run xr-ev', type: 'button', dataset: { key: `e${e.n}` }, onclick: () => eventDialog(e) },
    h('span', { class: 'xr-at' }, when(e.time, 'time')),
    h('span', { class: 'xr-glyph xr-blank' }),
    h('span', { class: 'xr-what', title: eventName(e) }, eventName(e)),
    h('span', { class: 'xr-from', title: sourceWords(e) }, sourceWords(e)));

  const nodeName = (r, id) => { const n = rules().find((x) => x.id === r.rule)?.nodes.find((x) => x.id === id); return n ? titleOf(n) : 'A node that is gone'; };

  function runDetail(r, child) {
    const d = r.detail || {};
    const mine = rule()?.id === r.rule;
    const there = rules().some((x) => x.id === r.rule);
    return h('div', { class: `xr-detail${child ? ' xr-child' : ''}`, dataset: { key: `d${r.id}` } },
      (d.values || []).map((v) => h('p', { class: 'sec' }, v)),
      (d.stops || []).map((s) => h('p', { class: 'sec' }, `${nodeName(r, s.node)}: ${dated(s.said)}`)),
      (d.actions || []).map((a) => h('p', { class: a.ok ? '' : 'bad' }, `${nodeName(r, a.node)}: ${dated(a.said) || (a.ok ? 'Done' : 'Failed')}`)),
      !(d.values || []).length && !(d.stops || []).length && !(d.actions || []).length ? h('p', { class: 'sec' }, 'Nothing more was kept of this run.') : null,
      mine ? null : there ? h('button', { class: 'pill tiny', type: 'button', onclick: () => open(r) }, 'Open this rule') : h('p', { class: 'sec' }, 'This rule is gone.'));
  }

  function toggle(r) {
    const was = opened === r.id;
    opened = was ? null : r.id;
    draw();
    list.querySelector(`[data-key="r${r.id}"]`)?.focus();
    if (!was && rule()?.id === r.rule) show(r);
    else if (was) show(null);
  }

  /** `child`: it stands under the event that started it, and does not say its cause again. */
  function runRow(r, child) {
    const d = r.detail || {};
    const stopped = !d.actions?.length && !!d.stops?.length;
    const cause = child ? '' : causeWords(d.cause);
    const isOpen = opened === r.id;
    const today = new Date(r.time).toDateString() === new Date().toDateString();
    return h('button', { class: `xr-row xr-run xr-ran${child ? ' xr-child' : ''}${runFailed(r) ? ' xr-fail' : stopped ? ' xr-stopped' : ''}`, type: 'button', 'aria-expanded': String(isOpen), 'aria-current': isOpen && rule()?.id === r.rule ? 'true' : null, dataset: { key: `r${r.id}` }, onclick: () => toggle(r) },
      h('span', { class: 'xr-at' }, when(r.time, today ? 'time' : 'stamp')),
      h('span', { class: 'xr-glyph' }, icon(d.cause?.kind === 'time' ? 'clock' : 'flow')),
      h('span', { class: 'xr-what', title: r.name }, r.name),
      h('span', { class: `xr-out-said${runFailed(r) ? ' bad' : ' sec'}`, title: r.outcome }, dated(r.outcome)),
      cause ? h('span', { class: 'xr-cause', title: `Started by: ${cause}` }, cause) : null,
      r.test ? h('span', { class: 'badge' }, 'test') : null);
  }

  // ---------- the list

  /** What the list shows, top to bottom, as [key, signature, make]. */
  function entries() {
    const seen = paused ? runs.filter((r) => r.id <= mark) : runs;
    const under = new Map(); // id of an event → the runs it started
    if (chosen !== 'runs') {
      for (const r of seen) {
        const id = r.detail?.cause?.id;
        if (id) under.set(id, [...(under.get(id) || []), r]);
      }
    }
    const blocks = []; // { time, rows }
    const placed = new Set(); // ids of the runs that stand under an event
    const run = (r, child) => {
      const rows = [[`r${r.id}`, `${child}|${opened === r.id}|${rule()?.id === r.rule}|${named}`, () => runRow(r, child)]];
      if (opened === r.id) rows.push([`d${r.id}`, null, () => runDetail(r, child)]);
      return rows;
    };
    if (chosen !== 'runs') {
      for (const e of events) {
        const mine = under.get(e.id) || [];
        under.delete(e.id); // a run stands once, also where an event was passed on twice
        for (const r of mine) placed.add(r.id);
        // "Only this rule": the events that started one of its runs.
        if (isOnly() && !mine.length) continue;
        const hit = !term || matches(eventText(e), term);
        const shown = chosen === 'events' ? [] : hit ? mine : mine.filter((r) => matches(runText(r), term));
        if (!hit && !mine.some((r) => matches(runText(r), term))) continue;
        blocks.push({ time: e.ms, rows: [[`e${e.n}`, `${named}`, () => eventRow(e)], ...shown.flatMap((r) => run(r, true))] });
      }
    }
    if (chosen !== 'events') {
      for (const r of seen) {
        if (!placed.has(r.id) && (!term || matches(runText(r), term))) blocks.push({ time: r.time, rows: run(r, false) });
      }
    }
    return blocks.sort((a, b) => b.time - a.time).flatMap((b) => b.rows);
  }

  const line = (key, cls, ...kids) => [key, `${cls}|${kids.filter((k) => typeof k === 'string').join()}`, () => h('p', { class: cls, dataset: { key } }, ...kids)];

  /**
   * The list is brought up to date: a row that did not change stays the element it was, so a press on it is not lost and
   * what is being read further down does not move.
   */
  function draw() {
    clearTimeout(timer);
    timer = 0;
    if (gone) return;
    paint();
    const rows = entries();
    const none = term ? 'Nothing matches.' : chosen === 'events' ? 'No events yet.' : chosen === 'runs' ? 'No runs yet.' : 'Nothing yet.';
    if (error) rows.unshift(line('error', 'bad xr-none', error));
    else if (!rows.length) rows.push(line('none', 'sec xr-none', none));
    if (more && chosen !== 'events') rows.push(['older', '', () => h('button', { class: 'pill tiny xr-older', type: 'button', dataset: { key: 'older' }, onclick: older }, 'Show older')]);

    const top = list.scrollTop;
    const anchor = top > 0 ? [...list.children].find((x) => x.offsetTop + x.offsetHeight > top) : null;
    const off = anchor ? anchor.offsetTop - top : 0;
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset.key : null;
    const next = new Map();
    const wanted = rows.map(([key, sig, make]) => {
      const had = drawn.get(key);
      let node = had && sig !== null && had.sig === sig ? had.el : make();
      if (sig === null && had?.el.isEqualNode(node)) node = had.el;
      next.set(key, { sig, el: node });
      return node;
    });
    drawn = next;
    const stays = new Set(wanted);
    for (const x of [...list.children]) if (!stays.has(x)) x.remove();
    wanted.forEach((x, i) => { if (list.children[i] !== x) list.insertBefore(x, list.children[i] || null); });
    if (anchor?.isConnected) list.scrollTop = anchor.offsetTop - off;
    if (focused) {
      const again = list.querySelector(`[data-key="${focused}"]`);
      if (again && again !== document.activeElement) again.focus({ preventScroll: true });
    }
  }

  /** Many may come at once: the list is written a moment later. */
  const later = () => { if (!timer && !gone) timer = setTimeout(draw, 250); };

  /** The head and the line above the list. */
  function paint() {
    if (shownPaused !== paused) {
      shownPaused = paused;
      const word = paused ? 'Resume' : 'Pause';
      pause.title = word;
      pause.setAttribute('aria-label', word);
      pause.classList.toggle('primary', paused); // stays marked while the list is held
      fill(pause, icon(paused ? 'play' : 'pause'));
    }
    chip.hidden = !onRulePage();
    const tip = chosen === 'events' ? 'Clear the events' : chosen === 'runs' ? 'Clear the run log…' : 'Clear the log…';
    wipe.title = tip;
    wipe.setAttribute('aria-label', tip);
    const someEvents = events.length > 0 || held.length > 0 || leftOut > 0;
    // With "Only this rule" others may have runs though this list is empty.
    const someRuns = runs.length > 0 || isOnly();
    wipe.disabled = !(chosen === 'events' ? someEvents : chosen === 'runs' ? someRuns : someEvents || someRuns);
    const waiting = paused ? runs.filter((r) => r.id > mark).length : 0;
    const words = [full ? 'The service follows too many pages at once, so no events show here.' : null,
      paused ? `Paused. ${plural(held.length, 'event')} and ${plural(waiting, 'run')} came meanwhile.` : null,
      leftOut ? `${plural(leftOut, 'event')} left out, too many came at once.` : null].filter(Boolean).join(' ');
    note.textContent = words;
    note.hidden = !words;
  }

  // ---------- names

  function learnSource(e) {
    if (linkNames.has(lower(e.sourceId)) || asks.has(e.sourceKind) || !KINDS[e.sourceKind]) return;
    asks.add(e.sourceKind);
    thingsOf(e.sourceKind).then(() => { named += 1; draw(); }, () => {});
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
    opened = null;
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
    if (isOnly() && !rule()) { runs = []; more = false; error = ''; draw(); return; }
    const of = filtered();
    if (of !== shownOf) { runs = []; shownOf = of; }
    try {
      const r = await read();
      if (gone || mine !== asked) return;
      const got = r.rows || [];
      const top = got[0]?.id || 0;
      // What came by the socket while this was read stays.
      runs = merged(runs.filter((x) => x.id > top), got);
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
      heardOf(got);
      more = got.length >= 100;
      error = '';
    } catch (e) {
      if (gone || mine !== asked) return;
      error = e.message;
    }
    draw();
  }

  catalogueOf().names().then((all) => { if (gone) return; catalogue = all; named += 1; draw(); }, () => {});
  draw();

  return {
    el,
    load,
    /** The open rule changed: a list of "only this rule" is read anew, the rows follow. */
    ruleChanged() { if (only) load(); draw(); },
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
      const most = paused ? 4 * KEPT : KEPT;
      if (runs.length > most) { runs.length = most; more = true; }
      later();
    },
    feedFull() { full = true; draw(); },
    close() { if (opened !== null) { opened = null; draw(); } },
    cleared,
    stop() { gone = true; clearTimeout(timer); },
  };
}
