// The first-start tour: five pages shown once per installation, to the first who signs in (owner's
// decision, an exception to "no in-app help"). The service decides whether it is owed (`tour` of the
// session) and marks it shown for the one page that asks first (`POST /api/tour/shown`).
import { h } from './util.js';
import { post } from './api.js';
import { S } from './state.js';
import { client } from './client.js';

// Small drawings, no screenshots: lines in the colour of quiet text, the accent where the eye goes.
// Classes of app.css (`.tour-art`) give the colours, so both themes work.
const frame = (x, y, w, hh) => `<rect x="${x}" y="${y}" width="${w}" height="${hh}" rx="6" class="ln"/>`;
const ART = {
  browser: `${frame(60, 6, 200, 100)}<circle cx="72" cy="16" r="2.5" class="fl"/><circle cx="80" cy="16" r="2.5" class="fl"/><circle cx="88" cy="16" r="2.5" class="fl"/>
    <line x1="60" y1="26" x2="260" y2="26" class="ln"/><rect x="68" y="34" width="34" height="64" rx="3" class="fl"/>
    <rect x="110" y="34" width="70" height="30" rx="3" class="ac"/><rect x="184" y="34" width="68" height="30" rx="3" class="fl"/>
    <rect x="110" y="68" width="70" height="30" rx="3" class="fl"/><rect x="184" y="68" width="68" height="30" rx="3" class="fl"/>`,
  modes: `${frame(24, 22, 170, 26)}<circle cx="38" cy="35" r="5" class="ln"/><line x1="42" y1="39" x2="46" y2="43" class="ln"/><rect x="52" y="32" width="60" height="6" rx="3" class="ac"/>
    <rect x="24" y="54" width="170" height="16" rx="4" class="fl"/><rect x="32" y="59" width="90" height="6" rx="3" class="ln"/>
    <rect x="24" y="74" width="170" height="16" rx="4" class="no"/><rect x="32" y="79" width="70" height="6" rx="3" class="ln"/>
    <rect x="24" y="94" width="170" height="12" rx="4" class="no"/><rect x="32" y="97" width="80" height="6" rx="3" class="ln"/>
    <circle cx="262" cy="22" r="14" class="acs"/><circle cx="262" cy="22" r="5" class="ac"/>
    <circle cx="262" cy="52" r="9" class="ln"/><circle cx="262" cy="74" r="9" class="ln"/><circle cx="262" cy="96" r="9" class="ln"/>`,
  shifts: `<circle cx="104" cy="56" r="44" class="ln"/><path d="M104 12 A44 44 0 0 1 145.8 69.6" class="acs wide"/>
    <line x1="104" y1="56" x2="104" y2="24" class="ln"/><line x1="104" y1="56" x2="128" y2="66" class="ln"/><circle cx="104" cy="56" r="3" class="fl"/>
    <circle cx="190" cy="42" r="14" class="fl"/><circle cx="212" cy="42" r="14" class="ac"/><circle cx="234" cy="42" r="14" class="fl"/>
    <rect x="176" y="70" width="72" height="8" rx="4" class="ln"/><rect x="176" y="84" width="48" height="8" rx="4" class="ln"/>`,
  roles: [0, 1, 2, 3].map((r) => `<rect x="40" y="${16 + r * 22}" width="56" height="8" rx="4" class="ln"/>${[0, 1, 2, 3, 4, 5].map((c) => {
    const kind = (r * 7 + c * 3) % 4;
    const x = 120 + c * 26;
    const y = 20 + r * 22;
    return kind === 0 ? `<circle cx="${x}" cy="${y}" r="7" class="ac"/>` : kind === 1 ? `<path d="M${x} ${y - 7} A7 7 0 0 1 ${x} ${y + 7} Z" class="ac"/><circle cx="${x}" cy="${y}" r="7" class="ln"/>` : kind === 2 ? `<circle cx="${x}" cy="${y}" r="7" class="ln"/>` : `<circle cx="${x}" cy="${y}" r="2" class="fl"/>`;
  }).join('')}`).join(''),
  archive: `<rect x="40" y="6" width="116" height="40" rx="3" class="fl"/><rect x="164" y="6" width="116" height="40" rx="3" class="fl"/>
    <rect x="40" y="50" width="116" height="20" rx="3" class="no"/><rect x="164" y="50" width="116" height="20" rx="3" class="no"/>
    ${[0, 1, 2].map((r) => `<line x1="40" y1="${82 + r * 9}" x2="280" y2="${82 + r * 9}" class="ln"/><rect x="${60 + r * 20}" y="${80 + r * 9}" width="${120 - r * 30}" height="4" rx="2" class="fl"/><rect x="${90 + r * 14}" y="${81 + r * 9}" width="22" height="2" rx="1" class="ac"/>`).join('')}
    <line x1="160" y1="76" x2="160" y2="106" class="acs"/>`,
  alarms: `${[0, 1, 2, 3].map((r) => `<rect x="24" y="${10 + r * 24}" width="120" height="18" rx="4" class="${r === 0 ? 'fl' : 'no'}"/><circle cx="36" cy="${19 + r * 24}" r="5" class="${r < 2 ? 'ac' : 'ln'}"/><rect x="48" y="${16 + r * 24}" width="${70 - r * 8}" height="6" rx="3" class="ln"/>`).join('')}
    ${frame(160, 10, 136, 92)}<rect x="168" y="20" width="58" height="34" rx="3" class="fl"/><rect x="230" y="20" width="58" height="34" rx="3" class="fl"/>
    <line x1="168" y1="66" x2="288" y2="66" class="ln"/><circle cx="210" cy="66" r="3" class="ac"/>
    <rect x="168" y="80" width="36" height="12" rx="6" class="ac"/><rect x="208" y="80" width="36" height="12" rx="6" class="ln"/><rect x="248" y="80" width="36" height="12" rx="6" class="ln"/>`,
  beside: `${frame(30, 16, 120, 80)}<rect x="40" y="28" width="46" height="26" rx="3" class="ac"/><rect x="92" y="28" width="48" height="26" rx="3" class="fl"/><rect x="40" y="60" width="100" height="26" rx="3" class="fl"/>
    ${frame(170, 16, 120, 80)}<rect x="180" y="28" width="30" height="58" rx="3" class="fl"/><rect x="216" y="28" width="64" height="8" rx="4" class="ln"/><rect x="216" y="42" width="50" height="8" rx="4" class="ln"/><rect x="216" y="56" width="58" height="8" rx="4" class="ln"/>`,
};
const art = (name) => {
  const box = h('div', { class: 'tour-art', 'aria-hidden': 'true' });
  box.innerHTML = `<svg viewBox="0 0 320 112" width="320" height="112">${ART[name]}</svg>`;
  return box;
};

