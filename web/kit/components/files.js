// <ak-files>: the files a user brings to the app: clips, pictures, lists. They are listed with
// size and time, added with a button or by dropping them on the list, sent in pieces with a
// progress bar, and can be renamed, removed and fetched again.
import { Light, define, esc, fire } from '../core/dom.js';
import { get, send, getAllowed } from '../core/http.js';
import { icon } from '../core/icons.js';

/** A number of bytes as a person reads it. */
export function bytes(n) {
  if (!(n >= 0)) return '';
  if (n < 1000) return `${n} B`;
  const units = ['kB', 'MB', 'GB', 'TB'];
  let u = -1;
  do { n /= 1024; u += 1; } while (n >= 1000 && u < units.length - 1);
  return `${n >= 100 ? Math.round(n) : n.toFixed(1)} ${units[u]}`;
}

const when = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }) : '');

export class Files extends Light {
  static observedAttributes = ['src', 'readonly', 'label'];
  #token = 0;
  #low = '';
  #files = [];
  #used = 0;
  #limits = null;
  #sending = []; // { id, file, done, error, stop }
  #ids = 0;
  #failed = '';
  #away = false;
  #again = 0;
  #free = null;
  #read = false;
  #renaming = null;
  #drags = 0;

  make() {
    this.classList.add('group');
    this.addEventListener('click', (e) => this.#press(e));
    // A new name is taken with Enter and given up with Escape. The field's own event stays inside.
    this.addEventListener('change', (e) => {
      // Only these two: the browser's own event of the input inside the field goes on to it.
      const picked = e.target.matches?.('input[type=file]');
      if (!picked && !e.target.matches?.('ak-field')) return;
      e.stopPropagation();
      if (picked) { this.upload(e.target.files); e.target.value = ''; }
      else this.#rename(e.target.dataset.name, e.detail);
    }, true);
    this.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && this.#renaming) { e.stopPropagation(); this.#renaming = null; this.#paint(); }
    });
    for (const name of ['dragenter', 'dragover', 'dragleave', 'drop']) this.addEventListener(name, (e) => this.#drag(e));
    this.reload();
  }

