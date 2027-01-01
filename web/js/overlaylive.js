// Data point overlays over the pictures (api\overlays.rs): which stand on a cell, the pill of one, and how many find
// room. They let every press through, stand beside what a cell has at its corners, and are away while the picture is
// drawn on or steered (app.css, `.dpo`). Over a live picture they say the value now, read every 5 s; over a recording
// the value that held at the playback time, read a stretch ahead from the data storage.
import { h, fill } from './util.js';
import { get } from './api.js';
import { share } from './dashboard.js';
import { asOld } from './xwords.js';
import { mi } from './mapicons.js';
import { iconOf, colourVar, valueLook } from './xlooks.js';
import { kindOf, valueWords, sinceWords, pointsById } from './xpoints.js';

/** The corners and edges, as the service takes them, in the order of reading. */
export const PLACES = [['top-left', 'Top left'], ['top', 'Top'], ['top-right', 'Top right'], ['left', 'Left'], ['right', 'Right'], ['bottom-left', 'Bottom left'], ['bottom', 'Bottom'], ['bottom-right', 'Bottom right']];
const ROW = 29; // px a pill takes with the gap under it, as app.css has it
const TOP = 46; // px at the top and bottom that belong to the tools, the marks and the name
const FOOT = 34;
const NARROW = 110; // px a pill needs to be read
const SLIM = 190; // px under which a pill says no time of an old value
const WIDE = 900; // px from which the tools at the top right leave the middle free
const OWN = 40; // px the short timeline takes at the foot of a live cell that plays its recordings (app.css, `.vw-own`)
const MINUTE = 60000;
const LONGEST = 360 * MINUTE; // the longest stretch the service reads
const STRETCHES = 8; // kept at most: the cells that replay may each be at another time
const AGAIN = 15000; // how often what reaches the present is read again

/**
 * The pill of an overlay: the sign of a lamp or an icon in the colour of its state, the value, the name; of an old value since
 * when; of a value that is not known at a past time (state "none") a dash. A number in a coloured range has its sign and value in that colour, and with the look "bar" a bar under the value.
 */
export function overlayPill(p, style = {}) {
  const sign = (style.look === 'lamp' || style.look === 'icon') && kindOf(p) === 'switch' ? style.look : '';
  const none = p.state === 'none';
  const waiting = p.state === 'waiting' || none;
  const words = none ? '—' : sign && !waiting ? (p.value ? style.onWord : style.offWord) || valueWords(p) : valueWords(p);
  const since = sinceWords(p);
  const { colour, bar } = none ? { colour: '', bar: null } : valueLook(style, p);
  const el = h('span', { class: `dpo-pill${none ? ' none' : ''}${p.state === 'old' ? ' old' : ''}${colour ? ' ranged' : ''}${bar ? ' barred' : ''}` },
    sign === 'lamp' ? h('i', { class: 'dpo-lamp' }) : sign === 'icon' || style.icon ? mi(iconOf(style.icon), 'dpo-ic') : null,
    h('b', {}, words, bar), style.hideName ? null : h('span', {}, p.name), since ? h('em', { class: 'since' }, since) : null);
  if (sign) el.style.setProperty('--lc', colourVar(waiting ? 'grey' : p.value ? style.onColour || 'green' : style.offColour || 'grey'));
  else if (colour) el.style.setProperty('--lc', colour);
  return el;
}

const COLUMN = (place) => (place.endsWith('left') ? 'left' : place.endsWith('right') ? 'right' : 'middle');
const BAND = (place) => (place.startsWith('top') ? 'top' : place.startsWith('bottom') ? 'bottom' : 'middle');
/** How wide the stacks beside each other in a band of the cell may be: one in the middle leaves a third for each side. */
const wideOf = (width, beside) => {
  const share = beside.length === 1 ? 1 : beside.some((x) => COLUMN(x) === 'middle') ? 3 : 2;
  return Math.floor((width - 16 - (share - 1) * 8) / share);
};
/** Where each place stands in a cell this wide: stacks that would be too narrow to read join the one at the side. Place -> place. */
export function standsAt(width, places) {
  const at = new Map(places.map((x) => [x, x]));
  for (const band of ['top', 'middle', 'bottom']) {
    let beside = places.filter((x) => BAND(x) === band);
    while (beside.length > 1 && wideOf(width, beside) < NARROW) {
      const goes = beside.find((x) => COLUMN(x) === 'middle') || beside.at(-1);
      beside = beside.filter((x) => x !== goes);
      for (const [x, to] of at) if (to === goes) at.set(x, beside[0]);
    }
  }
  return at;
}
/** How many pills each stack finds room for in a cell of this size, and how wide they may be: { rows, width } by place. */
export function roomOf(width, height, places, foot = 0) {
  const free = height - TOP - FOOT - foot;
  return new Map(places.map((place) => {
    const inColumn = places.filter((x) => COLUMN(x) === COLUMN(place)).length;
    return [place, { rows: free < ROW - 5 || width < 90 ? 0 : Math.max(1, Math.floor((free + 5) / inColumn / ROW)), width: wideOf(width, places.filter((x) => BAND(x) === BAND(place))) }];
  }));
}

