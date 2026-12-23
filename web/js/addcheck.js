// Add hardware with a check first: an RTSP source (Universal driver) or an ONVIF device (ONVIF driver). The address,
// the service's report of the device, the names and groups, then the writes one after the other, each said in its line.
// The check runs on the OpenXClient computer, not on the recording server. A failed check warns and never blocks.
import { h, fill, icon, plural, toast, labelled, byNameOf, keep, kept, bitrate } from './util.js';
import { get, post, put } from './api.js';
import { confirmDialog, askName, keepFocus, said, typedIn } from './ui.js';
import { pickDialog } from './picker.js';
import { licenceNote } from './licenses.js';
import { go } from './nav.js';
import { hardwareById, rereadTree, starting } from './status.js';
import { bodiesOf, NAME_AT_MOST } from './device.js';
import { walked, section, fact } from './sheet.js';
import { DEVICE_KINDS, GROUP_LIMIT, GROUP_NAME_AT_MOST, groupList, findGroup, loadGroups, groupsError, sameNameOk, hardwareChanged, removeHardware, addHardware, isAddress } from './devadmin.js';

/** The two ways in: the card of the first step, the driver by its number and name, the title of the dialog. */
export const CHECKS = {
  rtsp: { title: 'RTSP source', sign: 'play', number: 421, named: /universal/i, driver: 'Universal 1 channel driver', heading: 'Add an RTSP source',
    text: 'A stream address of any camera or encoder, added with the Universal driver. The stream is checked first and the driver is set to match it.' },
  onvif: { title: 'ONVIF device', sign: 'cctv', number: 402, named: /onvif/i, driver: 'ONVIF Conformant Device', heading: 'Add an ONVIF device',
    text: 'A camera that speaks ONVIF, added with the ONVIF driver. Video, PTZ, events and audio are checked first, with a report of what Milestone will and will not get.' },
};
/** The driver of a way in among those the recording server lists, or nothing. */
export const checkDriver = (drivers, way) => drivers.find((d) => Number(d.number) === CHECKS[way].number && CHECKS[way].named.test(`${d.group || ''} ${d.name || ''}`));

const STEPS = ['Method', 'Address', 'Check', 'Names and groups', 'Add'];
const [S_ADDRESS, S_CHECK, S_NAMES, S_ADD] = [1, 2, 3, 4];
const LABELS = { reached: 'Reached', login: 'Login', path: 'Path', video: 'Video', media: 'Pictures arrive', order: 'Order of pictures',
  audio: 'Audio', clock: 'Clock', ptz: 'PTZ', events: 'Events', io: 'Inputs and outputs' };
const MARKS = { ok: ['tick', 'on'], warn: ['warn', 'warn'], bad: ['error', 'bad'], na: ['minus', 'off'] };
const PROFILES = { S: ['Streaming', 'video, PTZ, events, audio the older way'], T: ['Advanced streaming', 'H.265, Media 2, HTTP digest login'],
  G: ['Recording on the device', 'edge storage can be retrieved'], M: ['Metadata and analytics', 'objects and events as metadata'] };
/** The devices a check can predict: the key of `found` in the report and the kind of the service. */
const KINDS_FOUND = ['cameras', 'microphones', 'speakers', 'metadata', 'inputs', 'outputs'];
const STREAM_KEYS = ['codec', 'connectionURI', 'rTSPPort', 'streamingMode'];
const SET_LABELS = { codec: 'Codec', connectionURI: 'Connection URI', rTSPPort: 'RTSP port', streamingMode: 'Streaming mode', keepAliveType: 'Keep alive', retrievalMode: 'Retrieval mode' };
const PICTURE_EVERY = 3000;
const PICTURE_FOR = 60000;

const stop = (sentence) => { throw new Error(sentence); };
const text = (v) => (v === null || v === undefined ? '' : String(v));
const kindOf = (kind) => DEVICE_KINDS.find((k) => k.kind === kind);
const word = (kind) => (kind === 'metadata' ? 'metadata' : kindOf(kind).one);
const capital = (s) => s.charAt(0).toUpperCase() + s.slice(1);
const lowerFirst = (s) => s.charAt(0).toLowerCase() + s.slice(1);
/** A host as two addresses are compared: lower case, an IPv6 address in its short form and without brackets. */
const hostKey = (host) => {
  const bare = String(host).replace(/^\[|\]$/g, '');
  try { return new URL(`http://${bare.includes(':') ? `[${bare}]` : bare}`).hostname.replace(/^\[|\]$/g, ''); } catch { return bare.toLowerCase(); }
};

