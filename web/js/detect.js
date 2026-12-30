// Object Tools: what is reckoned about a model's output, with no page and no runtime in it, so that the worker
// (objects-worker.js) and tools\objects-check.mjs run the same code. A box is [left, top, right, bottom] as fractions
// 0 to 1 of a picture, a detection { kind, sure, box }, `kind` the number of the model's kind, an area [[x, y], …].
import { inPolygon } from './mapmath.js';

/** The 80 kinds of the COCO list, in the order the models number them. */
export const COCO = ['person', 'bicycle', 'car', 'motorcycle', 'airplane', 'bus', 'train', 'truck', 'boat',
  'traffic light', 'fire hydrant', 'stop sign', 'parking meter', 'bench', 'bird', 'cat', 'dog', 'horse', 'sheep',
  'cow', 'elephant', 'bear', 'zebra', 'giraffe', 'backpack', 'umbrella', 'handbag', 'tie', 'suitcase', 'frisbee',
  'skis', 'snowboard', 'sports ball', 'kite', 'baseball bat', 'baseball glove', 'skateboard', 'surfboard',
  'tennis racket', 'bottle', 'wine glass', 'cup', 'fork', 'knife', 'spoon', 'bowl', 'banana', 'apple', 'sandwich',
  'orange', 'broccoli', 'carrot', 'hot dog', 'pizza', 'donut', 'cake', 'chair', 'couch', 'potted plant', 'bed',
  'dining table', 'toilet', 'tv', 'laptop', 'mouse', 'remote', 'keyboard', 'cell phone', 'microwave', 'oven',
  'toaster', 'sink', 'refrigerator', 'book', 'clock', 'vase', 'scissors', 'teddy bear', 'hair drier', 'toothbrush'];

/** A find ends after this many key frames without its kind. */
const MISSES = 2;
/** And it does not reach over a longer pause between two pictures: a gap in the recordings is not one find. */
const PAUSE = 30_000;
/** The strides of the grid a YOLOX model answers on. */
const STRIDES = [8, 16, 32];
const MOST_BOXES = 200;

const clamp = (v) => (v > 0 ? (v < 1 ? v : 1) : 0); // what is no number becomes 0

