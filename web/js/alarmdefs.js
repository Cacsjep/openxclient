// Alarm definitions: the page of one in three sections (Trigger, When, Handling), the same three as the steps of New, copy and delete.
// Every field is Milestone's own (fields.js builds it from the definitions); which event types a group has and what may be a source
// the service asks of Milestone as the choice is made.
import { h, fill, toast, plural, icon, byName, matches, moreLine } from './util.js';
import { get, post, put, del } from './api.js';
import { S, can } from './state.js';
import { go } from './nav.js';
import { confirmDialog, formDialog, said, tag, tags } from './ui.js';
import { pickDialog, pickEvent } from './picker.js';
import { control, learn, learnWhy, tipOf, wizard, filler, choiceWords, names, nameOf } from './fields.js';
import { hooks, loadKind, isOpen, itemsOf, pageEdits, offMark, rowMenu } from './rules.js';
import { masterList } from './rxlists.js';

const KIND = 'alarmdefs';
const ZERO = '00000000-0000-0000-0000-000000000000';

const WORDS = {
  name: 'Name', description: 'Description', enabled: 'Enabled', eventTypeGroup: 'Event group', eventType: 'Event', sourceList: 'Sources', enableRule: 'Active',
  timeProfile: 'Time profile', enableEventList: 'Start events', disableEventList: 'Stop events', managementTimeoutTime: 'Time limit', managementTimeoutEventList: 'Events after the time limit',
  triggerEventlist: 'Events when it is raised', relatedCameraList: 'Related cameras', mapType: 'Map', relatedMap: 'Related map', owner: 'Initial owner', priority: 'Priority',
  category: 'Category', assignableToAdmins: 'Assignable to administrators', requireReasonOnClose: 'Reason needed to close', requireCommentOnClose: 'Comment needed to close',
};

/** "00:05:00" as words. */
function limitWords(t) {
  const [hh, mm, ss] = String(t).split(':').map(Number);
  if ([hh, mm, ss].some((n) => !Number.isFinite(n))) return String(t);
  const parts = [hh ? plural(hh, 'hour') : '', mm ? plural(mm, 'minute') : '', ss ? plural(ss, 'second') : ''].filter(Boolean);
  return parts.join(' ') || '0 seconds';
}

/** The name of a user as Milestone writes an owner: "anna ([basic]\anna)" is anna. */
const ownerWords = (v) => (typeof v === 'object' && v ? v.name : String(v || '').replace(/\s*\(\[basic\]\\[^)]*\)$/, '').replace(/\s*\([^)]*\\[^)]*\)$/, '')) || 'Nobody';

/** A dialog to choose the initial owner among the users Milestone has (basic and Windows), or nobody. */
async function pickOwner(now) {
  const value = (u) => (u.kind === 'Windows' ? { kind: 'windows', name: u.displayName, account: u.account } : { kind: 'basic', name: u.account || u.displayName });
  const items = (S.data?.users || []).map((u) => ({ id: u.sid, name: u.kind === 'Windows' ? u.displayName : u.account || u.displayName, sub: u.kind === 'Windows' ? u.account : 'Basic user',
    search: `${u.displayName} ${u.account}`, icon: u.kind === 'Windows' ? 'windows' : 'user', value: value(u) }));
  const nobody = { id: '', name: 'Nobody', value: '' };
  const was = now ? items.find((x) => x.name === ownerWords(now)) : nobody;
  const r = await pickDialog({ title: 'Initial owner', items, top: () => [nobody], many: false, picked: new Set(was ? [was.id] : []), placeholder: 'Search users…', empty: 'Nobody matches.', label: 'Users' });
  return r ? { value: r[0] ? r[0].value ?? now : now } : null;
}

