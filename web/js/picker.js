// The one picker of the page: a search, a list of things to tick (or to choose one of), and the keys of the trees. Users of a
// group or role, cameras and devices of a group, events of a device, what a link of a rule names, the event of a rule or an alarm
// definition (a folder per event group), drivers, groups and owners are all chosen in it, so they look and behave the same.
import { h, fill, icon, matches, byName, byNameOf, moreLine, debounce } from './util.js';
import { formDialog, chip } from './ui.js';
import { sortedUsers } from './state.js';

let ids = 0;
const text = (it) => `${it.name} ${it.sub || ''} ${it.search || ''}`;

/**
 * A list to choose from. `items` is a list, or `(kind, term) => list | Promise` read when the kind is first shown; of a kind
 * `again(kind)` says yes to (a list too long to hold: Windows accounts of a domain), it is read anew for every search, a moment
 * after the typing stops. An item:
 * { id (a string), name, sub?, icon?, tone? ('ok' | 'bad' | 'off'), locked? (true, or the sentence said instead of `sub`),
 * search? (more text the search finds), tip?, group? (a heading above it), kids? (a folder: a list, or `() => Promise` read
 * when it is opened or when a search needs it, one folder at a time) }. A folder is opened, never chosen; the ids of what is
 * in it are its own. A folder may hold folders. An item `note: true` is a sentence about its folder, after the rest of it.
 * `searchUnread: false` (a tree without an end: the nodes of a server): a search looks only through what was read.
 * `top(kind, term)` gives items above the rest (an "All cameras", "Nobody", a name typed into the search): never ticked by "Tick all shown",
 * and one with `keep: true` stays while something else is searched. One of them ticked
 * with `all: true` stands for the whole kind: the other rows are dimmed and cannot be ticked, and what was ticked of them is let go.
 * An item with `off: true` (switched off in Milestone) is hidden until the switch "Show disabled" is on; the switch is
 * there only while the kind has such items.
 * `kinds` ([{ value, label }]) puts a tab per kind above the search. `many` ticks several, else one is chosen.
 * `picked` is a Set of ids that it changes in place; `open` the folders open at the start. `pickedFirst` puts what was
 * picked at the opening first; `onlyPicked` adds the chip "Only ticked", on at the opening when something is picked.
 * `confirm()` is Enter and a double press. `foot` goes at the end of the lower bar. `change(picked)` is told every change.
 * `tickFolders` (with `many`): a folder whose `kids` are a list has a tick of its own, which ticks or unticks all it holds
 * (a press on the tick, or Space; while searching only what of it is shown); the rest of its row still opens it. `divide` draws a line under the rows of `top`.
 * `noEmpty`: a folder that holds nothing is not shown; the folders are read for it one at a time from the opening on, and each leaves when it is known to be empty.
 */
