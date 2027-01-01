// Statistics over time (crate::statistics of the service): the page Statistics (key `statistics`, the button in the
// notch at the bottom of the Overview) and its settings (`statisticsCard`, a card of the General page). For administrators.
//
//   statisticsPage(main, ctx)   one card: zoom, a strip of all that is kept, and a row per source that was added
//   statisticsCard()
//   addMenu(), chooseThings(), plan(), pathOf(), chartSeries()   what the Chart widget of a dashboard takes (dashboard.js)
//
// A source is one measure (`MEASURES`) of all of a kind together (`of` null) or of the things of a list of ids, one
// chip and one row either way: several things are several lines, or strips, in that row. The rows are drawn here as SVG
// elements (never as markup text) on one time axis with one crosshair; the colours are those of `app.css`. Beside a row
// stands what fits there (its name, of what, one short value); the values of its lines are in the tip at the pointer.
import { h, fill, icon, when, keep, kept, debounce, bitrate, bytes, plural, toast, byNameOf, clamp } from './util.js';
import { get, put, del } from './api.js';
import { confirmDialog, shareBar, run, keepFocus, menuAt, emptyMark } from './ui.js';
import { pickDialog } from './picker.js';
import { card as settingsCard } from './sheet.js';
import { onReset } from './state.js';
import { deviceGroups, loadGroups } from './devadmin.js';

const MIN = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;
/** The shortest and the longest time shown; one reading of the service holds a year at most. */
const LEAST = 4 * HOUR;
const YEAR = 365 * DAY;
/** The zoom steps between minus and plus. */
const STEPS = [['1M', 30 * DAY], ['1W', 7 * DAY], ['1D', DAY], ['4H', 4 * HOUR]];
/** The page reads again this often while its time ends now; the strip over everything less often. */
const AGAIN = 30_000;
const STRIP_AGAIN = 300_000;
/** Things of one row at most, as the service takes them; a chooser shows as many names. */
const IDS = 300;
/** Rows at most. */
const SOURCES = 24;
/** Up to this many lines have a colour of the page each; the lines after them one of `hueOf`, and are thin. */
const FEW = 6;
/** Lines the tip names at most; of more it says how many it leaves out. */
const TIP_ROWS = 12;
/** The height strips of on and off take at most. */
const STRIPS = 160;
const KEPT = 'oxc.stats.sources';
onReset(() => { keep(KEPT, null); keep('oxc.stats.span', null); });

// ---------- what can be added

const num = (v, digits = 0) => v.toLocaleString(undefined, { maximumFractionDigits: digits, minimumFractionDigits: 0 });
const ms = (v) => (v >= 1000 ? `${num(v / 1000, 1)} s` : `${num(v)} ms`);

/** The kinds of things a measure is of: what "all" is called, the ids as the service gives them. */
export const KINDS = {
  cam: { all: 'All cameras', one: 'camera', many: 'Cameras', id: /^[0-9a-f-]{1,64}$/ },
  rec: { all: 'All recording servers', one: 'recording server', many: 'Recording servers', id: /^[0-9a-f-]{1,64}$/ },
  sto: { all: 'All storages', one: 'storage', many: 'Storages', id: /^[0-9a-f-]{1,64}:[0-9a-f-]{1,64}$/ },
};

const DAY_S = DAY / 1000;
const amount = (v, word) => `${num(v, 1)} ${num(v, 1) === '1' ? word : `${word}s`}`;
/** How far back recordings reach, of seconds. */
const reach = (s) => (s < 3600 ? amount(Math.round(s / 60), 'minute') : s < 2 * DAY_S ? amount(s / 3600, 'hour') : amount(s / DAY_S, 'day'));
const aMinute = (v) => `${num(v, v < 10 ? 1 : 0)} a minute`;
const whole = (word, many) => (v) => plural(Math.round(v), word, many);
/** A count of things offline or not connected, or with `one` how one of them is. */
const onOff = (on, off) => (v, one) => (one ? (v ? off : on) : `${num(v)} ${off}`);
const OURS = 'This service';

/**
 * `group` of the menu, `hint` its second line there, `kind` of thing (none: of the whole system, then `part` is its
 * reading and `of` what its row says; with a kind `all`: what the one line of all of them is), `tone` of its colour, `how` it is drawn ('state' counts or stretches, 'line',
 * 'area', 'bars'), `words(v, one)` what a value says (`peak(v)`: what the highest of the scale says, where that differs).
 */
export const MEASURES = {
  outages: { group: 'Cameras', name: 'Outages', kind: 'cam', all: 'how many are offline', tone: 'bad', how: 'state', words: onOff('online', 'offline'), hint: 'When a camera was offline, and for how long.' },
  bps: { group: 'Cameras', name: 'Bit rate', kind: 'cam', all: 'total', tone: 'c1', how: 'line', words: bitrate, hint: 'How much video the camera sends, in bits a second.' },
  fps: { group: 'Cameras', name: 'Frames a second', kind: 'cam', all: 'average', tone: 'c3', how: 'line', words: (v) => `${num(v, 1)} frames a second`, hint: 'How many pictures the camera sends each second.' },
  used: { group: 'Cameras', name: 'Used space', kind: 'cam', all: 'total', tone: 'c4', how: 'area', words: bytes, hint: "How much room the camera's recordings take." },
  span: { group: 'Cameras', name: 'Recording span', kind: 'cam', all: 'shortest', tone: 'c2', how: 'area', peak: reach, words: (v, one) => (one ? reach(v) : `shortest ${reach(v)}`), hint: "How many days back the camera's recordings reach." },
  online: { group: 'Cameras', name: 'Cameras online', part: 'cameras', of: 'All cameras', tone: 'c2', how: 'line', words: (v) => `${num(v)} online`, hint: 'How many cameras were online.' },
  unlicensed: { group: 'Cameras', name: 'Cameras not licensed', part: 'cameras', of: 'All cameras', tone: 'bad', how: 'bars', words: (v) => `${num(v)} not licensed`, hint: 'How many cameras had no licence.' },
  conn: { group: 'Recording servers', name: 'Connection', kind: 'rec', all: 'how many are not connected', tone: 'c2', how: 'state', words: onOff('connected', 'not connected'), hint: 'When a recording server was not connected.' },
  recorded: { group: 'Recording servers', name: 'Recorded', kind: 'rec', all: 'total', tone: 'c1', how: 'line', words: bitrate, hint: 'How much video is written to storage each second.' },
  received: { group: 'Recording servers', name: 'Received', kind: 'rec', all: 'total', tone: 'c3', how: 'line', words: bitrate, hint: 'How much video comes in from the cameras each second.' },
  rsOnline: { group: 'Recording servers', name: 'Cameras online', kind: 'rec', all: 'total', tone: 'c2', how: 'line', words: (v) => `${num(v)} online`, hint: 'How many cameras of a recording server were online.' },
  rsOffline: { group: 'Recording servers', name: 'Cameras offline', kind: 'rec', all: 'total', tone: 'bad', how: 'bars', words: (v) => `${num(v)} offline`, hint: 'How many cameras of a recording server were offline.' },
  rsAnswer: { group: 'Recording servers', name: 'Status answer time', kind: 'rec', all: 'slowest', tone: 'c4', how: 'line', words: (v, one) => (one ? ms(v) : `slowest ${ms(v)}`), peak: ms, hint: 'How long a recording server took to say how it is.' },
  usage: { group: 'Storages', name: 'Usage', kind: 'sto', all: 'fullest', tone: 'c4', how: 'area', most: 100, words: (v) => `${num(v)} %`, hint: 'How full a storage is, in percent.' },
  answer: { group: 'Milestone', name: 'Milestone answer time', part: 'milestone', tone: 'c3', how: 'line', words: ms, hint: 'How long the management server took to answer.' },
  requests: { group: 'Milestone', name: 'Milestone requests', part: 'milestone', tone: 'c1', how: 'line', words: aMinute, hint: 'How often this service asked the management server.' },
  failed: { group: 'Milestone', name: 'Milestone requests failed', part: 'milestone', tone: 'bad', how: 'bars', words: aMinute, hint: 'Requests to the management server that failed.' },
  wait: { group: 'Milestone', name: 'Milestone request slot wait', part: 'milestone', tone: 'c4', how: 'line', words: ms, hint: 'How long a request waited for its turn.' },
  held: { group: 'Milestone', name: 'Milestone requests held back', part: 'milestone', tone: 'bad', how: 'bars', words: aMinute, hint: 'Requests not sent while Milestone did not answer.' },
  people: { group: OURS, name: 'People signed in', part: 'service', of: OURS, tone: 'c1', how: 'line', words: whole('person', 'people'), hint: 'How many people were signed in to OpenXClient.' },
  live: { group: OURS, name: 'Live streams', part: 'service', of: OURS, tone: 'c2', how: 'line', words: whole('stream'), hint: 'How many live streams OpenXClient passed on.' },
  archive: { group: OURS, name: 'Archive sessions', part: 'service', of: OURS, tone: 'c3', how: 'line', words: whole('session'), hint: 'How many recordings were being played back.' },
  exports: { group: OURS, name: 'Exports writing', part: 'service', of: OURS, tone: 'c4', how: 'line', words: whole('export'), hint: 'How many exports were being written.' },
  sent: { group: OURS, name: 'Sent to browsers', part: 'service', of: OURS, tone: 'c1', how: 'line', words: bitrate, hint: 'How much video OpenXClient sent to browsers.' },
  cpu: { group: 'Service health', name: 'Processor', part: 'service', of: OURS, tone: 'c3', how: 'area', words: (v) => `${num(v, 1)} %`, hint: 'How much of the processor the service used.' },
  memory: { group: 'Service health', name: 'Memory', part: 'service', of: OURS, tone: 'c4', how: 'line', words: (v) => `${num(v)} MB`, hint: 'How much memory the service used.' },
  pages: { group: 'Service health', name: 'Page answer time', part: 'service', of: OURS, tone: 'c2', how: 'line', words: ms, hint: 'How long OpenXClient took to answer the page.' },
  warnings: { group: 'Service health', name: 'Log warnings', part: 'service', of: OURS, tone: 'c4', how: 'bars', words: aMinute, hint: 'How many warnings the log of the service got.' },
  errors: { group: 'Service health', name: 'Log errors', part: 'service', of: OURS, tone: 'bad', how: 'bars', words: aMinute, hint: 'How many errors the log of the service got.' },
};

