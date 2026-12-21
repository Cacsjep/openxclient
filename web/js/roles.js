// The Roles page: one matrix, roles down the side, and columns by lens. Members: the user groups (a pie of how many of a group are
// members; a group unfolds into its users). Areas: the overall security of every role, read by the service in the background
// (`roleeditor/overall`) and filled in as it comes.
import { h, fill, ic, icon, plural, byName, matches, morph, kept, keep, findToggle, debounce, moreLine } from './util.js';
import { get } from './api.js';
import { S, membersOf, isAdminRole, onReset } from './state.js';
import { chip, menuAt, rowKeys } from './ui.js';
import { go } from './nav.js';
import { tell } from './status.js';
import * as dialogs from './dialogs.js';

const low = (id) => String(id ?? '').toLowerCase();
const up = (sid) => String(sid ?? '').toUpperCase();

// The overall-security areas in five groups, by the names of catalog.rs; an area this list does not name goes under Other.
const AREA_GROUPS = [
  ['System', ['Management Server', 'Recording Servers', 'Failover Servers', 'Sites', 'System Monitor', 'Server Logs', 'Users']],
  ['Devices', ['Hardware', 'Cameras', 'Microphones', 'Speakers', 'Metadata', 'Input', 'Output']],
  ['Viewing', ['Smart Wall', 'View Groups', 'Matrix', 'Search', 'Metadata Search', 'FlexView']],
  ['Events and alarms', ['Rules', 'Alarms', 'Alarm Definitions', 'User-defined Events', 'Analytics Events', 'Generic Events', 'Webhooks']],
  ['Other', ['Access Control Units', 'Incident Properties', 'Incident Projects', 'Reports']],
];
const AREA_WORD = { all: 'all allowed', some: 'some allowed', deny: 'something denied', none: 'nothing set', wait: 'not read yet', no: 'no overall security here' };
const glyph = (state, label) => h('span', { class: `mx-g a-${state}`, role: 'img', 'aria-label': `${label}: ${AREA_WORD[state]}` });
// A part never looks like none or like whole: at least an eighth, at most seven eighths.
const share = (n, of) => (!of || n <= 0 ? 0 : n >= of ? 100 : Math.min(88, Math.max(12, Math.round((100 * n) / of))));
const pie = (n, of, label) => h('span', { class: `mx-pie${n === 0 ? ' none' : n >= of ? ' full' : ''}`, role: 'img', style: `--p:${share(n, of)}%`, 'aria-label': label });
const dash = (label) => h('span', { class: 'mx-dash', role: 'img', 'aria-label': label });

// What stays while the page is left and opened again.
let showAdmins = false;
const st = { lens: kept('oxc.roles.lens') === 'areas' ? 'areas' : 'members', open: new Set(), closed: new Set(), colTerm: '', only: false, colGroup: '' };
/** The last answer of the service about the overall security, kept while the page is away: it fills at once when it comes back. */
let areasRead = null;
// The next user starts with the page as it comes, the lens aside (a choice of this browser).
onReset(() => { areasRead = null; showAdmins = false; Object.assign(st, { open: new Set(), closed: new Set(), colTerm: '', only: false, colGroup: '' }); });

/** The state of one area of a role: all, some, deny, none, wait (not read yet) or no (no overall security of it), with its words. */
function areaState(role, area) {
  const cells = areasRead?.roles?.[low(role.id)];
  if (!cells || !(area.id in cells)) return { state: 'wait', tip: `${area.name} · ${role.name}\nNot read yet` };
  const values = cells[area.id];
  if (!values) return { state: 'no', tip: `${area.name} · ${role.name}\nNo overall security of this area` };
  const keys = Object.keys(values);
  const word = (k) => areasRead.labels?.[k] || k;
  const allowed = keys.filter((k) => values[k] === 'Allow');
  const denied = keys.filter((k) => values[k] === 'Deny');
  const state = denied.length ? 'deny' : keys.length && allowed.length === keys.length ? 'all' : allowed.length ? 'some' : 'none';
  const lines = [allowed.length ? `Allow: ${allowed.map(word).join(', ')}` : '', denied.length ? `Deny: ${denied.map(word).join(', ')}` : ''].filter(Boolean);
  return { state, tip: `${area.name} · ${role.name}\n${lines.join('\n') || 'Nothing set'}` };
}

