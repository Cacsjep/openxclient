// Self-check of what is done to the microphone's samples before they are sent (web\js\speak.js): node tools\speak-check.mjs
import assert from 'node:assert/strict';
import { resampler, pieces, pcm } from '../web/js/speak.js';

// 48000 Hz: exactly one sample out for six in, their mean.
{
  const block = Float32Array.from({ length: 600 }, (_, i) => (i % 6) / 10);
  const out = resampler(48000)(block);
  assert.equal(out.length, 100, '48000: count');
  assert.ok(out.every((v) => v === Math.round(0.25 * 32767)), `48000: mean, got ${out[0]}`);
}

// 44100 Hz in blocks of 128: nothing lost at the borders, and the same as in one piece.
{
  const all = Float32Array.from({ length: 128 * 1000 }, (_, i) => Math.sin(i / 20));
  const resample = resampler(44100);
  const out = [];
  for (let at = 0; at < all.length; at += 128) out.push(...resample(all.subarray(at, at + 128)));
  const count = (all.length * 8000) / 44100;
  assert.ok(Math.abs(out.length - count) <= 1, `44100: ${out.length} samples of ${count}`);
  assert.deepEqual(out, [...resampler(44100)(all)], '44100: blocks');
}

// Beyond ±1 is clamped; silence stays silence.
assert.deepEqual([...resampler(8000)(Float32Array.of(2, -2, 1, -1, 0))], [32767, -32768, 32767, -32768, 0], 'clamped');
assert.ok(resampler(44100)(new Float32Array(4410)).every((v) => v === 0), 'silence');

// Pieces of 320, the rest kept.
{
  const gather = pieces();
  const samples = Int16Array.from({ length: 700 }, (_, i) => i);
  const first = gather(samples.subarray(0, 100));
  const then = gather(samples.subarray(100));
  assert.equal(first.length, 0, 'pieces: too little');
  assert.deepEqual(then.map((p) => p.length), [320, 320], 'pieces: length');
  assert.deepEqual([...then[0], ...then[1]], [...samples.subarray(0, 640)], 'pieces: order');
  const [last] = gather(new Int16Array(260));
  assert.deepEqual([...last.subarray(0, 60)], [...samples.subarray(640)], 'pieces: the rest');
  const bytes = new Uint8Array(pcm(then[0]));
  assert.equal(bytes.length, 640, 'bytes: length');
  assert.deepEqual([...bytes.subarray(600, 602)], [300 & 255, 300 >> 8], 'bytes: little-endian');
}

// A whole file at once, as a sound is uploaded (xsounds.js): half a minute is 480000 bytes.
{
  const bytes = new Uint8Array(pcm(resampler(48000)(new Float32Array(48000 * 30).fill(1))));
  assert.equal(bytes.length, 480000, 'long: length');
  assert.deepEqual([...bytes.subarray(479998)], [255, 127], 'long: the last sample');
}

console.log('speak-check: all is well');
