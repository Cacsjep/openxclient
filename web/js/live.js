// Live video of one camera, as a tile or large.
//
//   const view = liveView({ cameraId, name, size: 'tile' | 'full' | '<w>x<h>', state: row });
//                        'tile' asks for the stream its element needs (streamFor), and again when that changes
//   box.append(view.el); view.start();
//
//   view.el              the element: a 16:9 box (tile) or one that fills its place (full)
//   view.start()         begins: connects when that makes sense, else shows why not
//   view.setState(row)   the camera's new status row ({ state, reason, recording, motion, name });
//                        a camera that came online starts by itself, one that went offline stops
//   view.hold(on)        pauses it from outside (the tile does that while its full view is open)
//   view.retry()         what "Try again" does
//   view.stop()          closes the connection and the decoder; start() begins again
//   view.stats          what arrived and what was drawn of it (a tally of stats.js)
//   view.sharpen(z, fills)  its picture is shown z times as large (digital zoom), or stretched to the
//                        whole element: drawn with as many pixels as that needs
//   view.destroy()       stop() for good. Both are safe to call twice. A view whose element was
//                        taken out of the document destroys itself.
//   openLive(row)        the camera large in a dialog, with the way to its recordings over the picture; Escape closes
//   liveStats()          { views, sockets, decoders, ticking }: what is alive, for checks
//   streamFor(boxes, aspect, fill)  what a picture shown in boxes of [width, height] asks for: the smallest step of the
//                        service's (STEPS of live.rs) that covers it, in the picture's shape ('<w>x<h>'), or 'full'
//   sharpest(aspect)     what a zoomed picture asks for: the last step in the picture's shape
//   sameStep(a, b)       whether two such answers are one step: only then a connection stays as it is
//
// Options besides the four above: `open: false` (a tile that does not open the full view on a
// press), `large` (looks like the full view, whatever it asks for), `onSize(width, height)` (told the size of the picture when it is new or changes; a size
// '<w>x<h>' asks for the smallest stream that covers that many pixels, a tile without a press) and
// `log(event, detail)` (told what happens, for tests), `onPrivacy({ mask, may, lifted, text })` (told the privacy mask
// of the camera, whether this user may lift it, and whether it is lifted; `text` why a lift ended or was refused).
//   view.lift(on)        asks the service to lift the liftable areas of the mask, or paints them again
//   view.privacy         { mask, may, lifted } as the service said them; `lift: until` in the options carries a lift on
//
// The service sends the camera's own video (H.264, H.265, AV1) in a WebSocket; WebCodecs decodes it and
// the newest picture is drawn on a canvas. Where the browser cannot decode it, the view asks for
// JPEG images instead. A camera that is offline, not licensed or disabled is never connected to.
import { h, fill, ic, icon, bitrate, spread } from './util.js';
import { get, report, socketUrl } from './api.js';
import { view as openViewing } from './nav.js';
import { tally } from './stats.js';
import { said } from './ui.js';
import { paintMask, coverAgain, liftable, LIFT_FOR } from './privacy.js';

const BACKOFF = [1, 2, 5, 10, 15]; // seconds until the next try after the connection was lost
const HEALTHY = 30000; // this long with pictures: the next loss starts at 1 s again
const STALL = 5000; // no picture for this long: connect again
const PATIENCE = 15000; // connected but nothing happens for this long: connect again
const QUEUE = 8; // frames the decoder may be behind before frames are dropped
const BLOCKED = new Set(['offline', 'unlicensed', 'disabled']); // by the status row: no connection at all
const WAITING = new Set(['offline', 'unlicensed', 'disabled', 'unavailable']); // the service keeps checking
const FINAL = new Set(['masked', 'limit', 'error']); // asked again by itself after a minute
const STEPS = [480, 640, 960, 1280, 1920, 3840]; // the longer side of a picture the service takes, as live.rs does
const SHAPES = [16 / 9, 4 / 3, 1]; // the shapes it takes, either way up (shorter_sides of live.rs)
const RESTS = 700; // a tile that needs another stream asks for it once its size rested this long

/** Whether two sizes of streamFor are the same step. Only the step counts, not the shape: the streams of a camera may differ in
 *  shape (an upright main stream beside a 4:3 one), and a shape that followed each picture would ask for one stream, then the other. */
export const sameStep = (a, b) => a === b || (a !== 'full' && b !== 'full' && Math.max(...a.split('x').map(Number)) === Math.max(...b.split('x').map(Number)));

export function streamFor(boxes, aspect = 16 / 9, fill = false) {
  const dpr = window.devicePixelRatio || 1;
  let need = 0; // the longer side of the picture as it is shown, in pixels of the screen
  for (const [bw, bh] of boxes) {
    if (!bw || !bh) continue;
    const shownH = Math[fill ? 'max' : 'min']((bw * dpr) / aspect, bh * dpr);
    need = Math.max(need, shownH * Math.max(aspect, 1));
  }
  const step = STEPS.find((s) => s >= need);
  return step ? inShape(step, aspect) : 'full';
}

/** What a zoomed picture asks for: the last step, which the camera's largest stream covers. Not 'full': that is the camera's
 *  default live stream, which may be its smallest (6.12). */
export const sharpest = (aspect = 16 / 9) => inShape(STEPS[STEPS.length - 1], aspect);

function inShape(step, aspect) {
  const wide = Math.max(aspect, 1 / aspect);
  const r = SHAPES.reduce((best, x) => (Math.abs(Math.log(x / wide)) < Math.abs(Math.log(best / wide)) ? x : best));
  const short = Math.round(step / r);
  return aspect >= 1 ? `${step}x${short}` : `${short}x${step}`;
}

