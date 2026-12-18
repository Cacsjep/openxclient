// Dashboards: OpenXClient's own objects (api\dashboards.rs) that show widgets instead of a camera (buttons, a clock, alarms,
// states, an audio stream, a picture). Administrators make and change them on their page under View items (viewitems.js,
// `dashboardEditor`); a viewer sees one in a tab of its own or in a cell of a view of XProtect, which names it by its id
// (`dashboardShown`). Everything is drawn as text through h(); what the service hands over it has checked, and an address is
// checked here again with the address this page was opened with.
import { h, icon, toast, when } from './util.js';
import { get, post } from './api.js';
import { confirmDialog, menuAt } from './ui.js';
import { pickDialog } from './picker.js';
import { view as openInViewing } from './nav.js';

export const COLS = 24;
export const ROWS = 24;
const COLOURS = [['red', 'Red'], ['orange', 'Orange'], ['green', 'Green'], ['blue', 'Blue'], ['grey', 'Grey']];
/** The kinds, in the order of the menu: word, icon, size when added. */
export const KINDS = {
  button: { word: 'Button', icon: 'bolt', w: 6, h: 4 },
  clock: { word: 'Clock and text', icon: 'clock', w: 8, h: 4 },
  alarms: { word: 'Alarms', icon: 'bell', w: 12, h: 8 },
  state: { word: 'State', icon: 'server', w: 8, h: 5 },
  audio: { word: 'Audio stream', icon: 'mic', w: 8, h: 3 },
  image: { word: 'Image', icon: 'image', w: 8, h: 6 },
};
/** The shapes a dashboard is drawn in, wherever it shows: its widgets keep their proportions. */
export const SHAPES = [['16:9', 'Wide (16:9)'], ['4:3', 'Classic (4:3)'], ['1:1', 'Square (1:1)'], ['9:16', 'Upright (9:16)']];
const ratio = (shape) => { const [w, hh] = String(shape || '16:9').split(':').map(Number); return w > 0 && hh > 0 ? w / hh : 16 / 9; };
const ACTIONS = [['event', 'Trigger a user-defined event'], ['activate', 'Activate an output'], ['deactivate', 'Deactivate an output'], ['trigger', 'Trigger an output']];

/** Why an address is not shown, or '' when it may be: https, a host, no login in it, never this service or this computer
 * Checked again where it is drawn: the page may be opened by another name. */
export function addressError(raw) {
  let u;
  try { u = new URL(String(raw || '').trim()); } catch { return 'This is not an address of a page.'; }
  if (u.protocol !== 'https:') return 'Only addresses that begin with https:// are shown.';
  if (u.username || u.password) return 'An address must not carry a user name or password.';
  const host = u.hostname.replace(/\.$/, '').toLowerCase();
  const own = location.hostname.replace(/\.$/, '').toLowerCase();
  if (!host || host === own || host === 'localhost' || host.endsWith('.localhost') || /^127\.|^\[?::1\]?$|^0\.0\.0\.0$|^\[?::\]?$/.test(host)) return 'A dashboard does not show pages of OpenXClient or of this computer.';
  return '';
}

const hostOf = (url) => { try { return new URL(url).host; } catch { return ''; } };

/** What a button does, in words. */
const doesWords = (a) => (a?.kind === 'event' ? `Triggers “${a.name || 'a user-defined event'}”` : a?.kind === 'output' ? `${{ activate: 'Activates', deactivate: 'Deactivates', trigger: 'Triggers' }[a.how]} the output “${a.name || 'an output'}”` : '');

