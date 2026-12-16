// <ak-draw>: shapes over a picture. Points, lines with a direction, rectangles and polygons, drawn
// and changed with the pointer or the keyboard. Every coordinate is a fraction of the picture
// (0 to 1), so a shape means the same on every stream size. Put it in the overlay slot of
// <ak-live> and it lies on the picture exactly, also when that has bars or is zoomed.
import { Base, define, esc, fire, sheet } from '../core/dom.js';

const styles = sheet(`
  :host { position: absolute; inset: 0; display: block; --c: var(--accent); }
  :host([hidden]) { display: none; }
  :host([readonly]) { pointer-events: none; }
  svg { width: 100%; height: 100%; display: block; overflow: visible; outline: 0; touch-action: none; user-select: none; }
  svg.tool { cursor: crosshair; }
  .s { fill: color-mix(in srgb, var(--c) 16%, transparent); stroke: var(--c); stroke-width: 2; stroke-linejoin: round; cursor: move; transition: fill var(--t1) var(--ease); }
  .s.thin { fill: none; }
  .hit { fill: none; stroke: transparent; stroke-width: 16; cursor: move; }
  .dot { fill: var(--c); stroke: #fff; stroke-width: 2; cursor: move; }
  .on .s { stroke-width: 3; fill: color-mix(in srgb, var(--c) 26%, transparent); }
  .on .s.thin { fill: none; }
  .arrow { fill: var(--c); stroke: #000; stroke-opacity: 0.5; stroke-width: 1; cursor: pointer; }
  .h { fill: #fff; stroke: var(--c); stroke-width: 2; cursor: grab; }
  .h.mid { fill: var(--c); stroke: #fff; stroke-width: 1.5; opacity: 0.75; }
  .draft { fill: none; stroke: var(--c); stroke-width: 2; stroke-dasharray: 6 4; pointer-events: none; }
  text { fill: #fff; font: 600 12px var(--font); paint-order: stroke; stroke: rgba(0, 0, 0, 0.75); stroke-width: 3px; pointer-events: none; }
  g:focus, .h:focus { outline: 0; }
  g:focus-visible .s, g:focus-visible .dot { stroke: #fff; stroke-dasharray: 5 3; }
  .h:focus-visible { stroke: #fff; stroke-width: 3; }
`);

const NAMES = { point: 'Point', line: 'Line', rect: 'Rectangle', polygon: 'Polygon' };
const clamp = (n) => Math.max(0, Math.min(1, n));
const round = (n) => Math.round(n * 10000) / 10000;
const copy = (x) => JSON.parse(JSON.stringify(x));

/** The corners of a shape as [x, y] pairs. */
function corners(s) {
  if (s.type === 'point') return [[s.x, s.y]];
  if (s.type === 'rect') return [[s.x, s.y], [s.x + s.w, s.y], [s.x + s.w, s.y + s.h], [s.x, s.y + s.h]];
  return s.points;
}

/** Moves a shape as far as it can go without leaving the picture. */
function moved(s, dx, dy) {
  const pts = corners(s);
  const minX = Math.min(...pts.map((p) => p[0]));
  const maxX = Math.max(...pts.map((p) => p[0]));
  const minY = Math.min(...pts.map((p) => p[1]));
  const maxY = Math.max(...pts.map((p) => p[1]));
  dx = Math.max(-minX, Math.min(1 - maxX, dx));
  dy = Math.max(-minY, Math.min(1 - maxY, dy));
  const out = copy(s);
  if (s.type === 'point' || s.type === 'rect') { out.x = s.x + dx; out.y = s.y + dy; }
  else out.points = s.points.map(([x, y]) => [x + dx, y + dy]);
  return out;
}

