// An alarm view in the Viewing mode (the settings are alarmviews.js, api\alarmviews.rs): a wall of tiles, one for each
// open alarm with a camera. The alarms come from the alarm centre the mode already runs (alarms.js), which also sends what
// is done to them: the wall reads no alarm list of its own. A tile shows a still of the moment of the alarm; the selected
// one and the ones the user has play live. Which alarm stands where is `arrange`, a function of its arguments alone.
//
//   alarmWall(id, { alarms, cameras, onPanel, onName, onGone })
//     .el         the wall
//     .destroy()  ends its players, timers and listeners
import { h, fill, ic, when, toast, plural } from './util.js';
import { get, getFile } from './api.js';
import { S, onReset } from './state.js';
import { confirmDialog, formDialog, menuAt, isMenuKey } from './ui.js';
import { liveView, mirrorView } from './live.js';
import { client, onClient } from './client.js';
import { PRIORITY, person } from './alarms.js';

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
 * `grid` the largest grid of the view; `hold` while somebody works on a calm wall: nothing changes place, the grid keeps
 * its size, and an alarm that comes takes a free square or waits.
 * Answers { places, side, waiting (they would be on the wall in order), more (they do not fit), top (the order) }.
 */
export function arrange(alarms, { order, grid, places = [], hold = false }) {
  const sorted = inOrder(alarms, order);
  const top = sorted.slice(0, grid * grid);
  const more = sorted.slice(grid * grid);
  if (!hold || !places.some(Boolean)) {
    const side = sideFor(top.length, grid);
    const next = Array.from({ length: side * side }, (_, i) => top[i]?.id ?? null);
    return { places: next, side, waiting: [], more };
  }
  const side = Math.round(Math.sqrt(places.length));
  const next = [...places];
  const waiting = [];
  for (const a of top) {
    if (next.includes(a.id)) continue;
    const free = next.indexOf(null);
    if (free < 0) waiting.push(a);
    else next[free] = a.id;
  }
  // One that stands on the wall is not among those that do not fit, wherever it now is in the order.
  return { places: next, side, waiting, more: more.filter((a) => !next.includes(a.id)) };
}

// ---------- the pictures of the moment of an alarm

const stills = new Map(); // "camera@milliseconds" → { src } | { words, again }
onReset(() => stills.clear());

const asData = (blob) => new Promise((done, failed) => { const r = new FileReader(); r.onload = () => done(r.result); r.onerror = () => failed(new Error('The picture could not be read.')); r.readAsDataURL(blob); });

// ---------- the actions of a tile

const ACTS = { accept: ['tick', 'Accept'], hold: ['pause', 'Hold'], resume: ['play', 'Resume'], giveback: ['undo', 'Give back'], clear: ['done', 'Clear'], takeover: ['user', 'Take over'], more: ['more', 'More'] };
const SENT = { accept: 'accept', hold: 'hold', resume: 'acknowledge', giveback: 'giveback' };
const KEYS = { a: 'accept', h: 'hold', r: 'resume', g: 'giveback', c: 'clear' };

/** Somebody else has it: not New (that is free for whoever takes it), assigned, and not to me. */
const others = (a) => !!a.assignedTo && !a.mine && a.state.level !== 1;

