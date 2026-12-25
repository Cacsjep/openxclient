// What is asked and told of the program itself: the terms of use (accepted in the first setup, or once by an administrator of an
// installation from before there were terms), and a newer release, for administrators: a small notice after the sign-in, what is
// new in it, the link to its installer, and the card of the settings with the daily check. Nothing is installed from here.
import { h, fill, icon, kept, keep, toast, when as whenText } from './util.js';
import { get, post, put } from './api.js';
import { S } from './state.js';
import { formDialog } from './ui.js';
import { card } from './sheet.js';

/** The terms as they are read: the first line is the heading, a blank line parts the paragraphs. */
export const termsText = (terms) => h('div', { class: 'terms', tabindex: '0', role: 'document', 'aria-label': 'Terms of use' },
  terms.text.trim().split(/\n\s*\n/).slice(1).map((p) => h('p', {}, p.replace(/\n/g, ' '))));

/** For an administrator of an installation whose terms nobody accepted yet. Answers false when they were not accepted. */
export async function termsAccepted() {
  if (!S.admin) return true;
  let terms;
  try { ({ terms } = await get('settings/terms')); } catch { return true; } // asked again at the next start
  if (!terms) return true;
  return (await formDialog({ title: 'Terms of use', wide: true, body: [termsText(terms)], cancel: 'Sign out', primary: { label: 'I accept', run: () => post('settings/terms', { version: terms.version }) } })) === 'saved';
}

const LATER = 'oxc.updateLater'; // { user, version, until } of who pressed "Maybe later" in this browser
const LATER_FOR = 7 * 86400000;
let notice = null;
/** The notice goes with the one who was signed in. */
export function closeNotice() { notice?.remove(); notice = null; }

/** What is new, and the installer. The notes are text of a release: shown as text. */
function showRelease(r) {
  const parts = [];
  for (const line of r.notes.split('\n').map((l) => l.trim()).filter(Boolean)) {
    const heading = line.match(/^#+\s+(.*)/);
    const entry = line.match(/^[-*]\s+(?:\*\*(.+?)\*\*)?(.*)/);
    if (heading) parts.push(h('h4', {}, heading[1]));
    else if (entry) parts.push(h('p', { class: 'news' }, entry[1] ? h('b', {}, entry[1]) : null, entry[2]));
    else parts.push(h('p', {}, line));
  }
  return formDialog({ title: `What's new in OpenXClient ${r.version}`, wide: true, cancel: 'Close',
    body: [h('div', { class: 'terms', tabindex: '0' }, parts), h('p', { class: 'hint' }, 'Run the installer on the computer of the service. Settings and data stay.')],
    primary: { label: 'Download installer', run: () => { h('a', { href: r.installer, target: '_blank', rel: 'noopener noreferrer' }).click(); } } });
}

/** After the sign-in of an administrator: a newer release, unless they said "Maybe later" to it within a week. */
export async function tellUpdate() {
  closeNotice();
  if (!S.admin) return;
  const who = S.user;
  let state;
  try { state = await get('settings/updates'); } catch { return; }
  const r = state.release;
  if (!r || !state.daily || S.user !== who) return;
  let later = null;
  try { later = JSON.parse(kept(LATER) || 'null'); } catch { /* nothing that can be read */ }
  if (later && later.user === who && later.version === r.version && later.until > Date.now()) return;
  const pill = (text, run, cls = '') => h('button', { type: 'button', class: `pill small ${cls}`, onclick: run }, text);
  closeNotice();
  notice = h('div', { class: 'upd-note', role: 'status' },
    h('div', { class: 'upd-head' }, icon('sync'), h('b', {}, `OpenXClient ${r.version} is available`)),
    h('div', { class: 'upd-acts' },
      pill("See what's new", () => { closeNotice(); showRelease(r); }, 'primary'),
      pill('Maybe later', () => { keep(LATER, JSON.stringify({ user: who, version: r.version, until: Date.now() + LATER_FOR })); closeNotice(); }),
      h('button', { type: 'button', class: 'pill small', 'data-tip': 'Turns the daily check off for all administrators. It can be turned on again under Configuration.', onclick: async () => {
        try { await put('settings/updates', { daily: false }); closeNotice(); toast('The daily check is off', { kind: 'ok' }); } catch (e) { toast(e.message, { kind: 'bad' }); }
      } }, "Don't notify me")));
  document.body.append(notice);
}

/** The card of the settings. */
export async function loadUpdates(box) {
  const show = (s) => {
    const daily = h('ak-switch', { checked: s.daily || null, label: 'Check for a new version every day' });
    daily.addEventListener('change', async () => { try { show(await put('settings/updates', { daily: !!daily.checked })); if (!daily.checked) closeNotice(); } catch (e) { toast(e.message, { kind: 'bad' }); show(s); } });
    const now = h('button', { type: 'button', class: 'pill', onclick: async () => {
      now.disabled = true;
      now.classList.add('busy');
      try { show(await post('settings/updates/check')); } catch (e) { toast(e.message, { kind: 'bad' }); show(s); }
    } }, 'Check now');
    const said = s.release ? `Version ${s.release.version} is available` : s.error || (s.time ? 'This is the latest version' : 'Not checked yet');
    fill(box, card('Version', [
      h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, `OpenXClient ${s.current}`), h('span', { class: `sub${s.error && !s.release ? ' bad' : ''}`, 'data-tip': s.time ? `Checked ${whenText(s.time)}` : null }, said)),
        s.release ? h('button', { type: 'button', class: 'pill primary', onclick: () => showRelease(s.release) }, "See what's new") : null, now),
      h('div', { class: 'row' }, h('span', { class: 'grow' }, 'Check for a new version every day'), daily)], { icon: 'sync' }));
  };
  show(await get('settings/updates'));
}