const docsLine = () => (S.docs ? [h('p', {}, 'The documentation lists every item under ', h('a', { href: 'docs/project/feature-status/index.html', target: '_blank', rel: 'noopener' }, 'Feature completeness'), '.')] : []);
const signs = 'You sign in with your own Milestone login, so Milestone decides what you may see and change. OpenXClient works beside the Management Client and the Smart Client and replaces neither.';
const key = () => `${client.keys} opens the smart bar in either mode: type a few letters of a camera, a view, an alarm or a page and press Enter.`;

/** The pages for who sees them: administrators, and everybody else (sub-administrators too; who has the Viewing mode alone is told of no other). */
function pages(admin) {
  if (admin) {
    return [
      { title: 'OpenXClient', art: 'browser', text: ['OpenXClient looks after the users, roles, devices, servers, rules and events of Milestone XProtect 2026 and shows its cameras live and recorded, in a browser.', signs] },
      { title: 'Two modes, one key', art: 'modes', text: ['Configuration holds the settings of Milestone and of OpenXClient. Viewing holds cameras live and recorded, alarms and exports. The round button at the top right switches between them.', key()] },
      { title: 'User groups and work schedules', art: 'shifts', text: ['XProtect has no groups for basic users, so OpenXClient keeps named lists of its own.', 'A work schedule names who works when: its basic users can sign in during their shift and are deactivated outside it. A group can also ask its members for a reason before they play back or export recordings.'] },
      { title: 'Roles at a glance', art: 'roles', text: ['All roles stand in one table: who is in which, and what each may do by area.', 'The role editor shows for each device where a permission comes from: the device itself, a group or the role’s overall security. A user in more than one role is marked, as Milestone adds up their permissions.'] },
      { title: 'What stays in Milestone’s clients', art: 'beside', text: ['Smart Wall, evidence lock profiles and webhooks stay in the Management Client, and so does making client profiles.', ...docsLine()] },
    ];
  }
  return [
    { title: 'OpenXClient', art: 'browser', text: ['OpenXClient shows the cameras of Milestone XProtect 2026 live and recorded, with their alarms and exports, in a browser.', signs] },
    S.viewingOnly ? { title: 'One key', art: 'modes', text: [`${client.keys} opens the smart bar: type a few letters of a camera, a view or an alarm and press Enter.`] }
      : { title: 'Two modes, one key', art: 'modes', text: ['Viewing holds cameras live and recorded, alarms and exports. Configuration shows what Milestone lets you see and change. The round button at the top right switches between them.', key()] },
    { title: 'Live, archive and export', art: 'archive', text: ['Several cameras play back on one clock, with a timeline of recordings and motion. Everything you pick opens in a tab, and a sequence shows the tabs in turn.', 'An export writes MP4, Matroska or still images of up to 16 cameras and 24 hours.'] },
    { title: 'Alarms beside the pictures', art: 'alarms', text: ['In the Viewing mode a strip at the foot of the side names the newest new alarm and how many there are; a press on it, or Alt+A, shows the alarms you may see over the cameras.', 'An alarm opens with its cameras, live or from its moment, and your grid stays as it is. Acknowledge, put on hold, close, assign or comment, one alarm or many at once.'] },
    { title: 'What stays in Milestone’s clients', art: 'beside', text: ['Audio, smart search and maps stay in the Smart Client. Exports here carry no audio, and the XProtect format with its signature and password is made there too.', ...docsLine()] },
  ];
}

