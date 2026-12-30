// Self-check of what Object Tools reckons about a model's output (web\js\detect.js): node tools\objects-check.mjs
// All numbers are invented: no model, no picture, no browser.
import assert from 'node:assert/strict';
import { COCO, iou, suppress, rows, ofBatch, yolox, cutOf, cutNumbers, KEPT, keptRows, yoloxKept, detrLogits, detrLabels, inside, roomAround, areaAlert, enough, track, crossing, around, intoPicture, sightings, keepSeen, nearest, joiner, parts, joinAt, pictureInput, probe, trails, glide, handOver, restarts, fitModel } from '../web/js/detect.js';

const near = (got, want, what) => assert.ok(got.length === want.length && got.every((v, i) => Math.abs(v - want[i]) < 1e-5), `${what}: ${got} is not ${want}`);
const one = (kind, sure, box) => ({ kind, sure, box });

assert.equal(COCO.length, 80);
assert.equal(COCO[0], 'person');
assert.equal(COCO[79], 'toothbrush');

// Overlap and suppression.
assert.equal(iou([0, 0, 1, 1], [0, 0, 1, 1]), 1);
assert.equal(iou([0, 0, 0.1, 0.1], [0.5, 0.5, 0.6, 0.6]), 0);
const kept = suppress([one(0, 0.7, [0, 0, 0.5, 0.49]), one(0, 0.9, [0, 0, 0.5, 0.5]), one(2, 0.6, [0, 0, 0.5, 0.5])]);
assert.deepEqual(kept.map((d) => [d.kind, d.sure]), [[0, 0.9], [2, 0.6]]);

// YOLOX in a square of 64: 8×8, 4×4 and 2×2 cells; answer 80 is cell (0, 0) of the stride 32.
assert.equal(rows(64), 84);
assert.equal(rows(640), 8400);
assert.equal(rows(416), 3549);
const grid = new Float32Array(84 * 8);
grid.set([0.5, 0.5, 0, 0, 0.9, 0.1, 0.2, 0.8], 80 * 8);
grid.set([0.5, 0.5, 0, 0, 0.9, 0.1, 0.2, 0.7], 81 * 8); // the neighbour at 32 pixels: it does not cover the first
grid.set([0.5, 0.5, 0, 0, 0.2, 0.9, 0.2, 0.1], 0); // not sure enough
const found = yolox(grid, { size: 64, kinds: 3, fit: [64, 50], sure: 0.3 });
assert.deepEqual(found.map((d) => d.kind), [2, 2]);
near(found[0].box, [0, 0, 0.5, 0.64], 'yolox');
near(found[1].box, [0.5, 0, 1, 0.64], 'yolox, the neighbour');
assert.ok(Math.abs(found[0].sure - 0.72) < 1e-6);
assert.equal(yolox(grid, { size: 64, kinds: 3, fit: [64, 50], sure: 0.8 }).length, 0);

// Several pictures in one run: each is read from its own part of the output.
const two = new Float32Array(2 * grid.length);
two.set(grid, grid.length);
assert.equal(yolox(ofBatch(two, 0, 2), { size: 64, kinds: 3, fit: [64, 50], sure: 0.3 }).length, 0);
assert.deepEqual(yolox(ofBatch(two, 1, 2), { size: 64, kinds: 3, fit: [64, 50], sure: 0.3 }), found);
// The rows the card kept of two pictures, in the order it happened to write them, find what the whole answer does:
// [answer of the run, x, y, width, height, objectness, best score, kind].
const written = Float32Array.from([
  [84 + 81, 0.5, 0.5, 0, 0, 0.9, 0.7, 2],
  [84, 0.5, 0.5, 0, 0, 0.2, 0.9, 0], // not sure enough: the card leaves a little room
  [84 + 80, 0.5, 0.5, 0, 0, 0.9, 0.8, 2],
].flat());
assert.equal(written.length, 3 * KEPT);
const lists = keptRows(written, 3, { size: 64, n: 2 });
assert.deepEqual(lists.map((l) => l.map((r) => r[0])), [[], [84, 164, 165]]);
assert.deepEqual(yoloxKept(lists[1], { size: 64, fit: [64, 50], sure: 0.3 }), found);
assert.equal(yoloxKept(lists[1], { size: 64, fit: [64, 50], sure: 0.8 }).length, 0);

