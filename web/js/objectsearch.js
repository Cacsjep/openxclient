// Object search in the Archive (AGENTS.md 4.5.5): a model the administrator uploaded looks at the key frames one camera recorded
// and marks where it saw the chosen kinds of object, in the whole picture or in an area drawn on it. The work is the worker's
// (objects-worker.js; the runtime is loaded there alone); here are the button, its card, the drawing of the area, the progress,
// the boxes over the picture that plays and the finds on the timeline, which shares its one place for finds with Metadata search (metasearch.js).
import { h, fill, svg, ic, toast, when, keep, kept, plural, byNameOf } from './util.js';
import { get, report } from './api.js';
import { openPopup } from '../kit/kit.js';
import { S, onReset } from './state.js';
import { heldReason } from './reasons.js';
import { client } from './client.js';
import { COCO, joinAt, keepSeen, nearest } from './detect.js';
import { picker } from './picker.js';
import { cleared, drawBox } from './metaboxes.js';
import { cutMask } from './privacy.js';
import { sv, areaNode, draftNode } from './mapareas.js';
import { AREA_COLOURS } from './mapmath.js';
import { framed, lengthOf, nextFind } from './metasearch.js';

/** A magnifier in the corners of a picture. */
export const SEARCH = svg('M17,22V20H20V17H22V20.5C22,21.3 21.3,22 20.5,22H17M7,22H3.5C2.7,22 2,21.3 2,20.5V17H4V20H7V22M17,2H20.5C21.3,2 22,2.7 22,3.5V7H20V4H17V2M7,2V4H4V7H2V3.5C2,2.7 2.7,2 3.5,2H7M10.5,6C13,6 15,8 15,10.5C15,11.4 14.8,12.2 14.3,12.9L17.6,16.2L16.2,17.6L12.9,14.3C12.2,14.8 11.4,15 10.5,15C8,15 6,13 6,10.5C6,8 8,6 10.5,6M10.5,8A2.5,2.5 0 0,0 8,10.5A2.5,2.5 0 0,0 10.5,13A2.5,2.5 0 0,0 13,10.5A2.5,2.5 0 0,0 10.5,8Z');
const SPEED = 'oxc.objects.speed'; // what this browser measured in its last search: { perSecond, engine }
const chosenKey = () => `oxc.objects.chosen.${String(S.user || '').toLowerCase()}`; // the kinds looked for, per user
const LONGEST = 7 * 86400000;
const CORNERS = 64;
const CLOSE = 10; // px: a press this near the first corner finishes the area
const USUAL = ['person', 'car', 'truck', 'bus', 'bicycle']; // of the COCO kinds: on top of their list, in this order

/** The worker of Object Tools: the only place the model runtime is loaded in. */
export const objectsWorker = () => new Worker('/js/objects-worker.js', { type: 'module' });

let asking = null; // what the service says of Object Tools: asked once per sign-in
const watchers = new Set(); // told when the settings page changed Object Tools
export const onObjectTools = (fn) => { watchers.add(fn); };
/** Reads `viewing/objecttools` again the next time: the settings page changed it. */
export const forgetObjectTools = () => { asking = null; for (const fn of watchers) fn(); };
/** What the service says of Object Tools: { on, etag, kind, size, kinds }. */
export function objectTools(again = false) {
  if (again || !asking) {
    const mine = get('viewing/objecttools');
    asking = mine;
    mine.catch(() => { if (asking === mine) asking = null; });
  }
  return asking;
}

/** The model as the worker is told of it, of an answer of `objectTools`. */
export const modelWord = ({ etag, kind, size, kinds }) => ({ url: '/api/viewing/objecttools/model', etag, kind, size, kinds });

const searches = new Set();
onReset(() => { asking = null; for (const one of searches) one.reset(); });

/** The name of a kind of a model with `count` kinds: the COCO list's where it has as many. */
export const kindName = (i, count) => {
  const name = count === COCO.length ? COCO[i] : '';
  return name ? name[0].toUpperCase() + name.slice(1) : `Kind ${i + 1}`;
};

export function chosenKinds(count) {
  let list = null;
  try { list = JSON.parse(kept(chosenKey(), 'null')); } catch { /* not ours */ }
  return new Set(Array.isArray(list) ? list.filter((i) => Number.isInteger(i) && i >= 0 && i < count) : [0]);
}
export const keepKinds = (wanted) => keep(chosenKey(), JSON.stringify([...wanted]));

/** How sure the model has to be, in per cent: `changed(number)` while it is moved. */
export function sureSlider(value, changed) {
  const slider = h('ak-slider', { label: 'The model is at least this sure', min: '10', max: '95', step: '5', unit: '%', value: String(value) });
  slider.addEventListener('input', (e) => changed(Number(e.target.value)));
  return slider;
}