/** Shows the five pages. Escape and × close at any page; the arrow keys turn them. */
function show(list) {
  let at = 0;
  const body = h('div', { class: 'tour-page' });
  const dots = h('span', { slot: 'foot', class: 'tour-dots', 'aria-hidden': 'true' }, list.map(() => h('i')));
  const skip = h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': 'skip' }, 'Skip');
  const back = h('button', { slot: 'foot', class: 'pill', type: 'button' }, 'Back');
  const next = h('button', { slot: 'foot', class: 'pill primary', type: 'button' }, 'Next');
  const done = h('button', { slot: 'foot', class: 'pill primary', type: 'button', 'data-close': 'done' }, 'Done');
  const d = h('ak-dialog', { label: list[0].title, class: 'tour' }, body, dots, skip, back, next, done);
  const turn = (to) => {
    if (to < 0 || to >= list.length) return;
    const moved = to !== at;
    at = to;
    const p = list[at];
    d.setAttribute('label', p.title);
    body.replaceChildren(art(p.art), ...p.text.map((t) => (typeof t === 'string' ? h('p', {}, t) : t)));
    [...dots.children].forEach((dot, i) => dot.classList.toggle('on', i === at));
    skip.hidden = at !== 0;
    back.hidden = at === 0;
    next.hidden = at === list.length - 1;
    done.hidden = at !== list.length - 1;
    // The focus stays on the way through: on the button that turns on, or the one that ends.
    if (moved) (at === list.length - 1 ? done : next).focus();
  };
  back.addEventListener('click', () => turn(at - 1));
  next.addEventListener('click', () => turn(at + 1));
  d.addEventListener('keydown', (e) => {
    if (e.target.closest('a')) return;
    if (e.key === 'ArrowRight') { e.preventDefault(); turn(at + 1); }
    if (e.key === 'ArrowLeft') { e.preventDefault(); turn(at - 1); }
  });
  d.addEventListener('close', (e) => { if (e.target === d) setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  turn(0);
  d.open();
  next.focus();
}

/**
 * After the shell is up: shows the tour when the service says it is owed. It is marked shown on the
 * service first; only the page that marked it shows it, so it appears once, whoever comes next. Not
 * over an open dialog: then it waits for the next start of the page.
 */
export async function offerTour() {
  if (!S.tour || document.querySelector('dialog[open]')) return;
  S.tour = false;
  const who = S.user;
  const admin = S.admin;
  let answer = null;
  try { answer = await post('tour/shown'); } catch { return; }
  if (!answer?.show) return;
  // Marked: it is shown now, after a dialog that opened meanwhile was closed.
  while (document.querySelector('dialog[open]')) {
    await new Promise((r) => setTimeout(r, 500));
    if (S.user !== who) return;
  }
  if (S.user !== who) return;
  show(pages(admin));
}
