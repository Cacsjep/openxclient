// <ak-status>: which device this is, which version of the app runs, and what is missing and why.
// <ak-event-log>: the occurrences of one event as they happen.
// Both are built from the design's rows, so they sit in a page like any other group.
import { Light, define, esc, fire, plain } from '../core/dom.js';
import { get, send, watch } from '../core/http.js';

export class Status extends Light {
  static observedAttributes = ['src', 'device'];
  #token = 0;

  make() {
    this.classList.add('group');
    this.reload();
  }

  update() { this.reload(); }

  /** Reads everything again. */
  async reload() {
    const mine = ++this.#token;
    this.setAttribute('aria-busy', 'true');
    if (!this.children.length) this.innerHTML = `<div class="row"><span class="grow sec">Reading</span><ak-spinner></ak-spinner></div>`;
    const device = this.getAttribute('device') ?? '/axis-cgi/basicdeviceinfo.cgi';
    const [info, dev] = await Promise.allSettled([
      get(this.getAttribute('src') || 'api/view/info'),
      device ? send('POST', device, { apiVersion: '1.0', method: 'getAllUnrestrictedProperties' }) : Promise.reject(new Error('')),
    ]);
    if (mine !== this.#token) return;
    this.removeAttribute('aria-busy');
    const rows = [];
    const row = (name, value, sub = '') => rows.push(`<div class="row"><span class="grow">${esc(name)}${sub ? `<span class="sub">${esc(sub)}</span>` : ''}</span>${value}</div>`);
    const val = (text) => `<span class="val">${esc(text)}</span>`;
    const p = dev.status === 'fulfilled' ? dev.value?.data?.propertyList : null;
    if (p) {
      row('Device', val(p.ProdFullName || p.ProdShortName || p.ProdNbr || 'Unknown'));
      if (p.Version) row('AXIS OS', val(p.Version));
      if (p.SerialNumber) row('Serial number', val(p.SerialNumber));
    }
    if (info.status === 'fulfilled') {
      const i = info.value;
      row(i.name || 'App', val(i.version || ''), 'Version of the app');
      for (const m of i.missing || []) row(m.what, '<span class="badge warn">Missing</span>', m.why);
      if (!(i.missing || []).length) row('Everything the app needs', '<span class="badge on">Present</span>');
      fire(this, 'loaded', { info: i, device: p });
    } else {
      rows.push(`<div class="row" role="alert"><span class="grow">${esc(info.reason.message)}<span class="sub">The app did not say its state</span></span><button class="pill small" type="button">Try again</button></div>`);
      fire(this, 'error', info.reason.message);
    }
    this.innerHTML = rows.join('');
    this.querySelector('button')?.addEventListener('click', () => this.reload());
  }

  static describe = {
    ...plain,
    tag: 'ak-status',
    purpose: 'Which device this is, which version of the app runs, and what the app misses on this device with the reason. For an "About" section.',
    crate: 'acapkit-http',
    routes: [
      { method: 'GET', path: 'api/view/info', answer: '{ "name": string, "version": string, "missing": [ { "what": string, "why": string } ] }. Every app built with App::info answers it.' },
      { method: 'POST', path: '/axis-cgi/basicdeviceinfo.cgi', answer: 'The camera\'s own: model, AXIS OS version, serial number. Asked for the properties everyone may read.' },
    ],
    attributes: [
      { name: 'src', type: 'string', default: 'api/view/info', description: 'Where the app says its state. From a page in ui/ it is "../api/view/info".' },
      { name: 'device', type: 'string', default: '/axis-cgi/basicdeviceinfo.cgi', description: 'Where the camera says what it is. Empty leaves the device rows out.' },
    ],
    methods: [{ name: 'reload()', returns: 'Promise<void>', description: 'Reads everything again.' }],
    events: [
      { name: 'loaded', detail: '{ info, device }', description: 'It was read.' },
      { name: 'error', detail: 'string', description: 'The app did not answer. The detail is a sentence for the user.' },
    ],
    states: ['reading', 'everything present', 'something missing', 'the app does not answer', 'without device rows'],
    keyboard: 'None of its own. "Try again" is reached with Tab when reading failed.',
    example: '<ak-status src="../api/view/info"></ak-status>',
  };
}

const clock = (ms) => new Date(ms).toLocaleTimeString([], { hour12: false }) + '.' + String(ms % 1000).padStart(3, '0');

export class EventLog extends Light {
  static observedAttributes = ['src', 'topic', 'max', 'paused', 'label'];
  #stop = null;
  #rows = null;
  #note = null;
  #count = 0;
  #filter = {};
  #state = 'idle';