// What is cut of a picture and where it goes in the square: YOLOX fitted, DETR stretched; the numbers of the shader.
const full = cutOf([0, 0, 1, 1], 1920, 1080, 416, true);
assert.deepEqual([full.left, full.top, full.width, full.height, full.fit], [0, 0, 1920, 1080, [416, 234]]);
near(full.part, [0, 0, 1, 1], 'the whole picture');
const half = cutOf([0.5, 0.25, 1, 0.75], 1000, 800, 640, true);
assert.deepEqual([half.left, half.top, half.width, half.height, half.fit], [500, 200, 500, 400, [640, 512]]);
assert.deepEqual(cutOf([0.5, 0.25, 1, 0.75], 1000, 800, 640, false).fit, [640, 640]);
assert.equal(cutOf([1, 1, 1, 1], 1000, 800, 640, false).width, 1); // never nothing
near(cutNumbers(half, 640, true, [240, 192]), [0.5, 0.25, 0.5, 0.5, 640, 512, 640, 1, 240, 192, 0, 0], 'the numbers');
const logits = [-5, -5, -5, 3];
const boxes = [0.1, 0.1, 0.1, 0.1, 0.5, 0.5, 0.2, 0.4];
assert.equal(detrLogits(ofBatch(Float32Array.from(logits), 0, 2), ofBatch(Float32Array.from(boxes), 0, 2), { kinds: 2, sure: 0.5 }).length, 0);
near(detrLogits(ofBatch(Float32Array.from(logits), 1, 2), ofBatch(Float32Array.from(boxes), 1, 2), { kinds: 2, sure: 0.5 })[0].box, [0.4, 0.3, 0.6, 0.7], 'detr logits, the second picture');
assert.deepEqual(detrLabels(ofBatch(BigInt64Array.of(1n, 7n), 1, 2), ofBatch(Float32Array.of(0, 0, 1, 1, 0, 0, 640, 320), 1, 2), ofBatch(Float32Array.of(0.9, 0.8), 1, 2), { fit: [640, 640], sure: 0.5 }).map((x) => [x.kind, x.box]), [[7, [0, 0, 1, 0.5]]]);

// D-FINE, scores before the sigmoid and boxes as centre and size.
const d = detrLogits([-5, 3, -5, -5], [0.5, 0.5, 0.2, 0.4, 0.1, 0.1, 0.1, 0.1], { kinds: 2, sure: 0.5 });
assert.equal(d.length, 1);
assert.equal(d[0].kind, 1);
near(d[0].box, [0.4, 0.3, 0.6, 0.7], 'detr logits');
// The other form: labels, corners in pixels, scores.
const e = detrLabels(BigInt64Array.of(5n, 0n), [64, 32, 320, 700, 0, 0, 1, 1], [0.9, 0.2], { fit: [640, 640], sure: 0.5 });
assert.deepEqual(e.map((x) => x.kind), [5]);
near(e[0].box, [0.1, 0.05, 0.5, 1], 'detr labels');

// The area: the middle of the lower edge counts.
const area = [[0.4, 0.4], [0.8, 0.4], [0.8, 0.9], [0.4, 0.9]];
assert.ok(inside([0.5, 0.1, 0.7, 0.5], area), 'the feet are in it');
assert.ok(!inside([0.5, 0.5, 0.7, 0.95], area), 'the feet are below it');
assert.ok(!inside([0.1, 0.5, 0.3, 0.6], area));
assert.ok(inside([0.1, 0.5, 0.3, 0.6], null));
near(around([[0.2, 0.3], [0.9, 0.35], [0.5, 1.2]]), [0.2, 0.3, 0.9, 1], 'around');
near(around(null), [0, 0, 1, 1], 'around nothing');
near(intoPicture([0, 0.5, 1, 1], [0.2, 0.4, 0.6, 0.8]), [0.2, 0.6, 0.6, 0.8], 'into the picture');

