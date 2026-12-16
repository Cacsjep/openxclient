// The lists of the plain kinds of "Rules and events", drawn through `hooks.list` of rules.js: time profiles as a list with the
// chosen one beside it (the rules that use it as strips, with the profile framed, and its alarm definitions), notification
// profiles as envelope cards, and user-defined, analytics and generic events as rows with the rules and alarm definitions that
// use them. Who uses a thing comes from the list answer (`usedBy`) or, where the lists of rules and alarm definitions carry
// whole items, from those; where neither says it, nothing is said.
import { h, fill, icon, matches, NATURAL, debounce, when, wall } from './util.js';
import { get } from './api.js';
import { can } from './state.js';
import { go } from './nav.js';
import { menuAt } from './ui.js';
import { choiceWords, names as linkNames } from './fields.js';
import { hooks, itemsOf, needKind, rxActions, trigger, kindOf, builtIn, offMark } from './rules.js';
import { seriesWords, ONE, SERIES } from './timeprofiles.js';

// Icons the app and the kit do not have (Material Design Icons, Apache 2.0).
const PATHS = {
  image: 'M8.5,13.5L11,16.5L14.5,12L19,18H5M21,19V5C21,3.89 20.1,3 19,3H5A2,2 0 0,0 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19Z',
  film: 'M18,4L20,8H17L15,4H13L15,8H12L10,4H8L10,8H7L5,4H4A2,2 0 0,0 2,6V18A2,2 0 0,0 4,20H20A2,2 0 0,0 22,18V4H18Z',
};
const mine = (name, cls = 'i') => (PATHS[name] ? h('span', { class: cls, prop: { innerHTML: `<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="${PATHS[name]}"/></svg>` } }) : icon(name, cls));
const disc = (name, cls = '') => mine(name, `go ${cls}`);

// ---------- who uses a thing

const isRule = (u) => u.kind === 'rule';
const byName = (a, b) => NATURAL.compare(a.name || '', b.name || '');
const texts = new WeakMap();
const textsOf = (items) => { let t = texts.get(items); if (!t) { t = items.map((x) => [x, JSON.stringify(x).toLowerCase()]); texts.set(items, t); } return t; };
// The lists carry whole items (the service hands them over) or only names; an empty list says that nobody uses anything.
const wholeRules = (items) => !!items && (!items.length || items.some((x) => 'startActions' in x || 'stopRuleType' in x || 'startEventType' in x));
const wholeDefs = (items) => !!items && (!items.length || items.some((x) => 'eventType' in x || 'sourceList' in x || 'eventTypeGroup' in x));

/** `{rules, defs}` that name `x`, each a list of `{kind, id, name}`, or null where it is not known. */
function usersOf(x, said = x.usedBy) {
  if (Array.isArray(said)) return { rules: said.filter(isRule).sort(byName), defs: said.filter((u) => !isRule(u)).sort(byName) };
  const ids = [x.id, x.shadowId].filter(Boolean).map((i) => String(i).toLowerCase());
  const scan = (items, kind) => textsOf(items).filter(([y, t]) => String(y.id).toLowerCase() !== ids[0] && ids.some((id) => t.includes(id))).map(([y]) => ({ kind, id: y.id, name: y.name })).sort(byName);
  const r = itemsOf('rules');
  const d = itemsOf('alarmdefs');
  return { rules: wholeRules(r) ? scan(r, 'rule') : null, defs: wholeDefs(d) ? scan(d, 'alarmDefinition') : null };
}
const known = (u) => u.rules !== null && u.defs !== null;
const everyone = (u) => [...(u.rules || []), ...(u.defs || [])];
const chip = (u) => h('span', { class: 'rx-chip', title: `${isRule(u) ? 'Rule' : 'Alarm definition'} “${u.name}”` }, icon(isRule(u) ? 'bolt' : 'siren'), h('span', {}, u.name));
const chipsOf = (list) => (list?.length ? h('span', { class: 'rx-chips' }, list.map(chip)) : null);

/** The menu of a row is the tree's menu of the same item. */
const menuOf = (key, x) => (e) => { e.preventDefault(); menuAt(e.clientX, e.clientY, rxActions({ kind: 'rxitem', rxKind: key, item: x }), x.name); };
const open = (key, x) => go(`rx:${key}/${x.id}`);
/** Whether the lists the rows were made of are still the ones read last. */
const sameAs = (was, items) => was && was[0] === items && was[1] === itemsOf('rules') && was[2] === itemsOf('alarmdefs');