/** The events of each group, read once while a wizard or a page lives (its definitions). */
const eventCache = new WeakMap();
/** The event in one tree of its groups: what is chosen in words, and a button that opens the tree. Sets the group and the event. */
function eventControl(v, defs, ch, set, editable) {
  const groups = (defs.eventTypeGroup?.options || []).filter((o) => o.value !== ZERO).map((o) => ({ value: String(o.value), label: choiceWords(o) }));
  const group = groups.find((g) => g.value === String(v.eventTypeGroup || ''));
  const ev = (ch.eventTypes || []).find((o) => String(o.value) === String(v.eventType || ''));
  // An event its group does not offer is named as the service named it ("Unknown event", with why in the tip), never by its id.
  const said = h('span', { class: 'grow link-said', title: v.eventType && !ev ? tipOf(v.eventType) || null : null },
    ev ? choiceWords(ev) : v.eventType ? names.get(String(v.eventType).toLowerCase()) || 'Unknown event' : 'None', group && ev ? h('span', { class: 'pk-in' }, ` · ${group.label}`) : null);
  if (!eventCache.has(defs)) eventCache.set(defs, new Map());
  const choose = async () => {
    const r = await pickEvent({ title: 'Event', groups, cache: eventCache.get(defs), now: { group: v.eventTypeGroup, type: v.eventType },
      eventsOf: async (g) => ((await get(`alarmdefs/choices?group=${encodeURIComponent(g)}`)).eventTypes || []).map((o) => ({ value: String(o.value), label: choiceWords(o) })) });
    if (!r || (r.group === String(v.eventTypeGroup) && r.type === String(v.eventType))) return;
    if (r.group !== String(v.eventTypeGroup)) await set('eventTypeGroup', r.group, true, false);
    await set('eventType', r.type, true, true);
  };
  return h('span', { class: 'link-ctl' }, said, editable ? h('button', { class: 'pill tiny', type: 'button', 'aria-label': 'Choose the event', onclick: choose }, 'Choose…') : null);
}

/**
 * The fields of the three parts for the values `v` (changed through `set(key, value, ok)`), by Milestone's definitions `defs` and
 * the choices of the trigger `ch` ({eventTypes, sourceTypes, allowAll}). `editable` false shows them as words.
 */
function parts(v, defs, ch, set, editable, timeLimits) {
  const row = (key, node) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, WORDS[key] || key), h('span', { class: 'grow cam-ctl' }, node));
  const SWITCH = { canSet: true, valueType: 'bool' }; // not in the template of a new one (2026 R2)
  const field = (key, def = defs[key] || (['assignableToAdmins', 'requireReasonOnClose', 'requireCommentOnClose'].includes(key) ? SWITCH : undefined), o = {}) => row(key, control(key, editable ? def : { ...def, canSet: false }, v[key], (x, ok) => set(key, x, ok), { label: WORDS[key], ...o }));
  const enumOf = (options) => ({ canSet: true, valueType: 'enum', options });
  const trigger = [
    field('name', { canSet: true, valueType: 'string' }),
    field('description', { canSet: true, valueType: 'string' }),
    row('eventType', eventControl(v, defs, ch, set, editable)),
    v.eventType && (ch.sourceTypes || []).length ? field('sourceList', { canSet: true, valueType: 'pathList', type: ch.sourceTypes, allowAllItems: ch.allowAll })
      // Sources stored without an event Milestone offers (a plug-in's definition) are shown as they are.
      : (v.sourceList || []).length ? field('sourceList', { canSet: false, valueType: 'pathList' }) : null,
  ];
  const rule = String(v.enableRule ?? '0');
  const when = [
    field('enableRule'),
    rule === '1' ? field('timeProfile') : null,
    rule === '2' ? [field('enableEventList'), field('disableEventList')] : null,
  ];
  const limits = [...timeLimits];
  if (v.managementTimeoutTime && !limits.includes(v.managementTimeoutTime)) limits.unshift(v.managementTimeoutTime);
  const timeouts = (v.managementTimeoutEventList || []).length > 0;
  const ownerButton = h('button', { class: 'pill tiny', type: 'button', onclick: async () => { const r = await pickOwner(v.owner); if (r) set('owner', r.value, true, true); } }, 'Choose…');
  const handling = [
    field('priority'),
    defs.category?.options?.length > 1 ? field('category') : null,
    field('managementTimeoutEventList'),
    timeouts ? field('managementTimeoutTime', enumOf(limits.map((t) => ({ value: t, displayName: limitWords(t) })))) : null,
    field('triggerEventlist'),
    field('relatedCameraList'),
    field('mapType'),
    String(v.mapType) === '1' ? field('relatedMap') : null,
    row('owner', h('span', { class: 'link-ctl' }, h('span', { class: 'grow link-said' }, ownerWords(v.owner)), editable ? ownerButton : null)),
    field('assignableToAdmins'),
    field('requireReasonOnClose'),
    v.requireReasonOnClose ? field('requireCommentOnClose') : null,
  ];
  return { trigger, when, handling };
}