/** A value as a step of a second has it; of a longer step the average, with no more decimals than it can stand for. */
const averaged = (v, step) => (step > 1000 ? Number(v.toFixed(Math.abs(v) >= 100 ? 1 : Math.abs(v) >= 1 ? 2 : 4)) : v);
/** The data point `p` as it was at `time` by a stretch that was read; state "none" where nothing is known. */
export function valueAt(p, stretch, time) {
  const of = stretch?.series.get(String(p.id).toLowerCase());
  const none = { ...p, state: 'none' };
  if (!of || of.stored === false) return none;
  // Just past the reading: what held then holds until the next reading says else.
  const at = time >= stretch.readAt && time - stretch.readAt < AGAIN + 5000 ? stretch.readAt - stretch.step : time;
  const known = { ...p, state: '', since: null, unit: of.unit ?? p.unit };
  if (kindOf(p) === 'number') {
    const v = of.avg?.[Math.floor((at - stretch.start) / stretch.step)];
    return Number.isFinite(v) ? { ...known, value: averaged(v, stretch.step) } : none;
  }
  const span = of.spans?.find(([from, to]) => at >= from && at < to);
  if (!span) return none;
  return kindOf(p) === 'switch' ? { ...known, value: span[2] === 'on' } : { ...known, text: span[2] };
}

/**
 * What is read of the past: one reading at a time for all cells, a stretch round the playback time with most of it ahead
 * (behind, when it plays backwards), longer the faster it plays. `read` is called when a stretch has come.
 */
function history(read) {
  let stretches = []; // { from, to (as asked), start, step (as answered), series, readAt, used }
  let asking = false;
  let next = 0; // not asked before this
  let gone = 0; // of the times everything was forgotten: an older answer is dropped
  async function ask(from, to) {
    const mine = gone;
    asking = true;
    next = Date.now() + 1000; // a drag sweeping over days does not ask with every step
    const readAt = Date.now();
    try {
      const got = await get(`viewing/overlays/history?from=${from}&to=${to}`);
      if (mine !== gone) return;
      const series = new Map(Object.entries(got.series || {}).map(([id, of]) => [id.toLowerCase(), of]));
      stretches = [...stretches.filter((s) => s.from < from || s.to > to), { from, to, start: got.from, step: got.step || 1000, series, readAt, used: readAt }].sort((a, b) => b.used - a.used).slice(0, STRETCHES);
    } catch (e) {
      if (mine !== gone) return;
      next = Date.now() + (e.status === 429 ? MINUTE : AGAIN);
    }
    asking = false;
    read();
  }
  return {
    /** The stretch that has `time`, reading what is wanted next; null while none has it. `points` are those asked about. */
    at(time, speed, points) {
      const now = Date.now();
      const having = stretches.filter((s) => time >= s.from && time < s.to);
      const best = having.sort((a, b) => b.readAt - a.readAt)[0] || null;
      if (best) best.used = now;
      const fast = Math.abs(speed);
      // 15 minutes is the longest stretch that comes in steps of a second.
      const length = fast <= 1.5 ? 10 * MINUTE : fast <= 15 ? 15 * MINUTE : Math.min(LONGEST, fast * MINUTE);
      const margin = Math.min(length / 4, Math.max(MINUTE, fast * 15000));
      const wanted = !best
        || (speed > 0 && best.to - time < margin && best.to < best.readAt)
        || (speed < 0 && time - best.from < margin)
        || (now - best.readAt >= AGAIN && time > best.readAt - MINUTE) // it reaches the present: new values come
        || (now - best.readAt >= 2 * AGAIN && points.some((id) => !best.series.has(id))); // an overlay made meanwhile
      if (wanted && !asking && now >= next) {
        const behind = speed < 0 ? length - MINUTE : MINUTE;
        const from = Math.floor((time - behind) / MINUTE) * MINUTE;
        // Barely past the present: the service refuses a stretch that ends more than a minute ahead of its clock.
        const to = Math.min(from + length, Math.floor(now / 1000) * 1000 + 30000);
        if (to > from) ask(from, to);
      }
      return best;
    },
    get any() { return stretches.length > 0; },
    forget() { gone += 1; stretches = []; asking = false; next = 0; },
  };
}

