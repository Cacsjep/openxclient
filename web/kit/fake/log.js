// Fake answers for <ak-log>, for the gallery and for building a page without a camera.
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const pad = (n, w = 2) => String(n).padStart(w, '0');
const stamp = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}+01:00`;
const line = (d, level, text) => `${stamp(d)} axis-b8a44f000000 [ ${level.padEnd(7)} ] demoapp[4711]: ${text}`;

let reads = 0;

/**
 * Answers for the paths the gallery uses. Returns undefined for any other path.
 *   fake/log          lines of two days with a warning and an error; each reading adds a line
 *   fake/log-empty    an app that wrote nothing
 *   fake/log-denied   the user is not an administrator
 *   fake/log-error    the camera does not answer
 */
export async function fakeLog(method, path) {
  const name = path.split('?')[0];
  if (!name.startsWith('fake/log')) return undefined;
  await wait(200);
  if (name === 'fake/log-error') return new Error('The camera did not answer');
  if (name === 'fake/log-denied') return Object.assign(new Error('Your user is not allowed to see this'), { status: 403 });
  if (name === 'fake/log-empty') return "----- Contents of SYSTEM_LOG for 'demoapp' -----\n\n";
  const now = new Date();
  const ago = (minutes) => new Date(now - minutes * 60000);
  const lines = [
    line(ago(26 * 60), 'INFO', 'demoapp 1.3.9 listens on 127.0.0.1:2740'),
    line(ago(25 * 60), 'INFO', 'demoapp stops'),
    line(ago(42), 'INFO', 'demoapp 1.4.0 listens on 127.0.0.1:2740'),
    line(ago(41), 'INFO', 'settings read: 6 values'),
    line(ago(30), 'WARNING', 'The SD card is almost full: 212 MB left'),
    line(ago(12), 'INFO', 'stream opened: 1920x1080 h264'),
    line(ago(9), 'ERR', 'The overlay could not be drawn: libaxoverlay.so.1 could not be opened'),
    '  caused by: No such file or directory',
    line(ago(3), 'INFO', 'stream closed after 540 s'),
  ];
  for (let i = 0; i < reads; i++) lines.push(line(now, 'INFO', `heartbeat ${i + 1}`));
  reads += 1;
  return `----- Contents of SYSTEM_LOG for 'demoapp' -----\n\n\n${lines.join('\n')}\n`;
}
