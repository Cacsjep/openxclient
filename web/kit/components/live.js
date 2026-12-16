// <ak-live>: the camera's live picture, with controls and hooks.
// The stream is the camera's own (RTSP in a WebSocket at /rtsp-over-websocket); a worker decodes
// it with WebCodecs and draws on a canvas. Where that cannot work (no HTTPS, an old browser, a
// codec the browser lacks) the picture comes as MJPEG.
import { Base, define, esc, fire, sheet } from '../core/dom.js';
import { icon } from '../core/icons.js';
import { openPopup } from '../core/popup.js';
import { DEMO_PROPS, PROPS_PATH, imageProps } from './live/props.js';

const styles = sheet(`
  :host { display: block; position: relative; color: #fff; font: 13px/1.3 var(--font); letter-spacing: -0.01em; }
  :host([hidden]) { display: none; }
  button { font: inherit; color: inherit; letter-spacing: inherit; cursor: pointer; border: 0; background: none; padding: 0; }
  button:disabled { cursor: default; opacity: 0.4; }
  :focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  [hidden] { display: none !important; }
  svg { flex: none; width: 18px; height: 18px; }

  .frame { position: relative; width: 100%; aspect-ratio: var(--shape, 16 / 9); background: #000; border-radius: var(--r); overflow: hidden; outline: 0; }
  .frame.zoomed { touch-action: none; } /* a zoomed picture is moved by the finger; otherwise the page scrolls */
  :host([fill]) { height: 100%; }
  :host([fill]) .frame { height: 100%; aspect-ratio: auto; }
  .frame:fullscreen { border-radius: 0; width: 100vw; height: 100vh; aspect-ratio: auto; }
  .view { position: absolute; inset: 0; overflow: hidden; border-radius: inherit; }
  .pic { position: absolute; transform-origin: 0 0; will-change: transform; }
  /* The bar under the picture instead of over it: for a page where the user works on the picture. */
  :host([bar='below']) .frame:not(:fullscreen) { overflow: visible; margin-bottom: calc(var(--ctl-s) + 10px); }
  :host([bar='below']) .frame:not(:fullscreen) .bar { top: 100%; bottom: auto; padding: 10px 0 0; background: none; opacity: 1; transform: none; pointer-events: auto; }
  :host([bar='below']) .frame:not(:fullscreen).idle { cursor: auto; }
  .pic.moving { transition: transform var(--t2) var(--ease-out); }
  .pic > canvas, .pic > img { position: absolute; inset: 0; width: 100%; height: 100%; display: block; object-fit: fill; user-select: none; -webkit-user-drag: none; }
  .over { position: absolute; inset: 0; }
  .frame.zoomed { cursor: grab; }
  .frame.zoomed.panning { cursor: grabbing; }

  /* What is the case when there is no picture, or not yet. */
  .state { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; padding: 16px; text-align: center; background: rgba(0, 0, 0, 0.55); animation: fade var(--t2) var(--ease); }
  .state.clear { background: none; pointer-events: none; }
  .state svg { width: 26px; height: 26px; }
  .state strong { font-size: 15px; font-weight: 600; }
  .state span { max-width: 46ch; color: rgba(255, 255, 255, 0.72); }
  .state .b { margin-top: 6px; }
  @keyframes fade { from { opacity: 0; } }
  @keyframes turn { to { transform: rotate(360deg); } }
  .spin { animation: turn 0.8s linear infinite; }

  /* The bar of controls: over the lower edge, away while the picture plays and nothing moves. */
  .bar { position: absolute; left: 0; right: 0; bottom: 0; display: flex; align-items: center; gap: 6px; padding: 28px 10px 10px; background: linear-gradient(to top, rgba(0, 0, 0, 0.7), rgba(0, 0, 0, 0)); transition: opacity var(--t2) var(--ease), transform var(--t2) var(--ease); }
  .frame.idle .bar { opacity: 0; transform: translateY(6px); pointer-events: none; }
  .frame.idle { cursor: none; }
  .gap { flex: 1; }
  .b { flex: none; height: var(--ctl-s); min-width: var(--ctl-s); box-sizing: border-box; padding: 0 12px; border-radius: calc(var(--ctl-s) / 2); background: rgba(40, 40, 44, 0.78); backdrop-filter: blur(10px); display: inline-flex; align-items: center; justify-content: center; gap: 6px; font-weight: 600; white-space: nowrap; transition: background var(--t1) var(--ease), transform var(--t1) var(--ease-spring); }
  .b.round { padding: 0; width: var(--ctl-s); }
  .b:hover:not(:disabled) { background: rgba(70, 70, 76, 0.9); }
  .b:active:not(:disabled) { transform: scale(0.94); }
  .b[aria-pressed='true'] { background: #fff; color: #000; }
  .live { flex: none; height: var(--ctl-xs); padding: 0 10px; border-radius: calc(var(--ctl-xs) / 2); background: rgba(40, 40, 44, 0.78); display: inline-flex; align-items: center; gap: 7px; font-size: 12px; font-weight: 600; font-variant-numeric: tabular-nums; }
  .live::before { content: ''; width: 8px; height: 8px; border-radius: 50%; background: var(--sec); }
  .live.on::before { background: var(--red); }
  ::slotted([slot='controls']) { flex: none; }

  /* Figures. */
  .stats { position: absolute; top: 10px; left: 10px; margin: 0; padding: 10px 12px; border-radius: 12px; background: rgba(20, 20, 22, 0.82); backdrop-filter: blur(10px); display: grid; grid-template-columns: auto auto; gap: 3px 14px; font: 12px/1.4 var(--mono); letter-spacing: 0; animation: pop var(--t2) var(--ease-out); }
  .stats dt { color: rgba(255, 255, 255, 0.6); }
  .stats dd { margin: 0; text-align: right; font-variant-numeric: tabular-nums; }
  @keyframes pop { from { opacity: 0; transform: scale(0.96); } }

  /* The list of the source button. */
  .ak-pop { position: fixed; inset: auto; margin: 0; border: 0; box-sizing: border-box; padding: 4px; border-radius: var(--r); background: rgba(28, 28, 30, 0.96); color: #fff; box-shadow: 0 8px 28px rgba(0, 0, 0, 0.5); overflow-y: auto; min-width: 170px; }
  .ak-pop:popover-open { animation: pop var(--t1) var(--ease-out); }
  .ak-pop h4 { margin: 6px 10px 2px; font-size: 11px; font-weight: 500; color: rgba(255, 255, 255, 0.6); }
  .opt { width: 100%; min-height: var(--ctl-s); box-sizing: border-box; padding: 4px 10px; border-radius: 10px; display: flex; align-items: center; gap: 10px; text-align: left; }
  .opt:hover, .opt:focus-visible { background: rgba(255, 255, 255, 0.12); outline: 0; }
  .opt span { flex: 1; }
  .opt svg { color: var(--accent); visibility: hidden; }
  .opt[aria-checked='true'] svg { visibility: visible; }
`);

