// Exports in the Viewing mode: a span of the recordings of one or more cameras written by the
// service (src/export.rs) as MP4 or Matroska files with the cameras' own video, as still
// images, or in the XProtect format (written by Milestone's library, where the service has it), and the list of the user's exports with how far each is. An export runs in the
// service: the list can be closed and the page left while it is written. A finished export waits
// for its download (one ZIP with export.txt): the service deletes it ten minutes after all of it went out.
import { h, fill, svg, keep, kept, toast, bytes, dated, icon } from './util.js';
import { get, post, del } from './api.js';
import { formDialog, confirmDialog, momentField, cameraTicks } from './ui.js';
import { clockText, dayText } from './archive.js';
import { whenAsked, reasonOf } from './reasons.js';

const FORMATS = [['mp4', 'MP4'], ['mkv', 'Matroska'], ['jpeg', 'Still images'], ['xprotect', 'XProtect format']];
const formatText = (f) => (FORMATS.find(([v]) => v === f) || [null, ''])[1];
const everyText = (s) => (s % 60 ? (s === 1 ? 'Every second' : `Every ${s} seconds`) : s === 60 ? 'Every minute' : `Every ${s / 60} minutes`);
const spanText = (from, to) => `${dayText(from)} ${clockText(from)} to ${dayText(from) === dayText(to) ? '' : `${dayText(to)} `}${clockText(to)}`;
/** How long a span is: "4 min 10 s", below ten seconds with tenths: "0.4 s". */
export function lengthText(ms) {
  if (ms > 0 && ms < 10000) return `${Math.max(1, Math.round(ms / 100)) / 10} s`;
  const s = Math.max(0, Math.round(ms / 1000));
  return s >= 60 ? `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}` : `${s} s`;
}

/** What a row of the list says of an export: span, format, codec or pictures, size. */
function aboutText(j) {
  const what = j.format === 'jpeg' ? (j.pictures ? j.pictures === 1 ? 'one picture' : `${j.pictures} pictures` : null) : j.codec || null;
  return [spanText(j.from, j.to), [formatText(j.format), j.sound ? 'with sound' : '', j.lapse ? 'time-lapse' : ''].filter(Boolean).join(' ') || null, what, j.bytes ? bytes(j.bytes) : null].filter(Boolean).join(' · ');
}

const DOWNLOAD = svg('M5,20H19V18H5M19,9H15V3H9V9H5L12,16L19,9Z');
/**
 * The exports of who is signed in. `button` is the element that opens the list (hidden while
 * there is nothing in it). `ask(camera, from, to)` asks for the span and starts the export.
 * A time-lapse (`lapse` of an entry) belongs to its dialog (lapse.js): while the dialog holds it (`hold`) it is
 * not in the list or in the button's number; the dialog follows it with `watch`, downloads it with
 * `downloadLink` and takes it away with `discard`. One left behind is in the list as any export.
 */
