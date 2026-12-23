// Statistics over time (crate::statistics of the service): the page Statistics (key `statistics`, the button in the
// notch at the bottom of the Overview) and its settings (key `statsettings`, under System › OpenXClient). For administrators.
//
//   statisticsPage(main, ctx)   one card: zoom, a strip of all that is kept, and a row per source that was added
//   statisticsSettings(main, ctx)
//
// A source is one measure of one thing or of all of a kind (`MEASURES`). The rows are drawn here as SVG elements
// (never as markup text) on one time axis with one crosshair; the colours are `--st-1` to `--st-4` and `--red`.
import { h, fill, icon, when, keep, kept, debounce, bitrate, bytes, plural, toast } from './util.js';
import { get, put, del } from './api.js';
import { confirmDialog, shareBar, run, keepFocus, menuAt } from './ui.js';
import { pickDialog } from './picker.js';
import { card as settingsCard } from './sheet.js';
import { onReset } from './state.js';

const MIN = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;
/** The shortest and the longest time shown; one reading of the service holds a year at most. */
const LEAST = 4 * HOUR;
const YEAR = 365 * DAY;
/** The zoom steps between minus and plus. */
const STEPS = [['1M', 30 * DAY], ['1W', 7 * DAY], ['1D', DAY], ['4H', 4 * HOUR]];
/** The page reads again this often while its time ends now; the strip over everything less often. */
const AGAIN = 30_000;
const STRIP_AGAIN = 300_000;
/** Names a chooser shows at most. */
const NAMES = 200;
/** Rows at most. */
const SOURCES = 24;
const KEPT = 'oxc.stats.sources';
onReset(() => keep(KEPT, null));

// ---------- what can be added

const num = (v, digits = 0) => v.toLocaleString(undefined, { maximumFractionDigits: digits, minimumFractionDigits: 0 });
const ms = (v) => (v >= 1000 ? `${num(v / 1000, 1)} s` : `${num(v)} ms`);

/** The kinds of things a measure is of: what "all" is called, the ids as the service gives them. */
const KINDS = {
  cam: { all: 'All cameras', one: 'camera', many: 'Cameras', id: /^[0-9a-f-]{1,64}$/ },
  rec: { all: 'All recording servers', one: 'recording server', many: 'Recording servers', id: /^[0-9a-f-]{1,64}$/ },
  sto: { all: 'All storages', one: 'storage', many: 'Storages', id: /^[0-9a-f-]{1,64}:[0-9a-f-]{1,64}$/ },
};

const DAY_S = DAY / 1000;
const amount = (v, word) => `${num(v, 1)} ${num(v, 1) === '1' ? word : `${word}s`}`;
/** How far back recordings reach, of seconds. */
const reach = (s) => (s < 3600 ? amount(Math.round(s / 60), 'minute') : s < 2 * DAY_S ? amount(s / 3600, 'hour') : amount(s / DAY_S, 'day'));
const aMinute = (v) => `${num(v, v < 10 ? 1 : 0)} a minute`;
const whole = (word, many) => (v) => plural(Math.round(v), word, many);
const OURS = 'This service';

/**
 * `group` of the menu, `kind` of thing (none: of the whole system, then `part` is its reading and `of` what its row says),
 * `tone` of its colour, `how` it is drawn ('state' counts or stretches, 'line', 'area', 'bars'), `words(v, one)` what a
 * value says (`peak(v)`: what the highest of the scale says, where that differs). `single`: of one thing only.
 */
const MEASURES = {
  outages: { group: 'Cameras', name: 'Outages', kind: 'cam', tone: 'bad', how: 'state', words: (v, one) => (one ? (v ? 'offline' : 'online') : `${num(v)} offline`) },
  bps: { group: 'Cameras', name: 'Bit rate', kind: 'cam', tone: 'c1', how: 'line', words: bitrate },
  streams: { group: 'Cameras', name: 'Stream bit rates', kind: 'cam', single: true, tone: 'c1', how: 'line', words: bitrate },
  fps: { group: 'Cameras', name: 'Frames a second', kind: 'cam', tone: 'c3', how: 'line', words: (v) => `${num(v, 1)} frames a second` },
  used: { group: 'Cameras', name: 'Used space', kind: 'cam', tone: 'c4', how: 'area', words: bytes },
  span: { group: 'Cameras', name: 'Recording span', kind: 'cam', tone: 'c2', how: 'area', peak: reach, words: (v, one) => (one ? reach(v) : `shortest ${reach(v)}`) },
  online: { group: 'Cameras', name: 'Cameras online', part: 'cameras', of: 'All cameras', tone: 'c2', how: 'line', words: (v) => `${num(v)} online` },
  unlicensed: { group: 'Cameras', name: 'Cameras not licensed', part: 'cameras', of: 'All cameras', tone: 'bad', how: 'bars', words: (v) => `${num(v)} not licensed` },
  conn: { group: 'Recording servers', name: 'Connection', kind: 'rec', tone: 'c2', how: 'state', words: (v, one) => (one ? (v ? 'not connected' : 'connected') : `${num(v)} not connected`) },
  recorded: { group: 'Recording servers', name: 'Recorded', kind: 'rec', tone: 'c1', how: 'line', words: bitrate },
  received: { group: 'Recording servers', name: 'Received', kind: 'rec', tone: 'c3', how: 'line', words: bitrate },
  rsOnline: { group: 'Recording servers', name: 'Cameras online', kind: 'rec', tone: 'c2', how: 'line', words: (v) => `${num(v)} online` },
  rsOffline: { group: 'Recording servers', name: 'Cameras offline', kind: 'rec', tone: 'bad', how: 'bars', words: (v) => `${num(v)} offline` },
  rsAnswer: { group: 'Recording servers', name: 'Status answer time', kind: 'rec', tone: 'c4', how: 'line', words: (v, one) => (one ? ms(v) : `slowest ${ms(v)}`), peak: ms },
  usage: { group: 'Storages', name: 'Usage', kind: 'sto', tone: 'c4', how: 'area', most: 100, words: (v) => `${num(v)} %` },
  answer: { group: 'Milestone', name: 'Milestone answer time', part: 'milestone', tone: 'c3', how: 'line', words: ms },
  requests: { group: 'Milestone', name: 'Milestone requests', part: 'milestone', tone: 'c1', how: 'line', words: aMinute },
  failed: { group: 'Milestone', name: 'Milestone requests failed', part: 'milestone', tone: 'bad', how: 'bars', words: aMinute },
  wait: { group: 'Milestone', name: 'Milestone request slot wait', part: 'milestone', tone: 'c4', how: 'line', words: ms },
  held: { group: 'Milestone', name: 'Milestone requests held back', part: 'milestone', tone: 'bad', how: 'bars', words: aMinute },
  people: { group: OURS, name: 'People signed in', part: 'service', of: OURS, tone: 'c1', how: 'line', words: whole('person', 'people') },
  live: { group: OURS, name: 'Live streams', part: 'service', of: OURS, tone: 'c2', how: 'line', words: whole('stream') },
  archive: { group: OURS, name: 'Archive sessions', part: 'service', of: OURS, tone: 'c3', how: 'line', words: whole('session') },
  exports: { group: OURS, name: 'Exports writing', part: 'service', of: OURS, tone: 'c4', how: 'line', words: whole('export') },
  sent: { group: OURS, name: 'Sent to browsers', part: 'service', of: OURS, tone: 'c1', how: 'line', words: bitrate },
  cpu: { group: 'Service health', name: 'Processor', part: 'service', of: OURS, tone: 'c3', how: 'area', words: (v) => `${num(v, 1)} %` },
  memory: { group: 'Service health', name: 'Memory', part: 'service', of: OURS, tone: 'c4', how: 'line', words: (v) => `${num(v)} MB` },
  pages: { group: 'Service health', name: 'Page answer time', part: 'service', of: OURS, tone: 'c2', how: 'line', words: ms },
  warnings: { group: 'Service health', name: 'Log warnings', part: 'service', of: OURS, tone: 'c4', how: 'bars', words: aMinute },
  errors: { group: 'Service health', name: 'Log errors', part: 'service', of: OURS, tone: 'bad', how: 'bars', words: aMinute },
};

