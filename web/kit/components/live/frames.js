// Puts the pieces of H.264 and H.265 video that arrive in RTP packets back together, one picture
// at a time, in the form a VideoDecoder takes without a description (start codes before each unit).

const START = [0, 0, 0, 1];

function fromBase64(text) {
  const raw = atob(text.trim());
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

/** A unit without the bytes that only keep start codes from appearing inside it. */
function plain(unit) {
  const out = [];
  for (let i = 0; i < unit.length; i++) {
    if (i >= 2 && unit[i] === 3 && unit[i - 1] === 0 && unit[i - 2] === 0) continue;
    out.push(unit[i]);
  }
  return out;
}

const hex = (n) => n.toString(16).padStart(2, '0');

/** The codec string of H.264 from its sequence parameter set, such as "avc1.640029". */
export function avcCodec(sps) {
  return `avc1.${hex(sps[1])}${hex(sps[2])}${hex(sps[3])}`;
}

/** The codec string of H.265 from its sequence parameter set, such as "hev1.1.6.L93.B0". */
export function hevcCodec(sps) {
  const b = plain(sps);
  // Two bytes of unit header, one byte of ids, then profile, tier and level.
  const space = ['', 'A', 'B', 'C'][b[3] >> 6];
  const tier = b[3] & 0x20 ? 'H' : 'L';
  const profile = b[3] & 0x1f;
  let compat = 0;
  for (let i = 0; i < 32; i++) if ((b[4 + (i >> 3)] >> (7 - (i & 7))) & 1) compat |= 1 << i; // the bits in reverse order
  const constraints = b.slice(8, 14);
  while (constraints.length && constraints[constraints.length - 1] === 0) constraints.pop();
  return `hev1.${space}${profile}.${(compat >>> 0).toString(16)}.${tier}${b[14]}${constraints.map((c) => '.' + c.toString(16)).join('')}`;
}

/**
 * Collects packets into pictures. `kind` is "H264" or "H265"; `fmtp` is the video's line of the
 * session description, which may carry the parameter sets.
 * `push(packet)` returns nothing, or { data, key, time, lost } when a picture is complete:
 * `time` is in the stream's clock, `lost` says that packets before it were missing.
 */
export class Pictures {
  #h265 = false;
  #sets = new Map(); // unit type -> the last parameter set of that type
  #units = [];
  #parts = null; // a unit that arrives in pieces
  #time = null;
  #seq = null;
  #broken = false;
  #lost = false;
  codec = '';

  constructor(kind, fmtp = {}) {
    this.#h265 = kind === 'H265';
    try {
      if (this.#h265) {
        for (const [name, type] of [['sprop-vps', 32], ['sprop-sps', 33], ['sprop-pps', 34]]) if (fmtp[name]) this.#keep(type, fromBase64(fmtp[name].split(',')[0]));
      } else if (fmtp['sprop-parameter-sets']) {
        for (const set of fmtp['sprop-parameter-sets'].split(',')) {
          const unit = fromBase64(set);
          this.#keep(unit[0] & 0x1f, unit);
        }
      }
    } catch { /* the stream carries them too */ }
  }

  #type(unit) { return this.#h265 ? (unit[0] >> 1) & 0x3f : unit[0] & 0x1f; }

  #keep(type, unit) {
    this.#sets.set(type, unit.slice());
    if (type === (this.#h265 ? 33 : 7) && unit.length > (this.#h265 ? 15 : 3)) this.codec = this.#h265 ? hevcCodec(unit) : avcCodec(unit);
  }

  #add(unit) {
    if (!unit.length) return;
    const type = this.#type(unit);
    if (this.#h265 ? type >= 32 && type <= 34 : type === 7 || type === 8) this.#keep(type, unit);
    this.#units.push(unit);
  }

  #flush() {
    const units = this.#units;
    const time = this.#time;
    const broken = this.#broken;
    this.#units = [];
    this.#broken = false;
    if (!units.length) return undefined;
    if (broken) { this.#lost = true; return undefined; }
    const types = units.map((u) => this.#type(u));
    const key = this.#h265 ? types.some((t) => t >= 16 && t <= 21) : types.includes(5);
    // A key picture must come with its parameter sets; the camera may have sent them only once.
    const before = [];
    if (key) for (const t of this.#h265 ? [32, 33, 34] : [7, 8]) if (!types.includes(t) && this.#sets.has(t)) before.push(this.#sets.get(t));
    const all = [...before, ...units];
    const data = new Uint8Array(all.reduce((n, u) => n + 4 + u.length, 0));
    let at = 0;
    for (const u of all) { data.set(START, at); data.set(u, at + 4); at += 4 + u.length; }
    const lost = this.#lost;
    this.#lost = false;
    return { data, key, time, lost };
  }

  push(p) {
    if (p.length < 12 || p[0] >> 6 !== 2) return undefined;
    const marker = p[1] & 0x80;
    const seq = (p[2] << 8) | p[3];
    const time = ((p[4] << 24) | (p[5] << 16) | (p[6] << 8) | p[7]) >>> 0;
    let at = 12 + (p[0] & 0x0f) * 4;
    if (p[0] & 0x10) at += 4 + ((p[at + 2] << 8) | p[at + 3]) * 4;
    const end = p.length - (p[0] & 0x20 ? p[p.length - 1] : 0);
    if (at >= end) return undefined;

    // A missing packet may have belonged to the picture before or to this one: neither is used.
    const gap = this.#seq !== null && seq !== ((this.#seq + 1) & 0xffff);
    if (gap) { this.#broken = true; this.#parts = null; }
    let done;
    if (this.#time !== null && time !== this.#time) done = this.#flush(); // the picture before ended without its mark
    if (gap) this.#broken = true;
    this.#seq = seq;
    this.#time = time;

    const type = this.#type(p.subarray(at, end));
    if (this.#h265 ? type === 49 : type === 28) {
      // A unit in pieces. The first piece says which unit it is.
      const info = p[at + (this.#h265 ? 2 : 1)];
      const body = p.subarray(at + (this.#h265 ? 3 : 2), end);
      if (info & 0x80) {
        const head = this.#h265 ? Uint8Array.of((p[at] & 0x81) | ((info & 0x3f) << 1), p[at + 1]) : Uint8Array.of((p[at] & 0xe0) | (info & 0x1f));
        this.#parts = [head, body.slice()];
      } else if (this.#parts) this.#parts.push(body.slice());
      if (info & 0x40 && this.#parts) {
        const unit = new Uint8Array(this.#parts.reduce((n, x) => n + x.length, 0));
        let to = 0;
        for (const x of this.#parts) { unit.set(x, to); to += x.length; }
        this.#parts = null;
        this.#add(unit);
      }
    } else if (this.#h265 ? type === 48 : type === 24) {
      // Several small units in one packet, each with its length before it.
      let i = at + (this.#h265 ? 2 : 1);
      while (i + 2 <= end) {
        const size = (p[i] << 8) | p[i + 1];
        if (i + 2 + size > end) break;
        this.#add(p.slice(i + 2, i + 2 + size));
        i += 2 + size;
      }
    } else if (this.#h265 ? type < 48 : type >= 1 && type <= 23) {
      this.#add(p.slice(at, end));
    }
    if (marker) return this.#flush() || done;
    return done;
  }
}