// ---------- a list with the chosen one beside it (time profiles, alarm definitions)

/**
 * The chosen one stands on the left, the list on the right. `read(x)` asks the service for the whole of one, `draw(x, answer, error)` gives
 * what stands beside the list (`answer` null while it is read), `open(x)` opens its page, `after(row)` is told when the answer of a row
 * came. Answers are kept while the list is the same: `reset(items)` before rows are made of it. `row(x, attrs, ...kids)` makes one,
 * `show([[heading, rows]])` puts them into the list and answers the element.
 */
export function masterList({ label, read, draw, open: openOne, after = () => {} }) {
  let of = null;
  let shown = []; // the rows in the list, in their order
  let chosen = null;
  let reading = ''; // the id whose reading is on its way
  const kept = new Map(); // id -> { r } or { error }
  const list = h('div', { class: 'ad-list', role: 'listbox', 'aria-label': label });
  const detail = h('div', { class: 'ad-detail' });
  const el = h('div', { class: 'ad-wrap' }, h('div', { class: 'ad-master' }, h('div', { class: 'ad-side' }, list), detail));
  const paint = (x) => { const k = kept.get(x.id); fill(detail, draw(x, k?.r || null, k?.error || '')); };
  const ask = debounce(async (x) => {
    const was = of;
    const answer = await read(x).then((r) => ({ r }), (e) => ({ error: e.message }));
    if (was !== of) return; // the list was read again meanwhile: what it shows is asked anew
    if (reading === x.id) reading = '';
    kept.set(x.id, answer);
    if (x.id !== chosen || !detail.isConnected) return;
    paint(x);
    const row = shown.find((y) => y.x.id === x.id);
    if (row) after(row);
  }, 200);
  const choose = (row, focus = false) => {
    for (const y of shown) { y.el.classList.toggle('sel', y === row); y.el.setAttribute('aria-selected', String(y === row)); }
    if (focus) row.el.focus();
    chosen = row.x.id;
    paint(row.x);
    if (!kept.has(chosen) && reading !== chosen) { reading = chosen; ask(row.x); }
  };
  list.addEventListener('keydown', (e) => {
    const at = shown.findIndex((y) => y.x.id === chosen);
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: shown.length - 1 }[e.key];
    if (to !== undefined) { e.preventDefault(); choose(shown[Math.max(0, Math.min(shown.length - 1, to))], true); }
    else if (e.key === 'Enter' && at >= 0) { e.preventDefault(); openOne(shown[at].x); }
  });
  return {
    stop: () => ask.cancel(),
    answer: (id) => kept.get(id)?.r || null,
    reset(items) { if (of === items) return; of = items; kept.clear(); reading = ''; },
    row(x, attrs, ...kids) {
      const row = { x };
      row.el = h('button', { class: 'ad-item', type: 'button', role: 'option', onclick: () => choose(row), ondblclick: () => openOne(x), ...attrs }, kids);
      return row;
    },
    show(groups) {
      shown = groups.flatMap(([, l]) => l);
      fill(list, groups.flatMap(([head, l]) => [head, ...l.map((y) => y.el)]));
      choose(shown.find((y) => y.x.id === chosen) || shown[0]);
      return el;
    },
  };
}

// ---------- events: a row each, with what uses it; built-in ones under their own heading

