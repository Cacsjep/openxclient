// <ak-log>: what the app wrote to the camera's log, read again every few seconds.
// An app writes with eprintln!; the camera keeps the lines and gives them out per app.
import { Light, define, esc, fire } from '../core/dom.js';
import { getText } from '../core/http.js';

// 2026-12-05T15:33:06.468+01:00 axis-b8a44f000000 [ INFO    ] app[48285]: the message
const LINE = /^(\d{4}-\d\d-\d\dT[\d:.]+\S*)\s+\S+\s+\[\s*(\w+)\s*\]\s+([^\s[:]+)(?:\[(\d+)\])?:\s?(.*)$/;
const KIND = { WARNING: 'warn', WARN: 'warn', NOTICE: 'warn', ERR: 'bad', ERROR: 'bad', CRIT: 'bad', ALERT: 'bad', EMERG: 'bad', DEBUG: 'dim' };

/**
 * The lines of the camera's answer as { time, level, kind, pid, text }. The camera's host name is
 * left out on purpose: it holds the serial number. A line without the usual start belongs to the
 * line before it (a message of several lines).
 */
export function logLines(text) {
  const out = [];
  for (const raw of String(text || '').split(/\r?\n/)) {
    if (!raw.trim() || raw.startsWith('-----')) continue;
    const m = LINE.exec(raw);
    if (m) out.push({ time: m[1], level: m[2].toUpperCase(), kind: KIND[m[2].toUpperCase()] || '', pid: m[4] || '', text: m[5] });
    else if (out.length) out[out.length - 1].text += '\n' + raw;
    else out.push({ time: '', level: '', kind: '', pid: '', text: raw });
  }
  return out;
}

const clock = (iso) => (/T(\d\d:\d\d:\d\d)/.exec(iso) || [])[1] || '';
const day = (iso) => iso.slice(0, 10);

export class Log extends Light {
  static observedAttributes = ['app', 'src', 'every', 'max', 'paused', 'label'];
  #rows = null;
  #note = null;
  #lines = [];
  #timer = null;
  #token = 0;
  #find = '';
  #only = 'all';
  #failed = '';
  #read = false;

  make() {
    this.innerHTML = `<div class="ak-lh" density="compact"><span class="badge"></span><span class="grow"></span>
        <ak-field type="search" placeholder="Find" label="Find in the log"></ak-field>
        <ak-seg value="all" label="Which lines"><option value="all">All</option><option value="warn">Warnings</option><option value="bad">Errors</option></ak-seg>
        <button class="pill tiny" type="button" data-do="pause" aria-pressed="false">Pause</button>
        <button class="pill tiny" type="button" data-do="copy">Copy</button></div>
      <div class="ak-lr" role="log" tabindex="0"></div>`;
    this.#rows = this.querySelector('.ak-lr');
    this.#note = this.querySelector('.badge');
    this.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-do]');
      if (!b) return;
      if (b.dataset.do === 'pause') this.toggleAttribute('paused');
      else if (b.dataset.do === 'again') this.reload();
      else this.#copy(b);
    });
    this.querySelector('ak-field').addEventListener('input', (e) => { this.#find = e.currentTarget.value.toLowerCase(); this.#paint(); });
    this.querySelector('ak-seg').addEventListener('change', (e) => { e.stopPropagation(); this.#only = e.detail; this.#paint(); });
    this.querySelector('ak-field').addEventListener('change', (e) => e.stopPropagation());
    this.#onShow = () => this.#plan();
    document.addEventListener('visibilitychange', this.#onShow);
    this.reload();
  }

  #onShow = null;

  disconnectedCallback() {
    clearTimeout(this.#timer);
    this.#token++;
    if (this.#onShow) document.removeEventListener('visibilitychange', this.#onShow);
  }

  update(name) {
    if (name === 'app' || name === 'src') { this.#lines = []; this.#read = false; return this.reload(); }
    if (name === 'paused' || name === 'every') this.#plan();
    return this.#paint();
  }

  /** The lines as they were read: [{ time, level, kind, pid, text }], oldest first. */
  get lines() { return this.#lines.map((l) => ({ ...l })); }

  #src() {
    const app = this.getAttribute('app');
    return this.getAttribute('src') || (app ? `/axis-cgi/admin/systemlog.cgi?appname=${encodeURIComponent(app)}` : '');
  }

  /** Reads the log again now. */
  async reload() {
    clearTimeout(this.#timer);
    const src = this.#src();
    if (!src) { this.#failed = ''; return this.#paint(); }
    const mine = ++this.#token;
    this.setAttribute('aria-busy', 'true');
    try {
      const text = await getText(src);
      if (mine !== this.#token) return undefined;
      const max = Math.max(10, Number(this.getAttribute('max')) || 500);
      this.#lines = logLines(text).slice(-max);
      this.#failed = '';
      this.#read = true;
      fire(this, 'loaded', this.lines);
    } catch (err) {
      if (mine !== this.#token) return undefined;
      this.#failed = err.status === 401 || err.status === 403 ? 'Only an administrator may read the log' : err.message;
      fire(this, 'error', this.#failed);
    }
    this.removeAttribute('aria-busy');
    this.#paint();
    return this.#plan();
  }

  /** The next reading, unless paused, switched off, or nobody looks. */
  #plan() {
    clearTimeout(this.#timer);
    const every = this.hasAttribute('every') ? Number(this.getAttribute('every')) : 10;
    if (this.hasAttribute('paused') || !(every > 0) || document.hidden || !this.isConnected) return;
    // Not faster than every six seconds: AXIS OS blocks a client that asks the same address too often.
    this.#timer = setTimeout(() => this.reload(), Math.max(6, every) * 1000);
  }

  #shown() {
    return this.#lines.filter((l) => (this.#only === 'all' || l.kind === 'bad' || (this.#only === 'warn' && l.kind === 'warn')) && (!this.#find || l.text.toLowerCase().includes(this.#find)));
  }

  #paint() {
    const paused = this.hasAttribute('paused');
    const pause = this.querySelector('[data-do="pause"]');
    pause.setAttribute('aria-pressed', String(paused));
    pause.textContent = paused ? 'Resume' : 'Pause';
    this.#rows.setAttribute('aria-label', this.getAttribute('label') || 'The app\'s log');
    const shown = this.#shown();
    this.#note.className = 'badge' + (this.#failed ? ' warn' : paused ? '' : ' on');
    this.#note.textContent = this.#failed ? 'Not read' : !this.#src() ? 'No app named' : !this.#read ? 'Reading' : `${shown.length} of ${this.#lines.length} lines`;
    if (shown.length === this.#lines.length && this.#read && !this.#failed) this.#note.textContent = `${shown.length} line${shown.length === 1 ? '' : 's'}`;
    if (this.#failed && !this.#lines.length) {
      this.#rows.removeAttribute('data-empty');
      this.#rows.innerHTML = `<div class="ak-lfail" role="alert"><span>${esc(this.#failed)}</span><button class="pill small" type="button" data-do="again">Try again</button></div>`;
      return;
    }
    // Someone who scrolled up to read stays there; at the end the newest line stays in view.
    const atEnd = this.#rows.scrollHeight - this.#rows.scrollTop - this.#rows.clientHeight < 24;
    if (!shown.length) this.#rows.setAttribute('data-empty', !this.#src() ? 'Name the app with the attribute "app"' : !this.#read ? 'Reading the log' : this.#lines.length ? 'No line fits' : 'The app wrote nothing yet');
    else this.#rows.removeAttribute('data-empty');
    let last = '';
    this.#rows.innerHTML = shown.map((l) => {
      const head = l.time && day(l.time) !== last ? `<div class="ak-lday">${esc((last = day(l.time)))}</div>` : '';
      return `${head}<div class="ak-le ak-ll ${l.kind}"><time>${esc(clock(l.time))}</time>${l.kind === 'warn' || l.kind === 'bad' ? `<b>${esc(l.level)}</b>` : ''}<span>${esc(l.text)}</span></div>`;
    }).join('');
    if (atEnd) this.#rows.scrollTop = this.#rows.scrollHeight;
  }

  async #copy(button) {
    const text = this.#shown().map((l) => `${l.time} ${l.level} ${l.text}`).join('\n');
    let said = 'Copied';
    try { await navigator.clipboard.writeText(text); } catch { said = 'Not copied'; }
    button.textContent = said;
    setTimeout(() => { button.textContent = 'Copy'; }, 1500);
  }

  static describe = {
    tag: 'ak-log',
    purpose: 'What the app wrote to the camera\'s log (with eprintln!), read again every few seconds. With a search, a choice of warnings or errors, pause and copy. The camera\'s host name is not shown.',
    level: 'admin',
    crate: 'none',
    routes: [{ method: 'GET', path: '/axis-cgi/admin/systemlog.cgi?appname=<app>', answer: 'The camera\'s own: the log lines of one app as text. Only an administrator may read it. It takes no other query.' }],
    attributes: [
      { name: 'app', type: 'string', description: 'The app\'s name on the camera (appName of the manifest).' },
      { name: 'src', type: 'string', description: 'Another address to read the text from, instead of the camera\'s log of `app`.' },
      { name: 'every', type: 'number', default: '10', description: 'Seconds between two readings; 0 reads once. Never faster than every 6 seconds.' },
      { name: 'max', type: 'number', default: '500', description: 'The most lines kept, the newest.' },
      { name: 'paused', type: 'boolean', description: 'Does not read again by itself.' },
      { name: 'label', type: 'string', default: 'The app\'s log', description: 'The accessible name of the list.' },
    ],
    properties: [{ name: 'lines', type: '{ time, level, kind, pid, text }[]', readonly: true, description: 'The lines as they were read, oldest first.' }],
    methods: [{ name: 'reload()', returns: 'Promise<void>', description: 'Reads the log again now.' }],
    events: [
      { name: 'loaded', detail: 'lines', description: 'The log was read.' },
      { name: 'error', detail: 'string', description: 'The log could not be read. The detail is a sentence for the user.' },
    ],
    slots: [],
    parts: [],
    states: ['reading', 'lines with warnings and errors', 'filtered', 'nothing written yet', 'not allowed', 'the camera does not answer', 'paused'],
    keyboard: 'Tab reaches the search, the choice, the buttons and the list; the list scrolls with the arrow keys.',
    example: '<ak-log app="myapp"></ak-log>',
  };
}

define('ak-log', Log);
