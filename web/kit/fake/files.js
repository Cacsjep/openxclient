// Fake answers for <ak-files>, for the gallery and for building a page without a camera.
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const MB = 1024 * 1024;
const limits = { file: 64 * MB, total: 256 * MB, count: 200, piece: 2 * MB, endings: [] };
const now = Math.floor(Date.now() / 1000);
const start = () => [
  { name: 'Entrance (night).mp4', size: 48.2 * MB, time: now - 86400 * 3 },
  { name: 'logo.png', size: 18432, time: now - 3600 * 5 },
  { name: 'welcome.mp4', size: 12.7 * MB, time: now - 60 * 12 },
];
const kept = new Map(); // the files per fake address, so that each example has its own
const coming = new Map();

const fail = (status, sentence) => Object.assign(new Error(sentence), { status });

/**
 * Answers for the paths the gallery uses. Returns undefined for any other path.
 *   fake/files          three files; what is sent, renamed or removed is kept while the page is open
 *   fake/files-empty    nothing there yet
 *   fake/files-full     the folder is full: every file is refused by the app
 *   fake/files-pictures only png and jpg, 1 MB at most
 *   fake/files-card     a folder on the SD card: 3 files, 3.4 GB free
 *   fake/files-nocard   a folder on the SD card, and no card in the slot
 *   fake/files-error    the app does not answer
 *   fake/admin/files-low, fake/view/files-low   a user who may only read: the first is refused, the second answers
 *   fake/files-slow     listing takes three seconds
 */
export async function fakeFiles(method, path, data) {
  const [full, query = ''] = path.split('?');
  const [, level, rest] = /^fake\/(admin|op|view)\/(.*)$/.exec(full) || [];
  const address = level ? `fake/${rest}` : full;
  if (level && level !== 'view' && address.startsWith('fake/files')) return fail(403, 'Your user is not allowed to do this');
  const m = /^(fake\/files(?:-[a-z]+)?)(?:\/(.+))?$/.exec(address);
  if (!m) return undefined;
  const [, base, coded] = m;
  if (base === 'fake/files-nocard') { await wait(200); return fail(503, 'No SD card'); }
  if (base === 'fake/files-error') { await wait(300); return new Error('The camera did not answer'); }
  if (!kept.has(base)) kept.set(base, base === 'fake/files-empty' || base === 'fake/files-pictures' ? [] : start());
  const files = kept.get(base);
  const lim = base === 'fake/files-pictures' ? { ...limits, file: MB, endings: ['png', 'jpg'] } : base === 'fake/files-card' ? { ...limits, file: 4096 * MB, total: 65536 * MB, count: 2000 } : limits;
  const listing = () => ({ files: files.map((f) => ({ ...f })).sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase())), used: files.reduce((a, f) => a + f.size, 0), free: base === 'fake/files-card' ? 3481 * MB : null, limits: lim });
  if (!coded) { await wait(base === 'fake/files-slow' ? 3000 : 150); return listing(); }
  const name = decodeURIComponent(coded);
  const q = new URLSearchParams(query);
  const i = files.findIndex((f) => f.name === name);
  await wait(method === 'PUT' ? 250 : 150);
  if (method === 'PUT') {
    if (base === 'fake/files-full') return fail(413, 'The files may take 256 MB together at most');
    const at = Number(q.get('at'));
    const size = Number(q.get('size'));
    const key = base + '/' + name;
    if (at !== (at === 0 ? 0 : coming.get(key) || 0)) return fail(409, 'The piece does not follow the last one');
    const have = at + (data?.size ?? 0);
    coming.set(key, have);
    if (have >= size) {
      coming.delete(key);
      if (i >= 0) files.splice(i, 1);
      files.push({ name, size, time: Math.floor(Date.now() / 1000) });
    }
    return { have };
  }
  if (i < 0) return fail(404, `There is no file "${name}"`);
  if (method === 'DELETE') { files.splice(i, 1); return { ok: true }; }
  if (method === 'POST') {
    const to = q.get('to') || '';
    if (!/^[^./\\:][^/\\:]{0,79}$/u.test(to) || /[. ]$/.test(to)) return fail(400, `"${to}" cannot be a file's name: use letters, digits, spaces and . _ - ( ), 80 characters at most`);
    if (files.some((f) => f.name === to)) return fail(409, `There is a file "${to}" already`);
    files[i].name = to;
    return { ok: true };
  }
  return undefined;
}
