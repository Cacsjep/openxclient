// Object Tools: everything with a model, off the page's thread. A worker is used for searches or for watches (below,
// "watching"), never both. For a search the service sends the recorded key frames of a span
// (/api/archive/objects), in two halves over two connections; here each is decoded, its privacy mask painted, the model run and the finds joined.
// The page only ever hears words. This file is served with a policy of its own that lets WebAssembly be
// compiled, the page is not: so the runtime is loaded here and nowhere else.
//   in:  { type: 'probe', file }  { type: 'stop' }
//        { type: 'start', camera, from, to, recorded, step, reason, model, wanted, sure, area }: `step` 2 looks at every other key frame
//   out: probed, ready ({ engine, parts: [[from, to], …] }), progress ({ reached: a time per part, looked, perSecond, every }),
//        find, forget, seen, end ({ why, text, spent }: spent is ms and counts, for whoever measures)
//   watching live cameras:
//   in:  { type: 'watch', model, watches: [{ id, camera, kinds, sure, rate, use, area, line, atLeast, counts }] }: always all
//        that shall run, [] stops; `use` 'alert' (also when missing), 'count' or 'line'; `counts` { in, out, most } is where
//        the counters of a new id start
//        { type: 'show', cameras }: whose pictures are in sight, the only ones 'seen' is told of
//        { type: 'reset', id }: the counters of that watch to zero
//   out: watching ({ engine }), states (each second), hit (with `count` of a counting watch), seen ({ camera, time, w, h,
//        boxes }), end ({ why: 'error', text })
//
// The video goes through the decoder as a stream and a model that takes several pictures gets them in one run. Where it
// can, a picture stays on the graphics card from the decoder to the model, and only what was found comes back: what
// costs is the crossing to and from the card, not the reckoning.
import * as ort from '../vendor/onnxruntime/ort.webgpu.min.mjs';
import { decodable, lengthPrefixed } from './live.js';
import { paintMask } from './privacy.js';
import { pictureInput, probe, rows, parts, ofBatch, yolox, KEPT, keptRows, yoloxKept, detrLogits, detrLabels, inside as inArea, around, roomAround, cutOf, cutNumbers, intoPicture, sightings, joiner, areaAlert, enough, track, crossing } from './detect.js';

const CONNECTIONS = 2; // one connection of the service gives at most about 285 pictures a second, two 509; one model session takes what both bring, as a second would wait for the first at the graphics card
const FINDS_AT_MOST = 5000;
const PICTURES_AT_MOST = 500; // finds that keep their small picture, the newest
const THUMB_WIDTH = 240;
const MODEL_AT_MOST = 128 * 1024 * 1024; // what the service takes
const CORNERS_AT_MOST = 64;
const INBOX_AT_MOST = 500; // the service waits for 'taken': far more than it may send ahead
const IN_FLIGHT = 24; // pictures of one connection inside its decoder or out of it and not yet looked at
const BATCH = 16; // pictures in one run of a model that takes more than one
const TALLEST = 16_384; // pixels of a canvas: the squares of a run made in memory stand one under the other
const BATCH_WAIT = 25; // ms a picture waits for a full run while more are on their way: a run costs much the same, full or not
const IDLE = 30; // ms without anything new: the decoder holds its last pictures back, so they are asked for (6.12)
const FAILURES_AT_MOST = 5; // pictures in a row the decoder gave nothing for
const FETCH_FOR = 120_000;
const CREATE_FOR = 120_000;
const RUN_FOR = 60_000;
const DECODE_FOR = 10_000;
const OPEN_FOR = 30_000;
const SILENT_FOR = 120_000;

// One thread: more would need the page to be isolated from other origins.
ort.env.wasm.numThreads = 1;
ort.env.wasm.proxy = false;
ort.env.wasm.wasmPaths = new URL('../vendor/onnxruntime/', import.meta.url).href;
ort.env.logLevel = 'error';

/** An error whose words are meant for the user. */
class Said extends Error {}

const within = (promise, ms, text) => new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Said(text)), ms);
  promise.then((v) => { clearTimeout(timer); resolve(v); }, (e) => { clearTimeout(timer); reject(e); });
});

// ---------- the model

// Loading and running take turns: a session does one thing at a time, also when a new search overtakes an old one.
let turn = Promise.resolve();
function inTurn(work) {
  const done = turn.then(work);
  turn = done.catch(() => {});
  return done;
}

/** One run over `n` pictures, which lie one after the other in `data`: numbers in memory, or a tensor on the card. */
function run(session, input, data, n = 1) {
  const { image, sizes, size } = input;
  const feeds = { [image]: data instanceof ort.Tensor ? data : new ort.Tensor('float32', data, [n, 3, size, size]) };
  if (sizes) feeds[sizes] = new ort.Tensor('int64', new BigInt64Array(2 * n).fill(BigInt(size)), [n, 2]);
  return within(session.run(feeds), RUN_FOR, 'The model takes too long for one picture.');
}
const release = (outputs) => { for (const t of Object.values(outputs)) t.dispose?.(); };

/** The outputs of a run with their numbers in memory: a YOLOX model's stay on the card until they are asked for. */
async function fetched(outputs) {
  const all = {};
  for (const [name, t] of Object.entries(outputs)) all[name] = { dims: t.dims, data: t.location === 'gpu-buffer' ? await within(t.getData(), RUN_FOR, 'The graphics card does not give the result back.') : t.data };
  return all;
}

async function engines() {
  let gpu = null;
  try { gpu = await within(navigator.gpu.requestAdapter(), DECODE_FOR, 'no adapter'); } catch { /* no WebGPU here */ }
  return gpu ? ['webgpu', 'wasm'] : ['wasm'];
}

/**
 * A model of these bytes on the graphics card, or on the processor when that fails. It is run once on an empty
 * picture, because some models load and then fail, and the run says the shapes a model leaves open.
 */
async function load(bytes, side = 0, kind = '') {
  let failed;
  for (const engine of await engines()) {
    let session = null;
    try {
      // A YOLOX model answers about thousands of places, of which a few count: they are picked on the card (cardOf).
      const stays = engine === 'webgpu' && kind === 'yolox' ? { preferredOutputLocation: 'gpu-buffer' } : {};
      session = await within(ort.InferenceSession.create(bytes, { executionProviders: [engine], graphOptimizationLevel: 'all', ...stays }), CREATE_FOR, 'The model takes too long to load.');
      const input = pictureInput(session);
      const ran = {};
      if (input) {
        if (side) input.size = side;
        const outputs = await run(session, input, new Float32Array(3 * input.size * input.size));
        for (const [name, t] of Object.entries(outputs)) ran[name] = t.dims;
        release(outputs);
      }
      return { session, engine, input, ran };
    } catch (e) {
      console.warn(`model on ${engine}:`, e);
      failed = e;
      session?.release().catch(() => {});
    }
  }
  throw failed instanceof Said ? failed : new Said('This browser cannot load the model.');
}

let held = null; // the model of the last search, kept while its file is the same: { etag, session, engine, input }

function forgetModel() {
  held?.session.release().catch(() => {});
  held = null;
}

async function modelOf({ url, etag, size, kind }) {
  if (held && held.etag === etag) return held;
  forgetModel();
  let bytes;
  try {
    const answer = await fetch(url, { credentials: 'same-origin', signal: AbortSignal.timeout(FETCH_FOR) });
    if (!answer.ok) throw new Said(answer.status === 404 ? 'The model is gone.' : 'The model could not be fetched.');
    bytes = await answer.arrayBuffer();
  } catch (e) {
    throw e instanceof Said ? e : new Said('The model could not be fetched.');
  }
  const made = await load(bytes, size, kind);
  if (!made.input) {
    made.session.release().catch(() => {});
    throw new Said('This model does not take a square picture as its input.');
  }
  held = { etag, ...made };
  return held;
}

async function probeFile(file) {
  try {
    if (!file || file.size > MODEL_AT_MOST) throw new Said('A model may be 128 MB at most.');
    const answer = await inTurn(async () => {
      const made = await load(await file.arrayBuffer());
      const what = probe(made.session, made.ran);
      made.session.release().catch(() => {});
      return { ...what, engine: made.engine };
    });
    if (answer.text) postMessage({ type: 'probed', ok: false, text: answer.text });
    else postMessage({ type: 'probed', ok: true, ...answer });
  } catch (e) {
    console.warn('probe:', e);
    postMessage({ type: 'probed', ok: false, text: e instanceof Said ? e.message : 'This file is not a model the browser can load.' });
  }
}

// ---------- a picture on the graphics card

