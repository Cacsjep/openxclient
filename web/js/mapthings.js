// The other items of a map (floorplan.js), beside cameras, links and areas: inputs, outputs, events, microphones, speakers, recording
// servers and the items of plug-ins. Here is what they are called, the icons any item may have, how one is picked out of Milestone's
// list, and what a press on one does: an output is switched, a user-defined event triggered, with the user's own login. What a
// plug-in offers on Milestone's own map is in the code of the plug-in and cannot be read.
import { h, toast } from './util.js';
import { get, post } from './api.js';
import { pickDialog } from './picker.js';
import { mi } from './mapicons.js';

/** type (the kind of Milestone's list), one of them, several, its icon on a map, its icon in a menu. */
export const THINGS = [
  ['inputEvents', 'Input', 'Inputs', 'input', 'input'],
  ['outputs', 'Output', 'Outputs', 'output', 'output'],
  ['userDefinedEvents', 'User-defined event', 'User-defined events', 'event', 'bolt'],
  ['microphones', 'Microphone', 'Microphones', 'microphone', 'mic'],
  ['speakers', 'Speaker', 'Speakers', 'speaker', 'bell'],
  ['recordingServers', 'Recording server', 'Recording servers', 'server', 'server'],
  ['mipItems', 'Plug-in item', 'Plug-in items', 'plugin', 'shapes'],
];
const of = (type) => THINGS.find(([t]) => t === type);
/** What an item is, in words: a plug-in item by its plug-in and kind. */
export const thingWord = (t) => t.sub || of(t.type)?.[1] || 'Item';
/** The icon of an item: its own, else that of its kind. */
export const thingIcon = (t) => t.icon || of(t.type)?.[3] || 'pin';
/** Whether two items are of one kind: plug-in items by the words of their plug-in and kind. */
export const sameKind = (a, b) => a.type === b.type && (a.type !== 'mipItems' || (a.sub || '') === (b.sub || ''));

/** The icons any item may have, and how the editor names them. */
export const ITEM_ICONS = [['camera', 'Camera'], ['input', 'Input'], ['output', 'Output'], ['event', 'Event'], ['microphone', 'Microphone'], ['speaker', 'Speaker'], ['server', 'Server'], ['plugin', 'Plug-in'],
  ['door', 'Door'], ['barrier', 'Barrier'], ['light', 'Light'], ['alarm', 'Alarm'], ['building', 'Building'], ['stairs', 'Stairs'], ['note', 'Note'], ['pin', 'Pin']];

/** The icons of a moving item: what moves; "pin" when none is given. */
export const MOVER_ICONS = [['pin', 'Pin'], ['person', 'Person'], ['car', 'Vehicle'], ['drone', 'Drone'], ['camera', 'Camera']];

/**
 * The choice of an icon. `value` the icon in use, `all` whether a box "Apply for all items of this kind" stands below it (ticked),
 * `pick(icon, forAll)` is told of a choice.
 */
export function iconField(choices, value, pick, { all = false } = {}) {
  const box = all ? h('ak-check', { checked: true }, 'Apply for all items of this kind') : null;
  const icons = h('div', { class: 'mp-sws mp-ics', role: 'radiogroup', 'aria-label': 'Icon' }, choices.map(([v, t]) => {
    const b = h('button', { type: 'button', class: 'mp-icb', role: 'radio', 'aria-checked': String(value === v), 'aria-label': t, title: t }, mi(v));
    b.addEventListener('click', () => { for (const o of icons.children) o.setAttribute('aria-checked', String(o === b)); pick(v, !!box?.checked); });
    return b;
  }));
  return h('div', { class: 'mp-f' }, h('span', {}, 'Icon'), icons, box);
}

