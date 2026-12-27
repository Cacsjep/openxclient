// Things that lie over the page: dialog, confirm, toast, tooltip, and the button pressed twice.
import { Light, define, esc, fire, plain, uid } from '../core/dom.js';
import { icon } from '../core/icons.js';
import { openPopup } from '../core/popup.js';

export class Dialog extends Light {
  static observedAttributes = ['open', 'label', 'fixed'];
  #dialog = null;

  make() {
    const id = uid('dialog');
    const foot = [...this.querySelectorAll(':scope > [slot="foot"]')];
    const body = [...this.childNodes].filter((n) => !foot.includes(n));
    const d = (this.#dialog = document.createElement('dialog'));
    d.className = 'ak-dialog';
    d.setAttribute('aria-labelledby', id);
    d.innerHTML = `<header><h2 id="${id}"></h2><button class="pill small icon" type="button" data-close aria-label="Close">${icon('close')}</button></header><div class="ak-body"></div><footer></footer>`;
    d.querySelector('.ak-body').append(...body);
    d.querySelector('footer').append(...foot);
    d.querySelector('footer').hidden = !foot.length;
    this.append(d);
    // A press on the dark around the dialog closes it, but not one that began inside (selecting text).
    let downOutside = false;
    d.addEventListener('pointerdown', (e) => { downOutside = e.target === d; });
    d.addEventListener('click', (e) => {
      const b = e.target.closest('[data-close]');
      if (b) return this.close(b.getAttribute('data-close') || b.value || '');
      if (e.target === d && downOutside && !this.hasAttribute('fixed')) this.close();
    });
    d.addEventListener('cancel', (e) => {
      if (this.hasAttribute('fixed')) e.preventDefault();
    });
    d.addEventListener('close', () => {
      // This arrives a moment after the closing; the dialog may have been opened again by then.
      if (!d.open) this.removeAttribute('open');
      fire(this, 'close', d.returnValue);
    });
    this.#paint();
    if (this.hasAttribute('open')) this.#show();
  }

  #paint() {
    this.#dialog.querySelector('h2').textContent = this.getAttribute('label') || '';
    this.#dialog.querySelector('header > button').hidden = this.hasAttribute('fixed');
  }

  #show() {
    if (this.#dialog.open) return;
    this.#dialog.returnValue = '';
    this.#dialog.showModal();
    fire(this, 'open');
  }