export function exportsCenter() {
  let list = [];
  let limits = { minutes: 1440, bytes: 2 * 1024 ** 3, cameras: 16, every: [1, 5, 10, 30, 60], keptHours: 24, keptMinutesAfterDownload: 10 };
  let dead = false;
  let timer = null;
  let dialog = null; // the open list: { rows, paint }
  const fetching = new Map(); // exports whose download was begun here: id → name, until the service says that its whole file went out
  let watcher = null; // hears every reading of the list: the time-lapse dialog
  let held = null; // the time-lapse the open dialog of lapse.js follows: it is not in the list; one left behind (a reload) is, so that it can be stopped
  let reading = 0; // the readings begun: an older answer never follows a newer one
  const listed = () => list.filter((j) => j.id !== held);
  const count = h('span', { class: 'vw-exp-n', hidden: true });
  const button = h('button', { class: 'pill icon vw-exp', type: 'button', hidden: true, 'aria-label': 'Exports', 'data-tip': 'Exports', onclick: () => open(),
    prop: { innerHTML: DOWNLOAD } });
  button.append(count);

  function paintButton() {
    const own = listed();
    const running = own.filter((j) => j.state === 'running').length;
    button.hidden = !own.length;
    button.classList.toggle('busy', running > 0);
    count.hidden = !own.length;
    count.textContent = String(own.length);
    button.dataset.tip = running ? `Exports: ${running} being written` : 'Exports';
  }

  async function read() {
    if (dead) return;
    const before = new Map(list.map((j) => [j.id, j.state]));
    let fresh = false;
    const mine = ++reading;
    try {
      const got = await get('exports');
      if (dead || mine !== reading) return; // signed out or left meanwhile, or a later reading is on its way: nothing is said any more
      list = got.exports;
      limits = got.limits || limits;
      fresh = true;
    } catch { /* the next reading shows it */ }
    // What ended while nobody looked at the list is said once.
    for (const j of listed()) {
      if (before.get(j.id) !== 'running' || j.state === 'running' || dialog) continue;
      if (j.state === 'done') toast(`The export of ${j.name} is ready.`, { kind: 'ok' }); else toast(`The export of ${j.name} failed: ${dated(j.text)}`, { kind: 'bad' });
    }
    // A download that was begun here and took the whole file: the service says so (`downloaded`). Said once; the row stays until the service deletes the export.
    for (const [id, name] of fetching) {
      const j = list.find((x) => x.id === id);
      if (j && !j.downloaded) continue;
      fetching.delete(id);
      if (j && j.id !== held) toast(`Downloaded the export of ${name}. It stays here for ${limits.keptMinutesAfterDownload} minutes, then it is deleted from the service.`, { kind: 'ok' });
    }
    paintButton();
    dialog?.paint();
    if (fresh) watcher?.(list);
    clearTimeout(timer);
    // While one is written it is followed closely; the open list is read every few seconds anyway, for what was started or deleted elsewhere.
    const running = list.some((j) => j.state === 'running');
    if (!dead && (running || dialog || watcher || fetching.size)) timer = setTimeout(read, running ? (dialog || watcher ? 700 : 2000) : fetching.size ? 1000 : 3000);
  }

  /** The link that downloads a finished export. */
  function downloadLink(j, cls) {
    // The browser downloads by itself; asked first, so that a refusal (the camera's Export permission was taken away, the file is gone) is a sentence and not a page of the browser.
    const download = async (e) => {
      if (e.currentTarget.dataset.ok) { delete e.currentTarget.dataset.ok; return; }
      e.preventDefault();
      const a = e.currentTarget;
      // Putting the file together can take a moment (the Smart Client Player is read): the link says that it works.
      if (a.classList.contains('busy')) return;
      a.classList.add('busy');
      try {
        const r = await fetch(a.href, { method: 'HEAD', credentials: 'same-origin' });
        if (!r.ok) { toast(r.status === 403 ? `Milestone does not let you export ${j.name} any more: the file is not handed out.` : r.status === 404 ? 'This export is gone.' : `The file could not be fetched (${r.status}).`, { kind: 'bad' }); read(); return; }
      } catch { toast('The service did not answer.', { kind: 'bad' }); return; } finally { a.classList.remove('busy'); }
      a.dataset.ok = '1';
      a.click();
      // The browser does not say when it has the file: the list does, by the export being gone. Looked at for an hour at most (a download given up leaves the export).
      fetching.set(j.id, j.name);
      setTimeout(() => fetching.delete(j.id), 3600000);
      clearTimeout(timer);
      timer = setTimeout(read, 500);
    };
    return h('a', { class: cls, href: `api/exports/${j.id}/file`, download: j.file, onclick: download }, 'Download');
  }

  function row(j) {
    // Each of the three is asked about first, done by the button of the question, and said afterwards.
    const act = (label, question, title, ok, said, only = null, more = {}) => h('button', { class: 'pill tiny', type: 'button', ...more, onclick: async () => {
      if (await confirmDialog(question, { title, ok, danger: true, run: async () => {
        // "Stop" was asked of an export that was being written: one that got ready meanwhile is a file now, and stays.
        if (only) { await read(); const now = list.find((x) => x.id === j.id); if (now && now.state !== only) throw new Error(now.state === 'done' ? 'The export got ready meanwhile: it was not stopped, and its file is kept.' : 'The export ended meanwhile.'); }
        await del(`exports/${j.id}`);
        fetching.delete(j.id);
        await read();
      } })) toast(said, { kind: 'ok' });
    } }, label);
    const what = `the export of ${j.name}`;
    const stop = () => act('Stop…', 'What was written so far is deleted.', `Stop ${what}?`, 'Stop export', `Stopped ${what}`, 'running');
    const remove = () => act(icon('trash'), j.state === 'done' ? (j.downloaded ? 'The file is deleted from the service.' : 'The file is deleted from the service without having been downloaded.') : 'It is taken off the list.', `Delete ${what}?`, 'Delete export', `Deleted ${what}`, null, { class: 'pill tiny icon danger', 'data-tip': 'Delete', 'aria-label': `Delete ${what}` });
    const about = aboutText(j);
    if (j.state === 'running') {
      return h('div', { class: 'row vw-exp-row', dataset: { id: j.id } }, h('span', { class: 'grow' }, h('span', { class: 'title' }, j.name), h('span', { class: 'sub' }, about), j.text ? h('span', { class: 'sub' }, j.text) : null,
        h('ak-progress', { label: `Export of ${j.name}`, value: Math.round(j.progress * 100) })), stop());
    }
    if (j.state === 'done') {
      return h('div', { class: 'row vw-exp-row', dataset: { id: j.id } }, h('span', { class: 'grow' }, h('span', { class: 'title' }, j.name), h('span', { class: 'sub' }, about), j.text ? h('span', { class: 'sub warn' }, dated(j.text)) : null,
        j.downloaded ? h('span', { class: 'sub' }, `Downloaded. Deleted from the service at ${clockText(j.downloaded + limits.keptMinutesAfterDownload * 60000)}.`) : null),
        remove(), downloadLink(j, 'pill tiny primary'));
    }
    return h('div', { class: 'row vw-exp-row', dataset: { id: j.id } }, h('span', { class: 'grow' }, h('span', { class: 'title' }, j.name), h('span', { class: 'sub' }, about), h('span', { class: 'sub bad' }, dated(j.text))), remove());
  }

  function open() {
    if (dialog) return;
    const rows = h('div', { class: 'group vw-exports' });
    const d = h('ak-dialog', { label: 'Exports', class: 'wide' }, rows, h('button', { slot: 'foot', class: 'pill primary', type: 'button', 'data-close': true }, 'Close'));
    let key = '';
    const paint = () => {
      // Only what changed is built anew, so that a button that is being pressed stays under the pointer.
      const own = listed();
      const now = own.map((j) => `${j.id}|${j.state}|${j.downloaded || ''}|${j.text}|${j.bytes}|${Math.round(j.progress * 100)}`).join('\n');
      if (now === key) return;
      const stays = own.length === rows.children.length && own.every((j, i) => rows.children[i].dataset?.id === j.id && key.includes(`${j.id}|${j.state}|${j.downloaded || ''}|${j.text}|`));
      key = now;
      if (stays) {
        own.forEach((j, i) => { const bar = rows.children[i].querySelector('ak-progress'); if (bar) { bar.value = Math.round(j.progress * 100); const sub = rows.children[i].querySelector('.sub'); if (sub) sub.textContent = aboutText(j); } });
        return;
      }
      fill(rows, ...(own.length ? own.map(row) : [h('ak-empty', { heading: 'No exports' })]));
    };
    dialog = { paint, close: () => d.close() };
    d.addEventListener('close', (e) => { if (e.target !== d || d.querySelector('dialog')?.open) return; dialog = null; setTimeout(() => d.remove(), 400); });
    document.body.append(d);
    paint();
    d.open();
    read();
  }

  /**
   * Asks what to export and starts it: `camera` is the camera the span was marked on, `others`
   * the further cameras that may be added (those shown with it), `masked` the ids of those with a privacy mask. Answers whether one
   * was started.
   */
  let asking = false; // a second press while the dialog is on its way (the reason is asked of the service first) opens no second one
  async function ask(...args) {
    if (asking || dead) return false;
    asking = true;
    try { return await askOnce(...args); } finally { asking = false; }
  }
  async function askOnce(camera, from, to, others = [], masked = new Set()) {
    const pool = [camera, ...others.filter((c) => c && c.id !== camera.id && c.export !== false)].filter((c, i, all) => all.findIndex((x) => x.id === c.id) === i);
    // The parts of the dialog: each has its element and adds its share to the request (or says what is wrong).
    // A field every export needs is one more part, in the place it belongs.
    const picks = cameraTicks(pool); // the camera of the timeline first
    const camerasPart = {
      el: picks.el,
      order: () => {
        const ids = picks.ids();
        if (!ids.length) throw new Error('Choose at least one camera.');
        if (ids.length > limits.cameras) throw new Error(`One export holds at most ${limits.cameras} cameras.`);
        return { cameras: ids };
      },
    };
    const last = kept('oxc.export.format');
    // The XProtect format is offered where the service can write it (its sub service and .NET Framework are there).
    const formats = FORMATS.filter(([v]) => v !== 'xprotect' || limits.xprotect?.ready);
    const format = h('ak-seg', { value: formats.some(([v]) => v === last) ? last : 'mp4', label: 'Format' }, formats.map(([v, text]) => h('option', { value: v }, text)));
    const every = h('ak-select', { value: '10', label: 'Interval' }, (limits.every || [10]).map((s) => h('option', { value: String(s) }, everyText(s))));
    const everyBox = h('div', { class: 'vw-exp-every' }, every);
    // Only the XProtect format takes a camera with a privacy mask: said before the service refuses it.
    const maskSaid = h('p', { class: 'sec', role: 'status', hidden: true });
    const showMasked = () => {
      const names = format.value === 'xprotect' ? [] : picks.ids().filter((id) => masked.has(id)).map((id) => pool.find((c) => c.id === id).name);
      const one = names.length === 1;
      const offered = formats.some(([v]) => v === 'xprotect');
      maskSaid.hidden = !names.length;
      maskSaid.textContent = names.length ? `${names.join(', ')} ${one ? 'has a privacy mask' : 'have privacy masks'}: ${one ? 'it is' : 'they are'} ${offered ? 'exported in the XProtect format only' : 'not exported'}.` : '';
    };
    picks.el?.addEventListener('change', showMasked);
    const formatPart = {
      el: h('div', { class: 'vw-exp-format' }, h('span', { class: 'cap' }, 'Format'), format, maskSaid, everyBox),
      order: () => ({ format: format.value, ...(format.value === 'jpeg' ? { every: Number(every.value) } : {}) }),
    };
    // Sound goes with video only, and is offered when Milestone relates a microphone to one of the cameras.
    const heard = Object.keys((await get(`viewing/sound?cameras=${pool.map((c) => encodeURIComponent(c.id)).join(',')}`).catch(() => null))?.microphones || {});
    if (dead) return false;
    const sound = heard.length ? h('ak-check', { class: 'small', checked: kept('oxc.export.sound') !== 'no' || null }, 'With sound') : null;
    const soundPart = {
      el: sound && h('div', { class: 'vw-exp-sound' }, h('span', { class: 'cap' }, 'Sound'), sound),
      order: () => (sound && format.value !== 'jpeg' ? { sound: sound.checked } : {}),
    };
    // What the XProtect format alone has: a password, a signature, no export out of the Player, and the Player itself
    // where the service found a Smart Client to take it from.
    const password = h('ak-field', { type: 'password', placeholder: 'Password (optional)', 'aria-label': 'Password', autocomplete: 'new-password', maxlength: 64 });
    const sign = h('ak-check', { class: 'small', checked: kept('oxc.export.sign') === 'yes' || null }, 'Signature');
    const noReExport = h('ak-check', { class: 'small', checked: kept('oxc.export.noReExport') === 'yes' || null }, 'Prevent re-export');
    const player = limits.xprotect?.player ? h('ak-check', { class: 'small', checked: kept('oxc.export.player') === 'yes' || null }, 'Include the Smart Client Player') : null;
    const protectPart = {
      el: h('div', { class: 'vw-exp-protect' }, h('span', { class: 'cap' }, 'Protection'), password, sign, noReExport, player),
      order: () => (format.value === 'xprotect' ? { ...(password.value ? { password: password.value } : {}), sign: sign.checked, noReExport: noReExport.checked, player: !!player?.checked } : {}),
    };
    const begin = momentField({ label: 'From', value: Math.floor(from / 1000) * 1000 });
    const end = momentField({ label: 'To', value: Math.ceil(to / 1000) * 1000 });
    const times = () => [begin.value, end.value];
    const spanPart = {
      el: h('div', { class: 'vw-exp-span' }, h('div', {}, h('span', { class: 'cap' }, 'From'), begin), h('div', {}, h('span', { class: 'cap' }, 'To'), end)),
      order: () => {
        const [a, b] = times();
        if (!Number.isFinite(a) || !Number.isFinite(b)) throw new Error('Set both times.');
        if (b <= a) throw new Error('The end of the span must be after its begin.');
        if (b - a > limits.minutes * 60000) throw new Error(`One export holds at most ${limits.minutes % 60 ? `${limits.minutes} minutes` : `${limits.minutes / 60} hours`}. Choose a shorter span.`);
        return { from: a, to: b };
      },
    };
    const why = await whenAsked(); // a reason, when one is asked of this user (reasons.js)
    if (dead) return false; // the Viewing mode was left, or the user signed out, while the service was asked
    const reasonPart = { el: why, order: () => (why ? { reason: reasonOf(why) } : {}) };
    // What and when first, then which cameras, then how (owner's choice, 2026-12-18).
    const parts = [spanPart, camerasPart, formatPart, protectPart, soundPart, reasonPart];
    // The interval belongs to still images only. No sentence about what comes of it: the choices say it (owner's decision).
    const showEvery = () => { everyBox.hidden = format.value !== 'jpeg'; if (sound) soundPart.el.hidden = format.value === 'jpeg'; protectPart.el.hidden = format.value !== 'xprotect'; };
    format.addEventListener('change', (e) => { if (e.target === format) { showEvery(); showMasked(); } });
    showEvery();
    showMasked();
    const body = parts.map((p) => p.el).filter(Boolean);
    const outcome = await formDialog({ title: 'Export recordings', body, primary: { label: 'Export', run: async () => {
      const order = Object.assign({}, ...parts.map((p) => p.order()));
      await post('exports', order);
      keep('oxc.export.format', order.format);
      if ('sound' in order) keep('oxc.export.sound', order.sound ? 'yes' : 'no');
      // What was ticked is kept, never the password.
      if (order.format === 'xprotect') for (const key of ['sign', 'noReExport', 'player']) keep(`oxc.export.${key}`, order[key] ? 'yes' : 'no');
      await read();
    } } });
    if (outcome !== 'saved') return false;
    open();
    return true;
  }

  /** Takes a time-lapse away: stopped while it is written, else deleted (a download on its way is finished first). */
  async function discard(id) {
    fetching.delete(id);
    await del(`exports/${id}`).catch(() => {}); // gone already, or the session is over: the lifetime of exports ends it
    await read();
  }
  /** Every time-lapse there still is of this user: there is one place for one. */
  async function discardLapses() {
    for (const j of (await get('exports')).exports) if (j.lapse) await discard(j.id);
  }
  /** `fn(list)` hears every reading of the list until `watch(null)`; while it is there the list is read without the dialog of it too. */
  function watch(fn) {
    watcher = fn;
    if (fn) read();
  }

  read();
  /** The time-lapse the dialog made and follows (null: none). */
  function hold(id) { held = id; paintButton(); dialog?.paint(); }
  return { button, ask, open, watch, hold, downloadLink, discard, discardLapses, destroy() { dead = true; watcher = null; clearTimeout(timer); fetching.clear(); try { dialog?.close(); } catch { /* closed already */ } list = []; } };
}
