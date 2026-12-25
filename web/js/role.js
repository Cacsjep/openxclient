// The role editor: general settings, overall security, permissions per device and per item (Smart Walls, view groups, events, plug-ins).
import { h, fill, icon, matches, plural, pool, byName, toast, findToggle } from './util.js';
import { get, post, put } from './api.js';
import { S, role as roleOf, reloadAll, sameId, onReset } from './state.js';
import { chip, loading, about, formDialog, confirmDialog, working, progressDialog, field, menuAt, rowKeys } from './ui.js';
import { go } from './nav.js';
import { numberError } from './sheet.js';
import * as dialogs from './dialogs.js';

let lookups = null;
const ICONS = { videoWalls: 'wall', viewGroups: 'folder', userDefinedEvents: 'bolt', matrix: 'tiles', accessControlGroups: 'lock', accessControlUnits: 'lock' };
const NEXT = { None: 'Allow', Allow: 'Deny', Deny: 'None' };
const labelOf = (key) => lookups.labels[key] || lookups.labels[key.toUpperCase()] || key.replace(/_/g, ' ').toLowerCase().replace(/^./, (c) => c.toUpperCase());
const options = (list) => list.map((o) => h('option', { value: o.id }, o.name));

/** Saves one area or one device through the route that takes a list of them; what Milestone refused is thrown. */
const one = (path) => async (item) => { const { errors } = await put(path, [item]); if (errors?.length) throw new Error(errors.join(' · ')); };

