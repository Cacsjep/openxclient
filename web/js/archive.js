// Recordings in the Viewing mode: one WebSocket for all cells of a view (src/archive.rs keeps
// the clock and sends each picture when it is due), a decoder per cell, and the timeline.
//
// A picture on the wire: 16 bytes (kind 1 video / 2 JPEG; flags: 1 key frame, 2 only for the
// decoder; the cell; the generation of the decoder set-up; the time in ms), then the picture.
import { heldReason } from './reasons.js';
import { h, fill, ic, when, spread } from './util.js';
import { get, report, socketUrl } from './api.js';
import { lengthPrefixed, decodable } from './live.js';
import { tally } from './stats.js';
import { paintMask, coverAgain, liftable, LIFT_FOR } from './privacy.js';
import { readBookmarks, bookmarkCard } from './bookmarks.js';
import { readLocks, lockCard } from './locks.js';
import { findCard } from './metasearch.js';

const HAS_CODECS = typeof window !== 'undefined' && 'VideoDecoder' in window && 'EncodedVideoChunk' in window;
const BEHIND = 45; // pictures a decoder may be behind before it starts afresh at a key frame

/** One cell: a canvas, what it says instead of a picture, and its decoder. */
function cellPlayer(index, name, send, onPrivacy) {
  const canvas = h('canvas', { class: 'live-pic', width: '16', height: '9' });
  const ctx = canvas.getContext('2d', { alpha: false });
  const line = h('span', {});
  const note = h('div', { class: 'arc-note', hidden: true, dataset: { name } }, line);
  const tag = h('span', { class: 'live-tag', hidden: true, 'data-tip': 'This browser cannot decode the video: pictures come as JPEG images' }, 'JPEG');
  const el = h('div', { class: 'live arc', dataset: { shows: 'none' } }, canvas, note, h('div', { class: 'live-marks' }, tag), h('span', { class: 'live-name' }, name));
  let cfg = null;
  let cur = null; // { dec, config, prefixed }
  let setup = 0;
  let queue = null; // pictures that came while the decoder was being set up
  let needKey = true;
  let fails = 0;
  let serial = 0;
  let shownAt = 0; // the time of the picture on the canvas
  let drawn = 0; // pictures put on the canvas: a time-lapse waits for the next one
  let kept = 0; // the epoch of the last seek the service said brings no new picture
  let state = '';
  // The privacy mask (privacy.js): undefined until the service said it on this connection; no picture before.
  let mask;
  let may = false;
  let lifted = false;
  let wantLift = false;
  let liftUntil = 0;
  let liftTimer = 0;
  const tell = (text = '') => onPrivacy?.(index, { mask: mask || null, may, lifted, text });
  const stats = tally();
  const meta = new Map(); // what a picture on its way through the decoder is: [time, hidden]
  // A decoder keeps the last pictures back until more come (measured with 1080p H.264: a seek
  // while paused showed nothing). So when nothing follows, it is told to give out what it has.
  // After that it wants a key frame, so the pictures since the last one are kept and go in again
  // (not shown) before the next one that is not a key frame.
  let gop = [];
  let drained = false;
  let drainTimer = null;
  let drainAfter = 60; // short while paused, long while playing: slow play must not look like an end
  const drain = () => {
    const d = cur;
    if (!d || drained || d.dec.state !== 'configured') return;
    drained = true;
    d.dec.flush().catch(() => {});
  };

  const closeDecoder = () => {
    setup += 1;
    queue = null;
    meta.clear();
    stats.fed(0);
    clearTimeout(drainTimer);
    gop = [];
    drained = false;
    if (!cur) return;
    try { if (cur.dec.state !== 'closed') cur.dec.close(); } catch { /* closed already */ }
    cur = null;
  };
  const show = (image, time) => {
    if (mask === undefined) { image.close(); return; }
    const w = image.displayWidth || image.width;
    const ht = image.displayHeight || image.height;
    if (canvas.width !== w || canvas.height !== ht) { canvas.width = w; canvas.height = ht; }
    try {
      ctx.drawImage(image, 0, 0, w, ht);
      if (mask) paintMask(ctx, image, mask, lifted, w, ht);
    } catch { /* a picture the canvas refuses is skipped */ }
    image.close();
    stats.drew(w, ht);
    shownAt = time;
    drawn += 1;
    if (state === 'ok' || state === '') { el.dataset.shows = 'pic'; note.hidden = true; }
  };
  const askJpeg = () => { closeDecoder(); send({ type: 'mode', cell: index, want: 'jpeg' }); };
  const failed = () => {
    fails += 1;
    closeDecoder();
    needKey = true;
    if (fails >= 2) askJpeg(); else open();
  };
  async function open() {
    const mine = ++setup;
    queue = [];
    const ways = HAS_CODECS ? await decodable(cfg) : [];
    if (mine !== setup) return;
    if (!ways.length) return askJpeg();
    const way = ways[Math.min(fails, ways.length - 1)];
    const d = { dec: null, config: way.config, prefixed: way.prefixed };
    try {
      d.dec = new VideoDecoder({
        output: (frame) => {
          const m = meta.get(frame.timestamp);
          meta.delete(frame.timestamp);
          if (cur === d) stats.fed(meta.size);
          if (cur !== d || !m || m[1]) frame.close(); else show(frame, m[0]);
        },
        error: (e) => { if (cur === d) { report('decoder', `Recordings: ${String(e?.message || e)}`); failed(); } },
      });
      d.dec.configure(way.config);
    } catch { return failed(); }
    cur = d;
    const waiting = queue;
    queue = null;
    for (const p of waiting) feed(p.data, p.key, p.time, p.hidden);
    return undefined;
  }
  function feed(data, key, time, hidden) {
    if (queue) {
      if (key) queue.length = 0;
      else if (!queue.length) return;
      queue.push({ data, key, time, hidden });
      return;
    }
    if (!cur) return;
    if (needKey && !key) return;
    if (key && cur.dec.decodeQueueSize > BEHIND) {
      stats.dropped += [...meta.values()].filter((m) => !m[1]).length; // what it had not given out yet is gone
      try { cur.dec.reset(); cur.dec.configure(cur.config); meta.clear(); } catch { failed(); return; }
    }
    needKey = false;
    const put = (p, unseen) => {
      const stamp = ++serial;
      meta.set(stamp, [p.time, unseen]);
      cur.dec.decode(new EncodedVideoChunk({ type: p.key ? 'key' : 'delta', timestamp: stamp, data: cur.prefixed ? lengthPrefixed(p.data) : p.data }));
      stats.fed(meta.size);
    };
    const one = { data, key, time };
    try {
      if (key) gop = [];
      else if (drained) for (const p of gop) put(p, true);
      drained = false;
      gop.push(one);
      put(one, hidden);
    } catch { failed(); return; }
    clearTimeout(drainTimer);
    drainTimer = setTimeout(drain, drainAfter);
  }
  function lift(on) {
    if (on && !liftable(mask)) return; // the service decides: an own right, or a lift another user approved
    wantLift = !!on;
    if (!on) { const was = lifted; ended(); send({ type: 'lift', on: false, cell: index }); if (was) tell(); return; }
    send({ type: 'lift', on: true, cell: index });
  }
  /** A lift is over: the mask is painted again at once, also over a picture that stands. */
  function ended() {
    const was = lifted;
    lifted = wantLift = false;
    liftUntil = 0;
    clearTimeout(liftTimer);
    if (was) coverAgain(canvas, ctx, mask);
  }
  return {
    el, canvas, index, stats, lift,
    get privacy() { return { mask: mask || null, may, lifted }; },
    /** A new connection: the mask is not known until the service says it again. */
    unknown() { mask = undefined; lifted = false; },
    mask_(m) {
      mask = m.mask || null;
      may = !!m.may;
      if (!liftable(mask)) ended();
      if (wantLift && !lifted) send({ type: 'lift', on: true, cell: index, again: true }); // a lift of before, carried on
      tell();
    },
    lift_(m) {
      if (!(m.on && wantLift)) ended();
      else if (!lifted) {
        lifted = true;
        if (!liftUntil) { liftUntil = performance.now() + LIFT_FOR; liftTimer = setTimeout(() => lift(false), LIFT_FOR); }
      }
      tell(m.text || '');
    },
    get config() { return cfg; },
    get shownAt() { return shownAt; },
    get drawn() { return drawn; },
    get kept() { return kept; },
    kept_(m) { kept = m.epoch; },
    /** What the service said of the cell last. */
    get state() { return state; },
    // At a pause the pictures the decoder still holds are asked for at once, not after the long wait of playing.
    playing(on) { drainAfter = on ? 600 : 60; if (!on && cur && !drained) { clearTimeout(drainTimer); drainTimer = setTimeout(drain, 60); } },
    config_(m) {
      closeDecoder();
      stats.begin();
      cfg = m;
      needKey = true;
      tag.hidden = m.kind !== 'jpeg';
      if (m.kind !== 'jpeg') open();
    },
    picture(dv, buffer) {
      if (!cfg || dv.getUint32(4) !== cfg.generation) return;
      const flags = dv.getUint8(1);
      const time = dv.getUint32(8) * 4294967296 + dv.getUint32(12);
      const data = new Uint8Array(buffer, 16);
      if (dv.getUint8(0) === 2) {
        stats.came(data.length, null, 0, !!(flags & 2));
        const mine = setup;
        createImageBitmap(new Blob([data], { type: 'image/jpeg' })).then((bitmap) => { if (mine === setup && !(flags & 2)) show(bitmap, time); else bitmap.close(); }, () => {});
      } else if (cfg.kind !== 'jpeg') {
        stats.came(data.length, (flags & 1) === 1, time, (flags & 2) === 2);
        feed(data, (flags & 1) === 1, time, (flags & 2) === 2);
      }
    },
    say(kind, text) {
      state = kind;
      const quiet = kind === 'ok';
      note.hidden = quiet;
      line.textContent = text || '';
      note.dataset.kind = kind;
      el.dataset.shows = quiet && shownAt ? 'pic' : 'none';
    },
    destroy() { clearTimeout(liftTimer); closeDecoder(); canvas.width = canvas.height = 2; },
  };
}