/** A button pressed: after its question, with the user's own login; Milestone decides. */
async function press(w, button) {
  if (w.ask && !(await confirmDialog(w.ask, { title: w.text, ok: w.text }))) return;
  button.disabled = true;
  try {
    if (w.action.kind === 'event') await post(`events/userevents/${w.action.id}/trigger`);
    else await post(`devices/outputs/${w.action.id}/switch`, { what: w.action.how });
    toast(`${doesWords(w.action).replace(/^Triggers/, 'Triggered').replace(/^Activates/, 'Activated').replace(/^Deactivates/, 'Deactivated')}`, { kind: 'ok' });
  } catch (e) { toast(e.message, { kind: 'bad' }); } finally { button.disabled = false; }
}


// What several widgets show is read once for all of them: every Alarms widget of the page shares one reading of the open
// alarms, every State widget one of the system status. The service limits the alarm list per user and minute (20) and
// the alarm panel counts against the same limit, so a widget never asks for itself. After a refusal it waits a minute.
const readings = new Map(); // path -> { takers: Set, timer, last }
function share(path, ms, take) {
  let r = readings.get(path);
  if (!r) {
    r = { takers: new Set(), timer: 0, last: undefined };
    readings.set(path, r);
    const round = async () => {
      let wait = ms;
      if (!document.hidden) {
        try { r.last = await get(path); for (const t of r.takers) t(r.last); } catch (e) { if (e.status === 429) wait = 60000; /* the last state stays */ }
      }
      if (r.takers.size) r.timer = setTimeout(round, wait);
    };
    r.round = round;
  }
  r.takers.add(take);
  if (r.last !== undefined) take(r.last);
  if (r.takers.size === 1) r.round();
  return () => { r.takers.delete(take); if (!r.takers.size) { clearTimeout(r.timer); readings.delete(path); } };
}

