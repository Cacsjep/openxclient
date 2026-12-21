// The sound of a camera's microphone, live or with the recordings that play: what the service sends
// over the socket of `src/sound.rs`, played with WebAudio.
//
//   listen({ camera, source, reason, onEnd })   begins. `source` is null for live sound, or the
//   session of archive.js whose clock the sound follows: it is heard while that plays forwards at
//   normal speed, and silent otherwise. `onEnd(text)` is called when it ended by itself.
//   Answers { stop() }.
import { get, socketUrl } from './api.js';
import { spread } from './util.js';

const LEAD = 0.15; // seconds live sound waits, so that a late packet leaves no hole
const BEHIND = 1; // live sound that lies further ahead than this came in a heap: begun anew
const OFF = 0.12; // recorded sound further than this from its picture is put right
const FAILURES = 5; // connections in a row without any sound

/** The frames of AAC in a packet: each begins with an ADTS header that says its length. */
export function adtsFrames(data) {
  const out = [];
  for (let at = 0; at + 7 <= data.length && data[at] === 0xFF && (data[at + 1] & 0xF0) === 0xF0;) {
    const length = ((data[at + 3] & 3) << 11) | (data[at + 4] << 3) | (data[at + 5] >> 5);
    if (length < 7 || at + length > data.length) break;
    out.push(data.subarray(at, at + length));
    at += length;
  }
  return out;
}

/** Samples of 16 bits, little-endian, one channel after the other, as one list for each channel. */
export function planes(data, channels) {
  const dv = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const count = Math.floor(data.byteLength / 2 / channels);
  return Array.from({ length: channels }, (_, c) => Float32Array.from({ length: count }, (_x, i) => dv.getInt16((i * channels + c) * 2, true) / 32768));
}

/** When a piece begins: `now` and `next` (the end of the piece before) in seconds of the sound card, `ideal` where its picture is, or null for live. */
export function startOf(now, next, ideal) {
  if (ideal === null) return next < now + 0.01 || next > now + BEHIND ? { at: now + LEAD, anew: next > now + BEHIND } : { at: next, anew: false };
  return Math.abs(ideal - next) > OFF ? { at: ideal, anew: true } : { at: next, anew: false };
}

export function listen({ camera, source = null, reason = '', onEnd = () => {} }) {
  let dead = false;
  let ws = null;
  let again = null;
  let failures = 0;
  let ctx = null;
  let next = 0;
  let decoder = null;
  let setup = '';
  let base = null; // recorded sound: the time asked for, and when
  const nodes = new Set();

  const hush = () => { for (const n of nodes) { try { n.stop(); } catch { /* not begun */ } } nodes.clear(); next = 0; };
  const endDecoder = () => { try { decoder?.close(); } catch { /* closed by its error */ } decoder = null; setup = ''; };
  function stop() {
    dead = true;
    clearTimeout(again);
    clearInterval(timer);
    hush();
    endDecoder();
    ctx?.close().catch(() => {});
    const socket = ws;
    ws = null;
    try { socket?.close(); } catch { /* gone already */ }
  }
  const end = (text) => { if (dead) return; stop(); onEnd(text); };

  function play(channels, rate, time) {
    if (dead || !channels[0]?.length || (source && !base)) return;
    // At the rate of the microphone the pieces meet without a click: nothing is converted piece by piece.
    if (!ctx || ctx.sampleRate !== rate) {
      hush();
      ctx?.close().catch(() => {});
      ctx = new AudioContext({ sampleRate: rate });
      ctx.resume().catch(() => {});
    }
    const lasts = channels[0].length / rate;
    const now = ctx.currentTime;
    const { at, anew } = startOf(now, next, source ? now + (time - source.now()) / 1000 : null);
    if (anew && !source) hush();
    next = at + lasts;
    if (next <= now) return; // its moment is over
    const buffer = ctx.createBuffer(channels.length, channels[0].length, rate);
    channels.forEach((c, i) => buffer.copyToChannel(c, i));
    const node = ctx.createBufferSource();
    node.buffer = buffer;
    node.connect(ctx.destination);
    node.onended = () => nodes.delete(node);
    nodes.add(node);
    if (at >= now) node.start(at); else node.start(now, now - at);
  }

  function aac(data, channels, rate, time) {
    if (!('AudioDecoder' in window)) { end('This browser cannot play the sound of this microphone (AAC).'); return; }
    if (setup !== `${channels} ${rate}`) {
      endDecoder();
      decoder = new AudioDecoder({
        output: (piece) => {
          const list = Array.from({ length: piece.numberOfChannels }, (_, planeIndex) => { const c = new Float32Array(piece.numberOfFrames); piece.copyTo(c, { planeIndex, format: 'f32-planar' }); return c; });
          const { sampleRate, timestamp } = piece;
          piece.close();
          play(list, sampleRate, timestamp / 1000);
        },
        error: () => end('This browser cannot play the sound of this microphone (AAC).'),
      });
      decoder.configure({ codec: 'mp4a.40.2', sampleRate: rate, numberOfChannels: channels });
      setup = `${channels} ${rate}`;
    }
    adtsFrames(data).forEach((frame, i) => decoder?.decode(new EncodedAudioChunk({ type: 'key', timestamp: Math.round((time + (i * 1024000) / rate) * 1000), data: frame })));
  }

  function heard(buffer) {
    if (buffer.byteLength <= 16) return;
    failures = 0;
    const dv = new DataView(buffer);
    const [channels, rate, time] = [dv.getUint8(1), dv.getUint32(4), dv.getUint32(8) * 4294967296 + dv.getUint32(12)];
    const data = new Uint8Array(buffer, 16);
    if (dv.getUint8(0) === 2) aac(data, channels, rate, time); else play(planes(data, channels), rate, time);
  }

  const send = (m) => { if (ws?.readyState === 1) ws.send(JSON.stringify(m)); };
  /** Recorded sound: the service is told where the clock plays, and again when it jumped. */
  function follow() {
    if (!source || ws?.readyState !== 1) return;
    const { playing, speed } = source.clock;
    if (!playing || speed !== 1) {
      if (base) { base = null; hush(); send({ type: 'stop' }); }
      return;
    }
    const time = source.now();
    if (base && Math.abs(time - (base.time + performance.now() - base.at)) < 300) return;
    base = { time, at: performance.now() };
    hush();
    send({ type: 'play', time: Math.max(0, Math.round(time)) });
  }
  const timer = source ? setInterval(follow, 100) : 0;

  function connect() {
    const socket = new WebSocket(socketUrl(`sound/${encodeURIComponent(camera)}${source ? `?recorded=1${reason ? `&reason=${encodeURIComponent(reason)}` : ''}` : ''}`));
    socket.binaryType = 'arraybuffer';
    ws = socket;
    base = null;
    let why = '';
    socket.onopen = () => { if (ws === socket) follow(); };
    socket.onmessage = (e) => {
      if (ws !== socket) return;
      if (typeof e.data !== 'string') { heard(e.data); return; }
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      why = m.text || '';
      if (m.state !== 'lost') end(why);
    };
    socket.onclose = () => {
      if (ws !== socket || dead) return;
      ws = null;
      failures += 1;
      if (failures >= FAILURES) { end(why || 'The sound cannot be reached right now.'); return; }
      again = setTimeout(async () => {
        // When the session has ended the sign-in page comes (api.js).
        try { await get('status'); } catch (err) { if (err.status === 401) return; }
        if (!dead && !ws) connect();
      }, spread(1000 * 2 ** (failures - 1)));
    };
  }
  connect();
  return { stop };
}
