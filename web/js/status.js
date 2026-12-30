// System Status: the recording servers with their storage and their cameras as live pictures.
// The pages of one camera and of one hardware are in device.js.
// The service collects these figures only while somebody asks, so both pages ask every 5 seconds
// while they are on screen and stop when the tab is hidden or the page is left.
import { h, fill, icon, bytes, bitrate, byName, byNameOf, debounce, kept, keep, morph, plural, pool, toast, when, findToggle, moreWords, moreLine } from './util.js';
import { get, post } from './api.js';
import { S, onReset, can } from './state.js';
import { pager, menuAt, shareBar, sortable, formDialog } from './ui.js';
import { go } from './nav.js';
import { deviceLicences } from './licenses.js';
import { liveTiles, stateWord, asShown, setStarting } from './live.js';
import { xconnectorsList, connectorTone, connectorsStale } from './xstore.js';
import { stateOf } from './xconnectors.js';
import { serversData, reachOf, standInFor } from './servers.js';

export const EVERY = 5000;

// ---------- what the tree shows under "System Status": the last snapshot a page here has seen

let last = null;
let sign = '';
let changed = () => {};
/** The last answer of api/status/system, or null before a status page was opened. The tree never asks by itself. */
export const lastStatus = () => last;
/** Called when the recording servers, their names or their trouble changed. */
export function whenRecordersChange(fn) { changed = fn; }

/** A word on what is wrong with a recording server, or nothing. */
export function trouble(r) {
  if (!r.enabled) return '';
  const fo = standInFor(r.id);
  if (fo) return `failover ${fo.name} stands in`;
  if (!r.ok) return 'not connected';
  if ((r.storages || []).some((s) => s.available === false)) return 'storage missing';
  if ((r.storages || []).some((s) => s.level === 'bad')) return 'storage full';
  return '';
}

let cameras = new Map(); // recording server id -> its cameras, as the tree last read them
let hardware = new Map(); // recording server id -> its hardware (id, name, enabled, address, model, cameraIds)
let byCamera = new Map(); // camera id -> its row, over all recording servers
let byHardware = new Map();
let camSign = '';
let camerasMore = 0; // cameras Milestone has beyond those read for the tree
/** The cameras of a recording server as the tree last read them (name, state, reason). */
export const camerasIn = (recorderId) => cameras.get(recorderId) || [];
/** The hardware of a recording server as the tree last read it, each with the ids of its cameras. */
export const hardwareIn = (recorderId) => hardware.get(recorderId) || [];
/** One camera as the tree last read it, or nothing. */
export const cameraById = (id) => byCamera.get(id);
/** What the tree and the Cameras page say at their end when Milestone has more cameras than were read; nothing when all were. */
export const camerasLeftOut = () => (camerasMore ? moreWords(camerasMore, `Only ${(25 * 200).toLocaleString()} cameras are read.`) : '');
/** One hardware as the tree last read it, or nothing. */
export const hardwareById = (id) => byHardware.get(id);
/** Reads the tree's recording servers, hardware and cameras again now, after something was renamed or switched. */
export const rereadTree = () => readTree().catch(() => { /* the next round shows it */ });

/** Takes an answer of api/status/system as the last one: the tree follows it. */
export function remember(snapshot) {
  // Recording servers by name, as every list is (util.js); their storages as the service orders them: each recording
  // storage followed by its archives.
  snapshot.recorders?.sort(byNameOf);
  last = snapshot;
  const now = JSON.stringify((snapshot.recorders || []).map((r) => [r.id, r.name, trouble(r)]));
  if (now === sign) return;
  sign = now;
  changed();
}

let treeAsked = 0;
/**
 * Reads the recording servers, their hardware and their cameras for the tree: once at the start and then every
 * 30 s while the tab is shown. Answers the milliseconds until the next reading. The last reading that was
 * started counts: an older one that answers late changes nothing.
 */
async function readTree() {
  const mine = ++treeAsked;
  const s = await get('status/system');
  if (mine !== treeAsked) return 30000; // a later reading was started: that one counts
  remember(s);
  if (!s.ready) return 2000;
  const rows = [];
  let total = 0;
  for (let page = 0; page < 25; page++) { // 5000 cameras: more are not put into a tree
    const r = await get(`status/devices?page=${page}&take=200&sort=name`);
    rows.push(...r.rows);
    total = r.total || 0;
    if (rows.length >= r.total || !r.rows.length) break;
  }
  const hw = (await get('status/hardware')).rows || []; // out of the same snapshot: no request to Milestone
  if (mine !== treeAsked) return 30000;
  const now = JSON.stringify([rows.map((c) => [c.id, c.name, c.recorderId, c.state, c.recording]), hw.map((x) => [x.id, x.name, x.recorderId, x.enabled, x.address, x.cameraIds]), total]);
  if (now !== camSign) {
    camSign = now;
    camerasMore = Math.max(0, total - rows.length);
    const group = (list) => { const by = new Map(); for (const x of list) { if (!by.has(x.recorderId)) by.set(x.recorderId, []); by.get(x.recorderId).push(x); } return by; };
    cameras = group(rows);
    hardware = group(hw);
    byCamera = new Map(rows.map((c) => [c.id, c]));
    byHardware = new Map(hw.map((x) => [x.id, x]));
    changed();
  }
  return 30000;
}

// ---------- what was just added or enabled: followed until its recording server runs it
//
// Milestone needs some seconds to start a camera. Until then the lists still say "disabled" or
// "not running": such a camera is shown as starting instead (live.js), and asked about every
// three seconds, for a minute at most. It ends when the recording server runs it, or with the
// reason it gives for not doing so.

const START_EVERY = 3000;
const START_FOR = 60000;
const START_SETTLED = 12000; // a reason that stood this long is the reason
const coming = new Map(); // camera id -> { name, hardware, since, why, whySince }
let comingTimer = null;
let resting = false; // the Viewing mode shows, or nobody is signed in: nothing is asked
const followSoon = (ms) => { clearTimeout(comingTimer); if (coming.size && !resting) comingTimer = setTimeout(followComing, ms); };
/** Whether one of the cameras of a hardware is being started, or the hardware itself was just added. */
export const hardwareStarting = (id) => [...coming.values()].some((c) => c.hardware === id);

/** Follows cameras ({ id, name, hardware }) that were just added or enabled until they run. */
export function starting(list) {
  for (const c of list) {
    if (!c?.id) continue;
    coming.set(c.id, { name: c.name || '', hardware: c.hardware || '', since: Date.now(), why: '', whySince: 0 });
    setStarting(c.id, true);
  }
  changed();
  followSoon(1500);
}
/** Ends the following of cameras that were switched off again. */
export function notStarting(ids) {
  for (const id of ids) { coming.delete(id); setStarting(id, false); }
  changed();
}
/**
 * Reads the tree again until `shows()` holds: what was just changed in Milestone is in the tree
 * then. Tried for some 20 seconds; answers whether it came to hold.
 */
export async function treeShows(shows) {
  for (let i = 0; i < 12; i++) {
    try { await post('status/refresh'); } catch { /* the reading below says what there is */ }
    await rereadTree();
    if (shows()) return true;
    await new Promise((r) => { setTimeout(r, 1500); });
  }
  return false;
}
/** The cameras of a hardware that are switched on themselves: what starts when the hardware is enabled. */
export const startingHardware = (id) => starting((byHardware.get(id)?.cameraIds || []).map((cid) => byCamera.get(cid)).filter((c) => c && c.enabled !== false).map((c) => ({ id: c.id, name: c.name, hardware: id })));

