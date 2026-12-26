// Device groups (as Management Client has them, one tree per kind of device), the steps of
// "Add hardware" and the removing of a hardware. Milestone creates a new hardware and its devices
// switched off; the last steps name them, switch them on and put them into groups.
import { h, fill, ic, matches, plural, pool, toast, labelled, findToggle, choiceChips, icon, arrow, byName, byNameOf, debounce, moreLine } from './util.js';
import { dragged } from './tree.js';
import { get, post, put, del } from './api.js';
import { formDialog, confirmDialog, keepFocus, working, progressDialog, field, menuAt, isMenuKey, rowKeys, said, enabledWord, shareBar, sortable } from './ui.js';
import { stateWord, isStarting } from './live.js';
import { picker, pickDialog } from './picker.js';
import { go } from './nav.js';
import { licenceNote } from './licenses.js';
import { S, CAM_TONE, can, reloadAll, refreshStatus, onReset } from './state.js';
import { EVERY, poll, cameraWall, cameraById, camerasIn, hardwareIn, trouble, hardwareById, lastStatus, rereadTree, treeShows, starting, startingHardware, notStarting, camerasLeftOut } from './status.js';
import { unsavedOn, forgetChanges, changeHardwarePassword, NAME_AT_MOST } from './device.js';
import { manyKey } from './many.js';
import { CHECKS, checkDriver, addWithCheck } from './addcheck.js';

const stop = (sentence) => { throw new Error(sentence); };
/** Milestone's manual advises fewer devices than this in one group. */
export const GROUP_LIMIT = 400;

/** The kinds of devices, in the order of Management Client: what the service calls them, the title, the icon, one of them. */
export const DEVICE_KINDS = [
  { kind: 'cameras', title: 'Cameras', icon: 'cctv', one: 'camera' },
  { kind: 'microphones', title: 'Microphones', icon: 'mic', one: 'microphone' },
  { kind: 'speakers', title: 'Speakers', icon: 'sound', one: 'speaker' },
  { kind: 'metadata', title: 'Metadata', icon: 'tag', one: 'metadata device' },
  { kind: 'inputs', title: 'Inputs', icon: 'input', one: 'input' },
  { kind: 'outputs', title: 'Outputs', icon: 'output', one: 'output' },
];
const kindOf = (kind) => DEVICE_KINDS.find((k) => k.kind === kind) || DEVICE_KINDS[0];
const count = (kind, n) => plural(n, kindOf(kind).one);
const full = (n) => `It has ${n} devices now. Milestone advises fewer than ${GROUP_LIMIT} devices in a group.`;

// ---------- the groups as last read, per kind; read when a kind is first opened and after every change

const cache = new Map(); // kind -> { groups: [...] | null, error, asked, busy }
const listeners = new Set();
// Another user signs in, or the rights changed: nothing of the groups read before is shown.
onReset(() => { for (const c of cache.values()) c.asked++; cache.clear(); });
const slot = (kind) => { if (!cache.has(kind)) cache.set(kind, { groups: null, error: '', asked: 0, busy: 0 }); return cache.get(kind); };
const sorted = (g) => ({ ...g, groups: (g.groups || []).map(sorted).sort(byNameOf), devices: [...(g.devices || [])].sort(byNameOf) });

/** Calls `fn` whenever groups were read again. Answers a function that ends it. */
export function whenGroupsChange(fn) { listeners.add(fn); return () => listeners.delete(fn); }
/** The top groups of a kind, each with `groups` and `devices`, or null while they were never read. */
export const deviceGroups = (kind) => cache.get(kind)?.groups || null;
/** Why the groups of a kind could not be read, or nothing. */
export const groupsError = (kind) => cache.get(kind)?.error || '';

/** Reads the groups of a kind now, also after a failure. The last reading that was started counts. */
export async function loadGroups(kind) {
  const c = slot(kind);
  const mine = ++c.asked;
  c.busy += 1;
  try {
    const r = await get(`devicegroups/${kind}`);
    if (mine === c.asked) { c.groups = (r.groups || []).map(sorted).sort(byNameOf); c.error = ''; }
  } catch (e) {
    if (mine === c.asked) c.error = e.message; // what was read before stays
  }
  c.busy -= 1;
  for (const fn of [...listeners]) fn();
}
/**
 * Reads the groups of a kind unless that was done, is being done or has failed. The tree calls this
 * whenever it is painted, and a reading that ends paints it: after a failure only somebody who asks
 * (F5, opening the page of the kind or a group, a change) has them read again.
 */
export function needGroups(kind) { const c = slot(kind); if (!c.groups && !c.busy && !c.error) loadGroups(kind); }
/** Reads every kind again that was read before: after a hardware came or went, or on "Reload". */
export const reloadGroups = () => { staleHardware(); return Promise.all([...cache.keys()].map(loadGroups)); };

// ---- the devices of a hardware that are no cameras: read when its row of the tree is first opened (one request each)
const HARDWARE_KEPT = 200; // the hardware opened longest ago is forgotten beyond that
const onHardware = new Map(); // hardware id -> { devices: [{ kind, id, name, enabled }] | null, error, refused, stale, asked, busy }; of the user signed in
onReset(() => { for (const c of onHardware.values()) c.asked++; onHardware.clear(); });
/** The microphones, speakers, metadata devices, inputs and outputs of a hardware, in that order and by name, or null while they were never read. */
export const devicesOfHardware = (id) => onHardware.get(id)?.devices || null;
/** Why they could not be read, or nothing; a user who may not read them is told nothing. */
export const devicesOfHardwareError = (id) => { const c = onHardware.get(id); return c && !c.refused ? c.error : ''; };
async function loadHardwareDevices(id) {
  const c = onHardware.get(id);
  const mine = ++c.asked;
  c.busy += 1;
  try {
    const { devices } = await get(`hardware/${encodeURIComponent(id)}/devices`);
    if (mine === c.asked) Object.assign(c, { devices: DEVICE_KINDS.slice(1).flatMap((k) => [...(devices?.[k.kind] || [])].sort(byNameOf).map((d) => ({ kind: k.kind, id: d.id, name: d.name, enabled: d.enabled !== false }))), error: '', refused: false, stale: false });
  } catch (e) {
    if (mine === c.asked) Object.assign(c, { error: e.message, refused: e.status === 403, stale: false }); // what was read before stays
  }
  c.busy -= 1;
  for (const fn of [...listeners]) fn();
}
/** Reads them unless that was done, is being done or has failed; again after a change (`reloadGroups`). The tree calls this for each open hardware whenever it is painted. */
export function needDevicesOfHardware(id) {
  const now = Date.now();
  if (!onHardware.has(id)) {
    // Room is made by one the tree did not ask about for a minute. One that is open is asked about at every painting and
    // stays: dropping it would read it again, and that answer paints the tree, without end. So more than HARDWARE_KEPT
    // are kept only while that many are open.
    if (onHardware.size >= HARDWARE_KEPT) { const old = [...onHardware].find(([, c]) => !c.busy && now - c.needed > 60000); if (old) onHardware.delete(old[0]); }
    onHardware.set(id, { devices: null, error: '', refused: false, stale: true, asked: 0, busy: 0, needed: now });
  }
  const c = onHardware.get(id);
  c.needed = now;
  if (c.stale && !c.busy) loadHardwareDevices(id);
}
function staleHardware() { for (const c of onHardware.values()) c.stale = true; }

/** A group by its id, with the groups above it from the top: { group, above } or null. */
export function findGroup(kind, id) {
  const walk = (list, above) => {
    for (const g of list) {
      if (g.id === id) return { group: g, above };
      const inner = walk(g.groups, [...above, g]);
      if (inner) return inner;
    }
    return null;
  };
  return walk(deviceGroups(kind) || [], []);
}
const groupKey = (kind, g) => `dg:${kind}:${g.id}`;
/** Every group of a kind in one list, each with its way from the top: [{ group, path }]. */
export function groupList(kind) {
  const out = [];
  const walk = (list, path) => { for (const g of list) { out.push({ group: g, path: [...path, g.name].join(' › ') }); walk(g.groups, [...path, g.name]); } };
  walk(deviceGroups(kind) || [], []);
  return out;
}

// ---------- what can be done with a group

/** The longest name of a device group Milestone takes (measured on 2026 R2). */
export const GROUP_NAME_AT_MOST = 200;
/**
 * Milestone lets two groups in one place have the same name. Before one is created or renamed the
 * groups are read again, and for a name that is there already (whatever the case) somebody is
 * asked. `parentId` is the group they are in, nothing for the top; `but` is the group itself when
 * it is renamed. Answers whether to go on.
 */
export async function sameNameOk(kind, parentId, name, but = '', verb = 'Create') {
  await loadGroups(kind);
  const beside = parentId ? findGroup(kind, parentId)?.group.groups || [] : deviceGroups(kind) || [];
  if (!beside.some((g) => g.id !== but && (g.name || '').trim().toLowerCase() === name.toLowerCase())) return true;
  return confirmDialog(`A group with this name already exists here. ${verb} anyway?`, { title: `“${name}” exists already`, ok: `${verb} anyway` });
}

export function newGroup(kind, parent = null) {
  const name = field('Name', { maxlength: GROUP_NAME_AT_MOST });
  const about = field('Description');
  return formDialog({ title: parent ? `New group in “${parent.name}”` : `New ${kindOf(kind).one} group`, body: [name, about], primary: { label: 'Create group', async run() {
    if (!name.value.trim()) stop('Give the group a name.');
    if (!(await sameNameOk(kind, parent?.id, name.value.trim()))) return false;
    await post(`devicegroups/${kind}`, { name: name.value.trim(), description: about.value.trim(), ...(parent ? { parent: parent.id } : {}) });
    await loadGroups(kind);
    toast(`Created “${name.value.trim()}”`, { kind: 'ok' });
  } } });
}

export function renameGroup(kind, g) {
  const name = field('Name', { value: g.name || '', maxlength: GROUP_NAME_AT_MOST });
  const about = field('Description', { value: g.description || '' });
  return formDialog({ title: `Rename “${g.name}”`, body: [name, about], primary: { label: 'Save', async run() {
    if (!name.value.trim()) stop('Give the group a name.');
    const [n, d] = [name.value.trim(), about.value.trim()];
    if (n !== g.name && !(await sameNameOk(kind, findGroup(kind, g.id)?.above.slice(-1)[0]?.id, n, g.id, 'Rename'))) return false;
    await put(`devicegroups/${kind}/${g.id}`, { ...(n !== g.name ? { name: n } : {}), ...(d !== (g.description || '') ? { description: d } : {}) }); // only what changed
    await loadGroups(kind);
    toast(`“${name.value.trim()}” saved`, { kind: 'ok' });
  } } });
}

/** The devices of a group and of every group below it, each once, with the group that holds it. */
export function below(g, seen = new Set(), out = []) {
  for (const d of g.devices || []) if (!seen.has(d.id)) { seen.add(d.id); out.push({ device: d, group: g }); }
  for (const x of g.groups || []) below(x, seen, out);
  return out;
}
/** How many devices a group has, those of the groups below it included. */
export const inAll = (g) => below(g).length;
const insideOf = (kind, g) => [g.groups.length ? plural(g.groups.length, 'group') : null, g.devices.length ? count(kind, g.devices.length) : null].filter(Boolean).join(' and ');

/** Deletes a group after a question. The dialog stays until the tree has lost it, and says why should Milestone refuse. */
export async function deleteGroup(kind, g) {
  const inside = insideOf(kind, g);
  let all = !!inside; // with what is in it
  const deleted = await confirmDialog(`${inside ? `It has ${inside} in it. ` : ''}${g.groups.length ? 'The groups in it are deleted with it. ' : ''}The devices themselves stay in Milestone.`,
    { title: `Delete group “${g.name}”?`, ok: g.groups.length ? 'Delete with the groups in it' : 'Delete group', danger: true, async run() {
      try { await del(`devicegroups/${kind}/${g.id}${all ? '?contents=1' : ''}`); } catch (e) {
        await loadGroups(kind);
        if (e.status === 404) return; // gone already
        // Something was put into it in the meantime: the next press deletes all of it.
        if (e.status === 409 && !all) { all = true; stop('Something was put into this group in the meantime. Press the button again to delete it with what is in it.'); }
        throw e;
      }
      await loadGroups(kind);
    } });
  if (deleted) toast(`Deleted device group “${g.name}”`, { kind: 'ok' });
}

/** Several groups after one question that lists them, one after another. `pairs`: [[kind, group]]. */
export async function deleteGroups(pairs, { done = () => {} } = {}) {
  if (pairs.length === 1) { await deleteGroup(...pairs[0]); return done(); }
  const rows = pairs.map(([kind, g]) => h('div', { class: 'row' }, h('span', { class: 'cut start' }, icon('folder', 'go')),
    h('span', { class: 'grow' }, h('span', { class: 'title' }, g.name), h('span', { class: 'sub' }, [kindOf(kind).title, insideOf(kind, g) ? `has ${insideOf(kind, g)} in it` : 'empty'].join(' · ')))));
  if (!(await confirmDialog('These groups are deleted, with the groups in them. The devices themselves stay in Milestone.', { title: `Delete ${plural(pairs.length, 'group')}?`, ok: `Delete ${plural(pairs.length, 'group')}`, danger: true, wide: true, body: h('div', { class: 'group ask-list' }, rows) }))) return undefined;
  const { failed } = await progressDialog({ title: `Deleting ${plural(pairs.length, 'group')}`, items: pairs, name: ([, g]) => g.name, doing: 'deleting',
    // A group that went with the one above it is gone already: that is what was asked for.
    job: ([kind, g]) => del(`devicegroups/${kind}/${g.id}?contents=1`).catch((e) => { if (e.status !== 404) throw e; }),
    after: () => Promise.all([...new Set(pairs.map(([kind]) => kind))].map(loadGroups)) });
  if (!failed.length) toast(`Deleted ${plural(pairs.length, 'device group')}`, { kind: 'ok' });
  return done();
}

/** Puts devices ({ id, name }) into a group in one go; what the group has then is read before this is over. Answers how many were added. */
async function addMembers(kind, g, devices) {
  const ids = [...new Set(devices.map((d) => d.id))];
  let added = 0;
  try {
    for (let i = 0; i < ids.length; i += 500) added += (await post(`devicegroups/${kind}/${g.id}/members`, { ids: ids.slice(i, i + 500) })).added || 0;
  } finally { await loadGroups(kind); }
  toast(added ? `Added ${added === 1 && ids.length === 1 ? `“${devices[0].name}”` : count(kind, added)} to “${g.name}”${added < ids.length ? ` (${ids.length - added} already in it)` : ''}` : `Already in “${g.name}”`, { kind: 'ok' });
  const now = findGroup(kind, g.id)?.group.devices.length || 0;
  if (added && now >= GROUP_LIMIT) toast(`“${g.name}”: ${full(now)}`, { kind: 'warn' });
  return added;
}
async function removeMembers(kind, g, devices) {
  try { for (const d of devices) await del(`devicegroups/${kind}/${g.id}/members/${d.id}`); } finally { await loadGroups(kind); }
  toast(`Removed ${devices.length === 1 ? `“${devices[0].name}”` : count(kind, devices.length)} from “${g.name}”`, { kind: 'ok' });
}

/** Puts devices into a group, from a drop or a menu. One that is in it already stays; a device can be in several groups. */
export function addToGroup(kind, g, devices) {
  if (!devices.length) return false;
  return working(`Adding ${devices.length === 1 ? `“${devices[0].name}”` : count(kind, devices.length)} to “${g.name}”…`, () => addMembers(kind, g, devices), '', `members:${g.id}`);
}

export function removeFromGroup(kind, g, devices) {
  return working(`Removing ${devices.length === 1 ? `“${devices[0].name}”` : count(kind, devices.length)} from “${g.name}”…`, () => removeMembers(kind, g, devices), '', `members:${g.id}`);
}

/** A list of devices to tick, with a search. Resolves to the ticked ones, or to none when it was closed. */
async function pickDevices({ title, kind, devices, label, note = () => '', run = () => {} }) {
  const said = h('span', { class: 'sec grow' });
  const items = devices.map((d) => {
    const state = kind === 'cameras' ? cameraById(d.id)?.state : null;
    return { id: d.id, name: d.name, sub: [d.enabled === false ? 'disabled' : null, hardwareById(d.hardwareId)?.name].filter(Boolean).join(' · '), icon: kindOf(kind).icon,
      tone: d.enabled === false ? 'off' : CAM_TONE[state] || '', off: d.enabled === false || state === 'disabled', device: d };
  });
  const picked = new Set();
  const r = await pickDialog({ title, items, picked, many: true, primary: label, need: 'Tick at least one.', placeholder: `Search ${kindOf(kind).title.toLowerCase()}…`, label: kindOf(kind).title,
    none: 'There is nothing to choose from.', foot: said, change: () => { said.textContent = note(picked.size); }, run: (chosen) => run(chosen.map((x) => x.device)) });
  return r ? r.map((x) => x.device) : [];
}

