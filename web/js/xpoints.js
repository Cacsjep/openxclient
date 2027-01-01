// XRules, the data points: numbers, on/off values, texts and objects of a built-in type (a position) the service keeps, which rules change and compare. A table with
// their values as the socket of the page tells them, changed by hand there, and what is done to one from the table and the
// tree (xstore.js has the list). Dashboards and maps show them too: the words of a value and the choice of one are here.
import { h, fill, icon, when, toast, matches, findToggle, kept, keep, byNameOf } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt, working } from './ui.js';
import { pickDialog } from './picker.js';
import { rekey } from './nav.js';
import { readPoints, loadPoints, xpointsList, xpointsError, whenXPointsChange, freeName, shownName, connectorWords, loadStorage, whenXStorageChange, storedIds, storedMark } from './xstore.js';
import { KIND_WORDS, pointTypes, isObject, kindWords, mayUse, objectWords, limitSays } from './xwords.js';
import { writable } from './xrows.js';
import { row, sect } from './xnode.js';

export { shownName, KIND_WORDS, writable };
/** The name of the connector a data point belongs to; '' of an internal one. */
export const connectorName = (p) => (p?.source ? shownName(p).slice(0, -(p.name.length + 3)) : '');

export const POINT_GONE = 'This data point is gone.';
const SORT = 'oxc.sort.xrules.points'; // as the sort of a plain table is kept (`sortable`)
/** A value with as many decimals as asked for, else with those it has (six at most). */
export const numberWords = (v, decimals = null) => Number(v ?? 0).toLocaleString(undefined, decimals === null ? { maximumFractionDigits: 6 } : { minimumFractionDigits: decimals, maximumFractionDigits: decimals });
export const kindOf = (p) => p?.kind || 'number';
/** A value in words: a number with its unit, "On" or "Off", the text (a dash when it is empty); one of a connector that was never read says so. */
export function valueWords(p) {
  if (p.state === 'waiting') return 'Not read yet';
  if (p.state === 'unknown') return '—'; // nothing is known of it at the moment looked back at
  if (kindOf(p) === 'switch') return p.value ? 'On' : 'Off';
  if (kindOf(p) === 'text') return p.text || '–';
  if (isObject(p.kind)) return objectWords(p);
  return `${numberWords(p.value)}${p.unit ? ` ${p.unit}` : ''}`;
}
/** "14:03", with the day when it was not today; '' when unknown. */
const timeOf = (t) => when(t, new Date(t).toDateString() === new Date().toDateString() ? 'minute' : 'short');
/** What is said of a value that is not current: the last one shows, muted. '' for a current one. */
export const oldSays = (p) => (p?.state !== 'old' ? '' : p.why ? p.why : p.since ? `No current value since ${timeOf(p.since)}` : 'No current value');
/** The same, short, for beside a name. */
export const sinceWords = (p) => (p?.state !== 'old' || !p.since ? '' : `since ${timeOf(p.since)}`);
/** Marks an element that shows a value: muted and with the reason as its title while it is old. */
export function markOld(el, p) {
  const says = oldSays(p);
  el.classList.toggle('pt-old', !!says);
  if (says) el.dataset.tip = says;
  else delete el.dataset.tip;
  return el;
}

/** The points of an answer by their id, of the list (`points`) as of the values of one dashboard or map. */
export const pointsById = (answer) => new Map((Array.isArray(answer?.points) ? answer.points.map((p) => [p.id, p]) : Object.entries(answer?.points || {})).map(([id, p]) => [String(id).toLowerCase(), p]));

