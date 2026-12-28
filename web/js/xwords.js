// XRules in words and the small things every module of it needs, as pure functions: the sentence that reads a rule
// back, the live lines under a node, the lines of a run that is shown again. The days of a rule are 1 (Monday) to 7,
// as the service has them.
import { dayWord } from './util.js';

export const copyOf = (x) => JSON.parse(JSON.stringify(x));
/** An id as ids are compared: the service stores them in small letters, lists may spell them otherwise. */
export const lower = (id) => String(id ?? '').toLowerCase();
/** A day of a rule in words. */
export const ruleDay = (d, how) => dayWord(d % 7, how);
export const daysList = (days) => (days?.length ? [...days].sort((a, b) => a - b).map((d) => ruleDay(d)).join(', ') : '');
const listed = (words, last) => (words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} ${last} ${words[words.length - 1]}`);
export const RELATIONS = { above: 'Above', below: 'Below', equal: 'Equal to', atleast: 'At least', atmost: 'At most' };
/** The names of the values the "HTTP request arrives" nodes pick and the "Modbus value" nodes give, each once. */
export const pickNames = (nodes) => [...new Set((nodes || []).flatMap((n) => (n.kind === 'hook' ? (n.picks || []).map((p) => p.name) : n.kind === 'modbus' ? [n.name] : [])).filter(Boolean))];
/** The tables of a Modbus device, as they are called in a sentence. */
export const TABLES = { coil: 'coil', input: 'input', holding: 'holding', inputRegister: 'input register' };
/** Where a Modbus node reads or writes, in short. */
export const modbusAt = (n) => (n.host ? `Modbus ${n.host} ${TABLES[n.table] || n.table} ${n.address}` : 'Modbus');
/** What "Write to Modbus" writes: `on`, `off`, a number, or the place of a picked value. */
export const modbusWrites = (n) => (n.from !== undefined ? (n.from ? `{${n.from}}` : 'a picked value') : n.table === 'coil' ? n.to || 'on' : String(n.value ?? 0));
/** A text of a data point in quotes, cut when long. */
export const quoted = (text, most = 30) => `"${String(text ?? '').length > most ? `${String(text).slice(0, most - 1)}…` : text ?? ''}"`;
/** The kind of the data point of a node: as the page knows the point (`of`), else as what the node holds says. */
export function nodeKind(n) {
  if (n.of) return n.of;
  if (n.is === 'on' || n.is === 'off' || ['on', 'off', 'toggle'].includes(n.op)) return 'switch';
  if (n.is === 'exactly' || (n.op === 'set' && typeof n.text === 'string' && (n.value ?? null) === null)) return 'text';
  return 'number';
}

const eventName = (n) => n.label || (n.event ? 'an event' : 'an event not chosen yet');
const every = (n) => (n.every === 60 ? 'Every hour' : n.every === 1 ? 'Every minute' : `Every ${n.every} minutes`);
const timeHead = (n) => (n.at ? `At ${n.at}${daysList(n.days) ? ` on ${daysList(n.days)}` : ' every day'}` : every(n));

/** The server a request goes to, never its path or query: they may hold what is nobody's business. */
export function hostOf(url) {
  try { return new URL(String(url || '').replace(/\{[^{}]*\}/g, 'x')).host; } catch { return ''; }
}

const starts = (n) => n?.kind === 'event' || n?.kind === 'hook' || n?.kind === 'modbus';
const startName = (n) => {
  if (n.kind === 'hook') return n.label ? `an HTTP request at “${n.label}”` : 'an HTTP request';
  if (n.kind === 'modbus') return `${n.fires === 'always' ? 'a reading' : 'a change'} of ${modbusAt(n)}`;
  return eventName(n);
};

function conditionWords(n) {
  if (n.kind === 'schedule') return `it is between ${n.from} and ${n.to}${daysList(n.days) ? ` on ${daysList(n.days)}` : ''}`;
  if (n.pick !== undefined) {
    const picked = n.pick ? `{${n.pick}}` : 'a value not chosen yet';
    if (n.is === 'missing') return `${picked} is missing`;
    return n.is === 'exactly' ? `${picked} is exactly ${quoted(n.text)}` : `${picked} is ${(RELATIONS[n.is] || n.is).toLowerCase()} ${n.value}`;
  }
  const what = n.point ? n.label || 'a data point' : 'a data point not chosen yet';
  if (nodeKind(n) === 'switch') return `${what} is ${n.is}`;
  if (nodeKind(n) === 'text') return `${what} is exactly ${quoted(n.text)}`;
  return `${what} is ${(RELATIONS[n.is] || n.is).toLowerCase()} ${n.value}`;
}

const actionWords = (n) => {
  const named = (words) => n.label || words;
  switch (n.kind) {
    case 'wall': return n.show?.kind === 'blank' ? 'show nothing on the XVideo-Wall' : n.show?.kind === 'back' ? 'put back what showed before on the XVideo-Wall' : 'show on the XVideo-Wall';
    case 'bookmark': return 'add a bookmark';
    case 'trigger': return n.event ? `trigger ${named('an event')}` : 'trigger an event';
    case 'output': return `switch ${n.on ? 'on' : 'off'} ${n.output ? named('an output') : 'an output'}`;
    case 'point': {
      const what = n.point ? named('a data point') : 'a data point';
      if (n.from !== undefined) return `set ${what} to ${n.from ? `{${n.from}}` : 'a picked value'}`;
      if (nodeKind(n) === 'switch') return `switch ${what} ${n.op === 'toggle' ? 'over' : n.op}`;
      if (nodeKind(n) === 'text') return `set ${what} to ${quoted(n.text)}`;
      const value = n.value ?? (n.op === 'set' ? 0 : 1);
      return n.op === 'set' ? `set ${what} to ${value}` : `count ${what} ${n.op === 'down' ? 'down' : 'up'} by ${value}`;
    }
    case 'modbusWrite': return n.table === 'coil' && n.from === undefined ? `switch ${n.to || 'on'} ${modbusAt(n)}` : `write ${modbusWrites(n)} to ${modbusAt(n)}`;
    case 'http': return hostOf(n.url) ? `send ${n.method} to ${hostOf(n.url)}` : 'send an HTTP request';
    default: return '';
  }
};
const ACTIONS = new Set(['wall', 'bookmark', 'trigger', 'output', 'point', 'http', 'modbusWrite']);

/**
 * What leads into `id` as { head, mods }, or null when the wiring has a shape that cannot be said in one breath. A join
 * is said only of plain events; everything that stands between is a modifier in the order of the way.
 */
function headOf(rule, id, depth = 0) {
  const node = rule.nodes.find((n) => n.id === id);
  if (!node || depth > 40) return null;
  const into = rule.wires.filter((w) => w.to === id).sort((a, b) => a.slot - b.slot);
  if (node.kind === 'event') return { head: `When ${eventName(node)} comes`, mods: [] };
  if (node.kind === 'hook') return { head: `When ${startName(node)} arrives`, mods: [] };
  if (node.kind === 'modbus') return { head: `When ${modbusAt(node)} ${node.fires === 'always' ? 'is read' : 'changes'}`, mods: [] };
  if (node.kind === 'time') return { head: timeHead(node), mods: [] };
  if (node.kind === 'any' || node.kind === 'all' || node.kind === 'order') {
    const from = into.map((w) => rule.nodes.find((n) => n.id === w.from));
    if (!from.length || !from.every(starts)) return null;
    const names = from.map(startName);
    if (names.length === 1) return { head: `When ${names[0]} comes`, mods: [] };
    if (node.kind === 'any') return { head: `When ${listed(names, 'or')} comes`, mods: [] };
    if (node.kind === 'all') return { head: `When ${listed(names, 'and')} ${names.length === 2 ? 'both' : 'all'} come within ${node.within} s`, mods: [] };
    return { head: `When ${names[0]} comes and then ${names.slice(1).join(' and then ')} within ${node.within} s`, mods: [] };
  }
  const main = into.find((w) => w.slot === 0);
  const before = main && headOf(rule, main.from, depth + 1);
  if (!before) return null;
  if (node.kind === 'once') return { head: before.head, mods: [...before.mods, `at most once in ${node.in} s`] };
  if (node.kind === 'wait') return { head: before.head, mods: [...before.mods, `after ${node.for} s`] };
  if (node.kind === 'only') {
    const conditions = into.filter((w) => w.slot > 0).map((w) => rule.nodes.find((n) => n.id === w.from)).filter(Boolean);
    if (!conditions.length) return before;
    return { head: before.head, mods: [...before.mods, `only while ${conditions.map(conditionWords).join(' and ')}`] };
  }
  return null;
}

/** Whether an event or a time leads into `id` at all; the conditions of "Only if" start nothing. */
function hasStart(rule, id, seen = new Set()) {
  const node = rule.nodes.find((n) => n.id === id);
  if (!node || seen.has(id)) return false;
  seen.add(id);
  if (starts(node) || node.kind === 'time') return true;
  return rule.wires.some((w) => w.to === id && !(node.kind === 'only' && w.slot > 0) && hasStart(rule, w.from, seen));
}

/** The sentence that reads a rule back. It says less rather than something wrong. */
export function sentence(rule) {
  const nodes = rule?.nodes || [];
  if (!nodes.length) return '';
  const wired = nodes.filter((n) => ACTIONS.has(n.kind) && rule.wires.some((w) => w.to === n.id))
    .sort((a, b) => a.y - b.y || a.x - b.x);
  if (!wired.length) return 'This rule does nothing yet: no action is wired.';
  // Actions behind the same node make one sentence.
  const groups = new Map();
  for (const n of wired) {
    const from = rule.wires.find((w) => w.to === n.id).from;
    groups.set(from, [...(groups.get(from) || []), actionWords(n)]);
  }
  const said = [...groups].slice(0, 3).map(([from, actions]) => {
    const h = hasStart(rule, from) ? headOf(rule, from) : null;
    const head = h ? [h.head, ...h.mods].join(', ') : hasStart(rule, from) ? 'When the events of this rule come as wired' : 'This part has no event yet';
    return `${head}: ${actions.join(', ')}.`;
  });
  if (groups.size > 3) said.push('There is more on the canvas.');
  return said.join(' ');
}

/** "3 s ago", "4 min ago", "2 h ago". */
export function ago(ms) {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s ago` : s < 3600 ? `${Math.floor(s / 60)} min ago` : `${Math.floor(s / 3600)} h ago`;
}
const left = (ms) => Math.max(1, Math.ceil(ms / 1000));