// `main` scales and cuts a decoded picture into the model's square without its leaving the card: what prepare() does in
// memory, one sample between four pixels for each point as createImageBitmap with 'low' takes it, in 8 bits as the canvas
// holds it. `still` makes the whole picture small, for a find, four samples to a point.
const CUT = `
struct Cut { origin: vec2f, span: vec2f, fit: vec2f, side: f32, yolox: f32, still: vec2f, unused: vec2f }
@group(0) @binding(0) var picture: texture_external;
@group(0) @binding(1) var smooth_: sampler;
@group(0) @binding(2) var<uniform> cut: Cut;
@group(0) @binding(3) var<storage, read_write> square: array<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3u) {
  let side = u32(cut.side);
  if (at.x >= side || at.y >= side) { return; }
  var color = vec3f(114.0 / 255.0);
  if (f32(at.x) < cut.fit.x && f32(at.y) < cut.fit.y) {
    let edge = vec2f(0.5) / vec2f(textureDimensions(picture));
    let uv = cut.origin + (vec2f(at.xy) + 0.5) / cut.fit * cut.span;
    color = textureSampleBaseClampToEdge(picture, smooth_, clamp(uv, cut.origin + edge, cut.origin + cut.span - edge)).rgb;
  }
  color = floor(color * 255.0 + 0.47); // 0.47: the canvas rounds a half downwards, and a level counts for a faint find
  if (cut.yolox == 1.0) { color = color.bgr; } else { color = color / 255.0; }
  let p = at.y * side + at.x;
  square[p] = color.x;
  square[side * side + p] = color.y;
  square[2u * side * side + p] = color.z;
}

@group(0) @binding(4) var<storage, read_write> small: array<u32>;

@compute @workgroup_size(8, 8)
fn still(@builtin(global_invocation_id) at: vec3u) {
  let size = vec2u(cut.still);
  if (at.x >= size.x || at.y >= size.y) { return; }
  var sum = vec3f(0.0);
  for (var i = 0u; i < 4u; i++) {
    let off = vec2f(f32(i % 2u), f32(i / 2u)) * 0.5 + 0.25;
    sum += textureSampleBaseClampToEdge(picture, smooth_, (vec2f(at.xy) + off) / cut.still).rgb;
  }
  small[at.y * size.x + at.x] = pack4x8unorm(vec4f(sum / 4.0, 1.0));
}`;

// Keeps the rows of a YOLOX answer that may pass the sureness, the test of yolox() with a little room: that decides.
const SIFT = `
struct Want { total: u32, step: u32, room: u32, sure: f32 }
struct Row { at: f32, x: f32, y: f32, w: f32, h: f32, object: f32, best: f32, kind: f32 }
struct Kept { count: atomic<u32>, pad: array<u32, 7>, rows: array<Row> }
@group(0) @binding(0) var<uniform> want: Want;
@group(0) @binding(1) var<storage, read> answers: array<f32>;
@group(0) @binding(2) var<storage, read_write> kept: Kept;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= want.total) { return; }
  let at = id.x * want.step;
  let object = answers[at + 4u];
  if (!(object >= want.sure)) { return; }
  var best = 0.0;
  var kind = 0u;
  for (var k = 5u; k < want.step; k++) {
    if (answers[at + k] > best) { best = answers[at + k]; kind = k - 5u; }
  }
  if (!(object * best >= want.sure)) { return; }
  let i = atomicAdd(&kept.count, 1u);
  if (i < want.room) { kept.rows[i] = Row(f32(id.x), answers[at], answers[at + 1u], answers[at + 2u], answers[at + 3u], object, best, f32(kind)); }
}`;

/**
 * What one search holds on the card, for a model of this side that takes `most` pictures: a square for each decoded
 * picture that waits, and the input of a run. `destroy` gives all of it back.
 */
