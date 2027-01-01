// XRules: what is reckoned for the table of a connector's data points (xpointtable.js) and its dialog (xconnpoint.js): the
// choices of a register, what a cell can be changed to and what is then sent, and the rows that "Add row" makes. No page and no
// service, so that node can test it.
import { REGISTER, registerProblems, TOPIC, topicProblems, NODE, NODE_MOST, nodeProblems, SNMP, SNMP_VALUE, snmpProblems, oidOf } from './xcheck.js';
import { onBits, QOS, KIND_WORDS, typeOf, isObject, kindWords } from './xwords.js';

export const TABLES = [['coil', 'Coil'], ['input', 'Discrete input'], ['holding', 'Holding register'], ['inputRegister', 'Input register']];
export const TYPES = ['uint16', 'int16', 'uint32', 'int32', 'float32'].map((t) => [t, t]);
/** What a topic or a node may hold. */
export const HOLDS = Object.entries(KIND_WORDS);
/** What a value of an SNMP device may hold. */
export const SNMP_HOLDS = HOLDS.filter(([kind]) => kind !== 'switch');
export const ORDERS = [['high', 'High word first'], ['low', 'Low word first']];
/** The tables a rule can write. */
export const WRITTEN = ['coil', 'holding'];
const WIDE = ['uint32', 'int32', 'float32'];
const NAME_MOST = 60; // NAME_AT_MOST of xstore.js, which cannot be imported here
const LAST = 65535;
/** Whether a register takes two registers. */
export const isWide = (m) => !onBits(m.table) && WIDE.includes(m.type);
const isNumber = (p) => !p.kind || p.kind === 'number';
const holdsOf = (p) => p.kind || 'number';

/** What is sent of a register: what a table has no use for is as in a new one. */
export const sourceOf = (m) => ({ ...m, ...(onBits(m.table) ? { type: REGISTER.type, order: REGISTER.order, factor: REGISTER.factor } : {}), writable: !!m.writable && WRITTEN.includes(m.table) });

/** What is sent of a topic whose value is of `kind`: what that has no use for is as in a new one. */
export const topicOf = ({ paths, ...m }, kind) => ({ ...m, ...(kind === 'number' ? {} : { factor: TOPIC.factor }), ...(kind === 'switch' ? {} : { on: TOPIC.on, off: TOPIC.off }),
  // An object is read by one path per field, and not written.
  ...(isObject(kind) ? { path: TOPIC.path, to: TOPIC.to, paths: paths || [] } : {}) });

/** The same of a node of an OPC UA server. */
export const nodeOf = (m, kind) => (kind === 'number' ? m : { ...m, factor: NODE.factor });

/** The same of a value of an SNMP device, its OID as it is kept. */
export const snmpOf = (m, kind) => ({ ...m, oid: oidOf(m.oid), ...(kind === 'number' ? {} : { factor: SNMP_VALUE.factor }) });

const text = (value, most) => ({ type: 'text', value: String(value ?? ''), most });
const number = (value) => ({ type: 'number', value: String(value) });
const pick = (value, options) => ({ type: 'select', value: String(value), options });
const numberOf = (raw) => (String(raw).trim() === '' ? NaN : Number(String(raw).trim().replace(',', '.')));
/** The sentence about the field `key`, else the first of what `found` is wrong; '' when nothing is. */
const wrong = (found, key) => (found.find((x) => x.field === key) || found[0])?.said || '';

/**
 * What the kinds of connectors differ in, by the kind; `block` is the field of a point that says where its value comes from,
 * where that is not called as the kind. A new kind is one more
 * entry here, in TABLES_OF (xpointtable.js), PARTS (xconnpoint.js), KIND_PARTS (xconnectors.js) and FIELDS (xsecret.js).
 * unit(p): whether its value has one; editor(p, key): the control of a cell of its own; change(p, key, raw, body): puts what the cell
 * was set to into `body` and answers what is wrong; body(p): what is sent of it; next(prev, name, all): the point after `prev` (null: the
 * first one) among `all`, or { said }; writable(p): whether a rule may change it.
 */
