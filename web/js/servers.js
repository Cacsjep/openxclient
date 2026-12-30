// "Servers": the settings of a recording server beside its cameras (Info, Storage, Failover,
// Multicast, Network), the failover servers and their groups, and the mobile servers. The fields
// are those of a camera's page (sheet.js, device.js): edited in place, kept until "Save". What deletes
// recordings (a smaller storage) is asked about first; what Milestone refuses is said as it says it.
import { h, fill, ic, bytes, bitrate, plural, toast, matches, icon, arrow, byNameOf, findToggle, clock, minutes, when } from './util.js';
import { get, post, put, del } from './api.js';
import { formDialog, confirmDialog, working, progressDialog, menuAt, isMenuKey, said, shareBar, sortable } from './ui.js';
import { go } from './nav.js';
import { S, can, onReset, sameId } from './state.js';
import { poll, settle, keeps, lastStatus, camerasIn } from './status.js';
import { stateOfDevices, recorderActions } from './devadmin.js';
import { chosen, rowsOf, section, cards, fact, pair, facts, copyId, shownId, yes, day, DURING } from './sheet.js';
import { pane, split, NAME_AT_MOST } from './device.js';

// ---------- what the tree shows under "Failover servers" and "Mobile servers": read every half minute

let data = null; // { failover: { groups: [{ id, name, description, servers }], ungrouped }, mobile: [{ id, name, address, answers }] }
let sign = '';
let changed = () => {};
let timer = null;

export const serversData = () => data;
/** The shell says what is painted again when the servers changed. */
export function whenServersChange(fn) { changed = fn; }
export async function rereadServers() {
  const mine = ++asked;
  try {
    const next = await get('servers');
    if (mine !== asked) return data; // a later reading counts (after a change), or it was read for the user before
    const now = JSON.stringify(next);
    if (now !== sign) { sign = now; data = next; changed(); }
  } catch { /* the next round shows it */ }
  return data;
}
/** Starts keeping them current. Safe to call again. */
let watching = 0; // grows with every start and stop: a round of an earlier watch ends
export function watchServers() {
  clearTimeout(timer);
  const mine = ++watching;
  // Whether a server answers is asked in the background: while that is not known yet, soon again (not of one
  // without an address, which the service never asks: `asked` false).
  const unknown = () => [...(data?.failover?.groups || []).flatMap((g) => g.servers), ...(data?.failover?.ungrouped || []), ...(data?.mobile || [])].some((x) => x.enabled !== false && x.asked !== false && x.answers == null);
  const round = async () => { if (!document.hidden) await rereadServers(); if (mine === watching) timer = setTimeout(round, data && !unknown() ? 30000 : 5000); };
  round();
}
/** Ends it: while the Viewing mode is on the screen, and when nobody is signed in. */
export function stopServers() { watching++; clearTimeout(timer); }
let asked = 0;
onReset(() => { asked++; stopServers(); data = null; sign = ''; });
export const failoverGroupOf = (serverId) => data?.failover?.groups?.find((g) => g.servers.some((s) => sameId(s.id, serverId)));
/** The failover server that stands in for a recording server now, or nothing. */
export const standInFor = (recorderId) => [...(data?.failover?.groups || []).flatMap((g) => g.servers), ...(data?.failover?.ungrouped || [])]
  .find((s) => (s.standsInFor || []).some((r) => sameId(r.id, recorderId)));
/** How a failover or mobile server is, for its icon: [tone, why]. A failover server is asked at its failover service; one that
 * stands in for a recording server is at work (blue), not in trouble: the recording server it covers has the warning. */
export const reachOf = (s) => (s.enabled === false ? ['off', 'Disabled'] : s.standsInFor?.length ? ['work', `Stands in for ${s.standsInFor.map((r) => r.name).join(', ')}`] : s.answers === true ? ['ok', 'Answers'] : s.answers === false ? ['bad', 'Does not answer'] : ['', '']);

// ---------- pieces

const NO_GROUP = 'failoverGroups/00000000-0000-0000-0000-000000000000';
const F = 'recordingServerFailovers';
const M = 'recordingServerMulticasts';
/** How full a storage is, as a bar: in colour only when something is wrong, and then its words stand beside it. */
const fullBar = (percent, tone, inUse, free) => shareBar([[percent, tone || 'fill', 'Used', inUse], [Math.max(0, 100 - percent), '', 'Free', free]]);
const used = (v) => !!v && v !== NO_GROUP;
const hint = (text) => h('p', { class: 'hint' }, text);
const gb = (mb) => Math.round((mb / 1024) * 100) / 100;
/** Minutes as a number and its unit: 4320 is 3 days, 90 is 90 minutes. */
const span = (m) => (m % 1440 === 0 ? [m / 1440, 1440] : m % 60 === 0 ? [m / 60, 60] : [m, 1]);

// ---------- one recording server: its settings beside its cameras

const RECORDER_TABS = [['info', 'Info'], ['storage', 'Storage'], ['failover', 'Failover'], ['multicast', 'Multicast'], ['network', 'Network']];
const PORT = { MinValue: 1, MaxValue: 65535, whole: true };
const PUBLIC = [['Network', 'Public address', 'publicAccessEnabled', 'Enable public access'], ['Network', 'Public address', 'publicWebserverHostName', 'Public address', { maxLength: 255, tip: 'A host name or an IP address, without http://' }],
  ['Network', 'Public address', 'publicWebserverPort', 'Public port', { MinValue: 0, MaxValue: 65535, whole: true }]];
const SOURCE = ['Multicast', 'Multicast', 'multicastServerAddress', 'Source IP address', { maxLength: 45, tip: '0.0.0.0: the default network card' }];
const STOP_TEXT = 'Stop the recording server if a recording storage is unavailable';
const RECORDER_FIELDS = [['Info', 'General', 'name', 'Name', { maxLength: NAME_AT_MOST }], ['Info', 'General', 'description', 'Description', { maxLength: 400 }],
  ['Storage', 'Storage', 'shutdownOnStorageFailure', STOP_TEXT], SOURCE, ...PUBLIC];
const FAILOVER_FIELDS = [['Failover', 'Failover groups', 'primaryFailoverGroup', 'Primary failover group'], ['Failover', 'Failover groups', 'secondaryFailoverGroup', 'Secondary failover group'],
  ['Failover', 'Hot standby', 'hotStandby', 'Hot standby server'], ['Failover', 'Port', 'failoverPort', 'Failover service communication port (TCP)', PORT]];
const MULTICAST_FIELDS = [['Multicast', 'Multicast', 'enabled', 'Multicast'], ['Multicast', 'Address range', 'iPAddressStart', 'First address', { maxLength: 45, MinValue: undefined, MaxValue: undefined, tip: '224.0.0.0 to 239.255.255.255' }],
  ['Multicast', 'Address range', 'iPAddressEnd', 'Last address', { maxLength: 45, MinValue: undefined, MaxValue: undefined }], ['Multicast', 'Port range', 'portRangeStart', 'First port', PORT], ['Multicast', 'Port range', 'portRangeEnd', 'Last port', PORT],
  ['Multicast', 'Datagrams', 'MTU', 'MTU', { valueType: 'int', MinValue: 68, MaxValue: 65535 }], ['Multicast', 'Datagrams', 'TTL', 'TTL', { valueType: 'int', MinValue: 0, MaxValue: 255 }]];
const DEVICE_WORD = { cameras: 'Camera', microphones: 'Microphone', speakers: 'Speaker', metadata: 'Metadata' };

const recorderEntries = (cfg) => {
  const d = cfg.definitions || {};
  return [...chosen(RECORDER_FIELDS, 'recorder', cfg.recorder, d.recorder), ...chosen(FAILOVER_FIELDS, F, cfg[F]?.[0], d[F]?.[0]), ...chosen(MULTICAST_FIELDS, M, cfg[M]?.[0], d[M]?.[0])];
};

