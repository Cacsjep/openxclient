// Self-check of the way a moving item of a map came (web\js\maptracks.js): node tools\tracks-check.mjs
import assert from 'node:assert/strict';
import { record, trim, spotAt } from '../web/js/maptracks.js';

const SECOND = 1000;
const spot = (n) => ({ x: n / 1e4, y: 48 });

// A tail of a minute, a fix a second: what is older falls off, the one fix before the cut stays.
{
  const fixes = [];
  for (let n = 0; n < 600; n += 1) { record(fixes, spot(n), n * 3 * SECOND); trim(fixes, n * 3 * SECOND - 60 * SECOND); }
  assert.equal(fixes.length, 22, `a minute of fixes every three seconds, got ${fixes.length}`);
  assert.ok(fixes[0][0] < 599 * 3 * SECOND - 60 * SECOND && fixes[1][0] >= 599 * 3 * SECOND - 60 * SECOND, 'the one before the cut stays');
}

// A break does not hold what is before it: the tail gets no longer with one in it.
{
  const fixes = [];
  let t = 0;
  for (let n = 0; n < 30; n += 1, t += 3 * SECOND) record(fixes, spot(n), t);
  record(fixes, null, t);
  for (let n = 30; n < 630; n += 1, t += 3 * SECOND) { record(fixes, spot(n), t); trim(fixes, t - 60 * SECOND); }
  assert.equal(fixes.length, 22, `after a break, got ${fixes.length}`);
  assert.ok(fixes.every(Boolean), 'the break fell off');
}

// A break that is still in the tail stays, and nothing older than the cut stands before it.
{
  const fixes = [[0, 48, 1], [10 * SECOND, 48, 2], null, [100 * SECOND, 48, 3], [110 * SECOND, 48, 4]];
  trim(fixes, 5 * SECOND);
  assert.equal(fixes.length, 5, 'a way into the tail keeps its start');
  trim(fixes, 50 * SECOND);
  assert.deepEqual(fixes, [[100 * SECOND, 48, 3], [110 * SECOND, 48, 4]], 'old fixes before a break go');
}

// One that stands still adds nothing, and is where it was.
{
  const fixes = [];
  record(fixes, spot(1), 0);
  record(fixes, spot(1), 5 * SECOND);
  assert.equal(fixes.length, 1, 'still');
  assert.deepEqual(spotAt(fixes, 9 * SECOND), { x: 1 / 1e4, y: 48 }, 'where it was');
  assert.equal(spotAt(fixes, -1), null, 'before the first');
}

console.log('tracks-check: all is well');
