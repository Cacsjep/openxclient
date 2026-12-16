// Small helpers every element uses. This module is also imported by Node for the docs, so
// nothing here touches the page at import time.

/** The class to extend. In Node it is an empty class, so a component file can be imported for its description. */
export const Base = globalThis.HTMLElement ?? class {};

/** Registers a tag once. Does nothing outside a browser. */
export function define(tag, cls) {
  if (globalThis.customElements && !customElements.get(tag)) customElements.define(tag, cls);
}

/** A stylesheet for shadow roots, made on first use. The camera's policy forbids inline styles and scripts; this is allowed. */
export function sheet(css) {
  let made = null;
  return () => {
    if (!made) {
      made = new CSSStyleSheet();
      made.replaceSync(css);
    }
    return made;
  };
}

/** Text made safe for HTML. */
export function esc(text) {
  return String(text ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
}

/** Sends a DOM event that also leaves a shadow root. */
export function fire(el, name, detail) {
  return el.dispatchEvent(new CustomEvent(name, { detail, bubbles: true, composed: true }));
}

let ids = 0;
/** An id that is unique on the page. */
export const uid = (word) => `ak-${word}-${++ids}`;

/**
 * The class of an element without a shadow root. `make()` builds its inside once, when it first
 * enters the page; `update(name, value)` runs when an observed attribute changes after that.
 */
export class Light extends Base {
  #made = false;
  connectedCallback() {
    if (this.#made) return;
    this.#made = true;
    this.make();
  }
  attributeChangedCallback(name, before, now) {
    if (this.#made && before !== now) this.update?.(name, now);
  }
  /** A boolean attribute as a property. */
  flag(name, on) {
    if (on === undefined) return this.hasAttribute(name);
    this.toggleAttribute(name, !!on);
    return !!on;
  }
}

/** The description fields every element shares, so each file only writes what is its own. */
export const plain = { kind: 'element', level: 'viewer', crate: 'none', routes: [], properties: [], methods: [], events: [], slots: [], parts: [] };
