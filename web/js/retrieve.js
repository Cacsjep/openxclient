// Recordings retrieved from a camera's own storage, from the Archive (AGENTS.md 4.5, 6.8): offered where the service says the
// camera keeps recordings there and the user has "Retrieve remote recordings" on it; the recording server fetches them in a task.
import { h, toast } from './util.js';
import { get, post } from './api.js';
import { formDialog, momentField } from './ui.js';

const DAY = 86400000;

/** Whether the user may retrieve recordings of this camera from its own storage now; null when that could not be read. */
export async function mayRetrieve(id) {
  try { return (await get(`cameras/${encodeURIComponent(id)}/retrieve`)).may === true; } catch { return null; }
}

/** The dialog of one retrieval: `camera` {id, name}, `from` and `to` the span shown first. Resolves to 'saved' or ''. */
export async function retrieveDialog({ camera, from, to }) {
  const begin = momentField({ label: 'From', value: Math.floor(from / 1000) * 1000 });
  const end = momentField({ label: 'To', value: Math.ceil(to / 1000) * 1000 });
  const body = h('div', { class: 'bm-form' },
    h('div', { class: 'sec' }, camera.name),
    h('div', { class: 'bm-span' }, h('div', {}, h('span', { class: 'cap' }, 'From'), begin), h('div', {}, h('span', { class: 'cap' }, 'To'), end)),
    h('p', { class: 'ak-ask' }, 'The recording server fetches the recordings of this span from the camera’s own storage. It may take a while; the timeline shows them when they are there.'));
  const values = () => {
    const [a, z] = [begin.value, end.value];
    if (!Number.isFinite(a) || !Number.isFinite(z)) throw new Error('Set both times.');
    if (z <= a) throw new Error('The end must be after the begin.');
    if (a > Date.now()) throw new Error('The span must begin in the past.');
    if (z - a > DAY) throw new Error('Recordings of at most 24 hours are retrieved at once.');
    return { from: a, to: z };
  };
  const outcome = await formDialog({
    title: 'Retrieve from camera',
    body,
    enter: false,
    primary: { label: 'Retrieve', run: async () => { await post(`cameras/${encodeURIComponent(camera.id)}/retrieve`, values()); } },
  });
  if (outcome === 'saved') toast(`Retrieving the recordings of ${camera.name} from the camera.`, { kind: 'ok' });
  return outcome === 'saved' ? outcome : '';
}