/** Data points as folders of the picker: the internal ones first, then one per connector. */
function pointFolders(list) {
  const folders = new Map(); // by connector, '' the internal ones
  for (const p of list) {
    const of = p.source?.connector || '';
    if (!folders.has(of)) folders.set(of, { id: `folder\n${of}`, name: of ? connectorWords(p) : 'Internal', icon: of ? 'link' : 'folder', kids: [] });
    folders.get(of).kids.push({ id: String(p.id).toLowerCase(), name: p.name, search: `${shownName(p)} ${connectorWords(p)}`, sub: valueWords(p), icon: 'database' });
  }
  return [...folders].sort(([a, x], [b, y]) => !!a - !!b || byNameOf(x, y)).map(([, folder]) => folder);
}
const FEW = 20; // so many data points at most are all shown at the opening

/** The places of every text of a rule, with what they stand for. */
const PLACES = [['event', 'Event'], ['eventId', 'Event id'], ['rule', 'Rule'], ['source', 'Source'], ['sourceId', 'Source id'], ['sourceType', 'Source type'], ['time', 'Time']];
/**
 * A place in braces chosen in the one picker, as it is written ("{point:Meter / Power}"), or null. `names`: the values the rule
 * picks; `numbers`: only they and the number data points, for an input that takes a number.
 */
export async function pickPlace(names, { numbers = false } = {}) {
  let list = [];
  try { list = await readPoints(); } catch (e) { toast(e.message, { kind: 'bad' }); }
  list = list.filter((p) => !/[{}]/.test(shownName(p))); // the service finds no place with braces in its name
  list = list.filter((p) => mayUse(p.kind, 'rules') && (!numbers || kindOf(p) === 'number'));
  const shown = new Map(list.map((p) => [String(p.id).toLowerCase(), shownName(p)]));
  const place = (icon) => ([name, words]) => ({ id: `place\n${name}`, name: words, sub: `{${name}}`, icon });
  const own = [...(numbers ? [] : [{ id: 'folder\nrun', name: 'This run', icon: 'folder', kids: PLACES.map(place('bolt')) }]),
    ...(names.length ? [{ id: 'folder\npicked', name: 'Picked values', icon: 'folder', kids: names.map((n) => place('braces')([n, n])) }] : [])];
  const folders = pointFolders(list);
  const got = await pickDialog({ title: 'Insert a value', primary: 'Insert', many: false, need: 'Choose one.', placeholder: 'Search values and data points…', empty: 'Nothing matches.', label: 'Values',
    items: [...own, ...folders], open: [...own, ...(list.length <= FEW ? folders : [])].map((f) => f.id), sort: false });
  if (!got?.length) return null;
  const { id } = got[0];
  return shown.has(id) ? `{point:${shown.get(id)}}` : `{${id.split('\n')[1]}}`;
}

/**
 * One data point chosen in the one picker, a folder per connector and one for the internal ones, as { id, name, shown, kind, unit, value, text, source };
 * null when none was. `now`: the id chosen before; `fits(p)`: which are offered, `none` what is said where none does.
 * `use` ('rules', 'dashboard', 'overlay', 'pill', 'map'): only points that may be used so are offered (`mayUse`); with
 * 'map', a moving item, only objects whose type has it. With `many` several are ticked (a folder as a whole) and the list of
 * them is answered; `run(ids)` is what the dialog does before it closes, `title` and `primary` its words.
 */
export async function pickPoint(now = '', { fits = () => true, use = '', none = use === 'map' ? 'There is no data point that a map can show as a moving item yet. Make one under XRules.' : 'There are no data points yet. Make one under XRules.', many = false, title = 'Data point', primary, run } = {}) {
  let list;
  try { list = await readPoints(); } catch (e) { toast(e.message, { kind: 'bad' }); return null; }
  const usable = (p) => !use || mayUse(p.kind, use);
  list = list.filter((p) => (fits(p) && usable(p)) || String(p.id).toLowerCase() === now);
  if (!list.length) { toast(none, { kind: 'warn' }); return null; }
  const by = new Map(list.map((p) => [String(p.id).toLowerCase(), p]));
  const items = pointFolders(list);
  const open = items.filter((f) => list.length <= FEW || items.length === 1 || f.kids.some((k) => k.id === now)).map((f) => f.id);
  const chosen = (list) => list.map((c) => ({ ...by.get(c.id), id: c.id }));
  const got = await pickDialog({ title, primary, many, tickFolders: many, need: many ? 'Choose at least one.' : 'Choose one.', placeholder: 'Search data points…', empty: 'No data point matches.', label: 'Data points', picked: new Set(by.has(now) ? [now] : []), items, open, sort: false,
    run: run && ((ticked) => run(ticked.map((c) => by.get(c.id).id))) });
  if (!got?.length) return null;
  return many ? chosen(got) : chosen(got)[0];
}

