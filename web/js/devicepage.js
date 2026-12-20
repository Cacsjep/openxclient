// The page of one microphone, speaker, metadata device, input or output: the property sheet of a
// camera (device.js) without a picture, with the tabs Milestone has something for. A metadata device has what it
// recorded in the place of the picture (metadata.js).
import { h, fill, bytes, arrow, byNameOf } from './util.js';
import { get } from './api.js';
import { can, sameId } from './state.js';
import { enabledWord } from './ui.js';
import { go } from './nav.js';
import { keeps, cameraById } from './status.js';
import { walked, chosen, rowsOf, section, cards, grouped, groupCards, fact, jump, yes, plain, LEFT, DURING } from './sheet.js';
import { pane, split, eventEntries, eventsTab, pageOpened, EVENT_LIST, CAMERA_FIELDS, CLIENT_FIELDS } from './device.js';
import { recordedMetadata } from './metadata.js';
import { DEVICE_KINDS, deviceInGroups, outputActions, loadGroups, whenGroupsChange } from './devadmin.js';

const hasAny = (entries, tab) => entries.some((e) => e.tab === tab);
const DEVICE_TABS = [['info', 'Info'], ['settings', 'Settings', (cfg) => hasAny(deviceEntries(cfg), 'Settings')], ['record', 'Record', (cfg) => cfg.device?.recordingEnabled !== undefined],
  ['events', 'Events', (cfg) => !!cfg.hardwareDeviceEvents?.[0]?.[EVENT_LIST]?.length], ['client', 'Client', (cfg) => !!cfg.clientSettings?.[0]]];
// The fields a camera has too, as far as Milestone has them for the kind.
const DEVICE_FIELDS = CAMERA_FIELDS.filter(([, group, key]) => group !== 'Recording frame rate' && key !== 'recordOnRelatedDevices');
/** `x` is left out where only the tabs are asked about: the events in use are among the entries only with it. */
const deviceEntries = (cfg, x = null) => {
  const d = cfg.definitions || {};
  return [...chosen(DEVICE_FIELDS, 'device', cfg.device, d.device), ...walked('Settings', 'settings', cfg.settings, d.settings, LEFT.device),
    ...(x ? eventEntries('Events', 'hardwareDeviceEvents', cfg.hardwareDeviceEvents, d.hardwareDeviceEvents, x) : []), ...chosen(CLIENT_FIELDS, 'clientSettings', cfg.clientSettings?.[0], d.clientSettings?.[0])];
};

/** `param` is "<kind>:<id>", the kind as the service calls it ("inputs"). */
export function devicePage(main, { chrome, param }) {
  const at = param.indexOf(':');
  const [kind, id] = [param.slice(0, at), param.slice(at + 1)];
  const k = DEVICE_KINDS.find((one) => one.kind === kind) || DEVICE_KINDS[1];
  const title = (cfg) => {
    const d = cfg?.device;
    const actions = kind === 'outputs' && d && cfg.maySwitch !== false ? outputActions(d).map((a) => h('button', { class: 'pill', type: 'button', onclick: a.run }, a.label)) : [];
    chrome({ title: d?.name || k.one.replace(/^./, (c) => c.toUpperCase()), icon: k.icon, actions });
  };

  function draw(tab, cfg, x) {
    const dev = cfg.device || {};
    const [hw, st, recorder] = [cfg.hardware, cfg.storage, cfg.recorder];
    const entries = deviceEntries(cfg, x);
    if (tab === 'settings') return groupCards(grouped(entries.filter((e) => e.tab === 'Settings')), x);
    if (tab === 'events') return eventsTab('hardwareDeviceEvents', cfg.hardwareDeviceEvents, cfg.definitions?.hardwareDeviceEvents, x);
    if (tab === 'record') {
      return cards(section('Pre-buffer', rowsOf(entries, 'Record', 'Pre-buffer', x)), section('Recording', rowsOf(entries, 'Record', 'Recording', x)),
        section('Storage', fact('Storage', st?.name), fact('Path', st?.diskPath), fact('Keeps', st?.retainMinutes ? keeps(st.retainMinutes) : ''), fact('Largest size', st?.maxSize ? bytes(st.maxSize * 1048576) : ''),
          fact('Edge storage', yes(dev.edgeStorageEnabled)), fact('Failover', DURING.find(([v]) => v === dev.failoverSetting)?.[1] || plain(dev.failoverSetting))));
    }
    if (tab === 'client') {
      const cameras = [...(cfg.cameras || [])].sort(byNameOf).map((c) => {
        const from = cameraById(c.id)?.recorderId;
        const inner = [h('span', { class: 'grow cam-key wide' }, c.name || 'Unknown camera'), c.enabled === false ? enabledWord(false) : null];
        return from ? h('button', { class: 'row', type: 'button', onclick: () => go(`status/recorder:${from}/cam:${c.id}`) }, inner, arrow()) : h('div', { class: 'row' }, inner);
      });
      return cards(section('Client settings', rowsOf(entries, 'Client', 'Client settings', x)), section('Related cameras', cameras));
    }
    return cards(section('General', rowsOf(entries, 'Info', 'General', x)),
      section('Hardware', hw?.id && recorder?.id ? jump('Hardware', hw.name, `status/recorder:${recorder.id}/hw:${hw.id}`) : fact('Hardware', hw?.name), dev.channel === undefined || dev.channel === null ? null : fact('Port', String(dev.channel + 1)),
        fact('Model', hw?.model), fact('Address', hw?.address), fact('Enabled', hw ? yes(hw.enabled) : ''),
        recorder?.id ? jump('Recording server', recorder.name || '', `status/recorder:${recorder.id}`) : null),
      section('Identity', fact('Id', dev.id || id, 'mono')));
  }

  const base = `devices/${kind}/${encodeURIComponent(id)}`;
  const side = pane({ tabs: DEVICE_TABS, store: 'oxc.device.tab', base, own: 'device', parts: new Set(['settings', 'clientSettings', 'hardwareDeviceEvents']), locked: !can(kind),
    read: async () => { const cfg = await get(base); title(cfg); return cfg; }, draw, entries: deviceEntries, changed: () => loadGroups(kind) });
  // Renamed or switched from a menu while its page is open: read again, unless something waits to be saved.
  const off = whenGroupsChange(() => {
    const [now, had] = [deviceInGroups(kind, id), side.cfg()?.device];
    if (now && had && (now.name !== had.name || now.enabled !== had.enabled) && !side.dirty()) side.reload();
  });
  pageOpened({ main, side, covers: (hid) => sameId(side.cfg()?.hardware?.id ?? '', hid) });
  title(null);
  const recorded = kind === 'metadata' ? recordedMetadata(id) : null;
  fill(main, recorded ? split(h('div', { class: 'cam-stage' }, recorded.el), side.el) : h('div', { class: 'srv-page' }, side.el));
  side.reload();
  return { update: () => true, dirty: side.dirty, save: side.save, stop: () => { off(); recorded?.stop(); } };
}
