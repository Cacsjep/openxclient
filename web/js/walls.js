// XVideo-Wall in the Configuration, a kind of "Rules and events" for administrators: entries that, when an event comes,
// show something in the Viewing mode of the users they name (wall.rs). The list as strips When → Who → Shows → For,
// the page as a card of those blocks, each opening its step of the wizard; "Show now" tries an entry without its event.
import { h, fill, toast, matches, choiceChips } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset } from './state.js';
import { go } from './nav.js';
import { confirmDialog, working } from './ui.js';
import { hooks, loadKind, itemsOf, isOpen, whenRulesChange, offMark, rowMenu } from './rules.js';
import { chips, cardLine, cardBlock, cardFlow, noLine, stripStep, arrowOf } from './rulewiz.js';
import { control, wizard, filler, choiceWords, nameOf, names as linkNames, learn, ALL_GROUPS } from './fields.js';
import { pickEvent, pickDialog, topicOf, userItems } from './picker.js';

const KIND = 'walls';
const SHOWS = [['cameras', 'Cameras', 'cctv'], ['view', 'Own view', 'dashboard'], ['xview', 'XProtect view', 'dashboard'], ['blank', 'Nothing', 'square'], ['back', 'What showed before', 'history']];
const showWord = (k) => SHOWS.find(([v]) => v === k)?.[1] || k;
const blank = () => ({ name: '', enabled: true, when: { group: '', event: '', sources: [] }, who: { users: [], groups: [] }, show: { kind: 'cameras', id: '', cameras: [], cell: null }, for: null });
const copyOf = (x) => JSON.parse(JSON.stringify(x));
const nameOfId = (id) => linkNames.get(String(id).toLowerCase()) || linkNames.get(String(id)) || '';

// ---------- names the service does not give: the views of XProtect, read once while somebody looks

let xviews = null; // Map id → "group / name", or a promise of it
onReset(() => { xviews = null; });
function readXViews() {
  if (!xviews) {
    xviews = get('viewing/xprotect').then((r) => {
      const out = new Map();
      const walk = (list, path) => { for (const g of list || []) { const at = [...path, g.name]; for (const v of g.views || []) out.set(String(v.id), { name: v.name, sub: at.join(' / ') }); walk(g.groups, at); } };
      walk(r.groups, []);
      xviews = out;
      return out;
    }, () => { xviews = null; return new Map(); });
  }
  return Promise.resolve(xviews);
}
const xviewOf = (id) => (xviews instanceof Map ? xviews.get(String(id)) : null);

// ---------- words

const eventName = (x) => { const n = nameOfId(x.when.event); return n ? topicOf(choiceWords({ displayName: n })).name : 'Unknown event'; };
const userName = (u) => nameOfId(u) || 'A user that is gone';
const groupName = (g) => nameOfId(g) || 'A user group that is gone';
const cameraName = (c) => nameOfId(c) || 'A camera that is gone';
/** The name of a view of XProtect; one the list of this user does not have (deleted, or private to somebody else) has none. */
const xviewName = (id) => xviewOf(id)?.name || (xviews instanceof Map ? 'Unknown view' : '…');
const showIcon = (x) => SHOWS.find(([v]) => v === x.show.kind)?.[2] || 'wall';
function showLines(x) {
  const s = x.show;
  if (s.kind === 'view') return [showWord(s.kind), nameOfId(s.id) || 'A view that is gone'];
  if (s.kind === 'xview') return [showWord(s.kind), xviewName(s.id)];
  if (s.kind === 'cameras') return [s.cameras.map(cameraName).join(', '), s.cell ? `Into cell ${s.cell} of the grid that shows` : ''];
  return [showWord(s.kind), ''];
}
const forWords = (x) => (x.for ? `${x.for} s` : 'Until something else shows');

const chipsOf = (names) => chips(names.map((text) => ({ icon: 'cctv', text, tip: text })));

// ---------- the list: a strip per entry

function strip(x) {
  const off = x.enabled === false;
  const sources = x.when.sources.map(nameOf).join(', ');
  const [show, sub] = showLines(x);
  const who = [...x.who.users.map(userName), ...x.who.groups.map(groupName)];
  return h('button', { class: `rx-flow${off ? ' is-off' : ''}`, type: 'button', onclick: () => go(`rx:${KIND}/${x.id}`), oncontextmenu: rowMenu(KIND, x) },
    h('span', { class: 'rx-name' }, h('span', { class: 'title', title: x.name }, x.name), off ? offMark() : null),
    stripStep('bolt', eventName(x), sources),
    arrowOf(),
    stripStep(x.who.groups.length && !x.who.users.length ? 'group' : 'user', who.join(', ') || 'Nobody', '', 'quiet'),
    arrowOf('a2'),
    stripStep(showIcon(x), show, sub, 'then'),
    stripStep(x.for ? 'hourglass' : 'infinity', forWords(x), '', 'quiet'));
}

