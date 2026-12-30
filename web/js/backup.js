// Backup under System > OpenXClient, for administrators (api\backup.rs): one file with what OpenXClient keeps, made by
// hand or daily into a folder, and put back in its place; the service restarts to do that.
import { h, fill, icon, toast, when, bytes, plural } from './util.js';
import { get, put, post, del } from './api.js';
import { onReset } from './state.js';
import { confirmDialog, formDialog, field, run, said, uploadDialog } from './ui.js';
import { card, columns, facts, pair } from './sheet.js';
import { pickFolder } from './pages.js';

const ROUTE = 'settings/backup';
const LEAST = 12; // characters of a password, as the service takes
const KEPT = 7; // automatic backups, as the service keeps
const ASK = 3000; // ms between two questions whether the service is back
const PATIENCE = 120000; // ms until the user is asked to start the service
// What the summary of a backup compares: the table of the service, and what the page calls it.
const PARTS = [['groups', 'User groups'], ['work_schedules', 'Work schedules'], ['xrules', 'XRules'], ['points', 'Data points'], ['connectors', 'Connectors'],
  ['dashboards', 'Dashboards'], ['alarm_views', 'Alarm views'], ['overlays', 'Overlays'], ['forums', 'Forums'], ['forum_threads', 'Forum threads'], ['forum_posts', 'Forum posts'], ['maps', 'Maps'], ['tile_servers', 'Tile servers'], ['assistants', 'AI assistants']];
const MAP = 'local.mbtiles'; // the entry of the map file

let data = null;
let error = '';
let asked = 0;
let painter = null; // the page while it is shown
let awaiting = false; // a backup was begun here: it is downloaded by itself once
let checked = null; // what was checked last, { file }, so that a wrong password can be typed again
let restarting = null; // { since, service, down } while the service restarts
onReset(() => { asked++; data = null; error = ''; awaiting = false; checked = null; restarting = null; });

/** Reads the state again; nothing is taken when the page is gone. Answers whether it was. */
async function load() {
  const mine = ++asked;
  try {
    const r = await get(ROUTE);
    if (mine !== asked || !painter) return false;
    data = r;
    error = '';
  } catch (e) {
    if (mine !== asked || !painter) return false;
    error = e.message;
  }
  painter();
  return true;
}

/** Secrets the service account could not read when the backup was made. */
const notIn = (n) => `${plural(n, 'password or key', 'passwords or keys')} could not be read and ${n === 1 ? 'is' : 'are'} not in the backup.`;

/** Hands a file of the service to the browser, which streams it to disk: it can have many GB. */
const save = (path) => h('a', { href: `api/${path}`, download: true }).click();
const fileRoute = (name) => `${ROUTE}/files/${encodeURIComponent(name)}`;

/** A password and its repetition; `value()` is the password, or a refusal. */
function passwords() {
  const [one, two] = ['Password, 12 characters or more', 'Password again'].map((placeholder) => h('ak-field', { type: 'password', class: 'bk-pass', placeholder }));
  return {
    fields: [one, two],
    /** The browser offers a new password for these; to be called once they are in the page. */
    dress() { for (const f of [one, two]) f.querySelector('input')?.setAttribute('autocomplete', 'new-password'); },
    value() {
      if (one.value.length < LEAST) throw new Error(`The password needs ${LEAST} characters or more.`);
      if (one.value !== two.value) throw new Error('The two passwords are not the same.');
      return one.value;
    },
    clear() { one.value = ''; two.value = ''; },
  };
}

