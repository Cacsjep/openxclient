// "Servers": the settings of a recording server beside its cameras (Info, Storage, Failover,
// Multicast, Network), the failover servers and their groups, and the mobile servers. The fields
// are those of a camera's page (device.js): edited in place, kept until "Save". What deletes
// recordings (a smaller storage) is asked about first; what Milestone refuses is said as it says it.
import { h, fill, ic, bytes, plural, toast, matches, NATURAL, byNameOf, findToggle } from './util.js';
import { get, post, put, del } from './api.js';
import { formDialog, confirmDialog, working, progressDialog, menuAt } from './ui.js';
import { go } from './nav.js';
import { can, onReset } from './state.js';
import { poll, settle, keeps, lastStatus, arrow, camerasIn } from './status.js';
import { stateOfDevices, stateWord, recorderActions } from './devadmin.js';
import { pane, split, chosen, rowsOf, section, fact, jump, day, NAME_AT_MOST } from './device.js';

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
  const round = async () => { if (!document.hidden) await rereadServers(); if (mine === watching) timer = setTimeout(round, data ? 30000 : 5000); };
  round();
}
/** Ends it: while the Viewing mode is on the screen, and when nobody is signed in. */
export function stopServers() { watching++; clearTimeout(timer); }
let asked = 0;
onReset(() => { asked++; stopServers(); data = null; sign = ''; });
const sameId = (a, b) => String(a).toLowerCase() === String(b).toLowerCase();
export const failoverGroupOf = (serverId) => data?.failover?.groups?.find((g) => g.servers.some((s) => sameId(s.id, serverId)));
/** How a failover or mobile server is, for its icon: [tone, why]. */
export const reachOf = (s) => (s.enabled === false ? ['off', 'Disabled'] : s.answers === true ? ['ok', 'Answers'] : s.answers === false ? ['bad', 'Does not answer'] : ['', '']);

// ---------- pieces

const NO_GROUP = 'failoverGroups/00000000-0000-0000-0000-000000000000';
const F = 'recordingServerFailovers';
const M = 'recordingServerMulticasts';
const used = (v) => !!v && v !== NO_GROUP;
const hint = (text) => h('p', { class: 'hint' }, text);
const gb = (mb) => Math.round((mb / 1024) * 100) / 100;
/** Minutes as a number and its unit: 4320 is 3 days, 90 is 90 minutes. */
const span = (m) => (m % 1440 === 0 ? [m / 1440, 1440] : m % 60 === 0 ? [m / 60, 60] : [m, 1]);
const table = (cls, head, rows) => h('div', { class: 'matrix-wrap srv-table' }, h('table', { class: `matrix ${cls}` }, h('thead', {}, h('tr', {}, head.map((t) => h('th', {}, t)))), h('tbody', {}, rows)));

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
const DURING = [['FullSupport', 'Full support'], ['LiveOnly', 'Live only'], ['Disabled', 'Disabled']];
const DEVICE_WORD = { cameras: 'Camera', microphones: 'Microphone', speakers: 'Speaker', metadata: 'Metadata' };

const recorderEntries = (cfg) => {
  const d = cfg.definitions || {};
  return [...chosen(RECORDER_FIELDS, 'recorder', cfg.recorder, d.recorder), ...chosen(FAILOVER_FIELDS, F, cfg[F]?.[0], d[F]?.[0]), ...chosen(MULTICAST_FIELDS, M, cfg[M]?.[0], d[M]?.[0])];
};

