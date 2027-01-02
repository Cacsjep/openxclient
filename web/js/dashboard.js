// Dashboards: OpenXClient's own objects (api\dashboards.rs) that show widgets instead of a camera (buttons, a clock, alarms,
// states, inputs and outputs, data points, charts of stored data points and of system statistics, a picture). Administrators make and change them on their page under Visuals (viewitems.js,
// `dashboardEditor`); a viewer sees one in a tab of its own or in a cell of a view of XProtect, which names it by its id
// (`dashboardShown`). Everything is drawn as text through h(); what the service hands over it has checked, and an address is
// checked here again with the address this page was opened with.
// One in a tab of its own can be looked at as it was: a time bar (timebar.js) gives the window of its charts and the
// moment of its data points; what has no history stays live and is dimmed.
import { h, icon, toast, when, clamp, pictureCanvas } from './util.js';
import { get, post } from './api.js';
import { confirmDialog, menuAt } from './ui.js';
import { pickDialog } from './picker.js';
import { go, view as openInViewing } from './nav.js';
import { S, onReset } from './state.js';
import { POINT_GONE, kindOf, pickPoint, pointsById, markOld, shownName } from './xpoints.js';
import { readPoints } from './xstore.js';
import { missed, asOld, mayUse, refusedSays } from './xwords.js';
import { drawPoint, fitLook, lookFields, lookProblem } from './xlooks.js';
import { chart, colourOf } from './chart.js';
import { lookBack } from './timebar.js';
import { KINDS as THINGS, MEASURES, addMenu, chooseThings, chartSeries, lineName, namesIn, plan, pathOf, keyOf } from './statistics.js';

export const COLS = 48;
export const ROWS = 48;
const COLOURS = [['red', 'Red'], ['orange', 'Orange'], ['green', 'Green'], ['blue', 'Blue'], ['grey', 'Grey']];
/** The kinds, in the order of the menu: word, icon, size when added, least size (squares of the grid). */
export const KINDS = {
  button: { word: 'Button', icon: 'bolt', w: 8, h: 5, minW: 3, minH: 3 },
  clock: { word: 'Clock and text', icon: 'clock', w: 16, h: 8, minW: 6, minH: 3 },
  alarms: { word: 'Alarms', icon: 'bell', w: 24, h: 16, minW: 12, minH: 8 },
  state: { word: 'State', icon: 'server', w: 16, h: 10, minW: 8, minH: 6 },
  io: { word: 'Inputs and outputs', icon: 'output', w: 16, h: 10, minW: 8, minH: 6 },
  point: { word: 'Data point', icon: 'database', w: 8, h: 5, minW: 4, minH: 3 },
  chart: { word: 'Chart', icon: 'chart', w: 24, h: 14, minW: 6, minH: 6 },
  image: { word: 'Image', icon: 'image', w: 16, h: 12, minW: 6, minH: 4 },
};
/** A picture uploaded into an image widget is made at most this wide or high, and at most this large once encoded. */
const PICTURE_SIDE = 1600;
const PICTURE_BYTES = 600 * 1024;
/** The shape of the canvas of the editor. In the Viewing mode a dashboard fills its place, whatever shape that has (owner's decision). */
const RATIO = 16 / 9;
/** Inputs and outputs one widget shows (the service takes no more). */
const DEVICES_AT_MOST = 20;
/** Lines one chart shows, data points and statistics together (the service takes no more). */
const SERIES_AT_MOST = 8;
const CHART_LOOKS = [['line', 'Line'], ['step', 'Steps'], ['area', 'Area'], ['bars', 'Bars']];
/** The times of a chart: word, and how far back from now. */
const RANGES = { hour: ['Last hour', 3_600_000], day: ['Last day', 86_400_000], week: ['Last week', 7 * 86_400_000], month: ['Last 30 days', 30 * 86_400_000], year: ['Last year', 365 * 86_400_000] };
/** The shortest time the wheel zooms a chart to. */
const ZOOM_LEAST = 60_000;
/** How an input or output is, as `status/io` says: tone, word. */
const IO_STATES = { active: ['ok', 'Active'], inactive: ['off', 'Inactive'], unavailable: ['na', 'Not available'] };
const ACTIONS = [['event', 'Trigger a user-defined event'], ['activate', 'Activate an output'], ['deactivate', 'Deactivate an output'], ['trigger', 'Trigger an output']];

/** Why an address is not shown, or '' when it may be: https, a host, no login in it, never this service or this computer
 * Checked again where it is drawn: the page may be opened by another name. */
export function addressError(raw) {
  let u;
  try { u = new URL(String(raw || '').trim()); } catch { return 'This is not an address of a page.'; }
  if (u.protocol !== 'https:') return 'Only addresses that begin with https:// are shown.';
  if (u.username || u.password) return 'An address must not carry a user name or password.';
  const host = u.hostname.replace(/\.$/, '').toLowerCase();
  const own = location.hostname.replace(/\.$/, '').toLowerCase();
  if (!host || host === own || host === 'localhost' || host.endsWith('.localhost') || /^127\.|^\[?::1\]?$|^0\.0\.0\.0$|^\[?::\]?$|^\[::ffff:(7f[0-9a-f]{2}:|127\.|0:0\]|0\.0\.0\.0)/.test(host)) return 'A dashboard does not show pages of OpenXClient or of this computer.';
  return '';
}

const hostOf = (url) => { try { return new URL(url).host; } catch { return ''; } };

/** What a button does, in words. A viewer who is no administrator gets no name of its target (the service leaves it out). */
const doesWords = (a) => (a?.kind === 'event' ? (a.name ? `Triggers “${a.name}”` : 'Triggers a user-defined event') : a?.kind === 'output' ? `${{ activate: 'Activates', deactivate: 'Deactivates', trigger: 'Triggers' }[a.how]} ${a.name ? `the output “${a.name}”` : 'an output'}` : '');

/** A button pressed: after its question, with the user's own login; Milestone decides. */
async function press(w, button) {
  if (w.ask && !(await confirmDialog(w.ask, { title: w.text, ok: w.text }))) return;
  button.disabled = true;
  try {
    if (w.action.kind === 'event') await post(`events/userevents/${w.action.id}/trigger`);
    else await post(`devices/outputs/${w.action.id}/switch`, { do: w.action.how });
    toast(`${doesWords(w.action).replace(/^Triggers/, 'Triggered').replace(/^Activates/, 'Activated').replace(/^Deactivates/, 'Deactivated')}`, { kind: 'ok' });
  } catch (e) { toast(e.message, { kind: 'bad' }); } finally { button.disabled = false; }
}


