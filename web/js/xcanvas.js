// XRules: the canvas of one rule, boxes (nodes) joined by wires. It draws and rearranges them; what stands in a node
// is chosen beside it by the page, which hands in the words (`describe`) and hears of every change and selection. The
// shape of a rule is the service's (xrules.rs): kinds, inputs and limits here say the same.
import { h, icon, toast } from './util.js';
import { menuAt, closeDialogs } from './ui.js';
import { copyOf, daysList, RELATIONS } from './xwords.js';

const NODES_AT_MOST = 40;
const WIRES_AT_MOST = 80;
const JOINED_AT_MOST = 8; // inputs of "All within", "Any of" and "In order"
const CONDITIONS_AT_MOST = 4; // slots 1 to 4 of "Only if"
const STEPS_AT_MOST = 100;

// Places on the canvas, in its own pixels. A port has a fixed height in its node, so a line that comes or goes
// below the title moves no wire.
const W = 210;
const PORT_Y = 32;
const PORT_PITCH = 20;
const GRID = 10;
const COLUMN = 290;
const GAP = 30;

const snap = (v) => Math.round(v / GRID) * GRID;

// ---------- the kinds

const KINDS = {
  event: { name: 'Event', help: 'Starts when Milestone reports the chosen event.', family: 'event', in: null, out: 'event', make: () => ({ group: '', event: '', sources: [] }) },
  time: { name: 'Time', help: 'Starts every so many minutes, or at a time of day.', family: 'event', in: null, out: 'event', make: () => ({ every: 60 }) },
  schedule: { name: 'Schedule', help: 'True between two times of day, on the chosen days.', family: 'state', in: null, out: 'state', make: () => ({ from: '22:00', to: '06:00', days: [] }) },
  compare: { name: 'Compare a data point', help: 'True while a data point compares with a number as said.', family: 'state', in: null, out: 'state', make: () => ({ point: '', is: 'atleast', value: 1 }) },
  all: { name: 'All within', help: 'Passes once every input came within the time.', family: 'logic', in: 'joined', out: 'event', make: () => ({ within: 10 }) },
  any: { name: 'Any of', help: 'Passes whenever one of its inputs comes.', family: 'logic', in: 'joined', out: 'event', make: () => ({}) },
  order: { name: 'In order within', help: 'Passes when the inputs come one after the other within the time.', family: 'logic', in: 'joined', out: 'event', make: () => ({ within: 10 }) },
  once: { name: 'Once in', help: 'Lets one event through, then blocks for a while.', family: 'logic', in: 'one', out: 'event', make: () => ({ in: 30 }) },
  wait: { name: 'Wait', help: 'Holds an event for a while, then passes it on.', family: 'logic', in: 'one', out: 'event', make: () => ({ for: 5 }) },
  only: { name: 'Only if', help: 'Passes an event only while its conditions are true.', family: 'logic', in: 'only', out: 'event', make: () => ({}) },
  wall: { name: 'Show on the XVideo-Wall', help: 'Shows cameras or a view in the Viewing mode of chosen users.', family: 'action', in: 'one', out: null, make: () => ({ who: { users: [], groups: [] }, show: { kind: 'cameras', id: '', cameras: [], cell: null } }) },
  bookmark: { name: 'Add a bookmark', help: 'Adds a bookmark on a camera.', family: 'action', in: 'one', out: null, make: () => ({ camera: '', header: '', before: 10, after: 30 }) },
  trigger: { name: 'Trigger an event', help: 'Triggers a user-defined event of Milestone.', family: 'action', in: 'one', out: null, make: () => ({ event: '' }) },
  output: { name: 'Switch an output', help: 'Switches an output on or off.', family: 'action', in: 'one', out: null, make: () => ({ output: '', on: true }) },
  point: { name: 'Change a data point', help: 'Counts a data point up or down, or sets it.', family: 'action', in: 'one', out: null, make: () => ({ point: '', op: 'up', value: 1 }) },
};
const FAMILIES = { event: 'Event', state: 'State', logic: 'Logic', action: 'Action' };
/** What a kind of node is called in menus and panels, what it does in a line, and its family. */
export const kindName = (kind) => KINDS[kind]?.name || kind;
export const kindHelp = (kind) => KINDS[kind]?.help || '';
export const familyName = (kind) => FAMILIES[KINDS[kind]?.family] || '';

// ---------- words

/**
 * What stands on a node, in plain words from its parameters: { title, lines (at most three), missing }. The page hands
 * in the names it knows: the node's `label`, and for the wall `shown` ({ view, to }).
 */
