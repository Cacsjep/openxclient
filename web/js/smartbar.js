// The smart bar: one field in the middle of the screen, opened by a key (Ctrl+K unless the Client Settings
// say another) or from the menu of the corner, in both modes. It finds cameras, camera groups, views, open
// alarms, dashboards, maps, rules and the other things of "Rules and events", the pages of the Configuration
// (servers, hardware, users, roles, ...) and a few commands, and goes there: into the Viewing mode with what was
// chosen, or to the page in the Configuration.
// What it offers is what the page may show this user: the Viewing mode's lists come from the service
// (already filtered), the pages from the tree of the Configuration (which leaves out what is not theirs).
// Where this user may ask the assistant (S.assistant), the typed words can be asked, and the talk with its
// answers takes the place of the finds (assistant.js). Where an answer has things to show and the window is wide enough,
// they stand beside the talk. Closing the bar forgets the talk and ends a running answer; Esc goes to the finds and
// keeps it, the icon at the end of the field line forgets it. Without the assistant the bar has no trace of it.
//
//   smartBar({ mode, setMode, settings, signOut, sync })   the shell says how the modes, the settings, the sign-out and the Viewing tree are reached
//   openSmartBar()                                   opens it (again a press of its key closes it)
//   closeSmartBar()
import { h, ic, icon, svg, keep, kept, byName, toast, when } from './util.js';
import { get } from './api.js';
import { S, CAM_TONE, can, onReset } from './state.js';
import { go, view } from './nav.js';
import { client, comboOf, setClient, setTheme, theme } from './client.js';
import { allNodes as treeNodes } from './tree.js';
import { lastStatus, rereadTree } from './status.js';
import { serversData, rereadServers } from './servers.js';
import * as dialogs from './dialogs.js';
import { KINDS as RX, needKind, whenRulesChange, canKind, create, kindOf, trigger } from './rules.js';
import { needXRules, whenXRulesChange, whenXPointsChange, whenXConnectorsChange } from './xstore.js';
import { editPoint } from './xpoints.js';
import { editConnector } from './xconnectors.js';
import { addSound } from './xsounds.js';
import { addStored } from './xstorage.js';
import { kindIcon } from './maps.js';
import { formDialog, momentField } from './ui.js';
import { AI, ask, attachTalk, chooseEntry, chosenEntry, forgetTalk, offer, offeredEntries, outsideMark, readEntries, talking, talkNode, talkRows, stepTurn, thingNamed, turnSeen, turnTo, working } from './assistant.js';
import { asksForExamples, examples } from './examples.js';

const MOST = 50; // rows shown: the best of what matches
const RECENT = 10; // picks remembered per user
const GRID = svg('M3,11H11V3H3M3,21H11V13H3M13,21H21V13H13M13,3V11H21V3');
const FULL = svg('M5,5H10V7H7V10H5V5M14,5H19V10H17V7H14V5M17,14H19V19H14V17H17V14M10,17V19H5V14H7V17H10Z');

// The kinds, in the order they come when nothing else decides, each with its heading.
const KINDS = {
  recent: 'Recent', cmd: 'Commands', cam: 'Cameras', grp: 'Camera groups', xview: 'Views', dash: 'Dashboards', wallview: 'Alarm views', forum: 'Forums', map: 'Maps', alarm: 'Alarms',
  page: 'Pages', recorder: 'Recording servers', hardware: 'Hardware', devgroup: 'Device groups', server: 'Servers',
  ...Object.fromEntries(RX.map((k) => [k.key, k.title])), // the things of "Rules and events", a heading per kind as in the tree
  xrule: 'XRules', xpoint: 'Data points', xconnector: 'Connectors', // administrators only
  user: 'Users', role: 'Roles', usergroup: 'User groups', work: 'Work schedules',
  ask: 'Assistant', // its one row, only where this user may ask; never among the finds
};
const ORDER = Object.keys(KINDS);
// How much of the way in the tree a row shows under its name: not the folders its heading names already.
const DEPTH = { page: 0, user: 1, devgroup: 1, hardware: 2, server: 2, recorder: 9, role: 9, work: 9, usergroup: 9, xrule: 9, xpoint: 9, xconnector: 9, ...Object.fromEntries(RX.map((k) => [k.key, 9])) };
// How a camera is, as both trees say it: the colour of its icon and, when it is not online, the word.
const WORD = { offline: 'offline', unlicensed: 'not licensed', disabled: 'disabled', unknown: 'unknown' };
const VIEWING = new Set(['cam', 'grp', 'xview', 'dash', 'wallview', 'forum', 'map', 'alarm']);
// The chips under the field: one kind of thing at a time (Alt+1…, Alt+0 all). A chip is there only when something of its kind is.
const CHIPS = [
  { key: 'cam', label: 'Cameras', kinds: ['cam'] },
  { key: 'grp', label: 'Groups', kinds: ['grp'] },
  { key: 'view', label: 'Views', kinds: ['xview', 'dash', 'wallview', 'forum', 'map'] },
  { key: 'alarm', label: 'Alarms', kinds: ['alarm'] },
  { key: 'cfg', label: 'Configuration', kinds: ['page', 'recorder', 'hardware', 'devgroup', 'server', ...RX.map((k) => k.key), 'xrule', 'xpoint', 'xconnector'] },
  { key: 'people', label: 'Users and roles', kinds: ['user', 'role', 'usergroup', 'work'] },
  { key: 'cmd', label: 'Commands', kinds: ['cmd'] },
];
// The last chip, where this user may ask: with it every Enter asks what is typed.
const ASK = { key: 'ask', label: 'Assistant', kinds: [] };
// The keys at the foot while the bar finds.
const FOOT = [[['↑', '↓'], 'Move'], [['↵'], 'Open'], [['Shift', '↵'], 'Settings'], [['Tab'], 'Choose'], [['Alt', '1…'], 'Only'], [['Esc'], 'Close']];

let shell = null; // { mode, setMode, settings, signOut, sync }
let dialog = null;

/** The shell says how the modes, the Client Settings and the sign-out are reached. */
export function smartBar(how) { shell = how; }
export const closeSmartBar = () => dialog?.close();

// ---------- what the Viewing mode offers, read from the service and kept for a moment