async function followComing() {
  const ended = []; // [name, reason] of what did not come to run
  await pool([...coming.keys()], 4, async (id) => {
    const c = coming.get(id);
    let r = null;
    try { r = await get(`status/devices/${encodeURIComponent(id)}?fresh=1`); } catch { /* not known yet, or the service is away: asked again */ }
    if (!coming.has(id)) return;
    const now = Date.now();
    if (r) {
      const had = byCamera.get(id);
      if (had) Object.assign(had, r); // the tree shows what was just read
      const why = r.state === 'offline' && !/^Not (running|started$)/.test(r.reason || '') ? r.reason || 'Offline' : '';
      if (why !== c.why) { c.why = why; c.whySince = now; }
    }
    const over = now - c.since > START_FOR;
    const done = r && (r.state === 'online' || r.state === 'unlicensed' || (c.why && now - c.whySince >= START_SETTLED));
    if (!done && !over) return;
    coming.delete(id);
    setStarting(id, false);
    if (r?.state !== 'online') ended.push([c.name || r?.name || 'A camera', r?.state === 'unlicensed' ? 'not licensed' : r?.state === 'disabled' ? (r.reason || 'disabled').toLowerCase() : (r?.reason || 'the recording server does not report it')]);
  });
  if (ended.length) {
    const reasons = [...new Set(ended.map(([, why]) => why))];
    toast(ended.length === 1 ? `“${ended[0][0]}” did not start: ${ended[0][1]}.` : `${plural(ended.length, 'camera')} did not start: ${reasons.join('; ')}.`, { kind: 'warn' });
    rereadTree();
  }
  changed();
  followSoon(START_EVERY);
}

let treeTimer = null;
let treeWatch = 0; // grows with every start and stop: a round of an earlier watch ends
/** Starts keeping the tree's recording servers and cameras current. Safe to call again. */
export function watchTree() {
  clearTimeout(treeTimer);
  resting = false;
  followSoon(1500); // cameras that were being started when the watch ended
  const mine = ++treeWatch;
  const round = async () => {
    let wait = 30000;
    if (!document.hidden) { try { wait = await readTree(); } catch { /* asked again later */ } }
    if (mine === treeWatch) treeTimer = setTimeout(round, wait);
  };
  round();
}
/** Ends it: while the Viewing mode is on the screen, and when nobody is signed in. What was read stays. */
export function stopTree() {
  resting = true;
  treeWatch++;
  treeAsked++;
  clearTimeout(treeTimer);
  clearTimeout(comingTimer);
}
onReset(() => {
  stopTree();
  last = null; sign = ''; camSign = ''; camerasMore = 0;
  cameras = new Map(); hardware = new Map(); byCamera = new Map(); byHardware = new Map();
  for (const id of coming.keys()) setStarting(id, false);
  coming.clear();
});

/**
 * Calls `job` now and then every 5 s (or after the milliseconds it answers), as long as the page
 * is in the document and the tab is shown. `now()` asks at once, for a filter that changed.
 */
export function poll(main, job) {
  let timer = null;
  let over = false;
  const stop = () => { over = true; clearTimeout(timer); document.removeEventListener('visibilitychange', shown); };
  const round = async () => {
    clearTimeout(timer);
    if (over) return;
    if (!main.isConnected) { stop(); return; }
    if (document.hidden) return; // shown() begins again
    let wait = EVERY;
    try { wait = (await job()) || EVERY; } catch { /* the job says what went wrong */ }
    clearTimeout(timer);
    if (!main.isConnected) stop();
    else if (!over) timer = setTimeout(round, wait);
  };
  const shown = () => { if (!main.isConnected) stop(); else if (!document.hidden) round(); };
  document.addEventListener('visibilitychange', shown);
  round();
  return { now: round, stop };
}

const settled = new WeakMap(); // box -> what settle() put there last
/** Puts `kids` into `box` only when they differ from what is there: no flicker every 5 s, the focus stays. */
export function settle(box, ...kids) {
  const next = h('div', {}, kids);
  const now = next.innerHTML;
  if (now === settled.get(box)) return;
  settled.set(box, now);
  // Keyboard focus on a row or button stays where it was: found again by its data attributes.
  const was = box.contains(document.activeElement) ? document.activeElement : null;
  const marks = (el) => [...el.attributes].filter((x) => x.name.startsWith('data-') && x.name !== 'data-tip').map((x) => `[${x.name}="${CSS.escape(x.value)}"]`).join('');
  // A button inside a row (move up, move down) is found inside that row.
  const row = was?.parentElement?.closest('[data-id], [data-server]');
  const mark = was && marks(was) ? `${row && box.contains(row) ? `${row.localName}${marks(row)} ` : ''}${was.localName}${marks(was)}` : '';
  box.replaceChildren(...next.childNodes);
  if (mark) box.querySelector(mark)?.focus({ preventScroll: true });
}

/** A banner that says a sentence, or hides when there is none. */
export function tell(banner, text) {
  (banner.querySelector('.ak-bt') || banner).textContent = text || '';
  banner.hidden = !text;
}

// ---------- pieces both pages show

export const keeps = (minutes) => (minutes >= 2880 ? `${Math.round(minutes / 1440)} days` : minutes >= 120 ? `${Math.round(minutes / 60)} hours` : `${minutes} minutes`);

function sourceBanners(s) {
  const names = { inventory: 'The list of cameras', token: 'The login for the recording servers' };
  return Object.entries(s.sources || {}).filter(([, v]) => v && v.ok === false).map(([k, v]) => h('ak-banner', { kind: 'bad' }, v.error || `${names[k] || k} could not be read from Milestone.`));
}

/** Why a camera is not online, in words; nothing for one that is, and for one switched off (its state says it). */
const whyOf = (row) => { const why = row.state === 'online' ? '' : asShown(row).reason || ''; return /^disabled$/i.test(why) ? '' : why; };

/** The cameras as a table, for those who want the figures. A press on a row opens the camera's settings. */
/** Opens a camera's settings, in the tree under its recording server. `row` is its status row. */
const openCamera = (row) => { if (row?.id && row.recorderId) go(`status/recorder:${row.recorderId}/cam:${row.id}`); };

