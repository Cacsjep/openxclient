// A work schedule: a month as a calendar of shifts. Users and user groups are dragged from the
// tree onto a day; they can log in to Milestone during their shifts only.
import { h, fill, ic, icon, isoDay, wall, short, when, byName, plural, matches, debounce, toast, findToggle } from './util.js';
import { post } from './api.js';
import { S, now, user, group, groupName, isAdminUser, reloadLocal, sameId } from './state.js';
import { menuAt, faces } from './ui.js';
import { go } from './nav.js';
import * as dialogs from './dialogs.js';
import { dragged, deleteWork } from './tree.js';
import { said } from './pages.js';
import { dayWord } from './fields.js';

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
// Days from Monday (0) on, in the browser's language as the days of a rule are written (fields.js).
const DAYS = Array.from({ length: 7 }, (_, i) => dayWord((i + 1) % 7));
const DAYLONG = Array.from({ length: 7 }, (_, i) => dayWord((i + 1) % 7, 'long'));
const LETTER = Array.from({ length: 7 }, (_, i) => dayWord((i + 1) % 7, 'narrow'));
const shown = new Map(); // the month each work schedule was last looked at
const empty = (day) => !day || (!day.groupIds.length && !day.users.length);
const blank = () => ({ groupIds: [], users: [], start: null, end: null });

/** From when to when the shift of a day runs, as Dates. */
function shift(ws, date, day) {
  const start = day?.start || ws.start;
  const end = day?.end || ws.end;
  const from = wall(`${date}T${start}`);
  const to = wall(`${date}T${end}`);
  if (end <= start) to.setDate(to.getDate() + 1);
  return [from, to];
}

const minutes = (t) => { const [hh, mm] = String(t).split(':').map(Number); return hh * 60 + (mm || 0); };
/** "08:00" (or "8:00 AM") of a stored "08:00", as the page writes a time of day. */
const clock = (t) => { const m = minutes(t || '0:0'); return when(new Date(2000, 0, 1, Math.floor(m / 60), m % 60), 'minute'); };
/** The shift as an arc on a 24-hour dial, midnight at the top, and a hand for now. */
function dial(w, at, onNow) {
  const r = 22; const C = 2 * Math.PI * r;
  const from = minutes(w.start); const len = ((minutes(w.end) - from + 1440) % 1440) || 1440;
  const hand = ((at.getHours() * 60 + at.getMinutes()) / 1440) * 360;
  return h('span', { class: `ws-dial${onNow ? ' now' : ''}`, role: 'img', 'aria-label': `${clock(w.start)} to ${w.end <= w.start ? 'next day ' : ''}${clock(w.end)}`, prop: { innerHTML:
    `<svg viewBox="0 0 56 56" aria-hidden="true"><circle cx="28" cy="28" r="${r}" class="trk"/><circle cx="28" cy="28" r="${r}" class="arc" stroke-dasharray="${(len / 1440) * C} ${C}" transform="rotate(${(from / 1440) * 360 - 90} 28 28)"/>`
    + `${[0, 6, 12, 18].map((x) => `<line x1="28" y1="3" x2="28" y2="6" class="tick" transform="rotate(${x * 15} 28 28)"/>`).join('')}<line x1="28" y1="28" x2="28" y2="11" class="hand" transform="rotate(${hand} 28 28)"/><circle cx="28" cy="28" r="2.2" class="pin"/></svg>` } });
}