/**
 * The overlays of the cells of a view: `of(cells)` with { id, box } of every cell that has them, none ends the reading. A
 * cell that can show a recording also has `time()`, the playback time in ms (null while its picture is live), and `speed()`,
 * the speed it plays at (0 while it stands).
 */
export function liveOverlays(view) {
  let items = [];
  let values = new Map();
  let cells = [];
  let stop = null;
  let ticking = null;
  const drawn = new WeakMap(); // box -> { el, sig }
  const past = history(() => cells.forEach((c) => paint(c)));
  const paint = ({ id, box, time, speed }) => {
    // What always shows is nearest the edge: what comes with the pointer moves nothing.
    let mine = items.filter((o) => o.cameras.some((c) => c.toLowerCase() === id.toLowerCase()) && values.has(String(o.point).toLowerCase())).sort((a, b) => a.hover - b.hover);
    const at = time?.() ?? null;
    let shows = (o) => values.get(String(o.point).toLowerCase());
    if (at !== null && mine.length) {
      const stretch = past.at(at, speed(), mine.map((o) => String(o.point).toLowerCase()));
      if (!past.any) mine = []; // nothing was read yet: no dashes that the first answer takes away
      shows = (o) => valueAt({ ...values.get(String(o.point).toLowerCase()), id: o.point }, stretch, at);
    }
    const [width, height] = [box.clientWidth, box.clientHeight];
    const foot = box.classList.contains('replays') ? OWN : 0;
    const where = standsAt(width, PLACES.map(([place]) => place).filter((place) => mine.some((o) => o.place === place)));
    const places = [...new Set(where.values())];
    const room = roomOf(width, height, places, foot);
    const stacks = places.map((place) => {
      const all = mine.filter((o) => where.get(o.place) === place);
      const { rows, width: most } = room.get(place);
      return { place, most, more: all.length - rows, shown: all.slice(0, rows).map((o) => [o.hover, o.style, shows(o)]) };
    }).filter((s) => s.shown.length);
    const sig = JSON.stringify([stacks, width < WIDE]);
    const had = drawn.get(box);
    if (had?.sig === sig && had.el.isConnected) return;
    const el = had?.el || h('div', { class: 'dpo' });
    drawn.set(box, { el, sig });
    el.classList.toggle('tight', width < WIDE);
    fill(el, stacks.map((s) => h('div', { class: `dpo-stack${s.most < SLIM ? ' slim' : ''}`, dataset: { place: s.place }, style: `max-width:${s.most}px` }, s.shown.map(([hover, style, p], n) => {
      const pill = overlayPill(p, style);
      if (hover) pill.classList.add('hover');
      if (s.more > 0 && n === s.shown.length - 1) pill.append(h('em', {}, `+${s.more}`));
      return pill;
    }))));
    if (!el.isConnected) box.append(el);
  };
  const sized = new ResizeObserver((all) => { for (const { target } of all) { const c = cells.find((x) => x.box === target); if (c) paint(c); } });
  const take = (got, why, stale) => {
    if (!got) return; // refused before the first reading: nothing shows
    items = got.items || [];
    values = stale ? asOld(pointsById(got), stale) : pointsById(got);
    cells.forEach(paint);
  };
  // A recording moves on by itself: looked at a few times a second, drawn only when what a pill says changes.
  // A live cell that stopped replaying is drawn once more, with the value now.
  const tick = () => {
    if (document.hidden) return;
    for (const c of cells) {
      const recorded = !!c.time && c.time() !== null;
      if (recorded || c.recorded) paint(c);
      c.recorded = recorded;
    }
  };
  return {
    of(next) {
      sized.disconnect();
      cells = next;
      for (const c of cells) sized.observe(c.box); // draws each once it has its size
      if (cells.length && !stop) stop = share('viewing/overlays', 5000, take, view);
      else if (!cells.length && stop) { stop(); stop = null; }
      clearInterval(ticking);
      if (cells.some((c) => c.time)) ticking = setInterval(tick, 200);
      // A grid that is built again gives its cells at once; when none follow, what was read of the past goes.
      if (!cells.length) queueMicrotask(() => { if (!cells.length) past.forget(); });
    },
  };
}