function deviceTable(withRecorder) {
  const table = h('ak-table', { density: 'compact', empty: 'No camera matches', label: 'Cameras', selectable: true, class: 'devices' });
  table.columns = [
    { key: 'name', label: 'Camera', width: '18%' },
    { key: 'state', label: 'State', width: '104px', render: (row) => h('span', { 'data-tip': whyOf(row) || null }, stateWord(row)) }, // why, also where the column Why has no room
    { key: 'reason', label: 'Why', render: (row) => { const why = whyOf(row); return h('span', { 'data-tip': why || null }, why); } },
    // Over all recording servers the server takes the place of codec and frame rate.
    withRecorder ? { key: 'recorderName', label: 'Recording server', width: '18%' } : null,
    { key: 'width', label: 'Resolution', width: '92px', format: (v, row) => (row.width && row.height ? `${row.width} × ${row.height}` : '') },
    withRecorder ? null : { key: 'codec', label: 'Codec', width: '52px', format: (v) => (/^unknown$/i.test(v || '') ? '' : v || '') },
    withRecorder ? null : { key: 'fps', label: 'fps', width: '36px', align: 'end', format: (v) => (v ? Math.round(v * 10) / 10 : '') },
    { key: 'bytesPerSecond', label: 'Bitrate', width: '84px', align: 'end', format: (v) => (v ? bitrate(v) : '') },
    { key: 'recording', label: 'Recording', width: '88px', render: (row) => (row.recording ? h('span', { class: 'rec-on' }, 'Recording') : '') },
  ].filter(Boolean).map((c) => ({ ...c, sort: true })); // every column sorts by a press on its head
  // The columns follow the rows: all online (the filter Online) needs no state and no reason; none online (Problems)
  // has no figures, only state and why; a mix has Why only while a row has a reason.
  const all = table.columns;
  const FIGURES = new Set(['width', 'codec', 'fps', 'bytesPerSecond', 'recording']);
  const sets = { online: all.filter((c) => c.key !== 'state' && c.key !== 'reason'), problems: all.filter((c) => !FIGURES.has(c.key)), plain: all.filter((c) => c.key !== 'reason') };
  // `ordered`: the service gave the rows in the order of the chosen column, over all pages (`sortParam`). Otherwise the
  // rows that are here are ordered: a camera without a value in the column is last, upwards and downwards.
  // Beside the sheet of a recording server the table has a few hundred pixels: the columns that have room stay, the
  // most wanted first, so that nothing has to be scrolled sideways. The name takes what is left.
  const NEEDS = { name: 160, state: 124, reason: 170, recorderName: 180, width: 112, codec: 72, fps: 56, bytesPerSecond: 104, recording: 108 };
  const WANTED = ['name', 'state', 'bytesPerSecond', 'recorderName', 'fps', 'width', 'recording', 'reason', 'codec']; // the most wanted first
  const fitting = (cols) => {
    const room = table.clientWidth || 1040;
    if (cols.reduce((sum, c) => sum + NEEDS[c.key], 34) <= room) return cols;
    let left = room - 34;
    const stay = new Set();
    for (const key of WANTED) {
      if (!cols.some((c) => c.key === key) || (stay.size >= 2 && NEEDS[key] > left)) continue; // name and state stay whatever the room
      stay.add(key);
      left -= NEEDS[key];
    }
    return cols.filter((c) => stay.has(c.key)).map((c) => (c.key === 'name' ? { ...c, width: null } : c));
  };
  let [shownKeys, shownRows, shownOrdered] = ['', null, false];
  let room = 0;
  const sized = 'ResizeObserver' in window ? new ResizeObserver(() => {
    if (!table.isConnected) return;
    const now = table.clientWidth;
    if (Math.abs(now - room) < 8 || !shownRows) { room = room || now; return; }
    room = now;
    table.show(shownRows, true); // the rows are in their order already
  }) : null;
  sized?.observe(table);
  table.stop = () => sized?.disconnect();
  table.show = (rows, ordered = false) => {
    const online = rows.filter((row) => row.state === 'online').length;
    const want = fitting(rows.length && online === rows.length ? sets.online : rows.length && !online ? sets.problems : rows.some((row) => whyOf(row)) ? all : sets.plain);
    const keys = want.map((c) => c.key).join(' ');
    if (shownKeys !== keys) { shownKeys = keys; table.columns = want; }
    [shownRows, shownOrdered] = [rows, ordered];
    const sort = table.getAttribute('sort') || '';
    const col = all.find((c) => c.key === sort.replace(/^-/, ''));
    if (!ordered && col) {
      const value = (row) => { const v = col.format ? col.format(row[col.key], row) === '' ? '' : row[col.key] : row[col.key]; return v === null || v === undefined || v === '' || v === false ? null : v; };
      rows = [...rows].sort((a, b) => {
        const [x, y] = [value(a), value(b)];
        if (x === null || y === null) return (x === null) - (y === null);
        const r = typeof x === 'number' && typeof y === 'number' ? x - y : byName(String(x), String(y));
        return sort.startsWith('-') ? -r : r;
      });
    }
    // The table of the kit would put a row without a value first when sorted downwards: it keeps the order given here.
    rows.forEach((row, i) => Object.defineProperty(row, '__sort', { value: { [sort.replace(/^-/, '')]: sort.startsWith('-') ? -i : i }, configurable: true }));
    table.rows = rows;
  };
  /** The order to ask the service for: the column that is chosen, a minus in front downwards. */
  table.sortParam = () => encodeURIComponent(table.getAttribute('sort') || 'name');
  // A press opens the camera's settings, not its picture (owner, 2026-12-23).
  table.addEventListener('rowclick', (e) => openCamera(e.detail));
  // The column it is sorted by is kept in this browser, as that of the plain tables (`sortable`).
  const store = 'oxc.sort.cameras.recorder';
  if (kept(store)) table.setAttribute('sort', kept(store));
  // A press on a head: the choice is kept and the rows are asked for anew in that order (`resorted`, set by the page).
  table.addEventListener('click', (e) => { if (e.target.closest('th [data-sort]')) setTimeout(() => { keep(store, table.getAttribute('sort') || ''); table.resorted(); }); });
  table.resorted = () => table.show(shownRows || []);
  return table;
}

// ---------- the whole system: the Overview
//
// One measure and three bands: four figures of one anatomy, the servers over the whole width, and a line of up to
// three cards. There is no list of what is wrong: each figure, the row of a recording server and of its storage
// and the warning rows say it where it belongs. What is pressed says where it leads in `data-act` ("go:<page>" or "cams:<state>"), and one
// listener of the page hears it: so new figures are written into the rows that are there (`morph`)
// and nothing is built again under the pointer or the focus.

const NUM = new Intl.NumberFormat();
export const ONE = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });
export const n = (v) => NUM.format(v ?? 0);
export const ICON = { ok: 'check', warn: 'warn', bad: 'warn', off: 'pause', idle: 'info' };
export const mark = (name, tone = '') => icon(name, `ov-i${tone ? ` is-${tone}` : ''}`);
const chevron = () => icon('chevron', 'ov-i ov-go');

/** One of the four figures: label with icon, number with unit, meter, one line with the icon of its state. */
export const figure = (act, icon, label, value, unit, bar, tone, note, tip) => h('button', { class: 'ov-fig', type: 'button', dataset: { act } },
  h('span', { class: 'ov-label' }, mark(icon), label),
  h('span', { class: 'ov-num' }, h('b', {}, value), unit ? h('span', {}, unit) : null),
  bar,
  h('span', { class: 'ov-note', 'data-tip': tip || null }, mark(ICON[tone], tone), h('span', {}, note)));

/** A row of a list: an icon or none, what it is, a number or none; a button when it leads somewhere. */
export const line = (act, icon, text, value = null, cls = '') => h(act ? 'button' : 'div', { class: `ov-row${cls ? ` ${cls}` : ''}`, type: act ? 'button' : null, dataset: act ? { act } : null },
  icon, h('span', { class: 'ov-what' }, text), value === null ? null : h('span', { class: 'ov-val' }, value), act ? chevron() : null);

export const card = (title, more, ...kids) => h('section', { class: 'ov-card' },
  h('header', {}, h('h3', {}, title), more ? h('button', { class: 'ov-more', type: 'button', dataset: { act: more[0] } }, more[1]) : null), ...kids);

