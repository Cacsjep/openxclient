// Controls that hold a text or a number: text field, number stepper, slider.
import { Light, define, esc, fire, plain, uid } from '../core/dom.js';
import { icon } from '../core/icons.js';

/** The caption above a control. It is hidden inside a settings row, where the row says what the control is. */
export const caption = (text, forId) => (text ? `<label class="ak-fl"${forId ? ` for="${forId}"` : ''}>${esc(text)}</label>` : '');

export class Field extends Light {
  static observedAttributes = ['type', 'value', 'label', 'placeholder', 'unit', 'hint', 'error', 'disabled', 'readonly', 'maxlength', 'rows'];
  #input = null;
  #note = null;
  #shown = false; // a password shown as text

  make() {
    const id = uid('field');
    const type = this.getAttribute('type') || 'text';
    const area = this.hasAttribute('rows');
    const control = area
      ? `<textarea id="${id}" rows="${Number(this.getAttribute('rows')) || 3}"></textarea>`
      : `<input id="${id}" type="${type === 'search' ? 'text' : esc(type)}"${type === 'search' ? ' role="searchbox"' : ''} autocomplete="off" spellcheck="false">`;
    this.innerHTML = `${caption(this.getAttribute('label'), id)}
      <span class="ak-fb${area ? ' ak-area' : ''}">${type === 'search' ? icon('search') : ''}${control}<span class="ak-unit"></span>${
        type === 'password' ? `<button class="ak-in" type="button" data-do="show" aria-label="Show the password" aria-pressed="false">${icon('eye')}</button>` : ''}${
        type === 'search' ? `<button class="ak-in" type="button" data-do="clear" aria-label="Clear" hidden>${icon('close')}</button>` : ''}</span>
      <span class="ak-fh" id="${id}-note"></span>`;
    this.#input = this.querySelector('input, textarea');
    this.#note = this.querySelector('.ak-fh');
    this.#input.value = this.getAttribute('value') || '';
    this.#input.setAttribute('aria-describedby', `${id}-note`);
    // The control's own "change" stays inside; the element reports its own, with the text as detail.
    this.#input.addEventListener('change', (e) => {
      e.stopPropagation();
      fire(this, 'change', this.value);
    });
    this.#input.addEventListener('input', () => this.#paintClear());
    this.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-do]');
      if (!b) return;
      if (b.dataset.do === 'clear') {
        this.#input.value = '';
        this.#paintClear();
        this.#input.focus();
        fire(this, 'input');
        fire(this, 'change', '');
      } else {
        this.#shown = !this.#shown;
        this.#input.type = this.#shown ? 'text' : 'password';
        b.setAttribute('aria-pressed', String(this.#shown));
        b.innerHTML = icon(this.#shown ? 'eyeoff' : 'eye');
      }
    });
    this.#paint();
  }

  #paintClear() {
    const b = this.querySelector('[data-do="clear"]');
    if (b) b.hidden = !this.#input.value || this.#input.disabled;
  }

  #paint() {
    const i = this.#input;
    i.placeholder = this.getAttribute('placeholder') || '';
    i.disabled = this.hasAttribute('disabled');
    i.readOnly = this.hasAttribute('readonly');
    if (this.hasAttribute('maxlength')) i.maxLength = Number(this.getAttribute('maxlength'));
    if (!this.getAttribute('label')) i.setAttribute('aria-label', this.getAttribute('placeholder') || 'Text');
    const unit = this.querySelector('.ak-unit');
    unit.textContent = this.getAttribute('unit') || '';
    unit.hidden = !unit.textContent;
    const error = this.getAttribute('error');
    this.#note.textContent = error || this.getAttribute('hint') || '';
    this.#note.hidden = !this.#note.textContent;
    this.#note.classList.toggle('bad', !!error);
    if (error) { this.#note.setAttribute('role', 'alert'); i.setAttribute('aria-invalid', 'true'); }
    else { this.#note.removeAttribute('role'); i.removeAttribute('aria-invalid'); }
    this.#paintClear();
  }

  update(name, now) {
    if (name === 'value') {
      if (this.#input.value !== (now || '')) this.#input.value = now || '';
    } else if (name === 'label') {
      const l = this.querySelector('.ak-fl');
      if (l) l.textContent = now || '';
    }
    this.#paint();
  }

  /** The text as it stands in the control. */
  get value() { return this.#input ? this.#input.value : this.getAttribute('value') || ''; }
  set value(text) {
    if (this.#input) { this.#input.value = text ?? ''; this.#paintClear(); }
    else this.setAttribute('value', text ?? '');
  }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }
  /** A sentence that says what is wrong with the text, or nothing. */
  get error() { return this.getAttribute('error') || ''; }
  set error(text) {
    if (text) this.setAttribute('error', text);
    else this.removeAttribute('error');
  }
  focus() { this.#input?.focus(); }
  select() { this.#input?.select(); }

  static describe = {
    ...plain,
    tag: 'ak-field',
    purpose: 'One line of text, a password with a button that shows it, a search, or several lines.',
    attributes: [
      { name: 'type', type: '"text" | "password" | "search" | "email" | "url"', default: 'text', description: 'What is typed. Read once, when the element is made.' },
      { name: 'value', type: 'string', description: 'The text.' },
      { name: 'label', type: 'string', description: 'The caption above. Inside a settings row it is not shown but still names the control.' },
      { name: 'placeholder', type: 'string', description: 'Shown while it is empty.' },
      { name: 'unit', type: 'string', description: 'A word after the text, such as "ms".' },
      { name: 'hint', type: 'string', description: 'A sentence below.' },
      { name: 'error', type: 'string', description: 'A sentence below that says what is wrong. It replaces the hint and marks the field.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be used.' },
      { name: 'readonly', type: 'boolean', description: 'The text can be read and copied, not changed.' },
      { name: 'maxlength', type: 'number', description: 'The most characters that can be typed.' },
      { name: 'rows', type: 'number', description: 'Makes it a field of several lines, this many high. Read once, when the element is made.' },
    ],
    properties: [
      { name: 'value', type: 'string', description: 'The text as it stands.' },
      { name: 'error', type: 'string', description: 'The sentence that says what is wrong; empty takes it away.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be used.' },
    ],
    methods: [
      { name: 'focus()', description: 'Puts the cursor in it.' },
      { name: 'select()', description: 'Selects all of the text.' },
    ],
    events: [
      { name: 'input', description: 'The text changed by one step of typing. Read `value`.' },
      { name: 'change', detail: 'string', description: 'The user finished: left the field or pressed Enter. The detail is the text.' },
    ],
    states: ['empty', 'filled', 'with unit', 'password', 'search', 'with hint', 'with error', 'disabled', 'read only', 'several lines'],
    keyboard: 'Tab reaches the text, then the button to show a password or to clear a search.',
    example: '<ak-field label="Name" placeholder="Front door" hint="Shown in the list of cameras."></ak-field>',
  };
}

/** The digits after the point that a step has: 0.25 has two. */
const digits = (step) => (String(step).split('.')[1] || '').length;

export class NumberField extends Light {
  static observedAttributes = ['value', 'min', 'max', 'step', 'unit', 'label', 'disabled'];
  #input = null;
  #timer = null;

  make() {
    const id = uid('number');
    this.innerHTML = `${caption(this.getAttribute('label'), id)}
      <span class="ak-fb ak-num">
        <button class="ak-in" type="button" data-step="-1" aria-label="Less" tabindex="-1">${icon('minus')}</button>
        <input id="${id}" type="text" inputmode="decimal" role="spinbutton" autocomplete="off">
        <span class="ak-unit"></span>
        <button class="ak-in" type="button" data-step="1" aria-label="More" tabindex="-1">${icon('plus')}</button>
      </span>`;
    this.#input = this.querySelector('input');
    this.#input.addEventListener('change', (e) => {
      e.stopPropagation();
      this.#commit(this.#read());
    });
    this.#input.addEventListener('keydown', (e) => {
      const step = { ArrowUp: 1, ArrowDown: -1, PageUp: 10, PageDown: -10 }[e.key];
      if (step) { e.preventDefault(); this.#step(step); }
      else if (e.key === 'Home' && this.#limit('min') !== null) { e.preventDefault(); this.#commit(this.#limit('min')); }
      else if (e.key === 'End' && this.#limit('max') !== null) { e.preventDefault(); this.#commit(this.#limit('max')); }
    });
    // A held button goes on stepping: after a moment, then fast.
    this.addEventListener('pointerdown', (e) => {
      const b = e.target.closest('button[data-step]');
      if (!b || b.disabled || e.button !== 0) return;
      e.preventDefault(); // the focus stays in the number
      const by = Number(b.dataset.step);
      this.#step(by);
      this.#timer = setTimeout(() => { this.#timer = setInterval(() => this.#step(by), 60); }, 400);
    });
    for (const name of ['pointerup', 'pointerleave', 'pointercancel']) this.addEventListener(name, () => this.#release());
    this.#paint();
  }

  disconnectedCallback() { this.#release(); }

  #release() {
    clearTimeout(this.#timer);
    clearInterval(this.#timer);
    this.#timer = null;
  }

  #limit(name) {
    const v = this.getAttribute(name);
    return v === null || v === '' || Number.isNaN(Number(v)) ? null : Number(v);
  }

  get #by() { return this.#limit('step') || 1; }

  /** The number typed, or null when it is none. A comma counts as the point. */
  #read() {
    const text = this.#input.value.trim().replace(',', '.');
    return text === '' || Number.isNaN(Number(text)) ? null : Number(text);
  }

  #fit(n) {
    const min = this.#limit('min');
    const max = this.#limit('max');
    if (min !== null && n < min) n = min;
    if (max !== null && n > max) n = max;
    return Number(n.toFixed(digits(this.#by)));
  }

  #step(times) {
    if (this.hasAttribute('disabled')) return;
    const from = this.#read() ?? this.value;
    // The first step from nothing gives the smallest number, not one step past it.
    this.#commit(from === null ? this.#limit('min') ?? 0 : from + times * this.#by);
  }

  /** Takes a number as the value: fits it into the limits, shows it, and says so when it changed. */
  #commit(n) {
    const before = this.value;
    const now = n === null ? before : this.#fit(n);
    if (now === null) this.removeAttribute('value');
    else this.setAttribute('value', String(now));
    this.#paint();
    if (now !== before) fire(this, 'change', now);
  }

  #paint() {
    const v = this.value;
    const i = this.#input;
    i.value = v === null ? '' : v.toFixed(digits(this.#by));
    i.disabled = this.hasAttribute('disabled');
    if (!this.getAttribute('label')) i.setAttribute('aria-label', 'Number');
    for (const [name, aria] of [['min', 'aria-valuemin'], ['max', 'aria-valuemax']]) {
      if (this.#limit(name) === null) i.removeAttribute(aria);
      else i.setAttribute(aria, String(this.#limit(name)));
    }
    if (v === null) i.removeAttribute('aria-valuenow');
    else i.setAttribute('aria-valuenow', String(v));
    const unit = this.querySelector('.ak-unit');
    unit.textContent = this.getAttribute('unit') || '';
    unit.hidden = !unit.textContent;
    if (unit.textContent && v !== null) i.setAttribute('aria-valuetext', `${i.value} ${unit.textContent}`);
    else i.removeAttribute('aria-valuetext');
    this.querySelector('[data-step="-1"]').disabled = i.disabled || (v !== null && this.#limit('min') !== null && v <= this.#limit('min'));
    this.querySelector('[data-step="1"]').disabled = i.disabled || (v !== null && this.#limit('max') !== null && v >= this.#limit('max'));
    if (this.querySelector('button[data-step]:disabled')) this.#release();
  }

  update(name, now) {
    if (name === 'label') {
      const l = this.querySelector('.ak-fl');
      if (l) l.textContent = now || '';
    }
    this.#paint();
  }

  get value() { return this.#limit('value'); }
  set value(n) {
    if (n === null || n === undefined || Number.isNaN(Number(n))) this.removeAttribute('value');
    else this.setAttribute('value', String(Number(n)));
  }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }
  focus() { this.#input?.focus(); }

  static describe = {
    ...plain,
    tag: 'ak-number',
    purpose: 'A number that is typed or stepped, kept inside its limits.',
    attributes: [
      { name: 'value', type: 'number', description: 'The number.' },
      { name: 'min', type: 'number', description: 'The smallest number allowed.' },
      { name: 'max', type: 'number', description: 'The largest number allowed.' },
      { name: 'step', type: 'number', default: '1', description: 'How much one step is. Its digits after the point are the digits shown.' },
      { name: 'unit', type: 'string', description: 'A word after the number, such as "fps".' },
      { name: 'label', type: 'string', description: 'The caption above. Inside a settings row it is not shown but still names the control.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be used.' },
    ],
    properties: [
      { name: 'value', type: 'number | null', description: 'The number, or null when there is none.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be used.' },
    ],
    methods: [{ name: 'focus()', description: 'Puts the cursor in it.' }],
    events: [{ name: 'change', detail: 'number', description: 'The number changed, by a step or by typing and leaving. Something typed that is no number is put back.' }],
    states: ['a number', 'at the smallest', 'at the largest', 'with unit', 'with digits after the point', 'empty', 'disabled'],
    keyboard: 'Tab reaches the number. Arrow up and down step once, Page up and down ten times, Home and End go to the limits.',
    example: '<ak-number label="Frames per second" value="25" min="1" max="60" unit="fps"></ak-number>',
  };
}

export class Slider extends Light {
  static observedAttributes = ['value', 'min', 'max', 'step', 'unit', 'label', 'disabled', 'no-value'];
  #input = null;
  #out = null;

  make() {
    const id = uid('slider');
    this.innerHTML = `${caption(this.getAttribute('label'), id)}<span class="ak-sl"><input id="${id}" type="range"><output for="${id}"></output></span>`;
    this.#input = this.querySelector('input');
    this.#out = this.querySelector('output');
    this.#paint(true);
    this.#input.addEventListener('input', () => this.#show());
    this.#input.addEventListener('change', (e) => {
      e.stopPropagation();
      this.setAttribute('value', this.#input.value);
      fire(this, 'change', this.value);
    });
  }

  /** The fill up to the thumb and the number beside it. */
  #show() {
    const i = this.#input;
    const span = Number(i.max) - Number(i.min) || 1;
    i.style.setProperty('--p', `${((Number(i.value) - Number(i.min)) / span) * 100}%`);
    const unit = this.getAttribute('unit') || '';
    this.#out.textContent = `${i.value}${unit ? ` ${unit}` : ''}`;
    this.#out.hidden = this.hasAttribute('no-value');
    if (unit) i.setAttribute('aria-valuetext', this.#out.textContent);
    else i.removeAttribute('aria-valuetext');
  }

  #paint(withValue) {
    const i = this.#input;
    i.min = this.getAttribute('min') ?? '0';
    i.max = this.getAttribute('max') ?? '100';
    i.step = this.getAttribute('step') ?? '1';
    i.disabled = this.hasAttribute('disabled');
    if (withValue) i.value = this.getAttribute('value') ?? i.min;
    if (!this.getAttribute('label')) i.setAttribute('aria-label', 'Value');
    // The widest number that can be shown reserves the room, so the track does not jump.
    const widest = Math.max(String(i.min).length, String(i.max).length) + digitsOf(i.step) + (this.getAttribute('unit') ? this.getAttribute('unit').length + 1 : 0);
    this.#out.style.minWidth = `${widest}ch`;
    this.#show();
  }

  update(name, now) {
    if (name === 'label') {
      const l = this.querySelector('.ak-fl');
      if (l) l.textContent = now || '';
    }
    this.#paint(name === 'value' || name === 'min' || name === 'max');
  }

  /** The number as it stands, also while the thumb is dragged. */
  get value() { return this.#input ? Number(this.#input.value) : Number(this.getAttribute('value') ?? 0); }
  set value(n) { this.setAttribute('value', String(n)); }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }

  static describe = {
    ...plain,
    tag: 'ak-slider',
    purpose: 'A number between two limits where the feel matters more than the exact figure: brightness, volume, a threshold.',
    attributes: [
      { name: 'value', type: 'number', description: 'The number.' },
      { name: 'min', type: 'number', default: '0', description: 'The left end.' },
      { name: 'max', type: 'number', default: '100', description: 'The right end.' },
      { name: 'step', type: 'number', default: '1', description: 'How much one step is.' },
      { name: 'unit', type: 'string', description: 'A word after the number, such as "%".' },
      { name: 'label', type: 'string', description: 'The caption above. Inside a settings row it is not shown but still names the control.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be used.' },
      { name: 'no-value', type: 'boolean', description: 'Leaves out the number beside the track.' },
    ],
    properties: [
      { name: 'value', type: 'number', description: 'The number as it stands, also while the thumb is dragged.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be used.' },
    ],
    events: [
      { name: 'input', description: 'The thumb moved. Read `value`.' },
      { name: 'change', detail: 'number', description: 'The user let go of the thumb, or stepped with a key. The detail is the number.' },
    ],
    states: ['in the middle', 'at an end', 'with unit', 'with steps', 'without number', 'disabled'],
    keyboard: 'Tab reaches the thumb. The arrow keys step once, Page up and down further, Home and End go to the ends.',
    example: '<ak-slider label="Brightness" value="60" unit="%"></ak-slider>',
  };
}

function digitsOf(step) {
  return digits(step) ? digits(step) + 1 : 0;
}

define('ak-field', Field);
define('ak-number', NumberField);
define('ak-slider', Slider);
