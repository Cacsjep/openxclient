// Fake events of a camera, for the gallery and the tests: every state of ak-event-picker.

const key = (name, type, values = [], source = false) => ({ name, type, values, source });

/** One event the way the backend lists it. `path` is the topic, with a namespace per part. */
function event(group, name, path, state, keys = []) {
  const filter = {};
  let ns = 'tns1'; // a part without a namespace is in the one before it
  path.split('/').forEach((part, i) => {
    const colon = part.indexOf(':');
    if (colon > 0) ns = part.slice(0, colon);
    filter[`${ns}:topic${i}`] = part.slice(colon + 1);
  });
  for (const k of keys) filter[k.name] = null;
  // The state of an event with one is its boolean data key.
  if (state) { const s = keys.find((k) => !k.source && k.type === 'boolean'); if (s) s.state = true; }
  return { topic: path, name, group, state, keys, filter };
}

export const events = [
  event('Device', 'Virtual input', 'tns1:Device/tnsaxis:IO/VirtualInput', true, [key('port', 'int', ['1', '2', '3', '4', '5', '6', '7', '8'], true), key('active', 'boolean')]),
  event('Device', 'Digital input port', 'tns1:Device/tnsaxis:IO/Port', true, [key('port', 'int', ['0', '1'], true), key('state', 'boolean')]),
  event('Device', 'Manual trigger', 'tns1:Device/tnsaxis:IO/VirtualPort', true, [key('port', 'int', ['1'], true), key('state', 'boolean')]),
  event('Device', 'Casing open', 'tns1:Device/tnsaxis:Tampering/CasingOpen', true, [key('Open', 'boolean')]),
  event('Device', 'Shock detected', 'tns1:Device/tnsaxis:Tampering/ShockDetected', false),
  event('Device', 'System ready', 'tns1:Device/tnsaxis:SystemMessage/SystemReady', true, [key('ready', 'boolean')]),
  event('Device', 'Network lost', 'tns1:Device/tnsaxis:Network/Lost', true, [key('interface', 'string', ['eth0'], true), key('lost', 'boolean')]),
  event('Video source', 'Day or night', 'tns1:VideoSource/tnsaxis:DayNightVision', true, [key('VideoSourceConfigurationToken', 'int', ['1'], true), key('day', 'boolean')]),
  event('Video source', 'Camera tampering', 'tns1:VideoSource/tnsaxis:Tampering', false, [key('channel', 'int', ['1'], true), key('tampering', 'int')]),
  event('Video source', 'Live stream accessed', 'tns1:VideoSource/tnsaxis:LiveStreamAccessed', true, [key('accessed', 'boolean')]),
  event('Video source', 'Motion alarm', 'tns1:VideoSource/MotionAlarm', true, [key('Source', 'string', ['1'], true), key('State', 'boolean')]),
  event('Analytics', 'Object Analytics: Scenario 1', 'tnsaxis:CameraApplicationPlatform/ObjectAnalytics/Device1Scenario1', true, [key('active', 'boolean')]),
  event('Analytics', 'Object Analytics: Scenario 2', 'tnsaxis:CameraApplicationPlatform/ObjectAnalytics/Device1Scenario2', true, [key('active', 'boolean')]),
  event('Analytics', 'Object Analytics: Any scenario', 'tnsaxis:CameraApplicationPlatform/ObjectAnalytics/Device1ScenarioANY', true, [key('active', 'boolean')]),
  event('Analytics', 'Video motion detection: Profile 1', 'tnsaxis:CameraApplicationPlatform/VMD/Camera1Profile1', true, [key('active', 'boolean')]),
  event('Audio', 'Audio detection', 'tns1:AudioSource/tnsaxis:TriggerLevel', true, [key('channel', 'int', ['1'], true), key('triggered', 'boolean')]),
  event('Recording', 'Recording ongoing', 'tnsaxis:Storage/Recording', true, [key('recording', 'boolean')]),
  event('Storage', 'Storage disruption', 'tnsaxis:Storage/Disruption', true, [key('disk_id', 'string', ['SD_DISK', 'NetworkShare'], true), key('disruption', 'boolean')]),
  event('Storage', 'Storage alert', 'tnsaxis:Storage/Alert', true, [key('disk_id', 'string', ['SD_DISK', 'NetworkShare'], true), key('alert', 'boolean'), key('temperature', 'int')]),
  event('Time', 'Schedule: Office hours', 'tns1:UserAlarm/tnsaxis:Recurring/Interval', true, [key('id', 'string', ['com.axis.schedules.office_hours', 'com.axis.schedules.weekends'], true), key('active', 'boolean')]),
  event('Time', 'Pulse every minute', 'tns1:UserAlarm/tnsaxis:Recurring/Pulse', false, [key('id', 'string', ['com.axis.pulses.minute'], true)]),
  event('PTZ', 'Preset reached', 'tns1:PTZController/tnsaxis:PTZPresets/Channel_1', true, [key('PresetToken', 'int', ['1', '2', '3'], true), key('on_preset', 'boolean')]),
  event('PTZ', 'Camera moving', 'tns1:PTZController/tnsaxis:Move/Channel_1', true, [key('PTZConfigurationToken', 'int', ['1'], true), key('is_moving', 'boolean')]),
  event('Apps', 'Interactive Stream: Button pressed', 'tnsaxis:CameraApplicationPlatform/InterStream/Pressed', false, [key('button', 'string', ['door', 'light'], true), key('count', 'int')]),
];

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/**
 * Answers for the paths the gallery uses. Returns undefined for any other path.
 *   fake/events          the list, after a short moment
 *   fake/events-slow     the list, after three seconds
 *   fake/events-empty    a camera without events
 *   fake/events-error    the camera does not answer
 *   fake/events-denied   the user is not allowed
 *   fake/events-flaky    fails the first time, then works
 *   fake/events/watch    (watch) the event of the query's topic happens every second and a half
 */
let flaky = 0;
export async function fakeEvents(method, path) {
  const name = path.split('?')[0];
  if (method === 'WATCH') {
    if (!name.endsWith('/watch')) return undefined;
    if (name.startsWith('fake/events-error')) return new Error('The camera did not answer');
    const query = new URLSearchParams(path.split('?')[1] || '');
    const e = events.find((x) => x.topic === query.get('topic'));
    if (!e) return new Error('The camera does not list this event');
    // The event happens every second and a half; a state turns on and off, a number counts.
    return {
      every: 1500,
      make: (i) => ({
        time: Date.now(),
        values: Object.fromEntries(e.keys.map((k) => [k.name, query.get(k.name) !== null ? (k.type === 'boolean' ? query.get(k.name) === 'true' : k.type === 'int' ? Number(query.get(k.name)) : query.get(k.name)) : k.source ? (k.type === 'int' ? Number(k.values[0] ?? 1) : k.values[0] ?? 'one') : k.type === 'boolean' ? i % 2 === 0 : k.type === 'int' ? 20 + i : 'value'])),
      }),
    };
  }
  if (name === 'fake/events') { await wait(250); return { events }; }
  if (name === 'fake/events-slow') { await wait(3000); return { events }; }
  if (name === 'fake/events-empty') { await wait(250); return { events: [] }; }
  if (name === 'fake/events-error') { await wait(400); return new Error('The camera did not answer'); }
  if (name === 'fake/events-denied') { await wait(250); return Object.assign(new Error('Your user is not allowed to see this'), { status: 403 }); }
  if (name === 'fake/events-flaky') { await wait(300); return flaky++ ? { events } : new Error('The camera did not answer'); }
  return undefined;
}
