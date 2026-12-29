// XRules, the page of one connector: what it is and how it is, its data points (read only, their values as the socket of the
// page tells them) and the last errors of the service. What is done to it is that of the table (xconnectors.js), which also
// reads the connectors again every few seconds (xrules.js).
import { h, fill, when } from './util.js';
import { said } from './ui.js';
import { go } from './nav.js';
import { xconnectorsList, xconnectorsError, whenXConnectorsChange, xpointsList, whenXPointsChange } from './xstore.js';
import { KINDS, addressOf, stateOf, testing, testConnector, editConnector, removeConnector, switchConnector } from './xconnectors.js';
import { valueWords, markOld, oldSays, shownName, onOff } from './xpoints.js';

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
  const points = () => (xpointsList() || []).filter((p) => String(p.source?.connector).toLowerCase() === id.toLowerCase());

  const head = h('div', { class: 'xr-chead' });
  const table = (label, columns, empty) => {
    const t = h('ak-table', { density: 'compact', empty, label });
    t.columns = columns;
    return t;
  };
  const values = table('Data points', [
    { key: 'name', label: 'Name', width: '30%', render: ({ p }) => h('span', { class: p.id === marked ? 'xr-marked' : null, title: shownName(p) }, p.name) },
    { key: 'value', label: 'Value', render: ({ p }) => markOld(h('span', { class: 'xr-ptv' }, [valueWords(p), oldSays(p)].filter(Boolean).join(' · ')), p) },
    { key: 'changed', label: 'Last changed', render: ({ p }) => h('span', {}, p.changed ? when(p.changed, 'stamp') : '') },
  ], 'No data points');
  const errors = table('Last errors', [
    { key: 'time', label: 'Time', width: '170px', render: ({ e }) => h('span', { title: e.times > 1 ? `Last at ${when(e.last, 'stamp')}` : null }, when(e.time, 'stamp')) },
    { key: 'what', label: 'What', width: '30%' },
    { key: 'said', label: 'Said' },
    { key: 'times', label: 'Times', width: '80px', align: 'end' },
  ], 'No errors since the service started');
  const el = h('div', { class: 'xr-points xr-connector' }, head, h('h3', {}, 'Data points'), values, h('h3', {}, 'Last errors'), errors);

  function paintHead(c) {
    if (!moved('head', [c && [c.id, c.name, c.kind, c.host, c.port, c.enabled, c.state], testing.has(id), xconnectorsError()])) return undefined;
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
    if (moved('values', [marked, points().map((p) => [p.id, p.name, p.shown, p.value, p.text, p.state, p.since, p.changed])])) values.rows = points().map((p) => ({ p, id: p.id }));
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
    /** The values the socket told are in the points already: written where they moved. */
    paint,
    stop() {
      id = '';
      for (const off of unlisten) off();
    },
  };
}