const SOURCE_ICONS = [[/group/i, 'folder'], [/camera/i, 'cctv'], [/input/i, 'input'], [/output/i, 'output'], [/micro/i, 'mic'], [/speaker/i, 'sound'], [/metadata/i, 'tag']];
function eventList(key) {
  return ({ search, term }) => {
    const k = kindOf(key);
    if (key !== 'userevents') { needKind('rules'); needKind('alarmdefs'); }
    let was = null;
    let rows = [];
    let shows = { rules: false, defs: false };
    const tail = (x) => {
      if (key === 'userevents') return can('trigger') ? h('button', { class: 'pill tiny ev-trig', type: 'button', 'aria-label': `Trigger ${x.name}`, onclick: () => trigger(x) }, icon('bolt'), 'Trigger') : null;
      if (key === 'genericevents') return x.priority !== undefined && x.priority !== null && x.priority !== '' ? h('span', { class: 'rx-tag' }, icon('filter'), `Priority ${x.priority}`) : null;
      const kinds = Array.isArray(x.sourceArray) ? x.sourceArray : [];
      return kinds.length ? h('span', { class: 'rx-tags' }, kinds.map((s) => h('span', { class: 'rx-tag' }, icon(SOURCE_ICONS.find(([re]) => re.test(s))?.[1] || 'shapes'), choiceWords({ value: s })))) : null;
    };
    const row = (x) => {
      const u = usersOf(x);
      const own = !builtIn(x);
      const sub = key === 'genericevents' ? (x.expression ? h('code', { class: 'sub ev-expr' }, x.expression) : null) : x.description ? h('span', { class: 'sub' }, x.description) : null;
      const el = h('div', { class: `ev-row${x.enabled === false ? ' is-off' : ''}`, oncontextmenu: menuOf(key, x) },
        h('button', { class: 'ev-open', type: 'button', onclick: () => open(key, x), title: [x.name, x.description].filter(Boolean).join('\n') },
          icon(k.icon, `i${own ? ' acc' : ''}`), h('span', { class: 'grow' }, h('span', { class: 'title' }, (own ? x.name : choiceWords({ displayName: x.name })) || '(no name)', x.enabled === false ? offMark() : null), sub)),
        h('span', { class: 'ev-use' }, chipsOf(u.rules)), h('span', { class: 'ev-use' }, chipsOf(u.defs)), h('span', { class: 'ev-tail' }, tail(x)));
      return { x, el, own, u, text: `${x.name} ${x.description || ''} ${x.expression || ''} ${everyone(u).map((y) => y.name).join(' ')}` };
    };
    return {
      bar: h('div', { class: 'bar' }, h('span', { class: 'bar-gap' }), search),
      show(items) {
        if (!sameAs(was, items)) {
          was = [items, itemsOf('rules'), itemsOf('alarmdefs')];
          rows = items.slice(0, 500).map(row);
          shows = { rules: rows.some((r) => r.u.rules !== null), defs: rows.some((r) => r.u.defs !== null) };
        }
        const shown = rows.filter((r) => matches(r.text, term()));
        if (!shown.length) return null;
        const head = h('div', { class: 'ev-row head', 'aria-hidden': 'true' }, h('span', {}, key === 'genericevents' ? 'Generic event and expression' : 'Event'),
          h('span', {}, shows.rules ? 'Rules' : ''), h('span', {}, shows.defs ? 'Alarm definitions' : ''), h('span', {}));
        const others = shown.filter((r) => !r.own);
        return h('div', { class: `ev-rows${shows.rules || shows.defs ? '' : ' bare'}` }, head, shown.filter((r) => r.own).map((r) => r.el),
          others.length ? [h('div', { class: 'cap' }, 'Built in'), others.map((r) => r.el)] : null);
      },
    };
  };
}
for (const key of ['userevents', 'analyticsevents', 'genericevents']) hooks.list[key] = eventList(key);

// ---------- notification profiles: an envelope card each

/** A text with Milestone's placeholders ("$DeviceName$") marked and said in words. */
const withPlaceholders = (text) => String(text || '').split(/(\$\w+\$)/).filter(Boolean).map((p) => (/^\$\w+\$$/.test(p) ? h('span', { class: 'np-var' }, choiceWords({ value: p.slice(1, -1) }).toLowerCase()) : p));
const initials = (mail) => String(mail).split('@')[0].split(/[._-]+/).filter(Boolean).slice(0, 2).map((w) => w[0]).join('').toUpperCase() || '?';

