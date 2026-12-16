// Controls that hold a choice: switch, checkbox, radio group, segmented control, tabs.
import { Light, define, esc, fire, plain, uid } from '../core/dom.js';
import { icon } from '../core/icons.js';
import { readOptions, cleanOptions, nextEnabled } from './options.js';

/** What a switch and a checkbox share: on or off, by press, Space or Enter. */
class Toggle extends Light {
  static observedAttributes = ['checked', 'disabled', 'label'];

  make() {
    this.setAttribute('role', this.constructor.role);
    const mark = document.createElement('span');
    mark.className = 'ak-mark';
    mark.setAttribute('aria-hidden', 'true');
    mark.innerHTML = this.constructor.mark;
    this.prepend(mark);
    this.addEventListener('click', () => {
      if (this.disabled) return;
      this.checked = !this.checked;
      fire(this, 'change', this.checked);
    });
    this.addEventListener('keydown', (e) => {
      if (e.key !== ' ' && e.key !== 'Enter') return;
      e.preventDefault();
      this.click();
    });
    this.update();
  }

  update() {
    this.setAttribute('aria-checked', String(this.checked));
    this.setAttribute('aria-disabled', String(this.disabled));
    this.tabIndex = this.disabled ? -1 : 0;
    const label = this.getAttribute('label');
    if (label) this.setAttribute('aria-label', label);
    else this.removeAttribute('aria-label');
  }

  get checked() { return this.hasAttribute('checked'); }
  set checked(on) { this.toggleAttribute('checked', !!on); }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }
}

const toggleParts = {
  attributes: [
    { name: 'checked', type: 'boolean', description: 'It is on.' },
    { name: 'disabled', type: 'boolean', description: 'It cannot be changed.' },
    { name: 'label', type: 'string', description: 'The accessible name, for one without text inside (in a settings row, where the row says what it is).' },
  ],
  properties: [
    { name: 'checked', type: 'boolean', description: 'On or off.' },
    { name: 'disabled', type: 'boolean', description: 'Whether it can be changed.' },
  ],
  events: [{ name: 'change', detail: 'boolean', description: 'The user changed it. The detail is the new state.' }],
  keyboard: 'Tab reaches it. Space or Enter changes it.',
};

export class Switch extends Toggle {
  static role = 'switch';
  static mark = '';
  static describe = {
    ...plain,
    tag: 'ak-switch',
    purpose: 'A setting that is on or off and takes effect at once.',
    ...toggleParts,
    states: ['off', 'on', 'disabled', 'with text', 'in a row'],
    example: '<ak-switch checked>Record sound</ak-switch>',
  };
}

export class Check extends Toggle {
  static role = 'checkbox';
  static mark = icon('check');
  static describe = {
    ...plain,
    tag: 'ak-check',
    purpose: 'One of several things that can each be chosen, or an agreement, saved with the rest of a form.',
    ...toggleParts,
    states: ['off', 'on', 'disabled'],
    example: '<ak-check checked>Keep the file after sending</ak-check>',
  };
}

/** What a segmented control and a radio group share: one of a few, arrow keys move the choice. */
class OneOf extends Light {
  static observedAttributes = ['value', 'disabled', 'label'];
  #options = [];