export function nodeWords(node) {
  const label = node.label || '';
  const need = []; // what is still to be chosen
  const say = (title, ...lines) => ({ title, lines: [...need, ...lines.filter(Boolean)].slice(0, 3), missing: need.length > 0 });
  const chosen = (value, words) => { if (!value) need.push(words); };
  switch (node.kind) {
    case 'event': {
      chosen(node.event, 'Choose the event');
      const n = node.sources?.length || 0;
      return say(label || 'Event', node.event ? (n ? `${n} ${n === 1 ? 'source' : 'sources'}` : 'Any source') : '');
    }
    case 'time': {
      if (node.at) return say(`${daysList(node.days) || 'Every day'} at ${node.at}`);
      return say(node.every === 60 ? 'Every hour' : node.every === 1 ? 'Every minute' : `Every ${node.every} min`);
    }
    case 'schedule': return say(label || 'Schedule', `${node.from} to ${node.to}`, daysList(node.days) || 'Every day');
    case 'compare': {
      chosen(node.point, 'Choose the data point');
      return say(label || 'Data point', `${RELATIONS[node.is] || node.is} ${node.value}`);
    }
    case 'all': return say(`All within ${node.within} s`, label);
    case 'any': return say('Any of', label);
    case 'order': return say(`In order within ${node.within} s`, label);
    case 'once': return say(`Once in ${node.in} s`, label);
    case 'wait': return say(`Wait ${node.for} s`, label);
    case 'only': return say('Only if', label);
    case 'wall': {
      const show = node.show || {};
      if (!node.who?.users?.length && !node.who?.groups?.length) need.push('Choose who sees it');
      if (show.kind === 'xview') chosen(show.id, 'Choose a view');
      else if (show.kind === 'cameras') chosen(show.cameras?.length, 'Choose a camera');
      const cameras = show.cameras?.length || 0;
      const what = show.kind === 'blank' ? 'Nothing' : show.kind === 'back' ? 'What showed before'
        : show.kind === 'cameras' ? (cameras ? `${cameras} ${cameras === 1 ? 'camera' : 'cameras'}` : '')
          : show.id ? (node.shown?.view ? `View “${node.shown.view}”` : 'A view') : '';
      return say('Show on the XVideo-Wall', what, node.shown?.to ? `to ${node.shown.to}` : '', node.for ? `For ${node.for} s` : 'Until something else shows');
    }
    case 'bookmark': {
      chosen(node.camera, 'Choose a camera');
      chosen(node.header, 'Write a headline');
      return say(label || 'Add a bookmark', node.header ? `"${node.header}"` : '', `${node.before} s before, ${node.after} s after`);
    }
    case 'trigger': {
      chosen(node.event, 'Choose a user-defined event');
      return say(label || 'Trigger an event', label ? 'Trigger an event' : '');
    }
    case 'output': {
      chosen(node.output, 'Choose an output');
      return say(label || 'Output', node.on ? 'Switch on' : 'Switch off');
    }
    case 'point': {
      chosen(node.point, 'Choose the data point');
      const value = node.value ?? (node.op === 'set' ? 0 : 1);
      return say(node.op === 'set' ? `Set to ${value}` : `Count ${node.op === 'down' ? 'down' : 'up'} by ${value}`, label);
    }
    default: return say(node.kind);
  }
}

// ---------- the wiring, as plain functions

const kindOf = (rule, id) => KINDS[rule.nodes.find((n) => n.id === id)?.kind];

/** The inputs a node shows, by slot: those that are taken and the next free one, so there is always one to drop on. */
function portsOf(rule, node) {
  const kind = KINDS[node.kind];
  if (!kind.in) return [];
  if (kind.in === 'one') return [0];
  const taken = rule.wires.filter((w) => w.to === node.id).map((w) => w.slot);
  const first = kind.in === 'only' ? 1 : 0;
  const last = kind.in === 'only' ? CONDITIONS_AT_MOST : JOINED_AT_MOST - 1;
  const slots = new Set(taken);
  if (kind.in === 'only') slots.add(0);
  for (let s = first; s <= last; s += 1) if (!taken.includes(s)) { slots.add(s); break; }
  return [...slots].sort((a, b) => a - b);
}

/** What a slot takes: an event, but for the conditions of "Only if". */
const takes = (kind, slot) => (kind.in === 'only' && slot > 0 ? 'state' : 'event');

/** Whether `from` may be wired into input `slot` of `to`. */
function fits(rule, from, to, slot) {
  const a = kindOf(rule, from);
  const b = kindOf(rule, to);
  if (!a?.out || !b?.in || from === to || rule.wires.length >= WIRES_AT_MOST) return false;
  if (a.out !== takes(b, slot) || !portsOf(rule, rule.nodes.find((n) => n.id === to)).includes(slot)) return false;
  // One wire into an input, and the same two nodes joined once: a second wire would say nothing more.
  if (rule.wires.some((w) => w.to === to && (w.slot === slot || w.from === from))) return false;
  const seen = new Set([to]); // a circle: `from` is already reached from `to`
  for (const id of seen) for (const w of rule.wires) if (w.from === id) seen.add(w.to);
  return !seen.has(from);
}

/** Closes the gaps wires left behind: joined inputs are 0 to n-1, conditions 1 to n, in the order they had. */
function closeSlots(rule) {
  for (const node of rule.nodes) {
    const kind = KINDS[node.kind];
    if (kind.in !== 'joined' && kind.in !== 'only') continue;
    const first = kind.in === 'only' ? 1 : 0;
    rule.wires.filter((w) => w.to === node.id && w.slot >= first).sort((a, b) => a.slot - b.slot).forEach((w, i) => { w.slot = first + i; });
  }
}

/** Columns from left to right by the longest path from a source, rows by a barycentre pass: Map id → { x, y }. */
function layout(rule, heightOf) {
  const into = new Map(rule.nodes.map((n) => [n.id, []]));
  const outOf = new Map(rule.nodes.map((n) => [n.id, []]));
  for (const w of rule.wires) {
    if (!into.has(w.to) || !outOf.has(w.from)) continue;
    into.get(w.to).push(w);
    outOf.get(w.from).push(w);
  }
  const depth = new Map();
  const deep = (id, on) => {
    if (depth.has(id)) return depth.get(id);
    if (on.has(id)) return 0; // a circle cannot be made here; a stored one must not hang the page
    on.add(id);
    const d = Math.max(0, ...into.get(id).map((w) => deep(w.from, on) + 1));
    depth.set(id, d);
    return d;
  };
  const columns = [];
  for (const n of [...rule.nodes].sort((a, b) => a.y - b.y || a.x - b.x)) (columns[deep(n.id, new Set())] ||= []).push(n.id);
  const list = columns.filter(Boolean);
  const row = new Map();
  const number = () => list.forEach((col) => col.forEach((id, i) => row.set(id, i)));
  number();
  const sort = (col, wires, key) => {
    const at = new Map(col.map((id) => {
      const w = wires.get(id);
      return [id, w.length ? w.reduce((sum, x) => sum + key(x), 0) / w.length : row.get(id)];
    }));
    col.sort((a, b) => at.get(a) - at.get(b) || row.get(a) - row.get(b));
    number();
  };
  for (let pass = 0; pass < 2; pass += 1) {
    for (let i = list.length - 2; i >= 0; i -= 1) sort(list[i], outOf, (w) => row.get(w.to) + w.slot / 10);
    for (let i = 1; i < list.length; i += 1) sort(list[i], into, (w) => row.get(w.from) + w.slot / 10);
  }
  const tall = list.map((col) => col.reduce((sum, id) => sum + heightOf(id) + GAP, -GAP));
  const most = Math.max(0, ...tall);
  const places = new Map();
  list.forEach((col, i) => {
    let y = 20 + snap((most - tall[i]) / 2);
    for (const id of col) {
      places.set(id, { x: 20 + i * COLUMN, y });
      y = Math.ceil((y + heightOf(id) + GAP) / GRID) * GRID;
    }
  });
  return places;
}

