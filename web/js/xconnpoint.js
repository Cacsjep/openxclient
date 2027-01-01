// XRules: the dialog of a data point of a connector: its name, the unit of its value and where the value comes from, a
// register of a Modbus device, a topic of an MQTT broker, a node of an OPC UA server or a value of an SNMP device, which "Read now" tries before anything is kept. Its checks are
// in xcheck.js, the service judges.
import { h, toast } from './util.js';
import { post, put } from './api.js';
import { formDialog, suggest } from './ui.js';
import { seenTopics } from './xfind.js';
import { loadPoints, xpointsList, xconnectorsList } from './xstore.js';
import { row, sect, field, choice, toggle } from './xnode.js';
import { REGISTER, registerProblems, TOPIC, topicProblems, NODE, NODE_MOST, nodeProblems, SNMP, SNMP_VALUE, snmpProblems } from './xcheck.js';
import { kindOf, KIND_WORDS } from './xpoints.js';
import { onBits, QOS, pointTypes, typeOf, isObject } from './xwords.js';
import { TABLES, TYPES, ORDERS, WRITTEN, SNMP_HOLDS, sourceOf, topicOf, nodeOf, snmpOf, isWide, comesBy, blockOf, sendTopics } from './xrows.js';

/** The part of the form for a register: see PARTS. */
function registerPart({ m, number, show, unitRow }) {
  const tableRow = choice('Table', TABLES, m.table, (v) => { m.table = v; show(); });
  const typeRow = choice('Type', TYPES, m.type, (v) => { m.type = v; show(); });
  const orderRow = choice('Word order', ORDERS, m.order, (v) => { m.order = v; });
  const unitNumber = number('Unit', 'unit');
  const addressRow = number('Address', 'address', { hint: 'The address as it is sent: the first is 0. Many manuals count from 1, or write 40001 for holding register 0.' });
  const factorRow = number('Factor', 'factor');
  const writableRow = toggle('Rules may write it', m.writable, (v) => { m.writable = v; });
  return {
    part: sect('Register', unitNumber, tableRow, addressRow,
      typeRow, orderRow, factorRow, number('Every', 'every', { unit: 's' }), writableRow),
    problems: () => registerProblems(m),
    numbers: () => !onBits(m.table),
    show() {
      const bits = onBits(m.table);
      unitRow.hidden = typeRow.hidden = factorRow.hidden = bits;
      orderRow.hidden = !isWide(m);
      writableRow.hidden = !WRITTEN.includes(m.table);
    },
    source: () => ({ modbus: sourceOf(m) }),
    reading: 'Reading…',
  };
}

/** What a value holds, chosen where the server does not say it. */
function holdsSeg(kind, set, types = [], kinds = Object.entries(KIND_WORDS)) {
  const seg = h('ak-seg', { label: 'Holds', value: kind }, [...kinds, ...types.map((t) => [t.kind, t.name])].map(([v, words]) => h('option', { value: v }, words)));
  seg.addEventListener('change', (e) => set(String(e.detail ?? seg.value)));
  return seg;
}

