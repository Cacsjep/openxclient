// XRules, the page of the rule engine, for administrators: the canvas of the rule chosen in the tree (xcanvas.js)
// with the settings of the selected node (xnode.js), below it the events that come in and the runs of the rules
// (xbottom.js). The keys: `xrules` the start, `xrules/<id>` a rule, `xrules/new` one not stored yet (`xrules/add` and
// `xrules/copy/<id>`, a copy of a rule, become it), `xrules/points` the data points (xpoints.js), `xrules/points/<id>` the same
// with one marked; the page stays from one to the other (`move`). A socket (`/api/xrules/live`) says what
// happens while it is open. A rule is edited as a draft and stored by Save; on and off are written at once.
import { h, fill, icon, toast, when, kept, keep, byNameOf, plural, spread, dated } from './util.js';
import { post, put, socketUrl } from './api.js';
import { go, rekey } from './nav.js';
import { menuAt, confirmDialog, unsavedDialog, divider, closeDialogs } from './ui.js';
import { xrulesList, xrulesError, loadXRules, whenXRulesChange, whenRuleWritten, beingDeleted, switchRule, deleteRule, ruleCopy, freeName, NAME_AT_MOST } from './xstore.js';
import { ruleCanvas } from './xcanvas.js';
import { liveStatus, runStatus, runNodes, canonical, copyOf } from './xwords.js';
import { nodePanel, describe, titleOf, learnNames, usePoints, pointSays } from './xnode.js';
import { feedPanel, runsPanel } from './xbottom.js';
import { pointsView, editPoint } from './xpoints.js';

const SPLIT = 'oxc.xrules.split'; // the share of the height the rules take, in per cent
const PANEL = 'oxc.xrules.panel'; // the width of the panel at the right of a rule, in px; 0: its least

