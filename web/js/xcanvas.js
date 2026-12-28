// XRules: the canvas of one rule, nodes joined by wires: events and actions are pills, the logic with one input is a
// chip on the wire, a join is a small box with its inputs, and a state that only one "Only if" takes is said inside
// that chip and drawn under it only while it is chosen. What stands in a node is chosen beside the canvas by the page, which hands in the words (`describe`) and hears of every change and selection. The
// shape of a rule is the service's (xrules.rs): kinds, inputs and limits here say the same.
import { h, icon, toast } from './util.js';
import { menuAt, closeDialogs } from './ui.js';
import { copyOf, daysList, RELATIONS } from './xwords.js';

const NODES_AT_MOST = 40;
const WIRES_AT_MOST = 80;
const JOINED_AT_MOST = 8; // inputs of "All within", "Any of" and "In order"
const CONDITIONS_AT_MOST = 4; // slots 1 to 4 of "Only if"
const STEPS_AT_MOST = 100;

// Places on the canvas, in its own pixels. A node's wires run `LINE` below its `y` whatever its shape, so nodes with the
// same `y` lie on one straight line; its box is centred on that line.
const LINE = 22;
const PILL_H = 44;
const CHIP_H = 28;
const PORT_PITCH = 20; // between the inputs of a join
const GRID = 10;
const GAP = 50; // between a node and one that is added after it: room for the "+" on the wire
const TIDY_GAPS = [60, 24]; // between columns: as a rule, and where the canvas is narrow
const ONLY_ROOM = 220; // an "Only if" grows with its conditions, so what follows it is placed this far at least

const snap = (v) => Math.round(v / GRID) * GRID;
const snapUp = (v) => Math.ceil(v / GRID) * GRID;
const lower = (text) => text.charAt(0).toLowerCase() + text.slice(1);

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
const ICONS = { event: 'bolt', time: 'clock', schedule: 'calendarclock', compare: 'database', all: 'flow', any: 'flow', order: 'flow', once: 'hourglass', wait: 'timelapse', only: 'filter', wall: 'wall', bookmark: 'tag', trigger: 'siren', output: 'output', point: 'database' };
/** How a kind is drawn: a pill, a chip on a wire, or a join with its inputs. */
const shapeOf = (kind) => (KINDS[kind].in === 'joined' ? 'join' : KINDS[kind].family === 'state' || (KINDS[kind].family === 'logic') ? 'chip' : 'pill');
/** The width to plan with for a node that is not drawn yet. */
const widthGuess = (kind) => (kind === 'only' ? ONLY_ROOM : shapeOf(kind) === 'pill' ? 210 : 140);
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

/** The state nodes that only one "Only if" takes and nothing else: Map state id → the id of that "Only if". */
function foldsOf(rule) {
  const out = new Map();
  for (const n of rule.nodes) {
    if (KINDS[n.kind].out !== 'state') continue;
    const from = rule.wires.filter((w) => w.from === n.id);
    if (from.length === 1 && from[0].slot > 0 && kindOf(rule, from[0].to) === KINDS.only) out.set(n.id, from[0].to);
  }
  return out;
}

/**
 * Where "Tidy up" puts the nodes that are drawn: Map id → { x, y }. Each connected part is a row of its own, in columns
 * from left to right; a node keeps the line of what leads into it, so a chain is straight, what else follows the same
 * output or leads into the same join is stacked. A part wider than `room` goes on in a further line.
 */
