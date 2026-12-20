// Boxes over the pictures of the Archive: what the cameras recognised at the time of the picture (src/metasearch.rs, `boxes`;
// AGENTS.md 4.5.5). People, vehicles and faces are green with their name, everything else is thin and white; while a metadata
// search is shown only what fits it is green. They are drawn on a canvas of their own over the picture: never in a snapshot
// or an export, and never over a privacy mask.
import { h, kept, keep, toast } from './util.js';
import { get } from './api.js';
import { heldReason } from './reasons.js';
import { covered, cutMask } from './privacy.js';
import { KINDS } from './metasearch.js';

const ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="M3,3H8V5H5V8H3V3M16,3H21V8H19V5H16V3M19,16H21V21H16V19H19V16M3,16H5V19H8V21H3V16M12,7A2.2,2.2 0 0,1 14.2,9.2A2.2,2.2 0 0,1 12,11.4A2.2,2.2 0 0,1 9.8,9.2A2.2,2.2 0 0,1 12,7M8,17V15.6C8,13.8 9.8,12.6 12,12.6C14.2,12.6 16,13.8 16,15.6V17H8Z"/></svg>';
const KEY = 'oxc.view.boxes';
const CHUNK = 8000; // what one request asks for at 1×; more when it plays faster
const CHUNK_MOST = 60000; // as the service gives at most
const EVERY = 1500; // between two requests
const REST = 250; // after a jump the time has to stand still for this long
const FRESH = 3000; // the recording server may not have the last moments yet
const HOLDS = 2000; // a camera sends a quiet scene every two seconds or so: what it said last holds for this long
const FRAMES = 6000; // kept of one camera
const AGAIN = 60000; // a camera that has no metadata is asked for again after this
const FAILED_AGAIN = 15000; // one whose recording server failed after this, or when the time jumps

/** The last entry of a list ordered by time (`[time, …]`) that is not after `time`, or null. */
export function lastBefore(list, time) {
  let [a, b] = [0, list.length];
  while (a < b) { const m = (a + b) >> 1; if (list[m][0] <= time) a = m + 1; else b = m; }
  return a ? list[a - 1] : null;
}

/**
 * `cells()` are the cells that play recordings (`{ id, el, player }`, `el` its `.live`), `clock()` is the time of the session
 * and its speed (0: it stands), `search` the metadata search (metasearch.js: `on`, `shows`). `draw()` is called with every frame.
 */
export function metadataBoxes({ cells, clock, search }) {
  let on = kept(KEY) === 'on';
  let had = new Map(); // camera → { from, to, sources: [{ frames, who }] }
  let without = new Map(); // camera → when it was said to have none
  const failed = new Map(); // camera → when its recording server failed: asked for by themselves, so that the others do not wait for them
  const lanes = [false, true].map((slow) => ({ slow, asking: false, asked: 0 }));
  let pressed = false; // an answer to a press of the button says when there is nothing
  let last = { time: 0, at: 0, moved: 0 };
  let epoch = 0; // answers for cells that are gone are dropped
  const layers = new Map(); // the `.live` of a cell → { canvas, key }

  const button = h('button', { class: 'pill icon ms-boxes', type: 'button', 'aria-label': 'Show what the cameras recognised', 'data-tip': 'Show what the cameras recognised', 'aria-pressed': String(on), onclick: () => {
    on = !on;
    pressed = on;
    without.clear();
    failed.clear();
    keep(KEY, on ? 'on' : null);
    button.setAttribute('aria-pressed', String(on));
    if (!on) clear();
  }, prop: { innerHTML: ICON } });

  function clear() {
    for (const { canvas } of layers.values()) canvas.remove();
    layers.clear();
    had = new Map();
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
      if (mine !== epoch || !on) return;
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
    if (!on) return;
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
      let layer = layers.get(c.el);
      if (!layer) {
        if (!boxes.length) continue;
        layer = { canvas: h('canvas', { class: 'live-boxes', 'aria-hidden': 'true' }), drawn: false };
        pic.after(layer.canvas);
        layers.set(c.el, layer);
      }
      paint(layer, pic, boxes, c);
    }
    for (const [el, layer] of layers) if (!seen.has(el)) { layer.canvas.remove(); layers.delete(el); }
  }

  function paint(layer, pic, boxes, cell) {
    const { canvas } = layer;
    const { privacy, shownAt } = cell.player;
    if (!boxes.length && !layer.drawn) return;
    const dpr = window.devicePixelRatio || 1;
    const [w, ht] = [canvas.clientWidth, canvas.clientHeight];
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(ht * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(ht * dpr); }
    const g = canvas.getContext('2d');
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, ht);
    layer.drawn = boxes.length > 0;
    if (!boxes.length) return;
    // Where the picture lies: its canvas may be zoomed and moved, and the picture is fitted into it or fills it.
    const own = canvas.getBoundingClientRect();
    const r = pic.getBoundingClientRect();
    const k = Math.min(r.width / pic.width, r.height / pic.height);
    const fills = getComputedStyle(pic).objectFit === 'fill';
    const [pw, ph] = fills ? [r.width, r.height] : [pic.width * k, pic.height * k];
    const [x, y] = [r.left - own.left + (r.width - pw) / 2, r.top - own.top + (r.height - ph) / 2];
    g.font = '600 12px system-ui, sans-serif';
    g.textBaseline = 'middle';
    const words = []; // where names stand already
    // What is named of it, or null. A position alone says nothing of what it is.
    const named = ([who]) => (search.on ? search.shows(cell.id, who, shownAt) : who.kind && who.kind !== 'place' ? who : null);
    for (const [who, b] of boxes.map((b) => [named(b), b]).sort((p, q) => Number(!!p[0]) - Number(!!q[0]))) {
      const green = !!who;
      const [, l, t, right, bottom] = b;
      const [bx, by, bw, bh] = [x + l * pw, y + t * ph, (right - l) * pw, (bottom - t) * ph];
      g.strokeStyle = green ? '#5ee08f' : 'rgba(255, 255, 255, .75)';
      g.lineWidth = green ? 2 : 1;
      g.strokeRect(bx, by, bw, bh);
      // No room for words in a small picture; and no name beside a mask for what is whole behind it.
      if (!green || pw < 240 || covered(privacy.mask, privacy.lifted, l, t, right, bottom)) continue;
      const text = `${KINDS.find(([id]) => id === who.kind)?.[2] || ''}${who.sure === null ? '' : ` ${Math.round(who.sure * 100)} %`}`;
      const wide = g.measureText(text).width + 10;
      const tx = Math.max(x, Math.min(bx - 1, x + pw - wide));
      // Above the box, else below or inside it: a face and its person are named beside each other, not one over the other.
      const free = (ty) => ty >= y && ty + 18 <= y + ph && !words.some(([a, z, v]) => tx < z && tx + wide > a && Math.abs(ty - v) < 18);
      const ty = [by - 19, by + 1, by + bh + 1, by + bh - 19].find(free);
      if (ty === undefined) continue;
      words.push([tx, tx + wide, ty]);
      g.fillStyle = '#5ee08f';
      g.fillRect(tx, ty, wide, 18);
      g.fillStyle = '#06210f';
      g.fillText(text, tx + 5, ty + 9.5);
    }
    cutMask(g, privacy.mask, privacy.lifted, x, y, pw, ph);
  }

  return {
    button, draw,
    /** Other cells, or none: nothing of those before is drawn any more. */
    reset() { epoch += 1; clear(); without = new Map(); for (const lane of lanes) lane.asked = 0; pressed = false; },
  };
}
