// RTSP inside a WebSocket, as the camera offers it at /rtsp-over-websocket. Written for the
// worker of <ak-live>; it uses nothing of a page. The socket is already logged in by the browser,
// so the RTSP requests carry no login of their own.

const decoder = new TextDecoder();
const encoder = new TextEncoder();

function find(bytes, seq) {
  outer: for (let i = 0; i <= bytes.length - seq.length; i++) {
    for (let j = 0; j < seq.length; j++) if (bytes[i + j] !== seq[j]) continue outer;
    return i;
  }
  return -1;
}

/** The headers of an RTSP answer as an object with lower-case names. */
function headers(head) {
  const out = {};
  for (const line of head.split('\r\n').slice(1)) {
    const at = line.indexOf(':');
    if (at > 0) out[line.slice(0, at).trim().toLowerCase()] = line.slice(at + 1).trim();
  }
  return out;
}

/**
 * The video part of a session description:
 * { codec: "H264" | "H265" | other, payload, clock, control, fmtp: { name: value } } or null.
 */
export function videoOf(sdp) {
  let media = null;
  let video = null;
  for (const line of sdp.split(/\r?\n/)) {
    if (line.startsWith('m=')) {
      media = line.startsWith('m=video') ? { codec: '', payload: Number(line.split(' ')[3]), clock: 90000, control: '', fmtp: {} } : {};
      if (line.startsWith('m=video') && !video) video = media;
    } else if (media && media === video) {
      if (line.startsWith('a=rtpmap:')) {
        const [, name, clock] = /a=rtpmap:\d+ ([^/]+)\/(\d+)/.exec(line) || [];
        if (name) { video.codec = name.toUpperCase(); video.clock = Number(clock); }
      } else if (line.startsWith('a=fmtp:')) {
        for (const part of line.slice(line.indexOf(' ') + 1).split(';')) {
          const at = part.indexOf('=');
          if (at > 0) video.fmtp[part.slice(0, at).trim().toLowerCase()] = part.slice(at + 1).trim();
        }
      } else if (line.startsWith('a=control:')) video.control = line.slice(10).trim();
    }
  }
  return video;
}

export class Rtsp {
  #ws = null;
  #url = '';
  #buf = new Uint8Array(0);
  #cseq = 0;
  #waiting = new Map(); // CSeq -> { ok, fail }
  #session = '';
  #alive = null;
  #closed = false;
  #channel = 0;
  #on = {};

  /**
   * `on.rtp(bytes)` gets every video packet, `on.close(reason)` is called once when the stream
   * ends for any reason other than stop().
   */
  constructor(socketUrl, rtspUrl, on) {
    this.#url = rtspUrl;
    this.#on = on;
    this.#ws = new WebSocket(socketUrl, 'binary');
    this.#ws.binaryType = 'arraybuffer';
    this.#ws.onmessage = (m) => {
      try { this.#feed(new Uint8Array(m.data)); } catch (e) { this.#end(String(e.message || e)); }
    };
    this.#ws.onclose = () => this.#end('The connection to the camera was closed');
    this.#ws.onerror = () => this.#end('The camera could not be reached');
  }

