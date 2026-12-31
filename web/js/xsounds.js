// XRules, the sounds that "Play a sound" plays on speakers: a table with what a sound is used by, played, renamed and deleted, and the
// dialog that adds one. The page decodes and converts the file (`soundBytes` of xwords.js): the service parses no sound file.
import { h, fill, icon, toast, matches, findToggle, kept, keep, plural } from './util.js';
import { post, put, del } from './api.js';
import { formDialog, confirmDialog, menuAt } from './ui.js';
import { loadSounds, xsoundsList, xsoundsLimits, xsoundsError, whenXSoundsChange, NAME_AT_MOST } from './xstore.js';
import { soundBytes } from './xwords.js';

const SORT = 'oxc.sort.xrules.sounds';
const FILE_AT_MOST = 50 * 1024 * 1024; // a larger file is not even read
const ABOUT = 'Sounds are played on speakers by the action “Play a sound” of a rule. They are kept as telephone-quality sound (8 kHz), which is what a speaker takes.';

/** The bytes to upload of a file of any format the browser plays; a refusal is thrown as a sentence. */
async function converted(file) {
  if (file.size > FILE_AT_MOST) throw new Error('This file is too large.');
  const ctx = new AudioContext();
  let audio;
  try {
    audio = await ctx.decodeAudioData(await file.arrayBuffer());
  } catch {
    throw new Error('The browser cannot read this file as sound. Try WAV or MP3.');
  } finally {
    ctx.close().catch(() => {});
  }
  const most = xsoundsLimits().seconds;
  if (most && audio.duration > most) throw new Error(`A sound is at most ${most} seconds long; this one is ${Math.ceil(audio.duration)} seconds.`);
  return soundBytes(Array.from({ length: audio.numberOfChannels }, (_, i) => audio.getChannelData(i)), audio.sampleRate);
}

/** Why no sound can be added, or ''. */
const full = () => {
  const most = xsoundsLimits().sounds;
  return most && xsoundsList()?.length >= most ? `There are ${most} sounds already. Delete one to add another.` : '';
};

/** The dialog that adds a sound; answers it as stored, or null. */
export async function addSound() {
  if (!xsoundsList()) await loadSounds(); // the limits come with the list
  if (full()) { toast(full(), { kind: 'bad' }); return null; }
  // The file first, with the chooser of the computer, as an upload of every other page begins; then its name.
  const f = await new Promise((done) => {
    const input = h('input', { type: 'file', accept: 'audio/*' });
    input.addEventListener('change', () => done(input.files[0] || null));
    input.addEventListener('cancel', () => done(null));
    input.click();
  });
  if (!f) return null;
  const name = h('ak-field', { label: 'Name', value: f.name.replace(/\.[^.]*$/, '').slice(0, NAME_AT_MOST), maxlength: String(NAME_AT_MOST) });
  let stored = null;
  const done = await formDialog({ title: 'Add sound', body: [name, h('p', { class: 'hint' }, f.name)], primary: { label: 'Add', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    const bytes = await converted(f);
    stored = (await post(`xrules/sounds?name=${encodeURIComponent(n)}`, new Blob([bytes]))).sound;
    await loadSounds();
  } } });
  if (!done) return null;
  toast(`Added sound “${stored.name}”`);
  return stored;
}

function renameSound(s) {
  const name = h('ak-field', { label: 'Name', value: s.name, maxlength: String(NAME_AT_MOST) });
  return formDialog({ title: `Rename “${s.name}”`, body: name, primary: { label: 'Save', run: async () => {
    const n = String(name.value || '').trim();
    if (!n) throw new Error('A name is needed.');
    await put(`xrules/sounds/${s.id}`, { name: n });
    await loadSounds();
  } } });
}

async function removeSound(s) {
  const ok = await confirmDialog('It cannot be brought back.', { title: `Delete sound “${s.name}”?`, ok: 'Delete', danger: true, run: async () => { await del(`xrules/sounds/${s.id}`); await loadSounds(); } });
  if (ok) toast(`Deleted sound “${s.name}”`);
}

