// XRules, the connectors: connections to devices, set up once, which the nodes of rules choose. A table with what the
// service last saw of each, and what is done to one from the table and the tree (xstore.js has the list).
import { h, fill, when, toast, matches, findToggle, kept, keep, byNameOf, plural } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt, said } from './ui.js';
import { rekey } from './nav.js';
import { loadConnectors, xconnectorsList, xconnectorsError, whenXConnectorsChange, NAME_AT_MOST } from './xstore.js';
import { onOff } from './xpoints.js';
import { connectorProblems } from './xcheck.js';

const CONNECTOR_GONE = 'This connector is gone.';
const SORT = 'oxc.sort.xrules.connectors';
const AGAIN_MS = 5000; // the state is what the rules last saw
const KINDS = { modbus: 'Modbus TCP' };
/** `host:port`, an IPv6 address in brackets. */
export const addressOf = (c) => `${String(c.host).includes(':') && !String(c.host).startsWith('[') ? `[${c.host}]` : c.host}:${c.port}`;

/** { icon, word, tone, tip } of the state: off, not used yet, or what the last exchange with the device said. */
function stateOf(c) {
  if (!c.enabled) return { icon: 'minuscircle', word: 'Off', tone: 'off' };
  if (!c.state) return { icon: 'clock', word: 'Not used yet', tone: 'off' };
  const tip = c.state.time ? `since ${when(c.state.time, 'stamp')}` : null;
  return c.state.ok ? { icon: 'done', word: 'Connected', tone: 'on', tip } : { icon: 'error', word: c.state.said, tone: 'bad', tip };
}

/**
 * The dialog of a new connector (`c` null) or of one to change; answers the connector as stored, or null. One that was
 * just made is tried at once.
 */
export async function editConnector(c) {
  const name = h('ak-field', { label: 'Name', value: c?.name || '', maxlength: String(NAME_AT_MOST) });
  const host = h('ak-field', { label: 'Host', value: c?.host || '', maxlength: '253', placeholder: '192.0.2.10' });
  const port = h('ak-field', { label: 'Port', type: 'number', value: String(c?.port ?? 502) });
  const fields = { host, port };
  const check = () => connectorProblems(String(host.value || ''), port.value === '' ? NaN : Number(port.value));
  const mark = (key) => { fields[key].error = check().find((p) => p.field === key)?.said || ''; };
  for (const [key, el] of Object.entries(fields)) {
    el.addEventListener('input', () => { el.error = ''; });
    el.addEventListener('change', () => mark(key));
  }
  let stored = null;
  const done = await formDialog({ title: c ? `Connector “${c.name}”` : 'New connector', body: [name, host, port], primary: { label: c ? 'Save' : 'Create', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    if (check().length) { Object.keys(fields).forEach(mark); return false; }
    const at = { host: String(host.value || '').trim(), port: Number(port.value) };
    stored = c ? await put(`connectors/${c.id}`, { name: n, enabled: c.enabled, kind: c.kind, ...at, modified: c.modified })
      : await post('connectors', { name: n, kind: 'modbus', ...at });
    await loadConnectors();
  } } });
  if (!done) return null;
  if (!c) {
    toast(`Created connector “${stored.name}”`);
    testConnector(stored);
  }
  return stored;
}

const testing = new Set(); // ids of those being tried

/** Tries the stored connector: the service connects to the device and closes, and nothing more. */
async function testConnector(c) {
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

async function removeConnector(c) {
  const ok = await confirmDialog('The device is not changed.', { title: `Delete connector “${c.name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`connectors/${c.id}`); await loadConnectors(); } });
  if (ok) toast(`Deleted connector “${c.name}”`);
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
  let marked = ''; // the id the key of the page names
  let seek = false; // its row is still to be scrolled into view
  let term = '';
  let field = null; // the search field of the page actions
  let watching = false;
  let timer = 0;
  const all = () => xconnectorsList() || [];

  async function switched(c, on) {
    try { await put(`connectors/${c.id}`, { name: c.name, enabled: on, kind: c.kind, host: c.host, port: c.port, modified: c.modified }); } catch (e) { toast(e.message, { kind: 'bad' }); }
    await loadConnectors();
    paint(); // after a refusal the list is as before and says nothing: the switch goes back
  }

  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Connectors', sort: kept(SORT) || 'name' });
  table.columns = [
    { key: 'name', label: 'Name', width: '22%', sort: true, render: ({ c }) => h('span', { class: c.id === marked ? 'xr-marked' : null, title: c.name }, c.name) },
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
      s.addEventListener('change', () => switched(c, !!s.checked));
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
      return fill(body, h('ak-empty', { heading: 'No connectors yet', text: 'A connector is a connection to a device that rules use.' },
        h('button', { class: 'pill small', type: 'button', onclick: () => editConnector(null) }, 'New connector')));
    }
    const rows = [...all()].sort(byNameOf).filter((c) => matches(c.name, term))
      .map((c) => ({ c, id: c.id, name: c.name, kind: KINDS[c.kind] || c.kind, address: addressOf(c), state: stateOf(c).word, used: c.rules?.length || 0, on: c.enabled ? 1 : 0 }));
    if (body.firstChild !== table) fill(body, table);
    table.rows = rows;
    const row = seek ? body.querySelector('.xr-marked')?.closest('tr') : null;
    if (!row) return;
    seek = false;
    row.scrollIntoView({ block: 'nearest' });
  }

  /** While the table is shown it is read again, and not while nobody can see the page. */
  async function again() {
    timer = 0;
    if (document.visibilityState === 'visible') await loadConnectors();
    if (watching && !timer) timer = setTimeout(again, AGAIN_MS);
  }

  const unlisten = whenXConnectorsChange(() => {
    // The marked one was deleted: the key names no connector any more.
    if (marked && xconnectorsList() && !all().some((c) => c.id === marked)) { marked = ''; rekey('xrules/connectors'); }
    told();
    paint();
  });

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
      field = h('ak-field', { type: 'search', placeholder: 'Search connectors…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
      return findToggle(field, 'Search connectors');
    },
    /** Marks the row of a connector and scrolls it into view; '' marks none. */
    mark(id) {
      marked = id;
      seek = !!id;
      if (id && term) { term = ''; field.value = ''; }
      paint();
    },
    stop() {
      watching = false;
      clearTimeout(timer);
      unlisten();
    },
  };
}
