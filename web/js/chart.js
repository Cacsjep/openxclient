// A chart of values over time, drawn as SVG elements (never as markup text): lines of numbers on a value axis (a second
// one on the right where the units differ), a band of states under them for each switch or text, one crosshair with a
// tip at the pointer, and a drag that chooses a range. It knows nothing of who uses it. Look and tip are those of the
// rows of Statistics (`.st-tip` of app.css).
//
//   chart(el, options) -> { update(data), window(from, to), destroy() }
//
// options: `look` ('line' | 'step' | 'area' | 'bars'), `name` (for a screen reader), `keys` (false: no focus, no keys),
// `marked` (a time drawn as a line; `mark(time)` moves it, null takes it away; it stays when the data changes),
// `onRange(from, to)` (a stretch was dragged), `onPress(time)` (a press without a drag, only with `onRange`),
// `onWheel(factor, time)` (the wheel over the drawing: the time shown is to be that many times as long, `time` staying
// where it is; `window(from, to)` shows such a time at once, of the values there are), `onReset()` (double click), `onSize(width, height)` (the element got another size), and what `update` takes. data: null (reading), { why } (failed), or
// { from, to, step, count, lines: [{ name, unit, colour, avg, lo, hi }],
//   bands: [{ name, kind: 'switch' | 'text', spans: [[from, to, word]], more }], note }
// Point i of a line is the time from `from + i * step` to the next; null is no value. Times are milliseconds. A line
// with points of its own carries its `from` and `step`; one may say its values itself (`says(v)`), a band its words
// (`says(word)`) and the colour of its "on" (`fill`).
import { h, fill, when, clamp } from './util.js';

const NS = 'http://www.w3.org/2000/svg';
const DAY = 86_400_000;
const LEAST_CHOSEN = 60_000;
const COLOURS = ['var(--st-1)', 'var(--st-2)', 'var(--st-3)', 'var(--st-4)', 'var(--accent)', 'var(--green)'];
/** The colour of series `n`: those of the page, after them hues a golden angle apart. */
export const colourOf = (n) => COLOURS[n] ?? `hsl(${Math.round((n * 137.508) % 360)} 68% 56%)`;

function s(tag, attrs = {}, ...kids) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== null && v !== undefined) el.setAttribute(k, String(v));
  for (const k of kids.flat()) if (k !== null && k !== undefined) el.append(k);
  return el;
}
const written = (v) => v !== null && v !== undefined;
const num = (v, digits) => v.toLocaleString(undefined, { maximumFractionDigits: digits, minimumFractionDigits: 0 });
const valueSays = (v, unit) => `${num(v, Math.abs(v) >= 100 ? 1 : 2)}${unit ? ` ${unit}` : ''}`;
const stateSays = (band, word) => (band.kind === 'switch' ? (word === 'on' ? 'On' : 'Off') : word || '–');

/** The stretches of indices of `values` that are written without a hole. */
function stretches(values, n) {
  const out = [];
  for (let i = 0; i < n; i += 1) {
    if (!written(values[i])) continue;
    const last = out.at(-1);
    if (last && last[1] === i - 1) last[1] = i;
    else out.push([i, i]);
  }
  return out;
}

/** The part of `data` from `from` to `to`; outside of what it holds nothing is known. */
function partOf(data, from, to) {
  const lines = (data.lines || []).map((l) => {
    const step = l.step ?? data.step;
    const start = l.from ?? data.from;
    const first = Math.max(0, Math.floor((from - start) / step));
    const end = clamp(Math.ceil((to - start) / step), first, l.step ? l.avg.length : data.count ?? 0);
    const cut = (values) => values?.slice(first, end);
    return { ...l, from: start + first * step, step, avg: cut(l.avg), lo: cut(l.lo), hi: cut(l.hi) };
  });
  return { ...data, from, to, lines, bands: (data.bands || []).map((b) => ({ ...b, spans: b.spans.filter(([a, z]) => z > from && a < to) })) };
}

// ---------- the scales