/** The user groups as column groups, each with its users; then everybody in no user group. */
function userGroups() {
  const groups = [...S.data.groups].sort((a, b) => byName(a.name, b.name)).map((g) => ({ name: g.name, users: g.members.map((m) => ({ sid: up(m.sid), name: m.displayName || m.account || m.sid })) }));
  const inGroup = new Set(groups.flatMap((g) => g.users.map((u) => u.sid)));
  const rest = S.data.users.filter((u) => !inGroup.has(up(u.sid))).map((u) => ({ sid: up(u.sid), name: u.displayName || u.account || u.sid }));
  if (rest.length) groups.push({ name: groups.length ? 'In no user group' : 'Users', users: rest });
  for (const g of groups) g.users.sort((a, b) => byName(a.name, b.name));
  return groups;
}

/** The two lenses: their columns (with the group each is in), a cell, a folded group's cell, the key. */
function lenses() {
  const groups = userGroups();
  const sidsOf = new Map(S.data.roles.map((r) => [r.id, new Set(membersOf(r.id).map((m) => up(m.sid)))]));
  const sids = (role) => sidsOf.get(role.id) || new Set();
  const areas = (areasRead?.areas || []).map((a) => ({ ...a, group: AREA_GROUPS.find(([, names]) => names.includes(a.name))?.[0] || 'Other' }));
  const order = (a) => { const g = AREA_GROUPS.findIndex(([n]) => n === a.group); const names = AREA_GROUPS[g]?.[1] || []; return g * 100 + (names.includes(a.name) ? names.indexOf(a.name) : 99); };
  areas.sort((a, b) => order(a) - order(b) || byName(a.name, b.name));
  return {
    members: {
      columns: groups.flatMap((g) => g.users.map((u) => ({ id: `${g.name}:${u.sid}`, sid: u.sid, name: u.name, group: g.name }))),
      groups: groups.map((g) => g.name),
      folded: new Set(groups.map((g) => g.name).filter((n) => !st.open.has(n))),
      has: (role, col) => sids(role).has(col.sid),
      cell: (role, col) => (sids(role).has(col.sid) ? h('span', { class: 'mx-dot', role: 'img', 'aria-label': `${col.name}: member` }) : dash(`${col.name}: not a member`)),
      tip: (role, col) => `${col.name} · ${sids(role).has(col.sid) ? 'member of' : 'not in'} ${role.name}`,
      summary: (role, group) => { const g = groups.find((x) => x.name === group); const n = g.users.filter((u) => sids(role).has(u.sid)).length; return pie(n, g.users.length, `${group}: ${n} of ${g.users.length}`); },
      summaryTip: (role, group) => { const g = groups.find((x) => x.name === group); const inn = g.users.filter((u) => sids(role).has(u.sid)).map((u) => u.name); return `${group} · ${role.name}\n${inn.length ? `${inn.length} of ${g.users.length}: ${inn.slice(0, 12).join(', ')}${inn.length > 12 ? ', …' : ''}` : `None of ${g.users.length}`}`; },
      extra: { head: 'Members', cell: (role) => (sids(role).size ? String(sids(role).size) : '–'), tip: (role) => { const m = membersOf(role.id).map((x) => x.displayName || x.account).sort(byName); return m.length > 20 ? `${m.slice(0, 20).join('\n')}\n${plural(m.length - 20, 'more', 'more')}` : m.join('\n'); } },
      span: () => null,
      key: [['mx-pie full', 'Whole group'], ['mx-pie part', 'Part of it'], ['mx-dot', 'Member'], ['mx-dash', 'None']],
    },
    areas: {
      columns: areas,
      groups: [...new Set(areas.map((a) => a.group))],
      folded: st.closed,
      has: (role, col) => !['none', 'wait', 'no'].includes(areaState(role, col).state),
      cell: (role, col) => glyph(areaState(role, col).state, col.name),
      tip: (role, col) => areaState(role, col).tip,
      summary: (role, group) => {
        const s = areas.filter((a) => a.group === group).map((a) => areaState(role, a).state);
        const one = s.includes('deny') ? 'deny' : s.includes('wait') ? 'wait' : s.every((x) => x === 'all') ? 'all' : s.some((x) => x === 'all' || x === 'some') ? 'some' : 'none';
        return glyph(one, group);
      },
      summaryTip: (role, group) => `${group} · ${role.name}\n${areas.filter((a) => a.group === group).map((a) => `${a.name}: ${AREA_WORD[areaState(role, a).state]}`).join('\n')}`,
      extra: null,
      span: (role) => (isAdminRole(role) ? ['star', 'Administrators may do everything'] : areasRead?.cannot?.[low(role.id)] ? ['lock', areasRead.cannot[low(role.id)]] : null),
      key: [['mx-g a-all', 'All allowed'], ['mx-g a-some', 'Some allowed'], ['mx-g a-deny', 'Something denied'], ['mx-g a-none', 'Nothing set']],
    },
  };
}

