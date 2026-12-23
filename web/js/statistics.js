// Statistics over time (crate::statistics of the service): the page Statistics (key `statistics`, the button in the
// notch at the bottom of the Overview) and its settings (key `statsettings`, under System › OpenXClient). For administrators.
//
//   statisticsPage(main, ctx)   four tabs: Milestone, Recording servers, Cameras, This service
//   statisticsSettings(main, ctx)
//
// The charts are drawn here as SVG elements (never as markup text): one measure per axis, a crosshair and a tip
// under the pointer, the arrow keys move it too. Colours `--st-1` to `--st-4` (app.css), the same order everywhere.
import { h, fill, icon, when, keep, kept, debounce, bitrate, bytes, plural, toast, byName, matches } from './util.js';
import { get, put, del } from './api.js';
import { downloadButton, momentField, confirmDialog, said, shareBar, run, keepFocus, sortable, sortChoice } from './ui.js';
import { card as settingsCard } from './sheet.js';

const MIN = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;
const RANGES = [['1h', 'Last hour', HOUR], ['24h', 'Last 24 hours', DAY], ['7d', 'Last 7 days', 7 * DAY], ['30d', 'Last 30 days', 30 * DAY], ['365d', 'Last 365 days', 365 * DAY], ['own', 'From … to …']];
const TABS = [['milestone', 'Milestone'], ['recorders', 'Recording servers'], ['cameras', 'Cameras'], ['service', 'This service']];
/** The page reads again this often while its range ends now. */
const AGAIN = 30_000;
/** Rows of the table of cameras shown at most. */
const ROWS = 200;

// ---------- numbers in words

const num = (v, digits = 0) => (v === null || v === undefined || !Number.isFinite(v) ? '–' : v.toLocaleString(undefined, { maximumFractionDigits: digits, minimumFractionDigits: 0 }));
const ms = (v) => (v === null || v === undefined ? '–' : v >= 1000 ? `${num(v / 1000, 1)} s` : `${num(v)} ms`);
const rate = (v) => (v === null || v === undefined ? '–' : bitrate(v));
const pct = (v) => (v === null || v === undefined ? '–' : `${num(v, 1)} %`);
const per = (v) => (v === null || v === undefined ? '–' : num(v, v < 10 ? 1 : 0));
const mb = (v) => (v === null || v === undefined ? '–' : `${num(v)} MB`);
const fps = (v) => (v === null || v === undefined ? '–' : num(v, 1));

/** An axis up to `most` in about four round steps; counts in whole steps. */
function scale(most, whole) {
  const m = Math.max(most, whole ? 1 : 0);
  if (!(m > 0)) return { high: 1, every: 0.25 };
  const raw = m / 4;
  const ten = 10 ** Math.floor(Math.log10(raw));
  let every = [1, 2, 2.5, 5, 10].map((n) => n * ten).find((n) => n >= raw);
  if (whole) every = Math.max(1, Math.ceil(every));
  return { high: Math.ceil(m / every - 1e-9) * every, every };
}

// ---------- a chart

const NS = 'http://www.w3.org/2000/svg';
function s(tag, attrs = {}, ...kids) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== null && v !== undefined) el.setAttribute(k, String(v));
  for (const k of kids.flat()) if (k !== null && k !== undefined) el.append(k);
  return el;
}

/**
 * One chart: `lines` [{name, values}], coloured in their order; `fmt` writes a value; `step` for counts that change
 * at once (and counts whole); `most` the top when it is known (100 %); `least` the lowest top, so that an axis of
 * nothing still has round steps; `names(i)` more words for the tip of point i; `join` empty points a line goes over
 * (a series written every 5 minutes in a range of 30-s points).
 */
