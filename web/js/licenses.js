// The page "Licence and system": the licence (as Management Client's "License information" has it) and the management
// server (the site's name to change, its version, computer and time zone to read), all as cards on one page. Also the
// figure on the Overview and the line before a hardware is added. The software licence code comes
// from the service in full only for administrators; the card and the line never get one.
import { h, fill, icon, ic, when, toast } from './util.js';
import { get, post } from './api.js';
import { sortable, formDialog, confirmDialog, menuAt, field } from './ui.js';
import { S } from './state.js';
import { chosen, rowsOf, section, card, fact, pair, facts } from './sheet.js';
import { pane, NAME_AT_MOST } from './device.js';

const EVERY = 60000;
/** A date of Milestone as a day; its words ("Unrestricted", "N/A") as they are, nothing as nothing. */
const day = (text) => (/^\d{4}-\d{2}-\d{2}/.test(text || '') ? when(`${text.slice(0, 10)}T00:00`, 'date') : text || '');
/** A table of the page, its columns sorted by a press on their head; a date sorts by the date, not its words. */
function table(label, heads, rows) {
  const sortBy = (v) => (typeof v === 'string' && /^\d{4}-\d{2}-\d{2}/.test(v) ? v.slice(0, 10) : undefined);
  const el = h('table', { class: 'matrix lic', 'aria-label': label },
    h('thead', {}, h('tr', {}, heads.map((t) => h('th', {}, t)))),
    h('tbody', {}, rows.map(([first, ...rest]) => h('tr', {}, h('th', { scope: 'row' }, first), rest.map((v) => {
      const date = sortBy(v?.date);
      return h('td', { class: v?.bad ? 'lic-bad' : null, dataset: date ? { value: date } : null }, String(v?.bad ?? v?.text ?? v ?? ''));
    })))));
  sortable(el, `licences.${label}`);
  return h('div', { class: 'matrix-wrap' }, el);
}
/** A day shown as `day` does, sorted by the date. */
const dayOf = (text) => ({ text: day(text), date: text });
/** A count that is a problem when it is not nothing. */
const red = (n) => (n > 0 ? { bad: n } : n);

/** A file as base64, for the service to hand to Milestone. */
async function base64(file) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let out = '';
  for (let i = 0; i < bytes.length; i += 0x8000) out += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(out);
}

/**
 * What an administrator does with the licence (section 6.9 of the guide): activate online with a login of My Milestone,
 * or offline: a request file out, the activated file back in; another licence file; automatic activation stopped. Each
 * goes to Milestone once; `shown` takes the page the service answers.
 */