// What is drawn over the picture: the surest first, cut to the most; kept by time; the nearest within reach.
assert.deepEqual(sightings([one(2, 0.5, [0, 0, 1, 1]), one(0, 0.9, [0.1, 0.2, 0.3, 0.4])]), [[0, 0.9, 0.1, 0.2, 0.3, 0.4], [2, 0.5, 0, 0, 1, 1]]);
assert.equal(sightings(Array.from({ length: 60 }, () => one(0, 0.5, [0, 0, 1, 1]))).length, 50);
const pictures = [];
keepSeen(pictures, [[2000, 'b'], [4000, 'd'], [3000, 'c'], [3000, 'again'], [1000, 'a']], 3);
assert.deepEqual(pictures, [[2000, 'b'], [3000, 'again'], [4000, 'd']]); // in order, one a time, the oldest gone
assert.equal(nearest(pictures, 3400, 500)[0], 3000);
assert.equal(nearest(pictures, 3600, 500)[0], 4000);
assert.equal(nearest(pictures, 1500, 500)[0], 2000);
assert.equal(nearest(pictures, 4600, 500), null);
assert.equal(nearest([], 1000, 500), null);

// Finds.
const box = [0.1, 0.1, 0.2, 0.5];
const joins = joiner();
let touched = joins.add(1000, [one(0, 0.6, box)]);
assert.deepEqual([touched.length, touched[0].began, touched[0].surer, touched[0].find.id], [1, true, true, 1]);
const first = touched[0].find;
touched = joins.add(2000, [one(0, 0.8, [0.2, 0.1, 0.3, 0.5]), one(0, 0.5, box)]);
assert.deepEqual([touched[0].began, touched[0].surer, first.to, first.at, first.sure], [false, true, 2000, 2000, 0.8]);
assert.equal(joins.add(3000, []).length, 0); // one empty picture does not end it
touched = joins.add(4000, [one(0, 0.7, box), one(2, 0.9, box)]);
assert.deepEqual(touched.map((t) => [t.find.id, t.began, t.surer]), [[1, false, false], [2, true, true]]); // two kinds apart
assert.deepEqual([first.from, first.to, first.at], [1000, 4000, 2000]); // the surest picture stays `at`
joins.add(5000, []);
joins.add(6000, []);
touched = joins.add(7000, [one(0, 0.6, box)]);
assert.deepEqual([touched[0].began, touched[0].find.id], [true, 3]); // two empty pictures ended it
touched = joins.add(7000 + 3_600_000, [one(0, 0.6, box)]);
assert.ok(touched[0].began, 'a gap in the recordings ends a find');
assert.equal(joins.count, 4);

// Two parts of a search feed one joiner in turns: each keeps its own open finds, and the numbers are of all.
const parted = joiner();
const [a1, b1] = [parted.add(1000, [one(0, 0.6, box)], 0)[0], parted.add(9_000_000, [one(0, 0.6, box)], 1)[0]];
const [a2, b2] = [parted.add(2000, [one(0, 0.6, box)], 0)[0], parted.add(9_001_000, [one(0, 0.6, box)], 1)[0]];
assert.deepEqual([a1.find.id, b1.find.id, a2.find, b2.find, a2.began, b2.began, parted.count], [1, 2, a1.find, b1.find, false, false, 2]);

// With every second key frame the time without a picture that ends a find is twice as long.
const [each, other] = [joiner(), joiner(2)];
for (const j of [each, other]) j.add(0, [one(0, 0.6, box)]);
assert.deepEqual([each.add(40_000, [one(0, 0.6, box)])[0].began, other.add(40_000, [one(0, 0.6, box)])[0].began, other.add(100_001, [one(0, 0.6, box)])[0].began], [true, false, true]);

// A search cut into parts: the whole period, without a gap or overlap, equal recorded time, 2 minutes a part at least.
const min = 60_000;
assert.deepEqual(parts(null, 0, 60 * min, 4), [[0, 15 * min], [15 * min, 30 * min], [30 * min, 45 * min], [45 * min, 60 * min]]);
const recorded = [[-5 * min, 4 * min], [30 * min, 32 * min], [50 * min, 70 * min]]; // 4 + 2 + 10 minutes of the period
const cut = parts(recorded, 0, 60 * min, 4);
assert.deepEqual(cut, [[0, 4 * min], [4 * min, 52 * min], [52 * min, 56 * min], [56 * min, 60 * min]]); // gaps do not count
assert.deepEqual(parts([[0, 7 * min]], 0, 60 * min, 4).length, 3);
assert.deepEqual(parts([[0, 4 * min - 1]], 0, 60 * min, 4), [[0, 60 * min]]);
assert.deepEqual(parts([], 0, 60 * min, 4), [[0, 60 * min]]);
const odd = parts([[7, 1_000_000]], 7, 1_000_000, 4);
assert.ok(odd.every(([a, z], i) => a === (i ? odd[i - 1][1] : 7) && Math.abs(z - a - (1_000_000 - 7) / 4) <= 1) && odd[3][1] === 1_000_000, 'whole and equal');

