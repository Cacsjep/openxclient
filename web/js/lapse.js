// Time-lapse in the Archive (AGENTS.md 4.5.5; owner's choice of a draft, "B, a card at the button"): the button of the bar, its
// card and the run through the moments the service answers (`archive/lapse`). Play seeks the Archive's session from one moment
// to the next, with the same key-frame seek as a drag of the timeline; the export of the card is the Archive's own.
import { h, fill, ic, keep, kept, minutes } from './util.js';
import { get } from './api.js';
import { onReset } from './state.js';
import { momentField } from './ui.js';
import { lengthText } from './exports.js';
import { openPopup } from '../kit/kit.js';

const KEY = 'oxc.lapse';
onReset(() => keep(KEY, null));

const DAY = 86400000;
const MOST_DAYS = 31;
const WAIT_MOST = 2000; // a picture that did not come by then is not waited for
const FRAMED = 2.1; // the time of the clock is in the middle of the timeline: twice the span keeps all of it in sight wherever the clock is in it
const PRESETS = [[1, '24 hours'], [2, '2 days'], [7, 'Week'], [28, '4 weeks']];
const MODES = [['continuous', 'Continuous'], ['events', 'Event-based']];
const EVERY = { continuous: [[10, '10 s'], [60, '1 min'], [600, '10 min'], [3600, '1 h']], events: [[2, '2 s'], [5, '5 s'], [10, '10 s'], [30, '30 s']] };
const MOST = [5, 10, 20];
const FPS = [5, 10, 25];
const TIME = /^([01]\d|2[0-3]):[0-5]\d$/;

/** What was chosen last in this browser; anything else than a choice of the card is the first one. */
function choices() {
  let k = null;
  try { k = JSON.parse(kept(KEY, 'null')); } catch { /* not ours */ }
  const one = (list, v, first) => (list.includes(v) ? v : first);
  const every = (mode, first) => one(EVERY[mode].map(([v]) => v), k?.every?.[mode], first);
  const time = (v, first) => (TIME.test(v) ? v : first);
  return {
    mode: one(MODES.map(([v]) => v), k?.mode, 'continuous'),
    every: { continuous: every('continuous', 600), events: every('events', 5) },
    most: one(MOST, k?.most, 10),
    daily: { on: k?.daily?.on === true, from: time(k?.daily?.from, '08:00'), to: time(k?.daily?.to, '17:00') },
    fps: one(FPS, k?.fps, 10),
    preset: one(PRESETS.map(([v]) => v), k?.preset, 1),
  };
}

const seg = (label, list, value, change) => {
  const el = h('ak-seg', { value: String(value), label }, list.map(([v, text]) => h('option', { value: String(v) }, text)));
  el.addEventListener('change', (e) => { if (e.target === el) change(el.value); });
  return el;
};

/**
 * `cameras()` are those played ([{ id, name, export }]), `session()` and `line()` the Archive's session and timeline,
 * `changed()` hears that the mode, its span or the run changed, `exportIt(from, to, order)` opens the export dialog.
 * The view calls `shown()` when it built the Archive anew, `halt()` when something else moves the clock and `off()` when
 * the Archive is left.
 */
