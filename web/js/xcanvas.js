// XRules: the canvas of one rule, nodes joined by wires that run from top to bottom: events and actions are pills of one
// line, the logic with one input is a small pill (a chip) on the wire, a join is one with its inputs, and a state that
// only one "Only if" takes is said inside that chip and drawn beside it only while it is chosen. What stands in a node
// is set in a dialog of the page, which hands in the words (`describe`), hears of every change and is asked for the
// dialog of a node (`onSettings`). The shape of a rule is the service's (xrules.rs): kinds, inputs and limits here say the same.
import { h, icon, toast } from './util.js';
import { menuAt, closeDialogs, isMenuKey } from './ui.js';
import { addDialog } from './xadd.js';
import { copyOf, daysList, hostOf, modbusWrites, nodeKind, quoted, RELATIONS, TABLES } from './xwords.js';
import { bare, isStep, restored } from './xsecret.js';
import { problems } from './xcheck.js';

const NODES_AT_MOST = 40;
const WIRES_AT_MOST = 80;
const JOINED_AT_MOST = 8; // inputs of "All within", "Any of" and "In order"
const CONDITIONS_AT_MOST = 4; // slots 1 to 4 of "Only if"
const INTO_WIRE = ['once', 'wait', 'only', 'all', 'any', 'order']; // what fits into an event wire
const STEPS_AT_MOST = 100;

// Places on the canvas, in its own pixels. A node is centred on the point `AXIS` right of its `x` and `LINE` below its
// `y` whatever its shape, so nodes with the same `x` stand on one vertical wire.
const AXIS = 130;
const LINE = 22;
const PILL_H = 30;
const CHIP_H = 22; // chips and joins
const GRID = 10;
const GAP = 30; // between a node and the one below it: room for the "+" on the wire
const BESIDE = 20; // between nodes side by side
const APART = 32; // between chains that are not joined

const snap = (v) => Math.round(v / GRID) * GRID;
const lower = (text) => text.charAt(0).toLowerCase() + text.slice(1);

// ---------- the kinds

const KINDS = {
  event: { name: 'Event', help: 'Starts when Milestone reports the chosen event.', family: 'event', in: null, out: 'event', make: () => ({ group: '', event: '', sources: [] }) },
  hook: { name: 'HTTP request arrives', help: 'Starts when another program calls the address of this node.', family: 'event', in: null, out: 'event', make: () => ({ key: '', auth: 'none', secret: {} }) },
  modbus: { name: 'Modbus value', help: 'Reads a Modbus TCP device and starts when the value changes, or at every reading.', family: 'event', in: null, out: 'event', make: () => ({ host: '', port: 502, unit: 1, table: 'holding', address: 0, type: 'uint16', order: 'high', factor: 1, every: 5, fires: 'change', name: 'value' }) },
  time: { name: 'Time', help: 'Starts every so many minutes, or at a time of day.', family: 'event', in: null, out: 'event', make: () => ({ every: 60 }) },
  button: { name: 'Button', help: 'Starts when somebody presses it on this page.', family: 'event', in: null, out: 'event', make: () => ({}) },
  schedule: { name: 'Schedule', help: 'True between two times of day, on the chosen days.', family: 'state', in: null, out: 'state', make: () => ({ from: '22:00', to: '06:00', days: [] }) },
  compare: { name: 'Compare a data point', help: 'True while a data point is as said.', family: 'state', in: null, out: 'state', make: () => ({ point: '', is: 'atleast', value: 1 }) },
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
  point: { name: 'Change a data point', help: 'Counts, switches or sets a data point.', family: 'action', in: 'one', out: null, make: () => ({ point: '', op: 'up', value: 1 }) },
  modbusWrite: { name: 'Write to Modbus', help: 'Writes a coil or a register of a Modbus TCP device.', family: 'action', in: 'one', out: null, make: () => ({ host: '', port: 502, unit: 1, table: 'holding', address: 0, type: 'uint16', order: 'high', factor: 1, value: 0 }) },
  http: { name: 'Send an HTTP request', help: 'Sends a GET or POST to an address.', family: 'action', in: 'one', out: null, make: () => ({ method: 'GET', url: '', content: 'json', auth: 'none', anyCertificate: false, secret: {} }) },
};
export const ICONS = { event: 'bolt', time: 'clock', schedule: 'calendarclock', compare: 'database', all: 'flow', any: 'flow', order: 'flow', once: 'hourglass', wait: 'timelapse', only: 'filter', wall: 'wall', bookmark: 'tag', trigger: 'siren', output: 'output', point: 'database', hook: 'inbound', http: 'send', modbus: 'chip', modbusWrite: 'chip', button: 'play' };
/** How a kind is drawn: a pill, a chip on a wire, or a join with its inputs. */
const shapeOf = (kind) => (KINDS[kind].in === 'joined' ? 'join' : KINDS[kind].family === 'state' || (KINDS[kind].family === 'logic') ? 'chip' : 'pill');
/** The width to plan with for a node that is not drawn yet. */
const widthGuess = (kind) => (shapeOf(kind) === 'pill' ? 150 : 90);
const heightFor = (kind) => (shapeOf(kind) === 'pill' ? PILL_H : CHIP_H);
const FAMILIES = { event: 'Event', state: 'State', logic: 'Logic', action: 'Action' };
/** What a kind of node is called in menus and dialogs, and its family. */
export const kindName = (kind) => KINDS[kind]?.name || kind;
export const familyName = (kind) => FAMILIES[KINDS[kind]?.family] || '';

// ---------- words

/** The ways to sign in, as they are called. */
export const SIGN_INS = { none: 'None', basic: 'Basic', digest: 'Digest', bearer: 'Bearer token', apikey: 'API key in a header', query: 'API key in the address' };

