// The worker of <ak-live>: receives the stream, decodes it and draws on the canvas the page handed
// over. Nothing of this runs on the page's own thread. It is a file of its own because the
// camera's policy does not allow a worker made from text.
import { Rtsp } from './rtsp.js';
import { Pictures } from './frames.js';

let canvas = null;
let paint = null;
let rtsp = null;
let decoder = null;
let run = 0; // counts starts, so that what belongs to an earlier one is ignored
let demo = null;
let figures = null;
let report = null;

const say = (message) => postMessage(message);

function fresh() {
  return { frames: 0, bytes: 0, dropped: 0, decodeMs: 0, decoded: 0, delayMs: 0, queue: 0 };
}

function draw(frame) {
  if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
    canvas.width = frame.displayWidth;
    canvas.height = frame.displayHeight;
    say({ size: { width: canvas.width, height: canvas.height } });
  }
  paint.drawImage(frame, 0, 0);
  frame.close();
}

/** Once a second: what happened in that second. */
function startReport(base) {
  clearInterval(report);
  figures = fresh();
  let last = performance.now();
  report = setInterval(() => {
    const now = performance.now();
    const seconds = (now - last) / 1000;
    last = now;
    const f = figures;
    figures = fresh();
    say({ stats: { ...base(), fps: Math.round((f.frames / seconds) * 10) / 10, kbps: Math.round((f.bytes * 8) / seconds / 1000), dropped: f.dropped, decodeMs: f.decoded ? Math.round((f.decodeMs / f.decoded) * 10) / 10 : 0, delayMs: f.decoded ? Math.round(f.delayMs / f.decoded) : 0, queue: f.queue } });
  }, 1000);
}

function stop() {
  run++;
  clearInterval(report);
  clearInterval(demo);
  demo = null;
  rtsp?.stop();
  rtsp = null;
  if (decoder && decoder.state !== 'closed') { try { decoder.close(); } catch { /* already closed */ } }
  decoder = null;
}

async function start({ socket, address }) {
  stop();
  const mine = run;
  say({ state: 'connecting' });
  let pictures = null;
  let codec = '';
  let needKey = true;
  let configured = '';
  const arrived = new Map(); // a picture's time -> when it arrived and when it went to the decoder
  const fail = (state, error) => {
    if (mine !== run) return;
    stop();
    say({ state, error });
  };

  const makeDecoder = () => new VideoDecoder({
    output: (frame) => {
      if (mine !== run) return frame.close();
      const t = arrived.get(frame.timestamp);
      if (t) {
        arrived.delete(frame.timestamp);
        const now = performance.now();
        figures.decodeMs += now - t.sent;
        figures.delayMs += now - t.came;
        figures.decoded++;
      }
      figures.frames++;
      draw(frame);
      if (!playing) { playing = true; say({ state: 'playing' }); }
    },
    error: (e) => {
      if (mine !== run) return;
      // One bad picture must not end the view: start again from the next key picture.
      configured = '';
      needKey = true;
      figures.dropped++;
      try { decoder = makeDecoder(); } catch { fail('unsupported', String(e.message || e)); }
    },
  });
  let playing = false;

  const onPicture = async (pic, clock) => {
    figures.bytes += pic.data.length;
    if (pic.lost) needKey = true;
    if (needKey && !pic.key) { figures.dropped++; return; }
    if (pictures.codec && pictures.codec !== configured) {
      // The first key picture, or one with other parameters (the resolution changed).
      const config = { codec: pictures.codec, optimizeForLatency: true };
      const can = await VideoDecoder.isConfigSupported(config).catch(() => ({ supported: false }));
      if (mine !== run) return;
      if (!can.supported) return fail('unsupported', `This browser cannot decode ${codec} (${pictures.codec})`);
      if (decoder.state === 'closed') decoder = makeDecoder();
      decoder.configure(config);
      configured = pictures.codec;
    }
    if (!configured) { figures.dropped++; return; }
    // The decoder falls behind: let go of everything up to the next key picture.
    if (decoder.decodeQueueSize > 12 && !pic.key) { needKey = true; figures.dropped++; return; }
    needKey = false;
    figures.queue = Math.max(figures.queue, decoder.decodeQueueSize);
    const timestamp = Math.round((pic.time / clock) * 1e6);
    const now = performance.now();
    arrived.set(timestamp, { came: now, sent: now });
    if (arrived.size > 120) arrived.delete(arrived.keys().next().value);
    try { decoder.decode(new EncodedVideoChunk({ type: pic.key ? 'key' : 'delta', timestamp, data: pic.data })); } catch { needKey = true; figures.dropped++; }
  };

  try {
    decoder = makeDecoder();
    let clock = 90000;
    let chain = Promise.resolve(); // pictures are handled in the order they came
    rtsp = new Rtsp(socket, address, {
      rtp: (packet) => {
        if (mine !== run || !pictures) return;
        const pic = pictures.push(packet);
        if (pic) chain = chain.then(() => (mine === run ? onPicture(pic, clock) : undefined)).catch((e) => fail('closed', String(e.message || e)));
      },
      close: (reason) => fail('closed', reason),
    });
    const mineRtsp = rtsp;
    const video = await mineRtsp.start();
    if (mine !== run) return;
    codec = video.codec;
    clock = video.clock || 90000;
    if (codec !== 'H264' && codec !== 'H265') return fail('unsupported', `The camera sends ${codec || 'an unknown kind of video'}, which this view cannot show`);
    pictures = new Pictures(codec, video.fmtp);
    startReport(() => ({ path: 'worker', codec, width: canvas.width, height: canvas.height }));
  } catch (e) {
    fail(e.status === 401 || e.status === 403 ? 'denied' : e.status === 415 || e.status === 461 ? 'unsupported' : 'closed', String(e.message || e));
  }
}

