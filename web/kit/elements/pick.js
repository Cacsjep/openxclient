// Controls that open a small panel beside them: a colour, a date and a time.
import { Light, define, esc, fire, plain, uid } from '../core/dom.js';
import { icon } from '../core/icons.js';
import { openPopup } from '../core/popup.js';
import { caption } from './field.js';

/**
 * What the two share: a button that shows the value, and a panel with controls of its own in a
 * popup. The focus goes into the panel when it opens and back to the button when it closes.
 */
class Panel extends Light {
  #shut = null;

  /** Builds the button and the empty panel. `inside` is what stands in the button. */
  build(inside, name) {
    const id = uid('panel');
    this.innerHTML = `${caption(this.getAttribute('label'))}<button class="ak-fb ak-sel" type="button" aria-haspopup="dialog" aria-expanded="false" aria-controls="${id}">${inside}${icon('down', 'ak-chev')}</button><div class="ak-list ak-panel" id="${id}" role="dialog" aria-label="${esc(name)}" hidden></div>`;
    this.button = this.querySelector('button');
    this.panel = this.querySelector('.ak-panel');
    this.button.addEventListener('click', () => (this.#shut ? this.close() : this.open()));
    this.button.addEventListener('keydown', (e) => {
      if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && !this.#shut) { e.preventDefault(); this.open(); }
    });
    // Leaving the control with Tab closes the panel. A press elsewhere is seen by the popup itself.
    this.addEventListener('focusout', (e) => {
      if (this.#shut && e.relatedTarget && !this.contains(e.relatedTarget)) this.close(false);
    });
  }

  disconnectedCallback() { this.close(false); }
  get isOpen() { return !!this.#shut; }

  /** Opens the panel. */
  open() {
    if (this.#shut || this.hasAttribute('disabled') || !this.button) return;
    this.panel.hidden = false;
    this.fill();
    this.#shut = openPopup(this.panel, this.button, { onClose: (reason) => this.#closed(reason === 'escape') });
    this.button.setAttribute('aria-expanded', 'true');
    this.first()?.focus();
    fire(this, 'open');
  }

  /** Closes the panel. */
  close(focus = true) {
    if (!this.#shut) return;
    this.#shut();
    this.#closed(focus);
  }

  #closed(focus) {
    if (!this.#shut) return;
    this.#shut = null;
    this.button.setAttribute('aria-expanded', 'false');
    if (focus) this.button.focus();
    fire(this, 'close');
  }

  /** Names the button for a screen reader: the label, then what is chosen. */
  name(text) {
    const label = this.getAttribute('label');
    this.button.setAttribute('aria-label', label ? `${label}: ${text}` : text);
    const l = this.querySelector('.ak-fl');
    if (l) l.textContent = label || '';
    this.button.disabled = this.hasAttribute('disabled');
  }

  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }
  focus() { this.button?.focus(); }
}

// ---------------------------------------------------------------- colour

const HEX = /^#([0-9a-f]{6})([0-9a-f]{2})?$/i;
const two = (n) => Math.round(n).toString(16).padStart(2, '0');

/** "#rrggbb" or "#rrggbbaa" as hue (0 to 360), saturation, brightness and opacity (0 to 1). */
export function toHsv(hex) {
  const m = HEX.exec(hex || '');
  if (!m) return null;
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16) / 255);
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  let h = 0;
  if (d) {
    if (max === r) h = ((g - b) / d) % 6;
    else if (max === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h = (h * 60 + 360) % 360;
  }
  return { h, s: max ? d / max : 0, v: max, a: m[2] ? parseInt(m[2], 16) / 255 : 1 };
}

/** The other way. With `alpha` the opacity is written as a fourth pair. */
export function toHex({ h, s, v, a = 1 }, alpha = false) {
  const f = (n) => {
    const k = (n + h / 60) % 6;
    return (v - v * s * Math.max(0, Math.min(k, 4 - k, 1))) * 255;
  };
  return `#${two(f(5))}${two(f(3))}${two(f(1))}${alpha ? two(a * 255) : ''}`;
}

export class Color extends Panel {
  static observedAttributes = ['value', 'label', 'alpha', 'swatches', 'disabled'];
  #c = { h: 0, s: 0, v: 0, a: 1 };
  #before = '';

  make() {
    this.build('<i class="ak-sw"></i><span class="ak-sv"></span>', 'Colour');
    this.#read();
    this.panel.addEventListener('input', (e) => this.#moved(e));
    this.panel.addEventListener('change', (e) => this.#settled(e), true);
    this.panel.addEventListener('click', (e) => {
      const s = e.target.closest('[data-c]');
      if (s) this.#set(toHsv(s.dataset.c), true);
    });
    this.panel.addEventListener('keydown', (e) => this.#key(e));
    this.addEventListener('open', () => { this.#before = this.value; });
    this.paint();
  }

  #alpha() { return this.hasAttribute('alpha'); }

  #read() {
    const c = toHsv(this.getAttribute('value'));
    // A grey has no hue of its own: the one that was chosen stays, so the square does not jump.
    if (c) this.#c = c.s === 0 || c.v === 0 ? { ...c, h: this.#c.h, s: c.v === 0 ? this.#c.s : 0 } : c;
  }

  fill() {
    const swatches = (this.getAttribute('swatches') || '').split(/[\s,]+/).filter((x) => HEX.test(x));
    this.panel.classList.add('ak-cpanel');
    this.panel.innerHTML = `<div class="ak-sq" tabindex="0" role="slider" aria-label="Saturation and brightness"><i></i></div>
      <input class="ak-hue" type="range" min="0" max="360" step="1" aria-label="Hue">
      ${this.#alpha() ? '<input class="ak-alpha" type="range" min="0" max="100" step="1" aria-label="Opacity">' : ''}
      <span class="ak-fb"><input class="ak-hex" type="text" aria-label="Colour as hex" maxlength="${this.#alpha() ? 9 : 7}" spellcheck="false" autocomplete="off"></span>
      ${swatches.length ? `<div class="ak-sws">${swatches.map((x) => `<button type="button" class="ak-sw" data-c="${esc(x)}" aria-label="${esc(x)}"></button>`).join('')}</div>` : ''}`;
    for (const b of this.panel.querySelectorAll('button.ak-sw')) b.style.setProperty('--c', b.dataset.c);
    const sq = this.panel.querySelector('.ak-sq');
    const at = (e) => {
      const r = sq.getBoundingClientRect();
      this.#set({ ...this.#c, s: Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)), v: 1 - Math.max(0, Math.min(1, (e.clientY - r.top) / r.height)) }, false);
    };
    sq.addEventListener('pointerdown', (e) => { sq.setPointerCapture(e.pointerId); sq.focus(); e.preventDefault(); at(e); });
    sq.addEventListener('pointermove', (e) => { if (sq.hasPointerCapture(e.pointerId)) at(e); });
    sq.addEventListener('pointerup', () => this.#done());
    this.#show();
  }

  first() { return this.panel.querySelector('.ak-sq'); }

  /** A range moved or the hex field was typed in. */
  #moved(e) {
    e.stopPropagation();
    const t = e.target;
    if (t.matches('.ak-hue')) this.#set({ ...this.#c, h: Number(t.value) }, false);
    else if (t.matches('.ak-alpha')) this.#set({ ...this.#c, a: Number(t.value) / 100 }, false);
    else if (t.matches('.ak-hex')) {
      const c = toHsv(t.value.trim());
      t.toggleAttribute('aria-invalid', !c);
      if (c) this.#set(c, false, true);
    }
  }

  /** The browser's own change of a control inside: the value stands. */
  #settled(e) {
    e.stopPropagation();
    this.#done();
  }

  #key(e) {
    // The key must not go on to the button that gets the focus: it would open the panel again.
    if (e.key === 'Enter' && e.target.matches('.ak-hex')) { e.preventDefault(); return this.close(); }
    if (!e.target.matches('.ak-sq') || !e.key.startsWith('Arrow')) return;
    e.preventDefault();
    const step = e.shiftKey ? 0.1 : 0.02;
    const c = { ...this.#c };
    if (e.key === 'ArrowLeft') c.s = Math.max(0, c.s - step);
    else if (e.key === 'ArrowRight') c.s = Math.min(1, c.s + step);
    else if (e.key === 'ArrowUp') c.v = Math.min(1, c.v + step);
    else c.v = Math.max(0, c.v - step);
    this.#set(c, true);
  }

  /** Takes a colour. `settle` also tells the page that it stands. */
  #set(c, settle, typing = false) {
    if (!c) return;
    this.#c = { ...c, a: this.#alpha() ? c.a : 1 };
    const hex = toHex(this.#c, this.#alpha());
    if (hex !== this.getAttribute('value')) {
      this.#own = true;
      this.setAttribute('value', hex);
      this.#own = false;
      this.paint();
      fire(this, 'input', hex);
    }
    this.#show(typing);
    if (settle) this.#done();
  }
  #own = false;

  #done() {
    if (this.value === this.#before) return;
    this.#before = this.value;
    fire(this, 'change', this.value);
  }

  /** The panel's controls as the colour stands. */
  #show(typing = false) {
    if (!this.isOpen && !this.panel.firstChild) return;
    const { h, s, v, a } = this.#c;
    const sq = this.panel.querySelector('.ak-sq');
    if (!sq) return;
    this.panel.style.setProperty('--h', String(Math.round(h)));
    this.panel.style.setProperty('--c', toHex({ h, s, v }));
    sq.firstElementChild.style.left = `${s * 100}%`;
    sq.firstElementChild.style.top = `${(1 - v) * 100}%`;
    sq.setAttribute('aria-valuenow', String(Math.round(s * 100)));
    sq.setAttribute('aria-valuetext', `Saturation ${Math.round(s * 100)} %, brightness ${Math.round(v * 100)} %`);
    this.panel.querySelector('.ak-hue').value = String(Math.round(h));
    const al = this.panel.querySelector('.ak-alpha');
    if (al) al.value = String(Math.round(a * 100));
    const hex = this.panel.querySelector('.ak-hex');
    if (!typing) { hex.value = this.value || ''; hex.removeAttribute('aria-invalid'); }
  }

  paint() {
    const v = this.value;
    this.querySelector('.ak-sw').style.setProperty('--c', v || 'transparent');
    const text = this.querySelector('.ak-sv');
    text.textContent = v || 'No colour';
    text.classList.toggle('ak-ph', !v);
    this.name(v || 'no colour');
  }

  update(name) {
    if (this.hasAttribute('disabled')) this.close(false);
    if (name === 'value' && !this.#own) { this.#read(); this.#show(); }
    if (name === 'alpha' || name === 'swatches') this.close(false);
    this.paint();
  }

  /** The colour, "#rrggbb" or with `alpha` "#rrggbbaa", in small letters. null when none is set. */
  get value() {
    const v = this.getAttribute('value');
    return HEX.test(v || '') ? v.toLowerCase() : null;
  }
  set value(v) {
    if (v === null || v === undefined || v === '') this.removeAttribute('value');
    else this.setAttribute('value', String(v));
  }

  static describe = {
    ...plain,
    tag: 'ak-color',
    purpose: 'A colour, chosen by eye or typed as hex: the colour of an overlay text, a zone, a marker.',
    attributes: [
      { name: 'value', type: 'string', description: 'The colour as "#rrggbb", with alpha as "#rrggbbaa".' },
      { name: 'label', type: 'string', description: 'The caption above. Inside a settings row it is not shown but still names the control.' },
      { name: 'alpha', type: 'boolean', description: 'Also lets the opacity be chosen; the value then has four pairs.' },
      { name: 'swatches', type: 'string', description: 'Colours to pick with one press, as hex values with spaces between.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be opened.' },
    ],
    properties: [
      { name: 'value', type: 'string | null', description: 'The colour in small letters, null when none is set.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be opened.' },
    ],
    methods: [
      { name: 'open()', description: 'Opens the panel.' },
      { name: 'close()', description: 'Closes the panel.' },
      { name: 'focus()', description: 'Puts the focus on it.' },
    ],
    events: [
      { name: 'input', detail: 'string', description: 'The colour changes while the user drags or types. The detail is the colour.' },
      { name: 'change', detail: 'string', description: 'The user let go, pressed a swatch or finished typing. The detail is the colour.' },
      { name: 'open', description: 'The panel opened.' },
      { name: 'close', description: 'The panel closed.' },
    ],
    states: ['a colour', 'no colour', 'with opacity', 'with swatches', 'open', 'in a row', 'disabled'],
    keyboard: 'Tab reaches it. Enter, Space or an arrow key opens the panel. In the square the arrows change saturation and brightness, with Shift in larger steps; Tab goes on to hue, opacity, the hex field and the swatches. Escape closes.',
    example: '<ak-color label="Text colour" value="#ffcc00" swatches="#ffffff #000000 #ffcc00 #e5484d"></ak-color>',
  };
}

// ---------------------------------------------------------------- date and time

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const pad = (n) => String(n).padStart(2, '0');
const ymd = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const hm = (d) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;

/** "2026-12-05" as a Date at noon (so that no clock change moves the day), or null. */
function dayOf(text) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text || '');
  if (!m) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]), 12);
  return ymd(d) === text ? d : null;
}

function timeOf(text) {
  const m = /^(\d{2}):(\d{2})$/.exec(text || '');
  return m && Number(m[1]) < 24 && Number(m[2]) < 60 ? { h: Number(m[1]), m: Number(m[2]) } : null;
}

/** A value of one of the three kinds, taken apart: { day, time } with what the kind has, or null. */
export function readMoment(type, text) {
  if (type === 'time') return timeOf(text) ? { day: null, time: text } : null;
  if (type === 'datetime') {
    const [day, time] = String(text || '').split('T');
    return dayOf(day) && timeOf(time) ? { day, time } : null;
  }
  return dayOf(text) ? { day: text, time: null } : null;
}

const spoken = (d) => `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}`;
const short = (d) => `${d.getDate()} ${MONTHS[d.getMonth()].slice(0, 3)} ${d.getFullYear()}`;

export class DateField extends Panel {
  static observedAttributes = ['value', 'type', 'label', 'placeholder', 'min', 'max', 'first-day', 'required', 'disabled'];
  #view = null; // the month that is shown: a Date in it
  #at = ''; // the day the keys are on

  make() {
    this.build('<span class="ak-sv"></span>', 'Date');
    this.panel.addEventListener('click', (e) => this.#press(e));
    this.panel.addEventListener('keydown', (e) => this.#key(e));
    this.panel.addEventListener('change', (e) => {
      e.stopPropagation();
      if (e.target.matches('.ak-time input')) this.#typed();
    }, true);
    this.paint();
  }

  #type() {
    const t = this.getAttribute('type');
    return t === 'time' || t === 'datetime' ? t : 'date';
  }
  #now() { return readMoment(this.#type(), this.getAttribute('value')); }
  #first() {
    const n = Number(this.getAttribute('first-day') ?? 1);
    return n >= 0 && n <= 6 ? Math.floor(n) : 1;
  }
  /** Whether a day lies within min and max. */
  #allowed(day) {
    const [min, max] = [this.getAttribute('min'), this.getAttribute('max')].map((x) => (x || '').slice(0, 10));
    return !(dayOf(min) && day < min) && !(dayOf(max) && day > max);
  }

  fill() {
    const now = this.#now();
    const type = this.#type();
    this.panel.classList.add('ak-dpanel');
    this.#at = now?.day || ymd(new Date());
    this.#view = dayOf(this.#at);
    const t = timeOf(now?.time) || { h: 0, m: 0 };
    this.panel.innerHTML = `${type === 'time' ? '' : '<div class="ak-cal"></div>'}
      ${type === 'date' ? '' : `<div class="ak-time"><span class="ak-fb"><input type="text" inputmode="numeric" maxlength="2" aria-label="Hours" value="${pad(t.h)}"></span><b>:</b><span class="ak-fb"><input type="text" inputmode="numeric" maxlength="2" aria-label="Minutes" value="${pad(t.m)}"></span></div>`}
      <div class="ak-dfoot"><button type="button" class="pill tiny" data-do="now">${type === 'date' ? 'Today' : 'Now'}</button>${this.hasAttribute('required') ? '' : '<button type="button" class="pill tiny" data-do="clear">Clear</button>'}${type === 'date' ? '' : '<button type="button" class="pill tiny primary" data-do="done">Done</button>'}</div>`;
    this.#month();
  }

  first() { return this.panel.querySelector('.ak-day[tabindex="0"]') || this.panel.querySelector('.ak-time input'); }

  /** Draws the month that is shown. */
  #month(focus = false) {
    const cal = this.panel.querySelector('.ak-cal');
    if (!cal) return;
    const view = this.#view;
    const first = this.#first();
    const start = new Date(view.getFullYear(), view.getMonth(), 1, 12);
    start.setDate(1 - ((start.getDay() - first + 7) % 7));
    const chosen = this.#now()?.day;
    const today = ymd(new Date());
    let cells = '';
    for (let i = 0; i < 42; i++) {
      const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i, 12);
      const day = ymd(d);
      const cls = `ak-day${d.getMonth() === view.getMonth() ? '' : ' out'}${day === today ? ' today' : ''}`;
      cells += `<button type="button" class="${cls}" data-day="${day}" tabindex="${day === this.#at ? 0 : -1}" aria-pressed="${day === chosen}" aria-label="${DAYS[d.getDay()]}, ${spoken(d)}"${this.#allowed(day) ? '' : ' disabled'}>${d.getDate()}</button>`;
    }
    const heads = Array.from({ length: 7 }, (_, i) => DAYS[(first + i) % 7]).map((n) => `<abbr title="${n}">${n.slice(0, 2)}</abbr>`).join('');
    cal.innerHTML = `<div class="ak-chead"><button type="button" class="ak-in" data-do="prev" aria-label="Month before">${icon('back')}</button><span aria-live="polite">${MONTHS[view.getMonth()]} ${view.getFullYear()}</span><button type="button" class="ak-in" data-do="next" aria-label="Month after">${icon('next')}</button></div><div class="ak-cgrid" role="group" aria-label="${MONTHS[view.getMonth()]} ${view.getFullYear()}">${heads}${cells}</div>`;
    if (focus) cal.querySelector('.ak-day[tabindex="0"]')?.focus();
  }

  #press(e) {
    const day = e.target.closest('.ak-day')?.dataset.day;
    if (day) return this.#pick(day);
    const act = e.target.closest('[data-do]')?.dataset.do;
    if (act === 'prev' || act === 'next') {
      this.#view = new Date(this.#view.getFullYear(), this.#view.getMonth() + (act === 'next' ? 1 : -1), 1, 12);
      // The keys stay on the same day of the month where it has one.
      const last = new Date(this.#view.getFullYear(), this.#view.getMonth() + 1, 0).getDate();
      this.#at = ymd(new Date(this.#view.getFullYear(), this.#view.getMonth(), Math.min(dayOf(this.#at).getDate(), last), 12));
      this.#month();
    } else if (act === 'now') {
      const d = new Date();
      this.#take(this.#type() === 'time' ? hm(d) : this.#type() === 'date' ? ymd(d) : `${ymd(d)}T${hm(d)}`);
      this.close();
    } else if (act === 'clear') {
      this.#take(null);
      this.close();
    } else if (act === 'done') {
      this.#typed();
      this.close();
    }
    return undefined;
  }

  #pick(day) {
    if (!this.#allowed(day)) return;
    this.#at = day;
    if (this.#type() === 'date') {
      this.#take(day);
      return this.close();
    }
    this.#take(`${day}T${this.#clock()}`);
    this.#view = dayOf(day);
    return this.#month(true);
  }

  /** The time as the two fields have it, put right where it is not one. */
  #clock() {
    const [h, m] = [...this.panel.querySelectorAll('.ak-time input')].map((i, n) => {
      const v = Math.max(0, Math.min(n ? 59 : 23, Math.floor(Number(i.value.replace(/\D/g, '')) || 0)));
      i.value = pad(v);
      return v;
    });
    return `${pad(h)}:${pad(m)}`;
  }

  #typed() {
    if (!this.panel.querySelector('.ak-time')) return;
    const time = this.#clock();
    if (this.#type() === 'time') this.#take(time);
    else this.#take(`${this.#now()?.day || this.#at}T${time}`);
  }

  #key(e) {
    const t = e.target;
    if (t.matches('.ak-time input')) {
      if (e.key === 'Enter') { e.preventDefault(); this.#typed(); return this.close(); }
      if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return undefined;
      e.preventDefault();
      const top = t.getAttribute('aria-label') === 'Hours' ? 24 : 60;
      t.value = pad(((Number(t.value) || 0) + (e.key === 'ArrowUp' ? 1 : -1) + top) % top);
      return this.#typed();
    }
    if (!t.matches('.ak-day')) return undefined;
    const d = dayOf(this.#at);
    const first = this.#first();
    const move = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7, Home: -((d.getDay() - first + 7) % 7), End: 6 - ((d.getDay() - first + 7) % 7) }[e.key];
    if (move !== undefined) d.setDate(d.getDate() + move);
    else if (e.key === 'PageUp' || e.key === 'PageDown') {
      const day = d.getDate();
      d.setDate(1);
      d.setMonth(d.getMonth() + (e.key === 'PageDown' ? 1 : -1));
      d.setDate(Math.min(day, new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate()));
    } else return undefined;
    e.preventDefault();
    this.#at = ymd(d);
    this.#view = d;
    return this.#month(true);
  }

  /** Takes a value from the user and tells the page when it is another one. */
  #take(v) {
    const before = this.value;
    this.value = v;
    if (this.value !== before) fire(this, 'change', this.value);
  }

  paint() {
    const now = this.#now();
    const text = this.querySelector('.ak-sv');
    const type = this.#type();
    const words = now ? [now.day ? short(dayOf(now.day)) : '', now.time || ''].filter(Boolean).join(', ') : this.getAttribute('placeholder') || (type === 'time' ? 'No time' : 'No date');
    text.textContent = words;
    text.classList.toggle('ak-ph', !now);
    this.panel.setAttribute('aria-label', type === 'time' ? 'Time' : type === 'date' ? 'Date' : 'Date and time');
    this.name(now ? [now.day ? spoken(dayOf(now.day)) : '', now.time || ''].filter(Boolean).join(', ') : words);
  }

  update(name) {
    if (this.hasAttribute('disabled') || name === 'type') this.close(false);
    if (this.isOpen && name !== 'label' && name !== 'placeholder') this.#month();
    this.paint();
  }

  /** The value as text: "2026-12-05", "14:30" or "2026-12-05T14:30" by `type`. null when none or not one. */
  get value() { return this.#now() ? this.getAttribute('value') : null; }
  set value(v) {
    if (v === null || v === undefined || v === '') this.removeAttribute('value');
    else this.setAttribute('value', String(v));
  }
  /** The value as a Date in the browser's time zone. A time alone is that time today. */
  get date() {
    const now = this.#now();
    if (!now) return null;
    const d = now.day ? dayOf(now.day) : new Date();
    const t = timeOf(now.time) || { h: 0, m: 0 };
    d.setHours(t.h, t.m, 0, 0);
    return d;
  }
  set date(d) {
    if (!(d instanceof Date) || Number.isNaN(d.getTime())) this.value = null;
    else this.value = this.#type() === 'time' ? hm(d) : this.#type() === 'date' ? ymd(d) : `${ymd(d)}T${hm(d)}`;
  }

  static describe = {
    ...plain,
    tag: 'ak-date',
    purpose: 'A day, a time of day, or both: when a recording starts, until when something holds. The value is plain text without a time zone.',
    attributes: [
      { name: 'value', type: 'string', description: 'By type: "2026-12-05", "14:30" or "2026-12-05T14:30".' },
      { name: 'type', type: '"date" | "time" | "datetime"', default: 'date', description: 'What is chosen.' },
      { name: 'label', type: 'string', description: 'The caption above. Inside a settings row it is not shown but still names the control.' },
      { name: 'placeholder', type: 'string', default: 'No date', description: 'Shown while nothing is chosen.' },
      { name: 'min', type: 'string', description: 'The first day that can be chosen, as "2026-12-01".' },
      { name: 'max', type: 'string', description: 'The last day that can be chosen.' },
      { name: 'first-day', type: 'number', default: '1', description: 'The day a week starts with: 0 for Sunday, 1 for Monday.' },
      { name: 'required', type: 'boolean', description: 'Leaves out the button that clears the value.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be opened.' },
    ],
    properties: [
      { name: 'value', type: 'string | null', description: 'The value as text, null when there is none.' },
      { name: 'date', type: 'Date | null', description: 'The value as a Date in the browser\'s time zone.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be opened.' },
    ],
    methods: [
      { name: 'open()', description: 'Opens the panel.' },
      { name: 'close()', description: 'Closes the panel.' },
      { name: 'focus()', description: 'Puts the focus on it.' },
    ],
    events: [
      { name: 'change', detail: 'string | null', description: 'The user chose another value, or cleared it. The detail is the value.' },
      { name: 'open', description: 'The panel opened.' },
      { name: 'close', description: 'The panel closed.' },
    ],
    states: ['a day', 'nothing chosen', 'a time', 'day and time', 'with first and last day', 'open', 'in a row', 'disabled'],
    keyboard: 'Tab reaches it. Enter, Space or an arrow key opens the panel. In the month the arrows move by a day or a week, Home and End go to the ends of the week, Page up and down change the month, Enter chooses. In hours and minutes the up and down arrows count. Escape closes.',
    example: '<ak-date label="From" type="datetime" value="2026-12-05T14:30"></ak-date>',
  };
}

define('ak-color', Color);
define('ak-date', DateField);