const field = (label, value, more = {}) => h('ak-field', { label, value: String(value ?? ''), maxlength: '60', ...more });
export const onOff = (on, more = {}) => {
  const s = h('ak-switch', { checked: on ? true : null, ...more }, on ? 'On' : 'Off');
  s.addEventListener('change', () => { s.lastChild.textContent = s.checked ? 'On' : 'Off'; });
  return s;
};
/** What was typed as a number; a field left empty is none. */
function numberOf(el, empty) {
  const text = String(el.value ?? '').trim().replace(',', '.');
  if (!text) { if (empty) return undefined; throw new Error('A value is needed.'); }
  const n = Number(text);
  if (!Number.isFinite(n)) throw new Error('This is not a number.');
  return n;
}

/** What a change by hand sends: the name and the stamp as read, a unit for a number only, and the new value. */
const sent = (p, more) => ({ name: p.name, ...(kindOf(p) === 'number' ? { unit: p.unit || '' } : {}), modified: p.modified, ...more });

/** The dialog of a new point (`p` null) or of the name and unit of one. */
export async function editPoint(p) {
  if (!xpointsList()) await loadPoints(); // the object types come with the points
  const text = (label, value, more = {}) => h('ak-field', { label, value: String(value ?? ''), maxlength: '60', ...more });
  const name = text('Name', p?.name || '');
  const unit = text('Unit', p?.unit || '', { maxlength: '16' }); // the service's UNIT_MOST
  let kind = kindOf(p);
  // What a new point begins with, one field by its kind.
  const first = p ? {} : { number: text('Value', '0'), switch: onOff(false, { label: 'Value' }), text: text('Text', '', { maxlength: '200' }) };
  const unitRow = row('Unit', unit);
  const valueRows = Object.entries(first).map(([of, el]) => [of, row(of === 'text' ? 'Text' : 'Value', el)]);
  const seg = p ? null : h('ak-seg', { label: 'Kind', value: kind }, [...Object.entries(KIND_WORDS), ...pointTypes().map((t) => [t.kind, t.name])].map(([v, t]) => h('option', { value: v }, t)));
  // An object has one number per field of its type, also when it is changed; all empty: no value yet.
  const parts = pointTypes().flatMap((t) => t.fields.map((f, i) => {
    const was = p?.kind === t.kind && p.fields?.length ? String(p.fields[i]) : '';
    const el = text(f.name, was, { inputmode: 'decimal' });
    return { kind: t.kind, f, was, el, row: row(f.name, el) };
  }));
  /** What the fields of the chosen type say, as it is sent; undefined when nothing is to be sent. */
  const fieldsTyped = () => {
    const mine = parts.filter((x) => x.kind === kind);
    const typed = mine.map((x) => String(x.el.value ?? '').trim());
    if (p ? mine.every((x, i) => typed[i] === x.was) : typed.every((t) => !t)) return undefined;
    return mine.map(({ f }, i) => {
      const n = Number(typed[i].replace(',', '.'));
      if (!typed[i] || !(n >= f.min && n <= f.max)) throw new Error(limitSays(f));
      return n;
    });
  };
  // Shown and hidden, not drawn anew: what is pressed keeps the focus.
  const show = () => {
    unitRow.hidden = kind !== 'number';
    for (const [of, el] of valueRows) el.hidden = of !== kind;
    for (const x of parts) x.row.hidden = x.kind !== kind;
  };
  seg?.addEventListener('change', (e) => { kind = String(e.detail ?? seg.value); show(); });
  show();
  const body = h('div', { class: 'xr-register' }, sect(null, row('Name', name), seg ? row('Kind', seg) : null, unitRow, valueRows.map(([, el]) => el), parts.map((x) => x.row)));
  const done = await formDialog({ title: p ? `Data point “${p.name}”` : 'New data point', body, primary: { label: p ? 'Save' : 'Create', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    const u = kind === 'number' ? { unit: String(unit.value || '').trim() } : {};
    const fields = isObject(kind) ? fieldsTyped() : undefined;
    if (p) await put(`points/${p.id}`, { name: n, ...u, ...(fields ? { fields } : {}), modified: p.modified });
    else {
      const value = first[kind];
      let begins = {};
      if (isObject(kind)) begins = fields ? { fields } : {};
      else if (kind === 'switch') begins = { value: value.checked ? 1 : 0 };
      else if (kind === 'text') begins = { text: String(value.value ?? '') };
      else { const v = numberOf(value, true); if (v !== undefined) begins = { value: v }; }
      await post('points', { name: n, kind, ...u, ...begins });
    }
    await loadPoints();
  } } });
  if (done && !p) toast(`Created data point “${String(name.value).trim()}”`);
}