const DEFAULTS = [{ what: 'outages', of: null }, { what: 'bps', of: null }, { what: 'usage', of: null }];

/** The colour of line `n` of a row, past the colours of the page: hues a golden angle apart, so neighbours differ. */
const hueOf = (n) => `hsl(${Math.round((n * 137.508) % 360)} 68% 56%)`;

const several = (of) => !!of && of.length > 1;
/** Two sources that show the same. */
const same = (x, y) => x.what === y.what && JSON.stringify(x.of && [...x.of].sort()) === JSON.stringify(y.of && [...y.of].sort());

/** The rows as they were left: only what is known and well formed, each once, at most `SOURCES` of `IDS` ids. */
function savedSources() {
  let list = null;
  try { list = JSON.parse(kept(KEPT, 'null')); } catch { /* not readable: the fresh page */ }
  if (!Array.isArray(list)) return DEFAULTS.map((x) => ({ ...x }));
  const out = [];
  for (const x of list) {
    const m = Object.hasOwn(MEASURES, x?.what) ? MEASURES[x.what] : null;
    if (!m) continue;
    let of = x.of ?? null;
    if (of !== null) {
      if (!m.kind) continue;
      // One id alone is how it was kept before a row held several.
      of = [...new Set((Array.isArray(of) ? of : [of]).filter((id) => typeof id === 'string' && KINDS[m.kind].id.test(id)))].slice(0, IDS);
      if (!of.length) continue;
    }
    const source = { what: x.what, of };
    if (!out.some((y) => same(y, source))) out.push(source);
  }
  return out.slice(0, SOURCES);
}

/** A source as the key of its answer. */
export const keyOf = ({ what, of }) => JSON.stringify([what, of]);

/**
 * Which reading each source is drawn from, as a map by `keyOf`: one reading serves every source that names it. All
 * single cameras and lists of cameras of one measure are one `each=` reading (more only where their ids are over
 * `IDS`, a source never split). `extras`: a camera that is a row of its own is named in `one=`, for what is drawn
 * of one camera only.
 */
export function plan(list, extras = true) {
  const out = new Map();
  const shared = new Map(); // measure -> [{ ids, one, keys }]
  for (const source of list) {
    const { what, of } = source;
    const m = MEASURES[what];
    if (m.kind !== 'cam') out.set(keyOf(source), m.kind ? 'recorders' : m.part);
    else if (!of) out.set(keyOf(source), 'cameras');
    else {
      if (!shared.has(what)) shared.set(what, []);
      const groups = shared.get(what);
      let group = groups.find((g) => new Set([...g.ids, ...of]).size <= IDS);
      if (!group) groups.push((group = { ids: new Set(), one: new Set(), keys: [] }));
      for (const id of of) group.ids.add(id);
      if (of.length === 1 && extras) group.one.add(of[0]);
      group.keys.push(keyOf(source));
    }
  }
  for (const [what, groups] of shared) {
    for (const g of groups) {
      // Ids are hex and dashes: written as they are.
      const route = `cameras?each=${what}&ids=${[...g.ids].sort().join(',')}${g.one.size ? `&one=${[...g.one].sort().join(',')}` : ''}`;
      for (const key of g.keys) out.set(key, route);
    }
  }
  return out;
}
/** What a route of `plan` is asked as. `to` null: now, by the clock of the service; `base`: a dashboard's own routes. */
export const pathOf = (route, from, to, base = '') => {
  const [part, query] = route.split('?');
  return `${base}statistics/${part}?from=${Math.round(from)}${to === null ? '' : `&to=${Math.round(to)}`}${query ? `&${query}` : ''}`;
};

/** The names of things a reading holds, as `[`kind:id`, name]`. */
export const namesIn = (d) => [
  ...(d.recorders || []).map((x) => [`rec:${x.id}`, x.name]),
  ...(d.storages || []).map((x) => [`sto:${x.id}`, `${x.recorder} · ${x.name}`]),
  ...[...(d.cameras || []), ...(d.each || [])].map((x) => [`cam:${x.id}`, x.name]),
];

/** The largest of several lines, point by point. */
const fullest = (lines, n) => Array.from({ length: n }, (_, i) => lines.reduce((most, l) => (l[i] === null || l[i] === undefined ? most : Math.max(most ?? 0, l[i])), null));

/** The field of a recording server or storage that holds a measure. */
const FIELDS = { recorded: 'recorded', received: 'received', rsOnline: 'online', rsOffline: 'offline', rsAnswer: 'answer', usage: 'pct' };

/**
 * What a reading holds for a source: the times `t` of its points (their beginnings) and their `step`, `values` (null
 * where nothing was written or nothing is known), `asked` (the frame rate asked of one camera), `spans` and `gaps`
 * (when one thing was not there, and when nothing is known of it), `cut` (older ones were left out), `unknown` (of all
 * together: how many were not known), `streams` (of one camera that has several) and `kept` (seconds the camera's
 * storage keeps). Of several things also `lines` (`{ id, name, values, spans?, gaps? }` in the order of their names);
 * `values` is then the highest of them, or of on and off how many were off.
 */
function series({ what, of }, d, since) {
  const m = MEASURES[what];
  const t = d.t || [];
  const step = (d.step || 30) * 1000;
  const now = Date.now();
  // Spans and gaps are in order and do not overlap: one walk through them for all points.
  const stretches = (spans, gaps) => {
    let k = 0;
    let g = 0;
    return t.map((at) => {
      if (at + step <= since || at > now) return null;
      while (k < spans.length && spans[k][1] <= at) k += 1;
      if (k < spans.length && spans[k][0] < at + step) return 1;
      while (g < gaps.length && gaps[g][1] <= at) g += 1;
      // A minute of room: the reading ended a little before now.
      return g < gaps.length && gaps[g][0] <= at && gaps[g][1] >= Math.min(at + step, now) - MIN ? null : 0;
    });
  };
  const byId = (list, id) => list?.find((x) => x.id === id);
  if (several(of)) {
    const found = (m.kind === 'cam' ? d.each : m.kind === 'rec' ? d.recorders : d.storages) || [];
    const wanted = new Set(of);
    const lines = found.filter((x) => wanted.has(x.id)).map((x) => {
      const name = x.recorder ? `${x.recorder} · ${x.name}` : x.name;
      if (m.how === 'state') return { id: x.id, name, spans: x.outages || [], gaps: x.gaps || [], cut: x.cut, values: stretches(x.outages || [], x.gaps || []) };
      return { id: x.id, name, values: (m.kind === 'cam' ? x.values : x[FIELDS[what]]) || [] };
    }).sort(byNameOf);
    const values = m.how === 'state'
      ? t.map((_, i) => (lines.some((l) => written(l.values[i])) ? lines.reduce((n, l) => n + (l.values[i] || 0), 0) : null))
      : fullest(lines.map((l) => l.values), t.length);
    return { t, step, values, lines };
  }
  const one = of?.[0];
  const rec = one && m.kind === 'rec' ? byId(d.recorders, one) : null;
  const cam = one && m.kind === 'cam' ? byId(d.each, one) : null;
  // A thing the reading does not have is not online: nothing is known of it.
  const off = (x) => {
    const [spans, gaps] = [x?.outages || [], x?.gaps || []];
    return { t, step, spans, gaps, cut: !!x?.cut, values: x ? stretches(spans, gaps) : t.map(() => null) };
  };
  if (what === 'outages' && one) return off(cam);
  if (what === 'conn' && one) return off(rec);
  const values = {
    outages: () => d.offline?.bad,
    bps: () => (one ? cam?.values : d.total?.bps),
    fps: () => (one ? cam?.values : d.total?.fps),
    conn: () => d.state?.bad,
    used: () => (one ? cam?.values : d.total?.used),
    span: () => (one ? cam?.values : d.total?.span),
    online: () => d.total?.online,
    unlicensed: () => d.total?.unlicensed,
    rsOnline: () => (one ? rec?.online : d.total?.online),
    rsOffline: () => (one ? rec?.offline : d.total?.offline),
    rsAnswer: () => (one ? rec?.answer : fullest((d.recorders || []).map((x) => x.answer), t.length)),
    requests: () => d.requests?.total,
    wait: () => d.wait,
    held: () => d.held,
    people: () => d.people,
    archive: () => d.viewing?.archive,
    exports: () => d.viewing?.exports,
    sent: () => d.sent,
    cpu: () => d.cpu,
    pages: () => d.pages,
    warnings: () => d.warnings,
    errors: () => d.errors,
    recorded: () => (one ? rec?.recorded : d.total?.recorded),
    received: () => (one ? rec?.received : d.total?.received),
    usage: () => (one ? d.storages?.find((x) => x.id === one)?.pct : fullest((d.storages || []).map((x) => x.pct), t.length)),
    answer: () => d.answer?.median,
    failed: () => d.requests?.failed,
    live: () => d.viewing?.live,
    memory: () => d.memory,
  }[what]() || [];
  const streams = what === 'bps' && cam?.streams?.length > 1 ? cam.streams : null;
  const unknown = !one && m.how === 'state' ? (what === 'outages' ? d.offline : d.state)?.unknown : null;
  return { t, step, values, unknown, asked: what === 'fps' ? cam?.asked : null, streams, kept: what === 'span' ? cam?.keptSeconds : null };
}

// ---------- choosing

/** What the one line of all of them is, said with it; of on and off the count says it. */
const allWords = (m) => (m.how === 'state' ? KINDS[m.kind].all : `${KINDS[m.kind].all}, ${m.all}`);

/** The menu of "+ Add data" under `el`. A measure of the system has one line only: one that is `added` is left out. */
export function addMenu(el, added, pick) {
  const r = el.getBoundingClientRect();
  const groups = [...new Set(Object.values(MEASURES).map((m) => m.group))];
  menuAt(r.left, r.bottom + 4, groups.map((group) => ({
    label: group,
    // One of cameras, servers or storages can be added several times.
    items: Object.entries(MEASURES).filter(([what, m]) => m.group === group && (m.kind || !added(what))).map(([what, m]) => ({ label: m.name, hint: m.hint, run: () => pick(what) })),
  })).filter((g) => g.items.length), 'Add data');
}