const SOURCES = {
  modbus: {
    unit: (p) => !onBits(p.modbus.table),
    editor({ modbus: m }, key) {
      const register = !onBits(m.table);
      switch (key) {
        case 'table': return pick(m.table, TABLES);
        case 'device': return number(m.unit);
        case 'address': return number(m.address);
        case 'type': return register ? pick(m.type, TYPES) : null;
        case 'order': return isWide(m) ? pick(m.order, ORDERS) : null;
        case 'factor': return register ? number(m.factor) : null;
        case 'every': return number(m.every);
        case 'writable': return WRITTEN.includes(m.table) ? { type: 'switch', value: !!m.writable } : null;
        default: return null;
      }
    },
    change(p, key, raw, body) {
      const field = key === 'device' ? 'unit' : key;
      const choice = key === 'table' || key === 'type' || key === 'order';
      body.modbus = sourceOf({ ...p.modbus, [field]: key === 'writable' ? !!raw : choice ? raw : numberOf(raw) });
      if (onBits(body.modbus.table)) body.unit = '';
      return wrong(registerProblems(body.modbus), field);
    },
    body: (p) => ({ modbus: p.modbus }),
    next(prev, name, all) {
      const m = { ...(prev ? prev.modbus : REGISTER) };
      const address = freeAddress(m, prev ? m.address + (isWide(m) ? 2 : 1) : m.address, all);
      return address === null ? { said: `No free address up to ${LAST} is left for “${name}”.` } : { modbus: { ...m, address } };
    },
    writable: (p) => !!p.modbus.writable,
  },
  mqtt: {
    unit: isNumber,
    editor(p, key) {
      const m = p.mqtt;
      switch (key) {
        // An object is made so in its dialog, which asks for the paths, and stays one here.
        case 'holds': return pick(holdsOf(p), isObject(p.kind) ? [[p.kind, kindWords(p.kind)]] : HOLDS);
        case 'factor': return isNumber(p) ? number(m.factor) : null;
        case 'on': case 'off': return p.kind === 'switch' ? text(m[key], 40) : null;
        case 'topic': return text(m.topic, 300);
        case 'to': return isObject(p.kind) ? null : text(m.to, 300);
        case 'path': return isObject(p.kind) ? null : text(m.path, 200);
        case 'qos': return pick(m.qos, QOS);
        case 'stale': return number(m.stale);
        default: return null;
      }
    },
    change(p, key, raw, body) {
      if (key === 'holds') {
        if (isObject(p.kind)) return ''; // set for several rows
        body.kind = raw;
        if (raw !== 'number') body.unit = '';
        body.mqtt = topicOf(p.mqtt, raw);
        return '';
      }
      body.mqtt = { ...p.mqtt, [key]: key === 'qos' || key === 'stale' || key === 'factor' ? numberOf(raw) : String(raw).trim() };
      return wrong(topicProblems(body.mqtt, body.name, typeOf(p.kind)?.fields), key);
    },
    body: (p) => ({ kind: holdsOf(p), mqtt: p.mqtt }),
    next(prev) {
      const topic = nextTopic(prev.mqtt.topic);
      return { kind: holdsOf(prev), mqtt: { ...prev.mqtt, topic, to: nextTo(prev.mqtt, topic) } };
    },
    writable: (p) => !!p.mqtt.to,
  },
  opcUa: {
    block: 'opcua',
    unit: isNumber,
    editor(p, key) {
      const m = p.opcua;
      switch (key) {
        case 'node': return text(m.node, NODE_MOST);
        case 'holds': return pick(holdsOf(p), HOLDS);
        case 'factor': return isNumber(p) ? number(m.factor) : null;
        case 'writable': return { type: 'switch', value: !!m.writable };
        default: return null;
      }
    },
    change(p, key, raw, body) {
      if (key === 'holds') {
        body.kind = raw;
        if (raw !== 'number') body.unit = '';
        body.opcua = nodeOf(p.opcua, raw);
        return '';
      }
      body.opcua = { ...p.opcua, [key]: key === 'writable' ? !!raw : key === 'factor' ? numberOf(raw) : String(raw).trim() };
      return wrong(nodeProblems(body.opcua, body.name), key);
    },
    body: (p) => ({ kind: holdsOf(p), opcua: p.opcua }),
    next(prev) {
      const { node, writable } = prev.opcua;
      // A number or a name counts up; an id the server made up stays. A copied row never writes the node it is copied from.
      const next = /(^|;)[is]=/.test(node) ? nextTopic(node) : node;
      return { kind: holdsOf(prev), opcua: { ...prev.opcua, node: next, writable: writable && next !== node } };
    },
    writable: (p) => !!p.opcua.writable,
  },
  snmp: {
    unit: isNumber,
    editor(p, key) {
      const m = p.snmp;
      switch (key) {
        case 'oid': return text(m.oid, SNMP.oid);
        case 'holds': return pick(holdsOf(p), SNMP_HOLDS);
        case 'factor': return isNumber(p) ? number(m.factor) : null;
        case 'every': return number(m.every);
        case 'writable': return { type: 'switch', value: !!m.writable };
        default: return null;
      }
    },
    change(p, key, raw, body) {
      if (key === 'holds') {
        body.kind = raw;
        if (raw !== 'number') body.unit = '';
        body.snmp = snmpOf(p.snmp, raw);
        return '';
      }
      body.snmp = { ...p.snmp, [key]: key === 'writable' ? !!raw : key === 'oid' ? oidOf(raw) : numberOf(raw) };
      return wrong(snmpProblems(body.snmp, body.name), key);
    },
    body: (p) => ({ kind: holdsOf(p), snmp: p.snmp }),
    next(prev) {
      const { oid, writable } = prev.snmp;
      // The last number is the row of a table and counts up; .0 is a single value and stays. A copied row never writes what it is copied from.
      const next = oid.endsWith('.0') ? oid : nextTopic(oid);
      return { kind: holdsOf(prev), snmp: { ...prev.snmp, oid: next, writable: writable && next !== oid } };
    },
    writable: (p) => !!p.snmp.writable,
  },
};
/** The field of a point where the source of a value of a connector of `kind` stands. */
export const blockOf = (kind) => SOURCES[kind]?.block || kind;
/** The kind of connector the value of a point comes from; '' for an internal one and for "Connected" and "Last error", which the service makes. */
export const comesBy = (p) => Object.keys(SOURCES).find((kind) => p?.[blockOf(kind)]) || '';
/** A value of the device, broker or server. */
export const isValue = (p) => !!comesBy(p);
/** Whether a rule may change it: an internal one, or a value of a connector that may be written. */
export const writable = (p) => !p?.source || !!SOURCES[comesBy(p)]?.writable(p);

