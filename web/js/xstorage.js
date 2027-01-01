// XRules, the page Data storage: which data points keep their values over time and how often, how full the store is, and
// its two limits. Every write answers the store as it is then, and names the `rev` it was made on (xstore.js has the store).
import { h, fill, when, toast, matches, findToggle, kept, keep, bytes, plural, byNameOf } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt, shareBar } from './ui.js';
import { go } from './nav.js';
import { loadStorage, takeStorage, xstorage, xstorageError, whenXStorageChange, storedIds, loadPoints, xpointsList, xpointsError, whenXPointsChange, shownName } from './xstore.js';
import { kindWords } from './xwords.js';
import { pickPoint, kindOf } from './xpoints.js';
import { row, sect } from './xnode.js';

const SORT = 'oxc.sort.xrules.storage';
const MB = 1048576;
const DAY = 86400000;
const lower = (s) => String(s).toLowerCase();

/** How often a value is kept, in words; 0 is every change. */
function keepWords(s) {
  if (!s) return 'On change';
  for (const [size, one] of [[3600, 'hour'], [60, 'minute'], [1, 'second']]) {
    if (s % size === 0) return s === size ? `Every ${one}` : `Every ${s / size} ${one}s`;
  }
  return `Every ${s} seconds`;
}

/** Sends a write and takes the state it answers; after a refusal the state is read again, as somebody else may have changed it. */
async function write(send) {
  try {
    takeStorage(await send());
  } catch (e) {
    await loadStorage();
    throw e;
  }
}

/** "Add data points…": many at once in the one picker, those stored already left out. */
export async function addStored() {
  await loadStorage();
  const s = xstorage();
  if (!s || xstorageError()) { toast(xstorageError(), { kind: 'bad' }); return; }
  if (s.points.length >= s.most) { toast(`${s.most} data points are stored already. Remove one to add another.`, { kind: 'warn' }); return; }
  const stored = storedIds();
  let added = 0;
  await pickPoint('', {
    many: true,
    title: 'Add data points',
    primary: 'Add',
    fits: (p) => !stored.has(lower(p.id)),
    none: s.points.length ? 'Every data point is stored already.' : 'There are no data points yet. Make one under XRules.',
    run: async (ids) => {
      await write(() => post('xrules/storage/points', { rev: xstorage()?.rev, ids }));
      added = ids.length;
    },
  });
  if (added) toast(`Added ${plural(added, 'data point')} to the storage`);
}

async function removeStored(id, name) {
  const send = (history) => write(() => del(`xrules/storage/points/${encodeURIComponent(id)}?rev=${encodeURIComponent(xstorage()?.rev)}&history=${history}`));
  const how = await formDialog({
    title: `Remove “${name}” from the storage?`,
    enter: false,
    body: h('p', { class: 'ak-ask' }, 'What was stored can stay until the limits remove it, or be deleted now.'),
    primary: { label: 'Remove and keep values', run: () => send('keep') },
    remove: { label: 'Remove and delete values', run: () => send('delete') },
  });
  if (how) toast(how === 'removed' ? `Removed “${name}” from the storage and deleted its values` : `Removed “${name}” from the storage`);
}

