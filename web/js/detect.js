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

/** The rectangle around an area, which is what the model is shown; the whole picture without one. */
export function around(area) {
  if (!area || !area.length) return [0, 0, 1, 1];
  const xs = area.map((p) => p[0]);
  const ys = area.map((p) => p[1]);
  return [clamp(Math.min(...xs)), clamp(Math.min(...ys)), clamp(Math.max(...xs)), clamp(Math.max(...ys))];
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

/** What the page draws of one picture: its surest `most` detections, each as [kind, sure, left, top, right, bottom]. */
export const sightings = (found, most = 50) => [...found].sort((a, b) => b.sure - a.sure).slice(0, most).map((d) => [d.kind, d.sure, ...d.box]);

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
