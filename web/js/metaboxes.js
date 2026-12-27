// Boxes over the pictures of the Archive: what the cameras recognised at the time of the picture (src/metasearch.rs, `boxes`;
// AGENTS.md 4.5.5), while the Client Setting "Bounding boxes in the Archive" is on. People, vehicles and faces are green with
// their name, everything else is thin and white; while a metadata search is shown only what fits it is green. They are drawn on a canvas of their own over the picture: never in a snapshot
// or an export, and never over a privacy mask. While a search is shown and "Bounding boxes in search results" is on (at first), what
// fits it is boxed even with the other setting off, and nothing else is; a find gone to has its own box at once. The pointer resting
// on a box shows what is in it, first from the picture shown, then from the picture as large as it was recorded
// (`archive/search/picture?full=1`; none of a camera with a privacy mask).
import { h, fill, toast } from './util.js';
import { client, onClient } from './client.js';
import { get } from './api.js';
import { heldReason } from './reasons.js';
import { covered, cutMask } from './privacy.js';
import { KINDS } from './metasearch.js';

const CHUNK = 8000; // what one request asks for at 1×; more when it plays faster
const CHUNK_MOST = 60000; // as the service gives at most
const EVERY = 1500; // between two requests
const REST = 250; // after a jump the time has to stand still for this long
const FRESH = 3000; // the recording server may not have the last moments yet
const HOLDS = 2000; // a camera sends a quiet scene every two seconds or so: what it said last holds for this long
const FRAMES = 6000; // kept of one camera
const AGAIN = 60000; // a camera that has no metadata is asked for again after this
const FAILED_AGAIN = 15000; // one whose recording server failed after this, or when the time jumps
const RESTS = 300; // the pointer on a box this long shows what is in it
const ZOOM_MOST = 360; // the longer side of that, at most, in CSS pixels
const ZOOM_UP = 4; // a small part of the picture is enlarged this much at most
const AROUND = 0.15; // and shown with this much of its size round it
const ZOOMS = 4; // large pictures kept: one of 4K is some 30 MB once decoded
const LANDED = 400; // a find whose best picture is this close to the one shown has its own box there

/** The last entry of a list ordered by time (`[time, …]`) that is not after `time`, or null. */
export function lastBefore(list, time) {
  let [a, b] = [0, list.length];
  while (a < b) { const m = (a + b) >> 1; if (list[m][0] <= time) a = m + 1; else b = m; }
  return a ? list[a - 1] : null;
}

/** Makes a canvas over a picture as large as it is shown and empties it; drawing is in CSS pixels. */
export function cleared(canvas) {
  const dpr = window.devicePixelRatio || 1;
  const [w, ht] = [canvas.clientWidth, canvas.clientHeight];
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(ht * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(ht * dpr); }
  const g = canvas.getContext('2d');
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, ht);
  return g;
}

/**
 * One box over a picture that lies at `at` ([x, y, width, height]): green and named `text`, or thin and white where `text` is
 * null. `words` holds where names stand already; `privacy` is the player's. Object search draws with it too (objectsearch.js),
 * and Object watch, which gives a box that a watch made something of a `colour` of its own.
 * Answers where the box is: [x, y, width, height].
 */
export function drawBox(g, [x, y, pw, ph], [l, t, right, bottom], text, words, privacy, colour = '#5ee08f') {
  const green = text !== null;
  const [bx, by, bw, bh] = [x + l * pw, y + t * ph, (right - l) * pw, (bottom - t) * ph];
  const at = [bx, by, bw, bh];
  g.strokeStyle = green ? colour : 'rgba(255, 255, 255, .75)';
  g.lineWidth = green ? 2 : 1;
  g.strokeRect(bx, by, bw, bh);
  // No room for words in a small picture; and no name beside a mask for what is whole behind it.
  if (!green || pw < 240 || covered(privacy.mask, privacy.lifted, l, t, right, bottom)) return at;
  g.font = '600 12px system-ui, sans-serif';
  g.textBaseline = 'middle';
  const wide = g.measureText(text).width + 10;
  const tx = Math.max(x, Math.min(bx - 1, x + pw - wide));
  // Above the box, else below or inside it: a face and its person are named beside each other, not one over the other.
  const free = (ty) => ty >= y && ty + 18 <= y + ph && !words.some(([a, z, v]) => tx < z && tx + wide > a && Math.abs(ty - v) < 18);
  const ty = [by - 19, by + 1, by + bh + 1, by + bh - 19].find(free);
  if (ty === undefined) return at;
  words.push([tx, tx + wide, ty]);
  g.fillStyle = colour;
  g.fillRect(tx, ty, wide, 18);
  g.fillStyle = '#06210f';
  g.fillText(text, tx + 5, ty + 9.5);
  return at;
}

