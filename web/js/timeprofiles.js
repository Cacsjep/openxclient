// The calendar of a time profile of the kind Calendar (src\api\timeprofiles.rs): its appointments, grouped by day, and its
// series, each said in one sentence; add, change (the new one is added, then the old one removed) and remove. Times are the
// management server's wall clock and are shown and typed as such (`wall`), never moved into the browser's zone.
import { h, fill, toast, when, wall, NATURAL } from './util.js';
import { post } from './api.js';
import { confirmDialog, formDialog, menuAt, momentField } from './ui.js';

export const ONE = 'timeProfileAppointmentRoot';
export const SERIES = 'timeProfileAppointmentRecur';

// Milestone's mask of days: bit 0 is Sunday. Shown from Monday on.
const DAYS = [[2, 'Monday'], [4, 'Tuesday'], [8, 'Wednesday'], [16, 'Thursday'], [32, 'Friday'], [64, 'Saturday'], [1, 'Sunday']];
const FREQUENCIES = [['Daily', 'Every day', 'days'], ['Weekly', 'Every week', 'weeks'], ['Monthly', 'Every month', 'months'], ['Yearly', 'Every year', 'years']];
const WHICH = [['First', 'First'], ['Second', 'Second'], ['Third', 'Third'], ['Fourth', 'Fourth'], ['Last', 'Last']];
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const ENDS = [['NoLimit', 'Never'], ['LimitByDate', 'On a day'], ['LimitByNumberOfOccurrences', 'After a number of times']];

