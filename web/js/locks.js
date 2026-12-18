// Evidence locks of cameras on the timelines of the Archive (AGENTS.md 4.5, 6.13): read with the rows, shown on a card under the
// pointer, set for the span of the export marks (or a span typed) and lifted in a dialog. Milestone decides with the user's own
// login; the service asks the rights of each camera first and says them per camera (`may`), so the page offers only what will be taken.
import { h, toast, when, matches, ic } from './util.js';
import { get, post, del } from './api.js';
import { formDialog, momentField } from './ui.js';
import { onReset } from './state.js';

const MINUTE = 60000;
const DAY = 86400000;

/** The evidence locks of some cameras that touch a span: { list (one entry per camera row it holds), may: camera → {add, delete} }. */
let cutSaid = false; // said once a user: the service read the newest 5000 locks and stopped there
onReset(() => { cutSaid = false; });
export async function readLocks(ids, from, to) {
  const got = await get(`locks?cameras=${ids.map(encodeURIComponent).join(',')}&from=${Math.round(from)}&to=${Math.round(to)}`);
  if (got.cut && !cutSaid) { cutSaid = true; toast('These cameras have more evidence locks than are read at once. Older ones may be missing on the timeline.', { kind: 'warn' }); }
  const may = new Map(Object.entries(got.may || {}).map(([id, m]) => [id.toLowerCase(), m]));
  const list = [];
  for (const l of got.locks || []) for (const c of l.cameras || []) list.push({ ...l, kind: 'lock', camera: String(c).toLowerCase(), at: l.begin });
  return { list, may };
}

const spanText = (a, z) => { const day = when(a, 'date'); return `${day} ${when(a, 'time')} – ${when(z, 'date') === day ? '' : `${when(z, 'date')} `}${when(z, 'time')}`; };
const keptText = (l) => (l.until ? `Kept until ${when(l.until)}` : 'Kept until it is lifted');

/** The card of an evidence lock under the pointer: header, its time, how long it is kept, what is written in it, who set it. */
export function lockCard(l, camera) {
  return h('div', { class: 'tl-card', role: 'tooltip' },
    h('b', {}, l.header || 'Evidence lock'),
    h('div', { class: 'sec' }, [camera, spanText(l.begin, l.end)].filter(Boolean).join(' · ')),
    h('div', { class: 'sec' }, keptText(l)),
    l.description ? h('div', { class: 'tl-card-text' }, l.description) : null,
    l.user ? h('div', { class: 'sec' }, l.user) : null);
}

/**
 * The evidence locks of the cameras played, newest first, in a dialog (owner's wish, 2026-12-18): a row each with header, span,
 * cameras, how long it is kept and who set it; a search from nine on; a press closes it and hands the lock to `go`.
 * `nameOf(id)` names a camera.
 */