/** The storage that matters most of a list: one that is gone, else the fullest that has figures. */
const worst = (list) => list.find((x) => x.available === false) || list.filter((x) => x.percent !== null && x.percent !== undefined).sort((a, b) => b.percent - a.percent)[0] || null;

export function cameraFigure(c) {
  const [total, off, gone, bare, unknown] = [c.cameras ?? 0, c.disabled ?? 0, c.offline ?? 0, c.unlicensed ?? 0, c.unknown ?? 0];
  const wrong = [gone ? `${n(gone)} offline` : null, bare ? `${n(bare)} not licensed` : null].filter(Boolean);
  const note = !total ? 'Milestone lists no cameras' : [...(wrong.length ? wrong : total > off ? ['All online'] : []), `${n(off)} disabled`].join(' · ');
  return figure('cams:', 'cctv', 'Cameras online', n(c.online), `of ${n(total - off)} enabled`,
    shareBar([[c.online ?? 0, 'ok', 'Online'], [gone, 'bad', 'Offline'], [bare, 'warn', 'Not licensed'], [unknown, 'off', 'Unknown']]), !total ? 'idle' : wrong.length ? 'warn' : 'ok', note, note);
}

export function recorderFigure(recorders) {
  const ok = recorders.filter((r) => r.ok).length;
  const off = recorders.filter((r) => !r.enabled).length;
  const down = recorders.length - ok - off;
  const covered = recorders.filter((r) => r.enabled && standInFor(r.id)).length;
  const traffic = recorders.reduce((sum, r) => sum + (r.bytesPerSecond || 0), 0);
  const note = !recorders.length ? 'Milestone lists no recording servers'
    : [down ? `${n(down)} not connected` : null, covered ? `${n(covered)} on failover` : null, !down && !covered ? (traffic ? `${bitrate(traffic)} of video` : ok ? 'All connected' : null) : null, off ? `${n(off)} disabled` : null].filter(Boolean).join(' · ');
  return figure('go:recorders', 'server', 'Recording servers', n(ok), `of ${n(recorders.length)} connected`,
    shareBar([[ok, 'ok', 'Connected'], [down, 'bad', 'Not connected'], [off, 'off', 'Disabled']]), !recorders.length ? 'idle' : down ? 'bad' : covered ? 'warn' : ok ? 'ok' : 'off', note, note);
}

export function storageFigure(recorders) {
  const all = recorders.flatMap((r) => (r.storages || []).map((st) => ({ ...st, recorder: r.id })));
  const gone = all.filter((x) => x.available === false).length;
  const top = worst(all.filter((x) => x.available !== false));
  const label = all.length > 1 ? 'Fullest storage' : 'Storage';
  if (!top) return figure('go:recorders', 'database', label, '–', '', shareBar([]), gone ? 'bad' : 'idle', gone ? `${plural(gone, 'storage')} not available` : 'No figures yet');
  const full = all.filter((x) => x.available !== false && x.level !== 'ok').length;
  const note = gone ? `${plural(gone, 'storage')} of ${n(all.length)} not available` : full > 1 ? `${n(full)} of ${plural(all.length, 'storage')} nearly full` : `${bytes(top.free)} free · ${plural(all.length, 'storage')}`;
  return figure(`go:status/recorder:${top.recorder}`, 'database', label, ONE.format(top.percent), '% full',
    shareBar([[top.percent, top.level, 'Used', bytes(top.used)], [Math.max(0, 100 - top.percent), '', 'Free', bytes(top.free)]]), gone ? 'bad' : top.level, note, `${top.name}: ${note}`);
}

export function licenceFigure(f) {
  if (!f?.known) return figure('go:licenses', 'tag', 'Device licences', '–', '', shareBar([]), 'idle', f ? 'Milestone gives no figures' : 'No figures yet');
  const free = f.free ?? 0;
  const wrong = [[f.graceExpired, 'grace period expired'], [f.notLicensed, 'without licence'], [f.inGrace, 'in grace period']].filter((x) => x[0] > 0).map((x) => `${n(x[0])} ${x[1]}`);
  const state = wrong.length ? wrong : [f.activated === f.used ? 'all activated' : `${n(f.activated)} activated`];
  const note = (f.total === null ? [...state, 'Milestone names no total'] : [`${n(free)} free`, ...state]).join(' · ');
  return figure('go:licenses', 'tag', 'Device licences', n(f.used), f.total === null ? 'in use' : `of ${n(f.total)} in use`,
    shareBar([[f.activated, 'ok', 'Activated'], [f.inGrace, 'warn', 'In grace period'], [f.graceExpired, 'bad', 'Grace period expired'], [f.total === null ? 0 : free, '', 'Free']]),
    f.state, note, [f.line, ...(f.warnings || []).map((w) => w.text)].filter(Boolean).join(' · '));
}

/** A storage as a line of its recording server's cell: name, how long it keeps, how full as a bar and as a figure.
 * The tip is on the words and figures; the bar has its own. */
function storageLine(st) {
  const gone = st.available === false;
  const none = gone || st.percent === null || st.percent === undefined;
  const name = `${st.name}${st.archive ? ' (archive)' : ''}`;
  const span = !gone && st.retainMinutes ? keeps(st.retainMinutes) : '';
  const about = [name, gone ? 'not available' : span ? `keeps ${span}` : null].filter(Boolean).join(' · ');
  const tip = gone ? st.path || about : `${about} · ${bytes(st.free)} free of ${bytes(st.total)}`;
  return [h('span', { 'data-tip': tip }, name),
    ...(gone ? [h('span', { class: 'ov-gone', 'data-tip': tip }, 'not available')] : [h('small', { 'data-tip': tip }, span),
      shareBar(none ? [] : [[st.percent, st.level === 'ok' ? 'fill' : st.level, 'Used', bytes(st.used)], [Math.max(0, 100 - st.percent), '', 'Free', bytes(st.free)]])]),
    h('b', { 'data-tip': tip }, st.level === 'ok' ? null : mark('warn', st.level), none ? '–' : `${ONE.format(st.percent)} %`)];
}

/**
 * A recording server as rows of the table: its own row with all its storages, the recording storages before the archives
 * (as the service sends them), and under a server that is not connected the reason the service has.
 */