// What a state looks like: icon, tone, title, the sentence when the service gave none.
const CARDS = {
  offline: ['cameraoff', 'bad', 'Offline', 'The camera does not answer its recording server.'],
  unlicensed: ['lock', '', 'Not licensed', 'This camera has no licence in Milestone.'],
  disabled: ['pause', '', 'Disabled', 'This camera is disabled in Milestone.'],
  unavailable: ['clock', 'warn', 'No video right now', 'The recording server has no video of this camera right now.'],
  masked: ['eyeoff', '', 'Privacy mask', 'The privacy mask of this camera cannot be read here, so the camera is not shown.'],
  limit: ['warn', 'warn', 'Too many live views', 'Too many live views are open. Close one and try again.'],
  error: ['warn', 'bad', 'No live view', 'The live view could not be started.'],
  starting: ['spinner', '', 'Starting…', 'Waiting for the recording server to start it.'],
};

// What a long reason is in a few words: the title of the card, with the sentence as its tip.
const SHORT = [[/^At most \d+ people/, 'Too many viewers'], [/^At most \d+ camera streams/, 'Too many live views'], [/did not answer the request for video/, 'No answer from the recording server'], [/not running/i, 'Not running']];

const HAS_CODECS = typeof window !== 'undefined' && 'VideoDecoder' in window && 'EncodedVideoChunk' in window;
const LOOK_EVERY = 120_000; // a view that fell back to JPEG looks this often whether the video can be decoded now
const refused = new Set(); // codecs this browser said it cannot decode: asked as JPEG at once
const views = new Set(); // every view that was started and not destroyed
// Cameras that were just added or enabled and are followed until their recording server runs them
// (status.js does the following): until then they are shown as starting, never as the "disabled"
// of a moment ago.
const startingIds = new Set();
export const isStarting = (id) => startingIds.has(id);
/** A status row as it is shown: one that is being started says so until it is online. */
export const asShown = (row) => (row && startingIds.has(row.id) && row.state !== 'online' ? { ...row, state: 'starting', reason: '' } : row);
/** Marks a camera as starting, or ends that; its live views follow at once. */
export function setStarting(id, on) {
  if (on) startingIds.add(id); else startingIds.delete(id);
  for (const v of views) v.again(id);
}
let ticker = null;
let sockets = 0;
let decoders = 0;

/** What is alive right now. After leaving a page with live views all of it is 0 and false. */
export const liveStats = () => ({ views: views.size, sockets, decoders, ticking: ticker !== null });

// One clock for all views: countdowns, the next try, pictures that stopped coming, views that left the page.
function watch(view) {
  views.add(view);
  if (ticker !== null) return;
  ticker = setInterval(() => { for (const v of [...views]) v.tick(); }, 250);
  document.addEventListener('visibilitychange', seen);
}
function unwatch(view) {
  views.delete(view);
  if (views.size || ticker === null) return;
  clearInterval(ticker);
  ticker = null;
  document.removeEventListener('visibilitychange', seen);
}
function seen() {
  for (const v of [...views]) v.pause('hidden', document.hidden);
}

/**
 * An access unit with start codes (Annex B) as one with 4-byte lengths, for a decoder that was
 * given the parameter sets as a description.
 */
export function lengthPrefixed(data) {
  const cuts = []; // [start of a NAL unit, end of it]
  const n = data.length;
  let from = -1;
  let i = 0;
  while (i + 2 < n) {
    if (data[i + 2] > 1) i += 3;
    else if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1) {
      if (from >= 0) cuts.push([from, i]);
      from = i + 3;
      i += 3;
    } else i += 1;
  }
  if (from < 0) return data; // no start code: it is in the other form already
  cuts.push([from, n]);
  let size = 0;
  for (const cut of cuts) {
    while (cut[1] > cut[0] && data[cut[1] - 1] === 0) cut[1] -= 1; // zeros before the next start code are not part of the unit
    size += 4 + cut[1] - cut[0];
  }
  const out = new Uint8Array(size);
  const dv = new DataView(out.buffer);
  let at = 0;
  for (const [a, b] of cuts) {
    dv.setUint32(at, b - a);
    out.set(data.subarray(a, b), at + 4);
    at += 4 + b - a;
  }
  return out;
}

const fromBase64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));

/** The ways this browser can decode a stream, best first: [{ config, prefixed }]. Empty: it cannot. */
export async function decodable(cfg) {
  const base = { codec: cfg.codec, optimizeForLatency: true };
  if (cfg.width && cfg.height) Object.assign(base, { codedWidth: cfg.width, codedHeight: cfg.height });
  const tries = [{ config: base, prefixed: false }];
  if (cfg.description) {
    try { tries.push({ config: { ...base, description: fromBase64(cfg.description) }, prefixed: true }); } catch { /* not base64: without it */ }
  }
  const ok = [];
  for (const t of tries) {
    try { if ((await VideoDecoder.isConfigSupported(t.config)).supported) ok.push(t); } catch { /* a codec name it does not know */ }
  }
  return ok;
}

/** What a cell says in place of the picture of a camera the user may not watch live. */
export const NO_LIVE = 'Milestone does not allow you to watch this camera live.';

