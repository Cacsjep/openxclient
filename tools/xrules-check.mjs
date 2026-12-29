// Self-check of what the page does with XRules nodes: their secrets (web\js\xsecret.js), what it marks as wrong
// (web\js\xcheck.js) and what their help says (web\js\xhelp.js, against the service's numbers in src\ and the headings of
// the documentation): node tools\xrules-check.mjs
// All values are invented: no page, no service.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { bare, isStep, restored, keeps, draftOf } from '../web/js/xsecret.js';
import { differs } from '../web/js/xwords.js';
import { N, HELP, curl, callUrl, gets, sample } from '../web/js/xhelp.js';
import { problems, pathOk, pickNameOk } from '../web/js/xcheck.js';

const node = (patch) => ({ id: 'n1', x: 0, y: 0, auth: 'bearer', url: 'http://vms.example/a', secret: {}, ...patch });
const state = (patch) => JSON.stringify({ nodes: [node(patch)], wires: [] });
const typed = { secret: { value: 'Typed-Secret-1' } };

// No step of the history holds what was typed.
assert.ok(!bare(state(typed)).includes('Typed-Secret-1'));
assert.equal(bare(state({ secret: { set: true } })), state({ secret: { set: true } }));
// Typing a secret is no step; anything else is.
assert.equal(isStep(state({}), state(typed)), false);
assert.equal(isStep(state({ secret: { set: true } }), state(typed)), false);
assert.equal(isStep(state(typed), state({ ...typed, x: 24 })), true);
assert.equal(isStep(state({}), state({ url: 'http://vms.example/b' })), true);

// Undoing a move keeps what is typed; undoing another change never brings it along or back.
assert.deepEqual(restored(bare(state({})), [node({ ...typed, x: 24 })]).nodes[0].secret, typed.secret);
assert.deepEqual(restored(bare(state({ url: 'http://vms.example/old' })), [node(typed)]).nodes[0].secret, {});
assert.deepEqual(restored(bare(state({ ...typed, url: 'http://vms.example/old' })), [node({})]).nodes[0].secret, {});
assert.deepEqual(restored(bare(state({ url: 'http://vms.example/old' })), [node({ secret: { set: true } })]).nodes[0].secret, { set: true });
assert.deepEqual(restored(bare(state(typed)), []).nodes[0].secret, {});

// The stored secret is kept for its sign-in, and not once any certificate is accepted.
const stored = node({ secret: { set: true }, anyCertificate: false });
assert.equal(keeps(stored, node({})), true);
assert.equal(keeps(stored, node({ auth: 'basic' })), false);
assert.equal(keeps(stored, node({ anyCertificate: true })), false);
assert.equal(keeps({ ...stored, anyCertificate: true }, node({ anyCertificate: true })), true);
assert.equal(keeps({ ...stored, anyCertificate: true }, node({})), true);
assert.equal(keeps(undefined, node({})), false);

// The dialog of a node works on a copy: a typed secret that is cancelled is nowhere, one that is applied is the node's.
const before = node({ secret: { set: true } });
const copy = draftOf(before);
assert.equal(differs(copy, before), false);
copy.secret = { value: 'Typed-Secret-2' };
assert.deepEqual(before.secret, { set: true });
assert.equal(differs(copy, before), true);
assert.equal(isStep(state({ secret: { set: true } }), JSON.stringify({ nodes: [copy], wires: [] })), false);
assert.ok(!bare(JSON.stringify({ nodes: [copy], wires: [] })).includes('Typed-Secret-2'));
// What Save would not store is no change: an empty name, a key left out.
assert.equal(differs({ ...before, label: '' }, before), false);

console.log('XRules secrets: in order.');

// The fields `problems` names, in its order.
const bad = (patch, nodes, stored) => problems({ id: 'n1', x: 0, y: 0, ...patch }, nodes, stored).map((p) => p.field);
const http = (patch) => ({ kind: 'http', method: 'GET', url: 'http://vms.example/a', auth: 'none', ...patch });