/** Keys whose change changes which fields are shown, or what the trigger offers. */
const SHAPING = new Set(['eventTypeGroup', 'eventType', 'enableRule', 'managementTimeoutEventList', 'mapType', 'requireReasonOnClose', 'owner']);

async function choicesFor(v) {
  if (!v.eventTypeGroup || v.eventTypeGroup === ZERO) return { eventTypes: [], sourceTypes: [], allowAll: false };
  return get(`alarmdefs/choices?group=${encodeURIComponent(v.eventTypeGroup)}${v.eventType ? `&type=${encodeURIComponent(v.eventType)}` : ''}`);
}

/** What follows from a change: another group has other events, another event other sources; no comment without a reason. */
function follow(v, key) {
  if (key === 'eventTypeGroup') { v.eventType = ''; v.sourceList = []; }
  if (key === 'eventType') v.sourceList = [];
  if (key === 'requireReasonOnClose' && !v.requireReasonOnClose) v.requireCommentOnClose = false;
}

// ---------- new: the three parts as steps

async function createDef() {
  let tpl;
  try { tpl = await get('alarmdefs/template'); } catch (e) { toast(e.message, { kind: 'bad' }); return; }
  const defs = tpl.definitions || {};
  const v = { ...tpl.params, eventTypeGroup: '', eventType: '', requireReasonOnClose: true, requireCommentOnClose: false, enabled: true }; // as Milestone makes one
  let ch = { eventTypes: [], sourceTypes: [], allowAll: false };
  const bad = new Set();
  let redraw = () => {};
  const set = async (key, x, ok, shape = SHAPING.has(key)) => {
    v[key] = x;
    if (ok) bad.delete(key); else bad.add(key);
    follow(v, key);
    if (key === 'eventTypeGroup' || key === 'eventType') { try { ch = await choicesFor(v); } catch (e) { toast(e.message, { kind: 'bad' }); } }
    if (shape) redraw();
  };
  const step = (pick, extra = () => null) => () => {
    const box = h('div', { class: 'group' });
    const put = filler(box);
    redraw = () => put(parts(v, defs, ch, set, true, tpl.timeLimits || [])[pick], extra());
    redraw();
    return box;
  };
  const on = () => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Switch it on'), h('span', { class: 'grow cam-ctl' }, control('enabled', { canSet: true, valueType: 'bool' }, v.enabled, (x) => { v.enabled = x; })));
  const made = await wizard({ title: 'New alarm definition', steps: [
    { title: 'Trigger', build: step('trigger'), leave: async () => {
      if (!String(v.name || '').trim()) throw new Error('A name is needed.');
      if (!v.eventType) throw new Error('Choose the event.');
      if (!(v.sourceList || []).length) throw new Error('Choose at least one source.');
    } },
    { title: 'When', build: step('when'), leave: async () => {
      if (String(v.enableRule) === '1' && !v.timeProfile) throw new Error('Choose the time profile.');
      if (String(v.enableRule) === '2' && !(v.enableEventList || []).length) throw new Error('Choose at least one start event.');
    } },
    { title: 'Handling', build: step('handling', on) },
  ], finish: { label: 'Create', run: async () => {
    if (bad.size) throw new Error(`${WORDS[[...bad][0]]} cannot be taken as it is.`);
    const values = { ...v };
    if (!values.timeProfile) values.timeProfile = '';
    const r = await post('alarmdefs', { values });
    await loadKind(KIND);
    return r;
  } } });
  if (made) { toast(`Created alarm definition “${made.name}”`); go(`rx:${KIND}/${made.id}`); }
}

