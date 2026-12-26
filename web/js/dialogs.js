// The dialogs: user group, basic user, Windows accounts, new role, deleting a role, members of a role,
// new work schedule, the shift of a day.
import { h, plural, toast, when } from './util.js';
import { get, post, put, del } from './api.js';
import { S, groupsOf, membersOf, isAdminRole, isAdminUser, isDisabled, isControlled, withoutAdmins, reloadAll, reloadLocal } from './state.js';
import { formDialog, confirmDialog, field, chip, adminsLocked, delta } from './ui.js';
import { picker, userPicker } from './picker.js';
import { go } from './nav.js';

const stop = (sentence) => { throw new Error(sentence); };

// ---------- user group

export function userGroup({ existing = null, users = [] }) {
  const dropped = withoutAdmins(users);
  if (dropped.admins.length) toast(`${dropped.admins.map((u) => u.displayName).join(', ')}: administrators cannot be in a user group.`, { kind: 'warn' });
  users = dropped.ok;
  const before = new Set((existing?.members || []).map((m) => m.sid.toUpperCase()));
  const picked = new Set(existing ? before : users.map((u) => u.sid.toUpperCase()));
  const name = field('Name', { value: existing?.name || '' });
  const about = field('Description', { value: existing?.description || '' });
  // Its members give a reason before they open recordings or export them (reasons.js; the service decides).
  const askReason = h('ak-switch', { checked: !!existing?.askReason }, 'Ask for a reason before playback and export');
  const count = h('span', { class: 'sec' });
  const paintCount = () => { count.textContent = delta(picked, existing ? before : picked); };
  // Members of the group that Milestone does not list (a Windows account in no role) stay choosable.
  const known = new Map(S.data.users.map((u) => [u.sid.toUpperCase(), u]));
  for (const m of existing?.members || []) if (!known.has(m.sid.toUpperCase())) known.set(m.sid.toUpperCase(), m);
  const picker = userPicker({ users: [...known.values()], picked, locked: adminsLocked([...known.values()], picked), change: paintCount });
  paintCount();

  return formDialog({
    title: existing ? `Edit group “${existing.name}”` : 'New user group',
    wide: true,
    body: [name, about, askReason, h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Members'), count), picker.el],
    primary: {
      label: existing ? 'Save' : 'Create group',
      async run() {
        if (!name.value.trim()) stop('Give the group a name.');
        const members = [...picked].map((sid) => known.get(sid)).filter(Boolean);
        // `modified`: the state this dialog shows. The service refuses when somebody else changed the group since.
        const saved = await post('groups', { ...(existing ? { id: existing.id, modified: existing.modified } : {}), name: name.value.trim(), description: about.value.trim(), members, askReason: !!askReason.checked }).catch(async (e) => { if (e.status === 409) await reloadLocal(); throw e; });
        await reloadLocal();
        toast(existing ? `“${saved.name}” saved` : `Created “${saved.name}” with ${plural(members.length, 'user')}`, { kind: 'ok' });
      },
    },
    remove: existing && {
      label: 'Delete group',
      async run() {
        await del(`groups/${existing.id}`);
        await reloadLocal();
        toast(`Deleted user group “${existing.name}”. It is off the work schedules it was on.`, { kind: 'ok' });
      },
    },
  });
}

// ---------- basic user (or the groups of a Windows user)

export async function basicUser({ existing = null }) {
  const basic = !existing || existing.kind !== 'Windows';
  const name = field('User name', { placeholder: 'contractor.meier' });
  const about = field('Description');
  const pass = field(existing ? 'New password' : 'Password', { type: 'password', placeholder: existing ? 'Leave empty to keep' : '' });
  const again = field('Repeat password', { type: 'password' });
  const mine = new Set(existing ? groupsOf(existing.sid).map((g) => g.id) : []);
  const now = new Set(mine);
  // An administrator cannot be added to a group; the ones it is in can still be left.
  const admin = !!existing && isAdminUser(existing.sid);
  const offered = S.admin ? S.data.groups.filter((g) => !admin || mine.has(g.id)) : []; // user groups are changed by administrators only
  const groupChips = h('div', { class: 'chips', 'data-tip': admin ? 'In an administrator role: cannot be added to further user groups' : null }, offered.map((g) => chip(g.name, now.has(g.id), (on) => (on ? now.add(g.id) : now.delete(g.id)))));
  // Whether the user can log in to Milestone. On a work schedule the shifts decide, so it is only shown.
  const couldLogIn = !!existing && !isDisabled(existing.sid);
  const byShifts = !!existing && isControlled(existing.sid) && !admin;
  const canLogIn = existing && basic && Array.isArray(S.data.disabled) ? h('ak-switch', { checked: couldLogIn, disabled: byShifts, 'data-tip': byShifts ? 'On a work schedule: its shifts decide when this user can sign in' : null }, 'Activated (can sign in to Milestone)') : null;
  // Not shown for the own login, of which the service does not take it.
  const mustChange = basic && (!existing || existing.displayName.toLowerCase() !== (S.user || '').toLowerCase()) ? h('ak-switch', { checked: false }, 'New password at the next sign-in') : null;
  let described = '';
  let mustNow = false;
  let made = null; // the user this dialog created: a second press after something later failed does not create it again
  if (existing && basic) {
    try {
      const now = await get(`basicusers/${existing.sid}`);
      described = now.description || '';
      mustNow = !!now.mustChange;
      mustChange?.toggleAttribute('checked', mustNow);
    } catch { /* shown empty */ }
    about.setAttribute('value', described);
  }

  return formDialog({
    title: existing ? `Edit ${existing.displayName}` : 'New basic user',
    body: [existing ? null : name, basic ? [about, pass, again, mustChange] : null, canLogIn, offered.length ? [h('div', { class: 'cap' }, 'User groups'), groupChips] : null],
    primary: {
      label: existing ? 'Save' : 'Create user',
      async run({ label }) {
        if (!made && basic && pass.value !== again.value) stop('The passwords do not match.');
        if (!existing && !made && !name.value.trim()) stop('Give the user a name.');
        if (!existing && !made && !pass.value) stop('A basic user needs a password.');
        let who = existing;
        if (!existing && !made) {
          made = await post('basicusers', { name: name.value.trim(), description: about.value.trim(), password: pass.value, mustChange: mustChange.checked });
          // The user exists from here on: what is typed above is no longer what a further press sends.
          for (const f of [name, about, pass, again, mustChange]) f.disabled = true;
          label('Add to groups');
        }
        if (!existing) who = made;
        else if (basic && (about.value !== described || pass.value || (mustChange && mustChange.checked !== mustNow))) {
          await put(`basicusers/${existing.sid}`, { description: about.value, password: pass.value || null, ...(mustChange && mustChange.checked !== mustNow ? { mustChange: mustChange.checked } : {}) });
        }
        if (canLogIn && !byShifts && canLogIn.checked !== couldLogIn) await put(`basicusers/${existing.sid}/enabled`, { enabled: canLogIn.checked });
        try {
          for (const g of offered) {
            if (now.has(g.id) && !mine.has(g.id)) { await post(`groups/${g.id}/members`, { members: [who] }); mine.add(g.id); }
            if (!now.has(g.id) && mine.has(g.id)) { await post(`groups/${g.id}/members/remove`, { sids: [who.sid] }); mine.delete(g.id); }
          }
        } catch (e) {
          if (made) { await reloadAll(true).catch(() => {}); stop(`The user “${made.displayName}” was created. ${e.message}`); }
          throw e;
        }
        await reloadAll(true);
        go(`users:${who.kind === 'Windows' ? 'windows' : 'basic'}/user:${who.sid}`);
        toast(existing ? `Saved ${who.displayName}` : `Created basic user “${who.displayName}”`, { kind: 'ok' });
      },
    },
    remove: existing && basic && {
      label: 'Delete user',
      async run() {
        await del(`basicusers/${existing.sid}`);
        await reloadAll(true);
        go('users:basic');
        toast(`Deleted basic user “${existing.displayName}”`, { kind: 'ok' });
      },
    },
  });
}

// ---------- Windows accounts

/**
 * Windows accounts to tick: the users and groups Windows lists on the computer of the service and, where it is in a domain,
 * of the domain, and any name typed into the search that has a "\\" or an "@" (a row of its own on top, which stays while it is
 * ticked). A list that was cut is asked again with what is typed. `found()` looks the ticked names up and answers
 * { found, failed }: what Windows knows as { sid, account, displayName, kind }, and the names it does not, which stay ticked.
 */
async function accountPicker() {
  // What the service cannot list (a refusal of Windows) leaves the search for a typed name.
  const first = await get('windows/accounts?where=computer').catch(() => null);
  const places = first?.places || [];
  const long = new Set(); // places whose list was cut
  const asItems = (r, where) => { if (r.more) long.add(where); return r.accounts.map((a) => ({ id: a.account, name: a.name, sub: a.about, icon: a.group ? 'group' : 'windows', off: a.off })); };
  const listed = new Set((first?.accounts || []).map((a) => a.account.toLowerCase()));
  // Without a choice of places (one place, or none because Windows refused) the picker names none: it is the computer.
  const items = async (place, term) => {
    const where = place || 'computer';
    if (where === 'computer' && !term) return first ? asItems(first, where) : [];
    const r = await get(`windows/accounts?where=${encodeURIComponent(where)}&q=${encodeURIComponent(term)}`);
    for (const a of r.accounts) listed.add(a.account.toLowerCase());
    return asItems(r, where);
  };
  const picked = new Set();
  const typed = new Set(); // names typed and ticked, as they were typed
  const asTyped = (name) => ({ id: name, name, sub: 'Typed', icon: 'windows', keep: true });
  const top = (where, term) => {
    for (const id of typed) if (!picked.has(id)) typed.delete(id);
    const name = term.trim();
    const offer = /[\\@]/.test(name) && name.length <= 256 && !listed.has(name.toLowerCase()) && !typed.has(name);
    return [...[...typed].map(asTyped), ...(offer ? [{ ...asTyped(name), sub: 'Look up this name' }] : [])];
  };
  const p = picker({ items, again: (where) => long.has(where || 'computer'), kinds: places.length > 1 ? places : null, picked, top, tickAll: false, sort: false, placeholder: 'Search, or type DOMAIN\\user…', empty: 'No account begins with this. Type it whole, like CONTOSO\\anna.',
    none: 'Type an account, like CONTOSO\\anna.', label: 'Windows accounts', change: () => { for (const id of picked) if (/[\\@]/.test(id) && !listed.has(id.toLowerCase())) typed.add(id); } });
  return {
    el: p.el,
    async found() {
      if (!picked.size) stop('Tick at least one account, or type one like CONTOSO\\anna.');
      const { found, errors } = await post('windows/resolve', [...picked]);
      const failed = errors.map((e) => e.split(':')[0]);
      // What Windows does not know stays ticked, to be corrected; the rest is done with.
      if (failed.length) { for (const id of [...picked]) if (!failed.includes(id)) picked.delete(id); p.repaint(); }
      return { found, failed };
    },
  };
}

/** Windows accounts into a role, as Milestone has them, or into a user group. */
export async function windowsAccounts() {
  const accounts = await accountPicker();
  const places = [...S.data.roles.map((r) => ({ value: `role:${r.id}`, label: `Role: ${r.name}`, name: r.name, add: (found) => post(`roles/${r.id}/members`, { sids: found.map((u) => u.sid) }) })),
    ...S.data.groups.map((g) => ({ value: `group:${g.id}`, label: `User group: ${g.name}`, name: g.name, add: (found) => post(`groups/${g.id}/members`, { members: found }) }))];
  const into = h('ak-select', { label: 'Add to', placeholder: 'Role or user group' }, places.map((p) => h('option', { value: p.value }, p.label)));
  return formDialog({
    title: 'Add Windows accounts',
    wide: true,
    body: [accounts.el, into],
    primary: {
      label: 'Add',
      async run() {
        const target = places.find((p) => p.value === into.value) || stop('Pick the role or user group the accounts go into.');
        const { found, failed } = await accounts.found();
        if (found.length) await target.add(found);
        await reloadAll(true);
        if (failed.length) stop(`Added ${found.length}. Windows does not know: ${failed.join(', ')}`);
        toast(`Added ${plural(found.length, 'Windows account')} to “${target.name}”`, { kind: 'ok' });
      },
    },
  });
}

/** Windows accounts looked up for a list of users to tick: `take(found)` gets them, nothing is written here. */
async function findWindowsDialog(take) {
  const accounts = await accountPicker();
  return formDialog({
    title: 'Add Windows accounts',
    wide: true,
    body: [accounts.el],
    primary: {
      label: 'Choose',
      async run() {
        const { found, failed } = await accounts.found();
        if (found.length) take(found);
        if (failed.length) stop(`Windows does not know: ${failed.join(', ')}`);
      },
    },
  });
}

// ---------- new role

export async function newRole() {
  let lookups = { templates: [] };
  try { lookups = await get('roleeditor/lookups'); } catch { /* the plain choices still work */ }
  const name = field('Name');
  const about = field('Description');
  const starts = [
    { id: 'empty', name: 'Start empty', description: 'No permissions. Set everything yourself in the tabs.' },
    ...lookups.templates.map((t) => ({ ...t, template: true })),
    { id: 'copy', name: 'Copy an existing role', description: 'Same permissions and Smart Client profile as the role you pick.' },
  ];
  const start = h('ak-radio', { value: 'empty', label: 'Start with' }, starts.map((s) => h('option', { value: s.id }, `${s.name}: ${s.description}`)));
  const copyable = S.data.roles.filter((r) => !isAdminRole(r));
  const source = h('ak-select', { label: 'Role to copy', placeholder: 'Role', hidden: true }, copyable.map((r) => h('option', { value: r.id }, r.name)));
  start.addEventListener('change', (e) => { if (e.target === start) source.hidden = start.value !== 'copy'; });

  return formDialog({
    title: 'New role',
    body: [name, about, h('div', { class: 'cap' }, 'Start with'), start, source],
    primary: {
      label: 'Create role',
      async run() {
        if (!name.value.trim()) stop('Give the role a name.');
        const how = starts.find((s) => s.id === start.value);
        if (how.id === 'copy' && !source.value) stop('Pick the role to copy.');
        const made = await post('roleeditor/roles', { name: name.value.trim(), description: about.value.trim(), copyFromRoleId: how.id === 'copy' ? source.value : null, templateId: how.template ? how.id : null });
        await reloadAll(true);
        go(`role:${made.id}`, { tab: how.id === 'empty' ? 'general' : 'overall' });
        toast(how.id === 'copy' ? `Created “${made.name}” as a copy of “${copyable.find((r) => r.id === source.value)?.name}”` : how.template ? `Created “${made.name}” from “${how.name}”. Check it under Overall security.` : `Created role “${made.name}”. Set its permissions in the tabs.`, { kind: 'ok' });
      },
    },
  });
}

// ---------- deleting a user group or a role

/** Deletes a user group after a question; the dialog stays until no list has the group any more. */
export async function deleteGroup(g) {
  if (await confirmDialog('It is taken off the days of the work schedules it is on. The users themselves stay.', { title: `Delete user group “${g.name}”?`, ok: 'Delete group', danger: true,
    run: async () => { await del(`groups/${g.id}`); await reloadLocal(); } })) toast(`Deleted user group “${g.name}”`, { kind: 'ok' });
}

/**
 * Asks, deletes and says so. Milestone makes a view group of the same name with every role and leaves it
 * behind: the service deletes it too when it is empty, and says when it kept it. `open()` tells
 * whether the page of the role is on the screen, which then gives way to the list of roles.
 */
export async function deleteRole(r, open = () => false) {
  let answer = null;
  if (!(await confirmDialog('The role is deleted in Milestone, with its permissions and members. The view group Milestone made for it is deleted too when it is empty.', { title: `Delete role “${r.name}”?`, ok: 'Delete role', danger: true,
    run: async () => { answer = await del(`roleeditor/roles/${r.id}`); await reloadAll(true); if (open()) go('roles'); } }))) return false;
  toast(`Deleted role “${r.name}”${answer?.viewGroup === 'deleted' ? ' and its view group' : ''}`, { kind: 'ok' });
  if (answer?.viewGroup === 'kept') toast(answer.viewGroupNote || `The view group “${r.name}” was kept.`, { kind: 'warn' });
  return true;
}

// ---------- members of a role

export function roleMembers(role) {
  const live = membersOf(role.id);
  const before = new Set(live.map((m) => m.sid.toUpperCase()));
  const picked = new Set(before);
  const count = h('span', { class: 'sec' });
  const paintCount = () => { count.textContent = delta(picked, before); };
  // A Windows account Milestone has in no role yet is typed: it is in the list, ticked, and joins the role with Save.
  const windows = h('button', { class: 'pill tiny', type: 'button', onclick: () => findWindowsDialog((found) => picker.add(found)) }, 'Add Windows accounts…');
  const picker = userPicker({ users: S.data.users, picked, onlyPickedFirst: true, foot: windows, change: paintCount });
  paintCount();
  return formDialog({
    title: `Members of “${role.name}”`,
    wide: true,
    body: [h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Members'), count), picker.el],
    primary: {
      label: 'Save',
      async run() {
        const added = [...picked].filter((sid) => !before.has(sid));
        const removed = [...before].filter((sid) => !picked.has(sid));
        if (!added.length && !removed.length) return;
        // Whatever went through is shown, also when one of them failed: the tree and the next opening of this dialog have what Milestone has.
        try {
          if (added.length) await post(`roles/${role.id}/members`, { sids: added });
          for (const sid of removed) await del(`roles/${role.id}/members/${sid}`);
        } catch (e) {
          await reloadAll().catch(() => {});
          const has = new Set(membersOf(role.id).map((m) => m.sid.toUpperCase()));
          before.clear();
          for (const sid of has) before.add(sid);
          paintCount();
          throw e;
        }
        await reloadAll();
        const said = [added.length ? `${plural(added.length, 'user')} added` : '', removed.length ? `${plural(removed.length, 'user')} removed` : ''].filter(Boolean).join(', ');
        toast(`Members of “${role.name}”: ${said}`, { kind: 'ok' });
      },
    },
  });
}

// ---------- work schedules

export function newWorkSchedule() {
  const name = field('Name', { placeholder: 'Guards December' });
  const start = h('ak-date', { type: 'time', value: '07:00', label: 'Shift from' });
  const end = h('ak-date', { type: 'time', value: '07:00', label: 'to' });
  return formDialog({
    title: 'New work schedule',
    body: [name, h('div', { class: 'sched-row' }, start, h('span', { class: 'sec' }, '→'), end)],
    primary: {
      label: 'Create',
      async run() {
        if (!name.value.trim()) stop('Give the work schedule a name.');
        const { id } = await post('workschedules', { name: name.value.trim(), start: start.value || '07:00', end: end.value || '07:00', enabled: true, days: {} });
        await reloadLocal();
        toast(`Created work schedule “${name.value.trim()}”`, { kind: 'ok' });
        go(`work:${id}`);
      },
    },
  });
}

/** Who is on shift on one day, and its own times if they differ. Resolves to the day, or null when closed. */
export function shiftDay({ ws, date, day }) {
  const groupIds = new Set(day.groupIds);
  const sids = new Set(day.users.map((u) => u.sid.toUpperCase()));
  const known = new Map(S.data.users.map((u) => [u.sid.toUpperCase(), u]));
  for (const u of day.users) if (!known.has(u.sid.toUpperCase())) known.set(u.sid.toUpperCase(), u);
  let own = !!(day.start || day.end);
  const start = h('ak-date', { type: 'time', value: day.start || ws.start, label: 'Shift from' });
  const end = h('ak-date', { type: 'time', value: day.end || ws.end, label: 'to' });
  const times = h('div', { class: 'sched-row', hidden: !own }, start, h('span', { class: 'sec' }, '→'), end);
  const picker = userPicker({ users: [...known.values()], picked: sids, locked: adminsLocked([...known.values()], sids), onlyPickedFirst: true, placeholder: 'Search users…' });
  const d = new Date(`${date}T00:00`);
  let result = null;
  return formDialog({
    title: when(d, 'weekday'),
    wide: true,
    body: [
      S.data.groups.length ? [h('div', { class: 'cap' }, 'User groups'), h('div', { class: 'chips' }, S.data.groups.map((g) => chip(`${g.name} · ${g.members.length}`, groupIds.has(g.id), (on) => (on ? groupIds.add(g.id) : groupIds.delete(g.id)))))] : null,
      h('div', { class: 'cap' }, 'Users'), picker.el,
      h('div', { class: 'chips' }, chip('Other times on this day', own, (on) => { own = on; times.hidden = !on; })), times,
    ],
    primary: {
      label: 'Apply',
      run() {
        result = { groupIds: [...groupIds], users: [...sids].map((sid) => known.get(sid)).filter(Boolean).map((u) => ({ sid: u.sid, displayName: u.displayName, account: u.account, kind: u.kind })), start: own ? start.value || null : null, end: own ? end.value || null : null };
      },
    },
  }).then(() => result);
}
