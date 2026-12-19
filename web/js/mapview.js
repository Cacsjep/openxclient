// A map in a tab of the Viewing mode (view.js, kind `map`, link `map/<id>`): read by its id as the user may see it (the service
// leaves out the cameras they may not read and says of each link whether it opens), drawn by floorplan.js, with the colours of the
// cameras following their states, a still over a camera that is rested on, the live picture of one that is pressed, and the trail
// of the maps a link led through, with a way back, and the areas (a press on one lists the cameras in it and opens them as a live grid). Gone or not shared, it says so. A floor plan and a geographic map are the same stage
// (floorplan.js) over another ground.
import { h, icon, toast } from './util.js';
import { get } from './api.js';
import { floorPlan } from './floorplan.js';
import { mi } from './mapicons.js';
import { cameraName, cameraState, cameraRow, loadCameraNames, watchStates } from './mapdata.js';
import { liveView, openLive } from './live.js';
import { watchIo } from './mapthings.js';

/** The most maps one trail keeps: the first (where a Home link leads) and the last ones. */
const TRAIL_AT_MOST = 8;
export const trailOf = (maps) => (maps.length > TRAIL_AT_MOST ? [maps[0], ...maps.slice(1 - TRAIL_AT_MOST)] : maps);
/** The most cameras a live grid takes (the Viewing mode's own limit): an area with more is refused, not cut. */
export const GRID_AT_MOST = 16;

/** The address of the picture of a plan this user sees; the token of the map makes the browser ask again after a change. */
export const pictureOf = (m) => (m.picture ? `api/viewing/maps/${encodeURIComponent(m.id)}/picture?v=${encodeURIComponent(m.picture)}` : '');

/** Whether a start { x, y } lies on a map of the kind: a share of the picture of a plan, a longitude and a latitude of a map. */
const onMap = (p, kind) => (kind === 'geo' ? Math.abs(p.x) <= 180 && Math.abs(p.y) <= 90 : p.x >= 0 && p.x <= 1 && p.y >= 0 && p.y <= 1);

/**
 * The map `id` for a tab: `pos` { x, y, zoom } where a link begins it, `trail` [{ id, name }] the maps passed to reach it,
 * `open(id, start, trail)` to show another map in the same tab, `named(name)` when its name is known,
 * `openCameras(ids)` to show some cameras as a live grid in a tab of their own (the button of an area).
 */
