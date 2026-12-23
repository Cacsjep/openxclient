// Statistics over time (crate::statistics of the service): the page Statistics (key `statistics`, the button in the
// notch at the bottom of the Overview) and its settings (key `statsettings`, under System › OpenXClient). For administrators.
//
//   statisticsPage(main, ctx)   one page: a strip of all that is kept, a list, an overview and details; time is chosen by zooming
//   statisticsSettings(main, ctx)
//
// The charts are drawn here as SVG elements (never as markup text): one measure per axis, a crosshair and a tip
// under the pointer, the arrow keys move it too. Colours `--st-1` to `--st-4` (app.css), the same order everywhere.
import { h, fill, icon, when, keep, kept, debounce, bitrate, bytes, plural, toast, byName, matches } from './util.js';
import { get, put, del } from './api.js';
import { confirmDialog, said, shareBar, run, keepFocus, sortable, sortChoice } from './ui.js';
import { card as settingsCard } from './sheet.js';

const MIN = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;
/** The shortest and the longest time shown; one reading of the service holds a year at most. */
const LEAST = 10 * MIN;
const YEAR = 365 * DAY;
/** The page reads again this often while its time ends now; the strip over everything less often. */
const AGAIN = 30_000;
const STRIP_AGAIN = 300_000;
/** Rows of the table of cameras, and cameras of the list, shown at most. */
const ROWS = 200;
/** The parts of the page: the routes of the service and what their headings say. */
const PARTS = { milestone: 'Milestone', recorders: 'Recording servers', cameras: 'Cameras', service: 'This service' };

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
 * (a series written every 5 minutes in a range of 30-s points). `onZoom(from, to)` takes a stretch dragged over
 * (both null: a double click, everything), `onWheel(time, factor)` Ctrl and the wheel, `onHover(time)` the time
 * under the crosshair; `at(time)` of the result shows the crosshair there without a tip (the charts of a page go together).
 */
