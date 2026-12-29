// XRules, the connectors: connections to devices and brokers, set up once, which the nodes of rules choose. A table with what the
// service last saw of each, and what is done to one from the table and the tree (xstore.js has the list).
import { h, fill, when, toast, matches, findToggle, kept, keep, byNameOf, plural } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt, said, unfilled } from './ui.js';
import { loadConnectors, loadPoints, xpointsList, whenXPointsChange, xconnectorsList, xconnectorsError, whenXConnectorsChange, NAME_AT_MOST } from './xstore.js';
import { go } from './nav.js';
import { onOff } from './xpoints.js';
import { connectorProblems } from './xcheck.js';
import { connectorFields, retype, RETYPE } from './xsecret.js';

export const CONNECTOR_GONE = 'This connector is gone.';
const SORT = 'oxc.sort.xrules.connectors';
const AGAIN_MS = 5000; // the state is what the rules last saw
export const KINDS = { modbus: 'Modbus TCP', mqtt: 'MQTT' };
const MQTT_PORTS = { false: 1883, true: 8883 }; // the usual ones, by whether it is encrypted
/** `host:port`, an IPv6 address in brackets. */
export const addressOf = (c) => `${String(c.host).includes(':') && !String(c.host).startsWith('[') ? `[${c.host}]` : c.host}:${c.port}`;

/** The data points of a connector among `points`: its values, then "Connected" and "Last error". */
export function pointsOf(id, points = xpointsList() || []) {
  const own = points.filter((p) => String(p.source?.connector).toLowerCase() === String(id).toLowerCase());
  const value = (p) => !!(p.modbus || p.mqtt);
  return [...own.filter(value), ...own.filter((p) => !value(p))];
}

/** { icon, word, tone, tip } of the state: off, not used yet, or what the last exchange with the device said. */
export function stateOf(c) {
  if (!c.enabled) return { icon: 'minuscircle', word: 'Off', tone: 'off' };
  // A device nothing is read from is not used: said with what is missing.
  if (!c.state) return { icon: 'clock', word: c.kind === 'modbus' && xpointsList() && !pointsOf(c.id).some((p) => p.modbus) ? 'No data points yet' : 'Not used yet', tone: 'off' };
  const tip = c.state.time ? `since ${when(c.state.time, 'stamp')}` : null;
  return c.state.ok ? { icon: 'done', word: 'Connected', tone: 'on', tip } : { icon: 'error', word: c.state.said, tone: 'bad', tip };
}

/**
 * The dialog of a new connector (`c` null) or of one to change; answers the connector as stored, or null. A new one is
 * of `kind` where a node asks for one, else the kind is chosen here. One that was just made is tried at once.
 */