function layout(rule, { folded, widthOf, heightOf, room }) {
  const nodes = rule.nodes.filter((n) => !folded.has(n.id)).sort((a, b) => a.y - b.y || a.x - b.x);
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const into = new Map(nodes.map((n) => [n.id, []]));
  const outOf = new Map(nodes.map((n) => [n.id, []]));
  for (const w of [...rule.wires].sort((a, b) => a.slot - b.slot)) {
    if (!byId.has(w.from) || !byId.has(w.to)) continue;
    into.get(w.to).push(w.from);
    outOf.get(w.from).push(w.to);
  }
  const isState = (id) => KINDS[byId.get(id).kind].out === 'state';
  const depth = new Map();
  const deep = (id, on) => {
    if (depth.has(id)) return depth.get(id);
    if (on.has(id)) return 0; // a circle cannot be made here; a stored one must not hang the page
    on.add(id);
    const d = Math.max(0, ...into.get(id).map((from) => deep(from, on) + 1));
    depth.set(id, d);
    return d;
  };
  for (const n of nodes) deep(n.id, new Set());
  // What starts something stands right before what it starts.
  for (const n of nodes) {
    if (!into.get(n.id).length && outOf.get(n.id).length) depth.set(n.id, Math.max(0, Math.min(...outOf.get(n.id).map((to) => depth.get(to))) - 1));
  }

  const seen = new Set();
  const places = new Map();
  let top = 20;
  for (const first of nodes) {
    if (seen.has(first.id)) continue;
    const part = [first.id];
    seen.add(first.id);
    for (const id of part) {
      for (const next of [...into.get(id), ...outOf.get(id)]) if (!seen.has(next)) { seen.add(next); part.push(next); }
    }
    // The order from top to bottom: that of the inputs, followed back from the ends.
    const order = new Map();
    const visit = (id) => {
      if (order.has(id)) return;
      order.set(id, 0);
      for (const from of into.get(id)) visit(from);
      order.set(id, order.size);
    };
    part.filter((id) => !outOf.get(id).length).sort((a, b) => byId.get(a).y - byId.get(b).y).forEach(visit);
    part.forEach(visit);

    const columns = [];
    for (const id of part) (columns[depth.get(id)] ||= []).push(id);
    const list = columns.filter(Boolean);
    const y = new Map();
    const boxTop = (id) => y.get(id) + LINE - heightOf(id) / 2;
    /** `id` at `want` or below what is in `above`. */
    const settle = (id, want, above) => {
      const least = above.length ? snapUp(Math.max(...above.map((o) => boxTop(o) + heightOf(o))) + 12 + heightOf(id) / 2 - LINE) : -Infinity;
      y.set(id, Math.max(snap(want ?? (above.length ? least : 0)), least));
    };
    for (const col of list) {
      const done = [];
      for (const id of col.filter((id) => !isState(id)).sort((a, b) => order.get(a) - order.get(b))) {
        const from = into.get(id).filter((f) => !isState(f) && y.has(f));
        settle(id, from.length ? from.reduce((sum, f) => sum + y.get(f), 0) / from.length : null, done);
        done.push(id);
      }
    }
    // A state that is drawn comes below the line of what takes it.
    for (const col of list) {
      for (const id of col.filter(isState)) {
        const under = outOf.get(id).map((to) => y.get(to) ?? 0);
        settle(id, under.length ? Math.min(...under) + 60 : 0, col.filter((o) => o !== id && y.has(o)));
      }
    }

    // An "Only if" of two conditions has a truth to show behind each.
    const spare = (id) => (byId.get(id).kind === 'only' && rule.wires.filter((w) => w.to === id && w.slot > 0).length === 2 ? 40 : 0);
    const wide = list.map((col) => Math.max(...col.map((id) => widthOf(id) + spare(id))));
    const end = (gap) => 20 + wide.slice(0, -1).reduce((sum, w) => sum + snapUp(w + gap), 0) + wide.at(-1);
    const gap = TIDY_GAPS.find((g) => end(g) <= room) ?? TIDY_GAPS[0]; // one that goes on in a further line has the room again
    const lines = [[]];
    const at = [];
    let x = 20;
    list.forEach((col, i) => {
      if (lines.at(-1).length && x + wide[i] > room) { lines.push([]); x = 40; }
      at[i] = x;
      lines.at(-1).push(i);
      x += snapUp(wide[i] + gap);
    });
    for (const line of lines) {
      const ids = line.flatMap((i) => list[i]);
      const shift = snapUp(top - Math.min(...ids.map(boxTop)));
      for (const i of line) {
        for (const id of list[i]) {
          // What starts something ends where its column ends, so its wire is as short as the others.
          const right = !into.get(id).length && outOf.get(id).length;
          places.set(id, { x: right ? snap(at[i] + wide[i] - widthOf(id)) : at[i], y: y.get(id) + shift });
        }
      }
      top = Math.max(...ids.map((id) => places.get(id).y + LINE + heightOf(id) / 2)) + 30;
    }
  }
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

/**
 * A wire from the right of a node to the left of another, leaving and entering level; to an input below a chip it
 * arrives from underneath, and to a node that lies back it goes round.
 */
function curve(a, b) {
  if (b.below) {
    const d = Math.max(30, Math.min(100, Math.abs(b.y - a.y)));
    return `M${a.x} ${a.y} C${a.x + d} ${a.y} ${b.x} ${b.y + d} ${b.x} ${b.y}`;
  }
  if (b.x < a.x) {
    const x = (a.x + b.x) / 2;
    const y = Math.abs(a.y - b.y) < 60 ? Math.max(a.y, b.y) + 40 : (a.y + b.y) / 2;
    return `M${a.x} ${a.y} C${a.x + 50} ${a.y} ${a.x + 50} ${y} ${x} ${y} C${b.x - 50} ${y} ${b.x - 50} ${b.y} ${b.x} ${b.y}`;
  }
  const d = Math.max(20, Math.min(140, (b.x - a.x) / 2));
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
  const wires = new Map(); // key → { line, hit, group, wire }, those that are drawn
  let folded = new Map(); // state node → the "Only if" it is said in (foldsOf), as last drawn
  let subsDrawn = ''; // what the conditions under the chosen "Only if" were drawn from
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
  const subs = h('div', { class: 'xr-subs', hidden: true });
  const plus = h('button', { class: 'xr-plus', type: 'button', tabindex: '-1', hidden: true, 'aria-label': 'Add a node into this wire', title: 'Add a node into this wire' }, '+');
  const world = h('div', { class: 'xr-world' });
  world.append(svg, boxes, subs, plus);
  const space = h('div', { class: 'xr-space' }, world);
  const scroll = h('div', { class: 'xr-scroll', tabindex: '0', role: 'application', 'aria-label': 'The nodes of the rule. Arrow keys choose a node, A adds one, C starts a wire.' }, space);
  const hint = h('div', { class: 'xr-hint', hidden: true }, h('p', {}, 'Add an event to start a rule.'),
    h('button', { class: 'pill small', type: 'button', onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(); addMenu(r.left, r.bottom + 4); } }, 'Add…'));
  const legend = h('div', { class: 'xr-legend', 'aria-hidden': 'true' }, h('span', {}, h('i', {}), 'State, true or false'));
  const live = h('div', { class: 'xr-live', 'aria-live': 'polite' });
  const el = h('div', { class: 'xr' }, scroll, hint, legend, live);

  const nodeOf = (id) => data.nodes.find((n) => n.id === id);
  const keyOf = (w) => `${w.from}>${w.to}:${w.slot}`;
  const state = () => JSON.stringify({ nodes: data.nodes, wires: data.wires });
  // Widths are measured where the canvas is in the page; heights follow from the shape and the inputs.
  const widthOf = (id) => views.get(id)?.width || widthGuess(nodeOf(id).kind);
  const roomOf = (node) => (node.kind === 'only' ? Math.max(widthOf(node.id), ONLY_ROOM) : widthOf(node.id));
  function heightOf(id) {
    const node = nodeOf(id);
    const shape = shapeOf(node.kind);
    return shape === 'chip' ? CHIP_H : shape === 'join' ? Math.max(PILL_H, 16 + portsOf(data, node).length * PORT_PITCH) : PILL_H;
  }
  const boxOf = (node) => { const tall = heightOf(node.id); return { x: node.x, y: node.y + LINE - tall / 2, w: widthOf(node.id), h: tall }; };
  const drawn = () => data.nodes.filter((n) => !folded.has(n.id));
  /** The conditions of an "Only if", from the first slot down. */
  const conditionsOf = (id) => data.wires.filter((w) => w.to === id && w.slot > 0).sort((a, b) => a.slot - b.slot).map((w) => nodeOf(w.from)).filter(Boolean);
  const subOf = (id) => [...subs.children].find((x) => x.dataset.id === id);
  /** The "Only if" whose conditions show: the chosen one, or that of the chosen condition. */
  const opened = () => {
    const id = selected?.node;
    return !id ? null : folded.get(id) || (nodeOf(id)?.kind === 'only' ? id : null);
  };

  // ---------- places

  /** Where the wire of a node leaves: of a folded condition, at its place under the chip while it shows. */
  function outAt(node) {
    if (folded.has(node.id)) {
      const sub = subOf(node.id);
      const only = boxOf(nodeOf(folded.get(node.id)));
      return sub ? { x: only.x + sub.offsetWidth, y: subs.offsetTop + sub.offsetTop + sub.offsetHeight / 2 } : { x: only.x, y: only.y };
    }
    return { x: node.x + widthOf(node.id), y: node.y + LINE };
  }
  /** The inputs of a node that are drawn: a folded condition has none. */
  const inputsOf = (node) => portsOf(data, node).filter((slot) => !data.wires.some((w) => w.to === node.id && w.slot === slot && folded.has(w.from)));
  function inAt(node, slot) {
    const ports = inputsOf(node);
    if (node.kind === 'only' && slot > 0) {
      const b = boxOf(node);
      const below = ports.filter((s) => s > 0);
      return { x: b.x + Math.round((b.w * (below.indexOf(slot) + 1)) / (below.length + 1)), y: b.y + b.h, below: true };
    }
    const at = shapeOf(node.kind) === 'join' ? (Math.max(0, ports.indexOf(slot)) - (ports.length - 1) / 2) * PORT_PITCH : 0;
    return { x: node.x, y: node.y + LINE + at };
  }
  /** A point of the window on the canvas. */
  const toWorld = (e) => { const r = world.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top }; };
  const toWindow = (p) => { const r = world.getBoundingClientRect(); return { x: r.left + p.x, y: r.top + p.y }; };

  function size() {
    let right = 0;
    let bottom = 0;
    for (const n of drawn()) {
      const b = boxOf(n);
      right = Math.max(right, b.x + b.w);
      bottom = Math.max(bottom, b.y + b.h);
    }
    if (!subs.hidden) {
      right = Math.max(right, subs.offsetLeft + subs.offsetWidth);
      bottom = Math.max(bottom, subs.offsetTop + subs.offsetHeight);
    }
    space.style.width = `${right - origin.x + 16}px`;
    space.style.height = `${bottom - origin.y + 16}px`;
  }

  /** Takes the widths as they are; true where one of them changed. */
  function measureWidths() {
    let other = false;
    for (const v of views.values()) {
      const width = v.el.offsetWidth || v.width;
      if (width !== v.width) { v.width = width; other = true; }
    }
    return other;
  }

  function measure() {
    if (measureWidths()) {
      // The inputs below a chip are spread along its width.
      for (const node of drawn().filter((n) => n.kind === 'only')) {
        const x = boxOf(node).x;
        for (const port of views.get(node.id).el.querySelectorAll('.xr-below')) port.style.left = `${inAt(node, Number(port.dataset.slot)).x - x - 1}px`;
      }
      for (const view of wires.values()) drawWire(view);
    }
    size();
  }

  /** The box of a node where it shows: its own, or its place under the "Only if". */
  function shownBox(id) {
    const n = nodeOf(id);
    if (!n) return null;
    if (!folded.has(id)) return boxOf(n);
    const sub = subOf(id);
    return sub ? { x: subs.offsetLeft, y: subs.offsetTop + sub.offsetTop, w: sub.offsetWidth, h: sub.offsetHeight } : null;
  }

  function reveal(id) {
    const b = shownBox(id);
    if (!b || !scroll.clientWidth) return;
    const x = b.x - origin.x;
    const y = b.y - origin.y;
    if (x < scroll.scrollLeft) scroll.scrollLeft = x - 20;
    else if (x + b.w > scroll.scrollLeft + scroll.clientWidth) scroll.scrollLeft = x + b.w + 20 - scroll.clientWidth;
    if (y < scroll.scrollTop) scroll.scrollTop = y - 20;
    else if (y + b.h > scroll.scrollTop + scroll.clientHeight) scroll.scrollTop = y + b.h + 20 - scroll.clientHeight;
  }

  // ---------- drawing

  /** What a condition says inside its "Only if" and on its own chip. */
  function conditionWords(node) {
    const words = describe(node);
    if (words.missing) return { text: lower(words.lines[0] || words.title), missing: true };
    if (node.kind === 'compare') return { text: `${words.title} ${lower(words.lines[0] || '')}` };
    const [times, days] = words.lines;
    // A schedule without a name of its own is its times.
    return { text: words.title === KINDS.schedule.name ? [times, days === 'Every day' ? '' : days].filter(Boolean).join(', ') : words.title };
  }
  const truthOf = (id) => (typeof status[id]?.on === 'boolean' ? status[id].on : undefined);
  const truth = (on) => (on === undefined ? null : h('span', { class: `xr-truth${on ? ' xr-true' : ''}` }, ` · ${on}`));

  function drawNode(node, v) {
    const kind = KINDS[node.kind];
    const words = describe(node);
    const shape = shapeOf(node.kind);
    const conditions = node.kind === 'only' ? conditionsOf(node.id) : [];
    const missing = words.missing || conditions.some((c) => describe(c).missing);
    v.el.className = `xr-node xr-${shape} xr-k-${node.kind} xr-f-${kind.family}${missing ? ' xr-missing' : ''}`;
    const inputs = data.wires.filter((w) => w.to === node.id).length;
    const count = kind.in === 'joined' || kind.in === 'only' ? `, ${inputs} ${inputs === 1 ? 'input' : 'inputs'}` : '';
    v.el.setAttribute('aria-label', `${FAMILIES[kind.family]}: ${[words.title, ...words.lines, ...conditions.map((c) => conditionWords(c).text)].join(', ')}${count}${missing ? ', something is still to choose' : ''}`);
    const warn = missing ? icon('warn', 'xr-warn') : null;
    v.title = h(shape === 'chip' ? 'span' : 'div', { class: 'xr-title' });
    v.status = h(shape === 'chip' ? 'span' : 'div', { class: 'xr-status' });
    v.line = shape === 'chip' ? null : h('div', { class: 'xr-line' });
    const b = boxOf(node);
    const ports = inputsOf(node).flatMap((slot, i) => {
      const at = inAt(node, slot);
      const taken = data.wires.some((w) => w.to === node.id && w.slot === slot);
      const port = h('i', { class: `xr-port xr-in xr-s-${takes(kind, slot)}${taken ? ' xr-taken' : ''}${at.below ? ' xr-below' : ''}`, dataset: { slot } });
      if (at.below) port.style.left = `${at.x - b.x - 1}px`;
      port.style.top = `${at.y - b.y - 1}px`;
      if (node.kind !== 'order') return [port];
      const number = h('span', { class: 'xr-portcap', 'aria-hidden': 'true' }, String(i + 1));
      number.style.top = `${at.y - b.y - 1}px`;
      return [port, number];
    });
    let out = null;
    if (kind.out) {
      out = h('i', { class: `xr-port xr-out xr-s-${kind.out}${data.wires.some((w) => w.from === node.id) ? ' xr-taken' : ''}` });
      out.style.top = `${node.y + LINE - b.y - 1}px`;
    }
    const inside = shape === 'chip' ? [icon(ICONS[node.kind], 'xr-ico'), v.title, v.status, warn]
      : [shape === 'pill' ? h('span', { class: 'xr-badge' }, icon(ICONS[node.kind])) : null,
        h('div', { class: 'xr-text' }, h('div', { class: 'xr-head-line' }, v.title, warn), v.line, v.status)];
    v.el.replaceChildren(...[...inside, ...ports, out].filter(Boolean));
    drawStatus(node.id);
  }

  /** The words of a node that may change with what runs: its second line, or what a chip says after the dot. */
  function drawStatus(id) {
    const v = views.get(id);
    const node = nodeOf(id);
    if (!v?.status || !node) return;
    const words = describe(node);
    const shape = shapeOf(node.kind);
    const lines = status[id]?.lines || [];
    const tone = lines.some((l) => l.tone === 'bad') ? 'bad' : ['ok', 'off'].find((t) => lines.every((l) => l.tone === t)) || '';
    const tip = lines.map((l) => l.text).join('\n');
    const said = (text, how = tone) => h('div', { class: `xr-said${how ? ` xr-${how}` : ''}`, title: tip }, h('i', {}), h('span', {}, text));
    if (shape !== 'chip') {
      // The first of a node's lines says what is still to choose; the rest are its parameters.
      const quiet = words.missing ? words.lines[0] : words.lines.join(' · ');
      v.title.textContent = shape === 'join' ? lower(words.title) : words.title;
      v.title.title = words.title;
      v.line.textContent = quiet;
      v.line.title = words.lines.join('\n');
      v.line.hidden = lines.length > 0 || !quiet;
      const seen = shape === 'join' && lines.every((l) => typeof l.seen === 'boolean') ? lines.filter((l) => l.seen).length : null;
      v.status.replaceChildren(...(!lines.length ? [] : seen === null ? [said(lines.map((l) => l.text).join(' · '))] : [said(`${seen} of ${lines.length} seen`, seen === lines.length ? 'ok' : 'off')]));
      return;
    }
    let parts;
    let all = words.title; // the whole text, for the tip
    if (node.kind === 'only') {
      const conditions = conditionsOf(id);
      const each = conditions.map((c) => ({ ...conditionWords(c), on: truthOf(c.id) }));
      // What the run said of the node itself stands for the truth of the moment.
      const now = (on) => (lines.length ? null : truth(on));
      const known = each.length && each.every((c) => c.on !== undefined);
      parts = !each.length ? ['only if', h('span', { class: 'xr-truth' }, ' · no condition')]
        : each.length > 2 ? [`only if ${each.length} conditions`, now(known ? each.every((c) => c.on) : undefined)]
          : ['only if ', ...each.flatMap((c, i) => [i ? ' and ' : '', c.text, now(c.on)])];
      all = !each.length ? 'Only if' : ['Only if', ...each.map((c) => (c.on === undefined ? c.text : `${c.text}: ${c.on}`))].join('\n');
    } else if (KINDS[node.kind].out === 'state') {
      const c = conditionWords(node);
      parts = [c.text, truth(truthOf(id))];
      all = c.text;
    } else parts = [lower(words.title)];
    v.title.replaceChildren(...parts.filter(Boolean));
    v.title.title = [all, ...words.lines, tip].filter(Boolean).join('\n');
    v.status.replaceChildren(...(lines.length && KINDS[node.kind].out !== 'state' ? [h('span', { class: `xr-said${tone ? ` xr-${tone}` : ''}`, title: tip }, ` · ${lines.map((l) => l.short || l.text).join(' · ')}`)] : []));
    fitChip(node, v);
  }

  /** A long sentence in a chip is cut before the chip reaches what follows it on its line. */
  function fitChip(node, v) {
    v.el.style.maxWidth = '';
    const near = data.wires.filter((w) => w.from === node.id).map((w) => nodeOf(w.to)).filter((n) => n && n.x > node.x && Math.abs(n.y - node.y) < 30);
    if (!near.length || !v.status.firstChild || !v.el.offsetWidth) return;
    v.status.hidden = true;
    const without = v.el.offsetWidth;
    v.status.hidden = false;
    v.el.style.maxWidth = `${Math.max(Math.min(...near.map((n) => n.x)) - node.x - 12, without + 48)}px`;
  }

  /** The folded conditions under the chosen "Only if", each with its cross, and "+ condition". */
  function drawSubs() {
    const id = opened();
    subs.hidden = !id;
    if (!id) { subsDrawn = ''; subs.replaceChildren(); return; }
    const all = conditionsOf(id);
    const list = all.filter((c) => folded.has(c.id)).map((c) => ({ id: c.id, kind: c.kind, ...conditionWords(c), on: truthOf(c.id) }));
    const more = all.length < CONDITIONS_AT_MOST;
    const from = JSON.stringify([id, selected.node, more, list]);
    // Only what changed is drawn anew: a press on a button that is replaced gets no click.
    if (from !== subsDrawn) {
      subsDrawn = from;
      subs.replaceChildren(...list.map((c) => h('div', { class: `xr-sub${c.missing ? ' xr-missing' : ''}${selected.node === c.id ? ' xr-sel' : ''}`, id: `${uid}-${c.id}`, dataset: { id: c.id }, title: c.text },
        icon(ICONS[c.kind], 'xr-ico'), h('span', { class: 'xr-subtext' }, c.text), truth(c.on),
        h('button', { class: 'xr-x', type: 'button', 'aria-label': `Remove the condition ${c.text}`, title: 'Remove this condition', onclick: () => removeCondition(c.id) }, icon('close')),
        h('i', { class: 'xr-port xr-out xr-s-state xr-taken' }))),
      ...(more ? [h('button', { class: 'xr-addcond', type: 'button', onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(); conditionMenu(r.left, r.bottom + 4, id); } }, '+ condition')] : []));
    }
    const b = boxOf(nodeOf(id));
    subs.style.left = `${b.x}px`;
    subs.style.top = `${b.y + b.h + 8}px`;
  }

  function position(node) {
    const v = views.get(node.id);
    const b = boxOf(node);
    v.el.style.left = `${b.x}px`;
    v.el.style.top = `${b.y}px`;
    v.el.style.height = `${b.h}px`;
  }

  function drawWire(view) {
    const from = nodeOf(view.wire.from);
    const to = nodeOf(view.wire.to);
    const d = curve(outAt(from), inAt(to, view.wire.slot));
    view.line.setAttribute('d', d);
    view.hit.setAttribute('d', d);
    if (plusKey === keyOf(view.wire)) placePlus(view);
  }

  /** The canvas begins left of or above 0 where a node lies there. */
  function place() {
    const boxed = drawn().map(boxOf);
    origin = { x: Math.min(0, ...boxed.map((b) => b.x - 20)), y: Math.min(0, ...boxed.map((b) => Math.floor(b.y - 20))) };
    world.style.left = `${-origin.x}px`;
    world.style.top = `${-origin.y}px`;
  }

  function render() {
    folded = foldsOf(data);
    place();
    for (const [id, v] of views) if (!nodeOf(id) || folded.has(id)) { sized.unobserve(v.el); v.el.remove(); views.delete(id); }
    for (const node of drawn()) {
      let v = views.get(node.id);
      if (!v) {
        v = { el: h('div', { role: 'group', id: `${uid}-${node.id}`, dataset: { id: node.id } }), width: 0 };
        views.set(node.id, v);
        boxes.append(v.el);
        sized.observe(v.el);
      }
      drawNode(node, v);
      position(node);
    }
    // The inputs below a chip and the wires depend on how wide the nodes turned out.
    if (measureWidths()) for (const node of drawn()) drawNode(node, views.get(node.id));
    wires.clear();
    plusHide();
    svg.replaceChildren();
    subsDrawn = '';
    for (const wire of data.wires) {
      const from = nodeOf(wire.from);
      if (!from || !nodeOf(wire.to) || folded.has(wire.from)) continue;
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
    legend.hidden = ![...wires.values()].some((w) => KINDS[nodeOf(w.wire.from).kind].out === 'state');
    marks();
    size();
  }

  /** The classes of selection and of the lit way, and the conditions that show under the chosen chip. */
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
    drawSubs();
    size();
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

  /** A place from `at` downwards, then further right, where a node of this kind covers no other. */
  function freePlace(at, kind) {
    const w = widthGuess(kind);
    const half = (shapeOf(kind) === 'chip' ? CHIP_H : PILL_H) / 2;
    const taken = (x, y) => drawn().map(boxOf).some((b) => x < b.x + b.w + 16 && x + w + 16 > b.x && y + LINE - half < b.y + b.h + 12 && y + LINE + half + 12 > b.y);
    let x = snap(at.x);
    for (let tries = 0; tries < NODES_AT_MOST; tries += 1, x += 220) {
      for (let y = snap(at.y); y < at.y + 600; y += GRID) if (!taken(x, y)) return { x, y };
    }
    return { x, y: snap(at.y) };
  }

  /** `id` and all that follows it move right by `by`. */
  function shiftFrom(id, by) {
    const moved = new Set([id]);
    for (const from of moved) for (const w of data.wires) if (w.from === from) moved.add(w.to);
    for (const n of data.nodes) if (moved.has(n.id)) n.x += snapUp(by);
  }

  /** A chip that grew pushes what follows it on the same line, so that its wire stays to be seen. */
  function makeRoom(node) {
    for (const w of data.wires.filter((x) => x.from === node.id)) {
      const next = nodeOf(w.to);
      const by = node.x + widthOf(node.id) + 30 - next.x;
      if (Math.abs(next.y - node.y) < 30 && next.x >= node.x && by > 0) shiftFrom(next.id, by);
    }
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
    const before = picked() && (folded.has(picked().id) ? nodeOf(folded.get(picked().id)) : picked());
    const near = before ? { x: before.x + roomOf(before) + GAP, y: before.y } : { x: origin.x + scroll.scrollLeft + 30, y: origin.y + scroll.scrollTop + 30 };
    const node = { ...make(kind, at || freePlace(near, kind)), ...params };
    change(() => {
      data.nodes.push(node);
      const slot = from ? slotFor(from, node.id) : undefined;
      if (slot !== undefined) data.wires.push({ from, to: node.id, slot });
    });
    choose({ node: node.id });
    reveal(node.id);
    return node.id;
  }

  /** A node into a wire: on its line where that is level, with what follows moved on to make room. */
  function insert(kind, key) {
    const wire = data.wires.find((w) => keyOf(w) === key);
    if (!wire || full() || wiresFull()) return;
    const from = nodeOf(wire.from);
    const to = nodeOf(wire.to);
    const a = outAt(from);
    const b = inAt(to, wire.slot);
    const width = widthGuess(kind) === ONLY_ROOM ? 180 : widthGuess(kind);
    const level = Math.abs(to.y - from.y) < 30 && b.x > a.x;
    const at = level ? { x: snapUp(Math.max(a.x + 40, a.x + (b.x - a.x - width) / 2)), y: from.y }
      : freePlace({ x: (a.x + b.x - width) / 2, y: (a.y + b.y) / 2 - LINE }, kind);
    const node = make(kind, at);
    change(() => {
      if (level && node.x + width + 40 > b.x) shiftFrom(to.id, node.x + width + 40 - b.x);
      data.nodes.push(node);
      data.wires.splice(data.wires.indexOf(wire), 1, { from: wire.from, to: node.id, slot: 0 }, { from: node.id, to: wire.to, slot: wire.slot });
    });
    choose({ node: node.id });
    reveal(node.id);
  }

  /** A new state node as a condition of an "Only if", said in its chip from the start. */
  function addCondition(id, kind) {
    const only = nodeOf(id);
    if (!only || full() || wiresFull()) return;
    const slot = portsOf(data, only).find((s) => s > 0 && !data.wires.some((w) => w.to === id && w.slot === s));
    if (slot === undefined) return;
    // Its place is where it would lie if it were wired to a second chip.
    const node = make(kind, { x: only.x, y: only.y + 70 });
    change(() => {
      const width = widthOf(id);
      data.nodes.push(node);
      data.wires.push({ from: node.id, to: id, slot });
      render();
      if (widthOf(id) > width) makeRoom(only);
    });
    choose({ node: node.id });
    reveal(node.id);
  }

  function removeCondition(id) {
    const only = folded.get(id);
    change(() => {
      data.nodes = data.nodes.filter((n) => n.id !== id);
      data.wires = data.wires.filter((w) => w.from !== id);
      closeSlots(data);
    });
    choose({ node: only });
    scroll.focus({ preventScroll: true });
  }

  const connect = (from, to, slot) => !wiresFull() && change(() => { if (fits(data, from, to, slot)) data.wires.push({ from, to, slot }); });

  function remove() {
    if (!selected) return;
    const { node, wire } = selected;
    if (folded.has(node)) { removeCondition(node); return; }
    change(() => {
      // The conditions said in a chip go with it.
      const gone = new Set([node, ...[...folded].filter(([, only]) => only === node).map(([id]) => id)]);
      data.nodes = data.nodes.filter((n) => !gone.has(n.id));
      data.wires = data.wires.filter((w) => !gone.has(w.from) && !gone.has(w.to) && keyOf(w) !== wire);
      closeSlots(data);
    });
  }

  function tidy() {
    change(() => {
      const places = layout(data, { folded, widthOf, heightOf, room: (scroll.clientWidth || 10000) - 16 });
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

  const conditionMenu = (x, y, only) => openMenu(x, y, entries(ofFamily('state'), (k) => addCondition(only, k)), 'Add a condition');

  /** What can follow the output of `from`; the chosen one comes at `at`, wired. */
  function followMenu(x, y, from, at) {
    if (wiresFull()) return;
    const event = KINDS[nodeOf(from).kind].out === 'event';
    const run = (k) => {
      const node = nodeOf(from);
      // A drop near the line of its source lands on it.
      const near = at && Math.abs(at.y - node.y) <= 30 ? { x: at.x, y: node.y } : at;
      add(k, near || freePlace({ x: node.x + roomOf(node) + GAP, y: node.y }, k), from);
    };
    openMenu(x, y, event ? [...entries(LOGIC, run), { sep: true }, ...entries(ACTIONS, run)] : entries(['only'], run), `What can follow this ${event ? 'event' : 'state'}`);
  }

  // ---------- the "+" on a wire

  function placePlus(view) {
    const p = view.line.getPointAtLength(view.line.getTotalLength() / 2);
    plus.style.left = `${p.x}px`;
    plus.style.top = `${p.y}px`;
  }
  function plusShow(key) {
    clearTimeout(plusTimer);
    const view = wires.get(key);
    // Only an event wire has something that fits in between.
    if (!view || KINDS[nodeOf(view.wire.from).kind].out !== 'event') return;
    plusKey = key;
    placePlus(view);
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
    const run = (k) => insert(k, key);
    openMenu(r.right + 4, r.top, [...entries(['once', 'wait', 'only'], run), { sep: true }, ...entries(['all', 'any', 'order'], run)], 'Add into this wire');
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
  const targets = (from) => drawn().flatMap((n) => inputsOf(n).filter((slot) => fits(data, from, n.id, slot)).map((slot) => ({ to: n.id, slot, ...inAt(n, slot) })));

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
    position(node);
    for (const [id, v] of views) if (shapeOf(nodeOf(id).kind) === 'chip') fitChip(nodeOf(id), v);
    measure();
    for (const view of wires.values()) if (view.wire.from === node.id || view.wire.to === node.id) drawWire(view);
    drawSubs();
  }

  function down(e) {
    if (e.button !== 0 || e.target.closest('button')) return; // the "+" and the buttons under a chip press themselves
    // The canvas has the focus whatever was pressed on it, for the keys.
    e.preventDefault();
    scroll.classList.add('xr-mouse'); // no ring round the whole canvas after a press
    scroll.focus({ preventScroll: true });
    if (act && act.type !== 'wire') drop(); // its release was lost outside the window
    const node = e.target.closest('.xr-node, .xr-sub');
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
      if (e.target.classList.contains('xr-in') || folded.has(id)) return;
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
      const empty = scroll.contains(e.target) && !e.target.closest('.xr-node, .xr-subs');
      wireEnd(target);
      if (!target && empty) followMenu(e.clientX, e.clientY, from, { x: at.x, y: Math.max(origin.y, at.y - LINE) });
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

  const centre = (n) => { const b = shownBox(n.id); return b && { key: n.id, x: b.x + b.w / 2, y: b.y + b.h / 2 }; };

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
    const b = picked() && shownBox(picked().id);
    if (b) return toWindow({ x: b.x + b.w + 6, y: b.y });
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
        const list = data.nodes.map(centre).filter(Boolean);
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
      const list = data.wires.filter((w) => (w.from === id || w.to === id) && wires.has(keyOf(w))).map(keyOf);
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
      if (at < 0) return;
      const chip = folded.get(node.id) || (shapeOf(data.nodes[at].kind) === 'chip' ? node.id : null);
      const width = chip && widthOf(chip);
      data.nodes[at] = copyOf(node);
      if (!chip) return;
      render();
      if (widthOf(chip) > width) makeRoom(nodeOf(chip));
    }, more)) stretch = { id: node.id, at: now };
  }

  function setStatus(map) {
    status = map || {};
    for (const id of views.keys()) drawStatus(id);
    drawSubs();
    measure();
  }

  function flash(id) {
    const v = views.get(folded.get(id) || id);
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

  // Widths are only known once the canvas is in the page, and change with a font that arrives late.
  const sized = new ResizeObserver(() => measure());
  setRule(rule);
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
