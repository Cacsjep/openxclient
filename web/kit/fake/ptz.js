// Fake answers for <ak-ptz>, for the gallery and for building a page without a camera.
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const ALL = 'continuouspantiltmove=[speed],[speed]\n    speed = -100 .. 100\nrzoom=[offset]\nzoom=[position]\nmove=home | up | down | left | right\ngotoserverpresetname=[name]\ncenter=[x],[y]\n';
const offers = {
  'fake/ptz': ALL,
  'fake/ptz-zoom': 'rzoom=[offset]\nzoom=[position]\n',
  'fake/ptz-plain': 'continuouspantiltmove=[speed],[speed]\nrzoom=[offset]\nzoom=[position]\nmove=home\n',
};
const presets = 'Preset Positions for camera 1\npresetposno1=Home\npresetposno2=Gate\npresetposno3=Car park\npresetposno4=Loading bay\n';

/** What was asked of each fake address, newest last, for the checks. */
export const fakePtzAsked = [];

/**
 * Answers for the paths the gallery uses. Returns undefined for any other path.
 *   fake/ptz         everything: move, zoom, home, four presets
 *   fake/ptz-zoom    zoom only, as a camera with a zoom lens and no motor to turn it
 *   fake/ptz-plain   move, zoom and home, no presets
 *   fake/ptz-none    the camera says "PTZ disabled": no PTZ on this channel
 *   fake/ptz-error   the camera does not answer
 *   fake/ptz-refuse  offers everything and refuses every command
 */
export async function fakePtz(method, path) {
  const [address, query = ''] = path.split('?');
  if (!/^fake\/ptz(-[a-z]+)?$/.test(address)) return undefined;
  const q = new URLSearchParams(query);
  fakePtzAsked.push(`${address}?${query}`);
  if (fakePtzAsked.length > 200) fakePtzAsked.shift();
  await wait(120);
  if (address === 'fake/ptz-error') return new Error('The camera did not answer');
  if (address === 'fake/ptz-none') return 'Error:\nPTZ disabled\n';
  const offer = offers[address] ?? ALL;
  if (q.has('info')) return offer;
  if (q.get('query') === 'presetposcam') return address === 'fake/ptz' || address === 'fake/ptz-refuse' ? presets : 'Preset Positions for camera 1\n';
  if (address === 'fake/ptz-refuse') return 'Error:\nThe camera is controlled by somebody else\n';
  return '';
}