// What several widgets show is read once for all of them: every Alarms widget of the page shares one reading of the open
// alarms, every State widget one of the system status. The service limits the alarm list per user and minute (20) and
// the alarm panel counts against the same limit, so a widget never asks for itself. After a refusal it waits a minute.
// A reading outlives its last widget by LINGER: the editor draws its widgets anew at every change, and each would else
// ask again (and soon be refused). A taker gets (reading) or, while nothing was read yet, (undefined, why it was refused).
// After OLD_AFTER rounds in a row that failed it gets (reading, undefined, { since, why }): what it shows is not current;
// the next reading that works comes alone again.
// Where what is asked moves with the clock (a chart), `path` only names the reading: `address()` says what is asked at
// each round, and `ms` may be a function of the last answer; null of it: what was read does not change, no further round.
const LINGER = 30000;
const readings = new Map(); // path -> { takers: Map of taker -> element or null, quiet, timer, last, error, read, failed, stale, linger }
// What was read with one login is never shown to the next.
onReset(() => { for (const r of readings.values()) { clearTimeout(r.timer); clearTimeout(r.linger); } readings.clear(); });
const inSight = (el) => !!el?.isConnected && (el.checkVisibility?.() ?? true);
// A reading asked for with an element is made only while the element of one of its takers is in sight (the values of data
// points: a map uses it too, floorplan.js).
export function share(path, ms, take, at = null, address = () => path) {
  let r = readings.get(path);
  if (r) clearTimeout(r.linger);
  if (!r) {
    r = { takers: new Map(), quiet: !!at, asked: false, timer: 0, last: undefined, linger: 0 };
    readings.set(path, r);
    const moving = typeof ms === 'function';
    const round = async () => {
      let refused = false;
      let skipped = true;
      // The first time, the taker is not in the page yet.
      if (!document.hidden && (!r.quiet || !r.asked || [...r.takers.values()].some(inSight))) {
        r.asked = true;
        skipped = false;
        try {
          const got = await get(address());
          if (readings.get(path) !== r) return; // let go (or signed out) meanwhile
          r.last = got; r.error = null; r.read = Date.now(); r.failed = 0; r.stale = null;
          for (const t of r.takers.keys()) t(r.last);
        } catch (e) {
          if (readings.get(path) !== r) return;
          if (e.status === 429) refused = true; // the last state stays
          else if (r.last === undefined) { r.error = e.message; for (const t of r.takers.keys()) t(undefined, r.error); }
          else if (missed(r)) {
            r.stale = { since: r.read, why: `No current value since ${when(r.read, 'time')}: ${e.message}` };
            for (const t of r.takers.keys()) t(r.last, undefined, r.stale);
          }
        }
      }
      // A reading with long rounds that was not in sight looks again soon, not after its whole round.
      const wait = refused ? 60000 : !moving ? ms : skipped ? 5000 : ms(r.last);
      if (wait !== null && readings.get(path) === r) r.timer = setTimeout(round, wait); // not after it was let go meanwhile
    };
    r.round = round;
  }
  const first = !r.started;
  r.started = true;
  r.takers.set(take, at);
  if (r.last !== undefined) take(r.last, undefined, r.stale); else if (r.error) take(undefined, r.error);
  if (first) r.round();
  return () => {
    r.takers.delete(take);
    if (!r.takers.size) r.linger = setTimeout(() => { if (!r.takers.size) { clearTimeout(r.timer); readings.delete(path); } }, LINGER);
  };
}

/** A taker of `share` that says a refusal in `list` and hands a reading to `show`; `list` is muted while that is not current. */
const fed = (list, show) => (got, why, stale) => {
  if (why) { list.replaceChildren(h('div', { class: 'dw-sub dw-said' }, why)); return; }
  show(got);
  list.classList.toggle('pt-old', !!stale);
  if (stale) list.dataset.tip = stale.why; else delete list.dataset.tip;
};

/** What is read of a time that is over: once; only a reading that failed is made again. */
export const once = (got) => (got ? null : 30000);

/** The sources of statistics of a chart that this page knows, and the lines points and sources are together. */
const statsOf = (w) => (w.stats || []).filter((x) => Object.hasOwn(MEASURES, x.what));
const linesOf = (points, stats) => stats.reduce((n, x) => n + (x.of ? x.of.length : 1), points.length);
/** The sources with more of them put in: one source of a measure for all together, one for its single things. */
function withSources(stats, more) {
  const out = structuredClone(stats);
  for (const { what, of } of more) {
    const same = out.find((x) => x.what === what && !x.of === !of);
    if (!same) out.push({ what, of: of && [...of] });
    else if (of) same.of = [...new Set([...same.of, ...of])];
  }
  return out;
}

/**
 * A chart of stored data points and system statistics into `box`: the points read over `history`, the statistics under
 * `statsBase`, for the time of the widget, ending now, and drawn by chart.js. A stretch dragged over it, or chosen with the wheel, is read on its own until "Back to live"; nothing of that is kept. While the
 * dashboard is looked back at, the window is that of its time bar (`look`), the moment a line (`mark`), and a press
 * puts the moment there (`press`). Gives { stop, look, mark }.
 */
