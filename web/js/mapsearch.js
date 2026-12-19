// The search panel of a map (floorplan.js): a box that finds what is on the map by name (cameras, maps), live as you type, and, where
// the map has a way to look up places (a geographic map with a search address set under Tile Servers), places when Enter is pressed:
// not at every key, as the public geocoders ask. Every text reaches the page through `h()`. `stop()` ends what the box listens to.
import { h } from './util.js';
import { mi } from './mapicons.js';

/** Lower case without accents, for finding "wien" in "Wien". */
const plain = (s) => String(s || '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

/**
 * `groups()` answers the groups of what is known: [{ title, icon, items: [{ label, sub, icon, data }] }] (all of them; the box chooses).
 * `places(text)` (or null) answers a promise of items [{ label, sub, data }], or throws a sentence. `onPick(item, kind)` gets a choice,
 * `kind` the title of its group. `maps`: other maps are among the groups. `note` is the line under the list, if any.
 */
export function searchBox({ groups, places: given = null, maps = false, onPick, note }) {
  let places = given;
  const offers = () => `Search ${places ? 'places, ' : ''}cameras, ${maps ? 'maps' : 'links'}`;
  const input = h('input', { type: 'search', class: 'mp-sin', placeholder: offers(), autocomplete: 'off', maxlength: '200', 'aria-label': 'Search the map', role: 'combobox', 'aria-expanded': 'false', 'aria-autocomplete': 'list', 'aria-controls': 'mp-search-list' });
  const list = h('div', { class: 'mp-sl', id: 'mp-search-list', role: 'listbox', hidden: true });
  const clear = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Clear the search', title: 'Clear', hidden: true }, mi('close'));
  const el = h('div', { class: 'mp-panel mp-search' }, h('div', { class: 'mp-sbox' }, mi('search'), input, clear), list);
  let flat = [];
  let at = -1;
  let found = null; // { text, items, said }: the places for the text last looked up
  let busy = false;

  const open = () => { draw(); list.hidden = false; input.setAttribute('aria-expanded', 'true'); };
  const close = () => { list.hidden = true; input.setAttribute('aria-expanded', 'false'); };
  const choose = (item, kind) => { close(); input.blur(); onPick(item, kind); };
  const mark = () => { flat.forEach((f, i) => { f.row.classList.toggle('act', i === at); f.row.setAttribute('aria-selected', String(i === at)); }); flat[at]?.row.scrollIntoView({ block: 'nearest' }); };

  function draw() {
    const text = input.value.trim();
    const q = plain(text);
    clear.hidden = !text;
    flat = [];
    at = -1;
    const out = [];
    const group = (title, items, kind) => {
      if (!items.length) return;
      out.push(h('div', { class: 'mp-sh', role: 'presentation' }, title));
      for (const item of items) {
        const row = h('button', { type: 'button', class: 'mp-so', role: 'option', 'aria-selected': 'false', tabindex: '-1', onclick: () => choose(item, kind) },
          mi(item.icon || 'cam'), h('span', { class: 'mp-st2' }, h('span', { class: 'mp-rt' }, item.label), item.sub ? h('small', {}, item.sub) : null));
        flat.push({ item, kind, row });
        out.push(row);
      }
    };
    if (places && text) {
      if (found?.text === text && found.items) group('Places', found.items, 'places');
      else if (busy) out.push(h('div', { class: 'mp-sh' }, 'Looking for places…'));
      else out.push(h('div', { class: 'mp-sn mp-first' }, mi('pin'), found?.text === text && found.said ? found.said : 'Press Enter to look for places with this name.'));
      if (found?.text === text && found.items && !found.items.length) out.push(h('div', { class: 'mp-sn' }, 'No place has this name.'));
    }
    let any = flat.length > 0;
    for (const g of groups()) {
      const items = g.items.filter((i) => !q || plain(i.label).includes(q)).slice(0, q ? 6 : 4);
      any ||= items.length > 0;
      group(g.title, items, g.title);
    }
    if (!any && !(places && text)) out.push(h('div', { class: 'mp-sh' }, text ? 'Nothing found' : 'Nothing on this map yet'));
    if (note) out.push(h('div', { class: 'mp-sn' }, note));
    list.replaceChildren(...out);
  }

  async function lookUp() {
    const text = input.value.trim();
    if (!places || text.length < 2 || busy) return;
    busy = true;
    draw();
    try {
      const items = await places(text);
      found = { text, items };
    } catch (e) {
      found = { text, items: null, said: e.message };
    } finally {
      busy = false;
    }
    if (!list.hidden) draw(); // also when the text is another by now: "Looking for places…" goes
  }

  input.addEventListener('focus', open);
  input.addEventListener('blur', close);
  input.addEventListener('input', () => { found = found?.text === input.value.trim() ? found : null; open(); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); if (list.hidden) open(); at = Math.min(flat.length - 1, at + 1); mark(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); at = Math.max(-1, at - 1); mark(); }
    else if (e.key === 'Enter') {
      e.preventDefault();
      if (flat[at]) choose(flat[at].item, flat[at].kind);
      else if (places && input.value.trim().length >= 2 && !(found?.text === input.value.trim() && found.items)) lookUp();
      else if (flat[0]) choose(flat[0].item, flat[0].kind);
    } else if (e.key === 'Escape') { if (!list.hidden) e.stopPropagation(); close(); input.blur(); }
  });
  list.addEventListener('mousedown', (e) => e.preventDefault()); // a press in the list, or on its scroll bar, leaves the box open
  clear.addEventListener('mousedown', (e) => e.preventDefault());
  clear.addEventListener('click', () => { input.value = ''; found = null; input.focus(); open(); });
  return {
    el, input,
    /** Places can be looked up from now on (the map found out that it has a search address). */
    usePlaces(fn) { places = fn; input.placeholder = offers(); },
    stop() { found = null; },
  };
}