/** One widget as the Viewing mode draws it; `editing` draws it without anything live (no picture, sound or readings). */
function drawWidget(w, { editing = false } = {}) {
  const box = h('div', { class: `dw dw-${w.kind}`, style: `left:${(w.x / COLS) * 100}%;top:${(w.y / ROWS) * 100}%;width:${(w.w / COLS) * 100}%;height:${(w.h / ROWS) * 100}%` });
  const stops = [];
  // No title is an empty text: append() would write a null as "null".
  const title = (text) => (text ? h('div', { class: 'dw-title' }, text) : '');
  if (w.kind === 'button') {
    const b = h('button', { type: 'button', class: `dw-button c-${w.colour}`, title: doesWords(w.action) }, w.text);
    if (!editing) b.addEventListener('click', (e) => { e.stopPropagation(); press(w, b); });
    else b.tabIndex = -1;
    box.append(b);
  } else if (w.kind === 'clock') {
    const time = h('div', { class: 'dw-time' });
    const day = h('div', { class: 'dw-sub' });
    const paint = () => { const now = new Date(); time.textContent = when(now, w.seconds ? 'time' : 'minute'); day.textContent = [w.date ? when(now, 'weekday') : '', w.note].filter(Boolean).join(' · '); };
    paint();
    if (!editing) { const t = setInterval(paint, 1000); stops.push(() => clearInterval(t)); }
    box.append(time, day);
  } else if (w.kind === 'alarms') {
    const list = h('div', { class: 'dw-list' });
    box.append(title('Alarms'), list);
    const show = (alarms) => {
      const rows = alarms.sort((a, b) => (a.priority?.level ?? 9) - (b.priority?.level ?? 9) || String(b.time).localeCompare(String(a.time))).slice(0, w.most);
      list.replaceChildren(...(rows.length ? rows.map((a) => h('button', { type: 'button', class: `dw-alarm p${a.priority?.level ?? 0}`, onclick: (e) => { e.stopPropagation(); if (!editing) openInViewing(`alarm/${a.id}`); } },
        h('span', { class: 'dw-dot' }), h('span', { class: 'dw-grow' }, [a.name, a.source].filter(Boolean).join(' – ')), h('span', { class: 'dw-sub' }, when(a.time, 'minute')))) : [h('div', { class: 'dw-sub' }, 'No open alarms')]));
    };
    if (editing) show([]);
    else stops.push(share('alarms?state=open', 15000, (a) => show([...(a.alarms || [])])));
  } else if (w.kind === 'state') {
    const list = h('div', { class: 'dw-list' });
    box.append(title(w.of === 'cameras' ? 'Cameras' : 'Recording servers'), list);
    const line = (tone, iconName, text) => h('div', { class: `dw-state t-${tone}` }, icon(iconName), h('span', {}, text));
    const show = (s) => {
      if (!s?.ready) { list.replaceChildren(h('div', { class: 'dw-sub' }, 'Not known yet')); return; }
      const c = s.counts;
      if (w.of === 'cameras') list.replaceChildren(...[line('ok', 'done', `${c.online} online`), c.offline ? line('bad', 'error', `${c.offline} offline`) : null, c.unlicensed ? line('warn', 'error', `${c.unlicensed} not licensed`) : null, line('off', 'pulse', `${c.recording} recording`)].filter(Boolean));
      else list.replaceChildren(...(s.recorders || []).map((r) => line(r.ok ? 'ok' : 'bad', r.ok ? 'done' : 'error', `${r.name}${r.ok ? '' : ' – not connected'}`)));
    };
    if (!editing) stops.push(share('status/system', 15000, show));
    else list.replaceChildren(h('div', { class: 'dw-sub' }, w.of === 'cameras' ? 'Online, offline, recording' : 'Connected or not'));
  } else {
    const bad = addressError(w.url);
    if (w.kind === 'audio') {
      box.append(title(w.title || hostOf(w.url)), bad || editing ? h('div', { class: 'dw-sub' }, bad || hostOf(w.url)) : h('audio', { controls: true, preload: 'none', src: w.url, referrerpolicy: 'no-referrer' }));
    } else if (bad) box.append(title(w.title), h('div', { class: 'dw-sub dw-said' }, bad));
    else if (editing) box.append(title(w.title || KINDS[w.kind].word), h('div', { class: 'dw-sub dw-said' }, icon(KINDS[w.kind].icon), hostOf(w.url)));
    else {
      const img = h('img', { class: 'dw-img', alt: w.title || hostOf(w.url), referrerpolicy: 'no-referrer' });
      const load = () => { const u = new URL(w.url); u.searchParams.set('_', Date.now()); img.src = u.toString(); };
      load();
      const t = setInterval(() => { if (!document.hidden) load(); }, w.every * 1000);
      stops.push(() => clearInterval(t));
      box.append(img, h('div', { class: 'dw-host' }, w.title || hostOf(w.url)));
    }
  }
  return { el: box, stop: () => stops.forEach((s) => s()) };
}

/** A dashboard as the Viewing mode draws it, in its shape and as large as its place allows. */
function dashboardCell(d) {
  const widgets = (d?.widgets || []).map((w) => drawWidget(w));
  const board = h('div', { class: 'dash' }, widgets.map((w) => w.el));
  if (!widgets.length) board.append(h('div', { class: 'vw-empty' }, 'An empty dashboard'));
  const el = h('div', { class: 'dash-fit', style: `--ar:${ratio(d?.shape)}` }, board);
  return { el, destroy: () => widgets.forEach((w) => w.stop()) };
}

/** A dashboard named by its id (a tab, a cell of a view): read and drawn; gone or not shared, it says so. */
export function dashboardShown(id) {
  const el = h('div', { class: 'dash-host' });
  let shown = null;
  let over = false;
  const say = (text) => el.replaceChildren(h('div', { class: 'vw-empty' }, icon('widgets'), text));
  get(`viewing/dashboards/${encodeURIComponent(id)}`).then((d) => {
    if (over) return;
    shown = dashboardCell(d);
    el.replaceChildren(shown.el);
  }).catch((e) => { if (!over) say(e.status === 404 ? 'This dashboard is gone.' : e.status === 403 ? 'This dashboard is not shared with you.' : e.message); });
  return { el, destroy: () => { over = true; shown?.destroy(); } };
}