const NICE = [1, 2, 2.5, 5, 10];
/** The next step of 1, 2, 2.5, 5 times a power of ten that is at least `raw`. */
function nice(raw) {
  const ten = 10 ** Math.floor(Math.log10(raw));
  return NICE.find((m) => m * ten >= raw * (1 - 1e-9)) * ten;
}

/** An axis of `n` intervals over the values; `zero`: from zero on (areas and bars stand on it). */
function axis(values, n, zero) {
  let lo = Infinity;
  let hi = -Infinity;
  for (const v of values) { if (v < lo) lo = v; if (v > hi) hi = v; }
  if (lo > hi) [lo, hi] = [0, 1];
  // A line begins at zero too where its values are near it; else they keep their own room.
  if (zero || (lo >= 0 && lo <= 0.35 * hi)) { lo = Math.min(lo, 0); hi = Math.max(hi, 0); }
  if (lo === hi) {
    const pad = Math.abs(lo) * 0.1 || 1;
    if (lo !== 0) lo -= pad;
    hi += pad;
  }
  let step = nice((hi - lo) / n);
  let min = Math.floor(lo / step) * step;
  while (min + n * step < hi - step * 1e-6) {
    step = nice(step * 1.01);
    min = Math.floor(lo / step) * step;
  }
  const ten = Math.floor(Math.log10(step));
  const digits = Math.max(0, -ten + (Math.abs(step / 10 ** ten - 2.5) < 1e-6 ? 1 : 0));
  return { min, max: min + n * step, ticks: Array.from({ length: n + 1 }, (_, i) => min + i * step), digits: Math.min(digits, 8) };
}
const tickWords = (a, v) => (Math.max(Math.abs(a.min), Math.abs(a.max)) >= 100_000
  ? v.toLocaleString(undefined, { notation: 'compact', maximumFractionDigits: 2 })
  : num(Math.abs(v) < 1e-9 ? 0 : v, a.digits));

const S_ = 1000;
const M_ = 60 * S_;
const H_ = 60 * M_;
/** Steps of the time axis: unit, how many, about how long. */
const STEPS = [['s', 10], ['s', 30], ['m', 1], ['m', 5], ['m', 10], ['m', 15], ['m', 30], ['h', 1], ['h', 2], ['h', 3], ['h', 6], ['h', 12], ['d', 1], ['d', 2], ['d', 7], ['mo', 1], ['mo', 2], ['mo', 3], ['mo', 6], ['y', 1]]
  .map(([unit, k]) => ({ unit, k, long: k * { s: S_, m: M_, h: H_, d: DAY, mo: 30 * DAY, y: 365 * DAY }[unit] }));

/** The times of [from, to] that a drawing `wide` names, by the calendar, each with its words. */
export function timeTicks(from, to, wide) {
  const step = STEPS.find((x) => (x.long / (to - from)) * wide >= 60) || STEPS.at(-1);
  const { unit, k } = step;
  const at = new Date(from);
  if (unit === 's') at.setSeconds(Math.floor(at.getSeconds() / k) * k, 0);
  else if (unit === 'm') at.setMinutes(Math.floor(at.getMinutes() / k) * k, 0, 0);
  else if (unit === 'h') at.setHours(Math.floor(at.getHours() / k) * k, 0, 0, 0);
  else at.setHours(0, 0, 0, 0);
  if (k === 7) at.setDate(at.getDate() - ((at.getDay() + 6) % 7));
  if (unit === 'mo') { at.setDate(1); at.setMonth(Math.floor(at.getMonth() / k) * k); }
  if (unit === 'y') at.setMonth(0, 1);
  const out = [];
  while (at.getTime() <= to && out.length < 200) {
    const t = at.getTime();
    if (t >= from) {
      const midnight = at.getHours() === 0 && at.getMinutes() === 0 && at.getSeconds() === 0;
      const form = unit === 'y' ? 'year' : unit === 'mo' ? (at.getMonth() === 0 ? 'year' : 'monthonly') : unit === 'd' ? (to - from <= 14 * DAY ? 'weekshort' : 'day') : midnight ? 'day' : unit === 's' ? 'time' : 'minute';
      out.push([t, when(t, form)]);
    }
    // By the calendar, so that a day of 23 or 25 hours stays one.
    if (unit === 'y') at.setFullYear(at.getFullYear() + k);
    else if (unit === 'mo') at.setMonth(at.getMonth() + k);
    else if (unit === 'd') at.setDate(at.getDate() + k);
    else at.setTime(t + step.long);
  }
  return out;
}

