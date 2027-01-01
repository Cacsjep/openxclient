// The way a moving item of a map came (floorplan.js): the fixes of a track, as `viewing/maps/{id}/tracks` answers them and as live
// readings add to them, where the item was at a moment, and the SVG paths of it in pixels. A fix is [time in ms, latitude,
// longitude]; null stands where the position was not known in between, and the line breaks there. No imports: it runs under node.

/** Readings nearer than this to the fix before the last take the place of the last: an hour of tail stays a few thousand fixes. */
const APART = 2000;

/** Adds the spot ({ x: longitude, y: latitude }) read at `t`, or a break where there is none; one that has not moved adds nothing. */
export function record(fixes, spot, t) {
  const last = fixes[fixes.length - 1];
  if (!spot) { if (last) fixes.push(null); return; }
  if (last && last[1] === spot.y && last[2] === spot.x) return;
  const before = fixes[fixes.length - 2];
  if (last && before && t - before[0] < APART) fixes[fixes.length - 1] = [t, spot.y, spot.x];
  else fixes.push([t, spot.y, spot.x]);
}

/** Lets go what is older than `cut`. The one fix before stays where a way goes on from it: that way is newer. Before a break nothing goes on. */
export function trim(fixes, cut) {
  let n = 0;
  while (n < fixes.length - 1 && (!fixes[n] || (fixes[n + 1] ? fixes[n + 1][0] : fixes[n][0]) < cut)) n += 1;
  if (n) fixes.splice(0, n);
}

/** Where the track says the item was at `t`: the last fix up to then, { x, y }, or null where there is none. */
export function spotAt(fixes, t) {
  let at = null;
  for (const f of fixes || []) {
    if (!f) continue;
    if (f[0] > t) break;
    at = f;
  }
  return at ? { x: at[2], y: at[1] } : null;
}

/**
 * The SVG paths of a track: Map(band -> d). `pixel(fix)` is where a fix is drawn (far off: on the far side of a globe),
 * `band(from, to)` the band of the way between two times, null: not drawn. `head` is where the last fix is drawn instead,
 * under its marker.
 */
export function pathsOf(fixes, pixel, band, head = null) {
  const paths = new Map(); // band -> { d, at: where its pen is }
  let was = null; // [time, x, y]
  fixes.forEach((f, n) => {
    const last = n === fixes.length - 1;
    const at = f && (head && last ? head : pixel(f));
    if (!at || at[0] < -1e5) { was = null; return; }
    // Fixes closer than a pixel or two are one; the way goes on from the one before.
    if (was && !last && Math.hypot(at[0] - was[1], at[1] - was[2]) < 1.5) return;
    const of = was && band(was[0], f[0]);
    if (of !== null && was) {
      if (!paths.has(of)) paths.set(of, { d: '', at: '' });
      const p = paths.get(of);
      const from = `${was[1].toFixed(1)} ${was[2].toFixed(1)}`;
      const to = `${at[0].toFixed(1)} ${at[1].toFixed(1)}`;
      p.d += `${p.at === from ? '' : `M${from}`}L${to}`;
      p.at = to;
    }
    was = [f[0], at[0], at[1]];
  });
  return new Map([...paths].map(([of, p]) => [of, p.d]));
}
