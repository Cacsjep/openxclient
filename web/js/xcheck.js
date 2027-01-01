// XRules: what is wrong in the values of a node, as the service would say it, no DOM: the panel marks the field with it
// and the node on the canvas warns with it (`nodeWords`). The service is the judge and checks everything again; this is
// only a help, so where a rule changes in Rust, change it here: xrules.rs (`tidy_node`, `check_own_trigger`,
// `completeness`), xhttp.rs (`Request`, `Hook`, `tidy_sign_in`), xmodbus.rs (`Register`), xmqtt.rs
// (`Waiting`, `Sending`, `Topic`), connectors.rs, xmail.rs (`Sending`), xsnmp.rs,
// wall.rs, xmeta.rs (`Watch::tidy_and_check`). What is still to be chosen or written is not here: `nodeWords` says that. `node tools\xrules-check.mjs` runs it.
import { pickNames, lower, onBits, limitSays } from './xwords.js';

const VALUE_MOST = 1e12; // points.rs
const BUILT_IN = ['rule', 'time', 'event', 'source', 'eventId', 'sourceId', 'sourceType']; // xhttp.rs
const REFUSED_HEADERS = ['host', 'content-length', 'transfer-encoding', 'connection', 'content-type'];

const trim = (t) => String(t ?? '').trim();
/** One line of at most `most` characters: no control character (xhttp.rs `line`). */
const line = (t, most) => [...t].length <= most && !/\p{Cc}/u.test(t);
const headerName = (n) => /^[A-Za-z0-9_-]{1,64}$/.test(n);
const headerRefused = (n) => REFUSED_HEADERS.includes(n.toLowerCase());
export const pickNameOk = (n) => /^[A-Za-z][A-Za-z0-9_]{0,23}$/.test(n) && n !== 'point' && !BUILT_IN.includes(n);
const NAME_RULE = `a letter, then letters, digits and underscores, at most 24, and none of point, ${BUILT_IN.join(', ')}.`;

/** Whether a JSON path is one the service reads, such as `items[0].id` (xhttp.rs `steps`). */
export function pathOk(path) {
  if (!path || !line(path, 200)) return false;
  let rest = path;
  for (let n = 0; rest; n += 1) {
    if (n >= 16) return false;
    if (rest.startsWith('[')) {
      const m = /^\[(\d{1,5})\]/.exec(rest);
      if (!m) return false;
      rest = rest.slice(m[0].length);
    } else {
      if (n) { if (rest[0] !== '.') return false; rest = rest.slice(1); }
      const m = /^[^.[\]]+/.exec(rest);
      if (!m) return false;
      rest = rest.slice(m[0].length);
    }
  }
  return true;
}

// The addresses nothing is sent to (xhttp.rs `reachable`), as far as they are written plainly.
const IPV4 = /^(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)$/;
function reachable(ip) {
  if (ip.includes(':')) return !(ip === '::' || /^(fe[89ab][0-9a-f]|ff[0-9a-f]{2}):/i.test(ip));
  const [a, b, c] = ip.split('.').map(Number);
  return !(a === 0 || a >= 224 || (a === 169 && b === 254) || (a === 192 && b === 0 && c === 0) || (a === 198 && (b & 0xfe) === 18));
}

const filled = (url, word) => url.replace(/\{(?:rule|time|event|eventId|source|sourceId|sourceType)\}/g, word);
/** Scheme, host and port of an address as it is called, or null where the server is not written out (xhttp.rs `origin`). */
function origin(url) {
  const at = url.indexOf('://');
  if (at < 0 || /^[/\\]/.test(url.slice(at + 3))) return null;
  const of = (word) => {
    try {
      const u = new URL(filled(url, word));
      return u.hostname && !/[{}]|%7[bd]/i.test(u.hostname) ? `${u.protocol}//${u.host}` : null;
    } catch { return null; }
  };
  const one = of('1');
  return of('2') === one ? one : null;
}

/** The limits of the MQTT nodes, connectors and data points (xmqtt.rs). */
export const MQTT = { topic: 300, stale: 10080, word: 40 };
const PLACE = /\{(?:[A-Za-z][A-Za-z0-9_]{0,23}|point:[^{}]*)\}/g;

/** The limits of "Send an email" and of its connector. */
export const MAIL = { to: 20, subject: 200, pictures: 4, address: 254, fromName: 100, perHour: 1000 };

/** Whether a text is an address, as far as the page says it: something, one @, a domain. No places in braces; the service checks again. */
export const addressOk = (a) => a.length <= MAIL.address && /^[!-~]+$/.test(a) && /^[^@{}]+@[^@{}]+$/.test(a);