/** What an HTTP node still lacks to sign in, as the service asks for it (xhttp.rs). */
function signInNeeds(node, need) {
  if ((node.auth === 'basic' || node.auth === 'digest') && !node.user) need.push('Write the user name');
  if ((node.auth === 'apikey' || node.auth === 'query') && !node.name) need.push('Write the name of the key');
  if (node.auth && node.auth !== 'none' && !node.secret?.set && !node.secret?.value) need.push('Type the password, token or key');
}

/**
 * What stands on a node, in plain words from its parameters: { title, lines (at most three), missing }. A node is
 * `missing` where something is still to be chosen or a value is wrong (`problems`, which says it in the first line).
 * The page hands in the names it knows: the node's `label`, and for the wall `shown` ({ view, to }), and the `nodes` of
 * the rule.
 */
export function nodeWords(node, nodes = []) {
  const label = node.label || '';
  const wrong = problems(node, nodes).map((p) => p.said);
  const need = []; // what is still to be chosen
  const say = (title, ...lines) => ({ title, lines: [...wrong, ...need, ...lines.filter(Boolean)].slice(0, 3), missing: wrong.length + need.length > 0 });
  const chosen = (value, words) => { if (!value) need.push(words); };
  switch (node.kind) {
    case 'event': {
      chosen(node.event, 'Choose the event');
      const n = node.sources?.length || 0;
      return say(label || 'Event', node.event ? (n ? `${n} ${n === 1 ? 'source' : 'sources'}` : 'Any source') : '');
    }
    case 'hook': {
      if ((node.picks || []).some((p) => !p.name || (p.from !== 'text' && !p.path))) need.push('Finish the values');
      signInNeeds(node, need);
      return say(label || 'HTTP request arrives', node.auth === 'none' ? 'No sign-in' : SIGN_INS[node.auth] || '');
    }
    case 'modbus': {
      chosen(node.host, 'Write the host');
      chosen(node.name, 'Name the value');
      return say(label || `Modbus ${TABLES[node.table] || node.table} ${node.address}`, node.fires === 'always' ? `Every ${node.every} s` : 'When it changes');
    }
    case 'modbusWrite': {
      chosen(node.host, 'Write the host');
      if (node.from !== undefined) chosen(node.from, 'Choose the value');
      return say(label || `Write ${TABLES[node.table] || node.table} ${node.address}`, modbusWrites(node));
    }
    case 'http': {
      chosen(node.url, 'Write the address');
      signInNeeds(node, need);
      const host = hostOf(node.url);
      return say(label || 'Send HTTP request', host ? `${node.method} to ${host}` : '');
    }
    case 'button': return say(label || 'Button', 'Press to start the rule');
    case 'time': {
      if (node.at) return say(`${daysList(node.days) || 'Every day'} at ${node.at}`);
      return say(node.every === 60 ? 'Every hour' : node.every === 1 ? 'Every minute' : `Every ${node.every} min`);
    }
    case 'schedule': return say(label || 'Schedule', `${node.from} to ${node.to}`, daysList(node.days) || 'Every day');
    case 'compare': {
      const picked = node.pick !== undefined;
      chosen(picked ? node.pick : node.point, picked ? 'Choose the value' : 'Choose the data point');
      const is = node.is === 'missing' ? 'Is missing' : nodeKind(node) === 'switch' ? `Is ${node.is}` : nodeKind(node) === 'text' ? `Is exactly ${quoted(node.text, 24)}` : `${RELATIONS[node.is] || node.is} ${node.value}`;
      return say(picked ? (node.pick ? `{${node.pick}}` : 'Picked value') : label || 'Data point', is);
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
      if (node.from !== undefined) {
        chosen(node.from, 'Choose the value');
        return say(node.from ? `Set to {${node.from}}` : 'Set', label);
      }
      const does = nodeKind(node) === 'switch' ? { on: 'Switch on', off: 'Switch off', toggle: 'Switch over' }[node.op]
        : nodeKind(node) === 'text' ? `Set to ${quoted(node.text, 24)}`
          : node.op === 'set' ? `Set to ${value}` : `Count ${node.op === 'down' ? 'down' : 'up'} by ${value}`;
      return say(does, label);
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
 * Nodes of one row, in their order, each as near to where it wants to be as the others let it: those that would cover
 * each other are moved together, around the middle of what they want. `items` are { want, width, gap } by their centre;
 * the answer is the centres.
 */
function spread(items) {
  const blocks = [];
  for (const item of items) {
    let block = { at: [0], items: [item], mid: item.want };
    for (let before = blocks.at(-1); before; before = blocks.at(-1)) {
      const last = before.items.at(-1);
      const step = before.at.at(-1) + (last.width + block.items[0].width) / 2 + last.gap;
      if (before.mid + step <= block.mid) break;
      const at = [...before.at, ...block.at.map((a) => a + step)];
      const all = [...before.items, ...block.items];
      block = { at, items: all, mid: all.reduce((sum, x, i) => sum + x.want - at[i], 0) / all.length };
      blocks.pop();
    }
    blocks.push(block);
  }
  return blocks.flatMap((b) => b.at.map((a) => b.mid + a));
}

/**
 * Where "Tidy up" puts the nodes that are drawn: Map id → { x, y }. Each connected part is a column of its own, in rows
 * from top to bottom: a chain stands straight, what follows the same output side by side below it, what leads into the
 * same join side by side above it, and a state that is drawn to the right of what takes it. Actions that do not fit
 * side by side into `room` take a further row.
 */
function layout(rule, { folded, widthOf, room }) {
  const nodes = rule.nodes.filter((n) => !folded.has(n.id)).sort((a, b) => a.x - b.x || a.y - b.y);
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const into = new Map(nodes.map((n) => [n.id, []]));
  const outOf = new Map(nodes.map((n) => [n.id, []]));
  for (const w of [...rule.wires].sort((a, b) => a.slot - b.slot)) {
    if (!byId.has(w.from) || !byId.has(w.to)) continue;
    into.get(w.to).push(w.from);
    outOf.get(w.from).push(w.to);
  }
  const isState = (id) => KINDS[byId.get(id).kind].out === 'state';
  const tallOf = (id) => heightFor(byId.get(id).kind);
  const before = (id) => into.get(id).filter((f) => !isState(f));
  const depth = new Map();
  const deep = (id, on) => {
    if (depth.has(id)) return depth.get(id);
    if (on.has(id)) return 0; // a circle cannot be made here; a stored one must not hang the page
    on.add(id);
    const d = Math.max(0, ...before(id).map((from) => deep(from, on) + 1));
    depth.set(id, d);
    return d;
  };
  for (const n of nodes) deep(n.id, new Set());
  // What starts something stands right above what it starts.
  for (const n of nodes) {
    if (!into.get(n.id).length && outOf.get(n.id).length) depth.set(n.id, Math.max(0, Math.min(...outOf.get(n.id).map((to) => depth.get(to))) - 1));
  }

  const seen = new Set();
  const places = new Map();
  let left = 0;
  const parts = [];
  for (const first of nodes) {
    if (seen.has(first.id)) continue;
    const part = [first.id];
    seen.add(first.id);
    for (const id of part) {
      for (const next of [...into.get(id), ...outOf.get(id)]) if (!seen.has(next)) { seen.add(next); part.push(next); }
    }
    parts.push(part);
  }
  for (const part of parts) {
    // The order from left to right: that of the inputs, followed back from the ends.
    const order = new Map();
    const visit = (id) => {
      if (order.has(id)) return;
      order.set(id, 0);
      for (const from of into.get(id)) visit(from);
      order.set(id, order.size);
    };
    part.filter((id) => !outOf.get(id).length).sort((a, b) => byId.get(a).x - byId.get(b).x).forEach(visit);
    part.forEach(visit);

    const flow = part.filter((id) => !isState(id)).sort((a, b) => order.get(a) - order.get(b));
    const byDepth = [];
    for (const id of flow) (byDepth[depth.get(id)] ||= []).push(id);
    const rows = []; // { ids, split }
    for (const ids of byDepth.filter(Boolean)) {
      const wide = ids.reduce((sum, id) => sum + widthOf(id) + BESIDE, -BESIDE);
      if (wide <= room || ids.some((id) => outOf.get(id).length)) { rows.push({ ids }); continue; }
      let row = [];
      let used = 0;
      for (const id of ids) {
        if (row.length && used + 12 + widthOf(id) > room) { rows.push({ ids: row, split: true }); row = []; used = 0; }
        used += (row.length ? 12 : 0) + widthOf(id);
        row.push(id);
      }
      rows.push({ ids: row, split: true });
    }

    const at = new Map(); // id → centre
    const gapOf = (row) => (row.split ? 12 : BESIDE);
    const settle = (row, want) => {
      const items = row.ids.map((id) => ({ want: want(id), width: widthOf(id), gap: gapOf(row) }));
      spread(items).forEach((x, i) => at.set(row.ids[i], x));
    };
    const mean = (ids, or) => (ids.length ? ids.reduce((sum, id) => sum + at.get(id), 0) / ids.length : or);
    for (const row of rows) {
      let x = 0;
      for (const id of row.ids) { at.set(id, x + widthOf(id) / 2); x += widthOf(id) + gapOf(row); }
    }
    const down = () => { for (const row of rows) settle(row, (id) => mean(before(id), at.get(id))); };
    for (let pass = 0; pass < 4; pass += 1) {
      down();
      for (const row of [...rows].reverse()) settle(row, (id) => mean(outOf.get(id), at.get(id)));
    }
    down();
    // The wire to a further row of actions runs down between two of the row above it.
    for (const row of rows) {
      if (!row.split || row.ids.length !== 2) continue;
      const axis = mean(before(row.ids[0]), null);
      if (axis === null) continue;
      at.set(row.ids[0], axis - 6 - widthOf(row.ids[0]) / 2);
      at.set(row.ids[1], axis + 6 + widthOf(row.ids[1]) / 2);
    }

    const mid = new Map(); // id → height of its centre
    let bottom = 20;
    rows.forEach((row, i) => {
      const tall = Math.max(...row.ids.map(tallOf));
      const top = bottom + (!i ? 0 : row.split && rows[i - 1].split ? 12 : GAP);
      for (const id of row.ids) mid.set(id, top + tall / 2);
      bottom = top + tall;
    });
    // A state that is drawn stands beside what takes it, below another that is there.
    let under = -Infinity;
    for (const id of part.filter(isState).sort((a, b) => order.get(a) - order.get(b))) {
      const takers = outOf.get(id).filter((to) => mid.has(to));
      let y = takers.length ? takers.reduce((sum, to) => sum + mid.get(to), 0) / takers.length : 20 + CHIP_H / 2;
      y = Math.max(y, under + CHIP_H + 12);
      const beside = [...mid.keys()].filter((o) => Math.abs(mid.get(o) - y) < (tallOf(o) + CHIP_H) / 2 + 4);
      const right = Math.max(...beside.map((o) => at.get(o) + widthOf(o) / 2), ...takers.map((o) => at.get(o) + widthOf(o) / 2), -30);
      at.set(id, right + 30 + widthOf(id) / 2);
      mid.set(id, y);
      under = y;
    }

    const least = Math.min(...part.map((id) => at.get(id) - widthOf(id) / 2));
    for (const id of part) places.set(id, { x: left + at.get(id) - least, y: Math.round(mid.get(id) - LINE) });
    left += Math.max(...part.map((id) => at.get(id) + widthOf(id) / 2)) - least + APART;
  }
  // A margin at the left, a small one where the drawing needs the whole width.
  const margin = left - APART > room - 14 ? 6 : 20;
  for (const p of places.values()) p.x = snap(p.x + margin - AXIS);
  return places;
}

/**
 * Whether a rule was arranged from left to right: it is wider than high, its wires run mostly to the right and none runs
 * straight down (what follows one output side by side, from top to bottom, has one of those).
 */
function sideways(rule) {
  const at = new Map(rule.nodes.map((n) => [n.id, n]));
  const wires = rule.wires.filter((w) => at.has(w.from) && at.has(w.to) && KINDS[at.get(w.from).kind].out === 'event')
    .map((w) => ({ dx: at.get(w.to).x - at.get(w.from).x, dy: at.get(w.to).y - at.get(w.from).y }));
  const span = (key) => Math.max(...rule.nodes.map((n) => n[key])) - Math.min(...rule.nodes.map((n) => n[key]));
  return wires.filter((w) => w.dx > Math.abs(w.dy)).length * 2 > wires.length
    && !wires.some((w) => Math.abs(w.dx) < 60 && w.dy > 40) && span('x') > span('y');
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

const OUTWARDS = { top: [0, -1], bottom: [0, 1], left: [-1, 0], right: [1, 0] };

/**
 * A wire from an output to an input, leaving and entering square to the sides they are on (`side`). One from a bottom to
 * a top that lies higher goes round.
 */
function curve(a, b) {
  const into = b.side || 'top';
  if (a.side === 'bottom' && into === 'top' && b.y < a.y) {
    const x = Math.abs(a.x - b.x) >= 120 ? (a.x + b.x) / 2 : Math.max(a.x, b.x) + 150;
    const y = (a.y + b.y) / 2;
    return `M${a.x} ${a.y} C${a.x} ${a.y + 50} ${x} ${a.y + 50} ${x} ${y} C${x} ${b.y - 50} ${b.x} ${b.y - 50} ${b.x} ${b.y}`;
  }
  const along = a.side === 'bottom' && into === 'top' ? Math.abs(b.y - a.y) * 0.5 + Math.abs(b.x - a.x) * 0.1 : Math.hypot(b.x - a.x, b.y - a.y) / 2;
  const d = Math.max(16, Math.min(100, along));
  const [ax, ay] = OUTWARDS[a.side];
  const [bx, by] = OUTWARDS[into];
  return `M${a.x} ${a.y} C${a.x + ax * d} ${a.y + ay * d} ${b.x + bx * d} ${b.y + by * d} ${b.x} ${b.y}`;
}

const svgEl = (tag, cls) => {
  const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
  if (cls) el.setAttribute('class', cls);
  return el;
};

let canvases = 0; // how many canvases this page has made: each gets element ids of its own

/**
 * The canvas of a rule. `onChange(rule)` after every change, `onSettings(id)` when the dialog of a node is asked for
 * (a double press, Enter, the pencil beside it, its menu, or a node just added that lacks something).
 * `describe(node)` gives { title, lines, missing }. `press(id)` presses a "Button" node, `pressBlocked()` says why that
 * is not possible now, or ''. `nodeEntries(node)` are the page's own entries of the menu of a node.
 */
export function ruleCanvas({ rule, onChange, onSettings, describe = nodeWords, press, pressBlocked = () => '', nodeEntries = () => [] } = {}) {
  const uid = `xr${++canvases}`; // the prefix of this canvas's element ids, nothing secret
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
  let subsDrawn = ''; // what the conditions beside the chosen "Only if" were drawn from
  let old = false; // the rule was opened arranged from left to right, and nothing was said to that yet
  const flashing = new Map(); // element → timer
  let plusKey = null;
  let plusTimer = 0;
  let menu = null;
  let highest = 0; // the highest number of a node id the rule has had while it is edited: none is handed out again

  const svg = svgEl('svg', 'xr-wires');
  svg.setAttribute('aria-hidden', 'true');
  const draft = svgEl('path', 'xr-wire xr-draft');
  const boxes = h('div', {});
  const subs = h('div', { class: 'xr-subs', hidden: true });
  const plus = h('button', { class: 'xr-plus', type: 'button', tabindex: '-1', hidden: true, 'aria-label': 'Add a node into this wire', title: 'Add a node into this wire' }, icon('plus'));
  const world = h('div', { class: 'xr-world' });
  world.append(svg, boxes, subs, plus);
  const space = h('div', { class: 'xr-space' }, world);
  const scroll = h('div', { class: 'xr-scroll', tabindex: '0', role: 'application', 'aria-label': 'The nodes of the rule. Arrow keys choose a node, A adds one, C starts a wire.' }, space);
  const hint = h('div', { class: 'xr-hint', hidden: true }, h('p', {}, 'Add an event to start a rule.'),
    h('button', { class: 'pill small', type: 'button', onclick: () => openAdd() }, 'Add…'));
  const legend = h('div', { class: 'xr-legend', 'aria-hidden': 'true' }, h('span', {}, h('i', {}), 'State, true or false'));
  const live = h('div', { class: 'xr-live', 'aria-live': 'polite' });
  const notice = h('div', { class: 'xr-old', hidden: true }, h('span', {}, 'This rule was arranged from left to right. Tidy up arranges it from top to bottom.'),
    h('button', { class: 'pill tiny', type: 'button', onclick: () => { tidy(); scroll.focus({ preventScroll: true }); } }, 'Tidy up'),
    h('button', { class: 'xr-x', type: 'button', 'aria-label': 'Close', title: 'Close', onclick: () => { noticed(false); scroll.focus({ preventScroll: true }); } }, icon('close')));
  const el = h('div', { class: 'xr' }, notice, scroll, hint, legend, live);

  const nodeOf = (id) => data.nodes.find((n) => n.id === id);
  const keyOf = (w) => `${w.from}>${w.to}:${w.slot}`;
  const state = () => JSON.stringify({ nodes: data.nodes, wires: data.wires });
  // Widths are measured where the canvas is in the page; heights follow from the shape.
  const widthOf = (id) => views.get(id)?.width || widthGuess(nodeOf(id).kind);
  const heightOf = (id) => heightFor(nodeOf(id).kind);
  const boxOf = (node) => {
    const w = widthOf(node.id);
    const tall = heightOf(node.id);
    return { x: node.x + AXIS - w / 2, y: node.y + LINE - tall / 2, w, h: tall };
  };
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

  /** Where the wire of a node leaves: below it; a state at its left, a folded condition at its place beside the chip. */
  function outAt(node) {
    if (folded.has(node.id)) {
      const sub = subOf(node.id);
      const only = boxOf(nodeOf(folded.get(node.id)));
      return sub ? { x: subs.offsetLeft + sub.offsetWidth, y: subs.offsetTop + sub.offsetTop + sub.offsetHeight / 2, side: 'right' } : { x: only.x + only.w, y: only.y, side: 'right' };
    }
    const b = boxOf(node);
    return KINDS[node.kind].out === 'state' ? { x: b.x, y: b.y + b.h / 2, side: 'left' } : { x: node.x + AXIS, y: b.y + b.h, side: 'bottom' };
  }
  /** The inputs of a node that are drawn: a folded condition has none. */
  const inputsOf = (node) => portsOf(data, node).filter((slot) => !data.wires.some((w) => w.to === node.id && w.slot === slot && folded.has(w.from)));
  /** Where an input is, and `f`, how far along its side of the node. */
  function inAt(node, slot) {
    const b = boxOf(node);
    const ports = inputsOf(node);
    if (node.kind === 'only' && slot > 0) {
      const beside = ports.filter((s) => s > 0);
      const f = (beside.indexOf(slot) + 1) / (beside.length + 1);
      return { x: b.x + b.w, y: b.y + b.h * f, side: 'right', f };
    }
    const f = shapeOf(node.kind) === 'join' ? (Math.max(0, ports.indexOf(slot)) + 1) / (ports.length + 1) : 0.5;
    return { x: b.x + b.w * f, y: b.y, side: 'top', f };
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
    space.style.width = `${right - origin.x + 4}px`;
    space.style.height = `${bottom - origin.y + 40}px`; // room for the "+" below the lowest node
  }

  /**
   * Takes the widths as they are at rest; true where one of them changed. A node that is pointed at or chosen says more
   * and grows to the right: it is placed, and wired, by what it is without that.
   */
  function measureWidths() {
    let other = false;
    for (const v of views.values()) {
      v.el.classList.add('xr-rest');
      const width = v.el.offsetWidth || v.width;
      v.el.classList.remove('xr-rest');
      if (width !== v.width) { v.width = width; other = true; }
    }
    return other;
  }

  function measure() {
    if (measureWidths()) {
      for (const node of drawn()) position(node);
      for (const view of wires.values()) drawWire(view);
      drawSubs();
    }
    size();
  }

  /** The box of a node where it shows: its own, or its place beside the "Only if". */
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
    const words = describe(node, data.nodes);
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
    const words = describe(node, data.nodes);
    const shape = shapeOf(node.kind);
    const conditions = node.kind === 'only' ? conditionsOf(node.id) : [];
    const wanting = [words, ...conditions.map((c) => describe(c, data.nodes))].find((w) => w.missing);
    const missing = !!wanting;
    v.el.className = `xr-node xr-${shape} xr-k-${node.kind} xr-f-${kind.family}${missing ? ' xr-missing' : ''}`;
    const inputs = data.wires.filter((w) => w.to === node.id).length;
    const count = kind.in === 'joined' || kind.in === 'only' ? `, ${inputs} ${inputs === 1 ? 'input' : 'inputs'}` : '';
    v.el.setAttribute('aria-label', `${FAMILIES[kind.family]}: ${[words.title, ...words.lines, ...conditions.map((c) => conditionWords(c).text)].join(', ')}${count}${missing ? `, ${wanting.lines[0]}` : ''}`);
    const warn = missing ? h('span', { class: 'xr-warn', title: wanting.lines[0] }, icon('warn')) : null;
    v.title = h('span', { class: 'xr-title' });
    v.status = h('span', { class: 'xr-status' });
    v.line = h('span', { class: 'xr-line' });
    v.el.style.minWidth = shape === 'join' ? `${Math.max(70, 20 * (inputsOf(node).length + 1))}px` : '';
    /** A port at `f` along a side of the node, of its width at rest (`--xr-w`, inside the border). */
    const along = (f) => `calc((var(--xr-w) - 2px) * ${f})`;
    const put = (port, side, f) => {
      port.style.left = side === 'top' || side === 'bottom' ? along(f) : side === 'left' ? '0' : along(1);
      port.style.top = side === 'left' || side === 'right' ? `${f * 100}%` : side === 'top' ? '0' : '100%';
      return port;
    };
    const ports = inputsOf(node).flatMap((slot, i) => {
      const at = inAt(node, slot);
      const taken = data.wires.some((w) => w.to === node.id && w.slot === slot);
      const port = put(h('i', { class: `xr-port xr-in xr-s-${takes(kind, slot)}${taken ? ' xr-taken' : ''}${at.side === 'right' ? ' xr-cond' : ''}`, dataset: { slot } }), at.side, at.f);
      if (node.kind !== 'order') return [port];
      return [port, put(h('span', { class: 'xr-portcap', 'aria-hidden': 'true' }, String(i + 1)), at.side, at.f)];
    });
    let out = null;
    let after = null;
    if (kind.out) {
      const taken = data.wires.some((w) => w.from === node.id);
      const side = kind.out === 'state' ? 'left' : 'bottom';
      out = put(h('i', { class: `xr-port xr-out xr-s-${kind.out}${taken ? ' xr-taken' : ''}` }), side, 0.5);
      // Below the port, aside where a wire already runs down from it. Before the port, which lies on top of its stub.
      after = put(h('span', { class: `xr-after${taken ? ' xr-aside' : ''}` }, h('button', { type: 'button', tabindex: '-1', title: 'Add a node after this one', 'aria-label': 'Add a node after this one', onclick: () => { scroll.focus({ preventScroll: true }); openAfter(node.id); } }, icon('plus'))), side, 0.5);
    }
    const pencil = h('button', { class: 'xr-set', type: 'button', tabindex: '-1', title: 'Settings', 'aria-label': 'Settings', onclick: () => { scroll.focus({ preventScroll: true }); settings(node.id); } }, icon('edit'));
    const pressed = node.kind === 'button' ? h('button', { class: 'xr-press', type: 'button', tabindex: '-1', onclick: () => press?.(node.id) }, 'Press') : null;
    // A pill has its icon on a tint, a state chip the icon alone, logic only its words.
    const drawing = shape === 'pill' ? h('span', { class: 'xr-tint' }, icon(ICONS[node.kind])) : kind.family === 'state' ? icon(ICONS[node.kind], 'xr-ico') : null;
    const inside = [drawing, v.title, warn, v.line, v.status, pressed];
    v.el.replaceChildren(...[...inside, ...ports, after, out, pencil].filter(Boolean));
    drawStatus(node.id);
    if (pressed) paintPress();
  }

  /** The buttons of the "Button" nodes: off where the page says why. */
  function paintPress() {
    const why = pressBlocked();
    for (const b of boxes.querySelectorAll('.xr-press')) {
      b.disabled = !!why;
      if (why) b.dataset.tip = why; else delete b.dataset.tip;
    }
  }

  /** The words of a node: what it says when pointed at, and what may change with what runs, which shows at rest. */
  function drawStatus(id) {
    const v = views.get(id);
    const node = nodeOf(id);
    if (!v?.status || !node) return;
    const words = describe(node, data.nodes);
    const shape = shapeOf(node.kind);
    const lines = status[id]?.lines || [];
    const tone = lines.some((l) => l.tone === 'bad') ? 'bad' : ['ok', 'off'].find((t) => lines.every((l) => l.tone === t)) || '';
    const tip = lines.map((l) => l.text).join('\n');
    const said = (text, how = tone) => h('div', { class: `xr-said${how ? ` xr-${how}` : ''}`, title: tip }, h('i', {}), h('span', {}, text));
    // What is still to be chosen or wrong shows at rest; a state chip says it in its own words.
    if (shape === 'chip') {
      v.line.textContent = words.missing && KINDS[node.kind].out !== 'state' ? words.lines[0] : '';
      v.line.hidden = !v.line.textContent;
    }
    if (shape !== 'chip') {
      // The first of a node's lines says what is still to choose; the rest are its parameters.
      const quiet = words.missing ? words.lines[0] : words.lines.join(' · ');
      v.title.textContent = shape === 'join' ? lower(words.title) : words.title;
      v.title.title = words.title;
      v.line.textContent = quiet;
      v.line.title = words.lines.join('\n');
      v.line.hidden = !quiet;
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
  }

  /** The folded conditions beside the chosen "Only if", each with its cross, and "+ condition". */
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
        h('button', { class: 'xr-x', type: 'button', tabindex: '-1', 'aria-label': `Settings of the condition ${c.text}`, title: 'Settings', onclick: () => { scroll.focus({ preventScroll: true }); settings(c.id); } }, icon('edit')),
        h('button', { class: 'xr-x', type: 'button', 'aria-label': `Remove the condition ${c.text}`, title: 'Remove this condition', onclick: () => removeCondition(c.id) }, icon('close')),
        h('i', { class: 'xr-port xr-out xr-s-state xr-taken' }))),
      ...(more ? [h('button', { class: 'xr-addcond', type: 'button', onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(); conditionMenu(r.left, r.bottom + 4, id); } }, '+ condition')] : []));
    }
    const b = boxOf(nodeOf(id));
    subs.style.left = `${b.x + b.w + 12}px`;
    subs.style.top = `${b.y}px`;
  }

  function position(node) {
    const v = views.get(node.id);
    const b = boxOf(node);
    v.el.style.left = `${b.x}px`;
    v.el.style.top = `${b.y}px`;
    v.el.style.height = `${b.h}px`;
    v.el.style.setProperty('--xr-w', `${b.w}px`);
  }

  function noticed(on) {
    old = on;
    notice.hidden = !on;
    el.classList.toggle('xr-sideways', on);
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
    origin = { x: Math.min(0, ...boxed.map((b) => Math.floor(b.x - 6))), y: Math.min(0, ...boxed.map((b) => Math.floor(b.y - 20))) };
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
    // Where a node lies and where its wires run depend on how wide it turned out.
    if (measureWidths()) {
      place();
      for (const node of drawn()) position(node);
    }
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
    el.classList.toggle('xr-full', data.nodes.length >= NODES_AT_MOST);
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
      view.group.classList.toggle('xr-near', !!selected?.node && (view.wire.from === selected.node || view.wire.to === selected.node));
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

  function choose(next) {
    if (selected?.wire && next?.wire !== selected.wire) plusHide();
    selected = next;
    marks();
  }

  /** The node is chosen and its dialog asked for. */
  function settings(id) {
    if (!nodeOf(id)) return;
    choose({ node: id });
    onSettings?.(id);
  }

  /** A node just added opens its dialog where something of it must be chosen or typed before the rule can be on. */
  const settle = (id) => { if (nodeOf(id) && describe(nodeOf(id), data.nodes).missing) onSettings?.(id); };

  /** After the rule was altered: a selection of what is gone ends, the canvas is drawn, the page hears of it. */
  function changed() {
    if ((selected?.node && !nodeOf(selected.node)) || (selected?.wire && !data.wires.some((w) => keyOf(w) === selected.wire))) selected = null;
    render();
    onChange?.(copyOf(data));
  }

  function remember(before) {
    past.push(bare(before));
    if (past.length > STEPS_AT_MOST) past.shift();
    future = [];
  }

  /** One step: what `alter` does to the rule can be undone at once. `quiet` adds it to the step before. */
  function change(alter, quiet) {
    stopAct();
    const before = state();
    alter();
    const after = state();
    if (after === before) return false;
    if (!quiet && isStep(before, after)) remember(before);
    changed();
    return true;
  }

  function step(from, to) {
    stopAct();
    if (!from.length) return;
    to.push(bare(state()));
    Object.assign(data, restored(from.pop(), data.nodes));
    changed();
  }
  const undo = () => step(past, future);
  const redo = () => step(future, past);

  const numberOf = (id) => Number(/^n(\d{1,9})$/.exec(id)?.[1] || 0);
  function newId() {
    do highest += 1; while (data.nodes.some((x) => x.id === `n${highest}`));
    return `n${highest}`;
  }

  /** A place from `at` to the right, then further down, where a node of this kind covers no other. */
  function freePlace(at, kind) {
    const w = widthGuess(kind);
    const half = heightFor(kind) / 2;
    const others = drawn().map(boxOf);
    const taken = (x, y) => others.some((b) => x + AXIS - w / 2 < b.x + b.w + 12 && x + AXIS + w / 2 + 12 > b.x && y + LINE - half < b.y + b.h + 12 && y + LINE + half + 12 > b.y);
    for (let y = Math.round(at.y), rows = 0; rows < NODES_AT_MOST; rows += 1, y += PILL_H + GAP) {
      for (let x = snap(at.x); x < at.x + 800; x += GRID) if (!taken(x, y)) return { x, y };
    }
    return { x: snap(at.x), y: Math.round(at.y) };
  }

  /** The place on the axis of `node` right below it, for a node of this kind. */
  const belowOf = (node, kind) => { const b = boxOf(node); return { x: node.x, y: Math.round(b.y + b.h + GAP + heightFor(kind) / 2 - LINE) }; };

  /** `id` and all that follows it move down by `by`. */
  function shiftFrom(id, by) {
    const moved = new Set([id]);
    for (const from of moved) for (const w of data.wires) if (w.from === from) moved.add(w.to);
    for (const n of data.nodes) if (moved.has(n.id)) n.y += Math.round(by);
  }

  function full() {
    if (data.nodes.length < NODES_AT_MOST) return false;
    toast(`A rule has at most ${NODES_AT_MOST} nodes.`, { kind: 'warn' });
    return true;
  }

  // `x` on the grid, so that nodes can be put on one wire by hand; `y` as it is, for even gaps.
  const make = (kind, at) => ({ id: newId(), kind, x: snap(at.x), y: Math.round(at.y), ...KINDS[kind].make() });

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
    // Below what was chosen; beside it where nothing can follow it.
    const near = !before ? { x: origin.x + scroll.scrollLeft + 20 + widthGuess(kind) / 2 - AXIS, y: origin.y + scroll.scrollTop + 20 }
      : KINDS[before.kind].out === 'event' ? belowOf(before, kind) : { x: before.x, y: before.y };
    const node = { ...make(kind, at || freePlace(near, kind)), ...params };
    change(() => {
      data.nodes.push(node);
      const slot = from ? slotFor(from, node.id) : undefined;
      if (slot !== undefined) data.wires.push({ from, to: node.id, slot });
    });
    choose({ node: node.id });
    reveal(node.id);
    settle(node.id);
    return node.id;
  }

  /** A node into a wire: on the wire where that runs downwards, with what follows moved on to make room. */
  function insert(kind, key) {
    const wire = data.wires.find((w) => keyOf(w) === key);
    if (!wire || full() || wiresFull()) return;
    const from = nodeOf(wire.from);
    const to = nodeOf(wire.to);
    const a = outAt(from);
    const b = inAt(to, wire.slot);
    const tall = heightFor(kind);
    const downwards = b.y > a.y && Math.abs(to.x - from.x) < 200;
    const top = a.y + Math.max(GAP, (b.y - a.y - tall) / 2);
    const node = make(kind, downwards ? { x: from.x, y: top + tall / 2 - LINE } : freePlace({ x: (a.x + b.x) / 2 - AXIS, y: (a.y + b.y) / 2 - LINE }, kind));
    change(() => {
      if (downwards && top + tall + GAP > b.y) shiftFrom(to.id, top + tall + GAP - b.y);
      data.nodes.push(node);
      data.wires.splice(data.wires.indexOf(wire), 1, { from: wire.from, to: node.id, slot: 0 }, { from: node.id, to: wire.to, slot: wire.slot });
    });
    choose({ node: node.id });
    reveal(node.id);
    settle(node.id);
  }

  /** A new state node as a condition of an "Only if", said in its chip from the start. */
  function addCondition(id, kind) {
    const only = nodeOf(id);
    if (!only || full() || wiresFull()) return;
    const slot = portsOf(data, only).find((s) => s > 0 && !data.wires.some((w) => w.to === id && w.slot === s));
    if (slot === undefined) return;
    // Its place is where it would lie if it were wired to a second chip.
    const node = make(kind, { x: only.x + 240, y: only.y });
    change(() => {
      data.nodes.push(node);
      data.wires.push({ from: node.id, to: id, slot });
    });
    choose({ node: node.id });
    reveal(node.id);
    settle(node.id);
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
    noticed(false);
    change(() => {
      const places = layout(data, { folded, widthOf, room: (scroll.clientWidth || 10000) - 10 });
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

  /** "Add a node" (xadd.js): every kind, or those of `only` under `title`; `run(kind)` puts the chosen one. */
  function openAdd({ only, title, run = (k) => add(k) } = {}) {
    menu = addDialog({ kinds: KINDS, families: FAMILIES, icons: ICONS, full: data.nodes.length >= NODES_AT_MOST, only, title, add: run });
  }

  const conditionMenu = (x, y, only) => openMenu(x, y, entries(ofFamily('state'), (k) => addCondition(only, k)), 'Add a condition');

  /** The kinds that can be wired to the output of `from`. */
  const followsOf = (from) => (KINDS[nodeOf(from).kind].out === 'event' ? [...LOGIC, ...ACTIONS] : ['only']);

  /** What can follow the output of `from`; the chosen one comes at `at`, or below it, wired. */
  function openAfter(from, at) {
    if (wiresFull()) return;
    openAdd({
      only: followsOf(from),
      title: `Add after “${describe(nodeOf(from)).title}”`,
      run: (k) => {
        const node = nodeOf(from);
        if (!node) return; // gone while the dialog was open
        // A drop near the wire straight down lands on it.
        const near = at && Math.abs(at.x - node.x) <= 40 ? { x: node.x, y: at.y } : at;
        add(k, near || freePlace(KINDS[node.kind].out === 'event' ? belowOf(node, k) : { x: node.x, y: node.y + PILL_H + GAP }, k), from);
      },
    });
  }

  /** The menu of a node: "Settings…", the page's entries and "Delete", which does what the Delete key does. */
  function nodeMenu(id, x, y) {
    choose({ node: id });
    const del = () => { if (!nodeOf(id)) return; choose({ node: id }); remove(); scroll.focus({ preventScroll: true }); };
    openMenu(x, y, [{ label: 'Settings…', icon: 'edit', run: () => settings(id) }, ...nodeEntries(copyOf(nodeOf(id))), { label: 'Delete', icon: 'trash', danger: true, run: del }], describe(nodeOf(id)).title);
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
    scroll.focus({ preventScroll: true }); // the dialog gives the focus back to the canvas
    openAdd({ only: INTO_WIRE, title: 'Add into this wire', run: (k) => insert(k, key) });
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

  // A node is not moved left of or above where the canvas begins.
  const leastX = (node) => Math.ceil(origin.x + widthOf(node.id) / 2 - AXIS);
  const leastY = (node) => Math.ceil(origin.y + heightOf(node.id) / 2 - LINE);

  function moveNode(node) {
    position(node);
    for (const view of wires.values()) if (view.wire.from === node.id || view.wire.to === node.id) drawWire(view);
    drawSubs();
  }

  function down(e) {
    if (e.button !== 0 || e.target.closest('button')) return; // the "+" and the buttons under a chip press themselves
    // The canvas has the focus whatever was pressed on it, for the keys.
    e.preventDefault();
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
    const x = Math.max(leastX(n), snap(act.at.x + dx));
    const y = Math.max(leastY(n), snap(act.at.y + dy));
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
      // The node comes with its top middle where the wire was let go.
      if (!target && empty) openAfter(from, { x: at.x - AXIS, y: Math.max(origin.y, at.y - LINE + PILL_H / 2) });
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
      remember(was.before);
      measure();
      onChange?.(copyOf(data));
    }
  }

  scroll.addEventListener('pointerdown', down);
  scroll.addEventListener('dblclick', (e) => {
    const on = e.target.closest('.xr-node, .xr-sub');
    if (!on || e.target.closest('button, .xr-port')) return;
    stopAct();
    settings(on.dataset.id);
  });
  scroll.addEventListener('contextmenu', (e) => {
    const on = e.target.closest('.xr-node, .xr-sub');
    if (!on) return;
    e.preventDefault();
    stopAct();
    scroll.focus({ preventScroll: true });
    nodeMenu(on.dataset.id, e.clientX, e.clientY);
  });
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

  /** Where the menu of the chosen node lies when a key opens it. */
  function menuPlace() {
    const b = shownBox(picked().id);
    return toWindow({ x: b.x + b.w + 6, y: b.y });
  }

  function keys(e) {
    if (e.altKey) return;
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
        change(() => { n.x = Math.max(leastX(n), n.x + dx); n.y = Math.max(leastY(n), n.y + dy); }, e.repeat);
        reveal(n.id);
      } else {
        const list = data.nodes.map(centre).filter(Boolean);
        const next = n ? nearest(list, centre(n), k) : list.sort((a, b) => a.x - b.x || a.y - b.y)[0];
        if (next) { choose({ node: next.key }); reveal(next.key); }
      }
    } else if (k === 'Enter') {
      if (e.target !== scroll || !picked()) return;
      settings(picked().id);
    } else if (isMenuKey(e)) {
      if (!picked()) return;
      const at = menuPlace();
      nodeMenu(picked().id, at.x, at.y);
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
      const n = picked();
      if (n && KINDS[n.kind].out) openAfter(n.id);
      else openAdd();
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
      noticed(sideways(data));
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

  /** New parameters or a new label of one node, one step to undo. Wires stay as they are. */
  function update(node) {
    change(() => {
      const at = data.nodes.findIndex((n) => n.id === node.id);
      if (at >= 0) data.nodes[at] = copyOf(node);
    });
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
    openAdd,
    paintPress,
    getRule: () => copyOf(data),
    update,
    setStatus,
    flash,
    light,
    tidy,
    undo,
    redo,
    canUndo: () => past.length > 0,
    canRedo: () => future.length > 0,
    add: (kind, at, params) => add(kind, at, undefined, params),
    /** A copy of node `id`, or null. */
    node: (id) => { const n = nodeOf(id); return n ? copyOf(n) : null; },
    focus: () => scroll.focus({ preventScroll: true }),
    stop: () => { sized.disconnect(); stop(); },
  };
}