/** Whether a place on the grid is free of the other widgets (`but` is the one that moves). */
function fits(widgets, at, but = null) {
  if (at.x < 0 || at.y < 0 || at.w < 1 || at.h < 1 || at.x + at.w > COLS || at.y + at.h > ROWS) return false;
  return widgets.every((o) => o === but || at.x >= o.x + o.w || o.x >= at.x + at.w || at.y >= o.y + o.h || o.y >= at.y + at.h);
}
/** The first free place for a new widget: its own size, else smaller ones. */
function freePlace(widgets, kind) {
  const k = KINDS[kind];
  for (const [w, hh] of [[k.w, k.h], [Math.ceil(k.w / 2), Math.ceil(k.h / 2)], [3, 2]]) {
    for (let y = 0; y + hh <= ROWS; y++) for (let x = 0; x + w <= COLS; x++) if (fits(widgets, { x, y, w, h: hh })) return { x, y, w, h: hh };
  }
  return null;
}

/**
 * The editor of a dashboard, on its page: the canvas in its shape, Add widget into the first free place, drag, the corner,
 * keys, the settings of the chosen widget. `changed(widgets)` is told every change. Answers { el, widgets(), shape(s),
 * load(widgets), check() }: `check()` says why a widget cannot be kept as it is, or ''.
 */