export function lockList({ locks, nameOf, go }) {
  const MOST = 200;
  const camerasOf = (l) => (l.cameras || []).map(nameOf).join(', ');
  const rows = h('div', { class: 'el-list', role: 'list' });
  const more = h('p', { class: 'sec' });
  const find = locks.length > 8 ? h('ak-field', { type: 'search', placeholder: 'Search evidence locks', 'aria-label': 'Search evidence locks' }) : null;
  const d = h('ak-dialog', { label: 'Evidence locks', class: 'wide' }, find, rows, more, h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true }, 'Close'));
  const draw = () => {
    const q = find?.value.trim() || '';
    const shown = locks.filter((l) => !q || matches([l.header, l.description, camerasOf(l), l.user].filter(Boolean).join(' '), q));
    rows.replaceChildren(...shown.slice(0, MOST).map((l) => {
      const parts = [l.header || 'Evidence lock', spanText(l.begin, l.end), camerasOf(l), [keptText(l), l.user].filter(Boolean).join(' · ')];
      return h('button', { class: 'el-row', type: 'button', role: 'listitem', 'data-tip': [...parts, l.description].filter(Boolean).join('\n'), onclick: () => { d.close(); go(l); } },
        h('span', { class: 'el-row-ic', prop: { innerHTML: ic('lock') } }),
        h('span', { class: 'el-row-text' }, h('b', {}, parts[0]), h('span', {}, parts[1]), h('span', { class: 'sec' }, parts[2])));
    }));
    more.textContent = shown.length > MOST ? `${shown.length - MOST} more. Narrow the search to see them.` : shown.length ? '' : 'No evidence lock matches the search.';
  };
  find?.addEventListener('input', draw);
  draw();
  d.addEventListener('close', (e) => { if (e.target === d) setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  d.open();
  return d;
}

/**
 * A new evidence lock: `cameras` [{id, name}] that may be locked (the first is ticked), `from` and `to` the span shown first.
 * Resolves to 'saved' or ''.
 */
export async function lockDialog({ cameras, from, to }) {
  const ticks = cameras.map((c, i) => h('label', { class: 'el-cam' }, h('input', { type: 'checkbox', checked: i === 0, value: c.id }), h('span', {}, c.name)));
  const header = h('ak-field', { label: 'Header', value: '', maxlength: '100' });
  const text = h('ak-field', { label: 'Description', rows: '3', value: '', maxlength: '2000' });
  const begin = momentField({ label: 'From', value: Math.floor(from / 1000) * 1000 });
  const end = momentField({ label: 'To', value: Math.ceil(to / 1000) * 1000 });
  const forever = h('input', { type: 'checkbox', checked: true });
  const until = momentField({ label: 'Kept until', value: Date.now() + 30 * DAY, date: true });
  const untilBox = h('div', { hidden: true }, h('span', { class: 'cap' }, 'Kept until'), until);
  forever.addEventListener('change', () => { untilBox.hidden = forever.checked; });
  const body = h('div', { class: 'bm-form' },
    cameras.length > 1 ? h('div', { class: 'el-cams', role: 'group', 'aria-label': 'Cameras' }, ticks) : h('div', { class: 'sec' }, cameras[0]?.name || ''),
    header, text,
    h('div', { class: 'bm-span' }, h('div', {}, h('span', { class: 'cap' }, 'From'), begin), h('div', {}, h('span', { class: 'cap' }, 'To'), end)),
    h('label', { class: 'el-cam' }, forever, h('span', {}, 'Keep until it is lifted')),
    untilBox);
  const values = () => {
    const ids = cameras.length > 1 ? ticks.map((t) => t.querySelector('input')).filter((i) => i.checked).map((i) => i.value) : cameras.map((c) => c.id);
    if (!ids.length) throw new Error('Choose a camera.');
    if (!header.value.trim()) throw new Error('An evidence lock needs a header.');
    const [a, z] = [begin.value, end.value];
    if (!Number.isFinite(a) || !Number.isFinite(z)) throw new Error('Set both times.');
    if (z <= a) throw new Error('The end must be after the begin.');
    if (a > Date.now()) throw new Error('An evidence lock must begin in the past.');
    if (z - a > 31 * DAY) throw new Error('An evidence lock spans at most 31 days.');
    // A day to keep it until: the end of that day.
    const kept = forever.checked ? null : (Number.isFinite(until.value) ? until.value + DAY - 1 : NaN);
    if (Number.isNaN(kept) || (kept !== null && kept <= Date.now())) throw new Error('Choose a day after today to keep it until.');
    return { cameras: ids, header: header.value.trim(), description: text.value.trim(), begin: a, end: z, until: kept };
  };
  return formDialog({
    title: 'Lock evidence',
    body,
    enter: false,
    primary: { label: 'Lock', run: async () => { await post('locks', values()); } },
  });
}

/** An evidence lock as it is, with Lift where the user may. Resolves to 'removed' or ''. */
export async function lockView({ l, names, may = {} }) {
  const body = h('div', { class: 'bm-form' },
    h('div', { class: 'sec' }, [names, l.user].filter(Boolean).join(' · ')),
    h('div', {}, spanText(l.begin, l.end)),
    h('div', { class: 'sec' }, keptText(l)),
    l.description ? h('div', { class: 'tl-card-text' }, l.description) : null,
    may.delete ? h('p', { class: 'ak-ask' }, 'Lifting it lets Milestone delete these recordings when their retention time is over.') : null);
  const outcome = await formDialog({
    title: l.header || 'Evidence lock',
    body,
    cancel: null,
    primary: { label: 'Close', run: async () => {} },
    remove: may.delete ? { label: 'Lift', run: async () => { await del(`locks/${l.id}`); } } : null,
  });
  if (outcome === 'removed') toast(`Lifted evidence lock “${l.header}”`);
  return outcome === 'removed' ? outcome : '';
}

/** The span a new lock is shown with first: the export marks; one mark alone with a minute after or before it; else a minute before the time shown to a minute after. */
export const firstSpan = (marks, at) => {
  if (marks.from !== null && marks.to !== null) return { from: marks.from, to: marks.to };
  if (marks.from !== null) return { from: marks.from, to: Math.min(Date.now(), marks.from + MINUTE) };
  if (marks.to !== null) return { from: marks.to - MINUTE, to: marks.to };
  return { from: at - MINUTE, to: Math.min(Date.now(), at + MINUTE) };
};
