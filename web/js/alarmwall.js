// An alarm view in the Viewing mode (the settings are alarmviews.js, api\alarmviews.rs): a wall of tiles, one for each
// open alarm with a camera. The alarms come from the alarm centre the mode already runs (alarms.js), which also sends what
// is done to them: the wall reads no alarm list of its own. A tile shows a still of the moment of the alarm; the selected
// one and the ones the user has play live. Which alarm stands where is `arrange`, a function of its arguments alone.
// A live picture is zoomed as in a cell of the Viewing mode (zoom.js), and the camera of the selected tile is moved by
// the same layer and presets (ptz.js, presets.js).
//
//   alarmWall(id, { alarms, cameras, onPanel, onName, onGone })
//     .el         the wall
//     .shows(id)  whether this alarm has a tile now
//     .destroy()  ends its players, timers and listeners
import { h, fill, ic, when, toast, plural } from './util.js';
import { get, getFile } from './api.js';
import { S, onReset } from './state.js';
import { confirmDialog, formDialog, menuAt, isMenuKey } from './ui.js';
import { liveView, mirrorView } from './live.js';
import { client, onClient } from './client.js';
import { PRIORITY, person } from './alarms.js';
import { ptzLayer, PRESET, MOVE } from './ptz.js';
import { presetMenu } from './presets.js';
import { zoomer } from './zoom.js';

const EVERY = 1000; // ages count, and a wall that was held is put in order once it was left alone
const IDLE = 5000; // this long without a selection or the pointer on it, and a calm wall is put in order
const VIEW_EVERY = 30000; // the view is read again: its settings, and whether it is still shared
const STILLS_MOST = 200;
const YOUNG = 60000; // the recorder may not have the moment of an alarm this young yet

// ---------- the order (pure)

/** Free alarms (New, or nobody's) come before mine, then other people's, then the ones on hold. */
export function rankOf(a) {
  if (a.state.level === 9) return 3;
  if (a.state.level === 1 || !a.assignedTo) return 0;
  return a.mine ? 1 : 2;
}

/** The alarms in the order of a view: 'free' | 'priority' | 'newest'. High is priority level 1. */
export function inOrder(alarms, order) {
  const prio = (a) => a.priority?.level || 99;
  const newest = (a, b) => (Date.parse(b.time) || 0) - (Date.parse(a.time) || 0) || String(a.id).localeCompare(String(b.id));
  const by = order === 'newest' ? [] : order === 'priority' ? [prio, rankOf] : [rankOf, prio];
  return [...alarms].sort((a, b) => by.reduce((d, f) => d || f(a) - f(b), 0) || newest(a, b));
}

/** Tiles a side for so many alarms: 1, then 2×2 to 4, 3×3 to 9, and so on, up to the view's largest. */
export const sideFor = (n, most) => Math.min(most, Math.max(1, Math.ceil(Math.sqrt(n))));

/**
 * Which alarm stands where. `alarms` are those the wall may show; `places` what stands now (ids or null, one a square);
 * `grid` the largest grid of the view; `hold` while somebody works on a calm wall: no tile changes its place among the
 * others, the square of an alarm that is no longer among `alarms` (closed) is free at once, and an alarm that comes takes
 * a free square; without one the grid grows by itself, up to the view's largest (nobody presses for it: owner, 2026-12-24).
 * Answers { places, side, more (they do not fit) }.
 */
export function arrange(alarms, { order, grid, places = [], hold = false }) {
  const sorted = inOrder(alarms, order);
  const top = sorted.slice(0, grid * grid);
  const more = sorted.slice(grid * grid);
  if (!hold || !places.some(Boolean)) {
    const side = sideFor(top.length, grid);
    const next = Array.from({ length: side * side }, (_, i) => top[i]?.id ?? null);
    return { places: next, side, more };
  }
  let side = Math.round(Math.sqrt(places.length));
  const there = new Set(alarms.map((a) => a.id));
  const next = places.map((x) => (there.has(x) ? x : null));
  const late = []; // the largest grid is full of what stands there
  for (const a of top) {
    if (next.includes(a.id)) continue;
    if (!next.includes(null) && side < grid) { side += 1; while (next.length < side * side) next.push(null); }
    const free = next.indexOf(null);
    if (free < 0) late.push(a);
    else next[free] = a.id;
  }
  // One that stands on the wall is not among those that do not fit, wherever it now is in the order.
  return { places: next, side, more: [...late, ...more.filter((a) => !next.includes(a.id))] };
}

// ---------- the pictures of the moment of an alarm

const stills = new Map(); // "camera@milliseconds" → { src } | { words, again }
onReset(() => stills.clear());