export function rolePage(main, { chrome, param, options: opened = {} }) {
  const listed = roleOf(param);
  if (!listed) return fill(main, h('ak-empty', { heading: 'This role is gone' }));
  let tab = opened.tab || 'general';
  let details = null;
  let dirty = false;
  let saver = null; // { label, run } of the open tab, when it has changes
  // Milestone lets only administrators change a role, and read its permissions: the others see what the role is, read-only.
  const readOnly = !S.admin;
  if (readOnly) tab = 'general';
  let runs = 0; // grows whenever a tab is built: what an earlier build still waits for (readings of Milestone) changes nothing any more
  const body = h('div', { class: 'tabbody' });
  const tabs = h('ak-seg', { value: tab, label: 'Role', hidden: readOnly }, [['general', 'General'], ['overall', 'Overall security'], ['devices', 'Devices'], ['items', 'Items'], ['claims', 'Claims']].map(([v, t]) => h('option', { value: v }, t)));

  const paintChrome = () => {
    if (readOnly) return chrome({ title: listed.name, icon: 'shield' });
    const admin = details?.isAdministrators;
    const save = saver && h('button', { class: 'pill primary', type: 'button', onclick: (e) => { e.currentTarget.disabled = true; e.currentTarget.classList.add('busy'); saver.run(); } }, saver.label);
    const discard = saver && h('button', { class: 'pill', type: 'button', onclick: () => show(tab, true) }, 'Discard');
    chrome({
      title: listed.name, icon: 'shield',
      actions: saver ? [discard, save] : [
        h('button', { class: 'pill', type: 'button', onclick: () => dialogs.roleMembers(listed) }, 'Members'),
        admin ? null : h('button', { class: 'pill', type: 'button', onclick: copy }, 'Copy'),
        admin ? null : h('button', { class: 'pill', type: 'button', onclick: remove }, 'Delete'),
      ],
    });
  };
  const changed = (s) => { saver = s; dirty = !!s; paintChrome(); };

  const copy = () => {
    const name = field('Name', { value: `${listed.name} (copy)` });
    formDialog({ title: `Copy “${listed.name}”`, body: [name], primary: { label: 'Copy role', async run() {
      if (!name.value.trim()) throw new Error('Give the role a name.');
      const made = await post('roleeditor/roles', { name: name.value.trim(), description: details?.description || '', copyFromRoleId: listed.id });
      await reloadAll(true);
      go(`role:${made.id}`);
      toast(`Created “${made.name}” as a copy of “${listed.name}”`, { kind: 'ok' });
    } } });
  };
  const remove = () => dialogs.deleteRole(listed, () => main.isConnected);

  async function show(which, force = false) {
    if (dirty && !force && !(await confirmDialog('The changes on this tab are not saved.', { title: 'Discard changes?', ok: 'Discard', danger: true }))) { tabs.value = tab; return; }
    if (!details) { tabs.value = tab; return; } // still reading the role
    tab = which;
    tabs.value = which;
    runs++;
    changed(null);
    fill(body, );
    if (details.isAdministrators && which !== 'general' && which !== 'claims') return fill(body, h('ak-empty', { heading: 'Full access' }));
    ({ general, overall, devices, items, claims })[which]();
  }
  tabs.addEventListener('change', (e) => { if (e.target === tabs) show(e.detail); });

  // ----- claims: who comes in through an external identity provider with one of these gets the role at the sign-in
  async function claims() {
    const run = runs;
    const base = `roleeditor/roles/${listed.id}/claims`;
    fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    let all;
    const read = async () => { all = await get(base); if (run === runs && main.isConnected) paint(); };
    const nameOf = (c) => `${c.name} = ${c.value}`;
    const providerOf = (c) => all.providers.find((p) => sameId(p.id, c.provider))?.name || 'Unknown provider';
    const list = h('div', { class: 'group' });
    const add = async () => {
      const offered = all.providers.flatMap((p) => p.claims.map((c) => ({ id: `${p.id}|${c.name}`, name: c.displayName || c.name })));
      const which = h('ak-select', { value: offered[0].id, label: 'Claim' }, options(offered));
      const value = field('Value', { maxlength: 256 });
      const done = await formDialog({ title: 'Add claim', body: [which, value], primary: { label: 'Add', async run() {
        if (!value.value.trim()) throw new Error('Type the value of the claim.');
        const at = which.value.indexOf('|');
        await post(base, { provider: which.value.slice(0, at), name: which.value.slice(at + 1), value: value.value.trim() });
        await read();
      } } });
      if (done) toast('Added the claim to the role', { kind: 'ok' });
    };
    const remove = async (c) => {
      if (await confirmDialog('Who has the role by it alone loses it at the next sign-in.', { title: `Remove “${nameOf(c)}” from “${listed.name}”?`, ok: 'Remove', danger: true, run: async () => { await post(`${base}/remove`, c); await read(); } })) toast('Removed the claim from the role', { kind: 'ok' });
    };
    const menu = (el, x, y) => { const c = all.items[el.dataset.at]; menuAt(x, y, [{ label: 'Remove…', icon: 'trash', danger: true, key: 'Del', run: () => remove(c) }], nameOf(c)); };
    rowKeys(list, '.row', { menu, del: (el) => remove(all.items[el.dataset.at]) });
    list.addEventListener('click', (e) => { const b = e.target.closest('[data-more]'); if (b) { const at = b.getBoundingClientRect(); menu(b.closest('.row'), at.left, at.bottom + 4); } });
    function paint() {
      const offered = all.providers.some((p) => p.claims.length);
      fill(list, all.items.map((c, i) => h('div', { class: 'row', tabindex: '0', 'aria-label': nameOf(c), dataset: { at: i } },
        h('span', { class: 'grow' }, h('span', { class: 'title' }, nameOf(c)), h('span', { class: 'sub' }, providerOf(c))),
        h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${nameOf(c)}`, dataset: { more: '' } }, '⋯'))));
      fill(body, h('div', { class: 'bar end' }, offered ? h('button', { class: 'pill tiny', type: 'button', onclick: add }, 'Add claim…') : h('button', { class: 'pill tiny', type: 'button', onclick: () => go('idp') }, 'External identity provider')),
        all.items.length ? list : h('ak-empty', { heading: offered ? 'No claims' : 'No identity provider has claims yet' }));
    }
    try { await read(); } catch (e) { if (run === runs && main.isConnected) fill(body, h('ak-empty', { kind: 'error', heading: 'The claims could not be read', text: e.message })); }
  }

  // ----- general
  function general() {
    const d = details;
    const off = d.isAdministrators || readOnly;
    const name = h('ak-field', { value: d.name, disabled: off });
    const about = h('ak-field', { value: d.description, disabled: off });
    const sw = (key) => h('ak-switch', { checked: d[key], disabled: off, label: key });
    const smart = sw('allowSmartClientLogOn'), web = sw('allowWebClientLogOn'), mobile = sw('allowMobileClientLogOn'), dual = sw('dualAuthorizationRequired'), anon = sw('makeUsersAnonymousDuringPtzSession');
    const times = (alwaysId) => [{ id: alwaysId, name: 'Always' }, ...lookups.timeProfiles.filter((t) => ![lookups.alwaysTimeProfileId, lookups.noTimeProfileId].some((x) => sameId(x, t.id))).sort((a, b) => byName(a.name, b.name))];
    const pick = (list, value) => h('ak-select', { value: list.find((o) => sameId(o.id, value))?.id || value || (d.isAdministrators ? list[0]?.id : ''), disabled: off, label: 'Profile' }, options(list));
    const login = pick(times(lookups.noTimeProfileId), d.logOnTimeProfileId);
    const deflt = pick(times(lookups.alwaysTimeProfileId), d.defaultTimeProfileId);
    const profile = pick([...lookups.clientProfiles].sort((a, b) => byName(a.name, b.name)), d.clientProfileId);
    const row = (text, control) => h('div', { class: 'row' }, h('span', { class: 'grow' }, text), control);
    const save = async () => {
      if (await working('Saving the role…', async () => {
        details = await put(`roleeditor/roles/${d.id}`, { ...d, name: name.value.trim(), description: about.value, allowSmartClientLogOn: smart.checked, allowWebClientLogOn: web.checked, allowMobileClientLogOn: mobile.checked, dualAuthorizationRequired: dual.checked, makeUsersAnonymousDuringPtzSession: anon.checked, logOnTimeProfileId: login.value, defaultTimeProfileId: deflt.value, clientProfileId: profile.value, read: d }); // with what this page had read: only what differs from it is written
        dirty = false;
        await reloadAll(true);
        go(`role:${d.id}`);
      }, 'Role saved', `role:${d.id}`)) return;
      paintChrome();
    };
    const el = h('div', {},
      d.isAdministrators ? h('ak-banner', { kind: 'info' }, 'Built-in administrators role: full access, read-only') : null,
      h('div', { class: 'group' }, row('Name', name), row('Description', about)),
      h('div', { class: 'cap' }, 'Sign in'),
      h('div', { class: 'group' }, row('Smart Client', smart), row('Web Client', web), row('Mobile', mobile), row('Allowed during', login), row('Dual authorization', dual)),
      h('div', { class: 'cap' }, 'Client'),
      h('div', { class: 'group' }, row('Smart Client profile', profile), row('Default time profile', deflt), row('Anonymous during PTZ sessions', anon)),
    );
    const edited = () => { if (!off) changed({ label: 'Save', run: save }); };
    el.addEventListener('input', edited);
    el.addEventListener('change', edited);
    fill(body, el);
  }

  // ----- overall security
  async function overall() {
    const wait = loading('Reading security areas');
    fill(body, wait.el);
    // Reading these is quick; only saving them waits for its turn in the service (see there).
    const per = lookups.permissionSeconds || 1;
    const me = runs;
    const away = () => me !== runs || tab !== 'overall' || !body.isConnected;
    let areas = [];
    const unread = []; // areas that could not be read: said above the list, so that a missing area is not taken for one without settings
    if (lookups.pluginAreasError) unread.push(['Plug-ins', lookups.pluginAreasError]);
    const read = (into) => async (ns) => {
      try {
        const o = await get(`roleeditor/roles/${listed.id}/overall/${ns.id}`);
        if (o) into.push({ ...o, before: { ...o.values } });
      } catch (e) { if (e.status !== 404) unread.push([ns.name || ns.id, e.message]); } // 404: an area this server does not have
    };
    await pool(lookups.namespaces, 6, read(areas), (done, total) => wait.step(done, total, 'areas'), away);
    if (away()) return;
    areas.sort((a, b) => byName(a.namespaceName, b.namespaceName));
    let term = '';
    let onlySet = false;
    // An area with many permissions shows what is set (and what was changed here); the rest is behind one button.
    const FOLD_ABOVE = 8;
    const unfolded = new Set(); // ids of the areas shown whole
    const list = h('div', { class: 'areas' });
    const named = (a, k) => a.labels?.[k.toUpperCase()] || labelOf(k); // a plug-in names its permissions itself
    const isChanged = (a) => Object.keys(a.values).some((k) => a.values[k] !== a.before[k]);
    const save = async () => {
      // With what this page had read of the area: the service writes only the permissions that differ from it.
      const send = areas.filter(isChanged).map(({ namespaceId, namespaceName, values, before }) => ({ namespaceId, namespaceName, values, before }));
      // Milestone takes them one at a time: the dialog says how far it is, and what failed stays listed.
      const { done, failed, left } = await progressDialog({ title: `Saving ${plural(send.length, 'area')}${send.length > 3 ? ` · ${about(send.length * per)}` : ''}`, items: send, name: (a) => a.namespaceName, doing: 'saving', job: one(`roleeditor/roles/${listed.id}/overall`) });
      if (away()) return;
      if (failed.length || left) {
        // What was not saved stays ticked and unsaved; what was saved is what is set now.
        for (const sent of done) { const a = areas.find((x) => x.namespaceId === sent.namespaceId); if (a) a.before = { ...a.values }; }
        toast(notSaved(done.length, failed.length, left, 'area'), { kind: failed.length ? 'bad' : 'warn' });
        paint();
        return mark();
      }
      toast(`${plural(send.length, 'area')} saved`, { kind: 'ok' });
      dirty = false;
      show('overall', true);
    };
    const mark = () => { const n = areas.filter(isChanged).length; changed(n ? { label: `Save (${plural(n, 'change')})`, run: save } : null); };
    const chipsOf = (a) => {
      const keys = Object.keys(a.values).sort((x, y) => byName(named(a, x), named(a, y)));
      const one = (k) => h('button', { class: `tri ${a.values[k].toLowerCase()}${a.values[k] !== a.before[k] ? ' changed' : ''}`, type: 'button', dataset: { key: k }, 'aria-label': `${named(a, k)}: ${a.values[k]}` }, named(a, k));
      const rest = keys.filter((k) => a.values[k] === 'None' && a.before[k] === 'None');
      // Whole: a short area, one that was opened, and while a search is typed (what was found must show).
      if (keys.length <= FOLD_ABOVE || !rest.length || term) return h('div', { class: 'chips' }, keys.map(one));
      const whole = unfolded.has(a.namespaceId);
      const more = h('button', { class: 'area-more', type: 'button', dataset: { more: '1' }, 'aria-expanded': String(whole) }, whole ? 'Only what is set' : `${rest.length} not set`);
      return h('div', { class: `chips${whole ? ' whole' : ''}` }, keys.filter((k) => whole || !rest.includes(k)).map(one), more);
    };
    const paint = () => {
      const rows = areas.filter((a) => (!onlySet || Object.values(a.values).some((v) => v !== 'None')) && matches(`${a.namespaceName} ${Object.keys(a.values).map((k) => named(a, k)).join(' ')}`, term));
      fill(list, ...(rows.length ? rows.map((a) => h('div', { class: 'area', dataset: { ns: a.namespaceId } },
        h('button', { class: 'area-name', type: 'button', 'data-tip': 'All: not set → allow → deny', dataset: { all: '1' } }, a.namespaceName),
        chipsOf(a))) : [h('ak-empty', { heading: 'No area matches' })]));
    };
    list.addEventListener('click', (e) => {
      const b = e.target.closest('button');
      const a = b && areas.find((x) => x.namespaceId === b.closest('.area').dataset.ns);
      if (!a) return;
      if (b.dataset.more) {
        if (!unfolded.delete(a.namespaceId)) unfolded.add(a.namespaceId);
        return paint();
      }
      if (b.dataset.all) {
        const keys = Object.keys(a.values);
        const to = NEXT[keys.every((k) => a.values[k] === a.values[keys[0]]) ? a.values[keys[0]] : 'None'];
        for (const k of keys) a.values[k] = to;
      } else a.values[b.dataset.key] = NEXT[a.values[b.dataset.key]] || 'Allow';
      paint();
      mark();
    });
    const trouble = h('div', {});
    const say = () => fill(trouble, unread.length ? h('ak-banner', { kind: 'bad' }, `${unread.length === 1 ? `The area “${unread[0][0]}” could not be read` : `${unread.length} areas could not be read (${unread.slice(0, 3).map(([n]) => n).join(', ')}${unread.length > 3 ? ', …' : ''})`}: ${unread[0][1]}`) : null);
    const still = h('p', { class: 'hint', role: 'status' });
    say();
    fill(body, trouble,
      h('div', { class: 'bar' }, chip('Only areas with settings', false, (on) => { onlySet = on; paint(); }), findToggle(h('ak-field', { type: 'search', placeholder: 'Search areas or permissions…', oninput: (e) => { term = e.currentTarget.value; paint(); } }), 'Search areas or permissions')),
      h('p', { class: 'hint tri-key' }, h('span', { class: 'none' }, 'Not set'), h('span', { class: 'allow' }, 'Allow'), h('span', { class: 'deny' }, 'Deny')),
      list, still);
    paint();
    // The areas of plug-ins may be many and come one after the other (the service paces them): meanwhile the others can be used.
    const more = [];
    if (!lookups.pluginAreas?.length) return;
    await pool(lookups.pluginAreas, 2, read(more), (done, total) => { if (!away()) still.textContent = `Reading the areas of plug-ins: ${total - done} to go`; }, away);
    if (away()) return;
    still.textContent = '';
    areas = [...areas, ...more].sort((a, b) => byName(a.namespaceName, b.namespaceName));
    say();
    paint();
  }

  // ----- devices
  let kind = opened.kind || '';
  let toGroup = opened.group || ''; // the device group the page was opened for, once
  let view = 'devices'; // or 'groups': what the role has on the device groups themselves
  function devices() {
    kind = kind || lookups.deviceKinds[0].resource;
    const picker = h('ak-select', { value: kind, label: 'Device type' }, lookups.deviceKinds.map((k) => h('option', { value: k.resource }, k.name)));
    picker.addEventListener('change', async (e) => {
      if (e.target !== picker) return;
      if (!(await leave('these devices'))) { picker.value = kind; return; }
      kind = e.detail;
      devices();
    });
    return grid({ tab: 'devices', box: body, lead: picker, thing: 'device', kind, now: () => kind, at: `devices/${kind}`, groupsAt: `groups/${kind}`, list: () => get(`roleeditor/devices/${kind}`) });
  }

  /** Another kind is chosen: true when there is nothing unsaved, or it may go. */
  async function leave(what) {
    if (dirty && !(await confirmDialog(`The changes for ${what} are not saved.`, { title: 'Discard changes?', ok: 'Discard', danger: true }))) return false;
    changed(null);
    return true;
  }

  // ----- items: what else has permissions of its own, as a tree of its kinds, and the chosen kind as the same table
  let kinds = null; // what Milestone has, read once while the page is open
  let item = ''; // the kind that is shown
  const open = new Set(['plugins']);
  async function items() {
    const me = runs;
    if (!kinds) {
      fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
      try { kinds = (await get('roleeditor/items')).kinds; } catch (e) {
        if (me === runs && main.isConnected) fill(body, h('ak-empty', { kind: 'error', heading: 'The items could not be read', text: e.message }));
        return;
      }
      if (me !== runs || !main.isConnected) return;
    }
    if (!kinds.length) return fill(body, h('ak-empty', { heading: 'No items with permissions' }));
    if (!kinds.some((k) => k.key === item)) item = kinds[0].key;
    const plugins = [...new Set(kinds.map((k) => k.plugin).filter(Boolean))].sort(byName);
    const tree = h('div', { class: 'tree', role: 'tree', 'aria-label': 'Items' });
    const box = h('div', {});
    const table = () => {
      const k = kinds.find((x) => x.key === item);
      return grid({ tab: 'items', box, thing: 'item', kind: item, now: () => item, at: `items/${item}`, list: async () => k.items.map((x) => ({ deviceId: x.id, deviceName: x.name || 'Without a name', groups: [] })) });
    };
    const row = (key, depth, name, text, kids) => {
      const el = h('div', { class: `tn${key === item ? ' cur' : ''}`, role: 'treeitem', tabindex: '-1', 'aria-selected': kids ? null : String(key === item), 'aria-expanded': kids ? String(open.has(key)) : null, dataset: { key, ...(kids ? { folds: '' } : {}) } },
        icon('chevron', `tw${kids ? '' : ' none'}`), icon(name, 'ti'), h('span', { class: 'tt' }, text));
      el.style.setProperty('--d', depth);
      return el;
    };
    const paint = (focus = '') => {
      const at = (plugin) => kinds.filter((k) => k.plugin === plugin).sort((a, b) => (plugin ? byName(a.name, b.name) : 0));
      fill(tree, at('').map((k) => row(k.key, 0, ICONS[k.key] || 'shield', k.name)),
        plugins.length ? row('plugins', 0, 'shapes', 'Plug-ins', true) : null,
        open.has('plugins') ? plugins.flatMap((p) => [row(`plugin:${p}`, 1, 'shapes', p, true), ...(open.has(`plugin:${p}`) ? at(p).map((k) => row(k.key, 2, 'shield', k.name)) : [])]) : null);
      const rows = [...tree.children];
      const to = rows.find((x) => x.dataset.key === (focus || item)) || rows[0];
      to.tabIndex = 0;
      if (focus) to.focus();
    };
    const press = async (el) => {
      const { key } = el.dataset;
      if ('folds' in el.dataset) { if (!open.delete(key)) open.add(key); return paint(key); }
      if (key === item || !(await leave('these items')) || tab !== 'items' || !tree.isConnected) return;
      item = key;
      paint(key);
      table();
    };
    tree.addEventListener('click', (e) => { const el = e.target.closest('.tn'); if (el) press(el); });
    tree.addEventListener('keydown', (e) => {
      const folds = e.target.getAttribute('aria-expanded');
      if ((e.key === 'ArrowRight' && folds === 'false') || (e.key === 'ArrowLeft' && folds === 'true')) { e.preventDefault(); press(e.target); }
    });
    rowKeys(tree, '.tn', { open: press });
    const shown = kinds.find((k) => k.key === item);
    if (shown.plugin) open.add(`plugin:${shown.plugin}`);
    fill(body, h('div', { class: 'role-items' }, tree, box));
    paint();
    return table();
  }

  // ----- the table of both tabs: a row for each thing of one kind, a column for each permission.
  // `at` and `groupsAt` are the routes of the kind, `now()` the kind chosen meanwhile, `box` what it fills.
  async function grid({ tab: mineTab, box, lead = null, thing, kind: mine, now, at, groupsAt = null, list }) {
    const kind = mine;
    let focus = '';
    let labels = {}; // the names Milestone shows for the permissions of this kind, for items
    const label = (key) => labels[key] || labelOf(key);
    const wait = loading('Reading permissions');
    fill(box, lead && h('div', { class: 'bar' }, lead), wait.el);
    const me = ++runs;
    const per = lookups.permissionSeconds || 1;
    // Built again (Discard, a save, another type of device) or left: what this build still waits for must not tick, paint or offer to save.
    const away = () => me !== runs || tab !== mineTab || mine !== now() || !box.isConnected;
    // Permissions are named in capitals here, whatever the task spells ("ptz_CONTROL"): the service writes its spelling.
    const up = (values) => Object.fromEntries(Object.entries(values || {}).map(([k, v]) => [k.toUpperCase(), v]));
    let rows = [];
    let groups = [];
    let overall = new Set();
    // The rows show what the role can do on each device (its effective permissions), read in one
    // request, and the groups come in one more; then what is set on each group is read, one after the other.
    // What is set on a device itself (`own`) is read when its row is changed.
    try {
      rows = await list();
      const [all, tree] = await Promise.all([get(`roleeditor/roles/${listed.id}/${at}`), groupsAt ? get(`roleeditor/roles/${listed.id}/${groupsAt}`).catch(() => ({ groups: [] })) : { groups: [] }]); // without the groups the devices still show
      for (const d of rows) { d.id = d.deviceId.toLowerCase(); d.can = up(all.devices[d.id]); d.own = null; d.before = null; }
      labels = all.labels || {};
      overall = new Set((all.overall || []).map((k) => k.toUpperCase()));
      groups = tree.groups.map((g) => ({ ...g, values: g.values && up(g.values), before: g.values && up(g.values) }));
    } catch (e) {
      if (away()) return;
      return fill(box, lead && h('div', { class: 'bar' }, lead), e.status === 501 ? h('ak-empty', { heading: 'Not with this Milestone', text: e.message }) : h('ak-empty', { kind: 'error', heading: `Could not read the ${thing}s`, text: e.message }));
    }
    if (away()) return;
    // One paced request for each group (the service keeps them for a while). Until all are there a tick that comes from
    // a group is not told from one set on the device, so nothing is shown before.
    const unread = groups.filter((g) => !g.values);
    const step = (done, total) => {
      wait.step(done, total, 'groups');
      wait.note(total - done > 3 ? about((total - done) * per) : '');
    };
    if (unread.length) step(0, unread.length);
    await pool(unread, 2, async (g) => {
      try { g.values = up(await get(`roleeditor/roles/${listed.id}/${groupsAt}/${g.id}`)); g.before = { ...g.values }; } catch (e) { g.failed = e.message; }
    }, (done, total) => { if (!away()) step(done, total); }, away);
    if (away()) return;
    // The devices the role may do something on first, then a line, then the others; each part by name. Decided once
    // when read, so that a row does not jump while it is ticked.
    for (const d of rows) d.given = Object.values(d.can).some(Boolean);
    rows.sort((a, b) => Number(b.given) - Number(a.given) || byName(a.deviceName, b.deviceName));
    const READ = 'GENERIC_READ';
    const allKeys = [...new Set([...rows.flatMap((d) => Object.keys(d.can)), ...groups.flatMap((g) => Object.keys(g.values || {}))])];
    const more = (values) => { for (const k of Object.keys(values)) if (!allKeys.includes(k)) allKeys.push(k); };
    const order = (list) => list.sort((a, b) => Number(b === READ) - Number(a === READ) || byName(label(a), label(b)));

    // Where a tick can come from besides the device itself: every group the device is in and
    // every group above those (Milestone adds them all up), and the role's overall security.
    const groupById = new Map(groups.map((g) => [g.id, g]));
    const above = new Map(); // device id to its groups and theirs
    for (const g of groups) for (const id of g.devices) {
      const set = above.get(id) || above.set(id, new Set()).get(id);
      for (let at = g; at && !set.has(at); at = groupById.get(at.parent)) set.add(at);
    }
    const givers = (d, k) => [...(above.get(d.id) || [])].filter((g) => g.before?.[k]);
    const elsewhere = (d, k) => overall.has(k) || givers(d, k).length > 0 || !!(d.own && d.can[k] && !d.before[k]);
    // What the row shows: before its own values are read what is effective, after that what
    // will be: set on the device or coming from elsewhere, and nothing without Read.
    const reads = (d) => (d.own ? d.own[READ] || elsewhere(d, READ) : d.can[READ]);
    const shows = (d, k) => (d.own ? !!(d.own[k] || elsewhere(d, k)) && (k === READ || !(READ in d.own) || !!reads(d)) : !!d.can[k]);
    const from = (d, k) => [...givers(d, k).map((g) => `group “${g.path}”`), ...(overall.has(k) ? ['the role’s overall security'] : [])].join(' and ');
    // 'own' (set on the device), 'in' (comes from elsewhere only), 'both', or '' while nobody knows.
    const origin = (d, k) => {
      if (!shows(d, k)) return '';
      const other = elsewhere(d, k);
      const direct = d.own ? d.own[k] : (other ? null : true);
      return other ? (direct ? 'both' : direct === null && !d.own ? 'in?' : 'in') : direct ? 'own' : '';
    };

    // Reads what is set on the device itself, once, before its row is changed: one paced request.
    const own = (d) => (d.reading ??= get(`roleeditor/roles/${listed.id}/${at}/${d.deviceId}`).then((values) => {
      d.own = up(values);
      d.before = { ...d.own };
      more(d.own);
    }, (e) => { d.reading = null; throw e; }));
    // Of all of `list`, before a whole column is ticked: one paced request each (one a second for the whole
    // service, 6.5), so more than a few are asked about first and read behind a dialog that can be stopped.
    // It ends when the tab or the page is left. True when every one of them is read; what was read stays read.
    const ASK_ABOVE = 10; // so many are read without a question: about ten seconds
    const ownAll = async (list) => {
      const todo = list.filter((d) => !d.own);
      if (todo.length > ASK_ABOVE) {
        const takes = about(todo.length * per);
        if (!(await confirmDialog(`It takes ${takes}: Milestone takes them one at a time.`, { title: `Read what is set on ${plural(todo.length, thing)}?`, ok: 'Read' })) || away()) return false;
        await progressDialog({ title: `Reading what is set on ${plural(todo.length, thing)} · ${takes}`, items: todo, name: (d) => d.deviceName, doing: 'reading', job: own, stop: away });
      } else {
        if (todo.length > 3) toast(`Reading what is set on ${plural(todo.length, thing)} takes ${about(todo.length * per)}: Milestone takes them one at a time.`);
        await pool(todo, 6, own, undefined, away);
      }
      return list.every((d) => d.own);
    };
    let term = '';
    let groupName = '';
    let every = !groupsAt; // an item has a handful of permissions: all are columns
    const paths = groups.map((g) => g.path);
    const isChanged = (x) => { const [now, was] = x.deviceId ? [x.own, x.before] : [x.values, x.before]; return !!now && Object.keys(now).some((k) => now[k] !== was[k]); };
    const table = h('div', { class: 'matrix-wrap' });
    // Ticks that still wait for what is set on their device (one paced request each): a save
    // pressed meanwhile waits for them, so that no tick the page shows is left out of it.
    const ticking = new Set();
    // What was ticked in a row whose device is still being read: shown as ticked through every
    // repaint until the reading has come and the tick is set.
    const pending = new Map();
    // While a save runs nothing is ticked and the bar is not built anew: what the save sends is what the page showed when Save was pressed.
    let saving = false;
    const save = async () => {
      if (saving || away()) return;
      saving = true;
      let again = false;
      try { again = await send(); } finally { saving = false; }
      if (again && !away()) { paint(); mark(); }
    };
    const send = async () => {
      while (ticking.size) await Promise.allSettled([...ticking]);
      if (away()) return;
      // The groups first: what they give decides what the devices still need.
      const todo = [...groups.filter(isChanged), ...rows.filter(isChanged)];
      const job = (x) => (x.deviceId
        ? one(`roleeditor/roles/${listed.id}/${at}`)({ deviceId: x.deviceId, deviceName: x.deviceName, before: x.before, values: x.own })
        : one(`roleeditor/roles/${listed.id}/${groupsAt}`)({ groupId: x.id, groupName: x.path, before: x.before, values: x.values }));
      // Nothing to send (the tick was taken back, or its device could not be read): nothing is said to be saved.
      if (!todo.length) return true;
      const { done, failed, left } = await progressDialog({ title: `Saving ${plural(todo.length, 'change')}${todo.length > 3 ? ` · ${about(todo.length * per)}` : ''}`, items: todo, name: (x) => x.deviceName || `Group ${x.path}`, doing: 'saving', job });
      if (away()) return;
      if (failed.length || left) {
        // What was not saved stays ticked and unsaved; what was saved is what is set now, and no longer comes "from elsewhere".
        for (const x of done) {
          if (x.deviceId) for (const k of Object.keys(x.own)) if (x.own[k] !== x.before[k]) x.can[k] = x.own[k];
          x.before = { ...(x.deviceId ? x.own : x.values) };
        }
        toast(notSaved(done.length, failed.length, left, 'change'), { kind: failed.length ? 'bad' : 'warn' });
        return true;
      }
      toast(`Permissions saved on ${[plural(todo.filter((x) => !x.deviceId).length, 'group'), plural(todo.filter((x) => x.deviceId).length, thing)].filter((t) => !t.startsWith('0 ')).join(' and ')}`, { kind: 'ok' });
      dirty = false;
      show(mineTab, true); // reads what is effective again: the rows of the devices show what the groups give now
    };
    const mark = () => {
      if (away() || saving) return;
      const [g, d] = [groups.filter(isChanged).length, rows.filter(isChanged).length];
      if (ticking.size && !(g + d)) return changed({ label: 'Save', run: save }); // a tick still waits for its device to be read: the page has a change already
      changed(g + d ? { label: `Save (${[g && plural(g, 'group'), d && plural(d, thing)].filter(Boolean).join(', ')} changed)`, run: save } : null);
    };
    // Nothing works without Read: ticking anything sets it on the device too, unless Read comes
    // from a group or the overall security already. Taking away the device's own Read clears its
    // row when no Read is left; what comes from elsewhere cannot be taken away here.
    const set = (d, key, on) => {
      if (!d.own || !(key in d.own)) return false;
      if (!on && !d.own[key]) return false; // only comes from elsewhere
      d.own[key] = on;
      if (on && key !== READ && READ in d.own && !reads(d)) d.own[READ] = true;
      if (!on && key === READ && !elsewhere(d, READ)) for (const k of Object.keys(d.own)) d.own[k] = false;
      return true;
    };
    const setGroup = (g, key, on) => {
      if (!g.values || !(key in g.values)) return;
      g.values[key] = on;
      if (on && READ in g.values) g.values[READ] = true;
    };
    // When and how far back the role may play what was recorded: kept by Milestone beside Playback,
    // so it can be set where Playback itself is set, on a device or a group.
    const timed = (x) => ['cameras', 'microphones', 'speakers', 'metadata'].includes(kind) && (x.deviceId && !x.own ? origin(x, 'PLAYBACK') === 'own' : !!(x.own || x.values)?.PLAYBACK && !!x.before?.PLAYBACK);
    const limitButton = (x, name) => h('button', { class: 'limit', type: 'button', dataset: { limit: '' }, 'data-tip': 'Limit playback…', 'aria-label': `${name}: limit playback…` }, icon('clock'));
    const limit = async (x) => {
      const at = `roleeditor/roles/${listed.id}/playback/${x.deviceId ? kind : lookups.deviceKinds.find((k) => k.resource === kind).groups}/${x.deviceId || x.id}`;
      let now = null;
      if (!(await working('Reading the limit…', async () => { now = await get(at); })) || away()) return;
      const unit0 = [1440, 60, 1].find((n) => now.back && now.back % n === 0) || 60;
      const named = now.profiles.map((p) => ({ id: p.id, name: p.id === 'Default' ? 'Default time profile of the role' : p.name }));
      const profile = h('ak-select', { value: now.profile, label: 'When' }, named.map((p) => h('option', { value: p.id }, p.name)));
      const many = h('ak-field', { type: 'number', min: '1', value: now.back ? String(now.back / unit0) : '', placeholder: 'No limit', label: 'Only the last' });
      const unit = h('ak-select', { value: String(unit0), label: 'Unit' }, [[1, 'Minutes'], [60, 'Hours'], [1440, 'Days']].map(([n, text]) => h('option', { value: String(n) }, text)));
      if (await formDialog({ title: `Limit playback: ${x.deviceName || x.name}`, body: [profile, h('div', { class: 'limit-back' }, many, unit)], primary: { label: 'Save', run: async () => {
        const typed = String(many.value).trim();
        const why = typed ? numberError('The limit', { MinValue: 1, whole: true }, typed) : '';
        if (why) throw new Error(why);
        await put(at, { profile: profile.value, back: typed ? Number(typed) * Number(unit.value) : 0 });
      } } }) === 'saved') toast(`Playback limit saved on “${x.deviceName || x.name}”`, { kind: 'ok' });
    };
    const tips = {
      own: () => `Set on this ${thing} itself`,
      both: (d, k) => `Set on this ${thing} itself, and it also comes from ${from(d, k) || 'elsewhere'}. Unticking takes away only what is set here.`,
      in: (d, k) => `Comes from ${from(d, k) || 'a group or the overall security'}, not from the ${thing}. It cannot be unticked here${givers(d, k).length ? ': press to go to the group' : overall.has(k) ? ': press to go to the overall security' : ''}.`,
      'in?': (d, k) => `Comes from ${from(d, k)}. Whether it is also set on the ${thing} itself shows once the row is read: press the name of the ${thing}.`,
    };
    let shown = [];
    let keys = [];
    const head = (first) => h('thead', {}, h('tr', {}, h('th', {}, first), keys.map((k) => h('th', {}, h('button', { class: 'colhead', type: 'button', dataset: { col: k }, 'data-tip': 'Tick or untick for all shown' }, label(k)))), h('th', { class: 'rest' })));
    // Columns as wide as a tick needs stand beside the names; the last, empty one takes what is left of the width.
    const cols = () => h('colgroup', {}, h('col'), keys.map(() => h('col')), h('col'));
    const paintDevices = () => {
      shown = rows.filter((d) => (!groupName || d.groups.some((p) => p === groupName || p.startsWith(`${groupName} / `))) && matches(`${d.deviceName} ${d.groups.join(' ')}`, term));
      fill(table, shown.length ? h('table', { class: 'matrix perm' }, cols(), head(groupsAt ? 'Device' : 'Item'),
        h('tbody', {}, shown.slice(0, 400).flatMap((d, i, all) => [i && all[i - 1].given && !d.given ? h('tr', { class: 'matrix-gap', 'aria-hidden': 'true' }, h('td', { colspan: keys.length + 2 })) : null, h('tr', { class: isChanged(d) ? 'changed' : '', dataset: { id: d.deviceId } },
          h('th', { scope: 'row' }, h('button', { class: `rowname${d.own ? ' read' : ''}`, type: 'button', dataset: { own: '1' }, 'data-tip': [d.groups.join(', '), d.own ? `The row shows what is set on the ${thing} itself and what comes from elsewhere` : `Press to read what is set on this ${thing} itself`].filter(Boolean).join(' · ') }, d.deviceName)),
          keys.map((k) => {
            const o = origin(d, k);
            const lost = !shows(d, k) && d.own?.[k] ? `Set on this ${thing}, but nothing counts without Read` : !shows(d, k) && givers(d, k).length ? `${from(d, k)} gives this, but nothing counts without Read` : null;
            const waits = pending.get(`${d.deviceId}|${k}`);
            if (waits !== undefined) return h('td', { class: 'mid' }, h('ak-check', { checked: waits, label: `${d.deviceName}: ${label(k)}`, dataset: { key: k } }));
            return h('td', { class: `mid${o ? ` o-${o.replace('?', '')}` : ''}`, 'data-tip': o ? tips[o](d, k) : lost },
              o.startsWith('in') ? h('button', { class: 'inh', type: 'button', dataset: { key: k }, 'aria-label': `${d.deviceName}: ${label(k)}, ${tips[o](d, k)}` }, '✓')
                : k in d.can || (d.own && k in d.own) ? h('ak-check', { checked: shows(d, k) || !!d.own?.[k], label: `${d.deviceName}: ${label(k)}`, dataset: { key: k } }) : null, k === 'PLAYBACK' && timed(d) ? limitButton(d, d.deviceName) : null);
          }), h('td', { class: 'rest' }))].filter(Boolean)))) : h('ak-empty', { heading: rows.length ? `No ${thing} matches` : `No ${thing}s of this type` }),
        shown.length > 400 ? h('p', { class: 'hint' }, `${shown.length - 400} more. Narrow the search to see them. Column headers still apply to all.`) : null);
    };
    const paintGroups = () => {
      shown = groups.filter((g) => (!groupName || g.path === groupName || g.path.startsWith(`${groupName} / `)) && matches(g.path, term));
      fill(table, shown.length ? h('table', { class: 'matrix perm' }, cols(), head('Group'),
        h('tbody', {}, shown.map((g) => h('tr', { class: `${isChanged(g) ? 'changed' : ''}${g.id === focus ? ' focus' : ''}`, dataset: { group: g.id } },
          h('th', { scope: 'row', 'data-tip': `${g.path} · ${plural(g.devices.length, 'device')} directly in it` }, h('span', { style: `padding-left: ${g.depth * 18}px` }, g.name), h('span', { class: 'sub' }, ` ${g.devices.length}`)),
          keys.map((k) => h('td', { class: 'mid', 'data-tip': g.failed || null }, g.values ? k in g.values && [h('ak-check', { checked: g.values[k], label: `Group ${g.path}: ${label(k)}`, dataset: { key: k } }), k === 'PLAYBACK' && timed(g) ? limitButton(g, `Group ${g.path}`) : null] : '–')), h('td', { class: 'rest' }))))) : h('ak-empty', { heading: groups.length ? 'No group matches' : 'No device groups of this type' }));
      const at = focus && table.querySelector('tr.focus');
      if (at) { at.scrollIntoView({ block: 'center' }); focus = ''; }
    };
    const paint = () => {
      keys = order(every ? [...allKeys] : allKeys.filter((k) => lookups.essentialKeys.some((e) => e.toUpperCase() === k)));
      if (!keys.length) keys = order([...allKeys]);
      (view === 'groups' && groupsAt ? paintGroups : paintDevices)();
    };
    const toGroups = (id) => { view = 'groups'; focus = id; seg.value = view; groupName = ''; if (groupPick) groupPick.value = ''; paint(); };
    // The column under the pointer is marked (the row marks itself): which box belongs to which permission.
    const hot = (e) => {
      const cell = e.type === 'pointerover' ? e.target.closest?.('td.mid, thead th:not(:first-child):not(.rest)') : null;
      const at = cell ? cell.cellIndex : -1;
      for (const x of table.querySelectorAll('.hot')) x.classList.remove('hot');
      if (at < 1) return;
      table.querySelector('colgroup')?.children[at]?.classList.add('hot');
      table.querySelector('thead tr')?.children[at]?.classList.add('hot');
    };
    table.addEventListener('pointerover', hot);
    table.addEventListener('pointerleave', hot);
    table.addEventListener('change', async (e) => {
      const c = e.target.closest('ak-check');
      if (!c) return;
      if (saving) { c.checked = !c.checked; return; }
      const [key, on, tr] = [c.dataset.key, c.checked, c.closest('tr')];
      if (tr.dataset.group) {
        setGroup(groups.find((g) => g.id === tr.dataset.group), key, on);
      } else {
        const d = rows.find((x) => x.deviceId === tr.dataset.id);
        if (!d) return;
        const [read, cell] = [own(d), `${d.deviceId}|${key}`];
        if (!d.own) pending.set(cell, on);
        ticking.add(read);
        mark(); // unsaved from the tick on, not from when Milestone has answered
        try { await read; } catch (err) { ticking.delete(read); pending.delete(cell); if (!away()) { toast(err.message, { kind: 'bad' }); paint(); mark(); } return; }
        ticking.delete(read);
        pending.delete(cell);
        if (away()) return;
        if (!set(d, key, on) && !on && shows(d, key)) toast(`${label(key)} comes from ${from(d, key) || 'elsewhere'}, not from the ${thing}: it cannot be unticked here.`);
      }
      paint();
      mark();
    });
    table.addEventListener('click', async (e) => {
      const lim = e.target.closest('button[data-limit]');
      if (lim) {
        const { id, group } = lim.closest('tr').dataset;
        return limit(group ? groups.find((g) => g.id === group) : rows.find((d) => d.deviceId === id));
      }
      const inh = e.target.closest('button.inh');
      const name = e.target.closest('button.rowname');
      if (inh || name) {
        const d = rows.find((x) => x.deviceId === (inh || name).closest('tr').dataset.id);
        if (name) { try { await own(d); } catch (err) { toast(err.message, { kind: 'bad' }); } if (!away()) paint(); return; }
        const giver = givers(d, inh.dataset.key)[0];
        if (giver) return toGroups(giver.id);
        if (overall.has(inh.dataset.key)) return show('overall');
        return;
      }
      const b = e.target.closest('button.colhead');
      if (!b || saving) return;
      const key = b.dataset.col;
      const list = [...shown];
      if (view === 'groups' && groupsAt) {
        const read = list.filter((g) => g.values && key in g.values);
        const on = !read.every((g) => g.values[key]);
        for (const g of read) setGroup(g, key, on);
      } else {
        const reading = ownAll(list); // a save pressed meanwhile waits for it, as for a single tick
        ticking.add(reading);
        let read = false;
        try { read = await reading; } catch (err) { ticking.delete(reading); if (!away()) { toast(err.message, { kind: 'bad' }); paint(); mark(); } return; }
        ticking.delete(reading);
        if (away()) return;
        // Not read to the end (declined, stopped, or some failed): what was read is kept, and nothing is ticked.
        if (!read) { paint(); mark(); return; }
        // On for every shown row that does not have it from anywhere, unless all have it: then
        // off, where it is set on the device itself. What comes from elsewhere stays.
        const on = !list.every((d) => !(key in d.own) || shows(d, key));
        for (const d of list) if (!on || !shows(d, key)) set(d, key, on);
      }
      paint();
      mark();
    });
    const groupPick = paths.length ? h('ak-select', { value: '', label: 'Device group' }, h('option', { value: '' }, 'All groups'), paths.map((g) => h('option', { value: g }, g))) : null;
    groupPick?.addEventListener('change', (e) => { if (e.target === groupPick) { groupName = e.detail; paint(); } });
    if (groupsAt) { // the tab Devices alone has groups: Items leaves alone how it is shown
      focus = groups.find((g) => sameId(g.id, toGroup))?.id || '';
      toGroup = '';
      if (focus) view = 'groups';
      if (!groups.length) view = 'devices';
    }
    const seg = h('ak-seg', { value: view, label: 'Rows' }, h('option', { value: 'devices' }, 'Devices'), h('option', { value: 'groups' }, `Groups (${groups.length})`));
    seg.addEventListener('change', (e) => { if (e.target === seg) { view = e.detail; paint(); } });
    const find = groupsAt ? 'Search devices or groups' : 'Search items';
    fill(box,
      h('div', { class: 'bar' }, lead, groups.length ? seg : null, groupPick, groupsAt ? chip('All permissions', false, (on) => { every = on; paint(); }) : null, findToggle(h('ak-field', { type: 'search', placeholder: `${find}…`, oninput: (e) => { term = e.currentTarget.value; paint(); } }), find)),
      h('p', { class: 'hint o-legend' }, h('span', {}, h('span', { class: 'o-key o-in' }, '✓'), groupsAt ? 'From a group or the overall security' : 'From the overall security'), h('span', {}, h('span', { class: 'o-key o-both' }, '✓'), `Also set on the ${thing}`)),
      table);
    paint();
  }

  // ----- start
  fill(main, tabs, body);
  chrome({ title: listed.name, icon: 'shield' });
  const wait = loading('Reading the role');
  fill(body, wait.el);
  (async () => {
    try {
      // The time and client profiles to choose from with it: one made a moment ago is there.
      const [known, role] = await Promise.all([get('roleeditor/lookups'), get(`roleeditor/roles/${listed.id}`)]);
      if (!main.isConnected) return; // left while it was read
      lookups = known;
      details = role;
      show(tab, true);
    } catch (e) {
      if (!main.isConnected) return;
      fill(body, h('ak-empty', { kind: 'error', heading: 'Could not read the role', text: e.message }));
    }
  })();
  return { update: () => true, dirty: () => dirty, stop: () => { runs++; } };
}
/** What a save that did not get through everything says: the rest stays ticked. */
const notSaved = (done, failed, left, what) => `${[failed ? `${failed} failed` : null, left ? `${left} not sent` : null].filter(Boolean).join(', ')}${done ? `, ${done} saved` : ''} of ${plural(done + failed + left, what)}. What was not saved is still marked: press Save to send it.`;
onReset(() => { lookups = null; });