const DEFAULTS = [{ what: 'outages', of: null }, { what: 'bps', of: null }, { what: 'usage', of: null }];

/** The rows as they were left: only what is known and well formed, each once, at most `SOURCES`. */
function savedSources() {
  let list = null;
  try { list = JSON.parse(kept(KEPT, 'null')); } catch { /* not readable: the fresh page */ }
  if (!Array.isArray(list)) return DEFAULTS.map((x) => ({ ...x }));
  const out = [];
  for (const x of list) {
    const m = Object.hasOwn(MEASURES, x?.what) ? MEASURES[x.what] : null;
    if (!m) continue;
    const of = x.of ?? null;
    if (of === null ? m.single : !(m.kind && typeof of === 'string' && KINDS[m.kind].id.test(of))) continue;
    if (!out.some((y) => y.what === x.what && y.of === of)) out.push({ what: x.what, of });
  }
  return out.slice(0, SOURCES);
}

/** Which reading a source is drawn from: one reading serves every source that names it. */
const routeOf = ({ what, of }) => {
  const m = MEASURES[what];
  if (m.kind === 'cam') return of ? `cameras:${of}` : 'cameras';
  return m.kind ? 'recorders' : m.part;
};
const pathOf = (route, from, to) => {
  const [part, camera] = route.split(':');
  return `statistics/${part}?from=${Math.round(from)}&to=${Math.round(to)}${camera ? `&camera=${encodeURIComponent(camera)}` : ''}`;
};

/** The largest of several lines, point by point. */
const fullest = (lines, n) => Array.from({ length: n }, (_, i) => lines.reduce((most, l) => (l[i] === null || l[i] === undefined ? most : Math.max(most ?? 0, l[i])), null));

/**
 * What a reading holds for a source: the times `t` of its points (their beginnings) and their `step`, `values` (null
 * where nothing was written), `asked` (the frame rate asked of one camera), `spans` (when one thing was not there),
 * `streams` (a line each, `values` then the highest of them) and `kept` (seconds the camera's storage keeps).
 */
function series({ what, of }, d, since) {
  const t = d.t || [];
  const step = (d.step || 30) * 1000;
  const rec = of && MEASURES[what].kind === 'rec' ? d.recorders?.find((x) => x.id === of) : null;
  const stretches = (spans) => ({ t, step, spans: spans || [], values: t.map((at) => (at + step <= since || at > Date.now() ? null : (spans || []).some(([a, b]) => a < at + step && b > at) ? 1 : 0)) });
  if (what === 'outages' && of) return stretches(d.chosen?.outages);
  if (what === 'conn' && of) return stretches(rec?.outages);
  const values = {
    outages: () => d.offline?.bad,
    bps: () => (of ? d.chosen?.bps : d.total?.bps),
    fps: () => (of ? d.chosen?.fps : d.total?.fps),
    conn: () => d.state?.bad,
    streams: () => fullest((d.chosen?.streams || []).map((x) => x.bps), t.length),
    used: () => (of ? d.chosen?.used : d.total?.used),
    span: () => (of ? d.chosen?.span : d.total?.span),
    online: () => d.total?.online,
    unlicensed: () => d.total?.unlicensed,
    rsOnline: () => (of ? rec?.online : d.total?.online),
    rsOffline: () => (of ? rec?.offline : d.total?.offline),
    rsAnswer: () => (of ? rec?.answer : fullest((d.recorders || []).map((x) => x.answer), t.length)),
    requests: () => d.requests?.total,
    wait: () => d.wait,
    held: () => d.held,
    people: () => d.people,
    archive: () => d.viewing?.archive,
    exports: () => d.viewing?.exports,
    sent: () => d.sent,
    cpu: () => d.cpu,
    pages: () => d.pages,
    warnings: () => d.warnings,
    errors: () => d.errors,
    recorded: () => (of ? rec?.recorded : d.total?.recorded),
    received: () => (of ? rec?.received : d.total?.received),
    usage: () => (of ? d.storages?.find((x) => x.id === of)?.pct : fullest((d.storages || []).map((x) => x.pct), t.length)),
    answer: () => d.answer?.median,
    failed: () => d.requests?.failed,
    live: () => d.viewing?.live,
    memory: () => d.memory,
  }[what]() || [];
  return { t, step, values, asked: what === 'fps' && of ? d.chosen?.asked : null, streams: what === 'streams' ? d.chosen?.streams : null, kept: what === 'span' && of ? d.chosen?.keptSeconds : null };
}

// ---------- the drawing

