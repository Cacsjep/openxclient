// Self-check of what the page does with XRules nodes: their secrets (web\js\xsecret.js) and what it marks as wrong
// (web\js\xcheck.js): node tools\xrules-check.mjs
// All values are invented: no page, no service.
import assert from 'node:assert/strict';
import { bare, isStep, restored, keeps } from '../web/js/xsecret.js';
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
