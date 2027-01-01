// XRules: the dialog "Add a node" (4.5.16): a search over the kinds and the list by family. The canvas (xcanvas.js)
// has the kinds; the other words a search finds one by are in `WORDS`.
import { h, icon, fill, matches, choiceChips } from './util.js';

const WORDS = {
  event: 'milestone motion alarm trigger camera input',
  hook: 'webhook api rest incoming url call',
  mqtt: 'mqtt broker subscribe topic zigbee sensor iot',
  snmpTrap: 'snmp trap ups battery power switch port fault device network',
  metadata: 'onvif person vehicle plate analytics object',
  health: 'monitoring watch server camera storage disk recording retention offline down failure problem alert',
  changed: 'value state connected disconnected error lost offline changes modbus plc register coil sensor connector mqtt topic opc ua opcua node server snmp oid',
  time: 'timer cron interval daily every seconds minutes',
  button: 'manual test press start',
  schedule: 'hours night weekday condition',
  compare: 'if condition above below equal threshold',
  certificates: 'certificate expires expiry ssl tls https days status condition',
  all: 'and join both together',
  any: 'or join either merge',
  order: 'sequence then join after',
  quiet: 'debounce settle silence no more last idle timeout',
  once: 'throttle limit repeat cooldown',
  wait: 'delay pause later sleep',
  only: 'filter if condition gate while',
  wall: 'popup screen monitor display live',
  bookmark: 'mark recording',
  trigger: 'alarm raise milestone rule',
  output: 'relay door gate light siren set an output',
  playsound: 'audio speaker loudspeaker horn announcement siren doorbell wav mp3',
  record: 'recording start stop video manual rec',
  point: 'counter count increment variable set write modbus plc register coil relay connector opc ua opcua node snmp oid',
  http: 'webhook api rest call notify outgoing url',
  email: 'mail smtp message notify picture image snapshot attach',
  mqttSend: 'mqtt broker publish send topic message zigbee sensor iot',
};
const FAMILY_WORDS = { event: 'starts a rule', state: 'true or false', logic: 'between', action: 'does something' };

/**
 * Opens the dialog and answers it. `kinds` ({ id: { name, help, family, in, out } }), `families` ({ id: name }) and
 * `icons` are those of the canvas, `add(id)` puts a node of a kind on the canvas once the
 * dialog is closed. With `full` the rule takes no node more. `only` (ids) lists those kinds alone, under `title`.
 */
export function addDialog({ kinds, families, icons, full, only, title = 'Add a node', add }) {
  const offered = Object.keys(kinds).filter((id) => !only || only.includes(id));
  const shown = Object.entries(families).filter(([f]) => offered.some((id) => kinds[id].family === f));
  let family = 'all';
  let marked = null;
  let rows = new Map(); // id → its row, in the order of the list
  const field = h('ak-field', { type: 'search', placeholder: 'Search nodes… (webhook, delay, PLC)' });
  const list = h('div', { class: 'xr-add-list' });
  const chips = choiceChips([['all', 'All'], ...shown], family, (v) => { family = v; paint(); field.focus(); }, 'Family');
  const key = (...names) => names.map((n) => [h('kbd', {}, n), ' ']);
  const d = h('ak-dialog', { label: title, class: 'xr-add' }, field, chips, list,
    h('div', { class: 'xr-add-keys' }, h('span', {}, key('↑', '↓'), 'choose'), h('span', {}, key('Enter'), 'add'), h('span', {}, key('Esc'), 'empties the search, then closes')));

  const badge = (id) => h('span', { class: 'xr-badge' }, icon(icons[id]));

  function mark(id) {
    if (id === marked) return;
    rows.get(marked)?.classList.remove('xr-on');
    marked = id;
    rows.get(id)?.classList.add('xr-on');
  }

  function choose(id) {
    if (!id || full) return;
    d.close(); // first: the focus goes back to where it was, then the node is chosen
    add(id);
  }

  function paint() {
    const term = String(field.value || '').trim();
    const starts = (id) => !!term && kinds[id].name.toLowerCase().startsWith(term.toLowerCase());
    const hits = offered.filter((id) => (family === 'all' || kinds[id].family === family) && matches(`${kinds[id].name} ${kinds[id].help} ${WORDS[id]}`, term));
    rows = new Map();
    fill(list, Object.entries(families).map(([f, name]) => {
      const ids = hits.filter((id) => kinds[id].family === f).sort((a, b) => starts(b) - starts(a));
      if (!ids.length) return null;
      return [h('div', { class: `xr-add-group xr-f-${f}` }, h('i', {}), name, h('span', {}, `· ${FAMILY_WORDS[f]} · ${ids.length}`)),
        ids.map((id) => {
          const row = h('button', { class: `xr-add-row xr-f-${f}`, type: 'button', tabindex: '-1', disabled: full, onclick: () => { mark(id); choose(id); }, onpointermove: () => mark(id) },
            badge(id), h('span', {}, h('b', {}, kinds[id].name), h('small', { 'data-tip': kinds[id].help }, kinds[id].help)));
          rows.set(id, row);
          return row;
        })];
    }));
    if (!hits.length) fill(list, h('div', { class: 'xr-add-none' }, 'Nothing matches'));
    list.scrollTop = 0;
    marked = null;
    const ids = [...rows.keys()];
    mark(ids.find(starts) || ids[0] || null);
  }

  field.addEventListener('input', paint);
  d.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && field.value) {
      e.preventDefault(); // the dialog stays
      field.value = '';
      paint();
      field.focus();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const ids = [...rows.keys()];
      const next = ids[Math.max(0, Math.min(ids.length - 1, ids.indexOf(marked) + (e.key === 'ArrowDown' ? 1 : -1)))];
      if (!next) return;
      mark(next);
      rows.get(next).scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter' && !e.target.closest('button')) {
      e.preventDefault();
      choose(marked);
    }
  });
  d.addEventListener('close', (e) => { if (e.target !== d || d.querySelector('dialog')?.open) return; setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  paint();
  d.open();
  field.focus();
  return d;
}