/** A picture made here, for building and checking a page without a camera. */
function startDemo({ width = 1280, height = 720, fps = 25, codec = 'H264' }) {
  stop();
  const mine = run;
  canvas.width = width;
  canvas.height = height;
  say({ state: 'connecting' });
  say({ size: { width, height } });
  startReport(() => ({ path: 'worker', codec, width, height }));
  let n = 0;
  const began = performance.now();
  const step = () => {
    if (mine !== run) return;
    const t = (performance.now() - began) / 1000;
    const g = paint.createLinearGradient(0, 0, width, height);
    g.addColorStop(0, '#16324a');
    g.addColorStop(1, '#0b1a12');
    paint.fillStyle = g;
    paint.fillRect(0, 0, width, height);
    paint.strokeStyle = 'rgba(255, 255, 255, 0.08)';
    paint.lineWidth = 2;
    for (let x = 0; x <= width; x += width / 8) { paint.beginPath(); paint.moveTo(x, 0); paint.lineTo(x, height); paint.stroke(); }
    for (let y = 0; y <= height; y += height / 4.5) { paint.beginPath(); paint.moveTo(0, y); paint.lineTo(width, y); paint.stroke(); }
    // Something that moves, so that a standing picture is noticed.
    const x = width / 2 + Math.cos(t) * width * 0.3;
    const y = height / 2 + Math.sin(t * 1.3) * height * 0.25;
    paint.fillStyle = '#ffcc33';
    paint.beginPath();
    paint.arc(x, y, height / 18, 0, Math.PI * 2);
    paint.fill();
    paint.fillStyle = 'rgba(255, 255, 255, 0.9)';
    paint.font = `${Math.round(height / 22)}px monospace`;
    paint.fillText(`Test picture  ${width} x ${height}  ${codec}  ${String(n).padStart(5, '0')}`, height / 20, height - height / 20);
    n++;
    figures.frames++;
    figures.decoded++;
    figures.bytes += 9000;
    figures.decodeMs += 1.2;
    figures.delayMs += 40;
    if (n === 1) say({ state: 'playing' });
  };
  step();
  demo = setInterval(step, 1000 / fps);
}

onmessage = async (e) => {
  const m = e.data;
  if (m.canvas) {
    canvas = m.canvas;
    paint = canvas.getContext('2d', { alpha: false, desynchronized: true });
  }
  if (m.do === 'start') start(m);
  else if (m.do === 'demo') startDemo(m);
  else if (m.do === 'stop') { stop(); say({ state: 'stopped' }); }
  else if (m.do === 'snapshot') {
    try {
      say({ snapshot: await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.92 }), id: m.id });
    } catch (err) {
      say({ snapshot: null, id: m.id, error: String(err.message || err) });
    }
  }
};