// An address: http or https and a server written out.
for (const url of ['https://vms.example/a?r={rule}', 'http://192.0.2.10:8080/', 'http://127.0.0.1/', '']) assert.deepEqual(bad(http({ url })), [], url);
for (const url of ['sad', 'ftp://vms.example/', 'http://{source}/', 'http:///a', 'http://user:pw@vms.example/', 'http://169.254.1.1/', `http://vms.example/${'a'.repeat(2000)}`]) {
  assert.deepEqual(bad(http({ url })), ['url'], url);
}
// Places nothing gives, but for those the rule picks.
assert.deepEqual(bad(http({ url: 'http://vms.example/?t={temp}' })), ['url']);
assert.deepEqual(bad(http({ url: 'http://vms.example/?t={temp}' }), [{ kind: 'modbus', name: 'temp' }]), []);
assert.deepEqual(bad(http({ method: 'POST', body: '{"a":"{point:Cars in}"}' })), []);

// Headers, and the body.
assert.deepEqual(bad(http({ headers: [{ name: 'X-Site', value: '1' }, { name: '', value: '' }] })), []);
assert.deepEqual(bad(http({ headers: [{ name: 'Host', value: '' }, { name: 'a b', value: 'x' }, { name: '', value: 'x' }] })), ['headerName:0', 'headerName:1', 'headerName:2']);
assert.deepEqual(bad(http({ auth: 'basic', headers: [{ name: 'Authorization', value: 'x' }] })), ['headerName:0']);
assert.deepEqual(bad(http({ headers: [{ name: 'A', value: 'x'.repeat(501) }] })), ['headerValue:0']);
assert.deepEqual(bad(http({ method: 'POST', body: 'é'.repeat(4097) })), ['body']);
assert.deepEqual(bad(http({ method: 'GET', body: 'é'.repeat(4097) })), []);

// Sign-in, and a stored secret with another server.
assert.deepEqual(bad(http({ auth: 'basic', user: 'a:b' })), ['user']);
assert.deepEqual(bad(http({ auth: 'apikey', name: 'X-Key', secret: { value: 'abc' } })), []);
assert.deepEqual(bad(http({ auth: 'apikey', name: 'Host', secret: { value: 'a b' } })), ['name', 'secret']);
const kept = http({ auth: 'bearer', secret: { set: true } });
assert.deepEqual(bad(kept, [], kept), []);
assert.deepEqual(bad({ ...kept, url: 'https://vms.example/a' }, [], kept), ['secret']);

// Picked values.
for (const name of ['temp', 'a_1', 'a'.repeat(24)]) assert.ok(pickNameOk(name), name);
for (const name of ['', '1a', 'a b', 'rule', 'point', 'a'.repeat(25)]) assert.ok(!pickNameOk(name), name);
for (const path of ['sensors.temp', 'items[0].id', '[1]', 'a']) assert.ok(pathOk(path), path);
for (const path of ['', '.a', 'a.', 'a..b', 'a[', 'a[x]', 'a[123456]', 'a]b', 'a.'.repeat(16) + 'b']) assert.ok(!pathOk(path), path);
const picks = (list, more) => ({ kind: 'hook', auth: 'none', picks: list, ...more });
assert.deepEqual(bad(picks([{ name: 't', from: 'json', path: 'a.b' }, { name: '', from: 'json', path: '' }, { name: 'u', from: 'json', path: '' }])), []);
assert.deepEqual(bad(picks([{ name: '1', from: 'json', path: 'a' }, { name: 't', from: 'json', path: 'a..b' }, { name: 't', from: 'text', path: '' }])), ['pickName:0', 'pickPath:1', 'pickName:2']);
assert.deepEqual(bad(picks([{ name: 't', from: 'field', path: 'key' }], { auth: 'query', name: 'key' })), ['pickPath:0']);

// Modbus.
const modbus = (patch) => ({ kind: 'modbus', host: '192.0.2.10', port: 502, unit: 1, table: 'holding', address: 0, type: 'uint16', factor: 1, every: 5, fires: 'change', name: 'value', ...patch });
assert.deepEqual(bad(modbus({})), []);
for (const host of ['plc.vms.example', '::1', '[2001:db8::1]', '']) assert.deepEqual(bad(modbus({ host })), [], host);
for (const host of ['a b', 'vms.example:502', 'http://vms.example', '224.0.0.1']) assert.deepEqual(bad(modbus({ host })), ['host'], host);
assert.deepEqual(bad(modbus({ port: 0, unit: 256, address: 65536, factor: 0, every: 3601, name: 'rule' })), ['port', 'unit', 'address', 'factor', 'every', 'valueName']);
assert.deepEqual(bad(modbus({ port: 65535, unit: 255, address: 65535 })), []);
assert.deepEqual(bad(modbus({ type: 'float32', address: 65535 })), ['address']);
assert.deepEqual(bad(modbus({ every: 1, fires: 'always' })), ['every']);
const write = (patch) => modbus({ kind: 'modbusWrite', value: 0, ...patch });
assert.deepEqual(bad(write({ value: 6553.5, factor: 0.1 })), []);
assert.deepEqual(bad(write({ value: 70000 })), ['value']);
assert.deepEqual(bad(write({ type: 'int16', value: -32769 })), ['value']);
assert.deepEqual(bad(write({ from: 'gone', value: undefined })), ['from']);

