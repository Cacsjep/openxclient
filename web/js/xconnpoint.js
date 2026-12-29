// XRules: the dialog of a data point of a connector: its name, the unit of its value and where the value comes from, a
// register of a Modbus device or a topic of an MQTT broker, which "Read now" tries before anything is kept. Its checks are
// in xcheck.js, the service judges.
import { h, toast } from './util.js';
import { post, put } from './api.js';
import { formDialog } from './ui.js';
import { loadPoints, xconnectorsList } from './xstore.js';
import { row, sect, field, choice, toggle, QOS } from './xnode.js';
import { REGISTER, registerProblems, TOPIC, topicProblems } from './xcheck.js';
import { kindOf, KIND_WORDS } from './xpoints.js';
import { onBits } from './xwords.js';

const TABLES = [['coil', 'Coil'], ['input', 'Discrete input'], ['holding', 'Holding register'], ['inputRegister', 'Input register']];
const TYPES = ['uint16', 'int16', 'uint32', 'int32', 'float32'].map((t) => [t, t]);
const ORDERS = [['high', 'High word first'], ['low', 'Low word first']];
/** The tables a rule can write. */
const WRITTEN = ['coil', 'holding'];

/** The dialog of a new point of `connector` (its id), or of `p` to change. */
export async function editConnectorPoint(connector, p = null) {
  const heard = p ? !!p.mqtt : xconnectorsList()?.find((c) => String(c.id) === String(connector))?.kind === 'mqtt';
  const m = heard ? { ...TOPIC, ...p?.mqtt } : { ...REGISTER, ...p?.modbus };
  let name = p?.name || '';
  let unit = p?.unit || '';
  let kind = kindOf(p); // chosen for a topic; a register's follows from its table
  const fields = {}; // by what the checks name
  const problems = () => (heard ? topicProblems(m, name.trim()) : registerProblems(m));
  const check = (key) => problems().find((x) => x.field === key)?.said || '';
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
    return !problems().length;
  };
  const numbers = () => (heard ? kind === 'number' : !onBits(m.table));
  const unitRow = row('Unit of the value', field('Unit of the value', unit, (v) => { unit = v; }, { maxlength: '16', placeholder: 'kWh' }));

  // ---------- the message that came, to write the path from

  const came = h('pre', { class: 'xr-snip xr-came', hidden: true, tabindex: '0', 'aria-label': 'The message that came' });
  const showMessage = (text = '') => {
    came.textContent = text;
    came.hidden = !text;
  };

  // ---------- where the value comes from: its part of the form, shown as `show` says, and what is sent of it

  let show;
  let source;
  let part;
  const nameRow = row('Name', field('Name', name, (v) => { name = v; }, { maxlength: '60' }));
  let holds = null; // the kind of a point never changes
  if (heard) {
    const seg = p ? null : h('ak-seg', { label: 'Holds', value: kind }, Object.entries(KIND_WORDS).map(([v, words]) => h('option', { value: v }, words)));
    seg?.addEventListener('change', (e) => { kind = String(e.detail ?? seg.value); show(); });
    holds = seg && row('Holds', seg);
    const topicRow = input('Topic', 'topic', { maxlength: '300', placeholder: 'site/sensor/temperature' });
    fields.topic.addEventListener('input', () => showMessage()); // that was of another topic
    part = sect('Topic', topicRow,
      input('JSON path', 'path', { maxlength: '200', placeholder: 'battery', hint: 'Empty: the whole message.' }),
      choice('QoS', QOS, String(m.qos), (v) => { m.qos = Number(v); }),
      number('Old after', 'stale', { min: '0', unit: 'min', hint: '0: never' }));
    show = () => { unitRow.hidden = !numbers(); };
    source = () => ({ mqtt: { topic: m.topic.trim(), qos: m.qos, path: m.path.trim(), stale: m.stale } });
  } else {
    // A point that is there keeps to bits or to registers, as its kind does.
    const tableRow = choice('Table', TABLES.filter(([t]) => !p || onBits(t) === onBits(p.modbus.table)), m.table, (v) => { m.table = v; show(); });
    const typeRow = choice('Type', TYPES, m.type, (v) => { m.type = v; show(); });
    const orderRow = choice('Word order', ORDERS, m.order, (v) => { m.order = v; });
    const unitNumber = number('Unit', 'unit');
    const addressRow = number('Address', 'address');
    const factorRow = number('Factor', 'factor');
    const writableRow = toggle('Rules may write it', m.writable, (v) => { m.writable = v; });
    part = sect('Register', unitNumber, tableRow, addressRow,
      h('p', { class: 'xr-note sec' }, 'The address as it is sent: the first is 0. Many manuals count from 1, or write 40001 for holding register 0.'),
      typeRow, orderRow, factorRow, number('Every', 'every', { unit: 's' }), writableRow);
    // Shown and hidden, not drawn anew: what is pressed keeps the focus.
    show = () => {
      const bits = onBits(m.table);
      unitRow.hidden = typeRow.hidden = factorRow.hidden = bits;
      orderRow.hidden = bits || !['uint32', 'int32', 'float32'].includes(m.type);
      writableRow.hidden = !WRITTEN.includes(m.table);
    };
    // What a table has no use for is as in a new one.
    source = () => ({ modbus: { ...m, ...(onBits(m.table) ? { type: REGISTER.type, order: REGISTER.order, factor: REGISTER.factor } : {}), writable: m.writable && WRITTEN.includes(m.table) } });
  }
  const body = h('div', { class: 'xr-register' }, sect(null, nameRow, holds, unitRow), part, heard ? came : null);
  show();

  // ---------- "Read now"

  const got = h('span', { class: 'xr-got', role: 'status' });
  let asked = 0; // an answer about a source that was changed since, or after the dialog closed, writes nothing
  const say = (text, bad = false) => {
    got.textContent = got.title = text;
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
    if (heard) showMessage();
    say(heard ? 'Waiting for a message…' : 'Reading…');
    try {
      const r = await post(`connectors/${connector}/points/read`, { ...(heard ? { kind } : {}), ...source() });
      if (mine !== asked) return;
      say(r.ok ? `Read: ${r.said}` : r.said, !r.ok);
      if (heard) showMessage(r.message);
    } catch (e) {
      if (mine === asked) say(e.message, true);
    } finally {
      read.disabled = false;
    }
  });

  const done = await formDialog({
    title: p ? `Data point “${p.name}”` : 'New data point',
    body: [body],
    ready: ({ save }) => save.parentElement.prepend(h('span', { class: 'xr-runbar at-start' }, read, got)),
    primary: { label: p ? 'Save' : 'Create', run: async () => {
      const n = name.trim();
      if (!n) throw new Error('A name is needed.');
      if (!fine()) return false;
      const sent = { name: n, ...(heard ? { kind } : {}), unit: numbers() ? unit.trim() : '', ...source() };
      if (p) await put(`connectors/${connector}/points/${p.id}`, { ...sent, modified: p.modified });
      else await post(`connectors/${connector}/points`, sent);
      await loadPoints();
    } },
  });
  asked += 1;
  if (done && !p) toast(`Created data point “${name.trim()}”`);
}
