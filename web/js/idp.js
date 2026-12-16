// The external identity provider Milestone signs users in with (src/api/loginproviders.rs): its settings, the claims it is
// asked for, and the two addresses that have to be entered elsewhere. A page of its own; `mount` fits into a tab as well.
import { h, fill, names, toast } from './util.js';
import { get, post, put, del } from './api.js';
import { confirmDialog, field, formDialog, menuAt, rowKeys, said, tag, tags } from './ui.js';
import { rows } from './fields.js';
import { go } from './nav.js';
import { pageEdits } from './rules.js';

const text = { canSet: true, valueType: 'string' };
const bool = { canSet: true, valueType: 'bool' };
const DEFS = { name: text, enabled: bool, authority: text, clientId: text, callbackPath: text, promptForLogin: bool, userNameClaimType: text, scopes: text };
const WORDS = { name: 'Name', enabled: 'Enabled', authority: 'Authority', clientId: 'Client ID', clientSecret: 'Client secret', callbackPath: 'Callback path', promptForLogin: 'Ask for the login every time', userNameClaimType: 'Claim for the user name', scopes: 'Scopes' };
const label = (key) => WORDS[key] || key;
const CALLBACK = '/signin-oidc';
const PLACE = 'Management Client: Tools > Options > External IDP > Redirect URIs for web clients';
const listed = (scopes) => String(scopes || '').split(/[\s,]+/).filter(Boolean);

