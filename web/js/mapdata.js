// What a map page needs to know about cameras, for the editor (maps.js) and the Viewing mode (mapview.js): their names (what the user's
// own login may read, `viewing/cameras`) and how they are (the same two small reads the Viewing mode makes, every 15 s while a page
// looks). Both are forgotten at sign-out.
import { get } from './api.js';
import { onReset } from './state.js';

let names = new Map(); // camera id (small letters) -> name
let learned = new Map(); // the same of cameras dropped from the tree, which the list of the service may not have
let read = null; // the reading of the names that is under way
let states = new Map(); // camera id -> { state, reason } of the cameras that are not online
let known = false; // the states were read at least once and are complete
let generation = 0;
onReset(() => { generation++; names = new Map(); learned = new Map(); read = null; states = new Map(); known = false; });

const lower = (id) => String(id || '').toLowerCase();
/** The name of a camera: what the user may read, else what a drop from the tree told, else a sentence. */
export const cameraName = (id) => names.get(lower(id)) || 'A camera that is gone, off or not yours to see';
export const learnCamera = (id, name) => { if (!id || !name) return; learned.set(lower(id), String(name)); if (!names.has(lower(id))) names.set(lower(id), String(name)); };
/** Every camera the user may read, as { id, name }, by name (for choosing one to put on a map). */
export const cameraList = () => [...names].map(([id, name]) => ({ id, name })).sort((a, b) => a.name.localeCompare(b.name));

/** Reads the names as they are now; answers when they are in. The ones read before stay until then, and after a failure. */
export function loadCameraNames() {
  if (!read) {
    const mine = generation;
    read = get('viewing/cameras').then((r) => {
      if (mine === generation) names = new Map([...learned, ...(r.cameras || []).map((c) => [lower(c.id), c.name || ''])]);
    }, () => { /* what was known stays */ }).finally(() => { if (mine === generation) read = null; });
  }
  return read;
}

/** 'ok', 'warn' (starting, not licensed, disabled), 'down' (offline) or 'unknown' before the states are read. */
export function cameraState(id) {
  if (!known) return 'unknown';
  const s = states.get(lower(id))?.state;
  return !s || s === 'online' ? 'ok' : s === 'offline' ? 'down' : 'warn';
}
/** The row Milestone gave for a camera that is not online (for a live view that shows why), or an online one. */
export const cameraRow = (id) => ({ state: states.get(lower(id))?.state || 'online', reason: states.get(lower(id))?.reason || '' });

/** Follows the states while a page is shown; `changed()` is told after each reading. Answers the function that ends it. */
export function watchStates(changed) {
  let over = false;
  let timer = 0;
  let busy = false;
  const run = async () => {
    clearTimeout(timer);
    if (over) return;
    if (!document.hidden && !busy) {
      busy = true;
      const mine = generation;
      try {
        const page = (n) => get(`status/devices?state=problem&sort=name&take=200&page=${n}`);
        const [sys, first] = await Promise.all([get('status/system'), page(0)]);
        if (over || mine !== generation) return;
        if (sys.ready && sys.sources?.inventory?.ok) {
          const rows = [...first.rows];
          for (let n = 1; rows.length < first.total && n < 10; n++) rows.push(...(await page(n)).rows);
          if (over || mine !== generation) return;
          states = new Map(rows.map((r) => [lower(r.id), { state: r.state, reason: r.reason || '' }]));
          known = rows.length >= first.total; // else the rest is not known, rather than said to be online
          changed();
        }
      } catch { /* what was known stays; asked again in a while */ } finally { busy = false; }
    }
    if (!over) timer = setTimeout(run, known ? 15000 : 4000);
  };
  const visible = () => { if (!document.hidden) run(); };
  document.addEventListener('visibilitychange', visible);
  run();
  return () => { over = true; clearTimeout(timer); document.removeEventListener('visibilitychange', visible); };
}