export function liveView({ cameraId, name = '', size = 'tile', state = null, open = true, log = null, poster = null, onSize = null, onPrivacy = null, lift = 0, large = size === 'full' }) {
  const tile = !large;
  const auto = size === 'tile'; // asks by its own size
  let ask = size; // what the connection asks for
  let wantSince = 0; // since when it needs another one
  let row = state || {};
  let started = false;
  let dead = false;
  let onPage = false; // the element was in the document at least once
  let born = 0;

  // The connection. `epoch` changes whenever a connection ends or begins: what an older one still
  // says or decodes is thrown away.
  let ws = null;
  let epoch = 0;
  let phase = 'idle'; // idle | blocked | connecting | live | waiting | final | retry | paused
  let card = null; // { kind, text, until, button }
  let waitText = '';
  let attempt = 0;
  let retryAt = 0;
  let connectAt = 0;
  let aliveAt = 0;
  let liveSince = 0;
  const pauses = new Set(); // 'hidden' (the tab), 'away' (scrolled out of view), 'held' (the full view is open)

  // The pictures.
  let cfg = null; // the last config message
  let mode = 'video'; // video | jpeg | asked (JPEG was asked for and has not begun)
  let onlyJpeg = !HAS_CODECS; // this view gave up on decoding
  let given = ''; // the codec it gave up on
  let nextLook = 0; // when it is looked whether the camera sends another one
  let ways = []; // how the stream can be decoded
  let way = 0;
  let cur = null; // { dec, config, prefixed }
  let setup = 0;
  let configuring = false;
  let queue = []; // frames that came while the decoder was being set up, from a key frame on
  let needKey = true;
  let errors = []; // when the decoder failed
  let flow = 0; // changes when pictures on their way must not be shown any more
  let busy = false; // a JPEG image is being decoded
  let pending = null; // the newest picture, waiting for the next repaint
  let raf = 0;
  let hasPic = false;
  let seeded = false; // shows a picture lent by another view until its own first one comes
  let frozen = false; // on its way out: what it shows stays as it is
  let boxW = 0;
  let boxH = 0;
  let recording = null;
  let motion = null;
  const stats = tally();
  let times = 1; // how many times as large the picture is shown
  let fills = false; // stretched to the element, not fitted into it
  let picW = 0; // the size of the last picture, for onSize
  let picH = 0;
  let shape = 0; // width / height of the first picture: what a tile asks for is in this shape (sameStep says why it stays)
  // The privacy mask (privacy.js): undefined until the service said it for this connection, and no
  // picture is drawn before. A lift that is wanted is asked again on the next connection, until its time is over.
  let mask;
  let mayLift = false;
  let lifted = false;
  // `lift`: a lift of another view of this camera that goes on here, until then.
  let wantLift = lift > performance.now();
  let liftUntil = wantLift ? lift : 0;
  const tell = (text = '') => onPrivacy?.({ mask: mask || null, may: mayLift, lifted, text });

  const say = (event, detail = '') => { if (log) log(event, detail); };

  // ---------- the element

  const canvas = h('canvas', { class: 'live-pic', width: '16', height: '9' });
  const ctx = canvas.getContext('2d', { alpha: false });
  if (poster && poster.width > 16) {
    try {
      canvas.width = poster.width;
      canvas.height = poster.height;
      ctx.drawImage(poster, 0, 0);
      hasPic = seeded = true;
    } catch { /* starts without a picture */ }
  }
  const waitLine = h('span', {});
  const wait = h('div', { class: 'live-wait', role: 'status', dataset: { name } }, icon('spinner', 'live-spin'), waitLine);
  const cardIcon = h('span', { class: 'live-ci' });
  const cardTitle = h('strong', {});
  const cardText = h('p', {});
  const cardWhen = h('span', { class: 'live-when' });
  const cardButton = h('button', { class: 'pill tiny', type: 'button' });
  const cardBox = h('div', { class: 'live-card' }, h('div', { class: 'live-ch', dataset: { name } }, cardIcon, cardTitle), cardText, cardWhen, cardButton);
  const veil = h('div', { class: 'live-veil' }, h('span', {}));
  const rec = h('i', { class: 'live-rec', 'data-tip': 'Recording', hidden: true });
  const mot = h('i', { class: 'live-motion', 'data-tip': 'Motion', hidden: true });
  const jpeg = h('span', { class: 'live-tag', 'data-tip': 'This browser cannot decode the video: pictures come as JPEG images', hidden: true }, 'JPEG');
  const label = h('span', { class: 'live-name' }, name);
  const el = h('div', { class: `live ${tile ? 'live-tile' : 'live-full'}`, dataset: { phase } },
    canvas, wait, cardBox, veil, h('div', { class: 'live-marks' }, mot, rec, jpeg), label);

  cardButton.addEventListener('click', (e) => { e.stopPropagation(); retry(); });
  if (tile && open) {
    el.tabIndex = 0;
    el.setAttribute('role', 'button');
    el.setAttribute('aria-label', typeof open === 'function' ? `${name}: open` : `${name}: show large`);
    el.classList.add('opens');
    const large = () => {
      if (dead) return;
      if (typeof open === 'function') { open(row); return; } // the page says where a press goes (a camera's settings)
      pause('held', true);
      openLive({ ...row, id: cameraId, name: label.textContent }, { onClose: () => pause('held', false), poster: hasPic ? canvas : null });
    };
    el.addEventListener('click', (e) => { if (!e.target.closest('button')) large(); });
    el.addEventListener('keydown', (e) => { if (e.target === el && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); large(); } });
  }
  // Out of view: no stream. The first answer comes before anything is connected.
  const io = tile && 'IntersectionObserver' in window ? new IntersectionObserver((entries) => pause('away', !entries[entries.length - 1].isIntersecting), { threshold: 0.01 }) : null;

  function paintCard() {
    const [icon, tone, title, fallback] = CARDS[card.kind] || CARDS.error;
    cardIcon.innerHTML = ic(icon);
    cardIcon.className = `live-ci ${tone}`;
    // The reason the service gives may be the title again ("Disabled"): said once.
    const text = card.text || fallback;
    cardTitle.textContent = SHORT.find(([re]) => re.test(text))?.[1] || title;
    cardBox.dataset.tip = text;
    cardText.textContent = text.trim().replace(/\.$/, '').toLowerCase() === cardTitle.textContent.toLowerCase() ? '' : text;
    cardText.hidden = !cardText.textContent;
    cardButton.textContent = card.button || '';
    cardButton.hidden = !card.button;
    countdown();
  }

  function countdown() {
    const now = performance.now();
    if (card && phase === 'waiting') {
      const left = card.until ? Math.ceil((card.until - now) / 1000) : 0;
      cardWhen.textContent = !card.until ? '' : left > 0 ? `Trying again in ${left} s` : 'Checking…';
    } else cardWhen.textContent = '';
    if (phase === 'retry' || (phase === 'connecting' && !hasPic)) {
      const left = phase === 'retry' ? Math.ceil((retryAt - now) / 1000) : 0;
      waitLine.textContent = phase === 'retry' ? (left > 1 ? `No connection. Trying again in ${left} s` : 'Reconnecting…') : waitText || 'Connecting…';
    }
  }

  /** Shows what is the case. Everything on the element follows from the few values above. */
  function paint() {
    if (frozen) return;
    const shows = card && (phase === 'blocked' || phase === 'waiting' || phase === 'final' || (phase === 'paused' && !hasPic)) ? 'card'
      : hasPic ? 'pic' : phase === 'connecting' || phase === 'retry' ? 'wait' : 'none';
    el.dataset.phase = phase;
    el.dataset.shows = shows;
    if (shows === 'card') paintCard();
    const dim = shows === 'pic' && phase !== 'live' && !(seeded && (phase === 'connecting' || phase === 'idle')) ? (phase === 'paused' ? 'Paused' : phase === 'retry' || attempt ? 'Reconnecting…' : 'Connecting…')
      : shows === 'none' && phase === 'paused' ? 'Paused' : '';
    if (dim) veil.firstChild.textContent = dim;
    el.toggleAttribute('data-dim', !!dim);
    const on = shows === 'pic';
    const isRec = recording ?? row.recording;
    const isMot = motion ?? row.motion;
    rec.hidden = !(isRec && on);
    mot.hidden = !(isMot && on);
    jpeg.hidden = !(on && mode === 'jpeg');
    countdown();
  }

  // ---------- pictures

  function dropPending() {
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    if (pending) pending.close();
    pending = null;
  }

  function closeDecoder() {
    setup += 1; // a set-up that is still asking the browser is void
    configuring = false;
    queue = [];
    stats.fed(0);
    if (!cur) return;
    const d = cur;
    cur = null;
    decoders -= 1;
    try { if (d.dec.state !== 'closed') d.dec.close(); } catch { /* closed already */ }
  }

  /** Nothing that is still on its way may be shown: the decoder goes, the picture too if asked. */
  function cutPictures(forget) {
    flow += 1;
    busy = false;
    dropPending();
    closeDecoder();
    needKey = true;
    if (forget && hasPic) {
      hasPic = false;
      ctx.fillStyle = '#000';
      ctx.fillRect(0, 0, canvas.width, canvas.height);
    }
  }

  function present(image) {
    if (pending) { pending.close(); stats.dropped += 1; } // the newest picture wins
    pending = image;
    if (!raf) raf = requestAnimationFrame(draw);
  }

  function draw() {
    raf = 0;
    const image = pending;
    pending = null;
    if (!image) return;
    if (dead || !ws || phase === 'waiting' || mask === undefined) { image.close(); return; }
    const w = image.displayWidth || image.width;
    const ht = image.displayHeight || image.height;
    // A tile needs no more pixels than it has on the screen (or would have, where a part of it is shown larger).
    const dpr = window.devicePixelRatio || 1;
    const k = boxW && boxH ? Math.min(1, Math[fills ? 'max' : 'min']((boxW * dpr * times) / w, (boxH * dpr * times) / ht)) : 1;
    const cw = Math.max(2, Math.round(w * k));
    const ch = Math.max(2, Math.round(ht * k));
    if (canvas.width !== cw || canvas.height !== ch) { canvas.width = cw; canvas.height = ch; }
    try {
      ctx.drawImage(image, 0, 0, cw, ch);
      if (mask) paintMask(ctx, image, mask, lifted, cw, ch);
    } catch { /* a picture the canvas refuses is skipped */ }
    image.close();
    stats.drew(w, ht);
    // The shape is learned of the video of a sized connection only: 'full' and JPEG pictures come of the default stream (6.12).
    if (w !== picW || ht !== picH) { picW = w; picH = ht; if (mode === 'video') onSize?.(w, ht); }
    if (!shape && mode === 'video' && ask !== 'full') shape = w / ht;
    const now = performance.now();
    aliveAt = now;
    seeded = false;
    if (phase !== 'live' || !hasPic) {
      hasPic = true;
      phase = 'live';
      liveSince = now;
      card = null;
      say('picture', `${w}x${ht} ${mode}`);
      paint();
    }
  }

  function send(message) {
    try { if (ws && ws.readyState === 1) ws.send(JSON.stringify(message)); } catch { /* the close that follows is handled */ }
  }

  function askJpeg(why) {
    given = cfg?.codec || '';
    nextLook = performance.now() + LOOK_EVERY;
    closeDecoder();
    mode = 'asked';
    say('fallback', why);
    send({ type: 'mode', want: 'jpeg' });
  }

  /**
   * This view shows JPEG because this browser could not decode the video. Somebody may have set the
   * camera to another codec since, and the JPEG pictures do not tell: a short second connection
   * asks what the video is now. The pictures go on meanwhile.
   */
  function lookAgain() {
    nextLook = performance.now() + LOOK_EVERY;
    const mine = epoch;
    let socket;
    try { socket = new WebSocket(socketUrl(`live/${encodeURIComponent(cameraId)}?size=${ask}`)); } catch { return; }
    const done = () => { clearTimeout(timer); socket.onmessage = null; try { socket.close(); } catch { /* gone already */ } };
    const timer = setTimeout(done, 10_000);
    socket.binaryType = 'arraybuffer';
    socket.onmessage = async (e) => {
      if (mine !== epoch || dead) return done();
      let m = null;
      try { m = typeof e.data === 'string' ? JSON.parse(e.data) : null; } catch { /* not for us */ }
      if (m?.type !== 'config') return undefined;
      done();
      if (m.kind === 'jpeg' || m.codec === given || refused.has(m.codec) || !(await decodable(m)).length || mine !== epoch || dead || mode !== 'jpeg') return undefined;
      onlyJpeg = false;
      errors = [];
      say('video again', m.codec);
      return send({ type: 'mode', want: 'video' });
    };
  }

  function openDecoder() {
    const { config, prefixed } = ways[way];
    const d = { dec: null, config, prefixed };
    try {
      d.dec = new VideoDecoder({
        output: (frame) => { if (cur !== d) { frame.close(); return; } stats.fed(Math.max(0, stats.inside - 1)); present(frame); },
        error: (e) => { if (cur === d) decodeFailed(e); },
      });
      d.dec.configure(config);
    } catch (e) {
      try { d.dec?.close(); } catch { /* never opened */ }
      return decodeFailed(e);
    }
    cur = d;
    decoders += 1;
    say('decoder', `${config.codec}${prefixed ? ' with description' : ''}`);
    return undefined;
  }

  // The first failure tries once more (the other form of the stream, if there is one); the second
  // within ten seconds gives up on decoding in this view.
  function decodeFailed(e) {
    const now = performance.now();
    errors = errors.filter((t) => now - t < 10000);
    errors.push(now);
    say('decode-error', String(e?.message || e));
    report('decoder', `Live: ${String(e?.message || e)}`, { source: `camera ${cameraId}` });
    closeDecoder();
    needKey = true;
    if (errors.length >= 2 || !ways.length) {
      onlyJpeg = true;
      return askJpeg('the decoder failed twice');
    }
    way = (way + 1) % ways.length;
    return openDecoder();
  }

  function onConfig(m) {
    closeDecoder();
    stats.begin();
    cfg = m;
    needKey = true;
    if (m.kind === 'jpeg' || m.codec === 'jpeg') { mode = 'jpeg'; say('config', `jpeg #${m.generation}`); return paint(); }
    mode = 'video';
    say('config', `${m.codec} ${m.width}x${m.height} #${m.generation}`);
    if (onlyJpeg) return askJpeg(HAS_CODECS ? 'decoding failed before' : 'no WebCodecs');
    if (refused.has(m.codec)) return askJpeg('codec not supported');
    prepare(m);
    return undefined;
  }

  function prepare(m) {
    const mine = ++setup;
    const from = epoch;
    configuring = true;
    decodable(m).then((list) => {
      if (mine !== setup || from !== epoch || dead) return;
      configuring = false;
      if (!list.length) { refused.add(m.codec); queue = []; askJpeg('codec not supported'); return; }
      ways = list;
      way = 0;
      const held = queue;
      queue = [];
      openDecoder();
      for (const f of held) feed(f.data, f.key, f.time);
    });
  }

  function feed(data, key, time) {
    if (configuring) {
      // Kept from the newest key frame on, and never more than a few seconds.
      if (key) queue = [];
      else if (!queue.length) return;
      if (queue.length >= 150) { queue = []; return; }
      queue.push({ data, key, time });
      return;
    }
    if (!cur) return;
    if (needKey && !key) { stats.dropped += 1; return; }
    if (cur.dec.decodeQueueSize > QUEUE) {
      // The decoder is behind: nothing until the next key frame, and that one starts afresh.
      if (!key) { needKey = true; stats.dropped += 1; say('drop', `queue ${cur.dec.decodeQueueSize}`); return; }
      try { cur.dec.reset(); cur.dec.configure(cur.config); } catch (e) { decodeFailed(e); return; }
      stats.dropped += stats.inside; // what it had not given out yet is gone
      stats.fed(0);
    }
    needKey = false;
    try {
      cur.dec.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: time * 1000, data: cur.prefixed ? lengthPrefixed(data) : data }));
      stats.fed(stats.inside + 1);
    } catch (e) { decodeFailed(e); }
  }

  function image(data) {
    if (busy) { stats.dropped += 1; return; } // one at a time: the next one that comes when it is done is newer
    busy = true;
    const mine = flow;
    createImageBitmap(new Blob([data], { type: 'image/jpeg' })).then((bitmap) => {
      if (mine !== flow) { bitmap.close(); return; }
      busy = false;
      present(bitmap);
    }, () => { if (mine === flow) busy = false; });
  }

  function onBinary(buffer) {
    if (buffer.byteLength <= 16 || !cfg || phase === 'waiting') return;
    const dv = new DataView(buffer);
    if (dv.getUint32(4) !== cfg.generation) return; // of a stream that is over
    const kind = dv.getUint8(0);
    const data = new Uint8Array(buffer, 16);
    if (kind === 2) { if (mode === 'jpeg') { stats.came(data.length, null, 0); image(data); } return; }
    if (kind !== 1 || mode !== 'video') return;
    const key = (dv.getUint8(1) & 1) === 1;
    const time = dv.getUint32(8) * 4294967296 + dv.getUint32(12);
    stats.came(data.length, key, time);
    feed(data, key, time);
  }

  function onText(text) {
    let m = null;
    try { m = JSON.parse(text); } catch { return; }
    if (!m || typeof m !== 'object') return;
    if (m.type === 'config') return onConfig(m);
    if (m.type === 'status') { recording = m.recording ?? recording; motion = m.motion ?? motion; return paint(); }
    if (m.type === 'mask') {
      mask = m.mask || null;
      mayLift = !!m.may;
      if (!liftable(mask)) ended();
      if (wantLift && !lifted) send({ type: 'lift', on: true, again: true }); // a lift of before, carried on
      return tell();
    }
    if (m.type === 'lift') {
      if (!(m.on && wantLift)) ended();
      else if (!lifted) { lifted = true; if (!liftUntil) liftUntil = performance.now() + LIFT_FOR; }
      return tell(m.text || '');
    }
    if (m.type !== 'state') return undefined;
    const now = performance.now();
    say('state', m.state);
    if (m.state === 'connecting') {
      if (phase !== 'live') { phase = 'connecting'; waitText = m.text || ''; card = null; }
    } else if (m.state === 'live') {
      // Shown as live with the first picture. The stream may go on as it was configured before.
      connectAt = now;
      aliveAt = now;
      if (phase === 'waiting') {
        phase = 'connecting';
        waitText = '';
        card = null;
        if (cfg && cfg.kind !== 'jpeg' && mode === 'video' && !cur && !configuring) prepare(cfg);
      }
    } else if (WAITING.has(m.state)) {
      cutPictures(true);
      phase = 'waiting';
      card = { kind: m.state, text: m.text, until: m.retryIn > 0 ? now + m.retryIn * 1000 : 0 }; // it tries again by itself: no button
    } else {
      // masked, limit, error, and whatever a newer service may say: over for a minute, then asked again.
      close();
      cutPictures(true);
      phase = 'final';
      card = { kind: FINAL.has(m.state) ? m.state : 'error', text: m.text };
      tryLater();
    }
    return paint();
  }

  // ---------- the connection

  function close() {
    epoch += 1;
    retryAt = 0;
    if (!ws) return;
    const old = ws;
    ws = null;
    sockets -= 1;
    old.onopen = old.onmessage = old.onclose = old.onerror = null;
    try { old.close(); } catch { /* gone already */ }
  }

  function connect() {
    close();
    cutPictures(false);
    const mine = epoch;
    phase = 'connecting';
    card = null;
    waitText = '';
    cfg = null;
    mask = undefined;
    lifted = false;
    stats.begin();
    mode = 'video';
    recording = null;
    motion = null;
    connectAt = performance.now();
    let socket;
    if (auto) {
      if (el.clientWidth && el.clientHeight) { boxW = el.clientWidth; boxH = el.clientHeight; } // as it is now, not while it was hidden
      ask = need();
    }
    wantSince = 0;
    try {
      socket = new WebSocket(socketUrl(`live/${encodeURIComponent(cameraId)}?size=${ask}`));
    } catch {
      phase = 'final';
      card = { kind: 'error', text: 'This browser did not open the connection for the live view.' };
      tryLater();
      return paint();
    }
    ws = socket;
    sockets += 1;
    socket.binaryType = 'arraybuffer';
    say('connect', `try ${attempt + 1}`);
    socket.onopen = () => { if (mine === epoch && onlyJpeg) send({ type: 'mode', want: 'jpeg' }); };
    socket.onmessage = (e) => {
      if (mine !== epoch) return;
      if (typeof e.data === 'string') onText(e.data);
      else onBinary(e.data);
    };
    socket.onclose = (e) => {
      if (mine !== epoch) return;
      // 1006: the connection broke, nobody closed it.
      if (e.code === 1006) report('socket', 'Live: the connection broke', { source: `camera ${cameraId}, try ${attempt + 1}` });
      lost('closed');
    };
    return paint();
  }

  /** The connection went, or nothing came any more: again after a wait that grows. */
  function lost(why) {
    close();
    cutPictures(false);
    const delay = BACKOFF[Math.min(attempt, BACKOFF.length - 1)];
    attempt += 1;
    phase = 'retry';
    card = null;
    retryAt = performance.now() + spread(delay * 1000);
    say('lost', `${why}, again in ${delay} s`);
    paint();
  }

  /** Brings the connection in line with what is wanted: the one place that opens or closes it. */
  function sync() {
    if (!started || dead) return;
    const state = startingIds.has(cameraId) && row.state !== 'online' ? 'starting' : row.state;
    if (state === 'starting' || BLOCKED.has(state)) {
      if (phase !== 'blocked' || card?.kind !== state) say('blocked', state);
      close();
      cutPictures(true);
      phase = 'blocked';
      card = { kind: state, text: state === 'starting' ? '' : row.reason };
      return paint();
    }
    if (phase === 'blocked') { phase = 'idle'; card = null; }
    if (phase === 'final') return paint();
    if (pauses.size) {
      if (phase !== 'paused') {
        say('paused', [...pauses].join(' '));
        close();
        cutPictures(false);
        phase = 'paused';
      }
      return paint();
    }
    if (!ws && !retryAt) return connect();
    return paint();
  }

  function pause(why, on) {
    if (on === pauses.has(why)) return;
    if (on) pauses.add(why);
    else pauses.delete(why);
    if (!pauses.size && phase === 'paused') phase = 'idle';
    sync();
  }

  // What is over is asked again by itself, a minute later: nobody has to press for it.
  let againTimer = 0;
  const tryLater = () => { clearTimeout(againTimer); againTimer = setTimeout(() => { if (!dead && phase === 'final') retry(); }, 60_000); };
  function retry() {
    if (dead || !started) return;
    say('retry');
    attempt = 0;
    errors = [];
    onlyJpeg = !HAS_CODECS;
    if (phase === 'final' || phase === 'waiting' || phase === 'retry') { close(); phase = 'idle'; card = null; }
    sync();
  }

  function tick() {
    if (dead) return;
    const now = performance.now();
    // Taken off the page (or never put on it): nothing of it may stay.
    if (el.isConnected) onPage = true;
    else if (onPage || now - born > 5000) { say('left'); destroy(); return; }
    if (retryAt && now >= retryAt && !pauses.size) { retryAt = 0; sync(); return; }
    if (ws && phase === 'live' && now - aliveAt > STALL) return lost('no picture for 5 s');
    if (ws && phase === 'connecting' && now - connectAt > PATIENCE) return lost('nothing came');
    if (phase === 'live' && attempt && now - liveSince > HEALTHY) attempt = 0;
    if (given && HAS_CODECS && phase === 'live' && mode === 'jpeg' && now >= nextLook) lookAgain();
    if (liftUntil && now >= liftUntil) lift(false);
    boxW = el.clientWidth;
    boxH = el.clientHeight;
    if (auto && ws && phase === 'live' && !sameStep(need(), ask)) {
      if (!wantSince) wantSince = now;
      else if (now - wantSince > RESTS) { say('resize', need()); connect(); seeded = hasPic; return undefined; } // the picture stays, without a veil, until the new one comes
    } else wantSince = 0;
    if (phase === 'waiting' || phase === 'retry') countdown();
    return undefined;
  }

  /** What this tile asks for now: its element, the picture's shape (16:9 before the first), zoomed or stretched. */
  const need = () => (times > 1 ? sharpest(shape || 16 / 9) : streamFor([[boxW, boxH]], shape || 16 / 9, fills));

  function start() {
    if (dead || started) return;
    started = true;
    born = performance.now();
    boxW = el.clientWidth;
    boxH = el.clientHeight;
    watch(view);
    if (document.hidden) pauses.add('hidden');
    // A tile waits for the first word on whether it is in view; one that cannot be connected to needs no observer.
    if (io) { pauses.add('away'); io.observe(el); }
    say('start');
    sync();
  }

  function stop() {
    if (!started) return;
    started = false;
    io?.disconnect();
    pauses.clear();
    close();
    cutPictures(false);
    unwatch(view);
    phase = 'idle';
    card = null;
    say('stop');
    if (!dead) paint();
  }

  /** Ends the stream but leaves the last picture as it is, for the moment a dialog needs to fade away. */
  function freeze() {
    if (dead || frozen) return;
    frozen = true;
    close();
    cutPictures(false);
    unwatch(view);
  }

  function destroy() {
    if (dead) return;
    stop();
    dead = true;
    canvas.width = canvas.height = 2; // gives the picture's memory back at once
    say('destroy');
  }

  function setState(next) {
    if (dead || !next) return;
    const before = row.state;
    row = next;
    if (next.name && next.name !== label.textContent) label.textContent = wait.dataset.name = cardBox.firstChild.dataset.name = next.name;
    if (next.state !== before && phase === 'final' && !BLOCKED.has(next.state)) { phase = 'idle'; card = null; } // it changed: worth a new try
    if (started) sync();
  }

  /** Lifts the liftable areas of the mask once the service says so, or paints them again at once. */
  function lift(on) {
    if (on && !liftable(mask)) return; // the service decides: an own right, or a lift another user approved
    wantLift = !!on;
    if (!on) { const was = lifted; ended(); send({ type: 'lift', on: false }); if (was) tell(); return; }
    send({ type: 'lift', on: true });
  }

  /** A lift is over: the mask is painted again at once, also over a picture that stands. */
  function ended() {
    const was = lifted;
    lifted = wantLift = false;
    liftUntil = 0;
    if (was && hasPic) coverAgain(canvas, ctx, mask);
  }

  const view = {
    el, start, stop, destroy, freeze, setState, retry, tick, pause, stats, lift,
    get privacy() { return { mask: mask || null, may: mayLift, lifted }; },
    get liftUntil() { return liftUntil; },
    // In steps, so that the canvas does not change its size with every turn of the wheel.
    sharpen(z, filled = false) { times = 2 ** Math.ceil(Math.log2(Math.max(1, z))); fills = filled; },
    hold: (on) => pause('held', !!on),
    again: (id) => { if (id === cameraId && started && !dead) sync(); },
    get phase() { return phase; },
    get info() { return { phase, mode, attempt, dropped: stats.dropped, picture: hasPic, recording: !!(recording ?? row.recording), motion: !!(motion ?? row.motion), socket: !!ws, decoder: !!cur, config: cfg }; },
  };
  paint();
  return view;
}

