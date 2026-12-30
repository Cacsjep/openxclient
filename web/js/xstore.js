// The XRules, connectors and data points as last read, for the tree and the page (xrules.js, xconnectors.js, xpoints.js), their folder in the tree
// under "Rules and events", and what is done to a rule from the tree and the page alike. Read when the folder is first
// opened or the page is, and again after every change; administrators only.
import { get, put, del } from './api.js';
import { S, onReset } from './state.js';
import { byName, byNameOf, toast } from './util.js';
import { confirmDialog } from './ui.js';
import { go } from './nav.js';
import { copyOf } from './xwords.js';
import { unstored } from './xsecret.js';

export const NAME_AT_MOST = 60;
const POINTS_AT_MOST = 500; // of the internal ones: the service keeps no more
/** How a data point is called everywhere: one of a connector with the connector's name. */
export const shownName = (p) => p?.shown || p?.name || '';
const KIND = { modbus: 'Modbus', mqtt: 'MQTT', email: 'Email' };
/** The connector of a data point with its kind: "Meter (Modbus)"; '' of an internal one, the name alone while the list is not read. */
export function connectorWords(p) {
  if (!p?.source) return '';
  const name = shownName(p).slice(0, -(p.name.length + 3));
  const kind = KIND[(connectors || []).find((c) => String(c.id).toLowerCase() === String(p.source.connector).toLowerCase())?.kind];
  return kind ? `${name} (${kind})` : name;
}
/** A data point where one is chosen for a rule: "Meter (Modbus) / Power". */
export const pointWords = (p) => (p?.source ? `${connectorWords(p)} / ${p.name}` : shownName(p));

let list = null;
let error = '';
let asked = 0;
let busy = 0;
let points = null;
let pointsError = '';
let pointsAsked = 0;
let pointsBusy = 0;
let connectors = null;
let connectorsError = '';
let connectorsAsked = 0;
let connectorsBusy = 0;
const listeners = new Set();
const pointListeners = new Set();
const connectorListeners = new Set();
const written = new Set();
const deleting = new Set();
onReset(() => { asked++; list = null; error = ''; pointsAsked++; points = null; pointsError = ''; connectorsAsked++; connectors = null; connectorsError = ''; });
export const xrulesList = () => list;
export const xrulesError = () => error;
export const xpointsList = () => points;
export const xpointsError = () => pointsError;
export const xconnectorsList = () => connectors;
export const xconnectorsError = () => connectorsError;
export function whenXRulesChange(fn) { listeners.add(fn); return () => listeners.delete(fn); }
export function whenXPointsChange(fn) { pointListeners.add(fn); return () => pointListeners.delete(fn); }
export function whenXConnectorsChange(fn) { connectorListeners.add(fn); return () => connectorListeners.delete(fn); }
/** `fn(id, rule, from)` after a rule was switched on or off here (`rule` as stored, `from` the version switched) or deleted (null). */
export function whenRuleWritten(fn) { written.add(fn); return () => written.delete(fn); }
export const beingDeleted = (id) => deleting.has(id);
const tell = (set, ...what) => { for (const fn of [...set]) fn(...what); };

/** Reads the rules again. The last reading that was started counts; what was read before stays after a failure. */
export async function loadXRules() {
  const mine = ++asked;
  busy += 1;
  try {
    const r = await get('xrules');
    if (mine === asked) { list = (r.rules || []).sort(byNameOf); error = ''; }
  } catch (e) {
    if (mine === asked) error = e.message;
  }
  busy -= 1;
  if (mine === asked) tell(listeners);
}

/** Every data point, by name (administrators). */
export const readPoints = async () => ((await get('points')).points || []).sort((a, b) => byName(shownName(a), shownName(b)));
/** Reads the data points again, as `loadXRules` does the rules. */
export async function loadPoints() {
  const mine = ++pointsAsked;
  pointsBusy += 1;
  try {
    const all = await readPoints();
    let own = 0;
    if (mine === pointsAsked) { points = all.filter((p) => p.source || own++ < POINTS_AT_MOST); pointsError = ''; }
  } catch (e) {
    if (mine === pointsAsked) pointsError = e.message;
  }
  pointsBusy -= 1;
  if (mine === pointsAsked) tell(pointListeners);
}

export const readConnectors = async () => ((await get('connectors')).connectors || []).sort(byNameOf);
/** Reads the connectors again. Listeners hear only of a change: the page of the connectors asks every few seconds. */
export async function loadConnectors() {
  const mine = ++connectorsAsked;
  connectorsBusy += 1;
  const was = JSON.stringify([connectors, connectorsError]);
  try {
    const all = await readConnectors();
    if (mine === connectorsAsked) { connectors = all; connectorsError = ''; }
  } catch (e) {
    if (mine === connectorsAsked) connectorsError = e.message;
  }
  connectorsBusy -= 1;
  if (mine === connectorsAsked && JSON.stringify([connectors, connectorsError]) !== was) tell(connectorListeners);
}

const AGAIN_MS = 5000; // how a connector is changes by itself
let watch = 0; // grows with every start and stop: a round of an earlier watch ends
let watchTimer = 0;
/** Keeps the connectors current for the tree and their pages, not while nobody can see them. Safe to call again. */
export function watchConnectors() {
  stopConnectors();
  const mine = watch;
  const round = async () => {
    if (S.admin && !document.hidden) await loadConnectors();
    if (mine === watch) watchTimer = setTimeout(round, AGAIN_MS);
  };
  round();
}
/** Ends it: while the Viewing mode is on the screen, and when nobody is signed in. */
export function stopConnectors() {
  watch += 1;
  clearTimeout(watchTimer);
}

