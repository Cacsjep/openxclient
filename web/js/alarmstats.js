// The alarm statistics: what a tab of the Viewing mode shows when the chart icon beside the search of the alarm
// panel is pressed. The alarms of a time range, counted by time, camera, priority and state; a press on a bar
// shows the alarms it counts in the panel. Counted here, by the clock of the browser; the files come from the service.
//
//   alarmStats({ cameras, onPick })
//     .el             the page
//     .shown(on)      it is in sight (read then, and again every minute while the range moves with the time)
//     .changed(list)  alarms that were read anew by the panel: their state and priority are taken in
//     .unpick()       no bar is marked any more
//     .destroy()
import { h, fill, when, icon, plural, byName, keep, kept, debounce } from './util.js';
import { get } from './api.js';
import { downloadButton, momentField } from './ui.js';
import { PRIORITY, STATE_ICON } from './alarms.js';

const DAY = 86_400_000;
const HOUR = 3_600_000;
const RANGES = [['today', 'Today'], ['1', 'Last 24 hours'], ['7', 'Last 7 days'], ['30', 'Last 30 days'], ['365', 'Last 365 days'], ['own', 'From … to …']];
const AGAIN = 60_000;

/** The steps of the time chart, as in the PDF of the service (`step_of` in alarmstats.rs). */
const stepOf = (from, to) => (to - from < 49 * HOUR ? 'hour' : to - from < 2233 * HOUR ? 'day' : 'month');
function beginOf(t, step) {
  const d = new Date(t);
  if (step === 'hour') d.setMinutes(0, 0, 0); else d.setHours(0, 0, 0, 0);
  if (step === 'month') d.setDate(1);
  return d.getTime();
}
function nextOf(t, step) {
  if (step === 'hour') return t + HOUR;
  const d = new Date(t);
  if (step === 'day') d.setDate(d.getDate() + 1); else d.setMonth(d.getMonth() + 1);
  return d.getTime();
}
/** A round number at or above the highest count. */
function scaleOf(most) {
  const ten = 10 ** Math.floor(Math.log10(Math.max(1, most)));
  return [1, 2, 4, 5, 10].map((n) => n * ten).find((n) => n >= most && (n === 1 || n % 2 === 0 || ten === 1)) || 10 * ten;
}