/** What an action said: a counted data point with its unit ("Now 10 cars"), a long text of one cut. */
const saidWords = (a, point) => {
  const said = String(a.said || (a.ok ? 'Done' : 'Failed'));
  const p = point?.(a.node);
  if (p?.kind === 'text') return said.length > 60 ? `${said.slice(0, 59)}…` : said;
  return p?.unit && /^Now -?[\d.e+]+$/.test(said) ? `${said} ${p.unit}` : said;
};

/**
 * The status message of the service as the canvas wants it: { node id: { lines: [{ text, tone }], on } }. A line may
 * have `short`, what a chip says of it, and that of a join's input has `seen`. `title(node)`
 * names a node, `time(ms)` writes a moment, `point(id)` is { kind, unit } of the data point of a node, `now` is in milliseconds.
 */
export function liveStatus(rule, status, now, { title, time, point }) {
  const out = {};
  const put = (id, line) => { (out[id] ||= { lines: [] }).lines.push(line); };
  for (const s of status?.nodes || []) {
    if (s.inputs) {
      for (const input of s.inputs) {
        const wire = rule.wires.find((w) => w.to === s.node && w.slot === input.slot);
        const from = wire && rule.nodes.find((n) => n.id === wire.from);
        if (!from) continue;
        put(s.node, input.seen ? { text: `${title(from)}, seen ${ago(now - input.seen)}`, tone: 'ok', seen: true } : { text: `${title(from)}, not seen yet`, tone: 'off', seen: false });
      }
    } else if ('until' in s) {
      put(s.node, s.until > now ? { text: `Blocks for ${left(s.until - now)} s`, short: `${left(s.until - now)} s` } : { text: 'Ready', short: 'ready', tone: 'off' });
    } else if ('waiting' in s) {
      put(s.node, s.waiting ? { text: `${s.waiting} waiting${s.next ? `, next in ${left(s.next - now)} s` : ''}`, short: `${s.waiting} waiting` } : { text: 'Nothing waiting', short: 'none waiting', tone: 'off' });
    } else if ('on' in s) {
      put(s.node, s.on ? { text: 'True now', tone: 'ok' } : { text: 'False now', tone: 'off' });
      out[s.node].on = !!s.on;
    }
  }
  for (const [id, a] of Object.entries(status?.actions || {})) {
    // Of a "Modbus value" node the time is since when it reads this.
    const since = rule.nodes.find((n) => n.id === id)?.kind === 'modbus' ? ' since' : ',';
    put(id, { text: `${saidWords({ ...a, node: id }, point).replace(/\.$/, '')}${since} ${time(a.time)}`, tone: a.ok ? 'ok' : 'bad' });
  }
  return out;
}