function recorderRows(r) {
  const fo = r.enabled && standInFor(r.id);
  const [tone, word, icon] = !r.enabled ? ['off', 'Disabled', 'pause'] : fo ? ['warn', `Failover ${fo.name} stands in`, 'warn'] : r.ok ? ['ok', 'Connected', 'check'] : ['bad', 'Not connected', 'warn'];
  const stos = r.storages || [];
  const why = !r.ok && r.enabled ? r.error || (r.attach && r.connection ? `It says it is ${r.attach} / ${r.connection}, not Attached / Connected.` : '') : '';
  // What a column sorts by (sortable of ui.js), where the cell shows more than one figure.
  const cell = (cls, ...kids) => h('td', { class: cls || null, role: 'cell' }, kids);
  const by = (value, td) => { td.dataset.value = value ?? ''; return td; };
  const act = `go:status/recorder:${r.id}`;
  return [h('tr', { class: why ? 'has-why' : null, role: 'row' },
    by(r.name, cell('', h('button', { class: 'ov-server', type: 'button', dataset: { act } }, mark(icon, tone), h('span', { class: 'ov-two' }, h('strong', {}, r.name), h('small', {}, word))))),
    by(r.camerasOnline, cell('num', h('span', { class: 'ov-two' }, `${n(r.camerasOnline)} online`, r.camerasOffline ? h('small', {}, `${n(r.camerasOffline)} offline`) : null))),
    // What it receives from the cameras, and of that what it records; what goes out to clients Milestone does not tell.
    by(r.ok && r.bytesPerSecond ? r.bytesPerSecond : null, cell('num ov-wide', r.ok && r.bytesPerSecond ? bitrate(r.bytesPerSecond) : '–')),
    by(r.ok && r.bytesPerSecond ? r.recordedBytesPerSecond || 0 : null, cell('num ov-wide', r.ok && r.bytesPerSecond ? bitrate(r.recordedBytesPerSecond || 0) : '–')),
    // The storages lie above the area the server's button spreads over the row (for their tips), so they lead there too.
    by(Math.max(-1, ...stos.map((x) => x.percent ?? -1)) >= 0 ? Math.max(...stos.map((x) => x.percent ?? -1)) : null, cell('', stos.length ? h('span', { class: 'ov-stos', dataset: { act } }, stos.map(storageLine)) : h('span', { class: 'sec' }, '–')))),
  why ? h('tr', { class: 'ov-why', role: 'row', 'data-follows': '' }, cell('', h('span', {}, mark('warn', 'bad'), h('span', {}, why)))) : null];
}

/** The last answer of `status/mobile`, for administrators: read with the Overview while there is a mobile server. */
let mobileNow = null;
onReset(() => { mobileNow = null; });

/** The failover and mobile servers, as the tree last read them (servers.js): a row each, with its group or kind, how it is
 * and, of a mobile server, its version (a failover server tells none). `use(server)` says what stands at the right of a
 * mobile server's row. None of them: nothing. */
export function otherServerRows(use = () => null) {
  const data = serversData();
  const fo = data?.failover;
  const all = [...(fo?.groups || []).flatMap((g) => g.servers.map((s) => [s, `Failover · ${g.name}`, `fo:server:${s.id}`])),
    ...(fo?.ungrouped || []).map((s) => [s, 'Failover · Not in a group', `fo:server:${s.id}`]),
    ...(data?.mobile || []).map((s) => [s, 'Mobile server', `mobile:${s.id}`, use(s)])];
  if (!all.length) return null;
  const TONE_ICON = { ok: 'check', bad: 'warn', warn: 'warn', work: 'sync', off: 'pause' };
  return h('div', { class: 'ov-rows' }, all.map(([s, what, key, value = null]) => {
    const [tone, why] = reachOf(s);
    return line(`go:${key}`, mark(TONE_ICON[tone] || 'clock', tone || 'idle'), h('span', { class: 'ov-two' }, h('strong', {}, s.name), h('small', {}, why ? `${what} · ${why}` : what)), value, 'ov-plain');
  }));
}
export function otherServersCard() {
  const rows = otherServerRows();
  return rows ? card('Failover and mobile servers', null, rows) : null;
}

/** How many use the mobile app through this mobile server and what goes out to them; nothing when nobody does or nothing was read. */
function mobileUse(server) {
  const users = mobileNow?.servers?.find((m) => m.id === server.id)?.status?.users || [];
  return users.length ? `${plural(users.length, 'user')} · ${bitrate(users.reduce((sum, u) => sum + (u.bytesOut || 0), 0))}` : null;
}

/** Who is connected, for administrators, in one card: who uses the Smart Client, the Management Client (both of Milestone's Event
 * Server) or OpenXClient (its own sessions, there also when Milestone's list is not), the same name, kind and address in one row
 * (`status/online`), then a row per user of the mobile app with what goes out to them (`status/mobile`). Nothing read: no card. */
let onlineNow = null;
onReset(() => { onlineNow = null; });
function connectedCard() {
  const { ready, error, clients = [], more } = onlineNow || {};
  const servers = mobileNow?.servers || [];
  const users = servers.flatMap((m) => (m.status?.users || []).map((u, i) => [m, { ...u, name: u.name || `User ${i + 1}` }]));
  // Read over http (the https address did not answer, or Milestone names none): said here too, per mobile server.
  const plain = servers.filter((m) => m.warning).map((m) => h('ak-banner', { kind: 'warn' }, servers.length > 1 ? `${m.name}: ${m.warning}` : m.warning));
  if (!onlineNow && !users.length && !plain.length) return null;
  const several = new Set(users.map(([m]) => m.id)).size > 1;
  const rows = [...clients.map((c) => line(null, null,
    h('span', { class: 'ov-two' }, h('strong', {}, c.name || 'Unknown user')),
    [c.count > 1 ? `${n(c.count)} connections` : null, c.kind, c.address].filter(Boolean).join(' · '), 'ov-plain')),
  ...users.map(([m, u]) => line(`go:mobile:${m.id}`, null,
    h('span', { class: 'ov-two' }, h('strong', {}, u.name), several ? h('small', {}, m.name) : null), `Mobile app · ${bitrate(u.bytesOut)} @ ${plural((u.connections || []).length, 'connection')}`, 'ov-plain'))]; // what goes out to the app; the mobile server's own figure
  const calm = onlineNow && (error || !ready || !rows.length) ? h('div', { class: 'ov-calm' }, error ? mark('warn', 'warn') : mark('info', 'idle'), error || (ready ? 'Nobody is connected now.' : 'Asking Milestone who is connected…')) : null;
  return card(h('span', { 'data-tip': 'Who uses the Smart Client, the Management Client or OpenXClient now. Somebody who left may be listed for some minutes.' }, 'Connected now'), null,
    plain, rows.length ? h('div', { class: 'ov-rows ov-many' }, rows, more ? h('div', { class: 'ov-calm' }, `${n(more)} more`) : null) : null, calm);
}

/** How a certificate is, for its row: rank (worst first), tone, icon, word. */
function certState(r) {
  if (!r.encrypted) return [5, 'idle', 'info', 'Not encrypted'];
  if (!r.certificate) return [1, 'warn', 'warn', r.error];
  const left = Math.floor((new Date(r.certificate.notAfter) - Date.now()) / 86400000);
  if (left < 0) return [0, 'bad', 'error', 'Expired'];
  if (new Date(r.certificate.notBefore) > Date.now()) return [0, 'bad', 'error', 'Not valid yet'];
  return left < 30 ? [2, 'warn', 'warn', `${plural(left, 'day')} left`] : [3, 'ok', 'check', `${plural(left, 'day')} left`];
}

/** Until when the certificates of Milestone's servers and services are valid: only to look at, nothing is changed here. */
function certificateStatus() {
  const box = h('div', { class: 'cert-status' });
  const until = (r) => (r.certificate ? new Date(r.certificate.notAfter).getTime() : 0);
  const load = async () => {
    const { rows, unread, more } = await get('status/certificates');
    const list = rows.map((r) => [r, certState(r)]).sort(([a, x], [b, y]) => x[0] - y[0] || until(a) - until(b));
    fill(box, unread.length ? h('ak-banner', { kind: 'warn' }, `Milestone did not list these: ${unread.join(', ')}.`) : null,
      h('div', { class: 'ov-rows' }, list.map(([r, [, tone, sign, word]]) => {
        const issuer = r.certificate?.issuer.match(/CN=([^,]+)/)?.[1] || r.certificate?.issuer;
        return line(null, mark(sign, tone), h('span', { class: 'ov-two' }, h('strong', {}, r.names.join(', ')), h('small', {}, [r.address, issuer ? `issued by ${issuer}` : null].filter(Boolean).join(' · '))),
          h('span', { class: 'ov-two' }, h('span', {}, word), r.certificate ? h('small', {}, `until ${when(r.certificate.notAfter, 'date')}`) : null), 'ov-plain');
      })), moreLine(more, ''));
  };
  fill(box, h('ak-empty', { kind: 'loading', heading: 'Asking the servers for their certificates' }));
  load().catch((e) => fill(box, h('ak-banner', { kind: 'bad' }, e.message)));
  return formDialog({ title: 'Certificate Status', wide: true, body: box, enter: false, cancel: 'Close', primary: { label: 'Check again', run: async () => { await load(); return false; } } });
}

