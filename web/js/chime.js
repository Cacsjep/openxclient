// The sound of a new alarm, made here: two short quiet tones, no file.
//
//   chime()          plays it once. Answers whether it was heard: a browser lets a page make sound only after somebody pressed
//                    something in it, and until then nothing is played, then or later.
//   chimeFor(ids)    the same for new alarms, unless a window of this browser played it for them already.
import { keep, kept } from './util.js';

const TONES = [[880, 0], [660, 0.16]]; // Hz, seconds from the begin
const LASTS = 0.5;
const LOUD = 0.12;

export async function chime() {
  let ctx = null;
  try {
    ctx = new AudioContext();
    // resume() stays open for as long as the browser holds sound back: waited for a moment only, so nothing sounds late.
    if (ctx.state !== 'running') await Promise.race([ctx.resume(), new Promise((r) => { setTimeout(r, 500); })]);
    if (ctx.state !== 'running') { ctx.close(); return false; }
    const now = ctx.currentTime + 0.02;
    for (const [tone, after] of TONES) {
      const voice = ctx.createOscillator();
      const gain = ctx.createGain();
      voice.frequency.value = tone;
      gain.gain.setValueAtTime(0, now + after);
      gain.gain.linearRampToValueAtTime(LOUD, now + after + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + after + 0.3);
      voice.connect(gain).connect(ctx.destination);
      voice.start(now + after);
      voice.stop(now + after + 0.32);
    }
    setTimeout(() => ctx.close().catch(() => {}), (LASTS + 0.5) * 1000);
    return true;
  } catch { // no sound in this browser or on this computer
    ctx?.close().catch(() => {});
    return false;
  }
}

const HEARD = 'oxc.alarms.heard'; // the alarms a window of this browser played the sound for last
const AT_MOST = 200;
const heard = () => { try { const ids = JSON.parse(kept(HEARD) || '[]'); return Array.isArray(ids) ? ids : []; } catch { return []; } };

export async function chimeFor(ids) {
  const had = new Set(heard());
  if (ids.every((id) => had.has(id)) || !await chime()) return;
  keep(HEARD, JSON.stringify([...new Set([...heard(), ...ids])].slice(-AT_MOST)));
}