const two = (n) => String(n).padStart(2, '0');
/** A moment of the wall clock as Milestone takes it: "2026-12-17T10:00:00", no offset. */
const stamp = (ms) => { const d = new Date(ms); return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}T${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`; };
const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
/** "08:00" of "08:00:00", as the page writes a time of day. */
const clock = (t) => { const [hh, mm] = String(t || '00:00').split(':').map(Number); return when(new Date(2000, 0, 1, hh || 0, mm || 0), 'minute'); };
const minutes = (t) => { const [hh, mm] = String(t || '0:0').split(':').map(Number); return (hh || 0) * 60 + (mm || 0); };
const hhmm = (m) => `${two(Math.floor(m / 60) % 24)}:${two(m % 60)}`;

/** The days of a mask in words: "Monday to Friday", "Monday, Wednesday and Friday", "every day". */
export function daysWords(mask) {
  const on = DAYS.filter(([bit]) => mask & bit);
  if (on.length === 7) return 'every day';
  const runs = [];
  for (const [bit, name] of DAYS) {
    if (!(mask & bit)) continue;
    const last = runs[runs.length - 1];
    if (last && DAYS.findIndex(([b]) => b === last.end[0]) + 1 === DAYS.findIndex(([b]) => b === bit)) last.end = [bit, name]; else runs.push({ start: [bit, name], end: [bit, name] });
  }
  const parts = runs.flatMap((r) => {
    const n = DAYS.findIndex(([b]) => b === r.end[0]) - DAYS.findIndex(([b]) => b === r.start[0]) + 1;
    return n >= 3 ? [`${r.start[1]} to ${r.end[1]}`] : n === 2 ? [r.start[1], r.end[1]] : [r.start[1]];
  });
  return parts.length > 1 ? `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}` : parts[0] || '';
}

/** A series in one sentence: "Every week on Monday to Friday, 08:00 to 09:00, from 17.12.2026". */
export function seriesWords(s) {
  const n = s.recurrencePatternInterval || 1;
  const [, every, units] = FREQUENCIES.find(([f]) => f === s.recurrencePatternFrequency) || FREQUENCIES[0];
  let how = n === 1 ? every : `Every ${n} ${units}`;
  const month = MONTHS[(s.recurrencePatternMonthOfYear || 1) - 1];
  const yearly = s.recurrencePatternFrequency === 'Yearly';
  if (s.recurrencePatternFrequency === 'Weekly') how += ` on ${daysWords(s.recurrencePatternDaysOfWeek)}`;
  else if (s.recurrencePatternFrequency !== 'Daily') {
    how += s.recurrencePatternType === 'Calculated'
      ? ` on the ${String(s.recurrencePatternOccurrenceOfDayInMonth || '').toLowerCase()} ${daysWords(s.recurrencePatternDaysOfWeek)}${yearly ? ` of ${month}` : ''}`
      : yearly ? ` on ${month} ${s.recurrencePatternDayOfMonth}` : ` on day ${s.recurrencePatternDayOfMonth}`;
  }
  const start = minutes(s.recurrenceOccurrenceStartTime);
  const time = `${clock(s.recurrenceOccurrenceStartTime)} to ${clock(hhmm(start + minutes(s.recurrenceOccurrenceDuration)))}`;
  const from = when(wall(s.recurrenceRangeStartDate), 'date');
  const end = s.recurrenceRangeLimit === 'LimitByDate' ? `, until ${when(wall(s.recurrenceRangeEndDate), 'date')}` : s.recurrenceRangeLimit === 'LimitByNumberOfOccurrences' ? `, ${s.recurrenceRangeMaxOccurrences} times` : '';
  return `${how}, ${time}, from ${from}${end}`;
}

/** The time of an appointment within its day: "10:00 to 11:00", "All day", "10:00 to 18.12., 09:00". */
function spanWords(a) {
  const [from, to] = [wall(a.startDateTime), wall(a.endDateTime)];
  if (!from || !to) return '';
  if (a.allDayEvent) {
    const last = new Date(to.getTime() - 1000);
    return midnight(last) === midnight(from) ? 'All day' : `All day, to ${when(last, 'date')}`;
  }
  return midnight(from) === midnight(to) ? `${when(from, 'minute')} to ${when(to, 'minute')}` : `${when(from, 'minute')} to ${when(to, 'near')}`;
}

/** Who uses the profile, as a sentence for the dialog of a change; '' when nobody does. */
function usedSentence(used) {
  if (!used?.length) return '';
  const names = used.map((u) => `${u.kind === 'rule' ? 'the rule' : 'the alarm definition'} “${u.name}”`);
  const list = names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : names[0];
  return `${list[0].toUpperCase()}${list.slice(1)} ${names.length > 1 ? 'follow' : 'follows'} the change at once.`;
}

/**
 * The calendar part of the page of a time profile: `{ el, actions }`. `profile` is the item as read, `used` who names it, `editable`
 * whether the user may change it, `reload()` reads the page again (a dialog stays busy until it has).
 */
export function calendarPart({ profile, used, editable, reload }) {
  const id = profile.id;
  const ones = [...(profile[ONE] || [])].sort((a, b) => String(a.startDateTime).localeCompare(String(b.startDateTime)) || NATURAL.compare(a.subject || '', b.subject || ''));
  const series = [...(profile[SERIES] || [])].sort((a, b) => NATURAL.compare(a.subject || '', b.subject || ''));
  // A change whose new entry was added and whose old one stayed: the sentence says both are there, and the page shows them.
  const send = async (body) => {
    try { await post(`events/timeprofiles/${id}/calendar`, body); } catch (e) { if (e.body?.both) await reload().catch(() => {}); throw e; }
    await reload();
  };

  const remove = async (kind, x) => {
    const word = kind === 'one' ? 'appointment' : 'series';
    if (await confirmDialog(['The time profile no longer covers its time.', usedSentence(used)].filter(Boolean).join(' '), { title: `Remove the ${word} “${x.subject}”?`, ok: 'Remove', danger: true, run: () => send({ remove: { [kind]: x } }) })) toast(`Removed the ${word} “${x.subject}”`, { kind: 'ok' });
  };
  const menu = (kind, x) => [
    { label: 'Change…', icon: 'edit', run: () => (kind === 'one' ? appointmentDialog(x) : seriesDialog(x)) },
    { label: 'Remove…', icon: 'trash', danger: true, run: () => remove(kind, x) },
  ];
  const row = (kind, x, title, sub, lead) => {
    const open = editable ? () => (kind === 'one' ? appointmentDialog(x) : seriesDialog(x)) : null;
    const r = h('div', { class: 'row tp-row' }, lead,
      h(open ? 'button' : 'span', { class: open ? 'link grow' : 'grow', type: open ? 'button' : null, onclick: open }, h('span', { class: 'title' }, title), sub ? h('span', { class: 'sub' }, sub) : null),
      editable ? h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${x.subject}`, onclick: (e) => { const b = e.currentTarget.getBoundingClientRect(); menuAt(b.left, b.bottom + 4, menu(kind, x), x.subject); } }, '⋯') : null);
    if (editable) r.addEventListener('contextmenu', (e) => { e.preventDefault(); menuAt(e.clientX, e.clientY, menu(kind, x), x.subject); });
    return r;
  };

  // Appointments under the day they start on; days gone by are dimmed.
  const today = midnight(new Date());
  const days = [];
  for (const a of ones) {
    const d = wall(a.startDateTime);
    const key = d ? midnight(d) : 0;
    if (!days.length || days[days.length - 1].key !== key) days.push({ key, items: [] });
    days[days.length - 1].items.push(a);
  }
  // Nodes, not a box of them: each heading keeps the space above it that it has after a group.
  const el = [
    !ones.length && !series.length ? [h('div', { class: 'cap' }, 'Calendar'), h('ak-empty', { heading: 'No appointments' })] : null,
    ones.length ? [h('div', { class: 'cap' }, 'Appointments'), h('div', { class: 'group tp-days' }, days.map((d) => h('div', { class: `tp-day${d.key < today ? ' past' : ''}` },
      h('div', { class: 'tp-date' }, when(new Date(d.key), 'dayLong')),
      d.items.map((a) => row('one', a, a.subject || '(no subject)', null, h('span', { class: 'tp-time' }, spanWords(a)))))))] : null,
    series.length ? [h('div', { class: 'cap' }, 'Series'), h('div', { class: 'group' }, series.map((s) => row('series', s, s.subject || '(no subject)', seriesWords(s), null)))] : null,
  ].flat().filter(Boolean);

  // ---------- dialogs: a change says that the old one is removed and the new one added
  const ask = (changing, word) => [changing ? `Saving adds the ${word} anew and then removes the one it was.` : '', usedSentence(used)].filter(Boolean).join(' ');
  const line = (label, control) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, label), h('span', { class: 'grow cam-ctl' }, control));

  function appointmentDialog(was = null) {
    const now = new Date();
    const start0 = was ? wall(was.startDateTime).getTime() : new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + 1).getTime();
    const end0 = was ? wall(was.endDateTime).getTime() : start0 + 3600000;
    const subject = h('ak-field', { value: was?.subject || '', 'aria-label': 'Subject', class: 'cam-in text' });
    const allDay = h('ak-switch', { checked: !!was?.allDayEvent, 'aria-label': 'All day' });
    const from = momentField({ label: 'From', value: start0 });
    const to = momentField({ label: 'To', value: end0 });
    // Whole days are typed as days: the last day is the one before the midnight the appointment ends at.
    const firstDay = momentField({ label: 'First day', value: midnight(new Date(start0)), date: true });
    const lastDay = momentField({ label: 'Last day', value: midnight(new Date(was?.allDayEvent ? end0 - 1000 : end0)), date: true });
    const timed = [line('From', from), line('To', to)];
    const whole = [line('First day', firstDay), line('Last day', lastDay)];
    const show = () => { for (const r of timed) r.hidden = allDay.checked; for (const r of whole) r.hidden = !allDay.checked; };
    allDay.addEventListener('change', show);
    show();
    const say = ask(!!was, 'appointment');
    return formDialog({ title: was ? `Change the appointment “${was.subject}”` : 'Add appointment', body: [say ? h('p', { class: 'ak-ask' }, say) : null, h('div', { class: 'group' }, line('Subject', subject), line('All day', allDay), timed, whole)],
      primary: { label: was ? 'Save' : 'Add', async run() {
        const one = { subject: String(subject.value || '').trim(), allDayEvent: !!allDay.checked };
        if (!one.subject) throw new Error('A subject is needed.');
        const [a, b] = allDay.checked ? [firstDay.value, lastDay.value] : [from.value, to.value];
        if (!Number.isFinite(a) || !Number.isFinite(b)) throw new Error('Set both times.');
        if (allDay.checked ? b < a : b <= a) throw new Error(allDay.checked ? 'The last day must not come before the first.' : 'The end must come after the start.');
        one.startDateTime = stamp(a);
        one.endDateTime = stamp(allDay.checked ? new Date(b).setDate(new Date(b).getDate() + 1) : b);
        if (was && ['subject', 'allDayEvent', 'startDateTime', 'endDateTime'].every((k) => one[k] === was[k])) return;
        await send({ add: { one }, ...(was ? { remove: { one: was } } : {}) });
      } } }).then((how) => { if (how === 'saved') toast(was ? `Saved the appointment “${subject.value.trim()}”` : `Added the appointment “${subject.value.trim()}”`, { kind: 'ok' }); });
  }

  function seriesDialog(was = null) {
    const s = was ? { ...was } : { recurrencePatternFrequency: 'Weekly', recurrencePatternInterval: 1, recurrencePatternDaysOfWeek: 62, recurrencePatternType: 'Explicit', recurrencePatternDayOfMonth: new Date().getDate(),
      recurrencePatternMonthOfYear: new Date().getMonth() + 1, recurrencePatternOccurrenceOfDayInMonth: 'First', recurrenceOccurrenceStartTime: '08:00:00', recurrenceOccurrenceDuration: '01:00:00', recurrenceRangeLimit: 'NoLimit',
      recurrenceRangeMaxOccurrences: 10, recurrenceRangeStartDate: stamp(midnight(new Date())), recurrenceRangeEndDate: stamp(midnight(new Date())) };
    if (s.recurrencePatternOccurrenceOfDayInMonth === 'None') s.recurrencePatternOccurrenceOfDayInMonth = 'First';
    const subject = h('ak-field', { value: was?.subject || '', 'aria-label': 'Subject', class: 'cam-in text' });
    const select = (label, value, options, change) => {
      const el = h('ak-select', { value: String(value), 'aria-label': label, class: 'cam-in' }, options.map(([v, t]) => h('option', { value: String(v) }, t)));
      el.addEventListener('change', (e) => { if (e.target === el) { change(String(e.detail ?? el.value)); paint(); } });
      return el;
    };
    const num = (label, key, low, high) => {
      const el = h('ak-field', { type: 'number', value: String(s[key] ?? low), min: String(low), max: String(high), step: '1', 'aria-label': label, class: 'cam-in' });
      el.addEventListener('input', () => { s[key] = Number(el.value); });
      return el;
    };
    const days = () => h('div', { class: 'chips', role: 'group', 'aria-label': 'Days' }, DAYS.map(([bit, name]) => {
      const b = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': String(!!(s.recurrencePatternDaysOfWeek & bit)) }, name.slice(0, 3));
      b.addEventListener('click', () => { s.recurrencePatternDaysOfWeek ^= bit; b.setAttribute('aria-pressed', String(!!(s.recurrencePatternDaysOfWeek & bit))); });
      return b;
    }));
    const time = (label, value) => h('ak-date', { type: 'time', value, label });
    const startAt = time('From', String(s.recurrenceOccurrenceStartTime).slice(0, 5));
    const endAt = time('To', hhmm(minutes(s.recurrenceOccurrenceStartTime) + minutes(s.recurrenceOccurrenceDuration)));
    const first = momentField({ label: 'First day', value: wall(s.recurrenceRangeStartDate).getTime(), date: true });
    const last = momentField({ label: 'Last day', value: wall(s.recurrenceRangeEndDate || s.recurrenceRangeStartDate).getTime(), date: true });
    const box = h('div', { class: 'group' });
    function paint() {
      const f = s.recurrencePatternFrequency;
      const units = (FREQUENCIES.find(([x]) => x === f) || FREQUENCIES[0])[2];
      const monthly = f === 'Monthly' || f === 'Yearly';
      const calculated = monthly && s.recurrencePatternType === 'Calculated';
      fill(box,
        line('Subject', subject),
        line('Repeats', select('Repeats', f, FREQUENCIES.map(([v, t]) => [v, t]), (v) => { s.recurrencePatternFrequency = v; })),
        line(`Every (${units})`, num('Every', 'recurrencePatternInterval', 1, 999)),
        f === 'Weekly' ? line('Days', days()) : null,
        monthly ? line('On', select('On', s.recurrencePatternType, [['Explicit', 'A date'], ['Calculated', 'A weekday']], (v) => { s.recurrencePatternType = v; })) : null,
        f === 'Yearly' ? line('Month', select('Month', s.recurrencePatternMonthOfYear, MONTHS.map((m, i) => [i + 1, m]), (v) => { s.recurrencePatternMonthOfYear = Number(v); })) : null,
        monthly && !calculated ? line('Day of the month', num('Day of the month', 'recurrencePatternDayOfMonth', 1, 31)) : null,
        calculated ? line('Which', select('Which', s.recurrencePatternOccurrenceOfDayInMonth, WHICH, (v) => { s.recurrencePatternOccurrenceOfDayInMonth = v; })) : null,
        calculated ? line('Days', days()) : null,
        line('From', startAt), line('To', endAt),
        line('First day', first),
        line('Ends', select('Ends', s.recurrenceRangeLimit, ENDS, (v) => { s.recurrenceRangeLimit = v; })),
        s.recurrenceRangeLimit === 'LimitByDate' ? line('Last day', last) : null,
        s.recurrenceRangeLimit === 'LimitByNumberOfOccurrences' ? line('Times', num('Times', 'recurrenceRangeMaxOccurrences', 1, 999)) : null);
    }
    paint();
    const say = ask(!!was, 'series');
    return formDialog({ title: was ? `Change the series “${was.subject}”` : 'Add series', wide: true, body: [say ? h('p', { class: 'ak-ask' }, say) : null, box],
      primary: { label: was ? 'Save' : 'Add', async run() {
        const f = s.recurrencePatternFrequency;
        const subjectText = String(subject.value || '').trim();
        if (!subjectText) throw new Error('A subject is needed.');
        if (!(s.recurrencePatternInterval >= 1 && s.recurrencePatternInterval <= 999 && Number.isInteger(s.recurrencePatternInterval))) throw new Error('Every must be a whole number from 1 to 999.');
        const usesDays = f === 'Weekly' || ((f === 'Monthly' || f === 'Yearly') && s.recurrencePatternType === 'Calculated');
        if (usesDays && !(s.recurrencePatternDaysOfWeek & 127)) throw new Error('Choose at least one day.');
        const [a, b] = [minutes(startAt.value), minutes(endAt.value)];
        if (!/^\d\d:\d\d/.test(String(startAt.value || '')) || !/^\d\d:\d\d/.test(String(endAt.value || '')) || a === b) throw new Error('The end must differ from the start.');
        if (!Number.isFinite(first.value)) throw new Error('Set the first day.');
        if (s.recurrenceRangeLimit === 'LimitByDate' && !(last.value >= first.value)) throw new Error('The last day must not come before the first.');
        const body = { subject: subjectText, recurrencePatternFrequency: f, recurrencePatternInterval: s.recurrencePatternInterval, recurrenceOccurrenceStartTime: `${hhmm(a)}:00`,
          recurrenceOccurrenceDuration: `${hhmm((b - a + 1440) % 1440)}:00`, recurrenceRangeStartDate: stamp(first.value), recurrenceRangeLimit: s.recurrenceRangeLimit };
        if (usesDays) body.recurrencePatternDaysOfWeek = s.recurrencePatternDaysOfWeek & 127;
        if (f === 'Monthly' || f === 'Yearly') {
          body.recurrencePatternType = s.recurrencePatternType;
          if (s.recurrencePatternType === 'Calculated') body.recurrencePatternOccurrenceOfDayInMonth = s.recurrencePatternOccurrenceOfDayInMonth; else body.recurrencePatternDayOfMonth = s.recurrencePatternDayOfMonth;
          if (f === 'Yearly') body.recurrencePatternMonthOfYear = s.recurrencePatternMonthOfYear;
        }
        if (s.recurrenceRangeLimit === 'LimitByDate') body.recurrenceRangeEndDate = stamp(last.value);
        if (s.recurrenceRangeLimit === 'LimitByNumberOfOccurrences') body.recurrenceRangeMaxOccurrences = s.recurrenceRangeMaxOccurrences;
        await send({ add: { series: body }, ...(was ? { remove: { series: was } } : {}) });
      } } }).then((how) => { if (how === 'saved') toast(was ? `Saved the series “${subject.value.trim()}”` : `Added the series “${subject.value.trim()}”`, { kind: 'ok' }); });
  }

  const actions = editable ? [h('button', { class: 'pill', type: 'button', onclick: () => appointmentDialog() }, 'Add appointment'), h('button', { class: 'pill', type: 'button', onclick: () => seriesDialog() }, 'Add series')] : [];
  return { el, actions };
}
