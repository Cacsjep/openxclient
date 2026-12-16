// Things that show a state: icon, spinner, progress, empty view, banner, and the theme button.
import { Light, define, esc, fire, plain } from '../core/dom.js';
import { icon, iconNames } from '../core/icons.js';

export class Icon extends Light {
  static observedAttributes = ['name', 'label'];
  make() { this.update(); }
  update() {
    this.innerHTML = icon(this.getAttribute('name') || '');
    const label = this.getAttribute('label');
    if (label) { this.setAttribute('role', 'img'); this.setAttribute('aria-label', label); }
    else { this.removeAttribute('role'); this.removeAttribute('aria-label'); this.setAttribute('aria-hidden', 'true'); }
  }

  static describe = {
    ...plain,
    tag: 'ak-icon',
    purpose: 'One of the kit\'s icons, in the colour and size of the text around it.',
    attributes: [
      { name: 'name', type: 'string', description: `Which icon: ${iconNames.join(', ')}, spinner.` },
      { name: 'label', type: 'string', description: 'What it means, when it stands alone. Without it the icon is decoration and hidden from screen readers.' },
    ],
    states: ['every name', 'with a meaning'],
    keyboard: 'None: it takes no focus.',
    example: '<ak-icon name="warn" label="Warning"></ak-icon>',
  };
}

export class Spinner extends Light {
  static observedAttributes = ['label'];
  make() {
    this.setAttribute('role', 'status');
    this.innerHTML = `${icon('spinner')}<span></span>`;
    this.update();
  }
  update() {
    const label = this.getAttribute('label') || '';
    this.querySelector('span').textContent = label;
    this.setAttribute('aria-label', label || 'Working');
  }

  static describe = {
    ...plain,
    tag: 'ak-spinner',
    purpose: 'Something is being done and it is not known how long it takes.',
    attributes: [{ name: 'label', type: 'string', description: 'What is being done, shown beside it. Without it screen readers say "Working".' }],
    states: ['alone', 'with text'],
    keyboard: 'None: it takes no focus.',
    example: '<ak-spinner label="Reading the settings"></ak-spinner>',
  };
}

export class Progress extends Light {
  static observedAttributes = ['value', 'max', 'label'];
  make() {
    this.setAttribute('role', 'progressbar');
    this.innerHTML = '<i></i>';
    this.update();
  }
  update() {
    const max = Number(this.getAttribute('max')) || 100;
    const known = this.hasAttribute('value');
    const value = Math.max(0, Math.min(max, Number(this.getAttribute('value')) || 0));
    this.querySelector('i').style.width = known ? `${(value / max) * 100}%` : '';
    this.setAttribute('aria-valuemin', '0');
    this.setAttribute('aria-valuemax', String(max));
    if (known) this.setAttribute('aria-valuenow', String(value));
    else this.removeAttribute('aria-valuenow');
    this.setAttribute('aria-label', this.getAttribute('label') || 'Progress');
  }
  get value() { return this.hasAttribute('value') ? Number(this.getAttribute('value')) : null; }
  set value(n) {
    if (n === null || n === undefined) this.removeAttribute('value');
    else this.setAttribute('value', String(n));
  }

  static describe = {
    ...plain,
    tag: 'ak-progress',
    purpose: 'How far something is: an upload, an export. Without a value it shows that something runs.',
    attributes: [
      { name: 'value', type: 'number', description: 'How much is done. Without it the bar moves without an end.' },
      { name: 'max', type: 'number', default: '100', description: 'How much there is to do.' },
      { name: 'label', type: 'string', default: 'Progress', description: 'The accessible name: what is in progress.' },
    ],
    properties: [{ name: 'value', type: 'number | null', description: 'How much is done; null for unknown.' }],
    states: ['partly done', 'done', 'unknown'],
    keyboard: 'None: it takes no focus.',
    example: '<ak-progress value="40" label="Upload"></ak-progress>',
  };
}

export class Empty extends Light {
  static observedAttributes = ['icon', 'heading', 'text', 'kind'];
  make() {
    const own = [...this.childNodes];
    this.innerHTML = '<span class="ak-ei"></span><strong></strong><p></p><div class="ak-ea"></div>';
    this.querySelector('.ak-ea').append(...own);
    this.update();
  }
  update() {
    const kind = this.getAttribute('kind') || '';
    const name = this.getAttribute('icon') || (kind === 'error' ? 'warn' : kind === 'loading' ? 'spinner' : 'info');
    this.querySelector('.ak-ei').innerHTML = icon(name);
    this.querySelector('strong').textContent = this.getAttribute('heading') || '';
    const p = this.querySelector('p');
    p.textContent = this.getAttribute('text') || '';
    p.hidden = !p.textContent;
    const actions = this.querySelector('.ak-ea');
    actions.hidden = !actions.textContent.trim() && !actions.children.length;
    this.setAttribute('role', kind === 'error' ? 'alert' : 'status');
  }