const CONNECTORS_SHOWN = 8;
/** The connectors of XRules with their state, those in trouble first; none where there are none. The tree keeps the list current. */
function connectorsCard() {
  const all = xconnectorsList();
  if (!all?.length) return null;
  const rank = { bad: 0, '': 1, ok: 2, off: 3 };
  const list = [...all].sort((a, b) => rank[connectorTone(a)] - rank[connectorTone(b)]); // by name within each
  const icons = { bad: ['error', 'bad'], '': ['clock', 'idle'], ok: ['check', 'ok'], off: ['pause', 'off'] };
  return card('Connectors', ['go:xrules/connectors', 'All connectors'], h('div', { class: 'ov-rows' },
    list.slice(0, CONNECTORS_SHOWN).map((c) => { const { word } = stateOf(c); return line(`go:xrules/connectors/${c.id}`, mark(...icons[connectorTone(c)]), c.name, h('span', { 'data-tip': connectorsStale() || word }, word), 'ov-state'); }),
    list.length > CONNECTORS_SHOWN ? line('go:xrules/connectors', null, `${n(list.length - CONNECTORS_SHOWN)} more`, null, 'quiet') : null));
}

/** The cameras by state: a bar, and a key per state that opens the list of the cameras in it (`cams:<state>`). */
export function camerasCard(c) {
  const parts = [['online', 'Online', 'ok', 'check'], ['offline', 'Offline', 'bad', 'cameraoff'], ['unlicensed', 'Not licensed', 'warn', 'lock'], ['disabled', 'Disabled', 'off', 'pause'], ['unknown', 'Unknown', 'off', 'info']]
    .map(([key, label, tone, icon]) => ({ key, label, tone, icon, n: c[key] ?? 0 })).filter((x) => x.n || x.key !== 'unknown');
  return card('Cameras', ['go:dev:cameras', 'All cameras'],
    h('div', { class: 'ov-split' }, shareBar(parts.map((x) => [x.n, x.tone, x.label]))),
    h('div', { class: 'ov-legend' }, parts.map((x) => h('button', { class: 'ov-key', type: 'button', dataset: { act: `cams:${x.key}` } }, h('span', {}, mark(x.icon, x.tone), x.label), h('b', {}, n(x.n))))));
}

const STATES = [['', 'All'], ['online', 'Online'], ['offline', 'Offline'], ['unlicensed', 'Not licensed'], ['disabled', 'Disabled']];

export function statusPage(main, { chrome, options }) {
  const notes = h('div', { class: 'status-box' });
  const body = h('div', {});
  const cams = h('div', { class: 'status-cams' });
  let list = null; // the cameras below, once a figure asked for them: { state, term, page, table, pages, asked }

  const camerasOf = (state) => {
    if (!list) {
      list = { state, term: '', page: 0, asked: 0, table: deviceTable(true), failed: h('ak-banner', { kind: 'bad', class: 'status-box', hidden: true }) };
      list.pages = pager((to) => { list.page = to; loadCameras(); });
      list.table.resorted = () => { list.page = 0; loadCameras(); };
      list.seg = h('ak-seg', { value: state, label: 'State' }, STATES.map(([v, t]) => h('option', { value: v }, t)));
      list.seg.addEventListener('change', (e) => { if (e.target === list.seg) { list.state = e.detail; list.page = 0; loadCameras(); } });
      const search = debounce(() => { if (list) { list.page = 0; loadCameras(); } }, 300);
      fill(cams,
        h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Cameras'), h('button', { class: 'pill tiny', type: 'button', onclick: () => { list = null; fill(cams); } }, 'Hide')),
        h('div', { class: 'bar' }, list.seg, h('span', { class: 'bar-gap' }), list.pages.el, findToggle(h('ak-field', { type: 'search', placeholder: 'Search cameras…', oninput: (e) => { list.term = e.currentTarget.value; search(); } }), 'Search cameras')),
        list.failed, list.table);
    } else {
      list.state = state;
      list.page = 0;
      list.seg.value = state;
    }
    loadCameras().then(() => cams.scrollIntoView({ behavior: 'smooth', block: 'start' }));
  };

  async function loadCameras() {
    if (!list) return;
    const mine = ++list.asked;
    const at = list;
    try {
      const r = await get(`status/devices?state=${at.state}&q=${encodeURIComponent(at.term)}&page=${at.page}&take=50&sort=${at.table.sortParam()}`);
      if (list !== at || mine !== at.asked) return; // an older answer that came late
      tell(at.failed, '');
      at.table.show(r.rows, true);
      at.pages.set(r);
    } catch (e) {
      if (list !== at || mine !== at.asked) return;
      tell(at.failed, e.message);
    }
  }

  // What is pressed says where it leads: the rows stay the same elements while their figures change.
  main.addEventListener('click', (e) => {
    const act = e.target.closest?.('[data-act]')?.dataset.act;
    if (!act) return;
    const to = act.slice(act.indexOf(':') + 1);
    if (act.startsWith('cams:')) camerasOf(to); else go(to);
  });

  function show(s) {
    remember(s);
    settle(notes, sourceBanners(s));
    if (!s.ready) {
      fill(body, h('ak-empty', { kind: 'loading', heading: 'Asking the recording servers' }));
      return 1000; // soon again
    }
    const c = s.counts || {};
    const recorders = s.recorders || [];
    // Who is connected, users and roles and the connectors are for administrators: the others get the figures and the servers.
    const people = S.admin ? options?.people?.() || null : null;
    const servers = card('Servers', ['go:recorders', 'All servers'],
      recorders.length ? h('table', { class: 'ov-table', role: 'table' },
        h('thead', { role: 'rowgroup' }, h('tr', { role: 'row' }, [['', 'Server'], ['num', 'Cameras'], ['num ov-wide', 'Incoming'], ['num ov-wide', 'Recorded'], ['', 'Storage']].map(([cls, text]) => h('th', { class: cls || null, role: 'columnheader' }, text)))),
        h('tbody', { role: 'rowgroup' }, recorders.map(recorderRows))) : h('div', { class: 'ov-calm' }, mark('info', 'idle'), 'Milestone lists no recording servers.'),
      otherServerRows(mobileUse));
    const three = [connectedCard(), people ? card('Users and roles', null, h('div', { class: 'ov-rows' },
      line('go:users:basic', null, 'Users', n(people.users)), line('go:roles', null, 'Roles', n(people.roles)), line('go:groups', null, 'User groups', n(people.groups)),
      line('go:works', null, 'Work schedules', n(people.schedules)),
      people.schedules ? line('go:works', mark('clock', 'idle'), `${n(people.onShift)} on shift · ${n(people.deactivated)} deactivated · ${people.next ? `Next change ${people.next}` : 'No change ahead'}`, null, 'quiet') : null,
      line('go:users:warnings', mark(people.warnings ? 'warn' : 'check', people.warnings ? 'warn' : 'ok'), people.warnings ? (people.warnings === 1 ? 'One user has a warning' : `${n(people.warnings)} users have a warning`) : 'No warnings'))) : null,
    people ? connectorsCard() : null].filter(Boolean);
    const next = h('div', { class: 'ov' },
      h('section', { class: 'ov-card ov-figs' }, cameraFigure(c), recorderFigure(recorders), storageFigure(recorders), licenceFigure(deviceLicences(() => { if (last?.ready && main.isConnected) show(last); }))),
      servers, three.length ? h('div', { class: 'ov-three' }, three) : null);
    const sorted = next.querySelector('.ov-table');
    if (sorted) sortable(sorted, 'overview.recorders');
    const had = body.firstElementChild;
    if (had?.classList.contains('ov')) morph(had, next); else fill(body, next);
    return EVERY;
  }

  const failed = h('ak-banner', { kind: 'bad', class: 'status-box', hidden: true });

  // The page keeps itself current: it is read again every few seconds while it is shown (see poll).
  chrome({ title: 'Overview', icon: 'dashboard', actions: S.admin ? [h('button', { class: 'pill', type: 'button', onclick: certificateStatus }, 'Certificate Status'), h('button', { class: 'pill primary', type: 'button', onclick: () => go('statistics') }, 'Statistics')] : [] });
  main.classList.add('ov-page');
  fill(main, failed, notes, body, cams);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading the status' }));
  if (options?.state !== undefined) camerasOf(options.state);
  const loop = poll(main, async () => {
    loadCameras();
    try {
      const s = await get('status/system');
      if (!main.isConnected) return EVERY;
      // Who uses the mobile app, beside it: only administrators may know, and only where there is a mobile server.
      if (S.admin && serversData()?.mobile?.length) {
        try { mobileNow = await get('status/mobile'); } catch { mobileNow = null; }
        if (!main.isConnected) return EVERY;
      } else mobileNow = null;
      // Who is connected to the Event Server: administrators only too. The service reads it once a minute, for everybody.
      if (S.admin) {
        try { onlineNow = await get('status/online'); } catch { onlineNow = null; }
        if (!main.isConnected) return EVERY;
      }
      tell(failed, '');
      return show(s);
    } catch (e) {
      // What was shown stays; only a page that shows no figures yet says that there are none.
      if (!body.querySelector('.ov')) fill(body, h('ak-empty', { kind: 'error', heading: 'No status' }));
      tell(failed, e.message);
      return EVERY;
    }
  });
  return { update: () => { if (last && main.isConnected) show(last); return true; }, stop: () => { loop.stop(); list?.table.stop(); } }; // it reads its own data
}