const NS = 'http://www.w3.org/2000/svg';
function s(tag, attrs = {}, ...kids) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== null && v !== undefined) el.setAttribute(k, String(v));
  for (const k of kids.flat()) if (k !== null && k !== undefined) el.append(k);
  return el;
}
const written = (v) => v !== null && v !== undefined;
const clamp = (v, low, high) => Math.max(low, Math.min(high, v));

/** The height of a row's drawing and the lines it is drawn between. */
const [HIGH, TOP, BASE] = [78, 14, 66];

/** The drawing of a source over [from, to], `W` wide. */
function laneSvg(source, got, from, to, W) {
  const m = MEASURES[source.what];
  const x = (v) => ((v - from) / (to - from)) * W;
  const all = got.values.filter(written);
  const data = Math.max(0, ...all, ...(got.asked || []).filter(written), got.kept || 0);
  // A count begins at 1, a percentage is full at 100, a line keeps some room over its highest point.
  const most = m.most || (m.how === 'state' ? Math.max(1, data) : data > 0 ? data * 1.1 : 1);
  const y = (v) => BASE - (Math.min(v, most) / most) * (BASE - TOP);
  const g = s('svg', { class: `st-svg st-${m.tone}`, width: W, height: HIGH, viewBox: `0 0 ${W} ${HIGH}`, 'aria-hidden': 'true' },
    s('line', { class: 'st-grid', x1: 0, x2: W, y1: BASE + 0.5, y2: BASE + 0.5 }));
  if (got.spans && source.of) {
    for (const [a, b] of got.spans) {
      if (b <= from || a >= to) continue;
      const left = x(Math.max(a, from));
      g.append(s('rect', { class: 'st-block', x: left.toFixed(1), y: BASE - 44, width: Math.max(2, x(Math.min(b, to)) - left).toFixed(1), height: 44, rx: 1 }));
    }
  } else if (m.how === 'state' || m.how === 'bars') {
    got.values.forEach((v, i) => {
      if (!v) return;
      g.append(s('rect', { class: 'st-block', x: x(got.t[i]).toFixed(1), y: y(v).toFixed(1), width: Math.max(2, (got.step / (to - from)) * W - 1).toFixed(1), height: (BASE - y(v)).toFixed(1), rx: 1 }));
    });
  } else {
    // A single camera is written every 5 minutes: a line goes over the points between.
    const join = m.kind === 'cam' ? Math.max(0, Math.ceil((5 * MIN) / got.step) - 1) : 0;
    const path = (values, cls) => {
      const at = values.flatMap((v, i) => (written(v) ? [i] : []));
      let d = '';
      let stretch = '';
      const parts = [];
      at.forEach((i, n) => {
        const [px, py] = [x(Math.min(got.t[i] + got.step / 2, to)).toFixed(1), y(values[i]).toFixed(1)];
        const after = n > 0 && i - at[n - 1] <= join + 1;
        const before = n + 1 < at.length && at[n + 1] - i <= join + 1;
        d += `${after ? 'L' : 'M'}${px},${py}`;
        stretch += after ? `L${px},${py}` : `M${px},${BASE}L${px},${py}`;
        if (!before) { parts.push(`${stretch}L${px},${BASE}Z`); stretch = ''; }
        // A point without neighbours is no line: it is drawn as a dot.
        if (!after && !before) g.append(s('circle', { class: 'st-dot', cx: px, cy: py, r: 2 }));
      });
      if (m.how === 'area') g.append(s('path', { class: 'st-area', d: parts.join('') }));
      g.append(s('path', { class: cls, d }));
    };
    if (got.streams) got.streams.forEach((x, n) => path(x.bps, `st-line st-s${n}`));
    else path(got.values, 'st-line');
    if (got.asked) path(got.asked, 'st-line st-asked');
    // How long the camera's storage keeps recordings, as a thin line to compare the span with.
    if (got.kept) g.append(s('line', { class: 'st-kept', x1: 0, x2: W, y1: y(got.kept).toFixed(1), y2: y(got.kept).toFixed(1) }));
  }
  if (all.length && !(got.spans && source.of)) g.append(s('text', { x: W - 4, y: 11, 'text-anchor': 'end' }, (m.peak || m.words)(m.most || data, false)));
  g.append(s('rect', { class: 'st-sel', y: 2, height: BASE - 2, visibility: 'hidden' }), s('line', { class: 'st-cross', y1: 0, y2: HIGH, visibility: 'hidden' }));
  return g;
}

// ---------- the page