function activation(last, shown) {
  const send = (what, body) => post(`licenses/${what}`, body).then((page) => { shown(page); return page; });
  const online = () => {
    const user = field('User name of My Milestone', { autocomplete: 'username' });
    const pass = field('Password', { type: 'password', autocomplete: 'current-password' });
    const automatic = h('ak-check', { checked: last().product?.activationAutomatic === true || null }, 'Activate automatically from now on');
    const before = last().activatedAs;
    // The user name of the last activation here, as a grey line: Milestone does not say which login it uses.
    const was = before?.user ? h('p', { class: 'hint' }, `Last activated here as ${before.user}${before.time ? `, ${when(before.time, 'date')}` : ''}`) : null;
    return formDialog({ title: 'Activate the licence online', body: [h('p', { class: 'ak-ask' }, 'The management server sends the licence to Milestone with this login and takes what comes back. The password is not kept.'), user, was, pass, automatic],
      primary: { label: 'Activate', async run() {
        if (!user.value.trim() || !pass.value) throw new Error('Give the user name and password of My Milestone.');
        await send('activate', { userName: user.value.trim(), password: pass.value, automatic: !!automatic.checked });
        pass.value = '';
      } } }).then((how) => { if (how === 'saved') toast('The licence is activated', { kind: 'ok' }); });
  };
  const request = async () => {
    const ok = await confirmDialog('', { title: 'Make a request file', ok: 'Make the file', body: h('p', { class: 'ak-ask' }, 'Activate it at My Milestone on a computer with internet, then take the activated file here.'),
      run: async () => {
        const page = await send('request', {});
        const bytes = Uint8Array.from(atob(page.file), (c) => c.charCodeAt(0));
        const a = h('a', { href: URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' })), download: `${(page.product?.slc || 'licence').replace(/[^\w.-]+/g, '_')}.lrq` });
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 10000);
      } });
    if (ok) toast('The request file is downloaded', { kind: 'ok' });
  };
  const file = (activated) => {
    const input = h('input', { type: 'file', accept: '.lic', class: 'cert-file' });
    return formDialog({ title: activated ? 'Take the activated licence file' : 'Change the licence file', enter: false,
      body: [h('p', { class: 'ak-ask' }, activated ? 'The file My Milestone gave for the request file of this management server.' : 'Another licence of Milestone takes the place of this one. Devices and products the new one does not cover lose their licence.'),
        h('label', { class: 'cert-pick' }, h('span', {}, 'Licence file'), input)],
      primary: { label: activated ? 'Take the file' : 'Change the licence', danger: !activated, async run() {
        const f = input.files[0];
        if (!f) throw new Error('Choose a licence file.');
        if (f.size > 1024 * 1024) throw new Error('This file is too large for a licence file.');
        await send(activated ? 'activated' : 'change', { license: await base64(f) });
      } } }).then((how) => { if (how === 'saved') toast(activated ? 'The activated licence is taken' : 'The licence file is changed', { kind: 'ok' }); });
  };
  const stop = () => confirmDialog('', { title: 'Stop automatic activation', ok: 'Stop it', body: h('p', { class: 'ak-ask' }, 'Changes of devices are then activated by hand, online or with a request file.'),
    run: () => send('stop-automatic', {}) }).then((ok) => { if (ok) toast('Automatic activation is stopped', { kind: 'ok' }); });
  const more = h('button', { class: 'pill icon', type: 'button', 'aria-label': 'More about the licence', 'data-tip': 'More', prop: { innerHTML: ic('more') } });
  more.addEventListener('click', () => {
    const r = more.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, [
      { label: 'Make a request file…', icon: 'download', run: request },
      { label: 'Take the activated file…', icon: 'upload', run: () => file(true) },
      { sep: true },
      { label: 'Change the licence file…', run: () => file(false) },
      last().product?.activationAutomatic === true ? { label: 'Stop automatic activation…', run: stop } : null,
    ].filter(Boolean), 'Licence');
  });
  return [h('button', { class: 'pill primary', type: 'button', onclick: online }, 'Activate online…'), more];
}

const SITE_FIELDS = [['Site', 'General', 'name', 'Site name', { maxLength: NAME_AT_MOST }]];