/**
 * The chooser of a measure of cameras, recording servers or storages: all of the kind as one line (`offerAll`), all of
 * it each on its own, or things of it, out of what statistics were written for and is not switched off, read over
 * [from, to]. `old`: the row whose things are changed; `refuse(sources)` throws why the choice cannot be taken; `gone()`:
 * whoever asked is no longer there. Gives `{ sources, names }` (`names`: id → name of the chosen things) or null.
 */
export async function chooseThings(what, { old = null, offerAll, from, to, gone, refuse = null }) {
  const m = MEASURES[what];
  const kind = KINDS[m.kind];
  const all = new Map(); // id -> name, of everything offered
  const held = new Set(old?.of);
  const items = async () => {
    const d = await get(pathOf(m.kind === 'cam' ? 'cameras' : 'recorders', from, to));
    if (m.kind === 'rec') { for (const x of d.recorders || []) all.set(x.id, x.name); return [...all].map(([id, name]) => ({ id, name })); }
    // The storages of a recording server are its folder; the cameras are in the folders of their device groups, one
    // in several groups in each, one in none beside the folders. A folder is ticked as a whole.
    const folders = new Map(); // name -> [{ id, name }]
    const into = (folder, id, name) => { if (!folders.has(folder)) folders.set(folder, []); if (!folders.get(folder).some((x) => x.id === id)) folders.get(folder).push({ id, name }); };
    if (m.kind === 'sto') {
      for (const x of d.storages || []) { all.set(x.id, `${x.recorder} · ${x.name}`); into(x.recorder, x.id, x.name); }
    } else {
      for (const x of d.cameras || []) all.set(x.id, x.name);
      // Without the groups (they could not be read) the cameras are one list.
      if (!deviceGroups('cameras')) await loadGroups('cameras');
      const walk = (groups, path) => {
        for (const g of groups || []) {
          const here = [...path, g.name];
          for (const dev of g.devices || []) { const id = String(dev.id).toLowerCase(); if (all.has(id)) into(here.join(' › '), id, all.get(id)); }
          walk(g.groups, here);
        }
      };
      walk(deviceGroups('cameras'), []);
    }
    const inside = new Set([...folders.values()].flat().map((x) => x.id));
    return [...[...folders].map(([name, kids]) => ({ id: `folder:${name}`, name, sub: plural(kids.length, kind.one), kids })),
      ...[...all].filter(([id]) => !inside.has(id)).map(([id, name]) => ({ id, name }))];
  };
  const each = m.how === 'state' ? 'a strip each' : 'a line each';
  const top = () => [offerAll ? { id: 'all', name: `${kind.all} as one line (${m.all})` } : null, { id: 'each', name: `${kind.all}, ${each}` }].filter(Boolean);
  /** What is ticked as the things and as the sources it makes. */
  const chosen = (got) => {
    const ticked = new Set(got.map((one) => one.id));
    // "A line each": all there are. One of the row that the list does not have (nothing written of it yet) stays in it.
    const things = ticked.has('each') ? [...all.keys()] : [...ticked].filter((id) => all.has(id) || held.has(id));
    // "As one line" ticked beside single ones is a row of its own.
    return { things, sources: [ticked.has('all') ? { what, of: null } : null, things.length ? { what, of: things.slice(0, IDS) } : null].filter(Boolean) };
  };
  // Read before the dialog opens: the folders that hold what the row has are open in it.
  let list;
  try { list = await items(); } catch (e) { toast(e.message, { kind: 'bad' }); return null; }
  if (gone()) return null;
  const open = list.filter((x) => x.kids?.some((k) => held.has(k.id))).map((x) => x.id);
  const got = await pickDialog({ title: `${m.name}: which ${kind.many.toLowerCase()}`, primary: old ? 'Change' : 'Add', need: 'Choose at least one.', many: true, most: IDS, items: list, open, picked: new Set(old?.of), pickedFirst: !!old, top, tickFolders: true, divide: true, placeholder: `Search ${kind.many.toLowerCase()}…`, empty: `No ${kind.one} matches.`, label: kind.many,
    run: refuse ? (ticked) => { refuse(chosen(ticked).sources); } : undefined });
  if (gone() || !got?.length) return null;
  const { things, sources } = chosen(got);
  if (things.length > IDS) toast(`At most ${IDS} ${kind.many.toLowerCase()} can be in one row: ${IDS} of ${things.length} were taken.`);
  return { sources, names: new Map(things.filter((id) => all.has(id)).map((id) => [id, all.get(id)])) };
}

// ---------- a source as lines of a chart

/** The unit on a chart's value axis of each measure, and what its values are multiplied by to be in it. */
const UNITS = {
  outages: ['cameras'], bps: ['Mbit/s', 8e-6], fps: ['frames a second'], used: ['GB', 1 / 1024 ** 3], span: ['days', 1 / DAY_S],
  online: ['cameras'], unlicensed: ['cameras'], conn: ['recording servers'], recorded: ['Mbit/s', 8e-6], received: ['Mbit/s', 8e-6],
  rsOnline: ['cameras'], rsOffline: ['cameras'], rsAnswer: ['ms'], usage: ['%'], answer: ['ms'], requests: ['a minute'],
  failed: ['a minute'], wait: ['ms'], held: ['a minute'], people: ['people'], live: ['streams'], archive: ['sessions'],
  exports: ['exports'], sent: ['Mbit/s', 8e-6], cpu: ['%'], memory: ['MB'], pages: ['ms'], warnings: ['a minute'], errors: ['a minute'],
};

/** A line of a chart by name: the measure and of what; `thing` null is all of the kind together. */
export function lineName(what, thing) {
  const m = MEASURES[what];
  return m.kind ? `${m.name} · ${thing ?? allWords(m)}` : m.name;
}

/** The known time of a thing that is on and off over [from, to], as the spans of a chart's switch: on is off line. */
function switched({ spans, gaps }, from, to) {
  return knownParts(gaps, from, Math.min(to, Date.now())).flatMap(([a, b]) => {
    const out = [];
    let at = a;
    for (const [x, y] of spans) {
      if (y <= at || x >= b) continue;
      if (x > at) out.push([at, x, 'off']);
      out.push([Math.max(x, at), Math.min(y, b), 'on']);
      at = y;
    }
    if (at < b) out.push([at, b, 'off']);
    return out;
  });
}

/**
 * A source of a chart out of its reading `d`, over [from, to]: one entry for each of its lines (one of all together,
 * else one for each id), null for a thing the reading does not have (switched off or gone). An entry is `{ name, line }`
 * (with its own `from` and `step`, values in `unit`) or, of one thing that is on and off, `{ name, band }`.
 */
export function chartSeries({ what, of }, d, from, to) {
  const m = MEASURES[what];
  const names = new Map(namesIn(d));
  return (of || [null]).map((id) => {
    const thing = id === null ? null : names.get(`${m.kind}:${id}`);
    if (thing === undefined) return null;
    const got = series({ what, of: id === null ? null : [id] }, d, 0);
    const name = lineName(what, thing);
    if (got.spans) {
      const fill = m.tone === 'bad' ? 'var(--red)' : `var(--st-${m.tone.slice(1)})`;
      return { name, band: { kind: 'switch', fill, spans: switched(got, from, to), more: got.cut, says: (word) => m.words(word === 'on' ? 1 : 0, true) } };
    }
    const [unit, by = 1] = UNITS[what];
    const avg = got.t.map((_, i) => (written(got.values[i]) ? got.values[i] * by : null));
    return { name, line: { unit, from: got.t[0], step: got.step, avg, says: (v) => m.words(v / by, id !== null) } };
  });
}

// ---------- the drawing

const NS = 'http://www.w3.org/2000/svg';
function s(tag, attrs = {}, ...kids) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== null && v !== undefined) el.setAttribute(k, String(v));
  for (const k of kids.flat()) if (k !== null && k !== undefined) el.append(k);
  return el;
}
const written = (v) => v !== null && v !== undefined;

/** The line of a row above its highest point, and the room under its base line. */
const [TOP, UNDER] = [14, 12];

/** The point of a line at a time: the written one nearest within what a line goes over; none: -1. */
function pointAt(source, got, values, time) {
  const { t, step } = got;
  if (!t.length || time === null) return -1;
  const i = Math.floor((time - t[0]) / step);
  // Not for on and off: a neighbour's value would fill a gap.
  const m = MEASURES[source.what];
  const near = m.kind === 'cam' && m.how !== 'state' ? Math.max(0, Math.ceil((5 * MIN) / step) - 1) : 0;
  for (let off = 0; off <= near; off += 1) for (const j of [i - off, i + off]) if (written(values[j])) return j;
  return -1;
}

const overlay = (g, high) => g.append(s('rect', { class: 'st-sel', y: 2, height: high - UNDER - 2, visibility: 'hidden' }), s('line', { class: 'st-cross', y1: 0, y2: high, visibility: 'hidden' }));

/** The stretches of [from, to] that are not in `gaps` (in order, not overlapping). */
function knownParts(gaps, from, to) {
  const out = [];
  let at = from;
  for (const [a, b] of gaps) {
    if (b <= at || a >= to) continue;
    if (a > at) out.push([at, a]);
    at = b;
  }
  if (at < to) out.push([at, to]);
  return out;
}

/** A stretch of time within [from, to] as a block of a drawing `W` wide; none outside it. */
function block([a, b], from, to, W, y, height) {
  if (b <= from || a >= to) return null;
  const left = ((Math.max(a, from) - from) / (to - from)) * W;
  const right = ((Math.min(b, to) - from) / (to - from)) * W;
  return s('rect', { class: 'st-block', x: left.toFixed(1), y, width: Math.max(2, right - left).toFixed(1), height, rx: 1 });
}

/**
 * A strip for each of several things, coloured where it was off, in the order of their names; more than fit at 1 px
 * each: those with the most time off. `view` is what the crosshair needs.
 */
