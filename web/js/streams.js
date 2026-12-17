// The video streams of a camera: one table, a column per stream in use. What a stream is used for (live,
// recording, the two defaults, gaps filled from the camera) stands on the stream itself, above its settings.
// Streams are added and removed like any other change: kept until "Save", then sent as the whole list,
// which the service carries out (`PUT cameras/{id}/streams`). Combinations that cannot be are not offered.
import { h, fill, icon, byName } from './util.js';
import { sameId } from './state.js';
import { menuAt } from './ui.js';
import { cell, label, shown, HIDDEN } from './sheet.js';

const PATH = [0, 'use'];
const KEYS = ['streamReferenceId', 'name', 'liveMode', 'liveDefault', 'recordTo', 'defaultPlayback', 'useEdge'];
const LIVE = [['WhenNeeded', 'When needed'], ['Always', 'Always'], ['Never', 'Never']];
// The tracks of a recording (the same on every camera of the test system): what Milestone calls "Primary recording" and "Secondary recording".
const PRIMARY = '16ce3aa1-5f93-458a-abe5-5c95d9ed1372';
// The settings most looked for first; what is not named here follows by its name.
const FIRST = ['codec', 'resolution', 'FPS', 'compression', 'controlMode', 'controlPriority', 'targetBitrate', 'maxBitrate', 'retentionTime', 'maxGOPMode', 'maxGOPSize', 'zStrength', 'zGopMode', 'zFpsMode', 'zGopLength', 'streamingMode', 'includeDate', 'includeTime'];
const place = (k) => (FIRST.includes(k) ? FIRST.indexOf(k) : FIRST.length);

const first = (cfg) => cfg.streams?.[0]?.stream;
const defsOf = (cfg) => cfg.definitions?.streams?.[0]?.stream?.[0] || {};
const offeredBy = (cfg) => (defsOf(cfg).streamReferenceId?.options || []).map((o) => ({ ref: o.value, title: o.displayName || String(o.value) }));
const tracksOf = (cfg) => (defsOf(cfg).recordTo?.options || []).map((o) => String(o.value ?? '')).filter(Boolean);

/** What Milestone has, once per reading: a list put back to this is no change. */
const read = new WeakMap();
function savedOf(cfg) {
  if (!read.has(cfg)) read.set(cfg, { streams: (first(cfg) || []).map((s) => Object.fromEntries(KEYS.filter((k) => s[k] !== undefined).map((k) => [k, s[k] ?? '']))), was: (first(cfg) || []).map((s) => s.streamReferenceId) });
  return read.get(cfg);
}
/** What a stream is used for, in words. */
export function useWords(cfg, s) {
  const words = [s.liveDefault ? 'default for live' : '', s.liveMode === 'WhenNeeded' ? '' : `live ${(LIVE.find(([v]) => v === s.liveMode)?.[1] || String(s.liveMode)).toLowerCase()}`,
    s.recordTo ? `${sameId(s.recordTo, primaryOf(cfg)) ? 'primary' : 'secondary'} recording` : '', s.defaultPlayback ? 'default for playback' : '', s.useEdge ? 'fills gaps from the camera' : ''].filter(Boolean);
  return words.join(', ') || 'live when needed';
}
/**
 * Several cameras in one table (many.js) whose streams are not used alike: `cfg.uses.differ()` asks for the list
 * of one of them. Until one is taken only the settings can be changed, not the streams.
 */
const apart = (cfg, x) => !!cfg.uses && !x.edit('streams').get(PATH);
/** The streams in use as they are on the page now. */
const listOf = (cfg, x) => (x.edit('streams').get(PATH) || savedOf(cfg)).streams;
const primaryOf = (cfg) => { const t = tracksOf(cfg); return t.find((v) => sameId(v, PRIMARY)) || t[0] || PRIMARY; };
const titleOf = (cfg, s, i) => s.name || offeredBy(cfg).find((o) => sameId(o.ref, s.streamReferenceId))?.title || `Stream ${i + 1}`;

/** How many values differ from what Milestone has: for the save bar. */
export function streamChanges(now, was) {
  const of = (list, s) => list.find((o) => sameId(o.streamReferenceId, s.streamReferenceId));
  return now.streams.reduce((n, s) => { const o = of(was.streams, s); return n + (o ? KEYS.filter((k) => s[k] !== o[k]).length : 1); }, 0) + was.streams.filter((s) => !of(now.streams, s)).length;
}

/**
 * The list after `key` of the stream at `i` became `value`, with what follows from it: one default for
 * live, one for playback and one stream per track, so the stream that had it gives it up (a track is
 * swapped with the primary); playback goes by a stream that is recorded; what is not recorded has no gaps.
 */