export function licensePage(main, { chrome }) {
  let last = {};
  let failed = null; // why the licences could not be read
  let shown = '';
  // The licence keeps itself current and is drawn into its own box; the cards of the site are the pane's, with what is typed.
  const box = h('div', { class: 'lic-box' });
  const head = h('div', {});
  let licenceCard = h('section', { hidden: true }); // the card Licence, beside those of the site
  const draw = () => {
    let next = h('section', { hidden: true });
    if (failed) { fill(head, failed.status === 403 ? h('ak-empty', { heading: 'Not for your account', text: failed.message }) : h('ak-empty', { kind: 'error', heading: 'Could not read the licences', text: failed.message })); fill(box); }
    else if (shown) next = licences(head, box, last);
    else { fill(head, h('ak-empty', { kind: 'loading', heading: 'Reading the licences' })); fill(box); }
    if (licenceCard.isConnected) licenceCard.replaceWith(next);
    licenceCard = next;
  };
  const entries = (cfg) => (cfg.site ? chosen(SITE_FIELDS, 'site', cfg.site, cfg.definitions?.site) : []);
  // A site that cannot be read leaves its cards out.
  const page = (cfg, x) => {
    draw();
    const site = cfg.site;
    return [head, h('div', { class: 'set-cards lic-top' }, licenceCard,
      site ? section('Management server', rowsOf(entries(cfg), 'Site', 'General', x), facts(pair('Version', site.version), pair('Computer', site.computer), pair('Time zone', site.timeZone))) : null), box];
  };
  const side = pane({ tabs: [['all', 'Licence and system']], store: 'oxc.system.tab', base: 'site', own: 'site', parts: new Set(), locked: false,
    read: async () => { const [cfg] = await Promise.all([get('site').catch(() => ({ site: null })), readLicences()]); return cfg; },
    entries, draw: (tab, cfg, x) => page(cfg, x) });
  chrome({ title: 'Licence and system', icon: 'info', actions: S.admin ? activation(() => last, (page) => { take(page); draw(); }) : [] });
  fill(main, h('div', { class: 'srv-page' }, side.el));
  // Answers whether the licences are other than shown.
  const take = (l) => {
    const text = JSON.stringify(l);
    if (text === shown) return false; // nothing new: nothing flickers
    shown = text;
    last = l;
    failed = null;
    return true;
  };
  async function readLicences() {
    try { return take(await get('licenses')); } catch (e) { shown = ''; failed = e; return true; }
  }
  side.reload();
  // The licences keep themselves current while the page is open; the fields of the site are left as they are.
  const timer = setInterval(async () => {
    if (!main.isConnected) { clearInterval(timer); return; }
    if (!document.hidden && (await readLicences()) && main.isConnected && box.isConnected) draw();
  }, EVERY);
  return { update: () => true, dirty: side.dirty, save: side.save, stop: () => clearInterval(timer) };
}

/** The licences as the page shows them: warnings into `head`, the tables into `box`; answers the card Licence, which stands beside those of the site. */
function licences(head, box, l) {
  const p = l.product;
  const code = fact('Software license code', p.slc, 'lic-v');
  if (code && l.slcMasked) code.dataset.tip = 'Only administrators see the whole code.';
  const rows = [fact('Product', p.name), code, fact('Milestone Care', [p.careLevel, p.careId && `ID ${p.careId}`].filter(Boolean).join(' · ')),
    fact('Activation', [p.activationAutomatic === true ? 'Automatic' : p.activationAutomatic === false ? 'Manual' : '', l.activatedAs?.user].filter(Boolean).join(' · '))];
  fill(head, l.warnings.map((w) => h('ak-banner', { kind: w.level === 'bad' ? 'bad' : 'warn' }, w.text)));
  const note = l.details.some((x) => x.note) ? h('p', { class: 'hint' }, l.details.filter((x) => x.note).map((x) => `${x.type}: ${x.note}`).join(' · ')) : null;
  fill(box,
    card('Installed products', table('Installed products', ['Product', 'Software license code', 'Expiration date', 'Milestone Care Plus', 'Milestone Care Premium'], l.products.map((x) => [x.product, x.slc, dayOf(x.expiration), dayOf(x.carePlus), dayOf(x.carePremium)])), { icon: 'tag' }),
    card('Licences of all sites', table('Licences of all sites', ['License type', 'Activated'], l.overview.map((x) => [x.type, x.activated])), { icon: 'tag' }),
    card('Licences of this site', [table('Licences of this site', ['License type', 'Activated', 'Changes without activation', 'In grace period', 'Grace period expired', 'Without license'],
      l.details.map((x) => [x.type, x.activated, x.changesWithoutActivation, x.inGrace > 0 ? `${x.inGrace}${/^\d{4}-/.test(x.firstGraceExpiration) ? ` (first expires ${day(x.firstGraceExpiration)})` : ''}` : 0, red(x.graceExpired), red(x.notLicensed)])), note], { icon: 'tag' }));
  return card('Licence', rows, { icon: 'tag' });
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
      fill(el, f.beforeAdding ? [warn ? icon('warn', 'lic-warn') : null, f.beforeAdding.replace(/, as Milestone counts them\.?$/, '').replace(/\.$/, '')] : []);
      el.classList.toggle('warn', !!warn);
      el.hidden = !f.beforeAdding;
    } catch { el.hidden = true; }
  };
  again();
  return { el, again };
}