export function picker({ items, kinds = null, many = true, picked = new Set(), open = [], top = () => [], again = () => false, pickedFirst = false, onlyPicked = false, tickAll = many,
  placeholder = 'Search…', empty = 'Nothing matches.', none = empty, most = 300, label = '', foot = null, sort = true, tickFolders = false, divide = false, noEmpty = false, searchUnread = true, change = () => {}, confirm = () => {} }) {
  const first = new Set(picked);
  let kind = kinds?.[0]?.value ?? '';
  let term = '';
  let only = onlyPicked && first.size > 0;
  let showOff = false; // switched-off items are hidden until asked for
  let covered = false; // one of the fixed rows on top ("All cameras") is ticked: it stands for the rest
  let rows = []; // what is shown, in order: [{ item, el, depth, parent }]
  let cur = -1; // the row of the keyboard
  let anchor = -1; // where a range with Shift begins
  let anchorOn = true; // what a range with Shift makes of its rows: what the last tick made, else ticked
  const read = new Map(); // kind -> list
  const opened = new Set(open); // folders open
  const kidsOf = new Map(); // folder id -> list, or an Error
  const reading = new Set(); // folders being read
  const known = new Map(); // id -> item, of everything shown so far
  let asked = 0;
  let found = { kind: null, term: '', list: [] }; // what the last search of a kind that is read anew brought
  let searching = Promise.resolve(); // the search of a list read anew that is on its way
  let gone = false;
  let seen = false; // the first picked row was brought into sight
  const base = `pk${(ids += 1)}`;
  const list = h('div', { class: 'pk-list', role: 'listbox', tabindex: '0', 'aria-multiselectable': many ? 'true' : null, 'aria-label': label || placeholder.replace(/…$/, '') });
  const search = h('ak-field', { type: 'search', placeholder, class: 'grow pk-search' });
  const seg = kinds && kinds.length > 1 ? h('ak-seg', { value: kind, label: 'Kind' }, kinds.map((k) => h('option', { value: k.value }, k.label))) : null;
  const offChip = chip('Show disabled', false, (on) => { showOff = on; paint(); });
  offChip.hidden = true;
  const onlyChip = onlyPicked ? chip('Only ticked', only, (on) => { only = on; paint(); }) : null;
  const isFolder = (it) => !!it.kids;
  /** Scrolls the list (only the list, never the dialog around it) so the row is in sight. */
  const reveal = (el, middle = false) => {
    const top = el.offsetTop;
    const bottom = top + el.offsetHeight;
    if (middle) list.scrollTop = top - (list.clientHeight - el.offsetHeight) / 2;
    else if (top < list.scrollTop) list.scrollTop = top - 4;
    else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight + 4;
  };
  const fixedIds = () => new Set((top(kind, term) || []).map((x) => x.id));
  const allIds = () => new Set((top(kind, term) || []).filter((x) => x.all).map((x) => x.id)); // the rows that stand for the whole kind
  const free = (it) => !it.locked && !isFolder(it) && !(covered && !fixedIds().has(it.id));

  /** What of a folder can be ticked, where it has a tick of its own. */
  const ticksOf = (it) => (tickFolders && many && Array.isArray(it.kids) ? it.kids.filter((k) => free(k)) : []);
  const tickFolder = (it) => {
    // While searching only what of it is shown: a tick never takes what the search left out.
    const shown = new Set(rows.filter((r) => r.parent === it).map((r) => r.item.id));
    const kids = ticksOf(it).filter((k) => !term || shown.has(k.id));
    if (!kids.length) return;
    const on = !kids.every((k) => picked.has(k.id));
    for (const k of kids) set(k, on);
    tell();
  };

  const tell = () => change(picked);
  const set = (it, on) => { if (!free(it)) return; if (on) picked.add(it.id); else picked.delete(it.id); };
  const mark = () => {
    rows.forEach(({ item, el }, i) => {
      if (isFolder(item)) {
        el.setAttribute('aria-expanded', String(opened.has(item.id) || (!!term && (searchUnread || kidsOf.has(item.id)))));
        const kids = ticksOf(item);
        const n = kids.filter((k) => picked.has(k.id)).length;
        el.classList.toggle('all', n > 0 && n === kids.length);
        el.classList.toggle('some', n > 0 && n < kids.length);
      } else el.setAttribute('aria-selected', String(picked.has(item.id)));
      el.classList.toggle('cur', i === cur);
    });
    if (rows[cur]) list.setAttribute('aria-activedescendant', rows[cur].el.id); else list.removeAttribute('aria-activedescendant');
  };
  const goTo = (i, { choose = !many, scroll = true } = {}) => {
    if (!rows.length) return;
    cur = Math.max(0, Math.min(rows.length - 1, i));
    if (choose && free(rows[cur].item)) { picked.clear(); picked.add(rows[cur].item.id); tell(); }
    mark();
    if (scroll) reveal(rows[cur].el);
  };
  /** Ticks the rows from the anchor to `to` as the anchor is (multi). */
  const range = (to) => {
    const from = anchor >= 0 ? anchor : to;
    const on = anchorOn;
    const fixed = fixedIds(); // the rows on top are ticked one at a time, never by a range
    for (let i = Math.min(from, to); i <= Math.max(from, to); i += 1) if (!fixed.has(rows[i].item.id)) set(rows[i].item, on);
    tell();
  };
  const toggle = (i) => {
    const it = rows[i]?.item;
    if (!it) return;
    if (isFolder(it)) { fold(it, !opened.has(it.id)); return; }
    if (!free(it)) return;
    if (many) { anchorOn = !picked.has(it.id); set(it, anchorOn); } else { picked.clear(); picked.add(it.id); }
    // "All …" ticked takes the place of what was ticked of its kind.
    if (many && anchorOn && allIds().has(it.id)) for (const k of kindIds()) if (k !== it.id && !fixedIds().has(k)) picked.delete(k);
    tell();
    if (many && allIds().has(it.id)) paint();
  };
  /** The ids of the current kind's own items (read, and in folders read so far). */
  const kindIds = () => {
    const own = typeof items === 'function' ? read.get(kind) || [] : items;
    const out = [];
    const walk = (l) => { for (const x of l) { if (isFolder(x)) { const k = kidsOf.get(x.id); if (Array.isArray(k)) walk(k); } else out.push(x.id); } };
    walk(own);
    return out;
  };
  const fold = (it, on) => {
    if (on) opened.add(it.id); else opened.delete(it.id);
    if (!on && kidsOf.get(it.id) instanceof Error) kidsOf.delete(it.id); // opened again, it is read again
    paint();
  };

  /** Reads what a folder holds, once. */
  async function readKids(it) {
    if (kidsOf.has(it.id) || reading.has(it.id)) return;
    if (Array.isArray(it.kids)) { kidsOf.set(it.id, it.kids); return; }
    reading.add(it.id);
    try { kidsOf.set(it.id, (await it.kids()) || []); } catch (e) { kidsOf.set(it.id, e instanceof Error ? e : new Error(String(e))); }
    reading.delete(it.id);
    if (!gone) paint();
  }

  const row = (it, i, depth) => {
    const folder = isFolder(it);
    const sub = typeof it.locked === 'string' ? it.locked : it.sub;
    const under = covered && !folder && !fixedIds().has(it.id) && !it.note;
    return h('div', { class: `pk-row${folder ? ' folder' : ''}${it.locked || under ? ' locked' : ''}${it.tone ? ` is-${it.tone}` : ''}`, id: `${base}-${i}`, role: 'option', 'aria-disabled': it.locked || under ? 'true' : null,
      'data-at': String(i), 'data-tip': it.tip || null, style: depth ? `--depth: ${depth}` : null },
    folder ? icon('chevron', 'pk-fold') : null,
    (folder ? ticksOf(it).length : many) ? h('span', { class: 'pk-mark' }, icon('check', 'pk-tick')) : null,
    it.icon || folder ? icon(it.icon || 'folder', 'pk-i') : null,
    h('span', { class: 'pk-name' }, it.name),
    sub ? h('span', { class: 'pk-sub' }, sub) : null);
  };

  // `sort: false` keeps the order of the top rows (kinds of actions); what a folder
  // holds is always in natural order (owner's rule: everything chosen from is sorted naturally).
  const sorted = (l, top = true) => {
    let out = l;
    if (sort || !top) out = [...out].sort((a, b) => Number(!!a.note) - Number(!!b.note) || byName(a.group, b.group) || byNameOf(a, b));
    if (pickedFirst) out = [...out].sort((a, b) => Number(first.has(b.id)) - Number(first.has(a.id)));
    return out;
  };

  async function paint() {
    const mine = (asked += 1);
    let all;
    let failed = '';
    if (typeof items === 'function') {
      if (!read.has(kind)) {
        fill(list, h('ak-spinner', { label: 'Reading' }));
        try { read.set(kind, await items(kind, '')); } catch (e) { if (mine === asked) { rows = []; fill(list, h('p', { class: 'form-error' }, e.message)); } return; }
        if (mine !== asked) return;
      }
      all = read.get(kind);
      // A list that was cut: what the search finds is asked for, and shown in the place of the list.
      if (term && again(kind)) {
        if (found.kind !== kind || found.term !== term) {
          // One search at a time (the service may refuse a second one while the first runs): the one in flight ends
          // first, and only the latest of those that waited asks.
          await searching;
          if (mine !== asked) return;
          const run = items(kind, term);
          searching = run.then(() => {}, () => {});
          // A search that failed leaves the rows on top (a name typed whole) and says why below them.
          try { const got = await run; if (mine !== asked) return; found = { kind, term, list: got }; } catch (e) { if (mine !== asked) return; failed = e.message; }
        }
        all = failed ? [] : found.list;
      }
    } else all = items;
    const head0 = top(kind, term) || [];
    covered = many && head0.some((x) => x.all && picked.has(x.id));
    // The switch "Show disabled" is offered while the kind has switched-off items (also in folders read so far).
    const anyOff = (l) => l.some((x) => x.off || (isFolder(x) && Array.isArray(kidsOf.get(x.id)) && anyOff(kidsOf.get(x.id))) || (Array.isArray(x.kids) && anyOff(x.kids)));
    offChip.hidden = !anyOff(all);
    const fits = (it) => (showOff || !it.off || picked.has(it.id)) && (!only || picked.has(it.id) || first.has(it.id)) && matches(text(it), term);
    const head = head0.filter((x) => x.keep || fits(x));
    const shown = []; // [item, depth, parent]
    const notes = [];
    let more = 0;
    const unread = []; // folders a search still has to read: one at a time, so a search asks Milestone gently
    /** The rows of a folder and of what of it is shown; `under`: the search matched a folder above it. */
    const folderRows = (it, depth, parent, under) => {
      if (opened.has(it.id) || Array.isArray(it.kids)) readKids(it);
      else if (((term && searchUnread) || noEmpty) && !kidsOf.has(it.id)) unread.push(it);
      const inside = kidsOf.get(it.id);
      if (noEmpty && Array.isArray(inside) && !inside.length) return [];
      const here = [it, depth, parent];
      if (!term) {
        if (!opened.has(it.id)) return [here];
        if (inside instanceof Error) return [here, [{ id: `${it.id}|error`, name: inside.message, locked: true, note: true }, depth + 1, it]];
        if (!inside) return [here, [{ id: `${it.id}|reading`, name: 'Reading…', locked: true, note: true }, depth + 1, it]];
        return [here, ...sorted(inside, false).flatMap((k) => (isFolder(k) ? folderRows(k, depth + 1, it, false) : fits(k) ? [[k, depth + 1, it]] : []))];
      }
      // While searching: a folder whose name matches shows all it holds; else what of it matches.
      const own = under || matches(it.name, term);
      const kids = Array.isArray(inside) ? sorted(inside, false).flatMap((k) => (isFolder(k) ? folderRows(k, depth + 1, it, own)
        : (own || matches(text(k), term)) && (!only || picked.has(k.id) || first.has(k.id)) ? [[k, depth + 1, it]] : [])) : [];
      return own || kids.length ? [here, ...kids] : [];
    };
    for (const it of sorted(all)) {
      if (isFolder(it)) shown.push(...folderRows(it, 0, null, false));
      else if (fits(it)) shown.push([it, 0, null]);
    }
    if (unread.length && !reading.size) readKids(unread[0]);
    if (term && reading.size) notes.push(h('p', { class: 'pk-note' }, h('ak-spinner', { size: 'small', label: 'Reading' }), ' Reading…'));
    const rest = shown.length;
    if (rest > most) { more = rest - most; shown.length = most; }
    const was = rows[cur]?.item.id;
    rows = [...head.map((it) => [it, 0, null]), ...shown].map(([it, depth, parent], i) => { known.set(it.id, it); return { item: it, el: row(it, i, depth), depth, parent }; });
    const kids = [];
    let group = null;
    for (const r of rows) {
      if (r.item.note) r.el.classList.add('note');
      if (r.depth === 0 && r.item.kids) group = null; // a heading of one folder never carries over into the next
      if (r.item.group && r.item.group !== group) { group = r.item.group; kids.push(h('div', { class: `pk-cap${r.depth ? ' in' : ''}`, role: 'presentation' }, group)); }
      kids.push(r.el);
      if (divide && r === rows[head.length - 1] && rows.length > head.length) kids.push(h('div', { class: 'pk-sep', role: 'presentation' }));
    }
    const nothing = !rows.length && !(term && reading.size) && !failed;
    fill(list, kids, notes, failed ? h('p', { class: 'form-error' }, failed) : null,
      moreLine(more),
      nothing ? h('p', { class: 'pk-note' }, all.length || head.length || term ? empty : none) : null);
    cur = was ? rows.findIndex((r) => r.item.id === was) : -1;
    if (cur < 0 && !many) cur = rows.findIndex((r) => picked.has(r.item.id));
    if (anchor >= rows.length) anchor = -1;
    mark();
    // What was chosen before is in sight once it is shown (in a folder read late too).
    if (!seen && first.size) { const at = rows.findIndex((r) => first.has(r.item.id)); if (at >= 0) { seen = true; reveal(rows[at].el, true); } }
  }

  list.addEventListener('click', (e) => {
    const el = e.target.closest('.pk-row');
    if (!el || el.classList.contains('note')) return;
    const i = Number(el.dataset.at);
    if (many && e.shiftKey && !isFolder(rows[i].item)) { e.preventDefault(); range(i); cur = i; mark(); return; }
    cur = i;
    anchor = i;
    if (isFolder(rows[i].item) && e.target.closest('.pk-mark')) tickFolder(rows[i].item); else toggle(i);
    mark();
  });
  list.addEventListener('dblclick', (e) => { const el = e.target.closest('.pk-row'); const it = el && rows[Number(el.dataset.at)]?.item; if (it && !many && free(it)) confirm(); });
  list.addEventListener('mousedown', (e) => { if (e.shiftKey) e.preventDefault(); }); // Shift with a press ticks a range, it selects no text
  list.addEventListener('keydown', (e) => {
    const n = rows.length;
    const page = Math.max(1, Math.floor(list.clientHeight / 30) - 1);
    const it = rows[cur]?.item;
    const move = (to) => {
      e.preventDefault();
      if (many && e.shiftKey) { if (anchor < 0) anchor = Math.max(cur, 0); goTo(to, { choose: false }); range(cur); mark(); return; }
      if (!e.shiftKey) { anchor = Math.max(0, Math.min(n - 1, to)); anchorOn = true; }
      goTo(to);
    };
    if (e.key === 'ArrowDown') move(cur + 1);
    else if (e.key === 'ArrowUp') { if (cur <= 0 && !e.shiftKey) { e.preventDefault(); search.querySelector('input')?.focus(); return; } move(cur - 1); }
    else if (e.key === 'Home') move(0);
    else if (e.key === 'End') move(n - 1);
    else if (e.key === 'PageDown') move(cur + page);
    else if (e.key === 'PageUp') move(cur - page);
    else if (e.key === 'ArrowRight' && it && isFolder(it)) { e.preventDefault(); if (!opened.has(it.id) && !term) fold(it, true); else goTo(cur + 1); }
    else if (e.key === 'ArrowLeft' && it) {
      e.preventDefault();
      if (isFolder(it) && opened.has(it.id) && !term) fold(it, false);
      else if (rows[cur].parent) goTo(rows.findIndex((r) => r.item === rows[cur].parent), { choose: false });
    } else if (e.key === ' ') { e.preventDefault(); if (cur < 0) goTo(0, { choose: false }); anchor = cur; if (rows[cur] && ticksOf(rows[cur].item).length) tickFolder(rows[cur].item); else toggle(cur); mark(); }
    else if (e.key === 'Enter') { e.preventDefault(); if (it && isFolder(it)) { if (!term) fold(it, !opened.has(it.id)); } else confirm(); }
    else if (many && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') { e.preventDefault(); tick(true); }
    else if (e.key === 'Escape' && term) { e.preventDefault(); clear(); }
    else if (e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) { search.querySelector('input')?.focus(); return; } // typing goes on in the search
    else return;
    e.stopPropagation();
  });
  list.addEventListener('focus', () => { if (cur < 0 && rows.length) { cur = many ? 0 : Math.max(0, rows.findIndex((r) => picked.has(r.item.id))); mark(); } });
  const paintSoon = debounce(() => { if (!gone) paint(); }, 300);
  search.addEventListener('input', () => { term = (search.value || '').trim(); cur = -1; if (term && again(kind)) paintSoon(); else paint(); });
  search.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); e.stopPropagation(); list.focus(); if (cur < 0) goTo(0, { choose: false }); }
    else if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); if (!many && rows.length && !rows.some((r) => picked.has(r.item.id))) { const i = rows.findIndex((r) => free(r.item)); if (i >= 0) goTo(i); } confirm(); }
    else if (e.key === 'Escape' && term) { e.preventDefault(); e.stopPropagation(); clear(); }
  });
  const clear = () => { search.value = ''; term = ''; paint(); };
  seg?.addEventListener('change', (e) => { if (e.target === seg) { kind = String(e.detail ?? seg.value); cur = -1; anchor = -1; paint(); } });

  /** Ticks or unticks every row shown (not the fixed ones above, not the locked, not folders). */
  function tick(on) {
    const fixed = new Set((top(kind, term) || []).map((x) => x.id));
    for (const { item } of rows) if (!fixed.has(item.id)) set(item, on);
    tell();
    mark();
  }

  const el = h('div', { class: 'picker pk' },
    seg,
    h('div', { class: 'picker-bar' }, search, offChip, onlyChip),
    list,
    tickAll || foot ? h('div', { class: 'picker-bar' }, tickAll ? [h('button', { class: 'pill tiny', type: 'button', onclick: () => tick(true) }, 'Tick all shown'), h('button', { class: 'pill tiny', type: 'button', onclick: () => tick(false) }, 'Untick all shown')] : null, foot) : null);
  paint();
  return {
    el,
    picked,
    repaint: () => paint(),
    /** The chosen items, in the order they were picked; one never shown (of a kind not opened) is `{ id }`. */
    chosen: () => {
      const pool = [...(typeof items === 'function' ? [...read.values()].flat() : items), ...(kinds || [{ value: kind }]).flatMap((k) => top(k.value, term) || []), ...known.values()];
      const by = new Map(pool.map((x) => [x.id, x]));
      return [...picked].map((id) => by.get(id) || { id });
    },
    focus: () => search.querySelector('input')?.focus(),
    /** The parent folder of a chosen item. */
    folderOf: (id) => { for (const [f, l] of kidsOf) if (Array.isArray(l) && l.some((x) => x.id === id)) return f; return null; },
    stop: () => { gone = true; },
  };
}

