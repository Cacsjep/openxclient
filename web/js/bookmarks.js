// Bookmarks of cameras on the timelines of the Archive (AGENTS.md 4.5, 6.13): read with the rows, shown on a card under the
// pointer, added, changed and deleted in one dialog. Milestone decides with the user's own login; the service asks the four
// rights of the camera first and says them per camera (`may`), so the page offers only what will be taken.
import { h, toast, when } from './util.js';
import { get, post, put, del } from './api.js';
import { formDialog, momentField } from './ui.js';
import { onReset } from './state.js';

const SECOND = 1000;
/** As a rule of Milestone sets one by default: from 10 s before the moment to 30 s after it. */
const BEFORE = 10 * SECOND;
const AFTER = 30 * SECOND;

/** The bookmarks of some cameras that touch a span: { list, may: camera → {add, edit, delete} } (ids in small letters). */
let cutSaid = false; // said once a user: more bookmarks than are read at once
onReset(() => { cutSaid = false; });
export async function readBookmarks(ids, from, to) {
  const got = await get(`bookmarks?cameras=${ids.map(encodeURIComponent).join(',')}&from=${Math.round(from)}&to=${Math.round(to)}`);
  if (got.cut && !cutSaid) { cutSaid = true; toast('These cameras have more bookmarks than are read at once. Older ones may be missing on the timeline.', { kind: 'warn' }); }
  const may = new Map(Object.entries(got.may || {}).map(([id, m]) => [id.toLowerCase(), m]));
  return { list: (got.bookmarks || []).map((b) => ({ ...b, camera: String(b.camera).toLowerCase() })), may };
}

/** The card of a bookmark under the pointer: header, its time, what is written in it, who made it. */
export function bookmarkCard(b, camera) {
  const day = when(b.begin, 'date');
  const span = `${day} ${when(b.begin, 'time')} – ${when(b.end, 'date') === day ? '' : `${when(b.end, 'date')} `}${when(b.end, 'time')}`;
  return h('div', { class: 'tl-card', role: 'tooltip' },
    h('b', {}, b.header || 'Bookmark'),
    h('div', { class: 'sec' }, [camera, span].filter(Boolean).join(' · ')),
    b.description ? h('div', { class: 'tl-card-text' }, b.description) : null,
    b.user ? h('div', { class: 'sec' }, b.user) : null);
}

/**
 * A bookmark to add (`b` null: at `at` on `camera`) or to change and delete. Resolves to 'saved', 'removed' or ''.
 * `may` is what the user may do with the bookmarks of the camera; a bookmark the user may not change is shown read only.
 */
export async function bookmarkDialog({ b = null, camera, at = Date.now(), may = {} }) {
  const adding = !b;
  const editable = adding ? !!may.add : !!may.edit;
  const header = h('ak-field', { label: 'Header', value: b?.header || '', maxlength: '100', disabled: !editable });
  const text = h('ak-field', { label: 'Description', rows: '3', value: b?.description || '', maxlength: '2000', disabled: !editable });
  // The fields show whole seconds; a time left as it was keeps Milestone's own, to the millisecond.
  const first = { begin: Math.floor((b?.begin ?? at - BEFORE) / SECOND) * SECOND, end: Math.ceil((b?.end ?? at + AFTER) / SECOND) * SECOND };
  const begin = momentField({ label: 'From', value: first.begin });
  const end = momentField({ label: 'To', value: first.end });
  for (const f of [begin, end]) for (const i of f.querySelectorAll('input')) i.disabled = !editable;
  const body = h('div', { class: 'bm-form' },
    h('div', { class: 'sec' }, [camera.name, b?.reference, b?.user].filter(Boolean).join(' · ')),
    header, text,
    h('div', { class: 'bm-span' }, h('div', {}, h('span', { class: 'cap' }, 'From'), begin), h('div', {}, h('span', { class: 'cap' }, 'To'), end)));
  const values = () => {
    const a = b && begin.value === first.begin ? b.begin : begin.value;
    const z = b && end.value === first.end ? b.end : end.value;
    if (!header.value.trim()) throw new Error('A bookmark needs a header.');
    if (!Number.isFinite(a) || !Number.isFinite(z)) throw new Error('Set both times.');
    if (z <= a) throw new Error('The end must be after the begin.');
    if (z - a > 86400 * SECOND) throw new Error('A bookmark spans at most a day.');
    // Its moment stays where it was while it lies inside; else it is the begin.
    const moment = Math.min(z, Math.max(a, b?.at ?? at));
    return { header: header.value.trim(), description: text.value.trim(), begin: a, at: moment, end: z };
  };
  const outcome = await formDialog({
    title: adding ? 'Add bookmark' : b.header || 'Bookmark',
    body,
    enter: false,
    cancel: editable ? 'Cancel' : null,
    primary: editable
      ? { label: adding ? 'Add' : 'Save', run: async () => { const v = values(); if (adding) await post('bookmarks', { camera: camera.id, ...v }); else await put(`bookmarks/${b.id}`, v); } }
      : { label: 'Close', run: async () => {} },
    remove: !adding && may.delete ? { label: 'Delete', run: async () => { await del(`bookmarks/${b.id}`); } } : null,
  });
  if (outcome === 'removed') toast(`Deleted bookmark “${b.header}”`);
  return editable || outcome === 'removed' ? outcome : '';
}