  update(name) {
    if (name === 'src') { this.#read = false; return this.reload(); }
    return this.#paint();
  }

  /** The finished files: [{ name, size, time }], time in seconds since 1970. */
  get files() { return this.#files.map((f) => ({ ...f })); }
  /** What the folder may hold, as the app said: { file, total, count, piece, endings }. */
  get limits() { return this.#limits ? { ...this.#limits } : null; }
  /** The bytes that can still be written, when the app says so (a folder on the SD card), otherwise null. */
  get free() { return this.#free; }

  /** The address in use: src, or the same of a lower level when this user may only read. */
  #src() { return this.#low || (this.getAttribute('src') || 'api/admin/files').split('?')[0]; }
  #of(name) { return `${this.#src()}/${encodeURIComponent(name)}`; }
  #off() { return this.hasAttribute('readonly') || !!this.#low; }

  /** Reads the list again. */
  async reload() {
    const mine = ++this.#token;
    this.setAttribute('aria-busy', 'true');
    if (!this.#read) this.#paint();
    try {
      const { doc, path, lowered } = await getAllowed((this.getAttribute('src') || 'api/admin/files').split('?')[0]);
      if (mine !== this.#token) return;
      this.#low = lowered ? path : '';
      this.#take(doc);
      this.#failed = '';
      this.#read = true;
      fire(this, 'loaded', this.files);
    } catch (err) {
      if (mine !== this.#token) return;
      this.#failed = err.message;
      // 503: the folder is on a storage that is not there right now (no SD card). It is looked
      // for again while the element is on the page.
      this.#away = err.status === 503;
      this.#read = this.#read && !this.#away;
      clearTimeout(this.#again);
      if (this.#away && this.isConnected) this.#again = setTimeout(() => this.reload(), 5000);
      fire(this, 'error', err.message);
    }
    this.removeAttribute('aria-busy');
    this.#paint();
  }

  #take(doc) {
    this.#files = Array.isArray(doc?.files) ? doc.files : [];
    this.#used = Number(doc?.used) || this.#files.reduce((a, f) => a + f.size, 0);
    this.#limits = doc?.limits || this.#limits;
    this.#free = typeof doc?.free === 'number' ? doc.free : null;
  }

  /** After a change by the user: read what is there now, and tell. */
  async #changed() {
    try { this.#take(await get(this.#src())); } catch { /* the next reading will show it */ }
    this.#paint();
    fire(this, 'change', this.files);
  }

  /** Sends files, as from a file input or a drop. Each is checked against the limits first. */
  upload(list) {
    if (this.#off()) return;
    for (const file of [...(list || [])]) {
      const item = { id: ++this.#ids, file, done: 0, error: '', stop: new AbortController() };
      const l = this.#limits;
      const ending = file.name.includes('.') ? file.name.split('.').pop().toLowerCase() : '';
      if (l?.endings?.length && !l.endings.includes(ending)) item.error = `Only files ending in ${l.endings.join(', ')} are taken`;
      else if (l && file.size > l.file) item.error = `A file may be ${bytes(l.file)} at most; this one has ${bytes(file.size)}`;
      else if (this.#free !== null && file.size > this.#free + (this.#files.find((f) => f.name === file.name)?.size || 0)) item.error = `This file has ${bytes(file.size)}, and ${bytes(this.#free)} are free`;
      this.#sending.push(item);
      if (!item.error) this.#send(item);
      else fire(this, 'error', item.error);
    }
    this.#paint();
  }

  async #send(item) {
    const piece = this.#limits?.piece || 1024 * 1024;
    const { file } = item;
    try {
      // An empty file is one piece of nothing.
      do {
        const part = file.slice(item.done, item.done + piece);
        const said = await send('PUT', `${this.#of(file.name)}?at=${item.done}&size=${file.size}`, part, { signal: item.stop.signal });
        item.done = Number(said?.have ?? item.done + part.size);
        this.#paintItem(item);
      } while (item.done < file.size);
      this.#sending = this.#sending.filter((x) => x !== item);
      await this.#changed();
    } catch (err) {
      if (err.name === 'AbortError') { this.#sending = this.#sending.filter((x) => x !== item); return this.#paint(); }
      item.error = err.message;
      this.#paint();
      fire(this, 'error', err.message);
    }
    return undefined;
  }

  async #rename(name, to) {
    to = String(to || '').trim();
    this.#renaming = null;
    if (!to || to === name) return this.#paint();
    try {
      await send('POST', `${this.#of(name)}?to=${encodeURIComponent(to)}`);
      await this.#changed();
      this.querySelector(`[data-name="${CSS.escape(to)}"] [data-do="rename"]`)?.focus();
    } catch (err) {
      this.#say(name, err.message);
    }
    return undefined;
  }

  async #remove(name) {
    try {
      await send('DELETE', this.#of(name));
      await this.#changed();
    } catch (err) {
      this.#say(name, err.message);
    }
  }

  /** A sentence under one file, where the hint was. */
  #say(name, sentence) {
    this.#paint();
    const sub = this.querySelector(`.row[data-name="${CSS.escape(name)}"] .sub`);
    if (sub) { sub.textContent = sentence; sub.classList.add('ak-bad'); sub.setAttribute('role', 'alert'); }
    fire(this, 'error', sentence);
  }

  #press(e) {
    const b = e.target.closest('[data-do]');
    if (!b || !this.contains(b)) return;
    const act = b.dataset.do;
    const name = b.closest('[data-name]')?.dataset.name;
    if (act === 'add') this.querySelector('input[type=file]').click();
    else if (act === 'again') this.reload();
    else if (act === 'remove') this.#remove(name);
    else if (act === 'rename') {
      this.#renaming = name;
      this.#paint();
      const input = this.querySelector('ak-field input');
      input?.focus();
      // The name without its ending is marked, since that is what is mostly changed.
      const dot = name.lastIndexOf('.');
      input?.setSelectionRange(0, dot > 0 ? dot : name.length);
    } else if (act === 'stop' || act === 'dismiss') {
      const item = this.#sending.find((x) => String(x.id) === b.closest('[data-id]').dataset.id);
      if (!item) return;
      if (act === 'stop') item.stop.abort();
      else { this.#sending = this.#sending.filter((x) => x !== item); this.#paint(); }
    }
  }

  #drag(e) {
    if (this.#off() || !this.#read || !e.dataTransfer?.types?.includes('Files')) return;
    e.preventDefault();
    if (e.type === 'dragenter') this.#drags += 1;
    else if (e.type === 'dragleave') this.#drags -= 1;
    else if (e.type === 'drop') { this.#drags = 0; this.upload(e.dataTransfer.files); }
    this.toggleAttribute('data-drop', this.#drags > 0);
  }

  #paintItem(item) {
    const row = this.querySelector(`.row[data-id="${item.id}"]`);
    if (!row) return this.#paint();
    row.querySelector('ak-progress')?.setAttribute('value', String(item.done));
    row.querySelector('.sub').textContent = `${bytes(item.done)} of ${bytes(item.file.size)}`;
    return undefined;
  }

  #paint() {
    if (this.#failed && !this.#read) {
      this.innerHTML = `<div class="row" role="alert"><span class="grow">${esc(this.#failed)}<span class="sub">${this.#away ? 'Looked for again every few seconds' : 'The files could not be listed'}</span></span><button class="pill small" type="button" data-do="again">Try again</button></div>`;
      return;
    }
    if (!this.#read) {
      this.innerHTML = '<div class="row"><span class="grow sec">Reading</span><ak-spinner></ak-spinner></div>';
      return;
    }
    const off = this.#off();
    const l = this.#limits;
    const n = this.#files.length;
    const head = `<div class="row ak-fhead"><span class="grow">${n} file${n === 1 ? '' : 's'}<span class="sub">${esc(bytes(this.#used))}${this.#free !== null ? `, ${esc(bytes(this.#free))} free` : l ? ` of ${esc(bytes(l.total))}` : ''}${!off && l?.endings?.length ? `. Taken: ${esc(l.endings.join(', '))}` : ''}</span></span>${
      l ? `<ak-progress value="${this.#used}" max="${this.#free !== null ? Math.min(l.total, this.#used + this.#free) || 1 : l.total}" label="Space used"></ak-progress>` : ''}${
      off ? '' : `<input type="file" multiple hidden${l?.endings?.length ? ` accept="${esc(l.endings.map((x) => '.' + x).join(','))}"` : ''}><button class="pill small" type="button" data-do="add">${icon('plus')}Add files</button>`}</div>`;
    const sending = this.#sending.map((s) => s.error
      ? `<div class="row" data-id="${s.id}"><span class="grow">${esc(s.file.name)}<span class="sub ak-bad" role="alert">${esc(s.error)}</span></span><button class="pill small" type="button" data-do="dismiss">Dismiss</button></div>`
      : `<div class="row" data-id="${s.id}"><span class="grow">${esc(s.file.name)}<span class="sub">${esc(bytes(s.done))} of ${esc(bytes(s.file.size))}</span></span><ak-progress value="${s.done}" max="${s.file.size || 1}" label="Sending ${esc(s.file.name)}"></ak-progress><button class="pill small" type="button" data-do="stop">Cancel</button></div>`).join('');
    const rows = this.#files.map((f) => {
      const name = esc(f.name);
      if (this.#renaming === f.name) return `<div class="row" data-name="${name}"><ak-field class="grow" data-name="${name}" value="${name}" label="New name for ${name}" maxlength="80"></ak-field><span class="sub ak-fkeys">Enter keeps it, Escape gives up</span></div>`;
      return `<div class="row" data-name="${name}"><span class="grow"><span class="ak-fname">${name}</span><span class="sub">${esc(bytes(f.size))}${f.time ? ` · ${esc(when(f.time))}` : ''}</span></span><span class="pocket"><a class="pill small icon" href="${esc(this.#of(f.name))}" download="${name}" aria-label="Download ${name}" data-tip="Download">${icon('download')}</a>${
        off ? '' : `<button class="pill small" type="button" data-do="rename" aria-label="Rename ${name}">Rename</button><button class="pill small icon" type="button" data-do="remove" data-confirm="Remove?" aria-label="Remove ${name}" data-tip="Remove">${icon('trash')}</button>`}</span></div>`;
    }).join('');
    const empty = !n && !this.#sending.length ? `<div class="row ak-fnone"><span class="grow sec">${off ? 'No files' : 'No files yet. Add some, or drop them here.'}</span></div>` : '';
    this.innerHTML = head + sending + rows + empty;
  }

  static describe = {
    tag: 'ak-files',
    purpose: 'The files a user brings to the app (clips, pictures, lists): listed with size and time, added with a button or by dropping them on the list, sent in pieces with progress, renamed, removed and fetched again. The app sets the limits.',
    level: 'admin',
    crate: 'acapkit-data',
    routes: [
      { method: 'GET', path: 'api/admin/files', answer: '{ "files": [ { "name", "size", "time" } ], "used": bytes, "limits": { "file", "total", "count", "piece", "endings": [] } }. Added by acapkit_data::file_routes.' },
      { method: 'GET', path: 'api/admin/files/<name>', answer: 'The file, as a download.' },
      { method: 'PUT', path: 'api/admin/files/<name>?at=<bytes>&size=<bytes>', answer: 'Body: one piece of the file, limits.piece bytes at most, starting at `at`. Answers { "have": bytes }. The file is listed once its last piece came. 413 with a sentence when a limit is reached.' },
      { method: 'POST', path: 'api/admin/files/<name>?to=<new name>', answer: 'Renames. 409 when the new name is taken.' },
      { method: 'DELETE', path: 'api/admin/files/<name>', answer: 'Removes the file.' },
    ],
    attributes: [
      { name: 'src', type: 'string', default: 'api/admin/files', description: 'Where the files are listed and changed. From a page in ui/ it is "../api/admin/files". A folder on the SD card has its own address; while there is no card it shows the app\'s sentence and looks again every few seconds.' },
      { name: 'readonly', type: 'boolean', description: 'Lists and lets download only. Not needed for a user of a lower level: when the user may not read src ("../api/admin/files"), the list is read from the same address of a lower level ("../api/op/files", then "../api/view/files") and nothing can be changed.' },
      { name: 'label', type: 'string', description: 'Not shown; kept for the page\'s own use.' },
    ],
    properties: [
      { name: 'files', type: '{ name, size, time }[]', readonly: true, description: 'The finished files; time in seconds since 1970.' },
      { name: 'limits', type: '{ file, total, count, piece, endings } | null', readonly: true, description: 'What the folder may hold, as the app said.' },
    ],
    methods: [
      { name: 'reload()', returns: 'Promise<void>', description: 'Reads the list again.' },
      { name: 'upload(files)', description: 'Sends files, as from a file input or a drop. Each is checked against the limits before anything is sent.' },
    ],
    events: [
      { name: 'loaded', detail: 'files', description: 'The list was read.' },
      { name: 'change', detail: 'files', description: 'The user added, renamed or removed a file, and the app has done it.' },
      { name: 'error', detail: 'string', description: 'Something failed or was refused. The detail is a sentence for the user; the list shows it too.' },
    ],
    slots: [],
    parts: [],
    states: ['reading', 'files', 'no files yet', 'sending with progress', 'a file refused before sending', 'a file refused by the app', 'renaming', 'dropping files on it', 'read only', 'listing failed'],
    keyboard: 'Tab reaches "Add files" and each file\'s buttons. Remove asks by a second press. While renaming, Enter keeps the name and Escape gives up.',
    example: '<ak-files src="../api/admin/files"></ak-files>',
  };
}

define('ak-files', Files);