/** A further place of a camera that is shown already: the same pictures, decoded once and drawn again. `source()` is the
 *  element of the first (a live view, or a cell of the Archive). Answers { el, destroy }. */
export function mirrorView(name, source) {
  const canvas = h('canvas', { class: 'live-pic', width: '16', height: '9' });
  const said = h('div', { class: 'arc-note', dataset: { name } });
  const el = h('div', { class: 'live', dataset: { shows: 'none' } }, canvas, said, h('span', { class: 'live-name' }, name));
  const ctx = canvas.getContext('2d');
  let frame = 0;
  let n = 0;
  const tick = () => {
    frame = requestAnimationFrame(tick);
    if (++n % 2) return; // every other frame is as often as a camera sends
    const src = source();
    const from = src?.querySelector('canvas');
    const pic = !!from && src.dataset.shows === 'pic' && from.width > 16;
    if (pic) {
      if (canvas.width !== from.width || canvas.height !== from.height) { canvas.width = from.width; canvas.height = from.height; }
      try { ctx.drawImage(from, 0, 0); } catch { /* a picture that is being changed is skipped */ }
    }
    if (pic !== (el.dataset.shows === 'pic') || n % 60 === 0) {
      el.dataset.shows = pic ? 'pic' : 'none';
      const text = pic || !src ? '' : src.dataset.shows === 'card' ? src.querySelector('.live-card strong')?.textContent || '' : src.dataset.shows === 'wait' ? 'Connecting…' : src.querySelector('.arc-note')?.textContent || '';
      if (said.textContent !== text) said.textContent = text;
      said.hidden = pic;
    }
  };
  tick();
  return { el, destroy() { cancelAnimationFrame(frame); canvas.width = canvas.height = 2; } };
}