// ---------- the chart

export function chart(el, options = {}) {
  let o = { look: 'line', ...options };
  let data = o.lines || o.bands || o.why ? o : null;
  let whole = data; // what `update` gave, of which `window` shows a part
  let view = null; // what the crosshair and the drag need of the drawing: { x, left, wide, cross, sel, rows }
  let cross = null; // the time under the crosshair
  let pointer = null; // where the pointer is: in the window, and how far down in the drawing
  let pulled = null; // a stretch being dragged: where it began
  let size = '';
  const keys = o.keys !== false;

  const plot = h('div', { class: 'ch-plot', tabindex: keys ? '0' : null, role: 'img' });
  const read = h('span', { class: 'st-read', 'aria-live': 'polite' }); // what the keys read out; not seen
  // In the body (in what fills the screen, when something does): nothing of the page cuts it off. No pointer, no focus.
  const tip = h('div', { class: 'st-tip ch-tip', 'aria-hidden': 'true' });
  el.classList.add('ch');
  el.replaceChildren(plot, read);

  const lines = () => data?.lines || [];
  const bands = () => data?.bands || [];
  const some = () => bands().some((b) => b.spans.length) || lines().some((l) => l.avg.some(written));

  function draw() {
    view = null;
    const [W, H] = [el.clientWidth, el.clientHeight];
    plot.setAttribute('aria-label', [o.name, keys ? 'Left and right read the values.' : ''].filter(Boolean).join('. '));
    const why = !data ? 'Reading…' : data.why || (some() ? '' : 'No values in this time');
    plot.classList.toggle('ch-ranged', !why && !!o.onRange);
    if (why) { tip.remove(); fill(plot, h('p', { class: 'ch-why' }, why)); return; }
    if (W < 8 || H < 8) { fill(plot); return; }
    const { from, to, step } = data;
    const count = data.count ?? 0;
    const countOf = (l) => (l.step ? l.avg.length : count);
    const stepOf = (l) => l.step ?? step;
    const compact = W < 180 || H < 84;
    const units = [...new Set(lines().map((l) => l.unit || ''))];
    const top = compact ? 2 : units.some(Boolean) ? 18 : 8;
    const under = compact ? 2 : 18;

    // The bands take at most half of what lines leave them; alone they share the height, each with its name over it where that fits.
    const many = bands().length;
    const room = H - top - under;
    const row = !many ? 0 : lines().length ? clamp(Math.floor((room * 0.5) / many) - 2, 3, compact ? 6 : 14) : 0;
    const slot = lines().length ? row + 2 : many ? room / many : 0;
    const titled = !!data.names && !compact && !lines().length && slot >= 30;
    el.classList.toggle('ch-titled', titled);
    const head = titled ? 17 : 0;
    const thick = row || clamp(Math.floor(slot - head) - (titled ? 8 : 2), 3, 32);
    const banded = many * slot;
    const base = lines().length ? Math.max(top + 4, H - under - banded - (many ? 4 : 0)) : top;
    const bandTop = lines().length ? base + (many ? 4 : 0) : top;

    const sides = lines().length ? [units.slice(0, 1), units.slice(1)].filter((x) => x.length) : [];
    const n = compact ? 1 : clamp(Math.floor((base - top) / 34), 1, 5);
    const zero = o.look === 'area' || o.look === 'bars';
    const axes = sides.map((of) => {
      const values = [];
      for (const l of lines()) {
        if (!of.includes(l.unit || '')) continue;
        for (let i = 0; i < countOf(l); i += 1) for (const v of [l.avg[i], l.lo?.[i], l.hi?.[i]]) if (written(v)) values.push(v);
      }
      return { ...axis(values, n, zero), units: of };
    });
    const labelled = (a) => (compact || !a ? 0 : Math.ceil(Math.max(...a.ticks.map((v) => tickWords(a, v).length)) * 6.5) + 8);
    const left = Math.max(2, labelled(axes[0]));
    const right = Math.max(compact ? 2 : 8, labelled(axes[1]));
    const wide = Math.max(1, W - left - right);
    const x = (v) => left + clamp((v - from) / (to - from), 0, 1) * wide;
    const y = (a, v) => base - ((v - a.min) / (a.max - a.min)) * (base - top);
    const f = (v) => v.toFixed(1);

    const g = s('svg', { width: W, height: H, viewBox: `0 0 ${W} ${H}`, 'aria-hidden': 'true' });

    // The grid is that of the left axis; the right one has the same number of intervals, so its words stand on it.
    if (axes.length) {
      for (const v of axes[0].ticks) {
        if (!compact) g.append(s('line', { class: 'ch-grid', x1: left, x2: left + wide, y1: f(y(axes[0], v) + 0.5), y2: f(y(axes[0], v) + 0.5) }));
      }
      if (!compact) {
        axes.forEach((a, side) => {
          const at = side ? left + wide + 6 : left - 6;
          for (const v of a.ticks) g.append(s('text', { x: f(at), y: f(y(a, v) + 4), 'text-anchor': side ? 'start' : 'end' }, tickWords(a, v)));
          const unit = a.units.filter(Boolean).join(', ');
          if (unit) g.append(s('text', { x: side ? W - 2 : 2, y: 11, 'text-anchor': side ? 'end' : 'start' }, unit));
        });
      }
    }
    if (!compact) {
      for (const [t, words] of timeTicks(from, to, wide)) {
        const at = x(t);
        const half = words.length * 3.3;
        if (at - half < 0 || at + half > W) continue;
        g.append(s('line', { class: 'ch-grid', x1: f(at), x2: f(at), y1: H - under, y2: H - under + 4 }), s('text', { x: f(at), y: H - 3, 'text-anchor': 'middle' }, words));
      }
    }

    const begin = (l, i) => (l.from ?? from) + i * stepOf(l);
    const middle = (l, i) => Math.min(begin(l, i) + stepOf(l) / 2, to);
    const inBars = o.look === 'bars';
    lines().forEach((l, k) => {
      const a = axes[units.indexOf(l.unit || '') === 0 ? 0 : 1];
      const group = s('g', { style: `--k: ${l.colour || colourOf(k)}` });
      g.append(group);
      const runs = stretches(l.avg, countOf(l));
      const floor = y(a, clamp(0, a.min, a.max));
      if (inBars) {
        const slot = (stepOf(l) / (to - from)) * wide;
        const each = Math.max(1, (slot > 4 ? slot - 1 : slot) / lines().length);
        for (const [i0, i1] of runs) {
          for (let i = i0; i <= i1; i += 1) {
            const at = y(a, l.avg[i]);
            group.append(s('rect', { class: 'ch-bar', x: f(Math.min(x(begin(l, i)) + k * each, left + wide - each)), y: f(Math.min(at, floor - (at <= floor ? 1 : 0))), width: f(each), height: f(Math.max(1, Math.abs(floor - at))) }));
          }
        }
        return;
      }
      // A run of one value as corners: through the middles of the points, or flat over each of them.
      const corners = (values, i0, i1) => {
        const out = [];
        for (let i = i0; i <= i1; i += 1) {
          const v = values?.[i] ?? l.avg[i];
          if (o.look === 'step') out.push([x(begin(l, i)), y(a, v)], [x(begin(l, i) + stepOf(l)), y(a, v)]);
          else out.push([x(middle(l, i)), y(a, v)]);
        }
        return out;
      };
      const joined = (list) => list.map(([px, py]) => `${f(px)},${f(py)}`).join('L');
      const spread = runs.some(([i0, i1]) => { for (let i = i0; i <= i1; i += 1) if ((l.lo?.[i] ?? l.avg[i]) !== l.avg[i] || (l.hi?.[i] ?? l.avg[i]) !== l.avg[i]) return true; return false; });
      for (const [i0, i1] of runs) {
        const through = corners(l.avg, i0, i1);
        if (spread && through.length > 1) group.append(s('path', { class: 'ch-soft', d: `M${joined(corners(l.hi, i0, i1))}L${joined(corners(l.lo, i0, i1).reverse())}Z` }));
        if (through.length === 1) { group.append(s('circle', { class: 'ch-dot', cx: f(through[0][0]), cy: f(through[0][1]), r: 2 })); continue; }
        if (o.look === 'area') group.append(s('path', { class: 'ch-area', d: `M${f(through[0][0])},${f(floor)}L${joined(through)}L${f(through.at(-1)[0])},${f(floor)}Z` }));
        group.append(s('path', { class: 'ch-line', d: `M${joined(through)}` }));
      }
    });

    const rows = [];
    bands().forEach((band, i) => {
      const upper = bandTop + i * slot;
      const at = Math.round(upper + (lines().length ? 0 : (slot - head - thick) / 2) + head);
      rows.push({ top: upper, bottom: upper + slot });
      if (titled) {
        const most = Math.max(4, Math.floor(wide / 6));
        g.append(s('text', { x: left, y: at - 5 }, band.name.length > most ? `${band.name.slice(0, most - 1)}…` : band.name));
      }
      let turn = 0;
      for (const [a, b, word] of band.spans) {
        if (b <= from || a >= to) continue;
        const wideOf = Math.max(1, x(b) - x(a));
        const cls = band.kind === 'switch' ? (word === 'on' ? 'ch-on' : 'ch-off') : `ch-text${turn++ % 2}`;
        g.append(s('rect', { class: cls, style: word === 'on' && band.fill ? `fill: ${band.fill}` : null, x: f(x(a)), y: at, width: f(wideOf), height: thick }));
        const fits = Math.floor((wideOf - 6) / 6.5);
        if (band.kind === 'text' && !compact && thick >= 12 && word && fits >= 2) {
          g.append(s('text', { class: 'ch-word', x: f(x(a) + 3), y: f(at + thick / 2 + 4) }, word.length > fits ? `${word.slice(0, fits - 1)}…` : word));
        }
      }
    });

    const sel = s('rect', { class: 'ch-sel', y: top, height: Math.max(1, H - under - top), visibility: 'hidden' });
    const line = s('line', { class: 'ch-cross', y1: top, y2: H - under, visibility: 'hidden' });
    const mark = s('line', { class: 'ch-mark', y1: top, y2: H - under, visibility: 'hidden' });
    g.append(sel, mark, line);
    view = { x, left, wide, cross: line, mark, sel, rows };
    fill(plot, g);
    place();
    hover(cross);
  }

  /** The marked time where the drawing holds it. One a little after its end is at the end: the data may be a step behind. */
  function place() {
    if (!view) return;
    const t = o.marked;
    const held = written(t) && t >= data.from - data.step && t <= data.to + Math.max(data.step, M_);
    view.mark.setAttribute('visibility', held ? 'visible' : 'hidden');
    if (!held) return;
    view.mark.setAttribute('x1', view.x(t));
    view.mark.setAttribute('x2', view.x(t));
  }

  /** The crosshair and the tip at `time`; null: none. */
  function hover(time) {
    cross = !view || time === null || time < data.from || time > data.to ? null : time;
    if (!view) return;
    view.cross.setAttribute('visibility', cross === null ? 'hidden' : 'visible');
    if (cross === null) { tip.remove(); return; }
    const at = view.x(cross);
    view.cross.setAttribute('x1', at);
    view.cross.setAttribute('x2', at);
    paintTip();
  }

  function paintTip() {
    const i = Math.min((data.count ?? 1) - 1, Math.floor((cross - data.from) / data.step));
    const valueOf = (l) => l.avg[l.step ? Math.floor((cross - l.from) / l.step) : i];
    const said = [
      ...lines().map((l, k) => { const v = valueOf(l); return { colour: l.colour || colourOf(k), name: l.name, says: !written(v) ? 'no value' : l.says ? l.says(v) : valueSays(v, l.unit), quiet: !written(v) }; }),
      ...bands().map((band, k) => {
        const span = band.spans.find(([a, b]) => a <= cross && cross < b);
        const on = pointer && view.rows[k] && pointer.y >= view.rows[k].top && pointer.y < view.rows[k].bottom;
        return { colour: band.colour, name: band.name, says: span ? (band.says ? band.says(span[2]) : stateSays(band, span[2])) : 'no value', quiet: !span, on };
      }),
    ];
    const today = new Date(cross).toDateString() === new Date().toDateString();
    const form = data.to - data.from > 180 * DAY ? 'near' : data.to - data.from > DAY || !today ? 'short' : data.step < M_ ? 'time' : 'minute';
    const notes = [bands().some((b) => b.more) ? 'older changes left out' : '', data.note || ''].filter(Boolean);
    const time = when(cross, form);
    fill(tip, h('div', { class: 'st-tip-head' }, h('b', {}, time)),
      said.map(({ colour, name, says, quiet, on }) => h('div', { class: ['st-tip-row', quiet ? 'quiet' : '', on ? 'on' : ''].filter(Boolean).join(' '), style: colour ? `--k: ${colour}` : null },
        h('i', {}), h('span', { class: 'st-tip-name' }, name), h('span', { class: 'st-tip-says' }, says))),
      notes.map((text) => h('div', { class: 'st-tip-more' }, text)));
    const home = document.fullscreenElement || document.body;
    if (tip.parentNode !== home) home.append(tip);
    const r = plot.getBoundingClientRect();
    // With the keys: at the crosshair, at the top of the drawing.
    const [px, py] = pointer ? [pointer.cx, pointer.cy] : [r.left + view.x(cross), r.top];
    // Measured at the corner of the window, where nothing narrows it.
    Object.assign(tip.style, { left: '0', top: '0' });
    const [w, high] = [tip.offsetWidth, tip.offsetHeight];
    const [W, H] = [document.documentElement.clientWidth, document.documentElement.clientHeight];
    tip.style.left = `${Math.max(8, px + 14 + w > W - 8 ? px - 14 - w : px + 14)}px`;
    tip.style.top = `${Math.max(8, py + 16 + high > H - 8 ? py - 12 - high : py + 16)}px`;
  }

  // ----- the pointer and the keys

  const inside = (e) => clamp(e.clientX - plot.getBoundingClientRect().left, view.left, view.left + view.wide);
  const timeAt = (px) => data.from + ((px - view.left) / view.wide) * (data.to - data.from);
  const drop = () => { pulled = null; view?.sel.setAttribute('visibility', 'hidden'); };
  const stretch = (now) => {
    view.sel.setAttribute('x', Math.min(pulled.x, now));
    view.sel.setAttribute('width', Math.abs(now - pulled.x));
    view.sel.setAttribute('visibility', 'visible');
  };
  plot.addEventListener('pointerdown', (e) => {
    if (!view || !o.onRange || e.button !== 0) return;
    e.preventDefault(); // no text is marked and nothing around the chart is dragged
    pulled = { x: inside(e), time: timeAt(inside(e)) };
    try { plot.setPointerCapture(e.pointerId); } catch { /* the pointer is gone already */ }
  });
  plot.addEventListener('pointermove', (e) => {
    if (!view) return;
    const r = plot.getBoundingClientRect();
    pointer = { cx: e.clientX, cy: e.clientY, y: e.clientY - r.top };
    if (pulled) stretch(inside(e));
    hover(timeAt(inside(e)));
  });
  plot.addEventListener('pointerup', (e) => {
    if (!pulled || !view) return;
    const { x, time } = pulled;
    const now = inside(e);
    const end = timeAt(now);
    drop();
    if (Math.abs(now - x) <= 6) { o.onPress?.(Math.round(end)); return; }
    let [a, b] = [Math.min(time, end), Math.max(time, end)];
    if (b - a < LEAST_CHOSEN) [a, b] = [(a + b - LEAST_CHOSEN) / 2, (a + b + LEAST_CHOSEN) / 2];
    o.onRange?.(Math.round(a), Math.round(b));
  });
  plot.addEventListener('pointercancel', drop);
  plot.addEventListener('lostpointercapture', drop);
  plot.addEventListener('pointerleave', () => { pointer = null; hover(null); });
  plot.addEventListener('wheel', (e) => {
    if (!o.onWheel || !data?.to || !e.deltaY) return;
    e.preventDefault();
    e.stopPropagation(); // nothing around the chart scrolls or zooms with it
    if (pulled) return;
    // A notch of a wheel is a quarter; a touchpad sends many small steps. Without a drawing (no values here): the middle.
    const by = clamp(e.deltaY * (e.deltaMode ? 33 : 1), -100, 100);
    o.onWheel(1.25 ** (by / 100), view ? timeAt(inside(e)) : (data.from + data.to) / 2);
  }, { passive: false });
  plot.addEventListener('dblclick', (e) => {
    if (!o.onReset) return;
    e.stopPropagation(); // a cell of a view would be enlarged by it
    o.onReset();
  });
  plot.addEventListener('focusout', () => { pointer = null; hover(null); });
  plot.addEventListener('keydown', (e) => {
    if (!view || e.ctrlKey || e.altKey || e.metaKey) return;
    const go = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity, Escape: 0 }[e.key];
    if (go === undefined || (e.key === 'Escape' && cross === null)) return;
    e.preventDefault();
    e.stopPropagation(); // the keys of the page around do nothing meanwhile
    pointer = null;
    if (e.key === 'Escape') { hover(null); return; }
    const width = Math.max(data.step, (data.to - data.from) / 500);
    const from = cross === null && Number.isFinite(go) ? data.to - width / 2 : (cross ?? data.to) + go * width;
    hover(clamp(from, data.from, data.to));
    read.textContent = [...tip.querySelectorAll('.st-tip-head, .st-tip-row')].map((x) => [...x.children].map((c) => c.textContent).join(' ').trim()).join(', ');
  });

  const watch = new ResizeObserver(() => {
    const [w, hh] = [el.clientWidth, el.clientHeight];
    if (!w || !hh) { tip.remove(); return; } // not in sight
    if (`${w}x${hh}` === size) return;
    size = `${w}x${hh}`;
    o.onSize?.(w, hh);
    draw();
  });
  watch.observe(el);
  draw();

  return {
    mark(time) { o = { ...o, marked: time }; place(); },
    window(from, to) {
      if (!whole?.to) return;
      data = partOf(whole, from, to);
      draw();
      if (view && pointer) hover(timeAt(clamp(pointer.cx - plot.getBoundingClientRect().left, view.left, view.left + view.wide)));
      else if (!view) tip.remove();
    },
    update(next) {
      if (next?.look) o = { ...o, look: next.look };
      data = next;
      whole = next;
      // A stretch being dragged goes on over a reading that arrives: it begins at the same time, in the new drawing.
      const held = pulled;
      const shown = held && view?.sel.getAttribute('visibility') === 'visible';
      draw();
      if (!view) { pulled = null; tip.remove(); return; }
      if (!held) return;
      pulled = { time: held.time, x: clamp(view.x(held.time), view.left, view.left + view.wide) };
      if (shown && pointer) stretch(clamp(pointer.cx - plot.getBoundingClientRect().left, view.left, view.left + view.wide));
    },
    destroy() {
      watch.disconnect();
      tip.remove();
      data = null;
      whole = null;
      view = null;
    },
  };
}
