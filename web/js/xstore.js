// The XRules, connectors, data points, sounds and the data storage as last read, for the tree and the page (xrules.js, xconnectors.js, xpoints.js, xsounds.js, xstorage.js), their folder in the tree
// under "Rules and events", and what is done to a rule from the tree and the page alike. Read when the folder is first
// opened or the page is, and again after every change; administrators only.
import { get, put, del } from './api.js';
import { S, readStore } from './state.js';
import { h, icon, byName, byNameOf, toast, treeNote } from './util.js';
import { confirmDialog } from './ui.js';
import { go } from './nav.js';
import { copyOf, useTypes } from './xwords.js';
import { unstored } from './xsecret.js';

export { pointTypes, typeOf, mayUse } from './xwords.js';
export const NAME_AT_MOST = 60;
const POINTS_AT_MOST = 500; // of the internal ones: the service keeps no more
/** How a data point is called everywhere: one of a connector with the connector's name. */
export const shownName = (p) => p?.shown || p?.name || '';
const KIND = { modbus: 'Modbus', mqtt: 'MQTT', opcUa: 'OPC UA', snmp: 'SNMP', email: 'Email' };
/** The connector of a data point with its kind: "Meter (Modbus)"; '' of an internal one, the name alone while the list is not read. */
export function connectorWords(p) {
  if (!p?.source) return '';
  const name = shownName(p).slice(0, -(p.name.length + 3));
  const kind = KIND[(connectors.value || []).find((c) => String(c.id).toLowerCase() === String(p.source.connector).toLowerCase())?.kind];
  return kind ? `${name} (${kind})` : name;
}
/** A data point where one is chosen for a rule: "Meter (Modbus) / Power". */
export const pointWords = (p) => (p?.source ? `${connectorWords(p)} / ${p.name}` : shownName(p));

const written = new Set();
const deleting = new Set();
const rules = readStore(() => get('xrules'), { take: (r) => (r.rules || []).sort(byNameOf) });
/** Every data point, by name (administrators); the object types come with them (`typeOf`). */
export const readPoints = async () => {
  const r = await get('points');
  useTypes(r.types);
  return (r.points || []).sort((a, b) => byName(shownName(a), shownName(b)));
};
const points = readStore(readPoints, { take: (all) => { let own = 0; return all.filter((p) => p.source || own++ < POINTS_AT_MOST); } });
export const readConnectors = async () => ((await get('connectors')).connectors || []).sort(byNameOf);
// Listeners hear only of a change: the page of the connectors asks every few seconds.
const connectors = readStore(readConnectors, { onlyChanged: true });
// The answer whole: the limits stand beside the list.
const sounds = readStore(() => get('xrules/sounds'), { take: (r) => ({ sounds: (r.sounds || []).sort(byNameOf), limits: r.limits || {} }) });
export const xsoundsList = () => sounds.value?.sounds;
export const xsoundsLimits = () => sounds.value?.limits || {};
export const xsoundsError = () => sounds.error;
export const whenXSoundsChange = sounds.when;
/** Reads the sounds again. */
export const loadSounds = sounds.load;
/** The first reading, for who only names a sound: null while it is read or after it failed. */
export const needSounds = () => (sounds.missing ? sounds.load() : null);
// The answer of "Data storage" whole: the stored data points and the limits. Every write answers it again.
const storage = readStore(() => get('xrules/storage'), { onlyChanged: true });
export const xstorage = () => storage.value;
export const xstorageError = () => storage.error;
export const whenXStorageChange = storage.when;
export const loadStorage = storage.load;
export const takeStorage = storage.put;
/** The ids (small letters) of the data points whose values are kept, as last read. */
export const storedIds = () => new Set((storage.value?.points || []).map((p) => String(p.id).toLowerCase()));
/** The mark of a stored data point in a table: it leads to the page where that is set. */
export const storedMark = (more = {}) => h('button', { class: 'link xr-stored', type: 'button', 'data-tip': 'Values are stored', 'aria-label': 'Values are stored', onclick: () => go('xrules/storage'), ...more }, icon('history'));
export const xrulesList = () => rules.value;
export const xrulesError = () => rules.error;
export const xpointsList = () => points.value;
export const xpointsError = () => points.error;
export const xconnectorsList = () => connectors.value;
export const xconnectorsError = () => connectors.error;
export const whenXRulesChange = rules.when;
export const whenXPointsChange = points.when;
export const whenXConnectorsChange = connectors.when;
/** `fn(id, rule, from)` after a rule was switched on or off here (`rule` as stored, `from` the version switched) or deleted (null). */
export function whenRuleWritten(fn) { written.add(fn); return () => written.delete(fn); }
export const beingDeleted = (id) => deleting.has(id);
const tell = (set, ...what) => { for (const fn of [...set]) fn(...what); };