hooks.list[KIND] = ({ repaint, search, term }) => {
  let only = 'all';
  const box = h('div', {});
  const bar = h('div', { class: 'bar rx-bar' }, box, h('span', { class: 'bar-gap' }), search);
  let of = null;
  return {
    bar,
    show(items) {
      if (of !== items) {
        of = items;
        if (!(xviews instanceof Map) && items.some((x) => x.show.kind === 'xview')) readXViews().then((all) => { if (all.size && bar.isConnected) repaint(); });
        const off = items.some((x) => x.enabled === false);
        if (!off) only = 'all';
        fill(box, off ? choiceChips([['all', 'All'], ['off', 'Off', 'minuscircle']], only, (to) => { only = to; repaint(); }, 'XVideo-Wall') : null);
      }
      const shown = items.filter((x) => (only === 'all' || x.enabled === false)).map((x) => ({ x, el: strip(x) })).filter(({ x, el }) => matches(`${x.name} ${el.textContent}`, term()));
      if (!shown.length) return null;
      return h('div', { class: 'rx-flows wl-flows' },
        h('div', { class: 'rx-flowhead', 'aria-hidden': 'true' }, h('span', {}, 'Entry'), h('span', {}, 'When'), h('span', {}, 'Who'), h('span', {}, 'Shows'), h('span', {}, 'For')),
        shown.map((s) => s.el));
    },
  };
};

// ---------- the page: a card of the four blocks

function card(x, open) {
  const block = (head, step, lines) => cardBlock(head, lines, () => open(step));
  const [show, sub] = showLines(x);
  const who = [...x.who.users.map((u) => ['user', userName(u)]), ...x.who.groups.map((g) => ['group', groupName(g)])];
  return h('div', { class: 'rule-card' }, cardFlow([
    block('When', 1, cardLine('bolt', eventName(x), '', chipsOf(x.when.sources.map(nameOf)))),
    block('Who', 2, who.length ? who.map(([i, n]) => cardLine(i, n)) : noLine('Nobody')),
    block('Shows', 3, x.show.kind === 'cameras' ? cardLine('cctv', 'Cameras', sub, chipsOf(x.show.cameras.map(cameraName))) : cardLine(showIcon(x), show, sub)),
    block('For', 4, cardLine(x.for ? 'hourglass' : 'infinity', forWords(x), x.enabled === false ? 'Switched off' : ''))]));
}

async function showNow(x) {
  await working(`Showing “${x.name}”`, async () => {
    const r = await post(`walls/${x.id}/show`, {});
    if (!r.pages) throw new Error('None of its users has OpenXClient open.');
  }, `Shown “${x.name}”`, `wall:${x.id}`);
}

async function removeEntry(x) {
  const ok = await confirmDialog('Its users are no longer shown anything when its event comes.', {
    title: `Delete XVideo-Wall entry “${x.name}”?`, ok: 'Delete', danger: true,
    run: async () => { await del(`walls/${x.id}`); await loadKind(KIND); },
  });
  if (!ok) return;
  toast(`Deleted XVideo-Wall entry “${x.name}”`);
  if (isOpen(`${KIND}/${x.id}`)) go(`rx:${KIND}`);
}

