// XRules, the data points of one connector as a table that is edited in place (xconnector.js): a cell turns into its field, is
// stored row by row and in order, and the live values go on around it. Rows are added by copying the last one, several are
// changed or deleted from their menu. What a cell takes and what a new row holds is reckoned in xrows.js.
import { h, fill, icon, when, toast, matches } from './util.js';
import { post, put } from './api.js';
import { confirmDialog, formDialog, menuAt, suggest, isMenuKey, sortable } from './ui.js';
import { loadPoints, xpointsList, xpointsError, xconnectorsList, connectorTone, connectorsStale, whenXStorageChange, storedIds, storedMark } from './xstore.js';
import { pointsOf, stateOf } from './xconnectors.js';
import { valueWords, markOld, oldSays, kindOf, removePoint } from './xpoints.js';
import { editConnectorPoint } from './xconnpoint.js';
import { findTopics, findNodes, findValues, seenTopics } from './xfind.js';
import { comesBy, blockOf, isValue, editorOf, cellWords, cellChange, newRows, sendTopics, HOLDS, SNMP_HOLDS, TABLES, TYPES } from './xrows.js';
import { QOS, isObject } from './xwords.js';

// The width is fixed, so that nothing moves when a value changes or a cell is opened; wider than their sum they share the rest.
const col = (key, label, width, cls = '') => ({ key, label, width, cls });
const NAME = [col('name', 'Name', 180, 'xr-name'), col('value', 'Value', 130, 'xr-value'), col('unit', 'Unit', 70)];
const CHANGED = col('changed', 'Last changed', 135);
const setNumber = (label, more) => () => h('ak-field', { label, inputmode: 'decimal', ...more });
const setWords = (label) => () => h('ak-field', { label, maxlength: '40' });
const setChoice = (label, options) => () => h('ak-select', { label, value: String(options[0][0]) }, options.map(([v, says]) => h('option', { value: v }, says)));
/** By kind of connector: the columns, what can be set for several rows ([column, label, the field that asks]), what finds the first rows at the server (its button and dialog), whether the rows are given. */
const TABLES_OF = {
  modbus: {
    columns: [...NAME, col('device', 'Device', 70), col('table', 'Table', 130), col('address', 'Address', 85), col('type', 'Type', 85), col('order', 'Word order', 130),
      col('factor', 'Factor', 75), col('every', 'Every (s)', 80), col('writable', 'Write', 65), CHANGED],
    many: [['table', 'Set table…', setChoice('Table', TABLES)], ['type', 'Set type…', setChoice('Type', TYPES)], ['factor', 'Set factor…', setNumber('Factor')], ['every', 'Set interval…', setNumber('Every', { unit: 's' })]],
  },
  mqtt: {
    columns: [...NAME, col('holds', 'Holds', 95), col('factor', 'Factor', 70), col('on', 'Word for on', 90), col('off', 'Word for off', 90),
      col('topic', 'Topic', 150), col('path', 'JSON path', 100), col('to', 'Send to', 130), col('qos', 'QoS', 60), col('stale', 'Old after (min)', 105), CHANGED],
    many: [['holds', 'Set holds…', setChoice('Holds', HOLDS)], ['factor', 'Set factor…', setNumber('Factor')], ['on', 'Set word for on…', setWords('Word for on')], ['off', 'Set word for off…', setWords('Word for off')], ['qos', 'Set QoS…', setChoice('QoS', QOS)], ['stale', 'Set old after…', setNumber('Old after', { unit: 'min', hint: '0: never' })]],
    finds: { label: 'Find topics', open: findTopics },
  },
  opcUa: {
    columns: [...NAME, col('node', 'Node', 260), col('holds', 'Holds', 95), col('factor', 'Factor', 70), col('writable', 'Write', 65), CHANGED],
    many: [['holds', 'Set holds…', setChoice('Holds', HOLDS)], ['factor', 'Set factor…', setNumber('Factor')]],
    finds: { label: 'Find nodes', open: findNodes },
  },
  snmp: {
    columns: [...NAME, col('oid', 'OID', 260), col('holds', 'Holds', 95), col('factor', 'Factor', 70), col('every', 'Every (s)', 80), col('writable', 'Write', 65), CHANGED],
    many: [['holds', 'Set holds…', setChoice('Holds', SNMP_HOLDS)], ['factor', 'Set factor…', setNumber('Factor')], ['every', 'Set interval…', setNumber('Every', { unit: 's' })]],
    finds: { label: 'Find values', open: findValues },
  },
  email: { columns: [...NAME, CHANGED], many: [], fixed: true }, // "Connected" and "Last error" alone: no row is added
};
const READ_ONLY = new Set(['value', 'changed']);