const asData = (blob) => new Promise((done, failed) => { const r = new FileReader(); r.onload = () => done(r.result); r.onerror = () => failed(new Error('The picture could not be read.')); r.readAsDataURL(blob); });

// ---------- the actions of a tile

const ACTS = { accept: ['tick', 'Accept'], hold: ['pause', 'Hold'], resume: ['play', 'Resume'], giveback: ['undo', 'Give back'], clear: ['close', 'Clear'], takeover: ['user', 'Take over'], more: ['more', 'More'] };
const SENT = { accept: 'accept', hold: 'hold', resume: 'acknowledge', giveback: 'giveback' };
const KEYS = { a: 'accept', h: 'hold', r: 'resume', g: 'giveback', c: 'clear' };
const TOOLS = { ptz: [MOVE, 'PTZ control'], preset: [PRESET, 'Presets'] };

/** Somebody else has it: not New (that is free for whoever takes it), assigned, and not to me. */
const others = (a) => !!a.assignedTo && !a.mine && a.state.level !== 1;

/** The actions a tile offers, and the next sensible step among them. */
export function offered(a) {
  if (others(a)) return { acts: ['takeover', 'more'], primary: 'takeover' };
  if (a.state.level === 9) return a.assignedTo ? { acts: ['resume', 'giveback', 'clear', 'more'], primary: 'resume' } : { acts: ['accept', 'resume', 'clear', 'more'], primary: 'resume' };
  if (a.state.level !== 1 && a.mine) return { acts: ['hold', 'giveback', 'clear', 'more'], primary: 'clear' };
  // Nobody's: it is accepted first. Hold comes with having it.
  return { acts: ['accept', 'clear', 'more'], primary: 'accept' };
}

function whoWords(a) {
  if (a.state.level === 9) return a.mine ? 'On hold · mine' : a.assignedTo ? `On hold · ${person(a.assignedTo)}` : 'On hold';
  if (a.state.level === 1) return 'New';
  if (a.mine) return 'Mine';
  return a.assignedTo ? person(a.assignedTo) : 'Free';
}

function ageWords(ms) {
  if (!Number.isFinite(ms)) return '';
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s >= 86400) return `${Math.floor(s / 86400)} d`;
  if (s >= 3600) return `${Math.floor(s / 3600)} h ${Math.floor(s / 60) % 60} min`;
  return s >= 60 ? `${Math.floor(s / 60)} min` : `${s} s`;
}

const atWords = (t) => { const d = new Date(t); const today = d.toDateString() === new Date().toDateString(); const text = when(d, today ? 'time' : 'stamp'); return text; };

const set = (el, text) => { if (el.textContent !== text) el.textContent = text; };

