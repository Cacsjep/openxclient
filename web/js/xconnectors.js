// XRules, the connectors: connections to devices, brokers and servers, set up once, which the nodes of rules choose. A table with what the
// service last saw of each, and what is done to one from the table and the tree (xstore.js has the list).
import { h, fill, icon, when, toast, matches, findToggle, kept, keep, byNameOf, plural } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt, said, unfilled } from './ui.js';
import { loadConnectors, loadPoints, xpointsList, xconnectorsList, xconnectorsError, connectorsStale, whenXConnectorsChange, NAME_AT_MOST } from './xstore.js';
import { go } from './nav.js';
import { onOff } from './xpoints.js';
import { editConnectorPoint } from './xconnpoint.js';
import { connectorProblems, opcProblems, addressOk, snmpConnectorProblems, SNMP } from './xcheck.js';
import { connectorFields, retype, RETYPE, RETYPE_COMMUNITY } from './xsecret.js';
import { isValue } from './xrows.js';
import { row, sect } from './xnode.js';

export const CONNECTOR_GONE = 'This connector is gone.';
const SORT = 'oxc.sort.xrules.connectors';
export const KINDS = { modbus: 'Modbus TCP', mqtt: 'MQTT', opcUa: 'OPC UA', snmp: 'SNMP', email: 'Email' };
const MQTT_PORTS = { false: 1883, true: 8883 }; // the usual ones, by whether it is encrypted
const MAIL_PORTS = { starttls: 587, tls: 465, none: 25 }; // and those of a mail server, by its encryption
/** The address of an OPC UA server; else `host:port`, an IPv6 address in brackets. */
export const addressOf = (c) => c.address || `${String(c.host).includes(':') && !String(c.host).startsWith('[') ? `[${c.host}]` : c.host}:${c.port}`;

/** The data points of a connector among `points`: its values, then "Connected" and "Last error". */
export function pointsOf(id, points = xpointsList() || []) {
  const own = points.filter((p) => String(p.source?.connector).toLowerCase() === String(id).toLowerCase());
  return [...own.filter(isValue), ...own.filter((p) => !isValue(p))];
}

/** { icon, word, tone, tip, short? } of the state: off, not tried yet, or what the last exchange with the device said; `short` stands for that sentence in the table. */
export function stateOf(c) {
  if (!c.enabled) return { icon: 'minuscircle', word: 'Off', tone: 'off' };
  const stale = connectorsStale();
  // Until the first result; a mail server is not spoken to until an email or a test.
  if (!c.state) return { icon: 'clock', word: c.kind === 'email' ? 'Not used yet' : 'Connecting', tone: 'off' };
  const tip = stale || (c.state.time ? `since ${when(c.state.time, 'stamp')}` : null);
  // The service says whether the last exchange worked and why not, nothing shorter.
  const is = c.state.ok ? { icon: 'done', word: 'Connected', tone: 'on', tip } : { icon: 'error', word: c.state.said, short: c.kind === 'email' ? 'Failed' : 'Not connected', tone: 'bad', tip };
  return stale ? { ...is, tone: 'off' } : is;
}

/**
 * The dialog of a new connector (`c` null) or of one to change; answers the connector as stored, or null. A new one is
 * of `kind` where a node asks for one, else the kind is chosen here. One that was just made is tried at once.
 */