export async function setPointValue(p) {
  const value = field('Value', p.value);
  await formDialog({ title: `Value of “${p.name}”`, body: [value], primary: { label: 'Set', run: async () => {
    await put(`points/${p.id}`, sent(p, { value: numberOf(value, false) }));
    await loadPoints();
  } } });
}

export async function removePoint(p) {
  let shown = []; // the dashboards and maps that showed it, as the service says after it is deleted
  const path = p.source ? `connectors/${p.source.connector}/points/${p.id}` : `points/${p.id}`; // one of a connector is deleted there
  const ok = await confirmDialog('Its value is lost.', { title: `Delete data point “${p.name}”?`, ok: 'Delete', danger: true, run: async () => { shown = (await del(path))?.shown || []; await loadPoints(); } });
  if (ok) toast(`Deleted data point “${p.name}”${shown.length ? `. It was shown on: ${shown.join(', ')}.` : ''}`);
}

/** A new point of the same kind and unit, with the value a new one has. */
async function duplicatePoint(p) {
  const name = freeName(`${p.name} copy`, xpointsList() || []);
  await working(`Duplicating “${p.name}”…`, async () => {
    await post('points', { name, kind: kindOf(p), ...(kindOf(p) === 'number' ? { unit: p.unit || '' } : {}) });
    await loadPoints();
  }, `Created data point “${name}”`);
}

/** What opens `editPoint`: of an object it changes the value too. */
const editWords = (kind) => (isObject(kind) ? 'Edit…' : 'Rename…');

/** The menu of a data point, in the table and in the tree. Each entry acts on the point as it is then: the list may be old. */
export function pointActions({ id, kind }) {
  const on = (run) => async () => {
    await loadPoints();
    const now = xpointsList()?.find((p) => p.id === id);
    if (now) await run(now);
    else toast(xpointsError() || POINT_GONE, { kind: 'bad' });
  };
  return [
    kindOf({ kind }) === 'number' && { label: 'Set value…', icon: 'tune', run: on(setPointValue) },
    { label: editWords(kind), icon: 'edit', run: on(editPoint) },
    { label: 'Duplicate', icon: 'copy', run: on(duplicatePoint) },
    { label: 'Delete…', icon: 'trash', danger: true, run: on(removePoint) },
  ];
}

