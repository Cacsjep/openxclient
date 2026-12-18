// Recordings retrieved from cameras' own storage, from the Archive (AGENTS.md 4.5, 6.8): offered where the user has "Retrieve
// remote recordings" on the camera; the recording server fetches them, a task per camera. The dialog is built like that of an export.
import { h, toast } from './util.js';
import { get, post } from './api.js';
import { formDialog, momentField } from './ui.js';

const DAY = 86400000;

/** Whether the user may retrieve recordings of this camera from its own storage now; null when that could not be read. */
export async function mayRetrieve(id) {
  try { return (await get(`cameras/${encodeURIComponent(id)}/retrieve`)).may === true; } catch { return null; }
}

/** The dialog of a retrieval: `camera` {id, name} of the timeline, `others` the further cameras shown that may be ticked,
 * `from` and `to` the span shown first. Resolves to 'saved' or ''. */
export async function retrieveDialog({ camera, others = [], from, to }) {
  const pool = [camera, ...others.filter((c) => c && c.id !== camera.id)].filter((c, i, all) => all.findIndex((x) => x.id === c.id) === i).slice(0, 16);
  // One camera a line, the camera of the timeline first and ticked; a name too long for the line is cut, whole in the tip.
  const picks = pool.length > 1 ? pool.map((c) => h('ak-check', { checked: c.id === camera.id || null, dataset: { id: c.id }, 'data-tip': c.name }, h('span', { class: 'nm' }, c.name))) : [];
  const begin = momentField({ label: 'From', value: Math.floor(from / 1000) * 1000 });
  const end = momentField({ label: 'To', value: Math.ceil(to / 1000) * 1000 });
  const body = h('div', { class: 'bm-form' },
    picks.length ? null : h('div', { class: 'sec' }, camera.name),
    h('div', { class: 'bm-span' }, h('div', {}, h('span', { class: 'cap' }, 'From'), begin), h('div', {}, h('span', { class: 'cap' }, 'To'), end)),
    picks.length ? h('div', { class: 'vw-exp-cams' }, h('span', { class: 'cap' }, 'Cameras'), h('div', { class: 'vw-exp-picks' }, picks)) : null);
  const values = () => {
    const [a, z] = [begin.value, end.value];
    if (!Number.isFinite(a) || !Number.isFinite(z)) throw new Error('Set both times.');
    if (z <= a) throw new Error('The end must be after the begin.');
    if (a > Date.now()) throw new Error('The span must begin in the past.');
    if (z - a > DAY) throw new Error('Recordings of at most 24 hours are retrieved at once.');
    const ids = picks.length ? picks.filter((p) => p.checked).map((p) => p.dataset.id) : [camera.id];
    if (!ids.length) throw new Error('Choose at least one camera.');
    return { ids, from: a, to: z };
  };
  const names = (ids) => ids.map((id) => pool.find((c) => c.id === id)?.name || id);
  let toldOf = '';
  const outcome = await formDialog({
    title: 'Retrieve from camera',
    body,
    enter: false,
    primary: { label: 'Retrieve', run: async () => {
      const { ids, from: a, to: z } = values();
      const said = await post(`cameras/${encodeURIComponent(ids[0])}/retrieve`, { from: a, to: z, ...(ids.length > 1 ? { also: ids.slice(1) } : {}) });
      const failed = (said?.cameras || []).filter((c) => !c.ok);
      // Several: what was started stays started; the dialog says which ones Milestone or the service refused.
      if (failed.length === ids.length) throw new Error(failed.map((c) => `${names([c.id])[0]}: ${c.said}`).join(' '));
      // Short: how many began; a camera refused is named with why (Activity is for administrators only).
      const started = ids.length - failed.length;
      toldOf = `Retrieving from ${started === 1 && ids.length === 1 ? names(ids)[0] : `${started} camera${started === 1 ? '' : 's'}`}.${failed.length ? ` Not from ${failed.map((c) => `${names([c.id])[0]} (${String(c.said).replace(/\.$/, '')})`).join(', ')}.` : ''}`;
    } },
  });
  if (outcome === 'saved') toast(toldOf, { kind: toldOf.includes(' Not from ') ? 'warn' : 'ok' });
  return outcome === 'saved' ? outcome : '';
}
