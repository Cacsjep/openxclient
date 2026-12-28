// Bookmarks of cameras on the timelines of the Archive (AGENTS.md 4.5, 6.13): read with the rows, shown on a card under the
// pointer, added, changed and deleted in one dialog. Milestone decides with the user's own login; the service asks the four
// rights of the camera first and says them per camera (`may`), so the page offers only what will be taken.
import { h, svg, toast, when, matches, debounce } from './util.js';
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
/** `quiet`: the caller says itself that older ones are missing (`cut`). */
export async function readBookmarks(ids, from, to, quiet = false) {
  const got = await get(`bookmarks?cameras=${ids.map(encodeURIComponent).join(',')}&from=${Math.round(from)}&to=${Math.round(to)}`);
  if (got.cut && !quiet && !cutSaid) { cutSaid = true; toast('These cameras have more bookmarks than are read at once. Older ones may be missing on the timeline.', { kind: 'warn' }); }
  const may = new Map(Object.entries(got.may || {}).map(([id, m]) => [id.toLowerCase(), m]));
  return { list: (got.bookmarks || []).map((b) => ({ ...b, camera: String(b.camera).toLowerCase() })), may, cut: !!got.cut };
}

/**
 * The bookmark of these cameras whose moment is the next after `time` (`dir` 1) or the last before it (-1): { b, may }, `b` null
 * when there is none within a year, `may` false when the user may see the bookmarks of none of them.
 */
export async function bookmarkBeside(ids, time, dir) {
  // A day first, then further: most have one near, and at most 1000 come at once, the newest first.
  for (const days of [1, 30, 365]) {
    const from = dir > 0 ? time : time - days * 86400 * SECOND;
    const end = dir > 0 ? time + days * 86400 * SECOND : time;
    let best = null;
    for (let to = end; ;) {
      const got = await readBookmarks(ids, from, to, true);
      if (!got.may.size) return { b: null, may: false };
      for (const b of got.list) if (dir > 0 ? b.at > time && b.at <= end && (!best || b.at < best.at) : b.at < time && b.at >= from && (!best || b.at > best.at)) best = b;
      // Cut: older ones are missing, and the next one after `time` is the oldest of them.
      const on = Math.min(to, ...got.list.map((b) => b.end));
      if (!got.cut || on >= to || on <= from || (dir < 0 && best)) break;
      to = on;
    }
    if (best) return { b: best, may: true };
  }
  return { b: null, may: true };
}

/** One bookmark by its id, for a link to it; refused in the same words when it is gone and when the user may not see it. */
export async function readBookmark(id) {
  const { bookmark: b } = await get(`bookmarks/${encodeURIComponent(id)}`);
  return { ...b, camera: String(b.camera).toLowerCase() };
}