function chart(t, lines, { fmt = num, height = 170, step = false, most = null, least = null, names = null, join = 0 } = {}) {
  least ??= fmt === ms ? 4 : fmt === rate ? 125_000 : fmt === pct || fmt === mb ? 4 : 0;
  const plot = h('div', { class: 'st-plot', tabindex: '0', role: 'img' });
  const tip = h('div', { class: 'st-tip', hidden: true, role: 'status' });
  const el = h('div', { class: 'st-chart' },
    lines.length > 1 ? h('div', { class: 'st-legend' }, lines.map((l, k) => h('span', {}, h('i', { class: `c${l.c || k + 1}` }), l.name))) : null,
    plot, tip);
  const all = lines.flatMap((l) => l.values).filter((v) => v !== null && v !== undefined);
  plot.setAttribute('aria-label', `${lines.map((l) => l.name).join(', ')}: ${all.length ? `from ${fmt(Math.min(...all))} to ${fmt(Math.max(...all))}` : 'nothing written in this range'}`);
  const { high, every: gridEvery } = most ? { high: most, every: most / 4 } : scale(Math.max(least, ...all), step);
  const span = t.length > 1 ? t[t.length - 1] - t[0] : HOUR;
  let at = -1;
  let geometry = null;

  function draw() {
    const W = Math.max(240, plot.clientWidth || 600);
    const [L, R, T, B] = [56, 8, 8, 22];
    const x = (i) => L + (t.length > 1 ? (i / (t.length - 1)) * (W - L - R) : 0);
    const y = (v) => T + (1 - Math.min(v, high) / high) * (height - T - B);
    geometry = { x, y, W, L, R, T, B };
    const g = s('svg', { width: W, height, viewBox: `0 0 ${W} ${height}`, 'aria-hidden': 'true' });
    for (let k = 0; k * gridEvery <= high + 1e-9; k += 1) {
      const v = gridEvery * k;
      g.append(s('line', { class: 'st-grid', x1: L, x2: W - R, y1: y(v), y2: y(v) }), s('text', { x: L - 6, y: y(v) + 4, 'text-anchor': 'end' }, fmt(v)));
    }
    // As many times under the axis as have room, about 90 px each.
    const room = Math.max(2, Math.floor((W - L - R) / 90));
    const every = Math.max(1, Math.ceil(t.length / room));
    const how = span <= 36 * HOUR ? 'minute' : 'day';
    for (let i = 0; i < t.length; i += every) g.append(s('text', { x: x(i), y: height - 6, 'text-anchor': i === 0 ? 'start' : 'middle' }, when(t[i], how)));
    lines.forEach((l, k) => {
      let d = '';
      const written = l.values.flatMap((v, i) => (v === null || v === undefined ? [] : [i]));
      written.forEach((i, n) => {
        const [px, py] = [x(i).toFixed(1), y(l.values[i]).toFixed(1)];
        const after = n > 0 && i - written[n - 1] <= join + 1;
        const before = n + 1 < written.length && written[n + 1] - i <= join + 1;
        if (!after) d += `M${px},${py}`;
        else d += step ? `H${px}V${py}` : `L${px},${py}`;
        // A point without neighbours is no line: it is drawn as a dot.
        if (!after && !before) g.append(s('circle', { class: `st-dot alone c${l.c || k + 1}`, cx: px, cy: py, r: 2.5 }));
      });
      g.append(s('path', { class: `st-line c${l.c || k + 1}`, d }));
    });
    g.append(s('line', { class: 'st-cross', y1: T, y2: height - B, visibility: 'hidden' }));
    lines.forEach((l, k) => g.append(s('circle', { class: `st-dot hover c${l.c || k + 1}`, r: 4, visibility: 'hidden' })));
    fill(plot, g);
    if (at >= 0) mark(at);
  }

  function mark(i) {
    at = i;
    const g = plot.firstChild;
    if (!g || !geometry) return;
    const { x, y } = geometry;
    const cross = g.querySelector('.st-cross');
    const dots = g.querySelectorAll('.st-dot.hover');
    if (i < 0) {
      cross.setAttribute('visibility', 'hidden');
      dots.forEach((d) => d.setAttribute('visibility', 'hidden'));
      tip.hidden = true;
      return;
    }
    cross.setAttribute('x1', x(i));
    cross.setAttribute('x2', x(i));
    cross.setAttribute('visibility', 'visible');
    lines.forEach((l, k) => {
      const v = l.values[i];
      dots[k].setAttribute('visibility', v === null || v === undefined ? 'hidden' : 'visible');
      if (v !== null && v !== undefined) { dots[k].setAttribute('cx', x(i)); dots[k].setAttribute('cy', y(v)); }
    });
    const more = names?.(i);
    fill(tip, h('div', { class: 'st-when' }, when(t[i], span <= 36 * HOUR ? 'minute' : 'near')),
      lines.map((l, k) => h('div', {}, h('i', { class: `c${l.c || k + 1}` }), `${l.name} `, h('b', {}, l.values[i] === null || l.values[i] === undefined ? 'nothing written' : fmt(l.values[i])))),
      more ? h('div', { class: 'st-names' }, more) : null);
    tip.hidden = false;
    // Beside the crosshair, on the side with room.
    const left = x(i) + 14;
    tip.style.left = `${left + tip.offsetWidth > plot.clientWidth ? Math.max(0, x(i) - 14 - tip.offsetWidth) : left}px`;
  }

  const index = (e) => {
    const r = plot.getBoundingClientRect();
    const { L, R, W } = geometry || { L: 56, R: 8, W: r.width };
    const i = Math.max(0, Math.min(t.length - 1, Math.round(((e.clientX - r.left - L) / (W - L - R)) * (t.length - 1))));
    // The nearest point where something was written, within a few points.
    const some = (j) => lines.some((l) => l.values[j] !== null && l.values[j] !== undefined);
    for (let off = 0; off <= Math.max(3, join); off += 1) for (const j of [i - off, i + off]) if (j >= 0 && j < t.length && some(j)) return j;
    return i;
  };
  plot.addEventListener('pointermove', (e) => { if (t.length) mark(index(e)); });
  plot.addEventListener('pointerleave', () => mark(-1));
  plot.addEventListener('blur', () => mark(-1));
  plot.addEventListener('keydown', (e) => {
    if (!t.length) return;
    const go = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity }[e.key];
    if (go === undefined) { if (e.key === 'Escape') mark(-1); return; }
    e.preventDefault();
    mark(Math.max(0, Math.min(t.length - 1, at < 0 ? t.length - 1 : at + go)));
  });
  return { el, draw };
}