/** The dialog of a storage: a new one on the recording server `recorderId`, or `s` to change. Answers whether it was saved. */
async function storageDialog(recorderId, s, reload) {
  const [n, unit] = span(s?.retainMinutes ?? 10080);
  const name = h('ak-field', { label: 'Name', value: s?.name || '', maxlength: NAME_AT_MOST });
  const text = h('ak-field', { label: 'Description', value: s?.description || '', maxlength: 400 });
  const path = h('ak-field', { label: 'Path on the recording server', value: s?.diskPath || '', placeholder: 'D:\\Recordings', 'data-tip': 'A folder with its drive, or a network folder like \\\\server\\share\\folder. Milestone makes a folder for the storage in it.' });
  const size = h('ak-field', { type: 'number', label: 'Largest size (GB)', value: String(s ? gb(s.maxSize) : 100), min: '0.01', step: 'any' });
  const keep = h('ak-field', { type: 'number', label: 'Retention time', value: String(n), min: '1', step: '1' });
  const per = h('ak-select', { value: String(unit), 'aria-label': 'Unit of the retention time' }, [['1440', 'days'], ['60', 'hours'], ...(unit === 1 ? [['1', 'minutes']] : [])].map(([v, t]) => h('option', { value: v }, t)));
  const how = await formDialog({ title: s ? `Storage “${s.name}”` : 'Add storage', body: [name, s ? text : path, size, h('div', { class: 'srv-pair' }, keep, per)],
    primary: { label: s ? 'Save' : 'Add storage', async run() {
      const [mb, minutes] = [Math.round(Number(size.value) * 1024), Math.round(Number(keep.value) * Number(per.value))];
      if (!name.value.trim()) throw new Error('Type a name.');
      if (!(mb >= 1)) throw new Error('Type the largest size in gigabytes.');
      if (!(minutes >= 1) || !Number.isInteger(Number(keep.value))) throw new Error('Type the retention time as a whole number.');
      if (!s) {
        if (!path.value.trim()) throw new Error('Type the path of the folder.');
        await post(`recorders/${recorderId}/storages`, { name: name.value.trim(), diskPath: path.value.trim(), maxSize: mb, retainMinutes: minutes });
      } else {
        const asked = {};
        if (name.value.trim() !== s.name) asked.name = name.value.trim();
        if (text.value.trim() !== (s.description || '')) asked.description = text.value.trim();
        if (Number(size.value) !== gb(s.maxSize)) asked.maxSize = mb;
        if (minutes !== s.retainMinutes) asked.retainMinutes = minutes;
        if (!Object.keys(asked).length) return undefined;
        try { await put(`storages/${s.id}`, asked); } catch (e) {
          // Less room or less time deletes recordings: only after a second, explicit yes that names it.
          if (!e.body?.needsConfirm) throw e;
          const sure = await confirmDialog(e.message, { title: `Reduce “${s.name}”?`, ok: 'Reduce and delete what no longer fits', danger: true, run: () => put(`storages/${s.id}`, { ...asked, confirm: true }) });
          if (!sure) return false;
        }
      }
      await reload();
      return undefined;
    } } });
  return how === 'saved';
}

