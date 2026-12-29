// XRules: the dialog "Add a node" (4.5.16): a search over the kinds, the list by family and, beside it, what the marked
// one looks like and asks for. The canvas (xcanvas.js) has the kinds and draws the look; what only this dialog says
// about a kind is in `FACTS`.
import { h, icon, fill, matches, choiceChips } from './util.js';

// `needs`: what a node asks for before its rule can be on (`lacks` of xrules.rs). `gives`: the places in braces and the
// values its run brings (`values_of` of xengine.rs). `set`: what its settings hold. `words`: what else finds it.
const FACTS = {
  event: { needs: ['an event'], gives: ['{event}', '{source}', '{sourceType}', '{eventId}', '{sourceId}'], set: 'Any source, or chosen ones', words: 'milestone motion alarm trigger camera input' },
  hook: { gives: ['values you name, up to 8'], set: 'Its own address · sign-in · the values', words: 'webhook api rest incoming url call' },
  modbus: { needs: ['a host', 'a name for its value'], gives: ['a value you name'], set: 'Device and address · how often · on change or every reading', words: 'plc register coil sensor read' },
  time: { gives: ['{time}'], set: 'Every so many minutes, or a time of day on chosen days', words: 'timer cron interval daily every' },
  schedule: { set: 'From, to and days', words: 'hours night weekday condition' },
  compare: { needs: ['a data point'], set: 'What it is to be · or a picked value', words: 'if condition above below equal threshold' },
  all: { set: 'Seconds · up to 8 inputs', words: 'and join both together' },
  any: { set: 'Up to 8 inputs', words: 'or join either merge' },
  order: { set: 'Seconds · up to 8 inputs, numbered', words: 'sequence then join after' },
  once: { set: 'Seconds', words: 'debounce throttle limit repeat cooldown' },
  wait: { set: 'Seconds', words: 'delay pause later sleep' },
  only: { needs: ['a condition'], set: 'Up to 4 conditions', words: 'filter if condition gate while' },
  wall: { needs: ['someone who sees it', 'something to show'], set: 'For a time, or until something else shows', words: 'popup screen monitor display live' },
  bookmark: { needs: ['a camera', 'a headline'], set: 'Seconds before and after', words: 'mark recording' },
  trigger: { needs: ['a user-defined event'], words: 'alarm raise milestone rule' },
  output: { needs: ['an output'], set: 'On or off', words: 'relay door gate light siren' },
  point: { needs: ['a data point'], set: 'Count, switch or set', words: 'counter count increment variable set' },
  modbusWrite: { needs: ['a host'], set: 'Device and address · a fixed or a picked value', words: 'plc relay coil register set' },
  http: { needs: ['an address'], set: 'GET or POST · headers · sign-in', words: 'webhook api rest call notify outgoing url' },
};
const FAMILY_WORDS = { event: 'starts a rule', state: 'true or false', logic: 'between', action: 'does something' };

const inWords = (kind) => ({ joined: 'events, 2 to 8', only: 'one event, and states', one: 'one event' })[kind.in] || (kind.family === 'event' ? 'nothing, it starts' : 'nothing');
const outWords = (kind) => ({ event: 'an event', state: 'true or false, for “Only if”' })[kind.out] || 'nothing, it ends';

/**
 * Opens the dialog and answers it. `kinds` ({ id: { name, help, family, in, out } }), `families` ({ id: name }) and
 * `icons` are those of the canvas, `look(id)` draws a new node of a kind, `add(id)` puts it on the canvas once the
 * dialog is closed. With `full` the rule takes no node more.
 */
export function addDialog({ kinds, families, icons, full, look, add }) {
  let family = 'all';
  let marked = null;
  let rows = new Map(); // id → its row, in the order of the list
  const field = h('ak-field', { type: 'search', placeholder: 'Search nodes… (webhook, delay, PLC)' });
  const list = h('div', { class: 'xr-add-list' });
  const side = h('div', { class: 'xr-add-side' });
  const chips = choiceChips([['all', 'All'], ...Object.entries(families)], family, (v) => { family = v; paint(); field.focus(); }, 'Family');
  const key = (...names) => names.map((n) => [h('kbd', {}, n), ' ']);
  const d = h('ak-dialog', { label: 'Add a node', class: 'xr-add' }, field, chips, h('div', { class: 'xr-add-body' }, list, side),
    h('div', { class: 'xr-add-keys' }, h('span', {}, key('↑', '↓'), 'choose'), h('span', {}, key('Enter'), 'add'), h('span', {}, key('Esc'), 'empties the search, then closes')));

  const badge = (id) => h('span', { class: 'xr-badge' }, icon(icons[id]));

  function detail(id) {
    if (!id) { fill(side); return; }
    const kind = kinds[id];
    const facts = FACTS[id];
    const row = (name, value) => (value ? [h('span', { class: 'sec' }, name), h('span', {}, value)] : null);
    const chipsOf = (texts) => texts && h('span', { class: 'tag-chips' }, texts.map((x) => h('span', { class: `tag-chip${x.startsWith('{') ? ' xr-add-place' : ''}` }, x)));
    fill(side, h('div', { class: 'xr-add-look' }, look(id)), h('h3', {}, kind.name), h('p', { class: 'sec' }, kind.help),
      h('div', { class: 'xr-add-facts' }, row('In', inWords(kind)), row('Out', outWords(kind)), row('Needs', chipsOf(facts.needs)), row('Gives', chipsOf(facts.gives)), row('Set', facts.set)));
  }

  function mark(id) {
    if (id === marked) return;
    rows.get(marked)?.classList.remove('xr-on');
    marked = id;
    rows.get(id)?.classList.add('xr-on');
    detail(id);
  }

  function choose(id) {
    if (!id || full) return;
    d.close(); // first: the focus goes back to where it was, then the node is chosen
    add(id);
  }

  function paint() {
    const term = String(field.value || '').trim();
    const starts = (id) => !!term && kinds[id].name.toLowerCase().startsWith(term.toLowerCase());
    const hits = Object.keys(kinds).filter((id) => (family === 'all' || kinds[id].family === family) && matches(`${kinds[id].name} ${kinds[id].help} ${FACTS[id].words}`, term));
    rows = new Map();
    fill(list, Object.entries(families).map(([f, name]) => {
      const ids = hits.filter((id) => kinds[id].family === f).sort((a, b) => starts(b) - starts(a));
      if (!ids.length) return null;
      return [h('div', { class: `xr-add-group xr-f-${f}` }, h('i', {}), name, h('span', {}, `· ${FAMILY_WORDS[f]} · ${ids.length}`)),
        ids.map((id) => {
          const row = h('button', { class: `xr-add-row xr-f-${f}`, type: 'button', tabindex: '-1', disabled: full, onclick: () => { mark(id); choose(id); }, onpointermove: () => mark(id) },
            badge(id), h('span', {}, h('b', {}, kinds[id].name), h('small', { title: kinds[id].help }, kinds[id].help)));
          rows.set(id, row);
          return row;
        })];
    }));
    if (!hits.length) fill(list, h('div', { class: 'xr-add-none' }, 'Nothing matches'));
    list.scrollTop = 0;
    marked = null;
    const ids = [...rows.keys()];
    mark(ids.find(starts) || ids[0] || null);
    if (!marked) detail(null);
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