/** The entry of `list` ({ key, x, y }) nearest to `at` in the direction of an arrow key, or null. */
function nearest(list, at, key) {
  const [ax, ay] = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[key];
  let best = null;
  let score = Infinity;
  for (const p of list) {
    const ahead = (p.x - at.x) * ax + (p.y - at.y) * ay;
    const aside = Math.abs((p.x - at.x) * ay) + Math.abs((p.y - at.y) * ax);
    if (ahead <= 0) continue;
    if (ahead + aside * 2 < score) { best = p; score = ahead + aside * 2; }
  }
  return best;
}

/** A wire from the right of a node to the left of another, leaving and entering level. */
function curve(a, b) {
  const d = Math.max(40, Math.min(140, Math.abs(b.x - a.x) / 2));
  return `M${a.x} ${a.y} C${a.x + d} ${a.y} ${b.x - d} ${b.y} ${b.x} ${b.y}`;
}

const svgEl = (tag, cls) => {
  const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
  if (cls) el.setAttribute('class', cls);
  return el;
};

/**
 * The canvas of a rule. `onChange(rule)` after every change, `onSelect(node | null, { enter })` when another node is
 * selected or the selected one was changed by undo or redo, and with `enter` when Enter asks for its settings.
 * `describe(node)` gives { title, lines, missing }.
 */
