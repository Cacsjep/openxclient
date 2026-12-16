// Controls that open a list beside them: select and menu.
import { Light, define, esc, fire, plain, uid } from '../core/dom.js';
import { icon } from '../core/icons.js';
import { openPopup } from '../core/popup.js';
import { readOptions, cleanOptions, nextEnabled } from './options.js';
import { caption } from './field.js';

/**
 * What a select and a menu share: a button, a list in a popup, and the keys that move in it.
 * The focus stays on the button; the list says which entry is active.
 */
class Drop extends Light {
  #options = [];
  #button = null;
  #list = null;
  #shut = null; // closes the popup while it is open
  #active = -1;
  #typed = '';
  #typedAt = 0;
  #spent = false; // the Space that is down was used inside the list

  make() {
    const written = readOptions(this);
    if (written.length) this.#options = written; // otherwise the ones set before it entered the page stay
    const id = uid('list');
    this.innerHTML = this.frame(id);
    this.#button = this.querySelector('button');
    this.#list = this.querySelector('.ak-list');
    this.#button.addEventListener('click', () => (this.#shut ? this.close() : this.open()));
    this.#button.addEventListener('keydown', (e) => this.#key(e));
    // Space presses a button when the key comes up; a Space that chose an entry must not open the list again.
    this.#button.addEventListener('keyup', (e) => {
      if (e.key === ' ' && this.#spent) e.preventDefault();
      this.#spent = false;
    });
    this.#button.addEventListener('blur', () => this.close());
    this.#list.addEventListener('pointerdown', (e) => e.preventDefault()); // the focus stays on the button
    this.#list.addEventListener('pointermove', (e) => {
      const o = e.target.closest('[data-at]');
      if (o) this.#activate(Number(o.dataset.at), false);
    });
    this.#list.addEventListener('click', (e) => {
      const o = e.target.closest('[data-at]');
      if (o) this.#take(Number(o.dataset.at));
    });
    this.paint();
  }

  disconnectedCallback() { this.close(); }

  get button() { return this.#button; }
  get isOpen() { return !!this.#shut; }

  /** Opens the list. */
  open() {
    if (this.#shut || this.hasAttribute('disabled') || !this.#button) return;
    this.#list.innerHTML = this.#options.length
      ? this.#options.map((o, i) => `<div class="ak-opt${o.danger ? ' danger' : ''}" role="${this.itemRole}" id="${this.#list.id}-${i}" data-at="${i}"${o.disabled ? ' aria-disabled="true"' : ''}${this.itemRole === 'option' ? ` aria-selected="${o.value === this.chosen}"` : ''}>${o.icon ? icon(o.icon) : '<i></i>'}<span>${esc(o.label)}</span>${this.itemRole === 'option' && o.value === this.chosen ? icon('check', 'ak-tick') : ''}</div>`).join('')
      : '<div class="ak-none">Nothing to choose</div>';
    this.#list.classList.toggle('ak-icons', this.#options.some((o) => o.icon));
    this.#shut = openPopup(this.#list, this.#button, { match: this.itemRole === 'option', align: this.getAttribute('align') === 'end' ? 'end' : 'start', onClose: () => this.#closed() });
    this.#button.setAttribute('aria-expanded', 'true');
    const at = this.#options.findIndex((o) => o.value === this.chosen && !o.disabled);
    this.#activate(at >= 0 ? at : nextEnabled(this.#options, -1, 1), true);
    fire(this, 'open');
  }

  /** Closes the list without choosing. */
  close() {
    if (!this.#shut) return;
    this.#shut();
    this.#closed();
  }

  #closed() {
    if (!this.#shut) return;
    this.#shut = null;
    this.#active = -1;
    this.#button.setAttribute('aria-expanded', 'false');
    this.#button.removeAttribute('aria-activedescendant');
    fire(this, 'close');
  }

  #activate(at, scroll) {
    if (at === this.#active || at < 0 || this.#options[at]?.disabled) return;
    this.#list.querySelector('.on')?.classList.remove('on');
    this.#active = at;
    const o = this.#list.querySelector(`[data-at="${at}"]`);
    if (!o) return;
    o.classList.add('on');
    this.#button.setAttribute('aria-activedescendant', o.id);
    if (scroll) o.scrollIntoView({ block: 'nearest' });
  }

  #take(at) {
    const o = this.#options[at];
    if (!o || o.disabled) return;
    this.close();
    this.took(o);
  }

  #key(e) {
    const open = !!this.#shut;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) return this.open();
      this.#activate(nextEnabled(this.#options, this.#active, e.key === 'ArrowDown' ? 1 : -1), true);
    } else if (e.key === 'Home' || e.key === 'End') {
      if (!open) return;
      e.preventDefault();
      this.#activate(e.key === 'Home' ? nextEnabled(this.#options, -1, 1) : nextEnabled(this.#options, 0, -1), true);
    } else if (e.key === 'Enter' || e.key === ' ') {
      if (!open) return; // the button's own click opens it
      e.preventDefault();
      this.#spent = e.key === ' ';
      if (e.key === ' ' && this.#typed && Date.now() - this.#typedAt < 700) return this.#type(' ');
      this.#take(this.#active);
    } else if (e.key === 'Tab') {
      this.close();
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      this.#type(e.key);
    }
  }

  /** Letters typed one after the other go to the first entry that starts with them. */
  #type(letter) {
    const now = Date.now();
    this.#typed = (now - this.#typedAt < 700 ? this.#typed : '') + letter.toLowerCase();
    this.#typedAt = now;
    const at = this.#options.findIndex((o) => !o.disabled && o.label.toLowerCase().startsWith(this.#typed));
    if (at < 0) return;
    if (this.#shut) this.#activate(at, true);
    else this.typedClosed(this.#options[at]);
  }

  typedClosed() {}

  get options() { return this.#options; }
  set options(list) {
    this.#options = cleanOptions(list);
    this.close();
    if (this.#button) this.paint();
  }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(on) { this.toggleAttribute('disabled', !!on); }
  focus() { this.#button?.focus(); }
}

export class Select extends Drop {
  static observedAttributes = ['value', 'label', 'placeholder', 'disabled'];
  itemRole = 'option';

  frame(id) {
    return `${caption(this.getAttribute('label'))}<button class="ak-fb ak-sel" type="button" role="combobox" aria-haspopup="listbox" aria-expanded="false" aria-controls="${id}"><span class="ak-sv"></span>${icon('down', 'ak-chev')}</button><div class="ak-list" id="${id}" role="listbox" popover="manual"></div>`;
  }

  get chosen() { return this.value; }

  took(o) {
    if (o.value === this.value) return;
    this.value = o.value;
    fire(this, 'change', o.value);
  }

  /** With the list closed, typing chooses at once, as a native select does. */
  typedClosed(o) { this.took(o); }

  paint() {
    const o = this.options.find((x) => x.value === this.value);
    const text = this.querySelector('.ak-sv');
    text.textContent = o ? o.label : this.getAttribute('placeholder') || 'Choose';
    text.classList.toggle('ak-ph', !o);
    this.button.disabled = this.hasAttribute('disabled');
    const label = this.getAttribute('label');
    this.button.setAttribute('aria-label', label ? `${label}: ${text.textContent}` : text.textContent);
    const l = this.querySelector('.ak-fl');
    if (l) l.textContent = label || '';
  }

  update() {
    if (this.hasAttribute('disabled')) this.close();
    this.paint();
  }

  get value() { return this.getAttribute('value'); }
  set value(v) {
    if (v === null || v === undefined) this.removeAttribute('value');
    else this.setAttribute('value', String(v));
  }

  static describe = {
    ...plain,
    tag: 'ak-select',
    purpose: 'One of many choices, or of choices that are read from the camera, shown in a list that opens.',
    attributes: [
      { name: 'value', type: 'string', description: 'The value of the chosen option.' },
      { name: 'label', type: 'string', description: 'The caption above. Inside a settings row it is not shown but still names the control.' },
      { name: 'placeholder', type: 'string', default: 'Choose', description: 'Shown while nothing is chosen.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be opened.' },
    ],
    properties: [
      { name: 'value', type: 'string | null', description: 'The value of the chosen option.' },
      { name: 'options', type: '{ value, label, disabled?, icon? }[] | string[]', description: 'The choices. Set it when they are not written as <option> children, or change later.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be opened.' },
    ],
    methods: [
      { name: 'open()', description: 'Opens the list.' },
      { name: 'close()', description: 'Closes the list without choosing.' },
      { name: 'focus()', description: 'Puts the focus on it.' },
    ],
    events: [
      { name: 'change', detail: 'string', description: 'The user chose another option. The detail is its value.' },
      { name: 'open', description: 'The list opened.' },
      { name: 'close', description: 'The list closed.' },
    ],
    states: ['nothing chosen', 'chosen', 'open', 'with a disabled option', 'no options', 'disabled', 'compact'],
    keyboard: 'Tab reaches it. Enter, Space or an arrow key opens the list; arrows, Home and End move; Enter or Space chooses; Escape closes. Typing letters goes to the option that starts with them.',
    example: '<ak-select label="Resolution" value="1080"><option value="2160">3840 x 2160</option><option value="1080">1920 x 1080</option><option value="720">1280 x 720</option></ak-select>',
  };
}

export class Menu extends Drop {
  static observedAttributes = ['label', 'icon', 'text', 'align', 'disabled'];
  itemRole = 'menuitem';
  chosen = null;

  frame(id) {
    return `<button class="pill ${this.hasAttribute('text') ? '' : 'icon'}" type="button" aria-haspopup="menu" aria-expanded="false" aria-controls="${id}"></button><div class="ak-list" id="${id}" role="menu" popover="manual"></div>`;
  }

  took(o) { fire(this, 'select', o.value); }

  paint() {
    const b = this.button;
    const text = this.getAttribute('text');
    b.innerHTML = `${icon(this.getAttribute('icon') || 'more')}${text ? `<span>${esc(text)}</span>` : ''}`;
    b.classList.toggle('icon', !text);
    b.classList.toggle('lead', !!text);
    b.setAttribute('aria-label', this.getAttribute('label') || text || 'More');
    b.disabled = this.hasAttribute('disabled');
    // The button follows the size classes written on the element: small, tiny.
    for (const size of ['small', 'tiny']) b.classList.toggle(size, this.classList.contains(size));
  }

  update() {
    if (this.hasAttribute('disabled')) this.close();
    this.paint();
  }

  static describe = {
    ...plain,
    tag: 'ak-menu',
    purpose: 'A button that opens a short list of things to do with what is beside it.',
    attributes: [
      { name: 'label', type: 'string', default: 'More', description: 'The accessible name of the button.' },
      { name: 'icon', type: 'string', default: 'more', description: 'The name of the icon on the button.' },
      { name: 'text', type: 'string', description: 'A word on the button beside the icon.' },
      { name: 'align', type: '"start" | "end"', default: 'start', description: 'Which edge of the button the list lines up with.' },
      { name: 'disabled', type: 'boolean', description: 'It cannot be opened.' },
    ],
    properties: [
      { name: 'options', type: '{ value, label, disabled?, icon?, danger? }[]', description: 'The entries. Set it when they are not written as <option> children, or change later.' },
      { name: 'disabled', type: 'boolean', description: 'Whether it can be opened.' },
    ],
    methods: [
      { name: 'open()', description: 'Opens the list.' },
      { name: 'close()', description: 'Closes the list.' },
    ],
    events: [
      { name: 'select', detail: 'string', description: 'The user chose an entry. The detail is its value.' },
      { name: 'open', description: 'The list opened.' },
      { name: 'close', description: 'The list closed.' },
    ],
    slots: [{ name: '(children)', description: 'One <option value="..."> per entry. `icon` adds an icon, `danger` marks one that deletes, `disabled` greys it. The class "small" or "tiny" on the element sizes the button.' }],
    states: ['closed', 'open', 'with icons', 'with a dangerous entry', 'with a word on the button', 'disabled'],
    keyboard: 'Tab reaches the button. Enter, Space or an arrow key opens the list; arrows, Home and End move; Enter or Space chooses; Escape closes. Typing letters goes to the entry that starts with them.',
    example: '<ak-menu label="More for this recording"><option value="download" icon="copy">Download</option><option value="delete" icon="trash" danger>Delete</option></ak-menu>',
  };
}

define('ak-select', Select);
define('ak-menu', Menu);