export async function editConnector(c, kind) {
  let of = c?.kind || kind || 'modbus';
  const text = (label, value, more = {}) => h('ak-field', { label, value: value || '', ...more });
  const toggle = (label, on) => h('ak-switch', { checked: on ? true : null, label });
  const enabled = c ? toggle('Enabled', c.enabled) : null; // a new one is on
  const name = text('Name', c?.name, { maxlength: String(NAME_AT_MOST) });
  const host = text('Host', c?.host, { maxlength: '253' });
  const modbusPort = text('Port', String((c?.kind === 'modbus' && c.port) || 502), { type: 'number' });
  const tls = toggle('Encryption (TLS)', c?.tls);
  const mqttPort = text('Port', String((c?.kind === 'mqtt' && c.port) || MQTT_PORTS[!!c?.tls]), { type: 'number' });
  const mailed = c?.kind === 'email' ? c.security : 'starttls';
  const security = h('ak-select', { label: 'Encryption', value: mailed }, h('option', { value: 'starttls' }, 'STARTTLS'), h('option', { value: 'tls' }, 'TLS'), h('option', { value: 'none' }, 'None'));
  const mailPort = text('Port', String((c?.kind === 'email' && c.port) || MAIL_PORTS[mailed]), { type: 'number' });
  const address = text('Address', c?.address, { maxlength: '300', placeholder: 'opc.tcp://host:4840' });
  const policy = h('ak-select', { label: 'Security', value: (c?.kind === 'opcUa' && c.security) || 'signEncrypt' }, h('option', { value: 'none' }, 'None'), h('option', { value: 'sign' }, 'Sign'), h('option', { value: 'signEncrypt' }, 'Sign and encrypt'));
  const from = text('Sender', c?.from, { maxlength: '254', placeholder: 'openxclient@vms.example' });
  const fromName = text('Sender name', c?.fromName, { maxlength: '100' });
  const perHour = text('Emails per hour at most', String(c?.perHour ?? 60), { type: 'number' });
  const anyCertificate = toggle('Allow untrusted certificate', c?.anyCertificate);
  const trusting = h('p', { class: 'xr-note sec' });
  const user = text('User', c?.user, { maxlength: '100' });
  const password = unfilled(text('Password', '', { type: 'password', maxlength: '500', placeholder: c?.secret?.set ? 'Set. Type a new one to replace it.' : '' }));
  const statusTopic = text('Status topic', c?.statusTopic, { maxlength: '300', hint: 'Optional. “online” is kept there while connected, “offline” when not.' });
  const snmpPort = text('Port', String((c?.kind === 'snmp' && c.port) || 161), { type: 'number' });
  const version = h('ak-select', { label: 'Version', value: (c?.kind === 'snmp' && c.version) || '2c' }, h('option', { value: '2c' }, '2c'), h('option', { value: '1' }, '1'));
  const community = unfilled(text('Community', '', { type: 'password', maxlength: String(SNMP.community), placeholder: c?.secret?.set ? 'Set. Type a new one to replace it.' : '' }));
  const trapPort = text('Take traps at port', String((c?.kind === 'snmp' && c.trapPort) || ''), { type: 'number', placeholder: '162' });

  const trustRow = row('Allow untrusted certificate', anyCertificate);
  const signRows = [row('User', user), row('Password', password)];
  const hostRow = row('Host', host);
  const secured = () => String(security.value || 'starttls');
  /** What the kinds differ in: the field of the port, the sections below the name, the fields of them with a check (and the check, where the server is not a host and a port), an example of a host (and what the field is called, where not "Host"), the field of the password or community where there is one; of one that can be encrypted whether it is, what says how where that is a choice, and what is on the way. */
  const KIND_PARTS = {
    modbus: { port: modbusPort, rest: [['Device', hostRow, row('Port', modbusPort)]], example: '192.0.2.10' },
    mqtt: { port: mqttPort, rest: [['Broker', hostRow, row('Encryption (TLS)', tls), row('Port', mqttPort), trustRow, trusting], ['Sign-in', signRows], ['Messages', row('Status topic', statusTopic)]], checked: { statusTopic }, secret: password, example: '192.0.2.20', encrypted: () => !!tls.checked, sent: 'messages' },
    opcUa: { rest: [['Server', row('Address', address), row('Security', policy), trustRow, trusting], ['Sign-in', signRows]], checked: { address }, check: (now) => opcProblems(now.address), secret: password, select: policy, encrypted: () => String(policy.value) !== 'none' || !!String(user.value || '').trim(), sent: 'values' },
    snmp: { port: snmpPort, rest: [['Device', hostRow, row('Port', snmpPort), row('Version', version), row('Community', community), row('Take traps at port', trapPort), h('p', { class: 'xr-note sec' }, 'SNMP versions 1 and 2c have no real sign-in and no encryption: whoever is on the way can read the community and the values.')]], checked: { community, trapPort }, check: (now) => [...connectorProblems(now.host, now.port), ...snmpConnectorProblems(now)], secret: community, example: '192.0.2.10' },
    email: { port: mailPort, rest: [['Server', hostRow, row('Encryption', security), row('Port', mailPort), trustRow, trusting], ['Sign-in', signRows], ['Email', row('Sender', from), row('Sender name', fromName), row('Emails per hour at most', perHour)]], checked: { from, fromName, perHour }, secret: password, hostLabel: 'SMTP server', example: 'smtp.vms.example', encrypted: () => secured() !== 'none', sent: 'emails' },
  };
  const port = () => KIND_PARTS[of].port;
  /** The fields of the kind as they are typed. */
  const typed = () => {
    const signedIn = !!String(user.value || '').trim();
    const at = port()?.value;
    return connectorFields({
      kind: of, host: String(host.value || '').trim(), port: at === '' ? NaN : Number(at), address: String(address.value || '').trim(),
      tls: !!tls.checked, security: String((KIND_PARTS[of].select || security).value || 'starttls'), anyCertificate: !!anyCertificate.checked, user: String(user.value || '').trim(),
      // A community is no part of a sign-in with a user.
      secret: of === 'snmp' ? (community.value ? { value: String(community.value) } : c?.secret) : !signedIn ? {} : password.value ? { value: String(password.value) } : c?.secret,
      statusTopic: String(statusTopic.value || '').trim(),
      version: String(version.value || '2c'), trapPort: trapPort.value === '' ? null : Number(trapPort.value),
      from: String(from.value || '').trim(), fromName: String(fromName.value || '').trim(), perHour: perHour.value === '' ? NaN : Number(perHour.value),
    });
  };
  const serverCheck = (now) => connectorProblems(now.host, now.port, now.statusTopic, 'from' in now ? now : null);
  const check = () => (KIND_PARTS[of].check || serverCheck)(typed());
  const marked = () => ({ ...(port() ? { host, port: port() } : {}), ...KIND_PARTS[of].checked });
  const mark = (key) => { marked()[key].error = check().find((p) => p.field === key)?.said || ''; };
  for (const [key, el] of [['host', host], ['port', modbusPort], ['port', mqttPort], ['port', mailPort], ['port', snmpPort], ['statusTopic', statusTopic], ['from', from], ['fromName', fromName], ['perHour', perHour], ['address', address], ['community', community], ['trapPort', trapPort]]) {
    el.addEventListener('input', () => { el.error = ''; });
    el.addEventListener('change', () => mark(key));
  }
  /** A stored password or community is for the server it was typed for. */
  const markPassword = () => {
    const field = KIND_PARTS[of].secret;
    if (field) field.error = retype(c, typed()) ? (field === community ? RETYPE_COMMUNITY : RETYPE) : '';
  };
  for (const el of [host, mqttPort, mailPort, snmpPort, address, user, anyCertificate]) el.addEventListener('change', markPassword);
  password.addEventListener('input', () => { password.error = ''; });

  const rest = h('div', { class: 'xr-rest' });
  // Shown and hidden, not drawn anew: the switch that is pressed keeps the focus.
  const showTrust = () => { const on = !!KIND_PARTS[of].encrypted?.(); trustRow.hidden = !on; trusting.hidden = !on || !anyCertificate.checked; };
  const draw = () => {
    const words = KIND_PARTS[of].hostLabel || 'Host';
    hostRow.firstChild.textContent = words;
    host.setAttribute('label', words);
    host.setAttribute('placeholder', KIND_PARTS[of].example || '');
    trusting.textContent = `Self-signed, expired and wrong certificates are accepted: whoever is on the way can read and change the ${KIND_PARTS[of].sent} and the password.`;
    fill(rest, KIND_PARTS[of].rest.map(([caption, ...rows]) => sect(caption, ...rows)));
    showTrust();
  };
  security.addEventListener('change', (e) => {
    if (e.target !== security) return;
    security.value = String(e.detail ?? security.value);
    // The port follows while it is still a usual one.
    if (Object.values(MAIL_PORTS).map(String).includes(mailPort.value)) mailPort.value = String(MAIL_PORTS[secured()]);
    mailPort.error = '';
    showTrust();
    markPassword();
  });
  tls.addEventListener('change', () => {
    // The port follows while it is still the usual one of the other.
    if (mqttPort.value === String(MQTT_PORTS[!tls.checked])) mqttPort.value = String(MQTT_PORTS[!!tls.checked]);
    mqttPort.error = '';
    showTrust();
    markPassword();
  });
  policy.addEventListener('change', (e) => {
    if (e.target !== policy) return;
    policy.value = String(e.detail ?? policy.value);
    showTrust();
    markPassword();
  });
  anyCertificate.addEventListener('change', showTrust);
  // A password is encrypted for the server's certificate also where the messages are not.
  user.addEventListener('input', showTrust);
  const chooser = c || kind ? null : h('ak-select', { label: 'Kind', value: of }, Object.entries(KINDS).map(([v, words]) => h('option', { value: v }, words)));
  chooser?.addEventListener('change', (e) => { if (e.target !== chooser) return; of = String(e.detail ?? chooser.value); draw(); });
  draw();

  let stored = null;
  const done = await formDialog({ title: c ? `Connector “${c.name}”` : 'New connector', body: h('div', { class: 'xr-register xr-conn' }, sect(null, chooser ? row('Kind', chooser) : null, row('Name', name)), rest, enabled ? sect(null, row('Enabled', enabled)) : null), primary: { label: c ? 'Save' : 'Create', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    if (check().length) { Object.keys(marked()).forEach(mark); return false; }
    stored = c ? await put(`connectors/${c.id}`, { name: n, enabled: !!enabled.checked, kind: c.kind, ...typed(), modified: c.modified })
      : await post('connectors', { name: n, kind: of, ...typed() });
    await reload();
  } } });
  password.value = community.value = ''; // the field of a kind that is not shown is not in the dialog, which empties its own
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