// Two finds that meet at a border of parts.
const [early, late] = [{ from: 1000, to: 8500, at: 2000, kind: 0, sure: 0.6, box: 'a' }, { from: 11_000, to: 12_000, at: 11_000, kind: 0, sure: 0.9, box: 'b' }];
assert.deepEqual(joinAt(early, late, 10_000, 2000), { from: 1000, to: 12_000, at: 11_000, kind: 0, sure: 0.9, box: 'b' });
assert.equal(joinAt(early, { ...late, sure: 0.5 }, 10_000, 2000).box, 'a');
assert.equal(joinAt(early, { ...late, kind: 2 }, 10_000, 2000), null);
assert.equal(joinAt({ ...early, to: 7999 }, late, 10_000, 2000), null);
assert.equal(joinAt(early, { ...late, from: 12_001 }, 10_000, 2000), null);
assert.equal(joinAt(late, early, 10_000, 2000), null);

// The alert of a watch: two looks in a row, then not again until the area was empty for 10 seconds.
const there = [one(0, 0.6, box), one(0, 0.9, box)];
const alerts = (looks) => {
  let state;
  return looks.map(([time, found]) => {
    const got = areaAlert(state, found, time);
    state = got.state;
    return got.hit?.sure ?? 0;
  });
};
assert.deepEqual(alerts([[0, there], [500, []]]), [0, 0], 'one look alone');
assert.deepEqual(alerts([[0, [one(0, 0.95, box)]], [500, there]]), [0, 0.9], 'two in a row, the surest of the second');
assert.deepEqual(alerts([[0, there], [500, there], [1000, there], [60_000, there]]), [0, 0.9, 0, 0], 'staying gives no second');
assert.deepEqual(alerts([[0, there], [500, there], [1000, []], [10_000, there], [10_500, there]]), [0, 0.9, 0, 0, 0], '9 s empty');
assert.deepEqual(alerts([[0, there], [500, there], [1000, []], [6000, []], [11_000, there], [11_500, there]]), [0, 0.9, 0, 0, 0, 0.9], '10 s empty');
assert.deepEqual(alerts([[0, there], [500, []], [1000, there], [1500, there]]), [0, 0, 0, 0.9], 'an empty look between resets the row');

// A count that alerts from a number on follows the same rule.
const over = (n) => alerts([0, 500, 1000].map((time) => [time, enough(there, n)]));
assert.deepEqual(over(2), [0, 0.9, 0], 'two there, alert at two');
assert.deepEqual(over(3), [0, 0, 0], 'never three');

// The tracker: the same object keeps its number.
const person = (x, y = 0.8, kind = 0, sure = 0.8) => one(kind, sure, [x - 0.05, y - 0.4, x + 0.05, y]);
const ids = (state) => state.list.map((t) => t.id);
let tracks = track(undefined, [person(0.2), person(0.7)], 0);
assert.deepEqual(ids(tracks), [1, 2]);
tracks = track(tracks, [person(0.72), person(0.23, 0.8, 0, 0.5)], 200);
assert.deepEqual(ids(tracks), [2, 1], 'by overlap, in whatever order they come');
assert.deepEqual([tracks.list[1].sure, tracks.list[1].foot[1]], [0.8, 0.8], 'the surest it was');
tracks = track(tracks, [person(0.31)], 400);
assert.deepEqual(ids(tracks), [1, 2], 'by the feet where the boxes hardly overlap; the unseen one is kept');
assert.deepEqual(ids(track(tracks, [person(0.31, 0.8, 2)], 600)), [3, 1, 2], 'another kind is another object');
assert.deepEqual(ids(track(tracks, [person(0.31)], 1400)), [1], 'the one not seen for a second is dropped');
assert.deepEqual(ids(track(tracks, [person(0.31)], 1401)), [3], 'a gap of more than a second');
assert.equal(track(undefined, Array.from({ length: 150 }, () => person(0.5)), 0).list.length, 100);

