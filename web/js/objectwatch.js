// Object watch (AGENTS.md 4.5.5): the model of Object Tools looks at the live picture of a camera and says when it sees one of
// the chosen kinds: in an area (an alert), across a line (counted in and out), or how many are in an
// area. What is watched is drawn on the picture of a live cell. The watches are this user's in this browser: they are kept in
// its storage, run from the sign-in to the sign-out whatever page is shown, and in one tab only (a lock). The work is that of a
// worker of their own (objects-worker.js), which lives while a watch runs; here are the list, the alerts with their toast, the
// round button of the corner with its card, and what a live cell has of it. Nothing of it is sent to Milestone.
//
//   startWatches() / stopWatches()     after the sign-in, at sign-out
//   watchButton()                      the button for the corner, hidden while there is no watch
//   watchCell(cell, tool)              the tool of a live cell: its bar, the drawing, the card, boxes and chip:
//                                      { button, drawing, destroy() }
//   startWatch(id) / stopWatch(id) / removeWatch(id) / resetWatch(id) / watchesOf(camera) / onWatch(fn)
//   shown(camera, on) / onSeen(camera, fn)     a cell's picture is in sight; what the model saw at its last look
//   alerts() / onAlert(fn)             the last hits, newest first
import { h, fill, svg, ic, toast, plural, keep, kept, spread } from './util.js';
import { report } from './api.js';
import { confirmDialog } from './ui.js';
import { view } from './nav.js';
import { openPopup } from '../kit/kit.js';
import { S, onReset, sameId } from './state.js';
import { client } from './client.js';
import { chime } from './chime.js';
import { cleared, drawBox } from './metaboxes.js';
import { cutMask } from './privacy.js';
import { trails, glide, restarts, fitModel } from './detect.js';
import { SEARCH, objectsWorker, objectTools, onObjectTools, modelWord, kindName, chosenKinds, keepKinds, kindSelect, sureSlider, popWithKinds, pictureIn, placeIn, pointDrawing } from './objectsearch.js';
import { sv, areaNode, draftNode } from './mapareas.js';
import { AREA_COLOURS } from './mapmath.js';
import { mi } from './mapicons.js';

/** An eye in outline: the filled one of a cell's tools lifts a privacy mask (Material Design Icons "eye-outline"). */
const EYE = svg('M12,9A3,3 0 0,1 15,12A3,3 0 0,1 12,15A3,3 0 0,1 9,12A3,3 0 0,1 12,9M12,4.5C17,4.5 21.27,7.61 23,12C21.27,16.39 17,19.5 12,19.5C7,19.5 2.73,16.39 1,12C2.73,7.61 7,4.5 12,4.5M3.18,12C4.83,15.36 8.24,17.5 12,17.5C15.76,17.5 19.17,15.36 20.82,12C19.17,8.64 15.76,6.5 12,6.5C8.24,6.5 4.83,8.64 3.18,12Z');
const AT_MOST = 8; // watches that run at once
const KEPT = 20; // things kept, running or not
const CORNERS = 16; // of an area of a watch
const NAME = 60;
// How often the model looks, a second: the speed of a watch. An area is mostly well served by Low; what counts movement
// (a line) follows an object better with more looks. One look serves all watches of a camera, at the highest of their speeds.
const SPEEDS = { low: 1, mid: 5, high: 10 };
const SPEED_WORDS = { low: 'Low · 1 a second', mid: 'Middle · 5 a second', high: 'High · 10 a second' };
/** The choice of a speed, as a row of a setting has it. A line has no Low: an object is lost between two looks a second apart. */
const speedSelect = (value, changed, line = false) => {
  const el = h('ak-select', { class: 'cam-in', value, label: 'Speed' }, Object.entries(SPEED_WORDS).filter(([key]) => !line || key !== 'low').map(([key, text]) => h('option', { value: key }, text)));
  el.addEventListener('change', () => { if (SPEEDS[el.value]) changed(el.value); });
  return el;
};
const COUNTS_EVERY = 5000; // ms: how often counters are written
const FLASH = 1200; // ms an area or line flashes at a hit
const ALERTS = 200;
const GATHER = 800; // ms: hits this close together are one toast
const SILENT = 3000; // ms without the worker's state while the page is hidden: the watches pause
const MARKED = [undefined, AREA_COLOURS[0], '#ffc233']; // the colour of a box by its mark: none, in an area, counted by a line a moment ago
const BOXES_HOLD = 1500; // ms a look's boxes stay without a newer one
const INTERRUPTED = 'The watch was interrupted.';
const OFF = 'Object Tools are switched off.';
const REPLACED = 'The model was replaced. Choose what to look for again.';
// Watches that ended without the user's doing are started again this long after, one wait after the other.
const AGAIN = [5_000, 30_000, 120_000, 600_000];
const STEADY = 120_000; // ms a worker has run well before the waits begin anew
const ELSEWHERE = 'The watches run in another window.';
/** Our own drawings in the size of the map icons; only these go in as markup. */
const own = (paths) => h('span', { class: 'mic', prop: { innerHTML: `<svg class="mi" viewBox="0 0 16 16" aria-hidden="true">${paths}</svg>` } });
const LINE_ICON = '<path d="M3 13 13 3"/><circle cx="3" cy="13" r="1.4"/><circle cx="13" cy="3" r="1.4"/>';
const BIN_ICON = '<path d="M2.5 4.5h11M6.2 4.5V2.8h3.6v1.7M4 4.5l.7 8.7h6.6l.7-8.7M6.7 7v4M9.3 7v4"/>';
const RESET_ICON = '<path d="M3.6 6.2A5 5 0 1 1 3 8.6"/><path d="M3.2 2.6v3.8H7"/>';
// A box as the model draws it round a find: its four corners, with what it holds.
const BOXES_ICON = '<path d="M2.5 5.5v-3h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3"/><rect x="6" y="6" width="4" height="4" rx=".8"/>';
// The whole picture looked through: its corners and the line of a scan.
const SEE_ICON = '<path d="M2.5 5V2.5H5M11 2.5h2.5V5M13.5 11v2.5H11M5 13.5H2.5V11M1.5 8h13"/>';

let active = false; // somebody is signed in
let generation = 0; // raised at every start and stop: an answer of before writes nothing
// The things of every camera: { id, camera, cameraName, name, use: 'alert'|'count'|'line', area, line, atLeast, kinds, sure, speed,
// running, counts: { in, out, most }, gen } as they are kept, and of this page alone { alerts, last, ended, now, flash }.
let things = [];
let boxesOn = true; // whether boxes of what the model sees are drawn
// "Show detections": { camera, cameraName } of the one camera whose whole picture the model looks at only to show what it finds,
// to try a model before anything is drawn. Never kept: it ends when it is switched off, with "Stop all", at sign-out and at a reload.
let seen = null;
let seenSpeed = 'mid'; // of "Show detections", as last chosen
const SEE = 'see'; // its id for the worker, which no kept thing can have
let storeKey = '';
let holder = false; // this tab runs the watches
let release = null; // lets the lock go
let waiting = null; // the AbortController of the wait for the lock
let saveTimer = 0;
let info = null; // the answer of `viewing/objecttools` the worker's model is of
let worker = null;
let total = null; // the worker's numbers of all watches together
let engine = '';
let heard = 0; // when the worker last said how the watches are
let paused = false;
let ticker = null;
const again = restarts(AGAIN);
let againTimer = 0;
let madeAt = 0; // when the worker was made
let list = []; // the alerts, newest first
let gathered = []; // hits that wait for their toast
let gather = null;
let sure = 50; // as last chosen for a watch
const listeners = new Set(); // told on any change of the watches
const alertListeners = new Set();
const seers = new Set(); // { camera, fn }
const sight = new Map(); // camera → cells that have its picture in sight
const toasts = new Set();
const cards = new Set(); // the open cards, closed at sign-out
let endDrawing = null; // one drawing at a time, of whichever cell

const live = (w) => w.running && !w.ended;
const rows = () => things.filter((w) => w.running || w.ended); // what the corner's card lists
const byId = (id) => things.find((w) => w.id === id);
const tell = () => { for (const fn of [...listeners]) fn(); };

export function onWatch(fn) { listeners.add(fn); return () => listeners.delete(fn); }
export function onAlert(fn) { alertListeners.add(fn); return () => alertListeners.delete(fn); }
export const alerts = () => list;
export const watchesOf = (camera) => things.filter((w) => sameId(w.camera, camera));
export function onSeen(camera, fn) {
  const one = { camera, fn };
  seers.add(one);
  return () => seers.delete(one);
}

