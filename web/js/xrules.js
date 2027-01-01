// XRules, the page of the rule engine, for administrators: the canvas of the rule chosen in the tree (xcanvas.js),
// whose nodes are set in a dialog (xdialog.js, xnode.js), below it the log of the events that come in and the runs of the
// rules (xbottom.js; only while a rule is shown). The keys: `xrules` the start, `xrules/<id>` a rule, `xrules/new` one not stored yet (`xrules/add` and
// `xrules/copy/<id>`, a copy of a rule, become it), `xrules/points` the data points (xpoints.js), `xrules/points/<id>` the same
// with one marked, `xrules/connectors` the connectors (xconnectors.js), `xrules/connectors/<id>` the page of one (xconnector.js), with
// `/<point>` behind it one of its data points marked, `xrules/sounds` the sounds (xsounds.js), `xrules/storage` the data storage
// (xstorage.js); the page stays from one to the other (`move`). A socket (`/api/xrules/live`) says what
// happens while it is open. A rule is edited as a draft and stored by Save; on and off are written at once.
import { h, fill, icon, toast, when, kept, keep, byNameOf, plural, dated } from './util.js';
import { post, put, listenSocket } from './api.js';
import { go, rekey } from './nav.js';
import { menuAt, confirmDialog, unsavedDialog, divider, closeDialogs } from './ui.js';
import { xrulesList, xrulesError, loadXRules, xconnectorsList, xconnectorsError, whenXRulesChange, whenXSoundsChange, whenRuleWritten, beingDeleted, switchRule, deleteRule, ruleCopy, freeName, NAME_AT_MOST } from './xstore.js';
import { ruleCanvas } from './xcanvas.js';
import { liveStatus, runStatus, runNodes, canonical, copyOf, switched, connectorShape, clockOffset } from './xwords.js';
import { unstored } from './xsecret.js';
import { unfinished } from './xcheck.js';
import { describe, named, titleOf, learnNames, usePoints, pointSays } from './xnode.js';
import { nodeDialog, STARTS } from './xdialog.js';
import { logPanel } from './xbottom.js';
import { N } from './xhelp.js';
import { pointsView, editPoint } from './xpoints.js';
import { connectorsView, editConnector } from './xconnectors.js';
import { connectorView } from './xconnector.js';
import { soundsView } from './xsounds.js';
import { storageView } from './xstorage.js';

const SPLIT = 'oxc.xrules.split'; // the share of the height the rules take, in per cent

