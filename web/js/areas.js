// The page of each area of the Configuration (Servers, Rules and events, Visuals, Devices, Security, System): opened by the
// area's rail button and by the area's own row at the top of its tree. Each is the Overview's anatomy (status.js): a band of
// up to four figures, then cards of rows. What is pressed says where it leads in `data-act` ("go:<page>", "cams:<state>"), one
// listener of the page hears it, and new figures are written into the elements that are there (`morph`). A page reads what it
// needs when it opens, out of the routes and lists the tree and the other pages read already, and stops all of it in `stop()`.
import { h, fill, plural, morph, when, wall, short, clock, byNameOf } from './util.js';
import { get } from './api.js';
import { S, isDisabled, isAdminRole, membersOf, warningsOf, rolesOf } from './state.js';
import { go } from './nav.js';
import { shareBar, said, tag, tags } from './ui.js';
import { poll, remember, lastStatus, hardwareIn, figure, line, card, mark, n, EVERY, cameraFigure, recorderFigure, storageFigure, camerasCard, otherServersCard } from './status.js';
import { serversData, recorderStrip } from './servers.js';
import { stateWord } from './live.js';
import { deviceLicences } from './licenses.js';
import * as devadmin from './devadmin.js';
import { KINDS, kindOf, itemsOf, errorOf, needKind, unreadableOf, eventsOf, whyOf, whenRulesChange, nameWords, namingTrouble, EVENT_KINDS } from './rules.js';
import { usersOf } from './rxlists.js';
import { dashboardList, dashboardsError, loadDashboards, whenDashboardsChange, roleName, newDashboard } from './viewitems.js';
import { overviewFigures } from './pages.js';
import { overlayList, loadOverlays, whenOverlaysChange, overlayWords } from './overlays.js';
import { alarmViewList, loadAlarmViews, whenAlarmViewsChange, newAlarmView, alarmViewWords } from './alarmviews.js';
import { forumList, loadForums, whenForumsChange, newForum, forumRoles } from './forums.js';
import { mapList, mapsError, loadMaps, whenMapsChange, newFloorPlan, newGeoMap, roleName as mapRoleName, kindWord } from './maps.js';
import { tileServers, tileServersError, loadTileServers, whenTileServersChange } from './tileservers.js';

/** Two lines of a row: the name, and what it is. */
const two = (a, b) => h('span', { class: 'ov-two' }, h('strong', {}, a), b ? h('small', {}, b) : null);
/** The band of figures: as many columns as figures. */
const band = (...figs) => { const list = figs.filter(Boolean); return h('section', { class: 'ov-card ov-figs', style: `--n: ${list.length}` }, list); };
const rows = (...list) => h('div', { class: 'ov-rows' }, list.flat().filter(Boolean));
const calm = (text) => h('div', { class: 'ov-calm' }, mark('info', 'idle'), text);
const cols = (left, right) => h('div', { class: 'ov-cols' }, h('div', { class: 'ov-stack' }, left.filter(Boolean)), h('div', { class: 'ov-stack' }, right.filter(Boolean)));
const days = (iso) => { const t = new Date(iso).getTime(); return Number.isNaN(t) ? null : Math.ceil((t - Date.now()) / 86400000); };

/**
 * The frame of every area page: its body redrawn by `draw()` (null while there is nothing to show), the one
 * listener of what is pressed. `start(paint)` begins what the page follows and answers what ends it.
 */