const DRAWN = 300; // roles and columns the matrix draws, as the picker's lists

/** The matrix of one lens for these roles: at most `DRAWN` of them and as many columns; `cut` is told how many of each are left out. */
function matrix(L, all, cut) {
  const rows = all.slice(0, DRAWN);
  let cols = L.columns.filter((c) => !st.colTerm || matches(`${c.name} ${c.group}`, st.colTerm));
  if (st.colGroup) cols = cols.filter((c) => c.group === st.colGroup);
  if (st.only) cols = cols.filter((c) => all.some((r) => !L.span(r) && L.has(r, c)));
  if (!rows.length) return h('ak-empty', { heading: 'No role matches' });
  if (!cols.length) return h('ak-empty', { heading: 'No column matches' });
  const folded = new Set(L.folded);
  if (st.colGroup) folded.delete(st.colGroup); // a chosen group is shown alone and unfolded
  const drawn = [];
  let left = 0; // columns beyond those drawn: the members of an unfolded group count each, a folded group is one
  for (const g of L.groups) {
    const mine = cols.filter((c) => c.group === g);
    if (!mine.length) continue;
    const these = folded.has(g) ? [{ group: g, fold: true, name: g }] : mine;
    const room = Math.max(0, DRAWN - drawn.length);
    drawn.push(...these.slice(0, room));
    left += these.length - Math.min(these.length, room);
  }
  cut(all.length - rows.length, left);
  const heads = [];
  for (const c of drawn) { const last = heads.at(-1); if (last?.group === c.group) last.n += 1; else heads.push({ group: c.group, n: 1, fold: c.fold }); }
  const first = (i) => (i === 0 || drawn[i - 1].group !== drawn[i].group ? ' first' : '');
  const head = h('thead', {},
    h('tr', { class: 'mx-h1' },
      h('th', { class: 'mx-name mx-corner', rowspan: 2, scope: 'col' }, 'Role'),
      L.extra ? h('th', { class: 'mx-x', rowspan: 2, scope: 'col' }, L.extra.head) : null,
      heads.map((g, i) => h('th', { class: `mx-gh${i ? '' : ' first'}${g.fold ? ' folded' : ''}`, colspan: g.n, scope: 'colgroup' },
        h('button', { class: 'mx-fold', type: 'button', 'aria-expanded': String(!g.fold), 'aria-label': `${g.fold ? 'Unfold' : 'Fold'} ${g.group}`, 'data-tip': g.fold ? g.group : null, dataset: { fold: g.group } }, icon('chevron'), h('span', {}, g.group)))),
      h('th', { class: 'mx-fill', rowspan: 2, 'aria-hidden': 'true' })),
    h('tr', { class: 'mx-h2' }, drawn.map((c, i) => h('th', { class: `mx-rot${c.fold ? ' fold' : ''}${first(i)}`, scope: 'col', dataset: { col: String(i) }, 'data-tip': c.fold ? `${c.name}: folded` : c.name.length > 16 ? c.name : null }, h('span', {}, c.name)))));
  const body = h('tbody', {}, rows.map((r) => {
    const span = L.span(r);
    const tip = r.name.length > 30 || (r.description || '').length > 44 ? `${r.name}${r.description ? `\n${r.description}` : ''}` : null;
    return h('tr', { tabindex: '0', dataset: { id: r.id }, 'aria-label': r.name },
      h('th', { class: 'mx-name', scope: 'row', 'data-tip': tip },
        h('span', { class: 'mx-rn' }, icon(isAdminRole(r) ? 'star' : 'shield', `i${isAdminRole(r) ? ' acc' : ''}`), h('span', { class: 'mx-t' }, h('b', {}, r.name), r.description ? h('small', {}, r.description) : null))),
      L.extra ? h('td', { class: 'mx-x', 'data-tip': L.extra.tip(r) || null }, L.extra.cell(r)) : null,
      span
        ? h('td', { class: `mx-span first${span[0] === 'lock' ? ' cannot' : ''}`, colspan: drawn.length }, h('span', {}, icon(span[0]), span[1]))
        : drawn.map((c, i) => h('td', { class: first(i).trim(), dataset: { col: String(i) }, 'data-tip': c.fold ? L.summaryTip(r, c.group) : L.tip(r, c) }, c.fold ? L.summary(r, c.group) : L.cell(r, c))),
      h('td', { class: 'mx-fill' }));
  }));
  return h('table', { class: `mx mx-${st.lens}` }, head, body);
}

