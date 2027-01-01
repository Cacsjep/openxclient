// XRules: "Find topics" of an MQTT connector: listens at the broker for some seconds, shows every value that came, of a JSON
// message each one in it, and makes data points of the ticked ones. What was found stays while it is listened again.
// "Find nodes" of an OPC UA connector: the nodes of the server, those under one read when it is opened.
// "Find values" of an SNMP connector: walks the device from a start OID and shows what it has.
import { h, toast } from './util.js';
import { post } from './api.js';
import { onReset } from './state.js';
import { formDialog } from './ui.js';
import { picker } from './picker.js';
import { loadPoints } from './xstore.js';
import { field } from './xnode.js';
import { foundItems, foundRows, nodeItems, nodeRows, walkItems, walkRows } from './xrows.js';
import { oidOf, oidOk } from './xcheck.js';

const FEW = 20; // so many values at most are all shown at once
/** Where the nodes under one node of the server are asked: POST { node }, without it the top. */
const NODES = (id) => `connectors/${id}/nodes`;
/** A walk through an SNMP device: POST { oid }, without it from the usual start. Answers { ok, rows: [{ oid, type, value }], cut }. */
const walk = (id, oid) => post(NODES(id), oid ? { oid } : {});

const seen = new Map(); // connector → the topics that came at the last search
onReset(() => seen.clear());
/** The topics the last "Find topics" of the connector heard, to suggest one. */
export const seenTopics = (id) => seen.get(String(id)) || [];

/** The dialog for the connector `id`; `own()` gives its data points of now. True when some were made. */
export async function findTopics(id, own) {
  let filter = '#';
  let list = null; // the picker, made anew with every answer
  let ended = false;
  const found = new Map(); // id of the item → { topic, path, kind, said }
  const picked = new Set();
  const place = h('div', { class: 'xr-found' });
  const said = h('span', { class: 'xr-got', role: 'status' });
  const again = h('button', { class: 'pill small', type: 'button', onclick: () => listen() }, 'Listen again');
  const topics = field('Topics', filter, (v) => { filter = v; }, { maxlength: '300', placeholder: '# is all, site/# all below site' });
  topics.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); if (!again.disabled) listen(); } });

  function draw() {
    list?.stop();
    const items = foundItems([...found.values()], own());
    list = picker({ items, picked, tickFolders: true, open: found.size <= FEW ? items.map((x) => x.id) : [], placeholder: 'Search topics…', label: 'Values', none: 'No message came yet.', empty: 'No topic matches.' });
    list.el.classList.add('alone');
    place.replaceChildren(list.el);
  }

  async function listen() {
    again.disabled = true;
    said.classList.remove('bad');
    said.textContent = 'Listening…';
    try {
      const r = await post(`connectors/${id}/topics`, { filter });
      if (ended) return;
      if (!r.ok) throw new Error(r.said);
      for (const v of r.values) found.set(`${v.topic}\n${v.path}`, v);
      seen.set(String(id), [...new Set([...found.values()].map((v) => v.topic))]);
      said.textContent = r.more ? 'Only the first 2000 values are shown' : `${found.size} ${found.size === 1 ? 'value' : 'values'}`;
      draw();
    } catch (e) {
      said.textContent = said.dataset.tip = e.message;
      said.classList.add('bad');
    } finally {
      again.disabled = false;
    }
  }

  draw();
  listen();
  const made = await addFound(id, 'Find topics', [h('div', { class: 'xr-listen' }, topics, again, said), place],
    () => foundRows([...picked].map((x) => found.get(x)).filter(Boolean), own()));
  ended = true;
  list?.stop();
  return made;
}

/** The dialog for the OPC UA connector `id`, as that of the topics. True when some were made. */
export async function findNodes(id, own) {
  const found = new Map(); // node id → { node, name, type } of every node that can be ticked
  const picked = new Set();
  const read = async (node, at) => {
    const r = await post(NODES(id), node === undefined ? {} : { node });
    if (r.ok === false) throw new Error(r.said);
    for (const n of r.nodes) if (n.type) found.set(n.node, n);
    return nodeItems(r, own(), read, at);
  };
  // Asked once: the picker asks for its items at every search.
  let top = null;
  const list = picker({ items: () => (top ||= read()), picked, most: 5000, searchUnread: false, placeholder: 'Search what was opened…', label: 'Nodes', none: 'The server shows no node here.', empty: 'No node matches.' });
  list.el.classList.add('alone');
  const made = await addFound(id, 'Find nodes', [h('div', { class: 'xr-found' }, list.el)], () => nodeRows([...picked].map((x) => found.get(x)).filter(Boolean), own()));
  list.stop();
  return made;
}

/** The dialog for the SNMP connector `id`, as that of the topics: what was found stays while it is walked again. True when some were made. */
export async function findValues(id, own) {
  let start = '';
  let list = null;
  let ended = false;
  const found = new Map(); // OID → { oid, type, value }
  const picked = new Set();
  const place = h('div', { class: 'xr-found' });
  const said = h('span', { class: 'xr-got', role: 'status' });
  const again = h('button', { class: 'pill small', type: 'button', onclick: () => read() }, 'Read again');
  const from = field('Start OID', start, (v) => { start = v; }, { maxlength: '256', placeholder: '1.3.6.1.2.1' });
  from.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); if (!again.disabled) read(); } });

  function draw() {
    list?.stop();
    list = picker({ items: walkItems([...found.values()], own()), picked, most: 5000, placeholder: 'Search values…', label: 'Values', none: 'The device showed no value here.', empty: 'No value matches.' });
    list.el.classList.add('alone');
    place.replaceChildren(list.el);
  }

  const say = (text, bad = false) => {
    said.textContent = said.dataset.tip = text;
    said.classList.toggle('bad', bad);
  };

  async function read() {
    const oid = oidOf(start);
    if (oid && !oidOk(oid)) return say('The start is an OID such as 1.3.6.1.2.1.', true);
    again.disabled = true;
    say('Reading…');
    try {
      const r = await walk(id, oid);
      if (ended) return;
      if (r.ok === false) throw new Error(r.said);
      for (const row of r.rows) found.set(row.oid, row);
      say(r.cut ? 'Not everything was read: start at a longer OID to see the rest' : `${found.size} ${found.size === 1 ? 'value' : 'values'}`);
      draw();
    } catch (e) {
      say(e.message, true);
    } finally {
      again.disabled = false;
    }
  }

  draw();
  read();
  const made = await addFound(id, 'Find values', [h('div', { class: 'xr-listen' }, from, again, said), place],
    () => walkRows([...picked].map((x) => found.get(x)).filter(Boolean), own()));
  ended = true;
  list?.stop();
  return made;
}

/** The dialog of each with its "Add": `rows()` are the new data points for what is ticked. True when some were made. */
async function addFound(id, title, body, rows) {
  let made = 0;
  const how = await formDialog({ title, wide: true, body, primary: { label: 'Add', run: async () => {
    const add = rows();
    if (!add.length) throw new Error('Tick at least one value.');
    made = add.length;
    await post(`connectors/${id}/points/many`, { add });
    await loadPoints();
  } } });
  if (how === 'saved') toast(`Added ${made} ${made === 1 ? 'data point' : 'data points'}`);
  return how === 'saved';
}