export function pointTable() {
  let id = ''; // the connector, '' while none is shown
  let kind = '';
  let marked = '';
  let seek = false; // the marked row is still to be scrolled into view
  let term = '';
  let table = null; // built anew for another connector or kind
  let body = null;
  let all = null; // the check of the head
  let busy = false; // rows are being added
  let unsorted = false; // rows came, went or changed since they were last sorted
  let editing = null; // { pid, key, td, control }
  let current = null; // the cell Tab comes to
  let anchor = '';
  let pressed = false; // a press in the table is not over yet
  let toOpen = ''; // a new row whose name is opened once it is there
  const rows = new Map(); // point id → { tr, sign, tds: {key → td}, check }
  const selected = new Set();
  const queues = new Map(); // point id → the last of its saves, one after another
  const latest = new Map(); // point id → the answer of a save until the list has it
  const pending = new Map(); // `id:key` → what was typed and is on its way
  const failed = new Map(); // `id:key` → { text, said }: typed and not stored

  const search = h('ak-field', { type: 'search', class: 'xr-csearch', placeholder: 'Search…', 'aria-label': 'Search data points', oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const host = h('div', { class: 'xr-grid', density: 'compact' }); // scrolls; the buttons below it do not
  const addOne = h('button', { class: 'pill small', type: 'button', onclick: () => add(1) }, 'Add row');
  const addTen = h('button', { class: 'pill small', type: 'button', onclick: () => add(10) }, 'Add 10 rows');
  const find = h('button', { class: 'pill small', type: 'button', onclick: () => TABLES_OF[kind].finds.open(id, () => pointsOf(id)) });
  const chosen = h('div', { class: 'xr-chosen', role: 'toolbar', 'aria-label': 'Selected rows', hidden: true });
  const addBar = h('div', { class: 'xr-addrows' }, addOne, addTen, find, chosen);
  const box = h('div', { class: 'xr-gridbox' }, host, addBar);
  let chosenSign = '';

  const columns = () => TABLES_OF[kind].columns;
  /** The point as last stored: the answer of its save where the list is still older. */
  const stored = (of, pid) => latest.get(pid) || pointsOf(of).find((p) => String(p.id) === pid);
  const now = (pid) => stored(id, pid);
  const visible = () => [...body.rows].filter((tr) => !tr.hidden);
  const valueRows = () => visible().filter((tr) => tr.dataset.pinned === undefined);

  // ---------- drawing

  function build() {
    all = h('ak-check', { class: 'small', label: 'Select all' });
    all.addEventListener('change', () => {
      for (const tr of valueRows()) if (all.checked) selected.add(tr.dataset.id); else selected.delete(tr.dataset.id);
      markRows();
    });
    body = h('tbody');
    table = h('table', { style: `min-width:${columns().reduce((sum, c) => sum + c.width, 38)}px`, role: 'grid', 'aria-label': 'Data points', 'aria-multiselectable': 'true' },
      h('thead', {}, h('tr', {}, h('th', { class: 'xr-tick', 'data-nosort': '' }, TABLES_OF[kind].fixed ? null : all), columns().map((c) => h('th', { scope: 'col', style: `width:${c.width}px` }, c.label)))), body);
    table.addEventListener('click', clickModified, true);
    table.addEventListener('click', click);
    table.addEventListener('mousedown', (e) => { if (e.shiftKey) e.preventDefault(); }); // no text is marked by a choice of rows
    table.addEventListener('keydown', keys);
    table.addEventListener('contextmenu', context);
    table.addEventListener('focusin', (e) => { const td = e.target.closest('tbody td'); if (td) roving(td); });
    table.addEventListener('focusout', leave);
    table.addEventListener('pointerdown', press, true);
    table.addEventListener('change', changed);
    rows.clear();
    current = null;
  }

  function rowOf(p) {
    const tds = {};
    const check = h('ak-check', { class: 'small', label: `Select ${p.name}` });
    const tr = h('tr', { dataset: { id: String(p.id), ...(isValue(p) ? {} : { pinned: '' }) } },
      h('td', { class: 'xr-tick', tabindex: '-1' }, isValue(p) ? check : h('span', { class: 'xr-how' }, icon(p.source?.what === 'error' ? 'warn' : 'link'))),
      columns().map((c) => { tds[c.key] = h('td', { class: c.cls || null, tabindex: '-1', dataset: { key: c.key } }); return tds[c.key]; }));
    return { tr, tds, check: isValue(p) ? check : null, sign: '' };
  }

  /** The cells of the settings; the one under edit is left alone. */
  function drawRow(row, p) {
    const pid = String(p.id);
    for (const c of columns()) {
      const td = row.tds[c.key];
      if (c.key === 'value' || c.key === 'changed' || (editing?.pid === pid && editing.key === c.key)) continue;
      const k = `${pid}:${c.key}`;
      const bad = failed.get(k);
      const typed = bad ? bad.text : pending.get(k);
      const ed = editorOf(p, c.key);
      td.classList.toggle('xr-can', !!ed);
      delete td.dataset.value;
      let content;
      if (c.key === 'name') {
        content = h('span', { class: pid === marked ? 'xr-marked' : null, 'data-tip': p.name.length > 20 ? p.name : null }, typed ?? p.name);
        // The grid has one tab stop: the mark takes none of its own.
        if (storedIds().has(pid.toLowerCase())) content = h('span', { class: 'xr-named' }, content, storedMark({ tabindex: '-1' }));
      }
      else if (ed?.type === 'switch') {
        const on = typed === undefined ? ed.value : typed;
        content = h('ak-switch', { checked: on ? true : null, label: `Rules may write ${p.name}` });
        td.dataset.value = on ? '1' : '0';
      } else if (ed) {
        const words = cellWords(p, c.key, typed);
        content = c.key === 'topic' || c.key === 'path' || c.key === 'to' || c.key === 'node' || c.key === 'oid' ? h('span', { class: 'xr-topic', 'data-tip': words }, words) : h('span', {}, words);
      } else if (c.key === 'path' && isObject(p.kind) && p.mqtt?.paths?.length) {
        // One path for each field: read here, changed in "Edit…".
        const words = p.mqtt.paths.join(', ');
        content = h('span', { class: 'xr-topic', 'data-tip': words }, words);
      }
      const inside = td !== document.activeElement && td.contains(document.activeElement);
      fill(td, content, bad ? h('span', { class: 'xr-said', role: 'alert' }, bad.said) : null);
      if (inside) td.focus(); // its switch is a new one
      td.classList.toggle('xr-bad', !!bad);
    }
    paintLive(row, p);
  }

  /** Value and time, written only where they moved. */
  function paintLive(row, p) {
    if (!row.check) { // "Connected" as in the tree, "Last error" red when there is one
      const c = (xconnectorsList() || []).find((x) => String(x.id) === id);
      row.tr.dataset.tone = p.source?.what === 'error' ? (p.text ? 'bad' : '') : connectorTone(c);
      const stale = connectorsStale();
      if (stale) row.tr.firstChild.dataset.tip = stale; else delete row.tr.firstChild.dataset.tip;
    }
    const value = row.tds.value;
    const words = valueWords({ ...p, unit: '' });
    let span = value.firstChild;
    if (!span) value.append((span = h('span', { class: 'xr-ptv' })));
    if (span.textContent !== words) span.textContent = words;
    markOld(span, p); // dimmed, the reason as its tip
    if (words.length > 15 && !oldSays(p)) span.dataset.tip = words; // it may be cut
    value.dataset.value = String(isObject(p.kind) ? words : kindOf(p) === 'text' ? p.text || '' : p.value ?? '');
    // "Off" would say a mail server is down that has not been spoken to yet.
    if (!row.check && kind === 'email' && p.source?.what !== 'error') {
      const c = (xconnectorsList() || []).find((x) => String(x.id) === id);
      if (c?.enabled && !c.state) span.textContent = stateOf(c).word;
    }
    const stamp = p.changed ? when(p.changed, 'stamp') : '';
    const changed = row.tds.changed;
    if (changed.textContent !== stamp) changed.textContent = stamp;
    changed.dataset.value = String(Date.parse(p.changed) || '');
  }

  function paint() {
    if (!id || !kind) return;
    addBar.hidden = !xpointsList() || !!TABLES_OF[kind].fixed;
    if (!xpointsList()) {
      fill(host, xpointsError() ? h('ak-empty', { heading: xpointsError() }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
      return;
    }
    if (!table) build();
    if (host.firstChild !== table) fill(host, table);
    const list = pointsOf(id);
    const seen = new Set();
    const focused = table.contains(document.activeElement) ? document.activeElement : null;
    const kept = storedIds();
    for (const listed of list) {
      const pid = String(listed.id);
      if (Date.parse(listed.modified) >= Date.parse(latest.get(pid)?.modified)) latest.delete(pid); // the list has it now
      const p = latest.get(pid) || listed;
      seen.add(pid);
      let row = rows.get(pid);
      if (!row) {
        rows.set(pid, (row = rowOf(p)));
        // "Connected" and "Last error" stay on top whatever the sort.
        if (isValue(p)) body.append(row.tr);
        else body.insertBefore(row.tr, [...body.rows].find((tr) => tr.dataset.pinned === undefined) || null);
      }
      const sign = JSON.stringify([p.name, p.unit, p.kind, p[blockOf(comesBy(p))], pid === marked, kept.has(pid.toLowerCase())]);
      if (row.sign !== sign) { row.sign = sign; unsorted = true; drawRow(row, p); } else paintLive(row, listed);
      row.tr.hidden = !matches(p.name, term);
      if (row.tr.hidden) selected.delete(pid);
    }
    for (const [pid, row] of rows) {
      if (seen.has(pid)) continue;
      if (editing?.pid === pid) editing = null; // deleted elsewhere
      row.tr.remove();
      rows.delete(pid);
      latest.delete(pid);
      selected.delete(pid);
    }
    // Never under an edit: a row that moves loses its focus.
    if (unsorted && !editing) {
      unsorted = false;
      sortable(table, `xrules.cpoints.${kind}`);
      if (focused?.isConnected && document.activeElement !== focused) focused.focus();
    }
    const lastValue = list.some(isValue);
    const { finds } = TABLES_OF[kind];
    find.hidden = !finds;
    // Written only when it changes: a press whose target is replaced gets no click.
    if (finds && find.textContent !== finds.label) fill(find, icon('search'), finds.label);
    addTen.hidden = !!finds && !lastValue;
    addOne.disabled = addTen.disabled = busy;
    if (!current?.isConnected || current.closest('tr').hidden) roving(valueRows()[0]?.cells[1] || visible()[0]?.cells[1]);
    markRows();
    const row = seek ? rows.get(marked) : null;
    if (row) { seek = false; row.tr.scrollIntoView({ block: 'nearest' }); }
    if (toOpen && rows.has(toOpen) && !editing) {
      const pid = toOpen;
      toOpen = '';
      open(pid, 'name');
      rows.get(pid).tr.scrollIntoView({ block: 'nearest' });
    }
  }

  function markRows() {
    for (const [pid, row] of rows) {
      const on = selected.has(pid);
      row.tr.classList.toggle('picked', on);
      row.tr.setAttribute('aria-selected', String(on));
      if (row.check) row.check.checked = on;
    }
    const values = valueRows();
    all.checked = values.length > 0 && values.every((tr) => selected.has(tr.dataset.id));
    paintChosen();
    // The grid has one tab stop: the arrows go on from there.
    for (const b of body.querySelectorAll('ak-check, ak-switch')) b.tabIndex = -1;
  }

  /** What can be done to the ticked rows, in place of the buttons for new ones. */
  function paintChosen() {
    const list = [...selected].filter((pid) => rows.has(pid));
    const does = list.length ? actions(list) : [];
    const sign = `${list}|${does.map((a) => a.label)}`;
    addBar.classList.toggle('choosing', list.length > 0);
    chosen.hidden = !list.length;
    if (sign === chosenSign) return; // the buttons are kept: one of them may have the focus
    chosenSign = sign;
    fill(chosen, list.length ? h('span', { class: 'sec' }, `${list.length} selected`) : null,
      does.map((a) => h('button', { class: a.danger ? 'pill small danger' : 'pill small', type: 'button', onclick: a.run }, icon(a.icon), a.label)));
  }

  function roving(td) {
    if (!td) return;
    if (current) current.tabIndex = -1;
    current = td;
    td.tabIndex = 0;
  }

  // ---------- editing

  /** Turns a cell into its control; a switch is one already. */
  function open(pid, key) {
    if (editing) {
      if (editing.pid === pid && editing.key === key) return;
      if (!commit()) park();
    }
    const row = rows.get(pid);
    const p = now(pid);
    const ed = p && editorOf(p, key);
    const td = row?.tds[key];
    if (!ed || !td) return;
    roving(td);
    if (ed.type === 'switch') { td.focus(); return; }
    const bad = failed.get(`${pid}:${key}`);
    const text = bad?.text ?? pending.get(`${pid}:${key}`) ?? ed.value;
    const more = { 'aria-label': `${columns().find((c) => c.key === key).label} of ${p.name}` };
    const control = ed.type === 'select'
      ? h('ak-select', { ...more, value: String(text) }, ed.options.map(([v, words]) => h('option', { value: v }, words)))
      : h('ak-field', { ...more, value: String(text), maxlength: ed.most ? String(ed.most) : null, inputmode: ed.type === 'number' ? 'decimal' : null, error: bad?.said || null });
    editing = { pid, key, td, control, from: String(text), bad: !!bad };
    td.classList.remove('xr-bad');
    fill(td, control);
    if (ed.type === 'select') { control.button.focus(); control.open(); } else { control.focus(); control.select(); }
    if (key === 'to') editing.unsuggest = suggest(control, () => sendTopics(now(pid)?.mqtt?.topic, seenTopics(id)), taken);
  }

  /** What was chosen from a list is stored at once. */
  function taken() {
    const { td } = editing;
    if (!commit()) return;
    td.focus();
    paint();
  }

  /** Takes the control away and draws the cell again. */
  function close() {
    const ed = editing;
    if (!ed) return;
    editing = null;
    ed.unsuggest?.();
    const row = rows.get(ed.pid);
    const p = now(ed.pid);
    if (row && p) drawRow(row, p);
  }

  /** Keeps what is in the control and sends it. False where it is wrong: said at the field, which stays. */
  function commit() {
    const ed = editing;
    if (!ed) return true;
    const { pid, key, control } = ed;
    const k = `${pid}:${key}`;
    const text = String(control.value ?? '');
    const p = now(pid);
    if (p && (text !== ed.from || ed.bad || pending.has(k))) {
      const c = cellChange(p, key, text);
      if (c.said) { control.error = c.said; return false; }
      save(pid, key, text);
    } else failed.delete(k);
    close();
    return true;
  }

  /** A wrong value that is left for another cell stays in its own, with the sentence. */
  function park() {
    const { pid, key, control } = editing;
    failed.set(`${pid}:${key}`, { text: String(control.value ?? ''), said: control.error });
    close();
  }

  function cancel() {
    const { pid, key, td } = editing;
    failed.delete(`${pid}:${key}`);
    close();
    td.focus();
    paint();
  }

  /** Sends one cell after what the row has on its way, with the `modified` of the last answer. */
  function save(pid, key, value) {
    const of = id;
    const k = `${pid}:${key}`;
    const name = now(pid)?.name;
    failed.delete(k);
    pending.set(k, value);
    const run = async () => {
      const p = stored(of, pid);
      const c = p && cellChange(p, key, value);
      let said = c ? c.said : 'This data point is gone.';
      if (c?.changed) {
        try { latest.set(pid, await put(`connectors/${of}/points/${pid}`, { ...c.body, modified: p.modified })); } catch (e) { said = e.message; }
      }
      if (pending.get(k) === value) pending.delete(k);
      if (said && !pending.has(k)) refused(of, pid, key, value, said, name); // else another value is on its way already
      await loadPoints(); // a later reading may have taken its place, so `latest` stays until the list has it
      if (of === id) redraw(pid);
    };
    queues.set(pid, (queues.get(pid) || Promise.resolve()).then(run));
    redraw(pid);
  }

  function redraw(pid) {
    const row = rows.get(pid);
    const p = now(pid);
    if (row && p) { row.sign = ''; paint(); }
  }

  function refused(of, pid, key, text, said, name) {
    if (of !== id) { toast(`${name}: ${said}`, { kind: 'bad' }); return; }
    failed.set(`${pid}:${key}`, { text, said });
    redraw(pid);
    // Opened again with what was typed, where the focus is still on that cell.
    if (!editing && key !== 'writable' && document.activeElement === rows.get(pid)?.tds[key]) open(pid, key);
  }

  function leave(e) {
    const ed = editing;
    if (!ed || !ed.td.contains(e.target)) return;
    const look = () => {
      if (editing !== ed || ed.td.contains(document.activeElement)) return;
      // Not between press and release: what was pressed would be drawn anew, and its click lost.
      if (pressed) { window.addEventListener('pointerup', () => setTimeout(look, 0), { once: true }); return; }
      commit();
      paint();
    };
    setTimeout(look, 0);
  }

  function press() {
    if (pressed) return;
    pressed = true;
    const over = () => {
      pressed = false;
      for (const name of ['pointerup', 'pointercancel']) window.removeEventListener(name, over, true);
    };
    for (const name of ['pointerup', 'pointercancel']) window.addEventListener(name, over, true);
  }

  function changed(e) {
    const tr = e.target.closest('tr');
    if (e.target.matches('ak-switch')) save(tr.dataset.id, 'writable', !!e.target.checked);
    else if (editing && e.target === editing.control && e.target.matches('ak-select')) taken();
  }

  /** The next cell that can be edited, `by` 1 or -1, over the rows as they are shown. */
  function step(pid, key, by) {
    const cells = valueRows().flatMap((tr) => columns().filter((c) => !READ_ONLY.has(c.key) && editorOf(now(tr.dataset.id), c.key)).map((c) => ({ pid: tr.dataset.id, key: c.key })));
    const at = cells.findIndex((c) => c.pid === pid && c.key === key);
    return at < 0 ? null : cells[at + by];
  }

  // ---------- keys, presses and the menu

  function choose(tr, e) {
    if (tr.dataset.pinned !== undefined) return;
    const pid = tr.dataset.id;
    const shown = valueRows().map((x) => x.dataset.id);
    if (e.shiftKey && shown.includes(anchor)) {
      const [a, b] = [shown.indexOf(anchor), shown.indexOf(pid)].sort((m, n) => m - n);
      for (const x of shown.slice(a, b + 1)) selected.add(x);
    } else {
      if (selected.has(pid)) selected.delete(pid); else selected.add(pid);
      anchor = pid;
    }
    markRows();
  }

  function clickModified(e) {
    const tr = e.target.closest('tbody tr');
    if (!tr || !(e.shiftKey || e.ctrlKey || e.metaKey) || editing?.td.contains(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    if (editing && !commit()) park();
    choose(tr, e);
  }

  function click(e) {
    const td = e.target.closest('tbody td');
    if (!td || editing?.td === td || e.target.closest('.xr-stored')) return;
    const tr = td.parentElement;
    if (td.classList.contains('xr-tick')) {
      if (e.target.closest('ak-check')) { // it has flipped itself
        if (e.target.closest('ak-check').checked) selected.add(tr.dataset.id); else selected.delete(tr.dataset.id);
        anchor = tr.dataset.id;
        markRows();
      } else choose(tr, {});
      return;
    }
    if (tr.dataset.pinned === undefined && !e.target.closest('ak-switch')) open(tr.dataset.id, td.dataset.key);
  }

  function keys(e) {
    if (e.defaultPrevented) return; // the list of a select took it
    if ((e.key === 'Enter' || e.key === ' ') && e.target.closest('.xr-stored')) return; // the mark is pressed
    if (editing?.td.contains(e.target)) {
      const { pid, key, td, control } = editing;
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); cancel(); }
      else if (e.key === 'Enter' && !control.matches('ak-select')) { e.preventDefault(); if (commit()) { td.focus(); paint(); } }
      else if (e.key === 'Tab') {
        const next = step(pid, key, e.shiftKey ? -1 : 1);
        e.preventDefault(); // the field is gone before the browser would move on from it
        if (!commit()) return;
        if (next) open(next.pid, next.key); else { td.focus(); paint(); }
      }
      return;
    }
    const td = e.target.closest('tbody td');
    if (!td) return;
    const tr = td.parentElement;
    const pid = tr.dataset.id;
    const key = td.dataset.key;
    const shown = visible();
    const at = shown.indexOf(tr);
    const move = { ArrowUp: [at - 1, td.cellIndex], ArrowDown: [at + 1, td.cellIndex], ArrowLeft: [at, td.cellIndex - 1], ArrowRight: [at, td.cellIndex + 1], Home: [at, 0], End: [at, tr.cells.length - 1] }[e.key];
    const flip = () => td.querySelector('ak-switch')?.click();
    if (move) {
      const next = shown[move[0]]?.cells[move[1]];
      if (next) { roving(next); next.focus(); if (e.shiftKey && move[0] !== at) choose(shown[move[0]], e); }
    } else if ((e.key === 'Enter' || e.key === 'F2') && tr.dataset.pinned === undefined) {
      if (td.querySelector('ak-switch')) flip(); else if (key) open(pid, key);
    } else if (e.key === ' ') {
      if (td.querySelector('ak-switch')) flip(); else choose(tr, {});
    } else if (e.key === 'Tab' && td.querySelector('ak-switch')) {
      const next = step(pid, key, e.shiftKey ? -1 : 1);
      if (!next) return;
      open(next.pid, next.key);
    } else if (e.key === 'Delete') {
      if (selected.size) remove([...selected]); else if (tr.dataset.pinned === undefined) remove([pid]);
    } else if (e.key === 'Escape' && selected.size) {
      selected.clear();
      markRows();
    } else if (isMenuKey(e)) {
      const b = td.getBoundingClientRect();
      menu(pid, b.left, b.bottom);
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }

  function context(e) {
    const tr = e.target.closest('tbody tr');
    if (!tr || tr.dataset.pinned !== undefined || editing?.td.contains(e.target)) return; // a field keeps the browser's menu
    e.preventDefault();
    menu(tr.dataset.id, e.clientX, e.clientY);
  }

  function menu(pid, x, y) {
    if (!rows.get(pid)?.check) return;
    if (!selected.has(pid) && selected.size) { selected.clear(); markRows(); } // the menu is about what was pressed
    const list = selected.has(pid) && selected.size > 1 ? [...selected] : [pid];
    menuAt(x, y, actions(list), list.length === 1 ? now(pid).name : `${list.length} selected`);
  }

  /** What is done to these rows, for their menu and the buttons below the table. */
  function actions(list) {
    const [pid] = list;
    if (list.length === 1) {
      return [
        { label: 'Edit…', icon: 'edit', run: () => edit(pid) },
        { label: 'Duplicate', icon: 'copy', run: () => add(1, pid) },
        { label: 'Delete…', icon: 'trash', danger: true, run: () => remove(list) },
      ];
    }
    const fits = (key) => list.some((i) => editorOf(now(i), key));
    return [
      ...TABLES_OF[kind].many.filter(([key]) => fits(key)).map(([key, label, ask]) => ({ label, icon: 'tune', run: () => setMany(list, key, ask) })),
      { label: 'Delete…', icon: 'trash', danger: true, run: () => remove(list) },
    ];
  }

  // ---------- several at once, and new ones

  /** What is on its way is stored first, so that `modified` is the current one. */
  const settled = () => Promise.all([...queues.values()]);

  /** What was typed into these cells and refused says nothing once another value was stored. */
  function forget(pid, keys) {
    for (const key of keys) failed.delete(`${pid}:${key}`);
    redraw(pid);
  }

  async function edit(pid) {
    const of = id;
    if (editing && !commit()) park();
    await settled();
    const p = of === id && now(pid);
    if (!p) return;
    await editConnectorPoint(of, p);
    if (of === id && now(pid) && now(pid).modified !== p.modified) forget(pid, columns().map((c) => c.key));
  }

  async function setMany(list, key, ask) {
    const of = id;
    const control = ask();
    await formDialog({ title: control.getAttribute('label'), body: [control], primary: { label: 'Set', run: async () => {
      await settled();
      const change = [];
      for (const pid of list) {
        const p = stored(of, pid);
        if (!p || !editorOf(p, key)) continue;
        const c = cellChange(p, key, String(control.value ?? ''));
        if (c.said) throw new Error(`“${p.name}”: ${c.said}`);
        if (c.changed) change.push({ id: p.id, modified: p.modified, ...c.body });
      }
      if (!change.length) return;
      await post(`connectors/${of}/points/many`, { change });
      await loadPoints();
      if (of === id) for (const { id: pid } of change) forget(String(pid), [key]);
    } } });
  }

  async function remove(list) {
    const of = id;
    if (editing && !commit()) park();
    await settled();
    const points = list.map((pid) => pointsOf(of).find((p) => String(p.id) === pid)).filter(Boolean);
    if (!points.length) return;
    if (points.length === 1) { await removePoint(points[0]); return; }
    let shown = [];
    const ok = await confirmDialog('Their values are lost.', { title: `Delete ${points.length} data points?`, ok: 'Delete', danger: true, run: async () => {
      shown = (await post(`connectors/${of}/points/many`, { remove: points.map((p) => p.id) }))?.shown || [];
      await loadPoints();
    } });
    if (ok) toast(`Deleted ${points.length} data points${shown.length ? `. They were shown on: ${shown.join(', ')}.` : ''}`);
  }

  /** `count` rows copied from the one of the id `from`, else from the last one shown. */
  async function add(count, from = null) {
    if (busy || !id) return;
    const of = id;
    if (editing && !commit()) park();
    busy = true;
    paint();
    try {
      await settled();
      if (of !== id) return;
      const own = pointsOf(of);
      const shown = valueRows();
      const listed = shown.length ? shown : [...body.rows].filter((tr) => tr.dataset.pinned === undefined);
      const last = (from && now(from)) || (listed.length ? now(listed[listed.length - 1].dataset.id) : null);
      // The first one of a broker, an OPC UA server or an SNMP device has nothing to copy.
      if (!last && TABLES_OF[kind].finds) { await TABLES_OF[kind].finds.open(of, () => pointsOf(of)); return; }
      const made = newRows(last, own, count);
      if (made.said) { toast(made.said, { kind: 'bad' }); return; }
      const answer = await post(`connectors/${of}/points/many`, { add: made.add });
      await loadPoints();
      if (of !== id) return;
      term = '';
      search.value = '';
      toOpen = String(answer.points[0].id);
    } catch (e) {
      toast(e.message, { kind: 'bad' });
    } finally {
      busy = false;
      paint();
    }
  }

  /** The table is left: a value that could not be stored is said, it is not kept. */
  function giveUp() {
    if (editing && !commit()) park();
    for (const [k, { said }] of failed) toast(`${now(k.split(':')[0])?.name || 'Data point'}: ${said}`, { kind: 'bad' });
    failed.clear();
    toOpen = '';
  }

  const unmarked = whenXStorageChange(paint); // a row whose mark moved is drawn anew
  return {
    el: box,
    /** The search field, which the page puts above the table. */
    search,
    paint,
    /** Shows the points of a connector, one marked or none; '' keeps what was typed and shows none. */
    show(of, its, point = '') {
      if (of !== id || its !== kind) {
        if (id) giveUp();
        id = of;
        kind = its;
        table = null;
        term = '';
        search.value = '';
        editing = null;
        anchor = '';
        for (const state of [selected, queues, latest, pending, failed]) state.clear();
        fill(host);
      }
      marked = point;
      seek = !!point;
      if (point && term) { term = ''; search.value = ''; } // the one that is opened is not left out by the search
      paint();
    },
    stop() {
      unmarked();
      if (id) giveUp();
      id = '';
    },
  };
}