const keyOf = (items) => h('div', { class: 'mx-key', 'aria-hidden': 'true' }, items.map(([cls, word]) => h('span', {}, h('span', { class: cls }), word)));

export function rolesPage(main, { chrome }) {
  chrome({ title: 'Roles', icon: 'shield', actions: S.admin ? [h('button', { class: 'pill primary', type: 'button', onclick: () => dialogs.newRole() }, 'New role')] : [] });
  let term = '';
  let timer = null;
  let over = false;
  const scroll = h('div', { class: 'mx-scroll' });
  const groupChips = h('div', { class: 'chips', role: 'toolbar', 'aria-label': 'Columns' });
  const key = h('div', { class: 'mx-keybox' });
  const reading = h('span', { class: 'mx-reading', role: 'status', hidden: true });
  const trouble = h('ak-banner', { kind: 'warn', hidden: true });
  const more = h('div', {}); // what the matrix leaves out

  let column; // the one under the pointer
  const hover = () => {
    for (const x of scroll.querySelectorAll('.hc')) if (x.dataset.col !== column) x.classList.remove('hc');
    if (column !== undefined) for (const x of scroll.querySelectorAll(`[data-col="${column}"]`)) x.classList.add('hc');
  };

  // What is typed is searched once the typing rests; an emptied field shows everything at once.
  const later = debounce(() => paint(), 200);
  const searched = (text) => { if (text) later(); else { later.cancel(); paint(); } };
  const paint = () => {
    const L = lenses()[st.lens];
    if (st.colGroup && !L.groups.includes(st.colGroup)) st.colGroup = '';
    groupChips.replaceChildren(...[['', 'All'], ...L.groups.map((g) => [g, g])].map(([v, t]) => h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': String(st.colGroup === v), onclick: () => { st.colGroup = v; paint(); } }, t)));
    groupChips.hidden = L.groups.length < 2;
    key.replaceChildren(keyOf(L.key));
    const areas = st.lens === 'areas';
    const busy = areas && areasRead && (areasRead.reading || areasRead.done < areasRead.total) && !areasRead.error;
    reading.hidden = !busy;
    if (busy) { const left = areasRead.total - areasRead.done; reading.textContent = left ? `Reading the overall security: ${left} to go` : 'Reading the overall security…'; } // nothing is counted yet at the very start
    tell(trouble, areas ? areasRead?.error : '');
    const rows = S.data.roles.filter((r) => (showAdmins || !isAdminRole(r)) && matches(`${r.name} ${r.description || ''}`, term)).sort((a, b) => (isAdminRole(b) - isAdminRole(a)) || byName(a.name, b.name));
    const left = scroll.scrollLeft; const top = scroll.scrollTop;
    fill(more);
    const next = areas && !areasRead ? h('ak-empty', { heading: 'Reading the overall security…' }) : matrix(L, rows, (roles, columns) => fill(more, moreLine(roles), moreLine(columns, 'Filter the columns to see them.')));
    // The matrix follows in the rows that are there: a press, the focus and the marks under the pointer outlast a reading.
    const had = scroll.firstElementChild;
    if (had?.localName === 'table' && next.localName === 'table') morph(had, next); else fill(scroll, next);
    hover();
    scroll.scrollLeft = left; scroll.scrollTop = top;
  };

  // The overall security comes in while it is read: asked every three seconds while the lens shows and the reading is not done.
  // Too many questions of this user (several tabs): the last answer stays as it is, and the next question waits 10 s.
  let asking = false;
  const readAreas = async () => {
    clearTimeout(timer);
    timer = null;
    if (over || asking || st.lens !== 'areas' || !main.isConnected) return;
    let wait = 3000;
    if (!document.hidden && !document.querySelector('dialog[open]')) {
      asking = true;
      let quiet = false;
      try { const r = await get('roleeditor/overall'); if (!over) areasRead = r; } catch (e) {
        if (over) return; // another page, or another user
        if (e.status === 429) { quiet = true; wait = 10000; } else areasRead = { ...(areasRead || { roles: {}, cannot: {}, areas: [], labels: {}, done: 0, total: 0 }), reading: false, error: e.message };
      } finally { asking = false; }
      if (over || st.lens !== 'areas') return;
      if (!quiet) paint();
    }
    if (!areasRead || areasRead.reading || areasRead.done < areasRead.total) timer = setTimeout(readAreas, wait);
  };

  const lens = h('ak-seg', { value: st.lens, label: 'Columns' }, [['members', 'Members'], ['areas', 'Areas']].map(([v, t]) => h('option', { value: v }, t)));
  lens.addEventListener('change', (e) => { if (e.target !== lens) return; st.lens = lens.value === 'areas' ? 'areas' : 'members'; st.colGroup = ''; keep('oxc.roles.lens', st.lens); paint(); readAreas(); });
  st.colTerm = ''; // the field is empty when the page opens, so nothing is filtered
  const colField = h('ak-field', { type: 'search', placeholder: 'Filter columns…', class: 'mx-colfield', oninput: (e) => { st.colTerm = e.currentTarget.value.trim(); searched(st.colTerm); } });
  const search = h('ak-field', { type: 'search', placeholder: 'Search roles…', oninput: (e) => { term = e.currentTarget.value; searched(term); } });

  // The row and the column under the pointer.
  scroll.addEventListener('pointerover', (e) => { const c = e.target.closest('[data-col]')?.dataset.col; if (c !== column) { column = c; hover(); } });
  scroll.addEventListener('pointerleave', () => { column = undefined; hover(); });
  const roleOf = (tr) => S.data.roles.find((r) => r.id === tr?.dataset.id);
  const menu = (r, x, y) => menuAt(x, y, [
    { label: 'Open', icon: 'next', key: 'Enter', run: () => go(`role:${r.id}`) },
    S.admin && { label: 'Members…', icon: 'group', run: () => dialogs.roleMembers(r) },
    S.admin && !isAdminRole(r) && { label: 'Delete role…', icon: 'trash', danger: true, key: 'Del', run: () => dialogs.deleteRole(r) },
  ], r.name);
  scroll.addEventListener('click', (e) => {
    const fold = e.target.closest('[data-fold]')?.dataset.fold;
    if (fold) {
      const set = st.lens === 'members' ? st.open : st.closed;
      if (set.has(fold)) set.delete(fold); else set.add(fold);
      if (st.colGroup === fold) st.colGroup = '';
      paint();
      return;
    }
    const r = roleOf(e.target.closest('tbody tr'));
    if (r) go(`role:${r.id}`);
  });
  rowKeys(scroll, 'tbody tr', {
    open: (tr) => go(`role:${tr.dataset.id}`),
    menu: (tr, x, y) => { const r = roleOf(tr); if (r) menu(r, x, y); },
    del: (tr) => { const r = roleOf(tr); if (r && S.admin && !isAdminRole(r)) dialogs.deleteRole(r); },
  });

  const only = chip('Only columns with something set', st.only, (on) => { st.only = on; paint(); });
  fill(main,
    h('div', { class: 'bar' }, lens, groupChips, h('span', { class: 'bar-gap' }), h('span', { class: 'mx-finds' }, findToggle(colField, 'Filter columns'), findToggle(search, 'Search roles'))),
    h('div', { class: 'bar mx-bar2' }, chip('Administrator roles', showAdmins, (on) => { showAdmins = on; paint(); }), only, reading, h('span', { class: 'bar-gap' }), key),
    trouble, scroll, more);
  // The filter of the columns has the filter icon, not the magnifier of the search.
  const colButton = main.querySelector('.bar .find-toggle .find-button');
  if (colButton) colButton.innerHTML = ic('filter');
  paint();
  readAreas();
  // New data: the matrix follows, and what is typed stays. A role saved or deleted is read again by the service.
  return {
    update: () => { paint(); if (!timer) readAreas(); return true; },
    stop: () => { over = true; clearTimeout(timer); later.cancel(); },
  };
}