/**
 * A dialog that holds one picker (and `before` above it). `primary` is the label of its button, `need` the sentence when it
 * is pressed with nothing picked, `run(chosen)` what it does before it closes (the dialog stays, turning, until it is done).
 * Resolves to the chosen items, or null when it was closed.
 */
export async function pickDialog({ title, primary = 'Choose', danger = false, need = '', run = () => {}, before = null, ...o }) {
  let save = null;
  const p = picker({ ...o, confirm: () => save?.click() });
  p.el.classList.add('alone');
  const how = await formDialog({ title, wide: true, body: [before, p.el].flat().filter(Boolean),
    ready: (x) => { save = x.save; setTimeout(() => p.focus(), 60); },
    primary: { label: primary, danger, async run(x) { if (need && !p.picked.size) throw new Error(need); return run(p.chosen(), x); } } });
  p.stop();
  return how === 'saved' ? p.chosen() : null;
}

/** "VideoSource" → "Video source": the first part of an ONVIF topic as words. */
const topicWords = (t) => t.replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/([A-Z]+)([A-Z][a-z])/g, '$1 $2').replace(/ (\w)/g, (x, c) => (/[A-Z]{2}/.test(x) ? x : ` ${c.toLowerCase()}`));
/**
 * An ONVIF event as Milestone names it: "CameraApplicationPlatform/ax_msf/PM_area50_Entry (Missing Features: Parking Management -
 * Area 50 Entry) Rising". Its topic without the last part is the heading ("Camera application platform / ax_msf"); the camera's
 * own words in the brackets, with Rising or Falling after them, are the name. The whole name stays in the search and the tip.
 */
