// The list of XRules as last read, for the tree and the page (xrules.js), and its folder in the tree under "Rules and
// events". Read when the folder is first opened or the page is, and again after every change; administrators only.
import { get } from './api.js';
import { S, onReset } from './state.js';
import { byNameOf } from './util.js';

let list = null;
let error = '';
let asked = 0;
let busy = 0;
const listeners = new Set();
onReset(() => { asked++; list = null; error = ''; });
export const xrulesList = () => list;
export const xrulesError = () => error;
export function whenXRulesChange(fn) { listeners.add(fn); return () => listeners.delete(fn); }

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
  if (mine === asked) for (const fn of [...listeners]) fn();
}
export const needXRules = () => { if (S.admin && !list && !busy && !error) loadXRules(); };

const note = (key, title, tip = '') => ({ key, kind: 'note', title, icon: 'info', tone: 'off', tip });

/** The folder "XRules": "Data points" and then the rules; one that is off is shown as a rule of Milestone that is off. */
export function xrulesNode() {
  const rules = list
    ? (list.length ? list.map((r) => ({ key: `xrules/${r.id}`, kind: 'xrule', title: r.name, icon: 'flow', tone: r.enabled ? '' : 'off', tip: [r.name, r.enabled ? null : 'Switched off'].filter(Boolean).join('\n') }))
      : [note('xrules/none', 'No rules')])
    : [error ? note('xrules/failed', 'Could not read them. Press F5 to try again.', error) : note('xrules/wait', 'Reading…')];
  return { key: 'xrules', kind: 'xrfolder', title: 'XRules', icon: 'flow', kids: [{ key: 'xrules/points', kind: 'page', title: 'Data points', icon: 'database' }, ...rules] };
}