/** The part of the form for a topic: see PARTS. */
function topicPart({ p, m, named, connector, input, number, fields, check, show, unitRow }) {
  let kind = kindOf(p);
  // The message that came, to write the path from.
  const came = h('pre', { class: 'xr-snip xr-came', hidden: true, tabindex: '0', 'aria-label': 'The message that came' });
  const message = (text = '') => {
    came.textContent = text;
    came.hidden = !text;
  };
  const seg = holdsSeg(kind, (v) => { kind = v; show(); }, pointTypes());
  // An object is read by one path per field of its type, in place of the one path.
  m.paths = [...(m.paths || [])];
  const paths = pointTypes().flatMap((t) => t.fields.map((f, i) => {
    const label = `${f.name} path`;
    const el = field(label, m.paths[i] || '', (v) => { m.paths[i] = v; el.error = ''; }, { maxlength: '200', placeholder: f.key });
    el.addEventListener('change', () => { el.error = check(`paths:${f.key}`); });
    fields[`paths:${f.key}`] = el;
    return { kind: t.kind, row: row(label, el) };
  }));
  const topicRow = input('Topic', 'topic', { maxlength: '300', placeholder: 'site/sensor/temperature' });
  fields.topic.addEventListener('input', () => message()); // that was of another topic
  const factorRow = number('Factor', 'factor');
  const onRow = input('Word for on', 'on', { maxlength: '40', placeholder: 'on, true or 1' });
  const offRow = input('Word for off', 'off', { maxlength: '40', placeholder: 'off, false or 0' });
  const pathRow = input('JSON path', 'path', { maxlength: '200', placeholder: 'battery', hint: 'Empty: the whole message.' });
  const toRow = input('Send to', 'to', { maxlength: '300', placeholder: 'site/lamp/set', hint: 'The topic a rule’s change goes to. Empty: it is only read.' });
  return {
    holds: row('Holds', seg),
    part: sect('Topic', topicRow, pathRow, paths.map((x) => x.row),
      choice('QoS', QOS, String(m.qos), (v) => { m.qos = Number(v); }),
      factorRow, onRow, offRow,
      number('Old after', 'stale', { min: '0', unit: 'min', hint: '0: never' }),
      toRow),
    below: came,
    problems: () => topicProblems(topicOf(m, kind), named(), typeOf(kind)?.fields),
    numbers: () => kind === 'number',
    show() {
      unitRow.hidden = factorRow.hidden = kind !== 'number';
      onRow.hidden = offRow.hidden = kind !== 'switch';
      pathRow.hidden = toRow.hidden = isObject(kind);
      for (const x of paths) x.row.hidden = x.kind !== kind;
    },
    source: () => {
      const s = topicOf(m, kind);
      if (s.paths) s.paths = (typeOf(kind)?.fields || []).map((_, i) => (s.paths[i] || '').trim());
      return { kind, mqtt: { ...s, topic: s.topic.trim(), path: s.path.trim(), on: s.on.trim(), off: s.off.trim(), to: s.to.trim() } };
    },
    reading: 'Waiting for a message…',
    message,
    ready: () => suggest(fields.to, () => sendTopics(m.topic, seenTopics(connector))),
  };
}

/** The part of the form for a node of an OPC UA server: see PARTS. */
function nodePart({ p, m, named, input, number, show, unitRow }) {
  let kind = kindOf(p);
  const seg = holdsSeg(kind, (v) => { kind = v; show(); });
  const factorRow = number('Factor', 'factor');
  return {
    holds: row('Holds', seg),
    part: sect('Node',
      input('Node id', 'node', { maxlength: String(NODE_MOST), placeholder: 'ns=2;s=Counter' }),
      factorRow, toggle('Rules may write it', m.writable, (v) => { m.writable = v; })),
    problems: () => nodeProblems(nodeOf(m, kind), named()),
    numbers: () => kind === 'number',
    show() { unitRow.hidden = factorRow.hidden = kind !== 'number'; },
    source: () => ({ kind, opcua: { ...nodeOf(m, kind), node: m.node.trim() } }),
    reading: 'Reading…',
  };
}

/** The part of the form for a value of an SNMP device: see PARTS. */
function snmpPart({ p, m, named, input, number, show, unitRow }) {
  let kind = kindOf(p);
  const seg = holdsSeg(kind, (v) => { kind = v; show(); }, [], SNMP_HOLDS);
  const factorRow = number('Factor', 'factor');
  return {
    holds: row('Holds', seg),
    part: sect('Value',
      input('OID', 'oid', { maxlength: String(SNMP.oid + 1), placeholder: '1.3.6.1.2.1.1.3.0' }),
      factorRow, number('Every', 'every', { unit: 's' }), toggle('Rules may write it', m.writable, (v) => { m.writable = v; })),
    problems: () => snmpProblems(m, named()),
    numbers: () => kind === 'number',
    show() { unitRow.hidden = factorRow.hidden = kind !== 'number'; },
    source: () => ({ kind, snmp: snmpOf(m, kind) }),
    asked: () => ({ oid: snmpOf(m, kind).oid }),
    reading: 'Reading…',
  };
}

/**
 * By kind of connector: what a new point is read from, and the part of the form for it: { part, holds?, below? } its rows, problems()
 * what is wrong, numbers() whether the value is a number, show() shows and hides (not drawn anew: what is pressed keeps the focus),
 * source() what is sent of it, asked?() what "Read now" sends where that differs, reading what "Read now" says meanwhile, message?(text) shows what came, ready?() once it is on the
 * page, answers how to end it.
 */
