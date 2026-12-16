// Elements that show figures and lay a page out: a meter, a table, tiles with figures, and two
// panes with a bar between them.
import { Light, define, esc, fire, plain } from '../core/dom.js';
import { icon } from '../core/icons.js';

/** A number as it is shown: no long tails. */
const figure = (n) => (Number.isFinite(n) ? String(Math.round(n * 100) / 100) : '');

// ---------------------------------------------------------------- meter

export class Meter extends Light {
  static observedAttributes = ['value', 'min', 'max', 'low', 'high', 'good', 'unit', 'label', 'no-value'];

  make() {
    this.innerHTML = '<span class="ak-mh"><span class="ak-ml"></span><output></output></span><span class="ak-mt" role="meter"><i></i></span>';
    this.update();
  }

  /** "ok", "warn", "bad" by the two limits, or "" when there are none. */
  get level() {
    const [low, high] = ['low', 'high'].map((n) => (this.hasAttribute(n) ? Number(this.getAttribute(n)) : null));
    if (low === null && high === null) return '';
    const v = this.value;
    // By default much is bad (load, heat, a full disk). With good="high" it is the other way (signal).
    if (this.getAttribute('good') === 'high') return low !== null && v < low ? 'bad' : high !== null && v < high ? 'warn' : 'ok';
    return high !== null && v >= high ? 'bad' : low !== null && v >= low ? 'warn' : 'ok';
  }

  update() {
    const min = Number(this.getAttribute('min')) || 0;
    const max = this.hasAttribute('max') ? Number(this.getAttribute('max')) : 100;
    const v = Math.max(min, Math.min(max, this.value));
    const unit = this.getAttribute('unit') || '';
    const label = this.getAttribute('label') || '';
    const text = `${figure(this.value)}${unit ? ` ${unit}` : ''}`;
    const track = this.querySelector('.ak-mt');
    this.querySelector('.ak-ml').textContent = label;
    const out = this.querySelector('output');
    out.textContent = text;
    out.hidden = this.hasAttribute('no-value');
    this.querySelector('.ak-mh').hidden = !label && out.hidden;
    track.firstElementChild.style.width = `${max > min ? ((v - min) / (max - min)) * 100 : 0}%`;
    track.setAttribute('aria-valuemin', String(min));
    track.setAttribute('aria-valuemax', String(max));
    track.setAttribute('aria-valuenow', String(v));
    track.setAttribute('aria-valuetext', text);
    track.setAttribute('aria-label', label || 'Value');
    const level = this.level;
    if (level) this.dataset.level = level;
    else delete this.dataset.level;
  }

  get value() { return Number(this.getAttribute('value')) || 0; }
  set value(n) { this.setAttribute('value', String(n)); }

  static describe = {
    ...plain,
    tag: 'ak-meter',
    purpose: 'A figure against its range, coloured by two limits: processor load, temperature, how full a card is, signal strength.',
    attributes: [
      { name: 'value', type: 'number', description: 'The figure.' },
      { name: 'min', type: 'number', default: '0', description: 'The left end.' },
      { name: 'max', type: 'number', default: '100', description: 'The right end.' },
      { name: 'low', type: 'number', description: 'From here on it is a warning (orange).' },
      { name: 'high', type: 'number', description: 'From here on it is bad (red).' },
      { name: 'good', type: '"low" | "high"', default: 'low', description: 'With "high", much is good: below `low` is bad, below `high` a warning.' },
      { name: 'unit', type: 'string', description: 'A word after the figure, such as "%".' },
      { name: 'label', type: 'string', description: 'What is measured, shown above the bar.' },
      { name: 'no-value', type: 'boolean', description: 'Leaves out the figure.' },
    ],
    properties: [
      { name: 'value', type: 'number', description: 'The figure.' },
      { name: 'level', type: '"ok" | "warn" | "bad" | ""', description: 'Where the figure lies by the limits; empty without limits.' },
    ],
    states: ['without limits', 'ok', 'warning', 'bad', 'much is good', 'without figure', 'in a row'],
    keyboard: 'None: it takes no focus.',
    example: '<ak-meter label="Processor" value="62" low="70" high="90" unit="%"></ak-meter>',
  };
}