export function xrulesPage(main, { chrome, param }) {
  chrome({ title: 'XRules', icon: 'flow' });
  let gone = false;
  let rules = xrulesList() || [];
  let wanted = null; // the id of the rule the key names, until the list has it
  let copying = false; // it is a copy of that rule that is wanted
  let offered = ''; // whose button is in the cut-out: 'rule', 'point' or none
  let pending = null; // a run to show once its rule is open
  let base = null; // the open rule as stored, null while it is new
  let draft = null; // the open rule as it is edited
  let points = [];
  let section = 'rules'; // or 'points'
  let selected = null; // id of the selected node
  let saving = false;
  let switching = false;
  let banner = null; // { text, load }
  let status = null; // the last status of the open rule, from the socket
  let replay = null; // a row of the log that is shown on the canvas
  let panel = null; // the panel of the selected node
  let fresh = 0; // numbers the rules that are not stored yet
  let blank = null; // what "New rule" made: while the draft is that, leaving it loses nothing
  const lastRun = new Map(); // rule id → its newest row

  // ---------- the elements

  const nameField = h('ak-field', { class: 'xr-name', 'aria-label': 'Name of the rule', maxlength: String(NAME_AT_MOST) });
  nameField.addEventListener('input', () => { if (!draft) return; draft.name = String(nameField.value || ''); changedByHand(); });
  const onSwitch = h('ak-switch', { 'aria-label': 'Rule on' });
  onSwitch.addEventListener('change', () => { if (draft) setEnabled(draft, !!onSwitch.checked); });
  const onWord = h('span', { class: 'sec' });
  const button = (label, run, more = {}) => h('button', { class: 'pill small', type: 'button', onclick: run, ...more }, label);
  const under = (e) => { const r = e.currentTarget.getBoundingClientRect(); return [r.left, r.bottom + 4]; };
  // The tools of the canvas float in it, in the look of those of a map.
  const tool = (label, drawing, run) => h('button', { type: 'button', class: 'mp-tb', 'aria-label': label, 'data-tip': label, onclick: run }, drawing);
  const addButton = tool('Add a node', icon('plus'), () => canvas.openAdd());
  const tidyButton = h('button', { type: 'button', class: 'mp-tb xr-word', onclick: () => canvas.tidy() }, 'Tidy up');
  const undoButton = tool('Undo', icon('undo'), () => canvas.undo());
  const redoButton = tool('Redo', icon('undo', 'i xr-mirrored'), () => canvas.redo());
  const tools = h('div', { class: 'xr-tools', role: 'toolbar', 'aria-label': 'Canvas tools' }, addButton, tidyButton, undoButton, redoButton);
  const testButton = button('Test', (e) => testMenu(...under(e)));
  const saveButton = h('button', { class: 'pill primary small', type: 'button', onclick: () => save() }, 'Save');
  const deleteButton = button([icon('trash'), 'Delete…'], () => remove(), { class: 'pill small danger' });
  const toolbar = h('div', { class: 'xr-bar' }, nameField, h('span', { class: 'xr-onoff' }, onSwitch, onWord), h('span', { class: 'grow' }),
    testButton, saveButton, deleteButton);
  const bannerBox = h('div', {});
  const replayBar = h('div', { class: 'xr-replay', role: 'status', hidden: true });

  const canvas = ruleCanvas({
    rule: { nodes: [], wires: [] },
    describe,
    onChange: (rule) => {
      if (!draft) return;
      draft.nodes = rule.nodes;
      draft.wires = rule.wires;
      endReplay();
      changedByHand();
    },
    onSelect: (node, more) => {
      selected = node?.id || null;
      paintPanel();
      if (more.enter) panel?.focus();
    },
    press: (id) => press(id),
    pressBlocked: () => pressBlocked(),
    // Of a stored rule, a node that starts it is tried from its menu as from "Test".
    nodeEntries: (node) => (stored() && isStart(node) ? [testEntry(node, draft.id)] : []),
  });
  const stage = h('div', { class: 'xr-stage' }, canvas.el, replayBar, tools);
  const editor = h('div', { class: 'xr-editor' }, toolbar, bannerBox);
  const panelBox = h('aside', { class: 'xr-side', 'aria-label': 'Settings' });
  const empty = h('div', { class: 'xr-empty' }, h('p', {}, 'A rule does something when events come.'));
  // The panel can be dragged wider; its least and its most are the style's (app.css), also when the window gets narrower.
  const widthHandle = h('div', { class: 'resizer', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': 'Width of the panel', tabindex: '0' });
  const panelWidth = () => panelBox.getBoundingClientRect().width;
  const setWidth = (px) => {
    panelBox.style.setProperty('--xr-wide', `${Math.round(px)}px`);
    keep(PANEL, Math.round(panelWidth()));
  };
  if (Number(kept(PANEL))) panelBox.style.setProperty('--xr-wide', `${Number(kept(PANEL))}px`);
  divider(widthHandle, {
    move: (e) => setWidth(panelBox.getBoundingClientRect().right - e.clientX),
    step: (by) => setWidth(panelWidth() - by), // the panel is at the right: → makes it narrower
    reset: () => { panelBox.style.removeProperty('--xr-wide'); keep(PANEL, 0); },
  });
  editor.append(h('div', { class: 'xr-main' }, stage, widthHandle, panelBox));

  const pointList = pointsView({ told: (list) => { points = list; usePoints(list); renamed(); if (selected) paintPanel(); } });
  const feed = feedPanel({ use: useEvent });
  const runs = runsPanel({
    rule: () => (draft && base ? base : null),
    rules: () => rules,
    show: (row) => (row ? startReplay(row) : endReplay()),
    open: openRun,
    told: (rows) => { for (const r of rows) if (!lastRun.has(r.rule) || lastRun.get(r.rule).id < r.id) lastRun.set(r.rule, r); if (!selected) paintPanel(); },
    emptied: () => { lastRun.clear(); endReplay(); if (!selected) paintPanel(true); },
  });

  const top = h('div', { class: 'xr-top' });
  const handle = h('div', { class: 'xr-split', role: 'separator', 'aria-orientation': 'horizontal', 'aria-label': 'Height of the rules', tabindex: '0' });
  const bottom = h('div', { class: 'xr-bottom' }, feed.el, runs.el);
  const page = h('div', { class: 'xr-page' }, top, handle, bottom);
  fill(main, page);

  // ---------- the height of the two halves

  let share = Math.min(90, Math.max(40, Number(kept(SPLIT, '80')) || 80));
  const setShare = (next, remember = true) => {
    share = Math.min(90, Math.max(40, Math.round(next)));
    top.style.flexBasis = `${share}%`;
    handle.setAttribute('aria-valuenow', String(share));
    if (remember) keep(SPLIT, share);
  };
  setShare(share, false);
  divider(handle, { move: (e) => { const r = page.getBoundingClientRect(); setShare(((e.clientY - r.top) / r.height) * 100); }, reset: () => setShare(80) });
  handle.addEventListener('keydown', (e) => {
    const by = { ArrowUp: -3, ArrowDown: 3 }[e.key];
    if (by) { e.preventDefault(); setShare(share + by); }
  });

  // ---------- the draft

  /** Whether Save has something to store. */
  const unsaved = () => !!draft && (!base || canonical(draft) !== canonical(base));
  /** Whether leaving would lose something: a new rule as "New rule" made it would not. */
  const dirty = () => unsaved() && (!!base || canonical(draft) !== blank);
  const stored = () => !!base;
  const blocked = () => (!stored() || unsaved() ? 'Save the rule first.' : '');
  /** A press is a real run: the rule is also switched on for it. */
  const pressBlocked = () => blocked() || (draft?.enabled ? '' : 'Switch the rule on first.');

  /** A name arrived: the nodes are written again. */
  function renamed() {
    if (gone || !draft) return;
    canvas.repaint();
    if (replay) canvas.setStatus(runStatus(replay, point));
    else paintLive();
  }
  const learn = () => learnNames(draft.nodes, renamed);
  const point = (id) => pointSays(draft?.nodes.find((n) => n.id === id));

  /** The panel of a node is done with: a picker of it that answers later changes nothing. */
  function dropPanel() {
    panel?.end();
    panel = null;
  }

  /** Takes a rule into the editor: `rule` as stored (with `isNew` false) or a new one. */
  function take(rule, isNew = false) {
    dropPanel();
    base = isNew ? null : rule;
    draft = copyOf(rule);
    blank = null;
    selected = null;
    banner = null;
    status = null;
    replay = null;
    canvas.setRule(draft, { same: false });
    watch();
    runs.ruleChanged();
    paint();
    learn();
  }

  function none() {
    dropPanel();
    base = null;
    draft = null;
    selected = null;
    banner = null;
    status = null;
    replay = null;
    watch();
    runs.ruleChanged();
    paint();
  }

  function changedByHand() {
    paintToolbar();
    learn();
    if (!selected) paintPanel(true);
    else panel?.refresh();
  }

  /** Whether the open rule may be left for a new one or a copy: saved, thrown away, or nothing to lose. */
  async function leave() {
    if (!dirty()) return true;
    const how = await unsavedDialog(true);
    if (gone || !how) return false;
    if (how === 'save') return save();
    if (!base) none(); else take(base);
    return true;
  }

  /** A rule that is not stored yet, with one "Event" node, switched on (owner's rule: a rule that is made is meant to run). */
  function start(node) {
    fresh += 1;
    section = 'rules';
    wanted = null;
    take({ id: `new-${fresh}`, name: freeName('New rule', rules), enabled: true, nodes: [{ id: 'n1', kind: 'event', x: 40, y: 60, group: '', event: '', sources: [], ...node }], wires: [] }, true);
    if (!node) blank = canonical(draft);
    nameField.querySelector('input')?.select();
  }

  async function newRule(node) {
    if (!(await leave()) || gone) return;
    start(node);
    rekey('xrules/new');
  }

  /** Takes a copy of `rule` into the editor. */
  function takeCopy(rule) {
    fresh += 1;
    take({ ...ruleCopy(rule, rules), id: `new-${fresh}` }, true);
    rekey('xrules/new');
  }

  async function remove() {
    if (!draft) return;
    if (base) { await deleteRule(base); return; } // `written` hears it
    const was = draft;
    if (!(await confirmDialog('It was never saved.', { title: 'Discard this rule?', ok: 'Discard', danger: true })) || gone || draft !== was) return;
    none();
    go('xrules');
  }

  /** A rule was switched on or off (`now`, as stored) or deleted (null), here or from the tree. */
  function written(id, now) {
    if (!now) {
      rules = rules.filter((r) => r.id !== id);
      if (draft?.id === id) { none(); go('xrules'); }
      return;
    }
    rules = rules.map((r) => (r.id === id ? now : r));
    if (base && draft?.id === id) {
      base = now;
      draft.enabled = now.enabled;
      draft.modified = now.modified;
      paint();
    }
  }

  /** Shows what a key of the page names; the shell has asked about unsaved changes before. */
  function move(at) {
    closeDialogs(); // a menu or a picker of the rule that was shown
    show(at);
  }

  function show(at) {
    // `add` is "New rule" of the tree: a key of its own, so that a changed new rule is asked about first.
    if (at === 'new' || at === 'add') { pointList.mark(''); start(); rekey('xrules/new'); return; }
    const [head, id = ''] = String(at || '').split('/');
    section = head === 'points' ? 'points' : 'rules';
    copying = head === 'copy';
    wanted = section === 'points' ? null : (copying ? id : head) || null;
    if (draft) none(); else paint();
    pointList.mark(section === 'points' ? id : '');
    if (section === 'points') pointList.load();
    openWanted();
  }

  function openWanted() {
    if (!wanted) return;
    const now = rules.find((r) => r.id === wanted);
    if (!now) return;
    wanted = null;
    if (copying) { takeCopy(now); return; }
    take(now);
    if (pending?.rule === now.id) startReplay(pending);
    pending = null;
  }

  /** A node a rule starts at, which is what can be tried. */
  const isStart = (n) => ['event', 'time', 'hook', 'modbus', 'button'].includes(n.kind);

  const body = (rule) => {
    const { name, enabled, nodes, wires, modified, id } = rule;
    return base ? { id, name: name.trim(), enabled, modified, nodes, wires } : { name: name.trim(), enabled, nodes, wires };
  };

  async function save() {
    if (!draft || saving) return false;
    if (!unsaved()) return true;
    const sent = canonical(draft);
    const wasNew = !base;
    const id = draft.id;
    saving = true;
    paintToolbar();
    try {
      const r = await (wasNew ? post('xrules', body(draft)) : put(`xrules/${id}`, body(draft)));
      if (gone) return true;
      rules = [...rules.filter((x) => x.id !== r.id), r].sort(byNameOf);
      if (draft && draft.id === id) {
        const untouched = canonical(draft) === sent;
        base = r;
        banner = null;
        if (untouched) draft = copyOf(r);
        else {
          draft.id = r.id;
          draft.modified = r.modified;
          // Changed while it was saved: a new address that was asked for is made, not asked again.
          for (const n of draft.nodes) if (n.key === 'new') n.key = r.nodes.find((x) => x.id === n.id)?.key || '';
        }
        // The same rule to the canvas, also where the service has given it its id.
        if (untouched || wasNew) canvas.setRule(draft, { same: true });
        if (wasNew) { watch(); runs.ruleChanged(); rekey(`xrules/${r.id}`); }
        // The service made the address of a hook and keeps the secrets: the panel says so.
        if (['hook', 'http'].includes(draft.nodes.find((n) => n.id === selected)?.kind)) paintPanel();
        status = null;
        canvas.setStatus({});
      }
      return true;
    } catch (e) {
      if (gone) return false;
      if (e.status === 409) conflict(e.message); else toast(e.message, { kind: 'bad' });
      return false;
    } finally {
      saving = false;
      if (!gone) paint();
      loadXRules();
    }
  }

  /** On and off are written at once, onto the rule as stored; of a new rule it is part of the draft. */
  async function setEnabled(rule, on) {
    if (rule === draft && !base) { draft.enabled = on; changedByHand(); return; }
    if (switching) return;
    const was = rules.find((r) => r.id === rule.id) || (base?.id === rule.id ? base : null);
    if (!was) return;
    switching = true;
    try {
      await switchRule(was, on);
    } catch (e) {
      if (!gone) toast(e.message, { kind: 'bad' });
    } finally {
      switching = false;
      if (!gone) paint();
      loadXRules();
    }
  }

  function conflict(text) {
    banner = { text, load: () => { const now = rules.find((r) => r.id === draft.id); if (now) take(now); } };
    paintBanner();
    loadXRules();
  }

  // ---------- the list of rules, as xstore.js has it

  function listed() {
    // A list that could not be read says nothing about the rules: what the page has stays.
    if (xrulesError()) { openWanted(); paint(); return; }
    rules = xrulesList() || [];
    if (wanted && xrulesList() && !rules.some((r) => r.id === wanted)) {
      wanted = null;
      toast('This rule no longer exists', { kind: 'bad' });
      go('xrules');
      return;
    }
    openWanted();
    follow();
    paint();
  }

  /** What the list says now about the open rule; what the user is editing is never thrown away. */
  function follow() {
    if (!draft || !base || saving || switching || beingDeleted(draft.id)) return;
    const now = rules.find((r) => r.id === draft.id);
    if (!now) {
      if (!dirty()) { none(); go('xrules'); return; }
      base = null;
      fresh += 1;
      draft.id = `new-${fresh}`;
      delete draft.modified;
      canvas.setRule(draft, { same: true });
      banner = { text: 'This rule was deleted by somebody else. Save makes it again.' };
      watch();
      rekey('xrules/new');
      return;
    }
    if (now.modified === base.modified) return;
    if (!dirty()) {
      base = now;
      draft = copyOf(now);
      canvas.setRule(draft, { same: true });
      canvas.forget(); // the steps before would take back what somebody else saved
      if (selected && !draft.nodes.some((n) => n.id === selected)) { canvas.select(null); selected = null; }
      paintPanel();
      learn();
      return;
    }
    banner = { text: 'This rule was changed by somebody else.', load: () => take(now) };
  }

  // ---------- the editor

  /** The button of the cut-out: a new rule on the start, a new data point beside the data points. */
  function offer() {
    const what = section === 'points' ? 'point' : !draft && !wanted && xrulesList() ? 'rule' : '';
    if (what === offered) return;
    offered = what;
    const add = (label, run) => h('button', { class: 'pill primary', type: 'button', onclick: run }, label);
    chrome({ title: 'XRules', icon: 'flow', actions: what === 'point' ? [pointList.finder(), add('New data point', () => editPoint(null))] : what ? [add('New rule', () => newRule())] : [] });
  }

  function paintWork() {
    offer();
    page.classList.toggle('xr-alone', section === 'points'); // the table has the whole height
    // The start shows only where the key names no rule.
    const what = section === 'points' ? pointList.el : draft ? editor : !wanted && xrulesList() ? empty : xrulesError() ? h('p', { class: 'bad xr-none' }, xrulesError()) : h('p', { class: 'sec xr-none' }, 'Reading');
    if (top.firstChild !== what || top.childElementCount !== 1) fill(top, what);
  }

  function paintToolbar() {
    if (!draft) return;
    if (document.activeElement !== nameField.querySelector('input') && String(nameField.value ?? '') !== draft.name) nameField.value = draft.name;
    onSwitch.checked = !!draft.enabled;
    onWord.textContent = draft.enabled ? 'On' : 'Off';
    saveButton.disabled = saving || !unsaved();
    undoButton.disabled = !canvas.canUndo();
    redoButton.disabled = !canvas.canRedo();
    testButton.disabled = !draft.nodes.some(isStart);
    canvas.paintPress();
  }

  function paintBanner() {
    fill(bannerBox, banner ? h('ak-banner', { kind: 'warn' }, h('span', {}, banner.text), banner.load ? [' ', h('button', { class: 'pill tiny', type: 'button', onclick: () => { const l = banner.load; banner = null; l(); paint(); } }, 'Load it')] : null) : null);
  }

  /** The panel at the right: the selected node, or the rule. `keepRule` leaves a panel of the rule with the focus. */
  function paintPanel(keepRule = false) {
    dropPanel();
    if (!draft) return;
    const node = draft.nodes.find((n) => n.id === selected);
    if (node) {
      panel = nodePanel(node, {
        node: (id) => canvas.getRule().nodes.find((n) => n.id === id),
        stored: (id) => base?.nodes.find((n) => n.id === id),
        update: (n) => canvas.update(n),
        points: () => points,
        nodes: () => canvas.getRule().nodes,
        test: (id, act) => test(id, act),
        runNow,
        readNow: (id) => post(`xrules/${draft.id}/read`, { node: id }),
        press,
        blocked,
        pressBlocked,
      });
      fill(panelBox, panel.el);
      return;
    }
    if (keepRule && panelBox.contains(document.activeElement)) return;
    const run = base && lastRun.get(base.id);
    fill(panelBox, h('div', { class: 'xr-panel' },
      h('div', { class: 'cap' }, 'Rule'),
      h('h3', {}, draft.name || 'A rule without a name'),
      h('p', { class: 'sec' }, `${draft.enabled ? 'On' : 'Off'}, ${plural(draft.nodes.length, 'node')}`),
      h('p', { class: 'sec' }, run ? `Last run ${when(run.time, 'stamp')}: ${dated(run.outcome)}` : 'No run among the newest runs.'),
      h('p', { class: 'sec' }, 'Choose a node to set it.')));
  }

  function paint() {
    paintWork();
    if (!draft) return;
    paintToolbar();
    paintBanner();
    paintReplay();
    if (selected && !draft.nodes.some((n) => n.id === selected)) selected = null;
    if (!selected) paintPanel(true);
    else if (!panel) paintPanel();
    else panel.refresh();
  }

  // The menu and questions below belong to the rule that was shown when they opened: after another one is, they do nothing.
  function testEntry(n, id) {
    const why = blocked();
    return { label: `As if “${titleOf(n)}” came now`, hint: why || undefined, disabled: !!why, items: why ? undefined : [
      { label: 'Without carrying out the actions', hint: 'Shows what would happen now and changes nothing.', run: () => test(n.id, false, id) },
      { label: 'And carry out the actions', hint: 'Acts as the rule would.', run: () => test(n.id, true, id) },
    ] };
  }

  function testMenu(x, y) {
    const list = draft.nodes.filter(isStart).sort((a, b) => a.y - b.y || a.x - b.x);
    menuAt(x, y, list.map((n) => testEntry(n, draft.id)), 'Test');
  }

  /** A "Button" node is pressed: the stored rule runs from it. No question: that is what it is for. */
  async function press(node) {
    if (gone || !draft || pressBlocked()) return;
    try { await post(`xrules/${draft.id}/press`, { node }); } catch (e) { if (!gone) toast(e.message, { kind: 'bad' }); }
  }

  async function test(node, act, id = draft?.id) {
    if (gone || draft?.id !== id || blocked()) return;
    const run = async () => { if (!gone && draft?.id === id) await post(`xrules/${id}/test`, { node, act }); };
    if (act) {
      await confirmDialog('The actions of the rule are carried out, as if the event had come.', { title: 'Test and act?', ok: 'Test', run });
      return;
    }
    try { await run(); } catch (e) { toast(e.message, { kind: 'bad' }); }
  }

  async function runNow(node) {
    if (blocked()) return;
    const id = draft.id;
    const n = draft.nodes.find((x) => x.id === node);
    const what = { http: 'The request is sent now.', modbusWrite: 'The device is written now.' }[n?.kind] || 'The action is carried out now, at Milestone.';
    await confirmDialog(what, { title: `Run “${titleOf(n)}” now?`, ok: 'Run now', run: async () => { if (!gone && draft?.id === id) await post(`xrules/${id}/run`, { node }); } });
  }

  /** An event of the feed becomes an "Event" node of the open rule, or of a new one. */
  async function useEvent({ group, event, label, source }) {
    const params = { group, event, sources: [source], label: label.slice(0, NAME_AT_MOST) };
    if (draft) canvas.add('event', undefined, params);
    else await newRule(params);
  }

  // ---------- the runs on the canvas

  function startReplay(row) {
    if (draft?.id !== row.rule) return;
    replay = row;
    canvas.light(runNodes(row));
    canvas.setStatus(runStatus(row, point));
    paintReplay();
  }

  function endReplay() {
    if (!replay) return;
    replay = null;
    canvas.light(null);
    paintLive();
    paintReplay();
    runs.close();
  }

  async function openRun(row) {
    if (draft?.id === row.rule) { startReplay(row); return; }
    // Asked here, so that a run asked for is not left waiting when the answer is "Stay".
    if (!rules.some((r) => r.id === row.rule) || !(await leave()) || gone) return;
    pending = row;
    go(`xrules/${row.rule}`);
  }

  function paintReplay() {
    replayBar.hidden = !replay;
    if (!replay) return;
    const older = base && replay.time < Date.parse(base.modified);
    fill(replayBar, h('span', {}, `Showing the run of ${when(replay.time, 'time')}`), older ? h('span', { class: 'xr-older-said' }, 'This run was of an earlier version of the rule; the way shown may not match.') : null, h('button', { class: 'pill tiny', type: 'button', onclick: () => endReplay() }, 'Back to live'));
  }

  function paintLive() {
    if (replay || !draft) return;
    canvas.setStatus(status ? liveStatus(draft, status, Date.now(), { title: titleOf, time: (t) => when(t, 'time'), point }) : {});
  }

  // ---------- the socket

  let socket = null;
  let wait = 2000;
  let timer = 0;

  const send = (word) => { if (socket?.readyState === 1) socket.send(JSON.stringify(word)); };
  const watch = () => send({ watch: base ? base.id : null });

  function connect() {
    timer = 0;
    let s;
    try { s = new WebSocket(socketUrl('xrules/live')); } catch { later(); return; }
    socket = s;
    s.onopen = () => {
      if (socket !== s) return;
      const again = wait !== 2000;
      wait = 2000;
      watch();
      send({ feed: true });
      // What was said meanwhile is lost: read what there is.
      if (again) { loadXRules(); runs.load(); }
    };
    s.onmessage = (m) => {
      if (socket !== s || gone) return;
      let word;
      try { word = JSON.parse(m.data); } catch { return; }
      heard(word);
    };
    s.onclose = (e) => {
      if (socket !== s) return;
      socket = null;
      status = null;
      paintLive();
      // 4401: the session is over, the next request says so.
      if (!gone && e.code !== 4401) later();
    };
  }

  function later() {
    if (gone || timer) return;
    timer = setTimeout(connect, spread(wait));
    wait = Math.min(wait * 2, 60000);
  }

  function heard(word) {
    if (word.row) {
      const row = word.row;
      runs.add(row);
      lastRun.set(row.rule, row);
      if (row.rule === base?.id) {
        if (!replay) for (const id of runNodes(row)) canvas.flash(id);
        if (!selected) paintPanel(true);
      }
    } else if (word.status) {
      if (word.status.rule !== base?.id) return;
      status = word.status;
      paintLive();
    } else if (word.cleared) runs.cleared();
    else if (word.event) feed.add(word.event);
    else if (word.points) pointList.values(word.points);
    else if (word.rules) loadXRules();
    else if (word.feedFull) feed.feedFull();
  }

  const ticker = setInterval(() => { if (status && !replay) paintLive(); }, 1000);

  function keys(e) {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 's' && main.isConnected && !document.querySelector('dialog[open]')) {
      e.preventDefault();
      save();
    }
  }
  document.addEventListener('keydown', keys);

  const unlisten = whenXRulesChange(listed);
  const unheard = whenRuleWritten(written);
  show(param);
  loadXRules();
  if (section !== 'points') pointList.load();
  runs.load();
  connect();

  return {
    dirty,
    save,
    move,
    update: () => true,
    stop: () => {
      gone = true;
      closeDialogs();
      dropPanel();
      unlisten();
      unheard();
      clearInterval(ticker);
      clearTimeout(timer);
      document.removeEventListener('keydown', keys);
      const s = socket;
      socket = null;
      try { s?.close(1000); } catch { /* gone already */ }
      canvas.stop();
      feed.stop();
      runs.stop();
      pointList.stop();
    },
  };
}