export async function editConnector(c, kind) {
  let of = c?.kind || kind || 'modbus';
  const text = (label, value, more = {}) => h('ak-field', { label, value: value || '', ...more });
  const toggle = (label, on) => h('ak-switch', { checked: on ? true : null }, label);
  const name = text('Name', c?.name, { maxlength: String(NAME_AT_MOST) });
  const host = text('Host', c?.host, { maxlength: '253' });
  const modbusPort = text('Port', String((c?.kind === 'modbus' && c.port) || 502), { type: 'number' });
  const tls = toggle('Encryption (TLS)', c?.tls);
  const mqttPort = text('Port', String((c?.kind === 'mqtt' && c.port) || MQTT_PORTS[!!c?.tls]), { type: 'number' });
  const anyCertificate = toggle('Allow untrusted certificate', c?.anyCertificate);
  const trusting = h('p', { class: 'sec' }, 'Self-signed, expired and wrong certificates are accepted: whoever is on the way can read and change the messages and the password.');
  const user = text('User', c?.user, { maxlength: '100' });
  const password = unfilled(text('Password', '', { type: 'password', maxlength: '500', placeholder: c?.secret?.set ? 'Set. Type a new one to replace it.' : '' }));
  const statusTopic = text('Status topic', c?.statusTopic, { maxlength: '300', hint: 'Optional. “online” is kept there while connected, “offline” when not.' });

  const port = () => (of === 'mqtt' ? mqttPort : modbusPort);
  /** The fields of the kind as they are typed. */
  const typed = () => {
    const signedIn = !!String(user.value || '').trim();
    return connectorFields({
      kind: of, host: String(host.value || '').trim(), port: port().value === '' ? NaN : Number(port().value),
      tls: !!tls.checked, anyCertificate: !!anyCertificate.checked, user: String(user.value || '').trim(),
      secret: !signedIn ? {} : password.value ? { value: String(password.value) } : c?.secret,
      statusTopic: String(statusTopic.value || '').trim(),
    });
  };
  const check = () => { const now = typed(); return connectorProblems(now.host, now.port, now.statusTopic); };
  const marked = () => ({ host, port: port(), ...(of === 'mqtt' ? { statusTopic } : {}) });
  const mark = (key) => { marked()[key].error = check().find((p) => p.field === key)?.said || ''; };
  for (const [key, el] of [['host', host], ['port', modbusPort], ['port', mqttPort], ['statusTopic', statusTopic]]) {
    el.addEventListener('input', () => { el.error = ''; });
    el.addEventListener('change', () => mark(key));
  }
  /** A stored password is for the broker it was typed for. */
  const markPassword = () => { password.error = of === 'mqtt' && retype(c, typed()) ? RETYPE : ''; };
  for (const el of [host, mqttPort, user, anyCertificate]) el.addEventListener('change', markPassword);
  password.addEventListener('input', () => { password.error = ''; });

  const rest = h('div', { class: 'xr-rest' });
  // Shown and hidden, not drawn anew: the switch that is pressed keeps the focus.
  const unchecked = h('div', {}, anyCertificate, trusting);
  const showTrust = () => { unchecked.hidden = !tls.checked; trusting.hidden = !anyCertificate.checked; };
  const draw = () => {
    host.setAttribute('placeholder', of === 'mqtt' ? '192.0.2.20' : '192.0.2.10');
    fill(rest, of === 'mqtt' ? [tls, mqttPort, unchecked, user, password, statusTopic] : modbusPort);
    showTrust();
  };
  tls.addEventListener('change', () => {
    // The port follows while it is still the usual one of the other.
    if (mqttPort.value === String(MQTT_PORTS[!tls.checked])) mqttPort.value = String(MQTT_PORTS[!!tls.checked]);
    mqttPort.error = '';
    showTrust();
    markPassword();
  });
  anyCertificate.addEventListener('change', showTrust);
  const chooser = c || kind ? null : h('ak-select', { label: 'Kind', value: of }, Object.entries(KINDS).map(([v, words]) => h('option', { value: v }, words)));
  chooser?.addEventListener('change', (e) => { if (e.target !== chooser) return; of = String(e.detail ?? chooser.value); draw(); });
  draw();

  let stored = null;
  const done = await formDialog({ title: c ? `Connector “${c.name}”` : 'New connector', body: [chooser, name, host, rest], primary: { label: c ? 'Save' : 'Create', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    if (check().length) { Object.keys(marked()).forEach(mark); return false; }
    stored = c ? await put(`connectors/${c.id}`, { name: n, enabled: c.enabled, kind: c.kind, ...typed(), modified: c.modified })
      : await post('connectors', { name: n, kind: of, ...typed() });
    await reload();
  } } });
  password.value = ''; // the field of a kind that is not shown is not in the dialog, which empties its own
  if (!done) return null;
  if (!c) {
    toast(`Created connector “${stored.name}”`);
    testConnector(stored);
  }
  return stored;
}

/** After a write: a connector's data points are called and valued by it. */
const reload = () => Promise.all([loadConnectors(), loadPoints()]);

export const testing = new Set(); // ids of those being tried

/** Tries the stored connector: the service connects to the device and closes, and nothing more. */
export async function testConnector(c) {
  if (testing.has(c.id)) return;
  testing.add(c.id);
  try {
    const r = await post(`connectors/${c.id}/test`);
    toast(`${c.name}: ${r.said}`, { kind: r.ok ? '' : 'bad' });
  } catch (e) {
    toast(`${c.name}: ${e.message}`, { kind: 'bad' });
  } finally {
    testing.delete(c.id);
  }
}

export async function removeConnector(c) {
  let shown = []; // the dashboards and maps that showed its points, as the service says after it is deleted
  const ok = await confirmDialog('Nothing is changed there.', { title: `Delete connector “${c.name}”?`, ok: 'Delete', danger: true, run: async () => { shown = (await del(`connectors/${c.id}`))?.shown || []; await reload(); } });
  if (ok) toast(`Deleted connector “${c.name}”${shown.length ? `. Its data points were shown on: ${shown.join(', ')}.` : ''}`);
}

/** Switches a connector on or off; after a refusal the list is as before and the reason is said. */
export async function switchConnector(c, on) {
  try { await put(`connectors/${c.id}`, { name: c.name, enabled: on, kind: c.kind, ...connectorFields(c), modified: c.modified }); } catch (e) { toast(e.message, { kind: 'bad' }); }
  await reload();
}