export class Draw extends Base {
  static describe = {
    tag: 'ak-draw',
    purpose: 'Shapes over a picture: points, lines with a direction, rectangles and polygons. The user draws, moves and reshapes them; an app reads them as fractions of the picture, or only shows them.',
    level: 'viewer',
    crate: 'none',
    routes: [],
    attributes: [
      { name: 'tool', type: '"" | "point" | "line" | "rect" | "polygon"', description: 'What a press on a free place draws. Without it, shapes can only be changed.' },
      { name: 'readonly', type: 'boolean', description: 'Shapes are shown and nothing can be changed; presses go through to what lies below.' },
      { name: 'max', type: 'number', description: 'The most shapes there can be. Once reached, nothing new is drawn.' },
      { name: 'aspect', type: 'number', description: 'Width divided by height that rectangles keep, in pixels of the picture: 1 for a square, 1.778 for 16:9.' },
      { name: 'direction', type: 'boolean', description: 'New lines get a direction: an arrow across the line that a press turns around. For counting what crosses.' },
      { name: 'label', type: 'string', default: 'Shapes on the picture', description: 'The accessible name.' },
    ],
    properties: [
      { name: 'value', type: 'Shape[]', description: 'The shapes. { id, type: "point", x, y } | { id, type: "line", points: [[x, y], [x, y]], dir?: 1 | -1 | 0 } | { id, type: "rect", x, y, w, h } | { id, type: "polygon", points: [[x, y], ...] }. Each may carry `label` and `color`. All numbers are fractions of the picture.' },
      { name: 'selected', type: 'string | null', description: 'The id of the selected shape.' },
      { name: 'canUndo', type: 'boolean', readonly: true, description: 'Whether there is a step to take back.' },
      { name: 'canRedo', type: 'boolean', readonly: true, description: 'Whether a step that was taken back can be done again.' },
    ],
    methods: [
      { name: 'undo()', description: 'Takes the last change back.' },
      { name: 'redo()', description: 'Does again what was taken back.' },
      { name: 'remove(id)', description: 'Removes a shape; without an id, the selected one.' },
      { name: 'clear()', description: 'Removes all shapes.' },
    ],
    events: [
      { name: 'change', detail: 'Shape[]', description: 'The user finished a change: drew, moved, reshaped or removed something, or took a step back.' },
      { name: 'select', detail: 'string | null', description: 'Another shape was selected, or none.' },
    ],
    slots: [],
    parts: [],
    states: ['empty with a tool', 'with every kind of shape', 'one selected', 'drawing a polygon', 'read only', 'with labels and colours'],
    keyboard: 'Tab reaches each shape, then the corners of the selected one. Arrow keys move a shape or a corner (with Shift in larger steps). Delete removes it. D turns the direction of a line. Enter ends a polygon, Escape gives up drawing or deselects. Ctrl+Z takes back, Ctrl+Y does again.',
    example: '<ak-live><ak-draw slot="overlay" tool="polygon" max="4"></ak-draw></ak-live>',
  };

  static observedAttributes = ['tool', 'readonly', 'max', 'aspect', 'direction', 'label'];

  #svg = null;
  #shapes = [];
  #sel = null;
  #draft = null; // a polygon being drawn: { points, at: the pointer }
  #drag = null;
  #past = [];
  #future = [];
  #ids = 0;
  #w = 1;
  #h = 1;
  #watch = null;

