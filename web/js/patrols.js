// The patrolling profiles of a camera (src/api/patrols.rs): each as what the camera does, from preset to preset, always
// from top to bottom; the dialog in which one is made and changed; and what the menu of a live cell offers of them.
import { h, fill, icon, morph, svg, toast, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { confirmDialog, field, formDialog, menuAt, rowKeys } from './ui.js';
import { pickDialog } from './picker.js';
import { forgetThings } from './fields.js';
import { numberError } from './device.js';
import { usedQuestion } from './rules.js';

const STOPS_AT_MOST = 50;
const PLAIN = { speed: 1, time: 3 }; // what Milestone gives a movement nobody set
// The bounds of the service, in the form `numberError` reads.
const WAIT = { whole: true, MinValue: 0, MaxValue: 86400 };
const TIME = { whole: true, MinValue: 1, MaxValue: 3600 };
const SPEED = { MinValue: 0, MaxValue: 1 };
const GRIP = svg('M9,3H11V5H9V3M13,3H15V5H13V3M9,7H11V9H9V7M13,7H15V9H13V7M9,11H11V13H9V11M13,11H15V13H13V11M9,15H11V17H9V15M13,15H15V17H13V15M9,19H11V21H9V19M13,19H15V21H13V19Z');

const baseOf = (camera) => `patrols/${encodeURIComponent(camera.id)}`;
const failed = (e) => toast(e.message, { kind: 'bad' });
const read = async (camera) => { const r = await get(baseOf(camera)); return { ...r, items: [...r.items].sort(byNameOf), presets: [...r.presets].sort(byNameOf) }; };
const order = (camera, p, what) => post(`${baseOf(camera)}/${p.id}/${what}`).then(() => toast(`${what === 'start' ? 'Started' : 'Stopped'} patrolling “${p.name}”`, { kind: 'ok' }), failed);
const seconds = (n) => `${n.toLocaleString()} ${n === 1 ? 'second' : 'seconds'}`;

/**
 * What the menu of a live cell offers: the profiles to start, and to stop the one that runs; every one of them where the
 * recording server does not say in time whether one does. Nothing for a camera without profiles.
 */
export async function patrolEntries(camera) {
  const runs = get(`${baseOf(camera)}/running`).then((r) => r.id, () => undefined);
  const list = await read(camera).catch(() => null);
  if (!list?.items.length) return [];
  const on = await Promise.race([runs, new Promise((r) => { setTimeout(r, 1500); })]);
  const disabled = !list.may.go;
  const entry = (word, items, what) => {
    const one = (p, label) => ({ label, disabled, run: () => order(camera, p, what) });
    return !items.length ? null : items.length === 1 ? one(items[0], `${word} “${items[0].name}”`) : { label: word, disabled, items: items.map((p) => one(p, p.name)) };
  };
  // One that runs and is none of this list (made meanwhile) is not known either.
  const running = list.items.filter((p) => p.id === on);
  return [{ sep: true },
    entry('Start patrolling', list.items.filter((p) => !running.includes(p)), 'start'),
    on === null ? null : entry('Stop patrolling', running.length ? running : list.items, 'stop')];
}

/** The patrolling profiles of a camera with what the user may do with each: { el, add, load }. `add` is the button for a new one. */
export function patrolList(camera) {
  const base = baseOf(camera);
  let list = { items: [], presets: [], may: {} };
  const cards = h('div', { class: 'sto-list patrols' }, h('ak-empty', { kind: 'loading', heading: 'Reading the patrolling profiles' }));
  const addButton = h('button', { class: 'pill tiny', type: 'button', hidden: true, onclick: () => edit(null) }, 'New patrolling profile…');
  const presetName = (id) => list.presets.find((p) => p.id === id)?.name || 'Unknown preset';
  const block = (id) => h('div', { class: 'sto-block pt-stop' }, icon('pin'), h('span', {}, presetName(id)));
  const way = (text, m) => h('div', { class: 'sto-way' }, icon('arrow'), h('span', {}, h('span', {}, text), m ? h('span', { class: 'sec' }, `in ${seconds(m.time)} at speed ${m.speed.toLocaleString()}`) : null));
  const card = (p) => h('div', { class: 'sto-card', tabindex: '0', 'aria-label': p.name, dataset: { id: p.id } },
    h('div', { class: 'sto-top pt-head' }, h('span', {}, h('span', { class: 'sto-name' }, p.name), p.description ? h('span', { class: 'sec' }, p.description) : null),
      h('button', { class: 'pill tiny', type: 'button', 'aria-haspopup': 'menu', 'aria-label': `Actions for ${p.name}`, dataset: { more: '' } }, '⋯')),
    h('div', { class: 'sto-flow' },
      p.first ? way('To the first preset', p.first) : null,
      p.stops.map((s) => [block(s.preset), way(`After ${seconds(s.wait)}`, s.next)]),
      h('div', { class: 'sto-block sto-end' }, icon('repeat'), h('span', {}, 'From the top again'))),
    p.end ? h('div', { class: 'sto-flow pt-end' }, way('When it ends', p.end), block(p.end.preset)) : null);
  const paint = () => {
    addButton.hidden = !list.may.edit;
    addButton.disabled = !list.presets.length; // a profile goes to presets
    morph(cards, h('div', { class: 'sto-list patrols' }, list.items.length ? list.items.map(card) : h('ak-empty', { heading: 'No patrolling profiles' })));
  };
  async function load() {
    try { list = await read(camera); } catch (e) { addButton.hidden = true; fill(cards, h('ak-empty', { kind: 'error', heading: 'The patrolling profiles could not be read', text: e.message })); return; }
    paint();
  }
  const changed = async (job) => { await job; forgetThings(); await load(); };
  async function edit(p) {
    let name = '';
    if (await profileDialog(p, list.presets, (asked) => { name = asked.name; return changed(p ? put(`${base}/${p.id}`, asked) : post(base, asked)); })) toast(p ? 'Saved to Milestone' : `Added patrolling profile “${name}”`, { kind: 'ok' });
  }
  async function remove(p) {
    const used = await get(`${base}/${p.id}/usedby`).then((r) => r.users, () => null);
    if (await confirmDialog(usedQuestion(used), { title: `Delete patrolling profile “${p.name}”?`, ok: 'Delete', danger: true, run: () => changed(del(`${base}/${p.id}`)) })) toast(`Deleted patrolling profile “${p.name}”`, { kind: 'ok' });
  }
  const of = (el) => list.items.find((p) => p.id === el.dataset.id);
  const menu = (el, x, y) => {
    const p = of(el);
    if (!p) return;
    menuAt(x, y, [
      { label: 'Start patrolling', icon: 'play', disabled: !list.may.go, run: () => order(camera, p, 'start') },
      { label: 'Stop patrolling', icon: 'square', disabled: !list.may.go, run: () => order(camera, p, 'stop') }, { sep: true },
      { label: 'Edit…', icon: 'edit', key: 'Enter', disabled: !list.may.edit, run: () => edit(p) }, { sep: true },
      { label: 'Delete…', icon: 'trash', danger: true, key: 'Del', disabled: !list.may.edit, run: () => remove(p) },
    ], p.name);
  };
  rowKeys(cards, '.sto-card', { menu, open: (el) => { if (of(el) && list.may.edit) edit(of(el)); }, del: (el) => { if (of(el) && list.may.edit) remove(of(el)); } });
  cards.addEventListener('click', (e) => {
    const b = e.target.closest('[data-more]');
    if (b) { const at = b.getBoundingClientRect(); menu(b.closest('.sto-card'), at.left, at.bottom + 4); }
  });
  load();
  return { el: cards, add: addButton, load };
}

/**
 * The dialog of a profile: a new one, or `p` to change. The presets stand in the order the camera goes to them; the grip of one
 * moves it, dragged or with the arrow keys. `save` gets the whole profile. Answers whether it was saved.
 */
function profileDialog(p, presets, save) {
  const name = field('Name', { value: p?.name || '', maxlength: 256 });
  const description = field('Description', { value: p?.description || '', maxlength: 1024 });
  const own = h('ak-check', { checked: p?.transitions ? true : null }, 'Customise the movements');
  let stops = (p?.stops || []).map((s) => ({ ...s, next: { ...(s.next || PLAIN) } }));
  const first = { ...(p?.first || PLAIN) };
  const last = { ...(p?.end || PLAIN) };
  const options = () => presets.map((x) => h('option', { value: x.id }, x.name));
  const number = (label, of, key, def) => h('ak-field', { type: 'number', 'aria-label': label, value: String(of[key]), min: String(def.MinValue), max: String(def.MaxValue), step: def.whole ? '1' : 'any', class: 'pt-num', oninput: (e) => { of[key] = e.currentTarget.value; } });
  const movement = (word, m) => h('div', { class: 'sto-way pt-way' }, icon('arrow'), h('span', {}, word, number('Seconds of the movement', m, 'time', TIME), 'seconds at speed', number('Speed of the movement', m, 'speed', SPEED)));
  const rows = h('div', { class: 'pt-edit' });
  const add = h('button', { class: 'pill tiny', type: 'button', onclick: async () => {
    const chosen = await pickDialog({ title: 'Add presets', primary: 'Add', need: 'Pick a preset first.', placeholder: 'Search presets…', empty: 'No preset matches.', label: 'Presets', items: presets.map((x) => ({ id: x.id, name: x.name, icon: 'pin' })) });
    if (!chosen) return;
    stops.push(...chosen.map((x) => ({ preset: x.id, wait: stops.at(-1)?.wait ?? 5, next: { ...PLAIN } })));
    paint();
  } }, 'Add presets…');
  function paint(focus = -1) {
    fill(rows, own.checked && stops.length ? movement('To the first in', first) : null, stops.map((s, i) => {
      const what = presets.find((x) => x.id === s.preset)?.name || 'Unknown preset';
      return [h('div', { class: 'sto-block pt-row', dataset: { at: i } },
        h('button', { class: 'pt-grip', type: 'button', draggable: 'true', 'aria-label': `Move ${what}, place ${i + 1} of ${stops.length}`, 'aria-keyshortcuts': 'ArrowUp ArrowDown', prop: { innerHTML: GRIP } }),
        h('ak-select', { value: s.preset, 'aria-label': `Preset ${i + 1}`, onchange: (e) => { s.preset = e.currentTarget.value; } }, options()),
        'for', number(`Seconds at ${what}`, s, 'wait', WAIT), 'seconds',
        h('button', { class: 'pill tiny', type: 'button', 'aria-label': `Remove ${what}`, onclick: () => { stops.splice(i, 1); paint(Math.min(i, stops.length - 1)); } }, 'Remove')),
      own.checked ? movement(i === stops.length - 1 ? 'To the first again in' : 'To the next in', s.next) : null];
    }));
    add.disabled = stops.length >= STOPS_AT_MOST;
    if (focus >= 0) rows.querySelectorAll('.pt-grip')[focus]?.focus();
  }
  const move = (from, to) => { if (to < 0 || to >= stops.length || to === from) return; stops.splice(to, 0, ...stops.splice(from, 1)); paint(to); };
  const placeOf = (e) => { const row = e.target.closest?.('.pt-row'); return row ? Number(row.dataset.at) : -1; };
  rows.addEventListener('keydown', (e) => {
    const step = { ArrowUp: -1, ArrowDown: 1 }[e.key];
    if (!step || !e.target.closest('.pt-grip')) return;
    e.preventDefault();
    move(placeOf(e), placeOf(e) + step);
  });
  let dragged = -1;
  const unmark = () => rows.querySelectorAll('.before, .after').forEach((r) => r.classList.remove('before', 'after'));
  rows.addEventListener('dragstart', (e) => { if (!e.target.closest?.('.pt-grip')) return; dragged = placeOf(e); e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('application/x-oxc-stop', String(dragged)); e.dataTransfer.setDragImage(e.target.closest('.pt-row'), 12, 18); });
  rows.addEventListener('dragover', (e) => { const at = placeOf(e); if (dragged < 0 || at < 0) return; e.preventDefault(); e.dataTransfer.dropEffect = 'move'; unmark(); if (at !== dragged) e.target.closest('.pt-row').classList.add(at < dragged ? 'before' : 'after'); });
  rows.addEventListener('drop', (e) => { const at = placeOf(e); if (dragged < 0 || at < 0) return; e.preventDefault(); move(dragged, at); });
  rows.addEventListener('dragend', () => { dragged = -1; unmark(); });
  own.addEventListener('change', () => paint());

  const end = h('ak-select', { label: 'When it ends, go to', value: p?.end?.preset || '' }, h('option', { value: '' }, 'None'), options());
  const endBy = movement('In', last);
  const follow = () => { endBy.hidden = !end.value; };
  end.addEventListener('change', follow);
  follow();
  paint();

  const typed = (text, v, def) => { const wrong = numberError(text, def, v); if (wrong) throw new Error(wrong); return Number(v); };
  const by = (m) => ({ speed: typed('The speed', m.speed, SPEED), time: typed('The time of a movement', m.time, TIME) });
  return formDialog({ title: p ? `Patrolling profile “${p.name}”` : 'New patrolling profile', wide: true,
    body: [name, description, h('div', { class: 'caprow' }, h('span', { class: 'cap' }, 'Presets'), add), rows, own, end, endBy],
    primary: { label: p ? 'Save' : 'Add profile', run() {
      if (!name.value.trim()) throw new Error('Type a name.');
      if (!stops.length) throw new Error('Add a preset first.');
      const transitions = !!own.checked;
      return save({ name: name.value.trim(), description: description.value.trim(), transitions, first: transitions ? by(first) : null,
        stops: stops.map((s) => ({ preset: s.preset, wait: typed('The time at a preset', s.wait, WAIT), next: transitions ? by(s.next) : null })),
        end: end.value ? { preset: end.value, ...by(last) } : null });
    } } }).then((how) => how === 'saved');
}
