// XRules: what is reckoned for the table of a connector's data points (xpointtable.js) and its dialog (xconnpoint.js): the
// choices of a register, what a cell can be changed to and what is then sent, and the rows that "Add row" makes. No page and no
// service, so that node can test it.
import { REGISTER, registerProblems, TOPIC, topicProblems } from './xcheck.js';
import { onBits, QOS, KIND_WORDS } from './xwords.js';

export const TABLES = [['coil', 'Coil'], ['input', 'Discrete input'], ['holding', 'Holding register'], ['inputRegister', 'Input register']];
export const TYPES = ['uint16', 'int16', 'uint32', 'int32', 'float32'].map((t) => [t, t]);
/** What a topic may hold. */
export const HOLDS = Object.entries(KIND_WORDS);
export const ORDERS = [['high', 'High word first'], ['low', 'Low word first']];
/** The tables a rule can write. */
export const WRITTEN = ['coil', 'holding'];
const WIDE = ['uint32', 'int32', 'float32'];
const NAME_MOST = 60; // NAME_AT_MOST of xstore.js, which cannot be imported here
const LAST = 65535;
/** A value of the device or broker; "Connected" and "Last error" are the service's own and have no source. */
export const isValue = (p) => !!(p?.modbus || p?.mqtt);
/** Whether a register takes two registers. */
export const isWide = (m) => !onBits(m.table) && WIDE.includes(m.type);
const isNumber = (p) => p.kind !== 'switch' && p.kind !== 'text';
const holdsOf = (p) => (isNumber(p) ? 'number' : p.kind);

/** What is sent of a register: what a table has no use for is as in a new one. */
export const sourceOf = (m) => ({ ...m, ...(onBits(m.table) ? { type: REGISTER.type, order: REGISTER.order, factor: REGISTER.factor } : {}), writable: !!m.writable && WRITTEN.includes(m.table) });

/** What is sent of a topic whose value is of `kind`: what that has no use for is as in a new one. */
export const topicOf = (m, kind) => ({ ...m, ...(kind === 'number' ? {} : { factor: TOPIC.factor }), ...(kind === 'switch' ? {} : { on: TOPIC.on, off: TOPIC.off }) });

/** A point as a change of it sends it, without `modified`. */
export const bodyOf = (p) => ({ name: p.name, unit: p.unit || '', ...(p.modbus ? { modbus: p.modbus } : { kind: holdsOf(p), mqtt: p.mqtt }) });

/**
 * The control of the cell `key` of a point: { type: 'text' | 'number' | 'select' | 'switch', value, most?, options? }; null
 * where the point has no use for it.
 */
export function editorOf(p, key) {
  if (!isValue(p)) return null;
  const text = (value, most) => ({ type: 'text', value: String(value ?? ''), most });
  const number = (value) => ({ type: 'number', value: String(value) });
  const pick = (value, options) => ({ type: 'select', value: String(value), options });
  if (key === 'name') return text(p.name, NAME_MOST);
  const m = p.modbus;
  if (key === 'unit') return (m ? !onBits(m.table) : isNumber(p)) ? text(p.unit, 16) : null;
  if (m) {
    const register = !onBits(m.table);
    if (key === 'table') return pick(m.table, TABLES);
    if (key === 'device') return number(m.unit);
    if (key === 'address') return number(m.address);
    if (key === 'type') return register ? pick(m.type, TYPES) : null;
    if (key === 'order') return isWide(m) ? pick(m.order, ORDERS) : null;
    if (key === 'factor') return register ? number(m.factor) : null;
    if (key === 'every') return number(m.every);
    if (key === 'writable') return WRITTEN.includes(m.table) ? { type: 'switch', value: !!m.writable } : null;
    return null;
  }
  const q = p.mqtt;
  if (key === 'holds') return pick(holdsOf(p), HOLDS);
  if (key === 'factor') return isNumber(p) ? number(q.factor) : null;
  if (key === 'on' || key === 'off') return p.kind === 'switch' ? text(q[key], 40) : null;
  if (key === 'topic' || key === 'to') return text(q[key], 300);
  if (key === 'path') return text(q.path, 200);
  if (key === 'qos') return pick(q.qos, QOS);
  if (key === 'stale') return number(q.stale);
  return null;
}