export function startWatches() {
  if (active) return;
  active = true;
  generation++;
  const user = String(S.user || '').toLowerCase();
  storeKey = `oxc.watch.${user}`;
  const stored = read();
  things = stored.things;
  boxesOn = stored.boxes;
  addEventListener('storage', onStorage);
  addEventListener('pagehide', flush);
  claim(`oxc.watch.${user}`);
  resume();
  tell();
}

export function stopWatches() {
  flush();
  active = false;
  generation++;
  removeEventListener('storage', onStorage);
  removeEventListener('pagehide', flush);
  waiting?.abort();
  waiting = null;
  release?.();
  release = null;
  holder = false;
  drop();
  forgetRetry();
  things = [];
  seen = null;
  list = [];
  gathered = [];
  clearTimeout(gather);
  gather = null;
  for (const leave of toasts) leave();
  toasts.clear();
  for (const close of [...cards]) close();
  info = null;
  sure = 50;
  seenSpeed = 'mid';
  tell();
  listeners.clear();
  alertListeners.clear();
  seers.clear();
  sight.clear();
}
onReset(stopWatches);

// The settings page changed Object Tools: switched off stops the watches, another model is given to the worker.
onObjectTools(() => {
  if (!active) return;
  const turn = generation;
  objectTools().then((now) => {
    if (turn !== generation) return;
    info = now;
    for (const w of things) if (w.running) check(w, now);
    if (!now.on) { seen = null; later(); }
    save();
    send();
    tell();
  }, () => { /* the watches go on with the model they have */ });
});

// ---------- what is kept

const fraction = (v) => typeof v === 'number' && v >= 0 && v <= 1;
const point = (p) => Array.isArray(p) && p.length === 2 && p.every(fraction);
const whole = (v) => (Number.isInteger(v) && v >= 0 ? v : 0);

/** One thing of the storage, or null: everything in it is checked, the storage is not ours to trust. */
function thing(v) {
  if (!v || typeof v !== 'object' || typeof v.id !== 'string' || !/^w[0-9a-z]{1,30}$/.test(v.id)) return null;
  if (typeof v.camera !== 'string' || !v.camera || v.camera.length > 64 || !['alert', 'count', 'line'].includes(v.use)) return null;
  const line = v.use === 'line';
  if (line && !(Array.isArray(v.line) && v.line.length === 2 && v.line.every(point))) return null;
  // Something is always drawn: a thing without a line has an area.
  if (!line && !(Array.isArray(v.area) && v.area.length >= 3 && v.area.length <= CORNERS && v.area.every(point))) return null;
  const counts = v.counts || {};
  return {
    id: v.id, camera: v.camera, cameraName: String(v.cameraName ?? '').slice(0, 200), name: String(v.name ?? '').slice(0, NAME), use: v.use,
    area: line ? null : v.area.map((p) => [p[0], p[1]]), line: line ? v.line.map((p) => [p[0], p[1]]) : null,
    atLeast: v.use === 'count' && Number.isInteger(v.atLeast) && v.atLeast >= 1 && v.atLeast <= 99 ? v.atLeast : null,
    kinds: Array.isArray(v.kinds) ? [...new Set(v.kinds.filter((i) => Number.isInteger(i) && i >= 0 && i < 1000))] : [],
    sure: typeof v.sure === 'number' && v.sure >= 0.1 && v.sure <= 0.95 ? v.sure : 0.5,
    speed: Object.hasOwn(SPEEDS, v.speed) && !(line && v.speed === 'low') ? v.speed : line ? 'mid' : 'low',
    running: v.running === true, counts: { in: whole(counts.in), out: whole(counts.out), most: whole(counts.most) }, gen: whole(v.gen),
    alerts: 0, last: null, ended: '', now: null, flash: 0,
  };
}

function read() {
  let value = null;
  try { value = JSON.parse(kept(storeKey, 'null')); } catch { /* not ours */ }
  const seen = new Set();
  const all = (Array.isArray(value?.things) ? value.things : []).slice(0, KEPT).map(thing).filter((w) => w && !seen.has(w.id) && seen.add(w.id));
  return { boxes: value?.boxes !== false, things: all };
}

function save() {
  clearTimeout(saveTimer);
  saveTimer = 0;
  if (!active) return;
  write(things, boxesOn);
}
function write(list, boxes) {
  const stored = list.map(({ id, camera, cameraName, name, use, area, line, atLeast, kinds, sure: least, speed, running, counts, gen }) => ({ id, camera, cameraName, name, use, area, line, atLeast, kinds, sure: least, speed, running, counts, gen }));
  keep(storeKey, stored.length || !boxes ? JSON.stringify({ boxes, things: stored }) : null);
}
/**
 * Only the counters, into what is stored now: another tab may have drawn or changed a thing since this one last read,
 * and the whole list of this tab written over it would take that away.
 */
function saveCounts() {
  clearTimeout(saveTimer);
  saveTimer = 0;
  if (!active) return;
  const stored = read();
  for (const s of stored.things) {
    const w = byId(s.id);
    if (w && w.gen === s.gen) s.counts = w.counts;
  }
  if (stored.things.length) write(stored.things, stored.boxes);
}
/** Counters change at every look: written at most every few seconds. */
const saveSoon = () => { saveTimer ||= setTimeout(saveCounts, COUNTS_EVERY); };
function flush() { if (saveTimer) saveCounts(); }

/** Another tab wrote: its things, names, shapes and switches hold here too; counters are those of the tab that runs them. */
function sync() {
  const stored = read();
  boxesOn = stored.boxes;
  things = stored.things.map((s) => {
    const w = byId(s.id);
    if (!w) return s;
    const reset = s.gen !== w.gen;
    if (w.running !== s.running) w.ended = '';
    const { alerts: had, last, ended, now, flash, counts } = w;
    Object.assign(w, s, { alerts: reset ? 0 : had, last: reset ? null : last, ended, now: s.running ? now : null, flash, counts: holder && !reset ? counts : s.counts });
    if (reset) worker?.postMessage({ type: 'reset', id: w.id });
    return w;
  });
}

function onStorage(e) {
  if (e.key !== storeKey) return;
  sync();
  resume();
  tell();
}

/** One tab runs the watches: it holds a lock; another waits for it and takes over when that one closes. */
function claim(name) {
  if (!navigator.locks) { holder = true; return; }
  const turn = generation;
  const hold = () => new Promise((done) => { release = done; });
  // The other tab's counters are read before this one counts as the holder, whose own would else stand.
  const take = () => { sync(); holder = true; resume(); tell(); };
  navigator.locks.request(name, { ifAvailable: true }, (lock) => {
    if (turn !== generation) return undefined;
    if (lock) { const held = hold(); take(); return held; }
    waiting = new AbortController();
    navigator.locks.request(name, { signal: waiting.signal }, () => {
      if (turn !== generation) return undefined;
      const held = hold();
      take();
      return held;
    }).catch(() => { /* given up at sign-out */ });
    tell();
    return undefined;
  }).catch((e) => {
    if (turn !== generation) return;
    report('warn', `Object watch: the lock could not be asked for: ${e.message}`);
    take();
  });
}

const check = (w, now) => fitModel(w, now, OFF, REPLACED);

/** Tries the running watches again after a while: a few times, with growing waits. */
function later() {
  if (againTimer || !things.some((w) => w.running)) return;
  const wait = again.next();
  if (wait === null) return;
  const turn = generation;
  againTimer = setTimeout(() => {
    againTimer = 0;
    if (turn !== generation) return;
    for (const w of things) if (w.running) w.ended = '';
    resume();
    tell();
  }, spread(wait));
}

/** The user took a hand: nothing waits to be tried, and the waits begin anew. */
function forgetRetry() {
  clearTimeout(againTimer);
  againTimer = 0;
  again.reset();
}

/** The watches that shall run are given to the worker, after the model was asked for. */
function resume() {
  if (!things.some((w) => w.running)) { send(); return; }
  const turn = generation;
  // Asked anew before a worker is made: the model may have been replaced since this tab last asked, and the worker
  // would read the new file as the old kind of model.
  objectTools(holder && !worker).then((now) => {
    if (turn !== generation) return;
    info = now;
    for (const w of things) if (w.running) check(w, now);
    for (const w of things.filter(live).slice(AT_MOST)) Object.assign(w, { running: false, ended: `At most ${AT_MOST} watches run at once.`, now: null });
    if (things.some((w) => !w.running && w.ended)) save();
    send();
    if (!now.on) later();
    tell();
  }, (e) => {
    if (turn !== generation) return;
    drop(); // one that still runs would watch behind rows that say "Stopped"
    seen = null;
    for (const w of things) if (w.running) w.ended = e.message;
    later();
    tell();
  });
}

