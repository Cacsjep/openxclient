// <ak-params>: the app's settings as a form. The app says which fields there are (their kind,
// limits and value); the form is built from that and every change is saved at once.
import { Light, define, esc, fire } from '../core/dom.js';
import { get, send, getAllowed } from '../core/http.js';
import { icon } from '../core/icons.js';

/** What an empty secret field says when a secret is kept. */
const SET = 'Kept. Type a new one to replace it';

export class Params extends Light {
  static observedAttributes = ['src', 'readonly'];
  #token = 0;
  #lowered = false;
  #fields = [];
  #values = {};
  #saves = new Map(); // per key: the number of the newest save

  make() {
    // The controls' own "change" stays inside: the form reports its own, once the value is kept.
    // It is caught on the way down, so that no listener on the form sees the control's event.
    this.addEventListener('change', (e) => {
      const row = e.target.closest?.('[data-key]');
      // Only the kit's control in the row: the browser's own event of the input inside goes on to it.
      if (!row || !this.contains(row) || e.target !== row.lastElementChild) return;
      e.stopPropagation();
      const field = this.#fields.find((f) => f.key === row.dataset.key);
      if (field) this.#save(field, row, field.kind === 'flag' ? e.target.checked : e.detail);
    }, true);
    this.addEventListener('click', (e) => {
      if (e.target.closest('button[data-do="again"]')) this.reload();
    });
    this.reload();
  }

  update(name) {
    if (name === 'src') this.reload();
    else this.#paint();
  }