  static describe = {
    ...plain,
    tag: 'ak-empty',
    purpose: 'Fills the place of a list or a view that has nothing to show: nothing there yet, being read, failed, or not allowed. Never leave such a place blank.',
    attributes: [
      { name: 'icon', type: 'string', description: 'The name of the icon. By default it follows the kind.' },
      { name: 'heading', type: 'string', description: 'What is the case, in a few words.' },
      { name: 'text', type: 'string', description: 'One sentence more: why, or what to do.' },
      { name: 'kind', type: '"" | "loading" | "error"', description: '"loading" shows a spinner; "error" shows a warning and is read out at once.' },
    ],
    slots: [{ name: '(children)', description: 'Buttons below the text, such as "Try again" or "Add the first one".' }],
    states: ['nothing there', 'being read', 'failed with a way to try again', 'not allowed'],
    keyboard: 'None of its own: the buttons inside are reached with Tab.',
    example: '<ak-empty heading="No recordings yet" text="They appear here once a rule has recorded something."></ak-empty>',
  };
}

export class Banner extends Light {
  static observedAttributes = ['kind', 'closable'];
  make() {
    const own = [...this.childNodes];
    this.innerHTML = `<span class="ak-bi"></span><div class="ak-bt"></div><button class="ak-in" type="button" aria-label="Close">${icon('close')}</button>`;
    this.querySelector('.ak-bt').append(...own);
    this.querySelector(':scope > button').addEventListener('click', () => {
      this.hidden = true;
      fire(this, 'close');
    });
    this.update();
  }
  update() {
    const kind = this.getAttribute('kind') || 'info';
    this.querySelector('.ak-bi').innerHTML = icon(kind === 'ok' ? 'check' : kind === 'info' ? 'info' : 'warn');
    this.querySelector(':scope > button').hidden = !this.hasAttribute('closable');
    this.setAttribute('role', kind === 'bad' ? 'alert' : 'status');
  }

  static describe = {
    ...plain,
    tag: 'ak-banner',
    purpose: 'A message that stays at its place as long as it is true: the camera is not reachable, a licence ends, a setting needs a restart.',
    attributes: [
      { name: 'kind', type: '"info" | "ok" | "warn" | "bad"', default: 'info', description: 'How serious it is. "bad" is read out at once.' },
      { name: 'closable', type: 'boolean', description: 'Adds a button that takes it away.' },
    ],
    events: [{ name: 'close', description: 'The user closed it.' }],
    slots: [{ name: '(children)', description: 'The message, and a button or link if there is something to do.' }],
    states: ['info', 'ok', 'warn', 'bad', 'closable', 'with a button'],
    keyboard: 'Tab reaches what is inside, then the close button.',
    example: '<ak-banner kind="warn">The SD card is almost full. <button class="pill tiny">Open storage</button></ak-banner>',
  };
}

export class Theme extends Light {
  static observedAttributes = ['store'];
  make() {
    this.innerHTML = '<button class="pill icon" type="button"></button>';
    const b = this.querySelector('button');
    for (const size of ['small', 'tiny']) b.classList.toggle(size, this.classList.contains(size));
    b.addEventListener('click', () => {
      this.value = this.value === 'light' ? 'dark' : 'light';
      try { localStorage.setItem(this.#key, this.value); } catch { /* storage is off */ }
      fire(this, 'change', this.value);
    });
    let saved = null;
    try { saved = localStorage.getItem(this.#key); } catch { /* storage is off */ }
    if (saved === 'light' || saved === 'dark') this.value = saved;
    else this.#paint();
  }
  get #key() { return this.getAttribute('store') || 'acapkit.theme'; }
  #paint() {
    const light = this.value === 'light';
    const b = this.querySelector('button');
    b.innerHTML = icon(light ? 'moon' : 'sun');
    b.setAttribute('aria-label', light ? 'Dark theme' : 'Light theme');
  }
  update() {}

  /** "light" or "dark", as the page is now. Setting it changes the page. */
  get value() { return document.documentElement.getAttribute('data-theme') === 'light' ? 'light' : 'dark'; }
  set value(theme) {
    if (theme === 'light') document.documentElement.setAttribute('data-theme', 'light');
    else document.documentElement.removeAttribute('data-theme');
    this.#paint();
  }

  static describe = {
    ...plain,
    tag: 'ak-theme',
    purpose: 'A button that changes between the dark and the light theme and remembers the choice in this browser.',
    attributes: [{ name: 'store', type: 'string', default: 'acapkit.theme', description: 'The name under which the choice is kept in the browser\'s storage.' }],
    properties: [{ name: 'value', type: '"light" | "dark"', description: 'The theme of the page. Setting it changes the page.' }],
    events: [{ name: 'change', detail: '"light" | "dark"', description: 'The user changed the theme.' }],
    slots: [{ name: '(class)', description: 'The class "small" or "tiny" on the element sizes the button.' }],
    states: ['dark', 'light'],
    keyboard: 'Tab reaches it. Space or Enter changes the theme.',
    example: '<ak-theme></ak-theme>',
  };
}

define('ak-icon', Icon);
define('ak-spinner', Spinner);
define('ak-progress', Progress);
define('ak-empty', Empty);
define('ak-banner', Banner);
define('ak-theme', Theme);