  constructor() {
    super();
    const root = this.attachShadow({ mode: 'open' });
    root.adoptedStyleSheets = [styles()];
    root.innerHTML = '<svg role="group" tabindex="-1"></svg>';
    const svg = (this.#svg = root.querySelector('svg'));
    svg.addEventListener('pointerdown', (e) => this.#down(e));
    svg.addEventListener('pointermove', (e) => this.#move(e));
    svg.addEventListener('pointerup', (e) => this.#up(e));
    svg.addEventListener('pointercancel', (e) => this.#up(e));
    svg.addEventListener('dblclick', (e) => this.#twice(e));
    svg.addEventListener('keydown', (e) => this.#key(e));
    svg.addEventListener('focusin', (e) => {
      const g = e.target.closest('g[data-id]');
      if (g && !this.#drag) this.#select(g.dataset.id);
    });
  }

  connectedCallback() {
    if (!this.#watch && globalThis.ResizeObserver) {
      this.#watch = new ResizeObserver(() => this.#render());
      this.#watch.observe(this);
    }
    this.#render();
  }

  attributeChangedCallback(name) {
    if (name === 'tool') this.#draft = null;
    this.#render();
  }

  // ---------- what other code uses

  get value() { return copy(this.#shapes); }
  set value(list) {
    this.#shapes = (Array.isArray(list) ? copy(list) : []).filter((s) => NAMES[s.type]).map((s) => ({ ...s, id: s.id || this.#newId() }));
    for (const s of this.#shapes) { const n = Number(/^s(\d+)$/.exec(s.id)?.[1]); if (n > this.#ids) this.#ids = n; }
    this.#past = [];
    this.#future = [];
    this.#draft = null;
    if (!this.#shapes.some((s) => s.id === this.#sel)) this.#sel = null;
    this.#render();
  }
  get selected() { return this.#sel; }
  set selected(id) { this.#select(id); }
  get canUndo() { return this.#past.length > 0; }
  get canRedo() { return this.#future.length > 0; }

  undo() {
    if (!this.#past.length) return;
    this.#future.push(copy(this.#shapes));
    this.#shapes = this.#past.pop();
    this.#after();
  }

  redo() {
    if (!this.#future.length) return;
    this.#past.push(copy(this.#shapes));
    this.#shapes = this.#future.pop();
    this.#after();
  }

  remove(id = this.#sel) {
    if (!this.#shapes.some((s) => s.id === id)) return;
    this.#keep();
    this.#shapes = this.#shapes.filter((s) => s.id !== id);
    this.#after();
  }

  clear() {
    if (!this.#shapes.length) return;
    this.#keep();
    this.#shapes = [];
    this.#after();
  }

  // ---------- changes

  #newId() { return `s${++this.#ids}`; }
  #off() { return this.hasAttribute('readonly'); }
  #full() { return this.hasAttribute('max') && this.#shapes.length >= Number(this.getAttribute('max')); }
  #tool() { return this.#off() || this.#full() ? '' : this.getAttribute('tool') || ''; }

  /** Remembers the shapes as they are, before a change. */
  #keep(was = this.#shapes) {
    this.#past.push(copy(was));
    if (this.#past.length > 50) this.#past.shift();
    this.#future = [];
  }

  /** After a change that is finished: tidy the numbers, show, tell. */
  #after() {
    for (const s of this.#shapes) {
      if (s.type === 'point' || s.type === 'rect') { s.x = round(s.x); s.y = round(s.y); }
      if (s.type === 'rect') { s.w = round(s.w); s.h = round(s.h); }
      if (s.points) s.points = s.points.map(([x, y]) => [round(x), round(y)]);
    }
    if (!this.#shapes.some((s) => s.id === this.#sel)) this.#select(null);
    this.#render();
    fire(this, 'change', this.value);
  }

  #select(id) {
    id = this.#shapes.some((s) => s.id === id) ? id : null;
    if (id === this.#sel) return;
    this.#sel = id;
    this.#render();
    fire(this, 'select', id);
  }

  /** A pointer's place as fractions of the picture. */
  #at(e) {
    const r = this.#svg.getBoundingClientRect();
    return [clamp((e.clientX - r.left) / r.width), clamp((e.clientY - r.top) / r.height)];
  }

  #down(e) {
    if (this.#off() || e.button !== 0) return;
    const at = this.#at(e);
    const handle = e.target.closest('[data-h]');
    const flip = e.target.closest('[data-flip]');
    const g = e.target.closest('g[data-id]');
    if (this.#draft) {
      // A polygon grows by one corner per press; a press on its first corner ends it.
      const first = this.#draft.points[0];
      const near = Math.hypot((at[0] - first[0]) * this.#w, (at[1] - first[1]) * this.#h) < 12;
      if (near && this.#draft.points.length >= 3) return this.#finish();
      this.#draft.points.push(at);
      this.#draft.at = at;
      return this.#render();
    }
    if (flip) {
      const s = this.#shapes.find((x) => x.id === flip.dataset.flip);
      this.#keep();
      s.dir = s.dir === 1 ? -1 : s.dir === -1 ? 0 : 1;
      return this.#after();
    }
    this.#svg.setPointerCapture(e.pointerId);
    const was = copy(this.#shapes);
    if (handle) {
      const s = this.#shapes.find((x) => x.id === handle.dataset.id);
      let i = Number(handle.dataset.h);
      if (handle.dataset.mid) { s.points.splice(i + 1, 0, at); i += 1; } // a new corner on an edge
      this.#drag = { kind: 'corner', id: s.id, i, was, start: copy(s), changed: !!handle.dataset.mid };
    } else if (g) {
      this.#select(g.dataset.id);
      this.#drag = { kind: 'move', id: g.dataset.id, from: at, was, start: copy(this.#shapes.find((x) => x.id === g.dataset.id)), changed: false };
    } else {
      const tool = this.#tool();
      if (!tool) return this.#select(null);
      if (tool === 'polygon') { this.#draft = { points: [at], at }; this.#select(null); return this.#render(); }
      const id = this.#newId();
      const s = tool === 'point' ? { id, type: 'point', x: at[0], y: at[1] } : tool === 'rect' ? { id, type: 'rect', x: at[0], y: at[1], w: 0, h: 0 } : { id, type: 'line', points: [at, at], ...(this.hasAttribute('direction') ? { dir: 1 } : {}) };
      this.#shapes.push(s);
      this.#sel = id;
      fire(this, 'select', id);
      this.#drag = tool === 'point' ? { kind: 'move', id, from: at, was, start: copy(s), changed: true, fresh: true } : { kind: 'corner', id, i: tool === 'rect' ? 2 : 1, was, start: copy(s), changed: true, fresh: true };
    }
    this.#render();
    return undefined;
  }

  #move(e) {
    const at = this.#at(e);
    if (this.#draft) { this.#draft.at = at; return this.#render(); }
    const d = this.#drag;
    if (!d) return undefined;
    const i = this.#shapes.findIndex((x) => x.id === d.id);
    if (d.kind === 'move') this.#shapes[i] = moved(d.start, at[0] - d.from[0], at[1] - d.from[1]);
    else this.#shapes[i] = this.#reshaped(this.#shapes[i], d, at);
    d.changed = true;
    return this.#render();
  }

  /** A shape with one corner put somewhere else. A rectangle keeps the opposite corner where it is. */
  #reshaped(s, d, at) {
    const out = copy(s);
    if (s.type === 'rect') {
      const c = corners(d.start);
      const fixed = d.fresh ? c[0] : c[(d.i + 2) % 4];
      let w = at[0] - fixed[0];
      let h = at[1] - fixed[1];
      const aspect = Number(this.getAttribute('aspect'));
      if (aspect > 0) {
        // The shape is kept in pixels of the picture, so the fractions depend on the picture's own shape.
        const k = (this.#w / this.#h) / aspect;
        const size = Math.min(Math.abs(w), Math.abs(h) / k, w < 0 ? fixed[0] : 1 - fixed[0], (h < 0 ? fixed[1] : 1 - fixed[1]) / k);
        w = Math.sign(w || 1) * size;
        h = Math.sign(h || 1) * size * k;
      }
      out.x = Math.min(fixed[0], fixed[0] + w);
      out.y = Math.min(fixed[1], fixed[1] + h);
      out.w = Math.abs(w);
      out.h = Math.abs(h);
    } else if (s.type === 'point') { out.x = at[0]; out.y = at[1]; }
    else out.points[d.i] = at;
    return out;
  }

  #up(e) {
    const d = this.#drag;
    if (!d) return;
    this.#drag = null;
    try { this.#svg.releasePointerCapture(e.pointerId); } catch { /* it was not held */ }
    const s = this.#shapes.find((x) => x.id === d.id);
    // A rectangle or line drawn by a mere press is too small to be meant.
    const small = s && ((s.type === 'rect' && (s.w * this.#w < 6 || s.h * this.#h < 6)) || (s.type === 'line' && Math.hypot((s.points[1][0] - s.points[0][0]) * this.#w, (s.points[1][1] - s.points[0][1]) * this.#h) < 6));
    if (d.fresh && small) { this.#shapes = d.was; this.#sel = null; fire(this, 'select', null); return this.#render(); }
    if (!d.changed) return;
    this.#keep(d.was);
    this.#after();
  }

  #finish() {
    const pts = this.#draft?.points || [];
    this.#draft = null;
    if (pts.length < 3) return this.#render();
    this.#keep();
    const id = this.#newId();
    this.#shapes.push({ id, type: 'polygon', points: pts });
    this.#sel = id;
    fire(this, 'select', id);
    return this.#after();
  }

  /** Two presses on a corner of a polygon take it out; two presses while drawing end the polygon. */
  #twice(e) {
    if (this.#off()) return;
    if (this.#draft) {
      this.#draft.points.pop(); // the second press added the same corner again
      this.#finish();
      return;
    }
    const handle = e.target.closest('[data-h]:not([data-mid])');
    if (handle) this.#dropCorner(handle.dataset.id, Number(handle.dataset.h));
  }

  #dropCorner(id, i) {
    const s = this.#shapes.find((x) => x.id === id);
    if (!s || s.type !== 'polygon' || s.points.length <= 3) return;
    this.#keep();
    s.points.splice(i, 1);
    this.#after();
  }

  #key(e) {
    if (this.#off()) return;
    const k = e.key;
    const mod = e.ctrlKey || e.metaKey;
    if (mod && k.toLowerCase() === 'z') { e.preventDefault(); return e.shiftKey ? this.redo() : this.undo(); }
    if (mod && k.toLowerCase() === 'y') { e.preventDefault(); return this.redo(); }
    if (this.#draft) {
      if (k === 'Enter') { e.preventDefault(); this.#finish(); }
      else if (k === 'Escape') { e.preventDefault(); this.#draft = null; this.#render(); }
      return undefined;
    }
    const handle = e.target.closest?.('[data-h]:not([data-mid])');
    const g = e.target.closest?.('g[data-id]');
    const id = handle?.dataset.id || g?.dataset.id;
    const s = this.#shapes.find((x) => x.id === id);
    if (k === 'Escape' && this.#sel) { e.preventDefault(); this.#select(null); return this.#svg.focus(); }
    if (!s) return undefined;
    const step = e.shiftKey ? 0.05 : 0.01;
    const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[k];
    if (by) {
      e.preventDefault();
      this.#keep();
      const i = this.#shapes.indexOf(s);
      if (handle) {
        const from = corners(s)[Number(handle.dataset.h)];
        this.#shapes[i] = this.#reshaped(s, { i: Number(handle.dataset.h), start: copy(s) }, [clamp(from[0] + by[0]), clamp(from[1] + by[1])]);
      } else this.#shapes[i] = moved(s, by[0], by[1]);
      return this.#after();
    }
    if (k === 'Delete' || k === 'Backspace') {
      e.preventDefault();
      if (handle && s.type === 'polygon' && s.points.length > 3) return this.#dropCorner(s.id, Number(handle.dataset.h));
      return this.remove(s.id);
    }
    if (k.toLowerCase() === 'd' && s.type === 'line' && 'dir' in s) {
      e.preventDefault();
      this.#keep();
      s.dir = s.dir === 1 ? -1 : s.dir === -1 ? 0 : 1;
      return this.#after();
    }
    return undefined;
  }

  // ---------- drawing on the screen

  #render() {
    const svg = this.#svg;
    this.#w = this.clientWidth || 1;
    this.#h = this.clientHeight || 1;
    const W = this.#w;
    const H = this.#h;
    const px = ([x, y]) => `${(x * W).toFixed(1)},${(y * H).toFixed(1)}`;
    const focused = this.shadowRoot.activeElement?.dataset.key;
    const off = this.#off();
    const counts = {};
    const parts = [];
    for (const s of this.#shapes) {
      counts[s.type] = (counts[s.type] || 0) + 1;
      const on = s.id === this.#sel && !off;
      const name = s.label || `${NAMES[s.type]} ${counts[s.type]}`;
      const pts = corners(s);
      let body = '';
      if (s.type === 'point') body = `<circle class="hit" cx="${s.x * W}" cy="${s.y * H}" r="12"/><circle class="dot" cx="${s.x * W}" cy="${s.y * H}" r="7"/>`;
      else if (s.type === 'rect') body = `<rect class="s" x="${s.x * W}" y="${s.y * H}" width="${s.w * W}" height="${s.h * H}" rx="2"/>`;
      else if (s.type === 'polygon') body = `<polygon class="s" points="${pts.map(px).join(' ')}"/>`;
      else {
        body = `<line class="hit" x1="${pts[0][0] * W}" y1="${pts[0][1] * H}" x2="${pts[1][0] * W}" y2="${pts[1][1] * H}"/><line class="s thin" x1="${pts[0][0] * W}" y1="${pts[0][1] * H}" x2="${pts[1][0] * W}" y2="${pts[1][1] * H}"/>`;
        if ('dir' in s) {
          // Arrows across the line at its middle say which way of crossing counts.
          const ax = (pts[1][0] - pts[0][0]) * W;
          const ay = (pts[1][1] - pts[0][1]) * H;
          const len = Math.hypot(ax, ay) || 1;
          const nx = -ay / len;
          const ny = ax / len;
          const mx = ((pts[0][0] + pts[1][0]) / 2) * W;
          const my = ((pts[0][1] + pts[1][1]) / 2) * H;
          const arrow = (sign) => {
            const tipX = mx + nx * 22 * sign;
            const tipY = my + ny * 22 * sign;
            const bx = mx + nx * 8 * sign;
            const by = my + ny * 8 * sign;
            return `${tipX.toFixed(1)},${tipY.toFixed(1)} ${(bx + (ax / len) * 7).toFixed(1)},${(by + (ay / len) * 7).toFixed(1)} ${(bx - (ax / len) * 7).toFixed(1)},${(by - (ay / len) * 7).toFixed(1)}`;
          };
          body += `<g data-flip="${esc(s.id)}">${s.dir !== -1 ? `<polygon class="arrow" points="${arrow(1)}"/>` : ''}${s.dir !== 1 ? `<polygon class="arrow" points="${arrow(-1)}"/>` : ''}<circle class="hit" cx="${mx}" cy="${my}" r="14"/></g>`;
        }
      }
      const top = pts.reduce((a, b) => (b[1] < a[1] ? b : a));
      const label = s.label ? `<text x="${top[0] * W + 6}" y="${Math.max(14, top[1] * H - 8)}">${esc(s.label)}</text>` : '';
      parts.push(`<g data-id="${esc(s.id)}" data-key="g:${esc(s.id)}" class="${on ? 'on' : ''}"${off ? '' : ` tabindex="0" role="button" aria-label="${esc(name)}${on ? ', selected' : ''}"`}>${body}${label}</g>`);
      if (on && s.type !== 'point') {
        if (s.type === 'polygon') pts.forEach((p, i) => { const q = pts[(i + 1) % pts.length]; parts.push(`<circle class="h mid" data-id="${esc(s.id)}" data-h="${i}" data-mid="1" cx="${((p[0] + q[0]) / 2) * W}" cy="${((p[1] + q[1]) / 2) * H}" r="4.5"/>`); });
        pts.forEach((p, i) => parts.push(`<circle class="h" data-id="${esc(s.id)}" data-h="${i}" data-key="h:${esc(s.id)}:${i}" tabindex="0" role="button" aria-label="Corner ${i + 1} of ${esc(name)}" cx="${p[0] * W}" cy="${p[1] * H}" r="6.5"/>`));
      }
    }
    if (this.#draft) {
      const pts = [...this.#draft.points, this.#draft.at];
      parts.push(`<polyline class="draft" points="${pts.map(px).join(' ')}"/>${this.#draft.points.map((p, i) => `<circle class="h${i ? ' mid' : ''}" cx="${p[0] * W}" cy="${p[1] * H}" r="${i ? 4 : 6.5}"/>`).join('')}`);
    }
    svg.innerHTML = parts.join('');
    svg.setAttribute('aria-label', this.getAttribute('label') || 'Shapes on the picture');
    svg.classList.toggle('tool', !!this.#tool());
    // A shape's own colour is set from script: no style is written into the markup.
    for (const s of this.#shapes) if (s.color) svg.querySelector(`g[data-id="${CSS.escape(s.id)}"]`)?.style.setProperty('--c', s.color);
    for (const h of svg.querySelectorAll('.h[data-id]')) { const c = this.#shapes.find((s) => s.id === h.dataset.id)?.color; if (c) h.style.setProperty('--c', c); }
    if (focused) svg.querySelector(`[data-key="${CSS.escape(focused)}"]`)?.focus();
  }
}

define('ak-draw', Draw);