export function statisticsPage(main, { chrome }) {
  chrome({ title: 'Statistics', icon: 'chart' });
  // The time shown: `span` long (Infinity: all there is), ending at `to` (null: now, and it goes on with it).
  const spanBefore = Number(kept('oxc.stats.span'));
  let span = spanBefore > 0 ? Math.max(spanBefore, LEAST) : Infinity;
  let to = null;
  let since = Date.now() - DAY; // the oldest that is kept, once the service has said
  let sources = savedSources();
  let data = {}; // the answers of the last reading, by route
  const names = new Map(); // `kind:id` -> the name of one thing, as readings and choosers said it
  let lanes = []; // the rows shown: { source, el, small, value, draw, got }
  let cross = null; // the time under the crosshair
  let timer = null;
  let stripTimer = null;
  let asked = 0;
  let stripAsked = 0;
  let over = false;
  let choosing = false; // a chooser is open
  let points = []; // the strip: [time, width, value of the first source]
  let dragging = null; // the strip held: where in the window, and whether it moved
  let pulled = null; // a stretch dragged over a row: { el, from, id }

  const stripPlot = h('div', { class: 'st-over', tabindex: '0', role: 'group' });
  const stripSaid = h('p', { class: 'sec st-said' }); // why the strip could not be read
  const words = h('b', {});
  const long = h('small', {});
  const zoomBy = h('div', { class: 'st-seg', role: 'group', 'aria-label': 'Zoom' });
  const days = h('div', { class: 'st-days' });
  const chips = h('div', { class: 'st-chips' });
  const rows = h('div', { class: 'st-lanes' });
  const badge = h('span', { class: 'st-badge', hidden: true });

  // ----- the window of time

  const longest = () => clamp(Date.now() - since, LEAST, YEAR);
  const begins = () => Math.min(since, Date.now() - LEAST);
  function range() {
    const d = clamp(span, LEAST, longest());
    const end = to ?? Date.now();
    return [end - d, end];
  }

  /** Shows from `a` to `b`, as far as it is kept; `later`: the reading follows when the strip is let go. */
  function zoomTo(a, b, later = false) {
    const now = Date.now();
    const d = clamp(b - a, LEAST, longest());
    const from = Math.max(Math.min((a + b - d) / 2, now - d), begins());
    const nextSpan = d >= longest() ? Infinity : d;
    const nextTo = from + d >= now - Math.max(30_000, d / 100) ? null : from + d;
    if (nextSpan === span && nextTo === to) return false;
    [span, to] = [nextSpan, nextTo];
    keep('oxc.stats.span', Number.isFinite(span) ? Math.round(span) : null);
    moved(later);
    return true;
  }
  const everything = () => { span = Infinity; to = null; keep('oxc.stats.span', null); moved(); };
  const zoom = (factor, around) => { const [a, b] = range(); const mid = around ?? (a + b) / 2; zoomTo(mid - (mid - a) * factor, mid + (b - mid) * factor); };
  const shift = (part) => { const [a, b] = range(); zoomTo(a + part * (b - a), b + part * (b - a)); };
  /** A step shows that long: up to now where the window ends now, else around its middle. */
  const step = (length) => {
    const [a, b] = range();
    if (to === null) zoomTo(Date.now() - length, Date.now());
    else zoomTo((a + b - length) / 2, (a + b + length) / 2);
  };

  const soon = debounce(() => read(), 300);
  /** The window changed: what is under way writes nothing any more, and it is read once it rests. */
  function moved(later = false) {
    asked += 1;
    clearTimeout(timer);
    paintWindow();
    drawLanes();
    if (later) soon.cancel();
    else soon();
  }

  const zoomButton = (label, name, press, length = null) => h('button', { type: 'button', 'aria-label': name, dataset: { span: length }, onclick: press }, label);
  zoomBy.append(zoomButton('−', 'Zoom out', () => zoom(2)), ...STEPS.map(([label, length]) => zoomButton(label, null, () => step(length), length)), zoomButton('+', 'Zoom in', () => zoom(0.5)));

  function paintWindow() {
    const [a, b] = range();
    const d = b - a;
    const form = new Date(a).getFullYear() !== new Date().getFullYear() ? 'date' : d > 3 * DAY ? 'day' : 'short';
    long.textContent = `${d >= 1.5 * DAY ? plural(Math.round(d / DAY), 'day') : plural(Math.round(d / HOUR), 'hour')} selected`;
    words.textContent = `${when(a, form)} to ${to === null ? 'now' : when(b, form)}`;
    for (const button of zoomBy.querySelectorAll('[data-span]')) button.setAttribute('aria-pressed', String(Math.abs(Number(button.dataset.span) - d) < 1000));
    paintDays();
    drawStrip();
  }

  // ----- the header of the time shown: weeks, days or hours, and one window back and on

  const earlier = h('button', { type: 'button', class: 'st-back', 'aria-label': 'Earlier', onclick: () => shift(-1) }, icon('chevron'));
  const later = h('button', { type: 'button', 'aria-label': 'Later', onclick: () => shift(1) }, icon('chevron'));
  const cells = h('div', {});
  days.append(earlier, cells, later);
  function paintDays() {
    const [a, b] = range();
    const d = b - a;
    const [unit, hours] = d > 20 * DAY ? [7 * DAY, 0] : d > 1.5 * DAY ? [DAY, 0] : d > 12 * HOUR ? [3 * HOUR, 3] : [HOUR, 1];
    const at = new Date(a);
    if (hours) at.setHours(Math.floor(at.getHours() / hours) * hours, 0, 0, 0);
    else at.setHours(0, 0, 0, 0);
    const out = [];
    while (at.getTime() < b) {
      const begin = at.getTime();
      // By the calendar, so that a day of 23 or 25 hours stays one.
      if (hours) at.setTime(begin + unit);
      else at.setDate(at.getDate() + unit / DAY);
      const wide = Math.min(at.getTime(), b) - Math.max(begin, a);
      if (wide < unit * 0.3) continue;
      const [big, small] = hours ? [when(begin, 'minute'), when(begin, 'weekshort')] : [unit > DAY ? `Week of ${when(begin, 'day')}` : when(begin, 'weekshort'), when(begin, 'month')];
      out.push(h('span', { style: `flex-grow:${wide / unit}` }, big, h('small', {}, small)));
    }
    fill(cells, out);
  }

  // ----- the strip of all that is kept

  // Bars of the first source over everything that is kept, the days under them, and the time shown as a field with a
  // handle at each end (owner, 2026-12-23). With no source there are no bars.
  const [BARS, DAYS] = [44, 16];
  function drawStrip() {
    const [first, now] = [begins(), Date.now()];
    const [W, H] = [Math.max(100, stripPlot.clientWidth || 600), BARS + DAYS];
    const x = (v) => ((clamp(v, first, now) - first) / (now - first)) * W;
    const m = sources.length ? MEASURES[sources[0].what] : null;
    const most = m?.most || Math.max(1e-9, ...points.map((p) => p[2]).filter(written));
    const [a, b] = range();
    // One bar every 6 px: the most of what falls into it; none where nothing was written.
    const bars = new Map();
    for (const [t, wide, v] of points) {
      if (!written(v)) continue;
      const k = Math.floor(x(t + wide / 2) / 6);
      bars.set(k, Math.max(bars.get(k) ?? 0, v));
    }
    const drawn = m ? [...bars].flatMap(([k, v]) => {
      const high = m.how === 'state' || m.how === 'bars' ? (v ? 10 + 30 * (v / most) : 0) : 4 + 36 * (v / most);
      const inside = k * 6 + 4 > x(a) && k * 6 < x(b);
      return high ? [s('rect', { class: inside ? 'st-bar in' : 'st-bar', x: k * 6 + 1, y: (BARS - Math.min(high, BARS - 4)).toFixed(1), width: 4, height: Math.min(high, BARS - 4).toFixed(1), rx: 1 })] : [];
    }) : [];
    const marks = [];
    // The days where they begin; under two days the hours.
    const every = now - first > 2 * DAY ? DAY : now - first > 6 * HOUR ? 3 * HOUR : HOUR;
    const start = new Date(first);
    start.setMinutes(0, 0, 0);
    if (every === DAY) start.setHours(0);
    let last = -100;
    for (let t = start.getTime(); t < now; t += every) {
      if (t < first || x(t) - last < 70 || x(t) > W - 30) continue;
      last = x(t);
      marks.push(s('line', { class: 'st-grid', x1: last.toFixed(1), x2: last.toFixed(1), y1: BARS, y2: BARS + 4 }), s('text', { x: (last + 4).toFixed(1), y: H - 3 }, when(t, every === DAY ? 'day' : 'minute')));
    }
    const left = x(a);
    const wide = Math.max(6, x(b) - left);
    const handle = (at) => [s('rect', { class: 'st-handle', x: (at - 4).toFixed(1), y: BARS / 2 - 11, width: 8, height: 22, rx: 3 }), s('line', { class: 'st-grip', x1: at.toFixed(1), x2: at.toFixed(1), y1: BARS / 2 - 5, y2: BARS / 2 + 5 })];
    fill(stripPlot, s('svg', { class: m ? `st-${m.tone}` : null, width: W, height: H, viewBox: `0 0 ${W} ${H}`, 'aria-hidden': 'true' },
      s('line', { class: 'st-grid', x1: 0, x2: W, y1: BARS + 0.5, y2: BARS + 0.5 }), drawn, marks,
      s('rect', { class: 'st-frame', x: left.toFixed(1), y: 1, width: wide.toFixed(1), height: BARS - 2, rx: 5 }),
      handle(Math.max(4, left)), handle(Math.min(W - 4, left + wide))));
    stripPlot.setAttribute('aria-label', `Time shown: ${words.textContent}, ${long.textContent}. Left and right move it, plus and minus zoom, Home shows everything.`);
  }

  /** Which end of the field is under the pointer, within 8 px: 'from', 'to' or none. */
  const endAt = (e) => {
    const r = stripPlot.getBoundingClientRect();
    const [first, now] = [begins(), Date.now()];
    const px = (v) => ((v - first) / (now - first)) * r.width;
    const [a, b] = range();
    const at = e.clientX - r.left;
    return Math.abs(at - px(b)) <= 8 ? 'to' : Math.abs(at - px(a)) <= 8 ? 'from' : null;
  };
  const timeOnStrip = (e) => {
    const r = stripPlot.getBoundingClientRect();
    return begins() + ((e.clientX - r.left) / r.width) * (Date.now() - begins());
  };
  stripPlot.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    const t = timeOnStrip(e);
    const [a, b] = range();
    const end = endAt(e);
    const inside = t >= a && t <= b;
    dragging = { end, hold: inside ? t - a : (b - a) / 2, changed: false };
    stripPlot.setPointerCapture(e.pointerId);
    if (!end && !inside) dragging.changed = zoomTo(t - dragging.hold, t - dragging.hold + (b - a), true);
  });
  stripPlot.addEventListener('pointermove', (e) => {
    if (!dragging) { stripPlot.style.cursor = endAt(e) ? 'ew-resize' : ''; return; }
    const [a, b] = range();
    const t = timeOnStrip(e);
    // A handle moves its end, the other stays; the field itself moves as a whole.
    const went = dragging.end === 'from' ? zoomTo(Math.min(t, b - LEAST), b, true) : dragging.end === 'to' ? zoomTo(a, Math.max(t, a + LEAST), true) : zoomTo(t - dragging.hold, t - dragging.hold + (b - a), true);
    if (went) dragging.changed = true;
  });
  const letGo = () => {
    if (!dragging) return;
    const { changed } = dragging;
    dragging = null;
    if (changed) soon();
  };
  stripPlot.addEventListener('pointerup', letGo);
  stripPlot.addEventListener('pointercancel', letGo);
  stripPlot.addEventListener('lostpointercapture', letGo);
  stripPlot.addEventListener('wheel', (e) => { e.preventDefault(); if (e.deltaY) zoom(e.deltaY > 0 ? 1.25 : 0.8); }, { passive: false });
  stripPlot.addEventListener('keydown', (e) => {
    const act = { ArrowLeft: () => shift(-0.1), ArrowRight: () => shift(0.1), '+': () => zoom(0.5), '=': () => zoom(0.5), '-': () => zoom(2), Home: everything }[e.key];
    if (!act || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    act();
  });

  async function readSince() {
    try {
      const u = await get('statistics/settings');
      if (!over) since = u.since || Date.now() - DAY;
    } catch {
      // Not known how far back it goes: as far as one reading reaches. The readings themselves say what is wrong.
      if (!over) since = Date.now() - YEAR;
    }
  }

  /** The first source over everything that is kept. */
  async function readStrip() {
    clearTimeout(stripTimer);
    const mine = ++stripAsked;
    const source = sources[0];
    const got = [];
    let said = '';
    try {
      const now = Date.now();
      // One reading holds a year at most: more is read a year at a time.
      for (let a = begins(); source && a < now; a += YEAR) {
        const d = await get(pathOf(routeOf(source), a, Math.min(now, a + YEAR)));
        if (over || mine !== stripAsked) return;
        const one = series(source, d, since);
        one.t.forEach((t, i) => got.push([t, one.step, one.values[i]]));
      }
    } catch (e) {
      if (over || mine !== stripAsked) return;
      said = e.message;
    }
    points = got;
    stripSaid.textContent = said;
    drawStrip();
    stripTimer = setTimeout(stripAgain, STRIP_AGAIN);
  }
  async function stripAgain() {
    if (document.hidden) { stripTimer = setTimeout(stripAgain, STRIP_AGAIN); return; }
    await readSince();
    if (over) return;
    paintWindow();
    readStrip();
  }

  // ----- the sources: chips and rows

  const nameOf = (source) => MEASURES[source.what].name;
  const ofWhat = (source) => {
    const { kind, of } = MEASURES[source.what];
    if (!kind) return of || '';
    return source.of ? names.get(`${kind}:${source.of}`) || '…' : KINDS[kind].all;
  };

  /** The rows changed: kept, drawn anew, read, and the strip read anew where its source is another. */
  function changed(list) {
    const before = JSON.stringify(sources[0]);
    sources = list;
    keep(KEPT, JSON.stringify(sources));
    build();
    if (JSON.stringify(sources[0]) !== before) { points = []; drawStrip(); readStrip(); }
    read();
  }

  // What is a row already is not offered again (owner, 2026-12-23): not in the menu, not in the chooser.
  const added = (what, of) => sources.some((x) => x.what === what && x.of === of);

  /** Adds a row for each of `ofs` (null: all of the kind), as many as there is room for. */
  function add(what, ofs) {
    const fresh = ofs.filter((of) => !added(what, of));
    const room = Math.max(0, SOURCES - sources.length);
    if (fresh.length > room) toast(room ? `At most ${SOURCES} rows can be shown: ${room} of ${fresh.length} were added.` : `At most ${SOURCES} rows can be shown. Remove one first.`);
    if (fresh.length && room) changed([...sources, ...fresh.slice(0, room).map((of) => ({ what, of }))]);
  }

  /** Of what: all of the kind or one of it, out of what statistics were written for and is not switched off. */
  async function choose(what) {
    const m = MEASURES[what];
    const kind = KINDS[m.kind];
    const [a, b] = range();
    const items = async () => {
      const d = await get(pathOf(m.kind === 'cam' ? 'cameras' : 'recorders', a, b));
      const list = m.kind === 'cam' ? d.cameras : m.kind === 'rec' ? d.recorders : d.storages?.map((x) => ({ id: x.id, name: `${x.recorder} · ${x.name}` }));
      return (list || []).filter((x) => !added(what, x.id)).map((x) => ({ id: x.id, name: x.name }));
    };
    choosing = true;
    const got = await pickDialog({ title: `${m.name}: of which ${kind.one}`, primary: 'Add', need: 'Choose at least one.', many: true, most: NAMES, items, top: () => (m.single || added(what, null) ? [] : [{ id: 'all', name: `${kind.all}, together in one row` }]), placeholder: `Search ${kind.many.toLowerCase()}…`, empty: `No ${kind.one} matches.`, label: kind.many });
    choosing = false;
    if (over || !got?.length) return;
    // Several can be ticked: each is a row of its own; "all together" is one row beside them.
    for (const one of got) if (one.id !== 'all' && one.name) names.set(`${m.kind}:${one.id}`, one.name);
    add(what, got.map((one) => (one.id === 'all' ? null : one.id)));
  }

  function menu(e) {
    const r = e.currentTarget.getBoundingClientRect();
    const groups = [...new Set(Object.values(MEASURES).map((m) => m.group))];
    menuAt(r.left, r.bottom + 4, groups.map((group) => ({
      label: group,
      // A measure of the system has one row only; one of cameras, servers or storages still has others to choose.
      items: Object.entries(MEASURES).filter(([what, m]) => m.group === group && (m.kind || !added(what, null))).map(([what, m]) => ({ label: m.name, run: () => (m.kind ? choose(what) : add(what, [null])) })),
    })).filter((g) => g.items.length), 'Add data');
  }

  const adder = h('button', { type: 'button', class: 'st-add', 'aria-haspopup': 'menu', onclick: menu }, '+ Add data');
  const clear = h('button', { type: 'button', class: 'st-clear', onclick: () => changed([]) }, 'Remove all');
  let chipsNow = ''; // the chips are painted anew only when they say something else, so that no press on one is lost
  function paintChips() {
    const says = JSON.stringify(sources.map((source) => [source.what, source.of, ofWhat(source)]));
    if (says === chipsNow && adder.isConnected) return;
    chipsNow = says;
    const onClear = document.activeElement === clear;
    const held = chips.contains(document.activeElement) ? [...chips.querySelectorAll('button')].indexOf(document.activeElement) : -1;
    fill(chips, sources.map((source, i) => h('span', { class: `st-chip st-${MEASURES[source.what].tone}` }, h('i', {}), nameOf(source), h('small', {}, ofWhat(source)),
      h('button', { type: 'button', 'aria-label': `Remove ${nameOf(source)} ${ofWhat(source)}`.trim(), onclick: () => changed(sources.filter((_, k) => k !== i)) }, icon('close')))), adder, sources.length > 1 ? clear : null);
    if (onClear) (clear.isConnected ? clear : adder).focus({ preventScroll: true });
    else if (held >= 0) chips.querySelectorAll('button')[Math.min(held, sources.length)]?.focus({ preventScroll: true });
  }

  /** The rows anew, in the order of the chips. */
  function build() {
    cross = null;
    badge.hidden = true;
    lanes = sources.map((source) => {
      const small = h('small', {}, ofWhat(source));
      const value = h('div', { class: source.what === 'streams' ? 'st-val st-one' : 'st-val' });
      const draw = h('div', { class: 'st-draw', tabindex: '0', role: 'img' });
      const el = h('div', { class: `st-lane st-${MEASURES[source.what].tone}` }, h('div', { class: 'st-side' }, h('b', {}, nameOf(source)), small, value), draw);
      return { source, el, small, value, draw, got: null };
    });
    fill(rows, lanes.length ? [badge, lanes.map((l) => l.el)] : h('p', { class: 'sec st-empty' }, 'Nothing is added. Press Add data to choose what to see.'));
    paintChips();
    drawLanes();
  }

  function drawLanes() {
    const [a, b] = range();
    for (const lane of lanes) {
      const d = data[routeOf(lane.source)];
      lane.small.textContent = ofWhat(lane.source);
      lane.got = d && !d.error && !d.empty ? series(lane.source, d, since) : null;
      lane.draw.setAttribute('aria-label', `${nameOf(lane.source)} ${ofWhat(lane.source)}. Left and right read the values.`);
      const why = !d ? 'Reading the statistics…' : d.error || (d.empty ? 'No statistics yet' : lane.got.values.some(written) ? '' : 'Nothing was written in this time.');
      const W = Math.max(100, lane.draw.clientWidth || 600);
      fill(lane.draw, why ? h('p', { class: d?.error ? 'st-why form-error' : 'st-why sec' }, why) : laneSvg(lane.source, lane.got, a, b, W));
    }
    hover(cross);
  }

  /** The point of a row at a time: the written one nearest within what a line goes over; none: -1. */
  function pointAt(lane, time) {
    const { t, step: width, values } = lane.got;
    if (!t.length) return -1;
    const i = Math.floor((time - t[0]) / width);
    const near = MEASURES[lane.source.what].kind === 'cam' ? Math.max(0, Math.ceil((5 * MIN) / width) - 1) : 0;
    for (let off = 0; off <= near; off += 1) for (const j of [i - off, i + off]) if (written(values[j])) return j;
    return -1;
  }

  /** The crosshair and the value of every row at `time`; null: the latest values. */
  function hover(time) {
    const [a, b] = range();
    cross = time === null || time < a || time > b ? null : time;
    let at = null;
    for (const lane of lanes) {
      const m = MEASURES[lane.source.what];
      const line = lane.draw.querySelector('.st-cross');
      if (line) {
        const x = cross === null ? 0 : ((cross - a) / (b - a)) * Number(line.ownerSVGElement.getAttribute('width'));
        line.setAttribute('x1', x);
        line.setAttribute('x2', x);
        line.setAttribute('visibility', cross === null ? 'hidden' : 'visible');
        at = { x: lane.draw.offsetLeft + x };
      }
      let i = -1;
      if (lane.got) i = cross === null ? lane.got.values.findLastIndex(written) : pointAt(lane, cross);
      const v = i < 0 ? null : lane.got.values[i];
      const asked = lane.got?.asked?.[i];
      // Of several streams each value, their names in the tip.
      const each = (lane.got?.streams || []).filter((x) => written(x.bps[i]));
      const said = v === null ? 'nothing written' : each.length ? each.map((x) => m.words(x.bps[i])).join(' · ')
        : `${m.words(v, !!lane.source.of)}${written(asked) ? `, ${num(asked, 1)} asked for` : ''}${lane.got?.kept ? ` of ${reach(lane.got.kept)}` : ''}`;
      lane.value.textContent = !lane.got ? '' : said;
      lane.value.classList.toggle('st-wrong', m.how === 'state' && !!v);
      // Which cameras and servers, where the row counts them: the tip of the count, not a line under it (the rows keep
      // their height while the pointer moves; owner, 2026-12-23).
      const d = data[routeOf(lane.source)];
      const list = lane.source.what === 'outages' ? d?.offline?.badNames : lane.source.what === 'conn' ? d?.state?.badNames : lane.source.what === 'span' ? d?.total?.spanOf : null;
      const who = each.length ? each.map((x) => `${x.name}: ${m.words(x.bps[i])}`).join(', ') : (!lane.source.of && list?.[i]) || '';
      if (who) lane.value.dataset.tip = who; else delete lane.value.dataset.tip;
    }
    badge.hidden = cross === null || !at;
    if (!badge.hidden) {
      badge.textContent = when(cross, b - a > 2 * DAY ? 'near' : 'minute');
      badge.style.left = `${at.x}px`;
    }
  }

  // ----- the pointer and the keys on the rows

  /** Where the pointer is in a drawing, as a time of the window; the right edge is its end. */
  const timeIn = (el, e) => {
    const r = el.getBoundingClientRect();
    const [a, b] = range();
    return a + clamp((e.clientX - r.left) / r.width, 0, 1) * (b - a);
  };
  const stretch = (el, x) => {
    const sel = el.querySelector('.st-sel');
    if (!sel) return;
    if (x === null) { sel.setAttribute('visibility', 'hidden'); return; }
    sel.setAttribute('x', Math.min(pulled.x, x));
    sel.setAttribute('width', Math.abs(x - pulled.x));
    sel.setAttribute('visibility', 'visible');
  };
  const inside = (el, e) => clamp(e.clientX - el.getBoundingClientRect().left, 0, el.getBoundingClientRect().width);
  const drop = () => { if (!pulled) return; stretch(pulled.el, null); pulled = null; };
  rows.addEventListener('pointerdown', (e) => {
    const el = e.target.closest('.st-draw');
    if (!el || e.button !== 0) return;
    pulled = { el, x: inside(el, e), time: timeIn(el, e) };
    el.setPointerCapture(e.pointerId);
  });
  rows.addEventListener('pointermove', (e) => {
    const el = pulled?.el || e.target.closest('.st-draw');
    if (!el) return;
    if (pulled) stretch(el, inside(el, e));
    hover(timeIn(el, e));
  });
  rows.addEventListener('pointerup', (e) => {
    if (!pulled) return;
    const { el, x, time } = pulled;
    const [now, end] = [inside(el, e), timeIn(el, e)];
    drop();
    if (Math.abs(now - x) > 6) zoomTo(Math.min(time, end), Math.max(time, end));
  });
  rows.addEventListener('pointercancel', drop);
  rows.addEventListener('lostpointercapture', drop);
  rows.addEventListener('pointerleave', () => hover(null));
  rows.addEventListener('dblclick', (e) => { if (e.target.closest('.st-draw')) everything(); });
  // Only with Ctrl: the wheel alone scrolls the page.
  rows.addEventListener('wheel', (e) => {
    const el = e.target.closest('.st-draw');
    if (!el || !e.ctrlKey || !e.deltaY) return;
    e.preventDefault();
    zoom(e.deltaY > 0 ? 1.25 : 0.8, timeIn(el, e));
  }, { passive: false });
  rows.addEventListener('keydown', (e) => {
    const lane = lanes.find((l) => l.draw === e.target);
    if (!lane?.got) return;
    const go = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity, Escape: 0 }[e.key];
    if (go === undefined || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    const [a, b] = range();
    const width = Math.max(lane.got.step, (b - a) / 500);
    lane.value.setAttribute('aria-live', 'polite');
    hover(e.key === 'Escape' ? null : clamp(cross === null && Number.isFinite(go) ? b - width / 2 : (cross ?? b) + go * width, a, b));
  });
  rows.addEventListener('focusout', (e) => {
    lanes.find((l) => l.draw === e.target)?.value.removeAttribute('aria-live');
    hover(null);
  });

  // ----- reading

  /** Something is in the hand: the page is not drawn anew under it. */
  const busy = () => dragging || pulled || choosing;
  const again = () => { clearTimeout(timer); timer = setTimeout(() => read(true), AGAIN); };

  /** The names a reading holds, and the rows of things that are switched off or gone since: whether any goes. */
  function learn() {
    for (const x of data.recorders?.recorders || []) names.set(`rec:${x.id}`, x.name);
    for (const x of data.recorders?.storages || []) names.set(`sto:${x.id}`, `${x.recorder} · ${x.name}`);
    for (const x of data.cameras?.cameras || []) names.set(`cam:${x.id}`, x.name);
    for (const d of Object.values(data)) if (d.chosen) names.set(`cam:${d.chosen.id}`, d.chosen.name);
    const gone = ({ what, of }) => {
      if (!of) return false;
      const { kind } = MEASURES[what];
      if (kind === 'cam') return data[`cameras:${of}`]?.chosen === null;
      const list = kind === 'rec' ? data.recorders?.recorders : data.recorders?.storages;
      return !!list && !list.some((x) => x.id === of);
    };
    return sources.some(gone) ? sources.filter((x) => !gone(x)) : null;
  }

  /** `auto`: a reading of its own every 30 s. */
  async function read(auto = false) {
    clearTimeout(timer);
    if (auto && (document.hidden || busy())) return again();
    const mine = ++asked;
    const [a, b] = range();
    // Only what the rows need, each once; one that fails does not hide the others.
    const routes = [...new Set(sources.map(routeOf))];
    const got = Object.fromEntries(await Promise.all(routes.map(async (route) => {
      try { return [route, await get(pathOf(route, a, b))]; } catch (e) { return [route, { error: e.message }]; }
    })));
    if (over || mine !== asked) return undefined;
    if (auto && busy()) return again();
    data = got;
    const left = learn();
    if (left) return changed(left);
    paintWindow(); // "from" goes on with now
    paintChips();
    drawLanes();
    // A time that is over does not change: it is read again only after a failure.
    if (to === null || Object.values(got).some((d) => d.error)) again();
    return undefined;
  }

  const redraw = debounce(() => { drawLanes(); drawStrip(); }, 150);
  const sized = 'ResizeObserver' in window ? new ResizeObserver(redraw) : null;
  sized?.observe(rows);
  sized?.observe(stripPlot);

  main.classList.add('st-page');
  fill(main, h('div', { class: 'st' }, h('div', { class: 'st-timeline' },
    h('div', { class: 'st-zoom' }, h('span', { class: 'sec' }, 'Zoom'), zoomBy, h('span', { class: 'st-shown' }, long, words)),
    stripPlot, stripSaid, days, chips, rows)));
  build();
  // How far back it goes is known first: the window is cut to it.
  readSince().then(() => {
    if (over) return;
    paintWindow();
    read();
    readStrip();
  });
  return {
    stop() {
      over = true;
      clearTimeout(timer);
      clearTimeout(stripTimer);
      for (const d of [soon, redraw]) d.cancel();
      sized?.disconnect();
      main.classList.remove('st-page');
    },
  };
}