export function ruleCanvas({ rule, onChange, onSelect, describe = nodeWords } = {}) {
  const uid = `xr${Math.random().toString(36).slice(2, 8)}`;
  let data = null; // the rule, a copy of our own
  let past = []; // earlier { nodes, wires } as text, for undo
  let future = [];
  let status = {};
  let lit = null; // Set of ids
  let selected = null; // { node: id } or { wire: key }
  let act = null; // a drag, a pan or a wire being made
  let origin = { x: 0, y: 0 }; // where the canvas begins, left of or above 0 for a rule that has nodes there
  const views = new Map(); // id → { el, status, height }
  const wires = new Map(); // key → { line, hit, group, wire }
  const flashing = new Map(); // element → timer
  let plusKey = null;
  let plusTimer = 0;
  let menu = null;
  let highest = 0; // the highest number of a node id the rule has had while it is edited: none is handed out again
  let stretch = null; // { id, at } of the last change the page made to one node: more of the same is one step

  const svg = svgEl('svg', 'xr-wires');
  svg.setAttribute('aria-hidden', 'true');
  const draft = svgEl('path', 'xr-wire xr-draft');
  const boxes = h('div', {});
  const tags = h('div', { 'aria-hidden': 'true' });
  const plus = h('button', { class: 'xr-plus', type: 'button', tabindex: '-1', hidden: true, 'aria-label': 'Add a node into this wire', title: 'Add a node into this wire' }, '+');
  const world = h('div', { class: 'xr-world' });
  world.append(svg, boxes, tags, plus);
  const space = h('div', { class: 'xr-space' }, world);
  const scroll = h('div', { class: 'xr-scroll', tabindex: '0', role: 'application', 'aria-label': 'The nodes of the rule. Arrow keys choose a node, A adds one, C starts a wire.' }, space);
  const hint = h('div', { class: 'xr-hint', hidden: true }, h('p', {}, 'Add an event to start a rule.'),
    h('button', { class: 'pill small', type: 'button', onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(); addMenu(r.left, r.bottom + 4); } }, 'Add…'));
  const legend = h('div', { class: 'xr-legend', 'aria-hidden': 'true' }, h('span', {}, h('i', { class: 'xr-key-event' }), 'Event, a moment'), h('span', {}, h('i', { class: 'xr-key-state' }), 'State, true or false'));
  const live = h('div', { class: 'xr-live', 'aria-live': 'polite' });
  const el = h('div', { class: 'xr' }, scroll, hint, legend, live);

  const nodeOf = (id) => data.nodes.find((n) => n.id === id);
  const keyOf = (w) => `${w.from}>${w.to}:${w.slot}`;
  const state = () => JSON.stringify({ nodes: data.nodes, wires: data.wires });
  const heightOf = (id) => views.get(id)?.height || 90;

  // ---------- places

  const outAt = (node) => ({ x: node.x + W, y: node.y + PORT_Y });
  const inAt = (node, slot) => ({ x: node.x, y: node.y + PORT_Y + Math.max(0, portsOf(data, node).indexOf(slot)) * PORT_PITCH });
  /** A point of the window on the canvas. */
  const toWorld = (e) => { const r = world.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top }; };
  const toWindow = (p) => { const r = world.getBoundingClientRect(); return { x: r.left + p.x, y: r.top + p.y }; };

  function size() {
    let right = 0;
    let bottom = 0;
    for (const n of data.nodes) {
      right = Math.max(right, n.x + W);
      bottom = Math.max(bottom, n.y + heightOf(n.id));
    }
    space.style.width = `${right - origin.x + 60}px`;
    space.style.height = `${bottom - origin.y + 60}px`;
  }

  function measure() {
    for (const v of views.values()) v.height = v.el.offsetHeight || v.height;
    size();
  }

  function reveal(id) {
    const n = nodeOf(id);
    if (!n || !scroll.clientWidth) return;
    const x = n.x - origin.x;
    const y = n.y - origin.y;
    if (x < scroll.scrollLeft) scroll.scrollLeft = x - 20;
    else if (x + W > scroll.scrollLeft + scroll.clientWidth) scroll.scrollLeft = x + W + 20 - scroll.clientWidth;
    if (y < scroll.scrollTop) scroll.scrollTop = y - 20;
    else if (y + heightOf(id) > scroll.scrollTop + scroll.clientHeight) scroll.scrollTop = y + heightOf(id) + 20 - scroll.clientHeight;
  }

  // ---------- drawing

  function drawNode(node, v) {
    const kind = KINDS[node.kind];
    const words = describe(node);
    const ports = portsOf(data, node);
    const captions = kind.in === 'only' || node.kind === 'order';
    v.el.className = `xr-node xr-f-${kind.family}${kind.in === 'only' ? ' xr-only' : node.kind === 'order' ? ' xr-order' : ''}${words.missing ? ' xr-missing' : ''}`;
    v.el.style.minHeight = ports.length > 1 ? `${PORT_Y + (ports.length - 1) * PORT_PITCH + 16}px` : '';
    const inputs = data.wires.filter((w) => w.to === node.id).length;
    const count = kind.in === 'joined' || kind.in === 'only' ? `, ${inputs} ${inputs === 1 ? 'input' : 'inputs'}` : '';
    v.el.setAttribute('aria-label', `${FAMILIES[kind.family]}: ${[words.title, ...words.lines].join(', ')}${count}${words.missing ? ', something is still to choose' : ''}`);
    v.status = h('div', { class: 'xr-status' });
    v.el.replaceChildren(
      h('div', { class: 'xr-cap' }, h('span', {}, FAMILIES[kind.family]), words.missing ? icon('warn', 'xr-warn') : null),
      h('div', { class: 'xr-title', title: words.title }, words.title),
      ...words.lines.slice(0, 3).map((text) => h('div', { class: 'xr-line', title: text }, text)),
      v.status,
      ...ports.flatMap((slot, i) => {
        const top = `${PORT_Y + i * PORT_PITCH}px`;
        const taken = data.wires.some((w) => w.to === node.id && w.slot === slot);
        const port = h('i', { class: `xr-port xr-in xr-s-${takes(kind, slot)}${taken ? ' xr-taken' : ''}`, dataset: { slot } });
        port.style.top = top;
        if (!captions) return [port];
        const cap = h('span', { class: 'xr-portcap', 'aria-hidden': 'true' }, kind.in === 'only' ? (slot === 0 ? 'event' : 'if') : String(i + 1));
        cap.style.top = top;
        return [port, cap];
      }),
      kind.out ? outPort(kind) : '',
    );
    drawStatus(node.id);
  }

  function outPort(kind) {
    const port = h('i', { class: `xr-port xr-out xr-s-${kind.out}` });
    port.style.top = `${PORT_Y}px`;
    return port;
  }

  function drawStatus(id) {
    const v = views.get(id);
    if (!v?.status) return;
    v.status.replaceChildren(...(status[id]?.lines || []).map((l) => h('div', { class: `xr-said${l.tone ? ` xr-${l.tone}` : ''}`, title: l.text }, h('i', {}), h('span', {}, l.text))));
  }

  /** The value of a state beside its output, above the wire. */
  function drawTags() {
    tags.replaceChildren(...data.nodes.filter((n) => KINDS[n.kind].out === 'state' && typeof status[n.id]?.on === 'boolean').map((n) => {
      const at = outAt(n);
      const tag = h('span', { class: `xr-tag${status[n.id].on ? ' xr-true' : ''}`, dataset: { id: n.id } }, status[n.id].on ? 'true' : 'false');
      tag.style.left = `${at.x + 9}px`;
      tag.style.top = `${at.y - 20}px`;
      return tag;
    }));
  }

  function drawWire(view) {
    const from = nodeOf(view.wire.from);
    const to = nodeOf(view.wire.to);
    const d = curve(outAt(from), inAt(to, view.wire.slot));
    view.line.setAttribute('d', d);
    view.hit.setAttribute('d', d);
    if (plusKey === keyOf(view.wire)) placePlus(view.wire);
  }

  /** The canvas begins left of or above 0 where a node lies there. */
  function place() {
    origin = { x: Math.min(0, ...data.nodes.map((n) => n.x - 20)), y: Math.min(0, ...data.nodes.map((n) => n.y - 20)) };
    world.style.left = `${-origin.x}px`;
    world.style.top = `${-origin.y}px`;
  }

  function render() {
    place();
    for (const [id, v] of views) if (!nodeOf(id)) { v.el.remove(); views.delete(id); }
    for (const node of data.nodes) {
      let v = views.get(node.id);
      if (!v) {
        v = { el: h('div', { role: 'group', id: `${uid}-${node.id}`, dataset: { id: node.id } }), height: 0 };
        views.set(node.id, v);
        boxes.append(v.el);
      }
      drawNode(node, v);
      v.el.style.left = `${node.x}px`;
      v.el.style.top = `${node.y}px`;
    }
    wires.clear();
    plusHide();
    svg.replaceChildren();
    for (const wire of data.wires) {
      const from = nodeOf(wire.from);
      if (!from || !nodeOf(wire.to)) continue;
      const group = svgEl('g', `xr-edge xr-s-${KINDS[from.kind].out}`);
      const view = { group, wire, line: svgEl('path', 'xr-wire'), hit: svgEl('path', 'xr-hit') };
      view.hit.dataset.key = keyOf(wire);
      group.append(view.line, view.hit);
      svg.append(group);
      wires.set(keyOf(wire), view);
      drawWire(view);
    }
    svg.append(draft);
    hint.hidden = data.nodes.length > 0;
    legend.hidden = data.nodes.length === 0;
    drawTags();
    marks();
    measure();
  }

  /** The classes of selection and of the lit way, without drawing anything anew. */
  function marks() {
    el.classList.toggle('xr-lighting', !!lit);
    for (const [id, v] of views) {
      v.el.classList.toggle('xr-sel', selected?.node === id);
      v.el.classList.toggle('xr-lit', !!lit?.has(id));
    }
    for (const [key, view] of wires) {
      view.group.classList.toggle('xr-sel', selected?.wire === key);
      view.group.classList.toggle('xr-lit', !!lit && lit.has(view.wire.from) && lit.has(view.wire.to));
    }
    if (selected?.node) scroll.setAttribute('aria-activedescendant', `${uid}-${selected.node}`);
    else scroll.removeAttribute('aria-activedescendant');
    if (selected?.wire && wires.has(selected.wire)) plusShow(selected.wire);
  }

  // ---------- selection and changes

  const picked = () => (selected?.node ? nodeOf(selected.node) : null);
  const tell = (more) => onSelect?.(picked() ? copyOf(picked()) : null, more || {});

  function choose(next) {
    const before = selected?.node || null;
    if (selected?.wire && next?.wire !== selected.wire) plusHide();
    selected = next;
    if ((next?.node || null) !== before) stretch = null;
    marks();
    if ((next?.node || null) !== before) tell();
  }

  /** After the rule was altered: a selection of what is gone ends, the canvas is drawn, the page hears of it. */
  function changed() {
    const gone = (selected?.node && !nodeOf(selected.node)) || (selected?.wire && !data.wires.some((w) => keyOf(w) === selected.wire));
    const was = !!selected?.node;
    if (gone) selected = null;
    render();
    if (gone && was) tell();
    onChange?.(copyOf(data));
  }

  function remember(before) {
    past.push(before);
    if (past.length > STEPS_AT_MOST) past.shift();
    future = [];
  }

  /** One step: what `alter` does to the rule can be undone at once. `quiet` adds it to the step before. */
  function change(alter, quiet) {
    stopAct();
    stretch = null;
    const before = state();
    alter();
    if (state() === before) return false;
    if (!quiet) remember(before);
    changed();
    return true;
  }

  function step(from, to) {
    stopAct();
    stretch = null;
    if (!from.length) return;
    const node = picked() && JSON.stringify(picked());
    to.push(state());
    Object.assign(data, JSON.parse(from.pop()));
    changed();
    if (picked() && JSON.stringify(picked()) !== node) tell();
  }
  const undo = () => step(past, future);
  const redo = () => step(future, past);

  const numberOf = (id) => Number(/^n(\d{1,9})$/.exec(id)?.[1] || 0);
  function newId() {
    do highest += 1; while (data.nodes.some((x) => x.id === `n${highest}`));
    return `n${highest}`;
  }

  /** A place from `at` downwards, then further right, where a node covers no other. */
  function freePlace(at) {
    const taken = (x, y) => data.nodes.some((n) => x < n.x + W + 20 && x + W + 20 > n.x && y < n.y + heightOf(n.id) + 20 && y + 110 > n.y);
    let x = snap(at.x);
    for (let tries = 0; tries < NODES_AT_MOST; tries += 1, x += COLUMN) {
      for (let y = snap(at.y); y < at.y + 600; y += GRID * 3) if (!taken(x, y)) return { x, y };
    }
    return { x, y: snap(at.y) };
  }

  function full() {
    if (data.nodes.length < NODES_AT_MOST) return false;
    toast(`A rule has at most ${NODES_AT_MOST} nodes.`, { kind: 'warn' });
    return true;
  }

  const make = (kind, at) => ({ id: newId(), kind, x: snap(at.x), y: snap(at.y), ...KINDS[kind].make() });

  function wiresFull() {
    if (data.wires.length < WIRES_AT_MOST) return false;
    toast(`A rule has at most ${WIRES_AT_MOST} wires.`, { kind: 'warn' });
    return true;
  }

  /** The slot a new wire from `from` takes on `to`: the first that fits. */
  const slotFor = (from, to) => portsOf(data, nodeOf(to)).find((slot) => fits(data, from, to, slot));

  function add(kind, at, from, params) {
    if (!KINDS[kind] || full() || (from && wiresFull())) return null;
    const before = picked();
    const near = before ? { x: before.x + COLUMN, y: before.y } : { x: origin.x + scroll.scrollLeft + 40, y: origin.y + scroll.scrollTop + 40 };
    const node = { ...make(kind, at || freePlace(near)), ...params };
    change(() => {
      data.nodes.push(node);
      const slot = from ? slotFor(from, node.id) : undefined;
      if (slot !== undefined) data.wires.push({ from, to: node.id, slot });
    });
    choose({ node: node.id });
    reveal(node.id);
    return node.id;
  }

  function insert(kind, key) {
    const wire = data.wires.find((w) => keyOf(w) === key);
    if (!wire || full() || wiresFull()) return;
    const a = outAt(nodeOf(wire.from));
    const b = inAt(nodeOf(wire.to), wire.slot);
    const node = make(kind, freePlace({ x: (a.x + b.x - W) / 2, y: (a.y + b.y) / 2 - PORT_Y }));
    change(() => {
      data.nodes.push(node);
      data.wires.splice(data.wires.indexOf(wire), 1, { from: wire.from, to: node.id, slot: 0 }, { from: node.id, to: wire.to, slot: wire.slot });
    });
    choose({ node: node.id });
    reveal(node.id);
  }

  const connect = (from, to, slot) => !wiresFull() && change(() => { if (fits(data, from, to, slot)) data.wires.push({ from, to, slot }); });

  function remove() {
    if (!selected) return;
    const { node, wire } = selected;
    change(() => {
      data.nodes = data.nodes.filter((n) => n.id !== node);
      data.wires = data.wires.filter((w) => w.from !== node && w.to !== node && keyOf(w) !== wire);
      closeSlots(data);
    });
  }

  function tidy() {
    change(() => {
      const places = layout(data, heightOf);
      for (const n of data.nodes) Object.assign(n, places.get(n.id));
    });
    scroll.scrollLeft = 0;
    scroll.scrollTop = 0;
  }

  // ---------- menus

  function openMenu(x, y, items, title) {
    menuAt(x, y, items, title);
    menu = [...document.querySelectorAll('.ak-list.menu')].pop() || null;
  }
  const entries = (kinds, run) => kinds.map((k) => ({ label: KINDS[k].name, hint: KINDS[k].help, disabled: data.nodes.length >= NODES_AT_MOST, run: () => run(k) }));
  const ofFamily = (family) => Object.keys(KINDS).filter((k) => KINDS[k].family === family);
  const LOGIC = ofFamily('logic');
  const ACTIONS = ofFamily('action');

  /** "Add a node": the four families, each with its kinds. */
  function addMenu(x, y, at) {
    openMenu(x, y, Object.entries(FAMILIES).map(([family, label]) => ({ label, items: entries(ofFamily(family), (k) => add(k, at)) })), 'Add a node');
  }

  /** What can follow the output of `from`; the chosen one comes at `at`, wired. */
  function followMenu(x, y, from, at) {
    if (wiresFull()) return;
    const event = KINDS[nodeOf(from).kind].out === 'event';
    const run = (k) => add(k, at || freePlace({ x: nodeOf(from).x + COLUMN, y: nodeOf(from).y }), from);
    openMenu(x, y, event ? [...entries(LOGIC, run), { sep: true }, ...entries(ACTIONS, run)] : entries(['only'], run), `What can follow this ${event ? 'event' : 'state'}`);
  }

  // ---------- the "+" on a wire

  function placePlus(wire) {
    const a = outAt(nodeOf(wire.from));
    const b = inAt(nodeOf(wire.to), wire.slot);
    plus.style.left = `${(a.x + b.x) / 2}px`;
    plus.style.top = `${(a.y + b.y) / 2}px`;
  }
  function plusShow(key) {
    clearTimeout(plusTimer);
    const view = wires.get(key);
    // Only an event wire has something that fits in between.
    if (!view || KINDS[nodeOf(view.wire.from).kind].out !== 'event') return;
    plusKey = key;
    placePlus(view.wire);
    plus.hidden = false;
  }
  function plusHide() {
    clearTimeout(plusTimer);
    plusKey = null;
    plus.hidden = true;
  }
  const plusLater = () => {
    clearTimeout(plusTimer);
    plusTimer = setTimeout(() => { if (plusKey !== selected?.wire) plusHide(); }, 300);
  };
  plus.addEventListener('pointerenter', () => clearTimeout(plusTimer));
  plus.addEventListener('pointerleave', plusLater);
  plus.addEventListener('click', () => {
    const key = plusKey;
    if (!key) return;
    const r = plus.getBoundingClientRect();
    openMenu(r.right + 4, r.top, entries(LOGIC, (k) => insert(k, key)), 'Add into this wire');
  });
  svg.addEventListener('pointerover', (e) => { if (!act && e.target.dataset.key) plusShow(e.target.dataset.key); });
  svg.addEventListener('pointerout', (e) => { if (e.target.dataset.key) plusLater(); });

  // ---------- making a wire

  /** Starts a wire at the output of `from`: the inputs that take nothing are dimmed. */
  function wireStart(from, more) {
    if (wiresFull()) return;
    act = { type: 'wire', from, target: null, ...more };
    el.classList.add('xr-wiring');
    draft.setAttribute('class', `xr-wire xr-draft xr-s-${KINDS[nodeOf(from).kind].out}`);
    for (const [id, v] of views) {
      for (const port of v.el.querySelectorAll('.xr-in')) port.classList.add(fits(data, from, id, Number(port.dataset.slot)) ? 'xr-fits' : 'xr-no');
    }
    plusHide();
  }

  /** Every input the wire of `from` fits, with where it is. */
  const targets = (from) => data.nodes.flatMap((n) => portsOf(data, n).filter((slot) => fits(data, from, n.id, slot)).map((slot) => ({ to: n.id, slot, ...inAt(n, slot) })));

  function wireAim(target, point) {
    act.target = target;
    for (const port of boxes.querySelectorAll('.xr-over')) port.classList.remove('xr-over');
    if (target) views.get(target.to).el.querySelector(`.xr-in[data-slot="${target.slot}"]`)?.classList.add('xr-over');
    const end = target ? inAt(nodeOf(target.to), target.slot) : point;
    if (end) draft.setAttribute('d', curve(outAt(nodeOf(act.from)), end));
    draft.classList.toggle('xr-snapped', !!target);
  }

  /** The input under or near the pointer: the closest fitting port, else the first fitting one of the node under it. */
  function wireTarget(e) {
    const p = toWorld(e);
    const fit = targets(act.from);
    let best = null;
    let near = 20;
    for (const t of fit) {
      const d = Math.hypot(t.x - p.x, t.y - p.y);
      if (d < near) { best = t; near = d; }
    }
    if (best) return best;
    const id = e.target.closest?.('.xr-node')?.dataset.id;
    return fit.find((t) => t.to === id) || null;
  }

  function wireEnd(target) {
    const { from } = act;
    stopAct();
    if (target) connect(from, target.to, target.slot);
  }

  // ---------- the pointer

  function listen(on) {
    const what = on ? 'addEventListener' : 'removeEventListener';
    window[what]('pointermove', move);
    window[what]('pointerup', up);
    window[what]('pointercancel', cancel);
  }

  function stopAct() {
    if (!act) return;
    const was = act;
    act = null;
    listen(false);
    scroll.classList.remove('xr-panning');
    if (was.type === 'wire') {
      el.classList.remove('xr-wiring');
      for (const port of boxes.querySelectorAll('.xr-in')) port.classList.remove('xr-fits', 'xr-no', 'xr-over');
      draft.removeAttribute('d');
      live.textContent = '';
    }
    // A drag broken off puts the node back.
    if (was.type === 'node' && was.moved) {
      const node = nodeOf(was.id);
      if (node) { Object.assign(node, was.at); moveNode(node); }
    }
  }
  const cancel = () => stopAct();

  function moveNode(node) {
    const v = views.get(node.id);
    v.el.style.left = `${node.x}px`;
    v.el.style.top = `${node.y}px`;
    for (const view of wires.values()) if (view.wire.from === node.id || view.wire.to === node.id) drawWire(view);
    drawTags();
  }

  function down(e) {
    if (e.button !== 0 || e.target === plus) return;
    // The canvas has the focus whatever was pressed on it, for the keys.
    e.preventDefault();
    scroll.classList.add('xr-mouse'); // no ring round the whole canvas after a press
    scroll.focus({ preventScroll: true });
    if (act && act.type !== 'wire') drop(); // its release was lost outside the window
    const node = e.target.closest('.xr-node');
    const id = node?.dataset.id;
    if (act?.type === 'wire') { // the second press of a wire made by two clicks
      const target = wireTarget(e);
      if (target) { wireEnd(target); return; }
      stopAct();
    }
    if (e.target.classList.contains('xr-out')) {
      wireStart(id, { x: e.clientX, y: e.clientY, moved: false });
      if (!act) return;
    } else if (node) {
      choose({ node: id });
      if (e.target.classList.contains('xr-in')) return;
      const n = nodeOf(id);
      act = { type: 'node', id, x: e.clientX, y: e.clientY, at: { x: n.x, y: n.y }, moved: false, before: state() };
    } else if (e.target.dataset.key) {
      choose({ wire: e.target.dataset.key });
      return;
    } else {
      const r = scroll.getBoundingClientRect();
      if (e.clientX - r.left > scroll.clientWidth || e.clientY - r.top > scroll.clientHeight) return; // a scrollbar
      act = { type: 'pan', x: e.clientX, y: e.clientY, left: scroll.scrollLeft, top: scroll.scrollTop, moved: false };
      scroll.classList.add('xr-panning');
    }
    listen(true);
  }

  function move(e) {
    if (!act) return;
    const dx = e.clientX - act.x;
    const dy = e.clientY - act.y;
    if (act.type === 'wire') {
      if (!act.sticky && !act.moved && Math.hypot(dx, dy) < 4) return;
      act.moved = true;
      wireAim(wireTarget(e), toWorld(e));
      return;
    }
    if (!act.moved && Math.hypot(dx, dy) < 4) return;
    act.moved = true;
    if (act.type === 'pan') {
      scroll.scrollLeft = act.left - dx;
      scroll.scrollTop = act.top - dy;
      return;
    }
    const n = nodeOf(act.id);
    const x = Math.max(origin.x, snap(act.at.x + dx));
    const y = Math.max(origin.y, snap(act.at.y + dy));
    if (x === n.x && y === n.y) return;
    n.x = x;
    n.y = y;
    moveNode(n);
    size();
  }

  function up(e) {
    if (!act) return;
    if (act.type === 'wire') {
      if (act.sticky) return; // ended by the next press
      if (!act.moved) { // a click on the output: the next click chooses the input
        act.sticky = true;
        window.removeEventListener('pointerup', up);
        return;
      }
      const { from } = act;
      const target = wireTarget(e);
      const at = toWorld(e);
      const empty = scroll.contains(e.target) && !e.target.closest('.xr-node');
      wireEnd(target);
      if (!target && empty) followMenu(e.clientX, e.clientY, from, { x: at.x, y: Math.max(origin.y, at.y - PORT_Y) });
      return;
    }
    drop();
  }

  /** Ends a drag of a node or of the canvas where it is. */
  function drop() {
    const was = act;
    act = null;
    listen(false);
    scroll.classList.remove('xr-panning');
    if (was.type === 'pan') {
      if (!was.moved) choose(null);
    } else if (was.moved && state() !== was.before) {
      stretch = null;
      remember(was.before);
      measure();
      onChange?.(copyOf(data));
    }
  }

  scroll.addEventListener('pointerdown', down);
  // A wire waiting for its second press ends when the focus goes elsewhere.
  scroll.addEventListener('blur', () => { if (act?.sticky) stopAct(); });

  // ---------- the keys

  const centre = (n) => ({ key: n.id, x: n.x + W / 2, y: n.y + heightOf(n.id) / 2 });

  function aimByKey(back) {
    const fit = targets(act.from).sort((a, b) => a.x - b.x || a.y - b.y);
    if (!fit.length) return;
    const at = fit.findIndex((t) => t.to === act.target?.to && t.slot === act.target?.slot);
    const next = fit[at < 0 ? 0 : (at + (back ? fit.length - 1 : 1)) % fit.length];
    wireAim(next);
    reveal(next.to);
    live.textContent = `To ${describe(nodeOf(next.to)).title}, input ${portsOf(data, nodeOf(next.to)).indexOf(next.slot) + 1}`;
  }

  /** Where a menu opened by a key lies: at the selected node, else in the middle of what shows. */
  function menuPlace() {
    const n = picked();
    if (n) return toWindow({ x: n.x + W + 6, y: n.y + 10 });
    const r = scroll.getBoundingClientRect();
    return { x: r.left + r.width / 2 - 100, y: r.top + r.height / 3 };
  }

  function keys(e) {
    if (e.altKey) return;
    scroll.classList.remove('xr-mouse');
    const ctrl = e.ctrlKey || e.metaKey;
    const k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    const arrowKey = k.startsWith('Arrow');
    if (ctrl) {
      if (k === 'z' && !e.shiftKey) undo();
      else if (k === 'y' || (k === 'z' && e.shiftKey)) redo();
      else return;
    } else if (act?.type === 'wire' && (arrowKey || k === 'Enter' || k === 'Escape')) {
      if (arrowKey) aimByKey(k === 'ArrowLeft' || k === 'ArrowUp');
      else if (k === 'Enter') wireEnd(act.target);
      else stopAct();
    } else if (k === 'Escape') {
      if (!act && !selected) return;
      if (act) stopAct();
      else choose(null);
    } else if (act) {
      return;
    } else if (arrowKey) {
      const n = picked();
      if (e.shiftKey) {
        if (!n) return;
        const dx = k === 'ArrowLeft' ? -GRID : k === 'ArrowRight' ? GRID : 0;
        const dy = k === 'ArrowUp' ? -GRID : k === 'ArrowDown' ? GRID : 0;
        // A key held down is one step to undo.
        change(() => { n.x = Math.max(origin.x, n.x + dx); n.y = Math.max(origin.y, n.y + dy); }, e.repeat);
        reveal(n.id);
      } else {
        const list = data.nodes.map(centre);
        const next = n ? nearest(list, centre(n), k) : list.sort((a, b) => a.x - b.x || a.y - b.y)[0];
        if (next) { choose({ node: next.key }); reveal(next.key); }
      }
    } else if (k === 'Enter') {
      if (e.target !== scroll || !picked()) return;
      tell({ enter: true });
    } else if (k === 'Delete' || k === 'Backspace') {
      remove();
    } else if (k === 'c') {
      const n = picked();
      if (!n || !KINDS[n.kind].out || !targets(n.id).length) return;
      wireStart(n.id, { sticky: true, moved: true });
      if (!act) return;
      listen(true);
      window.removeEventListener('pointerup', up);
      aimByKey(false);
    } else if (k === 'w') { // one wire of the selected node after the other, so that one can be deleted without a mouse
      const id = picked()?.id || data.wires.find((w) => keyOf(w) === selected?.wire)?.to;
      const list = data.wires.filter((w) => w.from === id || w.to === id).map(keyOf);
      if (!list.length) return;
      const at = list.indexOf(selected?.wire);
      const wire = data.wires.find((w) => keyOf(w) === list[(at + 1) % list.length]);
      choose({ wire: keyOf(wire) });
      live.textContent = `Wire from ${describe(nodeOf(wire.from)).title} to ${describe(nodeOf(wire.to)).title}`;
    } else if (k === 'a') {
      const at = menuPlace();
      const n = picked();
      if (n && KINDS[n.kind].out) followMenu(at.x, at.y, n.id);
      else addMenu(at.x, at.y);
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }
  el.addEventListener('keydown', keys);

  // ---------- what the page calls

  /**
   * Takes a rule. With `same` (by default: the id is that of the one shown) the selection, what can be undone and what
   * is lit stay; the page says it where the id changed, as when a new rule is saved.
   */
  function setRule(next, { same = !!data && data.id === next?.id } = {}) {
    stopAct();
    stretch = null;
    data = copyOf(next || {});
    data.nodes = (data.nodes || []).filter((n) => KINDS[n.kind]);
    data.wires = data.wires || [];
    highest = Math.max(same ? highest : 0, ...data.nodes.map((n) => numberOf(n.id)));
    if (!same) {
      past = [];
      future = [];
      status = {};
      lit = null;
      selected = null;
      scroll.scrollLeft = 0;
      scroll.scrollTop = 0;
    } else if ((selected?.node && !nodeOf(selected.node)) || (selected?.wire && !data.wires.some((w) => keyOf(w) === selected.wire))) {
      selected = null;
    }
    render();
  }

  /** What could be undone is forgotten: the rule shown is another one's work now. */
  function forget() {
    past = [];
    future = [];
  }

  /**
   * New parameters or a new label of one node. Wires stay as they are. Changes to the same node that follow each other
   * within a second (typing in a field) are one step to undo.
   */
  function update(node) {
    const now = Date.now();
    const more = stretch?.id === node.id && now - stretch.at < 1000 && !future.length;
    if (change(() => {
      const at = data.nodes.findIndex((n) => n.id === node.id);
      if (at >= 0) data.nodes[at] = copyOf(node);
    }, more)) stretch = { id: node.id, at: now };
  }

  function setStatus(map) {
    status = map || {};
    for (const id of views.keys()) drawStatus(id);
    drawTags();
    measure();
  }

  function flash(id) {
    const v = views.get(id);
    if (!v) return;
    const list = [v.el, ...[...wires.values()].filter((w) => w.wire.from === id).map((w) => w.group)];
    for (const x of list) {
      clearTimeout(flashing.get(x));
      x.classList.remove('xr-flash');
      x.getBoundingClientRect(); // so that the animation starts anew
      x.classList.add('xr-flash');
      flashing.set(x, setTimeout(() => { x.classList.remove('xr-flash'); flashing.delete(x); }, 900));
    }
  }

  function light(ids) {
    lit = ids ? new Set(ids) : null;
    marks();
  }

  function select(id) {
    choose(id && nodeOf(id) ? { node: id } : null);
    if (id) reveal(id);
  }

  function stop() {
    stopAct();
    clearTimeout(plusTimer);
    for (const t of flashing.values()) clearTimeout(t);
    flashing.clear();
    if (menu?.isConnected) closeDialogs();
    menu = null;
  }

  setRule(rule);
  // Heights are only known once the canvas is in the page.
  const sized = new ResizeObserver(measure);
  sized.observe(scroll);

  return {
    el,
    setRule,
    forget,
    /** The words of the nodes are drawn again: a name has arrived. */
    repaint: () => render(),
    addMenu: (x, y) => addMenu(x, y),
    getRule: () => copyOf(data),
    update,
    select,
    setStatus,
    flash,
    light,
    tidy,
    undo,
    redo,
    canUndo: () => past.length > 0,
    canRedo: () => future.length > 0,
    add: (kind, at, params) => add(kind, at, undefined, params),
    focus: () => scroll.focus({ preventScroll: true }),
    stop: () => { sized.disconnect(); stop(); },
  };
}