/**
 * A card with a field of the kinds (`kinds()` answers it, or null) as a popup: Escape closes the open list alone. Answers
 * how to close it.
 */
export function popWithKinds(el, anchor, kinds, { onClose, ...options }) {
  // Added before the card's popup, whose own Escape would close the card with the list.
  const escape = (e) => {
    if (e.key !== 'Escape' || !kinds()?.open) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    kinds().shut(true);
  };
  const done = () => removeEventListener('keydown', escape, true);
  addEventListener('keydown', escape, true);
  const hide = openPopup(el, anchor, { ...options, onClose: () => { done(); onClose(); } });
  return () => { done(); hide(); };
}

/** The field the kinds are chosen in: it looks as a select and opens the one picker. `wanted` (numbers) is changed in place. */
export function kindSelect(count, wanted, changed) {
  const all = Array.from({ length: count }, (_, i) => ({ id: String(i), name: kindName(i, count) }));
  const usual = count === COCO.length ? USUAL.map((name) => all[COCO.indexOf(name)]) : [];
  const rest = all.filter((k) => !usual.includes(k));
  if (usual.length) rest.sort(byNameOf); // "Kind 2" … stay in the model's order
  const field = h('button', { class: 'ak-fb ak-sel', type: 'button', 'aria-haspopup': 'listbox', 'aria-expanded': 'false', prop: { innerHTML: `<span class="ak-sv"></span>${ic('down', 'ak-chev')}` } });
  const say = () => {
    const names = [...usual, ...rest].filter((k) => wanted.has(Number(k.id))).map((k) => k.name);
    const text = !names.length ? 'Choose what to look for' : names.length > 2 ? `${names[0]} +${names.length - 1}` : names.join(', ');
    const shown = field.querySelector('.ak-sv');
    shown.textContent = text;
    shown.classList.toggle('ak-ph', !names.length);
    field.setAttribute('aria-label', `What to look for: ${text}`);
  };
  let list = null; // while it is open
  /** Closes the list; `back`: the focus goes to the field. */
  const shut = (back) => {
    if (!list) return;
    const { panel, hide, pick } = list;
    list = null;
    hide();
    pick.stop();
    panel.remove();
    field.setAttribute('aria-expanded', 'false');
    if (back) field.focus();
  };
  const open = () => {
    const picked = new Set([...wanted].map(String));
    const pick = picker({ items: rest, top: () => usual, divide: true, tickAll: false, sort: false, picked, label: 'What to look for', placeholder: 'Find a kind…', empty: 'No kind matches.', confirm: () => shut(true),
      change: () => { wanted.clear(); for (const id of picked) wanted.add(Number(id)); say(); changed(); } });
    const panel = h('div', { class: 'ak-list os-kinds' }, pick.el);
    // Inside the card: a press on the list is one on the card too, which stays open.
    field.after(panel);
    list = { panel, pick, hide: openPopup(panel, field, { match: true, onClose: () => shut(false) }) };
    field.setAttribute('aria-expanded', 'true');
    // Narrowed or widened by the search: put on its field again.
    panel.addEventListener('input', () => window.dispatchEvent(new Event('resize')));
    panel.addEventListener('keydown', (e) => {
      if (e.key === 'Tab') shut(true); // and Tab goes on from the field
      else if (e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) e.stopPropagation(); // a letter typed on the list is not a key of the page
    });
    pick.focus();
  };
  field.addEventListener('click', () => (list ? shut(true) : open()));
  field.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowDown') return;
    e.preventDefault();
    e.stopPropagation();
    if (list) list.pick.focus(); else open();
  });
  say();
  return { field, shut, get open() { return !!list; } };
}

function lastSpeed() {
  let v = null;
  try { v = JSON.parse(kept(SPEED, 'null')); } catch { /* not ours */ }
  return v?.perSecond > 0 ? v : null;
}

const number = (n) => (n < 100 ? n : Number(n.toPrecision(2))).toLocaleString();
/** "about 40 seconds", "about 2 minutes", "about 1 hour 20 minutes" */
function roughly(seconds) {
  if (seconds < 90) return `about ${Math.max(5, Math.round(seconds / 5) * 5)} seconds`;
  const m = Math.round(seconds / 60);
  if (m < 90) return `about ${m} minutes`;
  return `about ${plural(Math.floor(m / 60), 'hour')}${m % 60 ? ` ${plural(m % 60, 'minute')}` : ''}`;
}