const cache = { cams: null, xview: null, dash: null, walls: null, forums: null, maps: null, alarms: null };
const AGE = { cams: 120000, xview: 120000, dash: 120000, walls: 120000, forums: 120000, maps: 120000, alarms: 15000 };
const PATH = { cams: 'viewing/cameras', xview: 'viewing/xprotect', dash: 'viewing/dashboards', walls: 'viewing/alarmviews', forums: 'viewing/forums', maps: 'viewing/maps', alarms: 'alarms?state=open' };
let readFor = ''; // whose lists the cache holds
onReset(() => { for (const k of Object.keys(cache)) cache[k] = null; readFor = ''; });
/** Reads what is older than its age; answers when all of it is there (or failed: then what was there stays, and the next opening asks again). */
function readViewing() {
  if (readFor !== S.user) { for (const k of Object.keys(cache)) cache[k] = null; readFor = S.user; }
  const now = Date.now();
  return Promise.all(Object.keys(cache).map(async (k) => {
    const had = cache[k];
    if (had && (had.busy || now - had.at < AGE[k])) return had.busy;
    const who = S.user;
    const busy = get(PATH[k]).then((body) => { if (S.user === who) cache[k] = { at: Date.now(), body }; }, (e) => { if (S.user === who) cache[k] = { at: had?.at || 0, body: had?.body || null, denied: e.status === 403 }; });
    cache[k] = { at: had?.at || 0, body: had?.body || null, denied: had?.denied, busy };
    return busy;
  }));
}

// ---------- the items

const lower = (s) => String(s || '').toLowerCase();

/** The pages of the Configuration, out of the tree it shows this user, and the camera pages by camera. */
function configItems() {
  const out = [];
  if (S.viewingOnly) return { out, camPage: new Map() };
  const camPage = new Map(); // camera id → { key, path }
  const seen = new Set();
  let nodes = [];
  try { nodes = treeNodes(); } catch { /* the tree is not there yet */ }
  // Hardware of one name is told apart by its address: on its own row and in the path of its cameras.
  const names = new Map(); // hardware name → the keys that carry it
  const count = (list) => { for (const n of list) { if (n.kind === 'hardware') names.set(n.title, (names.get(n.title) || new Set()).add(n.key)); if (n.kids?.length) count(n.kids); } };
  count(nodes);
  const walk = (list, path) => {
    for (const n of list) {
      const address = n.kind === 'hardware' && names.get(n.title).size > 1 ? n.hardware.address : '';
      const below = [...path, address ? `${n.title} (${address})` : n.title];
      const kind = n.kind === 'camera' ? 'cam' : n.kind === 'hardware' ? 'hardware' : n.kind === 'user' ? 'user' : n.kind === 'role' ? 'role' : n.kind === 'work' ? 'work'
        : n.kind === 'devgroup' ? 'devgroup' : n.kind === 'server' ? 'server' : n.kind === 'group' ? 'usergroup'
          : n.kind === 'status' ? (n.key === 'overview' ? 'page' : 'recorder') : n.kind === 'rxitem' ? n.rxKind
            : n.kind === 'xrule' || n.kind === 'xpoint' || n.kind === 'xconnector' ? n.kind
            : ['page', 'roles', 'groups', 'works', 'devkind', 'rxkind', 'serverfolder', 'fogroup', 'xrfolder', 'xpoints', 'xconnectors', 'xsounds', 'xstorage', 'dashboards', 'dash', 'alarmviews', 'alarmview', 'overlays', 'overlay', 'forums', 'forum', 'mapsroot', 'maplist', 'tiles'].includes(n.kind) || (n.kind === 'category' && n.key.startsWith('users:'))
              || (n.kind === 'category' && !path.length && (n.key !== 'system' || S.admin)) ? 'page' : null; // an area's own page (areas.js)
      if (kind) {
        const id = kind === 'cam' ? n.camera?.id : kind === 'user' ? n.user?.sid : n.key;
        const mark = `${kind}:${lower(id)}`;
        if (kind === 'cam' && id && !camPage.has(lower(id))) camPage.set(lower(id), { key: n.key, title: n.title, path: path.slice(2).join(' › '), state: n.camera?.state });
        if (kind !== 'cam' && !seen.has(mark)) {
          seen.add(mark);
          const g = n.group;
          out.push({ id: kind === 'user' ? `user:${lower(id)}` : `cfg:${n.key}`, kind, title: n.title, state: ['rxitem', 'xrule', 'xconnector'].includes(n.kind) && n.tone === 'off' ? 'disabled' : undefined,
            // A data point of a connector is told apart by its connector ("Connected" is there once for each).
            sub: kind === 'xpoint' && n.key.startsWith('xrules/connectors/') ? path.at(-1) : [path.slice(DEPTH[kind] ?? 1).join(' › '), address].filter(Boolean).join(' · '), icon: ic(n.icon), search: n.search || n.user?.account || '',
            run: kind === 'usergroup' ? () => goTo('groups', () => dialogs.userGroup({ existing: g })) : () => goTo(n.key),
            // A user-defined event is triggered from its row, by a press on its button only: no key of the field does it (9).
            act: kind === 'userevents' && can('trigger') ? { label: 'Trigger', icon: ic('bolt'), run: () => trigger(n.item) } : null });
        }
      }
      if (n.kids?.length) walk(n.kids, below);
    }
  };
  walk(nodes, []);
  return { out, camPage };
}

/** Goes to a page of the Configuration; `then` runs once it shows. */
function goTo(key, then = null) {
  go(key);
  if (then) setTimeout(then, 50);
}