  /** The values as they are kept, by key. */
  get values() { return { ...this.#values }; }

  #src() { return this.getAttribute('src') || 'api/admin/settings'; }
  /** Nothing can be changed: the page says so, or this user may only read (the form was read from a lower level's address). */
  #off() { return this.hasAttribute('readonly') || this.#lowered; }

  /** Reads fields and values again. */
  async reload() {
    const mine = ++this.#token;
    this.setAttribute('aria-busy', 'true');
    if (!this.children.length) this.innerHTML = '<div class="group"><div class="row"><span class="grow sec">Reading</span><ak-spinner></ak-spinner></div></div>';
    try {
      const { doc, lowered } = await getAllowed(this.#src());
      if (mine !== this.#token) return;
      this.#lowered = lowered;
      this.#fields = Array.isArray(doc?.fields) ? doc.fields : [];
      this.#values = doc?.values || {};
      this.#paint();
      fire(this, 'loaded', { fields: this.#fields, values: this.values });
    } catch (err) {
      if (mine !== this.#token) return;
      this.innerHTML = `<div class="group"><div class="row" role="alert"><span class="grow">${esc(err.message)}<span class="sub">The settings could not be read</span></span><button class="pill small" type="button" data-do="again">Try again</button></div></div>`;
      fire(this, 'error', err.message);
    } finally {
      if (mine === this.#token) this.removeAttribute('aria-busy');
    }
  }

  #paint() {
    if (!this.#fields.length) {
      this.innerHTML = '<div class="group"><div class="row"><span class="grow sec">This app has no settings</span></div></div>';
      return;
    }
    // Fields of one group stand together, in the order the groups first appear.
    const groups = [];
    for (const f of this.#fields) {
      const name = f.group || '';
      let g = groups.find((x) => x.name === name);
      if (!g) groups.push((g = { name, fields: [] }));
      g.fields.push(f);
    }
    const off = this.#off() ? ' disabled' : '';
    const control = (f) => {
      const label = ` label="${esc(f.label)}"`;
      // A value that is only read is plain text on the strip, not a control that is switched off.
      if (f.readonly) return '<span class="val"></span>';
      if (f.kind === 'secret') return `<ak-field type="password"${label} maxlength="${Number(f.max) || 200}" placeholder="${f.set ? SET : 'Not set'}"${off}></ak-field>`;
      if (f.kind === 'flag') return `<ak-switch${label}${off}></ak-switch>`;
      if (f.kind === 'choice') return `<ak-select${label}${off}></ak-select>`;
      if (f.kind === 'number') return `<ak-number${label} min="${Number(f.min)}" max="${Number(f.max)}" step="${Number(f.step) || 1}"${f.unit ? ` unit="${esc(f.unit)}"` : ''}${off}></ak-number>`;
      return `<ak-field${label} maxlength="${Number(f.max) || 200}"${f.lines > 1 ? ` rows="${Number(f.lines)}"` : ''}${off}></ak-field>`;
    };
    this.innerHTML = groups.map((g) => `${g.name ? `<div class="cap">${esc(g.name)}</div>` : ''}<div class="group">${g.fields.map((f) =>
      `<div class="row${f.lines > 1 ? ' ak-ptall' : ''}" data-key="${esc(f.key)}"><span class="grow">${esc(f.label)}<span class="sub" data-hint="${esc(f.hint || '')}">${esc(f.hint || '')}</span></span><span class="ak-pmark" aria-hidden="true"></span>${control(f)}</div>`).join('')}</div>`).join('');
    for (const f of this.#fields) {
      const el = this.querySelector(`[data-key="${CSS.escape(f.key)}"]`).lastElementChild;
      const v = this.#values[f.key];
      if (f.readonly) el.textContent = f.kind === 'flag' ? (v === true ? 'Yes' : 'No') : f.kind === 'choice' ? (f.options || []).find((o) => o.value === v)?.label ?? v : `${v}${f.unit ? ` ${f.unit}` : ''}`;
      else if (f.kind === 'flag') el.toggleAttribute('checked', v === true);
      else if (f.kind === 'choice') { el.options = f.options || []; el.value = v; }
      else el.value = v;
    }
  }

  async #save(field, row, value) {
    const n = (this.#saves.get(field.key) || 0) + 1;
    this.#saves.set(field.key, n);
    const mark = row.querySelector('.ak-pmark');
    const sub = row.querySelector('.sub');
    const say = (state, text) => {
      row.dataset.state = state;
      mark.innerHTML = state === 'saving' ? '<ak-spinner label="Saving"></ak-spinner>' : state === 'saved' ? icon('check') : '';
      sub.textContent = text ?? sub.dataset.hint;
      sub.toggleAttribute('role', false);
      if (state === 'refused') sub.setAttribute('role', 'alert');
    };
    say('saving');
    try {
      const doc = await send('PUT', this.#src(), { [field.key]: value });
      if (this.#saves.get(field.key) !== n) return; // a newer change of the same field is on its way
      // The app may have put the value onto a step: show what is kept.
      const kept = doc?.values && field.key in doc.values ? doc.values[field.key] : value;
      if (doc?.values) this.#values = doc.values; else this.#values[field.key] = kept;
      const el = row.lastElementChild;
      if (kept !== value && field.kind !== 'flag') el.value = kept;
      // A secret is not sent back: the field empties and says whether one is kept.
      if (field.kind === 'secret') el.setAttribute('placeholder', value ? SET : 'Not set');
      say('saved');
      setTimeout(() => { if (this.#saves.get(field.key) === n && row.dataset.state === 'saved') say(''); }, 1800);
      fire(this, 'change', { key: field.key, value: kept, values: this.values });
    } catch (err) {
      if (this.#saves.get(field.key) !== n) return;
      say('refused', err.message);
      fire(this, 'error', err.message);
    }
  }

  static describe = {
    tag: 'ak-params',
    purpose: 'The app\'s settings as a form. The app lists its fields in Rust (text, number, flag, choice, with limits, hints and groups); the form is built from that list, and every change is saved at once and checked by the app.',
    level: 'admin',
    crate: 'acapkit-data',
    routes: [
      { method: 'GET', path: 'api/admin/settings', answer: '{ "fields": [ { "key", "label", "kind": "text" | "number" | "flag" | "choice" | "secret", "readonly"?, "set"? (a secret is kept), "hint"?, "group"?, "default", and per kind: "max", "lines"? | "min", "max", "step", "unit"? | "options": [ { "value", "label" } ] } ], "values": { key: value } }. Added by acapkit_data::routes.' },
      { method: 'PUT', path: 'api/admin/settings', answer: 'Body: { key: value } with the keys to change. Answers like GET with the values as they are kept now. 422 with { "error": sentence } when a value does not fit; nothing changes then.' },
    ],
    attributes: [
      { name: 'src', type: 'string', default: 'api/admin/settings', description: 'Where the settings are read and changed. From a page in ui/ it is "../api/admin/settings".' },
      { name: 'readonly', type: 'boolean', description: 'Shows the values and lets nothing be changed. Not needed for a user of a lower level: when the user may not read src ("../api/admin/settings"), the form reads the same address of a lower level ("../api/op/settings", then "../api/view/settings") and shows the values without letting them be changed.' },
    ],
    properties: [{ name: 'values', type: 'object', readonly: true, description: 'The values as they are kept, by key.' }],
    methods: [{ name: 'reload()', returns: 'Promise<void>', description: 'Reads fields and values again.' }],
    events: [
      { name: 'loaded', detail: '{ fields, values }', description: 'The settings were read and the form is there.' },
      { name: 'change', detail: '{ key, value, values }', description: 'A change was kept by the app. `value` is what is kept, which may differ from what was typed (a number goes onto its step).' },
      { name: 'error', detail: 'string', description: 'Reading failed, or a change was refused or could not be kept. The detail is a sentence for the user; the form shows it too.' },
    ],
    slots: [],
    parts: [],
    states: ['reading', 'the form, in groups', 'saving a change', 'saved', 'a change refused', 'reading failed', 'read only', 'no settings'],
    keyboard: 'Tab goes from control to control; each control has its own keys. A text is saved when the field is left or Enter is pressed.',
    example: '<ak-params src="../api/admin/settings"></ak-params>',
  };
}

define('ak-params', Params);
