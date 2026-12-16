// <ak-ptz>: pan, tilt and zoom of a camera. A round pad that moves while it is held, zoom in and
// out, the home position and the camera's presets. It speaks to the camera's own address, so an
// app needs no code for it.
//
// The camera blocks a client that sends the same request more than about four times in 30
// seconds. So a held button is one move when it is pressed and one stop when it is let go, never
// a stream of requests. The move carries a timeout, so a camera whose stop never arrives still
// stops by itself.
import { Light, define, fire, plain } from '../core/dom.js';
import { getText } from '../core/http.js';
import { icon } from '../core/icons.js';

/** Seconds after which the camera stops a move by itself. */
const TIMEOUT = 15;
/** Steps of one press on a zoom button, of 9999 from wide to near. */
const ZOOM = 1000;
const DIRS = { up: [0, 1], right: [1, 0], down: [0, -1], left: [-1, 0] };
const KEYS = { ArrowUp: 'up', ArrowRight: 'right', ArrowDown: 'down', ArrowLeft: 'left' };
const NAMES = { up: 'Tilt up', right: 'Pan right', down: 'Tilt down', left: 'Pan left' };

/** The names of the commands in the answer to `info=1`: "center=[x],[y]" gives "center". Indented lines are arguments. */
export function readCommands(text) {
  const out = new Set();
  for (const line of String(text).split('\n')) {
    if (!line || line[0] === ' ' || line[0] === '\t' || line[0] === '{') continue;
    const at = line.indexOf('=');
    if (at > 0) out.add(line.slice(0, at).trim().toLowerCase());
  }
  return out;
}

/** The names of the presets in the answer to `query=presetposcam`: lines "presetposno1=Home". */
export function readPresets(text) {
  const out = [];
  for (const line of String(text).split('\n')) {
    const m = /^presetposno\d+=(.+)$/.exec(line.trim());
    if (m) out.push(m[1].trim());
  }
  return out;
}

/** What the camera refused with, or ''. It answers 200 with "Error:" and the reason on the next line. */
export function readRefusal(text) {
  const t = String(text).trim();
  if (/^Error:/i.test(t)) return t.replace(/^Error:\s*/i, '').trim() || 'The camera refused';
  // Some answers are the reason alone.
  return /^PTZ disabled$/i.test(t) ? t : '';
}

export class Ptz extends Light {
  static observedAttributes = ['src', 'channel', 'speed', 'over', 'disabled', 'label'];
  #info = null;
  #state = 'reading';
  #held = null;
  #asked = 0;
  #queue = Promise.resolve();
  #heldAt = null; // the channel and address a held move went to, so its stop goes there too
  #stopAll = () => this.stop();
  #hidden = () => { if (document.visibilityState === 'hidden') this.stop(); };