function viewingItems(camPage) {
  const out = [];
  const cams = cache.cams?.body;
  const known = new Set();
  for (const c of cams?.cameras || []) {
    known.add(c.id);
    const page = camPage.get(c.id);
    out.push({ id: `cam:${c.id}`, kind: 'cam', cam: c.id, title: c.name, sub: page?.path || '', state: page?.state, icon: ic('cctv'), run: () => view(inMode(`cam/${c.id}`)), page: page ? () => goTo(page.key) : null });
  }
  // A camera the tree knows and the Viewing mode does not list (switched off, or not read yet): its page.
  for (const [id, page] of camPage) if (!known.has(id)) { const open = () => goTo(page.key); out.push({ id: `cam:${id}`, kind: 'cam', title: page.title, sub: page.path, state: page.state, icon: ic('cctv'), run: open, page: open }); }
  if (cams) {
    out.push({ id: 'grp:all', kind: 'grp', title: 'All cameras', sub: '', icon: ic('folder'), run: () => view(inMode('group/all')) });
    const groups = (list, path) => { for (const g of list || []) { out.push({ id: `grp:${g.id}`, kind: 'grp', title: g.name, sub: path.join(' › '), icon: ic('folder'), run: () => view(inMode(`group/${g.id}`)) }); groups(g.groups, [...path, g.name]); } };
    groups(cams.groups, []);
  }
  const xgroups = (list, path) => { for (const g of list || []) { for (const v of g.views || []) out.push({ id: `xview:${v.id}`, kind: 'xview', title: v.name, sub: [...path, g.name].join(' › '), icon: GRID, run: () => view(inMode(`xview/${v.id}`)) }); xgroups(g.groups, [...path, g.name]); } };
  xgroups(cache.xview?.body?.groups, []);
  for (const d of cache.dash?.body?.items || []) out.push({ id: `dash:${d.id}`, kind: 'dash', title: d.name, sub: '', icon: ic('widgets'), run: () => view(`dashboard/${d.id}`) });
  for (const v of cache.walls?.body?.items || []) { const id = lower(v.id); out.push({ id: `alarmview:${id}`, kind: 'wallview', title: v.name, sub: '', icon: ic('siren'), run: () => view(`alarmview/${id}`) }); }
  for (const f of cache.forums?.body?.items || []) { const id = lower(f.id); out.push({ id: `forum:${id}`, kind: 'forum', title: f.name, sub: f.group || '', icon: ic('forum'), run: () => view(`forum/${id}`) }); }
  for (const m of cache.maps?.body?.items || []) { const id = lower(m.id); out.push({ id: `map:${id}`, kind: 'map', title: m.name, sub: '', icon: ic(kindIcon(m)), run: () => view(inMode(`map/${id}`)) }); }
  for (const a of cache.alarms?.body?.alarms || []) {
    out.push({ id: `alarm:${a.id}`, kind: 'alarm', title: a.name || 'Alarm', sub: [a.localId, a.source, when(a.time, 'stamp')].filter((x) => x !== undefined && x !== null && x !== '').join(' · '), search: `${a.localId ?? ''} ${a.message || ''}`, icon: ic('bell'), run: () => view(`alarm/${a.id}`) });
  }
  return out;
}

/** A pick keeps Live or Archive as a pick in the tree does (one for all tabs): the Archive goes on at its moment, with its reason. */
const inMode = (t) => (shown()?.archive ? `${t}/archive` : t);

