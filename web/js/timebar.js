// A time bar: a window of time (an hour to a year, ending now or earlier) and one moment in it, for whoever shows things
// as they were. It knows nothing of who uses it: the window and the moment are handed on, nothing is kept of them.
//
//   timeBar(el, { span, end, moment, onChange, onLive }) -> { value(), set(moment), focus(), destroy() }
//
// `span` is the length of the window (ms; a day when none), `end` where it ends (null: now), `moment` where the handle
// stands (the end when none). `onChange(value())` after every change made in the bar or by `set`, `onLive()` for "Back to
// live" and Escape. value(): { from, to, span, end, moment }; all times are milliseconds.
import { h, icon, when, clamp, debounce } from './util.js';
import { timeTicks } from './chart.js';

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
/** The zoom steps: word, length of the window, a step of the arrow keys, and the larger one with Shift. */
const STEPS = [['1H', HOUR, MINUTE, 10 * MINUTE], ['1D', DAY, 5 * MINUTE, HOUR], ['1W', 7 * DAY, HOUR, DAY], ['1M', 30 * DAY, 6 * HOUR, 3 * DAY], ['1Y', 365 * DAY, DAY, 30 * DAY]];
/** No window begins before it; the history of the service does not either. */
const FIRST = Date.UTC(2000, 0, 2);
/** How often a window that ends now moves on with the clock. */
const TICK = 15_000;
/** Below this width the track has a line of its own. */
const NARROW = 700;

/**
 * The button "Look back" of whoever can show things as they were, and its time bar in `host`. `moment(value)` is told
 * every change at once, `show(value)` once it stands still, and at the opening; `show(null)`: live again. `kept.look`
 * holds the window and the moment while what it belongs to lives (null: live), so that it is opened as it was left.
 * Gives { set(moment), stop() }.
 */
export function lookBack(button, host, kept, { moment = () => {}, show }) {
  let bar = null;
  const said = () => {
    const text = bar ? 'Back to live' : 'Look back';
    button.dataset.tip = text;
    button.setAttribute('aria-label', text);
    button.setAttribute('aria-pressed', String(!!bar));
    button.classList.toggle('on', !!bar);
  };
  const read = debounce(() => show(bar.value()), 250);
  const keep = ({ span, end, moment: at }) => { kept.look = { span, end, moment: at }; };
  function open(asked) {
    bar = timeBar(host, { ...kept.look, onLive: live, onChange: (value) => { keep(value); moment(value); read(); } });
    keep(bar.value());
    show(bar.value());
    said();
    if (asked) bar.focus();
  }
  function live() {
    read.cancel();
    const keyed = host.querySelector('.tbar :focus-visible'); // by keyboard: the focus goes back to the button
    bar.destroy();
    bar = null;
    kept.look = null;
    show(null);
    said();
    if (keyed) button.focus({ preventScroll: true });
  }
  button.addEventListener('click', () => (bar ? live() : open(true)));
  said();
  if (kept.look) open(false);
  return { set: (time) => bar?.set(time), stop: () => { read.cancel(); bar?.destroy(); bar = null; } };
}