  make() {
    const written = readOptions(this);
    if (written.length) this.#options = written; // otherwise the ones set before it entered the page stay
    this.setAttribute('role', this.kind === 'tabs' ? 'tablist' : 'radiogroup');
    this.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-at]');
      if (b && this.contains(b)) this.#choose(Number(b.dataset.at), false);
    });
    this.addEventListener('keydown', (e) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      const now = this.#options.findIndex((o) => o.value === this.value);
      let to = -1;
      if (step) to = nextEnabled(this.#options, now < 0 ? (step > 0 ? -1 : 0) : now, step);
      else if (e.key === 'Home') to = nextEnabled(this.#options, -1, 1);
      else if (e.key === 'End') to = nextEnabled(this.#options, 0, -1);
      else return;
      e.preventDefault();
      if (to >= 0) this.#choose(to, true);
    });
    this.render();
  }

  #choose(at, focus) {
    const o = this.#options[at];
    if (!o || o.disabled || this.hasAttribute('disabled')) return;
    const changed = o.value !== this.value;
    // A press on an option gives it the focus; that must outlive the buttons being built again.
    if (this.contains(document.activeElement)) focus = true;
    this.value = o.value;
    if (focus) this.querySelector(`button[data-at="${at}"]`)?.focus();
    if (changed) fire(this, 'change', o.value);
  }

  /** Builds the buttons. The one chosen takes the focus of Tab; the arrow keys reach the others. */
  render() {
    const value = this.value;
    const off = this.hasAttribute('disabled');
    const role = this.kind === 'tabs' ? 'tab' : 'radio';
    const state = this.kind === 'tabs' ? 'aria-selected' : 'aria-checked';
    const first = this.#options.some((o) => o.value === value) ? -1 : nextEnabled(this.#options, -1, 1);
    this.innerHTML = this.before() + this.#options.map((o, i) => {
      const on = o.value === value;
      return `<button type="button" role="${role}" data-at="${i}" ${state}="${on}" tabindex="${on || i === first ? 0 : -1}"${o.disabled || off ? ' disabled' : ''}${this.kind === 'tabs' && o.panel ? ` id="${o.panel}-tab" aria-controls="${o.panel}"` : ''}>${this.inside(o)}</button>`;
    }).join('');
    const label = this.getAttribute('label');
    if (label) this.setAttribute('aria-label', label);
    this.painted();
  }

  before() { return ''; }
  inside(o) { return `${o.icon ? icon(o.icon) : ''}<span>${esc(o.label)}</span>`; }
  painted() {}
  update() { this.render(); }

  get value() { return this.getAttribute('value'); }
  set value(v) {
    if (v === null || v === undefined) this.removeAttribute('value');
    else this.setAttribute('value', String(v));
  }
  get options() { return this.#options; }
  set options(list) {
    this.#options = cleanOptions(list);
    this.render();
  }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }
}

const oneOfParts = {
  attributes: [
    { name: 'value', type: 'string', description: 'The value of the chosen option.' },
    { name: 'disabled', type: 'boolean', description: 'Nothing can be chosen.' },
    { name: 'label', type: 'string', description: 'The accessible name of the group.' },
  ],
  properties: [
    { name: 'value', type: 'string | null', description: 'The value of the chosen option.' },
    { name: 'options', type: '{ value, label, disabled?, icon? }[] | string[]', description: 'The choices. Set it when they are not written as <option> children, or change later.' },
    { name: 'disabled', type: 'boolean', description: 'Whether something can be chosen.' },
  ],
  events: [{ name: 'change', detail: 'string', description: 'The user chose another option. The detail is its value.' }],
  keyboard: 'Tab reaches the chosen option. The arrow keys, Home and End choose another one.',
};

export class Seg extends OneOf {
  #thumb = null;
  #watch = null;
  kind = 'seg';

  before() { return '<i class="ak-thumb" aria-hidden="true"></i>'; }

  /** Moves the thumb under the chosen option. The first time it is put there without moving. */
  painted() {
    this.#thumb = this.querySelector('.ak-thumb');
    this.classList.remove('ak-ready');
    this.place();
    this.#thumb.offsetWidth; // the browser must know where the thumb is before it may slide
    this.classList.add('ak-ready');
    if (!this.#watch && globalThis.ResizeObserver) {
      this.#watch = new ResizeObserver(() => this.place());
      this.#watch.observe(this);
    }
  }