hooks.list.notificationprofiles = ({ search, term }) => {
  const key = 'notificationprofiles';
  needKind('rules'); needKind('alarmdefs');
  let was = null;
  let cards = [];
  const card = (x) => {
    const u = usersOf(x);
    const to = (Array.isArray(x.recipients) ? x.recipients : []).filter(Boolean);
    const pictures = x.includeImages ? Number(x.numberOfImages) || 0 : 0;
    const attached = [pictures ? h('span', { class: 'np-att' }, mine('image'), pictures === 1 ? '1 picture' : `${pictures} pictures`) : null, x.includeAVI ? h('span', { class: 'np-att' }, mine('film'), 'Video clip') : null].filter(Boolean);
    const el = h('button', { class: 'np-card', type: 'button', onclick: () => open(key, x), oncontextmenu: menuOf(key, x), title: [x.name, x.description].filter(Boolean).join('\n') },
      h('span', { class: 'np-head' }, disc('mail'), h('span', { class: 'grow' }, h('span', { class: 'title' }, x.name || '(no name)'), x.subject ? h('span', { class: 'sub', title: x.subject }, withPlaceholders(x.subject)) : null),
        h('span', { class: 'np-atts' }, attached.length ? attached : h('span', { class: 'np-att' }, 'Text only'))),
      to.length ? h('span', { class: 'np-to' }, h('span', { class: 'np-faces', 'aria-hidden': 'true' }, to.slice(0, 4).map((m) => h('span', { class: 'np-face' }, initials(m)))), h('span', { class: 'np-mails', title: to.join('\n') }, to.join(', '))) : null,
      u.rules?.length || u.defs?.length ? h('span', { class: 'np-used' }, chipsOf(everyone(u))) : known(u) ? h('span', { class: 'np-used sec' }, 'Not used') : null);
    return { x, el, text: `${x.name} ${x.description || ''} ${x.subject || ''} ${to.join(' ')} ${everyone(u).map((y) => y.name).join(' ')}` };
  };
  return {
    bar: h('div', { class: 'bar' }, h('span', { class: 'bar-gap' }), search),
    show(items) {
      if (!sameAs(was, items)) { was = [items, itemsOf('rules'), itemsOf('alarmdefs')]; cards = items.slice(0, 500).map(card); }
      const shown = cards.filter((c) => matches(c.text, term()));
      return shown.length ? h('div', { class: 'np-cards' }, shown.map((c) => c.el)) : null;
    },
  };
};

// ---------- time profiles: the chosen one on the left with what uses it, the list by kind on the right

const TP_KINDS = [['Calendar', 'Calendar', 'calendar'], ['Sunclock', 'Day length', 'sun']];
const tpKind = (x) => TP_KINDS.find(([t]) => t === x.timeProfileType) || [x.timeProfileType || '', choiceWords({ value: x.timeProfileType || '' }) || 'Time profile', 'calendarclock'];

/** What there is of the profile beyond its name: the four values of a day length one, the series and next appointments of a calendar. */
function tpFacts(x, item) {
  if (x.timeProfileType === 'Sunclock') {
    const fact = (iconName, label, value) => h('div', { class: 'tp-fact' }, icon(iconName), h('span', { class: 'sec' }, label), h('b', {}, String(value ?? '')));
    return h('div', { class: 'tp-facts' }, fact('pin', 'Position', x.sunclockGPSCoordinate), fact('clock', 'Time zone', x.sunclockTimeZone),
      fact('sun', 'Sunrise offset', x.sunclockSunRise), fact('moon', 'Sunset offset', x.sunclockSunSet));
  }
  if (!item) return null;
  const now = Date.now();
  const series = [...(item[SERIES] || [])].sort((a, b) => NATURAL.compare(a.subject || '', b.subject || '')).slice(0, 5);
  const next = (item[ONE] || []).filter((a) => (wall(a.endDateTime)?.getTime() ?? 0) >= now).sort((a, b) => String(a.startDateTime).localeCompare(String(b.startDateTime))).slice(0, Math.max(0, 5 - series.length));
  if (!series.length && !next.length) return null;
  const line = (iconName, title, sub) => h('div', { class: 'tp-line' }, icon(iconName), h('span', { class: 'grow' }, h('span', { class: 'title' }, title), h('span', { class: 'sub' }, sub)));
  return [h('div', { class: 'cap' }, 'Calendar'), h('div', { class: 'tp-lines' },
    series.map((s) => line('repeat', s.subject || '(no subject)', seriesWords(s))),
    next.map((a) => line('calendar', a.subject || '(no subject)', a.allDayEvent ? when(wall(a.startDateTime), 'date') : when(wall(a.startDateTime), 'short'))))];
}