/** The actions a tile offers, and the next sensible step among them. */
export function offered(a) {
  if (others(a)) return { acts: ['takeover', 'more'], primary: 'takeover' };
  if (a.state.level === 9) return a.assignedTo ? { acts: ['resume', 'giveback', 'clear', 'more'], primary: 'resume' } : { acts: ['accept', 'resume', 'clear', 'more'], primary: 'resume' };
  if (a.state.level !== 1 && a.mine) return { acts: ['hold', 'giveback', 'clear', 'more'], primary: 'clear' };
  return { acts: ['accept', 'hold', 'clear', 'more'], primary: 'accept' };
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
  const last = new Map(); // alarm id → the alarm as last seen open: a closed one keeps its place with it
  const players = new Map(); // camera id → { view, owner, mirrors: Map(alarm id → mirror) }

  const count = h('strong', { class: 'aw-count' });
  const note = h('span', { class: 'sec' });
  const head = h('div', { class: 'aw-top' }, count, note);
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
      media: h('div', { class: 'aw-media' }), tag: h('span', { class: 'aw-tag' }), more: h('button', { class: 'aw-more', type: 'button' }),
      who: h('span', { class: 'aw-who' }), acts: h('span', { class: 'aw-acts' }), sign: '', shows: '',
    };
    t.el = h('div', { class: 'aw-tile', role: 'group', tabindex: '-1', dataset: { id: alarmId } },
      h('div', { class: 'aw-pic' }, t.media, h('div', { class: 'aw-head' }, t.prio, t.name, t.age), t.tag, t.more, h('div', { class: 'aw-foot' }, t.who, t.acts)));
    // The next camera of the alarm, in this tile.
    t.more.addEventListener('click', () => {
      const a = last.get(alarmId);
      const n = a ? camerasOf(a).length : 0;
      if (n < 2 || t.closed) return;
      turned.set(alarmId, ((turned.get(alarmId) || 0) + 1) % n);
      update();
    });
    t.el.addEventListener('click', (e) => { if (!e.target.closest('button')) choose(alarmId); });
    t.el.addEventListener('dblclick', (e) => { if (!e.target.closest('button') && !t.closed) alarms.open(alarmId); });
    t.el.addEventListener('contextmenu', (e) => { e.preventDefault(); if (!t.closed) moreMenu(alarmId, e.clientX, e.clientY); });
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

  function paintTile(t, alarmId, closed) {
    const a = last.get(alarmId);
    t.closed = closed;
    const level = PRIORITY[a.priority?.level] || 'low';
    const cams = camerasOf(a);
    const age = ageWords(Date.now() - Date.parse(a.time));
    const who = closed ? 'Closed' : whoWords(a);
    const cls = `aw-tile ${level}${selected === alarmId ? ' sel' : ''}${!closed && others(a) ? ' other' : ''}${closed ? ' closed' : ''}`;
    if (t.el.className !== cls) t.el.className = cls;
    set(t.prio, a.priority?.name || '');
    set(t.name, a.name || 'Alarm');
    t.name.title = [a.name, a.source].filter(Boolean).join(' · ');
    set(t.age, closed ? '' : [atWords(a.time), age].filter(Boolean).join(' · '));
    set(t.who, who);
    const at = (turned.get(alarmId) || 0) % (cams.length || 1);
    set(t.more, cams.length > 1 ? `Camera ${at + 1} of ${cams.length}` : '');
    const camName = known().get(cams[at])?.name || '';
    const tip = cams.length > 1 ? `${camName}. Press for the next camera of this alarm.` : '';
    if (t.more.title !== tip) { t.more.title = tip; t.more.setAttribute('aria-label', `Camera ${at + 1} of ${cams.length}, ${camName}: next camera`); }
    t.more.hidden = cams.length < 2;
    const label = [a.priority?.name, a.name, a.source, who].filter(Boolean).join(', ');
    if (t.el.getAttribute('aria-label') !== label) t.el.setAttribute('aria-label', label);
    const { acts, primary } = closed ? { acts: [], primary: '' } : offered(a);
    const sign = `${acts.join()}|${primary}`;
    if (sign !== t.sign) {
      t.sign = sign;
      const had = t.acts.contains(document.activeElement);
      fill(t.acts, ...acts.map((act) => button(alarmId, act, act === primary)));
      if (had) t.el.focus({ preventScroll: true });
    }
    for (const b of t.acts.children) b.disabled = busy.has(alarmId);
  }

  // ---------- pictures: a still, or live

  /** The camera a tile plays live, or null: the selected tile and the ones I have. */
  function liveCamera(alarmId) {
    const a = last.get(alarmId);
    if (tiles.get(alarmId)?.closed || !(selected === alarmId || (a.mine && a.state.level !== 1))) return null;
    const cam = known().get(cameraOf(a));
    return cam && cam.live ? cam : null;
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
    const s = t.closed ? { words: 'Closed' } : stillOf(a);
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
      if (!t || t.closed || liveCamera(alarmId)) continue;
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
    for (const m of p.mirrors.values()) m.destroy();
    p.view.destroy();
    p.view.el.remove();
  }

  /** The live players of the tiles that want one: one stream a camera, the further tiles of it draw the same pictures. */
  function syncPlayers() {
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
      if (fresh) players.set(camId, p = { view: liveView({ cameraId: camId, name: cam.name, size: 'tile', open: false }), owner: null, mirrors: new Map() });
      // The selected tile has the player itself: a mirror of one that is scrolled out of sight stands still.
      const owner = ids.includes(selected) ? selected : ids.includes(p.owner) ? p.owner : ids[0];
      p.owner = owner;
      for (const [alarmId, m] of [...p.mirrors]) if (!ids.includes(alarmId) || alarmId === owner) { m.destroy(); m.el.remove(); p.mirrors.delete(alarmId); }
      for (const alarmId of ids) {
        const t = tiles.get(alarmId);
        let show = p.view.el;
        if (alarmId !== owner) {
          if (!p.mirrors.has(alarmId)) p.mirrors.set(alarmId, mirrorView(cam.name, () => p.view.el));
          show = p.mirrors.get(alarmId).el;
        }
        playing.add(alarmId);
        if (show.parentNode !== t.media) { fill(t.media, show); t.shows = 'live'; }
      }
      p.view.sharpen(1, client.fit === 'fill');
      if (fresh) p.view.start(); // on the page by now, so that it measures its tile
    }
    for (const [alarmId, t] of tiles) {
      const on = playing.has(alarmId);
      const a = last.get(alarmId);
      set(t.tag, on ? 'LIVE' : '');
      t.tag.classList.toggle('now', on);
      t.tag.hidden = !t.tag.textContent;
      if (!on) paintStill(t, a);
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
    for (const t of tiles.values()) t.el.remove();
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

  /** `now`: put in order at once ("Show"). */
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
    for (const [alarmId, t] of tiles) if (!here.has(alarmId)) { t.el.remove(); tiles.delete(alarmId); turned.delete(alarmId); }
    for (const alarmId of last.keys()) if (!here.has(alarmId) && !open.has(alarmId)) last.delete(alarmId);
    for (const alarmId of here) if (!tiles.has(alarmId)) tiles.set(alarmId, makeTile(alarmId));
    // A selection ends with its alarm: closed, or no longer on the wall.
    if (selected && (!here.has(selected) || !open.has(selected))) selected = null;
    for (const alarmId of here) paintTile(tiles.get(alarmId), alarmId, !open.has(alarmId));

    const stamp = snap.readAt ? when(snap.readAt, 'time') : '';
    const lines = [];
    if (snap.trouble) lines.push([' bad', `The alarms could not be read.${stamp ? ` What is shown is from ${stamp}.` : ''}`]);
    if (next.waiting.length) {
      const n = next.waiting.length;
      lines.push([' wait', `${n} new${highs(next.waiting) ? `, ${highs(next.waiting)} High` : ''} ${n === 1 ? 'is' : 'are'} waiting`, 'Show', () => update({ now: true })]);
    }
    if (next.more.length) {
      const n = next.more.length;
      lines.push(['', `${n} more ${n === 1 ? 'alarm does' : 'alarms do'} not fit${highs(next.more) ? `, ${highs(next.more)} High` : ''}`, 'Open the list', onPanel]);
    }
    paintBars(lines);
    const notes = [without ? `${without} without a camera` : '', snap.cut ? 'only the newest alarms are here' : ''].filter(Boolean).join(' · ');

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
    head.hidden = false;
    set(count, `${mine.length} open`);
    set(note, notes);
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
    if (alarmId && tiles.get(alarmId)?.closed) alarmId = null;
    if (selected === alarmId) return;
    selected = alarmId;
    workedAt = Date.now();
    update();
    if (alarmId) tiles.get(alarmId)?.el.focus({ preventScroll: true });
  }

  /** Does one action. It is sent by the alarm centre, which reads what changed before it is over. */
  async function run(alarmId, act, extra = {}) {
    const a = last.get(alarmId);
    if (!a || busy.has(alarmId) || tiles.get(alarmId)?.closed) return;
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
    if (from < 0) { choose(places.find((x) => x && !tiles.get(x).closed) || null); return; }
    const jump = down ? by * columns : by;
    for (let i = from + jump; i >= 0 && i < squares.length; i += jump) {
      const t = tiles.get(squares[i].dataset.id);
      if (t && !t.closed) { choose(squares[i].dataset.id); return; }
    }
  }

  function onKey(e) {
    if (dead || e.ctrlKey || e.altKey || e.metaKey || !el.offsetParent || box.hidden) return;
    if (document.querySelector('dialog[open], body > [role="menu"]')) return;
    const at = e.target;
    if (at !== document.body && !el.contains(at)) return;
    // A key on a button of another tile is meant for that tile.
    const on = at.closest?.('.aw-tile')?.dataset.id;
    if (on && on !== selected && tiles.has(on) && !tiles.get(on).closed && (KEYS[String(e.key).toLowerCase()] || isMenuKey(e))) choose(on);
    if (at.closest?.('input, textarea, select, [contenteditable]')) return;
    const arrow = { ArrowLeft: [-1, false], ArrowRight: [1, false], ArrowUp: [-1, true], ArrowDown: [1, true] }[e.key];
    const act = KEYS[String(e.key).toLowerCase()];
    if (arrow) step(...arrow);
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
    for (const p of players.values()) p.view.sharpen(1, client.fit === 'fill');
  };
  const undress = onClient(dress);
  dress();
  update();
  const unwatch = alarms.watch((s) => { snap = s; update(); });
  const timer = setInterval(() => { if (!document.hidden) update(); }, EVERY);
  readView();

  return {
    el,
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