/** A point as a change of it sends it, without `modified`. */
export const bodyOf = (p) => ({ name: p.name, unit: p.unit || '', ...SOURCES[comesBy(p)].body(p) });

/**
 * The control of the cell `key` of a point: { type: 'text' | 'number' | 'select' | 'switch', value, most?, options? }; null
 * where the point has no use for it.
 */
export function editorOf(p, key) {
  const source = SOURCES[comesBy(p)];
  if (!source) return null;
  if (key === 'name') return text(p.name, NAME_MOST);
  if (key === 'unit') return source.unit(p) ? text(p.unit, 16) : null;
  return source.editor(p, key);
}

/** What a cell says of `raw` (as the control gives it): a choice by its name, a QoS by its number. */
export function cellWords(p, key, raw) {
  const ed = editorOf(p, key);
  if (!ed) return '';
  const value = raw ?? ed.value;
  if (ed.type !== 'select' || key === 'qos') return String(value);
  return ed.options.find(([v]) => v === String(value))?.[1] || String(value);
}

/** What the cell `key` set to `raw` makes of a point: { said } what is wrong, else { changed, body } (`body` as `bodyOf`). */
export function cellChange(p, key, raw) {
  const body = bodyOf(p);
  if (key === 'name') {
    body.name = String(raw).trim();
    if (!body.name) return { said: 'A name is needed.' };
  } else if (key === 'unit') body.unit = String(raw).trim();
  else {
    const said = SOURCES[comesBy(p)].change(p, key, raw, body);
    if (said) return { said };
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

/** A topic or node id with its trailing number counted up, else as it is. */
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
 * { add: [{ name, kind (MQTT, OPC UA, SNMP), unit, modbus | mqtt | opcua | snmp }] } as the service takes them, or { said } why they cannot be.
 */
export function newRows(last, own, count) {
  const add = [];
  const names = own.map((p) => p.name);
  let prev = last;
  for (let i = 0; i < count; i += 1) {
    const name = prev ? nextName(prev.name, names) : names.some((n) => n.toLowerCase() === 'value 1') ? nextName('Value 1', names) : 'Value 1';
    const made = SOURCES[comesBy(prev) || 'modbus'].next(prev, name, [...own, ...add]);
    if (made.said) return made;
    const next = { name, unit: prev?.unit || '', ...made };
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
  const have = new Set(own.filter((p) => p.mqtt && !isObject(p.kind)).map((p) => foundId(p.mqtt)));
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

// ---------- what "Find nodes" found: the answer { nodes: [{ node, name, folder, type, value }], cut }, level by level

/**
 * The nodes under one node as items of the picker: a variable that a data point can hold is ticked, one that has nodes under it
 * is a folder too, read by `open(node, id of the folder)`. What a point of `own` has already is locked. `at` is the id of the
 * folder they are in: a folder is its way from the top, so a server whose nodes lead round in a circle makes no circle here.
 */
export function nodeItems({ nodes, cut }, own, open, at = 'folder') {
  const have = new Set(own.map((p) => p.opcua?.node));
  const items = [];
  for (const n of nodes) {
    const as = { name: n.name, search: n.node, tip: n.node };
    if (n.type || !n.folder) {
      items.push({ ...as, id: n.node, sub: n.value ?? '', icon: 'database', ...(have.has(n.node) ? { locked: 'Already there' } : n.type ? {} : { locked: 'Not a number, switch or text' }) });
    }
    if (n.folder) {
      const id = `${at}\n${n.node}`;
      items.push({ ...as, id, icon: 'folder', kids: () => open(n.node, id) });
    }
  }
  if (cut) items.push({ id: `${at}|cut`, name: 'Not everything is shown: the server has more than 500 here.', locked: true, note: true });
  return items;
}

/** The new points for the chosen nodes, named as the server names them; a name that is taken gets a number. */
export function nodeRows(nodes, own) {
  const names = own.map((p) => p.name);
  return nodes.map((n) => {
    let name = String(n.name).trim().slice(0, NAME_MOST).trim() || 'Value';
    if (names.some((x) => x.toLowerCase() === name.toLowerCase())) name = nextName(name, names);
    names.push(name);
    return { name, kind: n.type, unit: '', opcua: { ...NODE, node: n.node } };
  });
}

// ---------- what "Find values" found: rows { oid, type, value } of a walk through an SNMP device

// The types a number data point takes; every other one is a text.
const NUMERIC = /integer|counter|gauge|unsigned|time ?ticks/i;

/** Them as items of the picker, by their OID; what a point of `own` has already is locked. */
export function walkItems(rows, own) {
  const have = new Set(own.map((p) => p.snmp?.oid));
  return rows.map((r) => ({ id: r.oid, name: r.oid, sub: r.value ?? '', search: `${r.oid} ${r.value ?? ''}`, tip: r.type, icon: 'database', ...(have.has(r.oid) ? { locked: 'Already there' } : {}) }));
}

/** The new points for the chosen rows. A device names nothing, so a point is named by its OID, of a long one by its end. */
export function walkRows(rows, own) {
  const names = own.map((p) => p.name);
  return rows.map((r) => {
    let name = r.oid.length <= NAME_MOST ? r.oid : `…${r.oid.slice(1 - NAME_MOST)}`;
    if (names.some((n) => n.toLowerCase() === name.toLowerCase())) name = nextName(name, names);
    names.push(name);
    return { name, kind: NUMERIC.test(r.type) ? 'number' : 'text', unit: '', snmp: { ...SNMP_VALUE, oid: r.oid } };
  });
}
