// A reason before recordings are opened. Who is a member of a user group that asks for one
// ("Ask for a reason before playback and export") gives it before the Archive opens, before the
// recordings of an alarm play, and in the export dialog. The service decides (S.reason, from the
// session) and refuses without one (src/api/reasons.rs); the page only asks first.
import { h } from './util.js';
import { get } from './api.js';
import { S, onReset } from './state.js';
import { formDialog } from './ui.js';

export const REASON_MOST = 500;
let held = ''; // the reason of the Archive opening that is going on in the Viewing mode
let opening = null; // the question of the Archive that is open now
let question = null; // its dialog, closed when the reason is forgotten (Live chosen, or a link to Live)
let era = 0; // an answer to a question asked before the reason was forgotten holds nothing
const asking = new Set(); // the questions open now, closed when the Viewing mode goes or nobody is signed in

/** Asks the service whether a reason is asked of this user now: a group may have been switched since the session was read. */
async function current() {
  try { const s = await get('session'); if (s?.user === S.user) S.reason = !!s.reason; } catch { /* the last answer holds */ }
  return !!S.reason;
}

/** The reason given for the Archive that is open, sent with every socket of it ('' when none). */
export const heldReason = () => held;
/** The Archive was left (Live chosen, the Viewing mode gone, signed out): the next opening asks again. */
export const forgetReason = () => { held = ''; opening = null; era++; if (question) { const d = question; question = null; close(d); } };
const close = (d) => { d.dataset.gone = '1'; asking.delete(d); try { d.close(); } catch { /* closed already */ } };
/** Closes a question that is open (as Cancel): what would have opened with its answer is gone. */
export const closeReasonQuestions = () => { for (const d of [...asking]) close(d); asking.clear(); };
onReset(() => { forgetReason(); closeReasonQuestions(); });
/** Whether a reason is owed before the Archive of the Viewing mode opens. */
export const reasonOwed = () => !!S.reason && !held;

/** The question. Answers the reason, '' when none is asked, or null when it was cancelled.
 *  `refused`: the service has just refused for want of one, which is newer than the session the page read last. */
export async function askReason({ refused = false, shown } = {}) {
  if (refused) S.reason = true;
  if (!(await current())) return '';
  const field = reasonField();
  let given = null;
  const outcome = await formDialog({ title: 'Why do you open the recordings?', body: [field], enter: false, ready: () => { const d = field.closest('ak-dialog'); if (d) { asking.add(d); d.addEventListener('close', () => asking.delete(d)); shown?.(d); } setTimeout(() => field.querySelector('textarea')?.focus(), 80); }, primary: { label: 'Open', run: () => { given = reasonOf(field); } } });
  return outcome === 'saved' ? given : null;
}

/** For the Archive of the Viewing mode: asks once per opening and holds the reason. Answers whether it may open
 *  (false also when the reason was forgotten while the question was open). */
export function openArchive(how) {
  if (opening) return opening;
  const mine = era;
  const asked = askReason({ ...how, shown: (d) => { if (mine === era) question = d; } }).then((reason) => { if (mine !== era) return false; if (reason !== null) held = reason; return reason !== null; }).finally(() => { if (opening === asked) opening = null; if (mine === era) question = null; });
  opening = asked;
  return asked;
}

/** The field "Reason" of a dialog; for the export dialog `whenAsked()` answers it, or null when no reason is asked. */
export function reasonField() {
  return h('ak-field', { label: 'Reason', rows: '3', maxlength: String(REASON_MOST) });
}
export async function whenAsked() {
  return (await current()) ? reasonField() : null;
}
/** What was written into the field, or the sentence that it is empty. */
export function reasonOf(field) {
  const text = String(field.value || '').trim();
  if (!text) throw new Error('Write the reason first.');
  return text.slice(0, REASON_MOST);
}