// Numbers and texts of the other kinds.
for (const [kind, key, good, wrong] of [['time', 'every', 1440, 1441], ['all', 'within', 3600, 0], ['order', 'within', 1, 3601], ['once', 'in', 86400, 86401], ['wait', 'for', 1, 1.5]]) {
  assert.deepEqual(bad({ kind, [key]: good }), [], kind);
  assert.deepEqual(bad({ kind, [key]: wrong }), [key], kind);
}
assert.deepEqual(bad({ kind: 'wall', show: { kind: 'cameras', cell: 65 }, for: 4 }), ['cell', 'for']);
assert.deepEqual(bad({ kind: 'wall', who: { users: [], groups: [] }, show: { kind: 'cameras', cameras: Array(17).fill('c') } }), ['cameras']);
assert.deepEqual(bad({ kind: 'event', sources: Array(65).fill({ type: 'cameras' }) }), ['sources']);
assert.deepEqual(bad({ kind: 'bookmark', header: '{nothing}', before: -1, after: 3601 }), ['header', 'before', 'after']);
assert.deepEqual(bad({ kind: 'point', op: 'up', value: 0 }), ['value']);
assert.deepEqual(bad({ kind: 'point', op: 'set', value: -5 }), []);
assert.deepEqual(bad({ kind: 'compare', is: 'above', value: 2e12 }), ['value']);
assert.deepEqual(bad({ kind: 'compare', is: 'exactly', text: 'x'.repeat(201) }), ['text']);
assert.deepEqual(bad({ kind: 'trigger', event: 'e1' }, [{ kind: 'event', event: 'e1' }]), ['event']);
assert.deepEqual(bad({ kind: 'button', label: 'x'.repeat(61) }), ['label']);

console.log('XRules checks: in order.');

// ---------- the help