/** Work schedules as cards: the shift on a dial, the days of this week with a shift, who is on shift, the next change, and whom it names. */
export function workList(main, { chrome }) {
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search work schedules…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, 'Search work schedules');
  chrome({ title: 'Work schedules', icon: 'calendar', actions: S.admin ? [find, h('button', { class: 'pill primary', type: 'button', onclick: () => dialogs.newWorkSchedule() }, 'New work schedule')] : [find] });
  const box = h('div', { class: 'lc-cards ws-cards' });
  let chosenId = null;
  const named = (w) => {
    const days = Object.values(w.days || {});
    const groups = [...new Set(days.flatMap((d) => d.groupIds))].map((id) => group(id)).filter(Boolean).sort((a, b) => byName(a.name, b.name));
    const users = [...new Map(days.flatMap((d) => d.users).map((u) => [u.sid.toUpperCase(), u])).values()].sort((a, b) => byName(a.displayName, b.displayName));
    return { groups, users };
  };
  const card = (w, at, week, today) => {
    const onNow = w.enabled && w.onDuty.length > 0;
    const { groups, users } = named(w);
    const next = w.enabled && w.nextChange ? wall(w.nextChange) : null;
    const days = week.map((d, i) => ({ d, i, on: !empty(w.days?.[d]) }));
    return h('button', { class: `lc-card ws-card${w.enabled ? '' : ' is-off'}${w.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: w.id } },
      h('span', { class: 'lc-head' }, dial(w, at, onNow),
        h('span', { class: 'grow' }, h('span', { class: 'title' }, w.name), h('span', { class: 'sub' }, `${clock(w.start)} → ${w.end <= w.start ? 'next day ' : ''}${clock(w.end)}`),
          h('span', { class: 'ws-days', role: 'img', 'aria-label': `This week: ${days.filter((x) => x.on).map((x) => DAYLONG[x.i]).join(', ') || 'no shift'}` },
            days.map((x) => h('span', { class: `ws-day${x.on ? ' on' : ''}${x.d === today ? ' today' : ''}`, 'aria-hidden': 'true' }, LETTER[x.i]))))),
      h('span', { class: 'lc-foot' },
        !w.enabled ? said('minuscircle', 'Off', 'off') : onNow ? h('span', { class: 'ws-duty' }, said('done', 'On shift', 'on'), faces(w.onDuty.map((sid) => user(sid)?.displayName || sid), 5)) : said('clock', 'Nobody on shift', 'off'),
        next ? h('span', { class: 'ws-next' }, `Next change ${when(next, isoDay(next) === today ? 'minute' : 'short')}`) : null),
      groups.length || users.length ? h('span', { class: 'ud-chips' }, groups.map((g) => h('span', { class: 'ud-chip' }, icon('group'), g.name)), users.map((u) => h('span', { class: 'ud-chip' }, icon('user'), u.displayName))) : h('span', { class: 'lc-none' }, 'Nobody on it'));
  };
  const paint = () => {
    const at = now();
    const today = isoDay(at);
    const monday = new Date(at.getFullYear(), at.getMonth(), at.getDate() - ((at.getDay() + 6) % 7));
    const week = Array.from({ length: 7 }, (_, i) => isoDay(new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + i)));
    const all = [...S.data.work.schedules].sort((a, b) => byName(a.name, b.name));
    const rows = all.filter((w) => { const { groups, users } = named(w); return matches([w.name, ...groups.map((g) => g.name), ...users.map((u) => u.displayName)].join(' '), term); });
    fill(box, rows.length ? rows.map((w) => card(w, at, week, today)) : h('ak-empty', { heading: all.length ? 'No work schedule matches' : 'No work schedules yet' }));
    find.hidden = !all.length; // nothing to search
  };
  const workOf = (el) => S.data.work.schedules.find((w) => w.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => {
    const w = workOf(c);
    if (!w) return;
    choose(c);
    menuAt(x, y, [{ label: 'Open', icon: 'next', key: 'Enter', run: () => go(`work:${w.id}`) }, S.admin && { label: 'Delete work schedule…', icon: 'trash', danger: true, key: 'Del', run: () => deleteWork(w) }], w.name);
  };
  box.addEventListener('click', (e) => { const c = e.target.closest('.lc-card'); if (!c) return; choose(c); go(`work:${c.dataset.id}`); });
  box.addEventListener('contextmenu', (e) => { const c = e.target.closest('.lc-card'); if (!c) return; e.preventDefault(); menu(c, e.clientX, e.clientY); });
  box.addEventListener('keydown', (e) => {
    const c = e.target.closest('.lc-card');
    if (!c) return;
    const cards = [...box.querySelectorAll('.lc-card')];
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (step) { e.preventDefault(); const next = cards[Math.max(0, Math.min(cards.length - 1, cards.indexOf(c) + step))]; next?.focus(); if (next) choose(next); }
    else if (e.key === 'Delete' && S.admin) { e.preventDefault(); const w = workOf(c); if (w) deleteWork(w); }
    else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) { e.preventDefault(); const r = c.getBoundingClientRect(); menu(c, r.left + 40, r.bottom); }
  });
  fill(main, box);
  paint();
  // New data: the cards follow (who is on shift, the hand of the dial), and what is typed into the search stays.
  return { update: () => { paint(); return true; } };
}

export function workPage(main, { chrome, param }) {
  const read = () => S.data.work.schedules.find((w) => w.id === param);
  if (!read()) return fill(main, h('ak-empty', { heading: 'This work schedule is gone' }));
  let ws = structuredClone(read());
  let today = isoDay(now());
  let rev = 0; // counts the edits, to know whether a save carried the latest one
  let month = shown.get(param) || new Date(now().getFullYear(), now().getMonth(), 1);
  let pending = false;
  let chipDrag = null; // a chip being moved from one day to another

  // ----- saving: every change is sent a moment later, so dragging feels direct
  const send = debounce(async () => {
    const { onDuty, controlled, nextChange, modified, ...body } = ws;
    const mine = rev;
    try {
      await post('workschedules', body);
      if (mine !== rev) return; // edited again meanwhile: the save of that edit follows
      pending = false;
      toast('Saved', { kind: 'ok' });
      await reloadLocal();
    } catch (e) {
      toast(`Not saved: ${e.message}`, { kind: 'bad' });
      if (mine !== rev) return;
      pending = false;
      if (read()) ws = structuredClone(read());
      paint();
    }
  }, 450);
  const own = S.admin; // work schedules are changed by administrators of Milestone only: the others look
  const changed = () => { if (!own) { ws = structuredClone(read() || ws); return paint(); } rev++; pending = true; paint(); send(); };

  // ----- editing days
  const dayOf = (date) => (ws.days[date] ||= blank());
  let warned = false;
  function add(date, what) {
    const day = dayOf(date);
    for (const id of what.groups || []) if (!day.groupIds.includes(id)) day.groupIds.push(id);
    for (const u of what.users || []) {
      // Administrators are never deactivated, so they have no place on a shift.
      if (isAdminUser(u.sid) && !day.users.some((x) => sameId(x.sid, u.sid))) { toast(`${u.displayName} is an administrator and cannot be on a work schedule.`, { kind: 'warn' }); continue; }
      if (!day.users.some((x) => sameId(x.sid, u.sid))) day.users.push({ sid: u.sid, displayName: u.displayName, account: u.account, kind: u.kind });
      if (u.kind === 'Windows' && !warned) { warned = true; toast('Windows accounts cannot be deactivated from here. They stay able to sign in.', { kind: 'warn' }); }
    }
  }
  function remove(date, kind, id) {
    const day = ws.days[date];
    if (!day) return;
    if (kind === 'group') day.groupIds = day.groupIds.filter((g) => g !== id);
    else day.users = day.users.filter((u) => !sameId(u.sid, id));
    if (empty(day)) delete ws.days[date];
  }
  const monthDates = () => {
    const out = [];
    for (let d = new Date(month); d.getMonth() === month.getMonth(); d.setDate(d.getDate() + 1)) out.push(isoDay(d));
    return out;
  };
  /** The days of the shown month that are not over; a month in the past counts whole. */
  const openDates = () => { const all = monthDates(); const rest = all.filter((d) => d >= today); return rest.length ? rest : all; };
  const weekday = (date) => (wall(`${date}T00:00`).getDay() + 6) % 7;
  const copyDay = (from, targets) => {
    const source = ws.days[from];
    for (const date of targets) {
      if (date === from) continue;
      if (empty(source)) delete ws.days[date];
      else ws.days[date] = structuredClone(source);
    }
    changed();
  };

  // ----- the page
  const title = h('h2', { class: 'cal-month' });
  const name = h('ak-field', { value: ws.name, class: 'cal-name', placeholder: 'Name' });
  const start = h('ak-date', { type: 'time', value: ws.start, 'aria-label': 'Shift from', class: 'cal-time-pick' });
  const end = h('ak-date', { type: 'time', value: ws.end, 'aria-label': 'Shift to', class: 'cal-time-pick' });
  const active = h('ak-switch', { checked: ws.enabled }, 'Active');
  const span = h('span', { class: 'sec cal-span' });
  const grid = h('div', { class: 'cal' });
  const summary = h('div', {});
  const step = (n) => { month = new Date(month.getFullYear(), month.getMonth() + n, 1); shown.set(param, month); paint(); };
  const nav = (icon, label, fn) => h('button', { class: 'pill icon', type: 'button', 'aria-label': label, 'data-tip': label, onclick: fn, prop: { innerHTML: ic(icon) } });

  name.addEventListener('change', () => { if (name.value.trim() && name.value.trim() !== ws.name) { ws.name = name.value.trim(); changed(); } });
  start.addEventListener('change', (e) => { if (e.target === start && start.value) { ws.start = start.value; changed(); } });
  end.addEventListener('change', (e) => { if (e.target === end && end.value) { ws.end = end.value; changed(); } });
  active.addEventListener('change', () => { ws.enabled = active.checked; changed(); });

  function chip(date, kind, id, label, count) {
    const el = h('span', { class: `cal-chip is-${kind}`, draggable: 'true', dataset: { kind, id }, 'data-tip': kind === 'group' ? (group(id)?.members || []).map((m) => m.displayName).sort(byName).join('\n') || 'No members' : null },
      h('span', { class: 'i', prop: { innerHTML: ic(kind === 'group' ? 'group' : 'user') } }),
      h('span', { class: 'cal-chip-text' }, label),
      count !== undefined ? h('span', { class: 'cal-chip-n' }, count) : null,
      h('button', { class: 'cal-x', type: 'button', 'aria-label': `Remove ${label}`, prop: { innerHTML: ic('close') } }));
    return el;
  }

  function paint() {
    today = isoDay(now());
    // The controls follow the data, also when a save was refused and taken back.
    if (!pending) {
      if (document.activeElement?.closest?.('.cal-name') !== name) name.value = ws.name;
      if (start.value !== ws.start) start.value = ws.start;
      if (end.value !== ws.end) end.value = ws.end;
      active.checked = ws.enabled;
      chrome({ title: ws.name, icon: 'calendar' });
    }
    title.textContent = `${MONTHS[month.getMonth()]} ${month.getFullYear()}`;
    span.textContent = ws.end <= ws.start ? 'next day' : '';
    const time = now();
    const lead = (new Date(month).getDay() + 6) % 7;
    const cells = [];
    for (let i = 0; i < lead; i++) cells.push(h('div', { class: 'cal-day out' }));
    for (const date of monthDates()) {
      const day = ws.days[date];
      const [from, to] = shift(ws, date, day);
      const running = ws.enabled && !empty(day) && from <= time && time < to;
      const own = day && (day.start || day.end);
      cells.push(h('div', { class: `cal-day${date === today ? ' today' : ''}${to <= time ? ' past' : ''}${running ? ' running' : ''}`, dataset: { date }, tabindex: '0' },
        h('div', { class: 'cal-head' },
          h('span', { class: 'cal-num' }, Number(date.slice(8))),
          own ? h('span', { class: 'cal-time' }, `${clock(day.start || ws.start)}–${clock(day.end || ws.end)}`) : null,
          running ? h('span', { class: 'badge on' }, 'on shift') : null),
        h('div', { class: 'cal-who' },
          (day?.groupIds || []).map((id) => chip(date, 'group', id, groupName(id), group(id)?.members.length ?? 0)),
          [...(day?.users || [])].sort((a, b) => byName(a.displayName, b.displayName)).map((u) => chip(date, 'user', u.sid, u.displayName)))));
    }
    fill(grid, DAYS.map((d, i) => h('div', { class: 'cal-dow', dataset: { dow: i }, 'data-tip': `Drop here: every ${DAYLONG[i]} of the month` }, d)), cells);

    // Who is on shift now, and who is deactivated, for this work schedule.
    const live = read();
    const onNow = (live?.onDuty || []).map((sid) => user(sid)?.displayName || sid).sort(byName);
    const mine = new Set(Object.values(ws.days).flatMap((d) => [...d.users.map((u) => u.sid.toUpperCase()), ...d.groupIds.flatMap((id) => (group(id)?.members || []).map((m) => m.sid.toUpperCase()))]));
    const off = (S.data.work.locked || []).filter((sid) => mine.has(sid)).map((sid) => user(sid)?.displayName || sid).sort(byName);
    fill(summary, h('div', { class: 'group' },
      h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, 'On shift now'), h('span', { class: 'sub' }, onNow.join(', ') || 'Nobody')), h('span', { class: `badge${onNow.length ? ' on' : ''}` }, onNow.length)),
      h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, 'Deactivated until their shift'), h('span', { class: 'sub' }, off.join(', ') || 'Nobody')), h('span', { class: `badge${off.length ? ' warn' : ''}` }, off.length)),
      h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, 'Next change'), h('span', { class: 'sub' }, !ws.enabled ? 'Off' : live?.nextChange ? short(wall(live.nextChange)) : 'Nothing planned')), h('span', { class: 'badge' }, plural(mine.size, 'user')))));
  }

  // ----- pointer: dropping, removing, menus
  const near = (e, sel) => (e.target instanceof Element ? e.target : e.target?.parentElement)?.closest(sel);
  const cellOf = (e) => near(e, '.cal-day[data-date]');
  const payload = () => {
    if (chipDrag && dragged()) chipDrag = null; // a drag from the tree: an older chip drag is over
    if (chipDrag) return chipDrag.kind === 'group' ? { groups: [chipDrag.id] } : { users: [chipDrag.ref] };
    const d = dragged();
    if (!d) return null;
    chipDrag = null;
    return d.group ? { groups: [d.group.id] } : { users: d.users };
  };
  grid.addEventListener('dragstart', (e) => {
    const c = near(e, '.cal-chip');
    const cell = cellOf(e);
    if (!c || !cell) return;
    const day = ws.days[cell.dataset.date];
    chipDrag = { date: cell.dataset.date, kind: c.dataset.kind, id: c.dataset.id, ref: day?.users.find((u) => sameId(u.sid, c.dataset.id)) };
    e.dataTransfer.setData('text/plain', c.textContent);
    e.dataTransfer.effectAllowed = 'copyMove';
  });
  grid.addEventListener('dragend', () => { chipDrag = null; grid.querySelector('.drop')?.classList.remove('drop'); });
  grid.addEventListener('dragover', (e) => {
    const target = cellOf(e) || near(e, '.cal-dow');
    grid.querySelector('.drop')?.classList.remove('drop');
    if (!own || !target || !payload()) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = chipDrag && !e.ctrlKey ? 'move' : 'copy';
    target.classList.add('drop');
  });
  grid.addEventListener('dragleave', (e) => { if (!grid.contains(e.relatedTarget)) grid.querySelector('.drop')?.classList.remove('drop'); });
  grid.addEventListener('drop', (e) => {
    const what = payload();
    const cell = cellOf(e);
    const head = near(e, '.cal-dow');
    grid.querySelector('.drop')?.classList.remove('drop');
    if (!own || !what || (!cell && !head)) return;
    e.preventDefault();
    const targets = cell ? [cell.dataset.date] : openDates().filter((d) => weekday(d) === Number(head.dataset.dow));
    for (const date of targets) add(date, what);
    // A chip dragged to another day moves there; with Ctrl it is copied.
    if (chipDrag && cell && !e.ctrlKey && chipDrag.date !== cell.dataset.date) remove(chipDrag.date, chipDrag.kind, chipDrag.id);
    chipDrag = null;
    changed();
  });
  grid.addEventListener('click', (e) => {
    const x = near(e, '.cal-x');
    const cell = cellOf(e);
    if (!own || !x || !cell) return;
    const c = x.closest('.cal-chip');
    remove(cell.dataset.date, c.dataset.kind, c.dataset.id);
    changed();
  });
  const edit = async (date) => {
    if (!own) return;
    const day = await dialogs.shiftDay({ ws, date, day: ws.days[date] || blank() });
    if (!day) return;
    if (empty(day)) delete ws.days[date];
    else ws.days[date] = day;
    changed();
  };
  grid.addEventListener('dblclick', (e) => { const cell = cellOf(e); if (cell && !near(e, '.cal-x')) edit(cell.dataset.date); });
  grid.addEventListener('keydown', (e) => { const cell = cellOf(e); if (cell && e.key === 'Enter' && e.target === cell) edit(cell.dataset.date); });
  grid.addEventListener('contextmenu', (e) => {
    const cell = cellOf(e);
    if (!cell || !own) return;
    e.preventDefault();
    const date = cell.dataset.date;
    const has = !empty(ws.days[date]);
    const dow = weekday(date);
    menuAt(e.clientX, e.clientY, [
      { label: 'Edit day…', icon: 'edit', run: () => edit(date) },
      has && { label: `Repeat every ${DAYLONG[dow]} this month`, icon: 'copy', run: () => copyDay(date, monthDates().filter((d) => d > date && weekday(d) === dow)) },
      has && { label: 'Copy to all following days this month', icon: 'copy', run: () => copyDay(date, monthDates().filter((d) => d > date)) },
      has && { label: 'Clear day', icon: 'trash', danger: true, run: () => { delete ws.days[date]; changed(); } },
    ]);
  });

  chrome({ title: ws.name, icon: 'calendar' });
  fill(main,
    h('div', { class: 'cal-bar' }, nav('back', 'Month before', () => step(-1)), title, nav('next', 'Next month', () => step(1)),
      h('button', { class: 'pill', type: 'button', onclick: () => { month = new Date(now().getFullYear(), now().getMonth(), 1); shown.set(param, month); paint(); } }, 'Today'),
      h('span', { class: 'cal-gap' }), name, start, h('span', { class: 'sec' }, '→'), end, span, active),
    grid, summary);
  if (!own) for (const el of [name, start, end, active]) el.setAttribute('disabled', '');
  paint();
  return {
    // New data: take it over unless a change of our own is still on its way.
    update() {
      if (!read()) return false;
      if (!pending) ws = structuredClone(read());
      paint();
      return true;
    },
    // A change made a moment before the page is left is sent all the same.
    stop: () => send.flush(),
  };
}