function chartWidget(w, box, { history, statsBase, editing, press }) {
  const ids = w.points || [];
  const sources = statsOf(w);
  const routeOf = plan(sources, false); // by `keyOf` of a source, the reading it is drawn from
  const routes = [...new Set(routeOf.values())];
  const label = w.label ? h('div', { class: 'dw-title' }, w.label) : '';
  const legend = h('div', { class: 'dw-title ch-legend', hidden: true });
  const host = h('div', { class: 'ch-host' });
  const notes = h('div', { class: 'ch-notes', hidden: true });
  const back = h('button', { type: 'button', class: 'pill tiny ch-live', hidden: true }, 'Back to live');
  box.append(label, legend, host, notes, back);
  if (!ids.length && !sources.length) {
    notes.hidden = false;
    host.hidden = true;
    notes.classList.add('dw-said');
    notes.replaceChildren(h('div', {}, 'Nothing chosen'));
    return { stop: () => {} };
  }
  let releases = [];
  let points = null; // the last { got, why, stale } of the data points
  const answers = new Map(); // route of statistics -> the same
  let asking = null; // { fixed, span }: the time the readings are of
  let zoom = null; // [from, to] of a stretch dragged over the chart or chosen with the wheel
  let resting = 0; // the timer that reads once the wheel rests
  let win = null; // { span, end } of the time bar; null: live
  let asked = 0; // values asked of a line: by the width of the chart, in steps of 50
  let over = false;

  // Drawn once every reading has answered, and then at each further answer.
  const show = () => {
    if ((ids.length && !points) || answers.size < routes.length) return;
    const all = [...(points ? [points] : []), ...answers.values()];
    const failed = [...new Set(all.map((x) => x.why).filter(Boolean))];
    if (all.every((x) => x.why)) {
      host.hidden = false;
      notes.hidden = true;
      drawing.update({ why: failed[0] });
      return;
    }
    const stale = all.find((x) => x.stale)?.stale;
    const got = points?.got;
    // Without data points the time of the chart is the one asked.
    const [from, to] = got ? [got.from, got.to] : asking.fixed || [Date.now() - asking.span, Date.now()];
    const series = got?.series || {};
    const lines = [];
    const bands = [];
    const said = failed.map((text) => h('div', {}, text));
    const named = []; // [name, colour, is a band]
    const unstored = [];
    let gone = false;
    if (got) {
      ids.forEach((id, n) => {
        const one = series[id];
        if (!one) { gone = true; return; }
        const band = one.kind === 'switch' || one.kind === 'text';
        const empty = band ? !one.spans?.length : !(one.avg || []).some((v) => v !== null);
        if (one.stored === false && empty) { unstored.push(`“${one.name}” is not stored.`); return; }
        // The colour goes with the place of the point in the widget, so one that is gone repaints no other.
        const colour = band ? (one.kind === 'switch' ? 'var(--green)' : 'var(--sec)') : colourOf(n);
        named.push([one.name, colour, band]);
        if (band) bands.push({ name: one.name, kind: one.kind, colour, spans: one.spans || [], more: one.more });
        else lines.push({ name: one.name, unit: one.unit || '', colour, avg: one.avg || [], lo: one.lo, hi: one.hi });
      });
    }
    let place = ids.length; // of a line in the widget, for its colour
    for (const source of sources) {
      const answer = answers.get(routeOf.get(keyOf(source)));
      const found = answer.got ? chartSeries(source, answer.got, from, to) : [];
      (source.of || [null]).forEach((_, i) => {
        const colour = colourOf(place++);
        const one = found[i];
        if (!one) return;
        if (one.band) bands.push({ ...one.band, name: one.name, colour: one.band.fill });
        else lines.push({ ...one.line, name: one.name, colour });
        named.push([one.name, one.band ? one.band.fill : colour, !!one.band]);
      });
    }
    if (gone) said.push(h('div', {}, POINT_GONE));
    said.push(...unstored.map((text) => h('div', {}, text)));
    if (unstored.length && S.admin && !editing) said.push(h('button', { type: 'button', class: 'ch-link', onclick: (e) => { e.stopPropagation(); go('xrules/storage'); } }, 'Data storage'));
    // Nothing to draw: the sentences stand in the place of the chart.
    const none = !lines.length && !bands.length;
    host.hidden = none;
    notes.hidden = !said.length;
    notes.classList.toggle('dw-said', none);
    notes.replaceChildren(...said);
    legend.hidden = !!w.hideLegend || !named.length || (named.length === 1 && !!w.label);
    legend.replaceChildren(...named.map(([name, colour, band]) => h('span', {}, h('i', { class: band ? 'band' : null, style: `--k: ${colour}` }), name)));
    legend.dataset.tip = named.map(([name]) => name).join('\n'); // it is one line, which may not hold them all
    host.classList.toggle('pt-old', !!stale);
    const own = lines.map((l) => l.step).filter(Boolean);
    drawing.update({ from, to, step: got?.step ?? (own.length ? Math.min(...own) : 30000), count: got?.count ?? 0, lines, bands, names: !legend.hidden, note: stale?.why });
  };

  /** How long a time the chart shows when nothing is zoomed. */
  const ownSpan = () => (win ? win.span : (RANGES[w.range] || RANGES.day)[1]);
  const letGo = () => { releases.forEach((f) => f()); releases = []; };
  const read = () => {
    clearTimeout(resting);
    letGo();
    if (over || !asked) return;
    const query = `ids=${ids.map(encodeURIComponent).join(',')}&points=${asked}`;
    const past = win && win.end !== null; // a window that is over does not change
    const fixed = zoom || (past ? [win.end - win.span, win.end] : null);
    const still = past || !!zoom; // a stretch with both ends does not change: read once
    const span = ownSpan();
    const named = zoom ? zoom.join('-') : past ? `${win.end}/${win.span}` : win ? `now/${win.span}` : w.range;
    asking = { fixed, span };
    points = null;
    answers.clear();
    // One reading for what asks the same; the editor, which draws its widgets anew at every change, is answered at once.
    // A range that ends now names no end: the service takes its own clock, so a browser that runs ahead is not refused.
    if (ids.length) {
      releases.push(share(`${history}?${query}&${named}`, still ? once : (got) => clamp(got?.step || 0, 15000, 300000), (got, why, stale) => { points = { got, why, stale }; show(); }, box,
        () => (fixed ? `${history}?${query}&from=${fixed[0]}&to=${fixed[1]}` : `${history}?${query}&from=${Date.now() - span}`)));
    }
    // The step of a reading of statistics is in seconds.
    for (const route of routes) {
      releases.push(share(`${statsBase}statistics/${route} ${named}`, still ? once : (got) => clamp((got?.step || 0) * 1000, 30000, 300000), (got, why, stale) => { answers.set(route, { got, why, stale }); show(); }, box,
        () => pathOf(route, ...(fixed || [Date.now() - span, null]), statsBase)));
    }
  };
  const zoomTo = (range) => { zoom = range; back.hidden = !range; read(); };
  /** The wheel: shown at once of the values there are, read anew when it rests. Passing the chart's own length ends the zoom. */
  const wheel = (factor, time) => {
    const own = ownSpan();
    const now = Date.now();
    const end = win?.end ?? now;
    const [a, b] = zoom || [end - own, end];
    const long = Math.round(clamp((b - a) * factor, ZOOM_LEAST, RANGES.year[1]));
    if (long === b - a) return;
    if (zoom && (b - a < own) !== (long < own)) zoom = null;
    else {
      const to = Math.min(now, Math.round(time + ((b - time) / (b - a)) * long));
      zoom = [to - long, to];
    }
    back.hidden = !zoom;
    letGo(); // an answer of the time before would draw that again
    drawing.window(...(zoom || [end - own, end]));
    clearTimeout(resting);
    resting = setTimeout(read, 250);
  };
  const drawing = chart(host, {
    look: w.look || 'line',
    name: w.label || 'Chart',
    keys: !editing,
    onRange: editing ? null : (from, to) => zoomTo([from, to]),
    onPress: press,
    onWheel: editing ? null : wheel,
    onReset: editing ? null : () => { if (zoom) zoomTo(null); },
    onSize: (width) => {
      const now = clamp(Math.round(width / 100) * 50, 50, 1000);
      if (now !== asked) { asked = now; read(); }
    },
  });
  back.addEventListener('click', (e) => { e.stopPropagation(); zoomTo(null); });
  return {
    stop: () => { over = true; clearTimeout(resting); letGo(); drawing.destroy(); },
    /** The window of the time bar, or null: live. Another one lets a dragged stretch go. */
    look: (at) => {
      if (!at === !win && at?.span === win?.span && at?.end === win?.end) return;
      win = at ? { span: at.span, end: at.end } : null;
      back.textContent = win ? 'Zoom out' : 'Back to live'; // back to the window of the bar, which is not live
      zoomTo(null);
    },
    mark: (time) => drawing.mark(time),
  };
}

/**
 * One widget as the Viewing mode draws it; `editing` draws it as a preview: nothing pressed, no picture loaded again.
 * One with a history has `look(at)` ({ span, end, moment } of the time bar, null: live) and a chart `mark(moment)`.
 */
