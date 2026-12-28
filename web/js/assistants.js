// AI Assistant under System > OpenXClient, for administrators (api\assistants.rs): the entries (an address that speaks
// the OpenAI chat API, a model, a key), each switched on by itself and for those it names, and what the assistant may
// do. The service calls the
// addresses, never the browser. A key is written here and never read back: the page only learns that there is one.
import { h, fill, icon, toast, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { S, onReset } from './state.js';
import { confirmDialog, formDialog, loading, said, tag, tags, run, unfilled } from './ui.js';
import { card } from './sheet.js';
import { pickDialog, userItems } from './picker.js';

let data = null;
let error = '';
let asked = 0;
let painter = null; // the page while it is shown
onReset(() => { asked++; data = null; error = ''; });
const tell = () => painter?.();

/** Reads the settings again; the last reading started counts, and what was read stays after a failure. */
async function load() {
  const mine = ++asked;
  try {
    const r = await get('settings/assistant');
    if (mine !== asked) return;
    data = { ...r, entries: (r.entries || []).sort(byNameOf) };
    error = '';
  } catch (e) {
    if (mine === asked) error = e.message;
  } finally {
    if (mine === asked) tell();
  }
}

/** Saves what changed of the use; the switches stand as the service has them afterwards. */
async function save(part) {
  Object.assign(data, part); // the next press builds on this one while it is on its way
  await run(() => put('settings/assistant', part));
  await load();
}

/** The host of an address, and whether it is another computer than the service's own. */
function hostOf(address) {
  try {
    const url = new URL(address);
    const name = url.hostname.replace(/\.$/, '');
    const own = name === 'localhost' || name.endsWith('.localhost') || /^127\.\d+\.\d+\.\d+$/.test(name) || name === '[::1]' || name.startsWith('[::ffff:7f');
    return { host: url.host, origin: url.origin, outside: !own };
  } catch {
    return { host: '', origin: '', outside: false };
  }
}

// ---------- who an entry is for

const userOf = (sid) => (S.data.users || []).find((u) => u.sid.toUpperCase() === sid);
const userName = (sid) => userOf(sid)?.displayName || (S.loaded ? `User that is gone (${sid})` : sid);
const groupNames = (ids) => (S.data.groups || []).filter((g) => ids.includes(String(g.id))).map((g) => g.name).sort();
const whoUses = (used) => [used.admins ? 'Administrators' : null, ...groupNames(used.groups), ...used.users.map(userName).sort()].filter(Boolean).join(', ') || 'nobody';

/** The "Used by" of the dialog: `used` is changed by it. Users and user groups are chosen as in the XVideo-Wall node of XRules. */
function usedByPart(used) {
  const row = (label, ctl) => h('div', { class: 'row' }, h('span', { class: 'sec cam-key' }, label), h('span', { class: 'grow cam-ctl' }, ctl));
  const chooser = (label, names, choose) => {
    const said = h('span', { class: 'grow link-said' });
    const paint = () => { said.textContent = names().join(', ') || 'None'; };
    paint();
    return row(label, h('span', { class: 'link-ctl' }, said, h('button', { class: 'pill tiny', type: 'button', 'aria-label': `Choose the ${label.toLowerCase()}`, onclick: async () => { await choose(); paint(); } }, 'Choose…')));
  };
  const admins = h('ak-switch', { checked: used.admins || null, 'aria-label': 'Administrators' });
  admins.addEventListener('change', () => { used.admins = !!admins.checked; });
  const users = chooser('Users', () => used.users.map(userName), async () => {
    // A chosen user that is gone stays in the list, so that they can be taken out.
    const gone = used.users.filter((sid) => !userOf(sid)).map((sid) => ({ id: sid, name: 'User that is gone', sub: sid, icon: 'user' }));
    const r = await pickDialog({ title: 'Users', many: true, picked: new Set(used.users), items: [...gone, ...userItems(S.data.users || [])], placeholder: 'Search users…', label: 'Users', sort: false });
    if (r) used.users = r.map((x) => x.id);
  });
  const groups = chooser('User groups', () => groupNames(used.groups), async () => {
    const items = [...(S.data.groups || [])].sort(byNameOf).map((g) => ({ id: String(g.id), name: g.name, icon: 'group' }));
    const r = await pickDialog({ title: 'User groups', many: true, picked: new Set(used.groups), items, placeholder: 'Search user groups…', label: 'User groups' });
    if (r) used.groups = r.map((x) => x.id);
  });
  return h('div', { class: 'wiz-part' }, h('span', { class: 'cap' }, 'Used by'), h('div', { class: 'group' }, row('Administrators', admins), groups, users));
}

// ---------- the dialog of an entry, new or there

// What the dialog can fill in. The page's own: the service stores the address, not which of these it was.
const PRESETS = [
  { value: 'claude', label: 'Claude', name: 'Claude', address: 'https://api.anthropic.com/v1' },
  { value: 'openai', label: 'OpenAI', name: 'OpenAI', address: 'https://api.openai.com/v1' },
  { value: 'ollama', label: 'Ollama (this computer)', name: 'Ollama', address: 'http://127.0.0.1:11434/v1' },
  { value: 'lmstudio', label: 'LM Studio (this computer)', name: 'LM Studio', address: 'http://127.0.0.1:1234/v1' },
  { value: 'llamacpp', label: 'llama.cpp (this computer)', name: 'llama.cpp', address: 'http://127.0.0.1:8080/v1' },
  { value: 'other', label: 'Other', name: '', address: '' },
];
const trimmed = (address) => String(address || '').trim().replace(/\/+$/, '');
const presetOf = (address) => PRESETS.find((p) => p.address && p.address === trimmed(address))?.value || 'other';

function entryDialog(entry = null) {
  const field = (label, value, props = {}) => h('ak-field', { label, value: value || '', ...props });
  const provider = h('ak-select', { label: 'Provider', value: entry ? presetOf(entry.address) : null, placeholder: 'Choose…' }, PRESETS.map((p) => h('option', { value: p.value }, p.label)));
  const f = {
    name: field('Name', entry?.name, { maxlength: '256' }),
    address: field('Address', entry?.address, { placeholder: 'https://api.example/v1', hint: 'The base of the API, with tools: Claude’s own for api.anthropic.com, else one like that of OpenAI.' }),
    model: field('Model', entry?.model, { maxlength: '200' }),
    // The key goes out and never comes back: this field is empty whenever the dialog opens.
    key: unfilled(field('Key', '', { type: 'password', placeholder: entry?.keySet ? 'stored · type a new one to replace it' : '' })),
    untrusted: h('ak-switch', { checked: entry?.untrusted || null }, 'Allow untrusted certificate'),
  };
  const clear = entry?.keySet ? h('ak-switch', {}, 'Remove the key') : null;
  const was = entry?.usedBy;
  // A new entry is offered to the administrators unless the person unticks them.
  const used = { admins: entry ? !!was?.admins : true, groups: (was?.groups || []).map(String), users: [...(was?.users || [])] };
  const before = entry ? hostOf(entry.address) : null;
  const sent = h('p', { class: 'hint' });
  // The kit puts the box into the element itself: only the words inside their own span are ever written.
  const agreeSays = h('span');
  const agree = h('ak-check', {}, agreeSays);
  const sends = h('div', { class: 'wiz-part' }, sent, agree);
  let host = null;
  const showSends = () => {
    const now = hostOf(f.address.value.trim());
    sends.hidden = !now.outside;
    if (now.host === host) return;
    host = now.host;
    sent.textContent = `What a question needs is sent to ${host}: the question, and names and settings of cameras, servers, users and roles the tools read. No pictures, no passwords, no keys.`;
    agreeSays.textContent = `Names and settings are sent to ${host}`;
    // Said once for a server: a stored entry there was saved with it.
    agree.checked = !!before && before.outside && before.origin === now.origin;
  };
  showSends();

  // The model is typed, or chosen of what the server listed; a name the list does not hold is typed.
  // Shown once the server was asked (its list, or the field to type when it has none), and for an entry that has its model.
  const modelBox = h('div', { class: 'wiz-part' }, f.model);
  modelBox.hidden = !entry?.model;
  let pick = null;
  const modelNow = () => String((pick ? pick.value : f.model.value) || '').trim();
  const NO_MODEL = 'Press Connect to choose a model, or type it.';
  /** Nothing to send without a model: the field, or the list that was read, is shown and takes the keys. */
  const askModel = () => { modelBox.hidden = false; (pick || f.model).focus?.(); };
  const typeModel = (value) => { pick = null; f.model.value = value; fill(modelBox, f.model); };
  const chooseModel = (names) => {
    const value = names.length === 1 ? names[0] : modelNow();
    const all = value && !names.includes(value) ? [value, ...names] : names;
    pick = h('ak-select', { label: 'Model', value: value || null, placeholder: 'Choose a model' },
      all.map((n) => h('option', { value: n }, n)), h('option', { value: '' }, 'Another model…'));
    pick.addEventListener('change', () => { if (!pick.value) { typeModel(''); f.model.focus?.(); } });
    fill(modelBox, pick);
  };
  /** What the form says of the server: the address, and the typed key or else the stored one. */
  const reach = () => {
    const body = { address: f.address.value.trim(), untrusted: !!f.untrusted.checked };
    if (f.key.value) body.apiKey = String(f.key.value);
    else if (entry && !clear?.checked) body.id = entry.id;
    return body;
  };

  const found = h('div', { role: 'status' });
  let listing = 0;
  /** A list belongs to the address and key it was read with. */
  const forget = () => { listing++; fill(found); if (pick) typeModel(modelNow()); };
  const connect = h('button', { class: 'pill small', type: 'button' }, 'Connect');
  connect.addEventListener('click', async () => {
    const mine = ++listing;
    fill(found, loading('Asking the server').el);
    try {
      const r = await post('settings/assistant/models', reach());
      if (mine !== listing) return;
      modelBox.hidden = false;
      if (r.models.length) { chooseModel(r.models); fill(found); }
      else fill(found, said('warn', 'The server lists no models. Type the model.', 'warn', 'wraps'));
    } catch (e) {
      if (mine !== listing) return;
      modelBox.hidden = false;
      typeModel(modelNow());
      fill(found, said('warn', e.message, 'bad', 'wraps'));
    }
  });
  f.address.addEventListener('input', () => {
    provider.value = f.address.value.trim() ? presetOf(f.address.value) : null;
    showSends();
    forget();
  });
  f.key.addEventListener('input', forget);
  clear?.addEventListener('change', forget);
  provider.addEventListener('change', () => {
    const p = PRESETS.find((x) => x.value === provider.value);
    const name = f.name.value.trim();
    if (!name || PRESETS.some((x) => x.name === name)) f.name.value = p.name;
    // "Other" empties only an address a preset had filled in.
    if (p.address || presetOf(f.address.value) !== 'other') {
      // A model belongs to its provider.
      if (p.address !== trimmed(f.address.value)) typeModel('');
      f.address.value = p.address;
    }
    showSends();
    forget();
  });

  const result = h('div', { role: 'status' });
  let turn = 0;
  const test = h('button', { class: 'pill small wiz-narrow', type: 'button' }, 'Test');
  test.addEventListener('click', async () => {
    const mine = ++turn;
    if (!modelNow()) { fill(result, said('warn', NO_MODEL, 'bad', 'wraps')); askModel(); return; }
    fill(result, loading('Asking the server').el);
    let line;
    try {
      const r = await post('settings/assistant/test', { ...reach(), model: modelNow() });
      const after = r.ms < 950 ? `${r.ms} ms` : `${(r.ms / 1000).toFixed(1)} s`;
      line = r.tools ? said('done', `Answered in ${after} and calls tools.`, 'on') : said('warn', `Answered in ${after}, but called no tool.`, 'warn', 'wraps');
    } catch (e) {
      line = said('warn', e.message, 'bad', 'wraps');
    }
    if (mine === turn) fill(result, line);
  });

  const bodyOf = () => {
    const body = { name: f.name.value.trim(), address: f.address.value.trim(), model: modelNow(), untrusted: !!f.untrusted.checked, usedBy: used };
    if (f.key.value) body.apiKey = String(f.key.value);
    if (clear?.checked) body.clearKey = true;
    if (!sends.hidden) body.sends = !!agree.checked;
    if (entry) body.modified = entry.modified;
    return body;
  };
  return formDialog({
    title: entry ? `Assistant “${entry.name}”` : 'New assistant', wide: true,
    // Two columns, the assistant and who it is for; in this order for the keyboard too, and one under the other where narrow.
    body: [h('div', { class: 'wiz-two as-form' },
      h('div', { class: 'wiz-part' }, provider, f.name, f.address, h('div', { class: 'as-key' }, f.key, connect), clear, found, modelBox, f.untrusted, test, result),
      h('div', { class: 'wiz-part' }, usedByPart(used), sends))],
    ready: () => setTimeout(() => (entry ? f.name : provider).focus?.(), 60),
    primary: { label: entry ? 'Save' : 'Add', run: async () => {
      if (!modelNow()) { askModel(); throw new Error(NO_MODEL); }
      if (entry) await put(`settings/assistant/entries/${entry.id}`, bodyOf());
      else await post('settings/assistant/entries', bodyOf());
      await load();
    } },
  });
}

async function removeEntry(e) {
  const done = await confirmDialog('Its key is deleted with it.', { title: `Delete “${e.name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`settings/assistant/entries/${e.id}`); await load(); } });
  if (done) toast(`Deleted “${e.name}”`, { kind: 'ok' });
}

// ---------- the page

export function assistantsPage(main, { chrome }) {
  chrome({ title: 'AI Assistant', icon: 'comment', actions: [h('button', { class: 'pill primary', type: 'button', onclick: () => entryDialog() }, 'Add assistant')] });
  const box = h('div', { class: 'mp-tile' });
  let namesShown = '';
  // The names "used by" is said with.
  const signature = () => JSON.stringify([S.loaded, (S.data.groups || []).map((g) => [g.id, g.name]), (S.data.users || []).map((u) => [u.sid, u.displayName])]);

  const switchRow = (text, on, change) => {
    const el = h('ak-switch', { checked: on || null, 'aria-label': text });
    el.addEventListener('change', () => change(!!el.checked));
    return h('div', { class: 'row' }, h('span', { class: 'grow' }, text), el);
  };
  const entry = (e) => {
    const on = h('ak-switch', { checked: e.on || null, 'aria-label': `${e.name}: switched on` });
    // The list is read again either way: the switch stands as the service has it.
    on.addEventListener('change', async () => { await run(() => put(`settings/assistant/entries/${e.id}`, { on: !!on.checked, modified: e.modified })); await load(); });
    return h('div', { class: 'row' },
      icon('comment', 'go'),
      h('span', { class: 'grow' }, h('span', { class: 'title' }, e.name), h('span', { class: 'sub' }, `${e.address} · ${e.model} · Used by: ${whoUses(e.usedBy)}`)),
      tags(...[e.untrusted ? tag('warn', 'Untrusted certificate allowed') : null, e.keySet ? tag('lock', 'Key stored') : null].filter(Boolean)),
      on,
      h('button', { class: 'pill small', type: 'button', onclick: () => entryDialog(e) }, 'Edit'),
      h('button', { class: 'pill small danger', type: 'button', 'aria-label': `Delete ${e.name}`, onclick: () => removeEntry(e) }, icon('trash')));
  };

  const paint = () => {
    if (!data) return fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    namesShown = signature();
    return fill(box,
      data.entries.length ? h('div', { class: 'group' }, data.entries.map(entry)) : h('ak-empty', { heading: 'No assistant yet. Add one to ask questions in the smart bar.' }),
      card('What it may do', [
        switchRow('Answer questions and open things', data.answers, (answers) => save({ answers })),
        switchRow('Propose changes, made only after a press on the card', data.changes, (changes) => save({ changes })),
        switchRow('Include disabled devices', data.includeDisabled, (includeDisabled) => save({ includeDisabled })),
      ], { icon: 'tune', cls: 'as-may' }));
  };
  painter = paint;
  fill(main, box);
  paint();
  load();
  return {
    update: () => { if (data && signature() !== namesShown) paint(); return true; },
    stop: () => { if (painter === paint) painter = null; },
  };
}