/** "Add devices…": the devices of the kind that are not in the group yet. */
export async function addDevices(kind, g) {
  let all;
  try { all = (await get(`devices/${kind}`)).devices; } catch (e) { toast(e.message, { kind: 'bad' }); return; }
  const inIt = new Set(g.devices.map((d) => d.id));
  // The dialog stays until the devices are in the group and the tree shows them.
  await pickDevices({ title: `Add ${kindOf(kind).title.toLowerCase()} to “${g.name}”`, kind, devices: all.filter((d) => !inIt.has(d.id)), label: 'Add to group', run: async (chosen) => { await addMembers(kind, g, chosen); },
    note: (n) => (inIt.size + n >= GROUP_LIMIT ? `The group then has ${inIt.size + n}: Milestone advises fewer than ${GROUP_LIMIT}.` : '') });
}

/** "Remove devices…": several members out of the group at once. The devices themselves stay. */
export async function removeDevices(kind, g) {
  await pickDevices({ title: `Remove ${kindOf(kind).title.toLowerCase()} from “${g.name}”`, kind, devices: g.devices, label: 'Remove from group', run: (chosen) => removeMembers(kind, g, chosen) });
}

/** The entry that opens the settings of several cameras together (many.js), or nothing for fewer than two. */
export function manyEntry(ids) {
  const all = [...new Set(ids)];
  return all.length > 1 && can('cameras') && { label: `Settings of ${plural(all.length, 'camera')}…`, icon: 'tune', run: () => go(manyKey(all)) };
}
/** The cameras a chosen row stands for: itself, those of a hardware, those of a group and of the groups below it. */
const camerasOf = (n) => (n.kind === 'hardware' ? n.hardware.cameraIds || hardwareById(n.hardware.id)?.cameraIds || []
  : kindOfNode(n) !== 'cameras' ? [] : n.kind === 'devgroup' ? below(n.devGroup).map((x) => x.device.id) : n.kind === 'camera' || n.kind === 'device' ? [deviceOf(n).id] : []);

/** What the menu of a group offers, in the tree and on its page. */
export function groupActions(kind, g) {
  const word = kindOf(kind).title.toLowerCase();
  // Device groups are changed by who may edit the management server in Milestone; the permissions of a role by administrators only.
  const edit = can('management');
  return [
    kind === 'cameras' && manyEntry(below(g).map((x) => x.device.id)),
    edit && { label: `Add ${word}…`, icon: 'plus', run: () => addDevices(kind, g) },
    edit && { label: 'New subgroup…', icon: 'folder', run: () => newGroup(kind, g) },
    edit && !g.builtIn && { label: 'Rename…', icon: 'edit', run: () => renameGroup(kind, g) },
    edit && g.devices.length > 0 && { label: `Remove ${word}…`, icon: 'minus', run: () => removeDevices(kind, g) },
    S.admin && { label: 'Permissions of a role…', icon: 'shield', run: () => rolePermissions(kind, g) },
    S.admin && { label: 'Clear a role’s permissions in this group…', icon: 'shield', run: () => clearPermissions(kind, g, false) },
    S.admin && { label: 'Clear a role’s permissions in this group and below…', icon: 'shield', run: () => clearPermissions(kind, g, true) },
    edit && !g.builtIn && { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteGroup(kind, g) },
  ];
}

/** "Permissions of a role…": the role editor at this group, where what the role has on it is set. The role editor names the inputs as Milestone does. */
async function rolePermissions(kind, g) {
  const roles = S.data.roles.filter((r) => r.roleType === 'UserDefined');
  const r = await pickDialog({ title: `Permissions in “${g.name}”`, primary: 'Open role', need: 'Pick a role first.', placeholder: 'Search roles…', empty: 'No role matches.', label: 'Roles', many: false, items: roles.map((x) => ({ id: x.id, name: x.name, icon: 'shield' })) });
  if (r?.length) go(`role:${r[0].id}`, { tab: 'devices', kind: kind === 'inputs' ? 'inputEvents' : kind, group: g.id });
}

/** What a Clear would take away, in the words of the question: `n` devices, `m` groups below. */
export function clearText(role, group, below, n, m) {
  const devices = `${n} ${n === 1 ? 'device' : 'devices'}`;
  const groups = `${m} ${m === 1 ? 'group' : 'groups'}`;
  return below
    ? [`Clear the permissions of role “${role}” on the devices in “${group}” and in all groups below it?`,
      `This removes what the role was given directly on ${devices} in this group and in all groups below it, and the permissions set for the role on ${groups} below it.`,
      `The permissions set on “${group}” itself stay and still apply to all these devices; so does what the devices’ other groups give. Other roles are not changed. This cannot be undone.`]
    : [`Clear the permissions of role “${role}” on the devices in “${group}”?`,
      `This removes what the role was given directly on ${devices} that ${n === 1 ? 'is' : 'are'} directly in this group. Devices in the groups below it are not touched.`,
      `The permissions set on the group itself stay, so the role still has on these devices whatever this group and their other groups give it. Other roles are not changed. This cannot be undone.`];
}

/**
 * Takes away what one role was given directly on the devices of a group (`below`: and of the
 * groups under it, with what is set for the role on those groups). Milestone counts first what
 * it would clear, which changes nothing; the button sends these numbers back. Numbers that
 * changed meanwhile are shown anew and nothing is cleared.
 */
export function clearPermissions(kind, g, below) {
  const roles = S.data.roles.filter((r) => r.roleType === 'UserDefined');
  const pick = h('ak-select', { value: '', label: 'Role' }, h('option', { value: '' }, 'Choose a role…'), roles.map((r) => h('option', { value: r.id }, r.name)));
  const text = h('div', { class: 'clear-text' }, h('p', { class: 'hint' }, below
    ? 'Milestone removes what one role was given directly on the devices in this group and in the groups below it, and what is set for the role on the groups below.'
    : 'Milestone removes what one role was given directly on the devices that are directly in this group.'));
  let button = null;
  let preview = null; // { role, devices, groups } as Milestone last counted
  let asked = 0;
  const show = (role, lead = null) => fill(text, lead && h('ak-banner', { kind: 'warn' }, lead), clearText(role.name, g.name, below, preview.devices, preview.groups).map((line) => h('p', { class: 'ak-ask' }, line)));
  const ask = async () => {
    const role = roles.find((r) => r.id === pick.value);
    const mine = ++asked;
    preview = null;
    button.disabled = true;
    if (!role) return;
    fill(text, h('p', { class: 'hint' }, 'Asking Milestone what there is to clear…'));
    try {
      const now = await post(`devicegroups/${kind}/${g.id}/clear`, { role: role.id, below });
      if (mine !== asked) return;
      if (!now.devices && !now.groups) return fill(text, h('p', { class: 'ak-ask' }, below
        ? `Role “${role.name}” has nothing set directly on the devices in “${g.name}” or in the groups below it, and nothing on the groups below. There is nothing to clear.`
        : `Role “${role.name}” has nothing set directly on the devices in “${g.name}”. There is nothing to clear.`));
      preview = { role, ...now };
      show(role);
      button.disabled = false;
    } catch (e) {
      if (mine === asked) fill(text, h('ak-banner', { kind: 'bad' }, e.message));
    }
  };
  pick.addEventListener('change', (e) => { if (e.target === pick) ask(); });
  return formDialog({ title: below ? `Clear permissions in “${g.name}” and below` : `Clear permissions in “${g.name}”`, wide: true, enter: false, body: [pick, text],
    ready: ({ save }) => { button = save; save.disabled = true; },
    primary: { label: 'Clear permissions', danger: true, async run() {
      const { role, devices, groups } = preview;
      try {
        await post(`devicegroups/${kind}/${g.id}/clear`, { role: role.id, below, devices, groups });
      } catch (e) {
        if (e.status !== 409 || !e.body?.preview) throw e;
        // Milestone counts differently now: nothing was cleared, the new numbers are shown to be confirmed.
        preview = { role, ...e.body.preview };
        if (!preview.devices && !preview.groups) { setTimeout(() => { button.disabled = true; }, 0); fill(text, h('p', { class: 'ak-ask' }, `Meanwhile there is nothing left to clear for role “${role.name}”.`)); return false; }
        show(role, 'The numbers changed since Milestone counted. Nothing was cleared: read them again and confirm.');
        return false;
      }
      toast(`Cleared the permissions of “${role.name}” on ${plural(devices, 'device')}${below ? ` and ${plural(groups, 'group')}` : ''}`, { kind: 'ok' });
    } } });
}

// ---------- pages: the groups of a kind, and one group

// ---------- the groups as one table that folds open: kind, devices, groups below, and how the devices are

const opened = new Set(); // `${kind}:${id}` of the groups folded open, while the page lives in this tab
const kindWord = (k) => cap1(k.one);
const cap1 = (t) => t.replace(/^./, (c) => c.toUpperCase());

/** How the devices of a group are: a bar of their parts and words beside it, never colour alone. Cameras by the state the tree last read; other devices only by their switch. */
export function stateOfDevices(kind, devices) {
  if (!devices.length) return null;
  const t = { on: 0, bad: 0, nolic: 0, off: 0, quiet: 0 };
  for (const d of devices) {
    const s = kind === 'cameras' ? cameraById(d.id)?.state : null;
    if (d.enabled === false || s === 'disabled') t.off++;
    else if (s === 'online') t.on++;
    else if (s === 'offline') t.bad++;
    else if (s === 'unlicensed') t.nolic++;
    else t.quiet++;
  }
  const words = [t.bad ? said('error', `${t.bad} offline`, 'bad') : null, t.nolic ? said('warn', `${t.nolic} not licensed`, 'warn') : null,
    t.off ? said('minuscircle', `${t.off} disabled`, 'off') : null].filter(Boolean);
  if (!words.length && kind === 'cameras' && t.on === devices.length) words.push(said('done', 'All online', 'on'));
  else if (kind === 'cameras' && t.on) words.unshift(said('done', `${t.on} online`, 'on')); // beside what is wrong, how many work
  if (!words.length && kind !== 'cameras') words.push(said('done', 'All enabled', 'off'));
  return h('span', { class: 'dg-state' },
    shareBar([[t.on, 'ok', 'Online'], [t.bad, 'bad', 'Offline'], [t.nolic, 'warn', 'Not licensed'], [t.off, 'off', 'Disabled'], [t.quiet, 'fill', kind === 'cameras' ? 'Not known yet' : 'Enabled']]),
    h('span', { class: 'dg-words' }, words));
}

/**
 * How the cameras of one hardware are, for its row in the Cameras page: words and colour only for what is wrong, so that such a
 * row stands out among the others. A tick where all in use are online (with how many, when several), and nothing about the
 * channels that are disabled: they show when the row is opened.
 */
function stateOfHardware(cams) {
  const t = { on: 0, bad: 0, nolic: 0, quiet: 0 };
  for (const c of cams) {
    if (c.state === 'disabled') continue;
    if (c.state === 'online') t.on++;
    else if (c.state === 'offline') t.bad++;
    else if (c.state === 'unlicensed') t.nolic++;
    else t.quiet++;
  }
  const wrong = [t.bad ? said('error', `${t.bad} offline`, 'bad') : null, t.nolic ? said('warn', `${t.nolic} not licensed`, 'warn') : null].filter(Boolean);
  if (wrong.length) return h('span', { class: 'dg-words' }, wrong);
  if (t.quiet) return null; // not known yet
  if (!t.on) return cams.length ? said('minuscircle', 'No camera in use', 'off') : null;
  return h('span', { class: 'said t-on dv-fine', role: 'img', 'aria-label': t.on > 1 ? `${t.on} online` : 'Online', 'data-tip': t.on > 1 ? null : 'Online' }, icon('done'), t.on > 1 ? `${t.on} online` : null);
}

/**
 * The groups as a table: a row per group, those below it when it is folded open. `tops()` gives [[kind, group]] of the top rows;
 * `kindColumn` adds the kind of device. A press opens the group, its menu is the tree's, devices dragged from the tree are added, Delete asks first.
 */
function groupTable({ tops, kindColumn = false }) {
  const body = h('tbody');
  const rowOf = new WeakMap(); // tr -> { kind, g, key, has }
  const table = h('table', { class: 'dg-table', role: 'treegrid', 'aria-label': 'Device groups' }, h('thead', {}, h('tr', { role: 'row' }, h('th', { role: 'columnheader' }, 'Device group'), kindColumn ? h('th', { role: 'columnheader' }, 'Kind') : null,
    h('th', { role: 'columnheader', class: 'num' }, 'Devices'), h('th', { role: 'columnheader', class: 'num' }, 'Groups'), h('th', { role: 'columnheader', 'data-nosort': '' }, 'State'))), body);
  let term = '';
  const matchesAll = (g) => matches(g.name, term) || g.groups.some(matchesAll);
  const rows = (kind, g, depth) => {
    const key = `${kind}:${g.id}`;
    const has = g.groups.length > 0;
    const open = has && (opened.has(key) || !!term);
    const k = kindOf(kind);
    const tr = h('tr', { role: 'row', tabindex: '0', class: `d${Math.min(depth, 2)}`, 'aria-level': String(depth + 1), 'aria-expanded': has ? String(open) : null },
      h('td', { role: 'gridcell' }, h('span', { class: 'dg-name', style: `--d:${depth}` },
        h('button', { class: `dg-fold${has ? '' : ' none'}${open ? ' open' : ''}`, type: 'button', tabindex: '-1', 'aria-label': open ? `Fold “${g.name}”` : `Unfold “${g.name}”`, prop: { innerHTML: ic('chevron') } }),
        icon(open ? 'folderopen' : 'folder'), h('span', { class: 'title' }, g.name))),
      kindColumn ? h('td', { role: 'gridcell', class: 'sec' }, h('span', { class: 'dg-kind', title: kindWord(k) }, icon(k.icon), h('span', { class: 'w' }, kindWord(k)))) : null,
      h('td', { role: 'gridcell', class: 'num' }, inAll(g)),
      h('td', { role: 'gridcell', class: 'num sec' }, has ? g.groups.length : '–'),
      h('td', { role: 'gridcell', class: 'dg-st-cell' }, stateOfDevices(kind, below(g).map((x) => x.device))));
    rowOf.set(tr, { kind, g, key, has });
    return [tr, ...(open ? g.groups.filter(matchesAll).flatMap((x) => rows(kind, x, depth + 1)) : [])];
  };
  const paint = (t = term) => {
    term = t;
    const focused = body.contains(document.activeElement) ? rowOf.get(document.activeElement)?.key : '';
    const list = tops().filter(([, g]) => matchesAll(g));
    fill(body, list.flatMap(([kind, g]) => rows(kind, g, 0)));
    sortable(table, kindColumn ? 'devgroups.all' : 'devgroups');
    if (focused) [...body.children].find((tr) => rowOf.get(tr)?.key === focused)?.focus();
    return list.length > 0;
  };
  const fold = (r, on = !opened.has(r.key)) => { if (!r.has) return; if (on) opened.add(r.key); else opened.delete(r.key); paint(); };
  const menu = (r, x, y) => menuAt(x, y, groupActions(r.kind, r.g));
  body.addEventListener('click', (e) => {
    const tr = e.target.closest('tr');
    const r = tr && rowOf.get(tr);
    if (!r) return;
    if (e.target.closest('.dg-fold')) { fold(r); return; }
    go(groupKey(r.kind, r.g));
  });
  body.addEventListener('contextmenu', (e) => { const r = rowOf.get(e.target.closest('tr')); if (!r) return; e.preventDefault(); menu(r, e.clientX, e.clientY); });
  body.addEventListener('keydown', (e) => {
    const tr = e.target.closest('tr');
    const r = tr && rowOf.get(tr);
    if (!r || e.target !== tr) return;
    const step = { ArrowDown: tr.nextElementSibling, ArrowUp: tr.previousElementSibling }[e.key];
    if (step !== undefined) { e.preventDefault(); step?.focus(); }
    else if (e.key === 'ArrowRight' && r.has && !opened.has(r.key)) { e.preventDefault(); fold(r, true); }
    else if (e.key === 'ArrowLeft' && opened.has(r.key)) { e.preventDefault(); fold(r, false); }
    else if (e.key === 'Enter') { e.preventDefault(); go(groupKey(r.kind, r.g)); }
    else if (e.key === 'Delete' && can('management') && !r.g.builtIn) { e.preventDefault(); deleteGroup(r.kind, r.g); }
    else if (isMenuKey(e)) { e.preventDefault(); const b = tr.getBoundingClientRect(); menu(r, b.left + 40, b.bottom); }
  });
  // Devices dragged out of the tree go into the group they are dropped on, when it is of their kind.
  const target = (e) => { const r = rowOf.get(e.target.closest('tr')); const d = dragged(); return r && d?.devices && d.devKind === r.kind && can('management') ? r : null; };
  const unmark = () => body.querySelector('tr.drop')?.classList.remove('drop');
  body.addEventListener('dragover', (e) => { unmark(); const r = target(e); if (!r) return; e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; e.target.closest('tr').classList.add('drop'); });
  body.addEventListener('dragleave', (e) => { if (!body.contains(e.relatedTarget)) unmark(); });
  body.addEventListener('drop', (e) => {
    unmark();
    const r = target(e);
    if (!r) return;
    e.preventDefault();
    const { devices, several } = dragged();
    if (several) bulkAddToGroup(r.kind, devices, r.g); else addToGroup(r.kind, r.g, devices);
  });
  return { el: h('div', { class: 'dg-wrap' }, table), paint };
}

