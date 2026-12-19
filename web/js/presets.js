// The PTZ presets of a camera (src/api/presets.rs): the menu that sends it to one, of the icon on a
// live cell and of the PTZ layer, and the list in which they are made and changed, with the patrolling
// profiles (patrols.js) below it, as a dialog of the Viewing mode and as the tab Presets of the camera page.
import { h, fill, morph, toast, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { confirmDialog, field, formDialog, menuAt, rowKeys, tag, tags, working } from './ui.js';
import { pickDialog } from './picker.js';
import { forgetThings } from './fields.js';
import { usedQuestion, usedWords } from './rules.js';
import { patrolEntries, patrolList } from './patrols.js';

const NAME_AT_MOST = 256;
const DESCRIPTION_AT_MOST = 1024;
const SEARCH_FROM = 15; // a menu of more presets than this begins with a search

const read = async (base) => { const r = await get(base); return { items: [...r.items].sort(byNameOf), may: r.may }; };
const baseOf = (camera) => `presets/${encodeURIComponent(camera.id)}`;
const failed = (e) => toast(e.message, { kind: 'bad' });

/**
 * The menu at `button` with the presets of `camera` ({ id, name }): a choice sends it there. `send(name)` is tried first, for
 * the PTZ layer, whose socket ends a move before it goes; it answers false when it could not, and then the service is asked.
 */
export async function presetMenu(camera, button, send = () => false) {
  const base = baseOf(camera);
  const patrols = patrolEntries(camera);
  let list;
  try { list = await read(base); } catch (e) { failed(e); return; }
  const more = await patrols;
  if (!button.isConnected) return;
  const { items, may } = list;
  const go = (p) => { if (!send(p.name)) post(`${base}/go`, { name: p.name }).catch(failed); };
  const search = async () => {
    const r = await pickDialog({ title: `Presets of ${camera.name}`, primary: 'Go to preset', need: 'Pick a preset first.', placeholder: 'Search presets…', empty: 'No preset matches.', label: 'Presets', many: false, items: items.map((p) => ({ id: p.id, name: p.name, icon: 'pin' })) });
    if (r?.length) go(r[0]);
  };
  const at = button.getBoundingClientRect();
  menuAt(at.left, at.bottom, [
    ...(items.length > SEARCH_FROM && may.go ? [{ label: 'Search…', run: search }, { sep: true }] : []),
    ...(items.length ? items.map((p) => ({ label: p.name, disabled: !may.go, run: () => go(p) })) : [{ label: 'No presets', disabled: true }]),
    ...more,
    ...(may.edit ? [{ sep: true }, { label: 'Save this position…', run: () => add(camera) }, { label: 'Edit presets…', run: () => editPresets(camera) }] : []),
  ], `Presets of ${camera.name}`);
}

/** Name and description; `run` gets them. */
const about = (title, label, p, run) => {
  const name = field('Name', { value: p?.name || '', maxlength: NAME_AT_MOST });
  const description = field('Description', { value: p?.description || '', maxlength: DESCRIPTION_AT_MOST });
  return formDialog({ title, body: [name, description], primary: { label, run: () => run({ name: name.value.trim(), description: description.value.trim() }) } });
};

/** A new preset. Where the camera stands is asked for now: a rule may move it away while a name is typed. */
async function add(camera, after = null) {
  let position;
  try { position = await get(`${baseOf(camera)}/position`); } catch (e) { failed(e); return; }
  let name = '';
  const outcome = await about('Save this position', 'Save', null, async (asked) => {
    name = asked.name;
    await post(baseOf(camera), { ...asked, position });
    forgetThings();
    await after?.();
  });
  if (outcome) toast(`Saved preset “${name}”`, { kind: 'ok' });
}

/** The presets of a camera as rows with what the user may do with each: { el, add }. `add` are the buttons for a new one and for those stored in the camera; `after` runs when one was changed. */
function presetList(camera, after) {
  const base = baseOf(camera);
  let list = { items: [], may: {} };
  const rows = h('div', { class: 'group presets' }, h('ak-empty', { kind: 'loading', heading: 'Reading the presets' }));
  const addButton = h('button', { class: 'pill tiny', type: 'button', hidden: true, onclick: () => add(camera, async () => { await load(); after(); }) }, 'Save this position…');
  // Those stored in the camera take the place of these: asked first when there are any.
  const takeOver = async () => {
    let now;
    try { now = await get(`${base}/usedby`); } catch (e) { failed(e); return; }
    let count = null;
    const run = () => changed(post(`${base}/import`).then((r) => { count = r.presets; }));
    const used = now.users === null ? ' Whether a rule or a patrolling profile uses them could not be read.' : now.users.length ? ` They are used by ${usedWords(now.users).join(', ')}, which then ${now.users.length === 1 ? 'misses' : 'miss'} them.` : '';
    const many = now.presets !== 1;
    const done = now.presets
      ? await confirmDialog(`The ${many ? `${now.presets} presets` : 'preset'} in Milestone ${many ? 'are' : 'is'} deleted and cannot be brought back.${used}`, { title: 'Get the presets from the camera?', ok: 'Delete and get', danger: true, run })
      : await working('Getting the presets from the camera…', run);
    if (done) toast(count === null ? 'Got the presets from the camera' : count ? `Got ${count} preset${count === 1 ? '' : 's'} from the camera` : 'The camera has no presets', { kind: 'ok' });
  };
  const fromCamera = h('button', { class: 'pill tiny', type: 'button', hidden: true, onclick: takeOver }, 'Get from camera…');
  const row = (p) => h('div', { class: 'row', tabindex: '0', 'aria-label': p.name, dataset: { id: p.id } },
    h('span', { class: 'grow' }, h('span', { class: 'title' }, p.name), p.description ? h('span', { class: 'sub' }, p.description) : null),
    p.default || p.locked ? tags(p.default ? tag('star', 'Default') : null, p.locked ? tag('lock', 'Locked') : null) : null,
    h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${p.name}`, dataset: { more: '' } }, '⋯'));
  const paint = () => {
    addButton.hidden = fromCamera.hidden = !list.may.edit;
    morph(rows, h('div', { class: 'group presets' }, list.items.length ? list.items.map(row) : h('ak-empty', { heading: 'No presets' })));
  };
  async function load() {
    try { list = await read(base); } catch (e) { fill(rows, h('ak-empty', { kind: 'error', heading: 'The presets could not be read', text: e.message })); return; }
    paint();
  }
  const changed = async (job) => { await job; forgetThings(); await load(); after(); };
  const todo = {
    go: (p) => post(`${base}/go`, { name: p.name }).catch(failed),
    rename: async (p) => { if (await about('Name and description', 'Save', p, (asked) => changed(put(`${base}/${p.id}`, asked)))) toast('Saved to Milestone', { kind: 'ok' }); },
    position: async (p) => {
      let position;
      try { position = await get(`${base}/position`); } catch (e) { failed(e); return; }
      if (await confirmDialog('The position it has now is lost.', { title: `Set preset “${p.name}” to where the camera stands?`, ok: 'Set position', run: () => changed(put(`${base}/${p.id}`, { position })) })) toast(`Preset “${p.name}” has the new position`, { kind: 'ok' });
    },
    default: (p) => working('Setting the default preset…', () => changed(post(`${base}/${p.id}/default`)), `“${p.name}” is the default preset`),
    lock: (p) => working(p.locked ? 'Unlocking the preset…' : 'Locking the preset…', () => changed(put(`${base}/${p.id}`, { locked: !p.locked })), `${p.locked ? 'Unlocked' : 'Locked'} preset “${p.name}”`),
    delete: async (p) => {
      const used = await get(`${base}/${p.id}/usedby`).then((r) => r.users, () => null);
      // Milestone keeps a preset a patrolling profile goes to: said instead of a question it would refuse.
      const patrols = (used || []).filter((u) => u.kind === 'patrol');
      if (patrols.length) { toast(`Preset “${p.name}” is used by ${usedWords(patrols).join(', ')}. Take it out there first.`, { kind: 'warn' }); return; }
      if (await confirmDialog(usedQuestion(used), { title: `Delete preset “${p.name}”?`, ok: 'Delete', danger: true, run: () => changed(del(`${base}/${p.id}`)) })) toast(`Deleted preset “${p.name}”`, { kind: 'ok' });
    },
  };
  const of = (el) => list.items.find((p) => p.id === el.dataset.id);
  const editable = (p) => p && list.may.edit && (!p.locked || list.may.lock);
  const menu = (el, x, y) => {
    const p = of(el);
    if (!p) return;
    const edit = editable(p);
    menuAt(x, y, [
      { label: 'Go to preset', icon: 'next', disabled: !list.may.go, run: () => todo.go(p) }, { sep: true },
      { label: 'Name and description…', icon: 'edit', key: 'Enter', disabled: !edit, run: () => todo.rename(p) },
      p.device ? null : { label: 'Set to this position…', icon: 'pin', disabled: !edit, run: () => todo.position(p) }, // else it is changed in the camera
      p.default ? null : { label: 'Make default', icon: 'star', disabled: !edit, run: () => todo.default(p) },
      list.may.lock ? { label: p.locked ? 'Unlock' : 'Lock', icon: 'lock', run: () => todo.lock(p) } : null,
      { label: 'Delete…', icon: 'trash', danger: true, key: 'Del', disabled: !edit, run: () => todo.delete(p) },
    ], p.name);
  };
  rowKeys(rows, '.row', { menu, open: (el) => { if (editable(of(el))) todo.rename(of(el)); }, del: (el) => { if (editable(of(el))) todo.delete(of(el)); } });
  rows.addEventListener('click', (e) => {
    const b = e.target.closest('[data-more]');
    if (b) { const at = b.getBoundingClientRect(); menu(b.closest('.row'), at.left, at.bottom + 4); }
  });
  load();
  return { el: rows, add: h('span', { class: 'tag-chips' }, fromCamera, addButton) };
}

/** The presets of a camera and below them its patrolling profiles, each with the button for a new one. */
export function presetsPane(camera) {
  const patrols = patrolList(camera);
  const presets = presetList(camera, patrols.load);
  const head = (word, add) => h('div', { class: 'caprow' }, h('span', { class: 'cap' }, word), add);
  return [head('Presets', presets.add), presets.el, head('Patrolling', patrols.add), patrols.el];
}

function editPresets(camera) {
  const d = h('ak-dialog', { label: `Presets of ${camera.name}`, class: 'wide' }, h('div', { class: 'presets-pane' }, presetsPane(camera)), h('button', { slot: 'foot', class: 'pill primary', type: 'button', 'data-close': true }, 'Close'));
  d.addEventListener('close', (e) => { if (e.target === d) setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  d.open();
}