function drawWidget(w, { editing = false, points = 'points', history = 'xrules/storage/history', statsBase = '', press = null } = {}) {
  const box = h('div', { class: `dw dw-${w.kind}`, style: `left:${(w.x / COLS) * 100}%;top:${(w.y / ROWS) * 100}%;width:${(w.w / COLS) * 100}%;height:${(w.h / ROWS) * 100}%` });
  const stops = [];
  let look;
  let mark;
  // No title is an empty text: append() would write a null as "null".
  const title = (text) => (text ? h('div', { class: 'dw-title' }, text) : '');
  if (w.kind === 'button') {
    const b = h('button', { type: 'button', class: `dw-button c-${w.colour} s-${w.size || 'small'}`, title: doesWords(w.action) }, w.text);
    if (!editing) b.addEventListener('click', (e) => { e.stopPropagation(); press(w, b); });
    else b.tabIndex = -1;
    box.append(b);
  } else if (w.kind === 'clock') {
    const time = h('div', { class: `dw-time s-${w.size || 'small'}` });
    const day = h('div', { class: 'dw-sub' });
    const paint = () => { const now = new Date(); time.textContent = when(now, w.seconds ? 'time' : 'minute'); day.textContent = [w.date ? when(now, 'weekday') : '', w.note].filter(Boolean).join(' · '); day.dataset.tip = day.textContent; };
    paint();
    if (!editing) { const t = setInterval(paint, 1000); stops.push(() => clearInterval(t)); }
    box.append(time, day);
  } else if (w.kind === 'alarms') {
    const list = h('div', { class: 'dw-list' }, h('div', { class: 'dw-sub' }, 'Reading…'));
    box.append(title('Alarms'), list);
    const show = (alarms) => {
      const rows = alarms.sort((a, b) => (a.priority?.level ?? 9) - (b.priority?.level ?? 9) || String(b.time).localeCompare(String(a.time))).slice(0, w.most);
      list.replaceChildren(...(rows.length ? rows.map((a) => h('button', { type: 'button', class: `dw-alarm p${a.priority?.level ?? 0}`, onclick: (e) => { e.stopPropagation(); if (!editing) openInViewing(`alarm/${a.id}`); } },
        h('span', { class: 'dw-dot' }), h('span', { class: 'dw-grow' }, [a.name, a.source].filter(Boolean).join(' – ')), h('span', { class: 'dw-sub' }, when(a.time, 'minute')))) : [h('div', { class: 'dw-sub' }, 'No open alarms')]));
    };
    stops.push(share('alarms?state=open', 15000, fed(list, (a) => show([...(a.alarms || [])]))));
  } else if (w.kind === 'state') {
    const list = h('div', { class: 'dw-list' }, h('div', { class: 'dw-sub' }, 'Reading…'));
    box.append(title(w.of === 'cameras' ? 'Cameras' : 'Recording servers'), list);
    const line = (tone, iconName, text) => h('div', { class: `dw-state t-${tone}` }, icon(iconName), h('span', { class: 'dw-grow', 'data-tip': text }, text));
    const show = (s) => {
      if (!s?.ready) { list.replaceChildren(h('div', { class: 'dw-sub' }, 'Reading…')); return; }
      const c = s.counts;
      if (w.of === 'cameras') list.replaceChildren(...[line('ok', 'done', `${c.online} online`), c.offline ? line('bad', 'error', `${c.offline} offline`) : null, c.unlicensed ? line('warn', 'error', `${c.unlicensed} not licensed`) : null, line('off', 'pulse', `${c.recording} recording`)].filter(Boolean));
      else if (!s.recorders) list.replaceChildren(h('div', { class: 'dw-sub' }, 'Not for your role')); // viewing only
      else list.replaceChildren(...s.recorders.map((r) => line(r.ok ? 'ok' : 'bad', r.ok ? 'done' : 'error', `${r.name}${r.ok ? '' : ' – not connected'}`)));
    };
    stops.push(share('status/system', 15000, fed(list, show)));
  } else if (w.kind === 'io') {
    // Read every 15 s, one reading for every widget of the page that names the same inputs and outputs. What the user may not
    // read, or what Milestone no longer lists, the service leaves out, and so does the widget.
    // Each one a tile: its icon in the colour of its state, its name below, the state in words under it (never colour alone).
    const list = h('div', { class: 'dw-tiles' }, h('div', { class: 'dw-sub' }, 'Reading…'));
    box.append(list);
    const devices = w.devices || [];
    const show = (s) => {
      const by = new Map((s?.items || []).map((x) => [String(x.id).toLowerCase(), x]));
      const lines = devices.filter((d) => by.has(d.id)).map((d) => {
        const x = by.get(d.id);
        const [tone, word] = IO_STATES[x.state] || IO_STATES.unavailable;
        const name = x.name || d.name || '';
        return h('div', { class: `dw-tile t-${tone}`, 'data-tip': [name, x.reason ? `${word}: ${x.reason}` : word].join(' – '), 'aria-label': [name, word, x.reason].filter(Boolean).join(', ') },
          icon(tone === 'na' ? 'unavailable' : d.kind === 'output' ? (x.state === 'active' ? 'toggleon' : 'toggleoff') : (x.state === 'active' ? 'radioon' : 'radiooff')), h('span', { class: 'dw-tile-name' }, name), h('span', { class: 'dw-tile-word' }, word));
      });
      list.replaceChildren(...(lines.length ? lines : [h('div', { class: 'dw-sub' }, 'Nothing to show')]));
    };
    if (devices.length) stops.push(share(`status/io?ids=${devices.map((d) => encodeURIComponent(d.id)).join(',')}`, 15000, fed(list, show)));
    else list.replaceChildren(h('div', { class: 'dw-sub' }, editing ? 'No inputs or outputs chosen' : 'Nothing to show'));
  } else if (w.kind === 'point') {
    const body = h('div', { class: 'dw-point-body' }, h('div', { class: 'dw-sub' }, w.point ? 'Reading…' : 'No data point chosen'));
    box.append(body);
    let release = null;
    let moment = null; // of the time bar; null: live
    let waits = false; // the answer of that moment has not come
    const take = (got, why, stale) => {
      waits = false;
      box.classList.remove('dw-turning');
      if (why) { body.replaceChildren(h('div', { class: 'dw-sub dw-said' }, why)); return; }
      const all = pointsById(got);
      const p = (stale ? asOld(all, stale) : all).get(w.point);
      markOld(body, p || {}).replaceChildren(...(p ? drawPoint(w, p) : [h('div', { class: 'dw-sub dw-said' }, POINT_GONE)]));
    };
    const read = () => {
      release?.();
      release = moment === null ? share(points, 5000, take, box) : share(`${points}?at=${moment}`, once, take, box);
    };
    if (w.point) {
      read();
      stops.push(() => release?.());
      look = (at) => {
        const next = at ? at.moment : null;
        if (next === moment) return;
        moment = next;
        waits = true;
        box.classList.add('dw-turning'); // what stands there is of another moment until the answer has come
        read();
      };
      // While the handle is dragged nothing is read: what stands there is of the moment before.
      mark = (at) => box.classList.toggle('dw-turning', at !== moment || waits);
    }
  } else if (w.kind === 'chart') {
    const drawn = chartWidget(w, box, { history, statsBase, editing, press });
    stops.push(drawn.stop);
    ({ look, mark } = drawn);
  } else if (w.kind === 'image') {
    const bad = w.picture ? '' : addressError(w.url);
    if (bad) box.append(title(w.title), h('div', { class: 'dw-sub dw-said' }, icon('image'), w.url ? bad : 'No picture yet'));
    else if (w.picture) {
      box.append(h('img', { class: 'dw-img', alt: w.title || 'Picture', src: w.picture }));
      if (w.title) box.append(h('div', { class: 'dw-host' }, w.title));
    } else {
      const img = h('img', { class: 'dw-img', alt: w.title || hostOf(w.url), referrerpolicy: 'no-referrer' });
      // The editor draws its widgets anew at every change: there the address is taken as it is, so the browser's cache answers.
      const load = () => { if (editing) { img.src = w.url; return; } const u = new URL(w.url); u.searchParams.set('_', Date.now()); img.src = u.toString(); };
      load();
      if (!editing) { const t = setInterval(() => { if (!document.hidden) load(); }, w.every * 1000); stops.push(() => clearInterval(t)); }
      box.append(img, h('div', { class: 'dw-host' }, w.title || hostOf(w.url)));
    }
  }
  return { el: box, stop: () => stops.forEach((s) => s()), look, mark };
}