/** What a cell says of `raw` (as the control gives it): a choice by its name, a QoS by its number. */
export function cellWords(p, key, raw) {
  const ed = editorOf(p, key);
  if (!ed) return '';
  const value = raw ?? ed.value;
  if (ed.type !== 'select' || key === 'qos') return String(value);
  return ed.options.find(([v]) => v === String(value))?.[1] || String(value);
}

const numberOf = (raw) => (String(raw).trim() === '' ? NaN : Number(String(raw).trim().replace(',', '.')));

/** What the cell `key` set to `raw` makes of a point: { said } what is wrong, else { changed, body } (`body` as `bodyOf`). */
export function cellChange(p, key, raw) {
  const body = bodyOf(p);
  if (key === 'name') {
    body.name = String(raw).trim();
    if (!body.name) return { said: 'A name is needed.' };
  } else if (key === 'unit') body.unit = String(raw).trim();
  else if (p.modbus) {
    const field = key === 'device' ? 'unit' : key;
    const text = key === 'table' || key === 'type' || key === 'order';
    body.modbus = sourceOf({ ...p.modbus, [field]: key === 'writable' ? !!raw : text ? raw : numberOf(raw) });
    if (onBits(body.modbus.table)) body.unit = '';
    const found = registerProblems(body.modbus);
    if (found.length) return { said: (found.find((x) => x.field === field) || found[0]).said };
  } else if (key === 'holds') {
    body.kind = raw;
    if (raw !== 'number') body.unit = '';
    body.mqtt = topicOf(p.mqtt, raw);
  } else {
    body.mqtt = { ...p.mqtt, [key]: key === 'qos' || key === 'stale' || key === 'factor' ? numberOf(raw) : String(raw).trim() };
    const found = topicProblems(body.mqtt, body.name);
    if (found.length) return { said: (found.find((x) => x.field === key) || found[0]).said };
  }
  return { changed: JSON.stringify(body) !== JSON.stringify(bodyOf(p)), body };
}

/** The trailing number of a text counted up, its leading zeros kept: ['Temp ', '1'] of "Temp 1". */
const tail = (text) => /^([\s\S]*?)(\d+)$/.exec(text);
const counted = (digits, by) => String(BigInt(digits) + BigInt(by)).padStart(digits.length, '0');

/** `name` with its trailing number counted up, without one with " 2"; free among `names`. */
export function nextName(name, names) {
  const taken = new Set(names.map((n) => n.toLowerCase()));
  const m = tail(name);
  for (let i = m ? 1 : 2; ; i += 1) {
    const stem = m ? m[1] : `${name} `;
    const number = m ? counted(m[2], i) : String(i);
    const next = stem.slice(0, Math.max(0, NAME_MOST - number.length)) + number;
    if (!taken.has(next.toLowerCase())) return next;
  }
}

/** A topic with its trailing number counted up, else as it is. */
export function nextTopic(topic) {
  const m = tail(topic);
  return m ? m[1] + counted(m[2], 1) : topic;
}

/** Where the copy of a point with the new `topic` is sent to: never to what the old one is sent to; '' where that is not plain. */
function nextTo({ topic: old, to }, topic) {
  if (!to || topic === old) return to;
  if (to === old || to.startsWith(`${old}/`)) return topic + to.slice(old.length);
  const next = nextTopic(to);
  return next === to ? '' : next;
}

/**
 * The first address from `from` where the register `m` fits without a register that one of `points` of the same Modbus unit and
 * table takes; null when none is left up to 65535.
 */
export function freeAddress(m, from, points) {
  const taken = new Set();
  for (const { modbus: o } of points) if (o && o.unit === m.unit && o.table === m.table) { taken.add(o.address); if (isWide(o)) taken.add(o.address + 1); }
  const wide = isWide(m) ? 1 : 0;
  for (let a = from; a + wide <= LAST; a += 1) if (!taken.has(a) && !(wide && taken.has(a + 1))) return a;
  return null;
}