export function soundsView() {
  let term = '';
  let field = null; // the search field of the page actions
  let playing = null; // { id, audio }: one at a time
  const all = () => xsoundsList() || [];

  function hush() {
    if (!playing) return;
    const { audio } = playing;
    playing = null;
    audio.pause();
    audio.removeAttribute('src'); // ends the loading too
    paint();
  }

  function play(s) {
    const again = playing?.id === s.id;
    hush();
    if (again) return;
    const audio = new Audio(`api/xrules/sounds/${encodeURIComponent(s.id)}/audio`);
    const mine = { id: s.id, audio };
    playing = mine;
    const over = () => { if (playing === mine) hush(); };
    audio.addEventListener('ended', over);
    audio.play().catch(() => {
      if (playing !== mine) return; // stopped before it began
      over();
      toast(`“${s.name}” could not be played`, { kind: 'bad' });
    });
    paint();
  }

  const table = h('ak-table', { density: 'compact', empty: 'Nothing matches', label: 'Sounds', sort: kept(SORT) || 'name' });
  table.columns = [
    { key: 'name', label: 'Name', sort: true, render: ({ s }) => h('span', { 'data-tip': s.name }, s.name) },
    { key: 'length', label: 'Length', sort: true, render: ({ s }) => `${Number(s.seconds).toFixed(1)} s` },
    { key: 'used', label: 'Used by', sort: true, render: ({ s }) => (s.usedBy?.length ? h('span', { 'data-tip': s.usedBy.map((r) => r.name).join('\n') }, plural(s.usedBy.length, 'rule')) : '–') },
    { key: 'id', label: '', align: 'end', render: ({ s }) => {
      const on = playing?.id === s.id;
      return h('span', { class: 'xr-acts', dataset: { id: s.id } },
        h('button', { class: 'pill tiny icon', type: 'button', 'data-tip': on ? 'Stop' : 'Play', 'aria-label': `${on ? 'Stop' : 'Play'} ${s.name}`, onclick: () => play(s) }, icon(on ? 'pause' : 'play')),
        h('button', { class: 'pill tiny icon', type: 'button', 'data-tip': 'Rename', 'aria-label': `Rename ${s.name}`, onclick: () => renameSound(s) }, icon('edit')),
        h('button', { class: 'pill tiny icon danger', type: 'button', 'data-tip': 'Delete', 'aria-label': `Delete ${s.name}`, onclick: () => removeSound(s) }, icon('trash')));
    } },
  ];
  table.addEventListener('sort', () => keep(SORT, table.getAttribute('sort') || ''));

  const body = h('div', {});
  const el = h('div', { class: 'xr-points xr-connectors' }, body);
  body.addEventListener('contextmenu', (e) => {
    const id = e.target.closest('tbody tr')?.querySelector('[data-id]')?.dataset.id;
    const s = all().find((x) => String(x.id) === id);
    if (!s) return;
    e.preventDefault();
    menuAt(e.clientX, e.clientY, [
      { label: playing?.id === s.id ? 'Stop' : 'Play', icon: 'play', run: () => play(s) },
      { label: 'Rename…', icon: 'edit', run: () => renameSound(s) },
      { label: 'Delete…', icon: 'trash', danger: true, run: () => removeSound(s) },
    ], s.name);
  });

  const adder = h('button', { class: 'pill primary', type: 'button', onclick: () => addSound() }, 'Add sound…');

  function paint() {
    const why = full();
    adder.disabled = !!why;
    if (why) adder.dataset.tip = why; else delete adder.dataset.tip;
    if (!xsoundsList()) return fill(body, xsoundsError() ? h('ak-empty', { heading: xsoundsError() }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    if (!all().length) {
      return fill(body, h('ak-empty', { heading: 'No sounds yet', text: ABOUT },
        h('button', { class: 'pill small', type: 'button', onclick: () => addSound() }, 'Add sound…')));
    }
    const rows = all().filter((s) => matches(s.name, term))
      .map((s) => ({ s, id: s.id, name: s.name, length: s.seconds, used: s.usedBy?.length || 0, on: playing?.id === s.id }));
    if (body.firstChild !== table) fill(body, table);
    table.rows = rows;
  }

  const unlisten = whenXSoundsChange(() => {
    if (playing && !all().some((s) => s.id === playing.id)) hush();
    paint();
  });

  paint();
  return {
    el,
    adder,
    hush,
    load: loadSounds,
    /** The search for the page actions, empty each time it is put there. */
    finder() {
      term = '';
      paint(); // else the table stays filtered under an empty box
      field = h('ak-field', { type: 'search', placeholder: 'Search sounds…', oninput: (e) => { term = e.currentTarget.value; paint(); } });
      return findToggle(field, 'Search sounds');
    },
    stop() {
      unlisten();
      hush();
    },
  };
}