/** A dashboard as the Viewing mode draws it, filling its place. `press(time)`: a chart was pressed. */
function dashboardCell(d, id, press) {
  const list = (d?.widgets || []).filter((w) => KINDS[w.kind]);
  const widgets = list.map((w) => drawWidget(w, { points: `viewing/dashboards/${encodeURIComponent(id)}/points`, history: `viewing/dashboards/${encodeURIComponent(id)}/history`, statsBase: `viewing/dashboards/${encodeURIComponent(id)}/`, press }));
  const board = h('div', { class: 'dash' }, widgets.map((w) => w.el));
  if (!widgets.length) board.append(h('div', { class: 'vw-empty' }, 'An empty dashboard'));
  const el = h('div', { class: 'dash-fit' }, board);
  return {
    el,
    history: list.some((w) => w.kind === 'chart' || w.kind === 'point'),
    /** The widgets with a history as `at` of the time bar says (null: live); the others are dimmed meanwhile. */
    look: (at) => { board.classList.toggle('past', !!at); for (const w of widgets) { w.look?.(at); w.mark?.(at ? at.moment : null); } },
    mark: (moment) => { for (const w of widgets) w.mark?.(moment); },
    destroy: () => widgets.forEach((w) => w.stop()),
  };
}

/** The button "Look back" of a dashboard in a tab of its own and, under the dashboard in `host`, its time bar. */
function lookBackOf(host, cell, kept) {
  const button = h('button', { type: 'button', class: 'vw-tool' }, icon('history'));
  host.append(h('div', { class: 'vw-tools' }, button));
  // The marked line of the charts follows the moment at once; what is read follows once it stands still.
  return lookBack(button, host, kept, { moment: (value) => cell.mark(value.moment), show: (value) => cell.look(value) });
}

/**
 * A dashboard named by its id (a tab, a cell of a view): read and drawn; gone or not shared, it says so. `kept` is given
 * for one in a tab of its own, which can be looked back at: an object of the tab whose `look` this writes.
 */
export function dashboardShown(id, kept = null) {
  const el = h('div', { class: 'dash-host' });
  let shown = null;
  let back = null;
  let over = false;
  const say = (text) => el.replaceChildren(h('div', { class: 'vw-empty' }, icon('widgets'), text));
  get(`viewing/dashboards/${encodeURIComponent(id)}`).then((d) => {
    if (over) return;
    shown = dashboardCell(d, id, kept ? (time) => back?.set(time) : null); // a press in a chart puts the moment of the time bar
    el.replaceChildren(shown.el);
    if (kept && shown.history) back = lookBackOf(el, shown, kept);
  }).catch((e) => { if (!over) say(e.status === 404 ? 'This dashboard is gone.' : e.status === 403 ? 'This dashboard is not shared with you.' : e.message); });
  return { el, destroy: () => { over = true; back?.stop(); shown?.destroy(); } };
}

/** Whether a place on the grid is free of the other widgets (`but` is the one that moves). */
function fits(widgets, at, but = null) {
  // A widget already smaller than its least size (made before there was one) may still move and grow, not shrink further.
  const k = KINDS[(but || at).kind] || {};
  const [minW, minH] = [Math.min(k.minW || 1, but?.w ?? Infinity), Math.min(k.minH || 1, but?.h ?? Infinity)];
  if (at.x < 0 || at.y < 0 || at.w < Math.max(1, minW) || at.h < Math.max(1, minH) || at.x + at.w > COLS || at.y + at.h > ROWS) return false;
  return widgets.every((o) => o === but || at.x >= o.x + o.w || o.x >= at.x + at.w || at.y >= o.y + o.h || o.y >= at.y + at.h);
}
/** The first free place for a new widget: its own size, else smaller ones. */
function freePlace(widgets, kind) {
  const k = KINDS[kind];
  for (const [w, hh] of [[k.w, k.h], [Math.max(k.minW, Math.ceil(k.w / 2)), Math.max(k.minH, Math.ceil(k.h / 2))], [k.minW, k.minH]]) {
    for (let y = 0; y + hh <= ROWS; y++) for (let x = 0; x + w <= COLS; x++) if (fits(widgets, { kind, x, y, w, h: hh })) return { x, y, w, h: hh };
  }
  return null;
}

/**
 * The editor of a dashboard, on its page: the canvas, Add widget into the first free place, drag, the corner,
 * keys, the settings of the chosen widget. `changed(widgets)` is told every change. Answers { el, tools, widgets(),
 * load(widgets), check(), stop() }: `check()` says why a widget cannot be kept as it is, or ''. Kinds no longer offered
 * (an audio stream of an earlier build) are left out, and go at the next save.
 */