// ---------- the cameras as one table that folds open: recording server › hardware › camera

const devOpen = new Set(); // hardware folded open and recording servers folded shut (`-<key>`), while the page lives in this tab
const where = (uri) => (uri || '').replace(/^https?:\/\//i, '').replace(/\/$/, '');

/**
 * The cameras of every recording server as a table under their hardware, with the state of each and bars for what is above it.
 * Out of what the tree last read (no request of its own). A press opens the row, Ctrl and Shift choose cameras or hardware,
 * the menu is the tree's (for several rows what is valid for all), Delete removes chosen hardware after a question.
 */
function cameraTable() {
  const body = h('tbody');
  const rowOf = new Map(); // key -> { key, kind, node, open, has, go }
  const picked = new Set(); // keys of chosen camera and hardware rows
  let anchor = '';
  let term = '';
  const ROWS = 300; // rows a search draws, as the picker's lists
  let more = 0; // rows of the search beyond them
  const isOpen = (key, top) => !!term || (top ? !devOpen.has(`-${key}`) : devOpen.has(key));
  const table = h('table', { class: 'dg-table dv-table', role: 'treegrid', 'aria-label': 'Cameras', 'aria-multiselectable': 'true' }, h('thead', {}, h('tr', { role: 'row' }, h('th', { role: 'columnheader' }, 'Recording server › hardware › camera'), h('th', { role: 'columnheader' }, 'Address'), h('th', { role: 'columnheader', 'data-nosort': '' }, 'State'))), body);
  const name = (depth, key, has, open, iconName, title, sub, tone = '') => h('span', { class: 'dg-name', style: `--d:${depth}` },
    h('button', { class: `dg-fold${has ? '' : ' none'}${open ? ' open' : ''}`, type: 'button', tabindex: '-1', 'aria-label': open ? `Fold “${title}”` : `Unfold “${title}”`, prop: { innerHTML: ic('chevron') } }),
    h('span', { class: `i${tone ? ` t-${tone}` : ''}`, prop: { innerHTML: ic(iconName) } }), h('span', { class: 'title' }, title), sub ? h('span', { class: 'dv-sub' }, sub) : null);
  const row = (r, cls, ...cells) => {
    rowOf.set(r.key, r);
    return h('tr', { role: 'row', tabindex: '0', class: `${cls}${picked.has(r.key) ? ' picked' : ''}`, dataset: { key: r.key }, 'aria-level': String(Number(cls[1]) + 1), 'aria-expanded': r.has ? String(r.open) : null, 'aria-selected': r.kind === 'recorder' ? null : String(picked.has(r.key)) }, cells);
  };
  const rowsOf = (rec) => {
    const rKey = `status/recorder:${rec.id}`;
    const cams = new Map(camerasIn(rec.id).map((c) => [c.id, c]));
    const hws = [...hardwareIn(rec.id)].sort((a, b) => byNameOf(a, b) || byName(a.address, b.address))
      .map((x) => ({ x, own: x.cameraIds.map((id) => cams.get(id)).filter(Boolean).sort(byNameOf) }))
      .filter(({ x, own }) => !term || matches(`${x.name} ${x.address || ''} ${x.model || ''}`, term) || own.some((c) => matches(c.name, term)));
    if (term && !hws.length && !matches(rec.name, term)) return [];
    const open = isOpen(rKey, true);
    const all = hws.flatMap(({ own }) => own);
    const off = trouble(rec);
    return [row({ key: rKey, kind: 'recorder', node: rec, has: hws.length > 0, open, go: rKey }, 'd0',
      h('td', { role: 'gridcell', dataset: { value: rec.name } }, name(0, rKey, hws.length > 0, open, 'server', rec.name, off || '', off ? 'bad' : '')),
      h('td', { role: 'gridcell', class: 'sec dv-addr' }, where(rec.uri)),
      h('td', { role: 'gridcell', class: 'dg-st-cell' }, rec.enabled === false ? said('minuscircle', 'Disabled', 'off') : stateOfDevices('cameras', all.map((c) => ({ id: c.id, enabled: c.state !== 'disabled' }))))),
    ...(open ? hws.flatMap(({ x, own }) => {
      const hKey = `${rKey}/hw:${x.id}`;
      const hOpen = own.length > 0 && isOpen(hKey);
      const shown = term && !matches(`${x.name} ${x.address || ''} ${x.model || ''}`, term) ? own.filter((c) => matches(c.name, term)) : own;
      return [row({ key: hKey, kind: 'hardware', node: x, has: own.length > 0, open: hOpen, go: hKey }, `d1${x.enabled ? '' : ' is-off'}`,
        h('td', { role: 'gridcell', dataset: { value: x.name } }, name(1, hKey, own.length > 0, hOpen, 'chip', x.name, x.model)),
        h('td', { role: 'gridcell', class: 'sec dv-addr mono' }, where(x.address)),
        h('td', { role: 'gridcell', class: 'dg-st-cell' }, !x.enabled ? said('minuscircle', 'Hardware disabled', 'off') : stateOfHardware(own))),
      ...(hOpen ? shown.map((c) => {
        const cKey = `${hKey}/cam:${c.id}`;
        return row({ key: cKey, kind: 'camera', node: c, has: false, open: false, go: cKey }, `d2${c.state === 'disabled' ? ' is-off' : ''}`,
          h('td', { role: 'gridcell', dataset: { value: c.name } }, name(2, cKey, false, false, 'cctv', c.name)),
          h('td', { role: 'gridcell', class: 'sec dv-why' }, c.state === 'online' ? '' : c.reason || ''),
          h('td', { role: 'gridcell', class: 'dg-st-cell' }, stateWord(c)));
      }) : [])];
    }) : [])];
  };
  const paint = (t = term) => {
    term = t;
    const focused = body.contains(document.activeElement) ? document.activeElement.dataset.key : '';
    rowOf.clear();
    const found = (lastStatus()?.recorders || []).flatMap(rowsOf);
    // A search draws its first rows and says how many it leaves out; what is not drawn is not chosen either.
    const rows = term ? found.slice(0, ROWS) : found;
    more = found.length - rows.length;
    for (const tr of found.slice(rows.length)) rowOf.delete(tr.dataset.key);
    for (const k of [...picked]) if (!rowOf.has(k)) picked.delete(k);
    fill(body, rows);
    sortable(table, 'cameras');
    if (focused) body.querySelector(`tr[data-key="${CSS.escape(focused)}"]`)?.focus();
    return rows.length > 0;
  };
  const fold = (r, on = !r.open) => {
    if (!r.has) return;
    const k = r.kind === 'recorder' ? `-${r.key}` : r.key;
    if (on === (r.kind !== 'recorder')) devOpen.add(k); else devOpen.delete(k);
    paint();
  };
  const mark = () => { for (const tr of body.children) { const on = picked.has(tr.dataset.key); tr.classList.toggle('picked', on); if (tr.hasAttribute('aria-selected')) tr.setAttribute('aria-selected', String(on)); } };
  const nodeOf = (r) => (r.kind === 'hardware' ? { kind: 'hardware', hardware: r.node } : { kind: 'camera', camera: r.node, device: { id: r.node.id, name: r.node.name }, devKind: 'cameras' });
  const chosen = (r) => (picked.has(r.key) && picked.size > 1 ? [...picked].map((k) => rowOf.get(k)).filter(Boolean) : [r]);
  const done = () => { picked.clear(); mark(); };
  let menuAsked = 0;
  const menu = async (r, x, y) => {
    const mine = ++menuAsked;
    const list = chosen(r);
    const items = list.length > 1 ? bulkActions(list.map(nodeOf), { done })
      : r.kind === 'recorder' ? recorderActions(r.node) : r.kind === 'hardware' ? await hardwareActions(r.node) : cameraActions(r.node, r.key);
    if (mine === menuAsked) menuAt(x, y, items, list.length > 1 ? `${list.length} selected` : r.node.name);
  };
  // Ctrl adds or takes away one row, Shift takes the rows from the last one chosen; recording servers are opened, never chosen.
  const choose = (r, e) => {
    if (r.kind === 'recorder' || !(e.ctrlKey || e.metaKey || e.shiftKey)) return false;
    if (e.shiftKey && rowOf.has(anchor)) {
      const keys = [...body.children].map((tr) => tr.dataset.key);
      const [a, b] = [keys.indexOf(anchor), keys.indexOf(r.key)].sort((m, n) => m - n);
      for (const k of keys.slice(a, b + 1)) if (rowOf.get(k)?.kind !== 'recorder') picked.add(k);
    } else { if (!picked.size && rowOf.has(anchor) && rowOf.get(anchor).kind !== 'recorder') picked.add(anchor); if (picked.has(r.key)) picked.delete(r.key); else picked.add(r.key); anchor = r.key; }
    mark();
    return true;
  };
  body.addEventListener('click', (e) => {
    const tr = e.target.closest('tr');
    const r = tr && rowOf.get(tr.dataset.key);
    if (!r) return;
    if (e.target.closest('.dg-fold')) { fold(r); return; }
    if (choose(r, e)) return;
    anchor = r.key;
    if (picked.size) done();
    go(r.go);
  });
  body.addEventListener('contextmenu', (e) => {
    const tr = e.target.closest('tr');
    const r = tr && rowOf.get(tr.dataset.key);
    if (!r) return;
    e.preventDefault();
    if (!picked.has(r.key) && picked.size) done(); // the menu is about what was pressed
    menu(r, e.clientX, e.clientY);
  });
  body.addEventListener('keydown', (e) => {
    const tr = e.target.closest('tr');
    const r = tr && rowOf.get(tr.dataset.key);
    if (!r || e.target !== tr) return;
    const step = { ArrowDown: tr.nextElementSibling, ArrowUp: tr.previousElementSibling, Home: body.firstElementChild, End: body.lastElementChild }[e.key];
    if (step !== undefined) { e.preventDefault(); step?.focus(); if (e.shiftKey && step && r.kind !== 'recorder') choose(rowOf.get(step.dataset.key), { shiftKey: true }); }
    else if (e.key === 'ArrowRight' && r.has && !r.open) { e.preventDefault(); fold(r, true); }
    else if (e.key === 'ArrowLeft' && r.has && r.open) { e.preventDefault(); fold(r, false); }
    else if (e.key === 'Enter') { e.preventDefault(); go(r.go); }
    else if (e.key === ' ' && r.kind !== 'recorder') { e.preventDefault(); choose(r, { ctrlKey: true }); }
    else if (e.key === 'Escape' && picked.size) { e.preventDefault(); done(); }
    else if (e.key === 'Delete' && r.kind !== 'recorder') { e.preventDefault(); bulkDelete(chosen(r).map(nodeOf), { done }); }
    else if (isMenuKey(e)) { e.preventDefault(); const b = tr.getBoundingClientRect(); menu(r, b.left + 40, b.bottom); }
  });
  return { el: h('div', { class: 'dg-wrap' }, table), paint, more: () => more };
}

/** The groups of one kind of device, or of all kinds (`all`, with chips by kind). The cameras' page is all cameras: their groups are in the tree. */
export function deviceKindPage(main, { chrome, param }) {
  const all = param === 'all';
  const k = kindOf(param);
  if (!all && k.kind === 'cameras') {
    // All cameras under their recording server and hardware, out of what the tree last read; their live pictures are on the page of their recording server. The groups are in the tree.
    chrome({ title: 'Cameras', icon: k.icon, actions: can('management') ? [h('button', { class: 'pill primary', type: 'button', onclick: () => newGroup(k.kind) }, 'New group')] : [] });
    const cams = cameraTable();
    let find = '';
    const field = h('ak-field', { type: 'search', placeholder: 'Search cameras, hardware, addresses…', oninput: (e) => { find = e.currentTarget.value; if (find) searched(); else { searched.cancel(); seen = ''; show(); } } });
    const bar = h('div', { class: 'bar' }, h('span', { class: 'bar-gap' }), findToggle(field, 'Search cameras'));
    const box = h('div', {});
    let seen = '';
    const show = () => {
      const s = lastStatus();
      const recs = s?.recorders || [];
      const failed = Object.values(s?.sources || {}).find((v) => v && v.ok === false);
      // Painted again only when something it shows changed: the rows under the pointer and the focus stay. Of the status (a new
      // object with every answer) that is what is written here; the lists of the tree are new ones when the tree read something new.
      const starts = recs.flatMap((r) => camerasIn(r.id).filter((c) => isStarting(c.id)).map((c) => c.id));
      const now = [JSON.stringify([!!s, recs.map((r) => [r.id, r.name, r.uri, r.enabled, trouble(r)]), failed ? failed.error || '' : null, camerasLeftOut(), starts]), ...recs.flatMap((r) => [camerasIn(r.id), hardwareIn(r.id)])];
      if (seen && seen.length === now.length && seen.every((x, i) => x === now[i])) return;
      seen = now;
      const some = cams.paint(find);
      fill(box, failed ? h('ak-banner', { kind: 'bad' }, failed.error || 'The list of cameras could not be read from Milestone.') : null,
        !s ? h('ak-empty', { kind: 'loading', heading: 'Reading the cameras' })
          : recs.length ? [bar, some ? cams.el : h('ak-empty', { heading: find ? 'Nothing matches' : 'Milestone lists no cameras' }), moreLine(cams.more()), camerasLeftOut() ? h('p', { class: 'pk-note' }, camerasLeftOut()) : null] : h('ak-empty', { heading: 'Milestone lists no cameras' }));
    };
    const searched = debounce(() => { seen = ''; show(); }, 200); // what is typed is searched once the typing rests
    fill(main, box);
    show();
    rereadTree().then(() => { seen = ''; if (main.isConnected) show(); });
    loadGroups(k.kind);
    const loop = poll(main, async () => { show(); return 2000; });
    return { update: () => true, stop: () => { searched.cancel(); loop.stop(); } };
  }
  const kinds = all ? DEVICE_KINDS : [k];
  let only = all ? 'all' : k.kind;
  let term = '';
  const search = h('ak-field', { type: 'search', placeholder: 'Search device groups…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  chrome({ title: all ? 'Device groups' : `${k.title} · device groups`, icon: all ? 'folder' : k.icon,
    actions: can('management') && !all ? [h('button', { class: 'pill primary', type: 'button', onclick: () => newGroup(k.kind) }, 'New group')] : [] });
  const chipsBox = h('span', {});
  const bar = h('div', { class: 'bar' }, chipsBox, h('span', { class: 'bar-gap' }), findToggle(search, 'Search device groups'));
  const table = groupTable({ tops: () => kinds.filter((x) => only === 'all' || x.kind === only).flatMap((x) => (deviceGroups(x.kind) || []).map((g) => [x.kind, g])), kindColumn: all });
  const box = h('div', {});
  let chipsOf = '';
  const paint = () => {
    const errors = kinds.map((x) => groupsError(x.kind)).filter(Boolean);
    const read = kinds.filter((x) => deviceGroups(x.kind));
    const any = read.some((x) => deviceGroups(x.kind).length);
    // Chips only for kinds that have groups, and only on the page of all kinds.
    const offered = kinds.filter((x) => deviceGroups(x.kind)?.length);
    if (all && offered.map((x) => x.kind).join() !== chipsOf) {
      chipsOf = offered.map((x) => x.kind).join();
      if (only !== 'all' && !offered.some((x) => x.kind === only)) only = 'all';
      fill(chipsBox, offered.length > 1 ? choiceChips([['all', 'All'], ...offered.map((x) => [x.kind, x.title, x.icon])], only, (to) => { only = to; paint(); }, 'Kinds') : null);
    }
    const some = any && table.paint(term);
    fill(box, errors.length ? h('ak-banner', { kind: 'bad' }, errors[0]) : null,
      !read.length ? (errors.length ? null : h('ak-empty', { kind: 'loading', heading: 'Reading the groups' }))
        : any ? [bar, some ? table.el : h('ak-empty', { heading: 'Nothing matches' })] : h('ak-empty', { heading: 'No groups yet' }));
  };
  const off = whenGroupsChange(() => (main.isConnected ? paint() : off()));
  fill(main, box);
  paint();
  for (const x of kinds) loadGroups(x.kind); // a fresh look whenever the page is opened
  // The cameras' states come from the tree's readings: the bars follow them.
  const timer = setInterval(() => { if (main.isConnected && kinds.some((x) => x.kind === 'cameras')) paint(); }, 15000);
  return { update: () => true, stop: () => { clearInterval(timer); off(); } };
}

export function deviceGroupPage(main, { chrome, param }) {
  const at = param.indexOf(':');
  const [kind, id] = [param.slice(0, at), param.slice(at + 1)];
  const k = kindOf(kind);
  const head = h('div', { class: 'status-box' });
  const body = h('div', { class: 'devgroup-body' });
  let seen = false;
  let titled = '';

  // The cameras of the group out of what the tree last read, and those on the page asked again for their state now.
  const wall = kind !== 'cameras' ? null : cameraWall(main, async ({ state, q, page, take }) => {
    // Of this group and of the groups below it: a group with one camera in a subgroup is not empty.
    const top = findGroup(kind, id)?.group;
    const members = top ? below(top).map((x) => x.device) : [];
    const rows = members.map((d) => cameraById(d.id) || { id: d.id, name: d.name, state: d.enabled ? 'unknown' : 'disabled', reason: '' })
      .filter((r) => (state === 'online' ? r.state === 'online' : state === 'problem' ? r.state !== 'online' && r.state !== 'disabled' : true) && matches(`${r.name} ${r.hardwareName || ''} ${r.address || ''}`, q));
    const shown = rows.slice(page * take, (page + 1) * take);
    await pool(shown.map((_, i) => i), 6, async (i) => { try { shown[i] = await get(`status/devices/${encodeURIComponent(shown[i].id)}`); } catch { /* as the tree had it */ } });
    return { rows: shown, total: rows.length, page, take };
  }, 'No cameras in this group', {
    // Several chosen cameras: what the tree offers for them, and Delete takes them out of this group.
    // "Remove from the group" means the group that holds the camera, which may be one below this one.
    menu: (rows, how) => { const held = holders(rows); return cameraBulkActions(rows, { ...how, group: held.length && held.every((g) => g === held[0]) ? held[0] : null }); },
    del: (rows, how) => { const held = holders(rows); if (held.length === rows.length) bulkDelete(rows.map((r, i) => ({ kind: 'camera', camera: r, device: { id: r.id, name: r.name }, devKind: kind, inDevGroup: held[i] })), how); },
  });

  // The groups below this one, as the table of the groups of a kind has them.
  const subs = groupTable({ tops: () => (findGroup(kind, id)?.group.groups || []).map((x) => [kind, x]) });
  const subTable = () => { subs.paint(); return subs.el; };
  const holders = (rows) => { const top = findGroup(kind, id)?.group; const all = top ? below(top) : []; return rows.map((r) => all.find((x) => x.device.id === r.id)?.group).filter(Boolean); };

  function paint() {
    const found = findGroup(kind, id);
    if (!found) {
      // Deleted while its page was open: the list of the kind takes its place.
      if (seen) { go(`dev:${kind}`); return; }
      chrome({ title: 'Device group', icon: 'folder' });
      fill(head, groupsError(kind) ? h('ak-banner', { kind: 'bad' }, groupsError(kind)) : deviceGroups(kind) ? h('ak-empty', { heading: 'This group is not there any more' }) : h('ak-empty', { kind: 'loading', heading: 'Reading the group' }));
      return;
    }
    seen = true;
    const g = found.group;
    const sign = JSON.stringify([g.name, g.builtIn, g.devices.length > 0]);
    if (sign !== titled) {
      titled = sign;
      const more = h('button', { class: 'pill', type: 'button', 'aria-haspopup': 'menu', onclick: () => { const r = more.getBoundingClientRect(); const now = findGroup(kind, id)?.group; if (now) menuAt(r.left, r.bottom + 4, groupActions(kind, now).slice(2)); } }, 'More');
      chrome({ title: g.name, icon: 'folder', actions: [
        h('button', { class: 'pill primary', type: 'button', onclick: () => { const now = findGroup(kind, id)?.group; if (now) addDevices(kind, now); } }, `Add ${k.title.toLowerCase()}`),
        h('button', { class: 'pill', type: 'button', onclick: () => { const now = findGroup(kind, id)?.group; if (now) newGroup(kind, now); } }, 'New subgroup'), more] });
    }
    fill(head,
      groupsError(kind) ? h('ak-banner', { kind: 'bad' }, groupsError(kind)) : null,
      g.devices.length >= GROUP_LIMIT ? h('ak-banner', { kind: 'warn' }, full(g.devices.length)) : null,
      // Where the group is, when it is inside another, and what it is described as.
      !found.above.length && !g.description ? null : h('p', { class: 'sec devgroup-way' }, [`${k.title} › `, found.above.map((a) => [h('button', { class: 'cap link', type: 'button', onclick: () => go(groupKey(kind, a)) }, a.name), ' › ']), g.name, g.description ? ` · ${g.description}` : '']),
      g.groups.length ? [h('div', { class: 'cap' }, 'Groups'), subTable()] : null);
    if (wall) { wall.load(); return; }
    fill(body, g.devices.length ? [h('div', { class: 'cap' }, k.title), h('div', { class: 'group' }, g.devices.map((d) => h('div', { class: 'row', tabindex: '0', 'data-id': d.id },
      h('span', { class: 'cut start' }, icon(k.icon, 'go')),
      h('span', { class: 'grow' }, h('span', { class: 'title' }, d.name)),
      enabledWord(d.enabled),
      h('button', { class: 'pill tiny', type: 'button', 'data-confirm': 'Press again', onclick: () => removeFromGroup(kind, g, [d]) }, 'Remove'))))]
      : h('ak-empty', { heading: `No ${k.title.toLowerCase()} in this group` }));
  }

  // A row of another kind than cameras is opened, and has the menu and the Delete key of its row in the tree.
  const deviceAt = (row) => findGroup(kind, id)?.group.devices.find((d) => d.id === row.dataset.id);
  const keyAt = (d) => `dg:${kind}:${id}/dev:${kind}:${d.id}`;
  const inGroup = (d) => ({ kind: 'device', device: d, devKind: kind, inDevGroup: findGroup(kind, id).group });
  const openRow = (row) => { const d = deviceAt(row); if (d) go(keyAt(d)); };
  if (!wall) {
    body.addEventListener('click', (e) => { const row = e.target.closest('.row[data-id]'); if (row && !e.target.closest('button')) openRow(row); });
    rowKeys(body, '.row[data-id]', { open: openRow, del: (row) => { const d = deviceAt(row); if (d) bulkDelete([inGroup(d)]); },
      menu: (row, x, y) => { const d = deviceAt(row); if (d) menuAt(x, y, [...deviceActions(kind, d), can('management') && { label: `Remove from “${inGroup(d).inDevGroup.name}”`, icon: 'minus', run: () => removeFromGroup(kind, inGroup(d).inDevGroup, [d]) }], d.name); } });
  }

  const off = whenGroupsChange(() => (main.isConnected ? paint() : off()));
  fill(main, head, wall ? [wall.bar, wall.failed, wall.body] : body);
  paint();
  loadGroups(kind);
  const loop = wall ? poll(main, async () => { await wall.load(); return EVERY; }) : null;
  return { update: () => true, stop: () => { off(); loop?.stop(); wall?.stop(); } };
}

// ---------- after a hardware came or went

/** The tree key of the page that is open. */
const openKey = () => document.querySelector('.tn.cur')?.dataset.key || '';

/** Reads the tree until it shows what was changed (`shows()`), and the device groups that were opened. */
export async function hardwareChanged(shows = () => true) {
  await treeShows(shows);
  await reloadGroups();
}

// ---------- remove hardware

/** What a hardware is and what goes with it: { id, name, address, recorderId, parts: [[kind, its devices]] }. */
async function hardwareFacts(id) {
  const [cfg, { devices }] = await Promise.all([get(`hardware/${encodeURIComponent(id)}`), get(`hardware/${encodeURIComponent(id)}/devices`)]);
  return { id, name: cfg.hardware?.name || '', address: cfg.hardware?.address || '', recorderId: cfg.recorder?.id || hardwareById(id)?.recorderId || '',
    parts: DEVICE_KINDS.map((k) => [k, devices?.[k.kind] || []]).filter(([, list]) => list.length) };
}

/**
 * Removes one hardware or several after one question that names each with its devices and says
 * that the recordings are lost for good. The button of the question does it: the dialog stays
 * until the tree has lost the hardware, and stays open with the reason should Milestone refuse.
 * Several are removed one after another, with a dialog that says how far it is.
 */
export async function removeHardware(ids, { done = () => {} } = {}) {
  ids = [...new Set([].concat(ids))];
  // Four at a time, in the order asked for. The first that cannot be read ends it, and so does who signs out meanwhile.
  const [all, who] = [new Array(ids.length), S.user];
  let unread = null;
  await pool(ids.map((_, i) => i), 4, async (i) => { try { all[i] = await hardwareFacts(ids[i]); } catch (e) { unread ||= e; } }, () => {}, () => !!unread || S.user !== who);
  if (S.user !== who) return;
  if (unread) { toast(unread.message, { kind: 'bad' }); return; }
  const one = all.length === 1 ? all[0] : null;
  const rows = all.map((x) => h('div', { class: 'row' }, h('span', { class: 'cut start' }, icon('chip', 'go')),
    h('span', { class: 'grow' }, h('span', { class: 'title' }, x.name), h('span', { class: 'sub' }, [x.address, x.parts.length ? x.parts.map(([k, list]) => plural(list.length, k.one)).join(', ') : 'no devices'].filter(Boolean).join(' · ')))));
  const devices = all.reduce((sum, x) => sum + x.parts.reduce((n, [, list]) => n + list.length, 0), 0);
  const body = [h('div', { class: 'group ask-list' }, rows),
    h('ak-banner', { kind: 'bad' }, `${devices ? `The recordings of ${devices === 1 ? 'its device' : `${one ? 'its' : 'their'} ${devices} devices`} are lost: they can no longer be reached. The devices are taken out of their groups, views and rules. ` : ''}This cannot be undone.`)];
  // Whoever looks at a page of something that goes is taken to its recording server.
  const leave = (x) => { forgetChanges(x.id); if (openKey().includes(`hw:${x.id}`)) go(x.recorderId ? `status/recorder:${x.recorderId}` : 'overview'); };
  const gone = () => hardwareChanged(() => all.every((x) => !hardwareById(x.id)));
  if (one) {
    const removed = await confirmDialog(`${one.name} is removed from Milestone, with all its devices.`, { title: `Remove “${one.name}”?`, ok: 'Remove', danger: true, wide: true, body, async run({ say }) {
      say('Milestone removes the hardware…');
      await del(`hardware/${encodeURIComponent(one.id)}`, { name: one.name });
      notStarting(one.parts.flatMap(([, list]) => list.map((d) => d.id)));
      leave(one);
      say('Reading the tree…');
      await gone();
    } });
    if (removed) toast(`Removed “${one.name}” from Milestone`, { kind: 'ok' });
    return removed ? done() : undefined;
  }
  if (!(await confirmDialog(`${all.length} hardware are removed from Milestone, with all their devices.`, { title: `Remove ${all.length} hardware?`, ok: `Remove ${all.length} hardware`, danger: true, wide: true, body }))) return undefined;
  const { failed } = await progressDialog({ title: `Removing ${all.length} hardware`, items: all, name: (x) => x.name, doing: 'removing',
    job: async (x) => { await del(`hardware/${encodeURIComponent(x.id)}`, { name: x.name }); leave(x); },
    after: ({ done: removed }) => hardwareChanged(() => removed.every((x) => !hardwareById(x.id))) });
  if (!failed.length) toast(`Removed ${all.length} hardware from Milestone`, { kind: 'ok' });
  return done();
}

// ---------- the menus of a hardware, a camera and a recording server, as Management Client has them

/** F5: reads everything again from Milestone now: users, roles and what this user sees, recording servers, hardware, cameras and the device groups that were opened. */
export async function refreshTree() {
  await working('Reading from Milestone…', async () => {
    try { await post('status/refresh'); } catch { /* the reading below says what there is */ }
    await Promise.all([reloadAll(true), refreshStatus(), rereadTree(), reloadGroups()]);
  }, 'Read again from Milestone', 'refresh');
}

/**
 * After the name or the state of something changed: the tree follows until it shows it (`shows()`), and its page if that is
 * the one open and has nothing unsaved. Of another device than a camera (`devKind`) only the device groups are read: the
 * recording servers' tree knows only cameras, and its page follows the groups by itself.
 */
async function itemChanged(id, shows = () => true, devKind = '') {
  if (devKind) return loadGroups(devKind);
  await treeShows(shows);
  reloadGroups();
  const key = openKey();
  if (key.endsWith(`:${id}`) && !document.querySelector('.cam-save:not([hidden])')) go(key);
  return undefined;
}

/** After a card of the assistant changed devices: the status, the tree and the groups are read again, and the page of one of them that is open and has nothing unsaved. */
export async function devicesChanged(ids) {
  try { await post('status/refresh'); } catch { /* the reading below says what there is */ }
  await Promise.all([rereadTree(), reloadGroups()]);
  // While the Viewing mode shows, no page is opened: that would leave live view. Coming back draws the page anew.
  if (location.hash.startsWith('#viewing')) return;
  const key = openKey();
  if (ids.some((id) => key.endsWith(`:${id}`)) && !document.querySelector('.cam-save:not([hidden])')) go(key);
}

/** A device as the groups of its kind had it when they were last read, or nothing: one that is in no group is not known here. */
export const deviceInGroups = (kind, id) => groupList(kind).flatMap((x) => x.group.devices).find((d) => d.id === id) || null;

/** The name of a hardware or a device as the tree has it now: what a menu was opened on may be an older reading. */
const nameNow = (item) => (item.devKind ? deviceInGroups(item.devKind, item.id) : cameraById(item.id) || hardwareById(item.id))?.name || item.name || '';
const inTree = (id) => cameraById(id) || hardwareById(id);

/** A small dialog for a new name. `path` is "hardware/<id>", "cameras/<id>" or "devices/<kind>/<id>" (then `item` has its `devKind`). It stays until the tree shows the name. */
export function renameItem(path, item, what) {
  const name = field('Name', { value: nameNow(item), maxlength: NAME_AT_MOST });
  return formDialog({ title: `Rename ${what}`, wide: true, body: [name], primary: { label: 'Rename', async run() {
    const now = name.value.trim();
    if (!now) stop(`Give the ${what} a name.`);
    if (now.length > NAME_AT_MOST) stop(`A name can have at most ${NAME_AT_MOST} characters.`);
    // Sent also when it is the name the tree shows: the tree may be a few seconds behind Milestone.
    await put(path, { name: now });
    await itemChanged(item.id, () => !inTree(item.id) || inTree(item.id).name === now, item.devKind);
    toast(`Renamed to “${now}”`, { kind: 'ok' });
  } } });
}

/**
 * Switches a hardware or a device on or off. The service answers with the name it has at that
 * moment: that is the one said. What was switched on is shown as starting until its recording
 * server runs it, never as the "disabled" of a moment ago.
 */
export function setEnabled(path, item, on) {
  let name = nameNow(item);
  const hw = path.startsWith('hardware/');
  return working(`${on ? 'Enabling' : 'Disabling'} “${name}”…`, async () => {
    name = (await put(path, { enabled: on }))?.name || name;
    if (!item.devKind) follow([{ id: item.id, name, hardware: hw }], on);
    await itemChanged(item.id, () => !inTree(item.id) || inTree(item.id).enabled === on, item.devKind);
  }, () => `${on ? 'Enabled' : 'Disabled'} “${name}”`, `enabled:${item.id}`);
}

/** After things ({ id, name, hardware: whether it is one }) were switched on or off: what was switched on is followed until it runs. */
function follow(items, on) {
  for (const x of items) {
    const cams = x.hardware ? hardwareById(x.id)?.cameraIds || [] : [x.id];
    if (!on) notStarting(cams);
    else if (x.hardware) startingHardware(x.id);
    // A camera on a hardware that is off starts nothing.
    else if (hardwareById(cameraById(x.id)?.hardwareId)?.enabled !== false) starting([{ id: x.id, name: x.name, hardware: cameraById(x.id)?.hardwareId || '' }]);
  }
}

/** Update and replace change which devices and settings a hardware has: not under changes that wait to be saved. */
const unsaved = (hw) => { if (!unsavedOn(hw.id)) return false; toast('Save or discard your changes first.', { kind: 'warn' }); return true; };

async function updateHardware(hw) {
  if (unsaved(hw)) return;
  // The button of the question does it, and the dialog stays until Milestone has answered.
  if (await confirmDialog('Milestone asks the device again what it has and brings the devices and settings of the hardware in line with it.', { title: `Update “${hw.name}”?`, ok: 'Update hardware', async run({ say }) {
    say('Milestone asks the device…');
    await post(`hardware/${hw.id}/update`);
    say('Reading the tree…');
    await itemChanged(hw.id);
  } })) toast(`Updated “${hw.name}”`, { kind: 'ok' });
}

/** The recording server to move hardware to. `list`: hardware ({ id, name, recorderId }), one or several. */
function moveHardware(list, recorders, { done = () => {} } = {}) {
  list = [].concat(list);
  const one = list.length === 1 ? list[0] : null;
  const others = (one ? recorders.filter((r) => r.id !== one.recorderId) : [...recorders]).sort(byNameOf);
  const to = h('ak-select', { label: 'Move to recording server', value: others[0]?.id || '' }, others.map((r) => h('option', { value: r.id }, r.name)));
  const nameOf = (id) => others.find((r) => r.id === id)?.name || 'the recording server';
  let target = '';
  return formDialog({ title: one ? `Move “${one.name}”` : `Move ${list.length} hardware`, wide: true, body: [to,
    h('ak-banner', { kind: 'warn' }, 'What the hardware has recorded so far stays on the recording server it is on now. From the move on, its devices record on the new one, into its default storage.')],
    primary: { label: 'Move hardware', async run({ say }) {
      if (!to.value) stop('Choose the recording server.');
      target = to.value;
      if (!one) return; // several: one after another, below
      say('Milestone moves the hardware…');
      await post(`hardware/${one.id}/move`, { recorder: target });
      say('Reading the tree…');
      await hardwareChanged(() => hardwareById(one.id)?.recorderId === target);
      go(`status/recorder:${target}/hw:${one.id}`);
      toast(`Moved “${one.name}” to ${nameOf(target)}`, { kind: 'ok' });
    } } }).then(async (how) => {
    if (how !== 'saved') return;
    if (!one) {
      const todo = list.filter((x) => x.recorderId !== target);
      await progressDialog({ title: `Moving ${todo.length} hardware to ${nameOf(target)}`, items: todo, name: (x) => x.name, doing: 'moving', job: (x) => post(`hardware/${x.id}/move`, { recorder: target }),
        after: ({ done: moved }) => hardwareChanged(() => moved.every((x) => hardwareById(x.id)?.recorderId === target)) });
    }
    done();
  });
}

/** "Replace hardware": another device or another driver in the place of this hardware; its devices and their recordings stay. */
async function replaceHardware(hw) {
  if (unsaved(hw)) return;
  let cfg;
  let drivers;
  try {
    cfg = await get(`hardware/${encodeURIComponent(hw.id)}`);
    drivers = (await get(`recorders/${encodeURIComponent(cfg.recorder?.id || hw.recorderId)}/drivers`)).drivers || [];
  } catch (e) { toast(e.message, { kind: 'bad' }); return; }
  let at = null;
  try { at = new URL(cfg.hardware?.address || ''); } catch { /* typed anew */ }
  const https = at?.protocol === 'https:';
  const address = field('Address', { value: at?.hostname || '' });
  const port = field('HTTP port', { value: !https && at?.port ? at.port : '80' });
  const httpsPort = field('HTTPS port', { value: https && at?.port ? at.port : '443' });
  const secure = h('ak-check', { checked: https }, 'Use HTTPS');
  const user = field('User name', { value: cfg.hardware?.userName || '' });
  const pass = field('Password', { type: 'password', hint: 'The password of the device. Milestone does not give out the one it has, so it has to be typed.' });
  const drop = h('ak-check', {}, 'Allow removing disabled devices the new hardware has no channel for');
  let driver = drivers.find((x) => x.id === cfg.hardware?.hardwareDriverPath?.id || x.id === cfg.driver?.id)?.number ?? null;
  const driverList = picker({ items: drivers.map((x) => ({ id: String(x.number), name: x.name, sub: x.group, search: String(x.number), icon: 'chip' })), many: false, pickedFirst: true,
    picked: new Set(driver === null ? [] : [String(driver)]), placeholder: 'Search drivers…', empty: 'No driver matches.', label: 'Drivers', change: (p) => { driver = p.size ? Number([...p][0]) : null; } });
  const number = (f, what) => { const n = Number(f.value.trim()); if (!/^\d{1,5}$/.test(f.value.trim()) || n < 1 || n > 65535) stop(`${what} is a number from 1 to 65535.`); return n; };
  const form = h('div', { class: 'pk-form replace' },
    h('ak-banner', { kind: 'warn' }, 'The device at this address, with this driver, takes the place of the hardware. Its devices and their recordings stay; devices the new hardware has no channel for are removed. A device with another MAC address counts as new hardware for the licence.'),
    h('div', { class: 'wiz-three' }, address, port, httpsPort), secure, h('div', { class: 'wiz-two' }, user, pass),
    h('div', { class: 'cap' }, 'Driver'), driverList.el, drop);
  const how = await formDialog({ title: `Replace hardware “${hw.name}”`, wide: true, enter: false, body: [form],
    ready({ save }) {
      // The red button works only once the password was typed: the replacement is set up with it.
      const follow = () => { save.disabled = !pass.value; };
      for (const type of ['input', 'change', 'click']) form.addEventListener(type, follow);
      follow();
    },
    primary: { label: 'Replace hardware', danger: true, async run({ say }) {
      if (!address.value.trim()) stop('Type the address.');
      if (driver === null) stop('Choose the driver.');
      if (!pass.value) stop('Type the password of the device: Milestone does not give out the one it has, and the replacement is set up with it.');
      const [host, http, https443] = [address.value.trim(), number(port, 'The HTTP port'), number(httpsPort, 'The HTTPS port')];
      say('Milestone sets the replacement up…');
      await post(`hardware/${hw.id}/replace`, { address: host, port: http, useHttps: secure.checked, httpsPort: https443, userName: user.value.trim(), password: pass.value, driver, allowDeletingDisabledDevices: drop.checked });
      say('Reading the tree…');
      await reloadGroups();
      await itemChanged(hw.id);
    } } });
  if (how === 'saved') toast(`Replaced “${hw.name}”`, { kind: 'ok' });
}

/** What the menu of a hardware offers. `hw`: { id, name, enabled, recorderId }. Asks Milestone which tasks this hardware has. */
export async function hardwareActions(hw) {
  const toDevices = { label: 'Devices…', icon: 'shapes', run: () => hardwareDevices(hw) };
  if (!can('hardware')) return [toDevices]; // Milestone lets this user change no hardware
  let tasks = {};
  let unread = '';
  try { tasks = await get(`hardware/${encodeURIComponent(hw.id)}/actions`); } catch (e) { unread = e.message; }
  const recorders = lastStatus()?.recorders || [];
  const path = `hardware/${encodeURIComponent(hw.id)}`;
  return [
    toDevices,
    manyEntry(hw.cameraIds || hardwareById(hw.id)?.cameraIds || []),
    // What Milestone offers for this hardware could not be asked: said in the menu, with the reason behind it.
    unread && { label: 'Update, move and replace could not be asked for', icon: 'info', run: () => toast(unread, { kind: 'bad' }) },
    { label: 'Rename…', icon: 'edit', run: () => renameItem(path, hw, 'hardware') },
    { label: 'Enabled', icon: hw.enabled ? 'check' : '', run: () => setEnabled(path, hw, !hw.enabled) },
    // The dialog for the password belongs to the page of the hardware.
    { label: 'Change password…', icon: 'lock', run: () => changeHardwarePassword(hw.id, hw.name) },
    tasks.update && { label: 'Update hardware', icon: 'sync', run: () => updateHardware(hw) },
    tasks.move && recorders.length > 1 && { label: 'Move hardware…', icon: 'server', run: () => moveHardware(hw, recorders) },
    tasks.replace && { label: 'Replace hardware…', icon: 'chip', run: () => replaceHardware(hw) },
    { label: 'Remove hardware…', icon: 'trash', danger: true, run: () => removeHardware(hw.id) },
  ];
}

/** "Devices…" of a hardware: all its devices by kind, each a row that opens the device. "Hide disabled" starts ticked. */
async function hardwareDevices(hw) {
  let devices;
  try { devices = (await get(`hardware/${encodeURIComponent(hw.id)}/devices`)).devices || {}; } catch (e) { toast(e.message, { kind: 'bad' }); return; }
  const hide = h('ak-check', { checked: true }, 'Hide disabled');
  let shown = []; // headings and lists stand in the dialog itself, where its spacing is
  const d = h('ak-dialog', { label: `Devices of ${hw.name}`, class: 'hw-devices' }, hide, h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true }, 'Close'));
  const paint = () => {
    const groups = DEVICE_KINDS.map((k) => {
      const rows = [...(devices[k.kind] || [])].filter((dev) => !hide.checked || dev.enabled).sort((a, b) => (a.channel ?? 0) - (b.channel ?? 0) || byNameOf(a, b));
      if (!rows.length) return null;
      return [h('div', { class: 'cap' }, k.title), h('div', { class: 'group' }, rows.map((dev) => {
        const inner = [h('span', { class: 'cut start' }, icon(k.icon, 'go')), h('span', { class: 'grow' }, h('span', { class: 'title' }, dev.name || '')), enabledWord(dev.enabled)];
        const key = `status/recorder:${hw.recorderId}/hw:${hw.id}/${k.kind === 'cameras' ? 'cam' : `dev:${k.kind}`}:${dev.id}`;
        return hw.recorderId ? h('button', { class: 'row', type: 'button', onclick: () => { d.close(); go(key); } }, inner, arrow()) : h('div', { class: 'row' }, inner);
      }))];
    }).filter(Boolean).flat();
    for (const el of shown) el.remove();
    shown = groups.length ? groups : [h('ak-empty', { heading: hide.checked && DEVICE_KINDS.some((k) => devices[k.kind]?.length) ? 'No enabled devices' : 'No devices' })];
    hide.after(...shown);
  };
  hide.addEventListener('change', paint);
  d.addEventListener('close', (e) => { if (e.target !== d || d.querySelector('dialog')?.open) return; setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  paint();
  d.open();
}

/** The menu of the page of a hardware, opened under its button. */
export async function hardwareMenu(id, button) {
  let hw = hardwareById(id);
  if (!hw) { try { const cfg = await get(`hardware/${encodeURIComponent(id)}`); hw = { id, name: cfg.hardware?.name || '', enabled: !!cfg.hardware?.enabled, recorderId: cfg.recorder?.id || '' }; } catch (e) { toast(e.message, { kind: 'bad' }); return; } }
  const items = await hardwareActions(hw);
  const r = button.getBoundingClientRect();
  menuAt(r.left, r.top - 8 - 34 * items.filter(Boolean).length, items);
}

/** A list of the groups of a kind to choose one from. `inIt(group)` says which cannot be chosen. Resolves to the group, or nothing. */
async function chooseGroup(kind, title, inIt = () => false) {
  await loadGroups(kind);
  const all = groupList(kind);
  if (!all.length) { toast(`There is no ${kindOf(kind).one} group yet. Create one under Devices, ${kindOf(kind).title}.`, { kind: 'warn' }); return null; }
  const r = await pickDialog({ title, many: false, primary: 'Add to group', need: 'Choose a group.', placeholder: 'Search groups…', empty: 'No group matches.', label: 'Device groups',
    items: all.map((x) => ({ id: x.group.id, name: x.path, icon: 'folder', locked: inIt(x.group), sub: [count(kind, x.group.devices.length), inIt(x.group) ? 'already in it' : null].filter(Boolean).join(' · ') })) });
  const chosen = r?.[0]?.id;
  return (chosen && findGroup(kind, chosen)?.group) || null;
}

/** "Add to group…": the groups of the kind in one list to choose from. */
async function addOneToGroup(kind, c) {
  const g = await chooseGroup(kind, `Add “${c.name}” to a group`, (x) => x.devices.some((d) => d.id === c.id));
  if (g) await addToGroup(kind, g, [c]);
}

/** "Go to hardware": the page of the hardware a device is on. `find` answers [recording server id, hardware id]. */
const toHardware = (find) => ({ label: 'Go to hardware', icon: 'chip', run: async () => {
  try {
    const [recorderId, id] = await find();
    if (recorderId && id) go(`status/recorder:${recorderId}/hw:${id}`);
    else toast('Milestone names no hardware for it.', { kind: 'warn' });
  } catch (e) { toast(e.message, { kind: 'bad' }); }
} });

/** What the menu of a camera offers. `c`: { id, name, enabled or state }; `key` is where the tree has it. */
export function cameraActions(c, key) {
  const on = c.enabled ?? (c.state ? c.state !== 'disabled' : true);
  const path = `cameras/${encodeURIComponent(c.id)}`;
  const recorderId = cameraById(c.id)?.recorderId;
  const hw = recorderId && hardwareIn(recorderId).find((x) => (x.cameraIds || []).includes(c.id));
  return [
    // Not on a row that stands under its hardware already.
    hw && !String(key).includes(`hw:${hw.id}`) && toHardware(() => [recorderId, hw.id]),
    can('cameras') && { label: 'Rename…', icon: 'edit', run: () => renameItem(path, c, 'camera') },
    can('cameras') && { label: 'Enabled', icon: on ? 'check' : '', run: () => setEnabled(path, c, !on) },
    can('management') && { label: 'Add to group…', icon: 'folder', run: () => addOneToGroup('cameras', c) },
  ];
}

/** Switching an output by hand: the word of the button, what the service is asked, what is said afterwards. */
const SWITCHES = [['Activate', 'activate', 'Activated'], ['Deactivate', 'deactivate', 'Deactivated'], ['Trigger', 'trigger', 'Triggered']];
/** Activate…, Deactivate… and Trigger… of an output that is on, each after a question that names it. Something in the world moves: the focus of the question is on Cancel, so a held Enter does nothing. */
export const outputActions = (d) => (d.enabled && can('switchOutputs') ? SWITCHES.map(([word, what, did]) => ({ label: `${word}…`, icon: 'bolt', run: async () => {
  if (await confirmDialog('', { title: `${word} “${d.name}”?`, ok: word, danger: true, run: () => post(`devices/outputs/${encodeURIComponent(d.id)}/switch`, { do: what }) })) toast(`${did} “${d.name}”`, { kind: 'ok' });
} })) : []);

/** What the menu of a microphone, speaker, metadata device, input or output offers. `d`: { id, name, enabled }. */
export function deviceActions(kind, d) {
  const path = `devices/${kind}/${encodeURIComponent(d.id)}`;
  const item = { ...d, devKind: kind };
  const switches = kind === 'outputs' ? outputActions(d) : [];
  return [
    // The tree knows the hardware of cameras only: of another device it is asked when pressed.
    toHardware(async () => { const cfg = await get(path); return [cfg.recorder?.id, cfg.hardware?.id]; }),
    ...(switches.length ? [{ sep: true }, ...switches, { sep: true }] : []),
    can(kind) && { label: 'Rename…', icon: 'edit', run: () => renameItem(path, item, kindOf(kind).one) },
    can(kind) && { label: 'Enabled', icon: d.enabled ? 'check' : '', run: () => setEnabled(path, item, !d.enabled) },
    can('management') && { label: 'Add to group…', icon: 'folder', run: () => addOneToGroup(kind, d) },
  ];
}

/** What the menu of a recording server offers. */
export const recorderActions = (r) => [
  can('addHardware') && { label: 'Add hardware…', icon: 'plus', run: () => addHardware(r.id) },
  can('recorders') && { sep: true },
  can('recorders') && { label: 'Delete recording server…', icon: 'trash', danger: true, run: () => deleteRecorder(r) },
];

/** Deletes a recording server with all its hardware. The only question that wants the name typed: the red button works once it is there, and the service compares it again. */
async function deleteRecorder(r) {
  const [hw, cams] = [hardwareIn(r.id), camerasIn(r.id)];
  const typed = field('Name of the recording server', { autocomplete: 'off', spellcheck: 'false' });
  const how = await formDialog({ title: `Delete “${r.name}”?`, wide: true, enter: false, body: [
    h('p', { class: 'ak-ask' }, `The recording server is deleted from Milestone with its settings and all its hardware${hw.length ? `: ${hw.length} hardware with ${plural(cams.length, 'camera')}` : ''}.`),
    h('ak-banner', { kind: 'bad' }, 'The recordings of its devices are lost: they can no longer be reached. The devices are taken out of their groups, views and rules. This cannot be undone.'),
    h('p', { class: 'ak-ask' }, `Type “${r.name}” to delete it.`), typed],
    ready({ save }) {
      const follow = () => { save.disabled = !r.name.trim() || typed.value.trim() !== r.name.trim(); };
      for (const type of ['input', 'change']) typed.addEventListener(type, follow);
      follow();
      setTimeout(() => typed.focus?.(), 60);
    },
    primary: { label: 'Delete recording server', danger: true, async run({ say }) {
      say('Milestone deletes the recording server…');
      await del(`recorders/${encodeURIComponent(r.id)}`, { name: typed.value.trim() });
      notStarting(cams.map((c) => c.id));
      for (const id of [r.id, ...hw.map((x) => x.id), ...cams.map((c) => c.id)]) forgetChanges(id);
      if (openKey().includes(`recorder:${r.id}`)) go('recorders');
      say('Reading the tree…');
      await hardwareChanged(() => !(lastStatus()?.recorders || []).some((x) => x.id === r.id));
    } } });
  if (how === 'saved') toast(`Deleted recording server “${r.name}”`, { kind: 'ok' });
}

// ---------- several at once: one after another through the same routes, each with its own entry in Activity

const deviceOf = (n) => n.device || { id: n.camera.id, name: n.camera.name };
const kindOfNode = (n) => n.devKind || 'cameras';

/** Devices into a group, one after another. Without a group it is asked for first. */
export async function bulkAddToGroup(kind, devices, g = null, { done = () => {} } = {}) {
  devices = [...new Map(devices.map((d) => [d.id, d])).values()];
  g = g || await chooseGroup(kind, `Add ${count(kind, devices.length)} to a group`);
  if (!g) return;
  if (devices.length === 1) { await addToGroup(kind, g, devices); return done(); }
  let added = 0;
  const { failed } = await progressDialog({ title: `Adding ${count(kind, devices.length)} to “${g.name}”`, items: devices, name: (d) => d.name, doing: 'adding',
    job: async (d) => { added += (await post(`devicegroups/${kind}/${g.id}/members`, { ids: [d.id] })).added || 0; }, after: () => loadGroups(kind) });
  if (!failed.length) toast(added ? `Added ${count(kind, added)} to “${g.name}”${added < devices.length ? ` (${devices.length - added} already in it)` : ''}` : `Already in “${g.name}”`, { kind: 'ok' });
  const now = findGroup(kind, g.id)?.group.devices.length || 0;
  if (added && now >= GROUP_LIMIT) toast(`“${g.name}”: ${full(now)}`, { kind: 'warn' });
  done();
}

/** Devices out of the group they are shown in, one after another. They stay in Milestone. */
export async function bulkRemoveFromGroup(kind, g, devices, { done = () => {} } = {}) {
  if (devices.length === 1) { await removeFromGroup(kind, g, devices); return done(); }
  const { failed } = await progressDialog({ title: `Removing ${count(kind, devices.length)} from “${g.name}”`, items: devices, name: (d) => d.name, doing: 'removing',
    job: (d) => del(`devicegroups/${kind}/${g.id}/members/${d.id}`), after: () => loadGroups(kind) });
  if (!failed.length) toast(`Removed ${count(kind, devices.length)} from “${g.name}”`, { kind: 'ok' });
  return done();
}

/** Hardware and devices on or off, one after another. What was switched on is followed until it runs. */
async function bulkEnable(list, on, { done = () => {} } = {}) {
  const items = list.map((n) => (n.kind === 'hardware' ? { id: n.hardware.id, name: n.hardware.name, hardware: true, path: `hardware/${n.hardware.id}` }
    : { id: deviceOf(n).id, name: deviceOf(n).name, hardware: false, devKind: kindOfNode(n), path: `devices/${kindOfNode(n)}/${deviceOf(n).id}` }));
  // Several at once stop recording by one press: that is asked first, with their names.
  const kinds = new Set(items.map((x) => (x.hardware ? 'hardware' : x.devKind)));
  const [what, means] = kinds.size > 1 ? [`${items.length} items`, 'Nothing is recorded from them and Milestone does not use them until they are enabled again.']
    : kinds.has('hardware') ? [`${items.length} hardware`, 'Their cameras and other devices stop recording until the hardware is enabled again.']
      : kinds.has('cameras') ? [count('cameras', items.length), 'They stop recording and show no picture until they are enabled again.']
        : [count([...kinds][0], items.length), 'Milestone does not use them until they are enabled again.'];
  if (!on && items.length > 1 && !(await confirmDialog(means, { title: `Disable ${what}?`, ok: 'Disable', danger: true,
    body: h('p', { class: 'ak-ask' }, `${items.slice(0, 10).map((x) => `“${x.name}”`).join(', ')}${items.length > 10 ? ` and ${items.length - 10} more` : ''}`) }))) return;
  const { failed } = await progressDialog({ title: `${on ? 'Enabling' : 'Disabling'} ${items.length}`, items, name: (x) => x.name, doing: on ? 'enabling' : 'disabling',
    job: async (x) => { await put(x.path, { enabled: on }); if (x.hardware || x.devKind === 'cameras') follow([x], on); },
    // The tree shows it before the dialog goes: every one of them that the tree has says what was set.
    after: ({ done: set }) => hardwareChanged(() => set.every((x) => !inTree(x.id) || inTree(x.id).enabled === on)) });
  if (!failed.length) toast(`${on ? 'Enabled' : 'Disabled'} ${items.length}`, { kind: 'ok' });
  done();
}

/**
 * What can be done with several chosen rows of the tree (hardware, cameras, other devices, device
 * groups): only what is valid for every one of them. `done()` is called after each.
 */
export function bulkActions(list, how = {}) {
  const n = list.length;
  const devs = list.every((x) => x.kind === 'camera' || x.kind === 'device');
  const kind = devs && new Set(list.map(kindOfNode)).size === 1 ? kindOfNode(list[0]) : '';
  const group = devs && list.every((x) => x.inDevGroup && x.inDevGroup.id === list[0].inDevGroup?.id) ? list[0].inDevGroup : null;
  const hw = list.every((x) => x.kind === 'hardware');
  const switched = list.every((x) => x.kind === 'hardware' || x.kind === 'camera' || x.kind === 'device');
  const groups = list.every((x) => x.kind === 'devgroup' && !x.devGroup.builtIn);
  const recorders = lastStatus()?.recorders || [];
  // The same rule as for one row: what Milestone is known to refuse this user is not offered.
  const [inGroups, edits, hwEdit] = [can('management'), list.every((x) => can(x.kind === 'hardware' ? 'hardware' : kindOfNode(x))), can('hardware')];
  // Milestone offers the move for some hardware only: each is asked before the dialog comes, as the menu of one hardware does.
  const moveAll = async () => {
    const no = [];
    await pool(list, 4, async (x) => { try { if (!(await get(`hardware/${encodeURIComponent(x.hardware.id)}/actions`)).move) no.push(x.hardware.name); } catch { no.push(x.hardware.name); } });
    if (no.length) return void toast(`Milestone does not offer to move ${no.length === 1 ? `“${no[0]}”` : `${no.length} of these hardware`}.`, { kind: 'warn' });
    return moveHardware(list.map((x) => x.hardware), recorders, how);
  };
  const items = [
    manyEntry(list.flatMap(camerasOf)),
    kind && inGroups && { label: `Add ${count(kind, n)} to a group…`, icon: 'folder', run: () => bulkAddToGroup(kind, list.map(deviceOf), null, how) },
    kind && group && inGroups && { label: `Remove ${count(kind, n)} from “${group.name}”`, icon: 'minus', run: () => bulkRemoveFromGroup(kind, group, list.map(deviceOf), how) },
    switched && edits && { label: `Enable ${n}`, icon: 'check', run: () => bulkEnable(list, true, how) },
    switched && edits && { label: `Disable ${n}…`, icon: 'pause', run: () => bulkEnable(list, false, how) },
    hw && hwEdit && recorders.length > 1 && { label: `Move ${n} hardware…`, icon: 'server', run: moveAll },
    hw && hwEdit && { label: `Remove ${n} hardware…`, icon: 'trash', danger: true, run: () => removeHardware(list.map((x) => x.hardware.id), how) },
    groups && inGroups && { label: `Delete ${plural(n, 'group')}…`, icon: 'trash', danger: true, run: () => deleteGroups(list.map((x) => [x.devKind, x.devGroup]), how) },
  ].filter(Boolean);
  return items.length ? items : [{ label: 'Nothing can be done with all of these at once', icon: 'info', run() {} }];
}

/** The Delete key on chosen rows: hardware and device groups after a question, devices out of the group they are shown under. */
export async function bulkDelete(list, how = {}) {
  if (list.every((x) => x.kind === 'hardware')) return can('hardware') ? removeHardware(list.map((x) => x.hardware.id), how) : undefined;
  if (list.every((x) => x.kind === 'devgroup')) { const own = can('management') ? list.filter((x) => !x.devGroup.builtIn) : []; return own.length ? deleteGroups(own.map((x) => [x.devKind, x.devGroup]), how) : undefined; }
  const g = list[0]?.inDevGroup;
  if (g && list.every((x) => (x.kind === 'camera' || x.kind === 'device') && x.inDevGroup?.id === g.id && kindOfNode(x) === kindOfNode(list[0]))) {
    if (!can('management')) return undefined;
    // A key is pressed by accident: asked first, as every other thing the Delete key does.
    const [kind, devices] = [kindOfNode(list[0]), list.map(deviceOf)];
    const what = devices.length === 1 ? `“${devices[0].name}”` : count(kind, devices.length);
    if (!(await confirmDialog(`${devices.length === 1 ? 'It stays' : 'They stay'} in Milestone and in ${devices.length === 1 ? 'its' : 'their'} other groups.`, { title: `Remove ${what} from “${g.name}”?`, ok: 'Remove from group' }))) return undefined;
    return bulkRemoveFromGroup(kind, g, devices, how);
  }
  if (list.length > 1) toast('Delete does nothing for these rows together.', { kind: 'warn' });
  return undefined;
}

/** What can be done with the cameras chosen on a wall. `rows` are their status rows; `how.group` is the group whose page it is. */
export function cameraBulkActions(rows, how = {}) {
  const nodes = rows.map((r) => ({ kind: 'camera', camera: r, device: { id: r.id, name: r.name }, devKind: 'cameras', inDevGroup: how.group || null }));
  if (rows.length > 1) return bulkActions(nodes, how);
  const r = rows[0];
  return [...cameraActions(r, r.recorderId ? `status/recorder:${r.recorderId}/cam:${r.id}` : `dg:cameras:${how.group?.id}/cam:${r.id}`),
    how.group && can('management') && { label: `Remove from “${how.group.name}”`, icon: 'minus', run: async () => { await removeFromGroup('cameras', how.group, [{ id: r.id, name: r.name }]); how.done?.(); } }];
}

// ---------- add hardware, in the steps and the order of Management Client

const STEPS = ['Method', 'Logins', 'Drivers', 'Addresses', 'Detection', 'Add', 'Enable and name', 'Groups', 'Finish'];
const [S_METHOD, S_LOGINS, S_DRIVERS, S_ADDRESSES, S_DETECT, S_ADD, S_NAMES, S_GROUPS, S_FINISH] = STEPS.keys();
const NOTHING = /VMO60638|No driver for hardware found/i; // how Milestone says that nothing it knows answered
const HOST = /^(?:https?:\/\/)?(\[[0-9a-f:]+\]|[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?)(?::(\d{1,5}))?\/?$/i;
/** Whether a line is an address: a host name or an IPv4 address of four numbers up to 255, with a port from 1 to 65535 if any. As the service checks it. */
export function isAddress(line) {
  const m = HOST.exec(line.trim());
  if (!m) return false;
  const [, host, port] = m;
  if (port !== undefined && !(Number(port) >= 1 && Number(port) <= 65535)) return false;
  // A host that ends in a number is an IPv4 address and must be a whole one: "999.1.1.1" and "10.1" are none.
  return host.startsWith('[') || !/^\d+$/.test(host.split('.').pop()) || ipv4(host) !== null;
}

/** "192.0.2.20" as a number, or null. */
function ipv4(text) {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(text.trim());
  if (!m || m.slice(1).some((n) => Number(n) > 255)) return null;
  return m.slice(1).reduce((sum, n) => sum * 256 + Number(n), 0);
}

/** The addresses of the lines of a text, each once. Throws a sentence for a line that is no address. */
export function manualAddresses(text) {
  const lines = [...new Set(text.split(/[\n,;]+/).map((l) => l.trim()).filter(Boolean))];
  if (!lines.length) stop('Type at least one address.');
  for (const l of lines) if (!isAddress(l)) stop(`“${l}” is not an address. Type an IP address or a host name, with a port from 1 to 65535 (:port) if it is not the usual one.`);
  if (lines.length > 254) stop('At most 254 addresses at a time.');
  return lines;
}

/** The addresses from one IPv4 address to another, with a port when one is given. At most 254. */
export function rangeAddresses(from, to, port) {
  const [a, b] = [ipv4(from), ipv4(to)];
  if (a === null || b === null) stop('The range goes from one IPv4 address to another, such as 192.0.2.20 to 192.0.2.40.');
  if (b < a) stop('The last address of the range is before the first.');
  if (b - a + 1 > 254) stop('A range has at most 254 addresses.');
  const p = String(port || '').trim();
  if (p && !(/^\d{1,5}$/.test(p) && Number(p) >= 1 && Number(p) <= 65535)) stop('The port is a number from 1 to 65535.');
  return Array.from({ length: b - a + 1 }, (_, i) => { const n = a + i; return `${[n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255].join('.')}${p ? `:${p}` : ''}`; });
}

/** An address as it is shown: without "http://", the usual port and the "/" at the end. */
export const plainAddress = (address) => address.replace(/^http:\/\/([^/]+?)(?::80)?\/?$/i, '$1').replace(/^https:\/\/([^/]+?)(?::443)?\/?$/i, 'https://$1');

const searching = new Map(); // recording server -> the Express search that runs there, also after its dialog left it
let opening = false; // the drivers are being read for the steps: a second press opens no second dialog
export async function addHardware(recorderId, chosen = 'express') {
  // A dialog that was left fades out for a moment: it is in nobody's way.
  const open = () => document.querySelector('ak-dialog.wiz:not([data-left])');
  if (opening || open()) return;
  opening = true;
  let drivers;
  try { drivers = (await get(`recorders/${encodeURIComponent(recorderId)}/drivers`)).drivers || []; } catch (e) { toast(e.message, { kind: 'bad' }); return; } finally { opening = false; }
  if (open()) return;
  const recorder = lastStatus()?.recorders?.find((r) => r.id === recorderId)?.name || 'the recording server';
  const driverName = (id) => drivers.find((d) => d.id === id)?.name || 'a driver';
  const families = new Map(); // family -> its drivers
  for (const d of drivers) { const f = d.group || 'Other'; if (!families.has(f)) families.set(f, []); families.get(f).push(d); }

  // `stepping`: a press on Next is at work, also while it waits for an answer or a question; a second press does nothing.
  // `fresh`: something of the steps before the detection was changed since it last ran: going on runs it again.
  const st = { step: 0, busy: false, stepping: false, scanning: false, stopped: false, fresh: true, rows: [], failed: '', added: [], done: false, named: false, choice: new Map() };
  const error = h('p', { class: 'form-error', hidden: true, role: 'alert' });
  const say = (text) => { error.textContent = text || ''; error.hidden = !text; };

  // ----- 1 method
  // Three cards to choose from; what each does is said on the card.
  const METHODS = [
    ['express', 'Express', 'pulse', `${recorder} looks on its own network and says which driver fits.`],
    ['range', 'Address range', 'chip', 'Every address of a range is scanned with the drivers you choose.'],
    ['manual', 'Manual', 'edit', 'You type the addresses or host names and choose the drivers to try.'],
  ];
  const checked = () => method === 'rtsp' || method === 'onvif'; // the ways in with a check have a dialog of their own
  let method = CHECKS[chosen] && checkDriver(drivers, chosen) ? chosen : 'express';
  const express = () => method === 'express';
  const card = (value, title, sign, text, off = false) => h('button', { class: 'wiz-method', type: 'button', disabled: off, 'aria-pressed': String(value === method), dataset: { value } },
    icon(sign, 'wiz-method-icon'), h('span', { class: 'wiz-method-title' }, title), h('span', { class: 'wiz-method-text' }, text));
  const how = h('div', { class: 'wiz-part wiz-ways', role: 'group', 'aria-label': 'Method' },
    h('div', { class: 'cap' }, 'Search'), h('div', { class: 'wiz-methods' }, METHODS.map((m) => card(...m))),
    h('div', { class: 'cap' }, 'With a check first'), h('div', { class: 'wiz-methods two' }, Object.entries(CHECKS).map(([value, c]) => {
      const there = checkDriver(drivers, value);
      return card(value, c.title, c.sign, there ? c.text : `${recorder} does not list the ${c.driver}.`, !there);
    })));
  how.addEventListener('click', (e) => {
    const b = e.target.closest('.wiz-method');
    if (!b) return;
    method = b.dataset.value;
    for (const x of how.querySelectorAll('.wiz-method')) x.setAttribute('aria-pressed', String(x === b));
    manualBox.hidden = method !== 'manual'; rangeBox.hidden = method !== 'range'; st.fresh = true; foot();
  });
  how.addEventListener('dblclick', (e) => { if (e.target.closest('.wiz-method')) next.click(); });

  // ----- 2 logins: only ever in these fields
  const logins = [1, 2, 3].map((n) => ({ user: h('ak-field', { label: `User name ${n}` }), pass: h('ak-field', { label: `Password ${n}`, type: 'password' }) }));
  const scheme = h('ak-seg', { class: 'wiz-narrow', value: 'http', label: 'Connection' }, h('option', { value: 'http' }, 'HTTP'), h('option', { value: 'https' }, 'HTTPS'));
  const typed = () => logins.filter((l) => l.user.value.trim()).map((l) => ({ userName: l.user.value.trim(), password: l.pass.value }));
  // At least one: the step is not left without a user name. The factory default login is not offered.
  const attempts = () => typed().map((l) => ({ ...l, factoryLogin: false }));

  // ----- 3 drivers (not for Express: the recording server finds the driver itself)
  const mode = h('ak-seg', { value: 'auto', label: 'Driver' }, h('option', { value: 'auto' }, 'Detect automatically'), h('option', { value: 'one' }, 'One driver'));
  const ticked = new Set(); // families
  let one = ''; // the id of the one driver
  const famSaid = h('span', { class: 'sec grow' });
  const numbers = () => [...ticked].flatMap((f) => families.get(f).map((d) => d.number));
  const allTicked = () => ticked.size === families.size;
  // Said only when it will take long.
  const paintFamilies = () => {
    const n = numbers().length;
    fill(famSaid, !ticked.size ? null : allTicked() ? h('span', { class: 'bad' }, `All ${drivers.length} drivers are tried: that takes minutes for every address.`)
      : n > 60 ? `${n} drivers are tried: that can take a minute or more for every address.` : null);
  };
  const famPicker = picker({ items: [...families.keys()].map((f) => ({ id: f, name: f, sub: families.get(f).map((d) => d.name).sort(byName).join(', '), icon: 'folder' })), picked: ticked, many: true, most: 100000,
    placeholder: 'Search driver families…', empty: 'No driver family matches.', label: 'Driver families', foot: famSaid, change: () => { st.fresh = true; paintFamilies(); } });
  const drvPicker = picker({ items: drivers.map((d) => ({ id: d.id, name: d.name, sub: [d.group, d.inUse ? `in use by ${d.inUse}` : null].filter(Boolean).join(' · '), search: String(d.number), icon: 'chip' })), many: false,
    placeholder: 'Search drivers…', empty: 'No driver matches.', label: 'Drivers', change: (p) => { one = [...p][0] || ''; st.fresh = true; } });
  const autoBox = h('div', { class: 'wiz-part pk-fill' }, famPicker.el);
  const oneBox = h('div', { class: 'wiz-part pk-fill', hidden: true }, drvPicker.el);
  mode.addEventListener('change', (e) => { if (e.target !== mode) return; autoBox.hidden = e.detail !== 'auto'; oneBox.hidden = e.detail === 'auto'; setTimeout(() => (e.detail === 'auto' ? autoBox : oneBox).querySelector('input')?.focus(), 50); });
  paintFamilies();
  /** The numbers of the drivers to try at the address of a row, in lots the service takes; one empty lot means all of them. */
  const lots = (r) => {
    // What Express found is scanned again with the driver it named.
    if (express()) { const d = drivers.find((x) => x.id === r.express); return [d ? [d.number] : []]; }
    if (mode.value === 'one') return [[drivers.find((d) => d.id === one).number]];
    if (allTicked()) return [[]];
    const all = numbers();
    return Array.from({ length: Math.ceil(all.length / 100) }, (_, i) => all.slice(i * 100, i * 100 + 100));
  };

  // ----- 4 addresses (range and manual)
  const lines = h('ak-field', { label: 'Addresses', rows: 7, placeholder: '192.0.2.20\n192.0.2.21:8080\ncamera-gate.example' });
  const from = h('ak-field', { label: 'From', placeholder: '192.0.2.20' });
  const to = h('ak-field', { label: 'To', placeholder: '192.0.2.40' });
  const port = h('ak-field', { label: 'Port', placeholder: 'usual' });
  const manualBox = h('div', { class: 'wiz-part', hidden: true }, lines);
  const rangeBox = h('div', { class: 'wiz-part', hidden: true }, h('div', { class: 'wiz-three' }, from, to, port));
  const addresses = () => (method === 'range' ? rangeAddresses(from.value, to.value, port.value) : manualAddresses(lines.value));

  // ----- 5 detection: what Express found, or the scan of every address
  const scanBox = h('div', { class: 'wiz-table', role: 'table', 'aria-label': 'Hardware' });
  const scanSaid = h('p', { class: 'sec grow' });
  const stopButton = h('button', { class: 'pill', type: 'button', onclick: () => { st.stopped = true; stopButton.disabled = true; paintScan(); } }, 'Stop');
  const againButton = h('button', { class: 'pill', type: 'button', hidden: true, onclick: () => { if (!st.scanning && !st.busy) detect(); } }, 'Detect again');
  const tickedRows = () => st.rows.filter((r) => r.ticked && r.status === 'found' && !r.sent);

  function scanRow(r) {
    const badge = (text) => h('span', { class: 'badge warn' }, text);
    const state = r.sent ? h('span', { class: 'sec' }, r.sent === 'added' ? 'Added' : 'Tried, not added')
      : r.status === 'waiting' ? h('span', { class: 'sec' }, st.scanning && !st.stopped ? 'Waiting' : 'Not scanned')
        : r.status === 'scanning' ? h('ak-spinner', { label: r.text || 'Scanning' })
          : r.status === 'found' ? [h('span', { class: 'badge on' }, 'Found'), h('span', {}, driverName(r.driverId)), r.factory ? h('span', { class: 'sec' }, 'factory login') : r.userName ? h('span', { class: 'sec' }, `as ${r.userName}`) : null]
            // A device is there and its driver is known, but none of the logins fitted: not to be added, to be scanned again with another login.
            : r.status === 'answered' ? [h('span', { class: 'badge warn' }, r.note ? 'Login not known' : 'Login refused'), r.note ? h('span', {}, r.note) : null, r.driverId ? h('span', { class: 'sec' }, driverName(r.driverId)) : null]
              : r.status === 'none' ? h('span', { class: 'sec' }, 'Nothing found') : h('span', { class: 'bad' }, r.text);
    const check = h('ak-check', { checked: r.ticked && r.status === 'found' && !r.sent, disabled: r.status !== 'found' || !!r.sent || st.busy, label: `Add ${r.address}` });
    check.addEventListener('change', () => { r.ticked = check.checked; foot(); });
    const el = h('div', { class: 'wiz-row', role: 'row' }, check,
      h('span', { class: 'wiz-addr', role: 'cell' }, plainAddress(r.address)),
      h('span', { class: 'wiz-state', role: 'cell' }, state, r.own ? badge('The recording server itself') : null, r.onThis ? badge('Already on this recording server') : null, r.onOther ? badge('On another recording server') : null, r.sameAs && !r.sent ? badge(`Same device as ${plainAddress(r.sameAs)}`) : null),
      h('span', { class: 'wiz-mac mono', role: 'cell' }, r.mac || ''),
      // One scan at a time: while it runs the other rows cannot start theirs.
      h('button', { class: 'pill tiny', type: 'button', disabled: st.scanning || r.sent === 'added' || st.busy, 'data-tip': st.scanning && r.status !== 'scanning' && r.status !== 'waiting' ? 'A scan is running' : null, onclick: () => rescan(r) }, r.status === 'waiting' ? 'Scan' : 'Rescan'));
    if (r.el?.isConnected) r.el.replaceWith(el);
    r.el = el;
    return el;
  }
  const tableHead = () => h('div', { class: 'wiz-row head', role: 'row' }, h('span', {}), h('span', {}, 'Address'), h('span', {}, 'Status'), h('span', {}, 'MAC address'), h('span', {}));

  function paintScan() {
    // Only while the scan runs: how far it is. What came of each address is said in its row.
    const left = st.rows.filter((r) => r.status === 'waiting' || r.status === 'scanning').length;
    scanSaid.textContent = express() || !st.scanning ? '' : st.stopped ? 'Stopping after the ones in work' : `${left} to go`;
    stopButton.hidden = !st.scanning || (express() && !st.rows.length);
    againButton.hidden = !express() || st.scanning;
    foot();
  }

  /** One address: the logins in order, each over the chosen drivers, until something is found. */
  async function scanOne(r) {
    const tries = attempts();
    // The driver Express named for this address is kept for every later scan of it.
    r.express = r.express || r.driverId || '';
    const parts = lots(r);
    // An address whose adding failed is scanned again like any other: the scan says whether it is on the recording server now.
    Object.assign(r, { status: 'scanning', sent: '', text: 'Scanning', mac: '', driverId: '', onThis: false, onOther: false, login: null, factory: false, userName: '', ticked: false, sameAs: '', note: '' });
    let answered = ''; // the driver of a device that answered and took none of the logins so far
    for (let i = 0; i < tries.length; i++) {
      for (const [at, drv] of parts.entries()) {
        if (st.stopped) { r.status = 'waiting'; scanRow(r); return; }
        r.text = tries.length > 1 ? `Scanning · login ${i + 1} of ${tries.length}` : 'Scanning';
        scanRow(r);
        try {
          // `last`: with this try the scan of the address ends, and the service writes it into Activity.
          const found = await post(`recorders/${encodeURIComponent(recorderId)}/scan`, { address: r.address, https: scheme.value === 'https', drivers: drv, ...tries[i], last: i === tries.length - 1 && at === parts.length - 1 });
          if (found.answered && !answered) answered = found.driverId || '?';
          if (found.note) r.note = found.note; // the factory login fits, but Milestone did not say which it is
          if (found.found) {
            Object.assign(r, { status: 'found', mac: found.mac || '', driverId: found.driverId, onThis: !!found.onThisRecorder, onOther: !!found.onAnotherRecorder, factory: !!found.factoryLogin, userName: found.userName || tries[i].userName || '',
              login: found.factoryLogin ? { factoryLogin: true } : { userName: tries[i].userName || '', password: tries[i].password || '' } });
            r.ticked = !r.onThis && !r.onOther;
            scanRow(r);
            return;
          }
        } catch (e) {
          if (!NOTHING.test(e.message)) { Object.assign(r, { status: 'error', text: e.message }); scanRow(r); return; }
        }
      }
    }
    Object.assign(r, answered ? { status: 'answered', driverId: answered === '?' ? '' : answered } : { status: 'none' });
    scanRow(r);
  }

  /** The same device typed two ways (192.0.2.20 and 192.0.2.20:80) answers with one MAC address: the later row says so and is not ticked. */
  function markSame() {
    const first = new Map(); // MAC address -> the address of the first row that found it
    for (const r of st.rows) {
      const mac = r.status === 'found' && r.mac ? r.mac.toLowerCase().replace(/[^0-9a-f]/g, '') : '';
      const same = mac && first.has(mac) ? first.get(mac) : '';
      if (mac && !same) first.set(mac, r.address);
      if (same && same !== r.sameAs && !r.sent) r.ticked = false;
      r.sameAs = same;
    }
  }

  async function scanAll(rows) {
    st.scanning = true;
    st.stopped = false;
    stopButton.disabled = false;
    for (const r of rows) r.status = 'waiting';
    for (const r of st.rows) scanRow(r); // every row: the buttons of the others are off while this runs
    paintScan();
    await pool(rows, 3, async (r) => { await scanOne(r); paintScan(); }, () => {}, () => st.stopped);
    st.scanning = false;
    markSame();
    for (const r of st.rows) scanRow(r);
    paintScan();
  }
  const rescan = (r) => { if (!st.scanning) scanAll([r]); };

  function startScan() {
    st.rows = addresses().map((address) => ({ address, status: 'waiting', ticked: false }));
    fill(scanBox, tableHead(), st.rows.map(scanRow));
    scanAll(st.rows);
  }

  let expressRun = 0;
  /** Express: one task of the recording server, which answers with everything it found on its network. */
  async function expressScan() {
    const mine = ++expressRun;
    st.scanning = true;
    st.rows = [];
    st.failed = '';
    // Cancel leaves the search: its answer is dropped when it comes, and the logins are shown again.
    const leave = h('button', { class: 'pill', type: 'button', onclick: () => { if (mine !== expressRun) return; expressRun += 1; st.scanning = false; st.fresh = true; fill(scanBox); show(S_LOGINS); } }, 'Cancel');
    fill(scanBox, h('div', { class: 'loading wiz-looking' }, h('ak-spinner', { label: `${recorder} looks for hardware on its network. That takes some seconds, in a large network a few minutes.` }), leave));
    paintScan();
    try {
      // A search that was left goes on in the recording server, which runs one at a time: the same
      // question takes its answer, another one waits until it is over.
      const asked = { logins: typed(), factoryLogin: false, https: scheme.value === 'https' };
      const key = JSON.stringify(asked);
      const before = searching.get(recorderId);
      const job = before?.key === key ? before.job : (async () => { if (before) await before.job.catch(() => {}); return post(`recorders/${encodeURIComponent(recorderId)}/scan/express`, asked); })();
      if (before?.job !== job) {
        searching.set(recorderId, { key, job });
        job.catch(() => {}).finally(() => { if (searching.get(recorderId)?.job === job) searching.delete(recorderId); });
      }
      const { rows } = await job;
      // A login that fitted stays in the service (`kept`): the hardware is added with it from there.
      st.rows = (rows || []).map((f) => ({ address: f.address, status: f.found ? 'found' : f.answered ? 'answered' : 'none', mac: f.mac || '', driverId: f.driverId || '', express: f.driverId || '', onThis: !!f.onThisRecorder, onOther: !!f.onAnotherRecorder, own: !!f.ownAddress,
        factory: !!f.factoryLogin, userName: f.userName || '', note: f.note || '', login: f.kept ? { factoryLogin: true } : null, ticked: !!f.found && !!f.kept && !f.onThisRecorder && !f.onAnotherRecorder }))
        .sort((a, b) => byName(plainAddress(a.address), plainAddress(b.address)));
    } catch (e) { if (!NOTHING.test(e.message)) st.failed = e.message; } // Milestone's error for "nothing took a login" is no failure: nothing was found
    if (mine !== expressRun) return;
    st.scanning = false;
    markSame();
    fill(scanBox, st.failed ? h('ak-banner', { kind: 'bad' }, st.failed) : st.rows.length ? [tableHead(), st.rows.map(scanRow)]
      : h('ak-empty', { heading: 'Nothing found', text: 'No hardware on the network of the recording server took one of the logins.' }));
    paintScan();
  }
  const detect = () => { st.fresh = false; say(''); return express() ? expressScan() : startScan(); };

  // ----- 6 add: one at a time, each sent once
  const addBox = h('div', { class: 'wiz-table' });
  async function addAll() {
    const rows = tickedRows();
    st.busy = true;
    const line = (r) => {
      const el = h('div', { class: 'wiz-row add' }, h('span', { class: 'wiz-addr' }, plainAddress(r.address)), h('span', { class: 'sec' }, driverName(r.driverId)),
        h('span', { class: 'wiz-state' }, r.add === 'adding' ? h('ak-spinner', { label: 'Adding' }) : r.add === 'added' ? [h('span', { class: 'badge on' }, 'Added'), h('span', {}, r.made.name)]
          : r.add === 'failed' ? h('span', { class: 'bad' }, r.said) : h('span', { class: 'sec' }, 'Waiting')));
      if (r.addEl?.isConnected) r.addEl.replaceWith(el);
      r.addEl = el;
      return el;
    };
    fill(addBox, rows.map(line));
    foot();
    for (const r of rows) {
      if (st.closed) break; // the dialog is gone: nothing more is sent that nobody would see
      r.add = 'adding';
      r.sent = 'tried'; // whatever comes of it, this address is not sent again from here
      line(r);
      try {
        const made = await post(`recorders/${encodeURIComponent(recorderId)}/hardware`, { address: r.address, https: scheme.value === 'https', driverId: r.driverId, ...r.login });
        r.made = { id: made.id, name: made.name || plainAddress(r.address), devices: made.devices || {}, address: plainAddress(r.address) };
        r.add = 'added';
        r.sent = 'added';
        st.added.push(r.made);
      } catch (e) {
        r.add = 'failed';
        r.said = e.message;
      }
      line(r);
    }
    st.busy = false;
    const failed = rows.length - rows.filter((r) => r.add === 'added').length;
    say(failed && st.added.length ? `${failed} of ${rows.length} could not be added. Nothing was sent twice: look in Management Client before trying those addresses again.` : failed ? 'Nothing was added. Nothing was sent twice: go back and scan the address again, which says whether it is on the recording server now.' : '');
    foot();
  }

  // ----- 7 enable and name: a table as Management Client has it, a tick box and a name per hardware and per device
  const nameBox = h('div', { class: 'wiz-names' });
  const KINDS_HERE = [{ kind: 'hardware', title: 'Hardware', one: 'hardware' }, ...DEVICE_KINDS];
  function buildNames() {
    st.named = true;
    const boxes = (kind) => st.added.flatMap((a) => (kind === 'hardware' ? [a.enable] : a.devs.filter((d) => d.kind === kind).map((d) => d.check)));
    const heads = new Map(); // kind -> the tick box of its column
    const followHeads = () => { for (const [kind, c] of heads) c.checked = boxes(kind).every((b) => b.checked); };
    const sections = st.added.map((a) => {
      a.nameField = labelled(h('ak-field', { value: a.name, maxlength: NAME_AT_MOST }), `Name of the hardware at ${a.address}`);
      a.enable = h('ak-check', { checked: true, label: `Enable hardware ${a.name}`, 'data-tip': 'Enabled' });
      a.devs = [];
      let was = a.name;
      // The devices are named after the hardware: those that still are follow a new name. An emptied
      // field changes nothing: `was` stays the last name that was not empty, so that the name typed
      // next takes its place in the devices.
      a.nameField.addEventListener('input', () => {
        const now = a.nameField.value;
        if (!now.trim()) return;
        for (const d of a.devs) if (was && d.field.value.startsWith(was)) d.field.value = (now + d.field.value.slice(was.length)).slice(0, NAME_AT_MOST);
        was = now;
      });
      const rows = DEVICE_KINDS.flatMap((k) => [...(a.devices[k.kind] || [])].sort((x, y) => (x.channel ?? 0) - (y.channel ?? 0) || byNameOf(x, y)).map((d, i, list) => {
        const dev = { kind: k.kind, id: d.id, original: d.name || '', check: h('ak-check', { checked: k.kind === 'cameras', label: `Enable ${d.name}`, 'data-tip': 'Enabled' }), field: labelled(h('ak-field', { value: d.name || '', maxlength: NAME_AT_MOST }), `Name of ${d.name || k.one}`) };
        a.devs.push(dev);
        return h('div', { class: 'wiz-nrow', role: 'row' }, h('span', { class: 'wiz-tick', role: 'cell' }, dev.check), h('span', { class: 'wiz-kind', role: 'cell' }, icon(k.icon, 'go'), `${k.one[0].toUpperCase()}${k.one.slice(1)}${list.length > 1 ? ` ${i + 1}` : ''}`), h('span', { role: 'cell' }, dev.field));
      }));
      return h('div', { class: 'wiz-ngroup', role: 'rowgroup' },
        h('div', { class: 'wiz-nrow top', role: 'row' }, h('span', { class: 'wiz-tick', role: 'cell' }, a.enable), h('span', { class: 'wiz-kind', role: 'cell' }, icon('chip', 'go'), h('span', {}, 'Hardware', h('span', { class: 'sub' }, a.address))), h('span', { role: 'cell' }, a.nameField)),
        rows);
    });
    // Above the table: one tick box per kind that is there, for all of its column.
    const head = KINDS_HERE.filter((k) => boxes(k.kind).length).map((k) => {
      const c = h('ak-check', { checked: boxes(k.kind).every((b) => b.checked) }, k.title);
      c.addEventListener('change', (e) => { if (e.target !== c) return; for (const b of boxes(k.kind)) b.checked = c.checked; });
      heads.set(k.kind, c);
      return c;
    });
    const table = h('div', { class: 'wiz-ntable', role: 'table', 'aria-label': 'New hardware and its devices' }, h('div', { class: 'wiz-nrow head', role: 'row' }, h('span', {}, 'Enabled'), h('span', {}, ''), h('span', {}, 'Name')), sections);
    table.addEventListener('change', followHeads);
    fill(nameBox, h('div', { class: 'wiz-nhead' }, h('span', { class: 'sec' }, 'Enable all'), head), table);
  }
  const chosenDevices = (kind) => st.added.flatMap((a) => a.devs.filter((d) => d.kind === kind && d.check.checked));

  // ----- 8 groups
  const groupBox = h('div', { class: 'wiz-part' });
  async function buildGroups() {
    const kinds = DEVICE_KINDS.filter((k) => chosenDevices(k.kind).length);
    for (const k of [...st.choice.keys()]) if (!kinds.some((x) => x.kind === k)) st.choice.delete(k);
    if (!kinds.length) { fill(groupBox, h('ak-empty', { heading: 'No device is ticked' })); return; }
    fill(groupBox, h('ak-empty', { kind: 'loading', heading: 'Reading the groups' }));
    st.busy = true;
    foot();
    await Promise.all(kinds.map((k) => loadGroups(k.kind)));
    st.busy = false;
    fill(groupBox, kinds.map((k) => {
      const n = chosenDevices(k.kind).length;
      const c = st.choice.get(k.kind) || { select: null, name: null };
      st.choice.set(k.kind, c);
      const before = c.select?.value || '';
      c.select = h('ak-select', { label: k.title, value: before, class: 'grow' });
      c.select.options = [{ value: '', label: 'Do not add to a group' }, { value: '+', label: 'New group…' }, ...groupList(k.kind).map((x) => ({ value: x.group.id, label: x.path }))];
      if (![...c.select.options].some((o) => o.value === before)) c.select.value = '';
      c.name = c.name || h('ak-field', { label: 'Name of the new group', maxlength: GROUP_NAME_AT_MOST, class: 'grow' });
      const said = h('p', { class: 'hint' });
      const follow1 = () => {
        c.name.hidden = c.select.value !== '+';
        const g = findGroup(k.kind, c.select.value)?.group;
        said.textContent = g && g.devices.length + n >= GROUP_LIMIT ? `The group then has ${g.devices.length + n} devices: Milestone advises fewer than ${GROUP_LIMIT}.` : groupsError(k.kind);
      };
      c.select.addEventListener('change', (e) => { if (e.target === c.select) follow1(); });
      follow1();
      return [h('div', { class: 'wiz-dev' }, c.select, c.name), said];
    }));
    foot();
  }

  // ----- 9 finish
  const endBox = h('div', { class: 'wiz-part' });
  async function finish() {
    st.busy = true;
    foot();
    const jobs = [];
    const job = (text, work) => jobs.push({ text, work });
    for (const a of st.added) {
      const name = a.nameField.value.trim();
      const body = { ...(name !== a.name ? { name } : {}), ...(a.enable.checked ? { enabled: true } : {}) };
      a.final = name;
      if (Object.keys(body).length) job(`“${name}”`, () => put(`hardware/${a.id}`, body));
      for (const d of a.devs) {
        const dn = d.field.value.trim();
        const db = { ...(dn !== d.original ? { name: dn } : {}), ...(d.check.checked ? { enabled: true } : {}) };
        d.final = dn;
        if (Object.keys(db).length) job(`“${dn}”`, () => put(`devices/${d.kind}/${d.id}`, db));
      }
    }
    const grouped = [];
    for (const [kind, c] of st.choice) {
      const ids = chosenDevices(kind).map((d) => d.id);
      const pick = c.select.value;
      if (!pick || !ids.length) continue;
      const title = pick === '+' ? c.name.value.trim() : findGroup(kind, pick)?.group.name || 'the group';
      job(`${count(kind, ids.length)} into “${title}”`, async () => {
        const id = pick === '+' ? (await post(`devicegroups/${kind}`, { name: title })).id : pick;
        await post(`devicegroups/${kind}/${id}/members`, { ids });
        grouped.push(`${count(kind, ids.length)} in “${title}”`);
      });
    }
    const bar = h('ak-progress', { label: 'Applying', value: 0 });
    const line = h('p', { class: 'hint center' }, 'Applying');
    fill(endBox, h('div', { class: 'loading' }, bar, line));
    const failed = [];
    for (let i = 0; i < jobs.length; i++) {
      line.textContent = `${i + 1} of ${jobs.length} · ${jobs[i].text}`;
      try { await jobs[i].work(); } catch (e) { failed.push(`${jobs[i].text}: ${e.message}`); }
      bar.value = Math.round(((i + 1) / jobs.length) * 100);
    }
    // What was switched on is shown as starting from the first moment the tree has it, until its recording server runs it.
    starting(st.added.filter((a) => a.enable.checked).flatMap((a) => a.devs.filter((d) => d.kind === 'cameras' && d.check.checked).map((d) => ({ id: d.id, name: d.final, hardware: a.id }))));
    line.textContent = 'Reading the tree…';
    await hardwareChanged(() => st.added.every((a) => hardwareById(a.id)));
    st.busy = false;
    st.done = true;
    fill(endBox,
      failed.length ? h('ak-banner', { kind: 'warn' }, `${plural(failed.length, 'change')} could not be applied. The hardware is in Milestone; set the rest on its page.`) : h('ak-banner', { kind: 'ok' }, `${st.added.length === 1 ? 'The hardware is' : `${st.added.length} hardware are`} in Milestone on ${recorder}.`),
      failed.length ? h('div', { class: 'group' }, failed.map((f) => h('div', { class: 'row' }, h('span', { class: 'grow bad' }, f)))) : null,
      h('div', { class: 'cap' }, 'New hardware'),
      h('div', { class: 'group' }, st.added.map((a) => {
          return h('button', { class: 'row', type: 'button', onclick: () => { d.close(); go(`status/recorder:${recorderId}/hw:${a.id}`); } },
          h('span', { class: 'cut start' }, icon('chip', 'go')),
          h('span', { class: 'grow' }, h('span', { class: 'title' }, a.final), h('span', { class: 'sub' }, a.address)), arrow());
      })),
      grouped.length ? h('p', { class: 'sec' }, `In groups: ${grouped.join(', ')}.`) : null);
    foot();
  }

  // ----- the dialog around the steps
  const licences = licenceNote(); // how many device licences are free, said before anything is added
  const panels = [
    [how],
    [scheme, logins.map((l) => h('div', { class: 'wiz-two' }, l.user, l.pass))],
    [mode, autoBox, oneBox],
    [manualBox, rangeBox],
    [h('div', { class: 'picker-bar' }, scanSaid, againButton, stopButton), scanBox],
    [addBox],
    [nameBox],
    [groupBox],
    [endBox],
  ].map((kids, i) => h('div', { class: 'wiz-panel', hidden: i !== 0 }, kids));
  // Whatever is changed before the detection makes it run again.
  for (const p of panels.slice(0, S_DETECT)) for (const type of ['input', 'change']) p.addEventListener(type, () => { st.fresh = true; });
  panels[S_LOGINS].addEventListener('input', () => foot()); // Next only with a user name
  const steps = h('ol', { class: 'wiz-steps', 'aria-label': 'Steps' }, STEPS.map((s, i) => h('li', {}, h('b', {}, String(i + 1)), h('span', {}, s))));
  const cancel = h('button', { slot: 'foot', class: 'pill at-start', type: 'button' }, 'Cancel');
  const back = h('button', { slot: 'foot', class: 'pill', type: 'button' }, 'Back');
  const next = h('button', { slot: 'foot', class: 'pill primary', type: 'button' }, 'Next');
  const d = h('ak-dialog', { label: `Add hardware to ${recorder}`, class: 'wiz', fixed: true }, h('div', { class: 'wiz-top' }, steps, licences.el), panels, error, cancel, back, next);
  /** Express has no step for drivers and none for addresses. */
  const skipped = (i) => express() && (i === S_DRIVERS || i === S_ADDRESSES);

  /** The buttons at the bottom follow the step and what is in work. */
  function foot() {
    const s = st.step;
    [...steps.children].forEach((li, i) => { li.className = skipped(i) ? 'skip' : i < s || st.done ? 'done' : i === s ? 'now' : ''; if (i === s) li.setAttribute('aria-current', 'step'); else li.removeAttribute('aria-current'); });
    panels.forEach((p, i) => { p.hidden = i !== s; });
    const n = tickedRows().length;
    const atWork = st.busy || st.stepping || st.scanning;
    // Back as far as nothing was added: after that only between the names and the groups.
    back.hidden = !((s >= S_LOGINS && s <= S_DETECT) || (s === S_ADD && !st.added.length) || s === S_GROUPS);
    back.disabled = atWork;
    steps.hidden = checked(); // that dialog has its own steps
    next.hidden = s === S_FINISH && !st.done;
    next.textContent = (s === S_LOGINS && express()) ? 'Detect hardware' : s === S_ADDRESSES ? 'Scan' : s === S_DETECT ? (n ? `Add ${n} hardware to Milestone` : 'Add hardware') : s === S_GROUPS ? 'Finish' : s === S_FINISH ? 'Close' : 'Next';
    next.disabled = st.busy || st.stepping || (s === S_LOGINS && !typed().length) || (s === S_DETECT && (st.scanning || !n)) || (s === S_ADD && !st.added.length);
    // The button that started something turns until it is over.
    next.classList.toggle('busy', st.busy && (s === S_ADD || s === S_GROUPS));
    cancel.hidden = st.done;
    cancel.disabled = st.busy || st.stepping;
    cancel.textContent = st.added.length ? 'Close' : 'Cancel';
  }
  const show = (step) => { st.step = step; foot(); setTimeout(() => panels[st.step].querySelector('ak-field:not([hidden]) input, textarea')?.focus(), 50); }; // the first field of the step, the search of a list

  next.addEventListener('click', async () => {
    // One press at a time: "Finish" asks about a group name before anything is busy, and a second
    // press (a double click, Enter held down) would apply everything twice.
    if (st.stepping || st.busy) return;
    st.stepping = true;
    say('');
    try {
      const s = st.step;
      /** On to the detection: it runs when it never did, or when something before it was changed since. */
      const toDetect = () => { const again = st.fresh || (!st.rows.length && !st.failed); st.step = S_DETECT; foot(); licences.again(); if (again) detect(); };
      if (s === S_METHOD && checked()) {
        d.dataset.left = '1';
        d.close();
        addWithCheck(method, { recorderId, recorder, drivers });
      } else if (s === S_METHOD) show(S_LOGINS);
      else if (s === S_LOGINS) {
        if (!attempts().length) stop('Type at least one user name.');
        if (express()) toDetect(); else show(S_DRIVERS);
      } else if (s === S_DRIVERS) {
        if (mode.value === 'auto' && !ticked.size) stop('Tick at least one driver family, or choose one driver.');
        if (mode.value === 'one' && !drivers.some((x) => x.id === one)) stop('Choose the driver.');
        show(S_ADDRESSES);
      } else if (s === S_ADDRESSES) { addresses(); toDetect(); }
      else if (s === S_DETECT) { st.step = S_ADD; foot(); await addAll(); }
      else if (s === S_ADD) { if (!st.named) buildNames(); show(S_NAMES); }
      else if (s === S_NAMES) {
        for (const a of st.added) { if (!a.nameField.value.trim()) stop('Every hardware needs a name.'); if (a.devs.some((x) => !x.field.value.trim())) stop('Every device needs a name.'); }
        // More cameras ticked than device licences are free: said before anything is enabled.
        const cams = st.added.filter((a) => a.enable.checked).flatMap((a) => a.devs.filter((x) => x.kind === 'cameras' && x.check.checked)).length;
        let free = null;
        try { const f = await get('licenses/devices'); if (f.known && Number.isFinite(f.free)) free = f.free; } catch { /* not known: nothing to warn about */ }
        if (free !== null && cams > free && !(await confirmDialog(`${plural(free, 'device licence')} ${free === 1 ? 'is' : 'are'} free; ${plural(cams, 'camera')} ${cams === 1 ? 'is' : 'are'} ticked. The others will not record until licences are added.`,
          { title: 'More cameras than free licences', ok: 'Go on', cancel: 'Back' }))) return;
        st.step = S_GROUPS;
        foot();
        await buildGroups();
      } else if (s === S_GROUPS) {
        for (const [kind, c] of st.choice) if (c.select.value === '+' && !c.name.value.trim()) stop(`Give the new group for the ${kindOf(kind).title.toLowerCase()} a name.`);
        for (const [kind, c] of st.choice) if (c.select.value === '+' && !(await sameNameOk(kind, '', c.name.value.trim()))) return;
        st.step = S_FINISH;
        foot();
        await finish();
      } else if (s === S_FINISH) d.close();
    } catch (e) { say(e.message); } finally { st.stepping = false; foot(); keepFocus(next); }
  });
  back.addEventListener('click', () => {
    if (st.stepping || st.busy || st.scanning) return;
    say('');
    // From the detection Express goes back to the logins: it has no drivers and no addresses to choose.
    st.step = st.step === S_DETECT && express() ? S_LOGINS : st.step - 1;
    foot();
  });
  cancel.addEventListener('click', async () => {
    if (st.stepping || st.busy) return;
    if (st.scanning) st.stopped = true;
    // What was added stays in Milestone: say so before the dialog goes.
    if (st.added.length && !(await confirmDialog(`${st.added.map((a) => `“${a.name}”`).join(', ')} ${st.added.length === 1 ? 'is' : 'are'} in Milestone already and ${st.added.length === 1 ? 'stays' : 'stay'} there as Milestone created ${st.added.length === 1 ? 'it' : 'them'}: disabled, with these names, in no group. Nothing more is set from here.`,
      { title: 'Close before the last steps?', ok: 'Close', cancel: 'Go on' }))) return;
    d.close();
  });
  // The dialog closes by its own buttons only. A second Escape would close a dialog that refused the first: the key is taken here.
  d.addEventListener('keydown', (e) => { if (e.key === 'Escape') e.preventDefault(); });
  d.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.target.closest('input') && e.target.type !== 'search' && e.target.type !== 'checkbox' && !e.target.closest('[role="searchbox"]') && !next.disabled && !next.hidden) { e.preventDefault(); next.click(); }
  });
  d.addEventListener('close', (e) => {
    if (e.target !== d || d.querySelector('dialog')?.open) return;
    st.stopped = true;
    st.closed = true;
    d.dataset.left = '1';
    for (const l of logins) l.pass.value = ''; // nothing of the logins outlives the dialog
    if (st.added.length && !st.done) { toast(`${plural(st.added.length, 'hardware', 'hardware')} added to Milestone, disabled as Milestone created ${st.added.length === 1 ? 'it' : 'them'}.`, { kind: 'warn' }); hardwareChanged(() => st.added.every((a) => hardwareById(a.id))); }
    setTimeout(() => d.remove(), 400);
  });
  document.body.append(d);
  foot();
  d.open();
}