/** Reads the rules again. */
export const loadXRules = rules.load;
/** Reads the data points again. */
export const loadPoints = points.load;
/** Reads the connectors again. */
export const loadConnectors = connectors.load;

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
  if (rules.missing) loadXRules();
  if (points.missing) loadPoints();
  if (connectors.missing) loadConnectors();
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
      const now = rules.value?.find((r) => r.id === rule.id);
      if (!now) return toast('This rule no longer exists', { kind: 'bad' });
      if (now.enabled === on) return undefined;
      try { await switchRule(now, on); } catch (e) { toast(e.message, { kind: 'bad' }); }
      return loadXRules();
    } },
    { label: 'Duplicate', icon: 'copy', run: () => go(`xrules/copy/${rule.id}`) },
    { label: 'Delete…', icon: 'trash', danger: true, run: () => deleteRule(rule) },
  ];
}

/** A failed read in a line of the tree, short enough to fit; why, and what to do, is its tip. */
const failed = (key, why) => treeNote(key, 'Could not read them', `${why}\nPress F5 to try again.`);

/** Why the state of the connectors that is shown is not current: they could not be read again. '' while they can. */
export const connectorsStale = () => (connectors.error ? `Not current: ${connectors.error}` : '');
/** Of the icon of a connector: green while connected, red while not; plain until the first result and while that is not current. */
export const connectorTone = (c) => (!c?.enabled ? 'off' : !c.state || connectors.error ? '' : c.state.ok ? 'ok' : 'bad');

/** The folder "XRules": "Data points", "Data storage", "Connectors", "Sounds" and then the rules; one that is off is shown as a rule of Milestone that is off. */

export function xrulesNode() {
  const list = rules.value;
  const error = rules.error;
  const all = points.value;
  const read = connectors.value;
  const kids = list
    ? (list.length ? list.map((r) => ({ key: `xrules/${r.id}`, kind: 'xrule', title: r.name, icon: 'flow', tone: r.enabled ? '' : 'off', tip: [r.name, r.enabled ? null : 'Switched off'].filter(Boolean).join('\n'), rule: r }))
      : [treeNote('xrules/none', 'No rules')])
    : [error ? failed('xrules/failed', error) : treeNote('xrules/wait', 'Reading…')];
  const data = all ? all.filter((p) => !p.source).map((p) => ({ key: `xrules/points/${p.id}`, kind: 'xpoint', title: p.name, icon: p.kind === 'switch' ? 'toggleon' : 'database', tip: p.name, point: p }))
    : points.error ? [failed('xrules/nopoints', points.error)] : [];
  // A point of a connector opens the page of its connector, where it is marked.
  const pointsOf = (c) => (all || []).filter((p) => String(p.source?.connector).toLowerCase() === String(c.id).toLowerCase())
    .map((p) => ({ key: `xrules/connectors/${c.id}/${p.id}`, kind: 'xpoint', title: p.name, icon: p.kind === 'switch' ? 'toggleon' : 'database', tip: shownName(p) }));
  const links = read ? read.map((c) => ({ key: `xrules/connectors/${c.id}`, kind: 'xconnector', title: c.name, icon: 'link', tone: connectorTone(c), why: c.state?.said, tip: [c.name, c.enabled ? connectorsStale() || c.state?.said : 'Switched off'].filter(Boolean).join('\n'), connector: c, ...(pointsOf(c).length ? { kids: pointsOf(c) } : {}) }))
    : connectors.error ? [failed('xrules/noconnectors', connectors.error)] : [];
  return { key: 'xrules', kind: 'xrfolder', title: 'XRules', icon: 'flow', kids: [{ key: 'xrules/points', kind: 'xpoints', title: 'Data points', icon: 'database', kids: data },
    { key: 'xrules/storage', kind: 'xstorage', title: 'Data storage', icon: 'history' },
    { key: 'xrules/connectors', kind: 'xconnectors', title: 'Connectors', icon: 'link', kids: links },
    { key: 'xrules/sounds', kind: 'xsounds', title: 'Sounds', icon: 'sound' }, ...kids] };
}