const WAITS = [1, 2, 5, 10, 30];
const CONTROLS = ['play', 'stats', 'source', 'snapshot', 'zoom', 'fullscreen'];
const list = (text) => (text || '').split(/[\s,]+/).filter(Boolean);
const stamp = () => new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);

export class Live extends Base {
  static describe = {
    tag: 'ak-live',
    purpose: 'The camera\'s live picture with controls: play and pause, figures, resolution and codec, snapshot, digital zoom, full screen. Other code can drive it and lay its own things over the picture.',
    level: 'viewer',
    crate: 'none',
    routes: [
      { method: 'WS', path: '/rtsp-over-websocket', answer: 'The camera\'s own stream endpoint, with the browser\'s login. Not a route of the app.' },
      { method: 'GET', path: '/axis-cgi/mjpg/video.cgi', answer: 'The camera\'s own MJPEG stream, used when the first way cannot work.' },
    ],
    attributes: [
      { name: 'channel', type: 'number', default: '1', description: 'Which view of the camera: 1 is the first sensor or view area.' },
      { name: 'resolution', type: 'string', description: 'The size to ask for, such as "1280x720". Without it the camera sends its default.' },
      { name: 'codec', type: '"h264" | "h265"', default: 'h264', description: 'The kind of video to ask for.' },
      { name: 'profile', type: 'string', description: 'The name of a stream profile on the camera. Its settings then count before the others.' },
      { name: 'fps', type: 'number', description: 'Pictures per second to ask for. Without it the camera sends its default.' },
      { name: 'resolutions', type: 'string', description: 'Sizes the user may choose from, separated by commas, or "camera": then the camera is asked which sizes the channel has. Without it the source button offers no sizes.' },
      { name: 'codecs', type: 'string', description: 'Codecs the user may choose from, separated by commas, such as "h264,h265", or "camera": then the camera is asked which it has. Only those the browser can decode are offered.' },
      { name: 'path', type: '"auto" | "worker" | "mjpeg"', default: 'auto', description: 'How the picture is shown. "worker" decodes in a worker with WebCodecs and needs HTTPS; "mjpeg" works everywhere. "auto" takes the best that works and falls back.' },
      { name: 'paused', type: 'boolean', description: 'It does not start by itself.' },
      { name: 'fit', type: '"contain" | "cover"', default: 'contain', description: 'Whether the whole picture is shown with bars, or the element is filled and the picture cut.' },
      { name: 'fill', type: 'boolean', description: 'The element fills the height it is given instead of taking the picture\'s shape.' },
      { name: 'hide', type: 'string', description: 'Controls to leave out, separated by spaces: play, live (the badge that says Live, Connecting or Stopped), stats, source, snapshot, zoom, fullscreen.' },
      { name: 'no-controls', type: 'boolean', description: 'Leaves out the whole bar of controls.' },
      { name: 'bar', type: '"over" | "below"', default: 'over', description: 'Where the controls are: over the lower edge of the picture, shown while the pointer moves, or below it, always there. Use "below" when the user draws on the picture.' },
      { name: 'wheel-zoom', type: 'boolean', description: 'The mouse wheel zooms without Ctrl. For a page that is a video wall; on a page that scrolls, leave it out.' },
      { name: 'label', type: 'string', default: 'Live picture', description: 'The accessible name.' },
      { name: 'socket', type: 'string', description: 'Another WebSocket address for the stream, for a backend that relays a far camera.' },
      { name: 'demo', type: '"playing" | "connecting" | "closed" | "denied" | "unsupported"', description: 'Shows a test picture or a state without a camera, for building a page.' },
    ],
    properties: [
      { name: 'state', type: '"stopped" | "connecting" | "playing" | "waiting" | "denied" | "unsupported"', readonly: true, description: 'What it is doing. "waiting" means the stream was lost and it tries again.' },
      { name: 'source', type: '{ channel, resolution, codec, profile, fps }', readonly: true, description: 'What is asked from the camera.' },
      { name: 'stats', type: '{ path, codec, width, height, fps, kbps, delayMs, decodeMs, queue, dropped, reconnects } | null', readonly: true, description: 'The figures of the last second.' },
      { name: 'size', type: '{ width, height, x, y, w, h, zoom }', readonly: true, description: 'The picture\'s size in its own pixels, and where it lies in the element in CSS pixels.' },
      { name: 'error', type: 'string', readonly: true, description: 'A sentence that says why there is no picture, or empty.' },
    ],
    methods: [
      { name: 'play()', description: 'Starts the stream.' },
      { name: 'stop()', description: 'Stops the stream. The last picture stays.' },
      { name: 'setSource({ channel, resolution, codec, profile, fps })', description: 'Changes what is asked from the camera; only the given parts change. The picture stays until the new stream shows its first one.' },
      { name: 'snapshot()', returns: 'Promise<Blob>', description: 'The picture as it is now, as a JPEG.' },
      { name: 'zoom(factor, x, y)', description: 'Sets the digital zoom, 1 to 8, around a point given as fractions of the picture (0.5, 0.5 is the middle). zoom(1) shows all of it again.' },
      { name: 'fullscreen(on)', description: 'Enters or leaves full screen; without an argument it changes over.' },
    ],
    events: [
      { name: 'statechange', detail: '{ state, error }', description: 'The state changed.' },
      { name: 'sourcechange', detail: '{ channel, resolution, codec, profile, fps }', description: 'What is asked from the camera changed, by the user or by other code.' },
      { name: 'stats', detail: 'object', description: 'Once a second while it plays: the figures of that second.' },
      { name: 'resize', detail: '{ width, height, x, y, w, h, zoom }', description: 'The picture got another size or lies elsewhere in the element: a new resolution, a resized element, zoom.' },
      { name: 'snapshot', detail: 'Blob', description: 'The user pressed the snapshot button. Unless the event is cancelled, the picture is saved as a file.' },
      { name: 'error', detail: 'string', description: 'The stream could not be shown. The detail is a sentence for the user.' },
    ],
    slots: [
      { name: 'overlay', description: 'A layer that lies exactly over the picture, also when it has bars or is zoomed. For <ak-draw> or an app\'s own marks.' },
      { name: 'controls', description: 'An app\'s own buttons in the bar.' },
    ],
    parts: [
      { name: 'frame', description: 'The box around the picture.' },
      { name: 'controls', description: 'The bar of controls.' },
      { name: 'stats', description: 'The box of figures.' },
    ],
    states: ['playing', 'controls below', 'connecting', 'stream lost and trying again', 'not allowed', 'codec not supported', 'stopped', 'with figures', 'zoomed', 'with an overlay', 'without controls'],
    keyboard: 'Tab reaches the picture and each control. On the picture: Space plays or stops, F full screen, S figures, + and - zoom, 0 shows all, arrow keys move a zoomed picture.',
    example: '<ak-live resolutions="camera" codecs="camera"></ak-live>',
  };