function storageTab(cfg, x, id) {
  const list = cfg.storages;
  const menu = (s, button) => {
    const r = button.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, [
      { label: 'Edit…', icon: 'edit', run: async () => { if (await storageDialog(id, s, x.reload)) toast(`Saved storage “${s.name}”`, { kind: 'ok' }); } },
      !s.isDefault && { label: 'Make default…', icon: 'check', run: async () => {
        if (await confirmDialog('Devices that are added from now on record to it. The devices that record to another storage stay where they are.', { title: `Make “${s.name}” the default storage?`, ok: 'Make default',
          run: async () => { await post(`storages/${s.id}/default`); await x.reload(); } })) toast(`“${s.name}” is the default storage`, { kind: 'ok' });
      } },
      !s.isDefault && !s.devices && { label: 'Remove…', icon: 'trash', danger: true, run: async () => {
        if (await confirmDialog(`Milestone forgets the storage at ${s.diskPath}. Nothing records to it. Its folder stays on the disk of the recording server.`, { title: `Remove storage “${s.name}”?`, ok: 'Remove storage', danger: true,
          run: async () => { await del(`storages/${s.id}`); await x.reload(); } })) toast(`Removed storage “${s.name}”`, { kind: 'ok' });
      } },
    ], s.name);
  };
  const row = (s) => {
    const info = s.info;
    const part = info && s.maxSize ? Math.min(100, (info.usedSpace / s.maxSize) * 100) : null;
    const gone = info && info.isAvailable === false;
    return [h('tr', {},
      h('th', {}, h('span', { class: 'srv-name' }, s.name, s.isDefault ? h('span', { class: 'badge on' }, 'Default') : null), h('span', { class: 'sub', 'data-tip': s.diskPath }, s.diskPath)),
      h('td', {}, gone ? h('span', { class: 'bad' }, 'Not available') : part === null ? '–' : [h('div', { class: `srv-use${part >= 97 ? ' bad' : part >= 90 ? ' warn' : ''}`, role: 'meter', 'aria-valuenow': String(Math.round(part)), 'aria-valuemin': '0', 'aria-valuemax': '100', 'aria-label': `${s.name}: used` }, h('i', { style: `width:${part.toFixed(1)}%` })),
        h('span', { class: 'sub' }, `${bytes(info.usedSpace * 1048576)} of ${bytes(s.maxSize * 1048576)} · ${Math.round(part)} %`)]),
      h('td', {}, keeps(s.retainMinutes)),
      h('td', { class: 'mid', 'data-tip': s.devices === null ? null : `${plural(s.devices, 'device')} of this recording server record to it` }, s.devices === null ? '–' : String(s.devices)),
      h('td', { class: 'mid' }, can('recorders') ? h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${s.name}`, onclick: (e) => menu(s, e.currentTarget) }, '⋯') : null)),
    ...(s.archives || []).map((a) => h('tr', { class: 'srv-archive' }, h('th', {}, h('span', { class: 'srv-name' }, a.name, h('span', { class: 'badge' }, 'Archive')), h('span', { class: 'sub', 'data-tip': a.diskPath }, a.diskPath)),
      h('td', {}, a.maxSize ? `up to ${bytes(a.maxSize * 1048576)}` : '–'), h('td', {}, a.retainMinutes ? keeps(a.retainMinutes) : '–'), h('td', {}), h('td', {})))];
  };
  return [section('Storage', rowsOf(recorderEntries(cfg), 'Storage', 'Storage', x)),
    h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Recording storages'), can('recorders') ? h('button', { class: 'pill tiny', type: 'button', onclick: async () => { if (await storageDialog(id, null, x.reload)) toast('Added the storage', { kind: 'ok' }); } }, 'Add storage…') : null),
    list === null ? h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the storages to your login.' }) : list.length ? table('srv-sto', ['Storage', 'Used', 'Keeps', 'Devices', ''], [...list].sort(byNameOf).flatMap(row)) : h('ak-empty', { heading: 'No storages' })];
}

/** What every device does while a failover server has taken over: a table to tick in, and one choice for the ticked ones. */
function deviceFailover(cfg, x) {
  const all = [...(cfg.devices || [])].sort((a, b) => NATURAL.compare(a.name, b.name));
  if (!all.length) return null;
  const picked = new Set();
  let term = '';
  const body = h('tbody', {});
  const to = h('ak-select', { value: 'FullSupport', 'aria-label': 'During failover', class: 'cam-in' }, DURING.map(([v, t]) => h('option', { value: v }, t)));
  const apply = h('button', { class: 'pill tiny primary', type: 'button', disabled: true }, 'Set');
  const every = h('ak-check', { 'aria-label': 'All devices shown' });
  const shown = () => all.filter((d) => matches(`${d.name} ${DEVICE_WORD[d.kind] || ''}`, term));
  const tell = () => { apply.disabled = !picked.size || !can('cameras'); const s = shown(); every.checked = s.length > 0 && s.every((d) => picked.has(d.id)); };
  const paint = () => {
    fill(body, shown().map((d) => {
      const tick = h('ak-check', { checked: picked.has(d.id) || null, 'aria-label': d.name });
      tick.addEventListener('change', () => { if (tick.checked) picked.add(d.id); else picked.delete(d.id); tell(); });
      return h('tr', {}, h('td', { class: 'mid' }, tick), h('th', { 'data-tip': d.name }, d.name, d.enabled ? null : h('span', { class: 'sub' }, ' · disabled')), h('td', {}, DEVICE_WORD[d.kind] || d.kind), h('td', {}, DURING.find(([v]) => v === d.failoverSetting)?.[1] || d.failoverSetting || '–'));
    }));
    tell();
  };
  every.addEventListener('change', () => { for (const d of shown()) { if (every.checked) picked.add(d.id); else picked.delete(d.id); } paint(); });
  apply.addEventListener('click', async () => {
    const setting = to.value;
    const items = all.filter((d) => picked.has(d.id) && d.failoverSetting !== setting);
    if (!items.length) return void toast('The chosen devices are set to this already.');
    const word = DURING.find(([v]) => v === setting)[1];
    await progressDialog({ title: `${word} during failover: ${plural(items.length, 'device')}`, items, name: (d) => d.name, job: (d) => put(`devices/${d.kind}/${d.id}/failover`, { setting }), after: () => x.reload() });
  });
  const find = h('ak-field', { type: 'search', placeholder: 'Search devices…', 'aria-label': 'Search devices' });
  find.addEventListener('input', () => { term = find.value.trim(); paint(); });
  paint();
  const differ = all.filter((d) => d.failoverSetting && d.failoverSetting !== 'FullSupport').length;
  return h('details', { class: 'cam-fold srv-devices' }, h('summary', {}, h('span', { class: 'tw', prop: { innerHTML: ic('chevron') } }), 'Per device', h('span', { class: 'tc' }, differ ? `${differ} of ${all.length} not on full support` : `${all.length} on full support`)),
    h('div', { class: 'bar srv-set' }, to, apply, findToggle(find, 'Search devices')),
    h('div', { class: 'matrix-wrap srv-table' }, h('table', { class: 'matrix srv-fo' }, h('thead', {}, h('tr', {}, h('th', { class: 'mid' }, every), h('th', {}, 'Device'), h('th', {}, 'Kind'), h('th', {}, 'During failover'))), body)));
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
      is === 'groups' ? section('Failover groups', rowsOf(entries, 'Failover', 'Failover groups', x)) : null,
      is === 'standby' ? [section('Hot standby', rowsOf(entries, 'Failover', 'Hot standby', x)), none ? hint('No failover server can be chosen: a failover server that is in a group cannot be a hot standby server.') : null] : null,
      section('Port', rowsOf(entries, 'Failover', 'Port', x)),
      deviceFailover(cfg, x)];
  }
  function draw(tab, cfg, x) {
    const r = cfg.recorder || {};
    const entries = recorderEntries(cfg);
    if (tab === 'info') return [section('General', rowsOf(entries, 'Info', 'General', x), fact('Host name', r.hostName), fact('Address', r.webServerUri), fact('Version', r.version), fact('Time zone', r.timeZoneName), fact('Changed', day(r.lastModified))),
      section('Milestone', fact('Enabled', r.enabled === undefined ? '' : r.enabled ? 'Yes' : 'No'), fact('Id', r.id || id, 'mono'))];
    if (tab === 'storage') return storageTab(cfg, x, id);
    if (tab === 'failover') return failoverTab(cfg, x);
    if (tab === 'multicast') return cfg[M]?.[0] ? ['Multicast', 'Address range', 'Port range', 'Datagrams'].map((g) => section(g, rowsOf(entries, 'Multicast', g, x))) : h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the multicast settings to your login.' });
    return [section('Public address', rowsOf(entries, 'Network', 'Public address', x))];
  }
  const side = pane({ tabs: RECORDER_TABS, store: 'oxc.recorder.tab', base: `recorders/${encodeURIComponent(id)}`, own: 'recorder', parts: new Set([F, M]), locked: !can('recorders'),
    read: async () => { const cfg = await get(`recorders/${encodeURIComponent(id)}`); mode = null; return cfg; }, draw, entries: recorderEntries, changed: () => o.changed?.(),
    // A failover server chosen or taken away: the warning above follows. Not while the port is typed.
    linked: (part, path) => part === F && path[1] !== 'failoverPort',
    asks: (changes) => (changes.some((c) => c.part === F && c.path.includes('failoverPort')) ? 'The recording server uses the new failover port only after it was restarted.' : '') });
  side.reload();
  return { el: split(left, side.el), dirty: side.dirty, save: side.save };
}

// ---------- the folders: recording servers, failover servers, mobile servers

const tone = ([t, why]) => (why ? h('span', { class: `badge ${t === 'ok' ? 'on' : t === 'bad' ? 'bad' : ''}` }, why) : null);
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
  const tip = gone ? [st.name, 'not available', st.path].filter(Boolean).join(' · ') : [st.name, st.archive ? 'archive' : null, known ? `${bytes(st.free)} free of ${bytes(st.total)}` : null].filter(Boolean).join(' · ');
  return h('span', { class: `rs-sto${tone ? ` t-${tone}` : ''}`, 'data-tip': tip },
    h('span', { class: 'i', prop: { innerHTML: ic('database') } }), h('span', { class: 'rs-sname' }, st.name),
    gone ? h('span', { class: 'rs-gone' }, stateWord('error', 'Not available', 'bad'))
      : known ? [h('span', { class: 'rs-meter', role: 'img', 'aria-label': `${st.name}: ${PCT.format(st.percent)} % full` }, h('i', { style: `width:${Math.min(100, Math.max(0, st.percent))}%` })),
        h('span', { class: 'rs-pct' }, `${PCT.format(st.percent)} %`, tone ? h('span', { class: 'i', 'aria-label': tone === 'bad' ? 'Full' : 'Nearly full', prop: { innerHTML: ic('warn') } }) : null)]
        : h('span', { class: 'rs-gone sec' }, 'Not known'),
    h('span', { class: 'rs-keep sec' }, st.retainMinutes ? keeps(st.retainMinutes) : ''));
}

function recorderStrip(r) {
  const [iconName, text, tone] = r.enabled === false ? ['minuscircle', 'Disabled', 'off'] : r.ok ? ['done', 'Connected', 'on'] : ['error', 'Not connected', 'bad'];
  const why = r.enabled !== false && !r.ok ? r.error || (r.attach && r.connection ? `It says it is ${r.attach} / ${r.connection}, not Attached / Connected.` : '') : '';
  const cams = camerasIn(r.id).map((c) => ({ id: c.id, enabled: c.state !== 'disabled' }));
  return h('div', { class: `rs-strip${r.enabled === false ? ' is-off' : ''}`, tabindex: '0', role: 'button', dataset: { id: r.id } },
    h('span', { class: 'rs-head' }, h('span', { class: `rs-disc${tone === 'bad' ? ' t-bad' : ''}`, prop: { innerHTML: ic('server') } }),
      h('span', { class: 'rs-name' }, h('span', { class: 'title' }, r.name), h('span', { class: 'sub mono' }, addressOf(r.uri)), stateWord(iconName, text, tone))),
    h('span', { class: 'rs-cams' }, h('span', { class: 'rs-lbl' }, h('span', { class: 'i', prop: { innerHTML: ic('cctv') } }), 'Cameras'), stateOfDevices('cameras', cams) || h('span', { class: 'sec' }, 'None')),
    h('span', { class: 'rs-stos' }, (r.storages || []).length ? r.storages.map(storageStrip) : h('span', { class: 'sec' }, 'No storage figures')),
    h('span', { class: 'rs-foot' }, r.version ? h('span', { class: 'sec' }, `Version ${r.version}`) : null, why ? h('span', { class: 'rs-why' }, h('span', { class: 'i', prop: { innerHTML: ic('error') } }), why) : null));
}

// ---------- the failover servers: a lane per failover group with its servers in their order, and those not in a group

function failoverLanes(f) {
  const may = can('management');
  const card = (s, i, g) => {
    const [t, why] = reachOf(s);
    const st = why ? stateWord(t === 'ok' ? 'done' : t === 'bad' ? 'error' : 'minuscircle', why, t === 'ok' ? 'on' : t === 'bad' ? 'bad' : 'off') : null;
    const last = g ? g.servers.length - 1 : -1;
    return h('div', { class: `fo-card${s.enabled === false ? ' is-off' : ''}`, tabindex: '0', role: 'button', dataset: { server: s.id } },
      h('span', { class: 'fo-ch' }, g ? h('span', { class: 'fo-place', 'aria-label': `Place ${i + 1}` }, String(i + 1)) : h('span', { class: 'rs-disc', prop: { innerHTML: ic('server') } }),
        h('span', { class: 'rs-name' }, h('span', { class: 'title' }, s.name), hostOf(s) ? h('span', { class: 'sub mono' }, hostOf(s)) : null),
        g && may && g.servers.length > 1 ? h('span', { class: 'fo-ud' },
          h('button', { class: 'pill tiny icon', type: 'button', disabled: i === 0, 'aria-label': `Move ${s.name} up`, 'data-tip': 'Move up', dataset: { move: String(i - 1) }, prop: { innerHTML: ic('up1') } }),
          h('button', { class: 'pill tiny icon', type: 'button', disabled: i === last, 'aria-label': `Move ${s.name} down`, 'data-tip': 'Move down', dataset: { move: String(i + 1) }, prop: { innerHTML: ic('down1') } })) : null),
      st);
  };
  const lane = (g) => h('section', { class: 'fo-lane', dataset: g ? { group: g.id } : {} },
    h(g ? 'button' : 'div', { class: 'fo-laneh', type: g ? 'button' : null }, h('span', { class: `i${g ? ' acc' : ''}`, prop: { innerHTML: ic(g ? 'folder' : 'minuscircle') } }), h('span', { class: 'title' }, g ? g.name : 'Not in a group')),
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
      return { el, key: `fo:server:${el.dataset.server}`, group: g, server: el.dataset.server, items: () => [{ label: 'Open', icon: 'next', run: () => go(`fo:server:${el.dataset.server}`) },
        may && at > 0 && { label: 'Move up…', icon: 'up1', run: () => reorder(g, el.dataset.server, at - 1) }, may && at >= 0 && at < g.servers.length - 1 && { label: 'Move down…', icon: 'down1', run: () => reorder(g, el.dataset.server, at + 1) }] };
    }
    return g ? { el, key: `fo:group:${g.id}`, items: () => (can('management') ? groupItems(g) : []) } : null;
  };
  const groupItems = (g) => [{ label: 'Open group', icon: 'next', run: () => go(`fo:group:${g.id}`) }, { label: 'New failover group…', icon: 'plus', run: newFailoverGroup }, { label: 'Delete group…', icon: 'trash', danger: true, run: () => deleteFailoverGroup(g) }];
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
    else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) { e.preventDefault(); const b = t.el.getBoundingClientRect(); menu(t, b.left + 40, b.bottom); }
  });
  // A failover server one place earlier or later in its group: asked first, busy until Milestone answered and the lane shows it.
  async function reorder(g, serverId, at) {
    const s = g?.servers.find((x) => sameId(x.id, serverId));
    if (!s || at < 0 || at >= g.servers.length) return;
    if (await confirmDialog('Recording servers that use this group try its failover servers in this order.', { title: `Move “${s.name}” to place ${at + 1} in “${g.name}”?`, ok: 'Move',
      run: async () => { await post(`failover/servers/${s.id}/move`, { group: g.id, position: at }); await rereadServers(); paint(); } })) toast(`Moved “${s.name}” to place ${at + 1}`, { kind: 'ok' });
  }
  const [title, icon] = { recorders: ['Recording servers', 'server'], failover: ['Failover servers', 'server'], mobile: ['Mobile servers', 'server'] }[param];
  chrome({ title, icon, actions: param === 'failover' && can('management') ? [h('button', { class: 'pill primary', type: 'button', onclick: newFailoverGroup }, 'New failover group')] : [] });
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
    if (!main.isConnected) return; // another page shows by now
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
    draw: (tab, cfg, x) => [section('General', rowsOf(entries(cfg), 'Info', 'General', x), fact('Changed', day(cfg.group?.lastModified))), section('Milestone', fact('Id', cfg.group?.id || id, 'mono'))] });
  side.el.classList.add('one');
  chrome({ title: 'Failover group', icon: 'folder' });
  fill(main, h('div', { class: 'srv-page' }, side.el, servers));
  side.reload();
  return { update: () => true, dirty: side.dirty, save: side.save };
}

// ---------- one failover server

const FO_TABS = [['info', 'Info'], ['network', 'Network'], ['multicast', 'Multicast']];
const FO_FIELDS = [['Info', 'General', 'name', 'Name', { maxLength: NAME_AT_MOST }], ['Info', 'General', 'description', 'Description', { maxLength: 400 }], ['Info', 'General', 'enabled', 'Enabled'],
  ['Info', 'Failover', 'udpPort', 'Port for talking to the other failover servers (UDP)', PORT], ['Info', 'Failover', 'databasePath', 'Database path', { maxLength: 240, tip: 'A folder on the failover server, like E:\\MediaDatabase' }], ...PUBLIC, SOURCE];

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
    if (!main.isConnected) return; // another page shows by now
    const others = cfg.groups.filter((g) => !sameId(g.id, cfg.group));
    chrome({ title: cfg.server?.name || 'Failover server', icon: 'server', actions: !can('management') ? [] : [h('button', { class: 'pill', type: 'button', disabled: !others.length, 'data-tip': others.length ? null : 'There is no other failover group', onclick: () => move(cfg) }, 'Move to another group…')] });
  };
  function draw(tab, cfg, x) {
    const s = cfg.server || {};
    const all = entries(cfg);
    const group = cfg.groups.find((g) => sameId(g.id, cfg.group));
    if (tab === 'info') return [section('General', rowsOf(all, 'Info', 'General', x), fact('Host name', s.hostName), fact('Address', s.webServerUri), fact('Changed', day(s.lastModified))),
      section('Failover', group ? jump('Failover group', `${group.name} · place ${(s.position ?? 0) + 1}`, `fo:group:${group.id}`) : fact('Failover group', 'Not in a group'), rowsOf(all, 'Info', 'Failover', x)),
      section('Milestone', fact('Id', s.id || id, 'mono'))];
    if (tab === 'network') return [section('Public address', rowsOf(all, 'Network', 'Public address', x))];
    return section('Multicast', rowsOf(all, 'Multicast', 'Multicast', x));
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

const MOBILE_TABS = ['General', 'Connectivity', 'Performance', 'Investigations', 'Video Push', 'Notifications', 'Two-step verification'].map((t) => [t.toLowerCase().replace(/[^a-z]+/g, '-'), t]);

export function mobilePage(main, { chrome, param }) {
  const id = param;
  const entries = (cfg) => chosen(cfg.fields || [], 'mobile', cfg.mobile, cfg.definitions?.mobile);
  const show = (cfg) => { if (main.isConnected) chrome({ title: cfg.name || 'Mobile server', icon: 'server' }); };
  function draw(tab, cfg, x) {
    const title = MOBILE_TABS.find(([v]) => v === tab)[1];
    const all = entries(cfg);
    const groups = [...new Set(all.filter((e) => e.tab === title).map((e) => e.group))];
    return [cfg.canWrite ? null : hint('Milestone\'s API does not allow changing these settings.'),
      tab === 'general' ? section('Mobile server', fact('Name', cfg.name), fact('Version', cfg.version), fact('Address', cfg.address), fact('Changed', day(cfg.lastModified))) : null,
      groups.length ? groups.map((g) => section(g, rowsOf(all, title, g, x))) : h('ak-empty', { heading: 'Nothing here', text: 'This mobile server has no such settings.' })];
  }
  const side = pane({ tabs: MOBILE_TABS, store: 'oxc.mobile.tab', base: `mobile/${encodeURIComponent(id)}`, own: 'mobile', parts: new Set(), locked: !can('management'),
    read: async () => { const cfg = await get(`mobile/${encodeURIComponent(id)}`); show(cfg); return cfg; }, draw, entries, changed: rereadServers });
  chrome({ title: 'Mobile server', icon: 'server' });
  fill(main, h('div', { class: 'srv-page' }, side.el));
  side.reload();
  return { update: () => true, dirty: side.dirty, save: side.save };
}