export function alarmStats({ cameras = () => new Map(), onPick = () => {} } = {}) {
  let dead = false;
  let inSight = false;
  let timer = null;
  let asked = 0;
  let data = null; // { from, to, alarms, priorities, states, leftOut }
  let error = '';
  let picked = ''; // the key of the bar whose alarms the panel shows
  let range = RANGES.some(([v]) => v === kept('oxc.alarms.range')) ? kept('oxc.alarms.range') : '7';
  let own = null; // { from, to } as typed

  const choice = h('ak-select', { value: range, 'aria-label': 'Time range', class: 'as-range' }, RANGES.map(([v, text]) => h('option', { value: v }, text)));
  const begin = momentField({ label: 'From', value: Date.now() - 7 * DAY });
  const end = momentField({ label: 'To', value: Date.now() });
  const typed = h('span', { class: 'as-own' }, begin, '–', end);
  const total = h('strong', { class: 'as-total', role: 'status' });
  const path = (kind) => () => { const [from, to] = span(); return `alarms/stats/${kind}?from=${new Date(from).toISOString()}&to=${new Date(to).toISOString()}`; };
  const left = h('p', { class: 'as-left', hidden: true });
  const body = h('div', { class: 'as-body' });
  const el = h('div', { class: 'as', density: 'compact' },
    h('div', { class: 'as-head' }, choice, typed, total, h('span', { class: 'grow' }), downloadButton('CSV', 'alarms as CSV', path('csv')), downloadButton('PDF', 'statistics as PDF', path('pdf'))), left, body);

  function span() {
    const now = Date.now();
    if (range === 'own' && own) return [own.from, own.to];
    if (range === 'today') return [beginOf(now, 'day'), now];
    return [now - (Number(range) || 7) * DAY, now];
  }

  // ---------- counting

  const nameOf = (id) => cameras().get(id)?.name || 'Unknown camera';
  /** The four charts as rows { key, name, tip, n, has(alarm) }. */
  function charts() {
    const { from, to, alarms } = data;
    const step = stepOf(from, to);
    const times = [];
    for (let t = beginOf(from, step); t < to && times.length < 400; t = nextOf(t, step)) {
      const last = nextOf(t, step);
      const name = step === 'hour' ? when(t, 'minute') : step === 'day' ? when(t, 'day') : when(t, 'month');
      times.push({ key: `t${t}`, name, tip: step === 'hour' ? `${when(t, 'near')} – ${when(last, 'minute')}` : step === 'day' ? when(t, 'weekday') : name, n: 0, from: t, has: (a) => a.at >= t && a.at < last });
    }
    const per = new Map();
    const cams = (a) => (a.cameras.length ? a.cameras : ['']);
    for (const a of alarms) {
      let [lo, hi] = [0, times.length];
      while (hi - lo > 1) { const mid = (lo + hi) >> 1; if (times[mid].from <= a.at) lo = mid; else hi = mid; }
      if (times[lo]) times[lo].n += 1;
      for (const id of cams(a)) per.set(id, (per.get(id) || 0) + 1);
    }
    const byCamera = [...per].map(([id, n]) => ({ key: `c${id}`, name: id ? nameOf(id) : 'No camera', icon: id ? 'camera' : 'cameraoff', n, has: (a) => cams(a).includes(id) })).sort((a, b) => b.n - a.n || byName(a.name, b.name));
    const byLevel = (what, known, sign) => {
      const all = new Map(known.map((x) => [x.level, x.name]));
      for (const a of alarms) if (!all.has(a[what]?.level)) all.set(a[what]?.level, a[what]?.name || 'Unknown');
      return [...all].sort((x, y) => x[0] - y[0]).map(([level, name]) => ({ key: `${what}${level}`, name, ...sign(level), n: alarms.filter((a) => a[what]?.level === level).length, has: (a) => a[what]?.level === level }));
    };
    return { step, times, byCamera,
      byPriority: byLevel('priority', data.priorities, (level) => ({ icon: 'bell', tone: PRIORITY[level] || 'low' })),
      byState: byLevel('state', data.states, (level) => ({ icon: STATE_ICON[level] || 'bell' })) };
  }

  // ---------- drawing

  let bars = new Map(); // key → row, of what is drawn
  const said = (r) => `${r.tip || r.name}: ${plural(r.n, 'alarm')}`;
  const bar = (r, attrs, ...inside) => {
    bars.set(r.key, r);
    return h('button', { type: 'button', 'data-key': r.key, 'aria-pressed': String(picked === r.key), 'aria-label': said(r), 'aria-disabled': r.n ? null : 'true', ...attrs }, ...inside);
  };

  function timeChart({ times, step }) {
    const top = scaleOf(Math.max(0, ...times.map((r) => r.n)));
    const marks = top % 2 ? [top, 0] : [top, top / 2, 0];
    // As many labels as have room: about 56 px each.
    const every = Math.max(1, Math.ceil(times.length / Math.max(2, Math.floor(((body.clientWidth || 900) - 70) / (step === 'month' ? 110 : 56)))));
    return h('section', { class: 'as-card as-time' }, h('div', { class: 'cap' }, 'Time'),
      h('div', { class: 'as-plot' },
        h('div', { class: 'as-scale', 'aria-hidden': 'true' }, marks.map((n) => h('span', { style: `bottom:${(n / top) * 100}%` }, n.toLocaleString()))),
        h('div', { class: 'as-cols', role: 'group', 'aria-label': 'Alarms by time' },
          marks.map((n) => h('i', { class: 'as-line', style: `bottom:${(n / top) * 100}%` })),
          times.map((r, i) => bar(r, { class: 'as-col', tabindex: i ? '-1' : '0', 'data-tip': said(r) }, h('i', { style: `height:${(r.n / top) * 100}%` }), i % every ? null : h('span', { 'aria-hidden': 'true' }, r.name))))));
  }

  function rowChart(title, rows, tip = null) {
    const most = Math.max(1, ...rows.map((r) => r.n));
    return h('section', { class: 'as-card' }, h('div', { class: 'cap' }, tip ? h('span', { 'data-tip': tip }, title) : title),
      h('div', { class: 'as-rows', role: 'group', 'aria-label': title }, rows.map((r, i) => bar(r, { class: 'as-row', tabindex: i ? '-1' : '0' },
        icon(r.icon, `al-i ${r.tone || ''}`), h('span', { class: 'as-name' }, r.name), h('span', { class: 'as-track' }, h('i', { style: `width:${(r.n / most) * 100}%` })), h('b', {}, r.n.toLocaleString())))));
  }

  function paint() {
    if (dead || !inSight) return;
    const had = body.contains(document.activeElement) ? document.activeElement.dataset.key : null;
    const scrolled = [...body.querySelectorAll('.as-rows')].map((r) => r.scrollTop);
    total.textContent = data ? plural(data.alarms.length, 'alarm').replace(/^\d+/, (n) => Number(n).toLocaleString()) : '';
    left.hidden = !data?.leftOut;
    left.textContent = data?.leftOut || '';
    bars = new Map();
    if (error && !data) { fill(body, h('ak-empty', { kind: 'error', heading: error })); return; }
    if (!data) { fill(body, h('ak-empty', { kind: 'loading', heading: 'Counting the alarms' })); return; }
    const c = charts();
    fill(body, timeChart(c), h('div', { class: 'as-three' }, rowChart('Cameras', c.byCamera, 'An alarm with several cameras counts for each of them'), rowChart('Priority', c.byPriority), rowChart('State', c.byState)));
    [...body.querySelectorAll('.as-rows')].forEach((r, i) => { r.scrollTop = scrolled[i] || 0; });
    if (had) { const t = body.querySelector(`[data-key="${CSS.escape(had)}"]`); if (t) { reach(t); t.focus({ preventScroll: true }); } }
  }
  const mark = () => { for (const b of body.querySelectorAll('[data-key]')) b.setAttribute('aria-pressed', String(b.dataset.key === picked)); };

  /** The alarms of the marked bar go to the panel (again after a reading: they may be others by then). */
  function tell() {
    const r = bars.get(picked);
    if (!r) { picked = ''; onPick(null); return; }
    onPick({ title: r.tip || r.name, alarms: data.alarms.filter(r.has) });
  }

  body.addEventListener('click', (e) => {
    const b = e.target.closest('[data-key]');
    const r = b && bars.get(b.dataset.key);
    if (!r?.n) return;
    reach(b);
    picked = picked === r.key ? '' : r.key;
    mark();
    tell();
  });
  /** One bar of each chart is reached with Tab, the others with the arrows. */
  function reach(b) { for (const x of b.parentElement.querySelectorAll('[data-key]')) x.tabIndex = x === b ? 0 : -1; }
  body.addEventListener('keydown', (e) => {
    const b = e.target.closest('[data-key]');
    if (!b) return;
    const all = [...b.parentElement.querySelectorAll('[data-key]')];
    const at = all.indexOf(b);
    const to = { ArrowRight: at + 1, ArrowDown: at + 1, ArrowLeft: at - 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    if (all[to]) { reach(all[to]); all[to].focus(); }
  });

  // ---------- reading

  async function read() {
    clearTimeout(timer);
    if (dead || !inSight) return;
    const mine = ++asked;
    const [from, to] = span();
    if (!document.hidden) {
      try {
        const r = await get(`alarms/stats?from=${new Date(from).toISOString()}&to=${new Date(to).toISOString()}`);
        if (dead || mine !== asked) return;
        data = { ...r, from, to, alarms: r.alarms.map((a) => ({ ...a, at: Date.parse(a.time) })) };
        error = '';
      } catch (e) {
        if (dead || mine !== asked) return;
        // What is shown stays while the same range cannot be read again.
        error = e.message;
      }
      paint();
      if (picked && data) tell();
    }
    if (inSight && (range !== 'own' || error)) timer = setTimeout(read, AGAIN);
  }
  function again() { data = null; error = ''; if (picked) { picked = ''; onPick(null); } paint(); read(); }

  const showTyped = () => { typed.hidden = range !== 'own'; };
  showTyped();
  choice.addEventListener('change', () => {
    const [from, to] = span();
    range = choice.value;
    keep('oxc.alarms.range', range);
    if (range === 'own') { own = { from, to }; begin.set(from); end.set(to); }
    showTyped();
    again();
  });
  const take = debounce(() => {
    if (dead || range !== 'own') return;
    own = { from: begin.value, to: end.value };
    again();
  }, 400);
  for (const f of [begin, end]) f.addEventListener('change', take);
  const sized = new ResizeObserver(debounce(() => { if (data) paint(); }, 150));
  sized.observe(body);

  return {
    el,
    shown(on) { if (on === inSight) return; inSight = on; if (on) { paint(); read(); } else clearTimeout(timer); },
    changed(list) {
      if (!data) return;
      const known = new Map(data.alarms.map((a) => [a.id, a]));
      let some = false;
      for (const a of list) {
        const mine = known.get(a.id);
        if (mine && (mine.state.level !== a.state.level || mine.priority?.level !== a.priority?.level)) { Object.assign(mine, { state: a.state, priority: a.priority }); some = true; }
      }
      if (some) paint();
    },
    unpick() { picked = ''; mark(); },
    destroy() { dead = true; clearTimeout(timer); sized.disconnect(); el.remove(); },
  };
}