const PARTS = { modbus: { fresh: REGISTER, form: registerPart }, mqtt: { fresh: TOPIC, form: topicPart }, opcUa: { fresh: NODE, form: nodePart }, snmp: { fresh: SNMP_VALUE, form: snmpPart } };

/** The dialog of a new point of `connector` (its id), or of `p` to change. */
export async function editConnectorPoint(connector, p = null) {
  if (!xpointsList()) await loadPoints(); // the object types come with the points
  const by = comesBy(p) || xconnectorsList()?.find((c) => String(c.id) === String(connector))?.kind;
  if (!PARTS[by]) return;
  const m = { ...PARTS[by].fresh, ...p?.[blockOf(by)] };
  let name = p?.name || '';
  let unit = p?.unit || '';
  const fields = {}; // by what the checks name
  const check = (key) => its.problems().find((x) => x.field === key)?.said || '';
  /** A field of the source; `read` makes of its text what is kept. */
  const input = (label, key, more = {}, read = (text) => text) => {
    const el = field(label, String(m[key]), (text) => { m[key] = read(text); el.error = ''; }, more);
    el.addEventListener('change', () => { el.error = check(key); });
    fields[key] = el;
    return row(label, el);
  };
  const number = (label, key, more = {}) => input(label, key, { type: 'number', ...more }, (text) => (text === '' ? NaN : Number(text)));
  /** Whether nothing is wrong with the source; what is, is said below its field. */
  const fine = () => {
    for (const [key, el] of Object.entries(fields)) el.error = check(key);
    return !its.problems().length;
  };
  const unitRow = row('Unit of the value', field('Unit of the value', unit, (v) => { unit = v; }, { maxlength: '16', placeholder: 'kWh' }));
  const nameRow = row('Name', field('Name', name, (v) => { name = v; }, { maxlength: '60' }));
  const its = PARTS[by].form({ p, m, named: () => name.trim(), connector, input, number, fields, check, unitRow, show: () => its.show() });
  const body = h('div', { class: 'xr-register' }, sect(null, nameRow, its.holds, unitRow), its.part, its.below);
  its.show();

  // ---------- "Read now"

  const got = h('span', { class: 'xr-got', role: 'status' });
  let asked = 0; // an answer about a source that was changed since, or after the dialog closed, writes nothing
  const say = (text, bad = false) => {
    got.textContent = got.dataset.tip = text;
    got.classList.toggle('bad', bad);
  };
  const forget = () => { asked += 1; say(''); };
  body.addEventListener('input', forget);
  body.addEventListener('change', forget);
  const read = h('button', { class: 'pill small', type: 'button' }, 'Read now');
  read.addEventListener('click', async () => {
    forget();
    if (!fine()) return;
    const mine = asked;
    read.disabled = true;
    its.message?.();
    say(its.reading);
    try {
      const r = await post(`connectors/${connector}/points/read`, (its.asked || its.source)());
      if (mine !== asked) return;
      say(r.ok ? `Read: ${r.said}` : r.said, !r.ok);
      its.message?.(r.message);
    } catch (e) {
      if (mine === asked) say(e.message, true);
    } finally {
      read.disabled = false;
    }
  });

  let unready;
  const done = await formDialog({
    title: p ? `Data point “${p.name}”` : 'New data point',
    body: [body],
    ready: ({ save }) => {
      save.parentElement.prepend(h('span', { class: 'xr-runbar at-start' }, read, got));
      unready = its.ready?.();
    },
    primary: { label: p ? 'Save' : 'Create', run: async () => {
      const n = name.trim();
      if (!n) throw new Error('A name is needed.');
      if (!fine()) return false;
      const sent = { name: n, unit: its.numbers() ? unit.trim() : '', ...its.source() };
      if (p) await put(`connectors/${connector}/points/${p.id}`, { ...sent, modified: p.modified });
      else await post(`connectors/${connector}/points`, sent);
      await loadPoints();
    } },
  });
  asked += 1;
  unready?.();
  if (done && !p) toast(`Created data point “${name.trim()}”`);
}