/** The largest size and the retention time of a storage or an archive, as fields; `read()` gives { mb, minutes } or throws what is wrong. */
function limitFields(s, days) {
  const [n, unit] = span(s?.retainMinutes ?? days * 1440);
  const size = h('ak-field', { type: 'number', label: 'Largest size (GB)', value: String(s ? gb(s.maxSize) : 100), min: '0.01', step: 'any' });
  const keep = h('ak-field', { type: 'number', label: 'Retention time', value: String(n), min: '1', step: '1' });
  const per = h('ak-select', { value: String(unit), 'aria-label': 'Unit of the retention time' }, [['1440', 'days'], ['60', 'hours'], ...(unit === 1 ? [['1', 'minutes']] : [])].map(([v, t]) => h('option', { value: v }, t)));
  return { els: [size, h('div', { class: 'srv-pair' }, keep, per)], read() {
    const mb = s && Number(size.value) === gb(s.maxSize) ? s.maxSize : Math.round(Number(size.value) * 1024);
    const time = Math.round(Number(keep.value) * Number(per.value));
    if (!(mb >= 1)) throw new Error('Type the largest size in gigabytes.');
    if (!(time >= 1) || !Number.isInteger(Number(keep.value))) throw new Error('Type the retention time as a whole number.');
    return { mb, minutes: time };
  } };
}

/** Sends what may cost recordings: `send({})`, and when the service names a consequence again with a yes to it. False: the answer was no. */
async function askedFirst(send, o) {
  try { await send({}); return true; } catch (e) {
    if (!e.body?.needsConfirm) throw e;
    return confirmDialog(e.message, { danger: true, ...o, run: () => send({ confirm: true }) });
  }
}

/** The dialog of a storage: a new one on the recording server `recorderId`, or `s` to change. Answers whether it was saved. */
async function storageDialog(recorderId, s, reload) {
  const limits = limitFields(s, 7);
  const name = h('ak-field', { label: 'Name', value: s?.name || '', maxlength: NAME_AT_MOST });
  const text = h('ak-field', { label: 'Description', value: s?.description || '', maxlength: 400 });
  const path = pathField('D:\\Recordings', 'storage');
  const how = await formDialog({ title: s ? `Storage “${s.name}”` : 'Add storage', body: [name, s ? text : path, limits.els],
    primary: { label: s ? 'Save' : 'Add storage', async run() {
      if (!name.value.trim()) throw new Error('Type a name.');
      const { mb, minutes: time } = limits.read();
      if (!s) {
        if (!path.value.trim()) throw new Error('Type the path of the folder.');
        await post(`recorders/${recorderId}/storages`, { name: name.value.trim(), diskPath: path.value.trim(), maxSize: mb, retainMinutes: time });
      } else {
        const asked = {};
        if (name.value.trim() !== s.name) asked.name = name.value.trim();
        if (text.value.trim() !== (s.description || '')) asked.description = text.value.trim();
        if (mb !== s.maxSize) asked.maxSize = mb;
        if (time !== s.retainMinutes) asked.retainMinutes = time;
        if (!Object.keys(asked).length) return undefined;
        // Less room or less time deletes recordings: only after a second, explicit yes that names it.
        if (!await askedFirst((yes) => put(`storages/${s.id}`, { ...asked, ...yes }), { title: `Reduce “${s.name}”?`, ok: 'Reduce and delete what no longer fits' })) return false;
      }
      await reload();
      return undefined;
    } } });
  return how === 'saved';
}

const pathField = (example, what) => h('ak-field', { label: 'Path on the recording server', placeholder: example, 'data-tip': `A folder with its drive, or a network folder like \\\\server\\share\\folder. Milestone makes a folder for the ${what} in it.` });
/** Seconds of the day as "HH:MM". */
const hhmm = (s) => `${String(Math.floor(s / 3600)).padStart(2, '0')}:${String(Math.floor((s % 3600) / 60)).padStart(2, '0')}`;
/** When an archive is filled, in words. */
const runs = (s) => (!s ? 'Schedule of the Management Client' : s.at !== undefined ? `Every day at ${clock(hhmm(s.at))}` : `Every ${s.every === 1 ? 'hour' : `${s.every} hours`}, ${clock(hhmm(s.from))} to ${clock(hhmm(s.to))}`);

/** The dialog of an archive: a new one of the storage `st`, or `a` to change. */
function archiveDialog(st, a, reload) {
  const last = st.archives.at(-1) || st;
  const limits = limitFields(a, Math.ceil((last.retainMinutes || 1440) / 1440) * 2);
  const name = h('ak-field', { label: 'Name', value: a?.name || '', maxlength: NAME_AT_MOST });
  const text = h('ak-field', { label: 'Description', value: a?.description || '', maxlength: 400 });
  const path = pathField('D:\\Archive', 'archive');
  // A weekly or monthly schedule is made in the Management Client: shown as that, and kept until another is chosen.
  const was = a ? a.schedule : { at: 0 };
  const how = h('ak-select', { label: 'Schedule', value: !was ? 'kept' : was.at !== undefined ? 'once' : 'hours' }, [['once', 'Once a day'], ['hours', 'Several times a day'], ...(was ? [] : [['kept', 'As set in the Management Client']])].map(([v, t]) => h('option', { value: v }, t)));
  const time = (label, seconds) => h('ak-date', { type: 'time', label, value: hhmm(seconds) });
  const at = time('At', was?.at ?? 0);
  const every = h('ak-field', { type: 'number', label: 'Every (hours)', value: String(was?.every ?? 4), min: '1', max: '23', step: '1' });
  const [from, to] = [time('From', was?.from ?? 0), time('To', was?.to ?? 86340)];
  const reduce = h('ak-check', { checked: a && a.frames !== null ? true : null }, 'Reduce the frame rate');
  const frames = h('ak-field', { type: 'number', label: 'Pictures a second', value: String(a?.frames ?? 5), min: '0.00028', max: '100', step: 'any' });
  const hours = h('div', { class: 'srv-times' }, every, from, to);
  const follow = () => { at.hidden = how.value !== 'once'; hours.hidden = how.value !== 'hours'; frames.hidden = !reduce.checked; };
  how.addEventListener('change', follow);
  reduce.addEventListener('change', follow);
  follow();
  // The seconds Milestone keeps stay while the time shown is not changed ("23:59" is 86399).
  const seconds = (el, old) => (old !== undefined && el.value === hhmm(old) ? old : minutes(el.value) * 60 + (el === to && el.value === '23:59' ? 59 : 0));
  const schedule = () => {
    if (how.value === 'once') return { at: seconds(at, was?.at) };
    if (!Number.isInteger(Number(every.value)) || !(Number(every.value) >= 1)) throw new Error('Type the hours between two runs as a whole number.');
    return { every: Number(every.value), from: seconds(from, was?.from), to: seconds(to, was?.to) };
  };
  return formDialog({ title: a ? `Archive “${a.name}”` : `Add archive to “${st.name}”`, body: [name, a ? text : path, limits.els, how, at, hours, reduce, frames],
    primary: { label: a ? 'Save' : 'Add archive', async run() {
      if (!name.value.trim()) throw new Error('Type a name.');
      const { mb, minutes: keep } = limits.read();
      const rate = reduce.checked ? Number(frames.value) : null;
      if (rate !== null && !(rate > 0)) throw new Error('Type how many pictures a second are kept.');
      if (!a) {
        if (!path.value.trim()) throw new Error('Type the path of the folder.');
        const asked = { name: name.value.trim(), diskPath: path.value.trim(), maxSize: mb, retainMinutes: keep, frames: rate, schedule: schedule() };
        try {
          if (!await askedFirst((yes) => post(`storages/${st.id}/archives`, { ...asked, ...yes }), { title: 'Reduce the frame rate?', ok: 'Add archive' })) return false;
        } catch (e) {
          // It exists, without its schedule: pressed again, it would be made a second time.
          if (!e.body?.made) throw e;
          toast(e.message, { kind: 'bad' });
          await reload();
          return undefined;
        }
        toast(`Added archive “${asked.name}”`, { kind: 'ok' });
      } else {
        const asked = {};
        if (name.value.trim() !== a.name) asked.name = name.value.trim();
        if (text.value.trim() !== (a.description || '')) asked.description = text.value.trim();
        if (mb !== a.maxSize) asked.maxSize = mb;
        if (keep !== a.retainMinutes) asked.retainMinutes = keep;
        if (rate !== a.frames) asked.frames = rate;
        if (how.value !== 'kept') { const s = schedule(); if (JSON.stringify(s) !== JSON.stringify(was)) asked.schedule = s; }
        if (!Object.keys(asked).length) return undefined;
        if (!await askedFirst((yes) => put(`archives/${a.id}`, { ...asked, ...yes }), { title: `Change “${a.name}”?`, ok: 'Change archive' })) return false;
        toast(`Saved archive “${asked.name || a.name}”`, { kind: 'ok' });
      }
      await reload();
      return undefined;
    } } });
}