export function mapShown(id, { pos = null, trail = [], open = () => {}, named = () => {}, openCameras = () => {} } = {}) {
  const el = h('div', { class: 'mp-host' });
  let over = false;
  let plan = null;
  let stopStates = null;
  let stopIo = null;
  let live = null; // { camera, view, panel }
  // A map that is gone keeps the way back: the page of the map before it.
  const say = (text) => el.replaceChildren(h('div', { class: 'vw-empty' }, icon('map'), text,
    trail.length ? h('button', { type: 'button', class: 'pill', onclick: () => open(trail[trail.length - 1].id, null, trail.slice(0, -1)) }, `Back to ${trail[trail.length - 1].name}`) : null));

  const closeLive = () => { if (live) { live.view.destroy(); live.panel.remove(); live = null; } };
  function showLive(c) {
    closeLive();
    const name = cameraName(c.camera);
    const view = liveView({ cameraId: c.camera, name, size: 'tile', state: cameraRow(c.camera), open: false });
    const big = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Enlarge', title: 'Enlarge', onclick: () => { view.hold(true); openLive({ ...cameraRow(c.camera), id: c.camera, name }, { onClose: () => view.hold(false) }); } }, mi('expand'));
    const x = h('button', { type: 'button', class: 'mp-x', 'aria-label': 'Close the live picture', title: 'Close', onclick: closeLive }, mi('close'));
    const panel = h('div', { class: 'mp-panel mp-live', role: 'dialog', 'aria-label': `Live picture of ${name}` }, h('div', { class: 'mp-lh' }, mi('live'), h('b', {}, name), big, x), h('div', { class: 'mp-lp' }, view.el));
    plan.rcol.append(panel);
    live = { camera: c.camera, view, panel };
    view.start();
    x.focus({ preventScroll: true });
  }

  /** The maps passed on the way here with a way back; a press on one goes there. */
  function trailPanel(map) {
    if (!trail.length) return null;
    const goBack = (to) => open(trail[to].id, null, trail.slice(0, to));
    const back = h('button', { type: 'button', class: 'mp-tb', 'data-tip': 'Back', 'aria-label': `Back to ${trail[trail.length - 1].name}`, onclick: () => goBack(trail.length - 1) }, mi('back'));
    const crumbs = h('div', { class: 'mp-crumbs' });
    trail.forEach((t, i) => crumbs.append(...(i ? [h('span', { class: 'mp-sep', 'aria-hidden': 'true' }, '›')] : []), h('button', { type: 'button', class: 'mp-crumb', onclick: () => goBack(i) }, t.name)));
    crumbs.append(h('span', { class: 'mp-sep', 'aria-hidden': 'true' }, '›'), h('button', { type: 'button', class: 'mp-crumb', 'aria-current': 'page' }, map.name));
    return h('div', { class: 'mp-panel mp-trail', role: 'navigation', 'aria-label': 'Maps visited' }, back, crumbs);
  }

  const follow = (map) => (l) => {
    if (l.to) {
      const to = l.to === 'home' ? 0 : trail.length - 1;
      return trail.length ? open(trail[to].id, null, trail.slice(0, to)) : toast(l.to === 'home' ? 'This is the first map.' : 'There is no map to go back to.', { kind: 'warn' });
    }
    if (l.gone) return toast('This map is gone.', { kind: 'warn' });
    if (l.open === false || !l.target) return toast('No access. Ask an administrator to share the linked map with you.', { kind: 'warn' });
    if (l.target === map.id) return l.start ? plan.look(l.start) : undefined;
    return open(l.target, l.start || null, trailOf([...trail, { id: map.id, name: map.name }]));
  };

  // The other maps this user sees, for the search box; the box goes without them when they cannot be read.
  const others = get('viewing/maps').then((r) => r.items || [], () => null);
  Promise.all([get(`viewing/maps/${encodeURIComponent(id)}`), loadCameraNames(), others]).then(([map, , seen]) => {
    if (over) return;
    named(map.name);
    plan = floorPlan({
      map, pictureUrl: pictureOf, search: { maps: () => seen, open: (to) => open(to, null, trailOf([...trail, { id: map.id, name: map.name }])) }, cameraName: (cid) => cameraName(cid), state: (cid) => cameraState(cid),
      pressCamera: (c) => showLive(c), follow: follow(map),
      openGrid: (ids) => (ids.length > GRID_AT_MOST ? toast(`A grid shows at most ${GRID_AT_MOST} cameras.`, { kind: 'bad' }) : openCameras(ids)),
      // A card over a camera shows one picture of it, the way a small live view does: one at a time, nothing for a camera that is down.
      still: (c) => {
        if (cameraState(c.camera) === 'down' || live?.camera === c.camera) return null;
        const view = liveView({ cameraId: c.camera, name: cameraName(c.camera), size: 'tile', state: cameraRow(c.camera), open: false });
        view.start();
        return { el: view.el, destroy: () => view.destroy() };
      },
    });
    plan.el.addEventListener('keydown', (e) => { if (e.key === 'Escape' && live) { e.stopPropagation(); closeLive(); } });
    const trailEl = trailPanel(map);
    if (trailEl) plan.el.append(trailEl);
    el.replaceChildren(plan.el);
    if (pos && onMap(pos, map.kind)) plan.look(pos);
    stopIo = watchIo([...new Set((map.items.things || []).filter((t) => t.type === 'inputEvents' || t.type === 'outputs').map((t) => t.item))], (states) => plan.showIo(states));
    stopStates = watchStates(() => {
      if (over) return;
      plan.refreshStates();
      live?.view.setState({ ...cameraRow(live.camera), name: cameraName(live.camera) });
    });
  }, (e) => {
    if (!over) say(e.status === 404 ? 'This map is gone.' : e.status === 403 ? 'This map is not shared with you.' : e.message);
  });
  say('Reading');

  return { el, destroy() { over = true; closeLive(); stopStates?.(); stopIo?.(); plan?.stop(); } };
}