/** The two limits. One below what is stored deletes the oldest: asked first, and the service takes it only confirmed. */
function limitsDialog() {
  const s = xstorage();
  if (!s) return;
  const { rev } = s; // of the limits as shown: a change by somebody else meanwhile is not written over
  const gb = (mb) => Math.round((mb / 1024) * 100) / 100;
  const size = h('ak-number', { value: gb(s.maxMb), min: gb(s.mbLeast), max: gb(s.mbMost), step: 0.5, unit: 'GB', 'aria-label': 'Size at most' });
  const days = h('ak-number', { value: s.days, min: 1, max: s.daysMost, step: 1, unit: 'days', 'aria-label': 'Kept at most' });
  formDialog({ title: 'Limits', body: h('div', { class: 'xr-register' }, sect(null, row('Size at most', size), row('Kept at most', days))), primary: { label: 'Save', run: async () => {
    const typed = Number(size.value);
    // A size that was not touched stays as stored, whatever the rounding to GB made of it.
    const maxMb = typed === gb(s.maxMb) ? s.maxMb : Math.round(typed * 1024);
    const kept = Number(days.value);
    if (!(maxMb >= s.mbLeast && maxMb <= s.mbMost)) throw new Error(`The size is from ${bytes(s.mbLeast * MB)} to ${bytes(s.mbMost * MB)}.`);
    if (!Number.isInteger(kept) || kept < 1 || kept > s.daysMost) throw new Error(`The time is from 1 to ${s.daysMost} days.`);
    const send = (confirm) => put('xrules/storage', { rev, maxMb, days: kept, confirm });
    try {
      takeStorage(await send(false));
    } catch (e) {
      await loadStorage();
      const below = maxMb * MB < s.bytes || (!!s.since && Date.now() - s.since > kept * DAY);
      const asks = xstorage()?.rev === rev && e.status < 500 && (e.body?.needsConfirm || below);
      if (!asks) throw e;
      // The refusal says that nothing was confirmed: as a question it says what would go.
      return confirmDialog(e.message.replace(/, and that was not confirmed\. Nothing was changed\.$/, '.'), { title: 'Delete the oldest stored values?', ok: 'Delete the oldest', danger: true, run: () => write(() => send(true)) });
    }
    return true;
  } } });
}