/** A card with a heading and a quiet line beside it. */
const card = (title, sub, ...kids) => h('section', { class: 'st-card' }, h('header', {}, h('h2', { class: 'cap' }, title), sub ? h('span', { class: 'sec' }, sub) : null), ...kids);
const figure = (label, value, unit, state) => h('div', { class: 'st-fig' }, h('div', { class: 'sec' }, label), h('div', { class: 'st-num' }, h('b', {}, value), unit ? h('small', {}, unit) : null), h('div', { class: 'st-state' }, state));

/** How long something lasted, in the two largest units: "45 s", "12 min", "3 h 5 min", "2 d 4 h". */
const lasted = (ms) => {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s`;
  const [d, hr, min] = [Math.floor(s / 86400), Math.floor((s % 86400) / 3600), Math.floor((s % 3600) / 60)];
  return d ? `${d} d${hr ? ` ${hr} h` : ''}` : hr ? `${hr} h${min ? ` ${min} min` : ''}` : `${min} min`;
};

/**
 * When a camera was offline: a strip of the range with each outage on it, and how many began in each hour of the day
 * (in the time of this browser), so that one that fails at the same hour shows. `one` is the camera as the service answers it.
 */
function outageCard(one) {
  const spans = one.outages || [];
  const [from, to] = one.range || [0, 0];
  const share = one.online === null || one.online === undefined ? '' : `online ${num(one.online, 1)} % of the time`;
  if (!spans.length || !(to > from)) return card('Outages', share, h('p', { class: 'sec st-none' }, 'No outage in this range.'));
  const total = spans.reduce((sum, [a, b]) => sum + (b - a), 0);
  const longest = spans.reduce((m, x) => (x[1] - x[0] > m[1] - m[0] ? x : m));
  const tip = ([a, b]) => `${when(a)} to ${b >= to ? 'now, still offline' : when(b)} · ${lasted(b - a)}`;
  const strip = h('div', { class: 'st-strip', role: 'img', 'aria-label': `${plural(spans.length, 'outage')}, ${lasted(total)} offline in all` },
    spans.map((x) => h('i', { style: `left:${(((x[0] - from) / (to - from)) * 100).toFixed(3)}%;width:${(((x[1] - x[0]) / (to - from)) * 100).toFixed(3)}%`, 'data-tip': tip(x) })));
  const hours = Array(24).fill(0);
  for (const [a] of spans) if (a > from) hours[new Date(a).getHours()] += 1; // one that began before the range has no hour here
  const most = Math.max(1, ...hours);
  const bars = h('div', { class: 'st-hours', role: 'img', 'aria-label': 'Outages by the hour of the day they began' },
    hours.map((n, hr) => h('div', { class: 'st-hour', 'data-tip': `${String(hr).padStart(2, '0')}:00 to ${String(hr).padStart(2, '0')}:59 · ${plural(n, 'outage')}` },
      h('i', { style: `height:${n ? Math.max(6, (n / most) * 100) : 0}%` }, n ? h('b', {}, String(n)) : null), h('small', {}, hr % 3 === 0 ? String(hr).padStart(2, '0') : ''))));
  return card('Outages', [share, `${plural(spans.length, 'outage')}${one.outagesCut ? ' (the newest)' : ''}`, `${lasted(total)} offline in all`, `longest ${lasted(longest[1] - longest[0])}, from ${when(longest[0])}`].filter(Boolean).join(' · '),
    h('div', { class: 'st-ends sec' }, h('span', {}, when(from)), h('span', {}, when(to))), strip,
    h('h3', { class: 'cap st-sub' }, 'By the hour of the day they began'), bars);
}

// ---------- the page

export function statisticsPage(main, { chrome }) {
  chrome({ title: 'Statistics', icon: 'chart' });
  // A range chosen in this browser is kept; else the first that holds all there is (4 days kept: the last 7 days).
  const chosenBefore = RANGES.some(([v]) => v === kept('oxc.stats.range')) ? kept('oxc.stats.range') : null;
  let range = chosenBefore || '24h';
  let tab = TABS.some(([v]) => v === kept('oxc.stats.tab')) ? kept('oxc.stats.tab') : 'milestone';
  let own = null;
  let chosen = { recorder: kept('oxc.stats.recorder') || null };
  let shown = null; // the dialog of one camera, while it is open
  let charts = [];
  let timer = null;
  let asked = 0;
  let over = false;
  let search = '';
  let refill = null; // fills the rows of the table of cameras shown again
  // One search field for the page: kept across readings with what is typed, its focus and its caret.
  const find = h('ak-field', { type: 'search', placeholder: 'Search cameras', class: 'st-find', 'aria-label': 'Search cameras' });
  find.addEventListener('input', debounce(() => { search = find.value.trim(); refill?.(); }, 150));

  const choice = h('ak-select', { value: range, 'aria-label': 'Time range', class: 'st-range' }, RANGES.map(([v, text]) => h('option', { value: v }, text)));
  const begin = momentField({ label: 'From', value: Date.now() - DAY });
  const end = momentField({ label: 'To', value: Date.now() });
  const typed = h('span', { class: 'as-own' }, begin, '–', end);
  const usage = h('span', { class: 'sec' });
  const seg = h('ak-seg', { value: tab, label: 'Statistics', class: 'st-tabs' }, TABS.map(([v, text]) => h('option', { value: v }, text)));
  const body = h('div', { class: 'st-body' });
  const failed = h('ak-banner', { kind: 'bad', hidden: true });

  function span() {
    if (range === 'own' && own) return [own.from, own.to];
    const now = Date.now();
    return [now - (RANGES.find(([v]) => v === range)?.[2] || DAY), now];
  }
  const query = () => {
    const [from, to] = span();
    const q = [`from=${Math.round(from)}`, `to=${Math.round(to)}`];
    if (tab === 'recorders' && chosen.recorder) q.push(`recorder=${encodeURIComponent(chosen.recorder)}`);
    return q.join('&');
  };
  const csv = downloadButton('CSV', 'statistics as CSV', () => `statistics/${tab}/csv?${query()}`);

  async function readUsage() {
    try {
      const u = await get('statistics/settings');
      if (over) return null;
      usage.textContent = [u.since ? `Kept since ${when(u.since, 'date')}` : null, `${bytes(u.bytes)} of ${bytes(u.maxMb * 1048576)}`, u.keep ? null : 'not kept now'].filter(Boolean).join(' · ');
      return u;
    } catch { usage.textContent = ''; return null; }
  }
  const holdsAll = (since) => (RANGES.find(([, , ms]) => ms && Date.now() - since <= ms) || RANGES[RANGES.length - 2])[0];

  /** `auto`: a reading of its own every 30 s, left out while the focus is inside the body (a field, a chart). */
  async function read(auto = false) {
    clearTimeout(timer);
    if (auto && find.contains(document.activeElement)) { timer = setTimeout(() => read(true), AGAIN); return; }
    const mine = ++asked;
    try {
      const d = await get(`statistics/${tab}?${query()}`);
      if (over || mine !== asked) return;
      failed.hidden = true;
      paint(d);
    } catch (e) {
      if (over || mine !== asked) return;
      failed.textContent = e.message;
      failed.hidden = false;
    }
    if (!over && range !== 'own') timer = setTimeout(() => { if (!document.hidden) read(true); else timer = setTimeout(() => read(true), AGAIN); }, AGAIN);
  }

  /** The curves of one camera in a dialog over the page (owner's wish, 2026-12-18), read for the range of the page. */
  async function cameraDialog(id, name) {
    shown?.close();
    const box = h('div', { class: 'st-grid st-one' }, h('ak-empty', { kind: 'loading', heading: 'Reading the statistics' }));
    const d = h('ak-dialog', { label: name || 'Camera', class: 'wide' }, box, h('button', { slot: 'foot', class: 'pill primary', type: 'button', 'data-close': true }, 'Close'));
    const mine = [];
    const redraw = debounce(() => mine.forEach((c) => c.draw()), 150);
    const sized = 'ResizeObserver' in window ? new ResizeObserver(redraw) : null;
    d.addEventListener('close', (e) => { if (e.target !== d) return; sized?.disconnect(); if (shown === d) shown = null; setTimeout(() => d.remove(), 400); });
    shown = d;
    document.body.append(d);
    d.open();
    try {
      const got = await get(`statistics/cameras?${query()}&camera=${encodeURIComponent(id)}`);
      const one = got.chosen;
      if (shown !== d) return;
      if (!one) { fill(box, h('ak-empty', { heading: 'Nothing was written for this camera in this range' })); return; }
      const t = got.t || [];
      const coarse = Math.max(0, Math.ceil(300 / (got.step || 300)) - 1); // a single camera is written every 5 minutes
      const add = (c) => { mine.push(c); return c.el; };
      fill(box,
        outageCard(one),
        card('Frames a second', 'what came and what the camera was asked for', add(chart(t, [{ name: 'Received', values: one.fps }, { name: 'Asked for', values: one.asked }], { fmt: fps, join: coarse }))),
        card('Bit rate per stream', null, one.streams.length ? add(chart(t, one.streams.slice(0, 4).map((x) => ({ name: x.name, values: x.bps })), { fmt: rate, join: coarse })) : h('ak-empty', { heading: 'No stream figures in this range' })));
      mine.forEach((c) => c.draw());
      sized?.observe(box);
    } catch (e) {
      if (shown === d) fill(box, h('ak-empty', { kind: 'error', heading: 'Could not read the statistics', text: e.message }));
    }
  }

  function paint(d) {
    charts = [];
    refill = null;
    if (d.empty) return fill(body, h('ak-empty', { heading: 'No statistics yet' }));
    const t = d.t || [];
    const add = (c) => { charts.push(c); return c.el; };
    const kept = (box) => { fill(body, box); charts.forEach((c) => c.draw()); };
    if (tab === 'milestone') {
      const f = d.figures || {};
      const perMinute = f.requests && t.length > 1 ? f.requests / ((t[t.length - 1] - t[0] + d.step * 1000) / MIN) : null;
      kept(h('div', { class: 'st-tab' },
        h('div', { class: 'st-figs' },
          figure('Answer time, median', ms(f.median), null, said('clock', `95 % within ${ms(f.p95)}`, 'idle')),
          figure('Requests', num(f.requests), null, h('span', { class: 'sec' }, perMinute === null ? '' : `about ${per(perMinute)} a minute`)),
          figure('Failed', num(f.failed), null, f.failed ? said('warn', f.worstAt ? `most at ${when(f.worstAt.t, 'near')}` : 'see below', 'warn') : said('check', 'None', 'ok')),
          figure('Held back', num(f.heldBack), null, f.heldBack ? said('warn', 'Milestone did not answer for a while', 'warn') : said('check', 'Milestone always answered', 'ok'))),
        h('div', { class: 'st-grid' },
          card('Answer time of the management server', 'every request', add(chart(t, [{ name: 'Median', values: d.answer.median }, { name: '95 % within', values: d.answer.p95 }, { name: 'Slowest', values: d.answer.max }], { fmt: ms, height: 200 }))),
          card('Requests a minute', null, add(chart(t, [{ name: 'Requests', values: d.requests.all }, { name: 'Failed', values: d.requests.failed }], { fmt: per }))),
          card('Waiting for a slot', 'at most 6 requests at once', add(chart(t, [{ name: 'Longest wait', values: d.wait }], { fmt: ms }))))));
    } else if (tab === 'recorders') {
      const st = d.state || {};
      const names = (i) => [st.middleNames?.[i], st.badNames?.[i] ? `Not connected: ${st.badNames[i]}` : ''].filter(Boolean).join(' · ');
      const one = d.chosen;
      const list = [...(d.recorders || [])].sort((a, b) => byName(a.name, b.name));
      const pickRecorder = list.length > 1 ? h('ak-select', { value: one?.id || '', 'aria-label': 'Recording server', class: 'st-pick' }, list.map((r) => h('option', { value: r.id }, r.name))) : null;
      pickRecorder?.addEventListener('change', () => { chosen.recorder = pickRecorder.value; keep('oxc.stats.recorder', chosen.recorder); read(); });
      const storages = (one?.storages || []).slice(0, 4);
      kept(h('div', { class: 'st-tab' }, h('div', { class: 'st-grid' },
        card('State', 'how many recording servers were connected, on failover or not connected',
          add(chart(t, [{ name: 'Connected', values: st.good || [], c: 3 }, { name: 'On failover', values: st.middle || [], c: 1 }, { name: 'Not connected', values: st.bad || [], c: 2 }], { step: true, names }))),
        one ? h('div', { class: 'st-which' }, h('span', { class: 'title' }, one.name || 'Recording server'), pickRecorder) : null,
        one ? card('Incoming and recorded', one.name, add(chart(t, [{ name: 'Incoming', values: one.incoming }, { name: 'Recorded', values: one.recorded, c: 3 }], { fmt: rate }))) : null,
        one ? card('Answer time of its status service', one.name, add(chart(t, [{ name: 'Median', values: one.answer.median }, { name: 'Slowest', values: one.answer.max }], { fmt: ms }))) : null,
        one && storages.length ? card('Storage', 'how full', add(chart(t, storages.map((x) => ({ name: x.name, values: x.pct })), { fmt: pct, most: 100 }))) : null,
        one ? card('Cameras', one.name, add(chart(t, [{ name: 'Online', values: one.online, c: 3 }, { name: 'Offline', values: one.offline, c: 2 }], { step: true }))) : null,
        !one ? h('ak-empty', { heading: 'No recording servers in this range' }) : null)));
    } else if (tab === 'cameras') {
      const off = d.offline || {};
      const names = (i) => [off.badNames?.[i] ? `Offline: ${off.badNames[i]}` : '', off.middleNames?.[i] ? `Not licensed: ${off.middleNames[i]}` : ''].filter(Boolean).join(' · ');
      const rows = [...(d.cameras || [])].sort((a, b) => (b.lost - a.lost) || ((a.online ?? 101) - (b.online ?? 101)) || byName(a.name, b.name));
      const tbody = h('tbody');
      const more = h('p', { class: 'sec st-more' });
      let camTable = null;
      const fillRows = () => {
        // A part of the rows is shown: they are chosen by the order of the column a press chose, not cut first.
        const list = rows.filter((r) => matches(r.name, search));
        const by = sortChoice('stats.cameras');
        const field = by && ['name', 'online', 'lost', 'bps', 'fps', 'asked', 'used'][by.column];
        if (field && list.length > ROWS) {
          const value = (r) => r[field] ?? null;
          list.sort((a, b) => {
            const [x, y] = [value(a), value(b)];
            if (x === null || y === null) return (x === null) - (y === null);
            const r = typeof x === 'string' ? byName(x, y) : x - y;
            return by.desc ? -r : r;
          });
        }
        const v = (x) => ({ value: x === null || x === undefined ? '' : x });
        fill(tbody, list.slice(0, ROWS).map((r) => h('tr', { tabindex: '0', dataset: { id: r.id, name: r.name } },
          h('td', {}, r.name), h('td', { class: 'num', dataset: v(r.online) }, r.online === null ? '–' : `${num(r.online, 1)} %`), h('td', { class: 'num', dataset: v(r.lost) }, r.lost ? said('warn', num(r.lost), 'warn') : '0'),
          h('td', { class: 'num', dataset: v(r.bps) }, rate(r.bps)), h('td', { class: 'num', dataset: v(r.fps) }, fps(r.fps)), h('td', { class: 'num', dataset: v(r.asked) }, fps(r.asked)),
          h('td', { class: 'num', dataset: v(r.used) }, bytes(r.used) || '–'), h('td', {}, spark(r.spark)))));
        more.textContent = list.length > ROWS ? `${num(list.length - ROWS)} more. Narrow the search to see them.` : '';
        if (camTable) sortable(camTable, 'stats.cameras', () => { if (rows.length > ROWS) fillRows(); });
      };
      fillRows();
      refill = fillRows;
      const pick = (row) => cameraDialog(row.dataset.id, row.dataset.name);
      tbody.addEventListener('click', (e) => { const row = e.target.closest('tr[data-id]'); if (row) pick(row); });
      tbody.addEventListener('keydown', (e) => { const row = e.target.closest('tr[data-id]'); if (row && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); pick(row); } });
      kept(h('div', { class: 'st-tab' }, h('div', { class: 'st-grid' },
        card('Cameras offline', 'how many at a time', add(chart(t, [{ name: 'Offline', values: off.bad || [], c: 2 }, { name: 'Not licensed', values: off.middle || [], c: 4 }], { step: true, names }))),
        card('Cameras', 'press a camera for its curves', rows.length > 8 ? find : null,
          rows.length ? (camTable = h('table', { class: 'st-table' },
            h('thead', {}, h('tr', {}, ['Camera', 'Online', 'Times lost', 'Bit rate, average', 'Frames a second', 'Asked for', 'Used space', 'Bit rate over the range'].map((x, i) => h('th', { class: i && i < 7 ? 'num' : null, 'data-nosort': i === 7 ? '' : null }, x)))), tbody))
            : h('ak-empty', { heading: 'No cameras in this range' }), more))));
      if (camTable) sortable(camTable, 'stats.cameras', () => { if (rows.length > ROWS) fillRows(); });
    } else {
      const f = d.figures || {};
      kept(h('div', { class: 'st-tab' },
        h('div', { class: 'st-figs' },
          figure('People signed in, at most', num(f.people), null, h('span', { class: 'sec' }, f.peopleAt ? `at ${when(f.peopleAt, 'near')}` : '')),
          figure('Live streams, at most', num(f.live), null, h('span', { class: 'sec' }, f.liveAt ? `at ${when(f.liveAt, 'near')}` : '')),
          figure('Answer time of this service', ms(f.median), 'median', said('clock', `95 % within ${ms(f.p95)}`, 'idle')),
          figure('Errors and warnings', `${num(f.errors)} / ${num(f.warnings)}`, null, f.errors ? said('error', 'in its log', 'bad') : f.warnings ? said('warn', 'in its log', 'warn') : said('check', 'None in its log', 'ok'))),
        h('div', { class: 'st-grid' },
          card('Viewing', 'at the same time, at most', add(chart(t, [{ name: 'Live streams', values: d.viewing.live }, { name: 'Archive sessions', values: d.viewing.archive }, { name: 'Exports writing', values: d.viewing.exports }], { step: true }))),
          card('Sent to browsers', 'pictures of live and archive', add(chart(t, [{ name: 'Sent', values: d.sent }], { fmt: rate }))),
          card('Memory', 'of this service', add(chart(t, [{ name: 'Memory', values: d.memory }], { fmt: mb }))),
          card('Processor', 'of this service, of all cores', add(chart(t, [{ name: 'Processor', values: d.cpu }], { fmt: pct, least: 5 }))),
          card('Answer time of its pages', 'requests, without live pictures', add(chart(t, [{ name: 'Median', values: d.routes.median }, { name: '95 % within', values: d.routes.p95 }], { fmt: ms }))))));
    }
    return undefined;
  }

  const again = () => { fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading the statistics' })); read(); };
  typed.hidden = range !== 'own';
  choice.addEventListener('change', () => {
    const [from, to] = span();
    range = choice.value;
    keep('oxc.stats.range', range);
    if (range === 'own') { own = { from, to }; begin.set(from); end.set(to); }
    typed.hidden = range !== 'own';
    again();
  });
  // Only a whole range is asked for: a moment half typed is no range yet.
  const take = debounce(() => { if (over || range !== 'own' || !(Number.isFinite(begin.value) && Number.isFinite(end.value) && end.value > begin.value)) return; own = { from: begin.value, to: end.value }; again(); }, 400);
  for (const f of [begin, end]) f.addEventListener('change', take);
  seg.addEventListener('change', (e) => { if (e.target !== seg) return; tab = e.detail; keep('oxc.stats.tab', tab); again(); });
  const redraw = debounce(() => charts.forEach((c) => c.draw()), 150);
  const sized = 'ResizeObserver' in window ? new ResizeObserver(redraw) : null;
  sized?.observe(body);

  main.classList.add('st-page');
  fill(main, h('div', { class: 'st' },
    h('div', { class: 'st-head' }, seg, choice, typed, h('span', { class: 'grow' }), usage, csv),
    failed, body));
  if (chosenBefore) {
    readUsage();
    again();
  } else {
    fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading the statistics' }));
    readUsage().then((u) => {
      if (over || kept('oxc.stats.range')) return; // chosen by hand meanwhile: that reading is under way
      if (u?.since) { range = holdsAll(u.since); choice.value = range; }
      again();
    });
  }
  return {
    stop() { over = true; shown?.close(); clearTimeout(timer); sized?.disconnect(); main.classList.remove('st-page'); },
  };
}

/** The small curve of a row: the bit rate over the range. */
function spark(values) {
  if (!values?.length) return null;
  const [W, H] = [120, 20];
  const most = Math.max(1, ...values);
  const d = values.map((v, i) => `${i ? 'L' : 'M'}${((i / Math.max(1, values.length - 1)) * W).toFixed(1)},${(H - 1 - (v / most) * (H - 2)).toFixed(1)}`).join('');
  return s('svg', { class: 'st-spark', width: W, height: H, viewBox: `0 0 ${W} ${H}`, 'aria-hidden': 'true' }, s('path', { class: 'st-line c1', d }));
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