/** Copies the link to a bookmark: its id only (and the view's), never its camera or time, which whoever has the link may not be allowed to know. */
const copyLink = (label, target) => h('button', { class: 'pill tiny', type: 'button', onclick: () => navigator.clipboard.writeText(`${location.origin}${location.pathname}#viewing/${target}`).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' })) }, label);

const spanOf = (b) => {
  const day = when(b.begin, 'date');
  return `${day} ${when(b.begin, 'time')} – ${when(b.end, 'date') === day ? '' : `${when(b.end, 'date')} `}${when(b.end, 'time')}`;
};

const BOOKMARK = svg('M17,3H7A2,2 0 0,0 5,5V21L12,18L19,21V5C19,3.89 18.1,3 17,3Z');
const PERIODS = [[1, 'Last 24 hours'], [7, 'Last 7 days'], [30, 'Last 30 days'], [365, 'Last year']];
let searched = { text: '', days: 30 }; // what was searched last, until somebody else signs in: the dialog opens with it
onReset(() => { searched = { text: '', days: 30 }; });

/**
 * The bookmarks of the cameras played, newest first, searched in a dialog (owner's wish, 2026-12-19): by text, camera and period.
 * A press closes it and hands the bookmark to `go`. `cameras` are `{id, name}`.
 */
export function bookmarkList({ cameras, go }) {
  const MOST = 200;
  const nameOf = new Map(cameras.map((c) => [String(c.id).toLowerCase(), c.name]));
  let got = { list: [], cut: false };
  let asked = 0;
  let trouble = '';
  let reading = true;
  const find = h('ak-field', { type: 'search', placeholder: 'Search bookmarks', 'aria-label': 'Search bookmarks', value: searched.text });
  const of = cameras.length > 1 ? h('ak-select', { value: '', label: 'Camera' }, h('option', { value: '' }, 'All cameras shown'), cameras.map((c) => h('option', { value: String(c.id).toLowerCase() }, c.name))) : null;
  const period = h('ak-select', { value: String(searched.days), label: 'Period' }, PERIODS.map(([days, text]) => h('option', { value: String(days) }, text)));
  const rows = h('div', { class: 'el-list', role: 'list' });
  const more = h('p', { class: 'sec', role: 'status' });
  const older = h('button', { class: 'pill tiny', type: 'button', hidden: true, onclick: () => read(true) }, 'Read older bookmarks');
  const d = h('ak-dialog', { label: 'Bookmarks', class: 'wide' }, find, h('div', { class: 'bm-find' }, of, period), rows, more, older, h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true }, 'Close'));
  const draw = () => {
    const q = find.value.trim();
    const shown = got.list.filter((b) => (!of?.value || b.camera === of.value) && (!q || matches([b.header, b.description, b.reference, nameOf.get(b.camera), b.user].filter(Boolean).join(' '), q)));
    rows.replaceChildren(...shown.slice(0, MOST).map((b) => {
      const parts = [b.header || 'Bookmark', spanOf(b), nameOf.get(b.camera) || ''];
      return h('button', { class: 'el-row bm-row', type: 'button', role: 'listitem', 'data-tip': [...parts, b.user, b.description].filter(Boolean).join('\n'), onclick: () => { d.close(); go(b); } },
        h('span', { class: 'el-row-ic', prop: { innerHTML: BOOKMARK } }),
        h('span', { class: 'el-row-text' }, h('b', {}, parts[0]), h('span', {}, parts[1]), h('span', { class: 'sec' }, [parts[2], b.description].filter(Boolean).join(' · '))));
    }));
    more.textContent = reading ? 'Reading…' : trouble || [
      shown.length > MOST ? `${shown.length - MOST} more. Narrow the search to see them.` : shown.length ? '' : 'No bookmark found.',
      got.cut ? `Read back to ${when(got.from)}.` : ''].filter(Boolean).join(' ');
    older.hidden = !got.cut;
    older.disabled = reading;
  };
  /** Reads the period for the cameras chosen; `on`: goes on before the oldest one read, as at most 1000 come at once. */
  const read = async (on = false) => {
    const mine = ++asked;
    const ids = of?.value ? [of.value] : cameras.map((c) => c.id);
    const start = on ? got.start : Date.now() - searched.days * 86400 * SECOND;
    const to = on ? got.from : Date.now();
    reading = true;
    trouble = '';
    draw();
    let next = null;
    try { next = await readBookmarks(ids, start, to, true); } catch (e) { if (mine === asked) trouble = e.message; }
    if (mine !== asked || !d.isConnected) return; // another period was chosen, or the dialog is gone
    reading = false;
    if (!next) { if (!on) got = { list: [], cut: false }; return draw(); } // what was read before stays, and may be gone on from
    // The one the reading goes on from comes again: each is listed once. Nothing new before it: it would go on for ever.
    const known = new Set(on ? got.list.map((b) => b.id) : []);
    const fresh = next.list.filter((b) => !known.has(b.id));
    const from = Math.min(to, ...next.list.map((b) => b.end)); // the end, not the begin: one long bookmark must not skip those beside it
    got = { list: [...(on ? got.list : []), ...fresh].sort((a, b) => b.at - a.at), cut: next.cut && fresh.length > 0 && from > start, from, start };
    draw();
  };
  find.addEventListener('input', debounce(() => { searched.text = find.value.trim(); draw(); }, 120));
  of?.addEventListener('change', (e) => { if (e.target === of) read(); });
  period.addEventListener('change', (e) => { if (e.target === period) { searched.days = Number(period.value); read(); } });
  d.addEventListener('close', (e) => { if (e.target === d && !d.querySelector('dialog')?.open) setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  d.open();
  read();
  return d;
}

/** The card of a bookmark under the pointer: header, its time, what is written in it, who made it. */
export function bookmarkCard(b, camera) {
  return h('div', { class: 'tl-card', role: 'tooltip' },
    h('b', {}, b.header || 'Bookmark'),
    h('div', { class: 'sec' }, [camera, spanOf(b)].filter(Boolean).join(' · ')),
    b.description ? h('div', { class: 'tl-card-text' }, b.description) : null,
    b.user ? h('div', { class: 'sec' }, b.user) : null);
}

/**
 * A bookmark to add (`b` null: at `at` on `camera`) or to change and delete. Resolves to 'saved', 'removed' or ''.
 * `may` is what the user may do with the bookmarks of the camera; a bookmark the user may not change is shown read only.
 * `view`: the id of the view it is seen in, which a link may open it in.
 */
export async function bookmarkDialog({ b = null, camera, at = Date.now(), may = {}, view = '' }) {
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
    b && navigator.clipboard ? h('div', { class: 'bm-links' }, copyLink('Copy link', `bookmark/${b.id}`), view ? copyLink('Copy link with this view', `bookmark/${b.id}/xview/${view}`) : null) : null,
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
