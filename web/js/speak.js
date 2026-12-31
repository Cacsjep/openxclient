// Talking through a camera's speaker: the browser's microphone as 8000 Hz mono PCM of 16 bits, sent over
// a socket to the service, which passes it on. The mirror of sound.js.
//
//   talk({ camera, onState })   begins. onState('asking') while the microphone and the socket open,
//   onState('ready', name) when the speaker takes sound, onState('ended', text) once ('' when stopped here).
//   Answers { stop() }.
import { socketUrl } from './api.js';

const RATE = 8000;
const PIECE = 320; // samples: 40 ms, 640 bytes (the service takes at most 1600 at once)
const BEHIND = 16000; // bytes waiting in the socket, one second: more would be heard late, so it is left out

/** Blocks of samples at `fromRate` to 8000 Hz: each sample out is the mean of what falls into it. A sample in that lies over
 * two of them counts in each by its part, and what is begun waits for the next block, so none is lost or doubled. */
export function resampler(fromRate) {
  const each = fromRate / RATE;
  let sum = 0;
  let filled = 0;
  return (block) => {
    const out = [];
    for (const sample of block) {
      for (let left = 1; left > 1e-9;) {
        const take = Math.min(left, each - filled);
        sum += sample * take;
        filled += take;
        left -= take;
        if (filled > each - 1e-9) {
          const v = Math.max(-1, Math.min(1, sum / filled));
          out.push(Math.round(v * (v < 0 ? 32768 : 32767)));
          sum = filled = 0;
        }
      }
    }
    return Int16Array.from(out);
  };
}

/** Gathers samples and gives out the whole pieces there are; the rest waits. */
export function pieces() {
  let piece = new Int16Array(PIECE);
  let at = 0;
  return (samples) => {
    const out = [];
    for (const sample of samples) {
      piece[at++] = sample;
      if (at === PIECE) { out.push(piece); piece = new Int16Array(PIECE); at = 0; }
    }
    return out;
  };
}

/** A piece as it is sent: little-endian, whatever the computer's own order is. */
export function pcm(piece) {
  const dv = new DataView(new ArrayBuffer(piece.length * 2));
  piece.forEach((sample, i) => dv.setInt16(i * 2, sample, true));
  return dv.buffer;
}

export function talk({ camera, onState }) {
  let dead = false;
  let ready = false;
  let ws = null;
  let stream = null;
  let ctx = null;
  let node = null;

  function end(text) {
    if (dead) return;
    dead = true;
    stream?.getTracks().forEach((t) => t.stop());
    if (node) { node.port.onmessage = null; node.disconnect(); }
    ctx?.close().catch(() => {});
    try { ws?.close(); } catch { /* gone already */ }
    onState('ended', text);
  }

  function connect() {
    ws = new WebSocket(socketUrl(`speak/${encodeURIComponent(camera)}`));
    ws.onmessage = (e) => {
      if (dead || typeof e.data !== 'string') return;
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      if (m.state === 'ready') { ready = true; onState('ready', m.text || ''); }
      else if (m.state === 'refused' || m.state === 'lost' || m.state === 'ended') end(m.text || '');
    };
    // No new try: talking is begun by a press.
    ws.onclose = () => end(ready ? 'The connection was lost while talking' : 'Talking could not begin');
  }

  async function capture() {
    if (!navigator.mediaDevices) { end('The browser gives the microphone only to a page served over HTTPS'); return; }
    try {
      const got = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
      // Stopped while the browser asked: the microphone is let go again at once.
      if (dead) { got.getTracks().forEach((t) => t.stop()); return; }
      stream = got;
      stream.getAudioTracks()[0].onended = () => end('The microphone was disconnected');
      ctx = new AudioContext();
      ctx.resume().catch(() => {});
      await ctx.audioWorklet.addModule(new URL('./speak-worklet.js', import.meta.url));
      if (dead) return;
      // No output: the own voice must not come out of this computer's loudspeaker.
      node = new AudioWorkletNode(ctx, 'speak', { numberOfOutputs: 0, channelCount: 1, channelCountMode: 'explicit' });
      const resample = resampler(ctx.sampleRate);
      const gather = pieces();
      node.port.onmessage = (e) => {
        // What is said before the speaker is ready is dropped.
        if (!ready || ws.readyState !== 1) return;
        for (const piece of gather(resample(e.data))) if (ws.bufferedAmount < BEHIND) ws.send(pcm(piece));
      };
      ctx.createMediaStreamSource(stream).connect(node);
    } catch (err) {
      end(err.name === 'NotAllowedError' ? 'The browser did not allow the microphone. Allow it for this page and try again'
        : err.name === 'NotFoundError' ? 'This computer has no microphone' : 'The microphone could not be opened');
    }
  }

  onState('asking');
  connect();
  capture();
  return { stop: () => end('') };
}