/**
 * The recordings of the cameras of a view, in step. `cameras` are [{ id, name }]; `onClock`
 * hears every word about the clock, `onEnd(text, state)` a sentence when the view cannot be shown.
 * The state 'reason' is a view refused because a reason is owed (the switch of a user group was
 * turned on, or the page did not know of it): the caller asks for one and opens the view again.
 */
export function archiveSession({ cameras, time, play = 0, reason = heldReason(), onClock = () => {}, onEnd = () => {}, onPrivacy = null }) {
  let ws = null;
  let dead = false;
  let wantPlay = play; // the speed asked for that the service has not answered yet: sent as soon as the connection is there (at the start, or after it broke)
  let failures = 0; // connections in a row that broke: each waits longer before the next, 2 s to 30 s
  let clock = { time, speed: 1, playing: false, at: performance.now(), epoch: 0 };
  let again = null;
  // The service answers every seek with its clock. While answers to seeks are still on their way, the time
  // of the clock is the one asked for last: an answer to an earlier seek would put the timeline back for a moment.
  let owed = 0; // seeks sent whose answer has not come
  let owedSince = 0;
  const send = (m) => { try { if (ws && ws.readyState === 1) { ws.send(JSON.stringify(m)); return true; } } catch { /* the close that follows is handled */ } return false; };
  const cells = cameras.map((c, i) => cellPlayer(i, c.name, send, onPrivacy));
  const now = () => (clock.playing ? clock.time + (performance.now() - clock.at) * clock.speed : clock.time);

  function connect() {
    const socket = new WebSocket(socketUrl(`archive?cameras=${cameras.map((c) => c.id).join(',')}&time=${Math.round(now())}${reason ? `&reason=${encodeURIComponent(reason)}` : ''}`));
    socket.binaryType = 'arraybuffer';
    ws = socket;
    let said = false;
    owed = 0;
    for (const c of cells) { c.say('connecting', 'Connecting…'); c.unknown(); }
    socket.onopen = () => { if (ws === socket && wantPlay) send({ type: 'play', speed: wantPlay }); };
    socket.onmessage = (e) => {
      if (ws !== socket) return;
      failures = 0;
      if (typeof e.data !== 'string') {
        if (e.data.byteLength <= 16) return;
        const dv = new DataView(e.data);
        cells[dv.getUint16(2)]?.picture(dv, e.data);
        return;
      }
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      if (m.type === 'clock') {
        for (const c of cells) c.playing(m.playing);
        if (m.epoch > 1) wantPlay = 0; // the first word of a connection has the epoch 1; a later one is the answer to what was asked
        // Every command the service takes makes the epoch one more: so many answers have come with this one.
        if (owed && performance.now() - owedSince > 3000) owed = 0; // an answer that never came does not hold the clock for ever
        if (owed) owed = Math.max(0, owed - Math.max(0, m.epoch - clock.epoch));
        clock = owed ? { time: now(), speed: m.speed, playing: m.playing, at: performance.now(), epoch: m.epoch }
          : { time: m.time, speed: m.speed, playing: m.playing, at: performance.now(), epoch: m.epoch };
        onClock({ ...clock, note: m.note || '' });
      } else if (m.type === 'cell') cells[m.cell]?.say(m.state, m.text);
      else if (m.type === 'config') cells[m.cell]?.config_(m);
      else if (m.type === 'kept') cells[m.cell]?.kept_(m);
      else if (m.type === 'mask') cells[m.cell]?.mask_(m);
      else if (m.type === 'lift') cells[m.cell]?.lift_(m);
      else if (m.type === 'session' && m.state !== 'ok') {
        said = true;
        for (const c of cells) c.say('error', m.text);
        onEnd(m.text, m.state);
      }
    };
    socket.onclose = (e) => {
      if (ws !== socket || dead) return;
      ws = null;
      if (e.code === 1006 && !said) report('socket', 'Recordings: the connection broke');
      if (clock.playing) wantPlay = clock.speed;
      clock = { ...clock, time: now(), playing: false, at: performance.now() };
      onClock({ ...clock, note: '' });
      if (said) return; // it said why: not tried again by itself
      // The service stopping, or anything else: tried again, each time after a longer wait. Before that the session is
      // asked about: when it has ended the sign-in page comes (api.js) and nothing is tried any more.
      const stopping = e.code === 1001;
      failures += 1;
      for (const c of cells) c.say('connecting', stopping ? 'The service is stopping. Connecting again…' : failures > 3 ? 'The recordings cannot be reached right now. Trying again…' : 'The connection was lost. Connecting again…');
      again = setTimeout(async () => {
        if (dead) return;
        try { await get('status'); } catch (err) { if (err.status === 401) return; }
        if (!dead && !ws) connect();
      }, spread(Math.min(30000, 2000 * 2 ** (failures - 1))));
    };
  }
  connect();

  return {
    cells,
    now,
    get clock() { return clock; },
    /** Every seek sent has its answer. */
    get answered() { return !owed; },
    seek(to, exact = true) { clock = { ...clock, time: to, at: performance.now() }; if (send({ type: 'seek', time: Math.round(to), exact })) { owed += 1; owedSince = performance.now(); } },
    /** The speed it plays at, or is about to (the service was asked and has not answered); 0 while it stands. */
    get playing() { return wantPlay || (clock.playing ? clock.speed : 0); },
    play(speed) { wantPlay = speed; send({ type: 'play', speed }); },
    pause() { wantPlay = 0; send({ type: 'pause' }); },
    step(dir, cell) { wantPlay = 0; send({ type: 'step', dir, cell }); },
    close() {
      dead = true;
      clearTimeout(again);
      const socket = ws;
      ws = null;
      try { socket?.close(); } catch { /* gone already */ }
      for (const c of cells) c.destroy();
    },
  };
}