function stripsSvg(source, got, from, to, W, since) {
  const row = clamp(Math.floor(STRIPS / Math.max(1, got.lines.length)), 1, 12);
  const fits = Math.floor(STRIPS / row);
  let shown = got.lines;
  if (shown.length > fits) {
    const away = (l) => l.spans.reduce((sum, [a, b]) => sum + Math.max(0, Math.min(b, to) - Math.max(a, from)), 0);
    shown = shown.map((l) => [away(l), l]).sort((a, b) => b[0] - a[0]).slice(0, fits).map((x) => x[1]).sort(byNameOf);
  }
  const high = Math.max(96, shown.length * row + 8);
  const g = s('svg', { class: `st-svg st-${MEASURES[source.what].tone}`, width: W, height: high, viewBox: `0 0 ${W} ${high}`, 'aria-hidden': 'true' });
  const tall = row >= 4 ? row - 1 : row;
  shown.forEach((l, i) => {
    const y = 4 + i * row;
    // The track only where something is known: a gap has no colour.
    if (row >= 4) for (const [a, z] of knownParts(l.gaps, Math.max(from, since), Math.min(to, Date.now()))) g.append(s('rect', { class: 'st-track', x: (((a - from) / (to - from)) * W).toFixed(1), y, width: (((z - a) / (to - from)) * W).toFixed(1), height: tall }));
    for (const span of l.spans) { const b = block(span, from, to, W, y, tall); if (b) g.append(b); }
  });
  const hi = s('rect', { class: 'st-hirow', x: 0, width: W, height: Math.max(3, row), visibility: 'hidden' });
  g.append(hi);
  overlay(g, high);
  return { g, view: { row, shown, hi } };
}

/** The drawing of a source over [from, to], `W` wide, and what the crosshair needs of it. */
function laneSvg(source, got, from, to, W, since) {
  const m = MEASURES[source.what];
  if (got.lines && m.how === 'state') return stripsSvg(source, got, from, to, W, since);
  // A row of several lines or of streams is higher: they are told apart by how they run.
  const high = got.lines ? 146 : got.streams ? 110 : 78;
  const base = high - UNDER;
  const x = (v) => ((v - from) / (to - from)) * W;
  const all = got.values.filter(written);
  const data = Math.max(0, ...all, ...(got.asked || []).filter(written), got.kept || 0);
  // A count begins at 1, a percentage is full at 100, a line keeps some room over its highest point.
  const most = m.most || (m.how === 'state' ? Math.max(1, data) : data > 0 ? data * 1.1 : 1);
  const y = (v) => base - (Math.min(v, most) / most) * (base - TOP);
  // Of on and off the base line runs only where something is known.
  const known = got.spans ? knownParts(got.gaps, Math.max(from, since), Math.min(to, Date.now()))
    : m.how === 'state' ? got.values.flatMap((v, i) => (written(v) ? [[Math.max(from, got.t[i]), Math.min(to, got.t[i] + got.step)]] : []))
      : [[from, to]];
  const g = s('svg', { class: `st-svg st-${m.tone}`, width: W, height: high, viewBox: `0 0 ${W} ${high}`, 'aria-hidden': 'true' },
    known.map(([a, b]) => s('line', { class: 'st-grid', x1: x(a).toFixed(1), x2: x(b).toFixed(1), y1: base + 0.5, y2: base + 0.5 })));
  const view = { y };
  // A single camera is written every 5 minutes: a line goes over the points between.
  const join = m.kind === 'cam' ? Math.max(0, Math.ceil((5 * MIN) / got.step) - 1) : 0;
  const trace = (values) => {
    const at = values.flatMap((v, i) => (written(v) ? [i] : []));
    let d = '';
    let area = '';
    let stretch = '';
    const lone = [];
    at.forEach((i, n) => {
      const [px, py] = [x(Math.min(got.t[i] + got.step / 2, to)).toFixed(1), y(values[i]).toFixed(1)];
      const after = n > 0 && i - at[n - 1] <= join + 1;
      const before = n + 1 < at.length && at[n + 1] - i <= join + 1;
      d += `${after ? 'L' : 'M'}${px},${py}`;
      stretch += after ? `L${px},${py}` : `M${px},${base}L${px},${py}`;
      if (!before) { area += `${stretch}L${px},${base}Z`; stretch = ''; }
      // A point without neighbours is no line: a stroke of no length with round ends draws it.
      if (!after && !before) { d += 'h0.01'; lone.push([px, py]); }
    });
    return { d, area, lone };
  };
  const path = (values, cls) => {
    const { d, area, lone } = trace(values);
    // Of a stream the stroke alone, in its own colour.
    if (!cls.includes('st-k')) for (const [cx, cy] of lone) g.append(s('circle', { class: 'st-dot', cx, cy, r: 2 }));
    if (m.how === 'area') g.append(s('path', { class: 'st-area', d: area }));
    g.append(s('path', { class: cls, d }));
  };
  if (got.lines) {
    const few = got.lines.length <= FEW;
    view.paths = new Map(got.lines.map((l, n) => {
      const cls = n < FEW ? `st-line st-k st-k${n}` : 'st-line st-k';
      const style = n < FEW ? null : `--k: ${hueOf(n)}`;
      const { d } = trace(l.values);
      g.append(s('path', { class: few ? cls : `${cls} st-many`, style, d }));
      return [l.id, { d, cls, style }];
    }));
    // The line under the pointer once more, on top.
    view.hi = s('path', {});
    g.append(view.hi);
  } else if (got.spans) {
    for (const span of got.spans) { const b = block(span, from, to, W, base - 44, 44); if (b) g.append(b); }
  } else if (m.how === 'state' || m.how === 'bars') {
    got.values.forEach((v, i) => {
      if (!v) return;
      g.append(s('rect', { class: 'st-block', x: x(got.t[i]).toFixed(1), y: y(v).toFixed(1), width: Math.max(2, (got.step / (to - from)) * W - 1).toFixed(1), height: (base - y(v)).toFixed(1), rx: 1 }));
    });
  } else {
    path(got.values, 'st-line');
    // The streams of the one camera as thin lines beside its bit rate.
    (got.streams || []).forEach((stream, n) => path(stream.bps, `st-line st-thin st-k st-k${n + 1}`));
    if (got.asked) path(got.asked, 'st-line st-asked');
    // How long the camera's storage keeps recordings, as a thin line to compare the span with.
    if (got.kept) g.append(s('line', { class: 'st-kept', x1: 0, x2: W, y1: y(got.kept).toFixed(1), y2: y(got.kept).toFixed(1) }));
  }
  if (all.length && !got.spans) g.append(s('text', { x: W - 4, y: 11, 'text-anchor': 'end' }, m.peak ? m.peak(m.most || data) : m.words(m.most || data, !!got.lines)));
  overlay(g, high);
  return { g, view };
}

// ---------- the page