export function storageView() {
  let term = '';
  let field = null; // the search field of the page actions
  let shown = ''; // what the rows were last drawn from
  let writes = Promise.resolve(); // one after another: each names the `rev` the one before answered
  const cells = new Map(); // id → its select
  const rows = new Map(); // id → its row of the table
  const entries = () => xstorage()?.points || [];

  /** The stored points with what the list of data points says of them. */
  function listed() {
    const known = new Map((xpointsList() || []).map((p) => [lower(p.id), p]));
    return entries().map((e) => {
      const p = known.get(lower(e.id));
      const name = p ? shownName(p) : e.name;
      const key = !p ? '' : p.source ? `xrules/connectors/${p.source.connector}/${p.id}` : `xrules/points/${p.id}`;
      // A switch or a text is stored at every change, whatever is chosen.
      const fixed = ['switch', 'text'].includes(kindOf(e));
      return { e, id: e.id, key, name, kind: kindWords(kindOf(e)), fixed, every: fixed ? 0 : e.every, values: e.values, oldest: e.oldest };
    }).sort(byNameOf);
  }

  function setEvery(id, select) {
    const every = Number(select.value);
    writes = writes.then(async () => {
      try {
        await write(() => put(`xrules/storage/points/${encodeURIComponent(id)}`, { rev: xstorage()?.rev, every }));
      } catch (e) {
        toast(e.message, { kind: 'bad' });
        const now = entries().find((x) => x.id === id);
        if (now) select.value = String(now.every);
      }
    });
  }

  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Stored data points', sort: kept(SORT) || 'name' });
  table.columns = [
    { key: 'name', label: 'Data point', width: '30%', sort: true, render: ({ key, name }) => (key
      ? h('button', { class: 'link', type: 'button', 'data-tip': name, onclick: () => go(key) }, name)
      : h('span', { 'data-tip': name }, name)) },
    { key: 'kind', label: 'Kind', sort: true },
    { key: 'every', label: 'Keep', sort: true, render: ({ e, name, fixed, every }) => {
      const choices = [...new Set([0, ...(xstorage()?.choices || []), every])].sort((a, b) => a - b);
      const select = h('ak-select', { class: 'xr-keep', value: String(every), disabled: fixed || null, 'aria-label': `Keep of ${name}`, dataset: { keep: e.id } },
        choices.map((c) => h('option', { value: String(c) }, keepWords(c))));
      select.addEventListener('change', () => setEvery(e.id, select));
      cells.set(e.id, select);
      return select;
    } },
    { key: 'values', label: 'Stored', sort: true, render: ({ values }) => (values === null || values === undefined ? '–' : values.toLocaleString()) },
    { key: 'oldest', label: 'Oldest value', sort: true, render: ({ oldest }) => (oldest ? when(oldest) : '–') },
    { key: 'id', label: '', align: 'end', render: ({ id, name }) => h('span', { class: 'xr-acts', dataset: { id } },
      h('button', { class: 'pill tiny', type: 'button', 'aria-label': `Remove ${name}`, onclick: () => removeStored(id, name) }, 'Remove…')) },
  ];
  table.addEventListener('sort', () => keep(SORT, table.getAttribute('sort') || ''));

  const head = h('div', { class: 'xr-store' });
  const body = h('div', {});
  const el = h('div', { class: 'xr-points xr-connectors xr-storage' }, head, body);
  body.addEventListener('contextmenu', (e) => {
    const id = e.target.closest('tbody tr')?.querySelector('[data-id]')?.dataset.id;
    const r = rows.get(id);
    if (!r) return;
    e.preventDefault();
    menuAt(e.clientX, e.clientY, [{ label: 'Remove…', icon: 'trash', danger: true, run: () => removeStored(r.id, r.name) }], r.name);
  });

  const adder = h('button', { class: 'pill primary', type: 'button', onclick: () => addStored() }, 'Add data points…');

  function paintHead(s) {
    head.hidden = !s;
    if (!s) return;
    const cap = s.maxMb * MB;
    const free = Math.max(0, cap - s.bytes);
    const sign = JSON.stringify([s.bytes, s.maxMb, s.days, s.since]);
    // Drawn only when it moved: a press whose target is replaced gets no click.
    if (head.dataset.sign === sign) return;
    head.dataset.sign = sign;
    fill(head, h('span', {}, `${bytes(s.bytes)} of ${bytes(cap)}`),
      shareBar([[s.bytes, 'fill', 'Stored', bytes(s.bytes)], [free, '', 'Free', bytes(free)]]),
      h('span', { class: 'sec' }, [s.since ? `since ${when(s.since, 'date')}` : null, `kept ${plural(s.days, 'day')} at most`].filter(Boolean).join(' · ')),
      h('button', { class: 'pill small', type: 'button', onclick: limitsDialog }, 'Limits…'));
  }

  function paint() {
    const s = xstorage();
    const error = xstorageError() || xpointsError();
    const full = !!s && s.points.length >= s.most;
    adder.disabled = !s || !!error || full;
    if (full) adder.dataset.tip = `${s.most} data points are stored already. Remove one to add another.`; else delete adder.dataset.tip;
    paintHead(error ? null : s);
    if (error || !s || !xpointsList()) {
      shown = '';
      return fill(body, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    }
    if (!s.points.length) {
      shown = '';
      return fill(body, h('ak-empty', { heading: 'No data points are stored' }, h('button', { class: 'pill small', type: 'button', onclick: () => addStored() }, 'Add data points…')));
    }
    const all = listed().filter((r) => matches(`${r.name} ${r.kind}`, term));
    // Another Keep alone is written into its select: a table drawn anew would take the focus from it.
    const sign = JSON.stringify([s.choices, all.map((r) => [r.id, r.key, r.name, r.kind, r.values, r.oldest])]);
    if (sign === shown && body.firstChild === table) {
      for (const r of all) {
        const was = rows.get(r.id);
        if (was) Object.assign(was, { e: r.e, every: r.every });
        const select = cells.get(r.id);
        if (select) select.value = String(r.every);
      }
      return undefined;
    }
    shown = sign;
    const held = body.contains(document.activeElement) ? document.activeElement.closest('[data-keep]')?.dataset.keep : '';
    cells.clear();
    rows.clear();
    for (const r of all) rows.set(r.id, r);
    if (body.firstChild !== table) fill(body, table);
    table.rows = all;
    if (held) queueMicrotask(() => cells.get(held)?.button?.focus());
    return undefined;
  }

  const unlisten = [
    whenXStorageChange(paint),
    whenXPointsChange(() => {
      // A stored data point that was deleted took its history with it: the store is read again.
      const known = new Set((xpointsList() || []).map((p) => lower(p.id)));
      if (!el.isConnected) return;
      if (!xpointsError() && xpointsList() && entries().some((e) => !known.has(lower(e.id)))) loadStorage();
      paint();
    }),
  ];

  paint();
  return {
    el,
    adder,
    load() {
      loadStorage();
      loadPoints();
    },
    /** The search for the page actions, empty each time it is put there. */
    finder() {
      term = '';
      paint(); // else the table stays filtered under an empty box
      field = h('ak-field', { type: 'search', placeholder: 'Search data points…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
      return findToggle(field, 'Search data points');
    },
    stop() {
      for (const off of unlisten) off();
    },
  };
}