/** A text of several lines that is sent: at most 8 KB, no control character but a tab and a line end. */
const sendable = (t) => new TextEncoder().encode(t).length <= 8192 && !/[^\P{Cc}\n\r\t]/u.test(t);

/**
 * What is wrong with the topic of the node called `name`, or ''. One that `listens` may have wildcards; one that is
 * sent to may not, its places in braces being ordinary text here.
 */
export function topicSays(topic, name, listens) {
  if (!line(topic, MQTT.topic)) return `The topic of "${name}" is at most ${MQTT.topic} characters, on one line.`;
  if (!listens) return /[+#]/.test(topic.replace(PLACE, 'x')) ? `The topic of "${name}" is one topic: + and # are only for listening.` : '';
  const levels = topic.split('/');
  if (levels.some((l, i) => (l.includes('+') && l !== '+') || (l.includes('#') && (l !== '#' || i !== levels.length - 1)))) {
    return `The topic of "${name}" may have + only as a whole level and # only as the last one.`;
  }
  return levels[0] === '$share' ? `The topic of "${name}" cannot begin with $share.` : '';
}

/** Whether a topic is one that `filter` listens for (MQTT 3.1.1; xmqtt.rs `matches`). */
export function topicMatches(filter, topic) {
  if (topic.startsWith('$') && /^[+#]/.test(filter)) return false;
  const want = filter.split('/');
  const is = topic.split('/');
  for (let i = 0; i < want.length; i += 1) {
    if (want[i] === '#') return true; // the level above it too
    if (i >= is.length || (want[i] !== '+' && want[i] !== is[i])) return false;
  }
  return want.length === is.length;
}

/** The most of "System health": its sources, minutes, percent, days and hours. */
export const HEALTH_MOST = { sources: 200, for: 1440, below: 50, days: 3650, hours: 720 };

/** The limits of "Metadata arrives" (xmeta.rs, and the picks of xhttp.rs). */
export const META = { where: 4, path: 300, steps: 16, value: 200, picks: 8, topic: 300 };
const META_NAME = '[A-Za-z_][A-Za-z0-9_.-]*';
const META_STEP = new RegExp(`(${META_NAME})(?:\\[${META_NAME}="[^"]*"\\])?`, 'y');
const META_ATTR = new RegExp(`^@${META_NAME}$`);

/** Whether a path into a metadata item is one the service reads, such as `Data/SimpleItem[Name="text"]/@Value` (xmeta.rs). */
export function metaPathOk(path) {
  if (!path || !line(path, META.path)) return false;
  let at = 0;
  // Step by step, not by splitting at "/": a value in a predicate may hold one.
  for (let n = 1; n <= META.steps; n += 1) {
    if (META_ATTR.test(path.slice(at))) return true;
    META_STEP.lastIndex = at;
    if (!META_STEP.exec(path)) return false;
    at = META_STEP.lastIndex;
    if (at === path.length) return true;
    if (path[at] !== '/') return false;
    at += 1;
  }
  return false;
}

/** What is wrong with the address of a request, or '' (xhttp.rs `Request::tidy_and_check`, `address`). */
function addressSays(url) {
  if (!line(url, 2000)) return 'The address is at most 2000 characters, on one line.';
  if (!origin(url)) return 'The address begins with http:// or https:// and the name of the server, without places in braces.';
  const u = new URL(filled(url, '1'));
  if (u.protocol !== 'http:' && u.protocol !== 'https:') return 'An address begins with http:// or https://.';
  if (u.username || u.password) return 'An address must not carry a user name or password. Choose the sign-in instead.';
  const host = u.hostname.replace(/^\[|\]$/g, '');
  return (IPV4.test(host) || host.includes(':')) && !reachable(host) ? 'This address cannot be called.' : '';
}

/** A place in braces that neither the rule nor the service fills; the service sends it as it is written. */
function unknownPlace(text, names) {
  for (const [, name] of String(text ?? '').matchAll(/\{([A-Za-z][A-Za-z0-9_]{0,23})\}/g)) {
    if (!BUILT_IN.includes(name) && !names.includes(name)) return `“{${name}}” stays as it is: nothing in this rule gives it.`;
  }
  return '';
}

/** What is wrong where a coloured range of a gauge or bar begins at `from`, or ''; a field left empty says nothing (dashboards.rs `scale`). */
export const rangeSays = (least, most, from) => ([least, most, from].every(Number.isFinite) && least < most && (from < least || from > most)
  ? 'A coloured range begins between the start and the end of its gauge or bar.' : '');

/** The coloured range `value` is in: the last that begins at or below it; undefined below all of them. */
export const rangeAt = (ranges, value) => (ranges || []).filter((r) => Number.isFinite(r.from)).sort((a, b) => a.from - b.from).findLast((r) => value >= r.from);

/** How much of a scale `value` fills, 0 to 1: nothing or all of it beyond its ends. */
export const shareOf = (least, most, value) => (most > least ? Math.min(1, Math.max(0, (value - least) / (most - least))) : 0);

/** Where "Add range" begins the next of `ranges`: on a scale a step after the last one, and never outside it; without one, ten after it. */
export function nextRange(least, most, ranges, at_most) {
  const last = ranges.at(-1)?.from;
  const scaled = Number.isFinite(least) && Number.isFinite(most);
  if (!Number.isFinite(last)) return Number.isFinite(least) ? least : 0;
  const next = Math.round((last + (scaled ? (most - least) / at_most : 10)) * 100) / 100;
  return most > least ? Math.min(most, Math.max(least, next)) : next;
}

/** The register of a new data point of a Modbus connector (xmodbus.rs `Register`). */
export const REGISTER = { unit: 1, table: 'holding', address: 0, type: 'uint16', order: 'high', factor: 1, every: 5, writable: false };

/** What is wrong with a register, in the service's words: [{ field: 'unit', 'address', 'factor' or 'every', said }]. */
export function registerProblems(m) {
  const out = [];
  const whole = (field, least, most, said) => { if (!(Number.isInteger(m[field]) && m[field] >= least && m[field] <= most)) out.push({ field, said }); };
  whole('unit', 0, 255, 'The unit is from 0 to 255.');
  whole('address', 0, 65535, 'The address is from 0 to 65535.');
  if (!onBits(m.table)) {
    if (['uint32', 'int32', 'float32'].includes(m.type) && m.address === 65535) out.push({ field: 'address', said: 'The value takes two registers: its address is at most 65534.' });
    if (!(Number.isFinite(m.factor) && m.factor !== 0)) out.push({ field: 'factor', said: 'The factor is a number other than 0.' });
  }
  whole('every', 1, 3600, 'It is read every 1 to 3600 seconds.');
  return out;
}

/** The topic of a new data point of an MQTT connector (xmqtt.rs `Topic`). */
export const TOPIC = { topic: '', qos: 0, path: '', stale: 0, factor: 1, on: '', off: '', to: '' };

/**
 * What is wrong with the topic of the data point `name`, in the service's words: [{ field, said }], `field` as in `TOPIC`.
 * `fields`: those of the type of an object, each read by its own path of `m.paths`, `field` then "paths:<key>".
 */
export function topicProblems(m, name = '', fields = null) {
  const out = [];
  const topic = trim(m.topic);
  const path = trim(m.path);
  if (!topic || !line(topic, MQTT.topic) || /[+#]/.test(topic)) out.push({ field: 'topic', said: `The topic of "${name}" is one topic of 1 to ${MQTT.topic} characters, without + and #.` });
  else if (topic.split('/')[0] === '$share') out.push({ field: 'topic', said: `The topic of "${name}" cannot begin with $share.` });
  const pathSays = (of) => `The path of “${of}” of "${name}" is written like sensors.temp or items[0].id, at most 200 characters and 16 steps.`;
  if (path && !pathOk(path)) out.push({ field: 'path', said: pathSays('value') });
  (fields || []).forEach((f, i) => {
    const at = trim(m.paths?.[i]);
    if (!pathOk(at)) out.push({ field: `paths:${f.key}`, said: at ? pathSays(f.name) : `"${name}" needs a path for ${f.name}.` });
  });
  if (!(Number.isInteger(m.stale) && m.stale >= 0 && m.stale <= MQTT.stale)) out.push({ field: 'stale', said: `"${name}" is old after 0 to ${MQTT.stale} minutes without a message.` });
  if (!(Number.isFinite(m.factor) && m.factor !== 0)) out.push({ field: 'factor', said: `The factor of "${name}" is a number other than 0.` });
  const [on, off, to] = [trim(m.on), trim(m.off), trim(m.to)];
  const long = [['on', on], ['off', off]].find(([, word]) => word && !line(word, MQTT.word));
  if (long) out.push({ field: long[0], said: `The words for on and off of "${name}" are at most ${MQTT.word} characters each.` });
  else if ((on || 'on').toLowerCase() === (off || 'off').toLowerCase()) out.push({ field: on ? 'on' : 'off', said: `The words for on and off of "${name}" are the same.` });
  if (to && (!line(to, MQTT.topic) || /[+#]/.test(to) || to.split('/')[0] === '$share')) out.push({ field: 'to', said: `"${name}" is sent to one topic of 1 to ${MQTT.topic} characters, without + and #.` });
  return out;
}

/** The limits of SNMP (xsnmp.rs): an OID and the community. */
export const SNMP = { numbers: 64, oid: 255, community: 64 };
/** The data point of a new value of an SNMP connector. */
export const SNMP_VALUE = { oid: '', every: 30, factor: 1, writable: false };
/** An OID as it is kept: without the dot it may begin with. */
export const oidOf = (oid) => trim(oid).replace(/^\./, '');
export function oidOk(oid) {
  const text = oidOf(oid);
  const numbers = text.split('.');
  return text.length <= SNMP.oid && numbers.length >= 2 && numbers.length <= SNMP.numbers && numbers.every((n) => /^\d+$/.test(n)) && Number(numbers[0]) <= 2;
}
const OID_RULE = `is 2 to ${SNMP.numbers} numbers with dots, the first 0, 1 or 2, such as 1.3.6.1.2.1.1.3.0.`;

/** What is wrong with the value of the data point `name`: [{ field: 'oid', 'every' or 'factor', said }]. */
export function snmpProblems(m, name = '') {
  const out = [];
  if (!oidOk(m.oid)) out.push({ field: 'oid', said: `The OID of "${name}" ${OID_RULE}` });
  if (!(Number.isInteger(m.every) && m.every >= 1 && m.every <= 3600)) out.push({ field: 'every', said: 'It is read every 1 to 3600 seconds.' });
  if (!(Number.isFinite(m.factor) && m.factor !== 0)) out.push({ field: 'factor', said: `The factor of "${name}" is a number other than 0.` });
  return out;
}

/** What an SNMP connector has besides host and port: [{ field: 'community' or 'trapPort', said }]. `secret` as it is sent. */
export function snmpConnectorProblems({ secret, trapPort }) {
  const out = [];
  const typed = secret?.value;
  if (!typed && !secret?.set) out.push({ field: 'community', said: 'A connector needs a community.' });
  else if (typed && [...typed].length > SNMP.community) out.push({ field: 'community', said: `The community of a connector is 1 to ${SNMP.community} characters.` });
  if (trapPort !== null && !(Number.isInteger(trapPort) && trapPort >= 1 && trapPort <= 65535)) out.push({ field: 'trapPort', said: 'Traps are taken at a port from 1 to 65535.' });
  return out;
}

/** The data point of a new node of an OPC UA connector, and how long its node id may be. */
export const NODE = { node: '', factor: 1, writable: false };
export const NODE_MOST = 256;

/** What is wrong with the node of the data point `name`: [{ field: 'node' or 'factor', said }]. */
export function nodeProblems(m, name = '') {
  const out = [];
  const node = trim(m.node);
  if (!line(node, NODE_MOST) || !/^(ns=\d+;)?[isgb]=./.test(node)) out.push({ field: 'node', said: `The node of "${name}" is written like ns=2;s=Counter or i=2258, at most ${NODE_MOST} characters.` });
  if (!(Number.isFinite(m.factor) && m.factor !== 0)) out.push({ field: 'factor', said: `The factor of "${name}" is a number other than 0.` });
  return out;
}

/** What is wrong with the address of an OPC UA connector: [{ field: 'address', said }]. */
export function opcProblems(address) {
  const url = trim(address);
  if (!url) return [{ field: 'address', said: 'A connector needs an address.' }];
  return /^opc\.tcp:\/\/[^/\s]+(\/\S*)?$/i.test(url) ? [] : [{ field: 'address', said: 'The address of a connector is written like opc.tcp://host:4840.' }];
}

/**
 * What is wrong with a connector, in the service's words: [{ field: 'host', 'port', 'statusTopic', 'from', 'fromName' or
 * 'perHour', said }]. `mail` ({ from, fromName, perHour }) is given of an email connector.
 */
export function connectorProblems(host, port, statusTopic = '', mail = null) {
  const out = [];
  const name = trim(host);
  const bare = name.replace(/^\[(.*)\]$/, '$1');
  const ip = IPV4.test(bare) || (bare.includes(':') && /^[0-9a-f:.]+$/i.test(bare));
  if (!name) out.push({ field: 'host', said: 'A connector needs a host.' });
  else if (ip) { if (!reachable(bare)) out.push({ field: 'host', said: 'The host of a connector cannot be called.' }); }
  else if (!(name.length <= 253 && /^[A-Za-z0-9._-]*$/.test(name))) out.push({ field: 'host', said: 'The host of a connector is a name or an IP address, without a port or a path.' });
  if (!(Number.isInteger(port) && port >= 1 && port <= 65535)) out.push({ field: 'port', said: 'The port of a connector is from 1 to 65535.' });
  const status = trim(statusTopic);
  if (status && (!line(status, MQTT.topic) || /[+#]/.test(status))) out.push({ field: 'statusTopic', said: `The status topic of a connector is one topic, without + and #, at most ${MQTT.topic} characters.` });
  if (mail) {
    if (!addressOk(trim(mail.from))) out.push({ field: 'from', said: 'The sender of a connector is an email address.' });
    if (!line(trim(mail.fromName), MAIL.fromName)) out.push({ field: 'fromName', said: `The sender name of a connector is at most ${MAIL.fromName} characters, on one line.` });
    if (!(Number.isInteger(mail.perHour) && mail.perHour >= 1 && mail.perHour <= MAIL.perHour)) out.push({ field: 'perHour', said: `A connector sends 1 to ${MAIL.perHour} emails an hour.` });
  }
  return out;
}

// The kinds by what Save asks of their wires (xrules.rs `completeness`).
export const SPEAKERS_AT_MOST = 16; // of "Play a sound"
const ACTIONS = ['wall', 'bookmark', 'trigger', 'output', 'playsound', 'record', 'point', 'mqttSend', 'email', 'http'];
const ONE_EVENT = [...ACTIONS, 'once', 'wait', 'quiet'];
const JOINS = ['all', 'any', 'order'];

/** What the wires into a node lack so that a rule with it can be on, or ''. */
export function wiringLacks(node, wires = []) {
  const slots = new Set(wires.filter((w) => w.to === node.id).map((w) => w.slot));
  if (JOINS.includes(node.kind)) return slots.size < 2 ? 'Wire at least two events into it' : '';
  if (node.kind === 'only') return !slots.has(0) ? 'Wire an event into it' : [...slots].some((s) => s > 0) ? '' : 'Add a condition';
  return ONE_EVENT.includes(node.kind) && !slots.has(0) ? 'Wire an event into it' : '';
}

/** Whether a "Time" node of seconds reaches an action with no condition, "Once in" or "Quiet for" on the way. */
export function unpaced(node, nodes = [], wires = []) {
  if (node.kind !== 'time' || node.seconds === undefined || node.seconds === null) return false;
  const holds = (n) => n.kind === 'once' || n.kind === 'quiet' || (n.kind === 'only' && wires.some((w) => w.to === n.id && w.slot > 0));
  const seen = new Set();
  const todo = [node.id];
  while (todo.length) {
    const from = todo.pop();
    for (const w of wires) {
      const next = w.from === from && !seen.has(w.to) && nodes.find((n) => n.id === w.to);
      if (!next || holds(next)) continue;
      if (ACTIONS.includes(next.kind)) return true;
      seen.add(next.id);
      todo.push(next.id);
    }
  }
  return false;
}

/** Whether a rule is only not finished yet: no action, a node that lacks something (`lacks(node)`), or a wire that is not there. */
export const unfinished = (rule, lacks) => !rule.nodes.some((n) => ACTIONS.includes(n.kind)) || rule.nodes.some((n) => lacks(n) || wiringLacks(n, rule.wires));

/**
 * What is wrong in a node, the first thing first: [{ field, said }], `field` as the panel names it ('url', 'port',
 * 'headerName:0', 'pickPath:1'). `nodes` are all of the rule; `stored` is the node as saved, for its secret.
 */
export function problems(node, nodes = [], stored) {
  const out = [];
  const bad = (field, said) => { if (said) out.push({ field, said }); };
  const names = pickNames(nodes);
  /** A whole number from `least` to `most`; one that is not there is not judged. */
  const range = (field, value, least, most, said) => {
    if (value !== undefined && value !== null && !(Number.isInteger(value) && value >= least && value <= most)) bad(field, said);
  };
  const number = (field, value) => {
    if (value !== undefined && value !== null && !(Number.isFinite(value) && Math.abs(value) <= VALUE_MOST)) bad(field, 'The number is from -1000000000000 to 1000000000000.');
  };
  const text = (field, value) => bad(field, line(trim(value), 200) ? '' : 'The text is at most 200 characters, on one line.');
  /** A picked value that is used has to be one the rule picks (`completeness`). */
  const picked = (field, name) => bad(field, name && !names.includes(name) ? `No node of this rule picks “${name}”.` : '');
  /** The names of the values a node picks, and whatever `path` says of where each is taken from (`where`: its field). */
  const picksOf = (path, where = 'path') => {
    const seen = new Set();
    (node.picks || []).forEach((p, i) => {
      const name = trim(p.name);
      const at = p.from === 'text' ? '' : trim(p[where]);
      if (!name && !at) return; // a row added and left empty says nothing
      if (!pickNameOk(name)) bad(`pickName:${i}`, `This name cannot be used: ${NAME_RULE}`);
      else if (seen.has(name)) bad(`pickName:${i}`, `Two values are called “${name}”.`);
      seen.add(name);
      if (at) path(p, at, i, name);
    });
  };
  const jsonSays = 'The path is written like sensors.temp or items[0].id, at most 200 characters and 16 steps.';
  const signIn = () => {
    const auth = node.auth || 'none';
    const user = trim(node.user);
    const key = trim(node.name);
    if (auth === 'basic' || auth === 'digest') bad('user', line(user, 100) && !(auth === 'basic' && user.includes(':')) ? '' : 'The user name is at most 100 characters, on one line, and for Basic without a colon.');
    if (key && (auth === 'apikey' && !(headerName(key) && !headerRefused(key)) || auth === 'query' && !/^[A-Za-z0-9_.-]{1,64}$/.test(key))) {
      bad('name', 'The name of the key is not valid: letters, digits, hyphens and underscores, at most 64.');
    }
    const secret = node.secret?.value || '';
    const plain = auth === 'bearer' || auth === 'apikey';
    if (auth !== 'none' && secret && !(line(secret, 500) && (!plain || /^[!-~]*$/.test(secret)))) {
      bad('secret', `The password, token or key is at most 500 characters, on one line${plain ? ', without spaces and only plain letters, digits and marks' : ''}.`);
    }
  };

  bad('label', line(trim(node.label), 60) ? '' : 'The label is at most 60 characters, on one line.');
  /** A whole sentence names the node by its label, else by its kind, as the service does. */
  const titled = (kind) => trim(node.label) || kind;
  switch (node.kind) {
    case 'changed': {
      const title = titled('Data point changes');
      // `of`, `sourced`, `writable` and `refused` are what the page knows of the point (xnode.js `pointFacts`); unknown, nothing is judged.
      if (node.refused) bad('point', node.refused);
      else if ((node.on === 'on' || node.on === 'off') && node.of && node.of !== 'switch') bad('on', `The data point of "${title}" is a ${node.of}: it is waited for to go on or off.`);
      else if ((node.on === 'lost' || node.on === 'back') && node.sourced === false) bad('on', `The data point of "${title}" belongs to no connector: its value is always current.`);
      const name = trim(node.name);
      bad('valueName', !name || pickNameOk(name) ? '' : `The name of the value cannot be used: ${NAME_RULE}`);
      break;
    }
    case 'event': bad('sources', (node.sources || []).length > 64 ? 'An event names at most 64 sources.' : ''); break;
    case 'time':
      range('every', node.every, 1, 1440, 'It runs every 1 to 1440 minutes.');
      range('seconds', node.seconds, 3, 59, 'It runs every 3 to 59 seconds.');
      break;
    case 'certificates': range('within', node.within, 1, 365, 'The days are from 1 to 365.'); break;
    case 'health':
      // A node holds only the fields its choice goes by, and one that is not there is not judged.
      bad('sources', (node.sources || []).length > HEALTH_MOST.sources ? `A node names at most ${HEALTH_MOST.sources} sources.` : '');
      range('for', node.for, 1, HEALTH_MOST.for, `The minutes are from 1 to ${HEALTH_MOST.for}.`);
      range('below', node.below, 1, HEALTH_MOST.below, `The free space is from 1 to ${HEALTH_MOST.below} percent.`);
      range('days', node.days, 1, HEALTH_MOST.days, `The days are from 1 to ${HEALTH_MOST.days}.`);
      range('hours', node.hours, 1, HEALTH_MOST.hours, `The hours are from 1 to ${HEALTH_MOST.hours}.`);
      break;
    case 'all': case 'order': range('within', node.within, 1, 3600, 'The seconds are from 1 to 3600.'); break;
    case 'once': range('in', node.in, 1, 86400, 'The seconds are from 1 to 86400.'); break;
    case 'quiet': range('for', node.for, 1, 86400, 'The seconds are from 1 to 86400.'); break;
    case 'wait': range('for', node.for, 1, 3600, 'The seconds are from 1 to 3600.'); break;
    case 'wall':
      bad('who', (node.who?.users?.length || 0) + (node.who?.groups?.length || 0) > 500 ? 'An action names at most 500 users and user groups.' : '');
      bad('cameras', node.show?.kind === 'cameras' && (node.show.cameras?.length || 0) > 16 ? 'An action shows at most 16 cameras.' : '');
      if (node.show?.kind === 'cameras') range('cell', node.show.cell, 1, 64, 'The cell is a number from 1 to 64.');
      if (node.show?.kind !== 'back') range('for', node.for, 5, 86400, '“For” is from 5 seconds to a day.');
      break;
    case 'bookmark':
      bad('header', line(trim(node.header), 100) ? unknownPlace(node.header, names) : 'The headline is at most 100 characters, on one line.');
      range('before', node.before, 0, 3600, 'The seconds are from 0 to 3600.');
      range('after', node.after, 0, 3600, 'The seconds are from 0 to 3600.');
      break;
    case 'playsound': bad('speakers', (node.speakers?.length || 0) > SPEAKERS_AT_MOST ? `An action plays on at most ${SPEAKERS_AT_MOST} speakers.` : ''); break;
    case 'record': range('for', node.for, 1, 86400, 'The seconds are from 1 to 86400.'); break;
    case 'trigger': {
      const waits = node.event && nodes.some((n) => n.kind === 'event' && (n.event === node.event || (n.sources || []).some((s) => s.type === 'userDefinedEvents' && s.id === node.event)));
      bad('event', waits ? 'It fires an event this rule waits for, so it would never end.' : '');
      break;
    }
    case 'compare':
      if (node.refused) { bad('point', node.refused); break; }
      if (node.pick !== undefined) picked('pick', node.pick);
      if (node.is === 'exactly') text('text', node.text);
      else if (!['on', 'off', 'missing'].includes(node.is)) number('value', node.value);
      break;
    case 'point': {
      const title = titled('Change a data point');
      if (node.sourced && !node.writable) bad('point', `The data point of "${title}" belongs to a connector and is only read.`);
      const waited = node.point && nodes.some((n) => n.kind === 'changed' && n.point && lower(n.point) === lower(node.point) && ['value', 'on', 'off'].includes(n.on || 'value'));
      bad('point', waited ? `"${title}" changes a data point this rule waits for, so it would never end.` : '');
      if (node.fields?.length) {
        // An object: one input per field. What is still to be chosen `nodeWords` says.
        node.fields.forEach((x, i) => {
          const f = node.typeFields?.[i];
          if (x.from !== undefined) picked(`field:${i}`, x.from);
          else if (x.point && node.inputKinds?.[i] && node.inputKinds[i] !== 'number') bad(`field:${i}`, `${f?.name || 'A value'} is taken from a number data point.`);
          else if (f && x.value !== undefined && !(x.value >= f.min && x.value <= f.max)) bad(`field:${i}`, limitSays(f));
        });
        break;
      }
      if (node.from !== undefined) { picked('from', node.from); break; }
      if (node.op === 'set' && typeof node.text === 'string') {
        text('text', node.text);
        bad('text', unknownPlace(node.text, names));
      } else if (node.op === 'up' || node.op === 'down' || node.op === 'set') {
        number('value', node.value);
        if (node.op !== 'set' && node.value !== undefined && node.value <= 0) bad('value', 'The number is more than 0.');
      }
      break;
    }
    case 'hook':
      signIn();
      picksOf((p, path, i) => {
        if (p.from === 'field' && node.auth === 'query' && path === trim(node.name)) bad(`pickPath:${i}`, 'This is the field the key of the sign-in is in: the key is never picked.');
        else if (p.from === 'json' && !pathOk(path)) bad(`pickPath:${i}`, jsonSays);
        else if (p.from === 'field' && !line(path, 100)) bad(`pickPath:${i}`, 'The field is at most 100 characters, on one line.');
      });
      break;
    case 'mqtt': {
      const title = trim(node.label) || 'MQTT message arrives';
      const topic = trim(node.topic);
      if (topic) bad('topic', topicSays(topic, title, true));
      bad('picks', (node.picks || []).length > META.picks ? `"${title}" picks at most ${META.picks} values.` : '');
      picksOf((p, path, i, name) => {
        if (p.from === 'json' && !pathOk(path)) bad(`pickPath:${i}`, jsonSays);
        else if (p.from === 'topic' && !(/^\d{1,3}$/.test(path) && Number(path) > 0)) bad(`pickPath:${i}`, `“${name}” of "${title}" names a level of the topic by its number, from 1.`);
      });
      break;
    }
    case 'snmpTrap': {
      const title = trim(node.label) || 'A trap arrives';
      if (trim(node.oid)) bad('oid', oidOk(node.oid) ? '' : `The trap OID of "${title}" ${OID_RULE}`);
      bad('picks', (node.picks || []).length > META.picks ? `"${title}" picks at most ${META.picks} values.` : '');
      picksOf((p, oid, i, name) => bad(`pickOid:${i}`, oidOk(oid) ? '' : `The OID of “${name}” of "${title}" ${OID_RULE}`), 'oid');
      break;
    }
    case 'mqttSend': {
      const title = trim(node.label) || 'Send MQTT message';
      const topic = trim(node.topic);
      if (topic) {
        const waits = !topic.match(PLACE) && nodes.some((n) => n.kind === 'mqtt' && n.connector && lower(n.connector) === lower(node.connector) && trim(n.topic) && topicMatches(trim(n.topic), topic));
        bad('topic', topicSays(topic, title, false) || (waits ? `"${title}" sends a message this rule waits for, so it would never end.` : unknownPlace(topic, names)));
      }
      const body = node.body || '';
      bad('body', sendable(body) ? unknownPlace(body, names) : 'The body is at most 8 KB of text.');
      break;
    }
    case 'email': {
      const title = titled('Send an email');
      const to = node.to || [];
      const wrong = to.find((a) => !addressOk(a));
      bad('to', to.length > MAIL.to ? `"${title}" sends to at most ${MAIL.to} recipients.` : wrong ? `In "${title}": "${wrong}" is not an email address.` : '');
      const subject = trim(node.subject);
      bad('subject', line(subject, MAIL.subject) ? unknownPlace(subject, names) : `The subject of "${title}" is at most ${MAIL.subject} characters, on one line.`);
      const body = node.body || '';
      bad('body', sendable(body) ? unknownPlace(body, names) : `The text of "${title}" is at most 8 KB of text.`);
      bad('cameras', (node.cameras || []).length > MAIL.pictures ? `At most ${MAIL.pictures} pictures are attached.` : '');
      break;
    }
    case 'metadata': {
      if (node.what === 'event') bad('topic', line(trim(node.topic), META.topic) ? '' : `The topic is at most ${META.topic} characters, on one line.`);
      const where = node.where || [];
      const picks = node.picks || [];
      bad('where', where.length > META.where ? `A node has at most ${META.where} conditions.` : '');
      bad('picks', picks.length > META.picks ? `A node picks at most ${META.picks} values.` : '');
      const pathSays = `The path is made of names joined by “/”, at most ${META.path} characters and ${META.steps} steps.`;
      where.forEach((w, i) => {
        const path = trim(w.path);
        const value = w.is === 'there' ? '' : trim(w.value);
        if (path && !metaPathOk(path)) bad(`wherePath:${i}`, pathSays);
        bad(`whereValue:${i}`, line(value, META.value) ? '' : `The value is at most ${META.value} characters, on one line.`);
        if (value && (w.is === 'above' || w.is === 'below') && !/^[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?$/.test(value)) bad(`whereValue:${i}`, 'Write a number with a decimal point.');
      });
      picksOf((p, path, i) => { if (!metaPathOk(path)) bad(`pickPath:${i}`, pathSays); });
      break;
    }
    case 'http': {
      const url = trim(node.url);
      if (url) bad('url', addressSays(url) || unknownPlace(url, names));
      signIn();
      const auth = node.auth || 'none';
      (node.headers || []).forEach((h, i) => {
        const name = trim(h.name);
        const value = trim(h.value);
        if (!name && !value) return;
        const taken = headerRefused(name) || (auth !== 'none' && name.toLowerCase() === 'authorization') || (auth === 'apikey' && name.toLowerCase() === trim(node.name).toLowerCase());
        bad(`headerName:${i}`, headerName(name) && !taken ? '' : 'This name cannot be used: letters, digits, hyphens and underscores, and none of Host, Content-Length, Transfer-Encoding, Connection, Content-Type or the one of the sign-in.');
        bad(`headerValue:${i}`, line(value, 500) ? unknownPlace(value, names) : 'A header is at most 500 characters, on one line.');
      });
      if (node.method === 'POST') {
        const body = node.body || '';
        bad('body', sendable(body) ? unknownPlace(body, names) : 'The body is at most 8 KB of text.');
      }
      // A kept secret is for the server it was typed for (`Request::keep`).
      if (auth !== 'none' && node.secret?.set && !node.secret.value && stored?.url && url && origin(url) !== origin(trim(stored.url))) {
        bad('secret', 'Type the password, token or key again: it is kept for the server, the sign-in and the certificate check it was typed for.');
      }
      break;
    }
    default:
  }
  return out;
}