export function mount(box, { chrome }) {
  let item = null; // the provider as Milestone has it, its scopes as one text; Milestone takes one provider only
  let where = null; // the addresses to enter elsewhere
  const body = h('div', { class: 'tabbody' });
  const title = { title: 'External identity provider', icon: 'login' };

  const edits = pageEdits({ item: () => item, word: label, undo: () => paint(), async write(changes, saved) {
    const body = { ...changes };
    if ('scopes' in body) body.scopes = listed(body.scopes);
    await put(`loginproviders/${item.id}`, body);
    saved();
    await load();
    toast('Saved to Milestone', { kind: 'ok' });
  } });

  async function load() {
    try {
      const { items } = await get('loginproviders');
      if (!box.isConnected) return;
      const p = items[0];
      item = p ? { ...p, scopes: p.scopes.join(' '), clientSecret: '' } : null;
      paint();
    } catch (e) {
      if (!box.isConnected) return;
      chrome(title);
      fill(body, h('ak-empty', { kind: 'error', heading: 'The identity provider could not be read', text: e.message }));
    }
  }
  async function readWhere() {
    try { where = await post('loginproviders/address'); } catch (e) { where = { said: e.message }; }
    if (box.isConnected && addresses.isConnected) paintAddresses();
  }

  // ---- the addresses
  const addresses = h('div', { class: 'conn-sect' });
  const address = (name, value, sub, state = null) => h('div', { class: 'row' },
    h('span', { class: 'grow' }, h('span', { class: 'title' }, name), h('span', { class: 'sub mono idp-address' }, value), sub ? h('span', { class: 'sub' }, sub) : null), state,
    navigator.clipboard ? h('button', { class: 'pill tiny', type: 'button', 'aria-label': `Copy: ${name}`, onclick: () => navigator.clipboard.writeText(value).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' })) }, 'Copy') : null);
  function paintAddresses() {
    if (!where) return fill(addresses);
    const state = where.taken === true ? said('done', 'Entered', 'on') : where.taken === false ? said('warn', 'Not entered', 'warn') : null;
    return fill(addresses, h('div', { class: 'cap' }, 'Redirect addresses'),
      where.page ? h('div', { class: 'group' },
        address('At the identity provider', `${where.callback}${item?.callbackPath || CALLBACK}`, ''),
        address('At Milestone', where.page, PLACE, state)) : null,
      where.said ? h('ak-banner', { kind: 'warn' }, where.said) : null);
  }

  // ---- the claims
  async function addClaim() {
    const name = field('Claim', { maxlength: 256 });
    const shown = field('Display name', { maxlength: 256 });
    const exact = h('ak-switch', {}, 'Case-sensitive');
    const done = await formDialog({ title: 'Add claim', body: [name, shown, exact], primary: { label: 'Add', async run() {
      if (!name.value.trim()) throw new Error('Type the name of the claim.');
      await post(`loginproviders/${item.id}/claims`, { name: name.value.trim(), displayName: shown.value.trim(), caseSensitive: !!exact.checked });
      await loadClaims();
    } } });
    if (done) toast(`Added claim “${name.value.trim()}”`, { kind: 'ok' });
  }
  // Only the claims: what is typed above stays.
  async function loadClaims() {
    const p = (await get('loginproviders')).items.find((x) => x.id === item?.id);
    if (p && item) { item.claims = p.claims; paintClaims(); }
  }
  const removeClaim = async (c) => {
    // Milestone takes away no claim a role goes by, and deletes no provider that has claims: said before it is asked.
    if (c.roles?.length) return toast(`“${c.name}” is used by ${names(c.roles.map((r) => `“${r.name}”`))}. Remove it there first.`, { kind: 'warn' });
    if (await confirmDialog('A role can no longer go by it.', { title: `Remove claim “${c.name}”?`, ok: 'Remove', danger: true, run: async () => { await del(`loginproviders/${item.id}/claims/${encodeURIComponent(c.id)}`); await loadClaims(); } })) toast(`Removed claim “${c.name}”`, { kind: 'ok' });
  };
  const claims = h('div', { class: 'group' });
  const claimOf = (el) => item.claims.find((c) => c.id === el.dataset.id);
  const claimMenu = (el, x, y) => { const c = claimOf(el); menuAt(x, y, [...(c.roles || []).map((r) => ({ label: `Open role “${r.name}”`, icon: 'shield', run: () => go(`role:${r.id}`, { tab: 'claims' }) })), c.roles?.length ? { sep: true } : null, { label: 'Remove…', icon: 'trash', danger: true, key: 'Del', run: () => removeClaim(c) }], c.name); };
  rowKeys(claims, '.row', { menu: claimMenu, del: (el) => removeClaim(claimOf(el)) });
  claims.addEventListener('click', (e) => { const b = e.target.closest('[data-more]'); if (b) { const at = b.getBoundingClientRect(); claimMenu(b.closest('.row'), at.left, at.bottom + 4); } });
  const paintClaims = () => fill(claims, item.claims.length ? item.claims.map((c) => h('div', { class: 'row', tabindex: '0', 'aria-label': c.name, dataset: { id: c.id } },
    h('span', { class: 'grow' }, h('span', { class: 'title' }, c.name), c.displayName && c.displayName !== c.name ? h('span', { class: 'sub' }, c.displayName) : null),
    c.caseSensitive || c.roles?.length ? tags(c.caseSensitive ? tag('equal', 'Case-sensitive') : null, (c.roles || []).map((r) => tag('shield', r.name))) : null,
    h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${c.name}`, dataset: { more: '' } }, '⋯'))) : h('ak-empty', { heading: 'No claims' }));

  // ---- the provider
  async function add() {
    const now = { name: '', authority: '', clientId: '', clientSecret: '', userNameClaimType: '', scopes: '' };
    const line = (key, more = {}) => field(label(key), { value: now[key], maxlength: key === 'authority' ? 2048 : key === 'clientSecret' ? 1024 : 256, oninput: (e) => { now[key] = String(e.currentTarget.value ?? ''); }, ...more });
    const done = await formDialog({ title: 'Add identity provider', body: [line('name'), line('authority', { placeholder: 'https://' }), line('clientId'), line('clientSecret', { type: 'password', autocomplete: 'new-password' }), line('userNameClaimType'), line('scopes')],
      primary: { label: 'Add', async run() {
        for (const key of ['name', 'authority', 'clientId', 'clientSecret']) if (!now[key].trim()) throw new Error(`${label(key)} is needed.`);
        const body = { name: now.name.trim(), authority: now.authority.trim(), clientId: now.clientId.trim(), clientSecret: now.clientSecret, promptForLogin: true };
        if (now.userNameClaimType.trim()) body.userNameClaimType = now.userNameClaimType.trim();
        if (listed(now.scopes).length) body.scopes = listed(now.scopes);
        await post('loginproviders', body);
        await load();
      } } });
    if (done) toast(`Added identity provider “${now.name.trim()}”`, { kind: 'ok' });
  }
  const remove = async () => {
    const { id, name } = item;
    if (item.claims.length) return toast('Remove its claims first: Milestone deletes no identity provider that has claims.', { kind: 'warn' });
    if (await confirmDialog('Everybody who signs in through it is locked out. When it is added again they get new accounts: their private views and what was set for them do not come back.',
      { title: `Delete identity provider “${name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`loginproviders/${id}`); for (const key of Object.keys(edits.changes)) delete edits.changes[key]; await load(); } })) toast(`Deleted identity provider “${name}”`, { kind: 'ok' });
  };

  function paint() {
    chrome({ ...title, actions: item ? [h('button', { class: 'pill', type: 'button', onclick: remove }, 'Delete')] : [h('button', { class: 'pill primary', type: 'button', onclick: add }, 'Add identity provider')] });
    if (!item) { fill(body, h('ak-empty', { heading: 'No identity provider' }), addresses); edits.mark(); return paintAddresses(); }
    const values = { ...item, ...edits.changes };
    const secret = h('ak-field', { type: 'password', autocomplete: 'new-password', class: 'cam-in text', 'aria-label': label('clientSecret'), maxlength: 1024, placeholder: item.hasSecret ? 'Leave empty to keep' : null, value: values.clientSecret || '' });
    secret.addEventListener('input', () => edits.set('clientSecret', String(secret.value ?? '')));
    const row = (...keys) => rows(keys, values, DEFS, edits.set, { label });
    paintClaims();
    fill(body, h('div', { class: 'cap' }, 'General'),
      h('div', { class: 'group' }, row('name', 'enabled', 'authority', 'clientId'), h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, label('clientSecret')), h('span', { class: 'grow cam-ctl' }, secret)), row('callbackPath', 'promptForLogin', 'userNameClaimType', 'scopes')),
      h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Claims'), h('button', { class: 'pill tiny', type: 'button', onclick: addClaim }, 'Add claim…')), claims,
      addresses, edits.bar);
    edits.mark();
    return paintAddresses();
  }

  chrome(title);
  fill(box, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  load();
  readWhere();
  return { update: () => true, dirty: edits.dirty, save: edits.save };
}