// ---------- the timeline

const MIN = 60000;
const SPAN_LEAST = 10 * MIN;
const SPAN_MOST = 7 * 24 * 60 * MIN;
// The distances between two marks of the scale, and what is written at them.
const STEPS = [MIN, 2 * MIN, 5 * MIN, 10 * MIN, 15 * MIN, 30 * MIN, 60 * MIN, 120 * MIN, 180 * MIN, 360 * MIN, 720 * MIN, 1440 * MIN, 2880 * MIN, 7200 * MIN, 14400 * MIN];
export const clockText = (ms) => when(ms, 'time');
export const dayText = (ms) => when(ms, 'date');

/** Where marks ("0011100…", one per interval) are set: [first, behind the last, first, …]. */
function runsOf(marks) {
  const out = [];
  for (let i = marks.indexOf('1'); i >= 0;) {
    const end = marks.indexOf('0', i);
    out.push(i, end < 0 ? marks.length : end);
    i = end < 0 ? -1 : marks.indexOf('1', end);
  }
  return out;
}
/** The rows of some cameras in a span, read with one request: { begin, interval, of: camera → { recorded, motion, bars, stripes, sound } }. */
async function readRows(ids, from, to, count) {
  const got = await get(`archive/timelines?cameras=${ids.map(encodeURIComponent).join(',')}&from=${Math.round(from)}&to=${Math.round(to)}&count=${Math.min(4000, Math.max(200, Math.round(count)))}`);
  return { begin: got.begin, interval: got.interval, of: new Map(got.lines.filter((l) => typeof l.recorded === 'string').map((l) => [String(l.camera).toLowerCase(), { ...l, bars: runsOf(l.recorded), stripes: runsOf(l.motion || ''), sound: runsOf(l.sound || '') }])) };
}
/** Where a jump to `time` goes on to when none of the cameras recorded there: the next recording, or (`dir` -1) the last seconds of the one before; null when it can stay. */
export async function pastGap(ids, time, dir) {
  const near = await readRows(ids, time - 30000, time + 30000, 600);
  const lines = [...near.of.values()];
  const at = (time - near.begin) / near.interval;
  // A camera whose recordings could not be read may have one.
  if (lines.length < ids.length) return null;
  for (const l of lines) for (let i = 0; i < l.bars.length; i += 2) if (l.bars[i] <= at + 1 && at - 1 <= l.bars[i + 1]) return null;
  const ask = async (d) => { const t = (await get(`archive/sequence?cameras=${ids.map(encodeURIComponent).join(',')}&time=${Math.round(time)}&dir=${d}`))?.time; return Number.isFinite(t) ? t : null; };
  if (dir > 0) return ask(1);
  const begin = await ask(-1);
  if (begin === null) return ask(1); // before the first recording
  if (begin >= time) return null;
  const rows = await readRows(ids, begin, time, 4000);
  let end = begin;
  for (const l of rows.of.values()) if (l.bars.length) end = Math.max(end, rows.begin + l.bars[l.bars.length - 1] * rows.interval);
  return Math.max(begin, Math.min(time, end) - 5000);
}
/** Where the microphone of a camera recorded: a thin line through the middle of its row, over recordings and motion. */
const drawSound = (ctx, data, mine, x, w, y, bar, colour) => { const ht = bar > 6 ? 2 : 1; drawRuns(ctx, data, mine?.sound, x, w, y + (bar - ht) / 2, ht, colour); };
/** Draws the runs of a row: `x(time)` is where a time lies, `w` the width of the canvas. */
function drawRuns(ctx, data, runs, x, w, y, ht, colour) {
  if (!runs) return;
  ctx.fillStyle = colour;
  for (let i = 0; i < runs.length; i += 2) {
    const a = Math.max(-4, x(data.begin + runs[i] * data.interval));
    const b = Math.min(w + 4, x(data.begin + runs[i + 1] * data.interval));
    if (b <= 0 || a >= w) continue;
    const bw = Math.max(1.5, b - a);
    ctx.beginPath(); ctx.roundRect(a, y, bw, ht, Math.min(ht / 2, bw / 2, 3)); ctx.fill();
  }
}
/** Seeks while something is dragged: at most ten a second, and the last one always goes out. `.end()` forgets one that waits. */
function seeker(seek) {
  let last = 0;
  let waiting = null;
  const soon = (to, exact) => {
    const at = performance.now();
    clearTimeout(waiting);
    if (exact || at - last >= 100) { last = at; seek(to, exact); } else waiting = setTimeout(() => { last = performance.now(); seek(to, false); }, 100 - (at - last));
  };
  soon.end = () => clearTimeout(waiting);
  return soon;
}

/**
 * The timeline of recordings: one thin row per camera of the view (its recordings as a bar, motion
 * as marks on it), the scale beneath. The time of the clock stays in the middle, under a line
 * through all rows, and the rows move below it: by themselves while playing, and with the pointer
 * when they are dragged (to the left is later). A press on a point brings it to the middle, a
 * double press on a recording of the chosen camera goes to where it begins, the wheel zooms round
 * the middle. `now()` gives the time of the clock; `seek(time, exact)` is called for the user,
 * `jump(time, dir)` for the begin of the recording at (dir -1) or after (dir 1) a time, `latest()`
 * when the rows were dragged as far as the present.
 *
 * Up to eight cameras have rows of 8 px with their names over the left end; more have rows
 * of 4 px without names (the row under the pointer says its camera), so that sixteen cameras take
 * no more height than eight. All rows are read with one request (`archive/timelines`).
 */
// The icons of a bookmark and an evidence lock (24 × 24, as the buttons beside the timeline have them).
const BOOK_ICON = new Path2D('M17,3H7A2,2 0 0,0 5,5V21L12,18L19,21V5C19,3.89 18.1,3 17,3Z');
const LOCK_ICON = new Path2D('M12,17A2,2 0 0,0 14,15C14,13.89 13.1,13 12,13A2,2 0 0,0 10,15A2,2 0 0,0 12,17M18,8A2,2 0 0,1 20,10V20A2,2 0 0,1 18,22H6A2,2 0 0,1 4,20V10C4,8.89 4.9,8 6,8H7V6A5,5 0 0,1 12,1A5,5 0 0,1 17,6V8H18M12,3A3,3 0 0,0 9,6V8H15V6A3,3 0 0,0 12,3Z');
/**
 * A bookmark or an evidence lock on a row: a round badge in its colour with the icon in black (owner's choice, 2026-12-18),
 * `ring` the colour of an edge round the one whose card shows.
 */
function badge(ctx, lock, cx, cy, r, fill, ring) {
  ctx.save();
  ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.fillStyle = fill;
  ctx.fill();
  if (ring) { ctx.lineWidth = 1.5; ctx.strokeStyle = ring; ctx.beginPath(); ctx.arc(cx, cy, r + 1.5, 0, Math.PI * 2); ctx.stroke(); }
  const size = r * 1.3;
  ctx.translate(cx - size / 2, cy - size / 2);
  ctx.scale(size / 24, size / 24);
  ctx.fillStyle = '#000';
  ctx.fill(lock ? LOCK_ICON : BOOK_ICON);
  ctx.restore();
}