/** Sends an email with a test text by the stored connector; the dialog stays with the reason where it was not sent. */
export function sendTestEmail(c) {
  const to = h('ak-field', { label: 'To', maxlength: '254', placeholder: 'ops@vms.example' });
  return formDialog({ title: 'Send test email', body: to, primary: { label: 'Send', run: async () => {
    const address = String(to.value || '').trim();
    if (!addressOk(address)) throw new Error('A test email is sent to one email address.');
    const r = await post(`connectors/${c.id}/mail`, { to: address });
    await loadConnectors(); // its state is known now
    if (!r.ok) throw new Error(r.said);
    toast(`${c.name}: ${r.said}`);
  } } });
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
export function connectorActions({ id, kind }) {
  const on = (run) => async () => {
    await loadConnectors();
    const now = xconnectorsList()?.find((c) => c.id === id);
    if (now) await run(now);
    else toast(xconnectorsError() || CONNECTOR_GONE, { kind: 'bad' });
  };
  return [
    ...(kind === 'email' ? [] : [{ label: 'New data point…', icon: 'plus', run: on((c) => editConnectorPoint(c.id)) }]),
    { label: 'Test', icon: 'play', run: on(testConnector) },
    ...(kind === 'email' ? [{ label: 'Send test email…', icon: 'mail', run: on(sendTestEmail) }] : []),
    { label: 'Edit…', icon: 'edit', run: on(editConnector) },
    { label: 'Delete…', icon: 'trash', danger: true, run: on(removeConnector) },
  ];
}

/** `told()` hears every change of the list. */
export function connectorsView({ told }) {
  let term = '';
  let field = null; // the search field of the page actions
  const all = () => xconnectorsList() || [];

  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Connectors', sort: kept(SORT) || 'name' });
  table.columns = [
    { key: 'name', label: 'Name', width: '22%', sort: true, render: ({ c }) => h('button', { class: 'link', type: 'button', 'data-tip': c.name, onclick: () => go(`xrules/connectors/${c.id}`) }, c.name) },
    { key: 'kind', label: 'Kind', sort: true },
    { key: 'address', label: 'Address', sort: true },
    { key: 'state', label: 'State', sort: true, render: ({ c }) => {
      const s = stateOf(c);
      const el = said(s.icon, s.short || s.word, s.tone);
      const tip = s.short ? [s.word, s.tip].filter(Boolean).join('\n') : s.tip;
      if (tip) el.dataset.tip = tip;
      return el;
    } },
    { key: 'used', label: 'Used by', sort: true, render: ({ c }) => (c.rules?.length ? h('span', { 'data-tip': c.rules.join('\n') }, plural(c.rules.length, 'rule')) : '–') },
    { key: 'on', label: 'On', sort: true, render: ({ c }) => {
      const s = onOff(c.enabled, { 'aria-label': `${c.name} on` });
      // After a refusal the list is as before and says nothing: the switch goes back.
      s.addEventListener('change', async () => { await switchConnector(c, !!s.checked); paint(); });
      return s;
    } },
    { key: 'id', label: '', align: 'end', render: ({ c }) => h('span', { class: 'xr-acts', dataset: { id: c.id } },
      h('button', { class: 'pill tiny', type: 'button', disabled: testing.has(c.id), onclick: async (e) => { e.currentTarget.disabled = true; await testConnector(c); paint(); } }, 'Test'),
      h('button', { class: 'pill tiny icon', type: 'button', 'data-tip': 'Edit', 'aria-label': `Edit ${c.name}`, onclick: () => editConnector(c) }, icon('edit')),
      h('button', { class: 'pill tiny icon danger', type: 'button', 'data-tip': 'Delete', 'aria-label': `Delete ${c.name}`, onclick: () => removeConnector(c) }, icon('trash'))) },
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
      return fill(body, h('ak-empty', { heading: 'No connectors yet', text: 'A connector is a connection to a device, a broker, an OPC UA server or a mail server that rules use.' },
        h('button', { class: 'pill small', type: 'button', onclick: () => editConnector(null) }, 'New connector')));
    }
    const rows = [...all()].sort(byNameOf).filter((c) => matches(c.name, term))
      .map((c) => ({ c, id: c.id, name: c.name, kind: KINDS[c.kind] || c.kind, address: addressOf(c), state: stateOf(c).short || stateOf(c).word, used: c.rules?.length || 0, on: c.enabled ? 1 : 0 }));
    if (body.firstChild !== table) fill(body, table);
    table.rows = rows;
  }

  const unlisten = whenXConnectorsChange(() => {
    told();
    paint();
  });

  paint();
  return {
    el,
    load: loadConnectors,
    /** The search for the page actions, empty each time it is put there. */
    finder() {
      term = '';
      paint(); // else the table stays filtered under an empty box
      field = h('ak-field', { type: 'search', placeholder: 'Search connectors…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
      return findToggle(field, 'Search connectors');
    },
    stop() {
      unlisten();
    },
  };
}