// ---------- copy and delete

async function copyDef(x) {
  const field = h('ak-field', { label: 'Name of the copy', value: `${x.name} (copy)` });
  let made = null;
  const how = await formDialog({ title: `Copy “${x.name}”`, body: field, primary: { label: 'Copy', async run() {
    made = await post(`alarmdefs/${x.id}/copy`, { name: String(field.value || '').trim() });
    await loadKind(KIND);
  } } });
  if (how === 'saved' && made) { toast(`Copied alarm definition “${x.name}” as “${made.name}”`); go(`rx:${KIND}/${made.id}`); }
}

async function removeDef(x) {
  const ok = await confirmDialog('Alarms it raised stay; no new ones come from it.', {
    title: `Delete alarm definition “${x.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`alarmdefs/${x.id}`); await loadKind(KIND); },
  });
  if (!ok) return;
  toast(`Deleted alarm definition “${x.name}”`);
  if (isOpen(`${KIND}/${x.id}`)) go(`rx:${KIND}`);
}

// ---------- the page of one

function defPage(main, { chrome }, id) {
  let item = null;
  let defs = {};
  let ch = {};
  let limits = [];
  let choosing = 0; // the choices of the trigger asked last count, and none once the page was read again
  const body = h('div', {});
  const edits = pageEdits({ item: () => item, undo: () => reload(), word: (key) => WORDS[key] || key, async write(changes, saved) {
    await put(`alarmdefs/${id}`, { changes });
    saved();
    await reload();
    loadKind(KIND);
  } });
  const values = () => ({ ...item, ...edits.changes });
  const editable = () => can('alarmDefinitions');
  // The title of the page before stays not a moment longer: the name as the list read it, no actions until it is read.
  chrome({ title: itemsOf(KIND)?.find((x) => x.id === id)?.name || 'Alarm definition', icon: 'siren' });

  async function reload() {
    try {
      const r = await get(`alarmdefs/${id}`);
      if (!main.isConnected) return; // another page shows by now
      item = r.item; defs = r.definitions || {}; ch = r.choices || {}; limits = r.timeLimits || [];
      choosing += 1;
      learn(r.names);
      learnWhy(r.why);
      paint();
    } catch (e) {
      if (!main.isConnected) return;
      chrome({ title: item?.name || 'Alarm definition', icon: 'siren' });
      fill(body, h('ak-empty', { heading: e.message }));
    }
  }
  const set = async (key, x, ok, shape = SHAPING.has(key)) => {
    const v = values();
    v[key] = x;
    follow(v, key);
    for (const k of ['eventType', 'sourceList', 'requireCommentOnClose']) if (k !== key) edits.set(k, v[k]);
    edits.set(key, x, ok);
    if (key === 'eventTypeGroup' || key === 'eventType') {
      const mine = ++choosing;
      try { const now = await choicesFor(v); if (mine === choosing) ch = now; } catch (e) { toast(e.message, { kind: 'bad' }); }
    }
    if (shape && main.isConnected) paint();
  };
  function paint() {
    const ed = editable();
    chrome({ title: item.name, icon: 'siren', actions: ed ? [
      h('button', { class: 'pill', type: 'button', onclick: () => copyDef(item) }, 'Copy'),
      h('button', { class: 'pill', type: 'button', onclick: () => removeDef(item) }, 'Delete'),
    ] : [] });
    const v = values();
    const p = parts(v, defs, ch, set, ed, limits);
    fill(body,
      h('div', { class: 'cap' }, 'Trigger'), h('div', { class: 'group' }, h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, 'Enabled'), h('span', { class: 'grow cam-ctl' }, control('enabled', { canSet: ed, valueType: 'bool' }, v.enabled, (x) => set('enabled', x, true)))), p.trigger),
      h('div', { class: 'cap' }, 'When'), h('div', { class: 'group' }, p.when),
      h('div', { class: 'cap' }, 'Handling'), h('div', { class: 'group' }, p.handling),
      edits.bar);
    edits.mark();
  }
  fill(main, body);
  fill(body, h('ak-empty', { kind: 'loading', heading: 'Reading' }));
  reload();
  return { dirty: edits.dirty, save: edits.save, update: () => true };
}

// ---------- the list: the chosen definition on the left, its event first, the definitions by their event group on the right

const PRIORITY_LOOK = { high: ['up2', 't-bad'], medium: ['equal', 't-warn'], low: ['down1', 't-low'] };
/** The priority as an icon and its word (the colour never alone). */
const priorityOf = (word, words = true) => {
  const [i, tone] = PRIORITY_LOOK[String(word || '').toLowerCase()] || ['siren', ''];
  return word ? h('span', { class: `ad-pri ${tone}`, title: words ? null : `${word} priority` }, icon(i), words ? word : null) : null;
};
const named = (id) => (id && id !== ZERO ? names.get(String(id).toLowerCase()) || '' : '');
const linksOf = (list) => (Array.isArray(list) ? list : []).map((l) => nameOf(l)).filter(Boolean);

const openDef = (x) => go(`rx:${KIND}/${x.id}`);
/** What stands beside the list: what raises the alarm, then how it lives (active, raised, time limit, closed), then its cameras. */
function defDetail(x, r, error) {
  if (!r) {
    return [h('div', { class: 'ad-head' }, h('div', { class: 'grow' }, h('h2', {}, x.name)), error ? h('button', { class: 'pill small', type: 'button', onclick: () => openDef(x) }, 'Open') : null),
      error ? h('ak-banner', { kind: 'bad' }, error) : h('ak-empty', { kind: 'loading', heading: 'Reading' })];
  }
  learn(r.names);
  learnWhy(r.why);
  const v = r.item || {};
  const defs = r.definitions || {};
  const ch = r.choices || {};
  const optOf = (key, value = v[key]) => (defs[key]?.options || []).find((o) => String(o.value) === String(value));
  const group = optOf('eventTypeGroup');
  const ev = (ch.eventTypes || []).find((o) => String(o.value) === String(v.eventType || ''));
  const priority = optOf('priority')?.displayName || '';
  const rule = String(v.enableRule ?? '0');
  const ruleWords = optOf('enableRule') ? choiceWords(optOf('enableRule')) : 'Always';
  const timeouts = linksOf(v.managementTimeoutEventList);
  const owner = ownerWords(v.owner);
  const stage = (iconName, cap, main, sub = '', cls = '') => h('div', { class: `ad-stage ${cls}` }, h('span', { class: 'ad-sti' }, icon(iconName)), h('div', { class: 'cap' }, cap), h('b', {}, main), sub ? h('span', { class: 'sec' }, sub) : null);
  const chipsOf = (list, iconName) => tags(list.map((l) => tag(iconName, nameOf(l), { tip: tipOf(l) })));
  const sources = (Array.isArray(v.sourceList) ? v.sourceList : []);
  const cams = (Array.isArray(v.relatedCameraList) ? v.relatedCameraList : []);
  const tone = PRIORITY_LOOK[priority.toLowerCase()]?.[1] || '';
  return [
    h('div', { class: 'ad-head' }, icon('siren', `go big ${tone}`),
      h('div', { class: 'grow' }, h('h2', {}, v.name || x.name), h('p', {}, priorityOf(priority), v.enabled === false ? offMark() : said('done', 'On', 'on'))),
      h('button', { class: 'pill small', type: 'button', onclick: () => openDef(x) }, 'Open')),
    h('div', { class: 'ad-event' }, h('div', { class: 'cap' }, 'Trigger'),
      h('div', { class: 'ad-ev', title: v.eventType && !ev ? tipOf(v.eventType) || null : null }, icon('bolt'), h('span', { class: 'grow' }, h('b', {}, ev ? choiceWords(ev) : v.eventType ? named(v.eventType) || 'Unknown event' : 'No event chosen'), group ? h('span', { class: 'sec' }, choiceWords(group)) : null)),
      sources.length ? chipsOf(sources, 'input') : null),
    h('div', { class: 'ad-life' },
      stage(rule === '2' ? 'bolt' : rule === '1' ? 'calendarclock' : 'infinity', 'Active', ruleWords,
        rule === '1' ? nameOf(v.timeProfile) : rule === '2' ? linksOf(v.enableEventList).join(', ') : ''),
      stage('siren', 'Alarm', priority ? `${priority} priority` : 'Raised', owner !== 'Nobody' ? `Owner: ${owner}` : '', tone),
      stage('hourglass', 'Time limit', timeouts.length ? limitWords(v.managementTimeoutTime) : 'None', timeouts.join(', ')),
      stage('done', 'Close', v.requireReasonOnClose ? (v.requireCommentOnClose ? 'Reason and comment' : 'Reason') : 'Nothing asked')),
    cams.length ? [h('div', { class: 'cap' }, 'Related cameras'), chipsOf(cams, 'cctv')] : null,
  ];
}

hooks.list[KIND] = ({ search, term }) => {
  let of = null;
  let rows = []; // [{x, el, text, group}]
  const side = masterList({ label: 'Alarm definitions', draw: defDetail, open: openDef, read: (x) => get(`alarmdefs/${x.id}`) });
  return {
    stop: side.stop,
    bar: h('div', { class: 'bar ad-bar' }, h('span', { class: 'bar-gap' }), search),
    show(items) {
      if (of !== items) {
        of = items;
        side.reset(items);
        // The service hands over the whole stored definition (its event group, event and priority by id, named with the list) or only its name.
        rows = items.map((x) => {
          const off = x.enabled === false;
          const event = named(x.eventType);
          const row = side.row(x, { class: `ad-item${off ? ' is-off' : ''}`, oncontextmenu: rowMenu(KIND, x) }, priorityOf(named(x.priority), false), h('span', { class: 'grow' }, h('span', { class: 'title' }, x.name || '(no name)'),
            event || off || x.description ? h('span', { class: 'sub' }, off ? offMark() : null, h('span', { class: 'subt' }, event || (off ? '' : x.description))) : null));
          return Object.assign(row, { group: named(x.eventTypeGroup), text: `${x.name} ${x.description || ''} ${event}` });
        });
      }
      const hits = rows.filter((r) => matches(r.text, term()));
      if (!hits.length) return null;
      const shown = hits.slice(0, 500);
      const groups = [...new Set(shown.map((r) => r.group))].sort((a, b) => (!a) - (!b) || byName(a, b));
      return side.show([...groups.map((g) => [groups.length > 1 || g ? h('div', { class: 'cap' }, g || 'Other events') : null, shown.filter((r) => r.group === g)]), [moreLine(hits.length - shown.length), []]]);
    },
  };
};

hooks.create[KIND] = createDef;
hooks.copy[KIND] = copyDef;
hooks.remove[KIND] = removeDef;
hooks.page[KIND] = defPage;
hooks.priority = priorityOf;
