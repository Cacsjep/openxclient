// What really arrives at a cell of the Viewing mode and what is drawn of it: counted here in the
// browser, in live view and in the recordings.
//
//   const t = tally();          the counts of one player: a few additions per picture, nothing else
//   const read = meter();       the figures of one cell while they are shown: read(t) once a second
//
// The counts run always (they cost nothing that can be measured beside decoding a picture); rates
// are worked out only while the figures are shown.

/** `begin()` with every new stream: what was counted before it is of another one. */
export function tally() {
  let gop = null; // the group that is coming: { pictures, bytes, from, to }
  const t = {
    stream: 0, // another number with every begin()
    got: 0, bytes: 0, // pictures that came and were meant to be shown, and all bytes
    shown: 0, dropped: 0,
    inside: 0, peak: 0, // pictures in the decoder, and the most of them since somebody read it
    width: 0, height: 0, // of the last picture that was drawn
    group: null, // the last whole group: { pictures, bytes, ms }
    begin() { gop = null; Object.assign(t, { stream: t.stream + 1, got: 0, bytes: 0, shown: 0, dropped: 0, inside: 0, peak: 0, width: 0, height: 0, group: null }); },
    /** A picture of the stream came; `unseen`: only for the decoder. `key` null: pictures that stand alone (JPEG). */
    came(size, key, time, unseen = false) {
      if (!unseen) t.got += 1;
      t.bytes += size;
      if (key === null) return;
      if (key) {
        // Whole only when the next key frame follows on it: not where pictures were left out, after a jump, or when key frames come alone.
        if (gop && gop.pictures > 1) {
          const step = (gop.to - gop.from) / (gop.pictures - 1);
          if (time > gop.to && time - gop.to <= step * 3 + 50) t.group = { pictures: gop.pictures, bytes: gop.bytes, ms: time - gop.from };
        }
        gop = { pictures: 1, bytes: size, from: time, to: time };
      } else if (gop) { gop.pictures += 1; gop.bytes += size; gop.to = Math.max(gop.to, time); }
    },
    fed(inside) { t.inside = inside; if (inside > t.peak) t.peak = inside; },
    drew(width, height) { t.shown += 1; t.width = width; t.height = height; },
  };
  return t;
}

const AVERAGE = 5000; // ms the rates are of

/**
 * Reads a tally once a second: { received, shown, bytesPerSecond, dropped, queue }, the rates null until
 * a second was measured. It starts anew by itself with another tally, another stream or another `how` (the speed of playback).
 */
export function meter() {
  let of = null;
  let stream = -1;
  let way = '';
  let queue = 0;
  let lost = 0; // left out before the figures were shown
  let samples = [];
  return (t, how = '') => {
    if (of !== t || stream !== t.stream || way !== how) { of = t; stream = t.stream; way = how; samples = []; lost = t.dropped; queue = 0; t.peak = t.inside; }
    const now = performance.now();
    const last = samples[samples.length - 1];
    if (!last || now - last.at > 500) {
      // A live view begins with everything since the last key frame at once: it is measured from the first reading with pictures on.
      if (samples.length < 2) lost = t.dropped; // catching up at the begin is no fault
      if (t.got || samples.length) samples.push({ at: now, got: t.got, bytes: t.bytes, shown: t.shown });
      if (samples.length > AVERAGE / 1000 + 2) samples.shift();
      queue = Math.max(t.peak, t.inside);
      t.peak = t.inside;
    }
    const end = samples[samples.length - 1];
    const out = { received: null, shown: null, bytesPerSecond: null, dropped: t.dropped - lost, queue };
    if (samples.length < 2) return out;
    const from = samples.find((s) => end.at - s.at <= AVERAGE + 500 && s !== end) || samples[samples.length - 2];
    const per = (a, b, key) => ((b[key] - a[key]) * 1000) / (b.at - a.at);
    return { ...out, received: per(from, end, 'got'), shown: per(from, end, 'shown'), bytesPerSecond: per(from, end, 'bytes') };
  };
}