export function topicOf(label) {
  const m = /^([A-Za-z][\w.-]*(?:\/[\w.-]+)*)\/([^\s(/]+)\s*(?:\((.+)\))?\s*(.*)$/.exec(label);
  if (!m) return { name: label };
  const [, path, leaf, words, after] = m;
  const parts = path.split('/');
  return { name: [words || leaf, after].filter(Boolean).join(' '), group: [topicWords(parts[0]), ...parts.slice(1)].join(' / '), search: label, tip: label };
}
/**
 * The event of a rule or an alarm definition, in one tree: a folder per event group (`groups`: [{ value, label }]), its events
 * read by `eventsOf(group)` ([{ value, label }]) when the folder is opened or a search needs it, each group once while `cache`
 * lives. The groups are in natural order, as their events are; a group without events is not shown (`noEmpty`). `now` is { group, type }. Resolves to { group, type, label } or null.
 */
export async function pickEvent({ title = 'Event', groups, eventsOf, cache = new Map(), now = {} }) {
  const kids = (g) => async () => {
    if (!cache.has(g)) { const p = Promise.resolve(eventsOf(g)); cache.set(g, p); p.catch(() => cache.delete(g)); }
    // An ONVIF event is named by its topic ("VideoSource/ABR (…) Falling"): its first part becomes a heading of its own,
    // so the events of one topic stand together; the whole name is still searched.
    return (await cache.get(g)).map((e) => {
      return { id: `${g}\n${e.value}`, icon: 'bolt', ...topicOf(String(e.label || '')) };
    });
  };
  const items = groups.map((g) => ({ id: `group\n${g.value}`, name: g.label, kids: kids(g.value), icon: 'folder' }));
  const picked = new Set(now.group && now.type ? [`${now.group}\n${now.type}`] : []);
  const r = await pickDialog({ title, items, many: false, picked, open: now.group ? [`group\n${now.group}`] : [], noEmpty: true, placeholder: 'Search events…', empty: 'No event matches.', label: 'Events', need: 'Choose an event.' });
  if (!r?.[0]) return null;
  const [group, type] = r[0].id.split('\n');
  return { group, type, label: r[0].name };
}

const kindText = (u) => (u.account && u.account !== u.displayName ? `${u.account} · ${u.kind}` : u.kind);

/** Users as the items of a picker, by name; `locked` maps a SID (capitals) to the reason it cannot be changed. */
export const userItems = (users, locked = new Map()) => sortedUsers(users).map((u) => {
  const sid = u.sid.toUpperCase();
  return { id: sid, name: u.displayName, sub: kindText(u), search: u.account, icon: u.kind === 'Windows' ? 'windows' : 'user', locked: locked.get(sid) || false };
});

/**
 * Users to tick, inside another dialog. `picked` is a Set of SIDs (capitals) that it changes; `locked` maps a SID to the
 * reason it cannot be changed. `add(users)` puts users the list does not have (Windows accounts just looked up) on top, ticked.
 */
export function userPicker({ users, picked, locked = new Map(), onlyPickedFirst = false, placeholder = 'Search users…', foot = null, change = () => {} }) {
  const items = userItems(users, locked);
  const p = picker({ items, picked, many: true, sort: false, pickedFirst: true, onlyPicked: onlyPickedFirst, placeholder, empty: 'Nobody matches.', label: 'Users', foot, change });
  p.add = (more) => {
    const have = new Set(items.map((x) => x.id));
    items.unshift(...userItems(more.filter((u) => !have.has(u.sid.toUpperCase()))));
    for (const u of more) picked.add(u.sid.toUpperCase());
    p.repaint();
    change(picked);
  };
  return p;
}