export function timeline({ now, seek, jump = () => {}, latest = () => {}, opened = () => {}, booked = () => {}, pick = () => {} }) {
  const canvas = h('canvas', { class: 'tl-canvas' });
  const card = h('div', { class: 'tl-card-at', hidden: true });
  const names = h('div', { class: 'tl-names' });
  // The time in the middle, with its day: a press opens the calendar.
  const timeText = h('span');
  const timeBtn = h('button', { class: 'tl-now', type: 'button', 'aria-haspopup': 'dialog', 'data-tip': 'Go to a date and time', onclick: () => pick(timeBtn), prop: { innerHTML: ic('calendar') } });
  timeBtn.append(timeText);
  let timeWidth = 0;
  const band = h('div', { class: 'tl-band' }, canvas, timeBtn);
  const el = h('div', { class: 'tline', tabindex: '-1' }, names, band);
  const ctx = canvas.getContext('2d');
  let span = 60 * MIN;
  let left = now() - span / 2; // the time at the left edge, of the last drawing
  let held = null; // the time in the middle while the rows are dragged
  let glide = null; // a point on its way to the middle: { from, to, t0 }
  let first = null; // where the recordings of the chosen camera begin, when known
  let rows = []; // the cameras, in the order of their cells: [{ id, name, look }]; `look`: its recordings may be looked up
  let chosen = null; // the camera of the selected cell: jumps and the span of an export are of it
  let picked = true; // whether a cell is selected: the rows but that of `chosen` step back
  let data = null; // of readRows: more than is in sight, kept until newer came
  let books = { list: [], may: new Map() }; // of readBookmarks, for the same part as `data`
  let locks = { list: [], may: new Map() }; // of readLocks: one entry per row an evidence lock holds
  let search = null; // of a metadata search: { spans: camera → [[from, to]], finds, not: the cameras that cannot be searched }
  let cardOf = null; // the bookmark, evidence lock or find whose card shows
  let asked = '';
  let window_ = 0;
  let loadTimer = null;
  let again = null; // the next try after a reading that failed: no drag or new size takes it away
  let raf = 0;
  let dead = false;
  let hover = null; // where the pointer is: { x, y }
  const seekSoon = seeker(seek);
  let failed = 0; // readings of the rows in a row that failed
  let drawn = { at: 0, middle: 0 }; // the last drawing: when, and the time in the middle
  let settle = null;
  let lastPress = null;
  let span_ = { from: null, to: null }; // the span marked for an export
  const GLIDE = 220;
  const SCALE = 24; // the height of the scale beneath the rows, and of the time that stands in it
  const TOP = 5;

  const width = () => band.clientWidth || 1;
  const x = (t) => ((t - left) / span) * width();
  const t = (px) => left + (px / width()) * span;
  const within = (time) => Math.min(Date.now(), Math.max(first ?? 0, time));
  /** How the rows are laid out: thinner and without names when there are many, or little room. */
  const shape = () => {
    const many = rows.length > 8;
    const bar = many ? 4 : 8;
    const gap = many ? 2 : 5;
    return { bar, gap, pitch: bar + gap, named: !many && rows.length > 0 && el.clientWidth >= 700, below: TOP + Math.max(1, rows.length) * (bar + gap) - gap };
  };
  /** The row at a height of the canvas, or nothing. */
  const rowAt = (y) => { const s = shape(); const i = Math.floor((y - TOP + s.gap / 2) / s.pitch); return y <= s.below + s.gap / 2 && rows[i] ? i : -1; };
  /** The bookmark (or the evidence lock) whose icon is under a point, the nearest of its row within 7 px. */
  const bookAt = (px, py) => {
    const i = rowAt(py);
    if (i < 0) return null;
    const id = String(rows[i].id).toLowerCase();
    let best = null;
    for (const b of [...books.list, ...locks.list]) if (b.camera === id && Math.abs(x(b.at) - px) <= 7 && (!best || Math.abs(x(b.at) - px) < Math.abs(x(best.at) - px))) best = b;
    // A find lies under the badges; of two at one place the shorter, as the longer one can be pressed beside it.
    if (!best) for (const f of search?.finds || []) if (f.camera === id && x(f.from) - 3 <= px && px <= Math.max(x(f.to), x(f.from) + 4) + 3 && (!best || f.to - f.from < best.to - best.from)) best = f;
    return best;
  };
  /** Shows the card of a bookmark beside its icon, or hides it. */
  const showCard = (b) => {
    if (b === cardOf) return;
    cardOf = b;
    if (!b) { card.hidden = true; card.replaceChildren(); card.remove(); return; }
    const row = rows.find((r) => String(r.id).toLowerCase() === b.camera);
    card.replaceChildren((b.find ? findCard : b.kind === 'lock' ? lockCard : bookmarkCard)(b, rows.length > 1 ? row?.name : ''));
    card.hidden = false;
    // On the page itself, above the timeline: the timeline cuts off what sticks out of it.
    document.body.append(card);
    const box = canvas.getBoundingClientRect();
    card.style.left = `${Math.max(4, Math.min(innerWidth - card.offsetWidth - 4, box.left + x(b.at) - card.offsetWidth / 2))}px`;
    card.style.bottom = `${innerHeight - box.top + 6}px`; // it grows upwards when the picture of a find comes
  };
  function lay() {
    const s = shape();
    el.style.height = `${s.below + 4 + SCALE}px`;
    el.dataset.names = s.named ? 'yes' : 'no';
    names.style.paddingTop = `${TOP - s.gap / 2}px`;
    fill(names, ...(s.named ? rows.map((r) => h('div', { class: picked && r.id === chosen ? 'on' : '', style: `height:${s.pitch}px;line-height:${s.pitch}px`, 'data-tip': r.name }, r.name)) : []));
  }
  /** The time in the middle. */
  const centre = () => {
    if (glide) {
      const k = (performance.now() - glide.t0) / GLIDE;
      if (k < 1) return glide.from + (glide.to - glide.from) * (1 - (1 - k) ** 3);
      glide = null;
    }
    return held ?? now();
  };

  async function load(force = false) {
    const ids = rows.filter((r) => r.look).map((r) => r.id);
    if (!ids.length || dead) return;
    // What is in sight and as much again on both sides, in whole widths: dragging a little needs nothing new.
    const from = Math.floor((left - span) / span) * span;
    const to = from + 4 * span;
    const key = `${ids.join(',')}|${from}|${to}`;
    if (key === asked && !force) return;
    asked = key;
    clearTimeout(again);
    try {
      // A mark per pixel for a few cameras, one per two pixels for many: the answer holds a line per camera.
      // The bookmarks and evidence locks of the same part beside them; when they cannot be read the rows are drawn without them.
      const [got, marked, locked] = await Promise.all([readRows(ids, from, to, width() * (ids.length > 4 ? 2 : 4)), readBookmarks(ids, from, to).catch(() => null), readLocks(ids, from, to).catch(() => null)]);
      if (asked !== key || dead) return;
      data = got;
      if (locked) locks = locked;
      if (marked) books = marked;
      if (marked || locked) booked();
      failed = 0;
      delete el.dataset.error;
    } catch (e) {
      if (asked !== key || dead) return;
      el.dataset.error = e.message;
      again = setTimeout(() => load(true), Math.min(60000, 5000 * 2 ** failed++)); // asked again by itself, each time later
    }
    paint();
  }
  const loadSoon = () => { clearTimeout(loadTimer); loadTimer = setTimeout(load, 120); };
  const marksOf = (id) => (id && data ? data.of.get(String(id).toLowerCase()) : null) || null;

  /** Whether a recording of the chosen camera is at a time (-1), or begins within some pixels after it (1); 0 when neither. */
  function recordingAt(time, px = 12) {
    const mine = marksOf(chosen);
    if (!mine) return 0;
    const i = Math.floor((time - data.begin) / data.interval);
    if (mine.recorded[i] === '1') return -1;
    const reach = Math.ceil(((px / width()) * span) / data.interval);
    for (let n = 1; n <= reach; n++) if (mine.recorded[i + n] === '1') return 1;
    return 0;
  }

  function draw() {
    raf = 0;
    if (dead) return;
    const s = shape();
    const w = width();
    const ht = band.clientHeight || s.below + 4 + SCALE;
    const dpr = window.devicePixelRatio || 1;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(ht * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(ht * dpr); }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const css = getComputedStyle(el);
    const colour = (name) => css.getPropertyValue(name).trim();
    const middle = centre();
    drawn = { at: performance.now(), middle };
    left = middle - span / 2;
    const part = Math.floor((left - span) / span) + span; // another part of the rows, or another zoom: read
    if (part !== window_) { window_ = part; loadSoon(); }
    ctx.clearRect(0, 0, w, ht);
    const rowsEnd = s.below + 2; // where the scale begins
    // A row per camera: its track as far as the present (what has not happened yet has no track), the recordings on it, motion on those.
    const present = Math.min(w, x(Date.now()));
    const [lane, laneOn, rec, motion] = ['--tl-lane', '--tl-lane-on', '--tl-rec', '--tl-motion'].map(colour);
    const one = picked && rows.length > 1 && rows.some((r) => r.id === chosen);
    rows.forEach((r, i) => {
      if (present <= 0) return;
      const y = TOP + i * s.pitch;
      ctx.save();
      ctx.beginPath(); ctx.roundRect(0, y, present, s.bar, s.bar / 2);
      if (one && r.id !== chosen) ctx.globalAlpha = 0.5; // the row of the selected cell stands out by the others stepping back
      ctx.fillStyle = one && r.id === chosen && !s.named ? laneOn : lane;
      ctx.fill();
      ctx.clip();
      const mine = marksOf(r.id);
      // Two colours: recorded without motion, and with motion over it, the whole height (owner's choice, 2026-12-17).
      drawRuns(ctx, data, mine?.bars, x, w, y, s.bar, rec);
      drawRuns(ctx, data, mine?.stripes, x, w, y, s.bar, motion);
      drawSound(ctx, data, mine, x, w, y, s.bar, colour('--tl-sound'));
      // Where it was searched the row is quiet, so that the finds stand out (owner's decision); hatched where it could not be.
      const id = String(r.id).toLowerCase();
      const alpha = ctx.globalAlpha;
      for (const [from, to] of search?.spans.get(id) || []) {
        const [a, b] = [Math.max(0, x(from)), Math.min(w, x(to))];
        if (b <= a) continue;
        ctx.globalAlpha = 1;
        ctx.fillStyle = colour('--tl-quiet');
        ctx.fillRect(a, y, b - a, s.bar);
        ctx.globalAlpha = alpha;
        ctx.fillStyle = search.not.has(id) ? lane : laneOn;
        ctx.fillRect(a, y, b - a, s.bar);
        if (!search.not.has(id)) continue;
        ctx.strokeStyle = colour('--tl-tick');
        ctx.beginPath();
        for (let q = Math.ceil(a / 7) * 7; q + s.bar < b; q += 7) { ctx.moveTo(q, y + s.bar); ctx.lineTo(q + s.bar, y); }
        ctx.stroke();
      }
      ctx.restore();
    });
    // The finds of a metadata search: a bar over the row, as long as the object was seen.
    for (const f of search?.finds || []) {
      const i = rows.findIndex((r) => String(r.id).toLowerCase() === f.camera);
      const [a, z] = [x(f.from), Math.max(x(f.to), x(f.from) + 4)];
      if (i < 0 || z < 0 || a > w) continue;
      ctx.globalAlpha = one && rows[i].id !== chosen ? 0.5 : 1;
      ctx.fillStyle = colour(f === cardOf ? '--tl-text' : '--tl-find');
      ctx.beginPath(); ctx.roundRect(a, TOP + i * s.pitch - 1, z - a, s.bar + 2, 2); ctx.fill();
    }
    ctx.globalAlpha = 1;
    // The span marked for an export: tinted over all rows, with a bracket at each end.
    if (span_.from !== null || span_.to !== null) {
      const [a, b] = [span_.from, span_.to].map((time) => (time === null ? null : Math.round(x(time))));
      if (a !== null && b !== null && b > 0 && a < w) { ctx.fillStyle = colour('--tl-span'); ctx.fillRect(Math.max(0, a), 0, Math.min(w, b) - Math.max(0, a), rowsEnd); }
      ctx.fillStyle = colour('--tl-mark');
      for (const [px, dir] of [[a, 1], [b, -1]]) {
        if (px === null || px < -8 || px > w + 8) continue;
        ctx.fillRect(px - 1, 0, 2, rowsEnd);
        ctx.fillRect(dir > 0 ? px : px - 6, 0, 6, 2);
        ctx.fillRect(dir > 0 ? px : px - 6, rowsEnd - 2, 6, 2);
      }
    }
    // Bookmarks and evidence locks are a round badge on their row; the one whose card shows has an edge in the colour of the text.
    const r = s.bar > 4 ? 7.5 : 6;
    // Bookmarks: their span as a thin line along the top of the row, their moment as a badge on it.
    const bookColour = colour('--tl-book');
    for (const b of books.list) {
      const i = rows.findIndex((r) => String(r.id).toLowerCase() === b.camera);
      if (i < 0) continue;
      const y = TOP + i * s.pitch;
      const [a, z, m] = [x(b.begin), x(b.end), x(b.at)];
      if (z < -8 || a > w + 8) continue;
      ctx.fillStyle = bookColour;
      ctx.fillRect(Math.max(0, a), y - 2, Math.max(2, Math.min(w, z) - Math.max(0, a)), 2);
      badge(ctx, false, m, y + s.bar / 2, r, bookColour, b === cardOf && colour('--tl-text'));
    }
    // Evidence locks: their span as a thin line along the bottom of the row, their begin as a badge on it.
    const lockColour = colour('--tl-lock');
    for (const l of locks.list) {
      const i = rows.findIndex((r) => String(r.id).toLowerCase() === l.camera);
      if (i < 0) continue;
      const y = TOP + i * s.pitch;
      const [a, z] = [x(l.begin), x(l.end)];
      if (z < -8 || a > w + 8) continue;
      ctx.fillStyle = lockColour;
      ctx.fillRect(Math.max(0, a), y + s.bar, Math.max(2, Math.min(w, z) - Math.max(0, a)), 2);
      badge(ctx, true, a, y + s.bar / 2, r, lockColour, l === cardOf && colour('--tl-text'));
    }
    // The scale beneath the rows: a mark at every step, the day where it changes.
    const step = STEPS.find((st) => (st / span) * w >= 76) || STEPS[STEPS.length - 1];
    const zone = new Date(left).getTimezoneOffset() * MIN;
    ctx.font = '11px system-ui, sans-serif';
    ctx.textBaseline = 'middle';
    // The time in the middle stands over the scale: a label of the scale that would stick out
    // from under it, or past the right edge, is left out (its mark stays).
    const cx = Math.round(w / 2);
    const text = `${dayText(middle)}  ${clockText(middle)}`;
    if (timeText.textContent !== text) {
      if (timeText.textContent.length !== text.length) timeWidth = 0;
      timeText.textContent = text;
      timeBtn.setAttribute('aria-label', `${text}, go to a date and time`);
    }
    const tw = timeWidth ||= timeBtn.offsetWidth;
    const labelY = rowsEnd + 2 + (SCALE - 2) / 2;
    for (let wall = Math.ceil((left - zone) / step) * step; ; wall += step) {
      // A mark stands at a round time of the clock on the wall: where summer time begins or ends inside the span, the marks after it move with it.
      let at = wall + zone;
      const zoneThere = new Date(at).getTimezoneOffset() * MIN;
      if (zoneThere !== zone) at = wall + zoneThere;
      if (at >= left + span) break;
      const px = Math.round(x(at)) + 0.5;
      const d = new Date(at);
      const midnight = d.getHours() === 0 && d.getMinutes() === 0;
      ctx.strokeStyle = colour('--tl-tick');
      ctx.beginPath(); ctx.moveTo(px, midnight ? 0 : rowsEnd); ctx.lineTo(px, midnight ? ht : rowsEnd + 5); ctx.stroke();
      const label = midnight || step >= 1440 * MIN ? when(at, 'day') : when(at, 'minute');
      const lw = ctx.measureText(label).width;
      if (px + 4 + lw > cx - tw / 2 - 6 && px + 4 < cx + tw / 2 + 6) continue;
      if (px + 4 + lw > w - 2) continue; // it would be cut at the right edge: the mark stays
      ctx.fillStyle = colour(midnight ? '--tl-text' : '--tl-sec');
      ctx.fillText(label, px + 4, labelY);
    }
    // Under the pointer: a thin line, and what the row there is (its camera where no names stand, "Motion" and "Sound" on a mark of it).
    if (hover && !drag && !cardOf) {
      ctx.fillStyle = colour('--tl-sec');
      ctx.fillRect(Math.round(hover.x), 0, 1, rowsEnd);
      const i = rowAt(hover.y);
      if (i >= 0) {
        const mine = marksOf(rows[i].id);
        const on = (marks) => marks?.[Math.floor((t(hover.x) - data.begin) / data.interval)] === '1';
        const tip = [s.named ? '' : rows[i].name, on(mine?.motion) ? 'Motion' : '', on(mine?.sound) ? 'Sound' : ''].filter(Boolean).join(' · ');
        if (tip) {
          const lw = Math.min(w - 8, ctx.measureText(tip).width + 12);
          const lx = Math.max(4, Math.min(w - lw - 4, hover.x + 10));
          const ly = Math.max(1, Math.min(ht - 19, TOP + i * s.pitch + s.bar + 3));
          ctx.fillStyle = colour('--tl-tip');
          ctx.beginPath(); ctx.roundRect(lx, ly, lw, 18, 5); ctx.fill();
          ctx.fillStyle = colour('--tl-text');
          ctx.fillText(tip, lx + 6, ly + 9.5, lw - 12);
        }
      }
    }
    // The line in the middle through all rows, with the time (`timeBtn`) under it.
    ctx.fillStyle = colour('--tl-cursor');
    ctx.fillRect(cx - 1, 0, 2, ht - 20);
    if (glide) paint();
  }
  const paint = () => { if (!raf && !dead) raf = requestAnimationFrame(draw); };

  let drag = null; // { x, centre, moved, on: the bookmark or evidence lock pressed }
  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    const box = canvas.getBoundingClientRect();
    const px = e.clientX - box.left;
    try { canvas.setPointerCapture(e.pointerId); } catch { /* no capture */ }
    drag = { x: px, centre: centre(), moved: false, on: bookAt(px, e.clientY - box.top) };
    glide = null;
    paint();
  });
  canvas.addEventListener('pointermove', (e) => {
    const box = canvas.getBoundingClientRect();
    const px = e.clientX - box.left;
    hover = { x: px, y: e.clientY - box.top };
    showCard(drag?.moved ? null : bookAt(px, hover.y));
    canvas.style.cursor = cardOf ? 'pointer' : '';
    // A press on an icon moves the band only when the hand clearly drags: a small slip still opens it.
    if (drag && (drag.moved || Math.abs(px - drag.x) > (drag.on ? 8 : 3))) {
      drag.moved = true;
      el.classList.add('panning');
      held = within(drag.centre - ((px - drag.x) / width()) * span);
      seekSoon(held, false);
    }
    paint();
  });
  const up = (e) => {
    if (!drag) return;
    const was = drag;
    drag = null;
    el.classList.remove('panning');
    if (was.moved) {
      const to = held ?? was.centre;
      held = null;
      // As far as the present is the newest recordings, not a time without pictures.
      if (to >= Date.now() - 1500) latest(); else seekSoon(to, true);
    } else if (e.type === 'pointerup' && was.on) {
      // A press on a bookmark or an evidence lock opens it where it is; the band stays.
      lastPress = null;
      showCard(null);
      opened(was.on);
    } else if (e.type === 'pointerup') {
      const at = within(t(e.clientX - canvas.getBoundingClientRect().left));
      const again = lastPress && performance.now() - lastPress.at < 400 ? lastPress : null;
      lastPress = again ? null : { at: performance.now(), time: at };
      const to = again ? again.time : at;
      const dir = again ? recordingAt(to) : 0;
      glide = { from: centre(), to, t0: performance.now() };
      if (dir) jump(to + (dir < 0 ? 2500 : 0), dir); else seekSoon(to, true);
    }
    paint();
  };
  canvas.addEventListener('pointerup', up);
  canvas.addEventListener('pointercancel', up);
  canvas.addEventListener('pointerleave', () => { hover = null; showCard(null); canvas.style.cursor = ''; paint(); });
  band.addEventListener('wheel', (e) => {
    e.preventDefault();
    if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
      // Sideways the rows move: key frames while they do, the exact picture when they rest.
      const to = within(centre() + ((e.deltaX || e.deltaY) / width()) * span);
      glide = null;
      seekSoon(to, false);
      clearTimeout(settle);
      settle = setTimeout(() => seekSoon(now(), true), 250);
    } else span = Math.min(Math.max(SPAN_MOST, span), Math.max(SPAN_LEAST, span * (e.deltaY > 0 ? 1.25 : 0.8))); // a time-lapse shows more than the wheel zooms out to: never snapped back
    paint();
  }, { passive: false });
  let named = null;
  const sized = 'ResizeObserver' in window ? new ResizeObserver(() => { if (shape().named !== named) { named = shape().named; lay(); } loadSoon(); paint(); }) : null;
  sized?.observe(el);
  // What was recorded since: read again now and then while the present is in sight.
  const fresh = setInterval(() => { if (left + span > Date.now() - 5 * MIN) load(true); }, 30000);
  lay();

  return {
    el,
    /** Called with every frame: draws when the clock moved the rows by a part of a pixel or on to another second, and four times a second for the rest (the present, the theme). */
    follow() {
      const c = centre();
      if (performance.now() - drawn.at > 250 || Math.floor(c / 1000) !== Math.floor(drawn.middle / 1000) || (Math.abs(c - drawn.middle) / span) * canvas.width >= 0.25) paint();
    },
    /** The time in the middle: what the clock says, or where the rows are being dragged to. */
    centre,
    /** The cameras that have a row, in the order of their cells: [{ id, name, look }]. One whose recordings may not be looked up (`look` false) has its row, and nothing is asked about it. */
    cameras(list) { rows = list.map((r) => ({ ...r })); data = null; books = { list: [], may: new Map() }; locks = { list: [], may: new Map() }; showCard(null); asked = ''; delete el.dataset.error; named = shape().named; lay(); if (rows.length) load(); paint(); },
    /** The camera of the selected cell; `begins` is where its recordings start, when known: no further back than that. */
    /** Whether a cell is selected, so that the row of the chosen camera stands out. */
    stress(on) { if (on === picked) return; picked = on; lay(); paint(); },
    choose(id, begins = null) { if (id !== chosen) { chosen = id; first = begins; lay(); } else if (begins !== null) first = begins; paint(); },
    /** After a word about the clock: the rows are drawn anew. While they are dragged they stay where the pointer holds them
     *  (the answer of the service to a seek on the way must not take them out of the hand: the release would then
     *  seek back to where the drag began). */
    show() { if (!drag) held = null; paint(); },
    /** Whether the chosen camera has no recordings in the part that was read. */
    /** Why the recordings could not be read for the timeline, or nothing. */
    get error() { return el.dataset.error || ''; },
    /** The span marked for an export: its begin and its end, each null while it is not set. */
    marks(from, to) { span_ = { from, to }; paint(); },
    /** Shows `length` of time across the rows, round the time in the middle; gives what was shown before. */
    zoom(length) { const was = span; span = Math.max(SPAN_LEAST, length); paint(); return was; },
    /** What the user may do with the bookmarks of a camera ({add, edit, delete}), or null while it is not known. */
    bookmarkRights(id) { return books.may.get(String(id || '').toLowerCase()) || null; },
    /** What the user may do with the evidence locks of a camera ({add, delete}), or null while it is not known. */
    lockRights(id) { return locks.may.get(String(id || '').toLowerCase()) || null; },
    /** What a metadata search draws (metasearch.js), or null. */
    searched(what) { search = what; if (cardOf?.find && !what?.finds.includes(cardOf)) showCard(null); paint(); },
    /** The time in sight that can have recordings (where they begin is known of one camera only), and how long all that is in sight is. */
    range() { const from = Math.max((rows.length === 1 && first) || 0, centre() - span / 2); return { from, to: Math.max(from, Math.min(Date.now(), centre() + span / 2)), span }; },
    /** Where a time lies from the left edge, with `room` kept to both sides and to the names. */
    place(time, room) { return Math.max((shape().named ? 160 : 0) + room, Math.min(width() - room, x(time))); },
    /** Reads the rows, bookmarks and evidence locks again (after a bookmark was added, changed or deleted). */
    reload() { showCard(null); books = { list: [], may: new Map() }; locks = { list: [], may: new Map() }; load(true); }, // a lifted lock or deleted bookmark never stays drawn
    destroy() { dead = true; card.remove(); clearInterval(fresh); clearTimeout(loadTimer); clearTimeout(again); seekSoon.end(); clearTimeout(settle); sized?.disconnect(); if (raf) cancelAnimationFrame(raf); },
  };
}