export function dashboardEditor(start, { shape = '16:9', changed: told = () => {} } = {}) {
  let widgets = structuredClone(start || []);
  let chosen = null;
  const canvas = h('div', { class: 'dash dash-edit', style: `--ar:${ratio(shape)}` });
  const side = h('div', { class: 'dash-side' });
  const wrap = h('div', { class: 'dash-canvas-wrap' }, canvas);
  const add = h('button', { type: 'button', class: 'pill' }, icon('plus'), 'Add widget');
  const remove = h('button', { type: 'button', class: 'pill', disabled: true }, 'Remove widget');
  const changed = () => told(structuredClone(widgets));
  const paint = () => {
    canvas.replaceChildren(...widgets.map((w) => {
      const { el } = drawWidget(w, { editing: true });
      el.classList.toggle('chosen', w === chosen);
      el.tabIndex = 0;
      el.append(h('span', { class: 'dw-grip', 'aria-hidden': 'true' }));
      el.addEventListener('pointerdown', (e) => grab(e, w, e.target.classList.contains('dw-grip')));
      el.addEventListener('keydown', (e) => keys(e, w));
      el.addEventListener('focus', () => { if (chosen !== w) choose(w, true); });
      return el;
    }));
    if (!widgets.length) canvas.append(h('div', { class: 'vw-empty' }, 'Add a widget'));
    remove.disabled = !chosen;
  };
  const choose = (w, keep = false) => {
    chosen = w;
    side.replaceChildren(...(w ? settingsOf(w, () => { paint(); changed(); }) : [h('div', { class: 'dw-sub' }, 'Choose a widget to change it.')]));
    if (!keep) { paint(); canvas.querySelector('.dw.chosen')?.focus(); } else for (const el of canvas.children) el.classList.toggle('chosen', widgets[[...canvas.children].indexOf(el)] === w);
    remove.disabled = !w;
  };
  // A widget moved or sized by the pointer, by whole squares of the grid; it goes only where nothing else is.
  const grab = (e, w, size) => {
    if (e.button !== 0) return;
    e.preventDefault();
    choose(w);
    const r = canvas.getBoundingClientRect();
    const [sx, sy] = [r.width / COLS, r.height / ROWS];
    const from = { ...w, px: e.clientX, py: e.clientY };
    let moved = false;
    const move = (m) => {
      const dx = Math.round((m.clientX - from.px) / sx);
      const dy = Math.round((m.clientY - from.py) / sy);
      const at = size ? { x: from.x, y: from.y, w: from.w + dx, h: from.h + dy } : { x: from.x + dx, y: from.y + dy, w: from.w, h: from.h };
      if (fits(widgets, at, w) && (at.x !== w.x || at.y !== w.y || at.w !== w.w || at.h !== w.h)) { Object.assign(w, at); moved = true; paint(); }
    };
    const up = () => { removeEventListener('pointermove', move); removeEventListener('pointerup', up); canvas.querySelector('.dw.chosen')?.focus(); if (moved) changed(); };
    addEventListener('pointermove', move);
    addEventListener('pointerup', up);
  };
  // Arrows move, Shift with arrows sizes, Delete removes.
  const keys = (e, w) => {
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (d) {
      e.preventDefault();
      const at = e.shiftKey ? { x: w.x, y: w.y, w: w.w + d[0], h: w.h + d[1] } : { x: w.x + d[0], y: w.y + d[1], w: w.w, h: w.h };
      if (fits(widgets, at, w)) { Object.assign(w, at); paint(); canvas.querySelector('.dw.chosen')?.focus(); changed(); }
    } else if (e.key === 'Delete') { e.preventDefault(); e.stopPropagation(); drop(); }
  };
  const drop = () => { if (!chosen) return; widgets.splice(widgets.indexOf(chosen), 1); choose(null); paint(); changed(); };
  add.addEventListener('click', () => {
    const r = add.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, Object.entries(KINDS).map(([kind, k]) => ({ label: k.word, icon: k.icon, run: () => {
      const at = freePlace(widgets, kind);
      if (!at) { toast(`There is no free space for ${k.word === 'Alarms' ? 'the alarms' : `a ${k.word.toLowerCase()}`}. Make some room first.`, { kind: 'warn' }); return; }
      const w = { id: Math.random().toString(16).slice(2, 10), kind, ...at, ...fresh(kind) };
      widgets.push(w);
      choose(w);
      changed();
    } })));
  });
  remove.addEventListener('click', drop);
  paint();
  choose(null, true);
  const el = h('div', { class: 'dash-editor' }, h('div', { class: 'dash-bar' }, add, remove), h('div', { class: 'dash-work' }, wrap, side));
  return {
    el,
    widgets: () => structuredClone(widgets),
    shape: (s) => canvas.style.setProperty('--ar', ratio(s)),
    /** What was saved or discarded: drawn anew, the chosen one let go. */
    load: (list) => { widgets = structuredClone(list || []); choose(null, true); paint(); },
    check: () => { for (const w of widgets) { const why = whyNot(w); if (why) { choose(w); return why; } } return ''; },
  };
}

/** What a new widget of a kind holds before it is set. */
function fresh(kind) {
  return { button: { text: 'Button', colour: 'grey', ask: '', action: null }, clock: { note: '', seconds: false, date: true }, alarms: { most: 6 }, state: { of: 'recorders' }, audio: { url: '', title: '' }, image: { url: '', title: '', every: 30 } }[kind];
}

/** Why a widget cannot be kept as it is, or ''. */
function whyNot(w) {
  if (w.kind === 'button') return !w.text?.trim() ? 'A button needs its text.' : !w.action?.id ? `The button “${w.text}” needs something to do.` : '';
  if (['audio', 'image'].includes(w.kind)) return addressError(w.url) && `${KINDS[w.kind].word}: ${addressError(w.url)}`;
  return '';
}