export function statisticsPage(main, { chrome }) {
  chrome({ title: 'Statistics', icon: 'chart' });
  // The time shown: `span` long (Infinity: all there is), ending at `to` (null: now, and it goes on with it).
  const spanBefore = Number(kept('oxc.stats.span'));
  let span = spanBefore > 0 ? Math.max(spanBefore, LEAST) : Infinity;
  let to = null;
  let since = Date.now() - DAY; // the oldest that is kept, once the service has said
  let sources = savedSources();
  let data = new Map(); // the answer for each source, by `keyOf`, of the last reading
  const names = new Map(); // `kind:id` -> the name of one thing, as readings and choosers said it
  let lanes = []; // the rows shown: { source, el, small, value, count, note, read, draw, got, view, step (a line named by the keys) }
  let pointed = null; // the row under the pointer, how far down in its drawing, and where in the window: { lane, y, cx, cy }
  let keyed = null; // the row the keys move the crosshair in
  let cross = null; // the time under the crosshair
  let timer = null;
  let stripTimer = null;
  let asked = 0;
  let stripAsked = 0;
  let over = false;
  let choosing = false; // a chooser is open
  let points = []; // the strip: [time, width, value of the first source]
  let dragging = null; // the strip held: where in the window, and whether it moved
  let pulled = null; // a stretch dragged over a row: { el, from, id }

  const stripPlot = h('div', { class: 'st-over', tabindex: '0', role: 'group' });
  const stripSaid = h('p', { class: 'sec st-said' }); // why the strip could not be read
  const words = h('b', {});
  const long = h('small', {});
  const zoomBy = h('div', { class: 'st-seg', role: 'group', 'aria-label': 'Zoom' });
  const days = h('div', { class: 'st-days' });
  const chips = h('div', { class: 'st-chips' });
  const rows = h('div', { class: 'st-lanes' });
  const none = h('div', { class: 'st-none' }); // the mark of an empty page
  const badge = h('span', { class: 'st-badge', hidden: true });
  // The values at the crosshair, at the pointer. In the body: nothing of the page cuts it off, and it is placed by the
  // window. It takes no pointer and no focus; what the keys read out is in the row (`read`).
  const tip = h('div', { class: 'st-tip', hidden: true, 'aria-hidden': 'true' });

  // ----- the window of time

  const longest = () => clamp(Date.now() - since, LEAST, YEAR);
  const begins = () => Math.min(since, Date.now() - LEAST);
  function range() {
    const d = clamp(span, LEAST, longest());
    const end = to ?? Date.now();
    return [end - d, end];
  }

  /** Shows from `a` to `b`, as far as it is kept; `later`: the reading follows when the strip is let go. */
  function zoomTo(a, b, later = false) {
    const now = Date.now();
    const d = clamp(b - a, LEAST, longest());
    const from = Math.max(Math.min((a + b - d) / 2, now - d), begins());
    const nextSpan = d >= longest() ? Infinity : d;
    const nextTo = from + d >= now - Math.max(30_000, d / 100) ? null : from + d;
    if (nextSpan === span && nextTo === to) return false;
    [span, to] = [nextSpan, nextTo];
    keep('oxc.stats.span', Number.isFinite(span) ? Math.round(span) : null);
    moved(later);
    return true;
  }
  const everything = () => { span = Infinity; to = null; keep('oxc.stats.span', null); moved(); };
  const zoom = (factor, around) => { const [a, b] = range(); const mid = around ?? (a + b) / 2; zoomTo(mid - (mid - a) * factor, mid + (b - mid) * factor); };
  const shift = (part) => { const [a, b] = range(); zoomTo(a + part * (b - a), b + part * (b - a)); };
  /** A step shows that long: up to now where the window ends now, else around its middle. */
  const step = (length) => {
    const [a, b] = range();
    if (to === null) zoomTo(Date.now() - length, Date.now());
    else zoomTo((a + b - length) / 2, (a + b + length) / 2);
  };

  const soon = debounce(() => read(), 300);
  /** The window changed: what is under way writes nothing any more, and it is read once it rests. */
  function moved(later = false) {
    asked += 1;
    clearTimeout(timer);
    paintWindow();
    drawLanes();
    if (later) soon.cancel();
    else soon();
  }

  const zoomButton = (label, name, press, length = null) => h('button', { type: 'button', 'aria-label': name, dataset: { span: length }, onclick: press }, label);
  zoomBy.append(zoomButton('−', 'Zoom out', () => zoom(2)), ...STEPS.map(([label, length]) => zoomButton(label, null, () => step(length), length)), zoomButton('+', 'Zoom in', () => zoom(0.5)));

  function paintWindow() {
    const [a, b] = range();
    const d = b - a;
    const form = new Date(a).getFullYear() !== new Date().getFullYear() ? 'date' : d > 3 * DAY ? 'day' : 'short';
    long.textContent = `${d >= 1.5 * DAY ? plural(Math.round(d / DAY), 'day') : plural(Math.round(d / HOUR), 'hour')} selected`;
    words.textContent = `${when(a, form)} to ${to === null ? 'now' : when(b, form)}`;
    for (const button of zoomBy.querySelectorAll('[data-span]')) button.setAttribute('aria-pressed', String(Math.abs(Number(button.dataset.span) - d) < 1000));
    paintDays();
    drawStrip();
  }

  // ----- the header of the time shown: weeks, days or hours, and one window back and on

  const earlier = h('button', { type: 'button', class: 'st-back', 'aria-label': 'Earlier', onclick: () => shift(-1) }, icon('chevron'));
  const later = h('button', { type: 'button', 'aria-label': 'Later', onclick: () => shift(1) }, icon('chevron'));
  const cells = h('div', {});
  days.append(earlier, cells, later);
  function paintDays() {
    const [a, b] = range();
    const d = b - a;
    // Above three months the cells are months, so that each stays wide enough to read.
    const months = d > 92 * DAY;
    const [unit, hours] = months ? [30 * DAY, 0] : d > 20 * DAY ? [7 * DAY, 0] : d > 1.5 * DAY ? [DAY, 0] : d > 12 * HOUR ? [3 * HOUR, 3] : [HOUR, 1];
    const at = new Date(a);
    if (hours) at.setHours(Math.floor(at.getHours() / hours) * hours, 0, 0, 0);
    else at.setHours(0, 0, 0, 0);
    if (months) at.setDate(1);
    const out = [];
    while (at.getTime() < b) {
      const begin = at.getTime();
      // By the calendar, so that a day of 23 or 25 hours stays one.
      if (months) at.setMonth(at.getMonth() + 1);
      else if (hours) at.setTime(begin + unit);
      else at.setDate(at.getDate() + unit / DAY);
      const wide = Math.min(at.getTime(), b) - Math.max(begin, a);
      if (wide < unit * 0.3) continue;
      const [big, small] = months ? [when(begin, 'monthonly'), when(begin, 'year')]
        : hours ? [when(begin, 'minute'), when(begin, 'weekshort')]
          : [unit > DAY ? `Week of ${when(begin, 'day')}` : when(begin, 'weekshort'), when(begin, 'month')];
      out.push(h('span', { style: `flex-grow:${wide / unit}` }, big, h('small', {}, small)));
    }
    fill(cells, out);
  }

  // ----- the strip of all that is kept

  // Bars of the first source over everything that is kept, the days under them, and the time shown as a field with a
  // handle at each end (owner, 2026-12-23). With no source there are no bars.
  const [BARS, DAYS] = [44, 16];
  function drawStrip() {
    const [first, now] = [begins(), Date.now()];
    const [W, H] = [Math.max(100, stripPlot.clientWidth || 600), BARS + DAYS];
    const x = (v) => ((clamp(v, first, now) - first) / (now - first)) * W;
    const m = sources.length ? MEASURES[sources[0].what] : null;
    const most = m?.most || Math.max(1e-9, ...points.map((p) => p[2]).filter(written));
    const [a, b] = range();
    // One bar every 6 px: the most of what falls into it; none where nothing was written.
    const bars = new Map();
    for (const [t, wide, v] of points) {
      if (!written(v)) continue;
      const k = Math.floor(x(t + wide / 2) / 6);
      bars.set(k, Math.max(bars.get(k) ?? 0, v));
    }
    const drawn = m ? [...bars].flatMap(([k, v]) => {
      const high = m.how === 'state' || m.how === 'bars' ? (v ? 10 + 30 * (v / most) : 0) : 4 + 36 * (v / most);
      const inside = k * 6 + 4 > x(a) && k * 6 < x(b);
      return high ? [s('rect', { class: inside ? 'st-bar in' : 'st-bar', x: k * 6 + 1, y: (BARS - Math.min(high, BARS - 4)).toFixed(1), width: 4, height: Math.min(high, BARS - 4).toFixed(1), rx: 1 })] : [];
    }) : [];
    const marks = [];
    // The days where they begin; under two days the hours.
    const every = now - first > 2 * DAY ? DAY : now - first > 6 * HOUR ? 3 * HOUR : HOUR;
    const start = new Date(first);
    start.setMinutes(0, 0, 0);
    if (every === DAY) start.setHours(0);
    let last = -100;
    for (let t = start.getTime(); t < now; t += every) {
      if (t < first || x(t) - last < 70 || x(t) > W - 30) continue;
      last = x(t);
      marks.push(s('line', { class: 'st-grid', x1: last.toFixed(1), x2: last.toFixed(1), y1: BARS, y2: BARS + 4 }), s('text', { x: (last + 4).toFixed(1), y: H - 3 }, when(t, every === DAY ? 'day' : 'minute')));
    }
    const left = x(a);
    const wide = Math.max(6, x(b) - left);
    const handle = (at) => [s('rect', { class: 'st-handle', x: (at - 4).toFixed(1), y: BARS / 2 - 11, width: 8, height: 22, rx: 3 }), s('line', { class: 'st-grip', x1: at.toFixed(1), x2: at.toFixed(1), y1: BARS / 2 - 5, y2: BARS / 2 + 5 })];
    fill(stripPlot, s('svg', { class: m ? `st-${m.tone}` : null, width: W, height: H, viewBox: `0 0 ${W} ${H}`, 'aria-hidden': 'true' },
      s('line', { class: 'st-grid', x1: 0, x2: W, y1: BARS + 0.5, y2: BARS + 0.5 }), drawn, marks,
      s('rect', { class: 'st-frame', x: left.toFixed(1), y: 1, width: wide.toFixed(1), height: BARS - 2, rx: 5 }),
      handle(Math.max(4, left)), handle(Math.min(W - 4, left + wide))));
    stripPlot.setAttribute('aria-label', `Time shown: ${words.textContent}, ${long.textContent}. Left and right move it, plus and minus zoom, Home shows everything.`);
  }

  /** Which end of the field is under the pointer, within 8 px: 'from', 'to' or none. */
  const endAt = (e) => {
    const r = stripPlot.getBoundingClientRect();
    const [first, now] = [begins(), Date.now()];
    const px = (v) => ((v - first) / (now - first)) * r.width;
    const [a, b] = range();
    const at = e.clientX - r.left;
    return Math.abs(at - px(b)) <= 8 ? 'to' : Math.abs(at - px(a)) <= 8 ? 'from' : null;
  };
  const timeOnStrip = (e) => {
    const r = stripPlot.getBoundingClientRect();
    return begins() + ((e.clientX - r.left) / r.width) * (Date.now() - begins());
  };
  stripPlot.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    const t = timeOnStrip(e);
    const [a, b] = range();
    const end = endAt(e);
    const inside = t >= a && t <= b;
    dragging = { end, hold: inside ? t - a : (b - a) / 2, changed: false };
    stripPlot.setPointerCapture(e.pointerId);
    if (!end && !inside) dragging.changed = zoomTo(t - dragging.hold, t - dragging.hold + (b - a), true);
  });
  stripPlot.addEventListener('pointermove', (e) => {
    if (!dragging) { stripPlot.style.cursor = endAt(e) ? 'ew-resize' : ''; return; }
    const [a, b] = range();
    const t = timeOnStrip(e);
    // A handle moves its end, the other stays; the field itself moves as a whole.
    const went = dragging.end === 'from' ? zoomTo(Math.min(t, b - LEAST), b, true) : dragging.end === 'to' ? zoomTo(a, Math.max(t, a + LEAST), true) : zoomTo(t - dragging.hold, t - dragging.hold + (b - a), true);
    if (went) dragging.changed = true;
  });
  const letGo = () => {
    if (!dragging) return;
    const { changed } = dragging;
    dragging = null;
    if (changed) soon();
  };
  stripPlot.addEventListener('pointerup', letGo);
  stripPlot.addEventListener('pointercancel', letGo);
  stripPlot.addEventListener('lostpointercapture', letGo);
  stripPlot.addEventListener('wheel', (e) => { e.preventDefault(); if (e.deltaY) zoom(e.deltaY > 0 ? 1.25 : 0.8); }, { passive: false });
  stripPlot.addEventListener('keydown', (e) => {
    const act = { ArrowLeft: () => shift(-0.1), ArrowRight: () => shift(0.1), '+': () => zoom(0.5), '=': () => zoom(0.5), '-': () => zoom(2), Home: everything }[e.key];
    if (!act || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    act();
  });

  async function readSince() {
    try {
      const u = await get('statistics/settings');
      if (!over) since = u.since || Date.now() - DAY;
    } catch {
      // Not known how far back it goes: as far as one reading reaches. The readings themselves say what is wrong.
      if (!over) since = Date.now() - YEAR;
    }
  }

  /** The first source over everything that is kept. */
  async function readStrip() {
    clearTimeout(stripTimer);
    const mine = ++stripAsked;
    const source = sources[0];
    const got = [];
    let said = '';
    try {
      const now = Date.now();
      // One reading holds a year at most: more is read a year at a time.
      for (let a = begins(); source && a < now; a += YEAR) {
        const d = await get(pathOf(plan([source], false).get(keyOf(source)), a, Math.min(now, a + YEAR)));
        if (over || mine !== stripAsked) return;
        const one = series(source, d, since);
        one.t.forEach((t, i) => got.push([t, one.step, one.values[i]]));
      }
    } catch (e) {
      if (over || mine !== stripAsked) return;
      said = e.message;
    }
    points = got;
    stripSaid.textContent = said;
    drawStrip();
    stripTimer = setTimeout(stripAgain, STRIP_AGAIN);
  }
  async function stripAgain() {
    if (document.hidden) { stripTimer = setTimeout(stripAgain, STRIP_AGAIN); return; }
    await readSince();
    if (over) return;
    paintWindow();
    readStrip();
  }

  // ----- the sources: chips and rows

  const nameOf = (source) => MEASURES[source.what].name;
  const ofWhat = (source) => {
    const { kind, of } = MEASURES[source.what];
    if (!kind) return of || '';
    if (!source.of) return allWords(MEASURES[source.what]);
    if (several(source.of)) return `${source.of.length} ${KINDS[kind].many.toLowerCase()}`;
    return names.get(`${kind}:${source.of[0]}`) || '…';
  };

  /** The rows changed: kept, drawn anew, read, and the strip read anew where its source is another. */
  function changed(list) {
    const before = JSON.stringify(sources[0]);
    sources = list;
    keep(KEPT, JSON.stringify(sources));
    build();
    if (JSON.stringify(sources[0]) !== before) { points = []; drawStrip(); readStrip(); }
    read();
  }

  // "All together" and a measure of the system that are a row already are not offered again (owner, 2026-12-23).
  // Single things may be in several rows: sets of them are compared.
  const added = (what) => sources.some((x) => x.what === what && x.of === null);

  /** Puts the rows of `fresh` in, in the place of `old` when there is one, as far as there is room. */
  function place(fresh, old = null) {
    const at = sources.indexOf(old);
    const rest = sources.filter((x) => x !== old);
    const more = fresh.filter((x) => !rest.some((y) => same(x, y)));
    // A row changed to what another one shows stays as it was.
    if (old && fresh.length && !more.length) { toast('This choice is shown already.'); return; }
    const room = Math.max(0, SOURCES - rest.length);
    if (more.length > room) toast(room ? `At most ${SOURCES} rows can be shown: ${room} of ${more.length} were added.` : `At most ${SOURCES} rows can be shown. Remove one first.`);
    const list = [...rest];
    list.splice(at < 0 ? list.length : at, 0, ...more.slice(0, room));
    if (JSON.stringify(list) !== JSON.stringify(sources)) changed(list);
  }

  /** Of what (`chooseThings`). What is ticked is one row; `old`: the row whose things are changed. */
  async function choose(what, old = null) {
    const { kind } = MEASURES[what];
    const [from, until] = range();
    if (choosing) return; // a second press while the first still reads
    choosing = true;
    const got = await chooseThings(what, { old, offerAll: !added(what), from, to: until, gone: () => over });
    choosing = false;
    if (over || !got) return;
    for (const [id, name] of got.names) names.set(`${kind}:${id}`, name);
    place(got.sources, old);
  }

  const menu = (e) => addMenu(e.currentTarget, added, (what) => (MEASURES[what].kind ? choose(what) : place([{ what, of: null }])));

  const adder = h('button', { type: 'button', class: 'st-add', 'aria-haspopup': 'menu', onclick: menu }, '+ Add data');
  const clear = h('button', { type: 'button', class: 'st-clear', onclick: () => changed([]) }, 'Remove all');
  const between = h('span', { class: 'st-between', 'aria-hidden': 'true' });
  let chipsNow = null; // the chips are painted anew only when they say something else, so that no press on one is lost
  function paintChips() {
    const says = JSON.stringify(sources.map((source) => [source.what, source.of, ofWhat(source)]));
    if (says === chipsNow) return;
    chipsNow = says;
    const onClear = document.activeElement === clear;
    const held = chips.contains(document.activeElement) && document.activeElement !== adder ? [...chips.querySelectorAll('.st-chip button')].indexOf(document.activeElement) : -1;
    fill(chips, adder, sources.length > 1 ? clear : null, sources.length ? between : null, sources.map((source, i) => {
      const said = [h('i', {}), nameOf(source), h('small', {}, ofWhat(source))];
      // A press on the words of a row of chosen things changes the choice.
      const words = source.of
        ? h('button', { type: 'button', class: 'st-words', 'aria-label': `Change ${nameOf(source)} ${ofWhat(source)}`, onclick: () => choose(source.what, source) }, said)
        : said;
      return h('span', { class: `st-chip st-${MEASURES[source.what].tone}` }, words,
        h('button', { type: 'button', 'aria-label': `Remove ${nameOf(source)} ${ofWhat(source)}`.trim(), onclick: () => changed(sources.filter((_, k) => k !== i)) }, icon('close')));
    }));
    if (onClear) (clear.isConnected ? clear : adder).focus({ preventScroll: true });
    else if (held >= 0) {
      const buttons = chips.querySelectorAll('.st-chip button');
      (buttons[Math.min(held, buttons.length - 1)] || adder).focus({ preventScroll: true });
    }
  }

  /** The rows anew, in the order of the chips. */
  function build() {
    cross = null;
    pointed = null;
    keyed = null;
    badge.hidden = true;
    tip.hidden = true;
    lanes = sources.map((source) => {
      const many = several(source.of);
      const small = h('small', {}, ofWhat(source));
      // Of several things the side has no room for names and values (owner, 2026-12-24): they are in the tip. On and
      // off keeps how many are off and what the row leaves out; `read` is not seen, the keys read it out.
      const state = many && MEASURES[source.what].how === 'state';
      const count = state ? h('div', {}) : null;
      const note = state ? h('div', { class: 'sec' }) : null;
      const read = many ? h('span', { class: 'st-read' }) : null;
      const value = h('div', { class: 'st-val' }, count, read, note);
      const draw = h('div', { class: 'st-draw', tabindex: '0', role: 'img' });
      const el = h('div', { class: `st-lane st-${MEASURES[source.what].tone}` }, h('div', { class: 'st-side' }, h('b', {}, nameOf(source)), small, value), draw);
      return { source, el, small, value, count, note, read, draw, got: null, view: null, step: null };
    });
    fill(none, lanes.length ? null : emptyMark('Nothing is added. Press Add data to choose what to see.'));
    fill(rows, lanes.length ? [badge, lanes.map((l) => l.el)] : none);
    paintChips();
    drawLanes();
  }

  function drawLanes() {
    const [a, b] = range();
    for (const lane of lanes) {
      const d = data.get(keyOf(lane.source));
      lane.small.textContent = ofWhat(lane.source);
      lane.got = d && !d.error && !d.empty ? series(lane.source, d, since) : null;
      lane.view = null;
      lane.draw.setAttribute('aria-label', `${nameOf(lane.source)} ${ofWhat(lane.source)}. Left and right read the values.${several(lane.source.of) ? ' Up and down go through the lines.' : ''}`);
      const some = (got) => (got.lines ? got.lines.some((l) => l.values.some(written)) : got.values.some(written));
      const why = !d ? 'Reading the statistics…' : d.error || (d.empty ? 'No statistics yet' : some(lane.got) ? '' : 'Nothing was written in this time.');
      const W = Math.max(100, lane.draw.clientWidth || 600);
      if (why) fill(lane.draw, h('p', { class: d?.error ? 'st-why form-error' : 'st-why sec' }, why));
      else {
        const { g, view } = laneSvg(lane.source, lane.got, a, b, W, since);
        lane.view = view;
        fill(lane.draw, g);
      }
    }
    hover(cross);
  }

  /** The line or strip of a row of several that is named: under the pointer, else the one the keys are on. */
  function namedOf(lane, values) {
    const { view } = lane;
    if (!view) return null;
    const at = pointed?.lane === lane && cross !== null ? pointed.y : null;
    if (view.shown) return at === null ? view.shown.find((l) => l.id === lane.step) : view.shown[Math.floor((at - 4) / view.row)];
    if (at === null) return values.find(([l]) => l.id === lane.step)?.[0];
    return values.reduce((best, one) => (best && Math.abs(view.y(best[1]) - at) <= Math.abs(view.y(one[1]) - at) ? best : one), null)?.[0];
  }

  /** The lines of a row of several with their value at a time. */
  function valuesAt(lane, time) {
    return lane.got.lines.flatMap((l) => {
      const j = pointAt(lane.source, lane.got, l.values, time);
      return j < 0 ? [] : [[l, l.values[j]]];
    });
  }

  /** The first `TIP_ROWS` of the rows of a tip, and how many are left out. */
  const capped = (rows) => ({ rows: rows.slice(0, TIP_ROWS), more: Math.max(0, rows.length - TIP_ROWS) });

  /**
   * The side and the highlight of a row of several things; `i` is the point at the crosshair, else the latest. Gives
   * what the tip says of it: `sum`, `rows` (`{ k | hue, name, says, on, wrong, tag }`), `more` left out and `notes`.
   */
  function hoverMany(lane, i) {
    const m = MEASURES[lane.source.what];
    const { got, view } = lane;
    const time = cross ?? got?.t[i] ?? null;
    const values = got ? valuesAt(lane, time) : [];
    const one = namedOf(lane, values);
    const found = one ? values.find(([l]) => l === one) : null;
    const named = one ? (found ? `${one.name}: ${m.words(found[1], true)}` : one.name) : '';
    if (m.how === 'state') {
      const count = i < 0 ? null : got.values[i];
      const unsure = count === null ? 0 : got.lines.filter((l) => !written(l.values[i])).length;
      const sum = !got ? '' : count === null ? 'nothing written' : `${m.words(count, false)}${unsure ? `, ${unsure} not known` : ''}`;
      lane.count.textContent = sum;
      lane.count.classList.toggle('st-wrong', !!count);
      lane.read.textContent = named;
      const left = view && view.shown.length < got.lines.length;
      const notes = [left ? `${view.shown.length} of ${got.lines.length} shown` : '', got?.lines.some((l) => l.cut) ? 'older outages left out' : ''].filter(Boolean);
      lane.note.textContent = notes.join(' · ');
      if (!view) return null;
      const at = view.shown.indexOf(one);
      view.hi.setAttribute('y', 4 + Math.max(0, at) * view.row);
      view.hi.setAttribute('visibility', at < 0 ? 'hidden' : 'visible');
      // The strip under the pointer first, then the others that are off.
      const row = (l, v) => ({ name: l.name, says: written(v) ? m.words(v, true) : 'not known', on: l === one, wrong: !!v, quiet: !v });
      const rows = [...(one ? [row(one, found?.[1])] : []), ...values.filter(([l, v]) => v && l !== one).map(([l, v]) => row(l, v))];
      if (left) notes[0] += ': those with the most time off';
      return { sum, ...capped(rows), notes };
    }
    const sorted = [...values].sort((x, y) => y[1] - x[1]);
    const ends = (word, x) => (x ? `${word} ${m.words(x[1], true)} ${x[0].name}` : '');
    lane.read.textContent = [named, sorted.length ? ends('highest', sorted[0]) : got ? 'nothing written' : '', ends('lowest', sorted.at(-1))].filter(Boolean).join(', ');
    const path = one && view?.paths.get(one.id);
    view?.hi.setAttribute('class', path ? `${path.cls} st-hi` : '');
    view?.hi.setAttribute('d', path ? path.d : '');
    if (path?.style) view.hi.setAttribute('style', path.style); else view?.hi.removeAttribute('style');
    if (!view) return null;
    // By value, the highest first. Of more than the tip names: the highest ones, the named one, and the lowest.
    const [top, low] = [sorted[0], sorted.length > 1 ? sorted.at(-1) : null];
    const colour = (n) => (n < FEW ? { k: `st-k${n}` } : { hue: hueOf(n) });
    const row = (x) => ({ ...colour(got.lines.indexOf(x[0])), name: x[0].name, says: m.words(x[1], true), on: x[0] === one, tag: !low ? '' : x === top ? 'highest' : x === low ? 'lowest' : '' });
    let list = sorted;
    if (sorted.length > TIP_ROWS) {
      const head = sorted.slice(0, TIP_ROWS - 2);
      list = [...head, found && !head.includes(found) && found !== low ? found : sorted[TIP_ROWS - 2], low];
    }
    const missing = got.lines.length - values.length;
    return { rows: list.map(row), more: sorted.length - list.length, notes: [!sorted.length ? 'nothing written' : missing ? `${missing} without a value` : ''].filter(Boolean) };
  }

  /**
   * The tip of the row under the pointer, or of the one the keys are in: the time, the row, and `said` (`sum`, `rows`,
   * `more`, `notes`). Every name is a text child. It stays inside the window: left of the pointer and above it where
   * the other side has no room.
   */
  function paintTip(lane, said) {
    const some = said && (said.sum || said.rows.length || said.notes.length);
    tip.hidden = !some || cross === null;
    if (tip.hidden) return;
    const [a, b] = range();
    const line = ({ k, hue, name, says, on, wrong, quiet, tag }) => h('div', { class: ['st-tip-row', k, on ? 'on' : '', wrong ? 'st-wrong' : '', quiet ? 'quiet' : ''].filter(Boolean).join(' '), style: hue ? `--k: ${hue}` : null },
      h('i', {}), h('span', { class: 'st-tip-name' }, name), tag ? h('small', {}, tag) : null, h('span', { class: 'st-tip-says' }, says));
    // The rows left out stand before the last one where that is the lowest.
    const rest = said.more ? h('div', { class: 'st-tip-more' }, `and ${num(said.more)} more`) : null;
    const rows = said.rows.map(line);
    if (rest) rows.splice(said.rows.at(-1)?.tag === 'lowest' ? rows.length - 1 : rows.length, 0, rest);
    tip.className = `st-tip st-${MEASURES[lane.source.what].tone}`;
    // The time stands at the crosshair, not here once more (owner, 2026-12-24).
    fill(tip, h('div', { class: 'st-tip-head' }, h('b', {}, nameOf(lane.source))),
      said.sum ? h('div', { class: 'st-tip-sum' }, said.sum) : null, rows, said.notes.map((text) => h('div', { class: 'st-tip-more' }, text)));
    const r = lane.draw.getBoundingClientRect();
    // With the keys: at the crosshair, at the top of the row.
    const [px, py] = pointed?.lane === lane ? [pointed.cx, pointed.cy] : [r.left + ((cross - a) / (b - a)) * r.width, r.top];
    // Measured at the corner of the window, where nothing narrows it.
    Object.assign(tip.style, { left: '0', top: '0' });
    const [w, hgt] = [tip.offsetWidth, tip.offsetHeight];
    const [W, H] = [document.documentElement.clientWidth, document.documentElement.clientHeight];
    tip.style.left = `${Math.max(8, px + 14 + w > W - 8 ? px - 14 - w : px + 14)}px`;
    tip.style.top = `${Math.max(8, py + 16 + hgt > H - 8 ? py - 12 - hgt : py + 16)}px`;
  }

  /** The crosshair and the value of every row at `time`; null: the latest values. */
  function hover(time) {
    const [a, b] = range();
    cross = time === null || time < a || time > b ? null : time;
    const tipped = pointed?.lane ?? keyed;
    let said = null;
    let at = null;
    for (const lane of lanes) {
      const m = MEASURES[lane.source.what];
      const line = lane.draw.querySelector('.st-cross');
      if (line) {
        const x = cross === null ? 0 : ((cross - a) / (b - a)) * Number(line.ownerSVGElement.getAttribute('width'));
        line.setAttribute('x1', x);
        line.setAttribute('x2', x);
        line.setAttribute('visibility', cross === null ? 'hidden' : 'visible');
        at = { x: lane.draw.offsetLeft + x };
      }
      let i = -1;
      // The latest of on and off is the latest point a sample is surely written for, known or not.
      const latest = () => (m.how === 'state' ? lane.got.t.findLastIndex((t) => t <= Date.now() - MIN) : lane.got.values.findLastIndex(written));
      if (lane.got) i = cross === null ? latest() : pointAt(lane.source, lane.got, lane.got.values, cross);
      if (lane.read) {
        const parts = hoverMany(lane, i);
        if (lane === tipped) said = parts;
        continue;
      }
      const one = !!lane.source.of;
      const v = i < 0 ? null : lane.got.values[i];
      const asked = lane.got?.asked?.[i];
      const each = (lane.got?.streams || []).filter((x) => written(x.bps[i]));
      const text = v === null ? 'nothing written' : `${m.words(v, one)}${written(asked) ? `, ${num(asked, 1)} asked for` : ''}${lane.got?.kept ? ` of ${reach(lane.got.kept)}` : ''}`;
      const unsure = i < 0 ? 0 : lane.got.unknown?.[i];
      lane.value.textContent = !lane.got ? '' : `${text}${v !== null && unsure ? `, ${unsure} not known` : ''}${lane.got.cut ? ', older outages left out' : ''}`;
      lane.value.classList.toggle('st-wrong', m.how === 'state' && !!v);
      if (lane !== tipped || !lane.view) continue;
      // In the tip the value once more, each of several streams in its colour, and which cameras and servers, where
      // the row counts them: not a line under the count (the rows keep their height while the pointer moves; owner,
      // 2026-12-23).
      const d = data.get(keyOf(lane.source));
      // Which are off, a row each (the service names 12 at most; the tip `TIP_ROWS` rows in all).
      const off = (!one && (lane.source.what === 'outages' ? d?.offline?.badNames : lane.source.what === 'conn' ? d?.state?.badNames : null)?.[i]) || [];
      const named = off.slice(0, TIP_ROWS - 1);
      said = {
        rows: [{ name: ofWhat(lane.source), says: lane.value.textContent, wrong: m.how === 'state' && !!v }, ...each.map((x) => ({ k: `st-k${lane.got.streams.indexOf(x) + 1}`, name: x.name, says: m.words(x.bps[i]) })),
          ...named.map((name) => ({ name, says: m.words(1, true), wrong: true }))],
        more: off.length ? Math.max(0, (v || 0) - named.length) : 0,
        notes: [(!one && lane.source.what === 'span' && d?.total?.spanOf?.[i]) || ''].filter(Boolean),
      };
    }
    paintTip(tipped, said);
    badge.hidden = cross === null || !at;
    if (!badge.hidden) {
      badge.textContent = when(cross, b - a > 2 * DAY ? 'near' : 'minute');
      badge.style.left = `${at.x}px`;
    }
  }

  // ----- the pointer and the keys on the rows

  /** Where the pointer is in a drawing, as a time of the window; the right edge is its end. */
  const timeIn = (el, e) => {
    const r = el.getBoundingClientRect();
    const [a, b] = range();
    return a + clamp((e.clientX - r.left) / r.width, 0, 1) * (b - a);
  };
  const stretch = (el, x) => {
    const sel = el.querySelector('.st-sel');
    if (!sel) return;
    if (x === null) { sel.setAttribute('visibility', 'hidden'); return; }
    sel.setAttribute('x', Math.min(pulled.x, x));
    sel.setAttribute('width', Math.abs(x - pulled.x));
    sel.setAttribute('visibility', 'visible');
  };
  const inside = (el, e) => clamp(e.clientX - el.getBoundingClientRect().left, 0, el.getBoundingClientRect().width);
  const drop = () => { if (!pulled) return; stretch(pulled.el, null); pulled = null; };
  rows.addEventListener('pointerdown', (e) => {
    const el = e.target.closest('.st-draw');
    if (!el || e.button !== 0) return;
    pulled = { el, x: inside(el, e), time: timeIn(el, e) };
    el.setPointerCapture(e.pointerId);
  });
  rows.addEventListener('pointermove', (e) => {
    const el = pulled?.el || e.target.closest('.st-draw');
    if (!el) return;
    if (pulled) stretch(el, inside(el, e));
    const lane = lanes.find((l) => l.draw === el);
    pointed = lane ? { lane, y: e.clientY - el.getBoundingClientRect().top, cx: e.clientX, cy: e.clientY } : null;
    keyed = null;
    for (const l of lanes) l.step = null;
    hover(timeIn(el, e));
  });
  rows.addEventListener('pointerup', (e) => {
    if (!pulled) return;
    const { el, x, time } = pulled;
    const [now, end] = [inside(el, e), timeIn(el, e)];
    drop();
    if (Math.abs(now - x) > 6) zoomTo(Math.min(time, end), Math.max(time, end));
  });
  rows.addEventListener('pointercancel', drop);
  rows.addEventListener('lostpointercapture', drop);
  rows.addEventListener('pointerleave', () => { pointed = null; hover(null); });
  rows.addEventListener('dblclick', (e) => { if (e.target.closest('.st-draw')) everything(); });
  // Only with Ctrl: the wheel alone scrolls the page.
  rows.addEventListener('wheel', (e) => {
    const el = e.target.closest('.st-draw');
    if (!el || !e.ctrlKey || !e.deltaY) return;
    e.preventDefault();
    zoom(e.deltaY > 0 ? 1.25 : 0.8, timeIn(el, e));
  }, { passive: false });
  /** Up or down: the next line of a row of several, by value (strips as they stand), so that each can be named. */
  function stepLine(lane, by) {
    const [a, b] = range();
    if (cross === null) hover(b - Math.max(lane.got.step, (b - a) / 500) / 2);
    const list = lane.view.shown || valuesAt(lane, cross).sort((x, y) => y[1] - x[1]).map(([l]) => l);
    const at = list.findIndex((l) => l.id === lane.step);
    lane.step = list[at < 0 ? 0 : clamp(at + by, 0, list.length - 1)]?.id ?? null;
    hover(cross);
  }
  rows.addEventListener('keydown', (e) => {
    const lane = lanes.find((l) => l.draw === e.target);
    if (!lane?.got || e.ctrlKey || e.altKey || e.metaKey) return;
    const go = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity, Escape: 0 }[e.key];
    const by = lane.read && lane.view ? { ArrowUp: -1, ArrowDown: 1 }[e.key] : undefined;
    if (go === undefined && by === undefined) return;
    e.preventDefault();
    pointed = null;
    keyed = lane;
    lane.value.setAttribute('aria-live', 'polite');
    if (by !== undefined) { stepLine(lane, by); return; }
    const [a, b] = range();
    const width = Math.max(lane.got.step, (b - a) / 500);
    if (e.key === 'Escape') lane.step = null;
    hover(e.key === 'Escape' ? null : clamp(cross === null && Number.isFinite(go) ? b - width / 2 : (cross ?? b) + go * width, a, b));
  });
  rows.addEventListener('focusout', (e) => {
    const lane = lanes.find((l) => l.draw === e.target);
    lane?.value.removeAttribute('aria-live');
    if (lane) lane.step = null;
    if (lane === keyed) keyed = null;
    hover(null);
  });

  // ----- reading

  /** Something is in the hand: the page is not drawn anew under it. */
  const busy = () => dragging || pulled || choosing;
  const again = () => { clearTimeout(timer); timer = setTimeout(() => read(true), AGAIN); };

  /** The names a reading holds, and the rows without the things it says are switched off or gone: whether any goes. */
  function learn() {
    for (const d of data.values()) {
      for (const [key, name] of namesIn(d)) names.set(key, name);
    }
    let any = false;
    const list = sources.flatMap((source) => {
      if (!source.of) return [source];
      // Only what the service names goes: missing from an answer says nothing (statistics just deleted or begun).
      const off = new Set(data.get(keyOf(source))?.off);
      const of = source.of.filter((id) => !off.has(id));
      if (of.length === source.of.length) return [source];
      any = true;
      return of.length ? [{ what: source.what, of }] : [];
    });
    return any ? list : null;
  }

  /** `auto`: a reading of its own every 30 s. */
  async function read(auto = false) {
    clearTimeout(timer);
    if (auto && (document.hidden || busy())) return again();
    const mine = ++asked;
    const [a, b] = range();
    // Only what the rows need, each once; one that fails does not hide the others.
    const wanted = plan(sources);
    const routes = [...new Set(wanted.values())];
    const got = Object.fromEntries(await Promise.all(routes.map(async (route) => {
      try { return [route, await get(pathOf(route, a, b))]; } catch (e) { return [route, { error: e.message }]; }
    })));
    if (over || mine !== asked) return undefined;
    if (auto && busy()) return again();
    data = new Map([...wanted].map(([key, route]) => [key, got[route]]));
    const left = learn();
    if (left) return changed(left);
    paintWindow(); // "from" goes on with now
    paintChips();
    drawLanes();
    // A time that is over does not change: it is read again only after a failure.
    if (to === null || Object.values(got).some((d) => d.error)) again();
    return undefined;
  }

  const redraw = debounce(() => { drawLanes(); drawStrip(); }, 150);
  const sized = 'ResizeObserver' in window ? new ResizeObserver(redraw) : null;
  sized?.observe(rows);
  sized?.observe(stripPlot);

  main.classList.add('st-page');
  fill(main, h('div', { class: 'st' }, h('div', { class: 'st-timeline' },
    h('div', { class: 'st-zoom' }, h('span', { class: 'sec' }, 'Zoom'), zoomBy, h('span', { class: 'st-shown' }, long, words)),
    stripPlot, stripSaid, days, chips, rows)));
  document.body.append(tip);
  build();
  // How far back it goes is known first: the window is cut to it.
  readSince().then(() => {
    if (over) return;
    paintWindow();
    read();
    readStrip();
  });
  return {
    stop() {
      over = true;
      clearTimeout(timer);
      clearTimeout(stripTimer);
      for (const d of [soon, redraw]) d.cancel();
      sized?.disconnect();
      tip.remove();
      main.classList.remove('st-page');
    },
  };
}