  static observedAttributes = ['channel', 'resolution', 'codec', 'profile', 'fps', 'resolutions', 'codecs', 'path', 'paused', 'fit', 'fill', 'hide', 'no-controls', 'bar', 'wheel-zoom', 'label', 'socket', 'demo'];

  #$ = {};
  #worker = null;
  #canvas = null;
  #img = null;
  #path = ''; // the way in use: worker or mjpeg
  #state = 'stopped';
  #error = '';
  #wanted = false; // the user (or the page) wants it to play
  #tries = 0;
  #reconnects = 0;
  #dropped = 0;
  #retry = null;
  #stats = null;
  #pic = { width: 0, height: 0 };
  #box = { x: 0, y: 0, w: 0, h: 0 };
  #zoom = { z: 1, x: 0.5, y: 0.5 };
  #idle = null;
  #watch = null;
  #shut = null;
  #shots = new Map();
  #shotId = 0;
  #codecsOk = null; // the offered codecs this browser can decode
  #cam = null; // what the camera said about its sizes and codecs, once asked
  #camFor = ''; // the channel that answer is for

  constructor() {
    super();
    const root = this.attachShadow({ mode: 'open' });
    root.adoptedStyleSheets = [styles()];
    root.innerHTML = `
      <div class="frame" part="frame" tabindex="0" role="group">
        <div class="view">
          <div class="pic"><div class="over"><slot name="overlay"></slot></div></div>
          <div class="state" role="status"></div>
        </div>
        <dl class="stats" part="stats" hidden></dl>
        <div class="bar" part="controls">
          <button class="b round" type="button" data-do="play"></button>
          <span class="live"></span>
          <span class="gap"></span>
          <slot name="controls"></slot>
          <button class="b round" type="button" data-do="zoom" aria-label="Show the whole picture" hidden>${icon('minus')}</button>
          <button class="b round" type="button" data-do="stats" aria-label="Figures" aria-pressed="false">${icon('chart')}</button>
          <button class="b round" type="button" data-do="source" aria-label="Resolution and codec" aria-haspopup="menu" aria-expanded="false">${icon('cog')}</button>
          <button class="b round" type="button" data-do="snapshot" aria-label="Save a snapshot">${icon('camera')}</button>
          <button class="b round" type="button" data-do="fullscreen"></button>
        </div>
        <div class="menu" role="menu" popover="manual"></div>
      </div>`;
    for (const name of ['frame', 'pic', 'state', 'stats', 'bar', 'live', 'menu']) this.#$[name] = root.querySelector('.' + name);
    const $ = this.#$;
    $.frame.addEventListener('click', (e) => this.#click(e));
    $.frame.addEventListener('keydown', (e) => this.#key(e));
    $.frame.addEventListener('pointermove', () => this.#stir());
    $.frame.addEventListener('focusin', () => this.#stir());
    $.frame.addEventListener('pointerleave', () => this.#stir(600));
    $.frame.addEventListener('wheel', (e) => this.#wheel(e), { passive: false });
    $.frame.addEventListener('dblclick', (e) => {
      if (e.target.closest('.bar, .state, .menu, [slot]') || this.#off('zoom')) return; // what an app laid over the picture has its own double click
      const at = this.#at(e);
      this.zoom(this.#zoom.z > 1 ? 1 : 2, at.x, at.y);
    });
    $.frame.addEventListener('pointerdown', (e) => this.#grab(e));
    $.frame.addEventListener('fullscreenchange', () => { this.#paintBar(); this.#place(); });
  }

  connectedCallback() {
    if (!this.#watch && globalThis.ResizeObserver) {
      this.#watch = new ResizeObserver(() => this.#place());
      this.#watch.observe(this.#$.frame);
    }
    this.#onShow = () => {
      // A tab nobody looks at needs no stream.
      if (document.hidden) this.#halt(false);
      else if (this.#wanted && this.#state === 'stopped') this.#start();
    };
    document.addEventListener('visibilitychange', this.#onShow);
    this.#paint();
    this.#checkCodecs();
    if (!this.hasAttribute('paused')) this.play();
  }

  disconnectedCallback() {
    document.removeEventListener('visibilitychange', this.#onShow);
    this.#halt(false);
    this.#worker?.terminate();
    this.#worker = null;
    this.#canvas?.remove();
    this.#canvas = null;
    this.#shut?.();
    clearTimeout(this.#idle);
  }

  #onShow = null;

  attributeChangedCallback(name, old, now) {
    if (old === now || !this.isConnected) return;
    if (['channel', 'resolution', 'codec', 'profile', 'fps', 'path', 'socket', 'demo'].includes(name)) {
      if (name !== 'path' && name !== 'socket' && name !== 'demo') fire(this, 'sourcechange', this.source);
      if (this.#wanted) this.#start();
    } else if (name === 'codecs' || name === 'resolutions') this.#checkCodecs();
    if (name === 'channel') this.#checkCodecs();
    else if (name === 'fit' || name === 'fill') this.#place();
    this.#paint();
  }

  // ---------- what other code uses

  get state() { return this.#state; }
  get error() { return this.#error; }
  get stats() { return this.#stats; }
  get source() {
    return { channel: Number(this.getAttribute('channel')) || 1, resolution: this.getAttribute('resolution') || '', codec: (this.getAttribute('codec') || 'h264').toLowerCase(), profile: this.getAttribute('profile') || '', fps: Number(this.getAttribute('fps')) || 0 };
  }
  get size() { return { width: this.#pic.width, height: this.#pic.height, ...this.#box, zoom: this.#zoom.z }; }

  play() {
    this.#wanted = true;
    this.#tries = 0;
    this.#start();
  }

  stop() {
    this.#wanted = false;
    this.#halt(true);
  }

  setSource(parts = {}) {
    for (const name of ['channel', 'resolution', 'codec', 'profile', 'fps']) {
      if (!(name in parts)) continue;
      const v = parts[name];
      if (v === null || v === undefined || v === '' || v === 0) this.removeAttribute(name);
      else this.setAttribute(name, String(v));
    }
  }

  snapshot() {
    if (this.#path === 'mjpeg' && this.#img?.naturalWidth) {
      const c = document.createElement('canvas');
      c.width = this.#img.naturalWidth;
      c.height = this.#img.naturalHeight;
      c.getContext('2d').drawImage(this.#img, 0, 0);
      return new Promise((ok, fail) => c.toBlob((b) => (b ? ok(b) : fail(new Error('The picture could not be saved'))), 'image/jpeg', 0.92));
    }
    if (!this.#worker || !this.#pic.width) return Promise.reject(new Error('There is no picture yet'));
    return new Promise((ok, fail) => {
      const id = ++this.#shotId;
      this.#shots.set(id, { ok, fail });
      this.#worker.postMessage({ do: 'snapshot', id });
    });
  }

  zoom(factor = 1, x = this.#zoom.x, y = this.#zoom.y) {
    const z = Math.max(1, Math.min(8, Number(factor) || 1));
    this.#zoom = { z, x: Math.max(0, Math.min(1, x)), y: Math.max(0, Math.min(1, y)) };
    this.#$.pic.classList.add('moving');
    this.#place();
  }

  fullscreen(on) {
    const is = this.shadowRoot.fullscreenElement === this.#$.frame;
    const want = on === undefined ? !is : !!on;
    if (want === is) return;
    if (want) this.#$.frame.requestFullscreen?.().catch(() => {});
    else document.exitFullscreen?.().catch(() => {});
  }

  // ---------- the stream

  #off(name) { return this.hasAttribute('no-controls') || list(this.getAttribute('hide')).includes(name); }

  #canWorker() {
    return !!(globalThis.VideoDecoder && globalThis.Worker && globalThis.OffscreenCanvas && HTMLCanvasElement.prototype.transferControlToOffscreen && globalThis.isSecureContext);
  }

  /** Asks the camera for its sizes and codecs, when a list is "camera". Once per channel. */
  async #askCamera() {
    const channel = this.getAttribute('channel') || '1';
    if (this.getAttribute('resolutions') !== 'camera' && this.getAttribute('codecs') !== 'camera') return;
    if (this.#cam && this.#camFor === channel) return;
    this.#camFor = channel;
    this.#cam = { codecs: [], sizes: {} };
    try {
      let text = DEMO_PROPS;
      if (!this.hasAttribute('demo')) {
        const res = await fetch(PROPS_PATH, { cache: 'no-store' });
        if (!res.ok) throw new Error(String(res.status));
        text = await res.text();
      }
      if (this.#camFor === channel) this.#cam = imageProps(text, channel);
    } catch { /* the lists stay empty: the picture plays, there is only nothing to choose */ }
  }

  /** The sizes the user may choose from, for the codec that plays. */
  #sizes() {
    if (this.getAttribute('resolutions') !== 'camera') return list(this.getAttribute('resolutions'));
    const s = this.#cam?.sizes || {};
    return (this.#path === 'mjpeg' ? s.jpeg : s[this.source.codec]) || s.h264 || [];
  }

  /** Which of the offered codecs this browser decodes, so the list shows no dead ends. */
  async #checkCodecs() {
    await this.#askCamera();
    const offered = this.getAttribute('codecs') === 'camera' ? this.#cam?.codecs || [] : list(this.getAttribute('codecs')).map((c) => c.toLowerCase());
    const sample = { h264: 'avc1.640028', h265: 'hev1.1.6.L120.B0' };
    const ok = [];
    for (const c of offered) {
      if (!sample[c]) continue;
      if (c === 'h264' || this.hasAttribute('demo')) { ok.push(c); continue; }
      try {
        if (globalThis.VideoDecoder && (await VideoDecoder.isConfigSupported({ codec: sample[c] })).supported) ok.push(c);
      } catch { /* not this one */ }
    }
    this.#codecsOk = ok;
    this.#paintBar();
  }

  #set(state, error = '') {
    if (state === this.#state && error === this.#error) return;
    this.#state = state;
    this.#error = error;
    this.#paint();
    fire(this, 'statechange', { state, error });
    if (error && (state === 'waiting' || state === 'denied' || state === 'unsupported')) fire(this, 'error', error);
  }

  #start() {
    clearTimeout(this.#retry);
    if (!this.isConnected || document.hidden) return;
    const demo = this.getAttribute('demo');
    const forced = this.getAttribute('path');
    this.#set('connecting');
    if (demo !== null) {
      this.#useCanvas();
      if (demo === 'denied') return this.#set('denied', 'Your user may not see this video');
      if (demo === 'unsupported') return this.#set('unsupported', 'This browser cannot decode H.265');
      if (demo === 'closed') return this.#lost('The camera could not be reached');
      if (demo === 'connecting') return undefined;
      const [width, height] = (this.getAttribute('resolution') || '1280x720').split('x').map(Number);
      return this.#worker.postMessage({ do: 'demo', width: width || 1280, height: height || 720, codec: this.source.codec.toUpperCase().replace('H26', 'H.26'), fps: this.source.fps || 25 });
    }
    const s = this.source;
    const query = new URLSearchParams({ camera: String(s.channel) });
    if (s.resolution) query.set('resolution', s.resolution);
    if (s.fps) query.set('fps', String(s.fps));
    if (forced === 'mjpeg' || (forced !== 'worker' && !this.#canWorker())) {
      this.#path = 'mjpeg';
      this.#useImg();
      this.#img.src = `/axis-cgi/mjpg/video.cgi?${query}&n=${Date.now().toString(36)}`;
      return undefined;
    }
    if (!this.#canWorker()) return this.#set('unsupported', globalThis.isSecureContext ? 'This browser cannot decode video in a worker' : 'This way of showing video needs a page opened with https');
    this.#useCanvas();
    if (s.profile) query.set('streamprofile', s.profile);
    query.set('videocodec', s.codec);
    query.set('audio', '0');
    const socket = this.getAttribute('socket') || `${location.protocol === 'https:' ? 'wss://' : 'ws://'}${location.host}/rtsp-over-websocket`;
    this.#worker.postMessage({ do: 'start', socket, address: `rtsp://${location.hostname}/axis-media/media.amp?${query}` });
    return undefined;
  }

  /** Ends the stream. `show` says whether the state becomes "stopped" for everyone to see. */
  #halt(show) {
    clearTimeout(this.#retry);
    this.#worker?.postMessage({ do: 'stop' });
    if (this.#img) this.#img.removeAttribute('src');
    this.#stats = null;
    if (show || this.#state !== 'stopped') this.#set('stopped');
  }

  /** The stream ended without being asked to: say so and try again, with growing waits. */
  async #lost(reason) {
    if (!this.#wanted) return;
    // A user who may not see video gets the same closed connection; ask the camera which it is.
    if (!this.hasAttribute('demo') && !this.hasAttribute('socket')) {
      try {
        const r = await fetch(`/axis-cgi/usergroup.cgi?n=${Date.now().toString(36)}`, { cache: 'no-store' });
        if (r.status === 401 || r.status === 403) return this.#set('denied', 'Your user may not see this video');
      } catch { /* the camera is away; the wait below is the answer */ }
      if (!this.#wanted) return;
    }
    const wait = WAITS[Math.min(this.#tries++, WAITS.length - 1)];
    this.#reconnects++;
    this.#set('waiting', `${reason}. Trying again in ${wait} s.`);
    this.#retry = setTimeout(() => this.#start(), wait * 1000);
  }

  #useCanvas() {
    this.#path = 'worker';
    if (this.#img) { this.#img.remove(); this.#img = null; }
    if (this.#worker) return;
    this.#canvas = document.createElement('canvas');
    this.#canvas.width = 16;
    this.#canvas.height = 9;
    this.#$.pic.prepend(this.#canvas);
    this.#worker = new Worker(new URL('./live/worker.js', import.meta.url), { type: 'module' });
    this.#worker.onmessage = (e) => this.#heard(e.data);
    this.#worker.onerror = () => this.#set('unsupported', 'The part that decodes the video could not be started');
    const off = this.#canvas.transferControlToOffscreen();
    this.#worker.postMessage({ canvas: off }, [off]);
  }

  #useImg() {
    if (this.#img) return;
    this.#worker?.postMessage({ do: 'stop' });
    if (this.#canvas) this.#canvas.hidden = true;
    const img = (this.#img = document.createElement('img'));
    img.alt = '';
    img.addEventListener('load', () => {
      this.#tries = 0;
      this.#sized(img.naturalWidth, img.naturalHeight);
      this.#stats = { path: 'mjpeg', codec: 'MJPEG', width: img.naturalWidth, height: img.naturalHeight, reconnects: this.#reconnects };
      this.#set('playing');
      this.#paintStats();
    });
    img.addEventListener('error', () => { if (img.getAttribute('src')) this.#lost('The camera sent no picture'); });
    this.#$.pic.prepend(img);
  }

  #heard(m) {
    if (m.size) this.#sized(m.size.width, m.size.height);
    if (m.stats && this.#state === 'playing') {
      this.#dropped += m.stats.dropped;
      this.#stats = { ...m.stats, dropped: this.#dropped, reconnects: this.#reconnects };
      this.#paintStats();
      fire(this, 'stats', this.#stats);
    }
    if (m.snapshot !== undefined) {
      const w = this.#shots.get(m.id);
      this.#shots.delete(m.id);
      if (m.snapshot) w?.ok(m.snapshot);
      else w?.fail(new Error(m.error || 'The picture could not be saved'));
    }
    if (!m.state || m.state === 'stopped') return;
    if (m.state === 'playing') { this.#tries = 0; this.#canvas.hidden = false; return this.#set('playing'); }
    if (m.state === 'connecting') return;
    if (m.state === 'unsupported' && this.getAttribute('path') !== 'worker' && !this.hasAttribute('demo') && this.source.codec !== 'h264') {
      // The camera can send H.264 to everyone; rather that than no picture.
      this.setAttribute('codec', 'h264');
      return;
    }
    if (m.state === 'closed') this.#lost(m.error || 'The stream ended');
    else this.#set(m.state, m.error || '');
  }

  // ---------- where the picture lies

  #sized(width, height) {
    if (width === this.#pic.width && height === this.#pic.height) return;
    this.#pic = { width, height };
    if (width && height) this.#$.frame.style.setProperty('--shape', `${width} / ${height}`);
    this.#place();
  }

  /** Puts the picture into the frame: whole with bars or filling it, then the zoom on top. */
  #place() {
    const $ = this.#$;
    const fw = $.frame.clientWidth;
    const fh = $.frame.clientHeight;
    const pw = this.#pic.width || 16;
    const ph = this.#pic.height || 9;
    if (!fw || !fh) return;
    const scale = this.getAttribute('fit') === 'cover' ? Math.max(fw / pw, fh / ph) : Math.min(fw / pw, fh / ph);
    const w = pw * scale;
    const h = ph * scale;
    const x = (fw - w) / 2;
    const y = (fh - h) / 2;
    const { z } = this.#zoom;
    // The point (zoom.x, zoom.y) of the picture stays where it lies unzoomed, as far as the edges allow.
    const span = (size, frame, at, start) => {
      if (size * z <= frame) return (frame - size * z) / 2;
      const wish = start + at * size - at * size * z;
      return Math.max(frame - size * z, Math.min(0, wish));
    };
    const tx = z === 1 ? x : span(w, fw, this.#zoom.x, x);
    const ty = z === 1 ? y : span(h, fh, this.#zoom.y, y);
    $.pic.style.width = `${w}px`;
    $.pic.style.height = `${h}px`;
    $.pic.style.transform = `translate(${tx}px, ${ty}px) scale(${z})`;
    $.frame.classList.toggle('zoomed', z > 1);
    this.shadowRoot.querySelector('[data-do="zoom"]').hidden = z === 1 || this.#off('zoom');
    const box = { x: tx, y: ty, w: w * z, h: h * z };
    const b = this.#box;
    if (box.x !== b.x || box.y !== b.y || box.w !== b.w || box.h !== b.h) {
      this.#box = box;
      fire(this, 'resize', this.size);
    }
  }

  /** A pointer's place as fractions of the picture. */
  #at(e) {
    const r = this.#$.frame.getBoundingClientRect();
    return { x: Math.max(0, Math.min(1, (e.clientX - r.left - this.#box.x) / this.#box.w)), y: Math.max(0, Math.min(1, (e.clientY - r.top - this.#box.y) / this.#box.h)) };
  }

  #wheel(e) {
    if (this.#off('zoom')) return;
    const free = this.hasAttribute('wheel-zoom') || this.shadowRoot.fullscreenElement === this.#$.frame || this.#zoom.z > 1;
    if (!free && !e.ctrlKey) return; // the page scrolls
    e.preventDefault();
    const at = this.#at(e);
    const z = Math.max(1, Math.min(8, this.#zoom.z * (e.deltaY < 0 ? 1.2 : 1 / 1.2)));
    this.#zoom = { z: z < 1.02 ? 1 : z, x: at.x, y: at.y };
    this.#$.pic.classList.remove('moving');
    this.#place();
  }

  /** A zoomed picture is moved by dragging it. */
  #grab(e) {
    if (this.#zoom.z === 1 || e.button !== 0 || e.target.closest('.bar, .state, .menu, [slot]')) return;
    const $ = this.#$;
    const from = { x: e.clientX, y: e.clientY, zx: this.#zoom.x, zy: this.#zoom.y };
    const base = { w: this.#box.w / this.#zoom.z, h: this.#box.h / this.#zoom.z };
    $.frame.setPointerCapture(e.pointerId);
    $.frame.classList.add('panning');
    $.pic.classList.remove('moving');
    const move = (m) => {
      const k = this.#zoom.z - 1;
      this.#zoom.x = Math.max(0, Math.min(1, from.zx - (m.clientX - from.x) / (base.w * k)));
      this.#zoom.y = Math.max(0, Math.min(1, from.zy - (m.clientY - from.y) / (base.h * k)));
      this.#place();
    };
    const up = () => {
      $.frame.classList.remove('panning');
      $.frame.removeEventListener('pointermove', move);
      $.frame.removeEventListener('pointerup', up);
      $.frame.removeEventListener('pointercancel', up);
    };
    $.frame.addEventListener('pointermove', move);
    $.frame.addEventListener('pointerup', up);
    $.frame.addEventListener('pointercancel', up);
  }

  // ---------- controls

  /** Shows the bar, and lets it go again after a while of nothing happening. */
  #stir(after = 3000) {
    const $ = this.#$;
    $.frame.classList.remove('idle');
    clearTimeout(this.#idle);
    this.#idle = setTimeout(() => {
      if (this.#state === 'playing' && !this.#shut && !$.bar.matches(':focus-within')) $.frame.classList.add('idle');
    }, after);
  }

  #click(e) {
    const b = e.target.closest('button');
    if (!b || !this.shadowRoot.contains(b)) return;
    const what = b.dataset.do;
    if (what === 'play') return this.#wanted ? this.stop() : this.play();
    if (what === 'retry') return this.play();
    if (what === 'stats') { this.#$.stats.hidden = !this.#$.stats.hidden; b.setAttribute('aria-pressed', String(!this.#$.stats.hidden)); return this.#paintStats(); }
    if (what === 'zoom') return this.zoom(1);
    if (what === 'fullscreen') return this.fullscreen();
    if (what === 'source') return this.#shut ? this.#closeMenu() : this.#openMenu(b);
    if (what === 'snapshot') return this.#save();
    if (b.dataset.set) {
      this.#closeMenu();
      this.setSource({ [b.dataset.set]: b.dataset.value });
      this.shadowRoot.querySelector('[data-do="source"]').focus();
    }
    return undefined;
  }

  #key(e) {
    if (e.target.closest('.menu')) {
      const all = [...this.#$.menu.querySelectorAll('.opt')];
      const at = all.indexOf(e.target);
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); all[(at + (e.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]?.focus(); }
      return;
    }
    if (e.target !== this.#$.frame || e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key.toLowerCase();
    const step = 0.1 / this.#zoom.z;
    if (k === ' ') this.#wanted ? this.stop() : this.play();
    else if (k === 'f' && !this.#off('fullscreen')) this.fullscreen();
    else if (k === 's' && !this.#off('stats')) this.shadowRoot.querySelector('[data-do="stats"]').click();
    else if ((k === '+' || k === '=') && !this.#off('zoom')) this.zoom(this.#zoom.z * 1.5);
    else if (k === '-' && !this.#off('zoom')) this.zoom(this.#zoom.z / 1.5);
    else if (k === '0' && !this.#off('zoom')) this.zoom(1);
    else if (k === 'arrowleft' && this.#zoom.z > 1) this.zoom(this.#zoom.z, this.#zoom.x - step, this.#zoom.y);
    else if (k === 'arrowright' && this.#zoom.z > 1) this.zoom(this.#zoom.z, this.#zoom.x + step, this.#zoom.y);
    else if (k === 'arrowup' && this.#zoom.z > 1) this.zoom(this.#zoom.z, this.#zoom.x, this.#zoom.y - step);
    else if (k === 'arrowdown' && this.#zoom.z > 1) this.zoom(this.#zoom.z, this.#zoom.x, this.#zoom.y + step);
    else return;
    e.preventDefault();
    this.#stir();
  }

  async #save() {
    let blob;
    try { blob = await this.snapshot(); } catch (err) { return fire(this, 'error', String(err.message || err)); }
    if (!this.dispatchEvent(new CustomEvent('snapshot', { detail: blob, bubbles: true, composed: true, cancelable: true }))) return undefined;
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = `snapshot-${stamp()}.jpg`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 10000);
    return undefined;
  }

  #openMenu(button) {
    const s = this.source;
    const sizes = this.#sizes();
    const codecs = this.#codecsOk || [];
    const row = (set, value, label, on) => `<button class="opt" type="button" role="menuitemradio" aria-checked="${on}" data-set="${set}" data-value="${esc(value)}"><span>${esc(label)}</span>${icon('check')}</button>`;
    this.#$.menu.innerHTML = (sizes.length ? `<h4>Resolution</h4>${sizes.map((r) => row('resolution', r, r.replace('x', ' x '), r === s.resolution)).join('')}` : '')
      + (codecs.length > 1 ? `<h4>Codec</h4>${codecs.map((c) => row('codec', c, c.toUpperCase().replace('H26', 'H.26'), c === s.codec)).join('')}` : '');
    this.#$.menu.classList.add('ak-pop');
    this.#shut = openPopup(this.#$.menu, button, { side: 'top', align: 'end', onClose: () => this.#closeMenu() });
    button.setAttribute('aria-expanded', 'true');
    (this.#$.menu.querySelector('[aria-checked="true"]') || this.#$.menu.querySelector('.opt'))?.focus();
  }

  #closeMenu() {
    const shut = this.#shut;
    this.#shut = null;
    shut?.();
    this.shadowRoot.querySelector('[data-do="source"]').setAttribute('aria-expanded', 'false');
    this.#stir();
  }

  // ---------- painting

  #paint() {
    const $ = this.#$;
    $.frame.setAttribute('aria-label', this.getAttribute('label') || 'Live picture');
    const s = this.#state;
    const retry = '<button class="b" type="button" data-do="retry">Try again</button>';
    const view = {
      playing: '',
      stopped: this.#pic.width ? '' : `${icon('pause')}<strong>Stopped</strong>`,
      connecting: `${icon('spinner')}<strong>Connecting</strong>`,
      waiting: `${icon('warn')}<strong>No picture</strong><span>${esc(this.#error)}</span>`,
      denied: `${icon('warn')}<strong>Not allowed</strong><span>${esc(this.#error)}</span>`,
      unsupported: `${icon('warn')}<strong>Cannot be shown</strong><span>${esc(this.#error)}</span>${retry}`,
    }[s];
    // While the first picture is on its way after a change, the old one stays visible under a small sign.
    $.state.classList.toggle('clear', s === 'connecting' && !!this.#pic.width);
    $.state.innerHTML = view;
    $.state.hidden = !view;
    $.state.setAttribute('role', s === 'denied' || s === 'unsupported' ? 'alert' : 'status');
    $.live.textContent = s === 'playing' ? 'Live' : s === 'stopped' ? 'Stopped' : s === 'connecting' ? 'Connecting' : 'No picture';
    $.live.classList.toggle('on', s === 'playing');
    if (s !== 'playing') { $.frame.classList.remove('idle'); if (s !== 'connecting') this.#stats = null; }
    else this.#stir();
    this.#paintBar();
    this.#paintStats();
  }

  #paintBar() {
    const root = this.shadowRoot;
    const $ = this.#$;
    $.bar.hidden = this.hasAttribute('no-controls');
    for (const name of CONTROLS) {
      const b = root.querySelector(`[data-do="${name}"]`);
      if (name !== 'zoom') b.hidden = this.#off(name);
    }
    $.live.hidden = this.#off('play') || this.#off('live');
    const play = root.querySelector('[data-do="play"]');
    play.innerHTML = icon(this.#wanted ? 'pause' : 'play');
    play.setAttribute('aria-label', this.#wanted ? 'Stop' : 'Play');
    const full = root.fullscreenElement === $.frame;
    const fs = root.querySelector('[data-do="fullscreen"]');
    fs.innerHTML = icon(full ? 'fullscreenexit' : 'fullscreen');
    fs.setAttribute('aria-label', full ? 'Leave full screen' : 'Full screen');
    if (!document.fullscreenEnabled) fs.hidden = true;
    // The source button is there only when there is something to choose.
    const choices = this.#sizes().length + ((this.#codecsOk || []).length > 1 ? 1 : 0);
    if (!choices || this.#path === 'mjpeg' && !this.#sizes().length) root.querySelector('[data-do="source"]').hidden = true;
    root.querySelector('[data-do="snapshot"]').disabled = !this.#pic.width;
  }

  #paintStats() {
    const $ = this.#$;
    if ($.stats.hidden) return;
    const s = this.#stats;
    const rows = !s ? [['State', this.#state]] : s.path === 'mjpeg'
      ? [['Path', 'MJPEG'], ['Resolution', `${s.width} x ${s.height}`], ['Reconnects', s.reconnects]]
      : [['Path', 'Worker, WebCodecs'], ['Codec', s.codec], ['Resolution', `${s.width} x ${s.height}`], ['Pictures', `${s.fps.toFixed(1)} /s`], ['Bitrate', `${s.kbps} kbit/s`], ['Delay in the browser', `${s.delayMs} ms`], ['Decoding', `${s.decodeMs} ms`], ['Waiting to decode', s.queue], ['Dropped', s.dropped], ['Reconnects', s.reconnects]];
    $.stats.innerHTML = rows.map(([k, v]) => `<dt>${esc(k)}</dt><dd>${esc(v)}</dd>`).join('');
  }
}

define('ak-live', Live);