async function deleteArchive(a, reload) {
  try {
    if (!await askedFirst(async (yes) => { await del(`archives/${a.id}`, yes); await reload(); }, { title: `Delete archive “${a.name}”?`, ok: 'Delete archive' })) return;
    toast(`Deleted archive “${a.name}”`, { kind: 'ok' });
  } catch (e) { toast(e.message, { kind: 'bad' }); }
}

/** Sends a task that works on the recordings (a move, the encryption) after the service asked, and says how it went. */
async function onRecordings(path, asked, how, told, reload) {
  let answer = null;
  if (!await askedFirst(async (yes) => { answer = await post(path, { ...asked, ...yes }); }, how)) return false;
  await reload();
  toast(answer?.running ? `${how.title.replace(/[?]$/, '')}: Milestone is at it. Activity says how it ended.` : told, { kind: 'ok' });
  return undefined;
}

/** Another folder for the storage or the archive `s`. */
function moveDialog(s, what, reload) {
  const path = h('ak-field', { label: 'New path on the recording server', value: s.diskPath, 'data-tip': 'A folder with its drive, or a network folder like \\\\server\\share\\folder.' });
  return formDialog({ title: `Move ${what} “${s.name}”`, body: [h('p', { class: 'sec' }, `It is in ${s.diskPath} now. Its recordings move along.`), path],
    primary: { label: 'Move…', async run() {
      if (!path.value.trim()) throw new Error('Type the path of the folder.');
      return onRecordings(`${what}s/${s.id}/move`, { diskPath: path.value.trim() }, { title: `Move “${s.name}”?`, ok: `Move ${what}` }, `Moved “${s.name}”`, reload);
    } } });
}

const isEncrypted = (s) => !!s.encryptionMethod && s.encryptionMethod !== 'None';
const secretField = (label, fresh) => h('ak-field', { type: 'password', label, autocomplete: fresh ? 'new-password' : 'off', maxlength: 128 });
/** The encryption of the storage `s`: `what` is encrypt, method, password or remove. */
function encryptionDialog(s, what, reload) {
  const fresh = what === 'encrypt' || what === 'password';
  const now = what === 'encrypt' ? null : secretField('Password of the encryption');
  const pass = fresh ? secretField(what === 'encrypt' ? 'Password' : 'New password', true) : null;
  const again = fresh ? secretField('Repeat the password', true) : null;
  const kept = fresh ? h('ak-check', {}, 'I have written down the password') : null;
  const method = what === 'encrypt' || what === 'method' ? h('ak-select', { label: 'Encryption', value: what === 'method' && s.encryptionMethod === 'Light' ? 'Strong' : 'Light' },
    h('option', { value: 'Light' }, 'Light (the beginning of each record, less load)'), h('option', { value: 'Strong' }, 'Strong (everything, more load)')) : null;
  const [title, ok, told] = { encrypt: ['Encrypt', 'Encrypt storage', 'Encrypted'], method: ['Change the encryption of', 'Change encryption', 'Changed the encryption of'],
    password: ['Change the password of', 'Change password', 'Changed the password of'], remove: ['Remove the encryption of', 'Remove encryption', 'Removed the encryption of'] }[what];
  return formDialog({ title: `${title} “${s.name}”`, body: [now, method, pass, again, kept], primary: { label: `${ok}…`, async run() {
    if (now && !now.value) throw new Error('Type the password of the encryption.');
    if (fresh) {
      if (!pass.value) throw new Error('Type the password.');
      if (pass.value !== again.value) throw new Error('The two passwords are not the same.');
      if (!kept.checked) throw new Error('Write down the password first: nobody can show it again.');
    }
    const asked = { do: what, password: now ? now.value : pass.value };
    if (method) asked.method = method.value;
    if (what === 'password') asked.newPassword = pass.value;
    return onRecordings(`storages/${s.id}/encryption`, asked, { title: `${title} “${s.name}”?`, ok }, `${told} “${s.name}”`, reload);
  } } });
}