/**
 * A short timeline round one moment (an alarm): at first a minute before it to two minutes after. A thin row per camera
 * (recordings and motion as in `timeline`), the moment as a mark (at the edge, dimmed, while it is out of sight), the time
 * of the clock as a line. A press goes to that time; dragging the band moves the time in sight, dragging the line of the
 * clock scrubs (key frames while it moves, the exact picture when let go); the wheel and two fingers zoom towards the
 * pointer (20 s to 6 h in sight); the arrow keys go 5 s (Shift: 30 s). When the clock plays out of sight the band follows
 * it. `now()` is the time of the clock, `seek(time, exact)` goes there; `home()` shows the span round the moment again.
 * The rows of what is in sight and as much on both sides are read with one request (`archive/timelines`), once the
 * band has rested 120 ms. Without a `mark` (one camera played in a live cell) the moment is only where the band begins.
 */
export function momentTimeline({ moment, cameras, now, seek, before = MIN, after = 2 * MIN, mark = true }) {
  const canvas = h('canvas', { class: 'tl-canvas' });
  const el = h('div', { class: 'tline mtl', tabindex: '0', role: 'slider', 'aria-label': 'Time of the recordings' }, h('div', { class: 'tl-band' }, canvas));
  const ctx = canvas.getContext('2d');
  const rows = cameras.map((c) => ({ id: String(c.id), name: c.name }));
  const BAR = rows.length > 2 ? 4 : 6;
  const GAP = 3;
  const TOP = 6;
  const SCALE = 16;
  const LEAST = 20000;
  const MOST = 6 * 60 * MIN;
  const below = TOP + rows.length * (BAR + GAP) - GAP;
  el.style.height = `${below + 4 + SCALE}px`;
  let span = before + after;
  let begin = moment - before;
  let data = null;
  let got = null; // { from, to, span } of the rows that were read
  let asking = '';
  let loadTimer = 0;
  let raf = 0;
  let dead = false;
  let hover = null;
  let wasIn = true; // the clock was in sight at the last drawing: when it plays out of sight, the band follows
  // Bookmarks and evidence locks of the rows, only to see: their card under the pointer, nothing to add or change here.
  let marked = [];
  let cardOf = null;
  const card = h('div', { class: 'tl-card-at', hidden: true });
  const seekSoon = seeker((to, exact) => { seek(to, exact); paint(); });
  const fingers = new Map(); // pointer id → x
  let hold = null; // { kind: 'pan' | 'scrub' | 'pinch', x, begin, moved, gap, span, at }
  const width = () => canvas.clientWidth || 1;
  const x = (time) => ((time - begin) / span) * width();
  const t = (px) => begin + (px / width()) * span;
  const notAhead = (time) => Math.min(Date.now(), time);

  async function load() {
    if (dead) return;
    // Read again only when what is in sight is not covered, or the zoom changed much (the marks would be too coarse or too fine).
    if (got && begin >= got.from && begin + span <= got.to && span / got.span < 1.5 && got.span / span < 1.5) return;
    const from = Math.round(begin - span);
    const to = Math.round(begin + 2 * span);
    const key = `${from}|${to}`;
    if (key === asking) return;
    asking = key;
    try {
      const ids = rows.map((row) => row.id);
      const [r, books, locks] = await Promise.all([readRows(ids, from, to, width() * 3), readBookmarks(ids, from, to).catch(() => null), readLocks(ids, from, to).catch(() => null)]);
      if (asking !== key || dead) return;
      data = r;
      marked = [...(books?.list || []), ...(locks?.list || [])];
      got = { from, to, span };
    } catch {
      if (asking !== key || dead) return;
      clearTimeout(loadTimer);
      loadTimer = setTimeout(load, 5000);
    }
    if (asking === key) asking = '';
    paint();
  }
  const loadSoon = () => { clearTimeout(loadTimer); loadTimer = setTimeout(load, 120); };
  // Moved by the user: the band follows the clock again only once the clock is in sight.
  const moved = () => { const c = now(); wasIn = c >= begin && c <= begin + span; loadSoon(); paint(); };

  function draw() {
    raf = 0;
    if (dead) return;
    const w = width();
    const ht = canvas.clientHeight || below + 4 + SCALE;
    const dpr = window.devicePixelRatio || 1;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(ht * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(ht * dpr); }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const css = getComputedStyle(el);
    const colour = (name) => css.getPropertyValue(name).trim();
    const clock = now();
    const inSight = clock >= begin && clock <= begin + span;
    // Played out of sight (or a jump to the next recording): the band follows, the clock a third in.
    if (!inSight && wasIn && !hold) { begin = clock - span / 3; loadSoon(); }
    wasIn = clock >= begin && clock <= begin + span;
    ctx.clearRect(0, 0, w, ht);
    const present = Math.min(w, x(Date.now()));
    rows.forEach((r, i) => {
      if (present <= 0) return;
      const y = TOP + i * (BAR + GAP);
      ctx.save();
      ctx.beginPath(); ctx.roundRect(0, y, present, BAR, BAR / 2);
      ctx.fillStyle = colour('--tl-lane');
      ctx.fill();
      ctx.clip();
      const mine = data?.of.get(r.id.toLowerCase());
      drawRuns(ctx, data, mine?.bars, x, w, y, BAR, colour('--tl-rec'));
      drawRuns(ctx, data, mine?.stripes, x, w, y, BAR, colour('--tl-motion'));
      drawSound(ctx, data, mine, x, w, y, BAR, colour('--tl-sound'));
      ctx.restore();
    });
    // The scale: a mark at every step, the time at every second mark.
    const step = STEPS_SHORT.find((st) => (st / span) * w >= 38) || STEPS_SHORT[STEPS_SHORT.length - 1];
    const zone = new Date(begin).getTimezoneOffset() * MIN;
    ctx.font = '11px system-ui, sans-serif';
    ctx.textBaseline = 'middle';
    const labelY = below + 4 + SCALE / 2;
    let right = -Infinity;
    for (let wall = Math.ceil((begin - zone) / step) * step; wall + zone <= begin + span; wall += step) {
      const at = wall + zone;
      const px = Math.round(x(at)) + 0.5;
      const big = (wall / step) % 2 === 0;
      ctx.strokeStyle = colour('--tl-tick');
      ctx.beginPath(); ctx.moveTo(px, below + 2); ctx.lineTo(px, below + (big ? 7 : 4)); ctx.stroke();
      if (!big) continue;
      const label = step < MIN ? when(at, 'time') : step >= 1440 * MIN ? when(at, 'day') : when(at, 'minute');
      const lw = ctx.measureText(label).width;
      const lx = Math.max(0, Math.min(w - lw, px - lw / 2));
      if (lx < right + 8) continue;
      right = lx + lw;
      ctx.fillStyle = colour('--tl-sec');
      ctx.fillText(label, lx, labelY);
    }
    // The moment: a mark through the rows with a small flag above; out of sight, its flag stands dimmed at the edge it lies beyond.
    const mx = Math.round(x(moment));
    ctx.fillStyle = colour('--mtl-moment');
    if (!mark) { /* no moment to show */ } else if (mx >= 0 && mx <= w) {
      ctx.fillRect(mx - 1, 0, 2, below + 3);
      ctx.beginPath(); ctx.moveTo(mx - 5, 0); ctx.lineTo(mx + 5, 0); ctx.lineTo(mx, 5); ctx.closePath(); ctx.fill();
    } else {
      const ex = mx < 0 ? 1 : w - 1;
      const dir = mx < 0 ? -1 : 1;
      ctx.globalAlpha = 0.6;
      const my = below / 2 + 2;
      ctx.beginPath(); ctx.moveTo(ex - dir * 7, my - 7); ctx.lineTo(ex - dir * 7, my + 7); ctx.lineTo(ex, my); ctx.closePath(); ctx.fill();
      ctx.globalAlpha = 1;
    }
    for (const b of marked) {
      const i = rows.findIndex((r) => r.id.toLowerCase() === b.camera);
      const bx = x(b.at);
      if (i < 0 || bx < -8 || bx > w + 8) continue;
      badge(ctx, b.kind === 'lock', bx, TOP + i * (BAR + GAP) + BAR / 2, 6, colour(b.kind === 'lock' ? '--tl-lock' : '--tl-book'), b === cardOf && colour('--tl-text'));
    }
    if (hover !== null && !hold) { ctx.fillStyle = colour('--tl-sec'); ctx.fillRect(Math.round(hover), 0, 1, below + 3); }
    // The time of the clock.
    const cx = Math.round(x(clock));
    if (cx >= -2 && cx <= w + 2) {
      ctx.fillStyle = colour('--tl-cursor');
      ctx.fillRect(cx - 1, 0, 2, below + 3);
      ctx.beginPath(); ctx.arc(cx, below + 3, 3.5, 0, Math.PI * 2); ctx.fill();
    }
    el.setAttribute('aria-valuetext', when(clock, 'stamp'));
    canvas.style.cursor = hold?.kind === 'pan' && hold.moved ? 'grabbing' : hover !== null && Math.abs(hover - cx) <= 6 ? 'ew-resize' : '';
  }
  const paint = () => { if (!raf && !dead) raf = requestAnimationFrame(draw); };
  /** Zooms so that the time at `px` stays under it. */
  function zoom(factor, px) {
    const at = t(px);
    const next = Math.min(MOST, Math.max(LEAST, span * factor));
    if (next === span) return;
    span = next;
    begin = at - (px / width()) * span;
    moved();
  }
  const pxOf = (e) => e.clientX - canvas.getBoundingClientRect().left;
  /** The bookmark or evidence lock under a point: its row, within 7 px of its badge. */
  const markAt = (px, py) => {
    const i = Math.floor((py - TOP + GAP / 2) / (BAR + GAP));
    const id = rows[i]?.id.toLowerCase();
    let best = null;
    for (const b of marked) if (b.camera === id && Math.abs(x(b.at) - px) <= 7 && (!best || Math.abs(x(b.at) - px) < Math.abs(x(best.at) - px))) best = b;
    return best;
  };
  const showCard = (b) => {
    if (b === cardOf) return;
    cardOf = b;
    paint();
    if (!b) { card.hidden = true; card.replaceChildren(); card.remove(); return; }
    const row = rows.find((r) => r.id.toLowerCase() === b.camera);
    card.replaceChildren((b.kind === 'lock' ? lockCard : bookmarkCard)(b, rows.length > 1 ? row?.name : ''));
    card.hidden = false;
    document.body.append(card);
    const box = canvas.getBoundingClientRect();
    card.style.left = `${Math.max(4, Math.min(innerWidth - card.offsetWidth - 4, box.left + x(b.at) - card.offsetWidth / 2))}px`;
    card.style.top = `${Math.max(4, box.top - card.offsetHeight - 6)}px`;
  };
  canvas.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    try { canvas.setPointerCapture(e.pointerId); } catch { /* no capture */ }
    const px = pxOf(e);
    fingers.set(e.pointerId, px);
    if (fingers.size === 2) {
      const [a, b] = [...fingers.values()];
      hold = { kind: 'pinch', gap: Math.max(20, Math.abs(a - b)), span, at: t((a + b) / 2), moved: true };
      return;
    }
    const onLine = Math.abs(px - x(now())) <= 6;
    hold = { kind: onLine ? 'scrub' : 'pan', x: px, begin, moved: false };
    if (onLine) el.classList.add('panning');
  });
  canvas.addEventListener('pointermove', (e) => {
    const px = pxOf(e);
    hover = e.pointerType === 'mouse' ? px : null;
    showCard(hold || e.pointerType !== 'mouse' ? null : markAt(px, e.clientY - canvas.getBoundingClientRect().top));
    if (fingers.has(e.pointerId)) fingers.set(e.pointerId, px);
    if (hold?.kind === 'pinch' && fingers.size === 2) {
      const [a, b] = [...fingers.values()];
      const mid = (a + b) / 2;
      span = Math.min(MOST, Math.max(LEAST, hold.span * (hold.gap / Math.max(20, Math.abs(a - b)))));
      begin = hold.at - (mid / width()) * span;
      moved();
      return;
    }
    if (hold && !hold.moved && Math.abs(px - hold.x) > 3) hold.moved = true;
    if (hold?.moved && hold.kind === 'pan') { begin = hold.begin - ((px - hold.x) / width()) * span; moved(); return; }
    if (hold?.moved && hold.kind === 'scrub') { seekSoon(notAhead(t(px)), false); return; }
    paint();
  });
  const up = (e) => {
    fingers.delete(e.pointerId);
    if (!hold) return;
    const was = hold;
    if (was.kind === 'pinch') { if (!fingers.size) hold = null; else { const [id, px] = [...fingers.entries()][0]; fingers.set(id, px); hold = { kind: 'pan', x: px, begin, moved: true }; } return; }
    hold = null;
    el.classList.remove('panning');
    if (e.type !== 'pointerup') { paint(); return; }
    // A press without a move goes to its time; a scrub ends on the exact picture.
    if (!was.moved || was.kind === 'scrub') seekSoon(notAhead(t(pxOf(e))), true);
    wasIn = now() >= begin && now() <= begin + span;
    paint();
  };
  canvas.addEventListener('pointerup', up);
  canvas.addEventListener('pointercancel', up);
  canvas.addEventListener('pointerleave', () => { hover = null; showCard(null); paint(); });
  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) { begin += ((e.deltaX || e.deltaY) / width()) * span; moved(); return; }
    zoom(e.deltaY > 0 ? 1.25 : 0.8, pxOf(e));
  }, { passive: false });
  el.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    e.stopPropagation();
    seekSoon(notAhead(now() + (e.key === 'ArrowLeft' ? -1 : 1) * (e.shiftKey ? 30000 : 5000)), true);
  });
  const sized = 'ResizeObserver' in window ? new ResizeObserver(() => { loadSoon(); paint(); }) : null;
  sized?.observe(el);
  const ticking = setInterval(paint, 250);
  const fresh = setInterval(() => { if (begin + span > Date.now() - 5 * MIN) { got = null; load(); } }, 30000);
  load();
  return {
    el,
    paint,
    /** The span round the moment, as at the start. */
    home() { span = before + after; begin = moment - before; moved(); wasIn = true; },
    destroy() { dead = true; card.remove(); clearInterval(ticking); clearInterval(fresh); seekSoon.end(); clearTimeout(loadTimer); sized?.disconnect(); if (raf) cancelAnimationFrame(raf); },
  };
}
// The distances between two marks of the short timeline.
const STEPS_SHORT = [1000, 2000, 5000, 10000, 15000, 30000, MIN, 2 * MIN, 5 * MIN, 10 * MIN, 15 * MIN, 30 * MIN, 60 * MIN, 120 * MIN];
