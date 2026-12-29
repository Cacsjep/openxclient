// XRules: the dialog of a data point of a Modbus connector: its name, the unit of its value and the register it is read
// from, which "Read now" tries before anything is kept. Its checks are in xcheck.js, the service judges.
import { h, toast } from './util.js';
import { post, put } from './api.js';
import { formDialog } from './ui.js';
import { loadPoints } from './xstore.js';
import { row, sect, field, choice, toggle } from './xnode.js';
import { REGISTER, registerProblems } from './xcheck.js';
import { onBits } from './xwords.js';

const TABLES = [['coil', 'Coil'], ['input', 'Discrete input'], ['holding', 'Holding register'], ['inputRegister', 'Input register']];
const TYPES = ['uint16', 'int16', 'uint32', 'int32', 'float32'].map((t) => [t, t]);
const ORDERS = [['high', 'High word first'], ['low', 'Low word first']];
/** The tables a rule can write. */
const WRITTEN = ['coil', 'holding'];

/** The dialog of a new point of `connector` (its id), or of `p` to change. */
export async function editRegister(connector, p = null) {
  const m = { ...REGISTER, ...p?.modbus };
  let name = p?.name || '';
  let unit = p?.unit || '';
  const fields = {}; // by what `registerProblems` names
  const check = (key) => registerProblems(m).find((x) => x.field === key)?.said || '';
  const number = (label, key, more = {}) => {
    const el = field(label, String(m[key]), (text) => { m[key] = text === '' ? NaN : Number(text); el.error = ''; }, { type: 'number', ...more });
    el.addEventListener('change', () => { el.error = check(key); });
    fields[key] = el;
    return row(label, el);
  };
  /** Whether nothing is wrong with the register; what is, is said below its field. */
  const fine = () => {
    for (const [key, el] of Object.entries(fields)) el.error = check(key);
    return !registerProblems(m).length;
  };
  /** The register as the service takes it: what a table has no use for is as in a new one. */
  const register = () => ({ ...m, ...(onBits(m.table) ? { type: REGISTER.type, order: REGISTER.order, factor: REGISTER.factor } : {}), writable: m.writable && WRITTEN.includes(m.table) });

  const unitRow = row('Unit of the value', field('Unit of the value', unit, (v) => { unit = v; }, { maxlength: '16', placeholder: 'kWh' }));
  // The kind of a point never changes, so one that is there keeps to bits or to registers.
  const tableRow = choice('Table', TABLES.filter(([t]) => !p || onBits(t) === onBits(p.modbus.table)), m.table, (v) => { m.table = v; show(); });
  const typeRow = choice('Type', TYPES, m.type, (v) => { m.type = v; show(); });
  const orderRow = choice('Word order', ORDERS, m.order, (v) => { m.order = v; });
  const factorRow = number('Factor', 'factor');
  const writableRow = toggle('Rules may write it', m.writable, (v) => { m.writable = v; });
  // Shown and hidden, not drawn anew: what is pressed keeps the focus.
  function show() {
    const bits = onBits(m.table);
    unitRow.hidden = typeRow.hidden = factorRow.hidden = bits;
    orderRow.hidden = bits || !['uint32', 'int32', 'float32'].includes(m.type);
    writableRow.hidden = !WRITTEN.includes(m.table);
  }
  const body = h('div', { class: 'xr-register' },
    sect(null, row('Name', field('Name', name, (v) => { name = v; }, { maxlength: '60' })), unitRow),
    sect('Register', number('Unit', 'unit'), tableRow, number('Address', 'address'),
      h('p', { class: 'xr-note sec' }, 'The address as it is sent: the first is 0. Many manuals count from 1, or write 40001 for holding register 0.'),
      typeRow, orderRow, factorRow, number('Every', 'every', { unit: 's' }), writableRow));
  show();

  // ---------- "Read now"

  const got = h('span', { class: 'xr-got', role: 'status' });
  let asked = 0; // an answer about a register that was changed since writes nothing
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
    say('Reading…');
    try {
      const r = await post(`connectors/${connector}/points/read`, { modbus: register() });
      if (mine === asked) say(r.ok ? `Read: ${r.said}` : r.said, !r.ok);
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
      const sent = { name: n, unit: onBits(m.table) ? '' : unit.trim(), modbus: register() };
      if (p) await put(`connectors/${connector}/points/${p.id}`, { ...sent, modified: p.modified });
      else await post(`connectors/${connector}/points`, sent);
      await loadPoints();
    } },
  });
  if (done && !p) toast(`Created data point “${name.trim()}”`);
}