// ---------- the settings

export function statisticsSettings(main, { chrome }) {
  chrome({ title: 'Statistics', icon: 'chart' });
  let over = false;
  const keepOn = h('ak-switch', { 'aria-label': 'Keep statistics' });
  const size = h('ak-number', { min: 0.1, max: 100, step: 0.5, unit: 'GB', 'aria-label': 'At most' });
  const sub = h('span', { class: 'sub' });
  const used = h('span', { class: 'grow st-used' });
  const remove = h('button', { class: 'pill', type: 'button' }, icon('trash'), 'Delete all statistics…');
  const box = h('div', {});
  let now = null; // what the service said last: the stored size and the bytes in use

  const show = (u) => {
    if (over) return;
    now = u;
    if (!box.contains(document.activeElement)) {
      keepOn.checked = u.keep;
      size.value = Math.round((u.maxMb / 1024) * 10) / 10;
    }
    sub.textContent = `${num(u.defaultMb / 1024)} GB by default; the oldest go first`;
    const cap = u.maxMb * 1048576;
    const days = u.since && u.bytes > 0 ? ((Date.now() - u.since) / DAY) * (cap / u.bytes) : null;
    fill(used, shareBar([[u.bytes, null, 'In use', bytes(u.bytes)], [Math.max(0, cap - u.bytes), 'off', 'Free', bytes(Math.max(0, cap - u.bytes))]]),
      h('span', { class: 'sec' }, [bytes(u.bytes), u.since ? `since ${when(u.since, 'date')}` : null, days && days > 1 && (Date.now() - u.since) > DAY ? `about ${plural(Math.round(days), 'day')} fit` : null].filter(Boolean).join(' · ')));
    remove.disabled = !u.bytes;
  };
  const load = async () => { try { show(await get('statistics/settings')); } catch (e) { fill(box, h('ak-banner', { kind: 'bad' }, e.message)); } };
  const save = (body, said) => run(async () => show(await put('statistics/settings', body)), said);
  keepOn.addEventListener('change', () => save({ keep: keepOn.checked }, keepOn.checked ? 'Statistics are kept' : 'Statistics are no longer kept'));
  size.addEventListener('change', async () => {
    const gb = Number(size.value);
    if (!(gb > 0)) return;
    const maxMb = Math.round(gb * 1024);
    const told = `Statistics take at most ${num(gb, 1)} GB`;
    // Below what they take at this moment the oldest are deleted at once: asked first, and the service takes it only confirmed.
    if (!now || maxMb * 1048576 >= now.bytes) return save({ maxMb }, told);
    const done = await confirmDialog(`The statistics take ${bytes(now.bytes)}. To fit into ${num(gb, 1)} GB the oldest of them are deleted for good.`, { title: 'Delete the oldest statistics?', ok: 'Delete the oldest', danger: true,
      run: async () => show(await put('statistics/settings', { maxMb, confirm: true })) });
    if (done) toast(told, { kind: 'ok' });
    else if (now) size.value = Math.round((now.maxMb / 1024) * 10) / 10;
    keepFocus(size);
  });
  remove.addEventListener('click', async () => {
    if (await confirmDialog('Every statistic kept so far is deleted. While statistics are kept, new ones begin at once.', { title: 'Delete all statistics?', ok: 'Delete all statistics', danger: true,
      run: async () => show(await del('statistics')) })) toast('Deleted all statistics', { kind: 'ok' });
    keepFocus(remove);
  });
  fill(main, box);
  // The switch the card is about stands in its head.
  fill(box, settingsCard('Statistics', [
    h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', {}, 'At most'), sub), size),
    h('div', { class: 'row' }, h('span', { class: 'st-key' }, 'In use'), used),
    h('div', { class: 'row' }, h('span', { class: 'st-key' }, 'How fine'), h('span', { class: 'grow sec' }, 'every 30 s for 7 days (single cameras every 5 minutes), 5-minute averages for 30 days, then hourly ones, each with its lowest and highest')),
    h('div', { class: 'bar end' }, remove)], { icon: 'chart', side: keepOn, cls: 'st-set' }));
  load();
  return { stop() { over = true; } };
}