// ---------- the camera large

const STATE = { online: ['done', 'Online', 'on'], offline: ['error', 'Offline', 'bad'], unlicensed: ['warn', 'Not licensed', 'warn'], disabled: ['minuscircle', 'Disabled', 'off'] };
/** How a camera is, with its icon and word; what is being started turns until its recording server runs it. */
export const stateWord = (row) => (asShown(row).state === 'starting' ? h('span', { class: 'said' }, icon('spinner', 'spin'), 'Starting…') : said(...(STATE[row.state] || ['infofill', 'Not known yet', 'off'])));

/** "1920 × 1080 · H264 · 30 fps · 6.2 Mbit/s", as far as it is known. */
export function figures(row) {
  return [row.width && row.height ? `${row.width} × ${row.height}` : null, row.codec || null, row.fps ? `${Math.round(row.fps * 10) / 10} fps` : null, row.bytesPerSecond ? bitrate(row.bytesPerSecond) : null].filter(Boolean).join(' · ');
}

let shut = null;

/**
 * A grid of live tiles that follows its rows, `tiles` (camera id: its view) being what it shows: a camera that stays
 * keeps its picture and is only told its new state. The grid goes `into` its place when it is not on the page.
 */
export function liveTiles({ tiles, grid, rows, columns, into, open = true }) {
  const ids = new Set(rows.map((r) => r.id));
  for (const [key, v] of tiles) if (!ids.has(key)) { v.destroy(); tiles.delete(key); }
  const fresh = [];
  let same = grid.children.length === rows.length;
  rows.forEach((r, i) => {
    let v = tiles.get(r.id);
    if (v) v.setState(r);
    else {
      v = liveView({ cameraId: r.id, name: r.name, size: 'tile', state: r, open: typeof open === 'function' ? () => open(r) : open });
      tiles.set(r.id, v);
      fresh.push(v);
    }
    if (grid.children[i] !== v.el) same = false;
  });
  grid.style.setProperty('--n', String(columns));
  if (!same) grid.replaceChildren(...rows.map((r) => tiles.get(r.id).el));
  if (!grid.isConnected) fill(into, grid);
  for (const v of fresh) v.start();
}