function areaPage(main, chrome, { title, icon, actions = [], draw, start = () => () => {} }) {
  chrome({ title, icon, actions });
  main.classList.add('ov-page');
  const body = h('div', {});
  fill(main, body);
  const paint = () => {
    if (!main.isConnected) return;
    const next = draw();
    if (!next) { if (!body.querySelector('.ov')) fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' })); return; }
    const had = body.firstElementChild;
    if (had?.classList.contains('ov')) morph(had, next); else fill(body, next);
  };
  const act = (el) => {
    const to = el.dataset.act;
    const rest = to.slice(to.indexOf(':') + 1);
    // A camera state opens the Cameras page, so that the area stays (owner's decision, 2026-12-18).
    go(to.startsWith('cams:') ? 'dev:cameras' : rest);
  };
  main.addEventListener('click', (e) => { const el = e.target.closest?.('[data-act]'); if (el && main.contains(el)) act(el); });
  // A strip is no button: Enter and Space open it as a press does.
  main.addEventListener('keydown', (e) => {
    const el = e.target.closest?.('[data-act]');
    if (!el || el !== e.target || el.tagName === 'BUTTON' || (e.key !== 'Enter' && e.key !== ' ')) return;
    e.preventDefault();
    act(el);
  });
  const end = start(paint);
  paint();
  return { update: () => { paint(); return true; }, stop: () => end() };
}

/** Reads api/status/system every few seconds while the page shows, as the Overview does; the tree follows what it reads. */
function followStatus(main, then) {
  let s = null;
  const loop = poll(main, async () => {
    try { s = await get('status/system'); } catch { return EVERY; } // what was shown stays
    if (!main.isConnected) return EVERY;
    remember(s);
    await then(s);
    return s.ready ? EVERY : 1000;
  });
  return loop.stop;
}

// ---------- Servers

export function serversArea(main, { chrome }) {
  let s = lastStatus();
  return areaPage(main, chrome, {
    title: 'Servers', icon: 'server',
    draw: () => {
      if (!s?.ready) return null;
      const recorders = s.recorders || [];
      const d = serversData();
      const fo = [...(d?.failover?.groups || []).flatMap((g) => g.servers), ...(d?.failover?.ungrouped || [])];
      const mobile = d?.mobile || [];
      let foFigure = null;
      if (fo.length) {
        const on = fo.filter((x) => x.enabled !== false);
        const working = on.filter((x) => x.standsInFor?.length);
        const silent = on.filter((x) => !x.standsInFor?.length && x.answers === false);
        const note = working.length ? working.map((x) => `${x.name} stands in for ${x.standsInFor.map((r) => r.name).join(', ')}`).join(' · ')
          : silent.length ? `${plural(silent.length, 'failover server')} not answering` : on.length ? 'All on standby' : 'All disabled';
        foFigure = figure(working.length === 1 ? `go:fo:server:${working[0].id}` : 'go:failover', 'sync', 'Failover', n(working.length), `of ${n(fo.length)} standing in`,
          shareBar([[working.length, 'work', 'Standing in'], [on.length - working.length - silent.length, 'ok', 'On standby'], [silent.length, 'bad', 'Not answering'], [fo.length - on.length, 'off', 'Disabled']]),
          working.length ? 'work' : silent.length ? 'bad' : on.length ? 'ok' : 'off', note, note);
      }
      let mobileFigure = null;
      if (mobile.length) {
        const answering = mobile.filter((x) => x.answers === true).length;
        const silent = mobile.filter((x) => x.enabled !== false && x.answers === false).length;
        const note = mobile.length === 1 ? [mobile[0].name, mobile[0].version].filter(Boolean).join(' · ') : silent ? `${n(silent)} not answering` : 'All answering';
        mobileFigure = figure(mobile.length === 1 ? `go:mobile:${mobile[0].id}` : 'go:mobile', 'server', mobile.length === 1 ? 'Mobile server' : 'Mobile servers', n(answering), `of ${n(mobile.length)} answering`,
          shareBar([[answering, 'ok', 'Answering'], [silent, 'bad', 'Not answering']]), silent ? 'bad' : answering ? 'ok' : 'idle', note, note);
      }
      const strips = [...recorders].sort(byNameOf).map((r) => { const el = recorderStrip(r); el.dataset.act = `go:status/recorder:${r.id}`; return el; });
      return h('div', { class: 'ov' },
        band(recorderFigure(recorders), storageFigure(recorders), foFigure, mobileFigure),
        card('Recording servers', ['go:recorders', 'All servers'], strips.length ? h('div', { class: 'rs-strips ov-strips' }, strips) : calm('Milestone lists no recording servers.')),
        otherServersCard());
    },
    start: (paint) => followStatus(main, (next) => { s = next; paint(); }),
  });
}

// ---------- Rules and events

const STARTS = [['Event', 'On an event', 'pulse'], ['TimeInterval', 'In a time interval', 'clock'], ['RecurringTime', 'Recurring', 'repeat']];

export function rulesArea(main, { chrome }) {
  const shown = KINDS.map((k) => k.key);
  const has = (kind) => shown.includes(kind);
  const count = (kind) => itemsOf(kind)?.length;
  return areaPage(main, chrome, {
    title: 'Rules and events', icon: 'bolt',
    draw: () => {
      const rules = itemsOf('rules');
      const defs = itemsOf('alarmdefs');
      const profiles = itemsOf('timeprofiles');
      const evKinds = [...EVENT_KINDS].filter(has);
      if (!rules && !errorOf('rules') && !defs && !profiles) return null;
      const unreadable = unreadableOf('rules') || [];
      const why = whyOf('rules');
      const events = eventsOf('rules');
      const named = (rules || []).map((x) => [x, namingTrouble(x, why, events)]).filter(([, w]) => w.length);
      const on = (rules || []).filter((x) => x.enabled !== false).length;
      const rulesFig = rules
        ? figure('go:rx:rules', 'bolt', 'Rules', n(on), `of ${n(rules.length)} on`, shareBar([[on, 'ok', 'On'], [rules.length - on, 'off', 'Off']]),
          unreadable.length ? 'bad' : named.length ? 'warn' : rules.length ? 'ok' : 'idle',
          [unreadable.length ? `${n(unreadable.length)} Milestone cannot read` : null, named.length ? `${n(named.length)} name what Milestone cannot` : null, `${n(rules.length - on)} off`].filter(Boolean).join(' · '))
        : figure('go:rx:rules', 'bolt', 'Rules', '–', '', shareBar([]), errorOf('rules') ? 'bad' : 'idle', errorOf('rules') || 'Reading', errorOf('rules'));
      const defOn = (defs || []).filter((x) => x.enabled !== false).length;
      const defsFig = defs ? figure('go:rx:alarmdefs', 'siren', 'Alarm definitions', n(defOn), `of ${n(defs.length)} enabled`, shareBar([[defOn, 'ok', 'Enabled'], [defs.length - defOn, 'off', 'Disabled']]),
        defs.length ? 'ok' : 'idle', defs.length - defOn ? `${n(defs.length - defOn)} disabled` : defs.length ? 'All enabled' : 'None yet') : null;
      const byKind = evKinds.map((k) => [kindOf(k), itemsOf(k)]).filter(([, l]) => l);
      const evTotal = byKind.reduce((sum, [, l]) => sum + l.length, 0);
      const evFig = byKind.length ? figure(`go:rx:${byKind[0][0].key}`, 'pulse', 'Events', n(evTotal), 'defined', shareBar(byKind.map(([k, l]) => [l.length, 'fill', k.title])), 'idle',
        byKind.map(([k, l]) => `${n(l.length)} ${k.title.toLowerCase()}`).join(' · ')) : null;
      const used = (profiles || []).map((x) => [x, usersOf(x)]);
      const known = used.filter(([, u]) => u.rules !== null && u.defs !== null);
      const inUse = known.filter(([, u]) => u.rules.length + u.defs.length > 0);
      const idle = known.filter(([, u]) => u.rules.length + u.defs.length === 0);
      const tpFig = profiles ? figure('go:rx:timeprofiles', 'calendar', 'Time profiles', known.length === used.length ? n(inUse.length) : n(profiles.length), known.length === used.length ? `in use of ${n(profiles.length)}` : 'defined',
        shareBar([[inUse.length, 'ok', 'In use'], [idle.length, 'off', 'Not used']]), 'idle',
        known.length !== used.length ? 'Not known who uses them' : idle.length === 1 ? `“${idle[0][0].name}” is used by nothing` : idle.length ? `${n(idle.length)} used by nothing` : profiles.length ? 'All in use' : 'None yet') : null;
      const trouble = [...unreadable.map((x) => line(`go:rx:rules/${x.id}`, mark('warn', 'bad'), two(x.name || 'A rule without a name', 'Milestone cannot read it'))),
        ...named.filter(([x]) => !unreadable.some((u) => u.id === x.id)).map(([x, w]) => line(`go:rx:rules/${x.id}`, mark('warn', 'warn'), two(nameWords(x), w[0])))];
      return h('div', { class: 'ov' },
        band(rulesFig, defsFig, evFig, tpFig),
        cols([
          trouble.length ? card('Rules Milestone cannot read or name', ['go:rx:rules', 'All rules'], rows(trouble)) : null,
          rules ? card('Rules by start', ['go:rx:rules', 'All rules'], rows(STARTS.map(([t, word, ic]) => line('go:rx:rules', mark(ic, 'idle'), word, n(rules.filter((x) => x.startRuleType === t).length))))) : null,
        ], [
          profiles ? card('Time profiles', ['go:rx:timeprofiles', 'All time profiles'], profiles.length ? rows(used.map(([x, u]) => line(`go:rx:timeprofiles/${x.id}`, null,
            two(x.name, x.timeProfileType === 'Sunclock' ? 'Day length' : 'Calendar'),
            u.rules === null || u.defs === null ? null : u.rules.length + u.defs.length ? [u.rules.length ? plural(u.rules.length, 'rule') : null, u.defs.length ? plural(u.defs.length, 'alarm definition') : null].filter(Boolean).join(', ') : 'Not used', 'ov-plain'))) : calm('No time profiles yet.')) : null,
        ]));
    },
    start: (paint) => {
      for (const k of ['rules', 'alarmdefs', 'timeprofiles', ...EVENT_KINDS]) if (has(k)) needKind(k);
      return whenRulesChange(paint);
    },
  });
}

// ---------- Visuals (administrators only)

/** The cells of the views of XProtect that name a dashboard: by dashboard id, each with the views it is in ("group / view"). */
function cellsOf(groups) {
  const out = new Map();
  const walk = (list, path) => {
    for (const g of list || []) {
      const at = [...path, g.name];
      for (const v of g.views || []) for (const c of v.cells || []) {
        const id = c.dashboard ? String(c.dashboard).toLowerCase() : c.dashboardGone ? '' : null;
        if (id === null) continue;
        if (!out.has(id)) out.set(id, { cells: 0, views: new Set() });
        out.get(id).cells += 1;
        out.get(id).views.add([...at, v.name].join(' / '));
      }
      walk(g.groups, at);
    }
  };
  walk(groups, []);
  return out;
}

export function visualsArea(main, { chrome }) {
  let cells = null; // what the views name, once read
  let viewsError = '';
  return areaPage(main, chrome, {
    title: 'Visuals', icon: 'eye', actions: [h('button', { class: 'pill', type: 'button', onclick: newAlarmView }, 'New alarm view'), h('button', { class: 'pill', type: 'button', onclick: newForum }, 'New forum'), h('button', { class: 'pill primary', type: 'button', onclick: newDashboard }, 'New dashboard')],
    draw: () => {
      const list = dashboardList();
      if (!list) return dashboardsError() ? h('div', { class: 'ov' }, h('ak-banner', { kind: 'bad' }, dashboardsError())) : null;
      const widgets = list.reduce((sum, d) => sum + d.widgets.length, 0);
      const largest = [...list].sort((a, b) => b.widgets.length - a.widgets.length)[0];
      const shared = list.filter((d) => d.roles.length).length;
      const ids = new Set(list.map((d) => String(d.id).toLowerCase()));
      const named = cells ? [...cells].filter(([id]) => ids.has(id)) : [];
      const gone = cells ? [...cells].filter(([id]) => !ids.has(id)) : [];
      const goneCells = gone.reduce((sum, [, x]) => sum + x.cells, 0);
      const allCells = cells ? [...cells.values()].reduce((sum, x) => sum + x.cells, 0) : 0;
      const viewsFig = cells
        ? figure('go:dashboards', 'eye', 'In views', n(named.length), `of ${n(list.length)} in ${plural(allCells, 'cell')}`, shareBar([[named.length, 'ok', 'In a view'], [list.length - named.length, '', 'In no view']]),
          goneCells ? 'warn' : 'idle', goneCells ? `${goneCells === 1 ? 'One cell names' : `${n(goneCells)} cells name`} a dashboard that is gone` : named.length ? 'Every cell names a dashboard that is there' : 'No view names a dashboard')
        : figure('go:dashboards', 'eye', 'In views', '–', '', shareBar([]), viewsError ? 'bad' : 'idle', viewsError || 'Reading the views', viewsError);
      const byId = new Map(named);
      const walls = alarmViewList();
      const overlays = overlayList();
      const forums = forumList();
      return h('div', { class: 'ov' },
        band(figure('go:dashboards', 'widgets', 'Dashboards', n(list.length), 'of 200', shareBar([[list.length, 'fill', 'Dashboards'], [200 - list.length, '', 'Free']]), 'idle',
          list.length ? `${plural(widgets, 'widget')} · largest ${largest.name}, ${largest.widgets.length}` : 'None yet'),
        figure('go:dashboards', 'shield', 'Shared', n(shared), `of ${n(list.length)} with roles`, shareBar([[shared, 'ok', 'With roles'], [list.length - shared, 'off', 'Administrators only']]), 'idle',
          list.length - shared ? `${n(list.length - shared)} for administrators only` : list.length ? 'All shared with roles' : 'None yet'),
        viewsFig),
        card('Dashboards', ['go:dashboards', 'All dashboards'], list.length ? h('div', { class: 'lc-cards ov-cards' }, list.map((d) => {
          const inViews = byId.get(String(d.id).toLowerCase());
          return h('button', { class: 'lc-card', type: 'button', dataset: { act: `go:dash:${d.id}` } },
            h('span', { class: 'lc-head' }, mark('widgets', 'idle'), h('span', { class: 'grow' }, h('span', { class: 'title' }, d.name), h('span', { class: 'sub' }, [plural(d.widgets.length, 'widget'), cells ? (inViews ? plural(inViews.views.size, 'view') : 'In no view') : null].filter(Boolean).join(' · ')))),
            d.roles.length ? tags(...d.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));
        })) : calm('No dashboards yet.')),
        walls ? card('Alarm views', ['go:alarmviews', 'All alarm views'], walls.length ? h('div', { class: 'lc-cards ov-cards' }, walls.map((v) => h('button', { class: 'lc-card', type: 'button', dataset: { act: `go:alarmview:${v.id}` } },
          h('span', { class: 'lc-head' }, mark('siren', 'idle'), h('span', { class: 'grow' }, h('span', { class: 'title' }, v.name), h('span', { class: 'sub' }, alarmViewWords(v)))),
          v.roles.length ? tags(...v.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off'))))) : calm('No alarm views yet.')) : null,
        overlays ? card('Overlays', ['go:overlays', 'All overlays'], overlays.length ? h('div', { class: 'lc-cards ov-cards' }, overlays.map((o) => h('button', { class: 'lc-card', type: 'button', dataset: { act: `go:overlay:${o.id}` } },
          h('span', { class: 'lc-head' }, mark('database', 'idle'), h('span', { class: 'grow' }, h('span', { class: 'title' }, o.name), h('span', { class: 'sub' }, overlayWords(o)))),
          o.roles.length ? tags(...o.roles.map((r) => tag('shield', roleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off'))))) : calm('No overlays yet.')) : null,
        forums ? card('Forums', ['go:forums', 'All forums'], forums.length ? h('div', { class: 'lc-cards ov-cards' }, forums.map((f) => h('button', { class: 'lc-card', type: 'button', dataset: { act: `go:forum:${f.id}` } },
          h('span', { class: 'lc-head' }, mark('forum', 'idle'), h('span', { class: 'grow' }, h('span', { class: 'title' }, f.name), h('span', { class: 'sub' }, f.group || 'No group'))),
          forumRoles(f)))) : calm('No forums yet.')) : null,
        cells && cells.size ? card('Cells of views that name a dashboard', null, rows(
          named.map(([id, x]) => line(`go:dash:${list.find((d) => String(d.id).toLowerCase() === id).id}`, mark('widgets', 'idle'), two(list.find((d) => String(d.id).toLowerCase() === id).name, [...x.views].join(' · ')), plural(x.cells, 'cell'), 'ov-plain')),
          gone.length ? line(null, mark('warn', 'warn'), two('A dashboard that is gone', gone.flatMap(([, x]) => [...x.views]).join(' · ')), plural(goneCells, 'cell'), 'ov-plain') : null)) : null);
    },
    start: (paint) => {
      loadDashboards(); // whoever opens the page sees them as they are now
      loadAlarmViews();
      loadOverlays();
      loadForums();
      get('viewing/xprotect').then((r) => { cells = cellsOf(r.groups); paint(); }, (e) => { viewsError = e.message; paint(); });
      const offs = [whenDashboardsChange(paint), whenAlarmViewsChange(paint), whenOverlaysChange(paint), whenForumsChange(paint)];
      return () => offs.forEach((off) => off());
    },
  });
}

/** The page of the folder Maps under Visuals: its figures, the maps as cards and the tile servers. */
export function mapsFolderPage(main, { chrome }) {
  return areaPage(main, chrome, {
    title: 'Maps', icon: 'map', actions: [h('button', { class: 'pill', type: 'button', onclick: newGeoMap }, 'New geographic map'), h('button', { class: 'pill primary', type: 'button', onclick: newFloorPlan }, 'New floor plan')],
    draw: () => {
      const maps = mapList();
      if (!maps) return mapsError() ? h('div', { class: 'ov' }, h('ak-banner', { kind: 'bad' }, mapsError())) : null;
      const servers = tileServers();
      const plans = maps.filter((m) => m.kind !== 'geo').length;
      const shared = maps.filter((m) => m.roles.length).length;
      const active = servers?.find((t) => t.active);
      const set = servers?.filter((t) => !t.local || t.fileSet); // Local without a file is no tile server yet
      const added = servers?.filter((t) => !t.local).length; // Local does not count towards the 20
      const NONE = 'No tile server set. Add one to draw a map.';
      return h('div', { class: 'ov' },
        band(figure('go:maplist', 'floorplan', 'Maps', n(maps.length), 'of 200', shareBar([[plans, 'fill', 'Floor plans'], [maps.length - plans, 'ok', 'Geographic maps'], [200 - maps.length, '', 'Free']]), 'idle', maps.length ? [plural(plans, 'floor plan'), maps.length - plans ? plural(maps.length - plans, 'geographic map') : ''].filter(Boolean).join(' · ') : 'None yet'),
          figure('go:maplist', 'shield', 'Shared', n(shared), `of ${n(maps.length)} with roles`, shareBar([[shared, 'ok', 'With roles'], [maps.length - shared, 'off', 'Administrators only']]), 'idle',
            maps.length - shared ? `${n(maps.length - shared)} for administrators only` : maps.length ? 'All shared with roles' : 'None yet'),
          figure('go:tiles', 'tiles', 'Tile servers', servers ? n(added) : '–', 'of 20', shareBar(servers ? [[added, 'fill', 'Entries'], [20 - added, '', 'Free']] : []), active ? 'ok' : !servers && tileServersError() ? 'bad' : 'idle', servers ? (active ? `Active: ${active.name}` : set.length ? 'None is active' : NONE) : tileServersError() || 'Reading')),
        card('Maps', ['go:maplist', 'All maps'], maps.length ? h('div', { class: 'lc-cards ov-cards' }, maps.map((m) => h('button', { class: 'lc-card', type: 'button', dataset: { act: `go:map:${m.id}` } },
          h('span', { class: 'lc-head' }, mark(m.kind === 'geo' ? 'map' : 'floorplan', 'idle'), h('span', { class: 'grow' }, h('span', { class: 'title' }, m.name), h('span', { class: 'sub' }, kindWord(m)))),
          m.roles.length ? tags(...m.roles.map((r) => tag('shield', mapRoleName(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off'))))) : calm('No maps yet.')),
        card('Tile servers', ['go:tiles', 'Tile Servers'], set?.length ? rows(set.map((t) => line('go:tiles', mark('tiles', t.active ? 'ok' : 'idle'), two(t.name, [t.local ? 'Map file' : t.kind === 'vector' ? 'Vector style' : 'Raster address', t.keySet ? 'key set' : ''].filter(Boolean).join(' · ')), t.active ? 'Active' : '', 'ov-plain'))) : calm(servers ? NONE : tileServersError() || 'Reading')));
    },
    start: (paint) => {
      loadMaps(); // whoever opens the page sees them as they are now
      loadTileServers();
      const offs = [whenMapsChange(paint), whenTileServersChange(paint)];
      return () => offs.forEach((off) => off());
    },
  });
}

// ---------- Devices

const OTHER = devadmin.DEVICE_KINDS.filter((k) => k.kind !== 'cameras');

export function devicesArea(main, { chrome }) {
  let s = lastStatus();
  const others = new Map(); // kind -> its devices, once read
  return areaPage(main, chrome, {
    title: 'Devices', icon: 'shapes',
    draw: () => {
      if (!s?.ready) return null;
      const c = s.counts || {};
      const recorders = [...(s.recorders || [])].sort(byNameOf);
      const hwOf = recorders.map((r) => [r, hardwareIn(r.id)]);
      const hw = hwOf.flatMap(([, l]) => l);
      const hwOn = hw.filter((x) => x.enabled !== false).length;
      const cut = hwOf.filter(([r, l]) => r.enabled && !r.ok && l.length);
      const hwNote = cut.length ? cut.map(([r, l]) => `${n(l.length)} on ${r.name}, not connected`).join(' · ') : hw.length - hwOn ? `${n(hw.length - hwOn)} disabled` : hw.length ? 'All enabled' : 'None yet';
      const read = OTHER.filter((k) => others.has(k.kind));
      const all = read.flatMap((k) => others.get(k.kind));
      const allOn = all.filter((x) => x.enabled !== false).length;
      const groups = devadmin.DEVICE_KINDS.map((k) => [k, devadmin.deviceGroups(k.kind)]).filter(([, g]) => g);
      const flat = [];
      const walk = (k, list) => { for (const g of list) { flat.push([k, g]); walk(k, g.groups); } };
      for (const [k, g] of groups) walk(k, g);
      const big = flat.filter(([, g]) => devadmin.inAll(g) >= devadmin.GROUP_LIMIT);
      const kinds = groups.filter(([, g]) => g.length).length;
      return h('div', { class: 'ov' },
        band(cameraFigure(c),
          figure('go:dev:cameras', 'chip', 'Hardware', n(hwOn), `of ${n(hw.length)} enabled`, shareBar([[hwOn, 'ok', 'Enabled'], [hw.length - hwOn, 'off', 'Disabled']]), cut.length ? 'bad' : hw.length ? 'ok' : 'idle', hwNote, hwNote),
          read.length ? figure('go:dev:all', 'mic', 'Other devices', n(allOn), `of ${n(all.length)} enabled`, shareBar([[allOn, 'ok', 'Enabled'], [all.length - allOn, 'off', 'Disabled']]), all.length ? 'ok' : 'idle',
            read.map((k) => `${n(others.get(k.kind).length)} ${k.title.toLowerCase()}`).join(' · ')) : null,
          groups.length ? figure('go:dev:all', 'folder', 'Device groups', n(flat.length), `in ${plural(kinds, 'kind')}`, shareBar([[flat.length - big.length, 'fill', 'Groups'], [big.length, 'warn', `Over ${devadmin.GROUP_LIMIT} devices`]]),
            big.length ? 'warn' : 'idle', big.length ? big.map(([, g]) => `“${g.name}” has ${n(devadmin.inAll(g))} devices`).join(' · ') : flat.length ? `None over ${n(devadmin.GROUP_LIMIT)} devices` : 'None yet') : null),
        cols([
          camerasCard(c),
        ], [
          card('Hardware by recording server', ['go:dev:cameras', 'All cameras'], hwOf.length ? rows(hwOf.map(([r, l]) => line(`go:status/recorder:${r.id}`,
            mark(!r.enabled ? 'pause' : r.ok ? 'check' : 'warn', !r.enabled ? 'off' : r.ok ? 'ok' : 'bad'), two(r.name, !r.enabled ? 'Disabled' : r.ok ? '' : 'Not connected'), n(l.length), 'ov-plain'))) : calm('Milestone lists no recording servers.')),
          read.length ? card('Other devices', ['go:dev:all', 'All devices'], rows(read.map((k) => { const l = others.get(k.kind); const on = l.filter((x) => x.enabled !== false).length; return line(`go:dev:${k.kind}`, mark(k.icon, 'idle'), k.title, on === l.length ? n(l.length) : `${n(on)} of ${n(l.length)}`); }))) : null,
        ]));
    },
    start: (paint) => {
      for (const k of devadmin.DEVICE_KINDS) devadmin.needGroups(k.kind);
      // The other kinds are counted from their lists, read once when the page opens; a kind Milestone does not let the user read is left out.
      for (const k of OTHER) get(`devices/${k.kind}`).then((r) => { others.set(k.kind, r.devices || []); paint(); }, () => {});
      const offGroups = devadmin.whenGroupsChange(paint);
      const offStatus = followStatus(main, (next) => { s = next; paint(); });
      return () => { offGroups(); offStatus(); };
    },
  });
}

// ---------- Security

export function securityArea(main, { chrome }) {
  let idp; // the external identity provider: undefined while read, null when there is none or it cannot be read
  return areaPage(main, chrome, {
    title: 'Security', icon: 'lock',
    draw: () => {
      const d = S.data;
      const basic = d.users.filter((u) => u.kind !== 'Windows');
      const blocked = basic.filter((u) => isDisabled(u.sid)).length;
      const people = overviewFigures();
      const warned = S.admin ? d.users.filter((u) => warningsOf(u.sid).length) : [];
      const counted = d.roles.map((r) => [r, membersOf(r.id).length]).sort((a, b) => b[1] - a[1] || byNameOf(a[0], b[0]));
      const members = counted.reduce((sum, [, k]) => sum + k, 0);
      const admins = d.roles.filter(isAdminRole).length;
      const schedules = S.admin ? [...(d.work?.schedules || [])].sort(byNameOf) : [];
      const asking = S.admin ? d.groups.filter((g) => g.askReason).length : 0;
      return h('div', { class: 'ov' },
        band(figure('go:users:basic', 'group', 'Users', n(d.users.length - blocked), `of ${n(d.users.length)} can sign in`, shareBar([[d.users.length - blocked, 'ok', 'Can sign in'], [blocked, 'off', 'Deactivated']]), 'idle',
          `${n(basic.length)} basic · ${n(d.users.length - basic.length)} Windows`),
        S.admin ? figure('go:works', 'calendar', 'Deactivated by a schedule', n(people.deactivated), 'now', shareBar([[people.deactivated, 'off', 'Deactivated'], [Math.max(0, d.users.length - people.deactivated), '', 'Others']]), 'idle',
          people.next ? `Next change ${people.next}` : people.schedules ? 'No change ahead' : 'No work schedules yet') : null,
        figure('go:roles', 'shield', 'Roles', n(d.roles.length), `with ${plural(members, 'member')}`, shareBar([[admins, 'warn', 'Administrator roles'], [d.roles.length - admins, 'fill', 'Other roles']]), 'idle',
          plural(admins, 'administrator role')),
        S.admin ? figure('go:users:warnings', 'warn', 'Warnings', n(warned.length), warned.length === 1 ? 'user' : 'users', shareBar([[warned.length, 'warn', 'With a warning'], [d.users.length - warned.length, '', 'Without']]),
          warned.length ? 'warn' : 'ok', warned.length ? `${warned.slice(0, 3).map((u) => u.displayName).join(', ')}${warned.length > 3 ? ` and ${n(warned.length - 3)} more` : ''}: in several roles` : 'No warnings') : null),
        cols([
          S.admin ? card('Work schedules', ['go:works', 'All schedules'], schedules.length ? rows(schedules.map((w) => line(`go:work:${w.id}`,
            mark(!w.enabled ? 'pause' : w.onDuty.length ? 'check' : 'clock', !w.enabled ? 'off' : w.onDuty.length ? 'ok' : 'idle'),
            two(w.name, `${clock(w.start)} → ${w.end <= w.start ? 'next day ' : ''}${clock(w.end)}${w.nextChange ? ` · next change ${short(wall(w.nextChange))}` : ''}`),
            !w.enabled ? 'Off' : w.onDuty.length ? `${n(w.onDuty.length)} on shift` : 'Nobody on shift', 'ov-plain'))) : calm('No work schedules yet.')) : null,
          warned.length ? card('Warnings', ['go:users:warnings', 'All warnings'], rows(warned.slice(0, 8).map((u) => line(`go:users:warnings/user:${u.sid}`, mark('warn', 'warn'),
            h('span', { class: 'ov-two' }, h('strong', {}, u.displayName), tags(...rolesOf(u.sid).map((r) => tag('shield', r)))))),
          warned.length > 8 ? line('go:users:warnings', null, `${n(warned.length - 8)} more users`, null, 'quiet') : null)) : null,
        ], [
          card('Roles', ['go:roles', 'All roles'], counted.length ? rows(counted.slice(0, 6).map(([r, k]) => line(`go:role:${r.id}`, mark('shield', isAdminRole(r) ? 'warn' : 'idle'), r.name, n(k))),
            counted.length > 6 ? line('go:roles', null, `${plural(counted.length - 6, 'more role')}`, n(counted.slice(6).reduce((sum, [, k]) => sum + k, 0)), 'quiet') : null) : calm('Milestone lists no roles.')),
          S.admin ? card('Signing in', null, rows(
            line('go:idp', mark('login', idp?.failed ? 'warn' : idp ? (idp.enabled ? 'ok' : 'off') : 'idle'), two('External identity provider', idp === undefined ? 'Reading' : idp?.failed ? idp.failed : idp ? `${idp.name} · ${idp.enabled ? 'enabled' : 'disabled'}` : 'None')),
            line('go:groups', null, 'User groups that ask for a reason', n(asking)))) : null,
        ]));
    },
    start: (paint) => {
      if (S.admin) get('loginproviders').then((r) => { idp = r.items?.[0] || null; paint(); }, (e) => { idp = { failed: e.message }; paint(); }); // a failed reading is not "None"
      return () => {};
    },
  });
}

// ---------- System (administrators only)

export function systemArea(main, { chrome }) {
  const got = {}; // what each route answered, or { failed: sentence }
  const read = (key, path) => get(path).then((r) => { got[key] = r; }, (e) => { got[key] = { failed: e.message }; });
  let pending = 0;
  let paint = () => {};
  return areaPage(main, chrome, {
    title: 'System', icon: 'cog',
    draw: () => {
      if (pending) return null;
      const lic = got.licenses;
      const p = lic?.product;
      const base = (lic?.products || []).find((x) => x.slc === p?.slc) || lic?.products?.[0];
      const left = base ? days(base.expiration) : null;
      const cert = got.cert?.certificate;
      const certLeft = cert ? days(cert.notAfter) : null;
      const st = got.stats;
      const usedMb = st && !st.failed ? Math.round((st.bytes || 0) / 1048576) : null;
      const log = got.log;
      const rep = got.reports;
      return h('div', { class: 'ov' },
        band(
          p ? figure('go:licenses', 'tag', 'Licence', left === null ? '–' : n(left), left === null ? '' : 'days left', left === null ? shareBar([]) : shareBar([[Math.max(0, 365 - left), 'fill', 'Gone'], [Math.max(0, left), '', 'Left']]),
            left !== null && left < 30 ? 'warn' : 'ok', [p.careLevel ? `Care ${p.careLevel}` : null, left === null ? base?.expiration || null : `until ${when(base.expiration, 'date')}`, p.activationAutomatic ? 'activated automatically' : null].filter(Boolean).join(' · '))
            : figure('go:licenses', 'tag', 'Licence', '–', '', shareBar([]), lic?.failed ? 'bad' : 'idle', lic?.failed || 'No figures'),
          cert ? figure('go:connection', 'lock', 'Certificate', n(certLeft), certLeft === 1 ? 'day left' : 'days left', shareBar([[Math.max(0, certLeft), 'fill', 'Left']]), certLeft < 30 ? 'warn' : 'ok',
            got.cert.selfMade ? 'Self-signed · renewed by itself' : `Ends ${when(cert.notAfter, 'date')}`)
            : figure('go:connection', 'lock', 'Certificate', '–', '', shareBar([]), got.cert?.error || got.cert?.failed ? 'bad' : 'idle', got.cert?.error || got.cert?.failed || got.cert?.note || 'No certificate'),
          usedMb !== null ? figure('go:connection', 'chart', 'Statistics', n(usedMb), `MB of ${n(st.maxMb)}`, shareBar([[usedMb, 'fill', 'Used'], [Math.max(0, st.maxMb - usedMb), '', 'Free']]), st.keep ? 'ok' : 'off',
            st.keep ? (st.since ? `Kept since ${when(st.since, 'date')}` : 'Nothing kept yet') : 'Not kept') : null,
          log && !log.failed ? figure('go:log', 'info', 'Log', n(log.keepDays), 'days kept', shareBar([]), 'idle', `Level ${log.level[0].toUpperCase()}${log.level.slice(1)} · up to ${n(log.totalMb)} MB`) : null),
        h('div', { class: 'ov-cols' },
          card('Licence and system', ['go:licenses', 'Licence and system'], rows(
            p ? line(null, null, 'Product', p.name, 'ov-plain') : null,
            got.site?.site ? [line(null, null, 'Site', got.site.site.name, 'ov-plain'), line(null, null, 'Management server', got.site.site.computer, 'ov-plain'), line(null, null, 'Time zone', got.site.site.timeZone, 'ov-plain')] : null,
            deviceLicenceLine(paint))),
          rep && !rep.failed ? card('Reports', ['go:reports', 'Reports'], rows(
            line('go:reports', mark(rep.settings.enabled ? 'check' : 'pause', rep.settings.enabled ? 'ok' : 'off'), two('Daily report', rep.settings.enabled ? `Every day at ${clock(rep.settings.time)}` : 'Off'), rep.next ? short(wall(rep.next)) : null, 'ov-plain'),
            line('go:reports', mark(rep.folderError ? 'warn' : 'check', rep.folderError ? 'bad' : 'ok'), two('Folder', rep.folder), rep.folderError ? 'Cannot be written' : 'Writable', 'ov-plain'),
            line('go:reports', null, 'Kept', plural(rep.settings.keepDays, 'day'), 'ov-plain'))) : null));
    },
    start: (painter) => {
      paint = painter;
      const asks = [['licenses', 'licenses'], ['site', 'site'], ['cert', 'settings/certificate'], ['stats', 'statistics/settings'], ['log', 'log/settings'], ['reports', 'reports']];
      pending = asks.length;
      for (const [key, path] of asks) read(key, path).then(() => { pending -= 1; paint(); });
      return () => {};
    },
  });
}

/** Device licences in use, as the Overview figure has them (read once a minute at most). */
function deviceLicenceLine(then) {
  const f = deviceLicences(then);
  if (!f?.known) return null;
  return line('go:licenses', mark(f.state === 'ok' ? 'check' : 'warn', f.state), 'Device licences', f.total === null ? `${n(f.used)} in use` : `${n(f.used)} of ${n(f.total)}`);
}

/** The page of an area key, or nothing: Visuals and System are for administrators only. */
export function areaOf(key) {
  // A Map, not an object: a key from the address or the browser's storage never reaches a property of Object ("constructor").
  if (key === 'viewitems' || key === 'system') return S.admin ? new Map([['viewitems', visualsArea], ['system', systemArea]]).get(key) : null;
  return new Map([['servers', serversArea], ['rx', rulesArea], ['devices', devicesArea], ['security', securityArea]]).get(key) || null;
}