function afterChange(list, i, key, value, primary) {
  const next = list.map((s) => ({ ...s }));
  const me = next[i];
  if (key === 'recordTo' && value) {
    const other = next.find((s, j) => j !== i && sameId(s.recordTo, value));
    if (other) { other.recordTo = sameId(value, primary) ? me.recordTo : ''; if (!other.recordTo) other.useEdge = false; }
  }
  if ((key === 'liveDefault' || key === 'defaultPlayback') && value) for (const s of next) s[key] = false;
  me[key] = value;
  if (key === 'liveDefault' && me.liveMode === 'Never') me.liveMode = 'WhenNeeded';
  if (key === 'recordTo') { if (!value) me.useEdge = false; playback(next, primary); }
  for (const s of next) if (s.liveMode === 'Never' && !s.recordTo) s.liveMode = 'WhenNeeded'; // Milestone refuses a stream that is neither live nor recorded
  return next;
}
function playback(list, primary) {
  const recorded = list.filter((s) => s.recordTo);
  if (!recorded.length) return;
  for (const s of list) if (!s.recordTo) s.defaultPlayback = false;
  if (!recorded.some((s) => s.defaultPlayback)) (recorded.find((s) => sameId(s.recordTo, primary)) || recorded[0]).defaultPlayback = true;
}
/** Why the stream cannot be taken out, or nothing. */
function whyStays(list, s, primary) {
  if (list.length < 2) return 'A camera needs one stream';
  if (sameId(s.recordTo, primary)) return 'Give the primary recording to another stream first';
  return s.liveDefault ? 'Make another stream the default for live first' : '';
}
function without(list, i, primary) {
  const next = list.filter((_, j) => j !== i).map((s) => ({ ...s }));
  playback(next, primary);
  return next;
}

/** Where the settings of a stream are: [the part, its place in the list, the values, their definitions]. */
function settingsOf(cfg, s, alone) {
  const parts = Array.isArray(cfg.settings) ? cfg.settings : [];
  for (const [p, part] of parts.entries()) {
    const list = part?.stream;
    if (!Array.isArray(list)) continue;
    let at = list.findIndex((o) => sameId(o?.streamReferenceId, s.streamReferenceId));
    if (at < 0 && alone && list.length === 1) at = 0;
    if (at >= 0) { const d = cfg.definitions?.settings?.[p]?.stream; return [p, at, list[at], d?.[at] || d?.[0] || {}]; }
  }
  return null;
}
function settingEntries(cfg, s, alone, left) {
  const found = settingsOf(cfg, s, alone);
  if (!found) return [];
  const [p, at, values, defs] = found;
  return Object.entries(values).filter(([k, v]) => !HIDDEN.has(k) && !defs[k]?.hidden && !left(k) && (v === null || typeof v !== 'object'))
    .map(([k, v]) => ({ part: 'settings', path: [p, 'stream', at, k], k, text: label(k), v, def: defs[k] }));
}

/** Sets the list: what is as Milestone has it is no change. */
function put(cfg, x, streams) {
  const saved = savedOf(cfg);
  const now = { streams, was: saved.was };
  x.edit('streams').set(PATH, streamChanges(now, saved) ? now : saved, saved);
}