export function dashboardEditor(start, { changed: told = () => {} } = {}) {
  const known = (list) => structuredClone(list || []).filter((w) => KINDS[w.kind]);
  let widgets = known(start);
  let drawn = [];
  let chosen = null;
  const canvas = h('div', { class: 'dash dash-edit', style: `--ar:${RATIO}` });
  const side = h('div', { class: 'dash-side' });
  const wrap = h('div', { class: 'dash-canvas-wrap' }, canvas);
  const add = h('button', { type: 'button', class: 'pill' }, icon('plus'), 'Add widget');
  const remove = h('button', { type: 'button', class: 'pill', disabled: true }, 'Remove widget');
  const changed = () => told(structuredClone(widgets));
  const paint = () => {
    drawn.forEach((d) => d.stop());
    drawn = [];
    canvas.replaceChildren(...widgets.map((w) => {
      const d = drawWidget(w, { editing: true });
      drawn.push(d);
      const { el } = d;
      el.classList.toggle('chosen', w === chosen);
      el.tabIndex = 0;
      el.append(h('span', { class: 'dw-grip', 'aria-hidden': 'true' }));
      el.addEventListener('pointerdown', (e) => grab(e, w, e.target.classList.contains('dw-grip')));
      el.addEventListener('keydown', (e) => keys(e, w));
      el.addEventListener('focus', () => { if (chosen !== w) choose(w, true); });
      return el;
    }));
    remove.disabled = !chosen;
  };
  const choose = (w, keep = false) => {
    chosen = w;
    side.replaceChildren(...(w ? settingsOf(w, () => { paint(); changed(); }) : [h('div', { class: 'dw-sub' }, 'Choose a widget to change it.')]));
    if (!keep) { paint(); canvas.querySelector('.dw.chosen')?.focus(); } else for (const el of canvas.children) el.classList.toggle('chosen', widgets[[...canvas.children].indexOf(el)] === w);
    remove.disabled = !w;
  };
  // A widget moved or sized by the pointer, by whole squares of the grid; it goes only where nothing else is.
  const grab = (e, w, size) => {
    if (e.button !== 0) return;
    e.preventDefault();
    choose(w);
    const r = canvas.getBoundingClientRect();
    const [sx, sy] = [r.width / COLS, r.height / ROWS];
    const from = { ...w, px: e.clientX, py: e.clientY };
    let moved = false;
    const move = (m) => {
      const dx = Math.round((m.clientX - from.px) / sx);
      const dy = Math.round((m.clientY - from.py) / sy);
      // Where the pointer asks for is taken when it is free; else the widget slides along the other one, across or down only,
      // so that a large widget does not stop dead at the first neighbour it touches.
      const want = size ? { x: from.x, y: from.y, w: from.w + dx, h: from.h + dy } : { x: from.x + dx, y: from.y + dy, w: from.w, h: from.h };
      const across = size ? { ...want, h: w.h } : { ...want, y: w.y };
      const down = size ? { ...want, w: w.w } : { ...want, x: w.x };
      const at = [want, across, down].find((a) => fits(widgets, a, w));
      if (at && (at.x !== w.x || at.y !== w.y || at.w !== w.w || at.h !== w.h)) { Object.assign(w, at); moved = true; paint(); }
    };
    // Captured by the canvas, which stays while the widgets are drawn anew; ended by a release, a cancel or a lost capture.
    try { canvas.setPointerCapture(e.pointerId); } catch { /* the pointer is gone already */ }
    const up = () => {
      canvas.removeEventListener('pointermove', move);
      for (const t of ['pointerup', 'pointercancel', 'lostpointercapture']) canvas.removeEventListener(t, up);
      try { canvas.releasePointerCapture(e.pointerId); } catch { /* released already */ }
      canvas.querySelector('.dw.chosen')?.focus();
      if (moved) changed();
    };
    canvas.addEventListener('pointermove', move);
    for (const t of ['pointerup', 'pointercancel', 'lostpointercapture']) canvas.addEventListener(t, up);
  };
  // Arrows move, Shift with arrows sizes, Delete removes.
  const keys = (e, w) => {
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (d) {
      e.preventDefault();
      const at = e.shiftKey ? { x: w.x, y: w.y, w: w.w + d[0], h: w.h + d[1] } : { x: w.x + d[0], y: w.y + d[1], w: w.w, h: w.h };
      if (fits(widgets, at, w)) { Object.assign(w, at); paint(); canvas.querySelector('.dw.chosen')?.focus(); changed(); }
    } else if (e.key === 'Delete') { e.preventDefault(); e.stopPropagation(); drop(); }
  };
  const drop = () => { if (!chosen) return; widgets.splice(widgets.indexOf(chosen), 1); choose(null); paint(); changed(); };
  add.addEventListener('click', () => {
    const r = add.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, Object.entries(KINDS).map(([kind, k]) => ({ label: k.word, icon: k.icon, run: () => {
      const at = freePlace(widgets, kind);
      if (!at) { toast(`There is no free space for the widget “${k.word}”. Make some room first.`, { kind: 'warn' }); return; }
      const w = { id: Math.random().toString(16).slice(2, 10), kind, ...at, ...fresh(kind) };
      widgets.push(w);
      choose(w);
      changed();
    } })));
  });
  remove.addEventListener('click', drop);
  paint();
  choose(null, true);
  const el = h('div', { class: 'dash-editor' }, h('div', { class: 'dash-work' }, wrap, side));
  return {
    el,
    /** Add widget and Remove widget, for the head row of the page. */
    tools: [add, remove],
    widgets: () => structuredClone(widgets),
    /** What was saved or discarded: drawn anew, the chosen one let go. */
    load: (list) => { widgets = known(list); choose(null, true); paint(); },
    stop: () => { drawn.forEach((d) => d.stop()); drawn = []; },
    check: () => { for (const w of widgets) { const why = whyNot(w); if (why) { choose(w); return why; } } return ''; },
  };
}

/** What a new widget of a kind holds before it is set. */
function fresh(kind) {
  return { button: { text: 'Button', size: 'small', colour: 'grey', ask: '', action: null }, clock: { size: 'small', note: '', seconds: false, date: true }, alarms: { most: 6 }, state: { of: 'recorders' }, io: { devices: [] }, point: { point: '', label: '', decimals: 0 }, chart: { points: [], look: 'line', range: 'day', label: '' }, image: { url: '', picture: '', title: '', every: 30 } }[kind];
}

/** Why a widget cannot be kept as it is, or ''. */
function whyNot(w) {
  if (w.kind === 'button') return !w.text?.trim() ? 'A button needs its text.' : !w.action?.id ? `The button “${w.text}” needs something to do.` : '';
  if (w.kind === 'point') return w.point ? lookProblem(w) : 'A data point widget needs a data point.';
  if (w.kind === 'chart') return linesOf(w.points || [], statsOf(w)) ? '' : 'A chart needs at least one data point or statistic.';
  if (w.kind === 'io') return w.devices?.length ? '' : 'An inputs and outputs widget needs at least one input or output.';
  if (w.kind === 'image') return w.picture ? '' : addressError(w.url) && `${KINDS[w.kind].word}: ${addressError(w.url)}`;
  return '';
}