export function timeBar(el, { span: length, end: ends = null, moment: at = null, onChange = () => {}, onLive = () => {} } = {}) {
  let span = STEPS.some(([, l]) => l === length) ? length : DAY;
  let end = ends;
  let now = Date.now(); // what "now" is for the drawing; moved on by the clock, not by every press
  const to = () => end ?? now;
  const from = () => to() - span;
  let moment = clamp(at ?? to(), from(), to());
  let pulled = null; // the pointer that drags the handle
  let drawn = '';

  const zoom = h('div', { class: 'st-seg', role: 'group', 'aria-label': 'Time shown' },
    STEPS.map(([label, l]) => h('button', { type: 'button', dataset: { span: l }, onclick: () => pick(l) }, label)));
  const step = (dir, name, cls) => h('button', { type: 'button', class: `pill icon small${cls}`, 'aria-label': name, 'data-tip': name, onclick: () => shift(dir) }, icon('chevron'));
  const earlier = step(-1, 'Earlier', ' tb-back');
  const later = step(1, 'Later', '');
  const ticks = h('div', { class: 'tb-ticks', 'aria-hidden': 'true' });
  const handle = h('div', { class: 'tb-handle', 'aria-hidden': 'true' });
  const track = h('div', { class: 'tb-track', tabindex: '0', role: 'slider', 'aria-label': 'Moment' }, h('div', { class: 'tb-lane' }), ticks, handle);
  const words = h('span', { class: 'tb-moment' });
  const live = h('button', { type: 'button', class: 'pill small', onclick: () => onLive() }, 'Back to live');
  const root = h('div', { class: 'tbar', role: 'group', 'aria-label': 'Time' }, zoom, earlier, track, later, words, live);
  el.append(root);

  const value = () => ({ from: from(), to: to(), span, end, moment });

  function paint() {
    const [a, b] = [from(), to()];
    const wide = track.clientWidth;
    const sign = `${a}/${b}/${wide}`;
    if (sign !== drawn && wide) {
      drawn = sign;
      const out = [];
      for (const [t, text] of timeTicks(a, b, wide)) {
        const x = (t - a) / span;
        out.push(h('i', { style: `left:${x * 100}%` }));
        const half = text.length * 3.3;
        if (x * wide - half >= 0 && x * wide + half <= wide) out.push(h('span', { style: `left:${x * 100}%` }, text));
      }
      ticks.replaceChildren(...out);
    }
    handle.style.left = `${((moment - a) / span) * 100}%`;
    const says = when(moment, span <= DAY ? 'full' : 'near');
    words.textContent = says;
    track.setAttribute('aria-valuemin', String(a));
    track.setAttribute('aria-valuemax', String(b));
    track.setAttribute('aria-valuenow', String(moment));
    track.setAttribute('aria-valuetext', says);
    for (const button of zoom.children) button.setAttribute('aria-pressed', String(Number(button.dataset.span) === span));
    // A button that is about to be switched off would drop the focus out of the bar, and Escape with it.
    for (const [button, off] of [[earlier, from() <= FIRST], [later, end === null]]) {
      if (off && document.activeElement === button) track.focus({ preventScroll: true });
      button.disabled = off;
    }
  }

  const changed = () => { paint(); onChange(value()); };
  function set(time) {
    const next = clamp(Math.round(time), from(), to());
    if (next === moment) return;
    moment = next;
    changed();
  }

  /** A window of another length. The moment stays where it is: the window ends now where that holds it, else it is around it. */
  function pick(l) {
    if (l === span) return;
    now = Date.now();
    if (end !== null || moment < now - l) end = moment + l / 2 >= now ? null : Math.round(Math.max(moment + l / 2, FIRST + l));
    span = l;
    moment = clamp(moment, from(), to());
    changed();
  }

  /** One window back or on, and the moment with it; on stops at now. */
  function shift(dir) {
    now = Date.now();
    const was = to();
    const next = was + dir * span;
    if (dir > 0 && end === null) return;
    end = next >= now ? null : Math.max(next, FIRST + span);
    moment = clamp(moment + (to() - was), from(), to());
    changed();
  }

  // ----- the track

  const timeAt = (e) => {
    const r = track.getBoundingClientRect();
    return from() + Math.round((clamp((e.clientX - r.left) / Math.max(1, r.width), 0, 1) * span) / 1000) * 1000;
  };
  track.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    track.focus({ preventScroll: true });
    pulled = e.pointerId;
    try { track.setPointerCapture(e.pointerId); } catch { /* the pointer is gone already */ }
    set(timeAt(e));
  });
  track.addEventListener('pointermove', (e) => { if (pulled === e.pointerId) set(timeAt(e)); });
  for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) track.addEventListener(type, () => { pulled = null; });
  track.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const [, , small, large] = STEPS.find(([, l]) => l === span);
    const by = e.shiftKey ? large : small;
    const go = { ArrowLeft: () => moment - by, ArrowDown: () => moment - by, ArrowRight: () => moment + by, ArrowUp: () => moment + by, Home: () => from(), End: () => { if (end === null) now = Date.now(); return to(); } }[e.key];
    if (!go) return;
    e.preventDefault();
    e.stopPropagation(); // the keys of the page around do nothing meanwhile
    set(go());
  });
  root.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    onLive();
  });

  const clock = setInterval(() => {
    if (end !== null || pulled !== null || document.hidden) return;
    now = Date.now();
    if (moment < from()) { moment = from(); changed(); } else paint();
  }, TICK);
  const sized = new ResizeObserver(() => {
    if (!root.clientWidth) return; // not in sight
    root.classList.toggle('tb-narrow', root.clientWidth < NARROW);
    paint();
  });
  sized.observe(root);
  sized.observe(track);
  paint();

  return {
    value,
    set,
    focus: () => track.focus({ preventScroll: true }),
    destroy() {
      clearInterval(clock);
      sized.disconnect();
      root.remove();
    },
  };
}