/**
 * `cells()` are the cells that play recordings (`{ id, el, player }`, `el` its `.live`), `clock()` is the time of the session
 * and its speed (0: it stands), `search` the metadata search (metasearch.js: `on`, `shows`). `draw()` is called with every frame.
 */
export function metadataBoxes({ cells, clock, search }) {
  let had = new Map(); // camera → { from, to, sources: [{ frames, who }] }
  let without = new Map(); // camera → when it was said to have none
  const failed = new Map(); // camera → when its recording server failed: asked for by themselves, so that the others do not wait for them
  const lanes = [false, true].map((slow) => ({ slow, asking: false, asked: 0 }));
  let pressed = false; // the first answer after it was switched on says when there is nothing
  let last = { time: 0, at: 0, moved: 0 };
  let epoch = 0; // answers for cells that are gone are dropped
  const layers = new Map(); // the `.live` of a cell → { canvas, drawn, cell, rects, off }
  const zooms = new Map(); // address → a loaded <img> of the picture as large as it was recorded, ZOOMS at most
  let zoom = null; // the card of what is in the box under the pointer: { key, at, el, timer }

  /** Whether boxes are drawn: all of them, or those of a search shown. */
  const wanted = () => client.boxes || (client.searchBoxes && search.on);

  // A Client Setting, changed in its dialog or by the smart bar.
  const stopClient = onClient((key) => {
    if (key !== 'boxes' && key !== 'searchBoxes') return;
    if (key === 'boxes') pressed = client.boxes;
    without.clear();
    failed.clear();
    if (!wanted()) clear();
  });

  function clear() {
    for (const layer of layers.values()) { layer.canvas.remove(); layer.off(); }
    layers.clear();
    had = new Map();
    unzoom();
  }

  // ---------- what is in a box, as large as it was recorded

  /** The pointer on a cell: the smallest box under it shows what is in it once the pointer rests there. */
  function hover(layer, e) {
    if (e.buttons || e.pointerType === 'touch') { unzoom(); return; }
    const own = layer.canvas.getBoundingClientRect();
    const [px, py] = [e.clientX - own.left, e.clientY - own.top];
    const under = layer.rects.filter((r) => px >= r.x && px <= r.x + r.w && py >= r.y && py <= r.y + r.h).sort((p, q) => p.w * p.h - q.w * q.h)[0];
    if (!under) { unzoom(); return; }
    const { id, player } = layer.cell;
    // The same object while it plays on: the card stays with the picture of the moment it was shown.
    const key = `${id} ${under.who?.device}/${under.who?.id}`;
    if (zoom?.key === key) { zoom.at = [e.clientX, e.clientY]; place(); return; }
    unzoom();
    const mine = { key, at: [e.clientX, e.clientY], el: null };
    mine.timer = setTimeout(() => show(mine, id, player.shownAt, under, layer.pic), RESTS);
    zoom = mine;
  }
  function unzoom() {
    if (!zoom) return;
    clearTimeout(zoom.timer);
    zoom.el?.remove();
    zoom = null;
  }
  /**
   * The card at once, cut from the picture shown (its privacy mask is painted into it); then from the picture as large as it
   * was recorded, when that comes (none of a camera with a privacy mask, or where nothing was recorded: the first stays).
   */
  function show(mine, camera, time, { box, label }, pic) {
    const card = h('div', { class: 'tl-card mb-zoom', role: 'tooltip' });
    mine.el = h('div', { class: 'tl-card-at mb-zoom-at' }, card);
    const drawn = (from, iw, ih, more) => {
      const [l, t, r, b] = box;
      const [mx, my] = [(r - l) * AROUND, (b - t) * AROUND];
      const [x0, y0, x1, y1] = [Math.max(0, l - mx) * iw, Math.max(0, t - my) * ih, Math.min(1, r + mx) * iw, Math.min(1, b + my) * ih];
      const [sw, sh] = [x1 - x0, y1 - y0];
      if (!(sw >= 1 && sh >= 1)) return false;
      const k = Math.min(ZOOM_MOST / sw, ZOOM_MOST / sh, ZOOM_UP);
      const [w, ht] = [Math.round(sw * k), Math.round(sh * k)];
      const dpr = window.devicePixelRatio || 1;
      const canvas = h('canvas', { width: String(Math.round(w * dpr)), height: String(Math.round(ht * dpr)), style: `width:${w}px;height:${ht}px` });
      const g = canvas.getContext('2d');
      g.imageSmoothingQuality = 'high';
      g.drawImage(from, x0, y0, sw, sh, 0, 0, w * dpr, ht * dpr);
      fill(card, canvas, h('div', { class: 'sec' }, [label, `${Math.round(sw)} × ${Math.round(sh)} px`, more].filter(Boolean).join(' · ')));
      place();
      return true;
    };
    if (!pic || !drawn(pic, pic.width, pic.height, 'full size follows')) { mine.el = null; return; }
    // Over a cell in full screen too, where the body is not seen.
    (document.fullscreenElement || document.body).append(mine.el);
    place();
    const big = (img) => { if (zoom === mine) drawn(img, img.naturalWidth, img.naturalHeight, ''); };
    const reason = heldReason();
    const url = `/api/archive/search/picture?camera=${encodeURIComponent(camera)}&time=${Math.round(time)}&full=1${reason ? `&reason=${encodeURIComponent(reason)}` : ''}`;
    const had = zooms.get(url);
    if (had) { big(had); return; }
    const img = new Image();
    img.onload = () => {
      zooms.set(url, img);
      if (zooms.size > ZOOMS) zooms.delete(zooms.keys().next().value);
      big(img);
    };
    img.onerror = () => { if (zoom === mine) card.querySelector('.sec').textContent = [label, 'as shown'].filter(Boolean).join(' · '); };
    img.src = url;
  }
  /** Beside the pointer, inside the window. */
  function place() {
    if (!zoom?.el) return;
    const [x, y] = zoom.at;
    const { offsetWidth: w, offsetHeight: ht } = zoom.el;
    const left = x + 16 + w > innerWidth ? Math.max(4, x - 16 - w) : x + 16;
    const top = y + 16 + ht > innerHeight ? Math.max(4, y - 16 - ht) : y + 16;
    Object.assign(zoom.el.style, { left: `${left}px`, top: `${top}px` });
  }

  /** Asks for what is needed next: from the time shown on, in the direction it plays. */
  function ask(time, speed) {
    const at = performance.now();
    if (Math.abs(time - last.time - (at - last.at) * speed) > 1500) last.moved = at;
    last = { time, at, moved: last.moved };
    if (at - last.moved >= REST) for (const lane of lanes) if (!lane.asking && at - lane.asked >= EVERY) request(lane, at, time, speed);
  }
  async function request(lane, at, time, speed) {
    const newest = Date.now() - FRESH;
    const back = speed < 0;
    const ahead = speed ? 3000 * Math.abs(speed) : 0;
    const [need, till] = back ? [time - ahead - HOLDS, time] : [time - HOLDS, time + ahead];
    const ids = [...new Set(cells().map((c) => c.id))].filter((id) => failed.has(id) === lane.slow && !(at - (without.get(id) ?? -AGAIN) < AGAIN)
      && (!lane.slow || at - failed.get(id) >= FAILED_AGAIN || last.moved > failed.get(id)));
    const short = ids.filter((id) => { const d = had.get(id); return !d || d.from > need || d.to < Math.min(till, newest); });
    if (!short.length || need >= newest) return;
    const much = Math.min(CHUNK_MOST - HOLDS, CHUNK * Math.max(1, Math.abs(speed)));
    // Goes on where what is there ends, when that is the same for all that need more.
    const d = had.get(short[0]);
    const joined = d && d.from <= (back ? time : need) && d.to >= time;
    let [from, to] = back ? [time - much, joined ? d.from : time] : [joined ? d.to : time - HOLDS, time + much];
    to = Math.min(to, newest);
    if (to - from > CHUNK_MOST) { if (back) from = to - CHUNK_MOST; else to = from + CHUNK_MOST; }
    if (to <= from) return;
    [from, to] = [Math.floor(from), Math.floor(to)];
    lane.asking = true;
    lane.asked = at;
    const mine = epoch;
    const reason = heldReason();
    try {
      const said = await get(`archive/boxes?cameras=${short.join(',')}&from=${from}&to=${to}${reason ? `&reason=${encodeURIComponent(reason)}` : ''}`);
      if (mine !== epoch || !wanted()) return;
      short.forEach((id, i) => take(id, said.cameras[i], from, to));
      if (pressed && cells().every((c) => without.has(c.id))) toast('None of these cameras has metadata that you can see here.', { kind: 'warn' });
      pressed = false;
    } catch { if (mine === epoch) lane.asked = performance.now() + 5000; // the pictures matter more: asked again after a while, without a word
    } finally { lane.asking = false; }
  }
  function take(id, said, from, to) {
    if (said?.why === 'failed') { failed.set(id, performance.now()); return; }
    failed.delete(id);
    if (!said?.sources) { without.set(id, performance.now()); return; }
    const old = had.get(id);
    // What the service left out (a time the role may not play, too much at once) does not come by asking again.
    const next = { from, to, sources: said.sources.map((s) => ({ frames: s.frames.map(([time, list]) => [time, list.map(([n, ...box]) => [s.who[n], ...box])]) })) };
    for (const s of said.sources) for (const who of s.who) who.device = s.device;
    const more = old && old.sources.length === next.sources.length && from <= old.to + 1 && to >= old.from - 1;
    if (more) {
      next.sources = next.sources.map((s, i) => {
        const rest = old.sources[i].frames.filter(([time]) => time < from || time > to);
        const frames = [...rest, ...s.frames].sort((a, b) => a[0] - b[0]);
        same(old.sources[i].frames, s.frames);
        return { frames };
      });
      [next.from, next.to] = [Math.min(old.from, from), Math.max(old.to, to)];
      // A lot was played: what is round the time shown stays.
      if (next.sources.some((s) => s.frames.length > FRAMES)) {
        [next.from, next.to] = [Math.max(next.from, last.time - CHUNK_MOST), Math.min(next.to, last.time + CHUNK_MOST)];
        for (const s of next.sources) s.frames = s.frames.filter(([time]) => time >= next.from && time <= next.to);
      }
    }
    had.set(id, next);
  }
  /** The same object in two answers keeps the name it has, so that it does not change where they meet. */
  function same(old, now) {
    const known = new Map();
    for (const [, list] of old) for (const [who] of list) if (who.kind && who.kind !== 'place') known.set(who.id, who);
    for (const [, list] of now) for (const [who] of list) {
      const was = known.get(who.id);
      if (was && (!who.kind || who.kind === 'place' || (was.sure ?? 0) > (who.sure ?? 0))) Object.assign(who, { kind: was.kind, sure: was.sure, has: was.has });
    }
  }

  function draw() {
    if (!wanted()) { if (layers.size || had.size) clear(); return; }
    const { time, speed } = clock();
    ask(time, speed);
    const seen = new Set();
    for (const c of cells()) {
      const pic = c.el.querySelector(':scope > .live-pic');
      if (!pic) continue;
      seen.add(c.el);
      const data = c.el.dataset.shows === 'pic' && c.player.shownAt ? had.get(c.id) : null;
      const boxes = [];
      for (const s of data?.sources || []) {
        const frame = lastBefore(s.frames, c.player.shownAt + 60);
        if (frame && c.player.shownAt - frame[0] <= HOLDS) boxes.push(...frame[1]);
      }
      // Gone to a find: its own box at once, before the boxes of that time come, and where they lack it.
      if (search.on && c.player.shownAt) {
        for (const f of search.landed(c.id, c.player.shownAt, LANDED)) {
          if (!boxes.some(([who]) => `${who.device}/${who.id}` === f.id)) boxes.push([f, ...f.box]);
        }
      }
      let layer = layers.get(c.el);
      if (!layer) {
        if (!boxes.length) continue;
        layer = { canvas: h('canvas', { class: 'live-boxes', 'aria-hidden': 'true' }), drawn: false, rects: [] };
        // The canvas lets the pointer through to the cell: the cell says where it is.
        const el = c.el;
        const [move, leave] = [(e) => hover(layer, e), () => unzoom()];
        el.addEventListener('pointermove', move);
        el.addEventListener('pointerleave', leave);
        el.addEventListener('pointerdown', leave);
        layer.off = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerleave', leave); el.removeEventListener('pointerdown', leave); };
        pic.after(layer.canvas);
        layers.set(c.el, layer);
      }
      Object.assign(layer, { cell: c, pic });
      paint(layer, pic, boxes, c);
    }
    for (const [el, layer] of layers) if (!seen.has(el)) { layer.canvas.remove(); layer.off(); layers.delete(el); unzoom(); }
  }

  function paint(layer, pic, boxes, cell) {
    const { canvas } = layer;
    const { privacy, shownAt } = cell.player;
    if (!boxes.length && !layer.drawn) return;
    const g = cleared(canvas);
    layer.drawn = boxes.length > 0;
    layer.rects = [];
    if (!boxes.length) return;
    // Where the picture lies: its canvas may be zoomed and moved, and the picture is fitted into it or fills it.
    const own = canvas.getBoundingClientRect();
    const r = pic.getBoundingClientRect();
    const k = Math.min(r.width / pic.width, r.height / pic.height);
    const fills = getComputedStyle(pic).objectFit === 'fill';
    const [pw, ph] = fills ? [r.width, r.height] : [pic.width * k, pic.height * k];
    const [x, y] = [r.left - own.left + (r.width - pw) / 2, r.top - own.top + (r.height - ph) / 2];
    const words = []; // where names stand already
    // What is named of it, or null. A position alone says nothing of what it is.
    const named = ([who]) => (search.on ? search.shows(cell.id, who, shownAt) : who.kind && who.kind !== 'place' ? who : null);
    // Boxed only for a search: what does not fit it is not drawn at all.
    const fitting = !client.boxes;
    for (const [who, b] of boxes.map((b) => [named(b), b]).sort((p, q) => Number(!!p[0]) - Number(!!q[0]))) {
      const green = !!who;
      if (fitting && !green) continue;
      const [object, l, t, right, bottom] = b;
      const text = green ? `${KINDS.find(([id]) => id === who.kind)?.[2] || ''}${who.sure === null ? '' : ` ${Math.round(who.sure * 100)} %`}` : null;
      const [bx, by, bw, bh] = drawBox(g, [x, y, pw, ph], [l, t, right, bottom], text, words, privacy);
      layer.rects.push({ x: bx, y: by, w: bw, h: bh, box: [l, t, right, bottom], who: object, label: text || '' });
    }
    cutMask(g, privacy.mask, privacy.lifted, x, y, pw, ph);
  }

  function stop() {
    stopClient();
    clear();
    zooms.clear();
  }

  return {
    draw, stop,
    /** Other cells, or none: nothing of those before is drawn any more. */
    reset() { epoch += 1; clear(); without = new Map(); for (const lane of lanes) lane.asked = 0; pressed = false; },
  };
}
