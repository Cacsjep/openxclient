// Fake answers for <ak-status>, for the gallery and for building a page without a camera.
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/**
 * Answers for the paths the gallery uses. Returns undefined for any other path.
 *   fake/info          an app that has everything it needs
 *   fake/info-missing  an app that misses two things
 *   fake/info-error    the app does not answer
 *   fake/info-slow     the answer takes three seconds
 *   fake/device        the camera's model, AXIS OS version and serial number
 */
export async function fakeInfo(method, path) {
  const name = path.split('?')[0];
  if (name === 'fake/device') return { apiVersion: '1.0', data: { propertyList: { ProdFullName: 'AXIS Q1656 Box Camera', Version: '12.6.85', SerialNumber: 'B8A44F000000' } } };
  if (name === 'fake/info') { await wait(200); return { name: 'demoapp', version: '1.4.0', missing: [] }; }
  if (name === 'fake/info-slow') { await wait(3000); return { name: 'demoapp', version: '1.4.0', missing: [] }; }
  if (name === 'fake/info-missing') { await wait(200); return { name: 'demoapp', version: '1.4.0', missing: [{ what: 'Drawing into the video', why: 'libaxoverlay.so.1 could not be opened' }, { what: 'Sound', why: 'This device has no microphone' }] }; }
  if (name === 'fake/info-error') { await wait(300); return new Error('The camera did not answer'); }
  return undefined;
}
