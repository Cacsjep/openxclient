// The licences of Milestone: the page "License information" (as Management Client has it), the
// figure on the Overview and the line before a hardware is added. The software licence code comes
// from the service in full only for administrators; the card and the line never get one.
import { h, fill, ic } from './util.js';
import { get } from './api.js';

const EVERY = 60000;
/** A date of Milestone as a day; its words ("Unrestricted", "N/A") as they are, nothing as a dash. */
const day = (text) => (/^\d{4}-\d{2}-\d{2}/.test(text || '') ? text.slice(0, 10) : text || '–');
const table = (label, heads, rows) => h('div', { class: 'matrix-wrap' }, h('table', { class: 'matrix lic', 'aria-label': label },
  h('thead', {}, h('tr', {}, heads.map((t) => h('th', {}, t)))),
  h('tbody', {}, rows.map(([first, ...rest]) => h('tr', {}, h('th', { scope: 'row' }, first), rest.map((v) => h('td', v?.bad ? { class: 'lic-bad' } : {}, String(v?.bad ?? v ?? ''))))))));
/** A count that is a problem when it is not nothing. */
const red = (n) => (n > 0 ? { bad: n } : n);

export function licensePage(main, { chrome }) {
  chrome({ title: 'License information', icon: 'tag' });
  const box = h('div', {});
  fill(main, box);
  fill(box, h('ak-empty', { kind: 'loading', heading: 'Reading the licences' }));
  let shown = '';
  const show = (l) => {
    const text = JSON.stringify(l);
    if (text === shown) return; // nothing new: nothing flickers
    shown = text;
    const p = l.product;
    const row = (name, value, tip) => h('div', { class: 'row' }, h('span', { class: 'grow' }, name), h('span', { class: 'sec lic-v', 'data-tip': tip || null }, value || '–'));
    fill(box,
      l.warnings.map((w) => h('ak-banner', { kind: w.level === 'bad' ? 'bad' : 'warn' }, w.text)),
      h('div', { class: 'cap' }, 'Licensed to'),
      h('div', { class: 'group' },
        row('Product', p.name),
        row('Software license code', p.slc, l.slcMasked ? 'Only administrators see the whole code.' : null),
        row('Milestone Care', [p.careLevel, p.careId && `ID ${p.careId}`].filter(Boolean).join(' · ')),
        row('Activation', p.activationAutomatic === true ? 'Automatic' : p.activationAutomatic === false ? 'Manual' : '')),
      h('div', { class: 'cap' }, 'Installed products'),
      table('Installed products', ['Product', 'Software license code', 'Expiration date', 'Milestone Care Plus', 'Milestone Care Premium'], l.products.map((x) => [x.product, x.slc, day(x.expiration), day(x.carePlus), day(x.carePremium)])),
      h('div', { class: 'cap' }, 'License overview – all sites'),
      table('License overview, all sites', ['License type', 'Activated'], l.overview.map((x) => [x.type, x.activated])),
      h('div', { class: 'cap' }, 'License details – current site'),
      table('License details, current site', ['License type', 'Activated', 'Changes without activation', 'In grace period', 'Grace period expired', 'Without license'],
        l.details.map((x) => [x.type, x.activated, x.changesWithoutActivation, x.inGrace > 0 ? `${x.inGrace}${/^\d{4}-/.test(x.firstGraceExpiration) ? ` (first expires ${day(x.firstGraceExpiration)})` : ''}` : 0, red(x.graceExpired), red(x.notLicensed)])),
      l.details.some((x) => x.note) ? h('p', { class: 'hint' }, l.details.filter((x) => x.note).map((x) => `${x.type}: ${x.note}`).join(' · ')) : null);
  };
  const read = async () => {
    try { show(await get('licenses')); } catch (e) {
      if (!main.isConnected) return;
      shown = '';
      fill(box, e.status === 403 ? h('ak-empty', { heading: 'Not for your account', text: e.message }) : h('ak-empty', { kind: 'error', heading: 'Could not read the licences', text: e.message }));
    }
  };
  // The page keeps itself current while it is open.
  const timer = setInterval(() => { if (!main.isConnected) clearInterval(timer); else if (!document.hidden) read(); }, EVERY);
  read();
  return { update: () => true, stop: () => clearInterval(timer) };
}

// ---------- the device licences in numbers (read by the service, never with a licence code)

let figures = null;
let asked = 0;
/** The figures as last read, for the Overview; asks again when they are older than a minute. `then` is called when the first ones came. */
export function deviceLicences(then) {
  if (Date.now() - asked > EVERY) {
    asked = Date.now();
    get('licenses/devices').then((f) => { const first = !figures; figures = f; if (first) then?.(); }, () => { /* the next round asks again */ });
  }
  return figures;
}

/** The line before a hardware is added: how many device licences are free. Hidden when Milestone does not say; never in the way. */
export function licenceNote() {
  const el = h('p', { class: 'hint lic-note', hidden: true });
  const again = async () => {
    try {
      const f = await get('licenses/devices');
      const warn = f.known && (f.free === 0 || f.notLicensed > 0);
      fill(el, f.beforeAdding ? [warn ? h('span', { class: 'lic-warn', prop: { innerHTML: ic('warn') } }) : null, f.beforeAdding.replace(/, as Milestone counts them\.?$/, '').replace(/\.$/, '')] : []);
      el.classList.toggle('warn', !!warn);
      el.hidden = !f.beforeAdding;
    } catch { el.hidden = true; }
  };
  again();
  return { el, again };
}