/** The rows of what a stream is used for: [key, label, the control of stream `i` or nothing where there is no choice]. */
function uses(cfg, x, done) {
  const list = listOf(cfg, x);
  const defs = defsOf(cfg);
  const can = x.edit('streams').can;
  const primary = primaryOf(cfg);
  const set = (i, key, value) => { put(cfg, x, afterChange(list, i, key, value, primary)); done(); };
  const said = (text) => h('span', { class: 'set-said' }, text);
  const pick = (text, now, options, to) => {
    const word = options.find(([v]) => String(v) === String(now))?.[1] ?? String(now ?? '–');
    if (!can || options.length < 2) return said(word);
    const el = h('ak-select', { value: String(now), 'aria-label': text, class: 'cam-in' }, options.map(([v, t]) => h('option', { value: String(v) }, t)));
    el.addEventListener('change', (e) => { if (e.target === el) to(String(e.detail ?? el.value)); });
    return el;
  };
  const one = (i, key, text) => (list[i][key] ? h('span', { class: 'set-one' }, icon('tick'), 'Yes') : can ? h('button', { class: 'pill tiny', type: 'button', 'aria-label': `Make ${titleOf(cfg, list[i], i)} the ${text.toLowerCase()}`, onclick: () => set(i, key, true) }, 'Make default') : said('No'));
  const recorded = list.filter((s) => s.recordTo);
  const held = list.some((s) => sameId(s.recordTo, primary));
  return [
    ['liveMode', 'Live', (s, i) => pick('Live', s.liveMode, LIVE.filter(([v]) => v !== 'Never' || (!s.liveDefault && s.recordTo) || s.liveMode === 'Never'), (v) => set(i, 'liveMode', v))],
    ['liveDefault', 'Default for live', (s, i) => (list.length > 1 && s.liveMode !== 'Never' ? one(i, 'liveDefault', 'Default for live') : null)],
    // The primary recording is never just taken away: another stream takes it over. Without one there is no secondary.
    ['recordTo', 'Recording', (s, i) => pick('Recording', s.recordTo || '', sameId(s.recordTo, primary) ? [[s.recordTo, 'Primary']] : [['', 'None'], ...tracksOf(cfg).filter((v) => held || sameId(v, primary) || sameId(v, s.recordTo)).map((v) => [v, sameId(v, primary) ? 'Primary' : 'Secondary'])], (v) => set(i, 'recordTo', v))],
    ['defaultPlayback', 'Default for playback', (s, i) => (recorded.length > 1 && s.recordTo ? one(i, 'defaultPlayback', 'Default for playback') : null)],
    ['useEdge', 'Fill gaps from the camera', (s, i) => {
      if (!s.recordTo || s.useEdge === undefined) return null;
      if (!can || defs.useEdge?.canSet === false) return said(s.useEdge ? 'Yes' : 'No');
      const el = h('ak-switch', { checked: !!s.useEdge, 'aria-label': `Fill gaps from the camera: ${titleOf(cfg, s, i)}` });
      el.addEventListener('change', () => set(i, 'useEdge', !!el.checked));
      return el;
    }],
  ];
}

/** Every value of the streams in use, for the search. `left(key)`: what is not shown. */
export function streamEntries(cfg, x, left) {
  if (!Array.isArray(first(cfg))) return [];
  const list = listOf(cfg, x);
  return list.flatMap((s, i) => {
    const group = titleOf(cfg, s, i);
    const use = apart(cfg, x) ? [] : uses(cfg, x, () => x.redraw()).filter(([, , of]) => of(s, i)).map(([k, text, of]) => ({ tab: 'Settings', group, part: 'streams', path: [0, 'use', i, k], k, text, v: k === 'liveMode' ? LIVE.find(([v]) => v === s[k])?.[1] : k === 'recordTo' ? (!s[k] ? 'None' : sameId(s[k], primaryOf(cfg)) ? 'Primary' : 'Secondary') : s[k] ? 'Yes' : 'No', def: null, ctl: () => of(s, i) }));
    return [...use, ...settingEntries(cfg, s, list.length === 1, left).map((e) => ({ ...e, tab: 'Settings', group }))];
  });
}

