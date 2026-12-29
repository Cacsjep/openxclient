// XRules, the data points: numbers, on/off values and texts the service keeps, which rules change and compare. A table with
// their values as the socket of the page tells them, changed by hand there, and what is done to one from the table and the
// tree (xstore.js has the list). Dashboards and maps show them too: the words of a value and the choice of one are here.
import { h, fill, when, toast } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt, working } from './ui.js';
import { pickDialog } from './picker.js';
import { rekey } from './nav.js';
import { readPoints, loadPoints, xpointsList, xpointsError, whenXPointsChange, freeName } from './xstore.js';

export const POINT_GONE = 'This data point is gone.';
/** A value with as many decimals as asked for, else with those it has (six at most). */
export const numberWords = (v, decimals = null) => Number(v ?? 0).toLocaleString(undefined, decimals === null ? { maximumFractionDigits: 6 } : { minimumFractionDigits: decimals, maximumFractionDigits: decimals });
export const kindOf = (p) => (p?.kind === 'switch' || p?.kind === 'text' ? p.kind : 'number');
export const KIND_WORDS = { number: 'Number', switch: 'On or off', text: 'Text' };
/** A value in words: a number with its unit, "On" or "Off", the text (a dash when it is empty). */
export function valueWords(p) {
  if (kindOf(p) === 'switch') return p.value ? 'On' : 'Off';
  if (kindOf(p) === 'text') return p.text || '–';
  return `${numberWords(p.value)}${p.unit ? ` ${p.unit}` : ''}`;
}
/** The points of an answer by their id, of the list (`points`) as of the values of one dashboard or map. */
export const pointsById = (answer) => new Map((Array.isArray(answer?.points) ? answer.points.map((p) => [p.id, p]) : Object.entries(answer?.points || {})).map(([id, p]) => [String(id).toLowerCase(), p]));

/** One data point chosen from the list, as { id, name, kind, unit, value, text }; null when none was. `now`: the id chosen before. */
export async function pickPoint(now = '') {
  let list;
  try { list = await readPoints(); } catch (e) { toast(e.message, { kind: 'bad' }); return null; }
  if (!list.length) { toast('There are no data points yet. Make one under XRules.', { kind: 'warn' }); return null; }
  const by = new Map(list.map((p) => [String(p.id).toLowerCase(), p]));
  const got = await pickDialog({ title: 'Data point', many: false, need: 'Choose one.', placeholder: 'Search data points…', empty: 'No data point matches.', label: 'Data points', picked: new Set(by.has(now) ? [now] : []),
    items: [...by].map(([id, p]) => ({ id, name: p.name, sub: valueWords(p), icon: 'database' })) });
  return got?.length ? { ...by.get(got[0].id), id: got[0].id } : null;
}

