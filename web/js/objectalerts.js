// The alerts of Object watch as this user has them in this browser (AGENTS.md 4.5.11): what objectwatch.js tells of a hit, with
// an id and the state New or Closed, for the alarm panel (alarms.js) to list among Milestone's alarms. They are our own: nothing
// of them is sent to the service or to Milestone. The last 200 are kept in the browser without their small pictures, which are
// held until the page is loaded again.
//
//   startAlerts() / stopAlerts()      after the sign-in (after startWatches), at sign-out
//   objectAlerts()                    newest first: what objectwatch.js said, plus { id, state: 'new' | 'closed', read }
//   onObjectAlerts(fn)                told of every change of the list. Answers the stop
//   closeAlert(id) / closeAlerts(ids)
//   openAlert(idOrAlert)              the dialog of one, in the Viewing mode; takes an alert of alerts() of objectwatch.js too
//   isAlertId(id)                     its id is no id of a Milestone alarm: it begins "oa-", a GUID never does
import { svg, keep, kept, toast } from './util.js';
import { view } from './nav.js';
import { S, onReset } from './state.js';
import { alerts, onAlert, showsAlerts } from './objectwatch.js';

/** An eye in outline, as Object watch has it (Material Design Icons "eye-outline"). */
export const EYE = svg('M12,9A3,3 0 0,1 15,12A3,3 0 0,1 12,15A3,3 0 0,1 9,12A3,3 0 0,1 12,9M12,4.5C17,4.5 21.27,7.61 23,12C21.27,16.39 17,19.5 12,19.5C7,19.5 2.73,16.39 1,12C2.73,7.61 7,4.5 12,4.5M3.18,12C4.83,15.36 8.24,17.5 12,17.5C15.76,17.5 19.17,15.36 20.82,12C19.17,8.64 15.76,6.5 12,6.5C8.24,6.5 4.83,8.64 3.18,12Z');
const AT_MOST = 200;
export const isAlertId = (id) => String(id).startsWith('oa-');

let active = false;
let key = '';
let items = []; // newest first
let off = null;
const listeners = new Set();
let known = new WeakMap(); // the object objectwatch.js told → the id it has here

export const objectAlerts = () => items;
export function onObjectAlerts(fn) { listeners.add(fn); return () => listeners.delete(fn); }
const tell = () => { for (const fn of [...listeners]) fn(); };

const text = (v) => (typeof v === 'string' ? v.slice(0, 120) : null);
const num = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : null);

/** An alert as it is kept, without its picture; null for what is none. What the browser kept is taken as any outside input. */
function clean(x) {
  if (!x || typeof x !== 'object') return null;
  const one = {
    watch: text(x.watch) ?? '', camera: text(x.camera), cameraName: text(x.cameraName), name: text(x.name) ?? '',
    time: num(x.time), kind: num(x.kind), kindName: text(x.kindName), sure: num(x.sure), box: null, w: num(x.w), h: num(x.h),
    use: x.use === 'count' ? 'count' : '', count: num(x.count),
  };
  if (!one.camera || one.cameraName === null || one.kindName === null || one.sure === null || !(one.time > 0 && one.time < 1e14)) return null;
  if (one.use && one.count === null) return null;
  if (Array.isArray(x.box) && x.box.length === 4 && x.box.every((v) => num(v) !== null) && one.w > 0 && one.h > 0) one.box = [...x.box];
  return one;
}

function stored() {
  let list;
  try { list = JSON.parse(kept(key) || '[]'); } catch { return []; }
  if (!Array.isArray(list)) return [];
  return list.slice(0, AT_MOST).map((x) => {
    const one = clean(x);
    const id = text(x?.id);
    return one && id && isAlertId(id) ? { ...one, id, state: x.state === 'closed' ? 'closed' : 'new', read: true, picture: null } : null;
  }).filter(Boolean);
}

/**
 * Written into what is stored now, not over it: another tab may have closed an alert or taken one in since this one last
 * read. Closed stays closed, and an alert only the other tab has is kept.
 */
function save() {
  const mine = new Map(items.map((a) => [a.id, a]));
  const others = [];
  for (const a of stored()) {
    const one = mine.get(a.id);
    if (!one) others.push(a);
    else if (a.state === 'closed') one.state = 'closed';
  }
  if (others.length) items = [...items, ...others].sort((x, y) => y.time - x.time).slice(0, AT_MOST);
  keep(key, JSON.stringify(items.map(({ picture, read, ...one }) => one)));
}

function take(alert) {
  const one = clean(alert);
  if (!one) return null;
  const id = `oa-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
  const picture = typeof alert.picture === 'string' && alert.picture.startsWith('data:image/jpeg;') ? alert.picture : null;
  const made = { ...one, id, state: 'new', read: false, picture };
  items = [made, ...items].slice(0, AT_MOST);
  known.set(alert, id);
  save();
  tell();
  return made;
}

// Another tab of this user wrote the list: taken over, with the pictures this one holds.
function onStorage(e) {
  if (e.key !== key) return;
  const mine = new Map(items.map((a) => [a.id, a]));
  items = stored().map((a) => (mine.has(a.id) ? { ...mine.get(a.id), state: a.state } : a));
  tell();
}

export function startAlerts() {
  if (active) return;
  active = true;
  key = `oxc.alerts.${String(S.user || '').toLowerCase()}`;
  items = stored();
  off = onAlert(take); // stopWatches() forgets who listens: asked again at every start
  window.addEventListener('storage', onStorage);
  tell();
}

export function stopAlerts() {
  if (!active) return;
  active = false;
  off?.();
  off = null;
  window.removeEventListener('storage', onStorage);
  items = [];
  known = new WeakMap();
  tell();
}
onReset(stopAlerts);

export function closeAlerts(ids) {
  const which = new Set(ids);
  if (!items.some((a) => a.state === 'new' && which.has(a.id))) return;
  items = items.map((a) => (which.has(a.id) ? { ...a, state: 'closed' } : a));
  save();
  tell();
}
export const closeAlert = (id) => closeAlerts([id]);

export function openAlert(which) {
  if (!active) return;
  let one;
  if (typeof which === 'string') one = items.find((a) => a.id === which);
  else {
    const id = known.get(which);
    one = items.find((a) => (id ? a.id === id : a.watch === which?.watch && a.time === which?.time && a.camera === which?.camera && a.kind === which?.kind));
    // Dropped from the 200 here, or told before this module listened: taken in while objectwatch.js still has it.
    if (!one && alerts().includes(which)) one = take(which);
  }
  if (!one) { toast('This alert is gone.', { kind: 'warn' }); return; }
  view(`alarm/${one.id}`); // the alarm panel opens it, as it opens an alarm a link names (alarms.js)
}

showsAlerts(openAlert); // the "Show" of a hit's toast