  make() {
    this.innerHTML = `<div class="ak-lh"><span class="badge"></span><span class="grow"></span><button class="pill tiny" type="button" data-do="pause" aria-pressed="false">Pause</button><button class="pill tiny" type="button" data-do="clear">Clear</button></div><div class="ak-lr" role="log" tabindex="0"></div>`;
    this.#rows = this.querySelector('.ak-lr');
    this.#note = this.querySelector('.badge');
    this.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-do]');
      if (!b) return;
      if (b.dataset.do === 'clear') this.clear();
      else this.toggleAttribute('paused');
    });
    this.#start();
  }

  disconnectedCallback() {
    this.#stop?.();
    this.#stop = null;
  }

  update(name) {
    if (name === 'max') return this.#trim();
    if (name === 'label') return this.#paint();
    return this.#start();
  }

  /** The values of keys the event must have to be shown: { key: value }. Set it together with `topic`, for example from a picker's value. */
  get filter() { return this.#filter; }
  set filter(f) {
    this.#filter = f || {};
    if (this.#rows) this.#start();
  }

  /** Takes a picker's value: { topic, filter }. */
  set value(v) {
    this.#filter = {};
    for (const [k, x] of Object.entries(v?.filter || {})) if (x !== null && !k.includes('topic')) this.#filter[k] = x;
    const same = (v?.topic || null) === this.getAttribute('topic');
    if (v?.topic) this.setAttribute('topic', v.topic);
    else this.removeAttribute('topic');
    if (same && this.#rows) this.#start(); // another topic starts it by itself
  }

  /** Takes the shown occurrences away. */
  clear() {
    this.#rows.innerHTML = '';
    this.#count = 0;
    this.#paint();
  }

  #start() {
    this.#stop?.();
    this.#stop = null;
    const topic = this.getAttribute('topic');
    if (!topic) { this.#state = 'idle'; return this.#paint(); }
    if (this.hasAttribute('paused')) { this.#state = 'paused'; return this.#paint(); }
    const query = new URLSearchParams({ topic });
    for (const [k, v] of Object.entries(this.#filter)) query.set(k, String(v));
    const base = (this.getAttribute('src') || 'api/op/events').split('?')[0];
    this.#state = 'connecting';
    this.#paint();
    this.#stop = watch(`${base}/watch?${query}`, (m) => this.#add(m), (state, err) => {
      this.#state = state;
      this.#paint(err?.message);
      if (state === 'error') fire(this, 'error', err?.message || 'The event cannot be watched');
    });
    return undefined;
  }

  #add(m) {
    const row = document.createElement('div');
    row.className = 'ak-le in';
    row.innerHTML = `<time>${esc(clock(m.time))}</time>${Object.entries(m.values).filter(([k]) => !k.includes('topic')).map(([k, v]) => `<span class="ak-lv">${esc(k)} <b class="${typeof v === 'boolean' ? 'flag' : typeof v === 'number' ? 'num' : 'text'}">${esc(String(v))}</b></span>`).join('')}`;
    // The newest is on top; someone who has scrolled down to read is not pulled away.
    this.#rows.prepend(row);
    this.#count++;
    this.#trim();
    this.#paint();
    fire(this, 'event', m);
  }

  #trim() {
    const max = Math.max(1, Number(this.getAttribute('max')) || 100);
    while (this.#rows.children.length > max) this.#rows.lastElementChild.remove();
  }

  #paint(error) {
    const s = this.#state;
    this.#note.className = `badge ${s === 'open' ? 'on' : s === 'waiting' || s === 'error' ? 'warn' : ''}`;
    this.#note.textContent = s === 'idle' ? 'No event chosen' : s === 'paused' ? 'Paused' : s === 'connecting' ? 'Connecting' : s === 'waiting' ? 'Not connected, trying again' : s === 'error' ? error || 'Cannot be watched' : `Watching, ${this.#count} so far`;
    const pause = this.querySelector('[data-do="pause"]');
    pause.setAttribute('aria-pressed', String(this.hasAttribute('paused')));
    pause.disabled = s === 'idle';
    this.querySelector('[data-do="clear"]').disabled = !this.#rows.children.length;
    this.#rows.setAttribute('aria-label', this.getAttribute('label') || 'Events as they happen');
    if (!this.#rows.children.length) this.#rows.dataset.empty = s === 'idle' ? 'Choose an event to see it happen.' : 'Nothing has happened yet.';
    else delete this.#rows.dataset.empty;
  }

  static describe = {
    ...plain,
    tag: 'ak-event-log',
    purpose: 'Shows one of the camera\'s events as it happens: a line per occurrence with the time and the values of its keys. Pair it with <ak-event-picker> to try out a trigger.',
    level: 'operator',
    crate: 'acapkit-event',
    routes: [{ method: 'GET', path: 'api/op/events/watch?topic=<topic>&<key>=<value>', answer: 'server-sent events: "ready" once, then per occurrence { "time": number (ms), "values": { [key: string]: string | number | boolean } }. In Rust: acapkit_event::routes adds it.' }],
    attributes: [
      { name: 'src', type: 'string', default: 'api/op/events', description: 'The address of the event routes; "/watch" is added to it. From a page in ui/ it is "../api/op/events".' },
      { name: 'topic', type: 'string', description: 'The topic of the event to watch. Without it nothing is watched.' },
      { name: 'max', type: 'number', default: '100', description: 'How many occurrences are kept; older ones go.' },
      { name: 'paused', type: 'boolean', description: 'Nothing is watched until it is taken away. The shown lines stay.' },
      { name: 'label', type: 'string', default: 'Events as they happen', description: 'The accessible name of the list.' },
    ],
    properties: [
      { name: 'filter', type: '{ [key]: value }', description: 'Values of keys an occurrence must have to be shown.' },
      { name: 'value', type: '{ topic, filter }', description: 'Write only: takes the value of an <ak-event-picker> as it is.' },
    ],
    methods: [{ name: 'clear()', description: 'Takes the shown lines away.' }],
    events: [
      { name: 'event', detail: '{ time, values }', description: 'The event happened.' },
      { name: 'error', detail: 'string', description: 'The event cannot be watched. The detail is a sentence for the user.' },
    ],
    states: ['no event chosen', 'watching, nothing yet', 'with occurrences', 'paused', 'cannot be watched'],
    keyboard: 'Tab reaches Pause, Clear and the list, which scrolls with the arrow keys.',
    example: '<ak-event-log src="../api/op/events" topic="tns1:Device/tnsaxis:IO/VirtualInput"></ak-event-log>',
  };
}

define('ak-status', Status);
define('ak-event-log', EventLog);