// What is drawn of the followed objects: the way of each, and a box over one missed look.
assert.deepEqual(sightings([{ ...one(0, 0.9, [0.1, 0.2, 0.3, 0.4]), id: 7 }]), [[0, 0.9, 0.1, 0.2, 0.3, 0.4, 7, 0]], 'the number of its track behind a sighting');
assert.deepEqual(sightings([{ ...one(0, 0.9, [0.1, 0.2, 0.3, 0.4]), mark: 2 }])[0].slice(6), [0, 2], 'and what a watch made of it');
let trail = trails(undefined, [[0, 0.8, 0.1, 0.2, 0.3, 0.6, 1], [2, 0.5, 0, 0, 1, 1]], 1000, 300);
assert.deepEqual([...trail.keys()], [1], 'only what has a number');
assert.deepEqual(trail.get(1).path, [[1000, 0.2, 0.6]], 'where it stands: the middle of the lower edge');
trail = trails(trail, [[0, 0.7, 0.2, 0.2, 0.4, 0.6, 1], [0, 0.6, 0.5, 0.5, 0.6, 0.9, 2]], 1200, 300);
assert.deepEqual(trail.get(1).path.map(([, x]) => Math.round(x * 10)), [2, 3]);
assert.deepEqual([trail.get(1).sure, trail.get(1).box[0]], [0.7, 0.2], 'as the last look had it');
trail = trails(trail, [[0, 0.7, 0.3, 0.2, 0.5, 0.6, 1]], 1400, 300);
assert.equal(trail.get(2).seen, 1200, 'kept over one missed look');
assert.equal(trails(trail, [], 1600, 300).size, 1, 'gone after `hold`');
assert.equal(trails(trail, [[0, 0.7, 0.3, 0.2, 0.5, 0.6, 1]], 6100, 300).get(1).path.length, 3, 'the way is the last 5 seconds');
assert.equal(trails(trail, [[0, 0.7, 0.3, 0.2, 0.5, 0.6, 1]], 6300, 300).get(1).path.length, 2);
assert.equal(Array.from({ length: 150 }).reduce((m, _, i) => trails(m, [[0, 0.7, 0.3, 0.2, 0.5, 0.6, 1]], i * 10), undefined).get(1).path.length, 100);
assert.deepEqual(glide([0, 0], [1, 2], 0), [0, 0]);
assert.ok(glide([0], [1], 90)[0] > 0.6 && glide([0], [1], 90)[0] < 0.7 && glide([0], [1], 2000)[0] > 0.999, 'on its way, never past it');

// Crossing a line from the bottom to the top of the picture: from its left to its right is in.
const line = [[0.5, 1], [0.5, 0]];
const walk = (looks, across = line) => {
  let state;
  let memory;
  const sum = [0, 0];
  looks.forEach((found, i) => {
    state = track(state, found, i * 200);
    const got = crossing(memory, state.list, across, 16 / 9);
    memory = got.memory;
    assert.equal(got.counted.length, got.in + got.out, 'which tracks were counted');
    sum[0] += got.in;
    sum[1] += got.out;
  });
  return sum;
};
const path = (...xs) => xs.map((x) => [person(x)]);
assert.deepEqual(walk(path(0.44, 0.48, 0.52, 0.56)), [1, 0], 'left to right is in');
assert.deepEqual(walk(path(0.56, 0.52, 0.48, 0.44)), [0, 1], 'right to left is out');
assert.deepEqual(walk(path(0.44, 0.52), [line[1], line[0]]), [0, 1], 'the line the other way round');
assert.deepEqual(walk(path(0.48, 0.5, 0.52)), [1, 0], 'a look right on the line');
assert.deepEqual(walk(path(0.44, 0.52), [[0.5, 0.5], [0.5, 0]]), [0, 0], 'beyond the end of the piece');
assert.deepEqual(walk(path(0.48, 0.51, 0.49, 0.51, 0.49, 0.51)), [1, 0], 'wobbling on the line counts once');
assert.deepEqual(walk(path(0.48, 0.52, 0.56, 0.52, 0.48)), [1, 1], 'clearly away, then back');
assert.deepEqual(walk([[person(0.48), person(0.52, 0.4)], [person(0.52), person(0.56, 0.4)]]), [1, 0], 'one crosses beside one that stays');
assert.deepEqual(walk([[person(0.48), person(0.48, 0.4)], [person(0.52), person(0.52, 0.4)]]), [2, 0], 'two at once');
assert.deepEqual(walk([...path(0.48), [], [], [], [], [], [], ...path(0.52)]), [0, 0], 'lost and found again on the other side');