// ---------------------------------------------------------------- table

/** Compares two cell values: numbers as numbers, everything else as text with numbers in it. */
function order(a, b) {
  if (typeof a === 'number' && typeof b === 'number') return a - b;
  if (a === null || a === undefined || a === '') return b === null || b === undefined || b === '' ? 0 : 1; // nothing goes last
  if (b === null || b === undefined || b === '') return -1;
  return String(a).localeCompare(String(b), undefined, { numeric: true, sensitivity: 'base' });
}

export class Table extends Light {
  static observedAttributes = ['sort', 'empty', 'label', 'selectable', 'icon'];
  #columns = [];
  #rows = [];

  make() {
    // A plain table written inside is read: its head gives the columns, its body the rows.
    const written = this.querySelector('table');
    if (written && !this.#columns.length) {
      this.#columns = [...written.querySelectorAll('thead th')].map((th, i) => ({ key: th.dataset.key || `c${i}`, label: th.textContent.trim(), align: th.dataset.align || '', sort: th.hasAttribute('data-sort'), mono: th.hasAttribute('data-mono') }));
      // What a cell shows and what it is sorted by can differ (a size, a time): data-value holds the second.
      this.#rows = [...written.querySelectorAll('tbody tr')].map((tr) => {
        const row = {};
        const by = {};
        for (const td of tr.cells) {
          const key = this.#columns[td.cellIndex]?.key || `c${td.cellIndex}`;
          row[key] = td.textContent.trim();
          if (td.dataset.value !== undefined) by[key] = Number.isNaN(Number(td.dataset.value)) ? td.dataset.value : Number(td.dataset.value);
        }
        return Object.defineProperty(row, '__sort', { value: by });
      });
    }
    this.addEventListener('click', (e) => this.#press(e));
    this.addEventListener('keydown', (e) => {
      const tr = e.target.closest?.('tbody tr[tabindex]');
      if (tr && e.target === tr && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); this.#chose(tr); }
    });
    this.#paint();
  }

  update() { this.#paint(); }

  #sorted() {
    const sort = this.getAttribute('sort') || '';
    const key = sort.replace(/^-/, '');
    if (!key || !this.#columns.some((c) => c.key === key)) return this.#rows.map((r, i) => [r, i]);
    const dir = sort.startsWith('-') ? -1 : 1;
    const by = (r) => (r.__sort && key in r.__sort ? r.__sort[key] : r[key]);
    // The rows keep their place among equals.
    return this.#rows.map((r, i) => [r, i]).sort((a, b) => dir * order(by(a[0]), by(b[0])) || a[1] - b[1]);
  }

  #paint() {
    const sort = this.getAttribute('sort') || '';
    const key = sort.replace(/^-/, '');
    const pick = this.hasAttribute('selectable');
    const cls = (c) => [c.align === 'end' ? 'end' : c.align === 'center' ? 'mid' : '', c.mono ? 'mono' : ''].filter(Boolean).join(' ');
    const head = this.#columns.map((c) => {
      const on = c.key === key;
      const inside = c.sort ? `<button type="button" data-sort="${esc(c.key)}">${esc(c.label)}${icon('down', 'ak-ts')}</button>` : esc(c.label);
      return `<th scope="col" class="${cls(c)}"${c.sort ? ` aria-sort="${on ? (sort.startsWith('-') ? 'descending' : 'ascending') : 'none'}"` : ''}${c.width ? ` data-w="${esc(c.width)}"` : ''}>${inside}</th>`;
    }).join('');
    // A strip says what it is with a disc at its start, and where it leads with one at its end.
    const lead = this.getAttribute('icon');
    const table = document.createElement('table');
    table.setAttribute('aria-label', this.getAttribute('label') || 'Table');
    table.innerHTML = `<thead><tr>${lead ? '<th class="ak-tcut"></th>' : ''}${head}${pick ? '<th class="ak-tcut"></th>' : ''}</tr></thead><tbody></tbody>`;
    for (const th of table.querySelectorAll('th[data-w]')) th.style.width = th.dataset.w;
    const body = table.tBodies[0];
    for (const [row, at] of this.#sorted()) {
      const tr = body.insertRow();
      tr.dataset.at = String(at);
      if (pick) tr.tabIndex = 0;
      if (lead) {
        const td = tr.insertCell();
        td.className = 'ak-tcut';
        td.innerHTML = `<span class="cut start"><span class="go">${icon(lead)}</span></span>`;
      }
      for (const [n, c] of this.#columns.entries()) {
        const td = tr.insertCell();
        td.className = `${cls(c)}${n === 0 ? ' ak-first' : ''}`.trim();
        // A column may draw its own cell: a node (a button, a badge) or text.
        const made = c.render ? c.render(row) : c.format ? c.format(row[c.key], row) : row[c.key];
        if (made instanceof Node) td.append(made);
        else td.textContent = made === null || made === undefined ? '' : String(made);
      }
      if (pick) {
        const td = tr.insertCell();
        td.className = 'ak-tcut';
        td.innerHTML = `<span class="cut end"><span class="go">${icon('next')}</span></span>`;
      }
    }
    if (!this.#rows.length) {
      const td = body.insertRow().insertCell();
      td.colSpan = Math.max(1, this.#columns.length) + (lead ? 1 : 0) + (pick ? 1 : 0);
      td.className = 'ak-tnone';
      td.textContent = this.getAttribute('empty') || 'Nothing here';
    }
    this.replaceChildren(table);
  }

  #press(e) {
    const b = e.target.closest('[data-sort]');
    if (b && this.contains(b)) {
      const key = b.dataset.sort;
      const now = this.getAttribute('sort') || '';
      const next = now === key ? `-${key}` : key;
      this.setAttribute('sort', next);
      this.querySelector(`[data-sort="${CSS.escape(key)}"]`)?.focus();
      return fire(this, 'sort', { key, descending: next.startsWith('-') });
    }
    // A press on a control inside a row is that control's, not the row's.
    const tr = e.target.closest('tbody tr[tabindex]');
    if (tr && this.contains(tr) && !e.target.closest('button, a, input, ak-switch, ak-select, ak-menu')) this.#chose(tr);
    return undefined;
  }

  #chose(tr) {
    const row = this.#rows[Number(tr.dataset.at)];
    if (row) fire(this, 'rowclick', row);
  }

  /** The columns: [{ key, label, align, sort, mono, width, format(value, row), render(row) }]. */
  get columns() { return this.#columns; }
  set columns(list) {
    this.#columns = (Array.isArray(list) ? list : []).filter((c) => c && c.key).map((c) => ({ label: c.key, ...c }));
    if (this.isConnected && this.firstChild !== null) this.#paint();
  }
  /** The rows: objects with a value per column key. */
  get rows() { return this.#rows; }
  set rows(list) {
    this.#rows = Array.isArray(list) ? list : [];
    if (this.isConnected && this.firstChild !== null) this.#paint();
  }

  static describe = {
    ...plain,
    tag: 'ak-table',
    purpose: 'Rows of the same kind with columns that can be sorted: recordings, devices, users, results. Every row is a strip of its own.',
    attributes: [
      { name: 'sort', type: 'string', description: 'The key of the column the rows are sorted by; with a minus in front, downwards ("-size").' },
      { name: 'empty', type: 'string', default: 'Nothing here', description: 'What stands there when there are no rows.' },
      { name: 'label', type: 'string', default: 'Table', description: 'The accessible name.' },
      { name: 'selectable', type: 'boolean', description: 'A row can be pressed: it takes the focus, ends in a disc with an arrow, and sends `rowclick`.' },
      { name: 'icon', type: 'string', description: 'The name of an icon shown in a disc at the start of every row, to say what the rows are.' },
    ],
    properties: [
      { name: 'columns', type: '{ key, label, align?, sort?, mono?, width?, format?, render? }[]', description: 'The columns. `align` is "end" or "center", `sort` makes the head a button, `format(value, row)` gives the text, `render(row)` a node of its own (a button, a badge).' },
      { name: 'rows', type: 'object[]', description: 'The rows, one value per column key. Setting it draws the table again.' },
    ],
    events: [
      { name: 'sort', detail: '{ key, descending }', description: 'The user pressed a column head.' },
      { name: 'rowclick', detail: 'object', description: 'The user chose a row (with `selectable`). The detail is the row as it was given.' },
    ],
    states: ['written as a table', 'sorted', 'from data with own cells', 'rows that can be pressed', 'no rows', 'compact'],
    keyboard: 'Tab reaches the column heads that sort; Enter or Space sorts, and again turns the order. With `selectable`, Tab reaches each row and Enter or Space chooses it.',
    example: '<ak-table sort="name"><table><thead><tr><th data-key="name" data-sort>Name</th><th data-key="size" data-sort data-align="end">Size</th></tr></thead><tbody><tr><td>door.mp4</td><td data-value="48200000">48.2 MB</td></tr><tr><td>yard.mp4</td><td data-value="1270000">1.3 MB</td></tr></tbody></table></ak-table>',
  };
}

// ---------------------------------------------------------------- tiles

export class Tiles extends Light {
  static observedAttributes = ['label', 'min-width'];
  #items = [];

  make() {
    // Written as a list: <li data-value="42" data-unit="%" data-sub="4 cores" data-kind="warn">Processor</li>
    const written = [...this.querySelectorAll(':scope > li, :scope > ul > li')];
    if (written.length && !this.#items.length) this.#items = written.map((li) => ({ label: li.textContent.trim(), value: li.dataset.value ?? '', unit: li.dataset.unit || '', sub: li.dataset.sub || '', kind: li.dataset.kind || '' }));
    this.setAttribute('role', 'list');
    this.#paint();
  }

  update() {
    this.setAttribute('aria-label', this.getAttribute('label') || 'Figures');
    const w = Number(this.getAttribute('min-width'));
    if (w > 0) this.style.setProperty('--tile', `${w}px`);
    else this.style.removeProperty('--tile');
  }

  #paint() {
    this.update();
    this.innerHTML = this.#items.map((t, i) => `<div class="ak-tile" role="listitem" data-at="${i}"${t.kind ? ` data-kind="${esc(t.kind)}"` : ''}><span class="ak-tl">${esc(t.label)}</span><span class="ak-tv"><b>${esc(t.value ?? '')}</b>${t.unit ? `<small>${esc(t.unit)}</small>` : ''}</span><span class="ak-tsub"${t.sub ? '' : ' hidden'}>${esc(t.sub || '')}</span></div>`).join('');
  }

  /** The figures: [{ label, value, unit, sub, kind }]; kind is "ok", "warn" or "bad" for a coloured figure. */
  get items() { return this.#items.map((t) => ({ ...t })); }
  set items(list) {
    this.#items = (Array.isArray(list) ? list : []).map((t) => ({ label: '', value: '', unit: '', sub: '', kind: '', ...t }));
    if (this.isConnected && this.hasAttribute('role')) this.#paint();
  }

  /** Changes one figure by its label, without drawing the others again: for values that tick. */
  set(label, change) {
    const at = this.#items.findIndex((t) => t.label === label);
    if (at < 0) return false;
    const t = Object.assign(this.#items[at], typeof change === 'object' && change !== null ? change : { value: change });
    const tile = this.querySelector(`.ak-tile[data-at="${at}"]`);
    if (!tile) return true;
    tile.querySelector('b').textContent = String(t.value ?? '');
    const sub = tile.querySelector('.ak-tsub');
    sub.textContent = t.sub || '';
    sub.hidden = !t.sub;
    if (t.kind) tile.dataset.kind = t.kind;
    else delete tile.dataset.kind;
    return true;
  }

  static describe = {
    ...plain,
    tag: 'ak-tiles',
    purpose: 'A few figures side by side that say how things stand at a glance: frames per second, bitrate, load, free room.',
    attributes: [
      { name: 'label', type: 'string', default: 'Figures', description: 'The accessible name of the group.' },
      { name: 'min-width', type: 'number', default: '140', description: 'The least width of a tile in pixels; as many stand in a line as fit.' },
    ],
    properties: [{ name: 'items', type: '{ label, value, unit?, sub?, kind? }[]', description: 'The figures. `kind` is "ok", "warn" or "bad" and colours the figure.' }],
    methods: [{ name: 'set(label, change)', returns: 'boolean', description: 'Changes one figure by its label: a new value, or { value, sub, kind }. The others are not drawn again.' }],
    states: ['written as a list', 'with a warning and a bad one', 'narrow tiles', 'from data, ticking'],
    keyboard: 'None: it takes no focus.',
    example: '<ak-tiles><li data-value="25" data-unit="fps">Frame rate</li><li data-value="4.2" data-unit="Mbit/s" data-sub="H.264, 1920 x 1080">Bitrate</li><li data-value="91" data-unit="%" data-kind="bad">Processor</li></ak-tiles>',
  };
}

// ---------------------------------------------------------------- split

export class Split extends Light {
  static observedAttributes = ['value', 'min', 'max', 'orientation', 'label', 'store', 'disabled'];
  #bar = null;
  #start = '50';

  make() {
    const panes = [...this.children].slice(0, 2);
    this.#bar = document.createElement('div');
    this.#bar.className = 'ak-bar';
    this.#bar.setAttribute('role', 'separator');
    this.#bar.tabIndex = 0;
    this.#bar.innerHTML = '<i></i>';
    panes[0]?.after(this.#bar);
    this.#start = this.getAttribute('value') || '50';
    const kept = this.#kept();
    if (kept !== null) this.setAttribute('value', String(kept));
    const at = (e) => {
      const r = this.getBoundingClientRect();
      const share = this.#down() ? (e.clientY - r.top) / r.height : (e.clientX - r.left) / r.width;
      this.#take(share * 100, false);
    };
    this.#bar.addEventListener('pointerdown', (e) => {
      if (this.hasAttribute('disabled') || e.button !== 0) return;
      this.#bar.setPointerCapture(e.pointerId);
      this.toggleAttribute('data-drag', true);
      e.preventDefault();
      this.#bar.focus();
    });
    this.#bar.addEventListener('pointermove', (e) => { if (this.#bar.hasPointerCapture(e.pointerId)) at(e); });
    const up = (e) => {
      if (!this.hasAttribute('data-drag')) return;
      this.removeAttribute('data-drag');
      if (this.#bar.hasPointerCapture(e.pointerId)) this.#bar.releasePointerCapture(e.pointerId);
      this.#settle();
    };
    this.#bar.addEventListener('pointerup', up);
    this.#bar.addEventListener('pointercancel', up);
    this.#bar.addEventListener('dblclick', () => { if (!this.hasAttribute('disabled')) this.#take(Number(this.#start), true); });
    this.#bar.addEventListener('keydown', (e) => this.#key(e));
    this.update();
  }

  #down() { return this.getAttribute('orientation') === 'vertical'; }
  #limits() {
    const min = this.hasAttribute('min') ? Number(this.getAttribute('min')) : 10;
    const max = this.hasAttribute('max') ? Number(this.getAttribute('max')) : 90;
    return [Math.max(0, Math.min(min, 100)), Math.max(0, Math.min(Math.max(min, max), 100))];
  }
  #kept() {
    const key = this.getAttribute('store');
    if (!key) return null;
    try {
      const n = Number(localStorage.getItem(key));
      return n > 0 && n <= 100 ? n : null;
    } catch { return null; } // a browser that keeps nothing
  }

  #key(e) {
    if (this.hasAttribute('disabled')) return;
    const [min, max] = this.#limits();
    const back = this.#down() ? 'ArrowUp' : 'ArrowLeft';
    const on = this.#down() ? 'ArrowDown' : 'ArrowRight';
    const step = e.shiftKey ? 10 : 2;
    let to = null;
    if (e.key === back) to = this.value - step;
    else if (e.key === on) to = this.value + step;
    else if (e.key === 'Home') to = min;
    else if (e.key === 'End') to = max;
    else if (e.key === 'Enter') to = Number(this.#start);
    if (to === null) return;
    e.preventDefault();
    this.#take(to, true);
  }

  /** Takes a share from the user. `settle` says that it stands. */
  #take(share, settle) {
    const [min, max] = this.#limits();
    const v = Math.round(Math.max(min, Math.min(max, share)) * 10) / 10;
    if (v !== this.value) {
      this.setAttribute('value', String(v));
      fire(this, 'input', v);
    }
    if (settle) this.#settle();
  }
  #told = null;
  #settle() {
    if (this.#told === this.value) return;
    this.#told = this.value;
    const key = this.getAttribute('store');
    if (key) try { localStorage.setItem(key, String(this.value)); } catch { /* a browser that keeps nothing */ }
    fire(this, 'change', this.value);
  }

  update() {
    if (!this.#bar) return;
    const [min, max] = this.#limits();
    const v = Math.max(min, Math.min(max, this.value));
    const first = this.firstElementChild === this.#bar ? null : this.firstElementChild;
    if (first) first.style.flex = `0 0 calc(${v}% - 5px)`;
    this.#bar.setAttribute('aria-orientation', this.#down() ? 'horizontal' : 'vertical'); // the bar lies across the direction it moves in
    this.#bar.setAttribute('aria-valuemin', String(min));
    this.#bar.setAttribute('aria-valuemax', String(max));
    this.#bar.setAttribute('aria-valuenow', String(Math.round(v)));
    this.#bar.setAttribute('aria-label', this.getAttribute('label') || 'Resize');
    this.#bar.tabIndex = this.hasAttribute('disabled') ? -1 : 0;
    if (this.#told === null) this.#told = this.value;
  }

  /** The share of the first pane, in percent. */
  get value() {
    const n = Number(this.getAttribute('value'));
    return Number.isFinite(n) && this.hasAttribute('value') ? n : 50;
  }
  set value(n) { this.setAttribute('value', String(n)); }

  static describe = {
    ...plain,
    tag: 'ak-split',
    purpose: 'Two panes with a bar between them that the user moves: a list beside a picture, a picture above its details.',
    attributes: [
      { name: 'value', type: 'number', default: '50', description: 'The share of the first pane, in percent.' },
      { name: 'min', type: 'number', default: '10', description: 'The least share of the first pane.' },
      { name: 'max', type: 'number', default: '90', description: 'The largest share of the first pane.' },
      { name: 'orientation', type: '"horizontal" | "vertical"', default: 'horizontal', description: 'With "vertical" the panes are one above the other.' },
      { name: 'label', type: 'string', default: 'Resize', description: 'The accessible name of the bar.' },
      { name: 'store', type: 'string', description: 'A key under which the browser keeps the share, so that it is the same on the next visit.' },
      { name: 'disabled', type: 'boolean', description: 'The bar cannot be moved.' },
    ],
    properties: [{ name: 'value', type: 'number', description: 'The share of the first pane, in percent.' }],
    events: [
      { name: 'input', detail: 'number', description: 'The bar moves. The detail is the share.' },
      { name: 'change', detail: 'number', description: 'The user let go of the bar, or moved it with a key. The detail is the share.' },
    ],
    slots: [{ name: '(children)', description: 'Exactly two elements: the first and the second pane. The bar is put between them.' }],
    states: ['side by side', 'one above the other', 'with limits', 'disabled'],
    keyboard: 'Tab reaches the bar. The arrow keys move it by 2 percent, with Shift by 10; Home and End go to the limits; Enter puts it back where it started. A double click does the same.',
    example: '<ak-split value="30" min="20" max="60"><div>List</div><div>Picture</div></ak-split>',
  };
}

define('ak-meter', Meter);
define('ak-table', Table);
define('ak-tiles', Tiles);
define('ak-split', Split);
