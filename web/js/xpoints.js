// XRules, the data points: numbers the service keeps, which rules count with and compare. A table with their values as
// the socket of the page tells them.
import { h, fill, when, toast, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { formDialog, confirmDialog } from './ui.js';

const written = (v) => Number(v ?? 0).toLocaleString(undefined, { maximumFractionDigits: 6 });
const field = (label, value, more = {}) => h('ak-field', { label, value: String(value ?? ''), maxlength: '60', ...more });
/** What was typed as a number; a field left empty is none. */
function numberOf(el, empty) {
  const text = String(el.value ?? '').trim().replace(',', '.');
  if (!text) { if (empty) return undefined; throw new Error('A value is needed.'); }
  const n = Number(text);
  if (!Number.isFinite(n)) throw new Error('This is not a number.');
  return n;
}

/** `told(points)` hears every change of the list. */
export function pointsView({ told }) {
  let points = [];
  let error = '';
  let loaded = false;
  let gone = false;
  let asked = 0;
  const cells = new Map(); // id → { value, changed }

  const body = h('div', {});
  const el = h('div', { class: 'xr-points' },
    h('div', { class: 'xr-head' }, h('p', { class: 'sec grow' }, 'A number the service keeps. Rules count with it and compare it.'),
      h('button', { class: 'pill primary small', type: 'button', onclick: () => edit(null) }, 'New data point')),
    body);

  const changedAt = (p) => when(p.changed || p.modified) || '';
  const valueText = (p) => `${written(p.value)}${p.unit ? ` ${p.unit}` : ''}`;

  function paint() {
    cells.clear();
    if (error) return fill(body, h('ak-empty', { heading: error }));
    if (!loaded) return fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    if (!points.length) return fill(body, h('ak-empty', { heading: 'No data points yet' }));
    return fill(body, h('div', { class: 'matrix-wrap' }, h('table', { class: 'matrix xr-table' },
      h('thead', {}, h('tr', {}, h('th', {}, 'Name'), h('th', {}, 'Value'), h('th', {}, 'Last changed'), h('th', {}, h('span', { class: 'xr-live' }, 'Actions')))),
      h('tbody', {}, points.map((p) => {
        const value = h('td', {}, valueText(p));
        const changed = h('td', { class: 'sec' }, changedAt(p));
        cells.set(String(p.id), { value, changed });
        return h('tr', {}, h('th', { title: p.name }, p.name), value, changed, h('td', { class: 'xr-acts' },
          h('button', { class: 'pill tiny', type: 'button', onclick: () => setValue(p) }, 'Set value…'),
          h('button', { class: 'pill tiny', type: 'button', onclick: () => edit(p) }, 'Rename…'),
          h('button', { class: 'pill tiny', type: 'button', onclick: () => remove(p) }, 'Delete…')));
      })))));
  }

  async function load() {
    const mine = ++asked;
    try {
      const r = await get('points');
      if (gone || mine !== asked) return;
      points = (r.points || []).sort(byNameOf);
      error = '';
      loaded = true;
      told(points);
    } catch (e) {
      if (gone || mine !== asked) return;
      error = e.message;
    }
    paint();
  }

  async function edit(p) {
    const name = field('Name', p?.name || '');
    const unit = field('Unit', p?.unit || '', { maxlength: '20' });
    const value = p ? null : field('Value', '0');
    const done = await formDialog({ title: p ? `Data point “${p.name}”` : 'New data point', body: [name, unit, value], primary: { label: p ? 'Save' : 'Create', run: async () => {
      const n = String(name.value || '').trim();
      if (!n) throw new Error('A name is needed.');
      const u = String(unit.value || '').trim();
      const v = value ? numberOf(value, true) : undefined;
      if (p) await put(`points/${p.id}`, { name: n, unit: u, modified: p.modified });
      else await post('points', { name: n, unit: u, ...(v === undefined ? {} : { value: v }) });
      await load();
    } } });
    if (done && !p) toast(`Created data point “${String(name.value).trim()}”`);
  }

  async function setValue(p) {
    const value = field('Value', p.value);
    await formDialog({ title: `Value of “${p.name}”`, body: [value], primary: { label: 'Set', run: async () => {
      const v = numberOf(value, false);
      await put(`points/${p.id}`, { name: p.name, unit: p.unit || '', modified: p.modified, value: v });
      await load();
    } } });
  }

  async function remove(p) {
    const ok = await confirmDialog('Its value is lost.', { title: `Delete data point “${p.name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`points/${p.id}`); await load(); } });
    if (ok) toast(`Deleted data point “${p.name}”`);
  }

  paint();
  return {
    el,
    load,
    points: () => points,
    /** The values as the socket tells them: only the cells that moved are written. */
    values(map) {
      let unknown = false;
      for (const [id, v] of Object.entries(map || {})) {
        const p = points.find((x) => String(x.id) === id);
        if (!p) { unknown = true; continue; }
        if (p.value === v) continue;
        p.value = v;
        p.changed = Date.now();
        const c = cells.get(id);
        if (c) { c.value.textContent = valueText(p); c.changed.textContent = changedAt(p); }
      }
      if (unknown && loaded) load();
    },
    stop() { gone = true; },
  };
}