/** Opens a camera large, over the page. `row` is its status row; it is read again every 5 s while this is open. */
export function openLive(row, { onClose = null, log = null, poster = null } = {}) {
  shut?.();
  let live = true;
  let timer = null;
  const view = liveView({ cameraId: row.id, name: row.name, size: 'full', state: row, log, poster });
  const tabOf = (glyph, text, tip, mode = '') => h('button', { class: 'live-go', type: 'button', 'data-tip': tip, onclick: () => { const id = row.id; shut?.(); openViewing(`cam/${id}${mode}`); } }, icon(glyph), text);
  const toViewing = h('div', { class: 'live-gos' },
    tabOf('history', 'Open as archive tab', 'The recordings of this camera with the timeline', '/archive'),
    tabOf('cctv', 'Open as live tab', 'Snapshots, PTZ and views of this camera'));
  const d = h('ak-dialog', { label: row.name || 'Camera', class: 'live-dialog' }, h('div', { class: 'live-large' }, view.el, toViewing));
  const done = () => {
    if (!live) return;
    live = false;
    shut = null;
    clearTimeout(timer);
    view.freeze();
    onClose?.();
    setTimeout(() => { view.destroy(); d.remove(); }, 400);
  };
  const again = () => {
    timer = setTimeout(async () => {
      try {
        const r = await get(`status/devices/${encodeURIComponent(row.id)}`);
        if (!live) return;
        row = r;
        view.setState(r);
        d.setAttribute('label', r.name || row.name);
      } catch (e) { if (e.status === 401) return d.close(); }
      if (live && d.isConnected) again();
      return undefined;
    }, 5000);
  };
  d.addEventListener('close', (e) => { if (e.target === d) done(); });
  shut = () => { d.close(); done(); };
  document.body.append(d);
  d.open();
  view.start();
  again();
  return { close: () => shut?.(), view };
}