function entryPage(main, { chrome }, id) {
  const box = h('div', {});
  const find = () => itemsOf(KIND)?.find((x) => x.id === id) || null;
  const paint = () => {
    const x = find();
    if (!main.isConnected) return;
    chrome({ title: x?.name || 'XVideo-Wall entry', icon: 'wall', actions: x ? [
      h('button', { class: 'pill', type: 'button', onclick: () => showNow(x) }, 'Show now'),
      h('button', { class: 'pill', type: 'button', onclick: () => removeEntry(x) }, 'Delete'),
    ] : [] });
    if (!x) { fill(box, itemsOf(KIND) ? h('ak-empty', { heading: 'This XVideo-Wall entry is gone' }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); return; }
    fill(box, card(x, (step) => edit(x, step)));
    if (x.show.kind === 'xview' && !(xviews instanceof Map)) readXViews().then((all) => { if (all.size) paint(); });
  };
  fill(main, box);
  paint();
  const off = whenRulesChange(() => (main.isConnected ? paint() : off())); // also after the wizard saved
  loadKind(KIND);
  return { update: () => true, stop: off };
}

// ---------- the wizard: Entry, When, Who, Shows, For

let wizardOn = false; // a second press while the wizard is being opened (or open) opens no second one
async function edit(was, start = 0) {
  if (wizardOn) return;
  wizardOn = true;
  try { await openWizard(was, start); } finally { wizardOn = false; }
}
async function openWizard(was, start) {
  const v = was ? copyOf(was) : blank();
  const st = { groups: null, eventCache: new Map(), sourcesDef: null };
  // The groups of events and the sources an event may have, as a rule's look-ahead names them (it makes nothing).
  const draft = (values) => post('rules/draft', { values: { name: 'XVideo-Wall', startRuleType: 'Event', ...values } });
  const groups = async () => {
    if (!st.groups) { const r = await draft({}); st.groups = (r.definitions?.startEventGroup?.options || []).map((o) => ({ value: String(o.value), label: choiceWords(o) })); }
    return st.groups;
  };
  const sourcesOf = async () => {
    if (!v.when.group || !v.when.event) { st.sourcesDef = null; return; }
    const r = await draft({ startEventGroup: v.when.group, startEventType: v.when.event });
    learn(r.names);
    st.sourcesDef = r.definitions?.startEventSources || null;
  };
  if (v.when.event) await sourcesOf().catch(() => null);
  const row = (labelText, ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, labelText), h('span', { class: 'grow cam-ctl' }, ctl));
  const chooser = (said, label, run) => h('span', { class: 'link-ctl' }, h('span', { class: 'grow link-said' }, said), h('button', { class: 'pill tiny', type: 'button', 'aria-label': label, onclick: run }, 'Choose…'));

  // A number that may be left empty: one that cannot be taken is not saved as "none", its step is not left with it.
  let wrong = '';
  const number = (words, MinValue, MaxValue, now, set) => {
    wrong = '';
    return row(words, control(words, { valueType: 'int', canSet: true, MinValue, MaxValue }, now ?? '', (x, ok) => { const none = x === ''; wrong = ok || none ? '' : words; if (!wrong) set(none ? null : Number(x)); }, { label: words }));
  };
  const numbersOk = () => { if (wrong) throw new Error(`${wrong} cannot be taken as it is.`); };

  let redraw = () => {};
  const steps = [
    { title: 'Entry', build: () => h('div', { class: 'group' },
      row('Name', control('name', { valueType: 'string', canSet: true }, v.name, (x) => { v.name = x; })),
      row('Switched on', control('enabled', { valueType: 'bool', canSet: true }, v.enabled, (x) => { v.enabled = x; }))),
    leave: async () => { v.name = String(v.name || '').trim(); if (!v.name) throw new Error('A name is needed.'); } },
    { title: 'When', build: () => {
      const box = h('div', { class: 'group' });
      const put = filler(box);
      redraw = () => put(
        row('Event', chooser(v.when.event ? eventName(v) : 'None', 'Choose the event', async () => {
          const r = await pickEvent({ title: 'Event', groups: await groups(), eventsOf: async (g) => (await draft({ startEventGroup: g })).definitions?.startEventType?.options?.map((o) => ({ value: String(o.value), label: choiceWords(o) })) || [], cache: st.eventCache, now: { group: v.when.group, type: v.when.event } });
          if (!r || (r.group === v.when.group && r.type === v.when.event)) return;
          v.when = { group: r.group, event: r.type.toLowerCase(), sources: [] };
          linkNames.set(v.when.event, r.label);
          await sourcesOf().catch(() => null);
          redraw();
        })),
        v.when.event && st.sourcesDef ? row('Sources', control('startEventSources', st.sourcesDef, v.when.sources, (x) => { v.when.sources = (Array.isArray(x) ? x : x ? [x] : []).map(({ type, id }) => (id === undefined ? { type } : { type, id: String(id).toLowerCase() })); }, { none: 'Any' })) : null);
      redraw();
      return box;
    }, leave: async () => { if (!v.when.event) throw new Error('Choose the event.'); } },
    { title: 'Who', build: () => {
      const box = h('div', { class: 'group' });
      const users = S.data.users || [];
      const userGroups = S.data.groups || [];
      for (const u of users) linkNames.set(u.sid.toUpperCase(), u.displayName);
      for (const g of userGroups) linkNames.set(String(g.id), g.name);
      const put = filler(box);
      const draw = () => put(
        row('Users', chooser(v.who.users.map(userName).join(', ') || 'None', 'Choose the users', async () => {
          const r = await pickDialog({ title: 'Users', many: true, picked: new Set(v.who.users), items: userItems(users), placeholder: 'Search users…', label: 'Users', sort: false });
          if (r) { v.who.users = r.map((x) => x.id); draw(); }
        })),
        row('User groups', chooser(v.who.groups.map(groupName).join(', ') || 'None', 'Choose the user groups', async () => {
          const r = await pickDialog({ title: 'User groups', many: true, picked: new Set(v.who.groups.map(String)), items: userGroups.map((g) => ({ id: String(g.id), name: g.name, icon: 'group' })), placeholder: 'Search user groups…', label: 'User groups' });
          if (r) { v.who.groups = r.map((x) => x.id); draw(); }
        })));
      draw();
      return box;
    }, leave: async () => { if (!v.who.users.length && !v.who.groups.length) throw new Error('Choose who sees it: users or user groups.'); } },
    { title: 'Shows', build: () => {
      const box = h('div', { class: 'group' });
      const put = filler(box);
      const draw = () => {
        const s = v.show;
        const kinds = row('What', choiceChips(SHOWS, s.kind, (k) => { if (k === v.show.kind) return; v.show = { kind: k, id: '', cameras: [], cell: null }; draw(); }, 'What it shows'));
        let more = null;
        if (s.kind === 'cameras') {
          more = [row('Cameras', control('cameras', { valueType: 'pathList', type: ['cameras'], canSet: true }, s.cameras.map((id) => ({ type: 'cameras', id })), (x) => { s.cameras = (Array.isArray(x) ? x : x ? [x] : []).filter((l) => l.id && !Object.values(ALL_GROUPS).some(([g]) => g === l.id)).map((l) => String(l.id).toLowerCase()); })),
            number('Into cell', 1, 64, s.cell, (n) => { s.cell = n; })];
        } else if (s.kind === 'view') {
          more = row('View', chooser(nameOfId(s.id) || 'None', 'Choose the view', async () => {
            const r = await get('viewing/views');
            for (const x of r.views || []) linkNames.set(String(x.id), x.name);
            const p = await pickDialog({ title: 'View', many: false, picked: new Set(s.id ? [s.id] : []), items: (r.views || []).map((x) => ({ id: String(x.id), name: x.name, sub: x.shared ? 'Shared' : x.owner, icon: 'dashboard' })), placeholder: 'Search views…', label: 'Views', need: 'Choose a view.' });
            if (p?.[0]) { s.id = p[0].id; draw(); }
          }));
        } else if (s.kind === 'xview') {
          more = row('View', chooser(s.id ? xviewName(s.id) : 'None', 'Choose the view', async () => {
            xviews = null;
            const all = await readXViews();
            const p = await pickDialog({ title: 'XProtect view', many: false, picked: new Set(s.id ? [s.id] : []), items: [...all].map(([id, x]) => ({ id, name: x.name, sub: x.sub, icon: 'dashboard' })), placeholder: 'Search views…', label: 'Views', need: 'Choose a view.' });
            if (p?.[0]) { s.id = p[0].id; draw(); }
          }));
          if (s.id && !(xviews instanceof Map)) readXViews().then(() => { if (box.isConnected && v.show === s) draw(); });
        }
        put(kinds, more);
      };
      draw();
      return box;
    }, leave: async () => {
      const s = v.show;
      if ((s.kind === 'view' || s.kind === 'xview') && !s.id) throw new Error('Choose the view.');
      if (s.kind === 'cameras' && !s.cameras.length) throw new Error('Choose at least one camera.');
      if (s.kind === 'cameras') numbersOk();
    } },
    { title: 'For', build: () => h('div', { class: 'group' }, number('Seconds', 5, 86400, v.for, (n) => { v.for = n; })), leave: async () => numbersOk() },
  ];
  const made = await wizard({ title: was ? `XVideo-Wall entry “${was.name}”` : 'New XVideo-Wall entry', steps, start,
    finish: { label: was ? 'Save' : 'Create', async run() {
      const body = { ...v, when: { ...v.when, event: v.when.event.toLowerCase() } };
      // Also when it was refused: somebody else may have changed it, and opened again it shows that.
      const r = await (was ? put(`walls/${was.id}`, body) : post('walls', body)).finally(() => loadKind(KIND));
      return r;
    } } });
  if (!made) return;
  if (!was) { toast(`Created XVideo-Wall entry “${made.name}”`); go(`rx:${KIND}/${made.id}`); }
}

hooks.create[KIND] = () => edit(null);
hooks.remove[KIND] = removeEntry;
hooks.page[KIND] = entryPage;
hooks.more[KIND] = (x) => [{ label: 'Show now', icon: 'wall', run: () => showNow(x) }];