/** Plug-in items as a tree: a folder per plug-in, in it a heading per kind. A plug-in with one kind shows it all the same: the same kind may be in two plug-ins. */
function pluginTree(flat) {
  const folders = new Map();
  for (const x of flat) {
    const [plugin, ...kind] = x.sub.split(' › ');
    const name = plugin || 'Other plug-ins';
    if (!folders.has(name)) folders.set(name, { id: `plugin\n${name}`, name, icon: 'folder', kids: [] });
    folders.get(name).kids.push({ ...x, sub: '', search: x.sub, group: kind.join(' › ') || 'Items' });
  }
  return [...folders.values()];
}

/** Picks items of a kind out of Milestone's list; answers [{ type, item, name, sub }], or null when nothing was chosen. `have`: ids on the map already, `most` how many items a map holds, `room` how many more. */
export async function pickThings(type, have, room, most) {
  const [, , many, , glyph] = of(type);
  let list;
  try { list = (await get(`rules/things/${type}`)).items || []; } catch (e) { toast(e.message, { kind: 'bad' }); return null; }
  const flat = list.filter((x) => x.id && !have.has(String(x.id).toLowerCase())).map((x) => ({ id: String(x.id).toLowerCase(), name: x.name || x.id, sub: x.sub || '', icon: glyph, off: !!x.off }));
  if (!flat.length) { toast(list.length ? `All ${many.toLowerCase()} are on this map already.` : `Milestone has no ${many.toLowerCase()}.`, { kind: 'warn' }); return null; }
  const got = await pickDialog({ title: `Add ${many.toLowerCase()}`, primary: 'Add', need: 'Tick at least one.', placeholder: 'Search…', empty: 'Nothing matches.', label: many, many: true, items: type === 'mipItems' ? pluginTree(flat) : flat,
    run: (chosen) => { if (chosen.length > room) throw new Error(`A map holds at most ${most} other items: ${room} more can be added.`); } });
  const by = new Map(flat.map((x) => [x.id, x]));
  return got?.length ? got.map((x) => ({ type, item: x.id, name: by.get(x.id)?.name || x.name, sub: type === 'mipItems' ? by.get(x.id)?.sub || '' : '' })) : null;
}

/** What a press on an item offers, for `menuAt`; none for a kind without an action. */
export function thingActions(t) {
  const act = (label, icon, path, body, did) => ({ label, icon, run: async () => { try { await post(path, body); toast(`${did} “${t.name}”`, { kind: 'ok' }); } catch (e) { toast(e.message, { kind: 'bad' }); } } });
  const id = encodeURIComponent(t.item);
  if (t.type === 'userDefinedEvents') return [act('Trigger', 'bolt', `events/userevents/${id}/trigger`, undefined, 'Triggered')];
  if (t.type !== 'outputs') return [];
  return [['activate', 'Activate', 'toggleon', 'Activated'], ['deactivate', 'Deactivate', 'toggleoff', 'Deactivated'], ['trigger', 'Trigger', 'bolt', 'Triggered']].map(([how, label, icon, did]) => act(label, icon, `devices/outputs/${id}/switch`, { do: how }, did));
}

const IO_WORDS = { active: 'Active', inactive: 'Inactive', unavailable: 'Not available' };
export const ioWord = (state) => IO_WORDS[state] || '';
/** Follows the states of inputs and outputs every 15 s while the page is looked at; `changed(states)` gets a map of id to state. Answers what ends it. */
export function watchIo(ids, changed) {
  let over = false;
  let timer = 0;
  const run = async () => {
    clearTimeout(timer);
    if (over) return;
    if (!document.hidden) {
      const parts = [];
      for (let i = 0; i < ids.length; i += 40) parts.push(ids.slice(i, i + 40)); // the most `status/io` takes at once
      try {
        const got = await Promise.all(parts.map((p) => get(`status/io?ids=${p.map(encodeURIComponent).join(',')}`)));
        if (!over) changed(new Map(got.flatMap((g) => g.items || []).map((x) => [String(x.id).toLowerCase(), x.state])));
      } catch { /* what was known stays; asked again */ }
    }
    if (!over) timer = setTimeout(run, 15000);
  };
  if (ids.length) run();
  return () => { over = true; clearTimeout(timer); };
}