async function cardOf(device, size, most) {
  const module = device.createShaderModule({ code: CUT });
  const [pipeline, shrinker] = await Promise.all(['main', 'still'].map((entryPoint) => device.createComputePipelineAsync({ layout: 'auto', compute: { module, entryPoint } })));
  const sampler = device.createSampler({ magFilter: 'linear', minFilter: 'linear' });
  const bytes = 3 * 4 * size * size;
  const held = [];
  const free = [];
  const stills = [];
  const buffer = (length, usage) => {
    const made = device.createBuffer({ size: length, usage });
    held.push(made);
    return made;
  };
  const numbers = buffer(48, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST);
  const input = buffer(bytes * most, GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC);
  const sifter = await device.createComputePipelineAsync({ layout: 'auto', compute: { module: device.createShaderModule({ code: SIFT }), entryPoint: 'main' } });
  const room = 128 * most; // rows of one run; more than that and the whole answer is read instead
  const length = 4 * KEPT * (room + 1); // the count stands where a row would
  const want = buffer(16, GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST);
  const kept = buffer(length, GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST);
  const read = buffer(length, GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST);
  return {
    /**
     * The rows of a YOLOX answer on the card, [n, answers, 5 + kinds], that may pass `sure`: { count, data } of KEPT
     * numbers each, or null when there are too many to hold.
     */
    async sift(answer, sure) {
      const [n, each, step] = answer.dims;
      const total = n * each;
      const values = new ArrayBuffer(16);
      new Uint32Array(values, 0, 3).set([total, step, room]);
      new Float32Array(values, 12, 1)[0] = sure * 0.999;
      device.queue.writeBuffer(want, 0, values);
      const bound = device.createBindGroup({
        layout: sifter.getBindGroupLayout(0),
        entries: [want, answer.gpuBuffer, kept].map((of, binding) => ({ binding, resource: { buffer: of } })),
      });
      const commands = device.createCommandEncoder();
      commands.clearBuffer(kept, 0, 4);
      const pass = commands.beginComputePass();
      pass.setPipeline(sifter);
      pass.setBindGroup(0, bound);
      pass.dispatchWorkgroups(Math.ceil(total / 64));
      pass.end();
      commands.copyBufferToBuffer(kept, 0, read, 0, length);
      device.queue.submit([commands.finish()]);
      await within(read.mapAsync(GPUMapMode.READ), RUN_FOR, 'The graphics card does not give the result back.');
      const all = read.getMappedRange().slice(0);
      read.unmap();
      const count = new Uint32Array(all, 0, 1)[0];
      return count > room ? null : { count, data: new Float32Array(all, 4 * KEPT, count * KEPT) };
    },
    /**
     * Cuts a decoded picture (`values`: cutNumbers) into a square for the model and, `still` [width, height], into its
     * small picture. The picture may be closed at once.
     */
    cut(frame, values, still) {
      const square = free.pop() || buffer(bytes, GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC);
      const need = 4 * still[0] * still[1];
      const at = stills.findIndex((one) => one.size === need);
      const small = at < 0 ? buffer(need, GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC) : stills.splice(at, 1)[0];
      device.queue.writeBuffer(numbers, 0, values);
      const source = device.importExternalTexture({ source: frame });
      const commands = device.createCommandEncoder();
      const pass = commands.beginComputePass();
      for (const [of, binding, out, across, down] of [[pipeline, 3, square, size, size], [shrinker, 4, small, ...still]]) {
        pass.setPipeline(of);
        pass.setBindGroup(0, device.createBindGroup({
          layout: of.getBindGroupLayout(0),
          entries: [{ binding: 0, resource: source }, { binding: 1, resource: sampler }, { binding: 2, resource: { buffer: numbers } }, { binding, resource: { buffer: out } }],
        }));
        pass.dispatchWorkgroups(Math.ceil(across / 8), Math.ceil(down / 8));
      }
      pass.end();
      device.queue.submit([commands.finish()]);
      return { square, small };
    },
    /** The small picture as a canvas. It is asked of the card at once: the buffer may be given back right after. */
    async still(small, [width, height]) {
      const copy = device.createBuffer({ size: small.size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
      try {
        const commands = device.createCommandEncoder();
        commands.copyBufferToBuffer(small, 0, copy, 0, small.size);
        device.queue.submit([commands.finish()]);
        await within(copy.mapAsync(GPUMapMode.READ), RUN_FOR, 'The graphics card does not give the picture back.');
        const made = new OffscreenCanvas(width, height);
        made.getContext('2d', { alpha: false }).putImageData(new ImageData(new Uint8ClampedArray(copy.getMappedRange().slice(0)), width, height), 0, 0);
        return made;
      } finally {
        copy.destroy();
      }
    },
    /** These squares, one after the other, as the input of one run. */
    input(squares) {
      const commands = device.createCommandEncoder();
      squares.forEach((square, i) => commands.copyBufferToBuffer(square, 0, input, i * bytes, bytes));
      device.queue.submit([commands.finish()]);
      return ort.Tensor.fromGpuBuffer(input, { dataType: 'float32', dims: [squares.length, 3, size, size] });
    },
    /** What a picture that was looked at held is for the next one. */
    give({ square, small }) {
      free.push(square);
      stills.push(small);
    },
    destroy() { held.splice(0).forEach((made) => made.destroy()); },
  };
}

// ---------- a picture in memory, for a search and for watches

const sized = (c, w, h) => { if (c.canvas.width !== w || c.canvas.height !== h) { c.canvas.width = w; c.canvas.height = h; } };

/** The picture on `whole` ({ canvas, ctx }) with its mask painted, which is done before anything is cut from it. It stays: no lift here. */
function painted(whole, picture, over_it, w, h) {
  sized(whole, w, h);
  whole.ctx.drawImage(picture, 0, 0, w, h);
  paintMask(whole.ctx, picture, over_it, false, w, h);
  return whole.canvas;
}

/** The part of a picture the model is shown, in the size it takes in the model's square. */
const cutSmall = (source, cut) => createImageBitmap(source, cut.left, cut.top, cut.width, cut.height, { resizeWidth: cut.fit[0], resizeHeight: cut.fit[1], resizeQuality: 'low' });

/** Draws the small pictures of `items` one under the other, reads them back in one go and fills `input` with their numbers. */
async function fill(ctx, input, items, size, isYolox) {
  for (const [i, one] of items.entries()) {
    // YOLOX: the picture fitted into the top left of a grey square, blue-green-red, 0 to 255.
    if (isYolox) {
      ctx.fillStyle = 'rgb(114, 114, 114)';
      ctx.fillRect(0, i * size, size, size);
    }
    ctx.drawImage(await within(one.small, DECODE_FOR, 'The picture could not be made smaller.'), 0, i * size);
  }
  const px = ctx.getImageData(0, 0, size, size * items.length).data;
  const n = size * size;
  // D-FINE and RT-DETR: the picture stretched to the square, red-green-blue, 0 to 1.
  const [first, last, scale] = isYolox ? [2, 0, 1] : [0, 2, 1 / 255];
  for (let item = 0, p = 0; item < items.length; item += 1) {
    for (let i = 3 * n * item, end = i + n; i < end; i += 1, p += 4) {
      input[i] = px[p + first] * scale;
      input[n + i] = px[p + 1] * scale;
      input[2 * n + i] = px[p + last] * scale;
    }
  }
}

/** A YOLOX model answers about every place of its grids: an answer of another shape is not read. */
function asYolox(answer, size, kinds) {
  const [, each, step] = answer.dims;
  if (each !== rows(size) || step !== 5 + kinds) throw new Said('The model does not answer as a YOLOX model does.');
}

/** What the model found in picture `i` of `n` that were run together. `spec`: { kind, kinds } of the model. */
function detections(model, spec, out, i, n, fit, sure) {
  const { size } = model.input;
  const one = (name) => ofBatch(out[name].data, i, n);
  if (spec.kind === 'yolox') return yolox(one(model.session.outputNames[0]), { size, kinds: spec.kinds, fit, sure });
  if (model.input.sizes) return detrLabels(one('labels'), one('boxes'), one('scores'), { fit: [size, size], sure });
  return detrLogits(one('logits'), one('pred_boxes'), { kinds: out.logits.dims.at(-1), sure });
}

// ---------- a search

/** A mask word as the service sends it: none, or cells and methods. */
const isMask = (m) => m === null || (Number.isInteger(m?.size) && m.size > 0 && typeof m.cells === 'string' && m.cells.length === m.size * m.size && Array.isArray(m.methods));
const isPoint = (p) => Array.isArray(p) && p.length === 2 && p.every(Number.isFinite);
const isArea = (a) => a === null || (Array.isArray(a) && a.length >= 3 && a.length <= CORNERS_AT_MOST && a.every(isPoint));
/** A line of a watch: two points that are not the same. */
const isLine = (l) => Array.isArray(l) && l.length === 2 && l.every(isPoint) && (l[0][0] !== l[1][0] || l[0][1] !== l[1][1]);
const median = (list) => (list.length ? [...list].sort((a, b) => a - b)[list.length >> 1] : null);

function search(job) {
  const area = job.area ?? null;
  const wanted = new Set(job.wanted);
  const step = job.step === 2 ? 2 : 1;
  const joins = joiner(step);
  // One for each connection, which reads its part of the time and has its own decoder, set-up and mask; `end` where the
  // part ends, `to` the last time asked for.
  const lanes = parts(job.recorded, job.from, job.to, CONNECTIONS).map(([from, end], n, all) => ({
    n, from, end, to: n < all.length - 1 ? end - 1 : end, // the service takes both ends: the border is the next part's
    socket: null, // null: not open yet, or closed
    done: false,
    inbox: [], // what the service sent and was not dealt with yet, in its order; null: the socket closed
    inside: new Map(), // number → a picture the decoder has: { time, mask, message, since }
    marks: [], // { after, at }: how far the service had read, told when the pictures before it are looked at
    decoder: null,
    flushing: false,
    proven: false, // the decoder has given a picture out: until then it gets one at a time
    ways: [], way: 0, tried: 0, failures: 0,
    blocked: false, // a word or a JPEG picture is being dealt with: nothing after it is read meanwhile
    config: null,
    mask: undefined, // until the service said it: no picture is looked at before (AGENTS.md 6.12)
    reached: from,
    previous: null,
    taken: 0,
    told: 0, // when 'taken' was last said
    heard: 0,
    delivered: 0, // when the socket last gave something
    stirred: 0, // when the socket or the decoder last did
  }));
  const ready = []; // decoded and not yet looked at, in the order they came out: { lane, number, time, w, h, fit, part, small, thumb }
  const dirty = new Set(); // finds the page does not have as they are
  const thumbs = new Map(); // id → the small picture of a find that was not sent yet
  const looks = []; // when the last looks were, for the speed
  const gaps = []; // times between successive pictures looked at
  const canvases = [];
  const spent = { decode: 0, prepare: 0, run: 0, pictures: 0, runs: 0, flushes: 0, batch: 0 }; // ms and counts, for whoever measures
  let model = null;
  let number = 0; // of the pictures given to decode; it is their timestamp in the decoder
  let single = false; // the model failed with several pictures
  let most = 1; // pictures in one run
  let woken = null;
  let over = false; // nothing more is read or looked at
  let silent = false; // a newer search took over: nothing is said either
  let looked = 0;
  let changed = false;
  let unsaid = []; // [time, boxes] of the pictures with a find in them that the page was not told of
  let sending = Promise.resolve();
  let ticker = 0;

  const say = (m) => { if (!silent) postMessage(m); };
  const send = ({ socket }, m) => { if (socket?.readyState === 1) socket.send(JSON.stringify(m)); };
  const sayTaken = (lane) => { lane.told = performance.now(); send(lane, { taken: lane.taken }); };
  const took = (lane, n) => { lane.taken += n; sayTaken(lane); };
  const unlooked = (lane) => ready.reduce((n, one) => n + (one.lane === lane), 0);
  const canvas = (w, h, options) => {
    const made = new OffscreenCanvas(w, h);
    canvases.push(made);
    return { canvas: made, ctx: made.getContext('2d', { alpha: false, ...options }) };
  };
  let whole = null; // a picture with its mask painted
  const region = isArea(area) ? around(area) : [0, 0, 1, 1]; // what the model is shown of a picture
  const all = region.join() === '0,0,1,1';
  let squares = null; // what the model is shown, one square under the other: read back in one go
  let input = null; // the numbers of them
  let device = null; // the runtime's own graphics card
  let card = null; // what this search holds on it
  let carded = null; // null until the first picture tried it, then whether pictures stay on the card

  const wake = () => woken?.();
  /** Until something happens (true) or, with `ms`, that long has passed without (false). */
  const pause = (ms) => new Promise((resolve) => {
    let timer = 0;
    const done = (happened) => { clearTimeout(timer); woken = null; resolve(happened); };
    if (ms !== undefined) timer = setTimeout(() => done(false), ms);
    woken = () => done(true);
  });

  function closeDecoder(lane) {
    try { if (lane.decoder && lane.decoder.state !== 'closed') lane.decoder.close(); } catch { /* closed already */ }
    lane.decoder = null;
    lane.flushing = false;
    lane.proven = false;
    lane.inside.clear();
  }

  // ----- what goes to the page

  /** Sends the finds that changed, one after the other so that none overtakes another. */
  function flush() {
    sending = sending.then(async () => {
      const list = [...dirty];
      dirty.clear();
      for (const find of list) {
        const now = { ...find };
        const thumb = thumbs.get(find.id);
        thumbs.delete(find.id);
        let picture = null;
        if (thumb && find.id > joins.count - PICTURES_AT_MOST) {
          try { picture = await within(Promise.resolve(thumb).then((made) => made.convertToBlob({ type: 'image/jpeg', quality: 0.75 })), DECODE_FOR, 'no picture'); } catch { /* the find goes without one */ }
        }
        say({ type: 'find', find: { ...now, picture } });
      }
    });
    return sending;
  }

  /** What was seen in the pictures looked at since the last time: the page draws it over the one that plays. */
  function tellSeen() {
    if (!unsaid.length) return;
    say({ type: 'seen', pictures: unsaid });
    unsaid = [];
  }

  function progress() {
    if (!changed) return;
    changed = false;
    const now = performance.now();
    while (looks.length && now - looks[0] > 5000) looks.shift();
    const perSecond = looks.length > 1 ? Math.round(((looks.length - 1) * 10000) / (looks[looks.length - 1] - looks[0] || 1)) / 10 : 0;
    say({ type: 'progress', reached: lanes.map((lane) => lane.reached), looked, perSecond, every: median(gaps) });
  }

  async function finish(why, text = '') {
    if (over) return;
    over = true;
    clearInterval(ticker);
    for (const lane of lanes) {
      lane.inbox.length = 0;
      lane.socket?.close();
      closeDecoder(lane);
    }
    ready.splice(0).forEach(discard);
    wake();
    progress();
    tellSeen();
    await flush();
    say({ type: 'end', why, text, spent });
    inTurn(() => card?.destroy()); // after the run that may still read it
    for (const c of canvases) c.width = c.height = 1;
    thumbs.clear();
  }

  // ----- the decoder

  function failed(lane) {
    lane.failures += 1;
    if (lane.failures >= FAILURES_AT_MOST) finish('error', 'This browser cannot decode the video of this camera.');
  }

  /** The decoder failed or does not answer: what was inside is lost, and the other form of the stream may work. */
  function broke(lane, which, why) {
    if (which !== lane.decoder || over) return;
    console.warn('decode:', why);
    const lost = [...lane.inside.values()];
    const worked = lane.proven;
    closeDecoder(lane);
    lane.way = (lane.way + 1) % lane.ways.length;
    // One that gave nothing yet had one picture only: every form of the stream is tried with it before it is given up.
    if (!worked && ++lane.tried < lane.ways.length) lane.inbox.unshift(...lost.map((one) => one.message));
    else {
      lane.tried = 0;
      took(lane, lost.length);
      failed(lane);
    }
    wake();
  }

  function give(lane, message, dv) {
    const { config: setup, prefixed } = lane.ways[lane.way];
    number += 1;
    lane.stirred = performance.now();
    lane.inside.set(number, { time: dv.getUint32(8) * 4294967296 + dv.getUint32(12), mask: lane.mask, message, since: lane.stirred });
    try {
      if (!lane.decoder) {
        const made = new VideoDecoder({
          output: (frame) => {
            const one = made === lane.decoder ? lane.inside.get(frame.timestamp) : null;
            if (!one) { frame.close(); return; }
            lane.inside.delete(frame.timestamp);
            lane.stirred = performance.now();
            spent.decode += lane.stirred - one.since;
            lane.proven = true;
            lane.tried = 0;
            lane.failures = 0;
            shrink(lane, frame, frame.timestamp, one.time, one.mask);
            wake();
          },
          error: (e) => broke(lane, made, e),
        });
        lane.decoder = made;
        made.configure(setup);
      }
      const data = new Uint8Array(message, 16);
      lane.decoder.decode(new EncodedVideoChunk({ type: 'key', timestamp: number, data: prefixed ? lengthPrefixed(data) : data }));
    } catch (e) {
      broke(lane, lane.decoder, e);
    }
  }

  /** Asks for the pictures the decoder holds back. The next one given to it has to be a key frame: each is. */
  function drain(lane) {
    const which = lane.decoder;
    const last = number;
    lane.flushing = true;
    lane.stirred = performance.now();
    spent.flushes += 1;
    which.flush().then(() => {
      if (which !== lane.decoder) return;
      lane.flushing = false;
      for (const n of [...lane.inside.keys()]) {
        if (n > last) continue;
        lane.inside.delete(n); // nothing came of it
        took(lane, 1);
        failed(lane);
      }
      wake();
    }, (e) => broke(lane, which, e));
  }

  /**
   * Takes what a connection gave, in its order, as far as it can be done at once: video into its decoder, the mask that
   * holds for the pictures after it, how far the service read. It stops before what has to wait until every picture
   * before it is looked at: another set-up, the end, a JPEG picture.
   */
  function feed(lane) {
    const { inbox, inside } = lane;
    while (!over && !lane.blocked && inbox.length) {
      if (!lane.proven && inside.size) return; // also no word: a picture that is tried again keeps its mask
      const message = inbox[0];
      if (message instanceof ArrayBuffer) {
        const dv = message.byteLength > 16 ? new DataView(message) : null;
        if (!dv || lane.mask === undefined || !lane.config || dv.getUint32(4) !== lane.config.generation) { inbox.shift(); took(lane, 1); continue; }
        if (dv.getUint8(0) === 2 || lane.config.kind === 'jpeg' || inside.size + unlooked(lane) >= IN_FLIGHT) return;
        inbox.shift();
        give(lane, message, dv);
      } else if (message?.type === 'mask') {
        inbox.shift();
        lane.mask = isMask(message.mask) ? message.mask : undefined;
      } else if (message?.type === 'progress') {
        inbox.shift();
        if (Number.isFinite(message.at)) lane.marks.push({ after: number, at: message.at });
      } else return;
    }
  }

  /** How far the service read, as far as the pictures of it are looked at. */
  function arrive(lane) {
    const first = ready.find((one) => one.lane === lane)?.number ?? lane.inside.keys().next().value ?? Infinity;
    while (lane.marks.length && lane.marks[0].after < first) {
      const { at } = lane.marks.shift();
      lane.reached = Math.max(lane.reached, at);
      changed = true;
    }
  }

  // ----- a picture

  /**
   * Whether this browser and this model take a picture that stays on the card, tried with the first one, which goes the
   * other way meanwhile: the picture is cut there and the model run on it once.
   */
  function tryCard(frame, values, still) {
    carded = false;
    let held = null;
    let thrown = null;
    device.pushErrorScope('validation');
    try { held = card.cut(frame, values, still); } catch (e) { thrown = e; }
    device.popErrorScope().then(async (refused) => {
      if (thrown || refused) throw thrown || refused;
      await inTurn(async () => {
        const out = await run(model.session, model.input, card.input([held.square]));
        const answer = out[model.session.outputNames[0]];
        try {
          if (answer.location === 'gpu-buffer') await card.sift(answer, job.sure);
        } finally {
          release(out);
        }
      });
      card.give(held);
      carded = !over;
    }).catch((e) => { if (!over) console.warn('pictures are not kept on the graphics card:', e); });
  }

  /**
   * Cuts what is needed of a decoded picture, small, and lets the picture go at once: a hardware decoder gives out
   * only a few pictures while they are held (6.12), and no run would get its pictures together. A picture of video
   * without a mask stays on the card; a mask is painted in memory only (6.12).
   */
  function shrink(lane, picture, at, time, over_it) {
    const from = performance.now();
    const w = picture.displayWidth || picture.width;
    const h = picture.displayHeight || picture.height;
    const { size } = model.input;
    const fitted = job.model.kind === 'yolox';
    const cut = cutOf(region, w, h, size, fitted);
    const still = [THUMB_WIDTH, Math.max(1, Math.round((THUMB_WIDTH * h) / w))]; // the small picture of a find
    const one = { lane, number: at, came: performance.now(), time, fit: cut.fit, part: cut.part, still };
    try {
      const video = over_it === null && picture instanceof VideoFrame;
      if (video && card && carded === null) tryCard(picture, cutNumbers(cut, size, fitted, still), still);
      if (video && carded) {
        try {
          one.held = card.cut(picture, cutNumbers(cut, size, fitted, still), still);
        } catch (e) {
          console.warn('pictures are not kept on the graphics card:', e);
          carded = false;
        }
      }
      if (!one.held) {
        const source = over_it ? painted(whole ||= canvas(w, h), picture, over_it, w, h) : picture;
        one.small = cutSmall(source, cut);
        // The small picture of a find shows the whole picture: what the model is shown will do for it without an area.
        one.thumb = all ? null : createImageBitmap(source, { resizeWidth: still[0], resizeHeight: still[1] });
      }
      for (const made of [one.small, one.thumb]) made?.catch(() => {}); // said where it is waited for
      ready.push(one);
    } catch (e) {
      console.warn('picture:', e);
      finish('error', 'The search failed in this browser.');
    } finally {
      picture.close();
      spent.prepare += performance.now() - from;
    }
  }

  function discard({ held, small, thumb }) {
    if (held) card.give(held);
    for (const made of [small, thumb]) made?.then((bitmap) => bitmap.close(), () => {});
  }

  /** The numbers of a run from the small pictures: on the graphics card those are there, and all are read back in one go. */
  async function prepare(items) {
    const { size } = model.input;
    squares ||= canvas(size, size * most, { willReadFrequently: false });
    input ||= new Float32Array(3 * size * size * most);
    await fill(squares.ctx, input, items, size, job.model.kind === 'yolox');
  }

  /** What the model found in each of the pictures run together, from a run's outputs. */
  async function found(out, items) {
    const { size } = model.input;
    const n = items.length;
    const answer = out[model.session.outputNames[0]];
    if (job.model.kind === 'yolox') {
      asYolox(answer, size, job.model.kinds);
      // Pictures that stayed on the card: their answers do too, and only what may count is brought down.
      const sifted = items[0].held && answer.location === 'gpu-buffer' ? await card.sift(answer, job.sure) : null;
      if (sifted) return keptRows(sifted.data, sifted.count, { size, n }).map((list, i) => yoloxKept(list, { size, fit: items[i].fit, sure: job.sure }));
    }
    const all = await fetched(out);
    return items.map((one, i) => detections(model, job.model, all, i, n, one.fit, job.sure));
  }

  /** The finds of one picture; those of one connection come in the order of time. */
  async function look(one, detected) {
    const { lane, time } = one;
    // Waited for before anything is counted: a search stopped meanwhile has no half-told picture.
    const picture = await (one.thumb ?? one.small);
    if (over) return;
    const found = detected
      .filter((d) => wanted.has(d.kind))
      .map((d) => ({ ...d, box: intoPicture(d.box, one.part) }))
      .filter((d) => inArea(d.box, area));
    looked += 1;
    spent.pictures += 1;
    looks.push(performance.now());
    if (looks.length > 1000) looks.shift();
    if (lane.previous !== null && time > lane.previous && time - lane.previous <= 30_000 * step) { gaps.push(time - lane.previous); if (gaps.length > 200) gaps.shift(); }
    lane.previous = time;
    if (found.length) unsaid.push([time, sightings(found)]);
    lane.reached = Math.max(lane.reached, time);
    changed = true;
    const touched = joins.add(time, found, lane.n);
    let thumb = null; // a canvas, or one that is on its way from the card
    if (touched.some((t) => t.surer)) {
      if (one.held) {
        thumb = card.still(one.held.small, one.still);
        thumb.catch(() => {}); // said where it is waited for
      } else {
        thumb = new OffscreenCanvas(...one.still);
        thumb.getContext('2d', { alpha: false }).drawImage(picture, 0, 0, ...one.still);
      }
    }
    for (const { find, began, surer } of touched) {
      if (find.id > FINDS_AT_MOST) { finish('limit', `The search stopped after ${FINDS_AT_MOST.toLocaleString('en-GB')} finds. Search a shorter time or a smaller area.`); return; }
      if (began && find.id > PICTURES_AT_MOST) say({ type: 'forget', id: find.id - PICTURES_AT_MOST });
      if (surer) thumbs.set(find.id, thumb); // one canvas for all finds of this picture: it is only read
      dirty.add(find);
    }
  }

  /** One run of the model over what is decoded, as many pictures as it takes at once. */
  async function lookAt(items) {
    try {
      const { size } = model.input;
      const n = items.length;
      let from = performance.now();
      let numbers;
      if (items[0].held) numbers = card.input(items.map((one) => one.held.square));
      else {
        await prepare(items);
        numbers = input.subarray(0, 3 * size * size * n);
      }
      spent.prepare += performance.now() - from;
      if (over) return;
      from = performance.now();
      let each;
      try {
        // Run and result take one turn: what the search holds on the card is not destroyed between them.
        each = await inTurn(async () => {
          const out = await run(model.session, model.input, numbers, n);
          try {
            return await found(out, items);
          } finally {
            release(out);
          }
        });
      } catch (e) {
        if (n === 1 || e instanceof Said) throw e;
        console.warn('model with several pictures, one at a time from here:', e);
        single = true;
        ready.unshift(...items.splice(0)); // prepared again, each alone
        return;
      }
      spent.run += performance.now() - from;
      spent.runs += 1;
      spent.batch = Math.max(spent.batch, n);
      for (let i = 0; i < n && !over; i += 1) await look(items[i], each[i]);
    } finally {
      items.forEach(discard);
      for (const lane of lanes) {
        const n = items.reduce((sum, one) => sum + (one.lane === lane), 0);
        if (n) took(lane, n);
        arrive(lane);
      }
    }
  }

  // ----- what comes from the service

  /** A part is through: its connection goes, and the search ends with the last. */
  async function through(lane) {
    lane.done = true;
    lane.inbox.length = 0; // its socket may have closed behind the end word: that is no break
    lane.reached = lane.end;
    changed = true;
    closeDecoder(lane);
    lane.socket?.close(); // when it is closed its place at the service is free (connect)
    if (lanes.every((other) => other.done)) await finish('done');
  }

  async function word(lane, m) {
    if (m?.type === 'session') {
      if (m.state === 'ok') return;
      // One connection too many, and another is there: this part is read when that one is through.
      if (m.state === 'limit' && lanes.some((other) => other !== lane && other.socket)) {
        lane.socket = null;
        lane.inbox.length = 0;
      } else finish(m.state === 'limit' ? 'limit' : 'refused', m.text || '');
    } else if (m?.type === 'config') {
      closeDecoder(lane);
      lane.config = m;
      lane.way = 0;
      lane.tried = 0;
      lane.ways = m.kind === 'jpeg' ? [] : await decodable(m);
      if (m.kind !== 'jpeg' && !lane.ways.length) finish('error', 'This browser cannot decode the video of this camera.');
    } else if (m?.type === 'end') {
      if (m.why === 'done') await through(lane);
      else finish(['stopped', 'limit', 'ended', 'error'].includes(m.why) ? m.why : 'error', m.text || '');
    }
  }

  /** A JPEG stream is decoded picture by picture. */
  async function still(lane, message) {
    const dv = new DataView(message);
    const at = ++number;
    const [time, then] = [dv.getUint32(8) * 4294967296 + dv.getUint32(12), lane.mask]; // the mask of now: more may be read meanwhile
    let picture = null;
    try { picture = await within(createImageBitmap(new Blob([new Uint8Array(message, 16)], { type: 'image/jpeg' })), DECODE_FOR, 'no picture'); } catch { /* counted below */ }
    if (over) { picture?.close(); return; }
    if (picture) { lane.failures = 0; shrink(lane, picture, at, time, then); } else { took(lane, 1); failed(lane); }
  }

  /** Whether what a connection gave next waits for every picture of it before (see feed). */
  function waits({ inbox, config }) {
    const next = inbox[0];
    return next !== undefined && (next === null || (next instanceof ArrayBuffer ? config?.kind === 'jpeg' || new DataView(next).getUint8(0) === 2 : next.type !== 'mask' && next.type !== 'progress'));
  }

  async function deal(lane) {
    const next = lane.inbox.shift();
    lane.blocked = true;
    if (next === null) await finish('error', 'The connection to the service broke.');
    else if (next instanceof ArrayBuffer) await still(lane, next);
    else await word(lane, next);
    lane.blocked = false;
    arrive(lane);
  }

  /**
   * The next pictures of a run, in the order they came out. One run takes pictures of one sort, all on the card or all
   * in memory; those of a connection are not taken past one of the other sort.
   */
  function batch(room) {
    const sort = !ready[0].held;
    const items = [];
    const rest = [];
    const barred = new Set();
    for (const one of ready) {
      if (items.length < room && !barred.has(one.lane) && !one.held === sort) items.push(one);
      else { rest.push(one); barred.add(one.lane); }
    }
    ready.splice(0, ready.length, ...rest);
    return items;
  }

  /** Looks at what is decoded, and asks a decoder for what it holds back when nothing else brings it out. */
  async function work() {
    while (!over) {
      lanes.forEach(feed);
      if (over) break;
      const now = performance.now();
      let coming = false; // more pictures are on their way: from a decoder or from a socket
      for (const lane of lanes) {
        const waiting = waits(lane);
        if (lane.inside.size) {
          if (lane.flushing) { if (now - lane.stirred >= DECODE_FOR) broke(lane, lane.decoder, 'The video decoder does not answer.'); }
          else if (waiting || !lane.proven || (!unlooked(lane) && now - lane.stirred >= IDLE)) drain(lane);
        }
        coming ||= !waiting && !lane.flushing && (lane.inside.size > 0 || now - lane.delivered < BATCH_WAIT);
      }
      const due = lanes.filter((lane) => waits(lane) && !lane.inside.size && !unlooked(lane));
      if (due.length) { await Promise.all(due.map(deal)); continue; } // side by side: a JPEG picture of each
      if (ready.length) {
        const room = single ? 1 : most;
        // A full run is waited for only while pictures are still coming.
        if (ready.length < room && coming) {
          const left = ready[0].came + BATCH_WAIT - now;
          if (left > 0) { await pause(left); continue; }
        }
        await lookAt(batch(room));
        for (const lane of lanes) lane.heard = performance.now();
        continue;
      }
      await pause(lanes.some((lane) => lane.inside.size) ? IDLE : undefined);
    }
  }

  function connect(lane) {
    const reason = job.reason ? `&reason=${encodeURIComponent(job.reason)}` : '';
    const every = step > 1 ? `&every=${step}` : '';
    const url = new URL(`../api/archive/objects?camera=${encodeURIComponent(job.camera)}&from=${Math.round(lane.from)}&to=${Math.round(lane.to)}${every}${reason}`, import.meta.url);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    const socket = new WebSocket(url);
    lane.socket = socket;
    lane.heard = performance.now();
    socket.binaryType = 'arraybuffer';
    const opening = setTimeout(() => { if (socket.readyState === 0 && !over) finish('error', 'The service did not open the search.'); }, OPEN_FOR);
    socket.onopen = () => clearTimeout(opening);
    const came = (message) => {
      lane.delivered = lane.stirred = performance.now();
      lane.inbox.push(message);
      feed(lane); // the decoder goes on while the model runs
      wake();
    };
    socket.onmessage = (e) => {
      if (over || lane.socket !== socket || lane.done) return;
      lane.heard = performance.now();
      if (lane.inbox.length >= INBOX_AT_MOST) { finish('error', 'The service sent more than was asked for.'); return; }
      if (typeof e.data !== 'string') { came(e.data); return; }
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      if (m) came(m);
    };
    socket.onclose = () => {
      clearTimeout(opening);
      if (over || lane.socket !== socket) return;
      if (!lane.done) { came(null); return; } // after what came before it: the last word may be in there
      lane.socket = null;
      const rest = lanes.find((other) => !other.done && !other.socket); // one that was one too many
      if (rest) connect(rest);
    };
  }

  /** Every few moments: what the pictures taken are, how far the search is, and whether the service still answers. */
  function tick() {
    const now = performance.now();
    for (const lane of lanes) {
      if (!lane.socket || lane.done) continue;
      if (now - lane.told >= 2000) sayTaken(lane); // the service ends a search it hears nothing of
      if (now - lane.heard > SILENT_FOR) { finish('error', 'The service has stopped answering.'); return; }
    }
    progress();
    tellSeen();
    if (dirty.size) flush();
  }

  (async () => {
    try {
      if (!isArea(area)) throw new Said('The area cannot be used.');
      model = await inTurn(() => modelOf(job.model));
      if (over) return;
      const { size } = model.input;
      if (model.input.batch) most = Math.max(1, Math.min(BATCH, Math.floor(TALLEST / size)));
      if (model.engine === 'webgpu') {
        try {
          // The runtime's own device: only a buffer of it can be a tensor.
          device = await ort.env.webgpu.device;
          card = await cardOf(device, size, most);
          device.lost.then(() => {
            if (over) return;
            forgetModel();
            finish('error', 'The graphics card stopped. Start the search again.');
          });
        } catch (e) {
          console.warn('pictures are not kept on the graphics card:', e);
          card = null;
        }
      }
      if (over) { inTurn(() => card?.destroy()); return; }
      say({ type: 'ready', engine: model.engine, parts: lanes.map((lane) => [lane.from, lane.end]) });
      lanes.forEach(connect);
      ticker = setInterval(tick, 300);
      await work();
    } catch (e) {
      console.warn('search:', e);
      finish('error', e instanceof Said ? e.message : 'The search failed in this browser.');
    }
  })();

  return {
    stop() {
      lanes.forEach((lane) => send(lane, { stop: true }));
      finish('stopped');
    },
    /** A newer search: this one ends without a word. */
    drop() {
      silent = true;
      lanes.forEach((lane) => send(lane, { stop: true }));
      finish('stopped');
    },
  };
}

// ---------- watching

const WATCHES_AT_MOST = 20;
const CAMERAS_AT_MOST = 8;
const RATE = 2; // looks a second when a watch names none
const RATE_AT_MOST = 10; // the speed High of the page
const TICK = 50; // ms between two questions which camera is due
const RATE_OVER = 3000; // ms the looks a second are counted over
const SLOW = 0.7; // of the looks wanted
const COUNTED_FOR = 1000; // ms the box of an object a line counted is marked
const STALE = 10_000; // ms without a picture: the watch says so
const SILENT = 20_000; // ms without a word or a picture: the camera is connected again
const AGAIN = [10_000, 30_000]; // ms until a lost camera is tried again: the first time, then each time
const BEHIND = 30; // pictures a decoder may be behind before those up to the next key frame are dropped
const HELD_AT_MOST = 150; // pictures kept while the browser is asked how to decode them
const HIT_SIDE = 320; // the longer side of the small picture of a hit
const STEPS = [480, 640, 960, 1280, 1920, 3840]; // the longer side of a stream the service takes (STEPS of live.rs)
const WAITING = new Set(['offline', 'unlicensed', 'disabled', 'unavailable']); // the service keeps the socket and checks

const NO_PICTURE = 'No picture comes from this camera.';
const NO_MASK = 'The privacy mask of this camera cannot be read here, so the camera is not watched.';
const NO_DECODE = 'This browser cannot decode the video of this camera.';
const TOO_MANY_CAMERAS = `No more than ${CAMERAS_AT_MOST} cameras can be watched at once.`;
const TOO_MANY_WATCHES = `No more than ${WATCHES_AT_MOST} watches can run at once.`;
const USES = new Set(['alert', 'count', 'line', 'see']); // 'see': the whole picture, only to show what the model finds: no alert, no counter
const AT_LEAST_AT_MOST = 99;

/** The counters a watch starts with, as the page kept them: whole numbers, else zero. */
function counted(counts) {
  const whole = (v) => (Number.isInteger(v) && v >= 0 ? v : 0);
  return { in: whole(counts?.in), out: whole(counts?.out), most: whole(counts?.most) };
}

/** The smallest stream of a camera that covers the model's square. */
function sizeFor(side) {
  const step = STEPS.find((s) => s >= side) ?? STEPS.at(-1);
  return `${step}x${(step / 16) * 9}`;
}

const dataUrl = (blob) => new Promise((resolve, reject) => {
  const reader = new FileReader();
  reader.onload = () => resolve(reader.result);
  reader.onerror = () => reject(reader.error);
  reader.readAsDataURL(blob);
});

/**
 * The watches of this worker: one live connection and one decoder for each camera, and at each look one run of the model
 * over the newest pictures of the cameras that are due, which every watch of a camera reads in its own way.
 */
function watcher() {
  // { id, camera: key of its camera or null, error, use, in, out, most, rate, left } and, of one that runs,
  // { sign, kinds, sure, area, line, enough: from how many on it alerts or null, alert, crossed, looks, since, inside }
  let watches = [];
  const cameras = new Map(); // id in small letters → camera
  let shown = new Set();
  let model = null; // loaded and ready
  let spec = null; // what the page said of the model
  let etag = null; // of the model that is loading or loaded
  let loads = 0;
  let most = 1;
  let single = false; // the model failed with several pictures
  let running = false;
  let queue = []; // the looks that wait for a run: one of a camera at most
  let squares = null;
  let input = null;
  let whole = null;
  let runs = []; // { at, ms } of the last runs
  let readyAt = 0;
  let ticker = 0;
  let toldAt = 0;

  const canvas = (w, h, options) => {
    const made = new OffscreenCanvas(w, h);
    return { canvas: made, ctx: made.getContext('2d', { alpha: false, ...options }) };
  };
  const of = (cam) => watches.filter((w) => w.camera === cam.key);

  // ----- a camera

  function dropLatest(cam) {
    cam.latest?.picture.close();
    cam.latest = null;
  }

  /** No object is followed over a stretch without pictures; the numbers of the tracks go on. */
  const untrack = (cam) => { for (const key of ['tracks', 'shows']) if (cam[key]) cam[key] = { next: cam[key].next, list: [] }; };

  /** What was seen in a row ends where no picture comes. */
  function broken(cam) {
    untrack(cam);
    for (const w of of(cam)) {
      if (w.alert) w.alert = { ...w.alert, row: 0 };
      w.looks = [];
      w.since = 0;
      w.inside = 0;
    }
  }

  function closeDecoder(cam) {
    try { if (cam.decoder && cam.decoder.state !== 'closed') cam.decoder.close(); } catch { /* closed already */ }
    cam.decoder = null;
    cam.inside.clear();
    cam.needKey = true;
  }

  function closeSocket(cam) {
    const old = cam.socket;
    cam.socket = null;
    if (old) {
      old.onopen = old.onmessage = old.onclose = null;
      try { old.close(); } catch { /* gone already */ }
    }
    closeDecoder(cam);
    dropLatest(cam);
    untrack(cam);
    cam.held = [];
  }

  /** The camera goes, and is tried again after a while. */
  function lost(cam, text) {
    closeSocket(cam);
    cam.problem = text;
    cam.retryAt = performance.now() + AGAIN[Math.min(cam.tries, AGAIN.length - 1)];
    cam.tries += 1;
    broken(cam);
  }

  const send = (cam, message) => { if (cam.socket?.readyState === 1) cam.socket.send(JSON.stringify(message)); };

  function askJpeg(cam) {
    closeDecoder(cam);
    cam.held = [];
    cam.onlyJpeg = true;
    cam.failures = 0;
    send(cam, { type: 'mode', want: 'jpeg' });
  }

  /** A newer picture: the one before it is let go at once, as a hardware decoder gives out only a few (6.12). */
  function keep(cam, picture, time, came) {
    dropLatest(cam);
    cam.latest = { picture, time, came };
    cam.came = performance.now();
    cam.problem = '';
    cam.failures = 0;
    cam.tries = 0;
  }

  /** The decoder failed: the next key frame starts another, with the other form of the stream if there is one. */
  function broke(cam, why) {
    console.warn('decode:', why);
    closeDecoder(cam);
    cam.failures += 1;
    if (cam.ways?.length) cam.way = (cam.way + 1) % cam.ways.length;
    if (cam.failures >= FAILURES_AT_MOST) askJpeg(cam);
  }

  function decode(cam, { data, key, time, came }) {
    if (cam.needKey && !key) return;
    const { config, prefixed } = cam.ways[cam.way];
    try {
      if (!cam.decoder) {
        const made = new VideoDecoder({
          output: (frame) => {
            const one = made === cam.decoder ? cam.inside.get(frame.timestamp) : null;
            if (!one || cam.mask === undefined) { frame.close(); return; }
            cam.inside.delete(frame.timestamp);
            keep(cam, frame, one.time, one.came);
          },
          error: (e) => { if (made === cam.decoder) broke(cam, e); },
        });
        cam.decoder = made;
        made.configure(config);
      } else if (cam.decoder.decodeQueueSize > BEHIND) {
        // The decoder is behind: nothing until the next key frame, and that one starts afresh.
        if (!key) { cam.needKey = true; return; }
        cam.decoder.reset();
        cam.decoder.configure(config);
        cam.inside.clear();
      }
      cam.needKey = false;
      cam.number += 1;
      cam.inside.set(cam.number, { time, came });
      if (cam.inside.size > HELD_AT_MOST) cam.inside.delete(cam.inside.keys().next().value); // nothing came of it
      cam.decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: cam.number, data: prefixed ? lengthPrefixed(data) : data }));
    } catch (e) {
      broke(cam, e);
    }
  }

  async function jpeg(cam, data, time, came) {
    if (cam.drawing) return; // one at a time: the next one is newer
    cam.drawing = true;
    const socket = cam.socket;
    let picture = null;
    try { picture = await within(createImageBitmap(new Blob([data], { type: 'image/jpeg' })), DECODE_FOR, 'no picture'); } catch { /* counted below */ }
    cam.drawing = false;
    if (socket !== cam.socket || cam.mask === undefined) { picture?.close(); return; }
    if (picture) keep(cam, picture, time, came);
    else if ((cam.failures += 1) >= FAILURES_AT_MOST) lost(cam, NO_DECODE);
  }

  function packet(cam, buffer) {
    cam.heard = performance.now();
    // Nothing of a camera is decoded before the service said its mask (AGENTS.md 6.12).
    if (buffer.byteLength <= 16 || !cam.config || cam.mask === undefined || cam.waiting) return;
    const dv = new DataView(buffer);
    if (dv.getUint32(4) !== cam.config.generation) return; // of a stream that is over
    const kind = dv.getUint8(0);
    const data = new Uint8Array(buffer, 16);
    const time = dv.getUint32(8) * 4294967296 + dv.getUint32(12);
    if (kind === 2) { jpeg(cam, data, time, cam.heard); return; }
    if (kind !== 1 || cam.config.kind === 'jpeg' || cam.onlyJpeg) return;
    const one = { data, key: (dv.getUint8(1) & 1) === 1, time, came: cam.heard };
    if (cam.ways) { decode(cam, one); return; }
    // Kept from the newest key frame on while the browser is asked.
    if (one.key) cam.held = [];
    else if (!cam.held.length) return;
    if (cam.held.length >= HELD_AT_MOST) cam.held = [];
    else cam.held.push(one);
  }

  async function setUp(cam, config) {
    closeDecoder(cam);
    cam.config = config;
    cam.ways = null;
    cam.way = 0;
    cam.held = [];
    if (config.kind === 'jpeg') return;
    const ways = 'VideoDecoder' in self ? await decodable(config) : [];
    if (cam.config !== config || !cam.socket) return; // another stream or another connection by now
    if (!ways.length) { askJpeg(cam); return; }
    cam.ways = ways;
    cam.held.splice(0).forEach((one) => decode(cam, one));
  }

  function word(cam, m) {
    cam.heard = performance.now();
    if (m.type === 'config') setUp(cam, m);
    else if (m.type === 'mask') {
      dropLatest(cam); // it was decoded under the mask before
      cam.mask = isMask(m.mask) ? m.mask : undefined;
      if (cam.mask === undefined) { cam.problem = NO_MASK; broken(cam); }
    } else if (m.type === 'state') {
      if (m.state === 'connecting') return;
      if (m.state === 'live') {
        if (cam.waiting) { cam.waiting = false; cam.came = 0; cam.opened = cam.heard; cam.problem = ''; }
      } else if (WAITING.has(m.state)) {
        cam.waiting = true;
        cam.problem = m.text || NO_PICTURE;
        cam.needKey = true;
        dropLatest(cam);
        broken(cam);
      } else lost(cam, m.state === 'masked' ? NO_MASK : m.text || NO_PICTURE); // limit, error and whatever a newer service may say
    }
  }

  function connect(cam) {
    closeSocket(cam);
    Object.assign(cam, { retryAt: 0, mask: undefined, config: null, ways: null, way: 0, waiting: false, onlyJpeg: false, failures: 0, came: 0 });
    cam.opened = cam.heard = performance.now();
    const url = new URL(`../api/live/${encodeURIComponent(cam.id)}?size=${sizeFor(model.input.size)}`, import.meta.url);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    let socket;
    try { socket = new WebSocket(url); } catch { lost(cam, NO_PICTURE); return; }
    cam.socket = socket;
    socket.binaryType = 'arraybuffer';
    socket.onmessage = (e) => {
      if (cam.socket !== socket) return;
      if (typeof e.data !== 'string') { packet(cam, e.data); return; }
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      if (m) word(cam, m);
    };
    socket.onclose = () => { if (cam.socket === socket) lost(cam, 'The connection to the service broke.'); };
  }

  // ----- a look

  /** Takes the newest picture of a camera that is due: cut for the model and small for a hit, then let go. */
  function take(cam) {
    if (!cam.came || cam.problem) return; // no picture to leave out: the watch says why
    if (cam.busy || !cam.latest) { of(cam).forEach((w) => { if (w.since) w.left += 1; }); return; }
    const { picture, time, came } = cam.latest;
    cam.latest = null;
    try {
      const w = picture.displayWidth || picture.width;
      const h = picture.displayHeight || picture.height;
      const cut = cutOf(cam.region, w, h, model.input.size, spec.kind === 'yolox');
      const source = cam.mask ? painted(whole ||= canvas(w, h), picture, cam.mask, w, h) : picture;
      const k = Math.min(1, HIT_SIDE / Math.max(w, h));
      const small = cutSmall(source, cut);
      const still = createImageBitmap(source, { resizeWidth: Math.max(1, Math.round(w * k)), resizeHeight: Math.max(1, Math.round(h * k)) });
      for (const made of [small, still]) made.catch(() => {}); // said where it is waited for
      cam.busy = true;
      queue.push({ cam, small, still, fit: cut.fit, part: cut.part, w, h, time: time > 0 ? time : Date.now(), came });
    } catch (e) {
      console.warn('picture:', e);
    } finally {
      picture.close();
    }
  }

  const inPixels = (box, { w, h }) => [box[0] * w, box[1] * h, box[2] * w, box[3] * h];
  const asks = (watch, d) => (!watch.kinds.size || watch.kinds.has(d.kind)) && d.sure >= watch.sure;

  async function tellHit(watch, look, hit, count) {
    const head = { type: 'hit', id: watch.id, camera: look.cam.id, time: look.time, kind: hit.kind, sure: hit.sure, box: inPixels(hit.box, look), w: look.w, h: look.h };
    if (watch.use === 'count') head.count = count;
    let picture = null;
    try {
      const small = await look.still;
      const made = new OffscreenCanvas(small.width, small.height);
      made.getContext('2d', { alpha: false }).drawImage(small, 0, 0);
      picture = await within(made.convertToBlob({ type: 'image/jpeg', quality: 0.75 }).then(dataUrl), DECODE_FOR, 'no picture');
    } catch (e) {
      console.warn('picture of a hit:', e); // the alert goes without one
    }
    if (watches.includes(watch)) postMessage({ ...head, picture });
  }

  /** What each watch of the camera makes of what the model found in its picture. */
  function read(look, detected) {
    const { cam } = look;
    const mine = of(cam);
    if (cameras.get(cam.key) !== cam || cam.problem || !mine.length) return null;
    const now = performance.now();
    const found = detected.map((d) => ({ ...d, box: intoPicture(d.box, look.part) }));
    cam.ages.push(now - look.came);
    if (cam.ages.length > 20) cam.ages.shift();
    // One track for all lines of the camera: what any of them asks for, at the lowest sureness.
    const lines = mine.filter((watch) => watch.use === 'line');
    if (lines.length) {
      const sure = Math.min(...lines.map((watch) => watch.sure));
      cam.tracks = track(cam.tracks, found.filter((d) => d.sure >= sure && lines.some((watch) => !watch.kinds.size || watch.kinds.has(d.kind))), look.time);
    }
    // What is shown is followed too, apart from the lines' tracks, to give each box its number.
    cam.shows = shown.has(cam.key) ? track(cam.shows, found.filter((d) => mine.some((watch) => asks(watch, d))), look.time) : undefined;
    const told = [];
    const marks = new Map(); // box → 1: in an area, 2: counted by a line a moment ago
    for (const watch of mine) {
      const there = found.filter((d) => asks(watch, d) && inArea(d.box, watch.area));
      if (watch.area) for (const d of there) marks.set(d.box, 1);
      watch.inside = there.length;
      watch.since ||= now;
      watch.looks.push(now);
      while (now - watch.looks[0] > RATE_OVER) watch.looks.shift();
      if (watch.use === 'count') watch.most = Math.max(watch.most, there.length);
      if (watch.use === 'line') {
        const got = crossing(watch.crossed, cam.tracks.list.filter((t) => asks(watch, t)), watch.line, look.w / look.h);
        watch.crossed = got.memory;
        for (const number of got.counted) (cam.counted ||= new Map()).set(number, look.time);
        watch.in += got.in;
        watch.out += got.out;
      }
      if (watch.enough === null) continue;
      const { state, hit } = areaAlert(watch.alert, enough(there, watch.enough), now);
      watch.alert = state;
      if (hit) told.push(tellHit(watch, look, hit, there.length));
    }
    if (shown.has(cam.key)) {
      for (const [number, at] of cam.counted || []) if (look.time < at || look.time - at > COUNTED_FOR) cam.counted.delete(number);
      for (const t of cam.tracks?.list || []) if (t.time === look.time && cam.counted?.has(t.id)) marks.set(t.box, 2);
      const ids = new Map(cam.shows.list.filter((t) => t.time === look.time).map((t) => [t.box, t.id]));
      const boxes = sightings(found.filter((d) => mine.some((watch) => asks(watch, d))).map((d) => ({ ...d, id: ids.get(d.box), mark: marks.get(d.box) })))
        .map(([kind, sure, l, t, r, b, ...more]) => [kind, sure, ...inPixels([l, t, r, b], look), ...more]);
      postMessage({ type: 'seen', camera: cam.id, time: look.time, w: look.w, h: look.h, boxes });
    }
    return Promise.all(told);
  }

  async function lookAt(looks) {
    const held = model;
    const used = spec;
    let told = [];
    let running = false; // the model itself runs: only its failure says something about the model
    try {
      const { size } = held.input;
      const n = looks.length;
      squares ||= canvas(size, size, { willReadFrequently: false });
      sized(squares, size, size * n);
      input = input?.length >= 3 * size * size * n ? input : new Float32Array(3 * size * size * most);
      await fill(squares.ctx, input, looks, size, used.kind === 'yolox');
      let from = 0;
      // Every watch leaves out what it is not sure enough of itself; the model's answer is read at the lowest.
      const sure = looks.map((look) => Math.min(...of(look.cam).map((w) => w.sure), 1));
      running = true;
      const each = await inTurn(async () => {
        from = performance.now();
        const out = await run(held.session, held.input, input.subarray(0, 3 * size * size * n), n);
        try {
          if (used.kind === 'yolox') asYolox(out[held.session.outputNames[0]], size, used.kinds);
          const all = await fetched(out);
          return looks.map((look, i) => detections(held, used, all, i, n, look.fit, sure[i]));
        } finally {
          release(out);
        }
      });
      running = false;
      const now = performance.now();
      runs.push({ at: now, ms: now - from });
      while (runs.length > 100 || now - runs[0].at > 5000) runs.shift();
      if (model === held) told = looks.map((look, i) => read(look, each[i]));
    } catch (e) {
      console.warn('watch:', e);
      // A run on a model that was replaced meanwhile says nothing about the one that is there now. A picture that could
      // not be prepared, or a look that could not be read, costs that look and nothing else.
      if (model !== held) { /* over with its model */ }
      else if (!running) looks.forEach((look) => of(look.cam).forEach((w) => { if (w.since) w.left += 1; }));
      else if (looks.length > 1 && !(e instanceof Said)) single = true; // one at a time from here
      else fail(e instanceof Said ? e.message : 'The watch failed in this browser.');
    } finally {
      // The small picture of a hit is read before it is let go.
      looks.forEach((look, i) => {
        look.cam.busy = false;
        look.small.then((bitmap) => bitmap.close(), () => {});
        Promise.resolve(told[i]).then(() => look.still).then((bitmap) => bitmap.close(), () => {});
      });
    }
  }

  function pump() {
    if (running || !model || !queue.length) return;
    running = true;
    lookAt(queue.splice(0, single ? 1 : most)).finally(() => { running = false; pump(); });
  }

  // ----- what the page is told

  function stateOf(watch, now) {
    const base = { id: watch.id, state: 'error', text: watch.error, looks: 0, wanted: watch.rate, age: 0, left: watch.left, inside: 0, use: watch.use, in: watch.in, out: watch.out, most: watch.most };
    if (watch.error) return base;
    const cam = cameras.get(watch.camera);
    base.wanted = cam.rate; // one look serves all watches of a camera, at the highest rate of them
    const stale = cam.came ? now - cam.came > STALE : model && cam.socket && now - cam.opened > STALE;
    base.text = cam.problem || (stale ? NO_PICTURE : '');
    if (base.text) return { ...base, state: 'nopicture' };
    if (!model || !cam.came || !watch.since) return { ...base, state: 'starting' };
    const list = watch.looks.filter((at) => now - at < RATE_OVER);
    const full = now - watch.since >= RATE_OVER;
    const looks = full ? (list.length * 1000) / RATE_OVER : list.length > 1 ? ((list.length - 1) * 1000) / (list.at(-1) - list[0]) : 0;
    return { ...base, state: full && looks < SLOW * cam.rate ? 'slow' : 'running', looks: Math.round(looks * 10) / 10, age: Math.round(median(cam.ages) ?? 0), inside: watch.inside };
  }

  function states(now) {
    const spent = runs.filter((r) => now - r.at <= 5000);
    const over = Math.max(1000, Math.min(5000, now - readyAt));
    postMessage({
      type: 'states',
      watches: watches.map((w) => stateOf(w, now)),
      total: {
        engine: model?.engine ?? '',
        run: Math.round(median(spent.map((r) => r.ms)) ?? 0),
        busy: model ? Math.min(1, Math.round((spent.reduce((sum, r) => sum + r.ms, 0) / over) * 100) / 100) : 0,
        cameras: [...cameras.values()].filter((cam) => cam.socket).length,
      },
    });
  }

  function tick() {
    const now = performance.now();
    if (model) {
      for (const cam of cameras.values()) {
        if (!cam.socket) {
          if (now >= cam.retryAt) connect(cam);
          continue;
        }
        if (!cam.waiting && now - cam.heard > SILENT) { lost(cam, NO_PICTURE); continue; }
        // Cameras of one rate are due at the same moment, so that their pictures go into one run.
        const slot = Math.floor((now * cam.rate) / 1000);
        if (slot !== cam.slot) { cam.slot = slot; take(cam); }
      }
      pump();
    }
    if (now - toldAt >= 1000) { toldAt = now; states(now); }
  }

  // ----- the list

  /** Lets go of the looks that wait for a run. */
  function unqueue() {
    for (const look of queue.splice(0)) {
      look.cam.busy = false;
      for (const made of [look.small, look.still]) made.then((bitmap) => bitmap.close(), () => {});
    }
  }

  /** Nothing runs any more; the model stays loaded. */
  function quiet() {
    clearInterval(ticker);
    ticker = 0;
    cameras.forEach(closeSocket);
    cameras.clear();
    unqueue();
    for (const c of [squares, whole]) if (c) c.canvas.width = c.canvas.height = 1;
    runs = [];
  }

  function fail(text) {
    loads += 1;
    quiet();
    watches = [];
    model = etag = null;
    postMessage({ type: 'end', why: 'error', text });
  }

  async function loadModel(wanted) {
    const mine = ++loads;
    model = null;
    etag = wanted.etag;
    try {
      const made = await inTurn(() => modelOf(wanted));
      if (mine !== loads) return;
      model = made;
      spec = wanted;
      single = false;
      input = null;
      most = made.input.batch ? Math.max(1, Math.min(BATCH, CAMERAS_AT_MOST, Math.floor(TALLEST / made.input.size))) : 1;
      readyAt = performance.now();
      if (made.engine === 'webgpu') {
        Promise.resolve(ort.env.webgpu.device).then((device) => device.lost.then(() => {
          if (model !== made) return;
          forgetModel();
          fail('The graphics card stopped. Start the watch again.');
        }), () => {});
      }
      if (watches.length) postMessage({ type: 'watching', engine: made.engine });
    } catch (e) {
      console.warn('watch:', e);
      if (mine === loads) fail(e instanceof Said ? e.message : 'The watch failed in this browser.');
    }
  }

  return {
    set(job) {
      const before = new Map(watches.map((w) => [w.id, w]));
      const wanted = new Map(); // key → { id, rate, points }
      const idle = !watches.length;
      watches = (Array.isArray(job.watches) ? job.watches : []).map((one, i) => {
        const id = String(one?.id);
        const rate = one?.rate > 0 ? Math.min(RATE_AT_MOST, one.rate) : RATE;
        const use = one?.use ?? 'alert';
        const old = before.get(id);
        // The counters live with the watch; another use counts something else.
        const counts = !old ? counted(one?.counts) : old.use === use ? { in: old.in, out: old.out, most: old.most } : counted();
        const refused = (error) => ({ id, camera: null, error, use, ...counts, rate, left: 0 });
        if (i >= WATCHES_AT_MOST) return refused(TOO_MANY_WATCHES);
        if (typeof one?.camera !== 'string' || !one.camera) return refused('This watch names no camera.');
        if (!USES.has(use)) return refused('This kind of watch is not known.');
        const line = use === 'line' ? one.line : null;
        if (use === 'line' && !isLine(line)) return refused('The line cannot be used.');
        const area = use === 'line' ? null : one.area ?? null; // a line needs the room around it
        if (!isArea(area)) return refused('The area cannot be used.');
        const atLeast = use === 'count' ? one.atLeast ?? null : null;
        if (atLeast !== null && !(Number.isInteger(atLeast) && atLeast >= 1 && atLeast <= AT_LEAST_AT_MOST)) return refused('The number for the alert cannot be used.');
        const key = one.camera.toLowerCase();
        let cam = wanted.get(key);
        if (!cam) {
          if (wanted.size >= CAMERAS_AT_MOST) return refused(TOO_MANY_CAMERAS);
          wanted.set(key, cam = { id: one.camera, rate, points: [], whole: false });
        }
        cam.rate = Math.max(cam.rate, rate);
        if (area) cam.points.push(...area); else cam.whole = true;
        const kinds = new Set(Array.isArray(one.kinds) ? one.kinds.filter(Number.isInteger) : []);
        const sure = one.sure >= 0 && one.sure <= 1 ? one.sure : 0.5;
        const sign = JSON.stringify([key, [...kinds].sort(), sure, use, area, line, atLeast]);
        if (old?.sign === sign) return Object.assign(old, { rate });
        return { id, camera: key, error: '', sign, use, ...counts, kinds, sure, area, line, enough: use === 'alert' ? 1 : atLeast, rate, alert: undefined, crossed: undefined, looks: [], since: 0, left: 0, inside: 0 };
      });
      for (const [key, cam] of cameras) {
        if (wanted.has(key)) continue;
        closeSocket(cam);
        cameras.delete(key);
      }
      for (const [key, { id, rate, points, whole: all }] of wanted) {
        let cam = cameras.get(key);
        if (!cam) {
          cam = { key, id, socket: null, retryAt: 0, tries: 0, problem: '', inside: new Map(), number: 0, held: [], latest: null, ages: [], slot: 0, busy: false, drawing: false, came: 0 };
          cameras.set(key, cam);
        }
        cam.rate = rate;
        cam.region = all ? [0, 0, 1, 1] : roomAround(points);
      }
      if (!watches.length) { quiet(); return; }
      if (job.model?.etag !== etag) {
        cameras.forEach(closeSocket); // another model may ask for another size
        unqueue();
        loadModel(job.model);
      } else if (idle && model) {
        readyAt = performance.now();
        postMessage({ type: 'watching', engine: model.engine });
      }
      ticker ||= setInterval(tick, TICK);
    },
    show(ids) { shown = new Set((Array.isArray(ids) ? ids : []).map((id) => String(id).toLowerCase())); },
    reset(id) {
      for (const w of watches) {
        if (w.id !== String(id)) continue;
        w.in = w.out = 0;
        w.most = w.use === 'count' ? w.inside ?? 0 : 0; // the most starts from what is there now
      }
    },
  };
}

let current = null;
let watching = null;
self.onmessage = (e) => {
  const m = e.data;
  if (m?.type === 'probe') probeFile(m.file);
  else if (m?.type === 'start') { current?.drop(); current = search(m); }
  else if (m?.type === 'stop') current?.stop();
  else if (m?.type === 'watch') (watching ||= watcher()).set(m);
  else if (m?.type === 'show') (watching ||= watcher()).show(m.cameras);
  else if (m?.type === 'reset') watching?.reset(m.id);
};