// ---------- one recording server: its cameras as live tiles or as a list

const TILES = [4, 9, 16, 25, 36];
const FILTERS = [['', 'All'], ['online', 'Online'], ['problem', 'Problems']];

/**
 * Cameras as live tiles or as a list, with a filter, a search, pages and the choice of how many
 * tiles: what the page of a recording server, the page of all cameras and the page of a camera
 * group show. `rowsOf({ state, q, page, take })` answers { rows, total, page, take }; `none` says
 * that there are none. Several can be chosen: Ctrl toggles one, Shift takes the range, a plain
 * press opens the camera as ever, Escape clears. `o.menu(rows, { done })` gives what can be done
 * with the chosen ones (a menu on the right mouse button and under "Actions"); `o.del(rows)` is
 * what the Delete key does; `o.all` shows the recording server in the list.
 */
export function cameraWall(main, rowsOf, none = 'No cameras here', o = {}) {
  let filter = '';
  let term = '';
  let page = 0;
  let take = TILES.includes(Number(kept('oxc.status.tiles', 16))) ? Number(kept('oxc.status.tiles', 16)) : 16;
  let mode = kept('oxc.status.view', 'live') === 'list' ? 'list' : 'live';
  let asked = 0;
  let shown = []; // the rows on the page, in their order
  let anchor = ''; // where a range with Shift starts
  const picked = new Map(); // camera id: its row
  const tiles = new Map(); // camera id: its live view
  const failed = h('ak-banner', { kind: 'bad', class: 'status-box', hidden: true });
  const body = h('div', {});
  const grid = h('div', { class: 'live-grid' });
  const table = deviceTable(!!o.all);
  const pages = pager((to) => { page = to; load(); });
  if (o.ordered) table.resorted = () => { page = 0; load(); };
  pages.el.hidden = true;

  const clearTiles = () => {
    for (const v of tiles.values()) v.destroy();
    tiles.clear();
    grid.replaceChildren();
  };

  // ----- choosing several
  const selText = h('span', { class: 'grow' });
  const selBar = h('div', { class: 'selbar', hidden: true }, selText,
    o.menu ? h('button', { class: 'pill tiny primary', type: 'button', 'aria-haspopup': 'menu', onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(); showMenu(r.left, r.bottom + 4); } }, 'Actions ⋯') : null,
    h('button', { class: 'pill tiny', type: 'button', onclick: () => choose([]) }, 'Clear'));
  function mark() {
    for (const [id, v] of tiles) v.el.classList.toggle('picked', picked.has(id));
    for (const tr of table.querySelectorAll('tbody tr[data-at]')) tr.classList.toggle('picked', picked.has(table.rows?.[Number(tr.dataset.at)]?.id));
    selBar.hidden = !picked.size;
    selText.textContent = `${plural(picked.size, 'camera')} selected`;
  }
  function choose(rows) { picked.clear(); for (const r of rows) picked.set(r.id, r); mark(); }
  /** A press with Ctrl or Shift on the camera `id`: answers whether it was one. */
  function press(e, id) {
    const row = shown.find((r) => r.id === id);
    if (!row || !(e.ctrlKey || e.metaKey || e.shiftKey)) { if (picked.size) choose([]); anchor = id; return false; }
    e.preventDefault();
    e.stopPropagation();
    const from = shown.findIndex((r) => r.id === anchor);
    if (e.shiftKey && from >= 0) {
      const [a, b] = [from, shown.indexOf(row)].sort((x, y) => x - y);
      for (const r of shown.slice(a, b + 1)) picked.set(r.id, r);
    } else if (picked.has(id)) picked.delete(id);
    else picked.set(id, row);
    if (!e.shiftKey) anchor = id;
    mark();
    return true;
  }
  const idOf = (el) => { const tile = el.closest?.('.live'); if (tile) return [...tiles].find(([, v]) => v.el === tile)?.[0] || ''; const tr = el.closest?.('tbody tr[data-at]'); return tr ? table.rows?.[Number(tr.dataset.at)]?.id || '' : ''; };
  let menuAsked = 0;
  async function showMenu(x, y) {
    if (!o.menu || !picked.size) return;
    const mine = ++menuAsked;
    const items = await o.menu([...picked.values()], { done: () => { choose([]); load(); } });
    if (mine === menuAsked) menuAt(x, y, items, picked.size === 1 ? [...picked.values()][0].name : `${plural(picked.size, 'camera')} selected`);
  }
  for (const el of [grid, table]) {
    // Before the tile or the row hears it: a press with Ctrl or Shift chooses and opens nothing.
    el.addEventListener('click', (e) => { const id = idOf(e.target); if (id) press(e, id); }, true);
    el.addEventListener('mousedown', (e) => { if (e.shiftKey && idOf(e.target)) e.preventDefault(); }); // a range of cameras, not of their text
    el.addEventListener('contextmenu', (e) => {
      const id = idOf(e.target);
      if (!id || !o.menu) return;
      e.preventDefault();
      if (!picked.has(id)) choose(shown.filter((r) => r.id === id)); // the menu is about what was pressed
      showMenu(e.clientX, e.clientY);
    });
  }
  const keys = (e) => {
    if (e.defaultPrevented) return; // the tree or a row had the key already
    if (!picked.size || document.querySelector('dialog[open]') || e.target.closest?.('input, textarea')) return;
    if (e.key === 'Escape') { e.preventDefault(); choose([]); }
    else if (e.key === 'Delete' && o.del) { e.preventDefault(); o.del([...picked.values()], { done: () => { choose([]); load(); } }); }
  };
  document.addEventListener('keydown', keys);

  /** The tiles follow the rows: one that stays keeps its picture and is only told its new state. */
  function showTiles(rows) {
    liveTiles({ tiles, grid, rows, columns: Math.sqrt(take), into: body, open: openCamera });
  }

  function showRows(r) {
    pages.set(r);
    shown = r.rows;
    // What is chosen stays chosen while it is on the page, with its row as it is now.
    for (const id of [...picked.keys()]) { const now = shown.find((x) => x.id === id); if (now) picked.set(id, now); else picked.delete(id); }
    if (!r.rows.length) {
      clearTiles();
      fill(body, h('ak-empty', { heading: term || filter ? 'No camera matches' : none }));
    } else if (mode === 'live') showTiles(r.rows);
    else {
      clearTiles();
      table.show(r.rows, !!o.ordered);
      if (!table.isConnected) fill(body, table);
    }
    mark();
  }

  async function load() {
    const mine = ++asked;
    const size = mode === 'live' ? take : 50;
    try {
      const r = await rowsOf({ state: filter, q: term, page, take: size, sort: table.sortParam() });
      if (mine !== asked || !main.isConnected) return; // an older answer that came late
      // The last page emptied (cameras came back): show the one before.
      if (!r.rows.length && r.total > 0 && page > 0) { page = Math.max(0, Math.ceil(r.total / size) - 1); load(); return; }
      tell(failed, '');
      showRows(r);
    } catch (e) {
      if (mine !== asked || !main.isConnected) return;
      tell(failed, e.message);
      if (!body.querySelector('.live-grid, ak-table')) fill(body, h('ak-empty', { kind: 'error', heading: 'No cameras' }));
    }
  }

  const again = () => { page = 0; load(); };
  const filters = h('ak-seg', { value: filter, label: 'Cameras' }, FILTERS.map(([v, t]) => h('option', { value: v }, t)));
  filters.addEventListener('change', (e) => { if (e.target === filters) { filter = e.detail; again(); } });
  const find = debounce(again, 300);
  const search = h('ak-field', { type: 'search', placeholder: 'Search cameras…', oninput: (e) => { term = e.currentTarget.value.trim(); find(); } });
  const sizes = h('ak-seg', { value: String(take), label: 'Tiles on a page', 'data-tip': 'Tiles on a page', hidden: mode !== 'live' }, TILES.map((n) => h('option', { value: String(n) }, String(n))));
  sizes.addEventListener('change', (e) => {
    if (e.target !== sizes) return;
    // The camera at the top left stays on the page.
    const first = page * take;
    take = Number(e.detail);
    keep('oxc.status.tiles', take);
    page = Math.floor(first / take);
    load();
  });
  const modes = h('ak-seg', { value: mode, label: 'View' }, h('option', { value: 'live' }, 'Live'), h('option', { value: 'list' }, 'List'));
  modes.addEventListener('change', (e) => {
    if (e.target !== modes) return;
    const first = page * (mode === 'live' ? take : 50);
    mode = e.detail === 'list' ? 'list' : 'live';
    keep('oxc.status.view', mode);
    sizes.hidden = mode !== 'live';
    page = Math.floor(first / (mode === 'live' ? take : 50));
    load();
  });
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading the cameras' }));
  // While cameras are chosen the bar of the selection lies over the filters: nothing below moves.
  return { bar: h('div', { class: 'wallhead' }, h('div', { class: 'bar live-bar' }, filters, h('span', { class: 'bar-gap' }), sizes, modes, pages.el, findToggle(search, 'Search cameras')), selBar), failed, body, load, stop: () => { document.removeEventListener('keydown', keys); clearTiles(); table.stop(); } };
}