function storageTab(cfg, x, id) {
  const list = cfg.storages;
  const edit = async (s) => { if (await storageDialog(id, s, x.reload)) toast(`Saved storage “${s.name}”`, { kind: 'ok' }); };
  const menu = (s, button) => {
    const r = button.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, [
      { label: 'Edit…', icon: 'edit', run: () => edit(s) },
      { label: 'Move…', icon: 'folderopen', run: () => moveDialog(s, 'storage', x.reload) },
      ...(isEncrypted(s) ? [['method', 'Change encryption…'], ['password', 'Change encryption password…'], ['remove', 'Remove encryption…']] : [['encrypt', 'Encrypt…']]).map(([what, label]) => ({ label, icon: 'lock', run: () => encryptionDialog(s, what, x.reload) })),
      s.archives && { label: 'Add archive…', icon: 'plus', run: () => archiveDialog(s, null, x.reload) },
      !s.isDefault && { label: 'Make default…', icon: 'check', run: async () => {
        if (await confirmDialog('Devices that are added from now on record to it. The devices that record to another storage stay where they are.', { title: `Make “${s.name}” the default storage?`, ok: 'Make default',
          run: async () => { await post(`storages/${s.id}/default`); await x.reload(); } })) toast(`“${s.name}” is the default storage`, { kind: 'ok' });
      } },
      !s.isDefault && !s.devices && { label: 'Remove…', icon: 'trash', danger: true, run: async () => {
        const how = { title: `Remove storage “${s.name}”?`, ok: 'Remove storage' };
        const gone = async (yes) => { await del(`storages/${s.id}`, { name: s.name, ...yes }); await x.reload(); };
        // With archives the service names what goes with it: that is the question then.
        const sure = s.archives?.length === 0
          ? await confirmDialog(`Nothing records to it. Milestone deletes its folder in ${s.diskPath} with the recordings still in it, and they cannot be brought back.`, { ...how, danger: true, run: () => askedFirst(gone, how) })
          : await askedFirst(gone, how).catch((e) => { toast(e.message, { kind: 'bad' }); return false; });
        if (sure) toast(`Removed storage “${s.name}”`, { kind: 'ok' });
      } },
    ], s.name);
  };
  const archiveMenu = (s, a, button) => {
    const r = button.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, [
      { label: 'Edit…', icon: 'edit', run: () => archiveDialog(s, a, x.reload) },
      { label: 'Move…', icon: 'folderopen', run: () => moveDialog(a, 'archive', x.reload) },
      // Milestone deletes only the last archive of a storage.
      a === s.archives.at(-1) && { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteArchive(a, x.reload) },
    ], a.name);
  };
  // What happens to a recording, in its order: recorded, moved from archive to archive, deleted.
  // While Milestone moves or encrypts a storage or one of its archives, none of them is changed.
  const resting = (s) => !s.busy && !(s.archives || []).some((a) => a.busy);
  const block = (s, head, edit, open, may) => h('div', { class: 'sto-block' },
    h('div', { class: 'sto-top' }, h('span', { class: 'rc-head' }, head), may ? h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${s.name}`, onclick: (e) => open(e.currentTarget) }, '⋯') : null),
    may ? h('button', { class: 'srv-link sto-name', type: 'button', onclick: edit }, s.name) : h('span', { class: 'sto-name' }, s.name),
    h('span', { class: 'sec' }, s.diskPath), s.busy ? said('sync', `${s.busy}…`, 'work') : null, usedOf(s), s.frames === null || s.frames === undefined ? null : h('span', { class: 'sec' }, `${s.frames} pictures a second`));
  const way = (keep, ...more) => h('div', { class: 'sto-way' }, icon('arrow'), h('span', {}, h('span', {}, `After ${keeps(keep)}`), more));
  const flow = (s) => {
    const archives = s.archives || [];
    const last = archives.at(-1) || s;
    const may = can('recorders') && resting(s);
    return h('div', { class: 'sto-card' },
      h('div', { class: 'sto-flow' },
        block(s, [h('span', {}, 'Record'), s.isDefault ? h('span', { class: 'badge on' }, 'Default') : null, isEncrypted(s) ? h('span', { class: 'badge' }, `Encrypted: ${s.encryptionMethod}`) : null,
          s.devices === null ? null : h('span', { 'data-tip': 'Devices of this recording server that record to it' }, plural(s.devices, 'device'))], () => edit(s), (button) => menu(s, button), may),
        archives.flatMap((a, i) => [way((archives[i - 1] || s).retainMinutes, h('span', { class: 'sec' }, runs(a.schedule))),
          block(a, 'Archive', () => archiveDialog(s, a, x.reload), (button) => archiveMenu(s, a, button), may)]),
        way(last.retainMinutes), h('div', { class: 'sto-block sto-end' }, icon('trash'), h('span', {}, 'Deleted'))));
  };
  return [section('Storage', rowsOf(recorderEntries(cfg), 'Storage', 'Storage', x)),
    h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Recording storages'), can('recorders') ? h('button', { class: 'pill tiny', type: 'button', onclick: async () => { if (await storageDialog(id, null, x.reload)) toast('Added the storage', { kind: 'ok' }); } }, 'Add storage…') : null),
    list === null ? h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the storages to your login.' }) : list.length ? h('div', { class: 'sto-list' }, [...list].sort(byNameOf).map(flow)) : h('ak-empty', { heading: 'No storages' })];
}

/** How full a storage or an archive is: a bar and the figures, with a sign when nearly full. */
function usedOf(s) {
  const info = s.info;
  const part = info && info.usedSpace >= 0 && s.maxSize ? Math.min(100, (info.usedSpace / s.maxSize) * 100) : null;
  if (info?.isAvailable === false) return said('error', 'Not available', 'bad');
  if (part === null) return !s.maxSize ? null : h('span', { class: 'sec' }, `Up to ${bytes(s.maxSize * 1048576)}`);
  const tone = part >= 95 ? 'bad' : part >= 90 ? 'warn' : '';
  const free = bytes(Math.max(0, s.maxSize - info.usedSpace) * 1048576);
  // What evidence locks keep is a part of what is used. With it the rest stays grey, as orange says "locked" then; the sign beside the bar warns.
  const locked = info.lockedUsedSpace > 0 ? Math.min(info.usedSpace, info.lockedUsedSpace) : 0;
  const held = info.usedSpace ? (part * locked) / info.usedSpace : 0;
  return [locked ? shareBar([[held, 'lock', 'Evidence locked', bytes(locked * 1048576)], [part - held, 'fill', 'Used, not locked', bytes((info.usedSpace - locked) * 1048576)], [100 - part, '', 'Free', free]])
    : fullBar(part, tone, bytes(info.usedSpace * 1048576), free),
    h('span', { class: 'sto-fig' }, tone ? said('warn', part >= 95 ? 'Full' : 'Nearly full', tone) : null, h('span', { class: 'sec' }, `${bytes(info.usedSpace * 1048576)} of ${bytes(s.maxSize * 1048576)} · ${Math.round(part)} %${locked ? ` · ${bytes(locked * 1048576)} evidence locked` : ''}`))];
}

/** What every device does while a failover server has taken over: a table to tick in, and one choice for the ticked ones. */
function deviceFailover(cfg, x) {
  const all = [...(cfg.devices || [])].sort(byNameOf);
  if (!all.length) return null;
  const picked = new Set();
  let term = '';
  const body = h('tbody', {});
  const to = h('ak-select', { value: 'FullSupport', 'aria-label': 'During failover', class: 'cam-in' }, DURING.map(([v, t]) => h('option', { value: v }, t)));
  const apply = h('button', { class: 'pill tiny primary', type: 'button', disabled: true }, 'Set');
  const every = h('ak-check', { 'aria-label': 'All devices shown' });
  const shown = () => all.filter((d) => matches(`${d.name} ${DEVICE_WORD[d.kind] || ''}`, term));
  // "Set" is for what is ticked and shown: a tick on a row the search hides stays, and counts again when the row is back.
  const chosen = () => shown().filter((d) => picked.has(d.id));
  const tell = () => { apply.disabled = !chosen().length || !can('cameras'); const s = shown(); every.checked = s.length > 0 && s.every((d) => picked.has(d.id)); };
  const paint = () => {
    fill(body, shown().map((d) => {
      const tick = h('ak-check', { checked: picked.has(d.id) || null, 'aria-label': d.name });
      tick.addEventListener('change', () => { if (tick.checked) picked.add(d.id); else picked.delete(d.id); tell(); });
      return h('tr', {}, h('td', { class: 'mid' }, tick), h('th', { 'data-tip': d.name, dataset: { value: d.name } }, d.name, d.enabled ? null : h('span', { class: 'sub' }, ' · disabled')), h('td', {}, DEVICE_WORD[d.kind] || d.kind), h('td', {}, DURING.find(([v]) => v === d.failoverSetting)?.[1] || d.failoverSetting || '–'));
    }));
    sortable(table, 'failover.devices');
    tell();
  };
  every.addEventListener('change', () => { for (const d of shown()) { if (every.checked) picked.add(d.id); else picked.delete(d.id); } paint(); });
  apply.addEventListener('click', async () => {
    const setting = to.value;
    const items = chosen().filter((d) => d.failoverSetting !== setting);
    if (!items.length) return void toast('The chosen devices are set to this already.');
    const word = DURING.find(([v]) => v === setting)[1];
    await progressDialog({ title: `${word} during failover: ${plural(items.length, 'device')}`, items, name: (d) => d.name, job: (d) => put(`devices/${d.kind}/${d.id}/failover`, { setting }), after: () => x.reload() });
  });
  const find = h('ak-field', { type: 'search', placeholder: 'Search devices…', 'aria-label': 'Search devices' });
  find.addEventListener('input', () => { term = find.value.trim(); paint(); });
  const table = h('table', { class: 'matrix srv-fo' }, h('thead', {}, h('tr', {}, h('th', { class: 'mid' }, every), h('th', {}, 'Device'), h('th', {}, 'Kind'), h('th', {}, 'During failover'))), body);
  paint();
  const differ = all.filter((d) => d.failoverSetting && d.failoverSetting !== 'FullSupport').length;
  return h('details', { class: 'cam-fold srv-devices' }, h('summary', {}, icon('chevron', 'tw'), 'Per device', h('span', { class: 'tc' }, differ ? `${differ} of ${all.length} not on full support` : `${all.length} on full support`)),
    h('div', { class: 'bar srv-set' }, to, apply, findToggle(find, 'Search devices')),
    h('div', { class: 'matrix-wrap srv-table' }, table));
}

/** The settings of the recording server `id` to the right of `left` (its cameras). For recorderPage in status.js. */
export function recorderFrame(left, id, o = {}) {
  let mode = null; // what was chosen with the switch of the failover tab, until the settings are read again
  function failoverTab(cfg, x) {
    const now = cfg[F]?.[0];
    if (!now) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the failover settings to your login.' });
    const e = x.edit(F);
    const val = (k) => { const v = e.get([0, k]); return v === undefined ? now[k] : v; };
    // What the values say; the switch itself counts only while nothing is chosen yet (and after "Discard" not at all).
    const says = used(val('hotStandby')) ? 'standby' : used(val('primaryFailoverGroup')) || used(val('secondaryFailoverGroup')) ? 'groups' : 'none';
    const is = says !== 'none' ? says : mode || 'none';
    const seg = h('ak-seg', { value: is, label: 'Failover' }, h('option', { value: 'none' }, 'None'), h('option', { value: 'groups' }, 'Failover groups'), h('option', { value: 'standby' }, 'Hot standby'));
    seg.addEventListener('change', (ev) => {
      if (ev.target !== seg) return;
      mode = ev.detail;
      // One or the other, never both: what is not chosen goes back to "Not used".
      if (mode !== 'groups') for (const k of ['primaryFailoverGroup', 'secondaryFailoverGroup']) e.set([0, k], NO_GROUP, now[k]);
      if (mode !== 'standby') e.set([0, 'hotStandby'], '', now.hotStandby);
      x.redraw();
    });
    const entries = recorderEntries(cfg);
    const stops = x.edit('recorder').get([0, 'shutdownOnStorageFailure']) ?? cfg.recorder?.shutdownOnStorageFailure;
    const none = (cfg.definitions?.[F]?.[0]?.hotStandby?.options || []).length < 2;
    const configured = ['hotStandby', 'primaryFailoverGroup', 'secondaryFailoverGroup'].some((k) => used(val(k)));
    return [configured && stops === false ? h('ak-banner', { kind: 'warn' }, cfg.failoverWarning) : null,
      h('div', { class: 'srv-mode' }, seg),
      cards(is === 'groups' ? section('Failover groups', rowsOf(entries, 'Failover', 'Failover groups', x)) : null,
      is === 'standby' ? section('Hot standby', rowsOf(entries, 'Failover', 'Hot standby', x), none ? hint('No failover server can be chosen: a failover server that is in a group cannot be a hot standby server.') : null) : null,
      section('Port', rowsOf(entries, 'Failover', 'Port', x))),
      deviceFailover(cfg, x)];
  }
  function draw(tab, cfg, x) {
    const r = cfg.recorder || {};
    const entries = recorderEntries(cfg);
    if (tab === 'info') return cards(section('General', rowsOf(entries, 'Info', 'General', x), copyId(r.id || id),
      facts(pair('Host name', r.hostName), pair('Address', r.webServerUri), pair('Version', r.version), pair('Time zone', r.timeZoneName), pair('Enabled', yes(r.enabled)), pair('Changed', day(r.lastModified)), shownId(r.id || id))));
    if (tab === 'storage') { watch(cfg); return storageTab(cfg, x, id); }
    if (tab === 'failover') return failoverTab(cfg, x);
    if (tab === 'multicast') return cfg[M]?.[0] ? cards(['Multicast', 'Address range', 'Port range', 'Datagrams'].map((g) => section(g, rowsOf(entries, 'Multicast', g, x)))) : h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the multicast settings to your login.' });
    return cards(section('Public address', rowsOf(entries, 'Network', 'Public address', x)));
  }
  const side = pane({ tabs: RECORDER_TABS, store: 'oxc.recorder.tab', base: `recorders/${encodeURIComponent(id)}`, own: 'recorder', parts: new Set([F, M]), locked: !can('recorders'),
    read: async () => { const cfg = await get(`recorders/${encodeURIComponent(id)}`); mode = null; return cfg; }, draw, entries: recorderEntries, changed: () => o.changed?.(),
    // A failover server chosen or taken away: the warning above follows. Not while the port is typed.
    linked: (part, path) => part === F && path[1] !== 'failoverPort',
    asks: (changes) => (changes.some((c) => c.part === F && c.path.includes('failoverPort')) ? 'The recording server uses the new failover port only after it was restarted.' : '') });
  // While a storage is moved or encrypted a small question is asked now and then: which are still at it. Only when that has
  // changed is everything read again, and not while something is typed or nobody looks.
  let watching = null;
  let over = false;
  const sorted = (ids) => ids.map((x) => String(x).toLowerCase()).sort().join();
  function watch(cfg) {
    clearTimeout(watching);
    const shown = (cfg.storages || []).flatMap((s) => [s, ...(s.archives || [])]).filter((x) => x.busy).map((x) => x.id);
    if (!shown.length || over) return;
    const round = async () => {
      if (!document.hidden && !side.dirty() && !document.querySelector('ak-dialog')) {
        let now = null;
        try { now = (await get(`recorders/${encodeURIComponent(id)}/busy`)).busy; } catch { /* asked again in the next round */ }
        if (over || side.cfg() !== cfg) return; // read again meanwhile: that drawing has a watch of its own
        if (now && sorted(now) !== sorted(shown) && !side.dirty() && !document.querySelector('ak-dialog')) { side.reload(); return; }
      }
      watching = setTimeout(round, 15000);
    };
    watching = setTimeout(round, 15000);
  }
  side.reload();
  return { el: split(left, side.el), dirty: side.dirty, save: side.save, stop: () => { over = true; clearTimeout(watching); } };
}

// ---------- the folders: recording servers, failover servers, mobile servers

const tone = ([t, why]) => (why ? said(t === 'ok' ? 'done' : t === 'bad' ? 'error' : t === 'warn' ? 'warn' : t === 'work' ? 'sync' : 'minuscircle', why, t === 'ok' ? 'on' : t) : null);
/** The host of a server for the line under its name: not when it is the name. */
const hostOf = (s) => (s.hostName && s.hostName !== s.name ? s.hostName : '');
const serverRow = (s, key, sub) => h('button', { class: 'row', type: 'button', onclick: () => go(key) }, h('span', { class: 'grow' }, h('span', { class: 'title' }, s.name), sub ? h('span', { class: 'sub' }, sub) : null), tone(reachOf(s)), arrow());

/** A new, empty failover group: opens its page when it is there. */
export async function newFailoverGroup() {
  const name = h('ak-field', { label: 'Name', maxlength: NAME_AT_MOST });
  const text = h('ak-field', { label: 'Description', maxlength: 400 });
  let made = null;
  const how = await formDialog({ title: 'New failover group', body: [name, text], primary: { label: 'Create group', async run() {
    if (!name.value.trim()) throw new Error('Type a name.');
    made = await post('failover/groups', { name: name.value.trim(), description: text.value.trim() });
    await rereadServers();
  } } });
  if (how !== 'saved') return;
  toast(`Created “${made.name}”`, { kind: 'ok' });
  if (made.id) go(`fo:group:${made.id}`);
}

/** `forget()` drops the changes of the group's own page first: nothing of a deleted group is asked about. */
export async function deleteFailoverGroup(g, forget = () => {}) {
  if (await confirmDialog('Recording servers that have it as their failover group are left without it.', { title: `Delete failover group “${g.name}”?`, ok: 'Delete group', danger: true,
    run: async () => { await del(`failover/groups/${g.id}`); await rereadServers(); forget(); go('failover'); } })) toast(`Deleted failover group “${g.name}”`, { kind: 'ok' });
}

// ---------- the recording servers as strips: state, cameras, every storage with how long it keeps, version, why not connected

const addressOf = (uri) => (uri || '').replace(/^https?:\/\//i, '').replace(/\/$/, '');
const PCT = new Intl.NumberFormat(undefined, { maximumFractionDigits: 0 });

/** A storage of a recording server: name, how full as a bar and a figure (a sign beside it when nearly full), how long it keeps. */
function storageStrip(st) {
  const gone = st.available === false;
  const known = !gone && st.percent !== null && st.percent !== undefined;
  const tone = gone ? 'bad' : st.level === 'ok' ? '' : st.level;
  const tip = gone ? [st.name, 'not available', st.path].filter(Boolean).join(' · ') : [st.name, st.archive ? 'archive' : null, known && tone ? (tone === 'bad' ? 'full' : 'nearly full') : null, known ? `${bytes(st.free)} free of ${bytes(st.total)}` : null].filter(Boolean).join(' · ');
  return h('span', { class: `rs-sto${tone ? ` t-${tone}` : ''}`, 'data-tip': tip },
    icon('database'), h('span', { class: 'rs-sname' }, st.archive ? `${st.name} (archive)` : st.name),
    gone ? h('span', { class: 'rs-gone' }, said('error', 'Not available', 'bad'))
      : known ? [fullBar(st.percent, tone, bytes(st.total - st.free), bytes(st.free)),
        h('span', { class: 'rs-pct' }, tone ? said('warn', `${PCT.format(st.percent)} %`, tone) : `${PCT.format(st.percent)} %`)]
        : h('span', { class: 'rs-gone sec' }, 'Not known'),
    h('span', { class: 'rs-keep sec' }, st.retainMinutes ? keeps(st.retainMinutes) : ''));
}

export function recorderStrip(r) {
  const fo = r.enabled !== false && standInFor(r.id);
  const [iconName, text, tone] = r.enabled === false ? ['minuscircle', 'Disabled', 'off'] : fo ? ['warn', `Failover ${fo.name} stands in`, 'warn'] : r.ok ? ['done', 'Connected', 'on'] : ['error', 'Not connected', 'bad'];
  const why = r.enabled !== false && !r.ok ? r.error || (r.attach && r.connection ? `It says it is ${r.attach} / ${r.connection}, not Attached / Connected.` : '') : '';
  const cams = camerasIn(r.id).map((c) => ({ id: c.id, enabled: c.state !== 'disabled' }));
  return h('div', { class: `rs-strip${r.enabled === false ? ' is-off' : ''}`, tabindex: '0', role: 'button', dataset: { id: r.id } },
    h('span', { class: 'rs-head' }, icon('server', `rs-disc${tone === 'bad' ? ' t-bad' : ''}`),
      h('span', { class: 'rs-name' }, h('span', { class: 'title' }, r.name), h('span', { class: 'sub mono' }, addressOf(r.uri)), said(iconName, text, tone))),
    h('span', { class: 'rs-cams' }, h('span', { class: 'rs-lbl' }, icon('cctv'), 'Cameras'), stateOfDevices('cameras', cams) || h('span', { class: 'sec' }, 'None')),
    h('span', { class: 'rs-stos' }, (r.storages || []).length ? r.storages.map(storageStrip) : h('span', { class: 'sec' }, 'No storage figures')),
    h('span', { class: 'rs-foot' }, r.version ? h('span', { class: 'sec' }, `Version ${r.version}`) : null, why ? h('span', { class: 'rs-why' }, icon('error'), why) : null));
}

// ---------- the failover servers: a lane per failover group with its servers in their order, and those not in a group

function failoverLanes(f) {
  const may = can('management');
  const card = (s, i, g) => {
    const last = g ? g.servers.length - 1 : -1;
    return h('div', { class: `fo-card${s.enabled === false ? ' is-off' : ''}`, tabindex: '0', role: 'button', dataset: { server: s.id } },
      h('span', { class: 'fo-ch' }, g ? h('span', { class: 'fo-place', 'aria-label': `Place ${i + 1}` }, String(i + 1)) : icon('server', 'rs-disc'),
        h('span', { class: 'rs-name' }, h('span', { class: 'title' }, s.name), hostOf(s) ? h('span', { class: 'sub mono' }, hostOf(s)) : null),
        g && may && g.servers.length > 1 ? h('span', { class: 'fo-ud' },
          h('button', { class: 'pill tiny icon', type: 'button', disabled: i === 0, 'aria-label': `Move ${s.name} up`, 'data-tip': 'Move up', dataset: { move: String(i - 1) }, prop: { innerHTML: ic('up1') } }),
          h('button', { class: 'pill tiny icon', type: 'button', disabled: i === last, 'aria-label': `Move ${s.name} down`, 'data-tip': 'Move down', dataset: { move: String(i + 1) }, prop: { innerHTML: ic('down1') } })) : null),
      tone(reachOf(s)));
  };
  const lane = (g) => h('section', { class: 'fo-lane', dataset: g ? { group: g.id } : {} },
    h(g ? 'button' : 'div', { class: 'fo-laneh', type: g ? 'button' : null }, icon(g ? 'folder' : 'minuscircle', `i${g ? ' acc' : ''}`), h('span', { class: 'title' }, g ? g.name : 'Not in a group')),
    g?.description ? h('span', { class: 'sub fo-desc' }, g.description) : null,
    g ? (g.servers.length ? g.servers.map((s, i) => card(s, i, g)) : h('span', { class: 'sec fo-none' }, 'No failover servers')) : [...f.ungrouped].sort(byNameOf).map((s) => card(s, -1, null)));
  const groups = [...f.groups].sort(byNameOf);
  return h('div', { class: 'fo-lanes' }, groups.map(lane), f.ungrouped.length ? lane(null) : null);
}

export function serverFolderPage(main, { chrome, param }) {
  const box = h('div', {});
  const paint = () => {
    if (param === 'recorders') {
      const list = [...(lastStatus()?.recorders || [])].sort(byNameOf);
      return settle(box, list.length ? h('div', { class: 'rs-strips' }, list.map(recorderStrip)) : h('ak-empty', lastStatus() ? { heading: 'No recording servers' } : { kind: 'loading', heading: 'Reading the recording servers' }));
    }
    if (!data) return settle(box, h('ak-empty', { kind: 'loading', heading: 'Reading the servers' }));
    if (param === 'mobile') {
      return settle(box, data.mobileError ? h('ak-banner', { kind: 'bad' }, data.mobileError) : null,
        data.mobile.length ? h('div', { class: 'group' }, [...data.mobile].sort(byNameOf).map((m) => serverRow(m, `mobile:${m.id}`, m.address))) : h('ak-empty', { heading: 'No mobile servers' }));
    }
    const f = data.failover;
    return settle(box, f.error ? h('ak-banner', { kind: 'bad' }, f.error) : null,
      f.groups.length || f.ungrouped.length ? failoverLanes(f) : f.error ? null : h('ak-empty', { heading: 'No failover servers' }));
  };
  // One listener for what the strips and lanes hold: they are put in anew when the figures change.
  const target = (e) => {
    const el = e.target.closest('[data-id], [data-server], .fo-laneh');
    if (!el || !box.contains(el)) return null;
    if (el.dataset.id) { const r = (lastStatus()?.recorders || []).find((x) => x.id === el.dataset.id); return r && { el, key: `status/recorder:${r.id}`, items: () => recorderActions(r) }; }
    const groupId = el.closest('.fo-lane')?.dataset.group;
    const g = groupId && data?.failover?.groups.find((x) => sameId(x.id, groupId));
    if (el.dataset.server) {
      const at = g ? g.servers.findIndex((x) => sameId(x.id, el.dataset.server)) : -1;
      const may = g && can('management');
      return { el, key: `fo:server:${el.dataset.server}`, group: g, server: el.dataset.server, items: () => [may && at > 0 && { label: 'Move up…', icon: 'up1', run: () => reorder(g, el.dataset.server, at - 1) }, may && at >= 0 && at < g.servers.length - 1 && { label: 'Move down…', icon: 'down1', run: () => reorder(g, el.dataset.server, at + 1) }] };
    }
    return g ? { el, key: `fo:group:${g.id}`, items: () => (can('management') ? groupItems(g) : []) } : null;
  };
  const groupItems = (g) => [{ label: 'New failover group…', icon: 'plus', run: newFailoverGroup }, { label: 'Delete group…', icon: 'trash', danger: true, run: () => deleteFailoverGroup(g) }];
  const menu = async (t, x, y) => { const items = (await t.items()).filter(Boolean); if (items.length) menuAt(x, y, items); };
  box.addEventListener('click', (e) => {
    const move = e.target.closest('button[data-move]');
    const t = target(e);
    if (!t) return;
    if (move) { e.stopPropagation(); reorder(t.group, t.server, Number(move.dataset.move)); return; }
    go(t.key);
  });
  box.addEventListener('contextmenu', (e) => { const t = target(e); if (!t) return; e.preventDefault(); menu(t, e.clientX, e.clientY); });
  box.addEventListener('keydown', (e) => {
    const t = target(e);
    if (!t || e.target !== t.el) return;
    if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); go(t.key); }
    else if (isMenuKey(e)) { e.preventDefault(); const b = t.el.getBoundingClientRect(); menu(t, b.left + 40, b.bottom); }
  });
  // A failover server one place earlier or later in its group: asked first, busy until Milestone answered and the lane shows it.
  async function reorder(g, serverId, at) {
    const s = g?.servers.find((x) => sameId(x.id, serverId));
    if (!s || at < 0 || at >= g.servers.length) return;
    if (await confirmDialog('Recording servers that use this group try its failover servers in this order.', { title: `Move “${s.name}” to place ${at + 1} in “${g.name}”?`, ok: 'Move',
      run: async () => { await post(`failover/servers/${s.id}/move`, { group: g.id, position: at }); await rereadServers(); paint(); } })) toast(`Moved “${s.name}” to place ${at + 1}`, { kind: 'ok' });
  }
  const [title, pageIcon] = { recorders: ['Recording servers', 'server'], failover: ['Failover servers', 'server'], mobile: ['Mobile servers', 'server'] }[param];
  chrome({ title, icon: pageIcon, actions: param === 'failover' && can('management') ? [h('button', { class: 'pill primary', type: 'button', onclick: newFailoverGroup }, 'New failover group')] : [] });
  fill(main, box);
  const loop = poll(main, async () => { paint(); return 2000; });
  return { update: () => true, stop: () => loop.stop() };
}

// ---------- one failover group

const GROUP_FIELDS = [['Info', 'General', 'name', 'Name', { maxLength: NAME_AT_MOST }], ['Info', 'General', 'description', 'Description', { maxLength: 400 }]];

export function failoverGroupPage(main, { chrome, param }) {
  const id = param;
  const servers = h('div', {});
  const entries = (cfg) => chosen(GROUP_FIELDS, 'group', cfg.group, cfg.definitions?.group);
  const place = (s, at) => working(`Moving ${s.name}…`, async () => { await post(`failover/servers/${s.id}/move`, { group: id, position: at }); await rereadServers(); await side.reload(); }, `${s.name} is at place ${at + 1}`);
  const show = (cfg) => {
    const list = cfg.servers || [];
    chrome({ title: cfg.group?.name || 'Failover group', icon: 'folder', actions: !can('management') ? [] : [h('button', { class: 'pill danger', type: 'button', disabled: list.length > 0, 'data-tip': list.length ? 'Move its failover servers to another group first' : null, onclick: () => deleteFailoverGroup(cfg.group, () => side.discard()) }, 'Delete group…')] });
    fill(servers, h('div', { class: 'cap' }, 'Failover servers'),
      list.length ? [h('div', { class: 'group' }, list.map((s, i) => h('div', { class: 'row' },
        h('button', { class: 'grow srv-link', type: 'button', onclick: () => go(`fo:server:${s.id}`) }, h('span', { class: 'title' }, `${i + 1}. ${s.name}`), hostOf(s) ? h('span', { class: 'sub' }, hostOf(s)) : null), tone(reachOf(s)),
        can('management') && h('button', { class: 'pill tiny', type: 'button', disabled: i === 0, 'aria-label': `Move ${s.name} up`, 'data-tip': 'Earlier', onclick: () => place(s, i - 1) }, '↑'),
        can('management') && h('button', { class: 'pill tiny', type: 'button', disabled: i === list.length - 1, 'aria-label': `Move ${s.name} down`, 'data-tip': 'Later', onclick: () => place(s, i + 1) }, '↓'))))]
        : hint('No failover servers in this group.'));
  };
  const side = pane({ tabs: [['info', 'Info']], store: 'oxc.fogroup.tab', base: `failover/groups/${encodeURIComponent(id)}`, own: 'group', parts: new Set(), locked: !can('management'),
    read: async () => { const cfg = await get(`failover/groups/${encodeURIComponent(id)}`); show(cfg); return cfg; }, entries, changed: rereadServers,
    draw: (tab, cfg, x) => cards(section('General', rowsOf(entries(cfg), 'Info', 'General', x), copyId(cfg.group?.id || id), facts(pair('Changed', day(cfg.group?.lastModified)), shownId(cfg.group?.id || id)))) });
  side.el.classList.add('one');
  chrome({ title: 'Failover group', icon: 'folder' });
  fill(main, h('div', { class: 'srv-page' }, side.el, servers));
  side.reload();
  return { update: () => true, dirty: side.dirty, save: side.save };
}

// ---------- one failover server

const FO_TABS = [['info', 'Info']]; // one page (owner's choice of a draft, 2026-12-25)
const FO_FIELDS = [['Info', 'General', 'name', 'Name', { maxLength: NAME_AT_MOST }], ['Info', 'General', 'description', 'Description', { maxLength: 400 }], ['Info', 'General', 'enabled', 'Enabled'],
  ['Info', 'Failover', 'udpPort', 'Port for talking to the other failover servers (UDP)', PORT], ['Info', 'Failover', 'databasePath', 'Database path', { maxLength: 240, tip: 'A folder on the failover server, like E:\\MediaDatabase' }], ...PUBLIC, [...SOURCE.slice(0, 3), 'Multicast source IP address', SOURCE[4]]];

export function failoverServerPage(main, { chrome, param }) {
  const id = param;
  const entries = (cfg) => chosen(FO_FIELDS, 'server', cfg.server, cfg.definitions?.server);
  async function move(cfg) {
    const others = cfg.groups.filter((g) => !sameId(g.id, cfg.group)).sort(byNameOf);
    const to = h('ak-select', { label: 'Failover group', value: others[0].id }, others.map((g) => h('option', { value: g.id }, `${g.name} (${plural(g.servers, 'failover server')})`)));
    const how = await formDialog({ title: `Move ${cfg.server.name}`, body: [to, hint('It becomes the last failover server of that group. Recording servers that use its old group lose it as a failover server.')],
      primary: { label: 'Move', async run() { const g = others.find((x) => x.id === to.value); await post(`failover/servers/${id}/move`, { group: g.id, position: g.servers }); await rereadServers(); await side.reload(); } } });
    if (how === 'saved') toast(`Moved “${cfg.server.name}”`, { kind: 'ok' });
  }
  const show = (cfg) => {
    const others = cfg.groups.filter((g) => !sameId(g.id, cfg.group));
    chrome({ title: cfg.server?.name || 'Failover server', icon: 'server', actions: !can('management') ? [] : [h('button', { class: 'pill', type: 'button', disabled: !others.length, 'data-tip': others.length ? null : 'There is no other failover group', onclick: () => move(cfg) }, 'Move to another group…')] });
  };
  function draw(tab, cfg, x) {
    const s = cfg.server || {};
    const all = entries(cfg);
    const group = cfg.groups.find((g) => sameId(g.id, cfg.group));
    // The card Network is not about public access alone: its switch is the first line, not in the head.
    const open = rowsOf(all, 'Network', 'Public address', x);
    open.find((r) => r.dataset.k === 'publicAccessEnabled')?.classList.add('set-line');
    return cards(section('General', rowsOf(all, 'Info', 'General', x), copyId(s.id || id),
      facts(pair('Host name', s.hostName), pair('Address', s.webServerUri), pair('Failover group', group ? `${group.name} · place ${(s.position ?? 0) + 1}` : 'Not in a group', { to: group ? `fo:group:${group.id}` : '' }),
        pair('Changed', day(s.lastModified)), shownId(s.id || id))),
      section('Failover', rowsOf(all, 'Info', 'Failover', x)), section('Network', open, rowsOf(all, 'Multicast', 'Multicast', x)));
  }
  const side = pane({ tabs: FO_TABS, store: 'oxc.failover.tab', base: `failover/servers/${encodeURIComponent(id)}`, own: 'server', parts: new Set(), locked: !can('management'),
    read: async () => { const cfg = await get(`failover/servers/${encodeURIComponent(id)}`); show(cfg); return cfg; }, draw, entries, changed: rereadServers,
    asks: (changes) => (changes.some((c) => c.path.includes('databasePath')) ? 'The failover server uses the new database path only while it is not taking over for a recording server.' : '') });
  chrome({ title: 'Failover server', icon: 'server' });
  fill(main, h('div', { class: 'srv-page' }, side.el));
  side.reload();
  return { update: () => true, dirty: side.dirty, save: side.save };
}

// ---------- one mobile server

const MOBILE_TABS = ['General', 'Status', 'Connectivity', 'Performance', 'Investigations', 'Video Push', 'Notifications', 'Two-step verification'].map((t) => [t.toLowerCase().replace(/[^a-z]+/g, '-'), t, t === 'Status' ? () => S.admin : null]);
const MOBILE_EVERY = 15000;

/** A sortable table of the page; a cell is a text, or [shown, value to sort by]. */
function mobileTable(label, key, heads, rows) {
  const el = h('table', { class: 'matrix lic', 'aria-label': label },
    h('thead', {}, h('tr', {}, heads.map((t) => h('th', {}, t)))),
    h('tbody', {}, rows.map(([first, ...rest]) => h('tr', {}, h('th', { scope: 'row' }, first), rest.map((v) => (Array.isArray(v) ? h('td', { dataset: { value: v[1] ?? '' } }, v[0]) : h('td', {}, v ?? '–')))))));
  sortable(el, key);
  return h('div', { class: 'matrix-wrap' }, el);
}

/** The tab Status of a mobile server: what it says of itself and who uses the app now (`status/mobile`, read every 15 s while it shows). */
// Milestone's word for a mobile user's state as words: "LoggedInXProtect" is "Logged in XProtect".
const stateWords = (t) => { const w = String(t || '').replace(/([a-z])([A-Z])/g, '$1 $2'); return w.charAt(0) + w.slice(1).toLowerCase().replace(/xprotect/g, 'XProtect'); };
function mobileStatus(id) {
  const el = h('div', {});
  let timer = null;
  let asked = 0;
  const kbit = (b) => (b === null || b === undefined ? '–' : [bitrate(b), b]);
  const paint = (r) => {
    if (!r) return fill(el, h('ak-empty', { kind: 'loading', heading: 'Asking the mobile server' }));
    if (r.error) return fill(el, h('ak-banner', { kind: 'bad' }, r.error));
    const st = r.status;
    // One bit rate, what goes out to the app (`OutBand`): what the mobile server calls in was the same figure for a
    // transcoded stream and next to nothing for a direct one [M] 2026 R2, so it told nothing more (owner, 2026-12-23).
    const users = [...st.users].sort((a, b) => (a.name || '').localeCompare(b.name || ''));
    // A round that came without names (6.10): users are numbered in the mobile server's order.
    const name = (u) => u.name || `User ${st.users.indexOf(u) + 1}`;
    const streams = users.flatMap((u) => u.connections.map((c) => [name(u), c.camera || '–', c.kind, c.data, c.stream, kbit(c.bytesOut), c.fps === null || c.fps === undefined ? '–' : [`${Math.round(c.fps * 10) / 10}`, c.fps]]));
    fill(el, r.warning ? h('ak-banner', { kind: 'warn' }, r.warning) : null, cards(section('Mobile server', fact('CPU', st.cpu === null || st.cpu === undefined ? null : `${Math.round(st.cpu)} %`), fact('Read', when(r.at)))),
      h('div', { class: 'cap' }, 'Users'),
      users.length ? mobileTable('Users', 'mobile.users', ['Name', 'State', 'Connections', 'Bit rate'], users.map((u) => [name(u), stateWords(u.state), [String(u.connections.length), u.connections.length], [bitrate(u.bytesOut), u.bytesOut]])) : h('ak-empty', { heading: 'Nobody uses the mobile app now' }),
      h('div', { class: 'cap' }, 'Connections'),
      streams.length ? mobileTable('Connections', 'mobile.connections', ['User', 'Camera', 'Kind', 'Data', 'Stream', 'Bit rate', 'FPS'], streams) : h('ak-empty', { heading: 'No connections' }),
      st.cut ? h('ak-banner', { kind: 'warn' }, 'The mobile server named more users or connections than are shown.') : null);
  };
  const read = async () => {
    clearTimeout(timer);
    if (!el.isConnected) return; // another tab: asked again when it shows
    timer = setTimeout(read, MOBILE_EVERY);
    if (document.hidden) return;
    const mine = ++asked;
    try {
      const all = await get('status/mobile');
      if (mine !== asked || !el.isConnected) return;
      const r = (all.servers || []).find((x) => sameId(x.id, id));
      if (r || all.ready) paint(r || { error: 'The service did not read this mobile server.' });
      if (!all.ready) { clearTimeout(timer); timer = setTimeout(read, 2000); }
    } catch (e) { if (mine === asked && el.isConnected) fill(el, h('ak-banner', { kind: 'bad' }, e.message)); }
  };
  paint(null);
  return { el, show: () => { queueMicrotask(read); return el; }, stop: () => { clearTimeout(timer); asked++; } };
}

export function mobilePage(main, { chrome, param }) {
  const id = param;
  const entries = (cfg) => chosen(cfg.fields || [], 'mobile', cfg.mobile, cfg.definitions?.mobile);
  const show = (cfg) => chrome({ title: cfg.name || 'Mobile server', icon: 'server' });
  const status = mobileStatus(id);
  function draw(tab, cfg, x) {
    if (tab === 'status') return status.show();
    const title = MOBILE_TABS.find(([v]) => v === tab)[1];
    const all = entries(cfg);
    const groups = [...new Set(all.filter((e) => e.tab === title).map((e) => e.group))];
    return [cfg.canWrite ? null : hint('Milestone\'s API does not allow changing these settings.'),
      cards(tab === 'general' ? section('Mobile server', facts(pair('Name', cfg.name), pair('Version', cfg.version), pair('Address', cfg.address), pair('Changed', day(cfg.lastModified)))) : null,
      groups.map((g) => section(g, rowsOf(all, title, g, x)))),
      groups.length ? null : h('ak-empty', { heading: 'Nothing here', text: 'This mobile server has no such settings.' })];
  }
  const side = pane({ tabs: MOBILE_TABS, store: 'oxc.mobile.tab', base: `mobile/${encodeURIComponent(id)}`, own: 'mobile', parts: new Set(), locked: !can('management'),
    read: async () => { const cfg = await get(`mobile/${encodeURIComponent(id)}`); show(cfg); return cfg; }, draw, entries, changed: rereadServers });
  chrome({ title: 'Mobile server', icon: 'server' });
  fill(main, h('div', { class: 'srv-page' }, side.el));
  side.reload();
  return { update: () => true, dirty: side.dirty, save: side.save, stop: status.stop };
}