// ---------- the worker

/** The whole list of the watches that run goes to the worker; without one the worker goes. */
function send() {
  const all = holder ? things.filter(live) : [];
  // First in the list: it is the one that must not be the one too many.
  const see = holder && seen ? [{ id: SEE, camera: seen.camera, kinds: [], sure: sure / 100, rate: SPEEDS[seenSpeed], use: 'see', area: null, line: null, atLeast: null, counts: { in: 0, out: 0, most: 0 } }] : [];
  if ((!all.length && !see.length) || !info) { drop(); return; }
  if (!worker && !make()) return;
  worker.postMessage({
    type: 'watch', model: modelWord(info),
    watches: see.concat(all.map(({ id, camera, kinds, sure: least, speed, use, area, line, atLeast, counts }) => ({ id, camera, kinds, sure: least, rate: SPEEDS[speed], use, area, line, atLeast, counts }))),
  });
  sayShown();
}

function make() {
  let mine;
  try { mine = objectsWorker(); } catch (e) {
    report('error', `Object watch: ${e.message}`);
    end('This browser cannot run Object watch.');
    return false;
  }
  worker = mine;
  heard = madeAt = performance.now();
  mine.onmessage = (e) => { if (worker === mine) take(e.data || {}); };
  mine.onerror = (e) => {
    e.preventDefault();
    if (worker !== mine) return;
    report('error', `Object watch: the worker failed: ${e.message || ''}`);
    end(INTERRUPTED);
    later();
  };
  ticker = setInterval(() => {
    const now = document.visibilityState === 'hidden' && performance.now() - heard > SILENT;
    if (now !== paused) { paused = now; tell(); }
  }, 1000);
  return true;
}

function drop() {
  worker?.terminate();
  worker = null;
  clearInterval(ticker);
  ticker = null;
  total = null;
  engine = '';
  paused = false;
}

/** Everything stopped: every watch keeps its row and says why, until it is stopped or started again (or the page reloaded). */
function end(text) {
  drop();
  seen = null;
  for (const w of things.filter(live)) { w.ended = text; w.now = null; }
  tell();
}

function take(m) {
  if (m.type === 'seen') {
    for (const one of seers) if (sameId(one.camera, m.camera)) one.fn(m);
    return;
  }
  if (m.type === 'hit') { hit(m); return; }
  if (m.type === 'end') { end(m.text || INTERRUPTED); later(); return; }
  if (m.type === 'watching') engine = m.engine;
  else if (m.type === 'states') {
    heard = performance.now();
    paused = false;
    total = m.total || null;
    if (heard - madeAt > STEADY && (m.watches || []).some((s) => s.state === 'running' || s.state === 'slow')) again.reset();
    for (const s of m.watches || []) {
      const w = byId(s.id);
      if (!w || !live(w)) continue;
      w.now = s;
      const counts = { in: whole(s.in), out: whole(s.out), most: whole(s.most) };
      if (counts.in !== w.counts.in || counts.out !== w.counts.out || counts.most !== w.counts.most) { w.counts = counts; saveSoon(); }
    }
  } else return;
  tell();
}

// ---------- the watches

/** Starts the watch of a kept thing; answers whether it runs, else with a toast why not. */
export async function startWatch(id) {
  if (!active) return false;
  const turn = generation;
  let now;
  try { now = await objectTools(true); } catch (e) {
    if (turn === generation) toast(e.message, { kind: 'bad' });
    return false;
  }
  const w = turn === generation ? byId(id) : null;
  if (!w) return false;
  if (live(w)) return true;
  if (!now.on) { toast(OFF, { kind: 'warn' }); return false; }
  if (w.kinds.some((i) => i >= now.kinds)) { toast(REPLACED, { kind: 'warn' }); return false; }
  if (things.filter(live).length >= AT_MOST) { toast(`At most ${AT_MOST} watches run at once. Stop one first.`, { kind: 'warn' }); return false; }
  info = now;
  again.reset();
  Object.assign(w, { running: true, ended: '', now: null });
  save();
  send();
  tell();
  return true;
}

/** Stops a watch; what is drawn stays with its camera. */
export function stopWatch(id) {
  const w = byId(id);
  if (!w) return;
  Object.assign(w, { running: false, ended: '', now: null });
  save();
  send();
  tell();
}

export function removeWatch(id) {
  if (!byId(id)) return;
  things = things.filter((w) => w.id !== id);
  save();
  send();
  tell();
}

function stopAll() {
  forgetRetry();
  seen = null;
  for (const w of things) Object.assign(w, { running: false, ended: '', now: null });
  save();
  drop();
  tell();
}

export function resetWatch(id) {
  const w = byId(id);
  if (!w) return;
  Object.assign(w, { alerts: 0, last: null, counts: { in: 0, out: 0, most: 0 }, gen: (w.gen + 1) % 1e9 });
  if (w.now) Object.assign(w.now, { in: 0, out: 0, most: 0 });
  worker?.postMessage({ type: 'reset', id });
  save();
  tell();
}

/**
 * "Show detections" of a camera, or of none: the model looks at its whole picture and the cell draws what it finds. It
 * costs what a watch costs, so a dialog says so before it starts, and the round button stays while it runs.
 */
async function showDetections(camera, cameraName) {
  if (!active) return;
  if (!camera) { seen = null; send(); tell(); return; }
  const turn = generation;
  let now;
  try { now = await objectTools(true); } catch (e) {
    if (turn === generation) toast(e.message, { kind: 'bad' });
    return;
  }
  if (turn !== generation) return;
  if (!now.on) { toast(OFF, { kind: 'warn' }); return; }
  if (!holder) { toast(ELSEWHERE, { kind: 'warn' }); return; }
  if (things.filter(live).length >= AT_MOST) { toast(`At most ${AT_MOST} watches run at once. Stop one first.`, { kind: 'warn' }); return; }
  const yes = await confirmDialog(`The model looks at the whole picture of ${cameraName} all the time and shows what it finds. That costs what a watch costs. Do not forget to switch it off when you are done.`, { title: 'Show detections?', ok: 'Show detections' });
  if (!yes || turn !== generation || !holder) return;
  info = now;
  seen = { camera: String(camera), cameraName };
  send();
  tell();
}

/** A change of a thing: a running watch takes it at once, with the whole list. */
function change(w, patch) {
  Object.assign(w, patch);
  save();
  send();
  tell();
}