function chart(t, lines, { fmt = num, height = 170, step = false, most = null, least = null, names = null, join = 0, onZoom = null, onWheel = null, onHover = null } = {}) {
  least ??= fmt === ms ? 4 : fmt === rate ? 125_000 : fmt === pct || fmt === mb ? 4 : 0;
  const plot = h('div', { class: 'st-plot', tabindex: '0', role: 'img' });
  const tip = h('div', { class: 'st-tip', hidden: true, role: 'status' });
  // The height is held while the chart is drawn anew, so that a page read again does not scroll away.
  plot.style.minHeight = `${height}px`;
  const el = h('div', { class: 'st-chart' },
    lines.length > 1 ? h('div', { class: 'st-legend' }, lines.map((l, k) => h('span', {}, h('i', { class: `c${l.c || k + 1}` }), l.name))) : null,
    plot, tip);
  const all = lines.flatMap((l) => l.values).filter((v) => v !== null && v !== undefined);
  plot.setAttribute('aria-label', `${lines.map((l) => l.name).join(', ')}: ${all.length ? `from ${fmt(Math.min(...all))} to ${fmt(Math.max(...all))}` : 'nothing written in this range'}`);
  const { high, every: gridEvery } = most ? { high: most, every: most / 4 } : scale(Math.max(least, ...all), step);
  const span = t.length > 1 ? t[t.length - 1] - t[0] : HOUR;
  let at = -1;
  let told = true; // whether the crosshair has its tip
  let drag = null; // where a stretch dragged over began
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
    // The day where it changes, else the time of day: a row of the same date says nothing.
    let day = '';
    for (let i = 0; i < t.length; i += every) {
      const date = when(t[i], 'day');
      const text = date !== day ? date : when(t[i], 'minute');
      day = date;
      g.append(s('text', { x: x(i), y: height - 6, 'text-anchor': i === 0 ? 'start' : 'middle' }, text));
    }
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
    g.append(s('rect', { class: 'st-sel', y: T, height: height - T - B, visibility: 'hidden' }));
    g.append(s('line', { class: 'st-cross', y1: T, y2: height - B, visibility: 'hidden' }));
    lines.forEach((l, k) => g.append(s('circle', { class: `st-dot hover c${l.c || k + 1}`, r: 4, visibility: 'hidden' })));
    fill(plot, g);
    if (at >= 0) mark(at, told);
  }

  function mark(i, withTip = true) {
    at = i;
    told = withTip;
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
    if (!withTip) { tip.hidden = true; return; }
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
  // The other charts first: this one then puts its own tip over what they were told.
  const point = (i) => { onHover?.(i < 0 ? null : t[i]); mark(i); };

  /** Where the pointer is in the plot, in its pixels, kept inside the axes. */
  const across = (e) => Math.max(geometry.L, Math.min(geometry.W - geometry.R, e.clientX - plot.getBoundingClientRect().left));
  const timeAt = (px) => {
    const { L, R, W } = geometry;
    // The last point stands for a step of time: the right edge is its end, so that a stretch can reach now.
    if (px >= W - R - 3) return t[t.length - 1] + (t[1] - t[0]);
    return t[0] + ((px - L) / (W - L - R)) * (t[t.length - 1] - t[0]);
  };
  const paintStretch = (px) => {
    const sel = plot.querySelector('.st-sel');
    if (!sel) return;
    if (px === null) { sel.setAttribute('visibility', 'hidden'); return; }
    sel.setAttribute('x', Math.min(drag, px));
    sel.setAttribute('width', Math.abs(px - drag));
    sel.setAttribute('visibility', 'visible');
  };
  const drop = () => { drag = null; delete plot.dataset.drag; paintStretch(null); };

  plot.addEventListener('pointerdown', (e) => {
    if (!onZoom || e.button !== 0 || t.length < 2 || !geometry) return;
    drag = across(e);
    plot.dataset.drag = ''; // the page does not draw anew under a drag
    plot.setPointerCapture(e.pointerId);
  });
  plot.addEventListener('pointerup', (e) => {
    if (drag === null) return;
    const [a, b] = [drag, across(e)].sort((x, y) => x - y);
    drop();
    if (b - a > 6) onZoom(timeAt(a), timeAt(b));
  });
  plot.addEventListener('pointercancel', drop);
  plot.addEventListener('lostpointercapture', drop);
  plot.addEventListener('dblclick', () => onZoom?.(null, null));
  // Only with Ctrl: the wheel alone scrolls the page.
  plot.addEventListener('wheel', (e) => {
    if (!onWheel || !e.ctrlKey || !e.deltaY || t.length < 2 || !geometry) return;
    e.preventDefault();
    onWheel(timeAt(across(e)), e.deltaY > 0 ? 1.25 : 0.8);
  }, { passive: false });
  plot.addEventListener('pointermove', (e) => {
    if (!t.length) return;
    if (drag !== null) paintStretch(across(e));
    point(index(e));
  });
  plot.addEventListener('pointerleave', () => point(-1));
  plot.addEventListener('blur', () => point(-1));
  plot.addEventListener('keydown', (e) => {
    if (!t.length) return;
    const go = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity }[e.key];
    if (go === undefined) { if (e.key === 'Escape') point(-1); return; }
    e.preventDefault();
    point(Math.max(0, Math.min(t.length - 1, at < 0 ? t.length - 1 : at + go)));
  });

  /** The crosshair at a time another chart shows; nothing outside what this one holds. */
  function show(time) {
    const last = t.length - 1;
    const width = last > 0 ? t[1] - t[0] : HOUR;
    if (time === null || last < 0 || time < t[0] - width || time > t[last] + width) return mark(-1);
    return mark(last ? Math.max(0, Math.min(last, Math.round(((time - t[0]) / (t[last] - t[0])) * last))) : 0, false);
  }
  return { el, draw, at: show };
}