// ---------- the settings

/** The card Statistics of the General page: `{ el, stop }`. What is changed in it is saved at once. */
export function statisticsCard() {
  let over = false;
  const keepOn = h('ak-switch', { 'aria-label': 'Keep statistics' });
  const size = h('ak-number', { min: 0.1, max: 100, step: 0.5, unit: 'GB', 'aria-label': 'At most' });
  const used = h('span', { class: 'st-used' });
  const remove = h('button', { class: 'pill danger', type: 'button' }, icon('trash'), 'Delete all statistics…');
  const box = h('div', { class: 'set-part' });
  let now = null; // what the service said last: the stored size and the bytes in use

  const show = (u) => {
    if (over) return;
    now = u;
    if (!box.contains(document.activeElement)) {
      keepOn.checked = u.keep;
      size.value = Math.round((u.maxMb / 1024) * 10) / 10;
    }
    const cap = u.maxMb * 1048576;
    const days = u.since && u.bytes > 0 ? ((Date.now() - u.since) / DAY) * (cap / u.bytes) : null;
    // One line: the figure, then a short bar. Since when and how many days fit are its tip.
    const tip = [u.since ? `Since ${when(u.since, 'date')}` : null, days && days > 1 && (Date.now() - u.since) > DAY ? `about ${plural(Math.round(days), 'day')} fit` : null].filter(Boolean).join(' · ');
    if (tip) used.dataset.tip = tip; else delete used.dataset.tip;
    fill(used, h('span', { class: 'sec' }, bytes(u.bytes)),
      shareBar([[u.bytes, null, 'In use', bytes(u.bytes)], [Math.max(0, cap - u.bytes), 'off', 'Free', bytes(Math.max(0, cap - u.bytes))]]));
    remove.disabled = !u.bytes;
  };
  const load = async () => { try { show(await get('statistics/settings')); } catch (e) { fill(box, h('ak-banner', { kind: 'bad' }, e.message)); } };
  const save = (body, said) => run(async () => show(await put('statistics/settings', body)), said);
  keepOn.addEventListener('change', () => save({ keep: keepOn.checked }, keepOn.checked ? 'Statistics are kept' : 'Statistics are no longer kept'));
  size.addEventListener('change', async () => {
    const gb = Number(size.value);
    if (!(gb > 0)) return;
    const maxMb = Math.round(gb * 1024);
    const told = `Statistics take at most ${num(gb, 1)} GB`;
    // Below what they take at this moment the oldest are deleted at once: asked first, and the service takes it only confirmed.
    if (!now || maxMb * 1048576 >= now.bytes) return save({ maxMb }, told);
    const done = await confirmDialog(`The statistics take ${bytes(now.bytes)}. To fit into ${num(gb, 1)} GB the oldest of them are deleted for good.`, { title: 'Delete the oldest statistics?', ok: 'Delete the oldest', danger: true,
      run: async () => show(await put('statistics/settings', { maxMb, confirm: true })) });
    if (done) toast(told, { kind: 'ok' });
    else if (now) size.value = Math.round((now.maxMb / 1024) * 10) / 10;
    keepFocus(size);
  });
  remove.addEventListener('click', async () => {
    if (await confirmDialog('Every statistic kept so far is deleted. While statistics are kept, new ones begin at once.', { title: 'Delete all statistics?', ok: 'Delete all statistics', danger: true,
      run: async () => show(await del('statistics')) })) toast('Deleted all statistics', { kind: 'ok' });
    keepFocus(remove);
  });
  // The switch the card is about stands in its head.
  fill(box, settingsCard('Statistics', [
    h('div', { class: 'row' }, h('span', { class: 'grow' }, 'At most'), size),
    h('div', { class: 'row' }, h('span', { class: 'grow' }, 'In use'), used),
    h('div', { class: 'bar end' }, remove)], { icon: 'chart', side: keepOn, cls: 'st-set' }));
  load();
  return { el: box, stop() { over = true; } };
}