  /** Asks for the stream and starts it. Resolves to the video part of the description. */
  async start() {
    await new Promise((ok, fail) => {
      if (this.#ws.readyState === 1) return ok();
      this.#ws.onopen = ok;
      this.#waiting.set('open', { ok, fail });
    });
    this.#waiting.delete('open');
    await this.#ask('OPTIONS', this.#url);
    const described = await this.#ask('DESCRIBE', this.#url, { Accept: 'application/sdp' });
    const video = videoOf(described.body);
    if (!video) throw new Error('The camera offers no video on this address');
    const base = described.headers['content-base'] || described.headers['content-location'] || this.#url;
    const control = /^rtsp:\/\//i.test(video.control) ? video.control : video.control && video.control !== '*' ? base.replace(/\/?$/, '/') + video.control : base;
    const setup = await this.#ask('SETUP', control, { Transport: 'RTP/AVP/TCP;unicast;interleaved=0-1' });
    const session = setup.headers.session || '';
    this.#session = session.split(';')[0];
    const channel = /interleaved=(\d+)/.exec(setup.headers.transport || '');
    this.#channel = channel ? Number(channel[1]) : 0;
    await this.#ask('PLAY', base, { Range: 'npt=0.000-' });
    // The camera ends a session that says nothing; half its timeout is the usual rhythm.
    const timeout = Number(/timeout=(\d+)/.exec(session)?.[1] || 60);
    this.#alive = setInterval(() => this.#ask('OPTIONS', this.#url).catch(() => {}), (timeout * 1000) / 2);
    return video;
  }

  /** Ends the stream. `on.close` is not called. */
  stop() {
    if (this.#closed) return;
    this.#closed = true;
    clearInterval(this.#alive);
    try {
      if (this.#ws.readyState === 1 && this.#session) this.#send('TEARDOWN', this.#url, {});
      // A socket that is still opening is closed once it is open: closing it earlier makes the
      // browser write a warning into the console.
      if (this.#ws.readyState === 0) this.#ws.onopen = () => this.#ws.close();
      else this.#ws.close();
    } catch { /* already gone */ }
    for (const w of this.#waiting.values()) w.fail(new Error('Stopped'));
    this.#waiting.clear();
  }

  #end(reason) {
    if (this.#closed) return;
    this.stop();
    this.#on.close?.(reason);
  }

  #send(method, url, extra) {
    const cseq = ++this.#cseq;
    const lines = [`${method} ${url} RTSP/1.0`, `CSeq: ${cseq}`, 'User-Agent: acapkit'];
    if (this.#session) lines.push(`Session: ${this.#session}`);
    for (const [k, v] of Object.entries(extra || {})) lines.push(`${k}: ${v}`);
    this.#ws.send(encoder.encode(lines.join('\r\n') + '\r\n\r\n'));
    return cseq;
  }

  #ask(method, url, extra) {
    return new Promise((ok, fail) => {
      if (this.#closed) return fail(new Error('Stopped'));
      const cseq = this.#send(method, url, extra);
      this.#waiting.set(cseq, { ok, fail, method });
    });
  }

  /** Takes bytes as they come: answers as text, and packets framed with "$", channel and length. */
  #feed(chunk) {
    if (this.#buf.length) {
      const joined = new Uint8Array(this.#buf.length + chunk.length);
      joined.set(this.#buf);
      joined.set(chunk, this.#buf.length);
      this.#buf = joined;
    } else this.#buf = chunk;
    for (;;) {
      const b = this.#buf;
      if (!b.length) return;
      if (b[0] === 0x24) {
        if (b.length < 4) return;
        const length = (b[2] << 8) | b[3];
        if (b.length < 4 + length) return;
        if (b[1] === this.#channel) this.#on.rtp?.(b.subarray(4, 4 + length));
        this.#buf = b.subarray(4 + length);
        continue;
      }
      const end = find(b, [13, 10, 13, 10]);
      if (end < 0) {
        if (b.length > 65536) throw new Error('The camera sent something that is not RTSP');
        return;
      }
      const head = decoder.decode(b.subarray(0, end));
      const length = Number(/content-length:\s*(\d+)/i.exec(head)?.[1] || 0);
      if (b.length < end + 4 + length) return;
      const body = decoder.decode(b.subarray(end + 4, end + 4 + length));
      this.#buf = b.subarray(end + 4 + length);
      this.#answer(head, body);
    }
  }

  #answer(head, body) {
    const status = Number(/^RTSP\/1\.\d (\d+)/.exec(head)?.[1] || 0);
    if (!status) return; // a request from the camera; none needs an answer here
    const h = headers(head);
    const w = this.#waiting.get(Number(h.cseq));
    if (!w) return;
    this.#waiting.delete(Number(h.cseq));
    if (status >= 200 && status < 300) return w.ok({ status, headers: h, body });
    const e = new Error(status === 401 || status === 403 ? 'Your user may not see this video' : status === 404 ? 'The camera has no such video source' : status === 503 ? 'The camera cannot serve another stream now' : status === 415 || status === 461 ? 'The camera cannot send this kind of video' : `The camera refused the stream (${status})`);
    e.status = status;
    w.fail(e);
  }
}