/** "rtsp://user:password@host:554/path" in its parts; null for anything else. The login is taken apart here so that it never stays in an address. */
export function rtspParts(value) {
  const m = /^\s*(rtsps?):\/\/(?:([^/?#]*)@)?(\[[0-9a-f:.]+\]|[a-z0-9._-]+)(?::(\d{1,5}))?([/?#]\S*)?\s*$/i.exec(value);
  if (!m) return null;
  const [, scheme, login, host, port, rest = ''] = m;
  const secure = scheme.toLowerCase() === 'rtsps';
  const number = port === undefined ? (secure ? 322 : 554) : Number(port);
  if (number < 1 || number > 65535) return null;
  const decoded = (s) => { try { return decodeURIComponent(s); } catch { return s; } };
  const colon = login === undefined ? -1 : login.indexOf(':');
  return { host, port: number, path: rest.replace(/^\//, ''), secure,
    user: login === undefined ? null : decoded(colon < 0 ? login : login.slice(0, colon)), pass: colon < 0 ? null : decoded(login.slice(colon + 1)),
    url: `${scheme.toLowerCase()}://${host}${port === undefined ? '' : `:${number}`}${rest}` };
}

/** `way`: "rtsp" or "onvif"; `ctx`: { recorderId, recorder, drivers } as the first step of the wizard has them. */
export function addWithCheck(way, { recorderId, recorder, drivers }) {
  const about = CHECKS[way];
  const rtsp = way === 'rtsp';
  // `asked` grows with every check and every leaving of it: an answer to an older one writes nothing.
  const st = { step: S_ADDRESS, busy: false, closed: false, leaving: false, asked: 0, report: null, failed: '', asking: false, lines: null,
    run: null, hardware: null, camera: '', over: false, locked: false, unsure: false, wake: null };
  const error = h('p', { class: 'form-error', hidden: true, role: 'alert' });
  const say = (t) => { error.textContent = t || ''; error.hidden = !t; };

  // ----- address: the password is only ever in its field
  const url = h('ak-field', { label: 'Stream address', placeholder: 'rtsp://192.0.2.40:554/path', maxlength: 2000 });
  const address = h('ak-field', { label: 'Address', placeholder: '192.0.2.61', maxlength: 261 });
  const port = h('ak-field', { label: 'Port', value: '80', maxlength: 5 });
  // Until a port is typed, the field shows the usual one of the address: 443 after "https://", else 80.
  let portTyped = false;
  port.addEventListener('input', () => { portTyped = !!(port.value || '').trim(); });
  address.addEventListener('input', () => { if (!portTyped) port.value = /^\s*https:\/\//i.test(address.value || '') ? '443' : '80'; });
  const user = h('ak-field', { label: rtsp ? 'User name' : 'ONVIF user name', maxlength: NAME_AT_MOST });
  const pass = h('ak-field', { label: 'Password', type: 'password', autocomplete: 'new-password', maxlength: 256 });
  const split = h('div', { class: 'chk-split' });
  /** A login in the pasted address goes into its fields; the parts of the address are shown below it. */
  function takeApart(move) {
    let p = rtspParts(url.value || '');
    if (p && move && p.user !== null) {
      user.value = p.user;
      if (p.pass !== null) pass.value = p.pass;
      url.value = p.url;
      p = rtspParts(p.url);
    }
    fill(split, p ? [['host', p.host], ['port', p.port], ['path', p.path], ['secure', p.secure ? 'yes' : 'no']].map(([k, v]) => h('span', {}, h('i', {}, k), ` ${v}`)) : null);
    return p;
  }
  url.addEventListener('input', () => takeApart(false));
  url.addEventListener('change', () => takeApart(true));
  url.addEventListener('paste', () => setTimeout(() => takeApart(true), 0));

  /** What the check and the add are sent with; throws a sentence for what cannot be sent. */
  function target() {
    const login = { userName: (user.value || '').trim(), password: pass.value || '' };
    if (rtsp) {
      const p = takeApart(true);
      if (!p) stop('Type the stream address as rtsp://host:port/path. User name and password go into their own fields.');
      return { ...p, ...login };
    }
    const typedAddress = (address.value || '').trim();
    const secure = /^https:\/\//i.test(typedAddress);
    let host = typedAddress.replace(/^https?:\/\//i, '').replace(/\/+$/, '');
    const own = /^(\[[^\]]*\]|[^:]*):(\d{1,5})$/.exec(host);
    if (own) { [, host] = own; port.value = own[2]; portTyped = true; address.value = secure ? `https://${host}` : host; }
    const n = Number((port.value || '').trim());
    if (!isAddress(host)) stop('Type the address of the device: an IP address or a host name.');
    if (!/^\d{1,5}$/.test((port.value || '').trim()) || n < 1 || n > 65535) stop('The port is a number from 1 to 65535.');
    return { host, port: n, secure, ...login };
  }
  /** The address of an ONVIF device with its scheme, as the reports say it. */
  const deviceAt = () => `${st.target.secure ? 'https' : 'http'}://${st.target.host}:${st.target.port}`;

  // ----- check
  const checkBox = h('div', { class: 'wiz-part' });
  async function check() {
    const t = target();
    st.target = t;
    const mine = ++st.asked;
    st.report = null;
    st.lines = null; // the names are built from the report anew
    st.failed = '';
    st.asking = true;
    show(S_CHECK);
    fill(checkBox, h('div', { class: 'loading wiz-looking' }, h('ak-spinner', { label: `Checking ${t.host}. That takes some seconds.` })));
    let report = null;
    let failed = '';
    try {
      report = await post(`recorders/${encodeURIComponent(recorderId)}/check/${way}`, rtsp ? { url: t.url, userName: t.userName, password: t.password } : { address: t.secure ? `https://${t.host}` : t.host, port: t.port, userName: t.userName, password: t.password });
    } catch (e) { failed = e.message; }
    if (mine !== st.asked || st.closed) return;
    st.asking = false;
    st.report = report || null;
    st.failed = failed || (report ? '' : 'The service did not say what it found.');
    paintReport();
    foot();
    keepFocus(next);
  }

  /** What is to be set in Milestone: without a check only what the address itself says. */
  function settings() {
    const set = st.report?.set || {};
    if (!rtsp) return { ptz: !!set.ptz };
    // The path is the typed one: the service leaves out what follows a question mark, which may be a key.
    return st.report ? { ...set, connectionURI: st.target.path } : { connectionURI: st.target.path, rTSPPort: st.target.port };
  }
  /** How many devices of each kind the check predicts. */
  function predicted() {
    if (rtsp) return { cameras: 1, microphones: settings().microphone ? 1 : 0 };
    const found = st.report?.found || {};
    const n = Object.fromEntries(KINDS_FOUND.map((k) => [k, Math.min(64, Math.max(0, Math.trunc(Number(found[k]) || 0)))]));
    n.cameras = n.cameras || 1;
    return n;
  }
  const foundWords = () => Object.entries(predicted()).filter(([, n]) => n).map(([k, n]) => (n === 1 ? word(k) : plural(n, kindOf(k).one, `${kindOf(k).one}s`))).join(', ');

  /** The box "Will be set in Milestone", as [label, value] with Milestone's own labels. */
  function willBeSet() {
    const set = settings();
    const out = [['Driver', about.driver]];
    if (rtsp) {
      for (const [k, label] of Object.entries(SET_LABELS)) out.push([label, text(set[k])]);
      if (set.microphone) out.push(['Microphone', `${typeof set.microphone === 'string' ? set.microphone : st.report?.audio?.codec || 'Sound'}, enabled`]);
    } else {
      if (set.ptz) out.push(['PTZ', `enabled${predicted().cameras > 1 ? ' for the first camera only' : ''} (Milestone leaves it off)`]);
      else if (st.report?.ptz?.present) out.push(['PTZ', 'left off (incomplete)']);
      out.push(['Devices enabled', foundWords()]);
    }
    return out.filter(([, v]) => v !== '');
  }

  const videoWords = (v) => [v.codec, v.width && v.height ? `${v.width} × ${v.height}` : '', v.fps ? `${v.fps} fps` : '', v.bitrate ? bitrate(v.bitrate / 8) : ''].filter(Boolean).join(', ');
  const declared = () => (st.report?.profiles || []).filter((p) => p?.letter);
  const stepRow = (s) => {
    const [mark, tone] = MARKS[s.state] || MARKS.na;
    return h('div', { class: 'row' }, said(mark, LABELS[s.key] || capital(text(s.key)), tone, 'chk-name'),
      h('span', { class: 'grow' }, h('span', { class: 'title' }, text(s.text)), s.hint ? h('span', { class: 'sub' }, text(s.hint)) : null));
  };
  const notice = () => h('ak-banner', { kind: 'info' }, `Checked from the OpenXClient computer, not from ${recorder}. If the device is added and Milestone still shows no picture, ${recorder} most likely cannot reach ${st.target.host} on its network.`);

  function paintReport() {
    const r = st.report;
    if (!r) { fill(checkBox, h('ak-banner', { kind: 'bad' }, st.failed), notice()); return; }
    const sum = r.summary || {};
    const device = r.device || {};
    const table = !rtsp && r.streams?.length ? h('table', { class: 'set-table kv chk-streams' },
      h('thead', {}, h('tr', {}, ['Profile', 'Codec', 'Size', 'fps', 'Bit rate'].map((t) => h('th', {}, t)))),
      h('tbody', {}, r.streams.map((s) => h('tr', {}, [s.name, s.codec, s.width && s.height ? `${s.width} × ${s.height}` : '', s.fps, s.bitrate ? bitrate(s.bitrate / 8) : ''].map((v) => h('td', {}, text(v))))))) : null;
    fill(checkBox,
      h('ak-banner', { kind: { ok: 'ok', bad: 'bad' }[sum.state] || 'warn' }, h('b', {}, text(sum.text)), sum.detail ? h('div', {}, text(sum.detail)) : null),
      h('div', { class: 'wiz-two as-form' },
        h('div', { class: 'wiz-part' }, h('div', { class: 'cap' }, rtsp ? 'Checked' : 'Report'), h('div', { class: 'group chk-list' }, (r.steps || []).map(stepRow))),
        h('div', { class: 'wiz-part' },
          rtsp ? null : section('ONVIF conformance, as the device declares it',
            fact('Address', deviceAt()), fact('Device', [device.make, device.model].filter(Boolean).join(' ')), fact('Firmware', text(device.firmware)),
            fact('ONVIF version', text(r.version)),
            declared().map((p) => h('div', { class: 'row' }, h('span', { class: `badge chk-profile${p.declared ? ' on' : ''}` }, text(p.letter)),
              h('span', { class: 'grow' }, h('span', { class: 'title' }, p.declared ? PROFILES[p.letter]?.[0] || 'Declared' : 'Not declared'), PROFILES[p.letter] ? h('span', { class: 'sub' }, PROFILES[p.letter][1]) : null)))),
          table ? [h('div', { class: 'cap' }, 'Streams'), table] : null,
          section('Will be set in Milestone', willBeSet().map(([k, v]) => fact(k, v))))),
      notice());
  }

  /** The report as plain text. It holds no login: the service writes none into its sentences. */
  function reportText() {
    const r = st.report;
    const device = r.device || {};
    return [`ONVIF device ${deviceAt()}, checked from the OpenXClient computer`,
      [r.summary?.text, r.summary?.detail].filter(Boolean).join(' '),
      [device.make, device.model, device.firmware && `firmware ${device.firmware}`, r.version && `ONVIF ${r.version}`].filter(Boolean).join(', '),
      ...(r.steps || []).map((s) => `${LABELS[s.key] || s.key} (${s.state}): ${[s.text, s.hint].filter(Boolean).join(' ')}`),
      ...declared().map((p) => `Profile ${p.letter}: ${p.declared ? 'declared' : 'not declared'}`),
      ...(r.streams || []).map((s) => `Stream ${s.name}: ${videoWords(s)}`),
      ...willBeSet().map(([k, v]) => `${k}: ${v}`)].filter(Boolean).join('\n');
  }

  // ----- names and groups: before anything is added
  const hwName = h('ak-field', { label: 'Name of the hardware', maxlength: NAME_AT_MOST });
  const nameBox = h('div', { class: 'wiz-part' });
  const counted = h('span', { class: 'sec grow', slot: 'foot' });
  const enabled = () => (st.lines || []).filter((l) => l.check.checked);
  const groupWords = (l) => {
    if (!l.group) return 'No group';
    if (l.group.name !== undefined) return `New: ${l.group.name}`;
    return groupList(l.kind).find((x) => x.group.id === l.group.id)?.path || 'No group';
  };
  const suffix = (kind, i, n) => (kind === 'cameras' && n === 1 ? '' : ` ${word(kind)}${n > 1 ? ` ${i + 1}` : ''}`);
  const follow = () => {
    const now = (hwName.value || '').trim();
    if (!now) return;
    for (const l of st.lines || []) if (!l.own) l.field.value = `${now}${l.suffix}`.slice(0, NAME_AT_MOST);
  };
  hwName.addEventListener('input', follow);

  async function buildNames() {
    if (st.lines) return;
    const n = predicted();
    const kinds = KINDS_FOUND.filter((k) => n[k]);
    fill(nameBox, h('ak-empty', { kind: 'loading', heading: 'Reading the groups' }));
    await Promise.all(kinds.map((k) => loadGroups(k)));
    if (st.closed) return;
    const device = st.report?.device || {};
    hwName.value = ([device.make, device.model].filter(Boolean).join(' ') || st.target.host).slice(0, NAME_AT_MOST);
    st.lines = kinds.flatMap((kind) => Array.from({ length: n[kind] }, (_, i) => {
      const all = groupList(kind);
      // The group used last in this browser, else the first.
      const last = all.find((x) => x.group.id === kept(`oxc.add.group.${kind}`)) || all[0];
      const label = `${capital(word(kind))}${n[kind] > 1 ? ` ${i + 1}` : ''}`;
      const l = { kind, i, label, suffix: suffix(kind, i, n[kind]), own: false, group: last ? { id: last.group.id } : null,
        check: h('ak-check', { checked: true, label: `Enable ${label}`, 'data-tip': 'Enabled' }),
        field: labelled(h('ak-field', { maxlength: NAME_AT_MOST }), `Name of ${label}`) };
      l.field.addEventListener('input', () => { l.own = true; });
      l.button = h('button', { class: 'pill tiny chk-group', type: 'button', onclick: () => chooseGroupOf(l) });
      l.check.addEventListener('change', () => paintLines());
      return l;
    }));
    follow();
    fill(nameBox, h('div', { class: 'wiz-ntable', role: 'table', 'aria-label': 'The devices and their groups' },
      h('div', { class: 'wiz-nrow grp head', role: 'row' }, h('span', {}, 'Enabled'), h('span', {}, 'Device'), h('span', {}, 'Name'), h('span', {}, 'Device group')),
      h('div', { class: 'wiz-ngroup', role: 'rowgroup' }, st.lines.map((l) => h('div', { class: 'wiz-nrow grp', role: 'row' }, h('span', { class: 'wiz-tick', role: 'cell' }, l.check),
        h('span', { class: 'wiz-kind', role: 'cell' }, icon(kindOf(l.kind).icon, 'go'), l.label), h('span', { role: 'cell' }, l.field), h('span', { role: 'cell' }, l.button))))),
      st.full = h('p', { class: 'hint' }));
    paintLines();
  }

  function paintLines() {
    const warnings = new Set();
    for (const l of st.lines || []) {
      const on = l.check.checked;
      l.button.disabled = !on;
      fill(l.button, on ? `${groupWords(l)} · change` : 'not enabled');
      l.button.setAttribute('aria-label', `Device group of ${l.label}: ${on ? groupWords(l) : 'not enabled'}`);
      const g = on && l.group?.id ? findGroup(l.kind, l.group.id)?.group : null;
      const more = g ? g.devices.length + enabled().filter((x) => x.kind === l.kind && x.group?.id === l.group.id).length : 0;
      if (more >= GROUP_LIMIT) warnings.add(`“${g.name}” then has ${more} devices: Milestone advises fewer than ${GROUP_LIMIT}.`);
      if (groupsError(l.kind)) warnings.add(groupsError(l.kind));
    }
    if (st.full) st.full.textContent = [...warnings].join(' ');
    counted.textContent = `${plural(enabled().length, 'device')} enabled · takes one device licence`;
  }

  async function chooseGroupOf(l) {
    const fresh = [...new Set((st.lines || []).filter((x) => x.kind === l.kind && x.group?.name !== undefined).map((x) => x.group.name))];
    const now = !l.group ? 'none' : l.group.name !== undefined ? `new:${l.group.name}` : l.group.id;
    const r = await pickDialog({ title: `Device group of ${l.label.toLowerCase()}`, many: false, need: 'Choose a group.', placeholder: 'Search groups…', empty: 'No group matches.', label: 'Device groups',
      picked: new Set([now]), top: () => [{ id: 'make', name: 'New group…', icon: 'plus' }, { id: 'none', name: 'No group', icon: 'minus' }],
      items: [...groupList(l.kind).map((x) => ({ id: x.group.id, name: x.path, icon: 'folder' })), ...fresh.map((name) => ({ id: `new:${name}`, name, sub: 'new', icon: 'folder' }))] });
    const id = r?.[0]?.id;
    if (!id || st.closed) return;
    if (id === 'make') {
      // Only the name now: the group is made with the other steps, so that nothing is written before "Add to Milestone".
      await askName('New group', '', 'Choose', async (name) => {
        if (!name) stop('Give the group a name.');
        if (name.length > GROUP_NAME_AT_MOST) stop(`A name can have at most ${GROUP_NAME_AT_MOST} characters.`);
        if (!(await sameNameOk(l.kind, '', name))) return false;
        l.group = { name };
        return true;
      });
    } else l.group = id === 'none' ? null : id.startsWith('new:') ? { name: id.slice(4) } : { id };
    paintLines();
    keepFocus(l.button);
  }

  // ----- adding: every write once, in its line
  const bar = h('ak-progress', { label: 'Adding', value: 0 });
  const runBox = h('div', { class: 'wiz-part' });
  const line = (title, sub, work) => ({ title, sub, work, state: 'wait', said: '', took: '', el: null });
  function paintRun() {
    const rows = st.run.map((l) => {
      const mark = l.state === 'run' ? h('ak-spinner', { size: 'small', label: 'Working' })
        : said(...{ wait: ['clock', 'Waiting', 'off'], done: ['tick', 'Done', 'on'], warn: ['warn', 'Warning', 'warn'], fail: ['error', 'Failed', 'bad'], skip: ['minus', 'Left out', 'off'] }[l.state]);
      return h('div', { class: 'row' }, h('span', { class: 'chk-mark' }, mark),
        h('span', { class: 'grow' }, h('span', { class: 'title' }, l.title), h('span', { class: `sub${l.state === 'fail' ? ' bad' : ''}` }, l.said || l.sub)), h('span', { class: 'sec' }, l.took));
    });
    bar.value = Math.round((st.run.filter((l) => !['wait', 'run'].includes(l.state)).length / st.run.length) * 100);
    fill(runBox, bar, h('div', { class: 'group chk-list' }, rows), st.end || null);
  }
  /** Runs one line. `work()` answers what to say, { warn } for a warning, { skip } for nothing to do; it throws a sentence for a failure. */
  async function step(l) {
    if (st.closed) return false;
    l.state = 'run';
    paintRun();
    const began = performance.now();
    try {
      const r = await l.work();
      l.state = r?.skip !== undefined ? 'skip' : r?.warn !== undefined ? 'warn' : 'done';
      l.said = r?.skip ?? r?.warn ?? r ?? '';
      l.missed = !!r?.missed; // left undone because something before it failed
    } catch (e) { l.state = 'fail'; l.said = e.message; l.missed = true; }
    if (l.state !== 'skip') l.took = `${Math.max(1, Math.round((performance.now() - began) / 1000))} s`;
    if (!st.closed) paintRun();
    return l.state !== 'fail';
  }

  const need = (what) => { if (!what) return { skip: 'Left out: the devices of the hardware could not be read.', missed: true }; return null; };
  const hardwarePath = () => `hardware/${encodeURIComponent(st.hardware)}`;

  async function addHardwareOnce() {
    const t = st.target;
    const driver = checkDriver(drivers, way);
    if (!driver) stop(`${recorder} does not list the ${about.driver}.`);
    // A second hardware at the same address and port is taken by Milestone and never started by the recording
    // server (6.7). Asked anew, so that a hardware removed a moment ago is not in the way; a reading that fails
    // stops nothing.
    await post('status/refresh').catch(() => {});
    let rows = [];
    try { rows = (await get('status/hardware')).rows || []; } catch { /* not known */ }
    const there = rows.flatMap((row) => {
      let at = null;
      try { at = new URL(row.address); } catch { return []; }
      return hostKey(at.hostname) === hostKey(t.host) ? [{ row, port: Number(at.port) || (at.protocol === 'https:' ? 443 : 80) }] : [];
    });
    // The RTSP port is a setting of the stream, so the port of the hardware's own address carries nothing for a
    // Universal hardware: it takes one no hardware at this host has. The port of an ONVIF device is the device's.
    let webPort = rtsp ? 80 : t.port;
    if (rtsp) {
      const used = new Set(there.map((x) => x.port));
      while (used.has(webPort) && webPort < 80 + 64) webPort += 1;
    } else {
      const taken = there.find((x) => x.port === t.port && String(x.row.recorderId).toLowerCase() === recorderId.toLowerCase());
      if (taken) stop(`“${taken.row.name}” is at this address and port in Milestone. Milestone would take a second hardware there, but ${recorder} would never start it. Remove “${taken.row.name}” first, or use it.`);
    }
    const made = await post(`recorders/${encodeURIComponent(recorderId)}/hardware`, { address: `${t.host}:${webPort}`, https: !rtsp && t.secure, driverId: driver.id, userName: t.userName, password: t.password })
      .catch((e) => {
        // Without an answer, or with a failure of a server, the task may have gone through.
        st.unsure = !e.status || e.status >= 500 || e.body?.outcome === 'running';
        throw e;
      });
    st.hardware = made.id;
    return '';
  }

  async function readDevices() {
    const { devices } = await get(`${hardwarePath()}/devices`);
    const n = predicted();
    st.devices = {};
    let extra = 0;
    const missing = [];
    for (const k of DEVICE_KINDS) {
      st.devices[k.kind] = [...(devices?.[k.kind] || [])].sort((a, b) => (a.channel ?? 0) - (b.channel ?? 0) || byNameOf(a, b));
      const have = st.devices[k.kind].length;
      extra += Math.max(0, have - (n[k.kind] || 0));
      if ((n[k.kind] || 0) > have) missing.push(plural((n[k.kind] || 0) - have, k.one));
    }
    st.camera = st.devices.cameras[0]?.id || '';
    const found = DEVICE_KINDS.filter((k) => st.devices[k.kind].length).map((k) => plural(st.devices[k.kind].length, k.one)).join(', ') || 'No devices';
    const words = [found, extra ? `${plural(extra, 'more device')} left switched off` : '', missing.length ? `Milestone made no ${missing.join(', ')} of what the check found` : ''].filter(Boolean).join('; ');
    return missing.length ? { warn: words } : words;
  }

  /** The camera's settings part: stream 1 and the two general ones, written through the route of the camera page and read back. */
  async function setStream() {
    if (need(st.camera)) return need(st.camera);
    const set = settings();
    const read = async () => {
      const cfg = await get(`cameras/${encodeURIComponent(st.camera)}?many`);
      return walked('Settings', 'settings', cfg.settings, cfg.definitions?.settings);
    };
    const find = (entries, k) => entries.find((e) => e.k === k && (STREAM_KEYS.includes(k) ? e.path[1] === 'stream' && e.path[2] === 0 : e.path[1] !== 'stream'));
    const wanted = Object.keys(SET_LABELS).filter((k) => text(set[k]) !== '');
    if (!wanted.length) return { skip: 'The check gave nothing to set.' };
    const before = await read();
    const changes = wanted.map((k) => [k, find(before, k)]).filter(([k, e]) => e && text(e.v) !== text(set[k])).map(([k, e]) => ({ part: 'settings', path: e.path, value: set[k] }));
    const answer = changes.length ? await put(`cameras/${encodeURIComponent(st.camera)}/settings`, bodiesOf(changes).settings) : null;
    const after = changes.length ? await read() : before;
    const lost = wanted.flatMap((k) => {
      const e = find(after, k);
      if (!e) return [`Milestone has no setting “${SET_LABELS[k]}” on this camera.`];
      return text(e.v) === text(set[k]) ? [] : [`Milestone did not keep ${SET_LABELS[k]} “${text(set[k])}”: it has “${text(e.v)}”.`];
    });
    if (lost.length) return { warn: lost.join(' ') };
    return answer?.note || wanted.map((k) => `${SET_LABELS[k]} ${text(set[k])}`).join(', ');
  }

  async function enablePtz() {
    const read = async () => {
      const cfg = await get(hardwarePath());
      return walked('PTZ', 'hardwarePtzSettings', cfg.hardwarePtzSettings, cfg.definitions?.hardwarePtzSettings).filter((e) => e.k === 'ptzEnabled');
    };
    // The entries follow the channels: the first is the first camera's.
    const [entry] = await read();
    if (!entry) stop('Milestone offers no PTZ setting for this hardware.');
    await put(`${hardwarePath()}/hardwarePtzSettings`, bodiesOf([{ part: 'hardwarePtzSettings', path: entry.path, value: true }]).hardwarePtzSettings);
    const [now] = await read();
    return String(now?.v) === 'true' ? `PTZ is enabled${predicted().cameras > 1 ? ' for the first camera' : ''}.` : { warn: 'Milestone did not keep PTZ enabled.' };
  }

  const deviceOf = (l) => st.devices?.[l.kind]?.[l.i];
  async function nameAll() {
    const failed = [];
    const name = (hwName.value || '').trim();
    try { await put(hardwarePath(), { name, enabled: true }); } catch (e) { failed.push(`Hardware: ${e.message}`); }
    for (const l of st.lines) {
      const d = deviceOf(l);
      if (!d || st.closed) continue;
      const now = l.field.value.trim();
      const body = { ...(now !== d.name ? { name: now } : {}), ...(l.check.checked ? { enabled: true } : {}) };
      if (!Object.keys(body).length) continue;
      try { await put(`devices/${l.kind}/${d.id}`, body); l.on = l.check.checked; } catch (e) { failed.push(`${l.label}: ${e.message}`); }
    }
    if (failed.length) stop(failed.join(' '));
    return st.devices ? '' : { warn: 'Only the hardware was named: its devices could not be read.', missed: true };
  }

  async function groupAll() {
    if (need(st.devices)) return need(st.devices);
    const targets = new Map(); // kind and group -> { kind, group, ids }
    for (const l of enabled()) {
      const d = deviceOf(l);
      if (!d || !l.group) continue;
      const key = `${l.kind} ${l.group.id ?? `new ${l.group.name}`}`;
      if (!targets.has(key)) targets.set(key, { kind: l.kind, group: l.group, ids: [] });
      targets.get(key).ids.push(d.id);
    }
    if (!targets.size) return { skip: 'No group was chosen.' };
    const done = [];
    const failed = [];
    for (const t of targets.values()) {
      if (st.closed) break;
      const name = t.group.name ?? findGroup(t.kind, t.group.id)?.group.name ?? 'the group';
      try {
        const id = t.group.id ?? (await post(`devicegroups/${t.kind}`, { name })).id;
        await post(`devicegroups/${t.kind}/${id}/members`, { ids: t.ids });
        keep(`oxc.add.group.${t.kind}`, id);
        done.push(`${plural(t.ids.length, kindOf(t.kind).one)} in “${name}”`);
      } catch (e) { failed.push(`“${name}”: ${e.message}`); }
    }
    await Promise.all([...new Set([...targets.values()].map((t) => t.kind))].map((k) => loadGroups(k)));
    if (failed.length) stop([...failed, done.length ? `Done: ${done.join(', ')}.` : ''].filter(Boolean).join(' '));
    return done.join(', ');
  }

  /** The state of the camera as the service has it, its recording server asked each time; a minute at most. */
  async function firstPicture() {
    if (need(st.devices)) return need(st.devices);
    const camera = st.lines.find((l) => l.kind === 'cameras' && l.i === 0);
    if (!camera?.on) return { skip: 'The camera is not enabled.', missed: !!camera?.check.checked }; // ticked and still off: enabling it failed
    const until = Date.now() + PICTURE_FOR;
    while (!st.closed && Date.now() < until) {
      await new Promise((resolve) => { st.wake = resolve; st.timer = setTimeout(resolve, PICTURE_EVERY); });
      if (st.closed) break;
      let row = null;
      try { row = await get(`status/devices/${encodeURIComponent(st.camera)}?fresh=1`); } catch { /* not known yet: asked again */ }
      if (row?.state === 'online') return `${capital(recorder)} reaches the device.`;
      if (row?.state === 'unlicensed') return { warn: 'The camera is not licensed, so it gives no picture until a licence is added.' };
    }
    // The last cause is one the reading before the add cannot rule out: a hardware this user does not see, or one written as a name instead of an address.
    return { warn: `No picture yet. ${capital(recorder)} most likely cannot reach ${st.target.host} on its network, or the login is not the one of the device. It can also be that Milestone has another hardware for this device at the same address and port: the recording server starts only one of them.` };
  }

  async function addAll() {
    const ticked = () => enabled().length;
    const name = (hwName.value || '').trim();
    const adding = line(`Adding the hardware to ${recorder}`, `${about.driver}, ${st.target.secure && !rtsp ? deviceAt() : st.target.host}`, addHardwareOnce);
    const after = [
      line('Reading what Milestone made of it', '', readDevices),
      rtsp ? line('Setting the stream', '', setStream) : null,
      !rtsp && settings().ptz ? line('Enabling PTZ', 'Milestone leaves PTZ off', enablePtz) : null,
      line(`Naming and enabling ${plural(ticked(), 'device')}`, '', nameAll),
      line('Putting them into their groups', '', groupAll),
    ].filter(Boolean);
    const picture = line(`Waiting for the first picture on ${recorder}`, 'This shows that the recording server reaches the device.', firstPicture);
    st.run = [adding, ...after, picture];
    st.hardware = null;
    st.camera = '';
    st.devices = null;
    st.unsure = false;
    st.over = false;
    st.short = false;
    st.end = null;
    st.locked = true;
    d.setAttribute('label', `Adding ${name}`);
    show(S_ADD);
    const added = await step(adding);
    if (added) {
      for (const l of after) await step(l);
      // The tree has it before the wait, which may be long and may be left.
      st.locked = false;
      foot();
      await hardwareChanged(() => hardwareById(st.hardware)).catch(() => {});
      await step(picture);
      if (st.camera && !st.closed) rereadTree().catch(() => {});
    } else {
      st.run = [adding];
    }
    if (st.closed) return;
    st.locked = false;
    st.over = true;
    st.end = added ? outcome(name) : refusal(adding.said);
    paintRun();
    foot();
    keepFocus(next, runBox);
  }

  /** Why nothing is in Milestone, or that nobody knows. */
  function refusal(why) {
    if (st.unsure) return h('ak-banner', { kind: 'warn' }, `It is not known whether the hardware was added. Nothing was sent twice: look at ${recorder} before trying again.`);
    return h('ak-banner', { kind: 'bad' }, /already|mac ?address/i.test(why) ? 'Milestone has this device already, as another hardware. Remove that one first, or use it. Nothing was added.' : 'Nothing was added.');
  }
  function outcome(name) {
    const short = st.run.filter((l) => l.state === 'fail' || l.state === 'warn');
    const missing = st.run.filter((l) => l.missed);
    st.short = short.length > 0;
    return h('ak-banner', { kind: short.length ? 'warn' : 'ok' }, missing.length
      ? `“${name}” is in Milestone on ${recorder}. Not done: ${missing.map((l) => lowerFirst(l.title)).join(', ')}.`
      : short.length ? `“${name}” is in Milestone on ${recorder}. Look at the lines with a warning.` : `“${name}” is in Milestone on ${recorder}.`);
  }

  // ----- the dialog around the steps
  const licences = licenceNote();
  const panels = [
    [rtsp ? [url, split] : h('div', { class: 'wiz-two' }, address, port), h('div', { class: 'wiz-two' }, user, pass)],
    [checkBox],
    [hwName, nameBox],
    [runBox],
  ].map((kids) => h('div', { class: 'wiz-panel', hidden: true }, kids));
  const steps = h('ol', { class: 'wiz-steps', 'aria-label': 'Steps' }, STEPS.map((s, i) => h('li', {}, h('b', {}, String(i + 1)), h('span', {}, s))));
  const button = (cls = '', onclick = null) => h('button', { slot: 'foot', class: `pill${cls}`, type: 'button', onclick });
  // The second click of a double-click does nothing: by then the button may be that of the next step.
  const press = (b, job) => b.addEventListener('click', (e) => { if (e.detail <= 1) job(); });
  const cancel = button(' at-start');
  press(cancel, () => leave());
  cancel.textContent = 'Cancel';
  const back = button();
  const copy = button('', () => navigator.clipboard.writeText(reportText()).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' })));
  copy.textContent = 'Copy report';
  const again = button();
  const next = button(' primary');
  const d = h('ak-dialog', { label: `${about.heading} to ${recorder}`, class: 'wiz wiz-short', fixed: true }, h('div', { class: 'wiz-top' }, steps, licences.el), panels, error, cancel, counted, back, copy, again, next);
  const typed = typedIn(d);

  function foot() {
    const s = st.step;
    const run = s === S_ADD;
    const added = run && !!st.hardware;
    const refused = run && st.over && !st.hardware;
    const open = added && st.over;
    [...steps.children].forEach((li, i) => { li.className = i < s || st.over && !refused ? 'done' : i === s ? 'now' : ''; if (i === s) li.setAttribute('aria-current', 'step'); else li.removeAttribute('aria-current'); });
    panels.forEach((p, i) => { p.hidden = i !== s - 1; });
    const end = added && st.over;
    cancel.disabled = st.busy || run && st.locked;
    cancel.textContent = run ? 'Close' : 'Cancel';
    counted.hidden = s !== S_NAMES;
    // At the end of a run that went well "Add another" stands where "Back" was.
    back.hidden = run && !refused && !(end && !st.short);
    back.disabled = st.busy;
    again.disabled = st.busy;
    back.textContent = end ? 'Add another' : 'Back';
    copy.hidden = !(s === S_CHECK && !rtsp && st.report && navigator.clipboard);
    // "Check again" on the report, "Try again" after a refusal, "Remove it again" after a step that fell short.
    again.hidden = !(s === S_CHECK && !st.asking || refused && !st.unsure || end && st.short);
    again.textContent = s === S_CHECK ? 'Check again' : refused ? 'Try again' : 'Remove it again';
    next.hidden = s === S_CHECK && st.asking || refused;
    next.disabled = st.busy || run && !st.over;
    next.textContent = s === S_ADDRESS ? 'Check' : s === S_CHECK ? (!st.report ? 'Go on without a check' : st.report.summary?.state === 'ok' ? 'Next: names and groups' : 'Go on anyway')
      : s === S_NAMES ? 'Add to Milestone' : st.camera && !st.short ? 'Open the camera' : 'Open the hardware';
  }
  const show = (s) => {
    st.step = s;
    say('');
    foot();
    setTimeout(() => { if (st.step === s) (panels[s - 1].querySelector('ak-field input') || (next.hidden || next.disabled ? cancel : next)).focus(); }, 50);
  };
  const openItem = (key) => { d.close(); go(`status/recorder:${recorderId}/${key}`); };
  /** Back to the first step of "Add hardware", with this way still chosen or not. */
  const restart = (chosen) => { d.dataset.left = '1'; d.close(); addHardware(recorderId, chosen); };

  press(next, async () => {
    if (st.busy) return;
    say('');
    try {
      if (st.step === S_ADDRESS) await check();
      else if (st.step === S_CHECK) {
        st.busy = true;
        show(S_NAMES);
        await buildNames();
        st.busy = false;
        foot();
        setTimeout(() => hwName.querySelector('input')?.focus(), 50);
      } else if (st.step === S_NAMES) {
        if (!(hwName.value || '').trim()) stop('Give the hardware a name.');
        if (st.lines.some((l) => !l.field.value.trim())) stop('Every device needs a name.');
        await addAll();
      } else openItem(st.camera && !st.short ? `cam:${st.camera}` : `hw:${st.hardware}`);
    } catch (e) { st.busy = false; st.locked = false; say(e.message); foot(); }
  });
  press(back, () => {
    if (st.busy) return;
    if (st.step === S_ADDRESS) restart(way);
    else if (st.step === S_CHECK) { st.asked += 1; st.asking = false; show(S_ADDRESS); }
    else if (st.step === S_NAMES) show(S_CHECK);
    else if (!st.hardware) { st.over = false; d.setAttribute('label', `${about.heading} to ${recorder}`); show(S_ADDRESS); }
    else restart();
  });
  press(again, async () => {
    if (st.busy) return;
    say('');
    try {
      if (st.step === S_CHECK) await check();
      else if (!st.hardware) { licences.again(); await addAll(); }
      else {
        // Its question comes after a reading: until it is answered, no second one is asked.
        st.busy = true;
        foot();
        try { await removeHardware(st.hardware, { done: () => d.close() }); } finally { st.busy = false; foot(); }
        keepFocus(again);
      }
    } catch (e) { say(e.message); }
  });
  async function leave() {
    if (st.busy || st.leaving || st.step === S_ADD && st.locked) return;
    st.leaving = true;
    const stay = st.step !== S_ADD && typed() && !(await confirmDialog('What you entered here is lost.', { title: 'Close without finishing?', ok: 'Close', danger: true }));
    st.leaving = false;
    if (!stay) d.close();
  }
  d.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && e.repeat) { e.preventDefault(); return; } // a held Enter presses one button once
    if (e.key === 'Escape' && !e.defaultPrevented) { e.preventDefault(); leave(); }
    if (e.key === 'Enter' && st.step === S_ADDRESS && e.target.closest('input') && !next.disabled) { e.preventDefault(); next.click(); }
  });
  d.addEventListener('close', (e) => {
    if (e.target !== d || d.querySelector('dialog')?.open) return;
    // The browser closes it all the same on a second Escape: it stays while it writes, so no step is left out.
    if (st.locked && !d.dataset.gone) { d.open(); return; }
    st.closed = true;
    st.asked += 1;
    d.dataset.left = '1';
    clearTimeout(st.timer);
    st.wake?.();
    pass.value = ''; // nothing of the login outlives the dialog
    if (st.target) st.target.password = '';
    // Left while it waits for the picture: the tree follows the camera from here, as after any switching on.
    const camera = st.lines?.find((l) => l.kind === 'cameras' && l.i === 0);
    if (st.hardware && !st.over && !st.locked && camera?.on && !d.dataset.gone) starting([{ id: st.camera, name: camera.field.value, hardware: st.hardware }]);
    setTimeout(() => d.remove(), 400);
  });
  document.body.append(d);
  show(S_ADDRESS);
  d.open();
}