/** What is shown in the Viewing mode now ("cam/<ids>", "xview/<id>", ...), and whether it plays recordings. */
function shown() {
  if (shell?.mode() !== 'viewing') return null;
  const [what, at] = location.hash.replace(/^#viewing\/?/, '').split(/\/archive\/?/);
  return what ? { what, archive: at !== undefined, at: Number(at) || 0 } : null;
}

async function goToTime(now) {
  const moment = momentField({ label: 'Date and time', value: now.at || Math.floor((Date.now() - 600000) / 1000) * 1000 });
  await formDialog({ title: 'Go to a time', body: [moment], primary: { label: 'Go', run: async () => {
    const at = moment.value;
    if (!Number.isFinite(at)) throw new Error('Type a whole date and time.');
    view(`${now.what}/archive/${Math.min(at, Date.now())}`);
  } } });
}

/** The views, dashboards and maps of the Viewing tree read again now; no dialog, the pictures stay in use meanwhile. */
async function syncViews() {
  const late = setTimeout(() => toast('Reading the views…'), 1000); // only where it takes a moment
  try {
    await shell.sync();
    cache.xview = null; // the bar's own copies: read again when it opens
    cache.dash = null;
    cache.walls = null;
    cache.forums = null;
    cache.maps = null;
    toast('Views are up to date', { kind: 'ok' });
  } catch (e) { toast(`Not all views, dashboards and maps could be read: ${e.message}`, { kind: 'bad' }); } finally { clearTimeout(late); }
}

// Each Viewing setting of Client Settings as the one command that changes it from how it is now (owner's wish), so the
// dialog need not be opened. In the Viewing mode only, as the dialog.
function viewingSettings(cmd) {
  const set = (key, value) => () => setClient(key, value);
  const words = 'client settings viewing';
  return [
    client.hideOffline ? cmd('Show offline cameras in the Live tree', ic('cameraoff'), set('hideOffline', false), `${words} tree online`) : cmd('Hide offline cameras in the Live tree', ic('cameraoff'), set('hideOffline', true), `${words} tree online`),
    client.stats ? cmd('Hide stream statistics', ic('pulse'), set('stats', false), `${words} fps bitrate figures`) : cmd('Show stream statistics', ic('pulse'), set('stats', true), `${words} fps bitrate figures`),
    client.boxes ? cmd('Hide bounding boxes', ic('square'), set('boxes', false), `${words} metadata archive people vehicles`) : cmd('Show bounding boxes', ic('square'), set('boxes', true), `${words} metadata archive people vehicles`),
    client.searchBoxes ? cmd('Hide bounding boxes in search results', ic('square'), set('searchBoxes', false), `${words} metadata search finds`) : cmd('Show bounding boxes in search results', ic('square'), set('searchBoxes', true), `${words} metadata search finds`),
    client.dots ? cmd('Hide recording and motion dots', ic('camera'), set('dots', false), `${words} rec`) : cmd('Show recording and motion dots', ic('camera'), set('dots', true), `${words} rec`),
    client.name === 'always' ? cmd('Camera name on hover', ic('tag'), set('name', 'hover'), `${words} title label`) : cmd('Camera name always', ic('tag'), set('name', 'always'), `${words} title label`),
    client.fit === 'keep' ? cmd('Fill the pane', ic('square'), set('fit', 'fill'), `${words} picture aspect ratio stretch`) : cmd('Keep aspect ratio', ic('square'), set('fit', 'keep'), `${words} picture fill pane`),
    client.adaptive ? cmd('Adaptive streaming off', ic('pulse'), set('adaptive', false), `${words} stream resolution bandwidth full`) : cmd('Adaptive streaming on', ic('pulse'), set('adaptive', true), `${words} stream resolution bandwidth small`),
    client.sound ? cmd('Sound for a new alarm off', ic('bell'), set('sound', false), `${words} chime mute`) : cmd('Sound for a new alarm on', ic('bell'), set('sound', true), `${words} chime`),
  ];
}

function commands() {
  const mode = shell?.mode();
  const now = shown();
  const plays = !cache.cams?.body || cache.cams.body.cameras.some((c) => c.playback); // else Live is all there is for this user
  const full = !!document.fullscreenElement;
  const cmd = (name, icon, run, search = '') => ({ id: `cmd:${name}`, kind: 'cmd', title: name, sub: '', icon, run, search });
  return [
    S.viewingOnly ? null : mode === 'viewing' ? cmd('Configuration', ic('cog'), () => shell.setMode('config'), 'mode switch settings') : cmd('Viewing', ic('camera'), () => shell.setMode('viewing'), 'mode switch live cameras'),
    now && now.archive ? cmd('Live', ic('camera'), () => view(now.what), 'mode') : null,
    plays && now && !now.archive ? cmd('Archive', ic('history'), () => view(`${now.what}/archive`), 'recordings playback mode') : null,
    plays && now ? cmd('Go to a time…', ic('clock'), () => goToTime(now), 'archive recordings playback date jump') : null,
    cache.alarms?.denied ? null : { ...cmd('Alarms', ic('bell'), () => view('alarms'), 'panel sheet'), title: mode === 'viewing' ? 'Alarms (Alt+A)' : 'Alarms' }, // the key works in the Viewing mode
    cache.alarms?.denied ? null : cmd('Alarm statistics', ic('chart'), () => view('alarmstats'), 'count time camera priority state'),
    mode === 'viewing' ? cmd('Sync views', ic('sync'), syncViews, 'refresh reload update folders dashboards maps milestone') : null,
    mode === 'viewing' ? cmd('Client Settings', ic('tune'), () => shell.settings(), 'options preferences key') : null, // as in the corner: in the Viewing mode only (owner's decision)
    ...(mode === 'viewing' ? viewingSettings(cmd) : []),
    theme() === 'light' ? cmd('Dark theme', ic('moon'), () => setTheme('dark'), 'colours') : cmd('Light theme', ic('sun'), () => setTheme('light'), 'colours'),
    full ? cmd('Leave full screen', FULL, () => document.exitFullscreen?.().catch(() => {}), 'fullscreen') : cmd('Full screen', FULL, () => document.documentElement.requestFullscreen?.().catch(() => toast('The browser did not allow full screen.', { kind: 'bad' })), 'fullscreen'),
    // The wizard of each recording server; only once something is typed or with the chip: there may be many.
    ...(can('addHardware') ? (lastStatus()?.recorders || []).map((r) => ({ ...cmd(`${r.name} Add hardware`, ic('plus'), () => import('./devadmin.js').then((m) => m.addHardware(r.id)), 'recording server camera new'), id: `cmd:addhw:${r.id}`, typed: true })) : []),
    // As the tree and the pages offer them: users, roles and XRules to administrators, a rule to who may change rules. Listed as above.
    ...[
      S.admin && cmd('New basic user', ic('plus'), () => dialogs.basicUser({}), 'add create account login'),
      S.admin && cmd('New role', ic('plus'), () => dialogs.newRole(), 'add create permissions security'),
      canKind(kindOf('rules')) && cmd('New rule', ic('plus'), () => create('rules'), 'add create event action'),
      S.admin && cmd('New XRule', ic('plus'), () => go('xrules/add'), 'add create rule automation'),
      S.admin && cmd('New data point', ic('plus'), () => editPoint(null), 'add create value xrules'),
      S.admin && cmd('Add sound', ic('plus'), () => addSound(), 'add upload new sound audio speaker wav mp3 xrules'),
      S.admin && cmd('Add data points to the storage', ic('plus'), () => addStored(), 'store keep history values data storage chart xrules'),
      S.admin && cmd('New connector', ic('plus'), () => editConnector(null), 'add create modbus mqtt opc ua opcua snmp broker device server email smtp mail xrules'),
    ].filter(Boolean).map((x) => ({ ...x, typed: true })),
    S.docs ? cmd('Documentation', ic('help'), () => window.open('docs/index.html', '_blank', 'noopener'), 'help manual') : null,
    cmd(`Sign out ${S.user || ''}`.trim(), ic('logout'), () => shell.signOut(), 'log out leave'),
  ].filter(Boolean);
}

function everything() {
  const { out, camPage } = configItems();
  return [...commands(), ...viewingItems(camPage), ...out];
}

// ---------- matching: every word of what is typed must be found; where it is found decides the order

/** Whether `word` starts a word of `text` (after a space, a sign, or where letters turn into digits). */
function startsWord(text, word) {
  for (let i = text.indexOf(word); i >= 0; i = text.indexOf(word, i + 1)) {
    if (i === 0) return true;
    const before = text[i - 1];
    if (!/[a-z0-9]/i.test(before) || (/\d/.test(text[i]) && !/\d/.test(before))) return true;
  }
  return false;
}
/** Whether `word` stands in `text` as a word of its own. */
function wholeWord(text, word) {
  for (let i = text.indexOf(word); i >= 0; i = text.indexOf(word, i + 1)) {
    const [a, b] = [text[i - 1], text[i + word.length]];
    if ((i === 0 || !/[a-z0-9]/i.test(a)) && (b === undefined || !/[a-z0-9]/i.test(b))) return true;
  }
  return false;
}
const initials = (text) => text.split(/[^a-z0-9]+/i).filter(Boolean).map((w) => w[0]).join('');
function inOrder(text, word) {
  let at = 0;
  for (const ch of word) { at = text.indexOf(ch, at) + 1; if (!at) return false; }
  return true;
}
function score(item, words) {
  item.low ??= lower(item.title);
  item.rest ??= lower(`${item.sub} ${item.search || ''} ${KINDS[item.kind] || ''}`);
  item.initials ??= initials(item.low);
  let total = 0;
  for (const w of words) {
    const name = item.low;
    const s = name === w ? 120 : name.startsWith(w) ? 100 : startsWord(name, w) ? 70 : w.length > 1 && item.initials.startsWith(w) ? 60 : name.includes(w) ? 40
      : startsWord(item.rest, w) ? 20 : item.rest.includes(w) ? 10 : w.length >= 3 && inOrder(name, w) ? 4 : 0;
    if (!s) return 0;
    total += s + (s >= 70 && wholeWord(name, w) ? 10 : 0); // "1" finds "Camera 1" before "Camera 10"
  }
  return total;
}

// ---------- what was picked lately, per user

const recentKey = () => `oxc.smartbar.recent.${lower(S.user)}`;
function recent() { try { const list = JSON.parse(kept(recentKey()) || '[]'); return Array.isArray(list) ? list.filter((x) => typeof x === 'string') : []; } catch { return []; } }
function remember(id) {
  if (id.startsWith('alarm:')) return; // an alarm is over soon
  const list = [id, ...recent().filter((x) => x !== id)].slice(0, RECENT);
  keep(recentKey(), JSON.stringify(list));
}

/** The rows for what is typed: [{ kind, items }] in the order they are shown, at most MOST items in all. */
function results(all, text, only = null) {
  if (only) all = all.filter((x) => only.kinds.includes(x.kind));
  const words = lower(text).split(/\s+/).filter(Boolean);
  const lately = recent();
  const rank = new Map(lately.map((id, i) => [id, i]));
  const mode = shell?.mode();
  if (!words.length && only) { // a chip without words: all of its kind, recent first
    const list = [...all].sort((a, b) => (rank.has(b.id) - rank.has(a.id)) || ((a.state === 'disabled') - (b.state === 'disabled')) || (rank.get(a.id) ?? 0) - (rank.get(b.id) ?? 0) || ORDER.indexOf(a.kind) - ORDER.indexOf(b.kind) || byName(a.title, b.title));
    return grouped(list.slice(0, MOST));
  }
  if (!words.length) {
    const byId = new Map(all.map((x) => [x.id, x]));
    const first = lately.map((id) => byId.get(id)).filter(Boolean);
    const taken = new Set(first.map((x) => x.id));
    const rest = all.filter((x) => !taken.has(x.id) && !x.typed && (x.kind === 'cmd' || x.kind === 'page')).slice(0, MOST - first.length);
    return grouped([...first.map((x) => ({ ...x, shownAs: 'recent' })), ...rest]);
  }
  const hits = [];
  for (const x of all) {
    let s = score(x, words);
    if (!s) continue;
    if (rank.has(x.id)) s += 30 - 2 * rank.get(x.id);
    if ((mode === 'viewing') === VIEWING.has(x.kind)) s += 3;
    if (x.state === 'disabled') s -= 5; // a switched-off copy of a name comes after the camera that works
    hits.push([s, x]);
  }
  hits.sort((a, b) => b[0] - a[0] || ORDER.indexOf(a[1].kind) - ORDER.indexOf(b[1].kind) || byName(a[1].title, b[1].title));
  return grouped(hits.slice(0, MOST).map(([, x]) => x));
}
function grouped(list) {
  const out = new Map();
  for (const x of list) { const k = x.shownAs || x.kind; if (!out.has(k)) out.set(k, []); out.get(k).push(x); }
  return [...out].map(([kind, items]) => ({ kind, items }));
}

// ---------- what the assistant names, and whether words are a question

// Where the id of a hardware or recording server ends the id of its item.
const ENDS = { hardware: '/hw:', recorder: '/recorder:' };

/** The items by what an answer can name them with, made once for each reading of `all`. */
function indexed(all) {
  const out = new Map();
  const add = (key, x) => { if (!out.has(key)) out.set(key, x); };
  for (const x of all) {
    const low = lower(x.id);
    add(low, x);
    const i = ENDS[x.kind] ? low.lastIndexOf(ENDS[x.kind]) : -1;
    if (i >= 0) add(x.kind + low.slice(i), x);
    // A data point of a connector stands below it in the address: an answer names the point alone.
    if (x.kind === 'xpoint') add(`datapoint:${low.slice(low.lastIndexOf('/') + 1)}`, x);
  }
  return out;
}

/** The item of a thing an answer names by kind and id, or null where the page does not know it. */
function thingOf(index, kind, id) {
  const own = { camera: 'cam:', group: 'grp:', view: 'xview:', dashboard: 'dash:', alarmview: 'alarmview:', map: 'map:', user: 'user:', role: 'cfg:role:', page: 'cfg:', xrule: 'cfg:xrules/', connector: 'cfg:xrules/connectors/', datapoint: 'datapoint:' }[kind]
    || (ENDS[kind] && kind + ENDS[kind]);
  return (own && index.get(own + lower(id))) || null;
}

/** The questions offered to who asks for help, with names of what the bar finds for this user. */
function examplesOf(all) {
  const names = (kind) => all.filter((x) => x.kind === kind && x.id !== 'grp:all').sort((a, b) => byName(a.title, b.title)).map((x) => x.title);
  const cams = all.filter((x) => x.cam && x.state !== 'disabled').sort((a, b) => ((b.state === 'online') - (a.state === 'online')) || byName(a.title, b.title));
  const changes = !!chosenEntry()?.changes && can('cameras');
  return examples({ cameras: cams.map((x) => x.title), groups: names('grp'), roles: names('role'), admin: S.admin, changes });
}

/** Words that read like a sentence: three or more, or with a question mark. */
const sentence = (text) => text.includes('?') || text.split(/\s+/).length >= 3;

// ---------- the bar

export function openSmartBar() {
  if (dialog?.open) { dialog.close(); return; } // `open`, not `dialog` alone: the browser may tell of the close up to a second later, and a press meanwhile opens it
  if (!S.user || !shell) return;
  const input = h('input', { class: 'sb-input', type: 'text', role: 'combobox', 'aria-expanded': 'true', 'aria-controls': 'sb-list', 'aria-autocomplete': 'list', 'aria-label': 'Smart bar', placeholder: 'Cameras, views, pages, commands', autocomplete: 'off', spellcheck: 'false' });
  const list = h('div', { class: 'sb-list', id: 'sb-list', role: 'listbox', 'aria-label': 'Found' });
  const chips = h('div', { class: 'sb-chips', role: 'toolbar', 'aria-label': 'Only' });
  // The keys, at the foot as the SmartBar plugin has them (owner's wish): a key and its word, nothing more.
  const key = (keys, word) => h('span', { class: 'sb-key' }, keys.map((k) => h('kbd', null, k)), word);
  const foot = h('div', { class: 'sb-foot', 'aria-hidden': 'true' }, FOOT.map(([keys, word]) => key(keys, word)));
  // The things of the turn read at, beside the talk, where the window is wide enough.
  const side = h('div', { class: 'sb-side', role: 'listbox', 'aria-label': 'Of the answer', hidden: true });
  const main = h('div', { class: 'sb-main' }, list, side);
  const narrow = matchMedia('(max-width: 899px)');
  const sign = icon('search', 'sb-i');
  // There only while there is a talk.
  const clear = h('button', { class: 'sb-clear', type: 'button', 'aria-label': 'Clear the talk', 'aria-keyshortcuts': 'Alt+Delete', 'data-tip': 'Clear the talk (Alt+Delete)', prop: { innerHTML: ic('trash') }, onclick: () => clearTalk() });
  // With more than one entry of the assistant to use, in the field line: which one the next question goes to (Alt+P takes the next).
  const provider = h('ak-select', { label: 'Assistant' });
  const providerMark = h('span');
  const who = h('div', { class: 'sb-who', density: 'compact', hidden: true }, providerMark, provider);
  const d = h('dialog', { class: 'sb', 'aria-label': 'Smart bar' }, h('div', { class: 'sb-head' }, sign, input, who, clear), chips, main, foot);
  const finds = input.placeholder;
  let only = null; // the chip that is on, or all
  let all = [];
  let index = new Map(); // of `all`, for what an answer names
  let rows = []; // the items in the order of the rows
  let at = 0;
  let picked = []; // cameras chosen with Tab or Ctrl+click: Enter shows them together
  let byKeys = false; // the keyboard moved the choice: the pointer resting on a row does not take it back
  let inTalk = false; // the talk with the assistant shows instead of the finds
  let away = false; // Esc or a chip left the talk for the finds: it is kept
  let moved = false; // the choice in the talk was moved by the user: an answer coming in leaves it
  let follow = false; // the list keeps the latest question in sight until the user scrolls
  let footSays = FOOT;

  let providerSays = '';
  provider.addEventListener('change', () => { chooseEntry(provider.value); paint(); input.focus(); });
  /** The chooser as it is now; hidden where there is nothing to choose. */
  const paintChooser = () => {
    const list = S.assistant ? offeredEntries() : [];
    who.hidden = list.length < 2;
    if (who.hidden) return;
    const now = chosenEntry();
    const says = JSON.stringify([list, now.id]);
    if (says !== providerSays) { // only then: new options close an open list
      providerSays = says;
      provider.options = list.map((e) => ({ value: e.id, label: e.name }));
      provider.value = now.id;
      providerMark.replaceChildren(...(now.outside ? [outsideMark()] : []));
    }
  };

  const isPicked = (x) => !!x.cam && picked.includes(x.cam);
  const rowOf = (x) => {
    if (x.kind === 'fold') { // the line of a group of an answer
      return h('div', { class: 'sb-row sb-fold', role: 'option', 'aria-selected': 'false', 'aria-expanded': String(x.open) },
        h('span', { class: 'sb-chev', 'aria-hidden': 'true' }, '›'), h('span', { class: 'sb-t' }, x.title), h('span', { class: 'sb-n' }, String(x.count)));
    }
    const chosen = isPicked(x);
    const word = WORD[x.state]; // as in the trees: the icon says it, the word is in the tip and what is read out
    return h('div', { class: `sb-row${chosen ? ' on' : ''}`, role: 'option', 'aria-selected': 'false', 'aria-label': word ? [x.title, word, x.sub].filter(Boolean).join(', ') : null, 'data-tip': word ? `${x.title}: ${word}` : null },
      h('span', { class: `sb-ri${x.kind === 'ask' || x.kind === 'example' ? ' is-ai' : CAM_TONE[x.state] ? ` is-${CAM_TONE[x.state]}` : ''}`, prop: { innerHTML: chosen ? ic('check') : x.icon } }),
      h('span', { class: 'sb-t' }, x.title),
      x.sub ? h('span', { class: 'sb-s' }, x.sub) : null,
      x.page && x.run !== x.page ? h('button', { class: 'sb-page', type: 'button', tabindex: '-1', 'aria-label': 'Configuration', 'data-tip': 'Configuration', prop: { innerHTML: ic('cog') } }) : null,
      x.act ? h('button', { class: 'sb-page sb-do', type: 'button', tabindex: '-1', 'aria-label': x.act.label, 'data-tip': x.act.label, prop: { innerHTML: x.act.icon } }) : null);
  };
  const numbered = (row, i) => { row.id = `sb-${i}`; row.dataset.i = i; return row; };
  const groupOf = (g, from) => h('div', { class: 'sb-group', role: 'group', 'aria-label': KINDS[g.kind] },
    h('div', { class: 'cap', 'aria-hidden': 'true' }, KINDS[g.kind]),
    g.items.map((x, i) => numbered(rowOf(x), from + i)));

  const paint = (stay = true) => {
    const was = stay ? rows[at]?.id : null;
    const text = input.value.trim();
    const asking = only === ASK;
    // The row that asks: with its chip, or among everything. First when its chip is on, nothing is found or the words are a sentence.
    const askRow = S.assistant && text && (!only || asking) ? { id: 'ask', kind: 'ask', title: 'Ask', sub: `“${text}”`, icon: AI } : null;
    // With nothing typed the talk stays, and the finds need not be worked out for each line of an answer.
    let groups = asking || (talking() && !text && !away) ? [] : results(all, input.value, only);
    const first = !!askRow && (asking || !groups.length || sentence(text));
    inTalk = talking() && !away && (!text || first);
    input.placeholder = talking() ? 'Ask on, or type to find' : finds;
    if (sign.classList.contains('is-ai') !== inTalk) { // the sign says which of the two the bar shows, rewritten only when that changes
      sign.classList.toggle('is-ai');
      sign.innerHTML = inTalk ? AI : ic('search');
    }
    sign.classList.toggle('is-busy', inTalk && working());
    paintChooser();
    chips.hidden = inTalk;
    let split = false;
    clear.hidden = !talking();
    if (inTalk) {
      if (list.firstChild !== talkNode()) list.replaceChildren(talkNode());
      list.querySelector(':scope > .sb-asks')?.remove();
      const said = talkRows((kind, id) => thingOf(index, kind, id), rowOf, isPicked, narrow.matches ? null : side);
      split = said.split;
      said.rows.forEach(numbered);
      rows = said.items;
      if (askRow) {
        const group = groupOf({ kind: 'ask', items: [askRow] }, rows.length);
        group.classList.add('sb-asks');
        list.append(group);
        rows = [...rows, askRow];
      }
      at = moved && stay ? Math.min(at, rows.length - 1) : askRow ? rows.length - 1 : said.first;
    } else {
      if (askRow) groups = first ? [{ kind: 'ask', items: [askRow] }, ...groups] : [...groups, { kind: 'ask', items: [askRow] }];
      rows = groups.flatMap((g) => g.items);
      at = Math.max(0, was ? rows.findIndex((x) => x.id === was) : 0);
      let n = 0;
      list.replaceChildren(...(rows.length ? groups.map((g) => { const el = groupOf(g, n); if (g.kind === 'ask') el.classList.add('sb-asks'); n += g.items.length; return el; })
        : asking ? [] : [h('p', { class: 'sb-none' }, 'Nothing found')]));
    }
    side.hidden = !split;
    if (!split) side.replaceChildren(); // nothing unseen keeps the number of a row
    d.classList.toggle('is-split', split);
    mark();
    keepInSight();
  };
  const mark = () => {
    for (const r of main.querySelectorAll('.sb-row')) r.setAttribute('aria-selected', String(Number(r.dataset.i) === at));
    const r = main.querySelector(`.sb-row[data-i="${at}"]`);
    if (r) { input.setAttribute('aria-activedescendant', r.id); if (!inTalk || byKeys) r.scrollIntoView({ block: 'nearest' }); } else input.removeAttribute('aria-activedescendant');
    paintFoot();
  };
  /** Whether Tab stays in the field and chooses: not with a card to accept in sight, nor, beside a talk or the chooser, on a row that is no camera. */
  const tabChooses = () => ![...main.querySelectorAll('.sb-accept:not(:disabled)')].some((b) => !b.closest('[hidden]'))
    && (!!rows[at]?.cam || !(talking() || !who.hidden));
  // The keys say what Enter does now.
  const paintFoot = () => {
    let says = FOOT;
    const esc = [['Esc'], inTalk ? 'Back' : 'Close'];
    if (rows[at]?.kind === 'fold') says = [FOOT[0], rows[at].open ? [['←'], 'Close group'] : [['→'], 'Open group'], esc];
    else if (rows[at]?.kind === 'example') says = [FOOT[0], [['↵'], 'Ask'], esc];
    else if (rows[at]?.id === 'ask') says = [[['↵'], 'Ask'], ...(only === ASK || inTalk ? [] : [[['Alt', String(offered().indexOf(ASK) + 1)], 'Always ask']]), esc];
    else if (inTalk) says = rows.length ? [FOOT[0], FOOT[1], FOOT[2], FOOT[3], esc] : [esc];
    if (!who.hidden && says !== FOOT && says.length < 5) says = [...says.slice(0, -1), [['Alt', 'P'], 'Assistant'], esc];
    if (inTalk) says = [...says.slice(0, -1), [['Alt', 'Del'], 'Clear'], esc];
    if (!tabChooses()) says = says.filter((s) => s !== FOOT[3]);
    if (JSON.stringify(says) === JSON.stringify(footSays)) return;
    footSays = says;
    foot.replaceChildren(...says.map(([keys, word]) => key(keys, word)));
  };
  const keepInSight = () => {
    const turn = inTalk && follow ? talkNode().lastElementChild : null;
    if (turn) list.scrollTop += turn.getBoundingClientRect().top - list.getBoundingClientRect().top - 6;
  };
  const offered = () => [...CHIPS.filter((c) => all.some((x) => c.kinds.includes(x.kind))), ...(S.assistant ? [ASK] : [])];
  const paintChips = () => {
    const there = offered();
    if (only && !there.includes(only)) only = null;
    chips.replaceChildren(...there.map((c, i) => h('button', { class: 'sb-chip', type: 'button', tabindex: '-1', 'aria-pressed': String(only === c), 'data-tip': `Alt+${i + 1}`, onclick: () => choose(c) }, c.label)));
  };
  // The chip Assistant shows the talk again, another one the finds.
  const choose = (c) => { only = only === c ? null : c; if (only) away = only !== ASK; paintChips(); paint(false); input.focus(); };
  const clearTalk = () => {
    forgetTalk();
    away = false;
    moved = false;
    if (only === ASK) only = null;
    paintChips();
    paint(false);
    input.focus();
  };
  const readAll = () => { all = everything(); index = indexed(all); };
  const refresh = () => { if (dialog !== d) return; readAll(); paintChips(); paint(); };

  const pick = (x) => {
    if (!x?.cam) return;
    picked = picked.includes(x.cam) ? picked.filter((id) => id !== x.cam) : [...picked, x.cam];
    paint();
  };
  // What the assistant needs of the bar (assistant.js).
  const host = {
    alive: () => dialog === d && d.open,
    changed: () => { if (dialog === d) paint(); },
    grew: () => { if (dialog === d) keepInSight(); },
    focus: () => { if (dialog === d) input.focus(); },
    reread: () => { // names may be new: the camera list is not fresh any more, also for the next opening
      if (cache.cams) cache.cams = { at: 0, body: cache.cams.body };
      if (dialog !== d) return;
      refresh();
      readViewing().then(refresh);
    },
    look: (kind, id) => thingOf(index, kind, id),
    mode: () => shell.mode(),
    shown,
    inMode,
    syncViews,
  };
  const askNow = (text = input.value.trim()) => {
    input.value = '';
    away = false;
    moved = false;
    follow = true;
    const taken = asksForExamples(text) ? offer(text, examplesOf(all), host) : ask(text, host);
    if (!taken) input.value = text; // the answer before is still coming
    paint(false);
  };
  /** Opens or closes a group of an answer; its line is then the chosen one. */
  const fold = (x) => {
    x.toggle();
    moved = true;
    at = rows.indexOf(x);
    paint();
  };
  /** Another turn's things are shown beside the talk: the choice starts anew, at the end when coming from below. */
  const turned = (way = 1) => {
    moved = false;
    follow = false;
    paint(false);
    if (way < 0 && rows.length) { at = rows.length - 1; moved = true; mark(); }
  };
  const run = (x, how = 'run') => {
    if (!x) return;
    if (x.kind === 'fold') { fold(x); return; }
    if (x.id === 'ask') { askNow(); return; }
    if (x.kind === 'example') { askNow(x.title); return; }
    const job = how === 'act' ? x.act.run : how === 'page' && x.page ? x.page : x.cam && picked.length && how === 'run' ? () => view(inMode(`cam/${[...new Set([...picked, x.cam])].join(',')}`)) : x.run;
    remember(x.id);
    d.close();
    setTimeout(() => { try { job(); } catch (e) { toast(e.message, { kind: 'bad' }); } }, 0);
  };

  input.addEventListener('input', () => { byKeys = false; moved = false; paint(false); });
  list.addEventListener('wheel', () => { follow = false; }, { passive: true });
  list.addEventListener('pointerdown', () => { follow = false; });
  // Esc closes the bar only through the keys below: with the list of the chooser open its Esc ends there (the kit keeps the key),
  // and the dialog must not take it as its own and close with the talk.
  d.addEventListener('cancel', (e) => { if (e.target === d) e.preventDefault(); });
  d.addEventListener('keydown', (e) => {
    if (e.isComposing) return; // the keys of an input method: its Enter confirms words, it sends and opens nothing
    // The keys of the chooser and of Clear are their own.
    if ((who.contains(e.target) || e.target === clear) && !e.altKey) {
      if (e.key === 'Escape') { e.preventDefault(); input.focus(); }
      e.stopPropagation();
      return;
    }
    // The buttons of a card are their own: Enter and Space press the one that has the focus, never from the field.
    if (e.target.closest?.('.sb-card') && !e.altKey) {
      if (e.key === 'Escape') { e.preventDefault(); input.focus(); } else if (e.key.length === 1 && e.key !== ' ' && !e.ctrlKey && !e.metaKey) input.focus();
      e.stopPropagation();
      return;
    }
    // A name in an answer is a button of its own; Tab goes on from it.
    if (e.target.classList?.contains('sy-chip') && !e.altKey && ['Enter', ' ', 'Tab', 'Escape'].includes(e.key)) {
      if (e.key !== 'Tab') {
        e.preventDefault();
        if (e.key === 'Escape') input.focus();
        else run(thingNamed(e.target));
      }
      e.stopPropagation();
      return;
    }
    // Text of the talk was selected and now something is typed: it goes into the field.
    if (e.target !== input && e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) input.focus();
    const split = d.classList.contains('is-split');
    // Beside the talk: ← closes the group of the row, → opens it; in a field with words they move in the words.
    if (inTalk && !input.value && !e.altKey && !e.ctrlKey && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      const x = rows[at];
      const head = x?.kind === 'fold' ? x : rows.find((r) => r.kind === 'fold' && r.id === x?.fold);
      if (head && head.open === (e.key === 'ArrowLeft')) { e.preventDefault(); byKeys = true; fold(head); }
      e.stopPropagation();
      return;
    }
    if (split && (e.key === 'PageDown' || e.key === 'PageUp')) { // the text scrolls by itself, the things follow it
      e.preventDefault();
      const way = e.key === 'PageDown' ? 1 : -1;
      const was = list.scrollTop;
      follow = false;
      list.scrollTop += way * list.clientHeight * 0.8;
      if (list.scrollTop === was ? stepTurn(way, true) : turnSeen(list)) turned();
      e.stopPropagation();
      return;
    }
    const move = { ArrowDown: 1, ArrowUp: -1, PageDown: 8, PageUp: -8 }[e.key];
    const past = split && Math.abs(move || 0) === 1 && (!rows.length || (move > 0 ? at === rows.length - 1 : at === 0));
    if (past && stepTurn(move)) { // past the first or the last row: the turn before or after
      e.preventDefault();
      byKeys = true;
      turned(move);
    } else if (move && rows.length) {
      e.preventDefault();
      byKeys = true;
      moved = true;
      follow = false;
      if (at < 0) at = move > 0 ? 0 : rows.length - 1; // an answer without rows yet had none chosen
      else at = Math.abs(move) === 1 ? (at + move + rows.length) % rows.length : Math.min(rows.length - 1, Math.max(0, at + move));
      mark();
    } else if (move && inTalk) { // an answer of text only: the keys scroll it
      e.preventDefault();
      follow = false;
      list.scrollTop += move * 40;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (!e.repeat) run(rows[at], e.shiftKey || e.ctrlKey || e.metaKey ? 'page' : 'run'); // Enter held after Accept runs no row
    } else if (e.key === 'Tab' && tabChooses()) { // else Tab goes on to the chooser, Clear and the card
      e.preventDefault(); // the field keeps the keys: Tab chooses a camera
      if (rows[at]?.cam) pick(rows[at]);
    } else if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && e.key === 'Delete' && talking()) {
      e.preventDefault();
      clearTalk();
    } else if (e.altKey && !e.ctrlKey && !e.metaKey && e.code === 'KeyP' && !who.hidden) {
      e.preventDefault();
      const there = offeredEntries();
      chooseEntry(there[(there.indexOf(chosenEntry()) + 1) % there.length].id);
      paint();
    } else if (e.altKey && !e.ctrlKey && !e.metaKey && /^Digit[0-9]$/.test(e.code || '')) {
      e.preventDefault();
      const n = Number(e.code.slice(5));
      if (!n) { if (only) choose(only); } else if (offered()[n - 1]) choose(offered()[n - 1]);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      if (picked.length) { picked = []; paint(); } else if (inTalk) {
        away = true;
        moved = false;
        if (only === ASK) only = null;
        paintChips();
        paint(false);
      } else if (only) choose(only); else d.close();
    } else return;
    e.stopPropagation();
  });
  main.addEventListener('pointermove', (e) => {
    if (byKeys && e.movementX === 0 && e.movementY === 0) return;
    byKeys = false;
    const r = e.target.closest('.sb-row');
    if (r && Number(r.dataset.i) !== at) { at = Number(r.dataset.i); moved = true; mark(); }
  });
  // The field keeps the focus, but words of an answer can be selected.
  main.addEventListener('mousedown', (e) => { if (e.target.closest('.sy-chip') || !e.target.closest('.sy, .sb-q')) e.preventDefault(); });
  main.addEventListener('mouseup', () => { if (getSelection().isCollapsed) input.focus(); });
  clear.addEventListener('mousedown', (e) => e.preventDefault());
  main.addEventListener('click', (e) => {
    if (e.target.closest('.sb-card')) return;
    const chip = e.target.closest('.sy-chip');
    if (chip) { run(thingNamed(chip)); return; }
    const r = e.target.closest('.sb-row');
    if (!r) { // a press on a turn shows its things
      const turn = e.target.closest('.sb-turn');
      if (turn && d.classList.contains('is-split') && getSelection().isCollapsed && turnTo(turn)) turned();
      return;
    }
    const x = rows[Number(r.dataset.i)];
    if (e.target.closest('.sb-do')) run(x, 'act');
    else if (e.target.closest('.sb-page')) run(x, 'page');
    else if ((e.ctrlKey || e.metaKey) && x?.cam) pick(x);
    else run(x);
  });
  // A press beside the bar closes it.
  d.addEventListener('click', (e) => { if (e.target === d) d.close(); });
  const resized = () => paint();
  narrow.addEventListener('change', resized);
  const unheard = [whenRulesChange, whenXRulesChange, whenXPointsChange, whenXConnectorsChange].map((hear) => hear(refresh)); // a list of "Rules and events" has been read
  d.addEventListener('close', (e) => {
    if (e.target !== d) return; // the chooser's list says `close` too, and it bubbles
    if (dialog === d) { dialog = null; forgetTalk(); } // a closed bar ends the talk, a running answer too
    narrow.removeEventListener('change', resized);
    for (const end of unheard) end();
    d.remove();
  });

  dialog = d;
  document.body.append(d);
  d.showModal();
  input.focus();
  readAll();
  paintChips();
  attachTalk(host);
  follow = talking(); // opens at the latest question
  paint(false);
  // What is read for it comes in a moment later; the rows follow and the chosen one stays.
  readViewing().then(refresh);
  if (S.viewingOnly) return; // the rest is of the assistant and the Configuration
  readEntries().then(() => { if (dialog === d) { paintChips(); paint(); } });
  if (!lastStatus()) rereadTree().then(refresh);
  if (!serversData()) rereadServers().then(refresh, () => {});
  for (const k of RX) needKind(k.key); // as the tree reads them: what this user's tree would show, once until changed
  needXRules(); // the same, for administrators
}

// ---------- its key, everywhere

window.addEventListener('keydown', (e) => {
  if (!S.user || !shell || e.repeat) return;
  if (e.target?.closest?.('[data-recording]')) return; // the Client Settings are taking a new key
  if (comboOf(e) !== client.keys) return;
  // Over a dialog of the page it stays shut: that dialog is not left half done.
  if (!dialog?.open && document.querySelector('dialog[open]')) return;
  e.preventDefault();
  e.stopPropagation();
  openSmartBar();
}, true);