export function timeLapse({ cameras, session, line, changed, exportIt }) {
  let on = false;
  let set = choices();
  let custom = null; // a span typed by hand: { from, to }; not kept
  let span = null; // of the last question: { from, to }
  let answer = null; // of the service: { times, cut, lines }
  let busy = false;
  let error = '';
  let asked = 0;
  let askTimer = 0;
  let run = null; // { s, at, mark, sent }
  let runTimer = 0;
  let framed = null; // { line, span, was }: the timeline that shows the span, and the zoom it had before
  let card = null; // { paint, close }
  const button = h('button', { class: 'pill icon', type: 'button', 'aria-label': 'Time-lapse', 'data-tip': 'Time-lapse', 'aria-haspopup': 'dialog', 'aria-expanded': 'false', onclick: () => (card ? card.close() : open()), prop: { innerHTML: ic('timelapse') } });

  const every = () => set.every[set.mode];
  const spanNow = () => {
    if (custom) return { ...custom };
    const to = Math.floor(Date.now() / 1000) * 1000;
    return { from: to - set.preset * DAY, to };
  };
  const wrong = ({ from, to }) => {
    if (!Number.isFinite(from) || !Number.isFinite(to)) return 'Set both times.';
    if (to <= from) return 'The end of the span must be after its begin.';
    if (to - from > MOST_DAYS * DAY) return `A time-lapse spans at most ${MOST_DAYS} days.`;
    if (set.daily.on && set.daily.from === set.daily.to) return 'Choose two different times of the day.';
    return '';
  };
  const daily = () => (set.daily.on ? `${minutes(set.daily.from)}-${minutes(set.daily.to)}` : null);

  /** Shows the whole span on the timeline, once for a timeline and a span: after that the user zooms and drags as ever. */
  function frame() {
    const to = line();
    if (!on || !to || !span || !(span.to > span.from)) return;
    const of = custom ? `${custom.from}-${custom.to}` : String(set.preset);
    if (framed?.line === to && framed.span === of) return;
    const was = to.zoom((span.to - span.from) * FRAMED);
    framed = { line: to, span: of, was: framed?.line === to ? framed.was : was };
  }

  /** The moments are asked for again, 300 ms after the last change; until they came there are none. */
  function ask() {
    clearTimeout(askTimer);
    halt();
    asked += 1;
    answer = null;
    span = spanNow();
    error = wrong(span);
    const ids = cameras().map((c) => c.id);
    busy = !error && ids.length > 0;
    frame();
    card?.paint();
    changed();
    if (!busy) return;
    const mine = asked;
    const query = [`cameras=${ids.map(encodeURIComponent).join(',')}`, `from=${Math.round(span.from)}`, `to=${Math.round(span.to)}`, `every=${every()}`, `mode=${set.mode}`,
      set.mode === 'events' ? `most=${set.most}` : '', daily() ? `daily=${daily()}` : ''].filter(Boolean).join('&');
    askTimer = setTimeout(async () => {
      let got = null;
      let failed = '';
      try { got = await get(`archive/lapse?${query}`); } catch (e) { failed = e.message; }
      if (mine !== asked) return; // another question meanwhile, or the mode is off
      busy = false;
      error = failed;
      answer = got && { times: got.times || [], cut: !!got.cut, lines: got.lines || [] };
      card?.paint();
      changed();
    }, 300);
  }

  function setOn(next) {
    if (next === on) return;
    on = next;
    button.classList.toggle('on', on);
    if (on) {
      if (session()?.playing) session().pause();
      ask();
      return;
    }
    clearTimeout(askTimer);
    asked += 1;
    halt();
    busy = false;
    answer = null;
    error = '';
    if (framed && framed.line === line()) framed.line.zoom(framed.was);
    framed = null;
    card?.paint();
    changed();
  }

  // ---------- the run

  const ready = () => (answer && !answer.cut && answer.times.length ? answer.times : null);
  function halt() {
    clearTimeout(runTimer);
    if (!run) return;
    run = null;
    changed();
  }
  /** Sends the seek of one moment and waits for its pictures; after the last one the run is over. */
  function send() {
    const times = ready();
    const { s, at } = run;
    run.mark = s.cells.map((c) => c.drawn);
    run.sent = performance.now();
    s.seek(times[at], false);
    if (at >= times.length - 1) { halt(); return; }
    runTimer = setTimeout(follow, 20);
  }
  // The next one not before every cell that plays drew a picture, so that a slow recording server slows the run down
  // instead of seeks piling up. A cell that says why it has none (no recording, not allowed), or of which the service
  // says that this moment is in the picture it shows, is not waited for.
  function follow() {
    if (!run) return;
    if (session() !== run.s) { halt(); return; }
    const waited = performance.now() - run.sent;
    const came = () => run.s.answered && run.s.cells.every((c, n) => c.drawn > run.mark[n] || c.kept >= run.s.clock.epoch || !['', 'connecting', 'ok'].includes(c.state));
    if (waited < WAIT_MOST && (waited < 1000 / set.fps || !came())) { runTimer = setTimeout(follow, 20); return; }
    run.at += 1;
    send();
  }
  function toggle() {
    if (run) { halt(); return; }
    const s = session();
    const times = ready();
    if (!s || !times) return;
    // From the moment after the time shown; from the first when there is none.
    const next = times.findIndex((t) => t > s.now() + 1);
    run = { s, at: Math.max(0, next), mark: [], sent: 0 };
    send();
    changed();
  }
  function step(dir) {
    halt();
    const s = session();
    const times = ready();
    if (!s || !times) return;
    const at = s.now();
    const to = dir > 0 ? times.find((t) => t > at + 1) : times.findLast((t) => t < at - 1);
    if (to !== undefined) s.seek(to, false);
  }
  const nearest = (time) => (ready() || []).reduce((best, t) => (best === null || Math.abs(t - time) < Math.abs(best - time) ? t : best), null) ?? time;

  // ---------- the card

  function open() {
    const save = () => keep(KEY, JSON.stringify(set));
    // A change of what is asked: kept, and asked anew. With the mode off nothing is asked.
    const anew = () => { save(); if (on) ask(); else card.paint(); };
    const mode = h('ak-switch', { checked: on || null, label: 'Time-lapse' });
    mode.addEventListener('change', (e) => { e.stopPropagation(); setOn(mode.checked); });
    const preset = seg('Span', PRESETS, custom ? '' : set.preset, (v) => { set.preset = Number(v); custom = null; anew(); });
    const from = momentField({ label: 'From' });
    const to = momentField({ label: 'To' });
    const typed = () => { custom = { from: from.value, to: to.value }; preset.value = ''; if (on) ask(); };
    from.addEventListener('change', typed);
    to.addEventListener('change', typed);
    const how = seg('Mode', MODES, set.mode, (v) => { set.mode = v; anew(); });
    const steady = seg('A picture every', EVERY.continuous, set.every.continuous, (v) => { set.every.continuous = Number(v); anew(); });
    const events = seg('A picture every', EVERY.events, set.every.events, (v) => { set.every.events = Number(v); anew(); });
    const most = seg('At most per event', MOST.map((n) => [n, String(n)]), set.most, (v) => { set.most = Number(v); anew(); });
    const clockOf = (key, label) => {
      const el = h('ak-date', { type: 'time', value: set.daily[key], label });
      el.addEventListener('change', (e) => { e.stopPropagation(); if (TIME.test(el.value) && el.value !== set.daily[key]) { set.daily[key] = el.value; anew(); } });
      return el;
    };
    const dayFrom = clockOf('from', 'Only between: from');
    const dayTo = clockOf('to', 'Only between: to');
    const daySwitch = h('ak-switch', { checked: set.daily.on || null, label: 'Only between' });
    daySwitch.addEventListener('change', (e) => { e.stopPropagation(); set.daily.on = daySwitch.checked; anew(); });
    const fps = seg('Pictures a second', FPS.map((n) => [n, String(n)]), set.fps, (v) => { set.fps = Number(v); save(); card.paint(); });
    const row = (label, ...control) => h('div', { class: 'vw-lapse-row' }, h('span', {}, label), h('span', {}, control));
    const eventsOnly = row('At most per event', most);
    const estimate = h('div', { class: 'vw-lapse-est', role: 'status' });
    const exportBtn = h('button', { class: 'pill primary', type: 'button', onclick: () => {
      const { from: a, to: z } = span;
      const order = { every: every(), mode: set.mode, most: set.most, daily: daily(), fps: set.fps };
      halt();
      card.close();
      exportIt(a, z, order);
    } }, 'Export…');
    const body = h('div', { class: 'vw-lapse-body' }, row('Span', preset), row('From', from), row('To', to), row('Mode', how), row('A picture every', steady, events), eventsOnly,
      row('Only between', dayFrom, dayTo, daySwitch), row('Pictures a second', fps), estimate, h('div', { class: 'vw-lapse-foot' }, exportBtn));
    const el = h('div', { class: 'ak-list vw-lapse-card', role: 'dialog', 'aria-label': 'Time-lapse' }, h('div', { class: 'vw-lapse-head' }, h('h2', {}, 'Time-lapse'), mode), body);
    let stood = '';
    const paint = () => {
      mode.checked = on;
      body.hidden = !on;
      const shown = custom || span;
      if (shown && !from.editing && !to.editing) { if (Number.isFinite(shown.from)) from.set(shown.from); if (Number.isFinite(shown.to)) to.set(shown.to); }
      steady.hidden = set.mode !== 'continuous';
      events.hidden = eventsOnly.hidden = set.mode !== 'events';
      dayFrom.hidden = dayTo.hidden = !set.daily.on;
      const list = cameras();
      const nameOf = (id) => list.find((c) => String(c.id).toLowerCase() === String(id).toLowerCase())?.name || 'A camera';
      const count = answer?.times.length || 0;
      // The one place where a number is the information: how much comes of these choices.
      fill(estimate, busy ? h('ak-spinner', { size: 'small', label: 'Counting pictures' })
        : error ? h('span', { class: 'bad' }, error)
          : answer?.cut ? h('span', { class: 'bad' }, 'More than 10,000 pictures: choose a longer interval or a shorter span.')
            : answer ? h('b', {}, `${count.toLocaleString()} ${count === 1 ? 'picture' : 'pictures'} · ${lengthText((count / set.fps) * 1000)}`) : null,
      (answer?.lines || []).map((l) => h('span', { class: 'sec' }, `${nameOf(l.camera)}: ${l.said}`)));
      exportBtn.hidden = !list.some((c) => c.export);
      exportBtn.disabled = !ready();
      // The card grew or shrank: the popup puts it on its button again.
      const size = `${el.offsetWidth} ${el.offsetHeight}`;
      if (size !== stood) { stood = size; window.dispatchEvent(new Event('resize')); }
    };
    let hide = null;
    const gone = () => {
      if (!card) return;
      card = null;
      button.setAttribute('aria-expanded', 'false');
      const back = el.contains(document.activeElement) || document.activeElement === document.body;
      el.remove();
      if (back) button.focus();
    };
    card = { paint, close: () => { hide(); gone(); } };
    document.body.append(el);
    paint();
    hide = openPopup(el, button, { side: 'top', align: 'center', gap: 10, onClose: gone });
    button.setAttribute('aria-expanded', 'true');
    mode.focus();
  }

  return {
    button,
    get on() { return on; },
    get running() { return !!run; },
    /** The span that is shaded on the timeline, or null. */
    get span() { return on && span && !wrong(span) ? span : null; },
    /** What the dial says in place of a speed. */
    get says() { return `${EVERY[set.mode].find(([v]) => v === every())[1]} a picture`; },
    toggle,
    step,
    nearest,
    halt,
    /** The Archive was built anew (another view, other cameras): the run is over, the moments are those of these cameras. */
    shown() { if (on) ask(); },
    off() { setOn(false); card?.close(); },
    destroy() { clearTimeout(askTimer); clearTimeout(runTimer); asked += 1; run = null; on = false; card?.close(); },
  };
}