/** What can be done with the cameras chosen on a wall: asked from devadmin.js when somebody opens the menu. */
const wallMenu = (rows, how) => import('./devadmin.js').then((m) => m.cameraBulkActions(rows, how));

/**
 * The page of a recording server: its cameras, and beside them its settings. `frame(left, id, o)`
 * (servers.js) puts the settings to the right of the cameras and answers { el, dirty, save };
 * `o.named(name)` is told a name that was changed there.
 */
export function recorderPage(main, { chrome, param, frame = null }) {
  const id = param;
  let titled = '';
  // What the Overview shows of a recording server (state, version, storage) is not repeated here: the page is its cameras.
  const head = h('div', { class: 'status-box' });
  // A disabled camera is not shown here: it is in the tree, under its hardware.
  const wall = cameraWall(main, ({ state, q, page, take, sort }) => get(`status/devices?recorder=${encodeURIComponent(id)}&state=${state || 'enabled'}&q=${encodeURIComponent(q)}&page=${page}&take=${take}&sort=${sort}`), 'No enabled cameras on this recording server', { menu: wallMenu, ordered: true });
  const load = wall.load;
  // The steps of adding a hardware are read only when somebody asks for them.
  const add = can('addHardware') ? h('button', { class: 'pill primary', type: 'button', onclick: () => import('./devadmin.js').then((m) => m.addHardware(id)) }, 'Add hardware') : null;

  const title = (name) => {
    if (name === titled) return;
    titled = name;
    chrome({ title: name, icon: 'server', actions: [add] });
  };

  function showSystem(s) {
    remember(s);
    const r = (s.recorders || []).find((x) => x.id === id);
    if (r) title(r.name);
    settle(head, sourceBanners(s), !r && s.ready ? h('ak-banner', { kind: 'warn' }, 'Milestone does not list this recording server any more.') : null,
      r && r.enabled && !r.ok ? h('ak-banner', { kind: 'bad' }, r.error || 'The recording server does not answer.') : null);
  }

  title(last?.recorders?.find((x) => x.id === id)?.name || 'Recording server');
  const side = frame?.(h('div', { class: 'rec-main' }, wall.bar, wall.failed, wall.body), id, { changed: () => loop?.now() });
  fill(main, head, side ? side.el : [wall.bar, wall.failed, wall.body]);
  const loop = poll(main, async () => {
    const cameras = load();
    try { const s = await get('status/system'); if (main.isConnected) showSystem(s); } catch { /* the list below says it */ }
    await cameras;
    return last && !last.ready ? 1000 : EVERY;
  });
  return { update: () => true, dirty: side?.dirty, save: side?.save, stop: () => { loop.stop(); wall.stop(); side?.stop(); } };
}
