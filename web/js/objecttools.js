// Object Tools under System > OpenXClient, for administrators (api\objecttools.rs): the model that looks for objects and
// whether Object search is offered. The service keeps the file and never reads it as a model: this browser does, once after
// the upload, with the worker of Object search, and stores what kind of model it is.
import { h, fill, icon, toast, when, bytes } from './util.js';
import { get, put, del } from './api.js';
import { readStore } from './state.js';
import { confirmDialog, run, oneUpload, uploadDialog } from './ui.js';
import { card, columns } from './sheet.js';
import { COCO } from './detect.js';
import { objectsWorker, forgetObjectTools } from './objectsearch.js';

const ROUTE = 'settings/objecttools';
const MOST = 128 * 1024 * 1024; // as the service takes
const READING = 180000; // ms for the worker to read a model
const KIND = { yolox: 'YOLOX', detr: 'DETR' };

const store = readStore(() => get(ROUTE));

/** After a change: the Archive asks again, and so does the page. */
async function changed() {
  forgetObjectTools();
  await store.load();
}

/** What the worker finds a model file to be: { ok, kind, size, kinds, engine } or { ok: false, text }. */
function probe(file, signal) {
  return new Promise((resolve, reject) => {
    const worker = objectsWorker();
    const done = (settle, value) => {
      clearTimeout(timer);
      signal.removeEventListener('abort', cancelled);
      worker.terminate();
      settle(value);
    };
    const cancelled = () => done(reject, new DOMException('Cancelled', 'AbortError'));
    const timer = setTimeout(() => done(reject, new Error('This browser did not finish reading the model.')), READING);
    worker.onmessage = (e) => { if (e.data?.type === 'probed') done(resolve, e.data); };
    worker.onerror = (e) => { e.preventDefault(); done(reject, new Error('This browser cannot read models.')); };
    signal.addEventListener('abort', cancelled, { once: true });
    worker.postMessage({ type: 'probe', file });
  });
}

/** Sends the file, has it read, and stores what it is; one the worker cannot read is removed again. */
async function uploadModel(file, end) {
  let refused = '';
  try {
    await uploadDialog({
      title: 'Uploading the model', path: `${ROUTE}/model?name=${encodeURIComponent(file.name)}`, file, end, checking: 'Checking the file…',
      // The service keeps using the model it has until it is told what this one is, with the tag of this file.
      then: async (answer, say) => {
        say('Reading the model…');
        const got = await probe(file, end.signal);
        if (!got.ok) { refused = got.text || 'This file is no model that can be used.'; await del(`${ROUTE}/model?uploaded=${encodeURIComponent(answer.uploaded)}`); return; }
        await put(ROUTE, { kind: got.kind, size: got.size, kinds: got.kinds, etag: answer.uploaded });
      },
    });
    if (refused) toast(refused, { kind: 'bad' }); else toast('Model uploaded', { kind: 'ok' });
  } catch (e) {
    if (!end.signal.aborted) toast(e.message, { kind: 'bad' });
  }
}

export function objectToolsPage(main, { chrome }) {
  chrome({ title: 'Object Tools', icon: 'shapes' });
  const box = h('div', { class: 'mp-tile' });
  const uploads = oneUpload(() => box.isConnected);

  const upload = async (file) => {
    if (file.size > MOST) return toast(`This file has ${bytes(file.size)}; a model may have 128 MB at most.`, { kind: 'bad' });
    await uploads.send((end) => uploadModel(file, end));
    return changed();
  };
  const choose = () => uploads.choose('.onnx', upload);
  const remove = async () => {
    const done = await confirmDialog('The file is deleted from the computer of the service, and Object search and Object watch are switched off.', { title: 'Remove the model?', ok: 'Remove', danger: true, run: () => del(`${ROUTE}/model`) });
    if (!done) return;
    toast('Model removed', { kind: 'ok' });
    await changed();
  };

  const model = (data) => {
    const f = data.file;
    const read = !!f && !!data.kind;
    const what = read ? `${KIND[data.kind] || data.kind}, ${data.size} pixels, ${data.kinds} kinds` : 'Not read yet: upload it again';
    return card('Model', [
      h('div', { class: 'row' },
        h('span', { class: 'grow' },
          h('span', { class: 'title' }, f ? f.name : 'No model yet'),
          f ? h('span', { class: 'sub' }, [what, bytes(f.size), when(f.modified)].filter(Boolean).join(' · ')) : null),
        h('button', { class: 'pill small', type: 'button', onclick: choose }, f ? 'Replace…' : 'Upload…'),
        f ? h('button', { class: 'pill small danger', type: 'button', 'aria-label': 'Remove the model', 'data-tip': 'Remove the model', onclick: remove }, icon('trash')) : null),
      read && data.kinds !== COCO.length ? h('div', { class: 'row' }, h('span', { class: 'grow sec' }, `Its kinds are shown as “Kind 1” to “Kind ${data.kinds}”.`)) : null,
    ], { icon: 'image' });
  };
  const use = (data) => {
    const sw = h('ak-switch', { checked: data.on || null, disabled: !data.on && !(data.file && data.kind), 'aria-label': 'Object search in the Archive and Object watch on live cameras' });
    // Read again either way: the switch stands as the service has it.
    sw.addEventListener('change', async () => { await run(() => put(ROUTE, { on: !!sw.checked })); await changed(); });
    return card('Use', h('div', { class: 'row' }, h('span', { class: 'grow' }, 'Object search in the Archive and Object watch on live cameras'), sw), { icon: 'tune' });
  };

  const paint = () => {
    const data = store.value;
    const error = store.error;
    if (!data) return fill(box, error ? h('ak-empty', { heading: error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' }));
    return fill(box, columns([model(data)], [use(data)]));
  };
  const off = store.when(paint);
  fill(main, box);
  paint();
  store.load();
  // An upload counts as unsaved: Back, and closing the tab, ask before they end it.
  return { update: () => true, dirty: uploads.busy, stop: () => { off(); uploads.stop(); } };
}