export function backupPage(main, { chrome }) {
  chrome({ title: 'Backup', icon: 'database' });
  const box = h('div', { class: 'mp-tile' });
  let timer = null;
  let sending = null; // ends the upload that runs
  let failedSaid = false;
  let summaryOf = ''; // the staged backup the summary was built of
  let filesOf = '';
  const alive = () => painter === paint;

  // ---- back up now
  const own = passwords();
  const tiles = h('ak-switch', { 'aria-label': 'Local map file' });
  const tilesSize = h('span', { class: 'sec' });
  const tilesRow = h('div', { class: 'row' }, h('span', { class: 'grow' }, 'Local map file'), tilesSize, tiles);
  // A part that is filled anew: a list of rows of its own, so that its rows look as those of the card do.
  const rows = () => h('div', { class: 'set-rows' });
  const makeState = rows();
  const make = h('button', { class: 'pill primary', type: 'button' }, 'Back up');
  const makeCard = card('Back up now', [
    own.fields.map((f) => h('div', { class: 'row' }, f)),
    tilesRow,
    h('p', { class: 'hint' }, 'The file holds passwords and keys. Whoever has the file and its password can read them.'),
    makeState,
    h('div', { class: 'bar end' }, make),
  ], { icon: 'download' });
  make.addEventListener('click', async () => {
    if (make.disabled) return;
    make.disabled = true;
    const done = await run(async () => {
      const body = { password: own.value(), tiles: !tilesRow.hidden && !!tiles.checked };
      await post(`${ROUTE}/make`, body);
      awaiting = true;
    });
    if (!alive()) return;
    if (done) own.clear();
    make.disabled = false;
    await load();
  });

  // ---- automatic
  const on = h('ak-switch', { 'aria-label': 'Automatic backups' });
  const time = h('ak-date', { type: 'time', 'aria-label': 'At' });
  const folderText = h('span', { class: 'sub mono' });
  const chooseFolder = h('button', { class: 'pill small', type: 'button' }, 'Choose');
  const passButton = h('button', { class: 'pill small', type: 'button' });
  const autoState = rows();
  const files = rows();
  const autoCard = card('Automatic', [
    h('div', { class: 'row' }, h('span', { class: 'grow' }, 'Every day at'), time),
    h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, 'Folder'), folderText), chooseFolder),
    h('div', { class: 'row' }, h('span', { class: 'grow' }, 'Password'), passButton),
    h('p', { class: 'hint' }, `The password cannot be shown again, and without it no backup can be read. The newest ${KEPT} are kept, best on another drive.`),
    autoState, files,
  ], { icon: 'calendarclock', side: on });
  /** Stores the settings as they stand, with `more` over them. */
  const store = async (more = {}) => {
    await put(ROUTE, { on: !!on.checked, time: time.value || data.auto.time, folder: data.auto.folder, ...more });
    // Read again: what is shown is what the service has.
    if (alive()) await load();
  };
  const change = async (more) => {
    if (!await run(() => store(more), 'Backup settings saved') && alive()) await load();
  };
  const setPassword = (more = {}) => {
    const typed = passwords();
    return formDialog({ title: 'Password of automatic backups', body: typed.fields, ready: () => typed.dress(),
      primary: { label: 'Save', run: () => store({ ...more, password: typed.value() }) } });
  };
  passButton.addEventListener('click', () => setPassword());
  on.addEventListener('change', async () => {
    if (!data) return;
    if (!on.checked || data.auto.passwordSet) return change();
    // On needs a password: asked first, and without one the switch goes back.
    if (await setPassword({ on: true }) !== 'saved' && alive()) on.checked = false;
  });
  time.addEventListener('change', (e) => { if (e.target === time && time.value && data) change(); });
  chooseFolder.addEventListener('click', async () => {
    if (!data) return;
    const standard = data.defaultFolder;
    const picked = await pickFolder(data.auto.folder || standard, standard, 'Folder for the backups');
    if (picked !== null && alive()) change({ folder: picked === standard ? '' : picked });
  });

  // ---- restore
  const chooseFile = h('button', { class: 'pill', type: 'button' }, 'Choose file…');
  const again = h('button', { class: 'pill', type: 'button', hidden: true }, 'Enter the password again…');
  const restoreState = rows();
  const summary = rows();
  const restoreCard = card('Restore', [restoreState, summary, h('div', { class: 'bar end' }, again, chooseFile)], { icon: 'undo' });

  /** Asks the password of the upload (`file` null) or of a file of the list, and has the service check it. */
  const check = (file) => {
    const stored = !!data?.auto.passwordSet;
    const pass = field('Password', { type: 'password' });
    return formDialog({ title: 'Password of the backup',
      body: [pass, stored ? h('p', { class: 'hint' }, 'Leave it empty to use the password of the automatic backups.') : null],
      primary: { label: 'Check', async run() {
        if (!pass.value && !stored) throw new Error('Enter the password.');
        await post(`${ROUTE}/check`, { file, password: pass.value });
        checked = { file };
        if (alive()) await load();
      } } });
  };
  again.addEventListener('click', () => { if (checked) check(checked.file); });
  const upload = async (file) => {
    sending = new AbortController();
    const end = sending;
    let sent = false;
    try {
      await uploadDialog({ title: 'Uploading the backup', path: `${ROUTE}/upload?name=${encodeURIComponent(file.name)}`, file, end, checking: 'Checking the file…' });
      sent = true;
    } catch (e) {
      if (!end.signal.aborted) toast(e.message, { kind: 'bad' });
    }
    sending = null;
    if (!alive()) return;
    await load();
    if (sent && alive()) check(null);
  };
  chooseFile.addEventListener('click', () => {
    const input = h('input', { type: 'file', accept: '.oxcbackup' });
    input.addEventListener('change', () => { const file = input.files[0]; if (file && alive() && !sending) upload(file); });
    input.click();
  });

  /** What the checked backup holds, against what is here, and the two ways on. */
  const showSummary = (s) => {
    const switchOn = h('ak-switch', { 'aria-label': 'Switch XRules and connectors on' });
    const counted = PARTS.map(([key, text]) => [text, s.counts?.[key] || 0, s.now?.[key] || 0]).filter(([, a, b]) => a || b);
    const restore = h('button', { class: 'pill danger', type: 'button' }, 'Restore…');
    const cancel = h('button', { class: 'pill', type: 'button' }, 'Cancel');
    cancel.addEventListener('click', async () => {
      await run(() => del(`${ROUTE}/restore`));
      checked = null;
      if (alive()) await load();
    });
    restore.addEventListener('click', async () => {
      const service = data.service;
      const yes = await confirmDialog('Everything is replaced by what is in the backup, and the service restarts.', { title: 'Restore this backup?', ok: 'Restore', danger: true,
        run: () => post(`${ROUTE}/restore`, { id: s.id, switchOn: !s.same && !!switchOn.checked }) });
      if (!alive()) return;
      if (!yes) { load(); return; } // it may have been refused: another backup was checked meanwhile
      restarting = { since: Date.now(), service, down: false };
      wait();
    });
    fill(summary,
      facts(pair('Made', when(s.created)), pair('Version', s.version), pair('Server', [s.server, s.site?.name].filter(Boolean).join(', ')), pair('Also in it', s.parts?.includes(MAP) ? 'The local map file' : '')),
      counted.length ? h('table', { class: 'bk-counts' },
        h('thead', {}, h('tr', {}, h('th', {}), h('th', {}, 'In the backup'), h('th', {}, 'Here now'))),
        h('tbody', {}, counted.map(([text, a, b]) => h('tr', {}, h('th', {}, text), h('td', {}, String(a)), h('td', {}, String(b)))))) : null,
      s.sameServer ? null : h('ak-banner', { kind: 'warn' }, 'This backup is of another Milestone system. Its cameras and roles do not fit this one.'),
      s.secretsMissing ? h('ak-banner', { kind: 'warn' }, notIn(s.secretsMissing)) : null,
      s.same ? null : [
        h('ak-banner', { kind: 'warn' }, 'This backup is of another installation. Stop the service on the old computer first.'),
        s.locked ? h('p', { class: 'hint' }, `${plural(s.locked, 'user')} locked by work schedules ${s.locked === 1 ? 'comes' : 'come'} along, so that the next shift unlocks them.`) : null,
        h('div', { class: 'row' }, h('span', { class: 'grow' }, 'Switch XRules and connectors on'), switchOn)],
      h('div', { class: 'bar end' }, cancel, restore));
  };

  const showFiles = () => {
    const key = JSON.stringify(data.files);
    if (key === filesOf) return;
    filesOf = key;
    fill(files, data.files.map((f) => {
      const at = when(f.at);
      return h('div', { class: 'row' },
        h('span', { class: 'grow', 'data-tip': f.name }, h('span', { class: 'title' }, at), h('span', { class: 'sub' }, bytes(f.size))),
        h('button', { class: 'pill small', type: 'button', 'aria-label': `Download the backup of ${at}`, onclick: () => save(fileRoute(f.name)) }, 'Download'),
        h('button', { class: 'pill small', type: 'button', 'aria-label': `Restore the backup of ${at}`, onclick: () => check(f.name) }, 'Restore'),
        h('button', { class: 'pill small danger', type: 'button', 'aria-label': `Delete the backup of ${at}`, 'data-tip': 'Delete', onclick: () => remove(f.name, at) }, icon('trash')));
    }));
  };
  const remove = async (name, at) => {
    const done = await confirmDialog('The file is deleted from its folder.', { title: `Delete the backup of ${at}?`, ok: 'Delete', danger: true,
      run: async () => { await del(fileRoute(name)); if (alive()) await load(); } });
    if (done) toast('Backup deleted', { kind: 'ok' });
  };

  const progress = (job, text) => {
    const bar = h('ak-progress', { label: text });
    bar.value = job.total ? Math.round((job.done / job.total) * 100) : null;
    return [h('p', { class: 'hint' }, text), bar];
  };

  // ---- the wait for the restart
  const paintWait = () => {
    const long = !restarting.service || Date.now() - restarting.since > PATIENCE;
    const text = long ? 'Start the service OpenXClient on its computer' : 'The service restarts. This takes about a minute.';
    if (box.firstElementChild?.getAttribute('heading') !== text) fill(box, h('ak-empty', { kind: 'loading', heading: text }));
  };
  /** Asks until the service has stopped answering and answers again, then loads the page anew. */
  const wait = () => {
    clearTimeout(timer);
    paintWait();
    timer = setTimeout(async () => {
      let answers = false;
      try { answers = (await fetch('api/status', { cache: 'no-store', credentials: 'same-origin', signal: AbortSignal.timeout(10000) })).status < 500; } catch { /* not there */ }
      if (!alive() || !restarting) return;
      if (!answers) restarting.down = true;
      else if (restarting.down) { restarting = null; location.reload(); return; }
      wait();
    }, ASK);
  };

  function paint() {
    if (restarting) return;
    clearTimeout(timer);
    if (!data) {
      fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
      if (error) timer = setTimeout(load, ASK);
      return;
    }
    if (!box.contains(makeCard)) {
      fill(box, h('p', { class: 'hint' }, 'A backup does not hold Milestone’s own configuration, recordings, statistics, logs, or what each browser keeps.'),
        columns([makeCard, restoreCard], [autoCard]));
      own.dress();
    }
    if (error && !failedSaid) toast(error, { kind: 'bad' });
    failedSaid = !!error;

    const { job, ready, failed, restored, auto, sizes, staged } = data;
    tilesRow.hidden = !(sizes.tiles > 0);
    tilesSize.textContent = bytes(sizes.tiles);
    make.disabled = !!job;
    chooseFile.disabled = !!job;
    chooseFile.hidden = !!staged && !job; // Cancel first: the summary has its own two buttons

    fill(makeState,
      job?.what === 'backup' ? progress(job, 'Backing up…') : null,
      !job && failed?.what === 'backup' ? h('ak-banner', { kind: 'bad' }, failed.said) : null,
      !job && ready?.missing ? h('ak-banner', { kind: 'warn' }, notIn(ready.missing)) : null,
      !job && ready ? h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, ready.name), h('span', { class: 'sub' }, bytes(ready.size))),
        h('button', { class: 'pill small', type: 'button', onclick: () => save(`${ROUTE}/made/${encodeURIComponent(ready.id)}`) }, icon('download'), 'Download')) : null);
    if (awaiting && !job) {
      awaiting = false;
      if (ready) save(`${ROUTE}/made/${encodeURIComponent(ready.id)}`);
    }

    if (!autoCard.contains(document.activeElement)) {
      on.checked = auto.on;
      time.value = auto.time;
    }
    folderText.textContent = auto.folder || data.defaultFolder;
    passButton.textContent = auto.passwordSet ? 'Change…' : 'Set';
    fill(autoState,
      data.folderError ? h('ak-banner', { kind: 'bad' }, data.folderError) : null,
      data.last ? h('div', { class: 'row' }, data.last.ok ? said('done', `Last backup ${when(data.last.at)}`, 'on') : said('error', `${when(data.last.at)}: ${data.last.said}`, 'bad', 'bk-said')) : null,
      data.last?.ok && data.last.said ? h('ak-banner', { kind: 'warn' }, `${data.last.said}.`) : null);
    showFiles();

    fill(restoreState,
      job?.what === 'check' ? progress(job, 'Checking the backup…') : null,
      !job && failed?.what === 'check' ? h('ak-banner', { kind: 'bad' }, failed.said) : null,
      !restored || job || staged ? null : restored.ok ? said('done', 'The backup was restored', 'on')
        : h('ak-banner', { kind: 'bad' }, `The restore failed, and the earlier data is in use. ${restored.said}`));
    again.hidden = !(!job && failed?.what === 'check' && checked && !staged);
    // Built once per backup, so that its switch stays as it was set.
    const key = staged && !job ? JSON.stringify(staged) : '';
    if (key !== summaryOf) {
      summaryOf = key;
      if (key) showSummary(staged); else fill(summary);
    }

    if (job || error) timer = setTimeout(load, error ? ASK : 1000);
  }

  painter = paint;
  fill(main, box);
  if (restarting) wait();
  else { paint(); load(); }
  // An upload counts as unsaved: Back, and closing the tab, ask before they end it.
  return { update: () => true, dirty: () => !!sending, stop: () => {
    if (painter === paint) painter = null;
    clearTimeout(timer);
    sending?.abort();
    own.clear();
  } };
}