  place() {
    const on = this.querySelector('button[aria-checked="true"], button[aria-selected="true"]');
    if (!this.#thumb) return;
    this.#thumb.hidden = !on;
    if (!on) return;
    this.#thumb.style.width = `${on.offsetWidth}px`;
    this.#thumb.style.transform = `translateX(${on.offsetLeft}px)`;
  }

  /** Only the chosen state changes when the value does, so the thumb can slide. */
  update(name) {
    if (name !== 'value' || !this.#thumb) return this.render();
    const state = this.kind === 'tabs' ? 'aria-selected' : 'aria-checked';
    const known = this.options.some((o) => o.value === this.value);
    this.querySelectorAll('button[data-at]').forEach((b, i) => {
      const on = this.options[i].value === this.value;
      b.setAttribute(state, String(on));
      b.tabIndex = on || (!known && i === 0) ? 0 : -1;
    });
    this.place();
  }

  static describe = {
    ...plain,
    tag: 'ak-seg',
    purpose: 'One of two to five choices that are all visible, such as a mode or a view.',
    ...oneOfParts,
    states: ['chosen', 'nothing chosen', 'with a disabled option', 'with icons', 'disabled', 'compact'],
    example: '<ak-seg value="h264" label="Codec"><option value="h264">H.264</option><option value="h265">H.265</option><option value="jpeg">MJPEG</option></ak-seg>',
  };
}

export class Radio extends OneOf {
  kind = 'radio';
  inside(o) { return `<i class="ak-ring" aria-hidden="true"></i><span>${esc(o.label)}</span>`; }

  static describe = {
    ...plain,
    tag: 'ak-radio',
    purpose: 'One of a few choices, each on its own line, where the names are too long for a segmented control.',
    ...oneOfParts,
    states: ['chosen', 'nothing chosen', 'with a disabled option', 'disabled'],
    example: '<ak-radio value="motion" label="Record"><option value="always">All the time</option><option value="motion">While something moves</option><option value="never">Never</option></ak-radio>',
  };
}

/** Views of which one is shown, chosen in a bar above them. */
export class Tabs extends Light {
  static observedAttributes = ['value', 'label'];
  #bar = null;
  #panels = [];

  make() {
    this.#panels = [...this.querySelectorAll(':scope > section')];
    const options = this.#panels.map((p, i) => {
      if (!p.id) p.id = uid('panel');
      p.setAttribute('role', 'tabpanel');
      p.setAttribute('aria-labelledby', `${p.id}-tab`);
      p.tabIndex = 0;
      return { value: p.getAttribute('name') || String(i), label: p.getAttribute('label') || `Tab ${i + 1}`, icon: p.getAttribute('icon') || '', disabled: p.hasAttribute('disabled'), panel: p.id };
    });
    if (!options.some((o) => o.value === this.value)) this.setAttribute('value', options[0]?.value ?? '');
    this.#bar = document.createElement('ak-seg');
    this.#bar.kind = 'tabs';
    this.#bar.setAttribute('value', this.value);
    if (this.getAttribute('label')) this.#bar.setAttribute('label', this.getAttribute('label'));
    this.prepend(this.#bar);
    this.#bar.options = options;
    this.#bar.addEventListener('change', (e) => {
      e.stopPropagation();
      this.value = e.detail;
      fire(this, 'change', e.detail);
    });
    this.#show(false);
  }

  #show(moving) {
    const options = this.#bar.options;
    this.#panels.forEach((p, i) => {
      const on = options[i].value === this.value;
      if (on && p.hidden && moving) {
        p.classList.remove('in');
        p.offsetWidth; // the browser must see the class gone before it comes back
        p.classList.add('in');
      }
      p.hidden = !on;
    });
  }

  update(name) {
    if (!this.#bar) return; // still being made
    if (name === 'label') return this.#bar.setAttribute('label', this.getAttribute('label') || '');
    this.#bar.value = this.value;
    this.#show(true);
  }

  get value() { return this.getAttribute('value'); }
  set value(v) { this.setAttribute('value', String(v)); }

  static describe = {
    ...plain,
    tag: 'ak-tabs',
    purpose: 'Several views in the same place, one shown at a time. Each view is a <section> with a label.',
    attributes: [
      { name: 'value', type: 'string', description: 'The name of the shown section; without names, its position from 0. The first one when missing.' },
      { name: 'label', type: 'string', description: 'The accessible name of the bar.' },
    ],
    properties: [{ name: 'value', type: 'string', description: 'The name of the shown section.' }],
    events: [{ name: 'change', detail: 'string', description: 'The user went to another section. The detail is its name.' }],
    slots: [{ name: '(children)', description: 'One <section name="..." label="..."> per view. `icon` adds an icon to its tab, `disabled` greys it.' }],
    states: ['first section', 'another section', 'with a disabled section'],
    keyboard: 'Tab reaches the chosen tab, then the shown section. The arrow keys, Home and End go to another tab.',
    example: '<ak-tabs><section name="stream" label="Stream">...</section><section name="rules" label="Rules">...</section></ak-tabs>',
  };
}

define('ak-switch', Switch);
define('ak-check', Check);
define('ak-seg', Seg);
define('ak-radio', Radio);
define('ak-tabs', Tabs);