/** How much two boxes overlap: their common part over what both cover. */
export function iou(a, b) {
  const w = Math.min(a[2], b[2]) - Math.max(a[0], b[0]);
  const h = Math.min(a[3], b[3]) - Math.max(a[1], b[1]);
  if (w <= 0 || h <= 0) return 0;
  const both = w * h;
  return both / ((a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - both);
}

/** Of detections of one kind that cover each other the surest stays. */
export function suppress(found, limit = 0.45) {
  const kept = [];
  for (const one of [...found].sort((a, b) => b.sure - a.sure)) {
    if (kept.length >= MOST_BOXES) break;
    if (!kept.some((k) => k.kind === one.kind && iou(k.box, one.box) > limit)) kept.push(one);
  }
  return kept;
}

/** How many answers a YOLOX model of this side gives: one for each cell of its three grids. */
export const rows = (size) => STRIDES.reduce((n, stride) => n + Math.floor(size / stride) ** 2, 0);

/** The numbers of picture `i` in an output of a run over `n` pictures: they lie one after the other. */
export const ofBatch = (data, i, n) => data.subarray((data.length / n) * i, (data.length / n) * (i + 1));

/**
 * YOLOX: per grid cell (x, y, width, height, objectness, one score per kind), not yet turned into pixels.
 * `fit` [width, height] is how much of the model's square the picture took, so that boxes come as fractions of it.
 */
export function yolox(data, { size, kinds, fit, sure }) {
  const found = [];
  const step = 5 + kinds;
  let at = 0;
  for (const stride of STRIDES) {
    const cells = Math.floor(size / stride);
    for (let gy = 0; gy < cells; gy += 1) {
      for (let gx = 0; gx < cells; gx += 1, at += step) {
        const object = data[at + 4];
        if (!(object >= sure)) continue;
        let best = 0;
        let kind = 0;
        for (let k = 0; k < kinds; k += 1) {
          if (data[at + 5 + k] > best) { best = data[at + 5 + k]; kind = k; }
        }
        if (!(object * best >= sure)) continue;
        found.push({ kind, sure: object * best, box: yoloxBox(data[at], data[at + 1], data[at + 2], data[at + 3], gx, gy, stride, fit) });
      }
    }
  }
  return suppress(found);
}

/** The box of an answer of the grid cell (gx, gy) as fractions of the picture that took `fit` of the square. */
function yoloxBox(dx, dy, dw, dh, gx, gy, stride, fit) {
  const x = (dx + gx) * stride;
  const y = (dy + gy) * stride;
  const w = Math.exp(Math.min(dw, 20)) * stride;
  const h = Math.exp(Math.min(dh, 20)) * stride;
  return [clamp((x - w / 2) / fit[0]), clamp((y - h / 2) / fit[1]), clamp((x + w / 2) / fit[0]), clamp((y + h / 2) / fit[1])];
}

/** The numbers of one row the card kept: which answer of the run, x, y, width, height, objectness, the best score, its kind. */
export const KEPT = 8;

/**
 * The `count` rows the card kept of a run over `n` pictures, as one list per picture: in the order of the model's
 * answers, which the card does not keep.
 */
export function keptRows(data, count, { size, n }) {
  const all = Array.from({ length: count }, (_, i) => data.subarray(i * KEPT, (i + 1) * KEPT)).sort((a, b) => a[0] - b[0]);
  const each = rows(size);
  return Array.from({ length: n }, (_, i) => all.filter((row) => Math.floor(row[0] / each) === i));
}

/** What `yolox` finds, from the rows the card kept of one picture: the card only leaves out what cannot pass. */
export function yoloxKept(list, { size, fit, sure }) {
  const found = [];
  for (const [at, dx, dy, dw, dh, object, best, kind] of list) {
    if (!(object >= sure && object * best >= sure)) continue;
    let cell = at % rows(size);
    for (const stride of STRIDES) {
      const cells = Math.floor(size / stride);
      if (cell < cells * cells) {
        found.push({ kind, sure: object * best, box: yoloxBox(dx, dy, dw, dh, cell % cells, Math.floor(cell / cells), stride, fit) });
        break;
      }
      cell -= cells * cells;
    }
  }
  return suppress(found);
}

/**
 * D-FINE and RT-DETR in the two forms they are exported in. Nothing is thinned out: the model answers once per thing.
 * With `logits` (scores before the sigmoid, `kinds` per answer) and `boxes` as centre, width, height in fractions.
 */
export function detrLogits(logits, boxes, { kinds, sure }) {
  const found = [];
  for (let i = 0; i * kinds < logits.length; i += 1) {
    let best = -Infinity;
    let kind = 0;
    for (let k = 0; k < kinds; k += 1) {
      if (logits[i * kinds + k] > best) { best = logits[i * kinds + k]; kind = k; }
    }
    const score = 1 / (1 + Math.exp(-best));
    if (!(score >= sure)) continue;
    const [x, y, w, h] = [boxes[i * 4], boxes[i * 4 + 1], boxes[i * 4 + 2], boxes[i * 4 + 3]];
    found.push({ kind, sure: score, box: [clamp(x - w / 2), clamp(y - h / 2), clamp(x + w / 2), clamp(y + h / 2)] });
  }
  return found;
}

/** The other form (an input `orig_target_sizes`): a label, a score and two corners per answer, in pixels of `fit`. `labels` may be BigInts. */
export function detrLabels(labels, boxes, scores, { fit, sure }) {
  const found = [];
  for (let i = 0; i < scores.length; i += 1) {
    if (!(scores[i] >= sure)) continue;
    found.push({ kind: Number(labels[i]), sure: scores[i], box: [clamp(boxes[i * 4] / fit[0]), clamp(boxes[i * 4 + 1] / fit[1]), clamp(boxes[i * 4 + 2] / fit[0]), clamp(boxes[i * 4 + 3] / fit[1])] });
  }
  return found;
}

/** Whether a box stands in the area: the middle of its lower edge, the feet of a person, is in it. No area takes all. */
export const inside = (box, area) => !area || inPolygon((box[0] + box[2]) / 2, box[3], area);

/** A watch alerts again only after its area was empty this long. */
const EMPTY_AGAIN = 10_000;

/**
 * The alert of "object in an area". `found` are the detections of the chosen kinds in the area at a look, `time` the
 * moment of the look in ms, `state` what the call before gave ({ row, alerted, empty }; nothing at the start). An alert
 * when something is there in two looks in a row, then none until the area was empty for 10 seconds. { state, hit }:
 * `hit` the surest detection of the second look, or null.
 */
export function areaAlert(state = { row: 0, alerted: false, empty: null }, found, time) {
  const alerted = state.alerted && !(state.empty !== null && time - state.empty >= EMPTY_AGAIN);
  if (!found.length) return { state: { row: 0, alerted, empty: state.empty ?? time }, hit: null };
  const row = state.row + 1;
  const hit = !alerted && row >= 2 ? found.reduce((best, one) => (one.sure > best.sure ? one : best)) : null;
  return { state: { row, alerted: alerted || !!hit, empty: null }, hit };
}

/** What `areaAlert` is given by a watch that alerts from a number on: what was found, once that many are there. */
export const enough = (found, atLeast) => (found.length >= atLeast ? found : []);

/** A track that was not seen this long is over. */
const TRACK_FOR = 1000;
const TRACKS_AT_MOST = 100;
/** From this overlap on, two boxes of successive looks are matched by it rather than by the distance of their feet. */
const OVERLAP = 0.1;
/** Where an object stands: the middle of the lower edge of its box, as `inside` takes it. */
const foot = (box) => [(box[0] + box[2]) / 2, box[3]];

/**
 * Which object of this look is which of the looks before: of the same kind and near, the best match first. `found` are the
 * detections of a look, `time` its moment in ms, `state` what the call before gave ({ next, list }; nothing at the start).
 * A track is { id, kind, sure, box, foot, time }: `sure` the highest it had, `time` when it was last seen. An id is never
 * given twice, so a caller that drops the list keeps `next`.
 */
export function track(state = { next: 1, list: [] }, found, time) {
  const alive = state.list.filter((t) => time >= t.time && time - t.time <= TRACK_FOR);
  const pairs = []; // [how good, track, detection]
  alive.forEach((t, i) => found.forEach((d, j) => {
    if (d.kind !== t.kind) return;
    const over = iou(t.box, d.box);
    if (over >= OVERLAP) { pairs.push([1 + over, i, j]); return; }
    // Something small and quick leaves its own box between two looks: it may be as far away as the box is long.
    const [x, y] = foot(d.box);
    const far = Math.hypot(x - t.foot[0], y - t.foot[1]) / Math.max(t.box[2] - t.box[0], t.box[3] - t.box[1]);
    if (far < 1) pairs.push([1 - far, i, j]);
  }));
  const before = new Map(); // detection → its track
  const taken = new Set();
  for (const [, i, j] of pairs.sort((a, b) => b[0] - a[0])) {
    if (taken.has(i) || before.has(j)) continue;
    before.set(j, alive[i]);
    taken.add(i);
  }
  let next = state.next;
  const seen = found.map((d, j) => {
    const old = before.get(j);
    return { id: old ? old.id : next++, kind: d.kind, sure: Math.max(d.sure, old?.sure ?? 0), box: d.box, foot: foot(d.box), time };
  });
  return { next, list: [...seen, ...alive.filter((t, i) => !taken.has(i))].slice(0, TRACKS_AT_MOST) };
}

/** A track counts again only once it was this far from the line, as a part of the height of its box. */
const CLEAR = 0.15;
/** On which side of the way from `p` to `q` the point `r` is, y running down: 1 right of it, -1 left of it, 0 on it. */
const turn = (p, q, r) => Math.sign((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]));
/** How far `p` is from the piece between `a` and `b`. */
function distance(p, a, b) {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const k = clamp(((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy));
  return Math.hypot(p[0] - a[0] - k * dx, p[1] - a[1] - k * dy);
}

/**
 * Which tracks crossed the line [a, b] since the look before. The sign: seen from a towards b on the picture, an object
 * whose foot goes from the LEFT of the line to its RIGHT counts as `in`, the other way as `out` (a at the bottom, b at the
 * top: from the left half of the picture to the right half is in). Only the piece between a and b counts, and a track
 * counts again only after it was clearly away from it. `memory` is what the call before gave for this line, `aspect` the
 * picture's width over its height, so that distances are the same both ways. { memory, in, out, counted }: `counted` the
 * ids of the tracks that crossed.
 */
export function crossing(memory = new Map(), tracks, line, aspect = 1) {
  const wide = ([x, y]) => [x * aspect, y];
  const [a, b] = line.map(wide);
  const next = new Map(); // id → { at: the last foot that was not on the line, wait: counted and not away yet }
  let into = 0;
  let out = 0;
  const counted = [];
  for (const t of tracks) {
    const old = memory.get(t.id);
    const at = wide(t.foot);
    const side = turn(a, b, at);
    if (!side) { if (old) next.set(t.id, old); continue; }
    let wait = old?.wait ?? false;
    if (old && !wait && turn(a, b, old.at) !== side && turn(old.at, at, a) * turn(old.at, at, b) <= 0) {
      if (side > 0) into += 1; else out += 1;
      counted.push(t.id);
      wait = true;
    }
    if (wait && distance(at, a, b) >= CLEAR * (t.box[3] - t.box[1])) wait = false;
    next.set(t.id, { at, wait });
  }
  return { memory: next, in: into, out, counted };
}

/** The rectangle around an area, which is what the model is shown; the whole picture without one. */
export function around(area) {
  if (!area || !area.length) return [0, 0, 1, 1];
  const xs = area.map((p) => p[0]);
  const ys = area.map((p) => p[1]);
  return [clamp(Math.min(...xs)), clamp(Math.min(...ys)), clamp(Math.max(...xs)), clamp(Math.max(...ys))];
}

/**
 * The rectangle around an area with room for what stands in it: an object is in an area by its foot point, so the model
 * must also see what is above the area (a person on a flat piece of floor) and a little beside and below it.
 */
export function roomAround(area) {
  const [x1, y1, x2, y2] = around(area);
  const w = x2 - x1;
  const h = y2 - y1;
  return [clamp(x1 - Math.max(0.25 * w, 0.05)), clamp(y1 - Math.max(1.5 * h, 0.3)), clamp(x2 + Math.max(0.25 * w, 0.05)), clamp(y2 + Math.max(0.1 * h, 0.03))];
}

/**
 * What of a picture of w × h pixels the model is shown: the rectangle of whole pixels around `region`, how much of the
 * model's square it takes (`fit`: fitted into its top left, else stretched over it) and the part of the picture it is.
 */
export function cutOf(region, w, h, size, fitted) {
  const left = Math.min(w - 1, Math.floor(region[0] * w));
  const top = Math.min(h - 1, Math.floor(region[1] * h));
  const width = Math.max(1, Math.ceil(region[2] * w) - left);
  const height = Math.max(1, Math.ceil(region[3] * h) - top);
  const ratio = Math.min(size / width, size / height);
  const fit = fitted ? [Math.max(1, Math.round(width * ratio)), Math.max(1, Math.round(height * ratio))] : [size, size];
  return { left, top, width, height, fit, part: [left / w, top / h, (left + width) / w, (top + height) / h] };
}

/**
 * The same as the numbers the shader of the worker is given (12, the last two unused): where the rectangle begins and how
 * large it is, as fractions of the picture; `fit`; the side of the square; 1 for YOLOX (grey around it, blue-green-red,
 * 0 to 255), 0 for red-green-blue, 0 to 1; `still`, [width, height] of the small picture of a find.
 */
export const cutNumbers = ({ fit, part }, size, fitted, still) => Float32Array.of(part[0], part[1], part[2] - part[0], part[3] - part[1], fit[0], fit[1], size, fitted ? 1 : 0, still[0], still[1], 0, 0);

/** A box of a part of the picture as a box of the whole picture. */
export function intoPicture(box, part) {
  const w = part[2] - part[0];
  const h = part[3] - part[1];
  return [part[0] + box[0] * w, part[1] + box[1] * h, part[0] + box[2] * w, part[1] + box[3] * h];
}

/**
 * What the page draws of one picture: its surest `most` detections, each as [kind, sure, left, top, right, bottom], and
 * behind that, where it has either, the number of its track (`id`, else 0) and what a watch made of it (`mark`: 1 it is in
 * an area, 2 a line has just counted it, else 0).
 */
export const sightings = (found, most = 50) => [...found].sort((a, b) => b.sure - a.sure).slice(0, most).map((d) => [d.kind, d.sure, ...d.box, ...(d.id || d.mark ? [d.id || 0, d.mark || 0] : [])]);

/** How long the way of a followed object is kept, and how many of its points. */
const PATH_FOR = 5000;
const PATH_AT_MOST = 100;
/**
 * What is drawn of the followed objects after a look. `boxes` are its sightings with a number ([kind, sure, left, top,
 * right, bottom, id], in parts of the picture), `time` its moment in ms, `memory` what the call before gave (nothing at the
 * start): a Map id → { kind, sure, box, mark, path: [[time, x, y]], seen }. `path` is where the object stood (the middle of the
 * lower edge of its box) in the last 5 seconds. An object the look does not have stays as it was for `hold` ms, so that
 * one missed look does not make its box blink.
 */
export function trails(memory = new Map(), boxes, time, hold = 0) {
  const next = new Map();
  for (const [kind, sure, l, t, r, b, id, mark] of boxes) {
    if (!id) continue;
    const path = [...(memory.get(id)?.path ?? []), [time, (l + r) / 2, b]].filter(([at]) => at <= time && time - at <= PATH_FOR).slice(-PATH_AT_MOST);
    next.set(id, { kind, sure, box: [l, t, r, b], mark, path, seen: time });
  }
  for (const [id, old] of memory) if (!next.has(id) && time >= old.seen && time - old.seen <= hold) next.set(id, old);
  return next;
}

/** In how many ms a drawn box has gone about two thirds of the way to where the object is. */
const GLIDE = 90;
/** The box that is drawn `passed` ms later, on its way from `from` to `to`: only what is shown glides, never what is counted. */
export const glide = (from, to, passed) => { const k = 1 - Math.exp(-Math.max(0, passed) / GLIDE); return from.map((v, i) => v + (to[i] - v) * k); };

/** How many entries of a list of [time, …] ordered by time are before `time`. */
function earlier(list, time) {
  let [a, b] = [0, list.length];
  while (a < b) { const m = (a + b) >> 1; if (list[m][0] < time) a = m + 1; else b = m; }
  return a;
}

/** Puts pictures [time, boxes] into a list kept in the order of time, `most` at most: the oldest go first. */
export function keepSeen(list, pictures, most = 100_000) {
  for (const one of pictures) {
    const at = earlier(list, one[0]);
    list.splice(at, list[at]?.[0] === one[0] ? 1 : 0, one); // a picture sent again takes its own place
    if (list.length > most) list.shift();
  }
}

/** The entry of such a list nearest to `time` and not farther from it than `reach`, or null. */
export function nearest(list, time, reach) {
  const at = earlier(list, time);
  const [a, b] = [list[at - 1], list[at]];
  const one = a && (!b || time - a[0] <= b[0] - time) ? a : b;
  return one && Math.abs(one[0] - time) <= reach ? one : null;
}

/**
 * Joins what successive key frames show into finds, one per kind at a time: { id, from, to, at, kind, sure, box },
 * `at`, `sure` and `box` of the surest picture. `add(time, detections, part)` takes each picture looked at, those of a
 * part of the time in order, and answers [{ find, began, surer }] for the finds it touched; the finds of all parts are
 * numbered as one. `step`: every how many key frames one is looked at, which widens the time without a picture.
 */
export function joiner(step = 1) {
  const parted = []; // part → kind → { find, misses }
  let last = 0; // id of the newest find
  return {
    get count() { return last; },
    add(time, found, part = 0) {
      const open = (parted[part] ||= new Map());
      const best = new Map();
      for (const one of found) if (!(best.get(one.kind)?.sure >= one.sure)) best.set(one.kind, one);
      for (const [kind, o] of open) {
        if (time - o.find.to > PAUSE * step || (!best.has(kind) && ++o.misses >= MISSES)) open.delete(kind);
      }
      const touched = [];
      for (const [kind, one] of best) {
        const o = open.get(kind);
        if (!o) {
          const find = { id: ++last, from: time, to: time, at: time, kind, sure: one.sure, box: one.box };
          open.set(kind, { find, misses: 0 });
          touched.push({ find, began: true, surer: true });
          continue;
        }
        o.misses = 0;
        o.find.to = time;
        const surer = one.sure > o.find.sure;
        if (surer) Object.assign(o.find, { at: time, sure: one.sure, box: one.box });
        touched.push({ find: o.find, began: false, surer });
      }
      return touched;
    },
  };
}

/** A part of a search is not shorter than this of recorded time. */
const PART_AT_LEAST = 120_000;

/**
 * Cuts the period into `most` parts [from, to] of equal recorded time (`spans` [[from, to], …] in order, without overlap;
 * null while not known: equal parts of the period), fewer where a part would hold less than `least`. The parts cover the
 * whole period, also where nothing was recorded.
 */
export function parts(spans, from, to, most, least = PART_AT_LEAST) {
  const held = (spans || [[from, to]]).map(([a, z]) => [Math.max(a, from), Math.min(z, to)]).filter(([a, z]) => z > a);
  const total = held.reduce((sum, [a, z]) => sum + z - a, 0);
  const count = Math.max(1, Math.min(most, Math.floor(total / least)));
  const cuts = [from];
  let done = 0;
  for (const [a, z] of held) {
    while (cuts.length < count && (cuts.length * total) / count <= done + z - a) cuts.push(Math.round(a + (cuts.length * total) / count - done));
    done += z - a;
  }
  cuts.push(to);
  return cuts.slice(1).map((z, i) => [cuts[i], z]);
}

/**
 * The one find two finds are that meet at the border of two parts: of the same kind, `a` ending and `b` beginning no
 * farther than `reach` from it. { from, to, at, kind, sure, box }, `at` and `box` of the surer; else null.
 */
export function joinAt(a, b, border, reach) {
  if (a.kind !== b.kind || !(a.to <= border && border - a.to <= reach && b.from >= border && b.from - border <= reach)) return null;
  const surer = b.sure > a.sure ? b : a;
  return { from: a.from, to: b.to, at: surer.at, kind: a.kind, sure: surer.sure, box: surer.box };
}

const dims = (session, side, name) => session[`${side}Metadata`]?.find((m) => m.name === name)?.shape;
const known = (n) => Number.isInteger(n) && n > 0;

/**
 * The picture input of a loaded model: { image, sizes, size, batch }, `sizes` the name of the input `orig_target_sizes`
 * or null, `size` the side of the square (640 where the model leaves it open), `batch` whether one run takes several
 * pictures: the model leaves their number open (a name or -1); or null when it takes no square picture.
 */
export function pictureInput(session) {
  const names = session.inputNames || [];
  const sizes = names.includes('orig_target_sizes') ? 'orig_target_sizes' : null;
  const rest = names.filter((n) => n !== sizes);
  if (rest.length !== 1) return null;
  const shape = dims(session, 'input', rest[0]);
  if (!shape) return { image: rest[0], sizes, size: 640, batch: false };
  const [, channels, h, w] = shape;
  if (shape.length !== 4 || (known(channels) && channels !== 3) || (known(h) && known(w) && h !== w)) return null;
  const free = (first) => first !== undefined && !known(first);
  const batch = free(shape[0]) && (!sizes || free(dims(session, 'input', sizes)?.[0]));
  return { image: rest[0], sizes, size: known(h) ? h : known(w) ? w : 640, batch };
}

/**
 * What a loaded model is: { kind: 'yolox' | 'detr', size, kinds }, or { text } when it is neither. `ran` gives the
 * shapes of the outputs of a run, by name, where the model itself leaves them open.
 */
export function probe(session, ran = {}) {
  const input = pictureInput(session);
  if (!input) return { text: 'This model does not take a square picture as its input.' };
  const outputs = session.outputNames || [];
  const shape = (name) => ran[name] || dims(session, 'output', name) || [];
  const { size } = input;
  if (input.sizes) {
    // The shapes of labels, boxes and scores do not say how many kinds there are: the COCO list is taken.
    if (['labels', 'boxes', 'scores'].every((n) => outputs.includes(n))) return { kind: 'detr', size, kinds: COCO.length };
  } else if (outputs.includes('logits') && outputs.includes('pred_boxes')) {
    const kinds = shape('logits').at(-1);
    if (known(kinds)) return { kind: 'detr', size, kinds };
  } else if (outputs.length === 1) {
    const [, count, values] = shape(outputs[0]);
    if (shape(outputs[0]).length === 3 && count === rows(size) && known(values) && values > 5) return { kind: 'yolox', size, kinds: values - 5 };
  }
  return { text: 'This model is neither a YOLOX nor a D-FINE or RT-DETR model.' };
}

/**
 * A search's part that was one connection too many waits, without a socket, for another to be through (objects-worker.js).
 * Asked when `lane` is through and when its socket has closed, in either order: once both are so, its socket is let go
 * and the part to connect is answered, else null. Only once for a lane.
 */
export function handOver(lanes, lane) {
  if (!lane.done || lane.socket?.readyState !== 3) return null; // 3: closed, so its place at the service is free
  lane.socket = null;
  return lanes.find((other) => !other.done && !other.socket) ?? null;
}

/**
 * A running watch and what the service says of Object Tools (`now`): it is stopped when the model cannot serve it.
 * While Object Tools are off (also for the moment a model is replaced) it only waits, with `off` as the reason, and
 * stays kept as running: nobody stopped it.
 */
export function fitModel(watch, now, off, replaced) {
  if (!now.on) Object.assign(watch, { ended: off, now: null });
  else if (watch.kinds.some((kind) => kind >= now.kinds)) Object.assign(watch, { running: false, ended: replaced, now: null });
  else if (watch.ended === off) watch.ended = '';
}

/** Starting again what ended by itself: after each of the `waits` once, then no more until `reset`. */
export function restarts(waits) {
  let used = 0;
  return {
    next: () => (used < waits.length ? waits[used++] : null),
    reset: () => { used = 0; },
  };
}