const read = (file) => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');
const sources = Object.fromEntries(['src/xhttp.rs', 'src/api.rs', 'src/api/xrules.rs', 'src/xrules.rs', 'src/xmodbus.rs', 'src/xengine.rs', 'src/wall.rs', 'src/points.rs'].map((f) => [f, read(f)]));
/** The number a pattern finds in a Rust file; `8 * 1024` and `86_400` are read as written. */
function rust(file, pattern) {
  const found = pattern.exec(sources[file]);
  assert.ok(found, `${file}: nothing matches ${pattern}`);
  return found[1].split('*').reduce((n, x) => n * Number(x.trim().replaceAll('_', '')), 1);
}
const constant = (file, name) => rust(file, new RegExp(`const ${name}: \\w+ = ([\\d_ *]+);`));
const service = {
  picks: constant('src/xhttp.rs', 'PICKS_AT_MOST'), pickName: constant('src/xhttp.rs', 'PICK_NAME_AT_MOST'), picked: constant('src/xhttp.rs', 'PICKED_AT_MOST'),
  path: constant('src/xhttp.rs', 'PATH_AT_MOST'), steps: constant('src/xhttp.rs', 'STEPS_AT_MOST'), field: constant('src/xhttp.rs', 'FIELD_AT_MOST'),
  headers: constant('src/xhttp.rs', 'HEADERS_AT_MOST'), sentKb: constant('src/xhttp.rs', 'BODY_AT_MOST') / 1024,
  sendSeconds: rust('src/xhttp.rs', /const SEND_WITHIN: Duration = Duration::from_secs\(if cfg!\(test\) \{ \d+ \} else \{ (\d+) \}\);/),
  hookKb: constant('src/api.rs', 'UNKNOWN_BODY_AT_MOST') / 1024,
  fromOne: constant('src/api/xrules.rs', 'CALLS_FROM_ONE'), toOne: constant('src/api/xrules.rs', 'CALLS_TO_ONE'),
  acts: constant('src/xrules.rs', 'ACTS_AT_MOST'), waiting: constant('src/xrules.rs', 'WAITING_AT_MOST'), conditions: constant('src/xrules.rs', 'CONDITIONS_AT_MOST'), joined: constant('src/xrules.rs', 'JOINED_AT_MOST'),
  timeEvery: rust('src/xrules.rs', /if !\(1\.\.=(\d+)\)\.contains\(every\)/),
  within: rust('src/xrules.rs', /Kind::Order \{ within \} => seconds\(\*within, 1, ([\d_]+),/),
  once: rust('src/xrules.rs', /seconds\(\*in_s, 1, ([\d_]+),/),
  wait: rust('src/xrules.rs', /seconds\(\*for_s, 1, ([\d_]+),/),
  around: rust('src/xrules.rs', /seconds\(\*before, 0, ([\d_]+),/),
  modbusEvery: rust('src/xmodbus.rs', /if !\(1\.\.=(\d+)\)\.contains\(&self\.every\)/),
  alwaysLeast: rust('src/xmodbus.rs', /Fires::Always && self\.every < (\d+)/),
  devices: constant('src/xmodbus.rs', 'DEVICES_AT_MOST'), polled: constant('src/xengine.rs', 'POLLED_AT_MOST'),
  wallCameras: constant('src/wall.rs', 'CAMERAS_AT_MOST'), wallSources: constant('src/wall.rs', 'SOURCES_AT_MOST'),
  wallCell: rust('src/wall.rs', /!\(1\.\.=(\d+)\)\.contains\(&c\)/),
  forLeast: constant('src/wall.rs', 'FOR_LEAST'), forMost: constant('src/wall.rs', 'FOR_MOST'),
  shownEvery: rust('src/wall.rs', /const ONCE_PER: Duration = Duration::from_secs\((\d+)\);/),
  points: constant('src/points.rs', 'POINTS_AT_MOST'), text: constant('src/points.rs', 'TEXT_MOST'),
};
assert.deepEqual(N, service);

// Every "Read more" goes to a heading the documentation has.
const headings = new Set([...read('site/src/content/docs/guide/xrules.md').matchAll(/^#{2,4} (.+?)\r?$/gm)].map((m) => m[1].toLowerCase().replace(/[^\p{L}\p{N} _-]/gu, '').replaceAll(' ', '-')));
for (const [kind, entry] of Object.entries(HELP)) assert.ok(headings.has(entry.doc), `${kind}: no heading #${entry.doc}`);

// Every part of every entry can be drawn, of a node with nothing in it too.
for (const [kind, entry] of Object.entries(HELP)) {
  for (const part of ['does', 'use', 'values', 'wiring', 'limits']) {
    for (const n of [{ kind, picks: [] }, { kind, picks: [{ name: '', from: 'json', path: '' }], type: 'float32', table: 'holding', factor: 0, pick: '' }]) {
      entry[part]?.(n, { address: 'https://vms.example:5290/api/hook/0' });
    }
  }
}

// The call a caller is shown never holds a secret, whatever the sign-in: placeholders only.
const picked = [{ name: 'temp', from: 'json', path: 'sensors.temp' }, { name: 'door', from: 'field', path: 'door' }];
for (const auth of ['none', 'basic', 'digest', 'bearer', 'apikey', 'query']) {
  const hook = { kind: 'hook', auth, user: "o'x", name: 'key', secret: { value: 'Typed-Secret-3' }, picks: picked };
  const shown = [curl(hook, 'https://vms.example:5290/api/hook/0'), callUrl(hook, 'https://vms.example:5290/api/hook/0'), JSON.stringify(HELP.hook.use(hook, { address: 'https://vms.example:5290/api/hook/0' }))].join('\n');
  assert.ok(!shown.includes('Typed-Secret-3'), auth);
  if (auth === 'basic' || auth === 'digest') assert.ok(shown.includes(`'o'\\''x:PASSWORD'`), 'quoted for the shell');
  if (auth === 'bearer') assert.ok(shown.includes('YOUR-TOKEN'));
  if (auth === 'apikey' || auth === 'query') assert.ok(shown.includes('YOUR-KEY'));
}
// The example has what the rule picks, and a path is a name like any other.
assert.deepEqual(gets({ picks: picked }), [['temp', '21.5'], ['door', 'on']]);
assert.equal(sample([{ from: 'json', path: '__proto__.x' }]).__proto__.x, 21.5);
assert.equal({}.x, undefined);

console.log('XRules help: in order.');