export function alarmWall(id, { alarms, cameras, onPanel = () => {}, onName = () => {}, onGone = () => {} }) {
  let dead = false;
  let view = null; // the settings of the view
  let viewError = '';
  let snap = null; // what the alarm centre last said
  let places = [];
  let selected = null;
  let over = false; // the pointer is on the wall
  let workedAt = 0;
  let fetching = false;
  let waitTill = 0; // no picture is asked for before this: the service said too many
  const busy = new Set(); // alarms an action is sent for
  const tiles = new Map(); // alarm id → the tile
  const last = new Map(); // alarm id → the alarm as last seen open: an action that is still on its way reads it here
  const players = new Map(); // camera id → { view, owner, ids (the tiles that show it), mirrors: Map(alarm id → mirror) }
  let steer = null; // the PTZ layer of the selected tile: { alarmId, camId, layer }

  const note = h('span', { class: 'sec' });
  const head = h('div', { class: 'aw-top' }, note);
  const bars = h('div', { class: 'aw-bars' });
  const box = h('div', { class: 'aw-grid' });
  const empty = h('div', { class: 'aw-empty' });
  const el = h('div', { class: 'aw', tabindex: '-1' }, head, bars, box, empty);
  el.addEventListener('pointerenter', () => { over = true; });
  el.addEventListener('pointerleave', () => { over = false; workedAt = Date.now(); update(); });
  el.addEventListener('click', (e) => { if (e.target === box || e.target === el) choose(null); });

  const working = () => selected !== null || over || busy.size > 0 || !!document.querySelector('dialog[open], body > [role="menu"]');
  const known = () => cameras();
  const camerasOf = (a) => { const have = known(); return (a.cameras || []).filter((c) => have.has(c)); };
  const turned = new Map(); // alarm id → which of its cameras the tile shows, counted from 0; forgotten with the tile
  /** The camera a tile shows: the first, or the one its camera button was pressed on to. */
  const cameraOf = (a) => { const cams = camerasOf(a); return cams[(turned.get(a.id) || 0) % (cams.length || 1)]; };
  const matches = (a) => view.allDefinitions || view.definitions.includes(String(a.definition || '').toLowerCase());

  // ---------- a tile

  function makeTile(alarmId) {
    const t = {
      prio: h('span', { class: 'aw-prio' }), name: h('span', { class: 'aw-name' }), age: h('span', { class: 'aw-age' }),
      media: h('div', { class: 'aw-media' }), cam: h('span', { class: 'aw-cam' }), moreText: h('span'), who: h('span', { class: 'aw-who' }),
      tools: h('span', { class: 'aw-tools' }), acts: h('span', { class: 'aw-acts' }), sign: '', toolSign: '', shows: '',
    };
    t.name.style.pointerEvents = 'auto'; // the head lets the pointer through, and the tip of the name needs it
    t.more = h('button', { class: 'aw-more', type: 'button' }, h('span', { class: 'aw-mi', prop: { innerHTML: ic('camera') } }), t.moreText);
    const sep = () => h('i', { class: 'aw-sep' });
    // All there is to press is one bar at the top right (owner's choice of three drafts, 2026-12-24): the time, the
    // alarm's next camera, PTZ and presets of the selected tile, the actions. The foot of the picture stays free.
    t.pic = h('div', { class: 'aw-pic' }, t.media, h('div', { class: 'aw-head' }, h('div', { class: 'aw-id' }, h('div', { class: 'aw-line' }, t.prio, t.name), t.who),
      h('div', { class: 'aw-bar' }, t.age, sep(), t.more, sep(), t.tools, sep(), t.acts)), t.cam);
    t.el = h('div', { class: 'aw-tile', role: 'group', tabindex: '-1', dataset: { id: alarmId } }, t.pic);
    // While the PTZ layer is open the wheel and the pointer are the camera's own.
    t.zoom = zoomer(t.pic, { picture: () => t.media.querySelector(':scope > .live > .live-pic'), fills: () => client.fit === 'fill', allowed: () => steer?.alarmId !== alarmId, onChange: sharpenAll });
    // The next camera of the alarm, in this tile.
    t.more.addEventListener('click', () => {
      const a = last.get(alarmId);
      const n = a ? camerasOf(a).length : 0;
      if (n < 2) return;
      turned.set(alarmId, ((turned.get(alarmId) || 0) + 1) % n);
      update();
    });
    t.el.addEventListener('click', (e) => { if (!e.target.closest('button')) choose(alarmId); });
    t.el.addEventListener('dblclick', (e) => { if (!e.target.closest('button, .ptz')) alarms.open(alarmId); });
    t.el.addEventListener('contextmenu', (e) => { e.preventDefault(); moreMenu(alarmId, e.clientX, e.clientY); });
    t.el.addEventListener('focus', () => { if (t.el.matches(':focus-visible')) choose(alarmId); });
    return t;
  }

  function button(alarmId, act, primary) {
    const [iconName, word] = ACTS[act];
    const b = h('button', { class: `aw-ib${primary ? ' primary' : ''}`, type: 'button', 'aria-label': word, 'data-tip': word, dataset: { act }, prop: { innerHTML: ic(iconName) } });
    b.addEventListener('click', (e) => {
      e.stopPropagation();
      if (act === 'more') { const r = b.getBoundingClientRect(); moreMenu(alarmId, r.left, r.bottom); } else run(alarmId, act);
    });
    b.addEventListener('dblclick', (e) => e.stopPropagation());
    return b;
  }

  function toolButton(alarmId, tool) {
    const [icon, word] = TOOLS[tool];
    const b = h('button', { class: 'aw-ib', type: 'button', 'aria-label': word, 'data-tip': word, dataset: { tool }, prop: { innerHTML: icon } });
    b.addEventListener('click', (e) => {
      e.stopPropagation();
      if (tool === 'ptz') { togglePtz(alarmId); return; }
      const cam = known().get(cameraOf(last.get(alarmId)));
      // Through the layer when it is open: its socket ends a move before the camera goes.
      if (cam) presetMenu(cam, b, (name) => steer?.alarmId === alarmId && !!steer.layer.go(name));
    });
    b.addEventListener('dblclick', (e) => e.stopPropagation());
    return b;
  }

  const endSteer = () => { steer?.layer.destroy(); steer = null; };
  /** The PTZ layer over the live picture of the selected tile, on and off. */
  function togglePtz(alarmId) {
    const was = steer?.alarmId === alarmId;
    endSteer();
    const cam = was ? null : liveCamera(alarmId);
    const p = cam ? players.get(cam.id) : null;
    if (p && p.owner === alarmId) {
      steer = { alarmId, camId: cam.id, layer: ptzLayer({ cameraId: cam.id, name: cam.name, picture: () => p.view.el.querySelector('canvas'), fills: () => client.fit === 'fill' }) };
      p.view.el.append(steer.layer.el);
      tiles.get(alarmId)?.zoom.reset(); // the camera is moved by what the whole picture shows
    }
    update();
  }

  function paintTile(t, alarmId) {
    const a = last.get(alarmId);
    const level = PRIORITY[a.priority?.level] || 'low';
    const cams = camerasOf(a);
    const age = ageWords(Date.now() - Date.parse(a.time));
    const who = whoWords(a);
    const cls = `aw-tile ${level}${selected === alarmId ? ' sel' : ''}${others(a) ? ' other' : ''}`;
    if (t.el.className !== cls) t.el.className = cls;
    set(t.prio, a.priority?.name || '');
    set(t.name, a.name || 'Alarm');
    const full = [a.name, a.source].filter(Boolean).join(' · ');
    if (t.name.getAttribute('data-tip') !== full) t.name.setAttribute('data-tip', full);
    set(t.age, [atWords(a.time), age].filter(Boolean).join(' · '));
    set(t.who, who);
    const at = (turned.get(alarmId) || 0) % (cams.length || 1);
    set(t.moreText, cams.length > 1 ? `${at + 1} / ${cams.length}` : '');
    const camName = known().get(cams[at])?.name || '';
    set(t.cam, camName); // of the still as of the live picture, shown as the Client Settings say (always, or on hover)
    const tip = cams.length > 1 ? `${camName}. Press for the next camera of this alarm.` : '';
    if ((t.more.getAttribute('data-tip') || '') !== tip) { t.more.setAttribute('data-tip', tip); t.more.setAttribute('aria-label', `Camera ${at + 1} of ${cams.length}, ${camName}: next camera`); }
    t.more.hidden = cams.length < 2;
    const label = [a.priority?.name, a.name, a.source, who].filter(Boolean).join(', ');
    if (t.el.getAttribute('aria-label') !== label) t.el.setAttribute('aria-label', label);
    const { acts, primary } = offered(a);
    // PTZ and presets of the selected tile, whose picture is live.
    const cam = selected === alarmId ? known().get(cams[at]) : null;
    const tools = cam?.live ? [cam.move ? 'ptz' : '', cam.preset ? 'preset' : ''].filter(Boolean) : [];
    const sign = `${acts.join()}|${primary}`;
    if (sign !== t.sign || tools.join() !== t.toolSign) {
      const had = t.acts.contains(document.activeElement) || t.tools.contains(document.activeElement);
      if (sign !== t.sign) fill(t.acts, ...acts.map((act) => button(alarmId, act, act === primary)));
      if (tools.join() !== t.toolSign) fill(t.tools, ...tools.map((tool) => toolButton(alarmId, tool)));
      t.sign = sign;
      t.toolSign = tools.join();
      if (had && !t.el.contains(document.activeElement)) t.el.focus({ preventScroll: true });
    }
    const steers = t.tools.querySelector('[data-tool="ptz"]');
    if (steers) { const on = steer?.alarmId === alarmId; steers.classList.toggle('on', on); steers.setAttribute('aria-pressed', String(on)); }
    for (const b of t.acts.children) b.disabled = busy.has(alarmId);
  }

  // ---------- pictures: a still, or live

  /** A tile that is live whatever its still: the selected one and the ones I have. */
  const worked = (alarmId) => { const a = last.get(alarmId); return selected === alarmId || (a.mine && a.state.level !== 1); };
  /** The camera a tile plays live, or null: a worked tile, and one that has no picture of its moment (yet). */
  function liveCamera(alarmId) {
    const a = last.get(alarmId);
    const cam = known().get(cameraOf(a));
    if (!cam || !cam.live) return null;
    // No still: the camera as it is now says more than words. A still that is asked again takes its place when it comes.
    return worked(alarmId) || stillOf(a).words ? cam : null;
  }

  const stillKey = (a) => { const at = Date.parse(a.time); const cam = cameraOf(a); return cam && Number.isFinite(at) ? `${cam}@${Math.round(at)}` : ''; };

  /** What a tile without a live picture shows: the still, or the words why there is none. */
  function stillOf(a) {
    const cam = known().get(cameraOf(a));
    if (!cam) return { words: 'No camera to show' };
    if (cam.playback === false) return { words: 'No picture: you may not play back this camera' };
    if (S.reason) return { words: 'No picture: a reason is asked before recordings are opened' };
    const key = stillKey(a);
    if (!key) return { words: 'No picture' };
    return stills.get(key) || { loading: true, key };
  }

  function paintStill(t, a) {
    const s = stillOf(a);
    const shows = s.src || s.words || 'loading';
    if (t.shows === shows) return;
    t.shows = shows;
    fill(t.media, s.src ? h('img', { class: 'aw-still', alt: '', src: s.src }) : h('div', { class: 'aw-words' }, s.words || 'Reading the picture'));
  }

  /** One still after the other (the service takes two at once and 120 a minute from one user). */
  async function nextStill() {
    if (dead || fetching || Date.now() < waitTill || document.hidden) return;
    let want = null;
    for (const alarmId of places) {
      const t = tiles.get(alarmId);
      if (!t || (worked(alarmId) && liveCamera(alarmId))) continue;
      const a = last.get(alarmId);
      const s = stillOf(a);
      if (s.loading || (s.again && Date.now() >= s.again)) { want = { a, key: stillKey(a), had: s }; break; }
    }
    if (!want) return;
    fetching = true;
    const [camera, time] = want.key.split('@');
    let got;
    try {
      got = { src: await asData(await getFile(`archive/search/picture?camera=${encodeURIComponent(camera)}&time=${time}`)) };
    } catch (e) {
      if (e.status === 429) got = null;
      else {
        // Final are only "you may not" and "nothing recorded" (the latter asked once more for a young alarm: the
        // recorder had not written it yet). Anything else passes (no answer, the network): asked again every minute.
        const final = e.status === 403 || (e.status === 404 && (want.had.again || Date.now() - Number(time) >= YOUNG));
        got = { words: e.status === 404 ? 'No picture of this moment' : `No picture: ${e.message}`, again: final ? 0 : Date.now() + (e.status === 404 ? 15000 : 60000) };
      }
    }
    fetching = false;
    if (dead) return;
    if (!got) { waitTill = Date.now() + 10000; return; }
    stills.set(want.key, got);
    if (stills.size > STILLS_MOST) stills.delete(stills.keys().next().value);
    update();
  }

  function endPlayer(cam) {
    const p = players.get(cam);
    if (!p) return;
    players.delete(cam);
    if (steer?.camId === cam) endSteer();
    for (const m of p.mirrors.values()) m.destroy();
    p.view.destroy();
    p.view.el.remove();
  }

  /** A zoomed tile asks its player for the pixels it shows. */
  const sharpenPlayer = (p) => p.view.sharpen(Math.max(1, ...p.ids.map((alarmId) => tiles.get(alarmId)?.zoom.z || 1)), client.fit === 'fill');
  function sharpenAll() { for (const p of players.values()) sharpenPlayer(p); }

  /** The live players of the tiles that want one: one stream a camera, the further tiles of it draw the same pictures. */
  function syncPlayers() {
    // The layer goes with the selection, and with another camera of the alarm.
    if (steer && (steer.alarmId !== selected || liveCamera(steer.alarmId)?.id !== steer.camId)) endSteer();
    const wanted = new Map(); // camera → { cam, ids }
    for (const alarmId of places) {
      if (!tiles.has(alarmId)) continue;
      const cam = liveCamera(alarmId);
      if (!cam) continue;
      if (!wanted.has(cam.id)) wanted.set(cam.id, { cam, ids: [] });
      wanted.get(cam.id).ids.push(alarmId);
    }
    for (const camId of [...players.keys()]) if (!wanted.has(camId)) endPlayer(camId);
    const playing = new Set();
    for (const [camId, { cam, ids }] of wanted) {
      let p = players.get(camId);
      const fresh = !p;
      if (fresh) players.set(camId, p = { view: liveView({ cameraId: camId, name: cam.name, size: 'tile', open: false }), owner: null, ids: [], mirrors: new Map() });
      // The selected tile has the player itself: a mirror of one that is scrolled out of sight stands still.
      const owner = ids.includes(selected) ? selected : ids.includes(p.owner) ? p.owner : ids[0];
      p.owner = owner;
      p.ids = ids;
      for (const [alarmId, m] of [...p.mirrors]) if (!ids.includes(alarmId) || alarmId === owner) { m.destroy(); m.el.remove(); p.mirrors.delete(alarmId); }
      for (const alarmId of ids) {
        const t = tiles.get(alarmId);
        let show = p.view.el;
        if (alarmId !== owner) {
          if (!p.mirrors.has(alarmId)) p.mirrors.set(alarmId, mirrorView(cam.name, () => p.view.el));
          show = p.mirrors.get(alarmId).el;
        }
        playing.add(alarmId);
        if (show.parentNode !== t.media) { fill(t.media, show); t.shows = 'live'; t.zoom.again(); }
      }
      sharpenPlayer(p);
      if (fresh) p.view.start(); // on the page by now, so that it measures its tile
    }
    for (const [alarmId, t] of tiles) {
      if (playing.has(alarmId)) continue;
      t.zoom.reset(); // a still is the whole picture
      paintStill(t, last.get(alarmId));
    }
  }

  // ---------- the wall

  function sayEmpty(heading, text = '', kind = '') {
    const sign = `${heading}|${text}|${kind}`;
    box.hidden = true;
    head.hidden = true;
    empty.hidden = false;
    if (empty.dataset.sign === sign) return;
    empty.dataset.sign = sign;
    fill(empty, h('ak-empty', { heading, text: text || null, kind: kind || null }));
  }

  function clearAll() {
    for (const camId of [...players.keys()]) endPlayer(camId);
    for (const t of tiles.values()) { t.zoom.destroy(); t.el.remove(); }
    tiles.clear();
    turned.clear();
    places = [];
    selected = null;
  }

  const bar = (cls, words, label, act) => h('div', { class: `aw-bar${cls}`, role: 'status' }, h('span', {}, words), label ? h('button', { class: 'pill tiny', type: 'button', onclick: act }, label) : null);
  let barsSign = '';
  function paintBars(list) {
    const sign = JSON.stringify(list.map(([cls, words, label]) => [cls, words, label]));
    if (sign === barsSign) return;
    barsSign = sign;
    fill(bars, ...list.map((b) => bar(...b)));
  }
  const highs = (list) => list.filter((a) => a.priority?.level === 1).length;

  /** `now`: put in order at once (new settings of the view). */
  function update({ now = false } = {}) {
    if (dead) return;
    if (working()) workedAt = Date.now();
    if (!view || !snap) { paintBars([]); sayEmpty(viewError ? 'The alarm view could not be read' : 'Reading the alarms', viewError, viewError ? 'error' : 'loading'); return; }
    if (!snap.loaded) { clearAll(); paintBars([]); sayEmpty(snap.trouble ? 'The alarms could not be read' : 'Reading the alarms', snap.trouble, snap.trouble ? 'error' : 'loading'); return; }
    const open = new Map(snap.open.map((a) => [a.id, a]));
    const mine = snap.open.filter(matches);
    const shown = mine.filter((a) => camerasOf(a).length);
    const without = mine.length - shown.length;
    for (const alarmId of places) if (open.has(alarmId)) last.set(alarmId, open.get(alarmId));
    for (const a of shown) last.set(a.id, a);
    const hold = !now && view.placing === 'calm' && Date.now() - workedAt < IDLE;
    const next = arrange(shown, { order: view.order, grid: view.grid, places, hold });
    places = next.places;

    const here = new Set(places.filter(Boolean));
    for (const [alarmId, t] of tiles) if (!here.has(alarmId)) { t.zoom.destroy(); t.el.remove(); tiles.delete(alarmId); turned.delete(alarmId); }
    for (const alarmId of last.keys()) if (!here.has(alarmId) && !open.has(alarmId)) last.delete(alarmId);
    for (const alarmId of here) if (!tiles.has(alarmId)) tiles.set(alarmId, makeTile(alarmId));
    // A selection ends with its alarm: no longer on the wall.
    if (selected && !here.has(selected)) selected = null;
    for (const alarmId of here) paintTile(tiles.get(alarmId), alarmId);

    const stamp = snap.readAt ? when(snap.readAt, 'time') : '';
    const lines = [];
    if (snap.trouble) lines.push([' bad', `The alarms could not be read.${stamp ? ` What is shown is from ${stamp}.` : ''}`]);
    if (next.more.length) {
      const n = next.more.length;
      lines.push(['', `${n} more ${n === 1 ? 'alarm does' : 'alarms do'} not fit${highs(next.more) ? `, ${highs(next.more)} High` : ''}`, 'Open the list', onPanel]);
    }
    paintBars(lines);

    if (!here.size) {
      for (const camId of [...players.keys()]) endPlayer(camId);
      places = [];
      const words = [without ? `${plural(without, 'open alarm')} ${without === 1 ? 'has' : 'have'} no camera` : '', stamp ? `Last read ${stamp}` : ''].filter(Boolean).join(' · ');
      if (snap.trouble) sayEmpty('The alarms could not be read', words, 'error');
      else sayEmpty(without ? 'No open alarms with a camera' : 'No open alarms', words);
      return;
    }
    empty.hidden = true;
    empty.dataset.sign = '';
    box.hidden = false;
    // The line over the wall is there only for what the wall cannot show.
    head.hidden = !snap.cut;
    set(note, snap.cut ? 'Only the newest alarms are here' : '');
    box.style.setProperty('--side', String(next.side));
    box.dataset.side = String(next.side);
    el.classList.toggle('small', next.side >= 5);
    // Only what changed its place is moved.
    const focused = document.activeElement;
    let slot = 0;
    for (const alarmId of places) {
      const want = alarmId ? tiles.get(alarmId).el : box.children[slot]?.classList.contains('aw-slot') ? box.children[slot] : h('div', { class: 'aw-slot' });
      if (box.children[slot] !== want) box.insertBefore(want, box.children[slot] || null);
      slot++;
    }
    while (box.children.length > slot) box.lastElementChild.remove();
    if (focused !== document.activeElement && box.contains(focused)) focused.focus({ preventScroll: true });
    // The one stop of the Tab key.
    const stop = selected || places.find(Boolean);
    for (const [alarmId, t] of tiles) t.el.tabIndex = alarmId === stop ? 0 : -1;
    syncPlayers();
    nextStill();
  }

  // ---------- choosing and doing

  function choose(alarmId) {
    if (selected === alarmId) return;
    selected = alarmId;
    workedAt = Date.now();
    update();
    if (alarmId) tiles.get(alarmId)?.el.focus({ preventScroll: true });
  }

  /** Does one action. It is sent by the alarm centre, which reads what changed before it is over. */
  async function run(alarmId, act, extra = {}) {
    const a = last.get(alarmId);
    if (!a || busy.has(alarmId)) return;
    // Busy from the first press: a second one while a question is still on its way opens no second question.
    busy.add(alarmId);
    update();
    try {
      // The close with its question, as the alarm centre asks it.
      if (act === 'clear') await alarms.clear(a);
      else if (act === 'takeover' || (act === 'accept' && a.assignedTo && !a.mine)) {
        // Somebody else's, or New and meant for somebody else: asked first.
        const name = person(a.assignedTo);
        await confirmDialog(`${name} has this alarm. It is yours then, and set to In progress.`, { title: `Take over “${a.name || 'Alarm'}” from ${name}?`, ok: 'Take over', run: () => alarms.act(a, 'accept', { takeOver: true }) });
      } else await alarms.act(a, SENT[act], extra);
    } catch (e) { if (!dead) toast(e.message, { kind: 'bad' }); }
    busy.delete(alarmId);
    workedAt = Date.now();
    update();
    const t = tiles.get(alarmId);
    if (t && document.activeElement === document.body) t.el.focus({ preventScroll: true });
  }

  /** A comment first, then the action. */
  function withComment(alarmId, title, ok, action) {
    const a = last.get(alarmId);
    const field = h('ak-field', { label: 'Comment', rows: '3', maxlength: '1000' });
    formDialog({ title: `${title} “${a.name || 'Alarm'}”`, body: [field], enter: false, primary: { label: ok, run: async () => {
      const comment = String(field.value || '').trim();
      if (!comment) throw new Error('Write the comment first.');
      await alarms.act(a, action, { comment });
    } } });
  }

  function moreMenu(alarmId, x, y) {
    const a = last.get(alarmId);
    if (!a) return;
    const { acts } = offered(a);
    // Give back of somebody else's alarm, or of nobody's that is In progress, is an administrator's (the service refuses others).
    const adminBack = S.admin && !acts.includes('giveback') && a.state.level !== 1;
    const priorities = alarms.priorityMenu(a);
    menuAt(x, y, [
      { label: 'Open the alarm', key: 'Enter', run: () => alarms.open(alarmId) },
      alarms.playable(a).length ? { label: 'Open in the Archive', run: () => alarms.toArchive(a) } : null,
      { sep: true },
      { label: 'Assign to…', run: () => alarms.assign(a) },
      priorities.length ? { label: 'Priority', items: priorities } : null,
      { label: 'Comment…', run: () => withComment(alarmId, 'Comment on', 'Comment', 'comment') },
      acts.includes('hold') ? { label: 'Hold with a comment…', run: () => withComment(alarmId, 'Hold', 'Hold', 'hold') } : null,
      acts.includes('giveback') || adminBack ? { label: 'Give back with a comment…', run: () => withComment(alarmId, 'Give back', 'Give back', 'giveback') } : null,
      adminBack ? { label: 'Give back', run: () => run(alarmId, 'giveback') } : null,
    ].filter(Boolean), a.name || 'Alarm');
  }

  // ---------- keys

  /** The alarm one step beside, above or below the selected one; `by` is -1 or 1, `down` for rows. */
  function step(by, down) {
    const squares = [...box.children];
    const columns = squares.filter((s) => s.offsetTop === squares[0].offsetTop).length || 1;
    const from = squares.indexOf(tiles.get(selected)?.el);
    if (from < 0) { choose(places.find(Boolean) || null); return; }
    const jump = down ? by * columns : by;
    for (let i = from + jump; i >= 0 && i < squares.length; i += jump) {
      if (tiles.has(squares[i].dataset.id)) { choose(squares[i].dataset.id); return; }
    }
  }

  function onKey(e) {
    if (dead || e.ctrlKey || e.altKey || e.metaKey || !el.offsetParent || box.hidden) return;
    if (document.querySelector('dialog[open], body > [role="menu"]')) return;
    const at = e.target;
    if (at !== document.body && !el.contains(at)) return;
    if (at.closest?.('.ptz')) return; // the keys of the PTZ layer are the camera's
    // A key on a button of another tile is meant for that tile.
    const on = at.closest?.('.aw-tile')?.dataset.id;
    if (on && on !== selected && tiles.has(on) && (KEYS[String(e.key).toLowerCase()] || isMenuKey(e))) choose(on);
    if (at.closest?.('input, textarea, select, [contenteditable]')) return;
    const arrow = { ArrowLeft: [-1, false], ArrowRight: [1, false], ArrowUp: [-1, true], ArrowDown: [1, true] }[e.key];
    const act = KEYS[String(e.key).toLowerCase()];
    if (arrow) step(...arrow);
    else if (e.key === 'Escape' && selected && tiles.get(selected).zoom.z > 1) tiles.get(selected).zoom.reset();
    else if (e.key === 'Escape' && selected) { choose(null); el.focus({ preventScroll: true }); }
    else if ((e.key === 'Enter' || e.key === ' ') && at.closest?.('button')) return; // the button's own
    else if (e.key === 'Enter' && selected) alarms.open(selected);
    else if (selected && isMenuKey(e)) { const r = tiles.get(selected).el.getBoundingClientRect(); moreMenu(selected, r.left + 40, r.top + 40); }
    else if (selected && act && !e.shiftKey && !e.repeat && offered(last.get(selected)).acts.includes(act)) run(selected, act);
    else return;
    e.preventDefault();
  }
  // Before a menu hears it: the Escape that closes a menu does not also take the selection away.
  document.addEventListener('keydown', onKey, true);

  // ---------- reading

  let viewTimer = 0;
  async function readView() {
    clearTimeout(viewTimer);
    if (dead) return;
    if (!view || !document.hidden) {
      try {
        const r = await get('viewing/alarmviews');
        if (dead) return;
        const found = (r.items || []).find((v) => String(v.id).toLowerCase() === id);
        if (!found) { onGone(); return; }
        const was = view;
        view = { ...found, definitions: (found.definitions || []).map((d) => String(d).toLowerCase()) };
        viewError = '';
        onName(found.name);
        // New settings apply at once, on a wall that is being worked on too.
        const sign = (v) => JSON.stringify([v.order, v.placing, v.grid, v.allDefinitions, v.definitions]);
        update({ now: !!was && sign(was) !== sign(view) });
      } catch (e) {
        if (dead) return;
        viewError = e.message;
        if (!view) update();
      }
    }
    viewTimer = setTimeout(readView, view ? VIEW_EVERY : 5000);
  }

  // The settings of this browser for the cells of the Viewing mode (client.js), as classes: no player is touched.
  const dress = () => {
    el.classList.toggle('dots', client.dots);
    el.classList.toggle('fills', client.fit === 'fill');
    el.classList.toggle('name-hover', client.name === 'hover');
    sharpenAll();
  };
  const undress = onClient(dress);
  dress();
  update();
  const unwatch = alarms.watch((s) => { snap = s; update(); });
  const timer = setInterval(() => { if (!document.hidden) update(); }, EVERY);
  readView();

  return {
    el,
    // What `arrange` placed: an alarm the view filters out, one without a camera and one that does not fit have no tile.
    shows: (alarmId) => places.includes(alarmId),
    destroy() {
      if (dead) return;
      dead = true;
      clearInterval(timer);
      clearTimeout(viewTimer);
      document.removeEventListener('keydown', onKey, true);
      undress();
      unwatch();
      clearAll();
      el.remove();
    },
  };
}