/** A card with a heading and a quiet line beside it. */
const card = (title, sub, ...kids) => h('section', { class: 'st-card' }, h('header', {}, h('h2', { class: 'cap' }, title), sub ? h('span', { class: 'sec' }, sub) : null), ...kids);
/** How long something lasted, in the two largest units: "45 s", "12 min", "3 h 5 min", "2 d 4 h". */
const lasted = (ms) => {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s`;
  const [d, hr, min] = [Math.floor(s / 86400), Math.floor((s % 86400) / 3600), Math.floor((s % 3600) / 60)];
  return d ? `${d} d${hr ? ` ${hr} h` : ''}` : hr ? `${hr} h${min ? ` ${min} min` : ''}` : `${min} min`;
};

/**
 * When a camera was offline: a stepped line, online or offline, over the times `t` of the other charts of its detail
 * (owner, 2026-12-23). `one` is the camera as the service answers it; `draw` makes a chart of the page.
 */
function outageCard(one, t, draw) {
  const spans = one.outages || [];
  const [from, to] = one.range || [0, 0];
  if (!spans.length || !(to > from)) return card('Outages', null, h('p', { class: 'sec st-none' }, 'No outage in this range.'));
  // Online or offline over the range, on the times of the other charts and with edges, not bars (owner, 2026-12-23):
  // a point is offline when an outage touches its time, so that one of 30 seconds shows in a range of weeks.
  const width = t.length > 1 ? t[1] - t[0] : to - from;
  const off = t.map((at) => spans.some(([a, b]) => a < at + width && b > at));
  // The way down, the time offline and the way up again are a line of their own, in red.
  const down = off.map((o, i) => (o ? 0 : off[i - 1] || off[i + 1] ? 1 : null));
  const names = (i) => { const hit = spans.filter(([a, b]) => a < t[i] + width && b > t[i]); return hit.length ? hit.slice(0, 3).map(([a, b]) => `${when(a)} to ${b >= to ? 'now, still offline' : when(b)} · ${lasted(b - a)}`).join('; ') : ''; };
  return card('Outages', null, draw(t, [{ name: 'Online', values: off.map((o) => (o ? 0 : 1)), c: 3 }, { name: 'Offline', values: down, c: 'bad' }], { step: true, most: 1, height: 120, names, fmt: (v) => (v >= 1 ? 'Online' : v <= 0 ? 'Offline' : '') }));
}

// ---------- the parts of the page

const clamp = (v, low, high) => Math.max(low, Math.min(high, v));
/** The one order of the cameras until a column is chosen: lost most often first, then least online, then by name. */
const inOrder = (cameras) => [...cameras].sort((a, b) => (b.lost - a.lost) || ((a.online ?? 101) - (b.online ?? 101)) || byName(a.name, b.name));
const reading = () => h('ak-empty', { kind: 'loading', heading: 'Reading the statistics' });

/** A part of a reading: its sentence when it failed or holds nothing, else what `made` makes of it. */
function part(d, made) {
  if (!d) return reading();
  if (d.error) return h('ak-banner', { kind: 'bad' }, d.error);
  if (d.empty) return h('ak-empty', { heading: 'No statistics yet' });
  return made(d, d.t || []);
}

function milestonePart(d, t, draw) {
  return h('div', { class: 'st-tab' },
    h('div', { class: 'st-grid' },
      card('Answer time of the management server', 'every request', draw(t, [{ name: 'Median', values: d.answer.median }, { name: '95 % within', values: d.answer.p95 }, { name: 'Slowest', values: d.answer.max }], { fmt: ms, height: 200 })),
      card('Requests a minute', null, draw(t, [{ name: 'Requests', values: d.requests.all }, { name: 'Failed', values: d.requests.failed }], { fmt: per })),
      card('Waiting for a slot', 'at most 6 requests at once', draw(t, [{ name: 'Longest wait', values: d.wait }], { fmt: ms }))));
}

/** How many recording servers were connected, on failover or not connected. */
function stateCard(d, t, draw) {
  const st = d.state || {};
  const names = (i) => [st.middleNames?.[i], st.badNames?.[i] ? `Not connected: ${st.badNames[i]}` : ''].filter(Boolean).join(' · ');
  return card('State', 'how many recording servers were connected, on failover or not connected',
    draw(t, [{ name: 'Connected', values: st.good || [], c: 3 }, { name: 'On failover', values: st.middle || [], c: 1 }, { name: 'Not connected', values: st.bad || [], c: 2 }], { step: true, names }));
}

/** One recording server. */
function recorderPart(d, t, draw) {
  const one = d.chosen;
  const storages = (one?.storages || []).slice(0, 4);
  return h('div', { class: 'st-grid' },
    stateCard(d, t, draw),
    one ? card('Incoming and recorded', one.name, draw(t, [{ name: 'Incoming', values: one.incoming }, { name: 'Recorded', values: one.recorded, c: 3 }], { fmt: rate })) : null,
    one ? card('Answer time of its status service', one.name, draw(t, [{ name: 'Median', values: one.answer.median }, { name: 'Slowest', values: one.answer.max }], { fmt: ms })) : null,
    one && storages.length ? card('Storage', 'how full', draw(t, storages.map((x) => ({ name: x.name, values: x.pct })), { fmt: pct, most: 100 })) : null,
    one ? card('Cameras', one.name, draw(t, [{ name: 'Online', values: one.online, c: 3 }, { name: 'Offline', values: one.offline, c: 2 }], { step: true })) : null,
    !one ? h('ak-empty', { heading: 'No recording servers in this range' }) : null);
}

/** All cameras: how many were offline, and the table. `search()` narrows it; `refill` of the result fills it anew. */
function camerasPart(d, t, draw, search, pick, find) {
  const off = d.offline || {};
  const names = (i) => [off.badNames?.[i] ? `Offline: ${off.badNames[i]}` : '', off.middleNames?.[i] ? `Not licensed: ${off.middleNames[i]}` : ''].filter(Boolean).join(' · ');
  const rows = inOrder(d.cameras || []);
  const tbody = h('tbody');
  const more = h('p', { class: 'sec st-more' });
  let camTable = null;
  const refill = () => {
    // A part of the rows is shown: they are chosen by the order of the column a press chose, not cut first.
    const list = rows.filter((r) => matches(r.name, search()));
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
    fill(tbody, list.slice(0, ROWS).map((r) => h('tr', { tabindex: '0', dataset: { id: r.id, focus: `row:${r.id}` } },
      h('td', {}, r.name), h('td', { class: 'num', dataset: v(r.online) }, r.online === null ? '–' : `${num(r.online, 1)} %`), h('td', { class: 'num', dataset: v(r.lost) }, r.lost ? said('warn', num(r.lost), 'warn') : '0'),
      h('td', { class: 'num', dataset: v(r.bps) }, rate(r.bps)), h('td', { class: 'num', dataset: v(r.fps) }, fps(r.fps)), h('td', { class: 'num', dataset: v(r.asked) }, fps(r.asked)),
      h('td', { class: 'num', dataset: v(r.used) }, bytes(r.used) || '–'), h('td', {}, spark(r.spark)))));
    more.textContent = list.length > ROWS ? `${num(list.length - ROWS)} more. Narrow the search to see them.` : '';
    if (camTable) sortable(camTable, 'stats.cameras', () => { if (rows.length > ROWS) refill(); });
  };
  refill();
  tbody.addEventListener('click', (e) => { const row = e.target.closest('tr[data-id]'); if (row) pick(row.dataset.id); });
  tbody.addEventListener('keydown', (e) => { const row = e.target.closest('tr[data-id]'); if (row && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); pick(row.dataset.id); } });
  const el = h('div', { class: 'st-grid' },
    card('Cameras offline', 'how many at a time', draw(t, [{ name: 'Offline', values: off.bad || [], c: 2 }, { name: 'Not licensed', values: off.middle || [], c: 4 }], { step: true, names })),
    card('Cameras', 'press a camera for its curves', find,
      rows.length ? h('div', { class: 'st-wide' }, camTable = h('table', { class: 'st-table' },
        h('thead', {}, h('tr', {}, ['Camera', 'Online', 'Times lost', 'Bit rate, average', 'Frames a second', 'Asked for', 'Used space', 'Bit rate over the range'].map((x, i) => h('th', { class: i && i < 7 ? 'num' : null, 'data-nosort': i === 7 ? '' : null }, x)))), tbody))
        : h('ak-empty', { heading: 'No cameras in this range' }), more));
  if (camTable) sortable(camTable, 'stats.cameras', () => { if (rows.length > ROWS) refill(); });
  return { el, refill };
}

/** The cameras that stand out, five of each: a press on one shows its curves. */
function camerasRanked(d, pick) {
  const rows = d.cameras || [];
  const ranked = (title, sub, value, words) => {
    const top = rows.filter((r) => value(r) > 0).sort((a, b) => value(b) - value(a) || byName(a.name, b.name)).slice(0, 5);
    const most = Math.max(1, ...top.map(value));
    return card(title, sub, top.length ? h('div', { class: 'st-rank' }, top.map((r) => h('button', { type: 'button', dataset: { focus: `rank:${title}:${r.id}` }, onclick: () => pick(r.id) },
      h('span', {}, r.name), h('i', { 'aria-hidden': 'true' }, h('b', { style: `width:${Math.max(2, (value(r) / most) * 100)}%` })), h('small', {}, words(r))))) : h('p', { class: 'sec st-none' }, 'None in this range.'));
  };
  return h('div', { class: 'st-grid st-three' },
    ranked('Most outages', 'times lost', (r) => r.lost || 0, (r) => num(r.lost)),
    ranked('Least online', 'of the time shown', (r) => (r.online === null || r.online === undefined ? 0 : 100 - r.online), (r) => `${num(r.online, 1)} %`),
    ranked('Below the frame rate asked for', 'frames a second missing', (r) => (r.asked && r.fps !== null && r.fps !== undefined ? Math.max(0, r.asked - r.fps) : 0), (r) => `${fps(r.fps)} of ${fps(r.asked)}`),
    ranked('Highest bit rate', 'on average', (r) => r.bps || 0, (r) => rate(r.bps)),
    ranked('Most space used', 'recordings', (r) => r.used || 0, (r) => bytes(r.used)));
}

/** The curves of one camera. */
function cameraPart(got, t, draw) {
  const one = got.chosen;
  if (!one) return h('ak-empty', { heading: 'Nothing was written for this camera in this range' });
  const coarse = Math.max(0, Math.ceil(300 / (got.step || 300)) - 1); // a single camera is written every 5 minutes
  return h('div', { class: 'st-grid st-one' },
    outageCard(one, t, draw),
    card('Frames a second', 'what came and what the camera was asked for', draw(t, [{ name: 'Received', values: one.fps }, { name: 'Asked for', values: one.asked }], { fmt: fps, join: coarse })),
    card('Bit rate per stream', null, one.streams.length ? draw(t, one.streams.slice(0, 4).map((x) => ({ name: x.name, values: x.bps })), { fmt: rate, join: coarse }) : h('ak-empty', { heading: 'No stream figures in this range' })));
}

function servicePart(d, t, draw) {
  return h('div', { class: 'st-tab' },
    h('div', { class: 'st-grid' },
      card('Viewing', 'at the same time, at most', draw(t, [{ name: 'Live streams', values: d.viewing.live }, { name: 'Archive sessions', values: d.viewing.archive }, { name: 'Exports writing', values: d.viewing.exports }], { step: true })),
      card('Sent to browsers', 'pictures of live and archive', draw(t, [{ name: 'Sent', values: d.sent }], { fmt: rate })),
      card('Memory', 'of this service', draw(t, [{ name: 'Memory', values: d.memory }], { fmt: mb })),
      card('Processor', 'of this service, of all cores', draw(t, [{ name: 'Processor', values: d.cpu }], { fmt: pct, least: 5 })),
      card('Answer time of its pages', 'requests, without live pictures', draw(t, [{ name: 'Median', values: d.routes.median }, { name: '95 % within', values: d.routes.p95 }], { fmt: ms }))));
}

// ---------- the page

export function statisticsPage(main, { chrome }) {
  chrome({ title: 'Statistics', icon: 'chart' });
  // The time shown: `span` long (Infinity: all there is), ending at `to` (null: now, and it goes on with it).
  const spanBefore = Number(kept('oxc.stats.span'));
  let span = spanBefore > 0 ? spanBefore : Infinity;
  let to = null;
  let since = Date.now() - DAY; // the oldest that is kept, once the service has said
  // What is shown: 'overview', 'milestone', 'service', 'recorder:<id>' or 'camera:<id>'.
  let at = /^(milestone|service|cameras|(recorder|camera):[0-9a-f-]+)$/i.test(kept('oxc.stats.at')) ? kept('oxc.stats.at') : 'overview';
  let unchecked = at.includes(':'); // a thing kept from before may be gone
  let data = {}; // the answers of the last reading, by what was asked
  let lists = { recorders: [], cameras: [] };
  let charts = [];
  let refill = null; // fills the rows of the table of cameras shown again
  let timer = null;
  let stripTimer = null;
  let asked = 0;
  let over = false;
  let search = '';
  let points = []; // the strip: [time, width, cameras offline]
  let dragging = null; // the strip held: where in the window, and whether it moved

  // No list beside the page (owner, 2026-12-23): the overview leads to everything; the cameras and the recording
  // servers have a search of their own, kept across readings with what is typed, its focus and its caret.
  const find = h('ak-field', { type: 'search', placeholder: 'Search cameras', class: 'st-find', 'aria-label': 'Search cameras' });
  const findServer = h('ak-field', { type: 'search', placeholder: 'Search recording servers', class: 'st-find', 'aria-label': 'Search recording servers' });
  let serverRows = null; // fills the recording servers shown again
  find.addEventListener('input', debounce(() => { search = find.value.trim(); refill?.(); }, 150));
  findServer.addEventListener('input', debounce(() => serverRows?.(), 150));
  const content = h('div', { class: 'st-main' });
  const stripPlot = h('div', { class: 'st-over', tabindex: '0', role: 'group' });
  const stripAll = h('span', {}); // why the strip could not be read
  const words = h('b', {});
  const long = h('span', { class: 'sec' });
  const usage = h('span', { class: 'sec' });

  const query = () => {
    const [a, b] = range();
    return `from=${Math.round(a)}&to=${Math.round(b)}`;
  };
  // One button for each part, made once: it keeps its state while the page is read again.

  // ----- the window of time

  const longest = () => clamp(Date.now() - since, LEAST, YEAR);
  const begins = () => Math.min(since, Date.now() - LEAST);
  function range() {
    const s = clamp(span, LEAST, longest());
    const end = to ?? Date.now();
    return [end - s, end];
  }

  /** Shows from `a` to `b`, as far as it is kept; `later`: the reading follows when the strip is let go. */
  function zoomTo(a, b, later = false) {
    const now = Date.now();
    const s = clamp(b - a, LEAST, longest());
    const from = Math.max(Math.min((a + b - s) / 2, now - s), begins());
    const nextSpan = s >= longest() ? Infinity : s;
    const nextTo = from + s >= now - Math.max(30_000, s / 100) ? null : from + s;
    if (nextSpan === span && nextTo === to) return false;
    [span, to] = [nextSpan, nextTo];
    keep('oxc.stats.span', Number.isFinite(span) ? Math.round(span) : null);
    moved(later);
    return true;
  }
  const everything = () => { span = Infinity; to = null; keep('oxc.stats.span', null); moved(); };
  const zoom = (factor, around) => { const [a, b] = range(); const mid = around ?? (a + b) / 2; zoomTo(mid - (mid - a) * factor, mid + (b - mid) * factor); };
  const shift = (part) => { const [a, b] = range(); zoomTo(a + part * (b - a), b + part * (b - a)); };

  const soon = debounce(() => read(), 300);
  /** The window changed: what is under way writes nothing any more, and it is read once it rests. */
  function moved(later = false) {
    asked += 1;
    clearTimeout(timer);
    paintWindow();
    if (later) soon.cancel();
    else soon();
  }

  function paintWindow() {
    const [a, b] = range();
    words.textContent = `${when(a, 'near')} to ${to === null ? 'now' : when(b, 'near')}`;
    long.textContent = `· ${lasted(b - a)}`;
    drawStrip();
  }

  // ----- the strip of all that is kept

  // The strip: bars over everything that is kept (a bar where something was written, higher and red where cameras
  // were offline), the days under them, and the time shown as a field with a handle at each end (owner, 2026-12-23).
  const [BARS, DAYS] = [44, 16];
  function drawStrip() {
    const [first, now] = [begins(), Date.now()];
    const [W, H] = [Math.max(100, stripPlot.clientWidth || 600), BARS + DAYS];
    const x = (v) => ((clamp(v, first, now) - first) / (now - first)) * W;
    const values = points.map((p) => p[2]).filter((v) => v !== null && v !== undefined);
    const most = Math.max(1, ...values);
    // Red is more offline than at the best time kept: cameras that are never online do not paint everything red.
    const usual = values.length ? Math.min(...values) : 0;
    // One bar every 6 px: the most cameras offline of what falls into it; none where nothing was written.
    const bars = new Map();
    for (const [t, , v] of points) {
      if (v === null || v === undefined) continue;
      const k = Math.floor(x(t) / 6);
      bars.set(k, Math.max(bars.get(k) ?? 0, v));
    }
    const drawn = [...bars].map(([k, v]) => { const high = (0.25 + 0.75 * (v / most)) * (BARS - 4); return s('rect', { class: v > usual ? 'st-bar st-bad' : 'st-bar', x: k * 6 + 1, y: (BARS - high).toFixed(1), width: 4, height: high.toFixed(1), rx: 1 }); });
    const days = [];
    // The days where they begin; under two days the hours.
    const every = now - first > 2 * DAY ? DAY : now - first > 6 * HOUR ? 3 * HOUR : HOUR;
    const start = new Date(first);
    start.setMinutes(0, 0, 0);
    if (every === DAY) start.setHours(0);
    let last = -100;
    for (let t = start.getTime(); t < now; t += every) {
      if (t < first || x(t) - last < 70 || x(t) > W - 30) continue;
      last = x(t);
      days.push(s('line', { class: 'st-grid', x1: last.toFixed(1), x2: last.toFixed(1), y1: BARS, y2: BARS + 4 }), s('text', { x: (last + 4).toFixed(1), y: H - 3 }, when(t, every === DAY ? 'day' : 'minute')));
    }
    const [a, b] = range();
    const left = x(a);
    const wide = Math.max(6, x(b) - left);
    const handle = (at) => [s('rect', { class: 'st-handle', x: (at - 4).toFixed(1), y: BARS / 2 - 11, width: 8, height: 22, rx: 3 }), s('line', { class: 'st-grip', x1: at.toFixed(1), x2: at.toFixed(1), y1: BARS / 2 - 5, y2: BARS / 2 + 5 })];
    fill(stripPlot, s('svg', { width: W, height: H, viewBox: `0 0 ${W} ${H}`, 'aria-hidden': 'true' },
      s('line', { class: 'st-grid', x1: 0, x2: W, y1: BARS + 0.5, y2: BARS + 0.5 }), drawn, days,
      s('rect', { class: 'st-frame', x: left.toFixed(1), y: 1, width: wide.toFixed(1), height: BARS - 2, rx: 5 }),
      handle(Math.max(4, left)), handle(Math.min(W - 4, left + wide))));
    stripPlot.setAttribute('aria-label', `Time shown: ${words.textContent}, ${lasted(b - a)}. Left and right move it, plus and minus zoom, Home shows everything.`);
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
    const moved = dragging.end === 'from' ? zoomTo(Math.min(t, b - LEAST), b, true) : dragging.end === 'to' ? zoomTo(a, Math.max(t, a + LEAST), true) : zoomTo(t - dragging.hold, t - dragging.hold + (b - a), true);
    if (moved) dragging.changed = true;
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

  async function readUsage() {
    try {
      const u = await get('statistics/settings');
      if (over) return;
      since = u.since || Date.now() - DAY;
      usage.textContent = [u.since ? `Kept since ${when(u.since, 'date')}` : null, `${bytes(u.bytes)} of ${bytes(u.maxMb * 1048576)}`, u.keep ? null : 'not kept now'].filter(Boolean).join(' · ');
    } catch {
      // Not known how far back it goes: as far as one reading reaches. The readings themselves say what is wrong.
      if (!over) { since = Date.now() - YEAR; usage.textContent = ''; }
    }
  }

  async function readStrip() {
    clearTimeout(stripTimer);
    try {
      const got = [];
      const now = Date.now();
      // One reading holds a year at most: more is read a year at a time.
      for (let a = begins(); a < now; a += YEAR) {
        const d = await get(`statistics/cameras?from=${Math.round(a)}&to=${Math.round(Math.min(now, a + YEAR))}`);
        if (over) return;
        (d.t || []).forEach((t, i) => got.push([t, d.step * 1000, d.offline?.bad?.[i]]));
      }
      points = got;
      stripAll.textContent = '';
    } catch (e) {
      if (over) return;
      stripAll.textContent = e.message;
    }
    drawStrip();
    stripTimer = setTimeout(stripAgain, STRIP_AGAIN);
  }
  async function stripAgain() {
    if (document.hidden) { stripTimer = setTimeout(stripAgain, STRIP_AGAIN); return; }
    await readUsage();
    if (over) return;
    paintWindow();
    readStrip();
  }

  function choose(key) {
    at = key;
    unchecked = false;
    keep('oxc.stats.at', at);
    const fromContent = content.contains(document.activeElement);
    data = {};
    paint();
    if (fromContent) content.querySelector('[data-focus="back"]')?.focus({ preventScroll: true });
    main.scrollTop = 0;
    read();
  }

  // ----- the content

  // The charts of the page go together: one crosshair, and a stretch dragged over in any of them is the window of all.
  const together = {
    onZoom: (a, b) => (a === null ? everything() : zoomTo(a, b)),
    onWheel: (time, factor) => zoom(factor, time),
    onHover: (time) => charts.forEach((c) => c.at(time)),
  };
  const draw = (t, lines, options) => {
    const c = chart(t, lines, { ...options, ...together });
    charts.push(c);
    return c.el;
  };
  const nameOf = () => {
    if (PARTS[at]) return PARTS[at];
    const [kind, id] = at.split(':');
    const found = lists[`${kind}s`].find((x) => x.id === id);
    return found?.name || data.one?.chosen?.name || data.recorders?.chosen?.name || (kind === 'camera' ? 'Camera' : 'Recording server');
  };
  const sect = (p, target) => h('div', { class: 'st-sect' }, h('h2', { class: 'cap' }, PARTS[p]), h('span', { class: 'grow' }),
    target ? h('button', { type: 'button', class: 'pill small', 'aria-label': `Details of ${PARTS[p]}`, dataset: { focus: `details:${p}` }, onclick: () => choose(target) }, 'Details ›') : null);

  /** The recording servers by name, with a search: a press on one shows its curves. */
  function serversCard() {
    const rows = h('div', { class: 'st-rank st-names' });
    serverRows = () => {
      const list = [...lists.recorders].sort((a, b) => byName(a.name, b.name)).filter((r) => matches(r.name, findServer.value.trim()));
      fill(rows, list.slice(0, ROWS).map((r) => h('button', { type: 'button', dataset: { focus: `recorder:${r.id}` }, onclick: () => choose(`recorder:${r.id}`) }, h('span', {}, r.name), h('small', { 'aria-hidden': 'true' }, '›'))),
        list.length ? null : h('p', { class: 'sec st-none' }, 'No recording server of that name.'),
        list.length > ROWS ? h('p', { class: 'sec st-more' }, `${num(list.length - ROWS)} more. Narrow the search to see them.`) : null);
    };
    serverRows();
    return card('Recording servers', 'press one for its curves', findServer, rows);
  }

  function overview() {
    const all = [data.milestone, data.recorders, data.cameras, data.service];
    if (all.every((d) => !d)) return reading();
    if (all.every((d) => d?.empty)) return h('ak-empty', { heading: 'No statistics yet' });
    return [
      sect('recorders'), part(data.recorders, (d, t) => h('div', { class: 'st-grid' }, stateCard(d, t, draw), serversCard())),
      sect('cameras', 'cameras'), part(data.cameras, (d, t) => {
        const made = camerasPart(d, t, draw, () => search, (id) => choose(`camera:${id}`), find);
        refill = made.refill;
        return made.el;
      }),
      // What is watched comes first: the cameras and the recording servers; this service is last (owner, 2026-12-23).
      sect('milestone', 'milestone'), part(data.milestone, (d, t) => milestonePart(d, t, draw)),
      sect('service', 'service'), part(data.service, (d, t) => servicePart(d, t, draw)),
    ];
  }

  function detail() {
    const shown = at === 'milestone' ? part(data.milestone, (d, t) => milestonePart(d, t, draw))
      : at === 'service' ? part(data.service, (d, t) => servicePart(d, t, draw))
        : at === 'cameras' ? part(data.cameras, (d, t) => {
          const made = camerasPart(d, t, draw, () => search, (id) => choose(`camera:${id}`), find);
          refill = made.refill;
          return [camerasRanked(d, (id) => choose(`camera:${id}`)), made.el];
        })
        : at.startsWith('recorder:') ? part(data.recorders, (d, t) => recorderPart(d, t, draw))
          : part(data.one, (d, t) => cameraPart(d, t, draw));
    return [
      h('div', { class: 'st-crumb' }, h('button', { type: 'button', class: 'pill small', dataset: { focus: 'back' }, onclick: () => choose('overview') }, 'Overview'), h('span', { class: 'sec', 'aria-hidden': 'true' }, '›'), h('span', {}, nameOf())),
      shown,
    ];
  }

  function paint() {
    const held = content.contains(document.activeElement) ? document.activeElement.closest('[data-focus]')?.dataset.focus : null;
    charts = [];
    refill = null;
    serverRows = null;
    fill(content, at === 'overview' ? overview() : detail());
    charts.forEach((c) => c.draw());
    // The chart focused is found again by the heading of its card.
    content.querySelectorAll('.st-card').forEach((el) => el.querySelector('.st-plot')?.setAttribute('data-focus', `chart:${el.querySelector('h2').textContent}`));
    if (held) content.querySelector(`[data-focus="${CSS.escape(held)}"]`)?.focus({ preventScroll: true });
  }

  // ----- reading

  /** Something is in the hand: the page is not drawn anew under it. */
  const busy = () => dragging || content.querySelector('[data-drag]') || find.contains(document.activeElement) || findServer.contains(document.activeElement);
  const again = () => { clearTimeout(timer); timer = setTimeout(() => read(true), AGAIN); };

  /** `auto`: a reading of its own every 30 s. */
  async function read(auto = false) {
    clearTimeout(timer);
    if (auto && (document.hidden || busy())) return again();
    const mine = ++asked;
    const q = query();
    const of = at;
    // The list names the recording servers and cameras, whatever is shown.
    const paths = {
      recorders: `statistics/recorders?${q}${of.startsWith('recorder:') ? `&recorder=${encodeURIComponent(of.slice(9))}` : ''}`,
      cameras: `statistics/cameras?${q}`,
    };
    if (of === 'overview' || of === 'milestone') paths.milestone = `statistics/milestone?${q}`;
    if (of === 'overview' || of === 'service') paths.service = `statistics/service?${q}`;
    if (of.startsWith('camera:')) paths.one = `statistics/cameras?${q}&camera=${encodeURIComponent(of.slice(7))}`;
    // One that fails does not hide the others.
    const got = Object.fromEntries(await Promise.all(Object.entries(paths).map(async ([key, path]) => {
      try { return [key, await get(path)]; } catch (e) { return [key, { error: e.message }]; }
    })));
    if (over || mine !== asked) return undefined;
    if (auto && busy()) return again();
    data = got;
    for (const key of ['recorders', 'cameras']) if (!got[key].error) lists[key] = got[key][key] || [];
    if (unchecked) {
      const [kind, id] = at.split(':');
      const list = got[`${kind}s`];
      if (list[`${kind}s`]) {
        unchecked = false;
        if (!list[`${kind}s`].some((x) => x.id === id)) return choose('overview');
      }
    }
    paintWindow(); // "from" goes on with now
    paint();
    // A time that is over does not change: it is read again only after a failure.
    if (to === null || Object.values(got).some((d) => d.error)) again();
    return undefined;
  }

  const redraw = debounce(() => { charts.forEach((c) => c.draw()); drawStrip(); }, 150);
  const sized = 'ResizeObserver' in window ? new ResizeObserver(redraw) : null;
  sized?.observe(content);
  sized?.observe(stripPlot);

  main.classList.add('st-page');
  fill(main, h('div', { class: 'st' },
    // No row of buttons under the strip (owner, 2026-12-23): the time shown and what is kept are its caption.
    h('div', { class: 'st-strip' }, stripPlot, h('div', { class: 'st-ends sec' }, h('span', { class: 'st-now' }, words, long), h('span', {}, usage, stripAll))),
    content));
  paint();
  // How far back it goes is known first: the window is cut to it.
  readUsage().then(() => {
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
      for (const d of [soon, narrow, redraw]) d.cancel();
      sized?.disconnect();
      main.classList.remove('st-page');
    },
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
