// Time-lapse of one camera's recordings (AGENTS.md 4.5.5): the button of the Archive bar and its dialog. It chooses what is to
// be made (the number of pictures from `archive/lapse`), lets the service write it as an export with `lapse`, plays that file
// from the service (`exports/{id}/video`) and downloads it. There is one time-lapse per user: it goes with its dialog.
import { h, fill, ic, keep, kept, minutes, bytes, dated } from './util.js';
import { get, post } from './api.js';
import { onReset } from './state.js';
import { momentField, typedIn } from './ui.js';
import { lengthText } from './exports.js';
import { whenAsked, reasonOf } from './reasons.js';

const KEY = 'oxc.lapse';
onReset(() => keep(KEY, null));

const DAY = 86400000;
const MOST_DAYS = 31;
const PRESETS = [[1, '24 hours'], [2, '2 days'], [7, 'Week'], [28, '4 weeks']];
const MODES = [['continuous', 'Continuous'], ['events', 'Event-based']];
const EVERY = {
  continuous: [[5, '5 seconds'], [10, '10 seconds'], [30, '30 seconds'], [60, '1 minute'], [120, '2 minutes'], [300, '5 minutes'], [600, '10 minutes'], [900, '15 minutes'], [1800, '30 minutes'], [3600, '1 hour'], [7200, '2 hours'], [14400, '4 hours'], [28800, '8 hours'], [86400, '1 day']],
  events: [[1, '1 second'], [2, '2 seconds'], [5, '5 seconds'], [10, '10 seconds'], [30, '30 seconds'], [60, '1 minute']],
};
const MOST = [5, 10, 20];
const FPS = [5, 10, 25];
const TIME = /^([01]\d|2[0-3]):[0-5]\d$/;

/** What was chosen last in this browser; anything else than a choice of the dialog is the first one. */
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
    fps: one(FPS, k?.fps, 25),
    preset: one(PRESETS.map(([v]) => v), k?.preset, 1),
  };
}

const pick = (label, list, value, change) => {
  const el = h('ak-select', { value: String(value), 'aria-label': label }, list.map(([v, text]) => h('option', { value: String(v) }, text)));
  el.addEventListener('change', (e) => { if (e.target === el) change(el.value); });
  return el;
};
const seg = (label, list, value, change) => {
  const el = h('ak-seg', { value: String(value), label }, list.map(([v, text]) => h('option', { value: String(v) }, text)));
  el.addEventListener('change', (e) => { if (e.target === el) change(el.value); });
  return el;
};

/**
 * `camera()` is the one camera the Archive plays ({ id, name }) when the user may export it, else null; `exports` the
 * Viewing mode's exports center, `masked(id)` whether that camera has a privacy mask. `button` is shown and hidden by the view.
 */
