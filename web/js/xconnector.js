// XRules, the page of one connector: what it is and how it is, its data points (their values as the socket of the page
// tells them; made and changed here, xconnpoint.js) and the last errors of the service. What is
// done to the connector is that of the table (xconnectors.js), which also reads the connectors again every few seconds.
import { h, fill, when } from './util.js';
import { said } from './ui.js';
import { go } from './nav.js';
import { xconnectorsList, xconnectorsError, whenXConnectorsChange, xpointsList, whenXPointsChange } from './xstore.js';
import { KINDS, addressOf, stateOf, pointsOf, testing, testConnector, editConnector, removeConnector, switchConnector } from './xconnectors.js';
import { valueWords, markOld, oldSays, shownName, onOff, removePoint } from './xpoints.js';
import { editConnectorPoint } from './xconnpoint.js';
import { readsFrom } from './xwords.js';

const WHAT = { read: 'Read', write: 'Write', listen: 'Listen', send: 'Send' };
/** What the service was doing when it went wrong: `Connect`, or with the node or topic it was for. */
const whatWords = (e) => (WHAT[e.doing] ? `${WHAT[e.doing]} “${e.of}”` : 'Connect');

export function connectorView() {
  let id = '';
  let marked = ''; // the data point the key names
  let seek = false; // its row is still to be scrolled into view
  const shown = {}; // part → what it was last drawn from
  /** Only what moved is written again: a part that is drawn anew loses the focus and the scroll. */
  const moved = (part, from) => { const sign = JSON.stringify(from); if (shown[part] === sign) return false; shown[part] = sign; return true; };
  const forget = () => { for (const part of Object.keys(shown)) delete shown[part]; };
  const connector = () => (xconnectorsList() || []).find((c) => String(c.id) === id);
  const points = () => pointsOf(id);

  const head = h('div', { class: 'xr-chead' });
  const table = (label, columns, empty) => {
    const t = h('ak-table', { density: 'compact', empty, label });
    t.columns = columns;
    return t;
  };
  const name = { key: 'name', label: 'Name', width: '22%', render: ({ p }) => h('span', { class: p.id === marked ? 'xr-marked' : null, title: shownName(p) }, p.name) };
  const value = { key: 'value', label: 'Value', render: ({ p }) => markOld(h('span', { class: 'xr-ptv' }, [valueWords(p), oldSays(p)].filter(Boolean).join(' · ')), p) };
  const changed = { key: 'changed', label: 'Last changed', render: ({ p }) => h('span', {}, p.changed ? when(p.changed, 'stamp') : '') };
  // "Connected" and "Last error" have neither a source nor buttons: the service keeps them.
  const acts = { key: 'id', label: '', align: 'end', render: ({ p }) => h('span', { class: 'xr-acts' }, p.modbus || p.mqtt ? [
    h('button', { class: 'pill tiny', type: 'button', onclick: () => editConnectorPoint(id, p) }, 'Edit…'),
    h('button', { class: 'pill tiny', type: 'button', onclick: () => removePoint(p) }, 'Delete…')] : null) };
  const topicWords = (m) => [m.topic, m.path].filter(Boolean).join(' · ');
  const COLUMNS = {
    modbus: [name, value,
      { key: 'from', label: 'Read from', render: ({ p }) => h('span', {}, p.modbus ? readsFrom(p.modbus) : '') },
      { key: 'every', label: 'Every', render: ({ p }) => h('span', {}, p.modbus ? `${p.modbus.every} s` : '') },
      changed,
      acts],
    mqtt: [name, value,
      { key: 'topic', label: 'Topic', render: ({ p }) => h('span', p.mqtt ? { class: 'xr-topic', title: topicWords(p.mqtt) } : {}, p.mqtt ? topicWords(p.mqtt) : '') },
      changed, acts],
    other: [{ ...name, width: '30%' }, value, changed],
  };
  const values = table('Data points', COLUMNS.other, 'No data points');
  values.classList.add('xr-cpoints');
  const errors = table('Last errors', [
    { key: 'time', label: 'Time', width: '170px', render: ({ e }) => h('span', { title: e.times > 1 ? `Last at ${when(e.last, 'stamp')}` : null }, when(e.time, 'stamp')) },
    { key: 'what', label: 'What', width: '30%' },
    { key: 'said', label: 'Said' },
    { key: 'times', label: 'Times', width: '80px', align: 'end' },
  ], 'No errors since the service started');
  const el = h('div', { class: 'xr-points xr-connector' }, head, h('h3', {}, 'Data points'), values, h('h3', {}, 'Last errors'), errors);

  function paintHead(c) {
    if (!moved('head', [c && [c.id, c.name, c.kind, c.host, c.port, c.enabled, c.state, stateOf(c).word], testing.has(id), xconnectorsError()])) return undefined;
    if (!c) return fill(head, xconnectorsError() ? h('ak-empty', { heading: xconnectorsError() }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    const s = stateOf(c);
    const state = said(s.icon, s.word, s.tone);
    if (s.tip) state.title = s.tip;
    const on = onOff(c.enabled, { 'aria-label': `${c.name} on` });
    on.addEventListener('change', async () => { await switchConnector(c, !!on.checked); delete shown.head; paint(); });
    const button = (label, run, more = {}) => h('button', { class: 'pill small', type: 'button', onclick: run, ...more }, label);
    return fill(head,
      h('div', {}, h('h2', {}, c.name), h('span', { class: 'sec' }, `${KINDS[c.kind] || c.kind} · ${addressOf(c)}`)),
      state, on,
      h('span', { class: 'xr-acts' },
        button('Test', async (e) => { e.currentTarget.disabled = true; await testConnector(c); delete shown.head; paint(); }, { disabled: testing.has(c.id) }),
        button('Edit…', () => editConnector(c)),
        button('Delete…', () => removeConnector(c))));
  }

  function paint() {
    if (!id) return;
    const c = connector();
    // Deleted here or elsewhere: the list is read and has it no more.
    if (!c && xconnectorsList() && !xconnectorsError()) { id = ''; queueMicrotask(() => go('xrules/connectors')); return; } // not while the page is being made
    paintHead(c);
    const columns = COLUMNS[c?.kind] ? c.kind : 'other';
    if (moved('columns', columns)) { values.columns = COLUMNS[columns]; delete shown.values; }
    if (moved('values', [marked, points().map((p) => [p.id, p.name, p.shown, p.value, p.text, p.unit, p.state, p.since, p.changed, p.modbus, p.mqtt])])) values.rows = points().map((p) => ({ p, id: p.id }));
    if (moved('errors', c?.errors || [])) errors.rows = (c?.errors || []).map((e) => ({ e, what: whatWords(e), said: e.said, times: e.times }));
    const row = seek ? values.querySelector('.xr-marked')?.closest('tr') : null;
    if (!row) return;
    seek = false;
    row.scrollIntoView({ block: 'nearest' });
  }

  const unlisten = [whenXConnectorsChange(paint), whenXPointsChange(paint)];

  return {
    el,
    /** Shows the connector of a key, one of its points marked or none; '' shows none and draws nothing. */
    show(of, point = '') {
      id = of;
      marked = point;
      seek = !!point;
      forget();
      paint();
    },
    /** The id of the connector that is shown, where it takes new data points, else ''. */
    takes: () => (connector() ? id : ''),
    /** The values the socket told are in the points already: written where they moved. */
    paint,
    stop() {
      id = '';
      for (const off of unlisten) off();
    },
  };
}