/** The time within `from` to `to` that a list of spans covers. */
const within = (spans, from, to) => spans.reduce((sum, [a, z]) => sum + Math.max(0, Math.min(to, z) - Math.max(from, a)), 0);

/** The whole picture of a cell within its box (or `within`), or null while there is none; the digital zoom is in the canvas's own rectangle. */
export function pictureIn(c, within = c?.box) {
  const live = c?.box.querySelector(':scope > .live');
  const canvas = live?.querySelector(':scope > .live-pic');
  if (!canvas || live.dataset.shows !== 'pic' || !canvas.width || !canvas.height) return null;
  const r = canvas.getBoundingClientRect();
  const b = within.getBoundingClientRect();
  const k = Math.min(r.width / canvas.width, r.height / canvas.height);
  const [w, ht] = client.fit === 'fill' ? [r.width, r.height] : [canvas.width * k, canvas.height * k];
  if (!w || !ht) return null;
  return { x: r.left - b.left + (r.width - w) / 2, y: r.top - b.top + (r.height - ht) / 2, w, h: ht };
}

/** The place of a pointer in cell `c` as fractions of its picture, with whether it is near a corner `q`; null without a picture. */
export function placeIn(c, e) {
  const p = pictureIn(c);
  if (!p) return null;
  const b = c.box.getBoundingClientRect();
  const [x, y] = [e.clientX - b.left, e.clientY - b.top];
  const one = (v) => Math.min(1, Math.max(0, v));
  return { at: [one((x - p.x) / p.w), one((y - p.y) / p.h)], near: (q) => Math.hypot(p.x + q[0] * p.w - x, p.y + q[1] * p.h - y) <= CLOSE };
}

/**
 * Corners put down on a picture, taken by the element `on` that lies over it: a press puts one down; a press on the first, Enter
 * or the last one allowed finishes; Backspace takes one back; Escape cancels. `at(e, draft)` answers `placeIn`, `changed()` is
 * called after a corner or the pointer moved, `done(draft, kept, ...more)` when it ended. `start({ least, most, … })` begins:
 * the draft holds what it was given, with `points` and `cur`. `end(keep, ...more)` ends it from outside.
 */
export function pointDrawing(on, { at, changed, done }) {
  let draft = null;
  const end = (keepIt, ...more) => {
    if (!draft) return;
    const d = draft;
    draft = null;
    document.removeEventListener('keydown', key, true);
    done(d, keepIt && d.points.length >= d.least, ...more);
  };
  // Before the keys of the page: Escape would leave the enlarged picture, Enter would do so too.
  function key(e) {
    if (!on.getClientRects().length) { end(false, false); return; } // out of sight
    if (!['Escape', 'Enter', 'Backspace'].includes(e.key) || e.target.closest?.('input, textarea, dialog, [role="menu"]')) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') end(false);
    else if (e.key === 'Enter') { if (draft.points.length >= draft.least) end(true); } else { draft.points = draft.points.slice(0, -1); changed(); }
  }
  on.addEventListener('pointerdown', (e) => {
    e.stopPropagation(); // neither the cell nor its zoom has this press
    if (!draft || e.button !== 0) return;
    e.preventDefault();
    on.focus();
    const p = at(e, draft);
    if (!p) return;
    if (draft.points.length > 2 && p.near(draft.points[0])) { end(true); return; }
    if (draft.points.length && p.near(draft.points[draft.points.length - 1])) return;
    draft.points = [...draft.points, p.at];
    if (draft.points.length >= draft.most) end(true); else changed();
  });
  on.addEventListener('pointermove', (e) => { if (!draft) return; draft.cur = at(e, draft)?.at || null; changed(); });
  for (const kind of ['click', 'dblclick']) on.addEventListener(kind, (e) => { e.stopPropagation(); e.preventDefault(); });
  return {
    get draft() { return draft; },
    start(what) {
      draft = { least: 3, most: CORNERS, ...what, points: [], cur: null };
      document.addEventListener('keydown', key, true);
      changed();
      on.focus();
    },
    end,
  };
}

/**
 * `camera()` is the one camera the Archive shows ({id, name}) when the user may play it, else null; `cell(id)` the cell that shows
 * it; `rows()` the rows of the timeline; `goTo(ids, time)` as in Metadata search, `changed()` as there, `starting()` ends the
 * other search. `button`, `progress` and `stop` stand in the row of the controls; `of(line)` and `follow()` as in Metadata search,
 * `paint()` when the camera shown may be another one, `destroy()` when the Viewing mode is left.
 */