/** The fields of the chosen widget. */
function settingsOf(w, changed) {
  const text = (label, key, most, more = {}) => { const f = h('ak-field', { label, value: w[key] ?? '', maxlength: String(most), ...more }); f.addEventListener('input', () => { w[key] = f.value; changed(); }); return f; };
  const toggle = (label, key) => { const s = h('ak-switch', { checked: w[key] || null }, label); s.addEventListener('change', () => { w[key] = s.checked; changed(); }); return s; };
  const head = h('div', { class: 'cap' }, KINDS[w.kind].word);
  if (w.kind === 'button') {
    const colours = h('div', { class: 'dash-colours', role: 'radiogroup', 'aria-label': 'Colour' }, COLOURS.map(([c, word]) => h('button', { type: 'button', class: `dash-colour c-${c}`, role: 'radio', 'aria-checked': String(w.colour === c), 'aria-label': word, title: word,
      onclick: (e) => { w.colour = c; for (const b of e.currentTarget.parentElement.children) b.setAttribute('aria-checked', String(b === e.currentTarget)); changed(); } })));
    const what = h('ak-select', { label: 'When pressed', value: w.action ? (w.action.kind === 'event' ? 'event' : w.action.how) : '', placeholder: 'Choose…' }, ACTIONS.map(([v, t]) => h('option', { value: v }, t)));
    const target = h('button', { type: 'button', class: 'pill dash-target' }, w.action?.name || 'Choose…');
    const pick = async () => {
      const kind = what.value;
      if (!kind) return;
      const event = kind === 'event';
      const items = event ? (await get('events/userevents')).items || [] : (await get('devices/outputs')).devices || [];
      const got = await pickDialog({ title: event ? 'User-defined event' : 'Output', many: false, need: 'Choose one.', items: items.map((x) => ({ id: String(x.id).toLowerCase(), name: x.name || x.displayName || x.id, icon: event ? 'bell' : 'output', off: x.enabled === false })) });
      if (!got?.length) return;
      w.action = event ? { kind: 'event', id: got[0].id, name: got[0].name } : { kind: 'output', id: got[0].id, how: kind, name: got[0].name };
      target.textContent = got[0].name;
      changed();
    };
    what.addEventListener('change', () => { if (w.action && (what.value === 'event') !== (w.action.kind === 'event')) { w.action = null; target.textContent = 'Choose…'; } else if (w.action?.kind === 'output') w.action.how = what.value; changed(); pick(); });
    target.addEventListener('click', pick);
    return [head, text('Text', 'text', 60), h('label', { class: 'dash-label' }, 'Colour'), colours, what, target, text('Ask first', 'ask', 200, { placeholder: 'No question' })];
  }
  if (w.kind === 'clock') return [head, text('Text under the time', 'note', 200), toggle('Seconds', 'seconds'), toggle('Date', 'date')];
  if (w.kind === 'alarms') {
    const most = h('ak-select', { label: 'Alarms shown', value: String(w.most) }, [3, 4, 6, 8, 10, 15, 20].map((n) => h('option', { value: String(n) }, String(n))));
    most.addEventListener('change', () => { w.most = Number(most.value); changed(); });
    return [head, most];
  }
  if (w.kind === 'state') {
    const of = h('ak-select', { label: 'Shows', value: w.of }, h('option', { value: 'recorders' }, 'Recording servers'), h('option', { value: 'cameras' }, 'Cameras'));
    of.addEventListener('change', () => { w.of = of.value; changed(); });
    return [head, of];
  }
  const url = text('Address', 'url', 2000, { placeholder: 'https://' });
  const said = h('div', { class: 'form-error', role: 'alert' });
  const check = () => { said.textContent = w.url ? addressError(w.url) : ''; said.hidden = !said.textContent; };
  url.addEventListener('input', check);
  check();
  const out = [head, url, said, text('Title', 'title', 60)];
  if (w.kind === 'image') {
    const t = h('ak-select', { label: 'Loaded again every', value: String(w.every) }, [[5, '5 seconds'], [10, '10 seconds'], [30, '30 seconds'], [60, 'Minute'], [300, '5 minutes'], [900, '15 minutes'], [3600, 'Hour']].map(([v, s]) => h('option', { value: String(v) }, s)));
    t.addEventListener('change', () => { w.every = Number(t.value); changed(); });
    out.push(t);
  }
  return out;
}