/** Puts a new thing on a camera; null with a toast when no more are kept. */
function add(camera, cameraName, shape) {
  if (things.length >= KEPT) { toast(`At most ${KEPT} drawn things are kept. Remove one first.`, { kind: 'warn' }); return null; }
  const count = info?.kinds || 80;
  const wanted = chosenKinds(count);
  const kinds = !wanted.size ? [0] : wanted.size === count ? [] : [...wanted].sort((a, b) => a - b);
  const w = thing({
    id: `w${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, camera: String(camera), cameraName,
    use: shape.line ? 'line' : 'alert', area: shape.area || null, line: shape.line || null, kinds, sure: sure / 100, running: false,
  });
  if (!w) return null;
  w.name = freeName(w);
  things = [...things, w];
  save();
  tell();
  return w;
}

const shapeWord = (w) => (w.use === 'line' ? 'Line' : 'Area');
function freeName(w) {
  const base = shapeWord(w);
  const used = new Set(watchesOf(w.camera).filter((x) => x !== w).map((x) => x.name));
  let n = 1;
  while (used.has(`${base} ${n}`)) n++;
  return `${base} ${n}`;
}
const nameOf = (w) => w.name.trim() || shapeWord(w);

// ---------- in sight

function sayShown() {
  worker?.postMessage({ type: 'show', cameras: [...sight.keys()] });
}

/** A cell says that a picture of a camera is in sight, or no longer: of these cameras the worker says what it sees. */
export function shown(camera, on) {
  const key = String(camera);
  const n = (sight.get(key) || 0) + (on ? 1 : -1);
  if (n > 0) sight.set(key, n); else sight.delete(key);
  if (on ? n === 1 : n === 0) sayShown();
}

// ---------- the alerts

function hit(m) {
  const w = byId(m.id);
  if (!w || !live(w)) return;
  w.alerts++;
  w.flash = performance.now();
  const count = info?.kinds;
  w.last = { picture: m.picture, time: m.time, kind: kindName(m.kind, count) };
  const alert = {
    watch: w.id, camera: w.camera, cameraName: w.cameraName, name: nameOf(w), use: w.use, count: m.count, time: m.time,
    kind: m.kind, kindName: kindName(m.kind, count), sure: m.sure, box: m.box, w: m.w, h: m.h, picture: m.picture,
  };
  list = [alert, ...list].slice(0, ALERTS);
  for (const fn of [...alertListeners]) fn(alert);
  gathered.push(alert);
  gather ||= setTimeout(say, GATHER);
  tell();
}

const open = (cameras) => view(`cam/${cameras.join(',')}`);

/** One toast for what came together, as for alarms (alarms.js), with the eye where an alarm has its bell. */
let showAlert = null;
/** Who opens an alert: objectalerts.js, which reads this module and so cannot be read by it. */
export const showsAlerts = (fn) => { showAlert = fn; };

function say() {
  gather = null;
  const batch = gathered;
  gathered = [];
  if (!batch.length) return;
  if (client.sound) chime();
  const [one] = batch;
  const text = batch.length > 1 ? `${batch.length} new alerts`
    : one.use === 'count' ? `${one.count} in ${one.name}: ${one.cameraName}` : `${one.kindName} in ${one.name}: ${one.cameraName}`;
  // One alert opens as an alarm does (objectalerts.js); several open their cameras.
  const go = () => (batch.length === 1 && showAlert ? showAlert(one) : open([...new Set(batch.map((a) => a.camera))]));
  const leave = toast(text, { kind: 'alarm', stay: 10000, action: { label: 'Show', run: go } });
  toasts.add(leave);
  setTimeout(() => toasts.delete(leave), 11000);
  const t = document.querySelector('.ak-toasts > .ak-toast:last-child');
  if (!t) return;
  t.classList.add('al-toast');
  const sign = t.querySelector(':scope > i');
  if (sign) sign.innerHTML = EYE;
  if (batch.length === 1 && one.picture && sign) sign.replaceWith(h('img', { class: 'ow-toast-pic', src: one.picture, alt: '' }));
  t.addEventListener('click', (e) => { if (e.target.closest('button')) return; leave(); go(); });
}

// ---------- how a watch is, in words

function kindsSaid(w) {
  const count = info?.kinds;
  if (!w.kinds.length || w.kinds.length === count) return 'Everything';
  const names = w.kinds.map((i) => kindName(i, count));
  return names.length > 3 ? `${names.slice(0, 2).join(', ')} +${names.length - 2}` : names.join(', ');
}

const lagging = (s) => s.wanted > 0 && s.looks < 0.7 * s.wanted;
const old = (s) => s.age > 1000;

/**
 * How a watch is: { word: for its badge, text: the same or why, tone: 'on' | 'warn' | '' (the classes of a badge), numbers: the
 * worker's numbers while it looks, else null }.
 */
function stateOf(w) {
  if (w.ended) return { word: 'Stopped', text: w.ended, tone: 'warn', numbers: null };
  if (!w.running) return { word: 'Stopped', text: 'Stopped', tone: '', numbers: null };
  if (!holder) return { word: 'Elsewhere', text: ELSEWHERE, tone: '', numbers: null };
  if (paused) return { word: 'Paused', text: 'Paused: the page is not in sight', tone: 'warn', numbers: null };
  const s = w.now;
  if (!s || s.state === 'starting') return { word: 'Starting…', text: 'Starting…', tone: '', numbers: null };
  if (s.state === 'nopicture') return { word: 'No picture', text: s.text || 'There is no picture.', tone: 'warn', numbers: null };
  if (s.state === 'error') return { word: 'Interrupted', text: s.text || INTERRUPTED, tone: 'warn', numbers: null };
  const looks = Number(s.looks.toFixed(1));
  if (s.state === 'slow' || lagging(s)) return { word: 'Slow', text: `Slow: ${looks} of ${s.wanted} looks a second`, tone: 'warn', numbers: s };
  if (old(s)) return { word: 'Slow', text: `Slow: the picture is ${Math.round(s.age).toLocaleString()} ms old`, tone: 'warn', numbers: s };
  return { word: 'Watching', text: w.use === 'alert' && s.inside ? `Watching · ${s.inside} in the area` : 'Watching', tone: 'on', numbers: s };
}

const put = (el, text) => { if (el.textContent !== text) el.textContent = text; };
const attr = (el, name, value) => { if (el.getAttribute(name) !== value) el.setAttribute(name, value); };

/** What a watch counted: { main: the number that matters, rest: the others or '' }. */
function counts(w) {
  const { in: came, out, most } = w.counts;
  if (w.use === 'line') return came >= out ? { main: `${(came - out).toLocaleString()} inside`, rest: `In ${came.toLocaleString()} · Out ${out.toLocaleString()}` } : { main: `In ${came.toLocaleString()} · Out ${out.toLocaleString()}`, rest: '' };
  if (w.use === 'count') return { main: `most ${most.toLocaleString()}`, rest: live(w) && holder && w.now ? `${whole(w.now.inside)} now` : '' };
  return { main: w.alerts ? plural(w.alerts, 'alert') : 'No alerts', rest: '' };
}
/** The counters of a line or a count in one line; '' for an alert. */
function counted(w) {
  if (w.use === 'alert') return '';
  const { main, rest } = counts(w);
  return rest ? `${rest} · ${main}` : main;
}
const countable = (w) => !!(w.alerts || w.counts.in || w.counts.out || w.counts.most);

/** The worker's numbers of a watch in one line, for who tunes: '' while it does not look. */
function measured(w) {
  const s = stateOf(w).numbers;
  return s ? [`${s.looks.toFixed(1)} of ${s.wanted} looks a second`, `picture ${Math.round(s.age).toLocaleString()} ms old`, s.left ? `${s.left.toLocaleString()} left out` : ''].filter(Boolean).join(' · ') : '';
}

// ---------- the round button and its card

// An element is drawn while it is in the page; one that left it is forgotten at the next change (as in tasks.js).
function follow(el, draw) {
  const off = onWatch(() => {
    if (!el.isConnected && el.dataset.placed) { off(); return; }
    el.dataset.placed = '1';
    draw();
  });
  draw();
  return el;
}

/** Keys on a card are the card's, not the page's (play, step, Live or Archive). Tab past an end closes it. */
function cardKeys(el, close) {
  el.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') return;
    if (e.key === 'Tab') {
      const all = [...el.querySelectorAll('button:not(:disabled), input, [tabindex="0"]')].filter((x) => x.getClientRects().length);
      if (document.activeElement === all[e.shiftKey ? 0 : all.length - 1]) { e.preventDefault(); close(); }
      return;
    }
    e.stopPropagation();
  });
}

export function watchButton() {
  const count = h('span', { class: 'dial-count' });
  const button = h('button', { class: 'pill icon watch-btn', type: 'button', hidden: true, 'aria-haspopup': 'dialog', 'aria-expanded': 'false', prop: { innerHTML: EYE } }, count);
  let shut = null;
  let byHover = false;
  let timer = null;
  const later = (fn, ms) => { clearTimeout(timer); timer = setTimeout(fn, ms); };
  const stay = () => clearTimeout(timer);
  const leave = (e) => { if (e.pointerType === 'mouse' && byHover) later(() => { if (byHover) shut?.(); }, 350); };
  const openCard = (hover) => {
    byHover = hover;
    for (const leave of toasts) leave(); // they lie where the card opens, and the card says the same
    toasts.clear();
    const card = watchCard(() => shut?.(true));
    card.addEventListener('pointerenter', stay);
    card.addEventListener('pointerleave', leave);
    // Somebody who works on the card keeps it, wherever the mouse goes.
    card.addEventListener('focusin', () => { byHover = false; stay(); });
    document.body.append(card);
    const gone = (why) => {
      const back = (why === true || why === 'escape') && (card.contains(document.activeElement) || document.activeElement === document.body);
      shut = null;
      byHover = false;
      clearTimeout(timer);
      cards.delete(dismiss);
      card.remove();
      button.setAttribute('aria-expanded', 'false');
      if (back) button.focus({ preventScroll: true });
    };
    const dismiss = () => shut?.();
    const close = openPopup(card, button, { align: 'end', gap: 8, onClose: gone });
    shut = (back) => { close(); gone(back); };
    cards.add(dismiss);
    button.setAttribute('aria-expanded', 'true');
    return card;
  };
  button.addEventListener('click', (e) => {
    if (shut && byHover) { byHover = false; stay(); return; }
    if (shut) { shut(); return; }
    const card = openCard(false);
    if (!e.detail) card.querySelector('.ow-go:not([hidden] *)')?.focus(); // by keyboard: into the card
  });
  button.addEventListener('pointerenter', (e) => { if (e.pointerType !== 'mouse' || e.buttons) return; if (shut) stay(); else later(() => { if (!shut && !button.hidden) openCard(true); }, 80); });
  button.addEventListener('pointerleave', (e) => { if (shut) leave(e); else stay(); });
  button.addEventListener('keydown', (e) => { if (e.key === 'Escape' && shut) { e.stopPropagation(); shut(); } });
  return follow(button, () => {
    const all = rows();
    const n = all.length;
    button.hidden = !n && !seen;
    if (button.hidden) shut?.();
    const warn = all.some((w) => stateOf(w).tone === 'warn');
    button.classList.toggle('warn', warn || !!seen); // "Show detections" is not to be forgotten
    put(count, String(n));
    count.hidden = !n;
    const label = `Object watch: ${plural(n, 'watch', 'watches')}${warn ? ', one needs attention' : ''}${seen ? ', detections are shown' : ''}`;
    if (button.getAttribute('aria-label') !== label) button.setAttribute('aria-label', label);
  });
}

/** One line of the card: the camera in the badge of the state with the sign of a line or an area, what was counted, Reset and Stop. */
function watchRow(id, close) {
  const first = byId(id);
  const name = h('span', { class: 'ow-cam' });
  const badge = h('span', { class: 'badge' }, first?.use === 'line' ? own(LINE_ICON) : mi('polygon'), name);
  const rest = h('span', {});
  const main = h('b', {});
  const reset = h('button', { class: 'pill tiny icon', type: 'button', 'data-tip': 'Reset the counters', onclick: () => resetWatch(id) }, own(RESET_ICON));
  const stop = h('button', { class: 'pill tiny icon', type: 'button', 'data-tip': 'Stop this watch', onclick: () => stopWatch(id), prop: { innerHTML: ic('square') } });
  const go = h('button', { class: 'ow-go', type: 'button', onclick: () => { const w = byId(id); close(); if (w) open([w.camera]); } },
    badge, h('span', { class: 'ow-val' }, rest, main));
  const more = h('p', { class: 'ow-more', hidden: true });
  const el = h('li', {}, h('div', { class: 'ow-row' }, go, h('span', { class: 'ow-acts' }, reset, stop)), more);
  return {
    el, go,
    paint(w, details) {
      const st = stateOf(w);
      const said = `${nameOf(w)} · ${kindsSaid(w)} · ${st.text}`;
      put(name, w.cameraName);
      badge.className = `badge ${st.tone}`.trim();
      // The pointer on the row, or the focus, says what the colour of the badge means.
      attr(go, 'data-tip', said);
      attr(go, 'aria-label', `Show ${w.cameraName}. ${shapeWord(w)} ${said}`);
      const c = counts(w);
      put(rest, c.rest);
      put(main, c.main);
      const numbers = details ? measured(w) : '';
      put(more, numbers);
      more.hidden = !numbers;
      reset.disabled = !countable(w);
      attr(reset, 'aria-label', `Reset the counters of ${nameOf(w)}, ${w.cameraName}`);
      attr(stop, 'aria-label', `Stop the watch ${nameOf(w)} of ${w.cameraName}`);
    },
  };
}

/** The card of all watches. Its rows are built when the set of watches changes; else their words change in place. */
function watchCard(close) {
  const drawn = new Map(); // id → row
  let details = false; // the worker's numbers under every row
  // "Show detections" is the first line while it is on: it looks like a watch that needs attention, so that it is switched off again.
  const seeName = h('span', { class: 'ow-cam' });
  const seeGo = h('button', { class: 'ow-go', type: 'button', onclick: () => { const camera = seen?.camera; close(); if (camera) open([camera]); } },
    h('span', { class: 'badge warn' }, own(SEE_ICON), seeName), h('span', { class: 'ow-val' }, h('b', {}, 'Showing detections')));
  const seeOff = h('button', { class: 'pill tiny icon', type: 'button', 'aria-label': 'Stop showing detections', 'data-tip': 'Stop showing detections', onclick: () => showDetections(null), prop: { innerHTML: ic('square') } });
  const seeRow = h('li', { hidden: true }, h('div', { class: 'ow-row' }, seeGo, h('span', { class: 'ow-acts' }, seeOff)));
  const all = h('ul', { class: 'ow-list', 'aria-label': 'Watches' }, seeRow);
  const sum = h('span', { class: 'sec' });
  const more = h('button', { class: 'pill tiny', type: 'button', 'aria-expanded': 'false', onclick: () => { details = !details; more.setAttribute('aria-expanded', String(details)); tell(); } }, 'Details');
  const foot = h('div', { class: 'ow-foot' }, sum, more, h('button', { class: 'pill tiny', type: 'button', onclick: () => stopAll() }, 'Stop all'));
  const el = h('div', { class: 'task-card watch-card', role: 'dialog', 'aria-label': 'Object watch', tabindex: '-1' }, h('div', { class: 'cap' }, 'Object watch'), all, foot);
  cardKeys(el, close);
  return follow(el, () => {
    const now = rows();
    const gone = [...drawn.keys()].filter((id) => !now.some((w) => w.id === id));
    const added = now.filter((w) => !drawn.has(w.id));
    if (gone.length || added.length) {
      const had = el.contains(document.activeElement);
      for (const id of gone) { drawn.get(id).el.remove(); drawn.delete(id); }
      for (const w of added) { const row = watchRow(w.id, close); drawn.set(w.id, row); all.append(row.el); }
      // The row that had the focus is gone: it goes on in the card.
      if (had && !el.contains(document.activeElement)) (drawn.values().next().value?.go || el).focus({ preventScroll: true });
    }
    for (const w of now) drawn.get(w.id).paint(w, details);
    if (seeRow.hidden === !!seen) {
      if (!seen && seeRow.contains(document.activeElement)) (drawn.values().next().value?.go || el).focus({ preventScroll: true });
      seeRow.hidden = !seen;
    }
    if (seen) {
      put(seeName, seen.cameraName);
      attr(seeGo, 'aria-label', `Show ${seen.cameraName}. Its detections are shown.`);
    }
    const word = total?.engine || engine;
    put(sum, total ? [word === 'wasm' ? 'Processor' : word ? 'Graphics card' : '', details ? `${Number(total.run.toFixed(total.run < 10 ? 1 : 0))} ms a run` : '', `${Math.round(total.busy * 100)} % busy`, plural(total.cameras, 'camera')].filter(Boolean).join(' · ') : '');
  });
}

// ---------- on a live cell

/** Where a card stands beside a thing of the picture whose rectangle in the window `bounds()` answers, not over it where there is room. */
const beside = (bounds) => ({
  getBoundingClientRect() {
    const b = bounds();
    const gap = 12;
    const width = 340;
    const left = b.right + gap + width <= innerWidth - 8 ? b.right + gap : b.left - gap - width >= 8 ? b.left - gap - width : null;
    // openPopup puts a card below `bottom` or above `top`: swapped, it starts at the top of the thing or ends at its bottom.
    if (left !== null) return { left, right: left, width: 0, top: b.bottom, bottom: b.top, height: b.top - b.bottom };
    return { left: b.left, right: b.right, width: b.right - b.left, top: b.top - gap, bottom: b.bottom + gap, height: b.bottom - b.top + 2 * gap };
  },
});

/**
 * The tool of a live cell `c` of the Viewing mode (view.js), made by its `tool`: the bar of Object Tools on the picture, the
 * drawing and the card of the thing chosen; while a watch of the camera runs, what is drawn with its counters, the boxes of
 * what the model sees and a chip that says so. `drawing`: the wheel and the pointer are not the zoom's. `destroy()` when the
 * cell goes.
 */
export function watchCell(c, tool) {
  const { id, name } = c.cam;
  const over = h('canvas', { class: 'live-boxes', 'aria-hidden': 'true' });
  const chipText = h('span', {});
  const chip = h('div', { class: 'ow-chip', hidden: true }, h('i', { prop: { innerHTML: EYE } }), chipText);
  const sheet = sv('svg', { class: 'ow-draw', tabindex: '-1', role: 'application', 'aria-label': 'Draw on the picture: click the corners; Enter finishes, Backspace takes a corner back, Escape cancels' });
  const labels = h('div', { class: 'ow-labels' });
  const layer = h('div', { class: 'ow-layer', hidden: true }, sheet, labels);
  let gone = false;
  let editing = false; // the bar is on
  let selected = null; // the id of the thing chosen
  let card = null; // the open card: { id, close, paint, anchored, focus }
  let drag = null; // the corner that is pulled: { id, corner, pointer }
  let pressed = 0; // when something of ours was last pressed: the card that press closes does not take the choice with it
  let frame = 0;
  let inSight = false;
  let look = null; // the last `seen`, with when it came
  let drawn = []; // what the boxes were drawn of
  let followed = new Map(); // the objects of the boxes, their way and where their box is drawn (detect.js `trails`)
  let glided = 0; // when their boxes were moved last
  let laid = ''; // what the shapes and labels were made of
  const named = new Map(); // id → label

  const button = tool(SEARCH, 'Object watch', () => toggle(), ' watch'); // the sign of Object Tools, as the Archive's Object search has it
  button.hidden = true;
  button.setAttribute('aria-pressed', 'false');

  // ----- the bar
  const barButton = (icon, label, act) => h('button', { class: 'mp-tb', type: 'button', 'aria-label': label, 'data-tip': label, onclick: act }, icon);
  const selectBtn = barButton(mi('select'), 'Select', () => { drawer.end(false); });
  const areaBtn = barButton(mi('polygon'), 'Area', () => draw('polygon'));
  const lineBtn = barButton(own(LINE_ICON), 'Line', () => draw('line'));
  const removeBtn = barButton(own(BIN_ICON), 'Remove', () => remove());
  const boxesBtn = barButton(own(BOXES_ICON), 'Boxes', () => { boxesOn = !boxesOn; save(); tell(); });
  const seeing = () => holder && !!seen && sameId(seen.camera, id);
  const seeBtn = barButton(own(SEE_ICON), 'Show detections', () => showDetections(seeing() ? null : id, name));
  seeBtn.classList.add('ow-see');
  const bar = h('div', { class: 'mp-panel mp-tools ow-bar', role: 'toolbar', 'aria-label': 'Object Tools', hidden: true }, selectBtn, areaBtn, lineBtn, removeBtn, h('hr'), boxesBtn, seeBtn);
  // Beside the bar while the detections are shown: how sure the model has to be for a box and how often it looks.
  const seeSure = sureSlider(sure, (v) => { sure = v; send(); });
  seeSure.classList.add('cam-slide');
  const seeSpeed = speedSelect(seenSpeed, (v) => { seenSpeed = v; send(); });
  const seeCard = h('div', { class: 'mp-panel ow-seecard set-rows', role: 'group', 'aria-label': 'Show detections', hidden: true },
    h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Sure from'), h('span', { class: 'grow cam-ctl' }, seeSure)),
    h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Speed'), h('span', { class: 'grow cam-ctl' }, seeSpeed)));
  for (const kind of ['click', 'dblclick', 'pointerdown']) for (const el of [bar, seeCard]) el.addEventListener(kind, (e) => { e.stopPropagation(); if (kind === 'pointerdown') pressed = performance.now(); });
  seeCard.addEventListener('keydown', (e) => { if (e.key !== 'Escape' && e.key !== 'Tab') e.stopPropagation(); }); // the arrows are the slider's, not the page's
  c.box.append(chip, layer, bar, seeCard);

  // Escape and Delete on what is ours of this cell are ours, not the page's.
  const keys = (e) => {
    if (e.key === 'Delete' && selected) remove();
    else if (e.key === 'Escape' && selected) choose(null);
    else if (e.key === 'Escape' && editing) { toggle(); button.focus({ preventScroll: true }); } else return;
    e.preventDefault();
    e.stopPropagation();
  };
  bar.addEventListener('keydown', keys);
  layer.addEventListener('keydown', keys);

  function toggle() {
    editing = !editing;
    if (!editing) { drawer.end(false); choose(null); }
    paint();
  }

  function draw(shape) {
    const was = drawer.draft?.shape;
    drawer.end(false);
    if (was === shape) return;
    if (!pictureIn(c)) { toast('There is no picture of this camera to draw on right now.', { kind: 'warn' }); return; }
    if (things.length >= KEPT) { toast(`At most ${KEPT} drawn things are kept. Remove one first.`, { kind: 'warn' }); return; }
    choose(null);
    endDrawing?.();
    endDrawing = () => drawer.end(false);
    c.zoom?.reset();
    drawer.start(shape === 'line' ? { shape, least: 2, most: 2 } : { shape, least: 3, most: CORNERS });
  }

  function remove() {
    const had = bar.contains(document.activeElement) || layer.contains(document.activeElement) || card?.el.contains(document.activeElement);
    const which = selected;
    choose(null);
    removeWatch(which);
    if (had) selectBtn.focus({ preventScroll: true });
  }

  /** Chooses a thing (or none); `opened`: with its card. */
  function choose(next, opened = false) {
    if (next !== selected) card?.close();
    selected = next;
    paint();
    if (opened) openCard();
  }

  // ----- the drawing
  // Registered before the drawing of new shapes: the press that finishes one is not also a press on it.
  sheet.addEventListener('pointerdown', (e) => {
    if (drawer.draft || e.button !== 0) return;
    const hit = e.target.closest('[data-id]');
    if (!hit) return;
    e.preventDefault();
    pressed = performance.now();
    choose(hit.dataset.id);
    drag = { id: hit.dataset.id, corner: hit.dataset.corner === undefined ? -1 : Number(hit.dataset.corner), pointer: e.pointerId, moved: false };
    try { sheet.setPointerCapture(e.pointerId); } catch { /* gone already */ }
  });
  sheet.addEventListener('pointermove', (e) => {
    if (drag?.pointer !== e.pointerId || drag.corner < 0) return;
    const w = byId(drag.id);
    const p = placeIn(c, e);
    const points = w && (w.line || w.area);
    if (!p || !points?.[drag.corner]) return;
    points[drag.corner] = p.at;
    drag.moved = true;
    lay();
  });
  const dropped = (e) => {
    if (drag?.pointer !== e.pointerId) return;
    const { id: which, moved } = drag;
    drag = null;
    if (moved) { save(); send(); tell(); }
    if (selected === which && editing) openCard();
  };
  for (const kind of ['pointerup', 'pointercancel', 'lostpointercapture']) sheet.addEventListener(kind, dropped);

  const drawer = pointDrawing(sheet, {
    at: (e) => placeIn(c, e),
    changed: () => paint(),
    done: (d, keepIt) => {
      endDrawing = null;
      const w = keepIt && !gone ? add(id, name, d.shape === 'line' ? { line: d.points } : { area: d.points }) : null;
      if (w) { choose(w.id, true); named.get(w.id)?.focus({ preventScroll: true }); } else paint();
    },
  });

  // ----- what lies over the picture

  const see = (on) => {
    if (on === inSight) return;
    inSight = on;
    shown(id, on);
  };
  const clear = () => { over.remove(); drawn = []; followed = new Map(); };

  function layBoxes() {
    const view = c.box.querySelector(':scope > .live');
    const pic = view?.querySelector(':scope > .live-pic');
    const privacy = (c.same || c).live?.privacy;
    if (!inSight || !pic || !privacy || !look || performance.now() - look.at > BOXES_HOLD) { clear(); return; }
    if (over.parentElement !== view) { pic.after(over); drawn = []; }
    const p = pictureIn(c, over);
    if (!p) { clear(); return; }
    const of = [look, privacy.mask, privacy.lifted, p.x, p.y, p.w, p.h, over.clientWidth, over.clientHeight, window.devicePixelRatio];
    if (!followed.size && of.every((v, i) => v === drawn[i])) return; // followed boxes glide: every frame
    drawn = of;
    const g = cleared(over);
    const words = [];
    const now = performance.now();
    for (const [number, t] of followed) {
      // Only the drawing is smoothed: the box glides to where the object is, and stays, paler, over one missed look.
      t.shown = glide(t.shown || t.box, t.box, now - glided);
      const [l, , r, b] = t.shown;
      const way = [...t.path.slice(0, -1).map(([, x, y]) => [x, y]), [(l + r) / 2, b]].map(([x, y]) => [p.x + x * p.w, p.y + y * p.h]);
      g.lineWidth = 2;
      g.lineCap = 'round';
      g.strokeStyle = '#5ee08f';
      for (let i = 1; i < way.length; i++) {
        g.globalAlpha = 0.15 + 0.75 * (i / (way.length - 1)); // the older, the paler
        g.beginPath();
        g.moveTo(...way[i - 1]);
        g.lineTo(...way[i]);
        g.stroke();
      }
      g.globalAlpha = t.seen === look.time ? 1 : 0.5;
      // Beside the drawn things a box says what its watch made of it; "Show detections" hides them, so there it marks nothing.
      drawBox(g, [p.x, p.y, p.w, p.h], t.shown, `${kindName(t.kind, info?.kinds)} ${Math.round(t.sure * 100)} % · #${number}`, words, privacy, seeing() ? undefined : MARKED[t.mark]);
      g.globalAlpha = 1;
    }
    glided = now;
    cutMask(g, privacy.mask, privacy.lifted, p.x, p.y, p.w, p.h);
  }

  /** The shape of one thing; `grab`: it can be chosen; `handles`: its corners can be pulled. */
  function shapeOf(w, p, { grab, handles, flash }) {
    const pt = (x, y) => [p.x + x * p.w, p.y + y * p.h];
    const g = sv('g', { class: `ow-shape${live(w) ? '' : ' ow-off'}${flash ? ' hit' : ''}` });
    if (w.area) {
      const node = areaNode({ id: w.id, shape: 'polygon', points: w.area, name: '', colour: AREA_COLOURS[0] }, { k: 1, geo: false, pt, centre: (a) => a.points[0] }, { selected: handles });
      if (grab) { node.firstChild.classList.add('ow-grab'); node.firstChild.dataset.id = w.id; }
      g.append(node);
    } else {
      const [a, b] = w.line.map(([x, y]) => pt(x, y));
      const length = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
      // To the right of the way from a to b, with y down: what goes there is counted as in.
      const n = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
      const mid = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
      const from = [mid[0] - n[0] * 14, mid[1] - n[1] * 14];
      const to = [mid[0] + n[0] * 14, mid[1] + n[1] * 14];
      const head = (side) => `${to[0] - n[0] * 7 - n[1] * 5 * side},${to[1] - n[1] * 7 + n[0] * 5 * side}`;
      const ends = { x1: a[0], y1: a[1], x2: b[0], y2: b[1] };
      const arrow = `M${from[0]},${from[1]}L${to[0]},${to[1]}M${head(1)}L${to[0]},${to[1]}L${head(-1)}`;
      g.append(sv('line', { class: 'ow-halo', ...ends }), sv('path', { class: 'ow-halo', d: arrow }), sv('line', { class: `ow-line${handles ? ' sel' : ''}`, ...ends }), sv('path', { class: 'ow-line', d: arrow }));
      const word = sv('text', { class: 'ow-in', x: to[0] + n[0] * 10, y: to[1] + n[1] * 10, 'text-anchor': 'middle', 'dominant-baseline': 'central' });
      word.textContent = 'in';
      g.append(word);
      if (grab) g.append(sv('line', { class: 'ow-grab ow-wide', ...ends, 'data-id': w.id }));
    }
    if (handles) (w.line || w.area).forEach(([x, y], i) => {
      const [cx, cy] = pt(x, y);
      g.append(sv('circle', { class: 'ow-grab ow-corner', cx, cy, r: 6, 'data-id': w.id, 'data-corner': i }));
    });
    return g;
  }

  function labelOf(w) {
    let el = named.get(w.id);
    if (el) return el;
    el = h('button', { class: 'ow-label', type: 'button' }, h('span', { class: 'ow-label-name' }), h('span', { class: 'ow-label-count' }));
    el.addEventListener('pointerdown', (e) => { e.stopPropagation(); pressed = performance.now(); });
    el.addEventListener('dblclick', (e) => e.stopPropagation());
    el.addEventListener('click', (e) => {
      e.stopPropagation();
      drawer.end(false);
      const again = selected === w.id && card;
      choose(w.id);
      if (!again) openCard();
      if (!e.detail || again) card?.focus(); // by keyboard: into the card
    });
    named.set(w.id, el);
    labels.append(el);
    return el;
  }

  /** The bar, the shapes and their labels, at the picture as it is now. */
  function lay() {
    const p = c.own ? null : pictureIn(c);
    const draft = drawer.draft;
    // While the detections are shown the picture has them alone: nothing drawn, no label.
    const all = seeing() ? [] : watchesOf(id).filter((w) => editing || (live(w) && holder));
    bar.hidden = !editing || !p;
    seeCard.hidden = bar.hidden || !seeing();
    layer.hidden = !p || (!all.length && !draft);
    if (!p) return;
    if (editing) {
      const low = p.h < 236;
      bar.classList.toggle('low', low);
      attr(bar, 'data-tip-side', low ? 'top' : 'right'); // upright, a tip over a button would cover the one above it
      bar.style.left = `${Math.max(6, p.x + 8)}px`;
      bar.style.top = `${Math.max(6, p.y + 8)}px`;
      if (!seeCard.hidden) {
        if (seeSure.value !== sure) seeSure.value = sure; // chosen in the card of a thing meanwhile
        seeCard.style.left = `${Math.max(6, p.x + 8) + (low ? 0 : bar.offsetWidth + 8)}px`;
        seeCard.style.top = `${Math.max(6, p.y + 8) + (low ? bar.offsetHeight + 8 : 0)}px`;
      }
    }
    const now = performance.now();
    const flashing = all.filter((w) => w.flash && now - w.flash < FLASH).map((w) => w.id);
    const state = all.map((w) => [w.id, w.area, w.line, nameOf(w), live(w), live(w) && holder ? counted(w) : '']);
    const key = JSON.stringify([p, state, flashing, selected, editing, draft?.shape, draft?.points, draft?.cur, c.box.clientWidth, c.box.clientHeight]);
    if (key === laid) return;
    laid = key;
    layer.classList.toggle('edit', editing && !draft);
    sheet.classList.toggle('drawing', !!draft);
    const grab = editing && !draft;
    // The chosen one is drawn last: its corners lie over the others.
    const order = [...all].sort((a, b) => (a.id === selected) - (b.id === selected));
    const nodes = order.map((w) => shapeOf(w, p, { grab, handles: grab && w.id === selected, flash: flashing.includes(w.id) }));
    if (draft) {
      const ctx = { k: 1, pt: (x, y) => [p.x + x * p.w, p.y + y * p.h] };
      nodes.push(draftNode({ shape: 'polygon', points: draft.points, cur: draft.cur }, ctx));
    }
    fill(sheet, ...nodes);

    for (const [key2, el] of named) if (!all.some((w) => w.id === key2)) { el.remove(); named.delete(key2); }
    const [wide, high] = [c.box.clientWidth, c.box.clientHeight];
    for (const w of all) {
      const el = labelOf(w);
      put(el.firstChild, nameOf(w));
      put(el.lastChild, live(w) && holder ? counted(w) : '');
      el.disabled = !editing;
      el.classList.toggle('sel', editing && w.id === selected);
      el.classList.toggle('hit', flashing.includes(w.id));
      el.setAttribute('aria-pressed', String(editing && w.id === selected));
      const top = (w.line || w.area).reduce((a, b) => (b[1] < a[1] ? b : a));
      const x = p.x + top[0] * p.w;
      const y = p.y + top[1] * p.h - 24;
      el.style.left = `${Math.max(4, Math.min(x, wide - el.offsetWidth - 4))}px`;
      el.style.top = `${Math.max(4, Math.min(y, high - el.offsetHeight - 4))}px`;
    }
  }

  // With every frame while the bar is on or a watch of the camera runs: the picture moves with the zoom and the size of the cell.
  function tick() {
    frame = 0;
    if (gone || !wants()) return;
    const visible = c.box.checkVisibility({ visibilityProperty: true });
    if (card && (!visible || c.own)) choose(null);
    see(!c.own && visible && (seeing() || (boxesOn && watching().length > 0)));
    lay();
    layBoxes();
    card?.anchored();
    frame ||= requestAnimationFrame(tick); // a `paint` on the way may have asked for it
  }

  const watching = () => (holder ? watchesOf(id).filter(live) : []);
  const wants = () => editing || watching().length > 0 || seeing();

  function paint() {
    if (gone) return;
    const mine = watching();
    if (selected && !byId(selected)) { card?.close(); selected = null; }
    button.hidden = !info?.on;
    const all = seeing();
    // "Show detections" is a mode of its own: its button alone on the bar, nothing chosen, nothing being drawn.
    if (all && drawer.draft) drawer.end(false);
    if (all && selected) { card?.close(); selected = null; }
    bar.classList.toggle('see', all);
    button.classList.toggle('on', editing || mine.length > 0 || all);
    button.setAttribute('aria-pressed', String(editing));
    chip.hidden = !mine.length && !all;
    if (all) put(chipText, 'Showing detections');
    else if (mine.length) put(chipText, mine.length > 1 ? `Watching · ${mine.length} watches` : `Watching · ${kindsSaid(mine[0])}`);
    chip.classList.toggle('warn', all || mine.some((w) => stateOf(w).tone === 'warn'));
    const tools = drawer.draft?.shape;
    selectBtn.setAttribute('aria-pressed', String(!tools));
    areaBtn.setAttribute('aria-pressed', String(tools === 'polygon'));
    lineBtn.setAttribute('aria-pressed', String(tools === 'line'));
    removeBtn.disabled = !selected;
    boxesBtn.setAttribute('aria-pressed', String(boxesOn));
    seeBtn.setAttribute('aria-pressed', String(all));
    if (wants()) {
      if (!frame) frame = requestAnimationFrame(tick);
      lay();
    } else {
      cancelAnimationFrame(frame);
      frame = 0;
      see(false);
      look = null;
      clear();
      bar.hidden = true;
      seeCard.hidden = true;
      layer.hidden = true;
      laid = '';
    }
    card?.paint();
  }

  // ----- the card of the thing chosen

  /** The rectangle of a thing in the window. */
  function boundsOf(which) {
    const w = byId(which);
    const p = pictureIn(c);
    if (!w || !p) return (named.get(which) || bar).getBoundingClientRect();
    const points = w.line || w.area;
    const b = c.box.getBoundingClientRect();
    const xs = points.map((q) => b.left + p.x + q[0] * p.w);
    const ys = points.map((q) => b.top + p.y + q[1] * p.h);
    return { left: Math.min(...xs), right: Math.max(...xs), top: Math.min(...ys), bottom: Math.max(...ys) };
  }

  function openCard() {
    const w = byId(selected);
    if (card || !w || !info?.on || gone) return;
    const which = w.id;
    const count = info.kinds;
    const wanted = new Set(w.kinds.length ? w.kinds.filter((i) => i < count) : Array.from({ length: count }, (_, i) => i));
    // The rows of a setting (4.5.1): the name in front, the field behind it.
    const row = (text, ...ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, text), ...ctl);
    const field = (ctl) => h('span', { class: 'grow cam-ctl' }, ctl);
    const nameField = h('ak-field', { class: 'cam-in', label: 'Name', value: nameOf(w), maxlength: String(NAME) });
    nameField.addEventListener('input', () => change(w, { name: String(nameField.value).slice(0, NAME) }));
    const kinds = kindSelect(count, wanted, () => {
      keepKinds(wanted);
      if (wanted.size) change(w, { kinds: wanted.size === count ? [] : [...wanted].sort((a, b) => a - b) });
      else paintCard();
    });
    kinds.field.classList.add('cam-in');
    const slider = sureSlider(Math.round(w.sure * 100), (v) => { sure = v; change(w, { sure: v / 100 }); });
    slider.classList.add('cam-slide');
    const speed = speedSelect(w.speed, (v) => change(w, { speed: v }), w.use === 'line');
    let use = null;
    let least = null;
    let leastRow = null;
    if (w.area) {
      use = h('ak-select', { class: 'cam-in', value: w.use, label: 'What the area is for' }, h('option', { value: 'alert' }, 'Alert'), h('option', { value: 'count' }, 'Count'));
      least = h('ak-field', { class: 'cam-in', label: 'Alert at this many or more', value: w.atLeast ? String(w.atLeast) : '', placeholder: 'No alert', maxlength: '2' });
      leastRow = row('Alert from', field(least));
      use.addEventListener('change', () => { least.value = ''; least.removeAttribute('error'); change(w, { use: use.value, atLeast: null, alerts: 0 }); });
      least.addEventListener('input', () => {
        const text = String(least.value).trim();
        const n = /^[0-9]{1,2}$/.test(text) && Number(text) >= 1 ? Number(text) : null;
        if (text && n === null) least.setAttribute('error', 'Enter a number from 1 to 99, or leave it empty.');
        else { least.removeAttribute('error'); change(w, { atLeast: n }); }
      });
    }
    const state = h('span', { class: 'badge', role: 'status' });
    const why = h('p', { class: 'hint' }); // what the word of the badge does not say
    const numbersKey = h('span', { class: 'sec cam-key' });
    const numbers = h('span', { class: 'grow cam-value ow-count' });
    let busy = false;
    const runWord = h('span', {});
    const run = h('button', { class: 'pill small', type: 'button', onclick: async () => {
      if (live(w)) { stopWatch(which); return; }
      busy = true;
      paintCard();
      await startWatch(which);
      busy = false;
      if (card?.id === which) paintCard();
    } }, h('i', { prop: { innerHTML: ic('square') } }), runWord);
    const reset = h('button', { class: 'pill tiny', type: 'button', 'aria-label': 'Reset the counters', onclick: () => resetWatch(which) }, 'Reset');
    const el = h('div', { class: 'ak-list ms ow-pop', role: 'dialog', 'aria-label': `Object watch: ${shapeWord(w)}` },
      h('div', { class: 'ms-head' }, h('h2', {}, shapeWord(w)), h('button', { class: 'pill icon tiny', type: 'button', 'aria-label': 'Close', onclick: () => choose(null), prop: { innerHTML: ic('close') } })),
      h('div', { class: 'set-rows' },
        row('Name', field(nameField)), row('Looks for', field(kinds.field)), row('Sure from', field(slider)), row('Speed', field(speed)),
        h('p', { class: 'hint' }, w.use === 'line' ? 'A line counts what moves: High follows quick objects better.' : 'Low is mostly enough for an area.'), use ? row('Used for', field(use)) : null, leastRow,
        row('State', h('span', { class: 'grow' }), state), h('div', { class: 'row' }, numbersKey, numbers, reset), why),
      h('div', { class: 'ms-foot' }, run));
    const paintCard = () => {
      const st = stateOf(w);
      put(state, st.word);
      state.className = `badge ${st.tone}`.trim();
      put(why, st.text === st.word ? '' : st.text);
      put(numbersKey, w.use === 'alert' ? 'Alerts' : 'Counted');
      put(numbers, w.use === 'alert' ? w.alerts.toLocaleString() : counted(w));
      if (leastRow) leastRow.hidden = w.use !== 'count';
      if (use && use.value !== w.use) use.value = w.use;
      if (speed.value !== w.speed) speed.value = w.speed;
      put(runWord, live(w) ? 'Stop' : 'Start');
      run.className = live(w) ? 'pill small' : 'pill small primary';
      run.disabled = busy || (!live(w) && !wanted.size);
      reset.disabled = !countable(w);
    };
    let hide = null;
    let stood = '';
    const closed = () => {
      if (card?.el !== el) return false;
      const back = el.contains(document.activeElement) || document.activeElement === document.body;
      card = null;
      cards.delete(close);
      kinds.shut(false);
      el.remove();
      if (back && !gone) named.get(which)?.focus({ preventScroll: true });
      return true;
    };
    const close = () => { hide?.(); closed(); };
    card = {
      id: which, el, close, paint: paintCard,
      focus: () => el.querySelector('input')?.focus(),
      // The thing moved with the zoom or the size of the cell: the popup puts the card beside it again.
      anchored: () => {
        const r = boundsOf(which);
        const at = `${Math.round(r.left)} ${Math.round(r.top)} ${Math.round(r.right)} ${Math.round(r.bottom)}`;
        if (at === stood) return;
        stood = at;
        window.dispatchEvent(new Event('resize'));
      },
    };
    document.body.append(el);
    paintCard();
    cardKeys(el, () => choose(null));
    el.addEventListener('keydown', (e) => { if (e.key === 'Delete' && !e.target.closest('input')) { e.preventDefault(); remove(); } });
    hide = popWithKinds(el, beside(() => boundsOf(which)), () => kinds, {
      gap: 0,
      // Escape or a press elsewhere: the thing is let go, unless the press was on the drawing or the bar.
      onClose: () => { if (closed()) setTimeout(() => { if (!gone && !card && selected === which && performance.now() - pressed > 200) choose(null); }); },
    });
    cards.add(close);
  }

  const offWatch = onWatch(paint);
  const offSeen = onSeen(id, (m) => {
    // An object that one look missed stays for half a look more.
    const hold = Math.min(BOXES_HOLD, 1.5 * (m.time - (look?.time ?? m.time)));
    look = { ...m, at: performance.now() };
    const before = followed;
    followed = trails(before, m.boxes.map(([kind, sureness, l, t, r, b, ...more]) => [kind, sureness, l / m.w, t / m.h, r / m.w, b / m.h, ...more]), m.time, hold);
    for (const [number, t] of followed) t.shown ||= before.get(number)?.shown;
  });
  objectTools().then((now) => {
    if (gone) return;
    info = now;
    for (const w of watchesOf(id)) w.cameraName = name; // the camera may have another name now
    paint();
  }, () => { /* no tool: asked again with the next grid */ });
  paint();

  return {
    button,
    get drawing() { return !!drawer.draft || !!drag; },
    destroy() {
      gone = true;
      drawer.end(false);
      card?.close();
      offWatch();
      offSeen();
      cancelAnimationFrame(frame);
      see(false);
      clear();
      chip.remove();
      layer.remove();
      bar.remove();
      seeCard.remove();
    },
  };
}