export function objectSearch({ camera, cell, rows, goTo, changed, starting }) {
  let line = null;
  let info = null; // the last answer of `viewing/objecttools`
  let run = null; // the search shown: what was asked and what came of it; `running`, with its `worker`, which reads it in `parts`
  let finds = new Map(); // id → find
  let joined = new Map(); // id of a find that was joined to another at a border → that one's id
  let seen = []; // the finds by time
  let sure = 50;
  let step = 1; // 2: every other key frame is looked at
  const areas = new Map(); // camera → the corners drawn
  const every = new Map(); // camera → ms between its key frames, as a search found them
  let card = null; // the open card: { camera, follow, close }
  let broken = ''; // why the model could not be loaded, shown by the card instead of the form
  let hopped = null;
  let drew = false; // the timeline shows our finds
  let frame = 0;
  let laid = ''; // what the drawing over the picture was made of
  const over = h('canvas', { class: 'live-boxes', 'aria-hidden': 'true' }); // the boxes over the picture that plays
  let boxed = []; // what they were drawn of
  const low = (id) => String(id).toLowerCase();

  const word = h('span', { hidden: true });
  const button = h('button', { class: 'pill icon ms-open', type: 'button', hidden: true, 'aria-label': 'Object search', 'aria-haspopup': 'dialog', 'aria-expanded': 'false', 'data-tip': 'Object search', onclick: () => (card ? card.close() : open()), prop: { innerHTML: SEARCH } });
  button.append(word);
  const bar = h('ak-progress', { label: 'Object search', value: 0 });
  const said = h('span', { class: 'os-said', role: 'status' });
  const progress = h('div', { class: 'os-run', hidden: true }, bar, said);
  const stop = h('button', { class: 'pill icon', type: 'button', hidden: true, onclick: () => (run?.running ? ask() : end()), prop: { innerHTML: ic('close') } });
  const drawing = sv('svg', { class: 'os-draw', tabindex: '-1', role: 'application', 'aria-label': 'Draw an area: click its corners; Enter finishes, Backspace takes a corner back, Escape cancels' });
  // The area being drawn is its draft: { camera, points, cur }. When it ends the card comes back, unless the camera is gone.
  const draw = pointDrawing(drawing, {
    at: (e, d) => placeIn(cell(d.camera), e),
    changed: () => lay(),
    done: (d, kept, again = true) => {
      if (kept) areas.set(low(d.camera), d.points);
      lay();
      if (again && low(camera()?.id || '') === low(d.camera)) open();
    },
  });

  // ---------- the button, the progress, the timeline

  function show() {
    button.hidden = !line || !(run || (info?.on && camera()));
  }

  function progressText() {
    if (!run.engine) return 'Loading the model…';
    const length = run.to - run.from;
    const reached = run.parts.reduce((sum, p) => sum + p.reached - p.from, 0);
    const whole = run.recorded ? within(run.recorded, run.from, run.to) : length;
    const done = run.recorded ? run.parts.reduce((sum, p) => sum + within(run.recorded, p.from, p.reached), 0) : reached;
    const share = Math.min(1, whole > 0 ? done / whole : reached / length);
    bar.value = Math.floor(share * 100);
    const { perSecond } = run;
    const left = perSecond > 0 && run.looked ? Math.max(0, whole - done) / (run.every || 1000 * run.step) / perSecond : null;
    return [`${Math.floor(share * 100)} %`, `${finds.size} found`, left === null ? '' : `${roughly(left)} left`, perSecond > 0 ? `${Math.round(perSecond)} a second` : ''].filter(Boolean).join(' · ');
  }

  /** Makes one find of two that meet at the border of two parts: one object, seen over two connections. */
  function joinBorders() {
    const reach = 2 * (run.every || 1000 * run.step);
    for (const { from: border } of run.parts.slice(1)) {
      const before = [];
      const after = [];
      for (const f of finds.values()) {
        if (f.to < border && border - f.to <= reach) before.push(f); // the earlier part ends before the border
        else if (f.from >= border && f.from - border <= reach) after.push(f);
      }
      for (const b of after) {
        const at = before.findIndex((a) => joinAt(a, b, border, reach));
        if (at < 0) continue;
        const [a] = before.splice(at, 1);
        if (b.sure > a.sure && b.picture) { forgetPicture(a); a.picture = b.picture; a.pictureOf = b.pictureOf; }
        Object.assign(a, joinAt(a, b, border, reach));
        finds.delete(b.id);
        for (const [id, to] of joined) if (to === b.id) joined.set(id, a.id);
        joined.set(b.id, a.id);
      }
    }
  }

  function paint() {
    if (run) joinBorders();
    seen = [...finds.values()].sort((a, b) => a.at - b.at);
    if (run || drew) {
      line?.searched(run ? { spans: new Map([[low(run.camera), run.parts.filter((p) => p.reached > p.from).map((p) => [p.from, p.reached])]]), finds: seen, not: new Set() } : null);
      drew = !!run;
    }
    const running = !!run?.running;
    const names = run ? run.wanted.map((i) => kindName(i, run.kinds)) : [];
    const text = !run ? '' : running ? 'Searching…' : !seen.length ? 'Nothing found' : names.length > 1 ? `${names[0]} +${names.length - 1}` : names[0];
    if (word.textContent !== text) word.textContent = text;
    word.hidden = !run;
    button.classList.toggle('icon', !run);
    button.classList.toggle('on', !!run);
    button.setAttribute('aria-label', text ? `Object search, ${text}` : 'Object search');
    progress.hidden = !running;
    if (running) { const now = progressText(); if (said.textContent !== now) said.textContent = now; if (!run.engine) bar.value = null; }
    stop.hidden = !run;
    const tip = running ? 'Stop the search' : 'End the search';
    stop.dataset.tip = tip;
    stop.setAttribute('aria-label', tip);
    show();
    lay();
    changed();
  }
  const paintSoon = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; paint(); }); };

  // ---------- the search

  const forgetPicture = (f) => {
    f.url = null;
    f.picture = null;
  };

  /** The small picture as a `data:` address: the page's policy lets a picture come from the service or from `data:`, not from `blob:`. */
  function pictureUrl(f) {
    const picture = f.picture;
    f.url ||= new Promise((done) => {
      const reader = new FileReader();
      reader.onload = () => done(String(reader.result));
      reader.onerror = () => done('');
      reader.readAsDataURL(picture);
    });
    return f.url;
  }

  /** The card of a find on the timeline: the small picture the worker cut, the box on it, what it is and when. */
  function findCard(f, name) {
    const box = h('div', { class: 'ms-pic', hidden: true });
    if (f.picture) {
      const img = h('img', { alt: '' });
      img.onload = () => { fill(box, ...framed(img, client.searchBoxes ? f.box : null)); box.hidden = false; };
      pictureUrl(f).then((url) => { if (url) img.src = url; });
    }
    return h('div', { class: 'tl-card ms-find', role: 'tooltip' }, box,
      h('b', {}, `${kindName(f.kind, f.kinds)}, ${Math.round(f.sure * 100)} % sure`),
      h('div', { class: 'sec' }, [name, when(f.from), lengthOf(f.to - f.from)].filter(Boolean).join(' · ')));
  }

  /** Takes a find as the worker has it now. */
  function take(mine, f) {
    const id = joined.get(f.id) ?? f.id;
    let old = finds.get(id);
    if (!old) {
      old = { id, find: true, camera: low(mine.camera), kinds: mine.kinds, card: findCard, picture: null, pictureOf: null, url: null, from: f.from, to: f.to, kind: f.kind, sure: -1 };
      finds.set(id, old);
    }
    if (f.picture && f.sure >= old.sure) { forgetPicture(old); old.picture = f.picture; old.pictureOf = f.id; }
    if (f.sure > old.sure) Object.assign(old, { at: f.at, sure: f.sure, box: f.box });
    // A joined find hears from both its halves: it only grows.
    Object.assign(old, { from: Math.min(old.from, f.from), to: Math.max(old.to, f.to) });
  }

  /** The period the timeline shows, 7 days at most. */
  function period() {
    const { from, to } = line.range();
    return { from: Math.ceil(Math.max(from, to - LONGEST)), to: Math.floor(to) };
  }

  async function search(cam, wanted) {
    const { from, to } = period();
    if (!(to > from) || !wanted.length) return;
    end();
    starting();
    const area = areas.get(low(cam.id));
    const mine = { camera: cam.id, from, to, wanted, step, area: area ? area.map((p) => [...p]) : null, kinds: 0, recorded: line.recorded(cam.id), worker: null, parts: [], running: true, stopping: false, engine: '', looked: 0, perSecond: 0, speed: 0, every: 0, timer: 0, pictures: [], began: 0, spent: null };
    run = mine;
    paint();
    let now;
    try { now = await objectTools(true); } catch (e) {
      if (run === mine) { toast(e.message, { kind: 'bad' }); end(); }
      return;
    }
    if (run !== mine || !mine.running) return;
    info = now;
    mine.kinds = now.kinds;
    mine.wanted = wanted.filter((i) => i < now.kinds);
    if (!now.on || !mine.wanted.length) {
      toast(now.on ? 'The model was replaced. Choose what to look for again.' : 'Object search is switched off.', { kind: 'warn' });
      end();
      return;
    }
    try { mine.worker = objectsWorker(); } catch (e) {
      report('error', `Object search: ${e.message}`);
      toast('This browser cannot run Object search.', { kind: 'bad' });
      end();
      return;
    }
    listen(mine);
    mine.worker.postMessage({
      type: 'start', camera: cam.id, from, to, recorded: mine.recorded, step: mine.step,
      reason: heldReason(),
      model: modelWord(now),
      wanted: mine.wanted, sure: sure / 100, area: mine.area,
    });
  }

  function listen(mine) {
    const { worker } = mine;
    worker.onmessage = (e) => {
      if (run !== mine || mine.worker !== worker) return;
      const m = e.data || {};
      if (m.type === 'seen') { keepSeen(mine.pictures, m.pictures); return; } // drawn with the next picture (`follow`)
      if (m.type === 'ready') {
        mine.engine = m.engine;
        mine.began = performance.now();
        mine.parts = m.parts.map(([a, z]) => ({ from: a, to: z, reached: a }));
      } else if (m.type === 'progress') {
        for (const [i, part] of mine.parts.entries()) part.reached = Math.min(part.to, Math.max(part.reached, m.reached[i]));
        mine.looked = m.looked;
        mine.perSecond = m.perSecond;
        // The speed kept for the next estimate is that while no part was through.
        if (m.perSecond > 0 && (!mine.speed || mine.parts.every((p) => p.reached < p.to))) mine.speed = m.perSecond;
        if (m.every > 0) { mine.every = m.every; every.set(low(mine.camera), m.every / mine.step); }
      } else if (m.type === 'find') take(mine, m.find);
      else if (m.type === 'forget') {
        const f = finds.get(joined.get(m.id) ?? m.id);
        if (f?.pictureOf === m.id) forgetPicture(f);
      } else if (m.type === 'end') {
        mine.spent = m.spent;
        finish(mine.stopping && m.why === 'done' ? 'stopped' : m.why, m.text);
        return;
      }
      paintSoon();
    };
    worker.onerror = (e) => {
      e.preventDefault();
      if (run !== mine || mine.worker !== worker) return;
      report('error', `Object search: the worker failed: ${e.message || ''}`);
      finish('error', 'The search was interrupted.');
    };
  }

  const drop = (mine) => {
    mine.worker?.terminate();
    mine.worker = null;
  };

  /** Stops the search: what was found until then stays. */
  function ask() {
    const mine = run;
    mine.stopping = true;
    if (!mine.engine) { finish('stopped', ''); return; } // still loading: it has nothing to tell
    mine.worker.postMessage({ type: 'stop' });
    clearTimeout(mine.timer);
    mine.timer = setTimeout(() => { if (run === mine) finish('stopped', ''); }, 4000);
  }

  /** For whoever measures: how fast the search went and where the time of a picture was spent, in the console only. */
  function measured({ spent, began }) {
    const n = spent?.pictures;
    if (!n) return;
    const each = (key) => (spent[key] / n).toFixed(1);
    console.info(`Object search: ${n} pictures, ${Math.round((n * 1000) / (performance.now() - began))} a second; ms a picture: decode ${each('decode')}, prepare ${each('prepare')}, run ${each('run')}; ${spent.runs} runs (${spent.batch} at once at most), ${spent.flushes} flushes`);
  }

  /** Ends the search: the worker goes, what was found stays. */
  function finish(why, text) {
    const mine = run;
    if (!mine?.running) return;
    mine.running = false;
    clearTimeout(mine.timer);
    drop(mine);
    measured(mine);
    if (mine.looked > 20 && mine.speed > 0) keep(SPEED, JSON.stringify({ perSecond: mine.speed, engine: mine.engine }));
    if (why !== 'done' && why !== 'stopped') {
      // Before any was ready: the model could not be loaded. The card says so and offers nothing.
      if (why === 'error' && !mine.engine && text) {
        end();
        card?.close();
        broken = text;
        if (camera()) open();
        return;
      }
      if (text) toast(text, { kind: why === 'error' || why === 'refused' ? 'bad' : 'warn' });
    }
    // Nothing was looked at: that is not "Nothing found".
    if (mine.parts.every((p) => p.reached <= p.from) && !finds.size) { end(); return; }
    paint();
  }

  /** Takes everything of the search away. */
  function end() {
    if (!run) return;
    clearTimeout(run.timer);
    drop(run);
    const back = document.activeElement === stop;
    run = null;
    hopped = null;
    for (const f of finds.values()) forgetPicture(f);
    finds = new Map();
    joined = new Map();
    paint();
    if (back) button.focus();
  }

  // ---------- the area, over the picture

  /**
   * Over the playing picture of the searched camera: what was seen in the looked-at picture nearest to the time shown, when
   * that is within half a key-frame interval.
   */
  function laySeen() {
    const c = run?.pictures.length && client.searchBoxes ? cell(run.camera) : null;
    const live = c?.box.querySelector(':scope > .live');
    const pic = live?.querySelector(':scope > .live-pic');
    const one = pic && c.player.shownAt ? nearest(run.pictures, c.player.shownAt, (run.every || 1000 * run.step) / 2) : null;
    if (one && over.parentElement !== live) { pic.after(over); boxed = []; }
    const p = one ? pictureIn(c, over) : null;
    if (!p) { over.remove(); boxed = []; return; }
    const { privacy } = c.player;
    const of = [one, privacy.mask, privacy.lifted, p.x, p.y, p.w, p.h, over.clientWidth, over.clientHeight, window.devicePixelRatio];
    if (of.every((v, i) => v === boxed[i])) return;
    boxed = of;
    const g = cleared(over);
    const words = [];
    for (const [kind, sureness, ...box] of one[1]) drawBox(g, [p.x, p.y, p.w, p.h], box, `${kindName(kind, run.kinds)} ${Math.round(sureness * 100)} %`, words, privacy);
    cutMask(g, privacy.mask, privacy.lifted, p.x, p.y, p.w, p.h);
  }

  /** Draws the area being drawn, that of the search shown, or that of the open card; and the boxes of what was seen. */
  function lay() {
    laySeen();
    const { draft } = draw;
    const of = draft?.camera ?? run?.camera ?? card?.camera;
    const points = draft ? draft.points : run ? run.area : card ? areas.get(low(card.camera)) : null;
    const c = of && (draft || points) ? cell(of) : null;
    const p = pictureIn(c);
    drawing.classList.toggle('drawing', !!draft);
    if (!p) { drawing.remove(); laid = ''; return; }
    if (drawing.parentElement !== c.box) { c.box.append(drawing); laid = ''; }
    const key = JSON.stringify([p, points, draft?.cur]);
    if (key === laid) return;
    laid = key;
    const ctx = { k: 1, geo: false, pt: (x, y) => [p.x + x * p.w, p.y + y * p.h], centre: (a) => a.points[0] };
    fill(drawing, draft ? draftNode({ shape: 'polygon', points: draft.points, cur: draft.cur }, ctx) : areaNode({ id: 'objects', shape: 'polygon', points, name: '', colour: AREA_COLOURS[0] }, ctx));
  }

  function drawStart(cam) {
    const c = cell(cam.id);
    if (!pictureIn(c)) { toast('There is no picture of this camera to draw on right now.', { kind: 'warn' }); return; }
    card?.close();
    c.zoom?.reset();
    draw.start({ camera: cam.id });
  }

  // ---------- the card

  function open() {
    const cam = camera();
    // With a search shown and another camera in front, the card is of that one; without one there is nothing to open.
    if (!cam || !line || !info?.on) { if (run) toast('Enlarge one camera to search it.', { kind: 'warn' }); return; }
    const wanted = chosenKinds(info.kinds);
    const id = low(cam.id);
    const start = h('button', { class: 'pill primary', type: 'button', onclick: () => { card.close(); search(cam, [...wanted].sort((a, b) => a - b)); } });
    const kinds = kindSelect(info.kinds, wanted, () => { keepKinds(wanted); draw(); });
    const slider = sureSlider(sure, (v) => { sure = v; });
    const areaBtn = h('button', { class: 'pill', type: 'button', onclick: () => {
      if (!areas.has(id)) { drawStart(cam); return; }
      areas.delete(id);
      areaBtn.textContent = 'Draw an area';
      lay();
    } }, areas.has(id) ? 'Remove the area' : 'Draw an area');
    const other = h('ak-check', { class: 'small', checked: step === 2 || null }, 'Only every other picture');
    other.addEventListener('change', (e) => { step = e.target.checked ? 2 : 1; draw(); });
    const cost = h('div', { class: 'sec os-about' });
    const estimate = h('div', { class: 'sec os-about' });
    const what = h('div', { class: 'ms-what' },
      kinds.field, slider, areaBtn, h('div', {}, other, cost), estimate, h('div', { class: 'ms-foot' }, start));
    const el = h('div', { class: 'ak-list ms', role: 'dialog', 'aria-label': 'Object search' },
      h('div', { class: 'ms-head' }, h('h2', {}, 'Object search'), h('button', { class: 'pill icon tiny', type: 'button', 'aria-label': 'Close', onclick: () => card.close(), prop: { innerHTML: ic('close') } })),
      broken ? h('div', { class: 'ms-none', role: 'status' }, broken) : what);
    let drawnAt = 0;
    // The card grew or shrank: the popup puts it on its button again.
    const stand = () => window.dispatchEvent(new Event('resize'));
    const draw = () => {
      drawnAt = performance.now();
      const { from, to } = period();
      const how = when(from, 'date') === when(to, 'date') ? 'minute' : 'short';
      start.textContent = `Search ${when(from, how)} to ${when(to, how)}`;
      start.disabled = !wanted.size || !(to > from);
      const speed = lastSpeed();
      const slow = speed ? speed.engine === 'wasm' : !navigator.gpu;
      const lines = [];
      const spans = line.recorded(cam.id);
      const gap = every.get(id);
      // What is shorter than the time between two pictures looked at can fall between them.
      const missed = (2 * (gap || 1000)) / 1000;
      const costs = `Faster. Something that is in the picture for less than ${plural(missed < 1.95 ? Number(missed.toFixed(1)) : Math.round(missed), 'second')} can be missed.`;
      if (cost.textContent !== costs) { cost.textContent = costs; stand(); }
      if (spans) {
        const pictures = Math.round(within(spans, from, to) / ((gap || 1000) * step));
        const rate = speed?.perSecond || (slow ? 2 : 20); // before the first search: a careful guess
        lines.push(pictures ? `About ${number(pictures)} pictures, ${roughly(pictures / rate)} on this computer` : 'Nothing was recorded in this time.');
        if (gap) lines.push(`A key frame about every ${gap < 950 ? Number((gap / 1000).toFixed(1)) : Math.round(gap / 1000)} s`);
      }
      if (slow) lines.push('Looks are slow on this computer: only its processor is used.');
      const text = lines.join('\n');
      if (estimate.textContent === text) return;
      estimate.textContent = text;
      stand();
    };
    const gone = () => {
      if (!card) return;
      card = null;
      broken = ''; // the next opening may try again
      button.setAttribute('aria-expanded', 'false');
      const back = el.contains(document.activeElement) || document.activeElement === document.body;
      kinds.shut(false);
      el.remove();
      lay();
      if (back) button.focus();
    };
    document.body.append(el);
    if (!broken) draw();
    const hide = popWithKinds(el, button, () => kinds, { side: 'top', align: 'center', gap: 10, onClose: gone });
    // So does its button, when its words or the others of the row change.
    let stood = '';
    const follow = () => {
      if (!broken && performance.now() - drawnAt > 500) draw();
      const r = button.getBoundingClientRect();
      const at = `${r.left} ${r.top}`;
      if (at === stood) return;
      stood = at;
      stand();
    };
    card = { camera: cam.id, follow, close: () => { hide(); gone(); } };
    button.setAttribute('aria-expanded', 'true');
    lay();
    (broken ? el.querySelector('button') : kinds.field).focus();
  }

  // ---------- with the Archive

  function reset() {
    draw.end(false, false);
    card?.close();
    end();
    cancelAnimationFrame(frame);
    frame = 0;
    areas.clear();
    every.clear();
    info = null;
    broken = '';
    sure = 50;
    step = 1;
    show();
  }

  const api = {
    button, progress, stop,
    get on() { return !!run; },
    get any() { return seen.length > 0; },
    /** An area is being drawn: the wheel and the pointer are not the zoom's. */
    get drawing() { return !!draw.draft; },
    paint: show,
    reset,
    end,
    hop(dir, time, playing) {
      const ids = new Set(rows().map((r) => low(r.id)));
      const f = nextFind(seen.filter((x) => ids.has(x.camera)), hopped, dir, time, playing);
      if (!f) return;
      hopped = f;
      goTo([run.camera], f.at);
    },
    follow() {
      if (!line) return;
      const now = low(camera()?.id || '');
      if (draw.draft && now !== low(draw.draft.camera)) draw.end(false, false);
      if (card && now !== low(card.camera)) card.close();
      card?.follow();
      lay();
    },
    /** The timeline of an Archive that opened, or null when it is left: what was searched is gone with it. */
    of(next) {
      draw.end(false, false);
      card?.close();
      end();
      cancelAnimationFrame(frame);
      frame = 0;
      line = next;
      drew = false;
      show();
      if (next) objectTools().then((now) => { if (line !== next) return; info = now; show(); }, () => {});
    },
    destroy() {
      api.of(null);
      searches.delete(api);
    },
  };
  searches.add(api);
  return api;
}