/** A run of the log on the canvas: what stopped it under its node, the result of each action under its own. */
export function runStatus(row, point) {
  const out = {};
  const put = (id, line) => { (out[id] ||= { lines: [] }).lines.push(line); };
  for (const s of row?.detail?.stops || []) put(s.node, { text: s.said, tone: 'off' });
  for (const a of row?.detail?.actions || []) put(a.node, { text: saidWords(a, point), tone: a.ok ? 'ok' : 'bad' });
  return out;
}

/** The nodes a run went through or ended at. */
export const runNodes = (row) => [...new Set([...(row?.detail?.passed || []), ...(row?.detail?.stops || []).map((s) => s.node), ...(row?.detail?.actions || []).map((a) => a.node)])];

export const runFailed = (row) => (row?.detail?.actions || []).some((a) => !a.ok);

/** A rule as it would be stored, in one order, to tell whether something changed: an empty label and no "for" are none. */
export function canonical(rule) {
  const sorted = (v) => {
    if (Array.isArray(v)) return v.map(sorted);
    if (!v || typeof v !== 'object') return v;
    return Object.fromEntries(Object.keys(v).sort().filter((k) => v[k] !== undefined && v[k] !== null && !(k === 'label' && !v[k])).map((k) => [k, sorted(v[k])]));
  };
  const { name, enabled, nodes, wires } = rule;
  return JSON.stringify(sorted({ name, enabled: !!enabled, nodes, wires: [...(wires || [])].sort((a, b) => `${a.to}:${a.slot}`.localeCompare(`${b.to}:${b.slot}`)) }));
}