export const needXRules = () => {
  if (!S.admin) return;
  if (!list && !busy && !error) loadXRules();
  if (!points && !pointsBusy && !pointsError) loadPoints();
  if (!connectors && !connectorsBusy && !connectorsError) loadConnectors();
};

/** `wanted`, with a number after it where one of `others` has that name already. */
export function freeName(wanted, others) {
  const has = (n) => others.some((x) => x.name.toLowerCase() === n.toLowerCase());
  let name = wanted.slice(0, NAME_AT_MOST);
  for (let i = 2; has(name); i += 1) name = `${wanted.slice(0, NAME_AT_MOST - 4)} ${i}`;
  return name;
}

/** A copy of a rule that is not stored yet: off and named apart from `others`. */
export function ruleCopy(rule, others) {
  const copy = copyOf(rule);
  delete copy.modified;
  // A copy has no stored secret and gets an address of its own.
  unstored(copy.nodes);
  return { ...copy, name: freeName(`${copy.name} copy`, others), enabled: false };
}

/** On or off, written onto the rule as stored (`rule`). The caller reads the list again. */
export async function switchRule(rule, on) {
  const now = await put(`xrules/${rule.id}`, { ...rule, enabled: on });
  tell(written, now.id, now, rule.modified);
}

/** Deletes a stored rule after a question; answers whether it did. */
export async function deleteRule(rule) {
  const ok = await confirmDialog('The rule is not run any more. Its runs stay in the log.', { title: `Delete rule “${rule.name}”?`, ok: 'Delete', danger: true,
    // Until the page has heard of it, its list without the rule is not one that somebody else changed.
    run: async () => { deleting.add(rule.id); try { await del(`xrules/${rule.id}`); } catch (e) { deleting.delete(rule.id); throw e; } } });
  if (!ok) return false;
  toast(`Deleted rule “${rule.name}”`);
  // After the dialog: the page that hears it goes to another key, which closes dialogs.
  tell(written, rule.id, null);
  deleting.delete(rule.id);
  loadXRules();
  return true;
}

/** The menu of a rule in the tree. */
export function ruleActions(rule) {
  const on = !rule.enabled;
  return [
    { label: on ? 'Switch on' : 'Switch off', icon: on ? 'toggleon' : 'toggleoff', run: async () => {
      await loadXRules(); // the tree's rule may be old
      const now = list?.find((r) => r.id === rule.id);
      if (!now) return toast('This rule no longer exists', { kind: 'bad' });
      if (now.enabled === on) return undefined;
      try { await switchRule(now, on); } catch (e) { toast(e.message, { kind: 'bad' }); }
      return loadXRules();
    } },
    { label: 'Duplicate', icon: 'copy', run: () => go(`xrules/copy/${rule.id}`) },
    { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteRule(rule) },
  ];
}

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });
/** A failed read in a line of the tree, short enough to fit; why, and what to do, is its tip. */
const failed = (key, why) => note(key, 'Could not read them', `${why}\nPress F5 to try again.`);

/** Why the state of the connectors that is shown is not current: they could not be read again. '' while they can. */
export const connectorsStale = () => (connectorsError ? `Not current: ${connectorsError}` : '');
/** Of the icon of a connector: green while connected, red while not; plain until the first result and while that is not current. */
export const connectorTone = (c) => (!c?.enabled ? 'off' : !c.state || connectorsError ? '' : c.state.ok ? 'ok' : 'bad');

/** The folder "XRules": "Data points", "Connectors" and then the rules; one that is off is shown as a rule of Milestone that is off. */

export function xrulesNode() {
  const rules = list
    ? (list.length ? list.map((r) => ({ key: `xrules/${r.id}`, kind: 'xrule', title: r.name, icon: 'flow', tone: r.enabled ? '' : 'off', tip: [r.name, r.enabled ? null : 'Switched off'].filter(Boolean).join('\n'), rule: r }))
      : [note('xrules/none', 'No rules')])
    : [error ? failed('xrules/failed', error) : note('xrules/wait', 'Reading…')];
  const data = points ? points.filter((p) => !p.source).map((p) => ({ key: `xrules/points/${p.id}`, kind: 'xpoint', title: p.name, icon: p.kind === 'switch' ? 'toggleon' : 'database', tip: p.name, point: p }))
    : pointsError ? [failed('xrules/nopoints', pointsError)] : [];
  // A point of a connector opens the page of its connector, where it is marked.
  const pointsOf = (c) => (points || []).filter((p) => String(p.source?.connector).toLowerCase() === String(c.id).toLowerCase())
    .map((p) => ({ key: `xrules/connectors/${c.id}/${p.id}`, kind: 'xpoint', title: p.name, icon: p.kind === 'switch' ? 'toggleon' : 'database', tip: shownName(p) }));
  const links = connectors ? connectors.map((c) => ({ key: `xrules/connectors/${c.id}`, kind: 'xconnector', title: c.name, icon: 'link', tone: connectorTone(c), why: c.state?.said, tip: [c.name, c.enabled ? connectorsStale() || c.state?.said : 'Switched off'].filter(Boolean).join('\n'), connector: c, ...(pointsOf(c).length ? { kids: pointsOf(c) } : {}) }))
    : connectorsError ? [failed('xrules/noconnectors', connectorsError)] : [];
  return { key: 'xrules', kind: 'xrfolder', title: 'XRules', icon: 'flow', kids: [{ key: 'xrules/points', kind: 'xpoints', title: 'Data points', icon: 'database', kids: data },
    { key: 'xrules/connectors', kind: 'xconnectors', title: 'Connectors', icon: 'link', kids: links }, ...rules] };
}