function tpDetail(x, r, error) {
  const [, word, iconName] = tpKind(x);
  const item = r?.item || null;
  const u = r ? usersOf(x, r.usedBy) : usersOf(x);
  const rules = itemsOf('rules');
  const whole = wholeRules(rules) && !!rules?.length;
  const defs = itemsOf('alarmdefs');
  const strip = (y) => hooks.strip?.(rules?.find((z) => z.id === y.id) || { id: y.id, name: y.name }, whole && !!rules.find((z) => z.id === y.id), { mark: x.id, short: true });
  const priority = (d) => { const id = d?.priority?.id || d?.priority; return id ? hooks.priority?.(linkNames.get(String(id).toLowerCase()) || '') : null; };
  const defRow = (y) => {
    const d = defs?.find((z) => z.id === y.id);
    return h('button', { class: `tp-arow${d?.enabled === false ? ' is-off' : ''}`, type: 'button', onclick: () => go(`rx:alarmdefs/${y.id}`) }, priority(d), icon('siren'), h('span', { class: 'title' }, y.name), d?.enabled === false ? offMark() : null);
  };
  return [
    h('div', { class: 'ad-head' }, disc(iconName, 'big'),
      h('div', { class: 'grow' }, h('h2', {}, item?.name || x.name || '(no name)'), h('p', {}, h('span', { class: 'tp-kind' }, icon(iconName), word), x.description ? h('span', { class: 'sec' }, x.description) : null)),
      h('button', { class: 'pill small', type: 'button', onclick: () => open('timeprofiles', x) }, 'Open')),
    error ? h('ak-banner', { kind: 'bad' }, error) : null,
    tpFacts(x, item),
    u.rules?.length ? [h('div', { class: 'cap' }, 'Rules'), h('div', { class: `rx-flows mini${whole ? '' : ' thin'}` }, u.rules.map(strip))] : null,
    u.defs?.length ? [h('div', { class: 'cap' }, 'Alarm definitions'), h('div', { class: 'tp-arows' }, u.defs.map(defRow))] : null,
    known(u) && !everyone(u).length ? h('p', { class: 'sec tp-none' }, 'No rule or alarm definition uses it.') : null,
    !r && !error ? h('ak-empty', { kind: 'loading', heading: 'Reading' }) : null,
  ];
}

hooks.list.timeprofiles = ({ search, term }) => {
  const key = 'timeprofiles';
  needKind('rules'); needKind('alarmdefs');
  let was = null;
  let rows = []; // [{x, el, text}]
  const subOf = (x) => {
    const u = usersOf(x, side.answer(x.id)?.usedBy ?? x.usedBy);
    return everyone(u).length ? everyone(u).map((y) => y.name).join(', ') : known(u) ? 'Not used' : x.description || '';
  };
  const side = masterList({ label: 'Time profiles', draw: tpDetail, open: (x) => open(key, x), read: (x) => get(`events/timeprofiles/${x.id}`),
    after: (row) => { row.el.querySelector('.sub').textContent = subOf(row.x); } });
  return {
    stop: side.stop,
    bar: h('div', { class: 'bar ad-bar' }, h('span', { class: 'bar-gap' }), search),
    show(items) {
      if (!sameAs(was, items)) {
        side.reset(items);
        was = [items, itemsOf('rules'), itemsOf('alarmdefs')];
        rows = items.slice(0, 500).map((x) => {
          const row = side.row(x, { oncontextmenu: menuOf(key, x) }, h('span', { class: 'grow' }, h('span', { class: 'title' }, x.name || '(no name)'), h('span', { class: 'sub' }, subOf(x))));
          row.text = `${x.name} ${x.description || ''} ${subOf(x)}`;
          return row;
        });
      }
      const shown = rows.filter((y) => matches(y.text, term()));
      if (!shown.length) return null;
      const kinds = [...TP_KINDS.map(([t]) => t), ...new Set(shown.map((y) => y.x.timeProfileType).filter((t) => !TP_KINDS.some(([k]) => k === t)))];
      const groups = kinds.map((t) => [tpKind({ timeProfileType: t }), shown.filter((y) => (y.x.timeProfileType || '') === t)]).filter(([, l]) => l.length);
      return side.show(groups.map(([[, word, iconName], l]) => [h('div', { class: 'cap tp-cap' }, icon(iconName), word), l]));
    },
  };
};