export function xrulesPage(main, { chrome, param }) {
  chrome({ title: 'XRules', icon: 'flow' });
  let gone = false;
  let rules = xrulesList() || [];
  let wanted = null; // the id of the rule the key names, until the list has it
  let copying = false; // it is a copy of that rule that is wanted
  let offered = ''; // whose button is in the cut-out: 'rule', 'point', 'connector', 'sound', 'storage', the id of the connector that is shown, or none
  let pending = null; // a run to show once its rule is open
  let base = null; // the open rule as stored, null while it is new
  let draft = null; // the open rule as it is edited
  let points = [];
  let section = 'rules'; // or 'points', 'storage', 'sounds', 'connectors', 'connector' (the page of one)
  let saving = false;
  let switching = false;
  let banner = null; // { text, load }
  let status = null; // the last status of the open rule, from the socket
  let offset = 0; // the service's clock less this computer's, as the last status said
  let replay = null; // a row of the log that is shown on the canvas
  let dialog = null; // the dialog of a node, while it is open
  let fresh = 0; // numbers the rules that are not stored yet
  let blank = null; // what "New rule" made: while the draft is that, leaving it loses nothing
  const lastRun = new Map(); // rule id → its newest row

  // ---------- the elements

  const nameField = h('ak-field', { class: 'xr-name', 'aria-label': 'Name of the rule', maxlength: String(NAME_AT_MOST) });
  nameField.addEventListener('input', () => { if (!draft) return; draft.name = String(nameField.value || ''); changedByHand(); });
  const onSwitch = h('ak-switch', { 'aria-label': 'Rule on' });
  onSwitch.addEventListener('change', () => { if (draft) setEnabled(draft, !!onSwitch.checked); });
  const onWord = h('span', { class: 'sec' });
  const facts = h('span', { class: 'sec xr-facts' }); // of the rule: how many nodes, and the last run
  const button = (label, run, more = {}) => h('button', { class: 'pill small', type: 'button', onclick: run, ...more }, label);
  const under = (e) => { const r = e.currentTarget.getBoundingClientRect(); return [r.left, r.bottom + 4]; };
  // The tools of the canvas float in it, in the look of those of a map.
  const tool = (label, drawing, run) => h('button', { type: 'button', class: 'mp-tb', 'aria-label': label, 'data-tip': label, onclick: run }, drawing);
  const addButton = tool('Add a node', icon('plus'), () => canvas.openAdd());
  const undoButton = tool('Undo', icon('undo'), () => canvas.undo());
  const redoButton = tool('Redo', icon('undo', 'i xr-mirrored'), () => canvas.redo());
  const zoomButton = h('button', { type: 'button', class: 'mp-tb xr-zoom', hidden: true, 'data-tip': 'Back to 100 %', onclick: () => canvas.resetZoom() });
  const zoomed = (percent) => { zoomButton.hidden = percent === 100; zoomButton.textContent = `${percent}%`; };
  const tools = h('div', { class: 'xr-tools', role: 'toolbar', 'aria-label': 'Canvas tools' }, addButton, undoButton, redoButton, zoomButton);
  const testButton = button('Test', (e) => testMenu(...under(e)));
  const saveButton = h('button', { class: 'pill primary small', type: 'button', onclick: () => save() }, 'Save');
  const deleteButton = button([icon('trash'), 'Delete…'], () => remove(), { class: 'pill small danger' });
  const toolbar = h('div', { class: 'xr-bar' }, nameField, h('span', { class: 'xr-onoff' }, onSwitch, onWord), facts,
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
    onSettings: (id) => openSettings(id),
    onZoom: zoomed,
    press: (id) => press(id),
    pressBlocked: () => pressBlocked(),
    // Of a stored rule, a node that starts it is tried from its menu as from "Test".
    nodeEntries: (node) => (stored() && isStart(node) ? [testEntry(node, draft.id)] : []),
  });
  const stage = h('div', { class: 'xr-stage' }, canvas.el, replayBar, tools);
  const editor = h('div', { class: 'xr-editor' }, toolbar, bannerBox);
  const noRules = h('ak-empty', { heading: 'No rules yet' }, h('button', { class: 'pill small', type: 'button', onclick: () => newRule() }, 'New rule'));
  const noRule = h('ak-empty', { heading: 'No rule chosen' });
  editor.append(stage);

  const pointList = pointsView({ told: (list) => { points = list; usePoints(list); renamed(); dialog?.redraw(); } });
  const shape = () => connectorShape(xconnectorsList(), xconnectorsError());
  let shaped = shape();
  const connectorList = connectorsView({ told: () => {
    const next = shape();
    if (next !== shaped) { shaped = next; renamed(); dialog?.redraw(); }
    offer();
  } });
  const connectorPage = connectorView();
  const soundList = soundsView();
  const storageList = storageView();
  const log = logPanel({
    use: useEvent,
    onRulePage: () => !!draft,
    rule: () => (draft && base ? base : null),
    rules: () => rules,
    open: openRun,
    told: (rows) => { for (const r of rows) if (!lastRun.has(r.rule) || lastRun.get(r.rule).id < r.id) lastRun.set(r.rule, r); paintFacts(); },
    emptied: () => { lastRun.clear(); endReplay(); paintFacts(); },
  });

  const top = h('div', { class: 'xr-top' });
  const handle = h('div', { class: 'xr-split', role: 'separator', 'aria-orientation': 'horizontal', 'aria-label': 'Height of the rules', tabindex: '0' });
  const page = h('div', { class: 'xr-page' }, top, handle, log.el);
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
  /** Whether the rule has something that leaving would lose: a new rule as "New rule" made it would not. */
  const changedRule = () => unsaved() && (!!base || canonical(draft) !== blank);
  /** Whether leaving would lose something, what is typed in the dialog of a node included. */
  const dirty = () => changedRule() || !!dialog?.changed();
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

  /** The dialog of a node goes without a question; with `stale` it is said that the rule it was of is another one now. */
  function dropDialog(stale = false) {
    if (!dialog) return;
    dialog.close();
    dialog = null;
    if (stale) toast('The rule was changed meanwhile', { kind: 'bad' });
  }

  /** The dialog of a node of the open rule. What it applies goes into this very draft, or nowhere. */
  function openSettings(id) {
    if (gone || !draft || saving) return;
    dropDialog();
    const of = draft;
    dialog = nodeDialog(id, {
      node: (n) => canvas.node(n),
      nodes: () => canvas.getRule().nodes,
      wires: () => canvas.getRule().wires,
      stored: (n) => base?.nodes.find((x) => x.id === n),
      points: () => points,
      connectors: xconnectorsList,
      apply: (node) => {
        if (draft !== of || !canvas.node(node.id)) { toast('The rule was changed meanwhile', { kind: 'bad' }); return; }
        canvas.update(node);
      },
      save: () => save(),
      test: (n) => post(`xrules/${draft.id}/test`, { node: n, act: false }),
      press: (n) => post(`xrules/${draft.id}/press`, { node: n }),
      runNow,
      blocked,
      pressBlocked,
      closed: (handle) => { if (dialog === handle) dialog = null; },
    });
  }

  /** Takes a rule into the editor: `rule` as stored (with `isNew` false) or a new one. */
  function take(rule, isNew = false) {
    dropDialog();
    base = isNew ? null : rule;
    draft = copyOf(rule);
    blank = null;
    banner = null;
    status = null;
    replay = null;
    canvas.setRule(draft, { same: false });
    watch();
    log.ruleChanged();
    paint();
    learn();
  }

  function none() {
    dropDialog();
    base = null;
    draft = null;
    banner = null;
    status = null;
    replay = null;
    watch();
    log.ruleChanged();
    paint();
  }

  function changedByHand() {
    paintToolbar();
    learn();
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

  /** A rule that is not stored yet, empty and switched on (owner's rule: a rule that is made is meant to run). */
  function start() {
    fresh += 1;
    section = 'rules';
    wanted = null;
    take({ id: `new-${fresh}`, name: freeName('New rule', rules), enabled: true, nodes: [], wires: [] }, true);
    blank = canonical(draft);
    nameField.querySelector('input')?.select();
  }

  async function newRule() {
    if (!(await leave()) || gone) return;
    start();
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
  function written(id, now, from) {
    if (!now) {
      rules = rules.filter((r) => r.id !== id);
      if (draft?.id === id) { none(); go('xrules'); }
      return;
    }
    rules = rules.map((r) => (r.id === id ? now : r));
    if (base && draft?.id === id) {
      const took = switched(base, from, now);
      base = took.base;
      draft.enabled = now.enabled;
      draft.modified = took.modified;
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
    if (at === 'new' || at === 'add') { pointList.mark(''); connectorPage.show(''); start(); rekey('xrules/new'); return; }
    const [head, id = '', point = ''] = String(at || '').split('/');
    section = head === 'connectors' && id ? 'connector' : ['points', 'storage', 'connectors', 'sounds'].includes(head) ? head : 'rules';
    copying = head === 'copy';
    wanted = section !== 'rules' ? null : (copying ? id : head) || null;
    if (draft) none(); else paint();
    pointList.mark(section === 'points' ? id : '');
    if (section === 'points') pointList.load();
    if (section === 'connectors' || section === 'connector') connectorList.load();
    if (section === 'connector') pointList.load(); // with the stored ones, which its table marks
    if (section === 'storage') storageList.load();
    if (section === 'sounds') soundList.load(); else soundList.hush(); // nothing plays on behind another page
    connectorPage.show(section === 'connector' ? id : '', point);
    offer(); // the page of the connector says only now whose it is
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
  const isStart = (n) => STARTS.includes(n.kind);

  const body = (rule) => {
    const { name, enabled, nodes, wires, modified, id } = rule;
    return base ? { id, name: name.trim(), enabled, modified, nodes, wires } : { name: name.trim(), enabled, nodes, wires };
  };

  async function save() {
    dialog?.apply(); // one keystroke does what is meant: the node's values are the rule's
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
        }
        // The same rule to the canvas, also where the service has given it its id.
        if (untouched || wasNew) canvas.setRule(draft, { same: true });
        if (wasNew) { watch(); log.ruleChanged(); rekey(`xrules/${r.id}`); }
        status = null;
        canvas.setStatus({});
      }
      return true;
    } catch (e) {
      if (gone) return false;
      if (e.status === 409) conflict(e.message); else toast(refused(e), { kind: 'bad' });
      return false;
    } finally {
      saving = false;
      if (!gone) paint();
      loadXRules();
    }
  }

  /** The service's sentence, and for a rule that is only not finished yet, that it can be saved switched off. */
  function refused(e) {
    // A loop is refused also of a rule that is off: no word of the switch then.
    const unfinishedOnly = e.status === 400 && draft?.enabled && !/never end|without end|circle/.test(e.message)
      && unfinished(draft, (n) => describe(n, draft.nodes).missing);
    return unfinishedOnly ? `${e.message} With the switch Off the rule can be saved unfinished.` : e.message;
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
      // On is judged on the stored version, not on what is being edited.
      const hint = on && rule === draft && unsaved() ? ' Save the rule first: On acts on the stored version.' : '';
      if (!gone) toast(`${e.message}${hint}`, { kind: 'bad' });
    } finally {
      switching = false;
      if (!gone) paint();
      loadXRules();
    }
  }

  /** "Load it" of the banner: the newest stored version, whatever was newest when the banner came. */
  function loadNewest() {
    const now = rules.find((r) => r.id === draft?.id);
    if (now) take(now);
  }

  function conflict(text) {
    banner = { text, load: loadNewest };
    paintBanner();
    loadXRules();
  }

  // ---------- the list of rules, as xstore.js has it

  function listed() {
    // A list that could not be read says nothing about the rules: what the page has stays.
    if (xrulesError()) { openWanted(); paint(); return; }
    rules = xrulesList() || [];
    if (section === 'sounds') soundList.load(); // which rules use a sound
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
      dropDialog(true);
      if (!changedRule()) { none(); go('xrules'); return; }
      base = null;
      fresh += 1;
      draft.id = `new-${fresh}`;
      delete draft.modified;
      // The stored rule is gone with its secrets and addresses, so the canvas marks what has to be typed again.
      const lost = unstored(draft.nodes);
      canvas.setRule(draft, { same: true });
      canvas.forget(); // a step back would bring "a password is stored" back
      banner = { text: ['This rule was deleted by somebody else. Save makes it again.',
        lost.address ? '“HTTP request arrives” gets a new address.' : '',
        lost.secret ? 'Stored passwords and keys are gone: type them again.' : ''].filter(Boolean).join(' ') };
      watch();
      rekey('xrules/new');
      return;
    }
    if (now.modified === base.modified) return;
    dropDialog(true);
    if (!changedRule()) {
      base = now;
      draft = copyOf(now);
      canvas.setRule(draft, { same: true });
      canvas.forget(); // the steps before would take back what somebody else saved
      paint();
      learn();
      return;
    }
    banner = { text: 'This rule was changed by somebody else.', load: loadNewest };
  }

  // ---------- the editor

  /** The button of the cut-out: a new rule on the start, a new data point or connector beside their lists. */
  function offer() {
    const what = section === 'points' ? 'point' : section === 'storage' ? 'storage' : section === 'connectors' ? 'connector' : section === 'sounds' ? 'sound' : section === 'rules' && !draft && !wanted && xrulesList() ? 'rule' : '';
    if (what === offered) return;
    offered = what;
    const add = (label, run) => h('button', { class: 'pill primary', type: 'button', onclick: run }, label);
    const actions = what === 'point' ? [pointList.finder(), add('New data point', () => editPoint(null))]
      : what === 'connector' ? [connectorList.finder(), add('New connector', () => editConnector(null))]
        : what === 'sound' ? [soundList.finder(), soundList.adder]
          : what === 'storage' ? [storageList.finder(), storageList.adder]
            : what === 'rule' ? [add('New rule', () => newRule())] : [];
    chrome({ title: 'XRules', icon: 'flow', actions });
  }

  function paintWork() {
    offer();
    page.classList.toggle('xr-alone', section !== 'rules' || !draft); // the log shows only inside a rule
    // The start shows only where the key names no rule.
    const what = section === 'points' ? pointList.el : section === 'connectors' ? connectorList.el : section === 'connector' ? connectorPage.el : section === 'sounds' ? soundList.el : section === 'storage' ? storageList.el : draft ? editor : !wanted && xrulesList() ? (rules.length ? noRule : noRules) : xrulesError() ? h('ak-empty', { heading: xrulesError() }) : h('ak-empty', { kind: 'loading', heading: 'Reading' });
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
    paintFacts();
    dialog?.refresh();
  }

  function paintBanner() {
    fill(bannerBox, banner ? h('ak-banner', { kind: 'warn' }, h('span', {}, banner.text), banner.load ? [' ', h('button', { class: 'pill tiny', type: 'button', onclick: () => { const l = banner.load; banner = null; l(); paint(); } }, 'Load it')] : null) : null);
  }

  function paintFacts() {
    if (!draft) return;
    // Whether it is paused is the service's word: the clock of this computer may be another.
    const paused = base && status?.paused;
    facts.classList.toggle('xr-paused', !!paused);
    if (paused) {
      const text = `Paused until ${when(paused, 'time')}: more than ${N.acts} runs in a minute`;
      fill(facts, icon('warn'), ' ', text);
      facts.dataset.tip = text;
      return;
    }
    const run = base && lastRun.get(base.id);
    facts.textContent = `${plural(draft.nodes.length, 'node')} · ${run ? `last run ${when(run.time, 'stamp')}: ${dated(run.outcome)}` : 'no runs in the log'}`;
    facts.dataset.tip = facts.textContent;
  }

  function paint() {
    paintWork();
    if (!draft) return;
    paintToolbar();
    paintBanner();
    paintReplay();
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

  /** Asks, then carries one action out; true once it ran. */
  async function runNow(node) {
    if (blocked()) return false;
    const id = draft.id;
    const n = draft.nodes.find((x) => x.id === node);
    const what = n.kind === 'point' && named(n).onDevice ? 'The device is written now.' : { playsound: 'The sound is played now.', http: 'The request is sent now.', mqttSend: 'The message is sent now.', email: 'The email is sent now.' }[n?.kind] || 'The action is carried out now, at Milestone.';
    return confirmDialog(what, { title: `Run “${titleOf(n)}” now?`, ok: 'Run now', run: async () => { if (!gone && draft?.id === id) await post(`xrules/${id}/run`, { node }); } });
  }

  /** An event of the feed becomes an "Event" node of the open rule. */
  function useEvent({ group, event, label, source }) {
    if (draft) canvas.add('event', undefined, { group, event, sources: [source], label: label.slice(0, NAME_AT_MOST) });
  }

  // ---------- the runs on the canvas

  function startReplay(row) {
    if (draft?.id !== row.rule) return;
    replay = row;
    canvas.light(runNodes(row));
    canvas.setStatus(runStatus(row, point));
    paintReplay();
    log.showing(row.id);
  }

  function endReplay() {
    if (!replay) return;
    replay = null;
    canvas.light(null);
    paintLive();
    paintReplay();
    log.showing(null);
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
    canvas.setStatus(status ? liveStatus(draft, status, Date.now() + offset, { title: titleOf, time: (t) => when(t, 'time'), point }) : {});
  }

  // ---------- the socket

  let link = null;
  const watch = () => link?.send({ watch: base ? base.id : null });

  function connect() {
    link = listenSocket('xrules/live', {
      open: (again) => {
        watch();
        link.send({ feed: true });
        // What was said meanwhile is lost: read what there is.
        if (again) { loadXRules(); log.load(); }
      },
      word: (word) => { if (!gone) heard(word); },
      closed: () => {
        status = null;
        paintLive();
        paintFacts();
      },
    });
  }

  function heard(word) {
    if (word.row) {
      const row = word.row;
      log.addRun(row);
      lastRun.set(row.rule, row);
      if (row.rule === base?.id) {
        if (!replay) for (const id of runNodes(row)) canvas.flash(id);
        paintFacts();
        dialog?.ran(row);
      }
    } else if (word.status) {
      if (word.status.rule !== base?.id) return;
      status = word.status;
      offset = clockOffset(status, Date.now());
      paintLive();
      paintFacts();
    } else if (word.cleared) log.cleared();
    else if (word.event) log.addEvent(word.event);
    else if (word.points) { pointList.values(word.points); connectorPage.paint(); }
    else if (word.rules) loadXRules();
    else if (word.feedFull) log.feedFull();
  }

  const ticker = setInterval(() => { if (status && !replay) paintLive(); }, 1000);

  function keys(e) {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 's' && main.isConnected && !document.querySelector('dialog[open]')) {
      e.preventDefault();
      save();
    } else if (e.key.toLowerCase() === 'a' && !e.ctrlKey && !e.metaKey && !e.altKey && !e.repeat && !e.defaultPrevented
      // Only from the page itself: in a field "a" is a letter, and the canvas hears its own keys.
      && draft && section === 'rules' && main.isConnected && document.activeElement === document.body && !document.querySelector('dialog[open]')) {
      e.preventDefault();
      canvas.addKey();
    }
  }
  document.addEventListener('keydown', keys);

  const unlisten = whenXRulesChange(listed);
  const unheard = whenRuleWritten(written);
  const unsounded = whenXSoundsChange(() => { renamed(); dialog?.redraw(); });
  show(param);
  loadXRules();
  if (section !== 'points') pointList.load();
  if (section !== 'connectors' && section !== 'connector') connectorList.load();
  log.load();
  connect();

  return {
    dirty,
    save,
    move,
    update: () => true,
    stop: () => {
      gone = true;
      closeDialogs();
      dropDialog();
      unlisten();
      unheard();
      unsounded();
      clearInterval(ticker);
      document.removeEventListener('keydown', keys);
      link?.close();
      canvas.stop();
      log.stop();
      pointList.stop();
      connectorList.stop();
      connectorPage.stop();
      soundList.stop();
      storageList.stop();
    },
  };
}