/**
 * `count` new data points after `last` (null: there is no value yet, Modbus only), among the points `own` of the connector:
 * { add: [{ name, kind (MQTT), unit, modbus | mqtt }] } as the service takes them, or { said } why they cannot be.
 */
export function newRows(last, own, count) {
  const add = [];
  const names = own.map((p) => p.name);
  let prev = last;
  for (let i = 0; i < count; i += 1) {
    let next;
    if (prev?.mqtt) {
      const topic = nextTopic(prev.mqtt.topic);
      next = { name: nextName(prev.name, names), kind: holdsOf(prev), unit: prev.unit || '', mqtt: { ...prev.mqtt, topic, to: nextTo(prev.mqtt, topic) } };
    } else {
      const name = prev ? nextName(prev.name, names) : names.some((n) => n.toLowerCase() === 'value 1') ? nextName('Value 1', names) : 'Value 1';
      const m = { ...(prev ? prev.modbus : REGISTER) };
      const address = freeAddress(m, prev ? m.address + (isWide(m) ? 2 : 1) : m.address, [...own, ...add]);
      if (address === null) return { said: `No free address up to ${LAST} is left for “${name}”.` };
      next = { name, unit: prev?.unit || '', modbus: { ...m, address } };
    }
    add.push(next);
    names.push(next.name);
    prev = next;
  }
  return { add };
}

const COMMAND = /(^|\/)(set|cmnd|cmd|command)(\/|$)/i;

/** What may be the topic a device takes commands on, for one that reports on `topic`: [{ text, hint? }]. `seen`: topics that came at the broker. */
export function sendTopics(topic, seen = []) {
  const own = String(topic || '').trim();
  if (!own) return [];
  const levels = new Set(own.toLowerCase().split('/').filter(Boolean));
  const near = seen.filter((t) => t !== own && COMMAND.test(t) && t.toLowerCase().split('/').some((level) => levels.has(level)));
  const usual = /^stat\//i.test(own) ? own.replace(/^stat\//i, 'cmnd/')
    : /^shellies\/.+\/relay\/\d+$/i.test(own) ? `${own}/command`
      : /.\/(state|status)$/i.test(own) ? own.replace(/[^/]+$/, 'set') : `${own}/set`;
  return [...[...new Set([...near.sort(), usual])].map((text) => ({ text })), { text: own, hint: 'The same topic' }];
}

// ---------- what "Find topics" found: values { topic, path, kind, said }

const foundId = (v) => `${v.topic}\n${v.path}`;

/** Them as items of the picker: a topic with one value is one, a JSON message is a folder with its values. What a point of `own` has already is locked. */
export function foundItems(values, own) {
  const have = new Set(own.filter((p) => p.mqtt).map((p) => foundId(p.mqtt)));
  const item = (v, name) => ({ id: foundId(v), name, sub: v.said, search: `${v.topic} ${v.path}`, icon: 'database', ...(have.has(foundId(v)) ? { locked: 'Already there' } : {}) });
  const topics = new Map();
  for (const v of values) topics.set(v.topic, [...(topics.get(v.topic) || []), v]);
  return [...topics].map(([topic, list]) => (list.some((v) => v.path)
    ? { id: `topic\n\n${topic}`, name: topic, icon: 'folder', kids: list.map((v) => item(v, v.path || 'Whole message')) } : item(list[0], topic)));
}

/** The new points for the chosen ones, named by the last level of the topic and the path: one that is taken gets the level before too, then a number. */
export function foundRows(values, own) {
  const names = own.map((p) => p.name);
  const taken = (name) => names.some((n) => n.toLowerCase() === name.toLowerCase());
  return values.map((v) => {
    const levels = v.topic.split('/').filter(Boolean);
    const named = (count) => [...levels.slice(-count), v.path].filter(Boolean).join(' ').trim().slice(0, NAME_MOST).trim() || 'Value';
    let name = named(1);
    if (taken(name)) name = named(2);
    if (taken(name)) name = nextName(name, names);
    names.push(name);
    return { name, kind: v.kind, unit: '', mqtt: { ...TOPIC, topic: v.topic, path: v.path } };
  });
}