// A watched area has room above it for who stands in it, and stays inside the picture.
near(roomAround([[0.4, 0.6], [0.6, 0.6], [0.6, 0.7], [0.4, 0.7]]), [0.35, 0.3, 0.65, 0.73], 'room around a floor');
near(roomAround([[0, 0], [1, 0], [1, 1]]), [0, 0, 1, 1], 'room around all');

// What a model is.
const model = (inputs, outputs) => ({
  inputNames: inputs.map((i) => i[0]), inputMetadata: inputs.map(([name, shape]) => ({ name, shape })),
  outputNames: outputs.map((o) => o[0]), outputMetadata: outputs.map(([name, shape]) => ({ name, shape })),
});
const image = (side) => ['images', [1, 3, side, side]];
assert.deepEqual(probe(model([image(416)], [['output', [1, 3549, 85]]])), { kind: 'yolox', size: 416, kinds: 80 });
assert.deepEqual(probe(model([image(640)], [['output', [1, 8400, 9]]])), { kind: 'yolox', size: 640, kinds: 4 });
const open = model([['pixel_values', ['batch', 3, 'height', 'width']]], [['logits', ['batch', 'queries', 'classes']], ['pred_boxes', ['batch', 'queries', 4]]]);
assert.ok(probe(open).text, 'the number of kinds is not known before a run');
assert.deepEqual(probe(open, { logits: [1, 300, 80] }), { kind: 'detr', size: 640, kinds: 80 });
assert.equal(pictureInput(open).sizes, null);
const sized = model([image(640), ['orig_target_sizes', ['N', 2]]], [['labels', ['N', 300]], ['boxes', ['N', 300, 4]], ['scores', ['N', 300]]]);
assert.deepEqual(probe(sized), { kind: 'detr', size: 640, kinds: 80 });
assert.deepEqual(pictureInput(sized), { image: 'images', sizes: 'orig_target_sizes', size: 640, batch: false });
// Whether one run takes several pictures: the number of them is left open.
assert.equal(pictureInput(model([image(416)], [])).batch, false);
assert.equal(pictureInput(open).batch, true);
assert.equal(pictureInput(model([['images', [-1, 3, 416, 416]]], [])).batch, true);
assert.equal(pictureInput(model([['images', ['batch', 3, 640, 640]], ['orig_target_sizes', [1, 2]]], [])).batch, false);
for (const [why, other] of [
  ['words', model([['input_ids', [1, 'n']]], [['logits', [1, 2]]])],
  ['not square', model([['images', [1, 3, 480, 640]]], [['output', [1, 6300, 85]]])],
  ['one channel', model([['images', [1, 1, 640, 640]]], [['output', [1, 8400, 85]]])],
  ['a classifier', model([image(224)], [['output', [1, 1000]]])],
  ['another grid', model([image(640)], [['output', [1, 25200, 85]]])],
  ['two pictures', model([image(640), ['mask', [1, 3, 640, 640]]], [['output', [1, 8400, 85]]])],
]) assert.ok(probe(other).text, why);

// The part of a search that waits for a seat is connected once another is through and closed, whichever comes first.
for (const closedFirst of [true, false]) {
  const socket = { readyState: 2 };
  const a = { done: false, socket };
  const b = { done: false, socket: null };
  const lanes = [a, b];
  const connected = [];
  const pass = () => { const rest = handOver(lanes, a); if (rest) { rest.socket = {}; connected.push(rest); } };
  const close = () => { socket.readyState = 3; pass(); };
  const through = () => { a.done = true; pass(); };
  for (const step of closedFirst ? [close, through, through] : [through, close, close]) step();
  assert.deepEqual(connected, [b], `closed ${closedFirst ? 'first' : 'last'}`);
}

// Object Tools off for a moment does not stop a watch: it waits and goes on. A model that lacks a kind stops it.
const watch = { running: true, ended: '', kinds: [2] };
const fit = (on, kinds) => { fitModel(watch, { on, kinds }, 'off', 'replaced'); return [watch.running, watch.ended]; };
assert.deepEqual(fit(false, null), [true, 'off']);
assert.deepEqual(fit(true, 80), [true, '']);
assert.deepEqual(fit(true, 2), [false, 'replaced']);

// Watches that ended by themselves are started again after each wait once, and anew after a reset.
const waits = restarts([5, 30]);
assert.deepEqual([waits.next(), waits.next(), waits.next(), waits.next()], [5, 30, null, null]);
waits.reset();
assert.equal(waits.next(), 5);

console.log('objects: all passed');