const field = (label, value, more = {}) => h('ak-field', { label, value: String(value ?? ''), maxlength: '60', ...more });
const onOff = (on, more = {}) => {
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
  const name = field('Name', p?.name || '');
  const unit = field('Unit', p?.unit || '', { maxlength: '20' });
  let kind = kindOf(p);
  let value = null; // what the new point begins with, by its kind
  const rest = h('div', { class: 'dash-col dash-gap' });
  const seg = p ? null : h('ak-seg', { label: 'Kind', value: kind }, Object.entries(KIND_WORDS).map(([v, t]) => h('option', { value: v }, t)));
  const draw = () => {
    value = p ? null : kind === 'number' ? field('Value', '0') : kind === 'text' ? field('Text', '', { maxlength: '200' }) : onOff(false, { 'aria-label': 'Value' });
    rest.replaceChildren(...[kind === 'number' ? unit : null, value].filter(Boolean));
  };
  seg?.addEventListener('change', (e) => { kind = String(e.detail ?? seg.value); draw(); });
  draw();
  const done = await formDialog({ title: p ? `Data point “${p.name}”` : 'New data point', body: [name, seg, rest].filter(Boolean), primary: { label: p ? 'Save' : 'Create', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    const u = kind === 'number' ? { unit: String(unit.value || '').trim() } : {};
    if (p) await put(`points/${p.id}`, { name: n, ...u, modified: p.modified });
    else {
      let first = {};
      if (kind === 'switch') first = { value: value.checked ? 1 : 0 };
      else if (kind === 'text') first = { text: String(value.value ?? '') };
      else { const v = numberOf(value, true); if (v !== undefined) first = { value: v }; }
      await post('points', { name: n, kind, ...u, ...first });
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
  const ok = await confirmDialog('Its value is lost.', { title: `Delete data point “${p.name}”?`, ok: 'Delete', danger: true, run: async () => { shown = (await del(`points/${p.id}`))?.shown || []; await loadPoints(); } });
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
    { label: 'Rename…', icon: 'edit', run: on(editPoint) },
    { label: 'Duplicate', icon: 'copy', run: on(duplicatePoint) },
    { label: 'Delete…', icon: 'trash', danger: true, run: on(removePoint) },
  ];
}

/** `told(points)` hears every change of the list. */
export function pointsView({ told }) {
  let marked = ''; // the id the key of the page names
  let seek = false; // its row is still to be scrolled into view
  const cells = new Map(); // id → { show(point), changed }
  const points = () => xpointsList() || [];

  const body = h('div', {});
  const el = h('div', { class: 'xr-points' },
    h('div', { class: 'xr-head' }, h('p', { class: 'sec grow' }, 'Numbers, on or off, and texts the service keeps. Rules change and compare them.')),
    body);
  body.addEventListener('contextmenu', (e) => {
    if (e.target.closest('ak-field')) return; // the field keeps the browser's menu
    const id = e.target.closest('tr[data-id]')?.dataset.id;
    const p = points().find((x) => x.id === id);
    if (!p) return;
    e.preventDefault();
    menuAt(e.clientX, e.clientY, pointActions(p), p.name);
  });

  const changedAt = (p) => when(p.changed || p.modified) || '';

  async function change(p, more) {
    try { await put(`points/${p.id}`, sent(p, more)); } catch (e) { toast(e.message, { kind: 'bad' }); }
    await loadPoints();
  }

  /** The cell of a value: { el, show(point) } after the socket told a new one. */
  function valueCell(p) {
    const kind = kindOf(p);
    if (kind === 'switch') {
      const s = onOff(p.value, { 'aria-label': `Value of ${p.name}` });
      s.addEventListener('change', () => change(p, { value: s.checked ? 1 : 0 }));
      return { el: h('td', {}, s), show: (now) => { s.checked = !!now.value; s.lastChild.textContent = now.value ? 'On' : 'Off'; } };
    }
    if (kind === 'text') {
      const f = h('ak-field', { class: 'xr-textval', value: p.text || '', maxlength: '200', 'aria-label': `Value of ${p.name}` });
      f.addEventListener('change', () => { const text = String(f.value ?? ''); if (text !== (p.text || '')) change(p, { text }); });
      // Not under somebody's hands: what is being typed stays.
      return { el: h('td', {}, f), show: (now) => { if (!f.contains(document.activeElement)) f.value = now.text || ''; } };
    }
    const words = h('td', {}, valueWords(p));
    return { el: words, show: (now) => { words.textContent = valueWords(now); } };
  }

  function paint() {
    cells.clear();
    if (xpointsError()) return fill(body, h('ak-empty', { heading: xpointsError() }));
    if (!xpointsList()) return fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    if (!points().length) return fill(body, h('ak-empty', { heading: 'No data points yet' }));
    fill(body, h('div', { class: 'matrix-wrap' }, h('table', { class: 'matrix xr-table' },
      h('thead', {}, h('tr', {}, h('th', {}, 'Name'), h('th', {}, 'Kind'), h('th', {}, 'Value'), h('th', {}, 'Last changed'), h('th', {}, h('span', { class: 'xr-live' }, 'Actions')))),
      h('tbody', {}, points().map((p) => {
        const value = valueCell(p);
        const changed = h('td', { class: 'sec' }, changedAt(p));
        cells.set(String(p.id), { show: value.show, changed });
        return h('tr', { class: p.id === marked ? 'focus' : null, dataset: { id: p.id } }, h('th', { title: p.name }, p.name), h('td', { class: 'sec' }, KIND_WORDS[kindOf(p)]), value.el, changed, h('td', { class: 'xr-acts' },
          kindOf(p) === 'number' ? h('button', { class: 'pill tiny', type: 'button', onclick: () => setPointValue(p) }, 'Set value…') : null,
          h('button', { class: 'pill tiny', type: 'button', onclick: () => editPoint(p) }, 'Rename…'),
          h('button', { class: 'pill tiny', type: 'button', onclick: () => removePoint(p) }, 'Delete…')));
      })))));
    show();
  }

  function show() {
    const row = seek ? body.querySelector('tr.focus') : null;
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

  paint();
  return {
    el,
    load: loadPoints,
    /** Marks the row of a point and scrolls it into view; '' marks none. */
    mark(id) {
      marked = id;
      seek = !!id;
      paint();
    },
    /** The values as the socket tells them, a number or { value, text } each: only the cells that moved are written. */
    values(map) {
      let unknown = false;
      for (const [id, v] of Object.entries(map || {})) {
        const p = points().find((x) => String(x.id) === id);
        if (!p) { unknown = true; continue; }
        const now = v !== null && typeof v === 'object' ? { value: v.value ?? p.value, text: v.text ?? p.text } : typeof v === 'string' ? { value: p.value, text: v } : { value: v, text: p.text };
        if (p.value === now.value && p.text === now.text) continue;
        Object.assign(p, now);
        p.changed = Date.now();
        const c = cells.get(id);
        if (c) { c.show(p); c.changed.textContent = changedAt(p); }
      }
      // One that is new, or one that is gone (all of them are told).
      if (xpointsList() && (unknown || Object.keys(map || {}).length < points().length)) loadPoints();
    },
    stop: unlisten,
  };
}