let differ = true; // of several streams only what is not the same, until asked for all
/** The table. Drawn anew by itself after a change; the rest of the page stays as it is. */
export function streamTable(cfg, x, left) {
  if (!Array.isArray(first(cfg))) return h('ak-empty', { heading: 'Not available', text: 'Milestone did not give the streams to the service.' });
  const box = h('div', { class: 'set-streams' });
  const edit = x.edit('streams');
  const primary = primaryOf(cfg);
  const paint = (go = '') => {
    const was = go || document.activeElement?.closest?.('.set-streams [data-at]')?.dataset.at;
    const list = listOf(cfg, x);
    const offered = offeredBy(cfg);
    const mixed = apart(cfg, x);
    const free = offered.filter((o) => !list.some((s) => sameId(s.streamReferenceId, o.ref)));
    const add = (o) => { put(cfg, x, [...list, savedOf(cfg).streams.find((s) => sameId(s.streamReferenceId, o.ref) && !s.liveDefault && !s.recordTo) || { streamReferenceId: o.ref, name: o.title, liveMode: 'WhenNeeded', liveDefault: false, recordTo: '', defaultPlayback: false, useEdge: false }]); paint(`${list.length}|liveMode`); };
    // Streams that differ by their number only are alike: the next one is taken. Else the camera's names are offered.
    const alike = new Set(free.map((o) => o.title.replace(/\d+/g, ''))).size < 2;
    const addButton = edit.can && !mixed && free.length ? h('button', { class: 'pill tiny', type: 'button', 'data-at': 'add', onclick: (e) => { if (alike) return add(free[0]); const r = e.currentTarget.getBoundingClientRect(); return menuAt(r.left, r.bottom + 4, free.map((o) => ({ label: o.title, run: () => add(o) })), 'Add stream'); } }, 'Add stream') : null;
    const remove = (s, i) => {
      if (!edit.can || mixed || (list.length < 2 && offered.length < 2)) return null;
      const why = whyStays(list, s, primary);
      const name = titleOf(cfg, s, i);
      return h('button', { class: 'set-x', type: 'button', 'aria-disabled': why ? 'true' : null, 'data-tip': why || 'Remove stream', 'aria-label': `Remove ${name}${why ? `: ${why}` : ''}`, onclick: () => {
        if (why) return;
        const set = x.edit('settings');
        for (const e of settingEntries(cfg, s, false, () => false)) { set.bad?.(e.path, false); set.set(e.path, e.v, e.v); } // what was typed for it goes with it
        put(cfg, x, without(list, i, primary));
        paint('add');
      } }, icon('minuscircle'));
    };
    const name = (s, i) => {
      if (mixed) return h('span', { class: 'set-said' }, titleOf(cfg, s, i));
      const e = { part: 'streams', path: ['name', i], k: 'name', text: 'Name', v: titleOf(cfg, s, i), def: { canSet: defsOf(cfg).name?.canSet !== false, valueType: 'string', own: true, maxLength: 200 } };
      let typed;
      const own = { edit: () => ({ can: edit.can, get: () => typed?.trim() || undefined, set: (_, v) => { typed = v; } }) };
      return cell(e, own, () => put(cfg, x, afterChange(listOf(cfg, x), i, 'name', typed?.trim() || e.v, primary)));
    };
    const each = list.map((s) => settingEntries(cfg, s, list.length === 1, left));
    const keys = [...new Set(each.flat().map((e) => e.k))].sort((a, b) => place(a) - place(b) || byName(label(a), label(b)));
    const now = (e) => (e ? shown(x.edit('settings').get(e.path) ?? e.v, e.def) : '');
    const rows = keys.map((k) => [k, each.map((es) => es.find((e) => e.k === k))]);
    const some = rows.filter(([, es]) => list.length < 2 || !differ || es.some((e) => now(e) !== now(es[0]) || now(e) === 'Different' || (e && x.edit('settings').typed(e.path) !== undefined)));
    // After a setting only the marks follow: the row stays where it is, and so does what the pointer is on its way to.
    const marks = () => { for (const [k, es] of some) es.forEach((e, i) => box.querySelector(`[data-at="${i}|${k}"]`)?.classList.toggle('other', !!(i && e && now(e) !== now(es[0])))); };
    const td = (key, i, inner, cls = '') => h('td', { class: cls, 'data-at': `${i}|${key}` }, inner);
    fill(box, h('div', { class: 'set-scroll' }, h('table', { class: `set-table${list.length < 4 ? ' few' : ''}` },
      h('thead', {}, h('tr', {}, h('th', {}, 'Video stream'), list.map((s, i) => h('th', { scope: 'col' }, h('span', { class: 'set-th' }, name(s, i), remove(s, i)))), h('th', { class: 'end' }, addButton))),
      h('tbody', {},
        mixed ? h('tr', { class: 'use' }, h('th', { scope: 'row' }, 'Used for'), h('td', { colspan: String(list.length), 'data-at': 'uses' }, edit.can ? h('button', { class: 'set-val set-mixed', type: 'button', 'aria-label': 'Used for: Different', onclick: async () => {
          const taken = await cfg.uses.differ();
          if (taken) { put(cfg, x, taken.map((s) => ({ ...s }))); paint('0|liveMode'); }
        } }, 'Different') : h('span', { class: 'set-said' }, 'Different')), h('td', {})) : uses(cfg, x, () => paint()).map(([k, text, of]) => [k, text, list.map(of)]).filter(([, , cells]) => cells.some(Boolean)).map(([k, text, cells]) => h('tr', { class: 'use' }, h('th', { scope: 'row' }, text), cells.map((c, i) => td(k, i, c)), h('td', {}))),
        some.map(([k, es]) => h('tr', {}, h('th', { scope: 'row' }, label(k)), es.map((e, i) => td(k, i, e ? cell(e, x, marks) : null, i && e && now(e) !== now(es[0]) ? 'other' : '')), h('td', {})))))),
      list.length > 1 && keys.length ? h('button', { class: 'link set-more', type: 'button', 'data-at': 'more', onclick: () => { differ = !differ; paint('more'); } }, differ ? 'Show what is the same too' : 'Show only what differs') : null);
    if (was) { const at = [...box.querySelectorAll('[data-at]')].find((el) => el.dataset.at === was) || box.querySelector('[data-at="add"]'); (at?.matches('button') ? at : at?.querySelector('button, ak-switch [tabindex], input'))?.focus(); }
  };
  paint();
  return box;
}