/** The menu of a connector, in the table and in the tree. Each entry acts on the connector as it is then: the list may be old. */
export function connectorActions({ id }) {
  const on = (run) => async () => {
    await loadConnectors();
    const now = xconnectorsList()?.find((c) => c.id === id);
    if (now) await run(now);
    else toast(xconnectorsError() || CONNECTOR_GONE, { kind: 'bad' });
  };
  return [
    { label: 'Test', icon: 'play', run: on(testConnector) },
    { label: 'Edit…', icon: 'edit', run: on(editConnector) },
    { label: 'Delete…', icon: 'trash', danger: true, run: on(removeConnector) },
  ];
}

/** `told()` hears every change of the list. */
export function connectorsView({ told }) {
  let term = '';
  let field = null; // the search field of the page actions
  let watching = false;
  let timer = 0;
  const all = () => xconnectorsList() || [];

  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Connectors', sort: kept(SORT) || 'name' });
  table.columns = [
    { key: 'name', label: 'Name', width: '22%', sort: true, render: ({ c }) => h('button', { class: 'link', type: 'button', title: c.name, onclick: () => go(`xrules/connectors/${c.id}`) }, c.name) },
    { key: 'kind', label: 'Kind', sort: true },
    { key: 'address', label: 'Address', sort: true },
    { key: 'state', label: 'State', sort: true, render: ({ c }) => {
      const s = stateOf(c);
      const el = said(s.icon, s.word, s.tone);
      if (s.tip) el.title = s.tip;
      return el;
    } },
    { key: 'used', label: 'Used by', sort: true, render: ({ c }) => (c.rules?.length ? h('span', { title: c.rules.join('\n') }, plural(c.rules.length, 'rule')) : '–') },
    { key: 'on', label: 'On', sort: true, render: ({ c }) => {
      const s = onOff(c.enabled, { 'aria-label': `${c.name} on` });
      // After a refusal the list is as before and says nothing: the switch goes back.
      s.addEventListener('change', async () => { await switchConnector(c, !!s.checked); paint(); });
      return s;
    } },
    { key: 'id', label: '', align: 'end', render: ({ c }) => h('span', { class: 'xr-acts', dataset: { id: c.id } },
      h('button', { class: 'pill tiny', type: 'button', disabled: testing.has(c.id), onclick: async (e) => { e.currentTarget.disabled = true; await testConnector(c); paint(); } }, 'Test'),
      h('button', { class: 'pill tiny', type: 'button', onclick: () => editConnector(c) }, 'Edit…'),
      h('button', { class: 'pill tiny', type: 'button', onclick: () => removeConnector(c) }, 'Delete…')) },
  ];
  table.addEventListener('sort', () => keep(SORT, table.getAttribute('sort') || ''));

  const body = h('div', {});
  const el = h('div', { class: 'xr-points xr-connectors' }, body);
  body.addEventListener('contextmenu', (e) => {
    const id = e.target.closest('tbody tr')?.querySelector('[data-id]')?.dataset.id;
    const c = all().find((x) => x.id === id);
    if (!c) return;
    e.preventDefault();
    menuAt(e.clientX, e.clientY, connectorActions(c), c.name);
  });

  function paint() {
    if (!xconnectorsList()) return fill(body, xconnectorsError() ? h('ak-empty', { heading: xconnectorsError() }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    if (!all().length) {
      return fill(body, h('ak-empty', { heading: 'No connectors yet', text: 'A connector is a connection to a device or a broker that rules use.' },
        h('button', { class: 'pill small', type: 'button', onclick: () => editConnector(null) }, 'New connector')));
    }
    const rows = [...all()].sort(byNameOf).filter((c) => matches(c.name, term))
      .map((c) => ({ c, id: c.id, name: c.name, kind: KINDS[c.kind] || c.kind, address: addressOf(c), state: stateOf(c).word, used: c.rules?.length || 0, on: c.enabled ? 1 : 0 }));
    if (body.firstChild !== table) fill(body, table);
    table.rows = rows;
  }

  /** While the table is shown it is read again, and not while nobody can see the page. */
  async function again() {
    timer = 0;
    if (document.visibilityState === 'visible') await loadConnectors();
    if (watching && !timer) timer = setTimeout(again, AGAIN_MS);
  }

  const unlisten = whenXConnectorsChange(() => {
    told();
    paint();
  });
  const unheard = whenXPointsChange(paint); // the state says whether there is anything to read

  paint();
  return {
    el,
    load: loadConnectors,
    shown(on) {
      if (on === watching) return;
      watching = on;
      clearTimeout(timer);
      timer = on ? setTimeout(again, AGAIN_MS) : 0;
    },
    /** The search for the page actions, empty each time it is put there. */
    finder() {
      term = '';
      paint(); // else the table stays filtered under an empty box
      field = h('ak-field', { type: 'search', placeholder: 'Search connectors…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
      return findToggle(field, 'Search connectors');
    },
    stop() {
      watching = false;
      clearTimeout(timer);
      unlisten();
      unheard();
    },
  };
}
