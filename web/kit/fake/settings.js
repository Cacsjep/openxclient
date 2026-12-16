// Fake answers for <ak-params>, for the gallery and for building a page without a camera.
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const fields = [
  { key: 'name', label: 'Name', hint: 'Shown in the picture', kind: 'text', max: 40, default: 'Front door' },
  { key: 'mode', label: 'Mode', kind: 'choice', options: [{ value: 'always', label: 'Always' }, { value: 'day', label: 'By day' }, { value: 'night', label: 'By night' }], default: 'always' },
  { key: 'fps', label: 'Frames per second', group: 'Video', kind: 'number', min: 1, max: 30, step: 1, unit: 'fps', default: 25 },
  { key: 'gain', label: 'Gain', hint: 'In steps of a quarter', group: 'Video', kind: 'number', min: 0, max: 2, step: 0.25, default: 1 },
  { key: 'sound', label: 'Record sound', group: 'Video', kind: 'flag', default: false },
  { key: 'note', label: 'Note', hint: 'For whoever looks after this camera', group: 'More', kind: 'text', max: 400, lines: 3, default: '' },
];
// Camera parameters as a form: the app's own, a secret, and two of the device that are only shown.
const camera = [
  { key: 'Greeting', label: 'Greeting', hint: 'A parameter of the app', kind: 'text', max: 40, default: 'hello' },
  { key: 'Level', label: 'Level', kind: 'choice', options: [{ value: '1', label: 'Low' }, { value: '10', label: 'Medium' }, { value: '30', label: 'High' }], default: '10' },
  { key: 'Loud', label: 'Loud', kind: 'flag', default: false },
  { key: 'Token', label: 'Token', hint: 'Never sent back to a page', kind: 'secret', max: 64, default: '' },
  { key: 'root.Brand.ProdShortName', label: 'Model', group: 'Of the device', kind: 'text', max: 200, readonly: true, default: 'AXIS Q1656' },
  { key: 'root.Properties.Firmware.Version', label: 'AXIS OS', group: 'Of the device', kind: 'text', max: 200, readonly: true, default: '12.6.85' },
  { key: 'root.Network.UPnP.Enabled', label: 'UPnP', group: 'Of the device', kind: 'flag', readonly: true, default: true },
];
const start = () => Object.fromEntries(fields.map((f) => [f.key, f.default]));
const kept = new Map(); // the values per fake address, so that each example has its own

/**
 * Answers for the paths the gallery uses. Returns undefined for any other path.
 *   fake/settings          settings of every kind in three groups; changes are kept while the page is open
 *   fake/settings-refuse   every change is refused: the file cannot be written
 *   fake/settings-denied   reading works, changing is not allowed
 *   fake/settings-error    the app does not answer
 *   fake/settings-slow     reading takes three seconds
 *   fake/settings-none     an app without settings
 *   fake/admin/settings-low, fake/view/settings-low   a user who may only read: the first is refused, the second answers
 *   fake/settings-camera   camera parameters: the app's own, a secret, and three of the device that are only shown
 */
export async function fakeSettings(method, path, data) {
  const [, level, rest] = /^fake\/(admin|op|view)\/(.*)$/.exec(path.split('?')[0]) || [];
  const name = level ? `fake/${rest}` : path.split('?')[0];
  if (!name.startsWith('fake/settings')) return undefined;
  if (level && level !== 'view') return Object.assign(new Error('Your user is not allowed to do this'), { status: 403 });
  if (name === 'fake/settings-error') { await wait(300); return new Error('The camera did not answer'); }
  if (name === 'fake/settings-none') return { fields: [], values: {} };
  if (name === 'fake/settings-camera') {
    if (!kept.has(name)) kept.set(name, Object.fromEntries(camera.map((f) => [f.key, f.default])));
    const values = kept.get(name);
    // A secret is never sent: the field says whether one is kept.
    const answer = () => ({ fields: camera.map((f) => (f.kind === 'secret' ? { ...f, set: !!values[f.key] } : f)), values: { ...values, Token: '' } });
    if (method === 'GET') { await wait(150); return answer(); }
    await wait(300);
    for (const [key, value] of Object.entries(data || {})) {
      const f = camera.find((x) => x.key === key);
      if (!f) return Object.assign(new Error(`There is no setting "${key}"`), { status: 422 });
      if (f.readonly) return Object.assign(new Error(`${f.label} cannot be changed`), { status: 422 });
      values[key] = value;
    }
    return answer();
  }
  if (!kept.has(name)) kept.set(name, start());
  const values = kept.get(name);
  if (method === 'GET') { await wait(name === 'fake/settings-slow' ? 3000 : 150); return { fields, values: { ...values } }; }
  await wait(350);
  if (name === 'fake/settings-refuse') return Object.assign(new Error('The settings could not be kept. settings.json could not be written: No space left on device'), { status: 500 });
  if (name === 'fake/settings-denied') return Object.assign(new Error('Your user is not allowed to do this'), { status: 403 });
  for (const [key, value] of Object.entries(data || {})) {
    const f = fields.find((x) => x.key === key);
    if (!f) return Object.assign(new Error(`There is no setting "${key}"`), { status: 422 });
    // Like the app: a number goes onto its step.
    values[key] = f.kind === 'number' ? Math.min(f.max, f.min + Math.round((value - f.min) / f.step) * f.step) : value;
  }
  return { fields, values: { ...values } };
}
