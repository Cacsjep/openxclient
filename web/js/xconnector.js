// XRules, the page of one connector: what it is and how it is, and under two tabs its data points (xpointtable.js, their values
// as the socket of the page tells them) and the last errors of the service. What is done to the connector is that of the
// table (xconnectors.js).
import { h, fill, when } from './util.js';
import { said } from './ui.js';
import { go } from './nav.js';
import { xconnectorsList, xconnectorsError, whenXConnectorsChange, whenXPointsChange } from './xstore.js';
import { KINDS, addressOf, stateOf, testing, testConnector, editConnector, removeConnector, switchConnector } from './xconnectors.js';
import { onOff } from './xpoints.js';
import { pointTable } from './xpointtable.js';

const WHAT = { read: 'Read', write: 'Write', listen: 'Listen', send: 'Send' };
/** What the service was doing when it went wrong: `Connect`, or with the node or topic it was for. */
const whatWords = (e) => (WHAT[e.doing] ? `${WHAT[e.doing]} “${e.of}”` : 'Connect');

export function connectorView() {
  let id = '';
  let tab = 'points';
  let marked = ''; // the data point the key names
  let fresh = false; // the table has not been told of the key yet
  const shown = {}; // part → what it was last drawn from
  /** Only what moved is written again: a part that is drawn anew loses the focus and the scroll. */
  const moved = (part, from) => { const sign = JSON.stringify(from); if (shown[part] === sign) return false; shown[part] = sign; return true; };
  const forget = () => { for (const part of Object.keys(shown)) delete shown[part]; };
  const connector = () => (xconnectorsList() || []).find((c) => String(c.id) === id);

  const head = h('div', { class: 'xr-chead' });
  const points = pointTable();
  const errors = h('ak-table', { density: 'compact', empty: 'No errors since the service started', label: 'Last errors', class: 'xr-errors' });
  errors.columns = [
    { key: 'time', label: 'Time', width: '170px', render: ({ e }) => h('span', { title: e.times > 1 ? `Last at ${when(e.last, 'stamp')}` : null }, when(e.time, 'stamp')) },
    { key: 'what', label: 'What', width: '30%' },
    { key: 'said', label: 'Said' },
    { key: 'times', label: 'Times', width: '80px', align: 'end' },
  ];
  const seg = h('ak-seg', { value: tab, label: 'Connector', class: 'xr-ctabs' }, h('option', { value: 'points' }, 'Data points'), h('option', { value: 'errors' }, 'Errors'));
  seg.addEventListener('change', (e) => { if (e.target === seg) { tab = e.detail; paintTab(); } });
  const el = h('div', { class: 'xr-points xr-connector' }, head, h('div', { class: 'xr-cbar' }, seg, points.search), points.el, errors);

  function paintTab() {
    seg.value = tab;
    points.el.hidden = points.search.hidden = tab !== 'points';
    errors.hidden = tab !== 'errors';
  }

  function paintHead(c) {
    if (!moved('head', [c && [c.id, c.name, c.kind, c.host, c.port, c.enabled, c.state, c.modified, stateOf(c).word], testing.has(id), xconnectorsError()])) return undefined;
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
    if (!c && xconnectorsList() && !xconnectorsError()) { id = ''; points.show('', ''); queueMicrotask(() => go('xrules/connectors')); return; } // not while the page is being made
    paintHead(c);
    if (c && fresh) { fresh = false; points.show(id, c.kind, marked); } else points.paint();
    const list = c?.errors || [];
    if (moved('errors', list)) errors.rows = list.map((e) => ({ e, what: whatWords(e), said: e.said, times: e.times }));
    if (moved('count', list.length)) seg.options = [{ value: 'points', label: 'Data points' }, { value: 'errors', label: list.length ? `Errors ${list.length}` : 'Errors' }];
  }
  const unlisten = [whenXConnectorsChange(paint), whenXPointsChange(paint)];

  return {
    el,
    /** Shows the connector of a key, one of its points marked or none; '' shows none and draws nothing. */
    show(of, point = '') {
      if (of !== id) tab = 'points';
      id = of;
      marked = point;
      fresh = true;
      if (point) tab = 'points';
      forget();
      paintTab();
      if (!of) points.show('', '');
      paint();
    },
    /** The values the socket told are in the points already: written where they moved. */
    paint,
    stop() {
      id = '';
      points.stop();
      for (const off of unlisten) off();
    },
  };
}