  make() {
    this.setAttribute('role', 'group');
    this.addEventListener('keydown', (e) => this.#keydown(e));
    this.addEventListener('keyup', (e) => { if (KEYS[e.key] && this.#held === KEYS[e.key]) { e.stopPropagation(); this.stop(); } });
    this.addEventListener('focusout', (e) => { if (!this.contains(e.relatedTarget)) this.stop(); });
    this.addEventListener('contextmenu', (e) => e.preventDefault());
    // Laid over a picture, a press on it is not a press on the picture.
    for (const name of ['click', 'dblclick', 'pointerdown', 'pointerup']) this.addEventListener(name, (e) => e.stopPropagation());
    this.addEventListener('pointerdown', (e) => {
      const b = e.target.closest('[data-dir]');
      if (!b || this.#off() || (e.pointerType === 'mouse' && e.button !== 0)) return;
      e.preventDefault(); // no text selection and no scrolling by touch while it is held
      b.focus({ preventScroll: true });
      this.#start(b.dataset.dir);
    });
    for (const name of ['pointerup', 'pointercancel']) this.addEventListener(name, () => this.stop());
    this.addEventListener('pointerout', (e) => { if (e.target.closest?.('[data-dir]') && !e.target.closest('[data-dir]').contains(e.relatedTarget)) this.stop(); });
    this.addEventListener('click', (e) => {
      const b = e.target.closest('[data-do]');
      if (!b || this.#off()) return;
      // A failure is reported with the event "error"; nothing more is to be done with it here.
      (b.dataset.do === 'home' ? this.home() : this.zoom(b.dataset.do === 'in' ? 1 : -1)).catch(() => {});
    });
    // The menu is a part of this element: its event stays inside, the page hears "command".
    this.addEventListener('select', (e) => {
      if (!e.target.matches?.('ak-menu')) return;
      e.stopPropagation();
      this.preset(e.detail).catch(() => {});
    });
    this.#listen(true);
    this.reload();
  }

  connectedCallback() {
    super.connectedCallback();
    this.#listen(true);
  }
  disconnectedCallback() {
    this.stop();
    this.#listen(false);
  }
  #listening = false;
  #listen(on) {
    if (on === this.#listening) return;
    this.#listening = on;
    const way = on ? 'addEventListener' : 'removeEventListener';
    window[way]('blur', this.#stopAll);
    window[way]('pagehide', this.#stopAll);
    document[way]('visibilitychange', this.#hidden);
  }

  update(name) {
    if (name === 'src' || name === 'channel') {
      this.stop(); // a held move of the old channel stops there first
      this.reload();
    } else {
      if (name === 'disabled') this.stop();
      this.#paint();
    }
  }

  #off() { return this.hasAttribute('disabled') || this.#state !== 'ready'; }
  #src() { return this.getAttribute('src') || '/axis-cgi/com/ptz.cgi'; }

  /** One request to the camera. An answer that begins with "Error:" is a refusal. */
  async #ask(query, src = this.#src()) {
    const text = await getText(`${src}?${query}`);
    const no = readRefusal(text);
    if (no) throw Object.assign(new Error(no), { refused: true });
    return text;
  }

  /** Commands go out one after the other, so a stop never overtakes its move. */
  #send(detail, query, at = { src: this.#src(), channel: this.channel }) {
    const next = this.#queue.then(() => this.#ask(`camera=${at.channel}&${query}`, at.src));
    this.#queue = next.catch(() => undefined);
    fire(this, 'command', detail);
    next.catch((err) => fire(this, 'error', `${err.message}`));
    return next.then(() => undefined);
  }

  /** Asks the camera what this channel offers. */
  async reload() {
    const mine = ++this.#asked;
    this.#info = null;
    this.#set('reading');
    const channel = this.channel;
    try {
      const commands = readCommands(await this.#ask(`camera=${channel}&info=1`));
      const info = { move: commands.has('continuouspantiltmove'), zoom: commands.has('rzoom'), home: commands.has('move'), presets: [] };
      if (commands.has('gotoserverpresetname')) {
        // The presets are an extra: a camera that does not list them still moves.
        try { info.presets = readPresets(await this.#ask(`camera=${channel}&query=presetposcam`)); } catch { /* without presets */ }
      }
      if (mine !== this.#asked) return;
      this.#info = info;
      this.#set(info.move || info.zoom || info.home || info.presets.length ? 'ready' : 'none');
      fire(this, 'ready', info);
    } catch (err) {
      if (mine !== this.#asked) return;
      // A camera that says it has PTZ and refuses it has none here: a state, not a failure.
      if (err.refused || err.status === 404) {
        this.#set('none');
        fire(this, 'ready', null);
      } else {
        this.#set('error');
        fire(this, 'error', err.message);
      }
    }
  }

  #set(state) {
    this.#state = state;
    this.dataset.state = state;
    this.#paint();
  }

  #start(dir) {
    if (this.#held || this.#off() || !this.#info?.move) return;
    this.#held = dir;
    this.#heldAt = { src: this.#src(), channel: this.channel };
    this.querySelector('ak-menu')?.close?.();
    const [x, y] = DIRS[dir];
    const s = this.speed;
    this.#mark();
    this.#send({ action: 'move', pan: x * s, tilt: y * s }, `continuouspantiltmove=${x * s},${y * s}&timeout=${TIMEOUT}`, this.#heldAt).catch(() => {});
  }

  /** Moves until `stop()`, at most 15 seconds. Each is -100 to 100. */
  move(pan, tilt) {
    const lim = (n) => Math.max(-100, Math.min(100, Math.round(Number(n) || 0)));
    this.#heldAt = { src: this.#src(), channel: this.channel };
    this.#held = this.#held || 'code';
    return this.#send({ action: 'move', pan: lim(pan), tilt: lim(tilt) }, `continuouspantiltmove=${lim(pan)},${lim(tilt)}&timeout=${TIMEOUT}`, this.#heldAt);
  }

  /** Stops a move. Always sent after one, whatever ended the hold. Does nothing when nothing moves. */
  stop() {
    if (!this.#held) return Promise.resolve();
    this.#held = null;
    const at = this.#heldAt;
    this.#heldAt = null;
    this.#mark();
    return this.#send({ action: 'stop' }, 'continuouspantiltmove=0,0', at).catch(() => {});
  }

  /** One step nearer (1) or wider (-1). */
  zoom(sign) { return this.#send({ action: 'zoom', zoom: sign < 0 ? -ZOOM : ZOOM }, `rzoom=${sign < 0 ? -ZOOM : ZOOM}`); }
  /** Goes to the home position. */
  home() { return this.#send({ action: 'home' }, 'move=home'); }
  /** Goes to a preset by its name. */
  preset(name) { return this.#send({ action: 'preset', preset: String(name) }, `gotoserverpresetname=${encodeURIComponent(String(name))}`); }

  #keydown(e) {
    if (this.#off() || e.target.closest('ak-menu')) return;
    const dir = KEYS[e.key];
    const zoom = e.key === '+' || e.key === '=' ? 1 : e.key === '-' || e.key === '_' ? -1 : 0;
    if (!dir && !zoom && e.key !== 'Home') return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return; // a held key is one move, not a stream of them
    if (dir) this.#start(dir);
    else if (zoom && this.#info.zoom) this.zoom(zoom).catch(() => {});
    else if (e.key === 'Home' && this.#info.home) this.home().catch(() => {});
  }

  #mark() {
    for (const b of this.querySelectorAll('[data-dir]')) {
      const on = b.dataset.dir === this.#held;
      b.setAttribute('aria-pressed', String(on));
    }
    this.toggleAttribute('data-moving', !!this.#held);
  }

  #paint() {
    this.setAttribute('aria-label', this.getAttribute('label') || 'Pan, tilt and zoom');
    const i = this.#info;
    if (this.#state !== 'ready' || !i) {
      this.replaceChildren();
      return;
    }
    const off = this.hasAttribute('disabled') ? ' disabled' : '';
    const pad = i.move || i.home ? `<div class="ak-pad">${
      i.move ? Object.keys(DIRS).map((d) => `<button class="ak-dir" type="button" data-dir="${d}" aria-label="${NAMES[d]}" aria-pressed="false"${off}>${icon('down')}</button>`).join('') : ''}${
      i.home ? `<button class="ak-mid" type="button" data-do="home" aria-label="Home position" data-tip="Home position"${off}>${icon('home')}</button>` : ''}</div>` : '';
    const side = i.zoom || i.presets.length ? `<div class="ak-pside">${
      i.zoom ? `<button type="button" data-do="in" aria-label="Zoom in" data-tip="Zoom in"${off}>${icon('plus')}</button><button type="button" data-do="out" aria-label="Zoom out" data-tip="Zoom out"${off}>${icon('minus')}</button>` : ''}${
      i.presets.length ? `<ak-menu class="small" icon="pin" label="Presets"${off}></ak-menu>` : ''}</div>` : '';
    this.innerHTML = pad + side;
    const menu = this.querySelector('ak-menu');
    if (menu) menu.options = i.presets.map((p) => ({ value: p, label: p }));
    this.#mark();
  }

  /** The video channel, from 1. */
  get channel() {
    const n = Math.floor(Number(this.getAttribute('channel')));
    return n >= 1 ? n : 1;
  }
  set channel(n) { this.setAttribute('channel', String(n)); }
  /** The speed of the pad, 1 to 100. */
  get speed() {
    const n = Math.round(Number(this.getAttribute('speed')));
    return n >= 1 && n <= 100 ? n : 50;
  }
  set speed(n) { this.setAttribute('speed', String(n)); }
  /** What the channel offers, or null: `{ move, zoom, home, presets }`. */
  get info() { return this.#info ? { ...this.#info, presets: [...this.#info.presets] } : null; }
  /** "reading", "ready", "none" (this channel has no PTZ) or "error". */
  get state() { return this.#state; }
  /** Whether a move is held. */
  get moving() { return !!this.#held; }

  static describe = {
    ...plain,
    kind: 'component',
    level: 'operator',
    tag: 'ak-ptz',
    purpose: 'Pan, tilt and zoom of a camera: a pad that moves while it is held, zoom, the home position and the presets. It shows only what the camera offers and nothing at all on a camera without PTZ.',
    routes: [
      { method: 'GET', path: '/axis-cgi/com/ptz.cgi?camera=<n>&info=1', answer: 'The camera\'s own: the commands this channel knows, as text. "Error: PTZ disabled" means no PTZ here.' },
      { method: 'GET', path: '/axis-cgi/com/ptz.cgi?camera=<n>&query=presetposcam', answer: 'The presets, one line "presetposno<i>=<name>" each.' },
      { method: 'GET', path: '/axis-cgi/com/ptz.cgi?camera=<n>&continuouspantiltmove=<x>,<y>&timeout=15', answer: 'Starts a move (x, y from -100 to 100); 0,0 stops it. Also rzoom=<steps>, move=home, gotoserverpresetname=<name>.' },
    ],
    attributes: [
      { name: 'src', type: 'string', default: '/axis-cgi/com/ptz.cgi', description: 'The address the commands go to. The default is the camera the page comes from.' },
      { name: 'channel', type: 'number', default: '1', description: 'The video channel, from 1. On a fixed camera with digital PTZ the view areas are the channels that move.' },
      { name: 'speed', type: 'number', default: '50', description: 'The speed of the pad, 1 to 100.' },
      { name: 'over', type: 'boolean', description: 'It lies over a picture: at the bottom left of what holds it, on a dark plate, quiet until it is used. For the "overlay" slot of <ak-live>. Without it, it has the colours of the page.' },
      { name: 'disabled', type: 'boolean', description: 'Nothing can be pressed. A held move stops.' },
      { name: 'label', type: 'string', default: 'Pan, tilt and zoom', description: 'The accessible name of the group.' },
    ],
    properties: [
      { name: 'info', type: '{ move, zoom, home, presets: string[] } | null', description: 'Read only: what the channel offers.' },
      { name: 'state', type: '"reading" | "ready" | "none" | "error"', description: 'Read only. "none": this channel has no PTZ. It is also the attribute data-state.' },
      { name: 'moving', type: 'boolean', description: 'Read only: a move is held.' },
      { name: 'channel', type: 'number', description: 'The video channel.' },
      { name: 'speed', type: 'number', description: 'The speed of the pad.' },
    ],
    methods: [
      { name: 'move(pan, tilt)', returns: 'Promise<void>', description: 'Moves until stop(), at most 15 seconds. Each from -100 to 100.' },
      { name: 'stop()', returns: 'Promise<void>', description: 'Stops a move.' },
      { name: 'zoom(sign)', returns: 'Promise<void>', description: 'One step nearer (1) or wider (-1).' },
      { name: 'home()', returns: 'Promise<void>', description: 'Goes to the home position.' },
      { name: 'preset(name)', returns: 'Promise<void>', description: 'Goes to a preset.' },
      { name: 'reload()', returns: 'Promise<void>', description: 'Asks the camera again what the channel offers.' },
    ],
    events: [
      { name: 'ready', detail: '{ move, zoom, home, presets } | null', description: 'The camera said what the channel offers. null: no PTZ here.' },
      { name: 'command', detail: '{ action, pan?, tilt?, zoom?, preset? }', description: 'A command went to the camera: "move", "stop", "zoom", "home" or "preset".' },
      { name: 'error', detail: 'string', description: 'The camera did not answer or refused a command. The detail is a sentence for the user.' },
    ],
    states: ['reading (nothing shown)', 'everything offered', 'moving', 'zoom only', 'without presets', 'no PTZ (nothing shown)', 'the camera does not answer (nothing shown)', 'disabled', 'over a picture'],
    keyboard: 'Tab reaches each button. With the focus inside: the arrow keys move while they are held, + and - zoom, Home goes to the home position. The presets open like any menu.',
    example: '<ak-live><ak-ptz slot="overlay" over></ak-ptz></ak-live>',
  };
}

define('ak-ptz', Ptz);