/** `told(points)` hears every change of the list. */
export function pointsView({ told }) {
  let marked = ''; // the id the key of the page names
  let seek = false; // its row is still to be scrolled into view
  let term = '';
  let field = null; // the search field of the page actions
  let stored = storedIds(); // those whose values are kept, marked beside their name
  const rows = new Map(); // id → its row of the table: what each column is sorted by
  const cells = new Map(); // id → { show(point), changed }
  const points = () => xpointsList() || [];
  const internal = () => points().filter((p) => !p.source); // those of a connector are on its page

  const changedAt = (p) => when(p.changed || p.modified) || '';
  const valueOf = (p) => (isObject(p.kind) ? valueWords(p) : kindOf(p) === 'text' ? p.text || '' : Number(p.value ?? 0));

  async function change(p, more) {
    try { await put(`points/${p.id}`, sent(p, more)); } catch (e) { toast(e.message, { kind: 'bad' }); }
    await loadPoints();
  }

  /** The control of a value: { el, show(point) } after the socket told a new one. */
  function valueCell(p) {
    const kind = kindOf(p);
    if (kind === 'switch') {
      const s = onOff(p.value, { 'aria-label': `Value of ${p.name}` });
      s.addEventListener('change', () => change(p, { value: s.checked ? 1 : 0 }));
      return { el: s, show: (now) => { s.checked = !!now.value; s.lastChild.textContent = now.value ? 'On' : 'Off'; } };
    }
    if (kind === 'text') {
      const f = h('ak-field', { class: 'xr-textval', value: p.text || '', maxlength: '200', 'aria-label': `Value of ${p.name}` });
      f.addEventListener('change', () => { const text = String(f.value ?? ''); if (text !== (p.text || '')) change(p, { text }); });
      // Not under somebody's hands: what is being typed stays.
      return { el: f, show: (now) => { if (!f.contains(document.activeElement)) f.value = now.text || ''; } };
    }
    const words = h('span', {}, valueWords(p));
    return { el: words, show: (now) => { words.textContent = valueWords(now); } };
  }

  const cellsOf = (id) => cells.get(String(id)) || cells.set(String(id), {}).get(String(id));
  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Data points', sort: kept(SORT) || 'name' });
  table.columns = [
    // The mark is in the cell, so that it stays when the table draws itself anew in another order.
    { key: 'name', label: 'Name', width: '30%', sort: true, render: ({ p }) => {
      const name = h('span', { class: p.id === marked ? 'xr-marked' : null, 'data-tip': p.name }, p.name);
      return stored.has(String(p.id).toLowerCase()) ? h('span', {}, name, storedMark()) : name; // the table takes one node
    } },
    { key: 'kind', label: 'Kind', sort: true },
    { key: 'value', label: 'Value', sort: true, render: ({ p }) => {
      const value = valueCell(p);
      cellsOf(p.id).show = value.show;
      return value.el;
    } },
    { key: 'changed', label: 'Last changed', sort: true, render: ({ p }) => {
      const changed = h('span', {}, changedAt(p));
      cellsOf(p.id).changed = changed;
      return changed;
    } },
    { key: 'id', label: '', align: 'end', render: ({ p }) => h('span', { class: 'xr-acts', dataset: { id: p.id } },
      kindOf(p) === 'number' ? h('button', { class: 'pill tiny', type: 'button', onclick: () => setPointValue(p) }, 'Set value…') : null,
      h('button', { class: 'pill tiny', type: 'button', onclick: () => editPoint(p) }, editWords(p.kind)),
      h('button', { class: 'pill tiny icon danger', type: 'button', 'data-tip': 'Delete', 'aria-label': `Delete ${p.name}`, onclick: () => removePoint(p) }, icon('trash'))) },
  ];
  table.addEventListener('sort', () => keep(SORT, table.getAttribute('sort') || ''));

  const body = h('div', {});
  const el = h('div', { class: 'xr-points' }, body);
  body.addEventListener('contextmenu', (e) => {
    if (e.target.closest('ak-field')) return; // the field keeps the browser's menu
    const id = e.target.closest('tbody tr')?.querySelector('[data-id]')?.dataset.id;
    const p = points().find((x) => x.id === id);
    if (!p) return;
    e.preventDefault();
    menuAt(e.clientX, e.clientY, pointActions(p), p.name);
  });

  function paint() {
    cells.clear();
    rows.clear();
    if (xpointsError()) return fill(body, h('ak-empty', { heading: xpointsError() }));
    if (!xpointsList()) return fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    if (!internal().length) {
      return fill(body, h('ak-empty', { heading: 'No data points yet' }, h('button', { class: 'pill small', type: 'button', onclick: () => editPoint(null) }, 'New data point')));
    }
    for (const p of internal().sort(byNameOf)) {
      if (matches(p.name, term)) rows.set(String(p.id), { p, id: p.id, name: p.name, kind: kindWords(kindOf(p)), value: valueOf(p), changed: Date.parse(p.changed || p.modified) });
    }
    if (body.firstChild !== table) fill(body, table);
    table.rows = [...rows.values()];
    show();
  }

  function show() {
    const row = seek ? body.querySelector('.xr-marked')?.closest('tr') : null;
    if (!row) return;
    seek = false;
    row.scrollIntoView({ block: 'nearest' });
  }

  const unlisten = whenXPointsChange(() => {
    if (!xpointsError()) {
      // The marked one was deleted: the key names no point any more.
      if (marked && !points().some((p) => p.id === marked)) { marked = ''; rekey('xrules/points'); }
      told(points());
    }
    paint();
  });

  // Drawn anew only when another one is stored: the counts of the store move all the time.
  const unmarked = whenXStorageChange(() => {
    const now = storedIds();
    if (String([...now]) === String([...stored])) return;
    stored = now;
    paint();
  });

  paint();
  return {
    el,
    load() {
      loadPoints();
      loadStorage();
    },
    /** The search for the page actions, empty each time it is put there. */
    finder() {
      term = '';
      paint(); // else the table stays filtered under an empty box
      field = h('ak-field', { type: 'search', placeholder: 'Search data points…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
      return findToggle(field, 'Search data points');
    },
    /** Marks the row of a point and scrolls it into view; '' marks none. */
    mark(id) {
      marked = id;
      seek = !!id;
      if (id && term) { term = ''; field.value = ''; } // the one that is opened is not left out by the search
      paint();
    },
    /** The values as the socket tells them, a number or { value, text } each: only the cells that moved are written. */
    values(map) {
      let unknown = false;
      for (const [id, v] of Object.entries(map || {})) {
        const p = points().find((x) => String(x.id) === id);
        if (!p) { unknown = true; continue; }
        // An object comes as its numbers, of a connector as { fields, state }.
        const now = Array.isArray(v) ? { value: p.value, text: p.text, fields: v, state: p.state } : v !== null && typeof v === 'object' ? { value: v.value ?? p.value, text: v.text ?? p.text, state: v.state ?? p.state, since: v.since, ...(v.fields ? { fields: v.fields } : {}) } : typeof v === 'string' ? { value: p.value, text: v } : { value: v, text: p.text };
        const same = p.value === now.value && p.text === now.text && (!now.fields || String(now.fields) === String(p.fields));
        if (same && p.state === now.state) continue;
        Object.assign(p, now);
        if (!same) p.changed = new Date().toISOString(); // another state alone is no change
        // The rows keep their places until the table is drawn or sorted anew.
        const row = rows.get(id);
        if (row) Object.assign(row, { value: valueOf(p), changed: Date.parse(p.changed) });
        const c = cells.get(id);
        if (c) { c.show?.(p); if (c.changed) c.changed.textContent = changedAt(p); }
      }
      // One that is new, or one that is gone (all of them are told).
      if (xpointsList() && (unknown || Object.keys(map || {}).length < points().length)) loadPoints();
    },
    stop() {
      unlisten();
      unmarked();
    },
  };
}