  update(name) {
    if (name !== 'open') return this.#paint();
    if (this.hasAttribute('open')) this.#show();
    else if (this.#dialog.open) this.#dialog.close();
  }

  /** Opens it over everything else. The focus goes inside and returns when it closes. */
  open() { this.setAttribute('open', ''); }
  /** Closes it. `result` is given to the close event. */
  close(result = '') {
    if (this.#dialog?.open) this.#dialog.close(result);
    else this.removeAttribute('open');
  }
  get isOpen() { return !!this.#dialog?.open; }

  static describe = {
    ...plain,
    tag: 'ak-dialog',
    purpose: 'Something that must be answered or finished before the page goes on, over everything else.',
    attributes: [
      { name: 'open', type: 'boolean', description: 'It is shown.' },
      { name: 'label', type: 'string', description: 'The title.' },
      { name: 'fixed', type: 'boolean', description: 'It closes only by its own buttons: no close button, not by Escape, not by a press beside it.' },
    ],
    properties: [{ name: 'isOpen', type: 'boolean', readonly: true, description: 'Whether it is shown.' }],
    methods: [
      { name: 'open()', description: 'Shows it. The focus goes inside and returns to where it was when it closes.' },
      { name: 'close(result)', description: 'Closes it. The result is the detail of the close event.' },
    ],
    events: [
      { name: 'open', description: 'It opened.' },
      { name: 'close', detail: 'string', description: 'It closed. The detail is the result: the `data-close` value of the button that closed it, or empty.' },
    ],
    slots: [
      { name: '(children)', description: 'What it says and asks.' },
      { name: 'foot', description: 'Buttons at the bottom: children with slot="foot". A button with `data-close="result"` closes the dialog with that result.' },
    ],
    states: ['closed', 'open', 'with buttons', 'fixed'],
    keyboard: 'Tab stays inside while it is open. Escape closes it, unless it is fixed.',
    example: '<ak-dialog label="Rename"><ak-field label="Name"></ak-field><button slot="foot" class="pill" data-close>Cancel</button><button slot="foot" class="pill primary" data-close="save">Save</button></ak-dialog>',
  };
}

/**
 * Asks a question with two answers. Resolves to true for the confirming one.
 * `danger` paints the confirming button red; use it for what cannot be undone.
 */
export function confirmDialog(question, { title = 'Are you sure?', ok = 'OK', cancel = 'Cancel', danger = false } = {}) {
  return new Promise((done) => {
    const d = document.createElement('ak-dialog');
    d.setAttribute('label', title);
    d.innerHTML = `<p class="ak-ask">${esc(question)}</p><button slot="foot" class="pill" type="button" data-close>${esc(cancel)}</button><button slot="foot" class="pill ${danger ? 'danger' : 'primary'}" type="button" data-close="ok">${esc(ok)}</button>`;
    d.addEventListener('close', (e) => {
      done(e.detail === 'ok');
      setTimeout(() => d.remove(), 400); // after it has faded
    });
    document.body.append(d);
    d.open();
  });
}

// ---------- a button that must be pressed twice

const armed = new WeakMap();

function disarm(b) {
  const was = armed.get(b);
  if (!was) return;
  clearTimeout(was.timer);
  armed.delete(b);
  b.replaceChildren(...was.nodes);
  b.classList.remove('ak-armed');
  if (was.label === null) b.removeAttribute('aria-label');
  else b.setAttribute('aria-label', was.label);
}

function arm(b) {
  const text = b.getAttribute('data-confirm') || 'Press again';
  const was = { nodes: [...b.childNodes], label: b.getAttribute('aria-label'), timer: setTimeout(() => disarm(b), 3000) };
  armed.set(b, was);
  b.textContent = text;
  b.setAttribute('aria-label', text);
  b.classList.add('ak-armed');
}

/**
 * Makes every button with `data-confirm="Really delete?"` ask before it acts: the first press
 * shows the question on the button for three seconds, the second one counts.
 * Runs once, when the kit is imported.
 */
function watchPresses() {
  document.addEventListener('click', (e) => {
    const b = e.target.closest?.('[data-confirm]');
    if (!b) return;
    if (armed.has(b)) return disarm(b); // the second press goes through
    e.preventDefault();
    e.stopImmediatePropagation();
    arm(b);
  }, true);
  document.addEventListener('focusout', (e) => {
    if (armed.has(e.target)) disarm(e.target);
  });
}

// ---------- toasts

let toasts = null;

/**
 * Shows a short message at the bottom of the page. Returns a function that takes it away.
 * - `kind`: "ok", "warn" or "bad" colours the dot; "bad" stays twice as long and is read out at once.
 * - `action`: { label, run } adds a button, for example to undo.
 * - `stay`: milliseconds; 0 keeps it until it is closed.
 */
export function toast(text, { kind = '', action = null, stay } = {}) {
  if (!toasts) {
    toasts = document.createElement('div');
    toasts.className = 'ak-toasts';
    toasts.popover = 'manual';
    document.body.append(toasts);
  }
  // Shown again, it lies above a dialog that opened in between.
  if (toasts.matches(':popover-open')) toasts.hidePopover();
  toasts.showPopover();
  const t = document.createElement('div');
  t.className = `ak-toast ${kind}`;
  t.setAttribute('role', kind === 'bad' ? 'alert' : 'status');
  t.innerHTML = `<i aria-hidden="true"></i><span>${esc(text)}</span>${action ? `<button class="pill tiny" type="button" data-do="act">${esc(action.label)}</button>` : ''}<button class="ak-in" type="button" data-do="close" aria-label="Close">${icon('close')}</button>`;
  let gone = false;
  const leave = () => {
    if (gone) return;
    gone = true;
    clearTimeout(timer);
    t.classList.add('out');
    setTimeout(() => {
      t.remove();
      if (!toasts.children.length && toasts.matches(':popover-open')) toasts.hidePopover();
    }, 250);
  };
  t.addEventListener('click', (e) => {
    const b = e.target.closest('button[data-do]');
    if (!b) return;
    if (b.dataset.do === 'act') action.run();
    leave();
  });
  const time = stay ?? (kind === 'bad' ? 8000 : 4000);
  const timer = time ? setTimeout(leave, time) : null;
  toasts.append(t);
  while (toasts.children.length > 4) toasts.firstElementChild.remove();
  return leave;
}

// ---------- tooltips

/**
 * Shows the text of `data-tip` beside the element under the pointer (after half a second) or
 * with the keyboard focus (at once). Runs once, when the kit is imported.
 */
function watchTips() {
  let tip = null;
  let target = null;
  let shut = null;
  let timer = null;
  const hide = () => {
    clearTimeout(timer);
    if (shut) shut();
    shut = null;
    if (target) target.removeAttribute('aria-describedby');
    target = null;
  };
  const show = (el) => {
    if (!el.isConnected || !el.getAttribute('data-tip')) return;
    if (!tip) {
      tip = document.createElement('div');
      tip.className = 'ak-tip';
      tip.id = uid('tip');
      tip.setAttribute('role', 'tooltip');
      document.body.append(tip);
    }
    hide();
    target = el;
    tip.textContent = el.getAttribute('data-tip');
    el.setAttribute('aria-describedby', tip.id);
    // `data-tip-side="right"` on the element or around it (a bar that stands upright): the tip stands beside it, not over its neighbour.
    if (el.closest('[data-tip-side]')?.getAttribute('data-tip-side') === 'right') {
      const beside = { getBoundingClientRect() { const r = el.getBoundingClientRect(); const top = r.top + (r.height - tip.offsetHeight) / 2; return { left: r.right + 8, right: r.right + 8, width: 0, top, bottom: top, height: 0 }; } };
      shut = openPopup(tip, beside, { gap: 0, onClose: hide });
    } else shut = openPopup(tip, el, { side: 'top', align: 'center', gap: 8, onClose: hide });
  };
  document.addEventListener('pointerover', (e) => {
    const el = e.target.closest?.('[data-tip]');
    if (!el || el === target || e.pointerType === 'touch') return;
    clearTimeout(timer);
    timer = setTimeout(() => show(el), 500);
  });
  document.addEventListener('pointerout', (e) => {
    const el = e.target.closest?.('[data-tip]');
    if (el && !el.contains(e.relatedTarget)) hide();
  });
  document.addEventListener('focusin', (e) => {
    const el = e.target.closest?.('[data-tip]');
    if (el && e.target.matches(':focus-visible')) show(el);
  });
  // Only the element that shows the tip takes it away by losing the focus; any other focus change is not its business.
  document.addEventListener('focusout', (e) => {
    if (target && e.target.closest?.('[data-tip]') === target) hide();
  });
  document.addEventListener('pointerdown', hide, true);
}

if (globalThis.document) {
  watchPresses();
  watchTips();
}

define('ak-dialog', Dialog);
