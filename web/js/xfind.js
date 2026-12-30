// XRules: "Find topics" of an MQTT connector: listens at the broker for some seconds, shows every value that came, of a JSON
// message each one in it, and makes data points of the ticked ones. What was found stays while it is listened again.
import { h, toast } from './util.js';
import { post } from './api.js';
import { onReset } from './state.js';
import { formDialog } from './ui.js';
import { picker } from './picker.js';
import { loadPoints } from './xstore.js';
import { field } from './xnode.js';
import { foundItems, foundRows } from './xrows.js';

const FEW = 20; // so many values at most are all shown at once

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
  const topics = field('Topics', filter, (v) => { filter = v; }, { maxlength: '300', 'data-tip': '# is all topics, site/# all below site' });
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
  let made = 0;
  const how = await formDialog({
    title: 'Find topics', wide: true,
    body: [h('div', { class: 'xr-listen' }, topics, again, said), place],
    primary: { label: 'Add', run: async () => {
      const chosen = [...picked].map((x) => found.get(x)).filter(Boolean);
      if (!chosen.length) throw new Error('Tick at least one value.');
      made = chosen.length;
      await post(`connectors/${id}/points/many`, { add: foundRows(chosen, own()) });
      await loadPoints();
    } },
  });
  ended = true;
  list?.stop();
  if (how === 'saved') toast(`Added ${made} ${made === 1 ? 'data point' : 'data points'}`);
  return how === 'saved';
}