export function timeLapse({ camera, masked, exports }) {
  let dead = false;
  let asking = false; // a second press while the reason is asked of the service opens no second dialog
  let shut = null; // ends the open dialog
  const button = h('button', { class: 'pill icon', type: 'button', hidden: true, 'aria-label': 'Time-lapse', 'data-tip': 'Time-lapse', 'aria-haspopup': 'dialog', onclick: () => open(), prop: { innerHTML: ic('timelapse') } });

  async function open() {
    const cam = camera();
    if (!cam || asking || shut || dead) return;
    asking = true;
    const why = await whenAsked(); // a reason, when one is asked of this user (reasons.js)
    asking = false;
    if (!dead) dialog(cam, why);
  }

  function dialog(cam, why) {
    const set = choices();
    let custom = null; // a span typed by hand: { from, to }; not kept
    let span = null; // of the last question: { from, to }
    let answer = null; // of the service: { times, cut, lines }
    let busy = false;
    let error = '';
    let asked = 0;
    let askTimer = 0;
    let step = 'choose'; // 'choose' | 'prepare' | 'ready'
    let turn = 0; // of the last time the step was left: the answer to an older one changes nothing
    let job = null; // the id of the export this dialog made
    let seen = false; // the list has had it
    let over = false;

    const save = () => keep(KEY, JSON.stringify(set));
    const anew = () => { save(); ask(); };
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
    const every = () => set.every[set.mode];

    // ---------- choose

    const preset = seg('Span', PRESETS, set.preset, (v) => { set.preset = Number(v); custom = null; anew(); });
    const from = momentField({ label: 'From' });
    const to = momentField({ label: 'To' });
    const typed = () => { custom = { from: from.value, to: to.value }; preset.value = ''; ask(); };
    from.addEventListener('change', typed);
    to.addEventListener('change', typed);
    const how = seg('Mode', MODES, set.mode, (v) => { set.mode = v; anew(); });
    const steady = pick('A picture every', EVERY.continuous, set.every.continuous, (v) => { set.every.continuous = Number(v); anew(); });
    const events = pick('A picture every', EVERY.events, set.every.events, (v) => { set.every.events = Number(v); anew(); });
    const most = seg('At most per event', MOST.map((n) => [n, String(n)]), set.most, (v) => { set.most = Number(v); anew(); });
    const clockOf = (key, label) => {
      const el = h('ak-date', { type: 'time', value: set.daily[key], required: true, 'aria-label': label });
      el.addEventListener('change', (e) => { e.stopPropagation(); if (TIME.test(el.value) && el.value !== set.daily[key]) { set.daily[key] = el.value; anew(); } });
      return el;
    };
    const dayFrom = clockOf('from', 'Only between: from');
    const dayTo = clockOf('to', 'Only between: to');
    const daySwitch = h('ak-switch', { checked: set.daily.on || null, label: 'Only between' });
    daySwitch.addEventListener('change', (e) => { e.stopPropagation(); set.daily.on = daySwitch.checked; anew(); });
    const fps = pick('Output fps', FPS.map((n) => [n, String(n)]), set.fps, (v) => { set.fps = Number(v); save(); paint(); });
    const row = (label, ...control) => h('div', { class: 'vw-lapse-row' }, h('span', {}, label), h('span', {}, control));
    const eventsOnly = row('At most per event', most);
    const estimate = h('div', { class: 'vw-lapse-est', role: 'status' });
    const choosing = h('div', { class: 'vw-lapse-body' }, row('Span', preset), row('From', from, h('span', { class: 'sec' }, 'to'), to), row('Mode', how), row('A picture every', steady, events), eventsOnly,
      row('Only between', dayFrom, dayTo, daySwitch), row('Output fps', fps), why, estimate);

    // ---------- prepare and ready

    const bar = h('ak-progress', { label: `Time-lapse of ${cam.name}`, value: 0 });
    const percent = h('b', {});
    const note = h('span', { class: 'sec' });
    const preparing = h('div', { class: 'vw-lapse-body', role: 'status' }, percent, bar, note);
    const player = h('div', { class: 'vw-lapse-player' });
    const about = h('div', { class: 'vw-lapse-est' });
    const ready = h('div', { class: 'vw-lapse-body' }, player, about);

    const failed = h('p', { class: 'form-error', hidden: true, role: 'alert' });
    const cancel = h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: () => (step === 'choose' ? d.close() : back('')) }, 'Cancel');
    const prepare = h('button', { slot: 'foot', class: 'pill primary', type: 'button', onclick: () => make() }, 'Prepare');
    const again = h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: () => back('') }, 'New');
    const download = h('span', { slot: 'foot' });
    const d = h('ak-dialog', { label: 'Time-lapse', class: 'lapse' }, choosing, preparing, ready, failed, cancel, prepare, again, download);

    function paint() {
      choosing.hidden = step !== 'choose';
      preparing.hidden = step !== 'prepare';
      ready.hidden = download.hidden = again.hidden = step !== 'ready';
      cancel.hidden = step === 'ready';
      prepare.hidden = step !== 'choose';
      const shown = custom || span;
      if (shown && !from.editing && !to.editing) { if (Number.isFinite(shown.from)) from.set(shown.from); if (Number.isFinite(shown.to)) to.set(shown.to); }
      steady.hidden = set.mode !== 'continuous';
      events.hidden = eventsOnly.hidden = set.mode !== 'events';
      dayFrom.hidden = dayTo.hidden = !set.daily.on;
      const count = answer?.times.length || 0;
      // The one place where a number is the information: how much comes of these choices.
      const hasMask = masked(cam.id);
      fill(estimate, hasMask ? h('span', { class: 'bad' }, `${cam.name} has a privacy mask: no time-lapse is made of it.`)
        : busy ? h('ak-spinner', { size: 'small', label: 'Counting pictures' })
        : error ? h('span', { class: 'bad' }, error)
          : answer?.cut ? h('span', { class: 'bad' }, 'More than 10,000 pictures: choose a longer interval or a shorter span.')
            : answer && !count ? h('span', { class: 'bad' }, 'There are no pictures in this span.')
              : answer ? h('b', {}, `${count.toLocaleString()} ${count === 1 ? 'picture' : 'pictures'} · ${lengthText((count / set.fps) * 1000)}`) : null,
      (answer?.lines || []).map((l) => h('span', { class: 'sec' }, `${cam.name}: ${l.said}`)));
      prepare.disabled = hasMask || busy || !!error || !answer || answer.cut || !count;
    }

    /** The moments are asked for again, 300 ms after the last change; until they came there are none. */
    function ask() {
      clearTimeout(askTimer);
      asked += 1;
      answer = null;
      failed.hidden = true;
      span = spanNow();
      error = wrong(span);
      busy = !error;
      paint();
      if (!busy) return;
      const mine = asked;
      const query = [`cameras=${encodeURIComponent(cam.id)}`, `from=${Math.round(span.from)}`, `to=${Math.round(span.to)}`, `every=${every()}`, `mode=${set.mode}`,
        set.mode === 'events' ? `most=${set.most}` : '', daily() ? `daily=${daily()}` : ''].filter(Boolean).join('&');
      askTimer = setTimeout(async () => {
        let got = null;
        let why_ = '';
        try { got = await get(`archive/lapse?${query}`); } catch (e) { why_ = e.message; }
        if (mine !== asked || over) return; // another question meanwhile, or the dialog is closed
        busy = false;
        error = why_;
        answer = got && { times: got.times || [], cut: !!got.cut, lines: got.lines || [] };
        paint();
      }, 300);
    }

    /** Lets go of what was made: the video first, so that nothing reads the file any more. */
    function drop() {
      turn += 1;
      exports.watch(null);
      const video = player.querySelector('video');
      fill(player);
      if (video) { video.removeAttribute('src'); video.load(); }
      fill(download);
      if (job) exports.discard(job);
      job = null;
      exports.hold(null);
      seen = false;
    }

    /** Back to the choices as they were, with the sentence of what went wrong. */
    function back(sentence) {
      drop();
      step = 'choose';
      ask();
      failed.textContent = sentence;
      failed.hidden = !sentence;
    }

    async function make() {
      let reason = {};
      try { if (why) reason = { reason: reasonOf(why) }; } catch (e) { failed.textContent = e.message; failed.hidden = false; return; }
      const { from: a, to: z } = span;
      const order = { cameras: [cam.id], from: a, to: z, format: 'mp4', lapse: { every: every(), mode: set.mode, most: set.most, daily: daily(), fps: set.fps }, ...reason };
      clearTimeout(askTimer);
      asked += 1;
      step = 'prepare';
      const mine = ++turn;
      failed.hidden = true;
      bar.value = 0;
      percent.textContent = '0 %';
      note.textContent = '';
      paint();
      try {
        await exports.discardLapses(); // one place for a time-lapse: what an earlier one left goes first
        if (mine !== turn) return;
        const made = (await post('exports', order)).export;
        if (mine !== turn) { exports.discard(made.id); return; } // cancelled or closed meanwhile
        job = made.id;
        exports.hold(job);
        exports.watch(follow);
      } catch (e) { if (mine === turn) back(e.message); }
    }

    /** Every reading of the list of exports: how far it is, that it is ready, or that it failed or is gone. */
    function follow(list) {
      const j = list.find((x) => x.id === job);
      if (!j) { if (seen) back('This export is gone.'); return; }
      seen = true;
      if (j.state === 'failed') { back(dated(j.text)); return; }
      if (j.state === 'running') {
        bar.value = Math.round(j.progress * 100);
        percent.textContent = `${bar.value} %`;
        // All pictures are in the file: the service reads it once more for its checksum, which takes a moment with a large one.
        note.textContent = dated(j.text) || (j.progress >= 1 ? 'Checking the file…' : '');
        return;
      }
      if (step === 'ready') return;
      step = 'ready';
      const video = h('video', { class: 'vw-lapse-video', controls: true, preload: 'metadata', playsinline: true, 'aria-label': `Time-lapse of ${cam.name}` });
      // An H.265 recording in a browser without it, above all.
      video.addEventListener('error', () => { if (video.isConnected) fill(player, h('p', { class: 'ak-ask' }, 'This browser cannot play this video. Download it.')); });
      video.src = `api/exports/${j.id}/video`;
      fill(player, video);
      fill(about, h('b', {}, `${j.pictures.toLocaleString()} ${j.pictures === 1 ? 'picture' : 'pictures'} · ${bytes(j.bytes)}`), j.text ? h('span', { class: 'sec' }, dated(j.text)) : null);
      fill(download, exports.downloadLink(j, 'pill primary'));
      paint();
    }

    const end = () => {
      if (over) return;
      over = true;
      shut = null;
      clearTimeout(askTimer);
      drop();
      setTimeout(() => d.remove(), 400);
    };
    d.addEventListener('close', (e) => {
      // A select inside that closes its list makes the kit's dialog say "close" too: only a real closing counts.
      if (e.target === d && !d.querySelector('dialog')?.open) end();
    });
    // A press beside the dialog takes nothing away that was chosen or made: then it closes by its buttons and Escape only.
    const changed = typedIn(d);
    d.addEventListener('click', (e) => { if ((step !== 'choose' || changed()) && e.target === d.querySelector('dialog')) e.stopPropagation(); }, true);
    shut = () => { end(); d.close(); };
    document.body.append(d);
    paint();
    d.open();
    ask();
  }

  return {
    button,
    destroy() { dead = true; shut?.(); },
  };
}