/** The fields of the chosen widget. */
function settingsOf(w, changed) {
  const text = (label, key, most, more = {}, on = 'input') => { const f = h('ak-field', { label, value: w[key] ?? '', maxlength: String(most), ...more }); f.addEventListener(on, () => { w[key] = f.value; changed(); }); return f; };
  const toggle = (label, key) => { const s = h('ak-switch', { checked: w[key] || null }, label); s.addEventListener('change', () => { w[key] = s.checked; changed(); }); return s; };
  const head = h('div', { class: 'cap' }, KINDS[w.kind].word);
  const sized = () => {
    const s = h('ak-seg', { label: 'Text size', value: w.size || 'small' }, h('option', { value: 'small' }, 'Small'), h('option', { value: 'medium' }, 'Medium'), h('option', { value: 'large' }, 'Large'));
    s.addEventListener('change', () => { w.size = s.value; changed(); });
    return [h('label', { class: 'ak-fl' }, 'Text size'), s];
  };
  if (w.kind === 'button') {
    const colours = h('div', { class: 'dash-colours', role: 'radiogroup', 'aria-label': 'Colour' }, COLOURS.map(([c, word]) => h('button', { type: 'button', class: `dash-colour c-${c}`, role: 'radio', 'aria-checked': String(w.colour === c), 'aria-label': word, title: word,
      onclick: (e) => { w.colour = c; for (const b of e.currentTarget.parentElement.children) b.setAttribute('aria-checked', String(b === e.currentTarget)); changed(); } })));
    const what = h('ak-select', { label: 'When pressed', value: w.action ? (w.action.kind === 'event' ? 'event' : w.action.how) : '', placeholder: 'Choose…' }, ACTIONS.map(([v, t]) => h('option', { value: v }, t)));
    const targetName = h('span', { class: 'nm' }, w.action?.name || 'Choose…');
    const target = h('button', { type: 'button', class: 'pill dash-target', 'data-tip': w.action?.name || null }, targetName);
    const pick = async () => {
      const kind = what.value;
      if (!kind) return;
      const event = kind === 'event';
      let items;
      try { items = event ? (await get('events/userevents')).items || [] : (await get('devices/outputs')).devices || []; } catch (e) { toast(e.message, { kind: 'bad' }); return; }
      const got = await pickDialog({ title: event ? 'User-defined event' : 'Output', many: false, need: 'Choose one.', items: items.map((x) => ({ id: String(x.id).toLowerCase(), name: x.name || x.displayName || x.id, icon: event ? 'bell' : 'output', off: x.enabled === false })) });
      if (!got?.length) return;
      w.action = event ? { kind: 'event', id: got[0].id, name: got[0].name } : { kind: 'output', id: got[0].id, how: kind, name: got[0].name };
      targetName.textContent = got[0].name;
      target.dataset.tip = got[0].name;
      changed();
    };
    what.addEventListener('change', () => { if (w.action && (what.value === 'event') !== (w.action.kind === 'event')) { w.action = null; targetName.textContent = 'Choose…'; delete target.dataset.tip; } else if (w.action?.kind === 'output') w.action.how = what.value; changed(); pick(); });
    target.addEventListener('click', pick);
    return [head, text('Text', 'text', 60), ...sized(), h('label', { class: 'ak-fl' }, 'Colour'), colours, what, target, text('Ask first', 'ask', 200, { placeholder: 'No question' })];
  }
  if (w.kind === 'clock') return [head, ...sized(), text('Text under the time', 'note', 200), toggle('Seconds', 'seconds'), toggle('Date', 'date')];
  if (w.kind === 'alarms') {
    const most = h('ak-select', { label: 'Alarms shown', value: String(w.most) }, [3, 4, 6, 8, 10, 15, 20].map((n) => h('option', { value: String(n) }, String(n))));
    most.addEventListener('change', () => { w.most = Number(most.value); changed(); });
    return [head, most];
  }
  if (w.kind === 'state') {
    const of = h('ak-select', { label: 'Shows', value: w.of }, h('option', { value: 'recorders' }, 'Recording servers'), h('option', { value: 'cameras' }, 'Cameras'));
    of.addEventListener('change', () => { w.of = of.value; changed(); });
    return [head, of];
  }
  if (w.kind === 'io') {
    const names = h('div', { class: 'dash-col dash-gap' });
    const paintNames = () => names.replaceChildren(...(w.devices.length ? w.devices.map((d) => h('div', { class: 'dw-state t-off' }, icon(d.kind === 'output' ? 'output' : 'input'), h('span', { class: 'dw-grow', 'data-tip': d.name || null }, d.name))) : [h('div', { class: 'dw-sub' }, 'None chosen')]));
    const choose = async () => {
      let inputs; let outputs;
      try { [inputs, outputs] = await Promise.all([get('devices/inputs'), get('devices/outputs')]); } catch (e) { toast(e.message, { kind: 'bad' }); return; }
      const row = (x, kind) => ({ id: String(x.id).toLowerCase(), name: x.name || x.id, icon: kind, group: kind === 'output' ? 'Outputs' : 'Inputs', off: x.enabled === false, kind });
      const items = [...(inputs.devices || []).map((x) => row(x, 'input')), ...(outputs.devices || []).map((x) => row(x, 'output'))];
      const kindOf = new Map(items.map((x) => [x.id, x.kind]));
      const got = await pickDialog({ title: 'Inputs and outputs', primary: 'Choose', need: 'Tick at least one.', placeholder: 'Search inputs and outputs…', label: 'Inputs and outputs', items,
        picked: new Set(w.devices.map((d) => d.id)), pickedFirst: true,
        run: (chosen) => { if (chosen.length > DEVICES_AT_MOST) throw new Error(`A widget shows at most ${DEVICES_AT_MOST} inputs and outputs.`); } });
      if (!got) return;
      const before = new Map(w.devices.map((d) => [d.id, d]));
      w.devices = got.map((x) => ({ kind: kindOf.get(x.id) || before.get(x.id)?.kind || 'input', id: x.id, name: x.name || before.get(x.id)?.name || '' }));
      paintNames();
      changed();
    };
    paintNames();
    return [head, h('button', { type: 'button', class: 'pill', onclick: choose }, icon('output'), 'Choose inputs and outputs…'), names, h('div', { class: 'dw-sub' }, 'Read every 15 seconds.')];
  }
  if (w.kind === 'point') {
    const name = h('span', { class: 'nm' }, w.point ? 'Data point' : 'Choose a data point…');
    const target = h('button', { type: 'button', class: 'pill dash-target' }, icon('database'), name);
    const named = (text) => { name.textContent = text; target.dataset.tip = text; };
    const looks = h('div', {});
    const offer = (p) => looks.replaceChildren(...(!p ? [] : mayUse(kindOf(p), 'dashboard') ? [lookFields(w, kindOf(p), changed)] : [h('div', { class: 'dw-sub dw-said' }, refusedSays(kindOf(p), shownName(p)))]));
    if (w.point) readPoints().then((list) => { const p = list.find((x) => String(x.id).toLowerCase() === w.point); named(shownName(p) || POINT_GONE); offer(p); }, () => {});
    target.addEventListener('click', async () => {
      const p = await pickPoint(w.point, { use: 'dashboard' });
      if (!p) return;
      w.point = p.id;
      named(shownName(p));
      fitLook(w, kindOf(p));
      offer(p);
      changed();
    });
    return [head, target, text('Label', 'label', 60), looks];
  }
  if (w.kind === 'chart') {
    w.points ||= [];
    const names = h('div', { class: 'dash-col dash-gap' });
    let known = null; // id -> name of the data points, once read
    const things = new Map(); // `kind:id` -> name of what statistics are of
    let thingsRead = false;
    let choosing = false; // the chooser of statistics is open
    const row = (iconName, name, remove) => h('div', { class: 'dw-state t-off' }, icon(iconName), h('span', { class: 'dw-grow', 'data-tip': name }, name),
      h('button', { type: 'button', class: 'pill icon tiny', 'aria-label': `Remove ${name}`, 'data-tip': 'Remove', onclick: () => { remove(); paintNames(); changed(); } }, icon('close')));
    const setStats = (list) => { if (list.length) w.stats = list; else delete w.stats; };
    const paintNames = () => names.replaceChildren(
      ...w.points.map((id) => row('database', known ? known.get(id) || POINT_GONE : 'Data point', () => { w.points = w.points.filter((x) => x !== id); })),
      ...statsOf(w).flatMap((source) => (source.of || [null]).map((id) => {
        const { kind } = MEASURES[source.what];
        const one = THINGS[kind]?.one;
        const thing = id === null ? null : things.get(`${kind}:${id}`) ?? (thingsRead ? `This ${one} is gone.` : one[0].toUpperCase() + one.slice(1));
        return row('chart', lineName(source.what, thing), () => {
          const of = source.of?.filter((x) => x !== id);
          setStats(statsOf(w).flatMap((x) => (x !== source ? [x] : of?.length ? [{ what: x.what, of }] : [])));
        });
      })));
    const add = h('button', { type: 'button', class: 'pill' }, icon('database'), 'Add data points…');
    const named = (list) => { known = new Map(list.map((p) => [String(p.id).toLowerCase(), shownName(p)])); paintNames(); };
    add.addEventListener('click', async () => {
      const chosen = await pickPoint('', { use: 'dashboard', many: true, title: 'Data points', primary: 'Add', fits: (p) => !w.points.includes(String(p.id).toLowerCase()),
        ...(w.points.length ? { none: 'There is no further data point to add.' } : {}),
        run: (ids) => { if (linesOf(w.points, statsOf(w)) + ids.length > SERIES_AT_MOST) throw new Error(`A chart shows at most ${SERIES_AT_MOST} lines.`); } });
      if (!chosen) return;
      for (const p of chosen) { w.points.push(p.id); known?.set(p.id, shownName(p)); }
      paintNames();
      changed();
    });
    // Statistics: the menu and the chooser of the page Statistics.
    const has = (what) => statsOf(w).some((x) => x.what === what && !x.of);
    const taken = (more) => {
      const next = withSources(statsOf(w), more);
      if (linesOf(w.points, next) > SERIES_AT_MOST) throw new Error(`A chart shows at most ${SERIES_AT_MOST} lines.`);
      return next;
    };
    const put = (more) => {
      try { setStats(taken(more)); } catch (e) { toast(e.message, { kind: 'warn' }); return; }
      paintNames();
      changed();
    };
    const pick = async (what) => {
      const { kind } = MEASURES[what];
      if (!kind) { put([{ what, of: null }]); return; }
      if (choosing) return;
      choosing = true;
      const now = Date.now();
      const got = await chooseThings(what, { offerAll: !has(what), from: now - RANGES.day[1], to: now, gone: () => !names.isConnected, refuse: taken });
      choosing = false;
      if (!got) return;
      for (const [id, name] of got.names) things.set(`${kind}:${id}`, name);
      put(got.sources);
    };
    const statistics = h('button', { type: 'button', class: 'pill', 'aria-haspopup': 'menu' }, icon('chart'), 'Add statistics…');
    statistics.addEventListener('click', () => addMenu(statistics, has, pick));
    paintNames();
    if (w.points.length) readPoints().then(named, () => {});
    else known = new Map();
    const parts = [...new Set(statsOf(w).filter((x) => x.of).map((x) => (MEASURES[x.what].kind === 'cam' ? 'cameras' : 'recorders')))];
    if (parts.length) {
      Promise.all(parts.map((part) => get(pathOf(part, Date.now() - RANGES.day[1], null)))).then((got) => {
        for (const [key, name] of got.flatMap(namesIn)) things.set(key, name);
        thingsRead = true;
        paintNames();
      }, () => {});
    }
    const select = (label, key, options) => {
      const el = h('ak-select', { label, value: w[key] }, options.map(([v, t]) => h('option', { value: v }, t)));
      el.addEventListener('change', () => { w[key] = el.value; changed(); });
      return el;
    };
    const legend = h('ak-check', { checked: w.hideLegend ? null : true }, 'Show the legend');
    legend.addEventListener('change', () => { if (legend.checked) delete w.hideLegend; else w.hideLegend = true; changed(); });
    return [head, h('div', { class: 'dash-adds' }, add, statistics), names, select('Look', 'look', CHART_LOOKS), select('Time', 'range', Object.entries(RANGES).map(([v, [t]]) => [v, t])), text('Label', 'label', 60), legend];
  }
  // An image: a picture uploaded into the dashboard (kept by the service, shown without any other site), or an address.
  const from = h('ak-seg', { label: 'Picture', value: w.picture || !w.url ? 'upload' : 'address' }, h('option', { value: 'upload' }, 'Uploaded'), h('option', { value: 'address' }, 'From an address'));
  const part = h('div', { class: 'dash-col dash-gap' });
  const file = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/webp,image/gif', hidden: true });
  file.addEventListener('change', async () => {
    const f = file.files?.[0];
    file.value = '';
    if (!f) return;
    try { w.picture = await shrunk(f); w.url = ''; changed(); drawPart(); } catch (e) { toast(e.message, { kind: 'bad' }); }
  });
  const drawPart = () => {
    if (from.value === 'upload') {
      part.replaceChildren(file, h('button', { type: 'button', class: 'pill', onclick: () => file.click() }, icon('image'), w.picture ? 'Another picture…' : 'Choose a picture…'));
      return;
    }
    const url = text('Address', 'url', 2000, { placeholder: 'https://' }, 'change'); // taken when it is left, not at every letter: each would be loaded
    const said = h('div', { class: 'form-error', role: 'alert' });
    const check = () => { const v = String(url.value || '').trim(); said.textContent = v ? addressError(v) : ''; said.hidden = !said.textContent; };
    url.addEventListener('input', check);
    url.addEventListener('change', check);
    check();
    const t = h('ak-select', { label: 'Loaded again every', value: String(w.every) }, [[5, '5 seconds'], [10, '10 seconds'], [30, '30 seconds'], [60, 'Minute'], [300, '5 minutes'], [900, '15 minutes'], [3600, 'Hour']].map(([v, s]) => h('option', { value: String(v) }, s)));
    t.addEventListener('change', () => { w.every = Number(t.value); changed(); });
    part.replaceChildren(url, said, t);
  };
  from.addEventListener('change', () => { if (from.value === 'address') w.picture = ''; else w.url = ''; changed(); drawPart(); });
  drawPart();
  return [head, from, part, text('Title', 'title', 60)];
}

/** A picture chosen to upload, made at most PICTURE_SIDE on its longer side and encoded small enough to keep (WebP keeps
 * transparency). Answers a data: address. */
async function shrunk(f) {
  const c = await pictureCanvas(f, PICTURE_SIDE);
  for (const q of [0.9, 0.8, 0.65, 0.5, 0.35]) {
    const url = c.toDataURL('image/webp', q);
    if (url.length * 0.75 <= PICTURE_BYTES) return url;
  }
  throw new Error('This picture is too large even when made smaller.');
}
