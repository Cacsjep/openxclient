// Self-check of what the page does with XRules nodes: their secrets (web\js\xsecret.js), what it marks as wrong
// (web\js\xcheck.js) and what their help says (web\js\xhelp.js, against the service's numbers in src\ and the headings of
// the documentation): node tools\xrules-check.mjs
// All values are invented: no page, no service.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { bare, isStep, restored, keeps, draftOf, retype, connectorFields, unstored, typedInto } from '../web/js/xsecret.js';
import { differs, switched, connectorShape, clockOffset, missed, asOld, OLD_AFTER, playWords, soundBytes } from '../web/js/xwords.js';
import { wiringLacks, unfinished, unpaced, rangeSays, nextRange, rangeAt, shareOf, HEALTH_MOST } from '../web/js/xcheck.js';
import { N, HELP, curl, callUrl, gets, sample, message } from '../web/js/xhelp.js';
import { nodeWords } from '../web/js/xcanvas.js';
import { problems, connectorProblems, addressOk, MAIL, registerProblems, REGISTER, topicProblems, TOPIC, pathOk, pickNameOk, metaPathOk, META, MQTT, topicSays, topicMatches, nodeProblems, NODE, opcProblems, SNMP, SNMP_VALUE, snmpProblems, snmpConnectorProblems, oidOk } from '../web/js/xcheck.js';
import { useTypes, typeOf, mayUse, objectWords, refusedSays } from '../web/js/xwords.js';
import { topicOf, newRows, nextName, cellChange, editorOf, foundItems, foundRows, sendTopics, comesBy, blockOf, writable, nodeItems, nodeRows, snmpOf, walkItems, walkRows } from '../web/js/xrows.js';
import { pickNames, liveStatus, runStatus, changeWords, CHANGES, HEALTH, healthPatch, healthWhom } from '../web/js/xwords.js';
import { linesOf, pathOf, segmentOf, nameFor, proposed, takeValue, fillRow, differsItem, LINES_AT_MOST } from '../web/js/xmeta.js';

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

// A copy, or a rule made again, has no stored secret and no hook address; what is typed stays.
const again = [node({ secret: { set: true } }), node({ id: 'n2', kind: 'hook', key: 'abc', secret: { value: 'Typed-Secret-4' } }), { id: 'n3', kind: 'time' }];
assert.deepEqual(unstored(again), { address: true, secret: true });
assert.deepEqual([again[0].secret, again[1].secret, again[1].key], [{}, { value: 'Typed-Secret-4' }, '']);
assert.deepEqual(unstored([{ id: 'n1', kind: 'time' }, node({ kind: 'hook', key: '' })]), { address: false, secret: false });

// A typed secret goes into the field once its input is there, never to the element before (it would be an attribute).
{
  let input = null;
  let seen = () => {};
  const written = [];
  const field = { querySelector: () => input, set value(v) { written.push(input ? v : `attribute ${v}`); } };
  class Observer { constructor(fn) { seen = fn; } observe() {} disconnect() {} }
  typedInto(field, 'Typed-Secret-5', Observer);
  assert.deepEqual(written, []);
  input = {};
  seen();
  assert.deepEqual(written, ['Typed-Secret-5']);
  // The dialog of a node hands the typed secret to no attribute.
  assert.ok(!/field\(word, node\.secret/.test(readFileSync(new URL('../web/js/xnode.js', import.meta.url), 'utf8')));
}

console.log('XRules secrets: in order.');

// The rules page is told of connectors only when id, name, kind or whether one is on changed.
const watched = { id: 'c1', name: 'Broker', kind: 'mqtt', enabled: true, state: { ok: true }, errors: [] };
assert.equal(connectorShape([watched]), connectorShape([{ ...watched, state: { ok: false, said: 'x' }, errors: [{ times: 9 }] }]));
for (const change of [{ id: 'c2' }, { name: 'Other' }, { kind: 'modbus' }, { enabled: false }]) assert.notEqual(connectorShape([watched]), connectorShape([{ ...watched, ...change }]));
assert.equal(connectorShape([watched], 'No answer'), connectorShape([watched]));
assert.notEqual(connectorShape(null, 'No answer'), connectorShape(null));

// A countdown goes by the clock of the service; without its `now`, by that of this computer.
assert.equal(clockOffset({ now: 100_000 }, 40_000), 60_000);
assert.equal(clockOffset({}, 40_000), 0);

// After so many failed rounds in a row, once, what was read is old: each point, but one never read.
const reading = {};
assert.deepEqual(Array.from({ length: OLD_AFTER + 2 }, () => missed(reading)), [false, false, true, false, false]);
reading.failed = 0;
assert.equal(missed(reading), false);
const olds = asOld(new Map([['a', { state: 'good' }], ['b', { state: 'waiting' }], ['c', { state: 'old', since: 'then' }], ['d', { value: 1 }]]), { since: 5, why: 'why' });
assert.deepEqual([...olds.values()], [{ state: 'old', since: 5, why: 'why' }, { state: 'waiting' }, { state: 'old', since: 'then', why: 'why' }, { value: 1, state: 'old', since: 5, why: 'why' }]);

console.log('XRules live values: in order.');

// On or Off onto a newer version than the draft came from: the draft's stamp stays, so Save is still refused.
const mine = { modified: '1', enabled: false, name: 'mine' };
const theirs = { modified: '3', enabled: true, name: 'theirs' };
assert.deepEqual(switched(mine, '1', theirs), { base: theirs, modified: '3' });
assert.deepEqual(switched(mine, '2', theirs), { base: { modified: '1', enabled: true, name: 'mine' }, modified: '1' });

// What Save refuses for the wires of a node.
const into = (...slots) => slots.map((slot, i) => ({ from: `f${i}`, to: 'n1', slot }));
const lacks = (kind, ...slots) => wiringLacks({ id: 'n1', kind }, into(...slots));
assert.ok(lacks('bookmark') && lacks('http') && lacks('wait') && lacks('any', 0) && lacks('only', 1) && lacks('only', 0));
for (const [kind, ...slots] of [['bookmark', 0], ['all', 0, 1], ['only', 0, 2], ['event'], ['compare'], ['time']]) assert.equal(lacks(kind, ...slots), '', kind);
const done = { nodes: [{ id: 'e', kind: 'event' }, { id: 'n1', kind: 'output' }], wires: into(0) };
const nothing = () => false;
assert.equal(unfinished(done, nothing), false);
assert.equal(unfinished({ ...done, wires: [] }, nothing), true);
assert.equal(unfinished({ nodes: [done.nodes[0]], wires: [] }, nothing), true); // no action
assert.equal(unfinished(done, (n) => n.id === 'e'), true);

// The ranges of a gauge or bar lie within its scale, and "Add range" proposes one there.
assert.ok(rangeSays(0, 100, 101) && rangeSays(0, 100, -1));
assert.equal(rangeSays(0, 100, 100) + rangeSays(0, 100, NaN) + rangeSays(5, 5, 7), '');
assert.deepEqual([nextRange(0, 100, [], 4), nextRange(0, 100, [{ from: 90 }], 4), nextRange(0, 100, [{ from: -60 }], 4)], [0, 100, 0]);
// Without a scale (a badge of a map or an overlay) it goes on from the last one.
assert.deepEqual([nextRange(undefined, undefined, [], 4), nextRange(undefined, undefined, [{ from: 500 }], 4)], [0, 510]);
// The colour is that of the last range at or below the value; a bar fills nothing or all beyond its ends.
const ranges = [{ from: 90, colour: 'red' }, { from: 50, colour: 'amber' }, { from: NaN, colour: 'blue' }];
assert.deepEqual([49, 50, 89.9, 90, 1000].map((v) => rangeAt(ranges, v)?.colour), [undefined, 'amber', 'amber', 'red', 'red']);
assert.equal(rangeAt(undefined, 1), undefined);
assert.deepEqual([-5, 0, 25, 100, 101].map((v) => shareOf(0, 100, v)), [0, 0, 0.25, 1, 1]);
assert.equal(shareOf(5, 5, 7) + shareOf(NaN, 100, 7), 0);

console.log('XRules page: in order.');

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
assert.deepEqual(bad(http({ url: 'http://vms.example/?t={temp}' }), [{ kind: 'changed', name: 'temp' }]), []);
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

// The host and port of a connector.
const link = (host, port = 502) => connectorProblems(host, port).map((p) => p.field);
for (const host of ['192.0.2.10', 'plc.vms.example', '::1', '[2001:db8::1]']) assert.deepEqual(link(host), [], host);
for (const host of ['', ' ', 'a b', 'vms.example:502', 'http://vms.example', '224.0.0.1']) assert.deepEqual(link(host), ['host'], host);
for (const port of [1, 65535]) assert.deepEqual(link('vms.example', port), [], port);
for (const port of [0, 65536, 1.5, NaN]) assert.deepEqual(link('vms.example', port), ['port'], port);
assert.deepEqual(connectorProblems('', 502), [{ field: 'host', said: 'A connector needs a host.' }]);
// The register of a data point of a Modbus connector.
const register = (patch) => registerProblems({ ...REGISTER, ...patch }).map((p) => p.field);
assert.deepEqual(register({}), []);
assert.deepEqual(register({ unit: 256, address: 65536, factor: 0, every: 3601 }), ['unit', 'address', 'factor', 'every']);
assert.deepEqual(register({ unit: NaN, address: -1, every: 0 }), ['unit', 'address', 'every']);
assert.deepEqual(register({ unit: 255, address: 65535, every: 1 }), []);
assert.deepEqual(register({ type: 'float32', address: 65535 }), ['address']);
assert.deepEqual(register({ table: 'coil', type: 'float32', address: 65535, factor: 0 }), []); // bits have neither
// The rows "Add row" makes: names and addresses go on, over what is taken, up to the last address.
{
  const at = (name, address, more = {}) => ({ name, unit: '°', modbus: { ...REGISTER, address, ...more } });
  const made = (...x) => newRows(...x).add.map((p) => [p.name, p.modbus.address]);
  assert.deepEqual(made(at('Temp 1', 0), [at('Temp 1', 0), at('Temp 3', 2)], 3), [['Temp 2', 1], ['Temp 4', 3], ['Temp 5', 4]]);
  assert.deepEqual(made(at('Power', 0, { type: 'float32' }), [at('Power', 0, { type: 'float32' }), at('X', 3)], 2), [['Power 2', 4], ['Power 3', 6]]);
  assert.deepEqual(made(null, [], 1), [['Value 1', 0]]);
  assert.ok(newRows(at('End', 65535), [], 1).said);
  assert.equal(nextName('T 09', ['T 09']), 'T 10');
  assert.deepEqual(newRows({ name: 'A', kind: 'text', mqtt: { ...TOPIC, topic: 'site/1', to: 'set/1' } }, [], 1).add[0].mqtt, { ...TOPIC, topic: 'site/2', to: 'set/2' });
  // A copied row never sends to the device of the one it is copied from.
  const sent = (topic, to) => { const { mqtt } = newRows({ name: 'A', kind: 'switch', mqtt: { ...TOPIC, topic, to } }, [], 1).add[0]; return [mqtt.topic, mqtt.to]; };
  assert.deepEqual(sent('z/lamp1', 'z/lamp1/set'), ['z/lamp2', 'z/lamp2/set']);
  assert.deepEqual(sent('s/relay/0', 's/relay/0/command'), ['s/relay/1', 's/relay/1/command']);
  assert.deepEqual(sent('a/1', 'a/1'), ['a/2', 'a/2']);
  assert.deepEqual(sent('a/1', 'b/set'), ['a/2', '']);
  assert.deepEqual(sent('lamp/state', 'lamp/set'), ['lamp/state', 'lamp/set']);
}
// A cell: what it takes, what it says, and that a table has no use for some.
{
  const p = { name: 'A', unit: '', modbus: { ...REGISTER } };
  assert.equal(cellChange(p, 'address', '12').body.modbus.address, 12);
  assert.equal(cellChange(p, 'address', '0').changed, false);
  assert.ok(cellChange(p, 'address', '70000').said && cellChange(p, 'factor', '').said && cellChange(p, 'name', ' ').said);
  assert.equal(cellChange(p, 'factor', '0,1').body.modbus.factor, 0.1);
  const coil = { ...p, kind: 'switch', modbus: { ...REGISTER, table: 'coil' } };
  assert.ok(['type', 'factor', 'unit', 'order'].every((key) => editorOf(coil, key) === null));
  // A register becomes a coil in its cell, and loses what a coil has not.
  assert.deepEqual(cellChange({ ...p, unit: 'kW', modbus: { ...REGISTER, type: 'float32', factor: 2 } }, 'table', 'coil').body, { name: 'A', unit: '', modbus: { ...REGISTER, table: 'coil' } });
  assert.equal(editorOf({ name: 'Connected' }, 'name'), null);
  // What a topic holds is a cell too; only a number has a unit.
  const heard = { name: 'A', kind: 'number', unit: '%', mqtt: { ...TOPIC, topic: 'a' } };
  assert.deepEqual(cellChange(heard, 'holds', 'switch'), { changed: true, body: { name: 'A', kind: 'switch', unit: '', mqtt: heard.mqtt } });
  assert.equal(cellChange(heard, 'holds', 'number').changed, false);
  assert.equal(editorOf(p, 'holds'), null);
  // Its factor is a number's, its words are of on and off: what the new kind has no use for goes.
  const tenth = cellChange(heard, 'factor', '0,1').body;
  assert.equal(tenth.mqtt.factor, 0.1);
  assert.equal(cellChange(tenth, 'holds', 'text').body.mqtt.factor, 1);
  assert.ok(cellChange(heard, 'factor', '0').said && editorOf(heard, 'on') === null);
  const door = { ...heard, kind: 'switch', mqtt: { ...heard.mqtt, on: 'OPEN' } };
  assert.ok(editorOf(door, 'factor') === null && cellChange(door, 'off', 'open').said);
  assert.equal(cellChange(door, 'holds', 'number').body.mqtt.on, '');
  assert.equal(cellChange(door, 'to', ' a/set ').body.mqtt.to, 'a/set');
}
// What "Send to" offers: what came at the broker and shares a level, the usual one of the maker, the same topic.
{
  const offered = (...x) => sendTopics(...x).map((o) => o.text);
  assert.deepEqual(offered('site/lamp/state'), ['site/lamp/set', 'site/lamp/state']);
  assert.deepEqual(offered('zigbee2mqtt/lamp', ['zigbee2mqtt/lamp/set', 'zigbee2mqtt/door', 'other/set']), ['zigbee2mqtt/lamp/set', 'zigbee2mqtt/lamp']);
  assert.deepEqual(offered('stat/lamp/POWER')[0], 'cmnd/lamp/POWER');
  assert.deepEqual(offered('shellies/x/relay/0')[0], 'shellies/x/relay/0/command');
  assert.deepEqual([offered(''), offered('state')], [[], ['state/set', 'state']]);
}
// What "Find topics" found: folders for JSON, what is there locked, and names of their own.
{
  const v = (topic, path, kind = 'number') => ({ topic, path, kind, said: '1' });
  const own = [{ name: 'temperature', mqtt: { ...TOPIC, topic: 'site/hall/temperature' } }];
  const items = foundItems([v('site/hall/temperature', ''), v('site/a', 'x'), v('site/a', 'b.y')], own);
  assert.deepEqual(items.map((i) => [i.name, i.locked, i.kids?.map((k) => k.name)]), [['site/hall/temperature', 'Already there', undefined], ['site/a', undefined, ['x', 'b.y']]]);
  const made = foundRows([v('site/yard/temperature', ''), v('north/yard/temperature', ''), v('site/a', 'b.low', 'switch'), v(`a/${'x'.repeat(80)}`, '')], own);
  assert.deepEqual(made.map((p) => p.name), ['yard temperature', 'yard temperature 2', 'a b.low', 'x'.repeat(60)]);
  assert.deepEqual(made[2], { name: 'a b.low', kind: 'switch', unit: '', mqtt: { ...TOPIC, topic: 'site/a', path: 'b.low' } });
}

// Numbers and texts of the other kinds.
for (const [kind, key, good, wrong] of [['time', 'every', 1440, 1441], ['all', 'within', 3600, 0], ['order', 'within', 1, 3601], ['once', 'in', 86400, 86401], ['wait', 'for', 1, 1.5], ['quiet', 'for', 86400, 86401]]) {
  assert.deepEqual(bad({ kind, [key]: good }), [], kind);
  assert.deepEqual(bad({ kind, [key]: wrong }), [key], kind);
}
for (const [seconds, wrong] of [[2, ['seconds']], [3, []], [59, []], [60, ['seconds']]]) assert.deepEqual(bad({ kind: 'time', seconds }), wrong, `${seconds} s`);
assert.equal(nodeWords({ kind: 'time', seconds: 5 }).title, 'Every 5 s');
assert.equal(nodeWords({ kind: 'time', every: 5 }).title, 'Every 5 min');
// Seconds that reach an action with nothing on the way that holds them back.
const every5 = { id: 't', kind: 'time', seconds: 5 };
const chain = (...kinds) => [every5, ...kinds.map((kind, i) => ({ id: `n${i}`, kind }))];
const joined = (nodes) => nodes.slice(1).map((n, i) => ({ from: nodes[i].id, to: n.id, slot: 0 }));
for (const [kinds, hinted] of [[['record'], true], [['wait', 'record'], true], [['once', 'record'], false], [['quiet', 'record'], false], [['only', 'record'], true], [['all'], false]]) {
  assert.equal(unpaced(every5, chain(...kinds), joined(chain(...kinds))), hinted, kinds.join(' '));
}
const asked = chain('only', 'record');
assert.equal(unpaced(every5, asked, [...joined(asked), { from: 'c', to: 'n0', slot: 1 }]), false, 'a condition');
assert.equal(unpaced({ ...every5, seconds: undefined, every: 1 }, chain('record'), joined(chain('record'))), false, 'minutes');
assert.deepEqual(bad({ kind: 'wall', show: { kind: 'cameras', cell: 65 }, for: 4 }), ['cell', 'for']);
assert.deepEqual(bad({ kind: 'wall', who: { users: [], groups: [] }, show: { kind: 'cameras', cameras: Array(17).fill('c') } }), ['cameras']);
assert.deepEqual(bad({ kind: 'event', sources: Array(65).fill({ type: 'cameras' }) }), ['sources']);
assert.deepEqual(bad({ kind: 'record', on: true, for: 0 }), ['for']);
assert.deepEqual(bad({ kind: 'record', on: true }), []);
assert.deepEqual(bad({ kind: 'bookmark', header: '{nothing}', before: -1, after: 3601 }), ['header', 'before', 'after']);
assert.deepEqual(bad({ kind: 'point', op: 'up', value: 0 }), ['value']);
assert.deepEqual(bad({ kind: 'point', op: 'set', value: -5 }), []);
assert.deepEqual(bad({ kind: 'certificates', within: 366 }), ['within']);
assert.deepEqual(bad({ kind: 'certificates' }), []);
assert.deepEqual(nodeWords({ kind: 'certificates', within: 1 }).title, 'A certificate ends within 1 day');
assert.deepEqual(pickNames([{ kind: 'certificates' }]), ['certificates', 'certificateDays']);
assert.deepEqual(bad({ kind: 'compare', is: 'above', value: 2e12 }), ['value']);
assert.deepEqual(bad({ kind: 'compare', is: 'exactly', text: 'x'.repeat(201) }), ['text']);
assert.deepEqual(bad({ kind: 'trigger', event: 'e1' }, [{ kind: 'event', event: 'e1' }]), ['event']);
assert.deepEqual(bad({ kind: 'button', label: 'x'.repeat(61) }), ['label']);

// ---------- "Play a sound"
assert.equal(playWords('Doorbell', 1, 'Gate speaker'), 'Play Doorbell on Gate speaker');
assert.equal(playWords('Doorbell', 3, 'Gate speaker'), 'Play Doorbell on 3 speakers');
assert.equal(playWords(undefined, 1, 'Gate speaker'), '');
assert.equal(playWords('Doorbell', 0, ''), '');
const play = (patch) => ({ id: 'n1', kind: 'playsound', sound: 's1', speakers: ['a'], ...patch });
assert.deepEqual(nodeWords(play({ sound: '', speakers: [] })), { title: 'Play a sound', lines: ['Choose a sound', 'Choose a speaker'], missing: true });
assert.deepEqual(nodeWords(play({ label: 'Play Doorbell on Gate speaker' })), { title: 'Play Doorbell on Gate speaker', lines: [], missing: false });
assert.deepEqual(problems(play({ speakers: Array(17).fill('a') })).map((p) => p.field), ['speakers']);
assert.equal(wiringLacks(play(), []), 'Wire an event into it');
// Two channels become their mean, little-endian.
assert.deepEqual([...new Uint8Array(soundBytes([Float32Array.of(1, 1), Float32Array.of(0, -1)], 8000))], [0, 64, 0, 0]);

console.log('XRules checks: in order.');

// ---------- "Data point changes"

const changed = (patch) => ({ kind: 'changed', point: 'p1', on: 'value', name: 'value', ...patch });
assert.deepEqual(Object.keys(CHANGES), ['value', 'on', 'off', 'lost', 'back']);
const waits = (on, more) => changeWords({ on, pointName: 'Power', connectorName: 'Meter', ...more });
assert.deepEqual([waits('value'), waits('off', { built: 'connected' }), waits('on', { built: 'connected' }), waits('value', { built: 'error' }), waits('lost', { built: 'connected' }), changeWords({ on: 'on' })],
  ['Power changes', 'Meter disconnected', 'Meter connected', 'Meter error', 'Power has no current value', '']);
assert.deepEqual(bad(changed({})), []);
assert.deepEqual(bad(changed({ name: 'rule' })), ['valueName']);
assert.deepEqual(pickNames([changed({ name: 'door' })]), ['door']);
// Going on or off is of a switch, lost or back of a connector's point; a point that is not known is not judged.
for (const on of ['on', 'off']) {
  assert.deepEqual(bad(changed({ on, of: 'switch' })), [], on);
  assert.deepEqual(bad(changed({ on })), [], on);
  assert.deepEqual(problems({ id: 'n1', ...changed({ on, of: 'number' }) }), [{ field: 'on', said: 'The data point of "Data point changes" is a number: it is waited for to go on or off.' }]);
}
for (const on of ['lost', 'back']) {
  assert.deepEqual(bad(changed({ on, sourced: true })), [], on);
  assert.deepEqual(bad(changed({ on, sourced: false })), ['on'], on);
}
// A rule that waits for a data point may not change it, and one of a connector is not changed at all.
const set = { kind: 'point', point: 'P1', op: 'up', value: 1 };
for (const on of ['value', 'on', 'off']) assert.deepEqual(problems({ id: 'n2', ...set }, [changed({ on })]), [{ field: 'point', said: '"Change a data point" changes a data point this rule waits for, so it would never end.' }], on);
for (const on of ['lost', 'back']) assert.deepEqual(bad(set, [changed({ on })]), [], on);
assert.deepEqual(bad(set, [changed({ point: 'p2' })]), []);
assert.deepEqual(problems({ id: 'n2', ...set, label: 'Count', sourced: true }), [{ field: 'point', said: 'The data point of "Count" belongs to a connector and is only read.' }]);
assert.deepEqual(bad({ ...set, sourced: true, writable: true }), []);

console.log('XRules data point changes: in order.');

// ---------- a data point of an object type

useTypes([{ kind: 'position', name: 'Position', fields: [{ key: 'lat', name: 'Latitude', min: -90, max: 90 }, { key: 'lon', name: 'Longitude', min: -180, max: 180 }], uses: ['map'] }]);
assert.deepEqual([mayUse('number', 'rules'), mayUse('number', 'map'), mayUse('position', 'rules'), mayUse('position', 'map')], [true, false, false, true]);
assert.deepEqual([objectWords({ kind: 'position', fields: [48.2082, 16.3738] }), objectWords({ kind: 'position', fields: [] })], ['48.2082, 16.3738', 'no position yet']);
const refused = refusedSays('position', 'Drone 1');
assert.equal(refused, '“Drone 1” is a position. It is shown on a geographic map as a moving item.');
for (const kind of ['compare', 'changed']) assert.deepEqual(problems({ kind, point: 'p1', is: 'atleast', value: 1, name: 'value', on: 'value', refused }), [{ field: 'point', said: refused }], kind);
const moves = (fields, more) => ({ kind: 'point', point: 'p1', op: 'set', fields, typeFields: typeOf('position').fields, pointName: 'Drone 1', ...more });
assert.deepEqual(problems(moves([{ from: 'lat' }, { value: 181 }])).map((p) => p.field), ['field:0', 'field:1']);
assert.deepEqual(problems(moves([{ point: 'n' }, { value: 0 }], { inputKinds: ['switch', null] })).map((p) => p.field), ['field:0']);
assert.deepEqual(nodeWords(moves([{ from: 'lat' }, { value: 0 }]), [changed({ point: 'p2', name: 'lat' })]), { title: 'Set “Drone 1” to lat, 0', lines: [], missing: false });
assert.deepEqual(nodeWords(moves([{}, {}])).lines, ['Choose the latitude', 'Choose the longitude']);
// A path per field, in place of the one path; of one value none is sent.
const both = topicOf({ ...TOPIC, topic: 'site/a', path: 'x', to: 'a/set', factor: 2, paths: ['lat', ''] }, 'position');
assert.deepEqual(both, { ...TOPIC, topic: 'site/a', paths: ['lat', ''] });
assert.deepEqual(topicProblems(both, 'Drone 1', typeOf('position').fields), [{ field: 'paths:lon', said: '"Drone 1" needs a path for Longitude.' }]);
assert.ok(!('paths' in topicOf(both, 'number')));

console.log('XRules object data points: in order.');

// ---------- MQTT: topics, the two nodes, the connector

const listens = (topic) => topicSays(topic, 'X', true);
const sends = (topic) => topicSays(topic, 'X', false);
for (const topic of ['site/door', 'site/+/door', '+', '#', 'site/#', '$SYS/x', 'a//b']) assert.equal(listens(topic), '', topic);
for (const topic of ['site+', 'a/b+/c', 'a#', '#/a', 'a/#/b']) assert.equal(listens(topic), 'The topic of "X" may have + only as a whole level and # only as the last one.', topic);
assert.equal(listens('$share/g/a'), 'The topic of "X" cannot begin with $share.');
assert.equal(listens('a'.repeat(301)), 'The topic of "X" is at most 300 characters, on one line.');
assert.equal(sends('a\nb'), 'The topic of "X" is at most 300 characters, on one line.');
for (const topic of ['site/alarm', 'site/{room}/{point:Cars +#}']) assert.equal(sends(topic), '', topic);
for (const topic of ['site/+', 'site/#', 'a+{room}']) assert.equal(sends(topic), 'The topic of "X" is one topic: + and # are only for listening.', topic);

for (const [filter, topic] of [['a/b', 'a/b'], ['a/+', 'a/b'], ['a/#', 'a'], ['a/#', 'a/b/c'], ['#', 'a/b'], ['+/+', '/a'], ['$SYS/#', '$SYS/a']]) assert.ok(topicMatches(filter, topic), `${filter} ${topic}`);
for (const [filter, topic] of [['a/b', 'a'], ['a', 'a/b'], ['a/+', 'a'], ['a/+', 'a/b/c'], ['#', '$SYS/a'], ['+/a', '$SYS/a'], ['A', 'a']]) assert.ok(!topicMatches(filter, topic), `${filter} ${topic}`);

const waiting = (patch) => ({ kind: 'mqtt', connector: 'c1', topic: 'site/+/door', qos: 0, ...patch });
assert.deepEqual(bad(waiting({})), []);
assert.deepEqual(bad(waiting({ topic: '' })), []);
assert.deepEqual(bad(waiting({ topic: 'a#' })), ['topic']);
assert.deepEqual(bad(waiting({ picks: [{ name: 'a', from: 'json', path: 'x.y' }, { name: 'b', from: 'text', path: '' }, { name: 'c', from: 'topic', path: '' }, { name: 'd', from: 'topic', path: '2' }] })), []);
assert.deepEqual(bad(waiting({ picks: [{ name: 'a', from: 'json', path: 'x..y' }, { name: 'b', from: 'topic', path: '0' }, { name: 'c', from: 'topic', path: 'x' }, { name: 'c', from: 'text', path: '' }] })), ['pickPath:0', 'pickPath:1', 'pickPath:2', 'pickName:3']);
assert.deepEqual(problems({ id: 'n1', ...waiting({ label: 'Door', picks: [{ name: 'room', from: 'topic', path: '0' }] }) }), [{ field: 'pickPath:0', said: '“room” of "Door" names a level of the topic by its number, from 1.' }]);
assert.deepEqual(pickNames([waiting({ picks: [{ name: 'room', from: 'topic', path: '2' }] })]), ['room']);

const sending = (patch) => ({ kind: 'mqttSend', connector: 'c1', topic: 'site/alarm', qos: 0, retain: false, content: 'text', body: '', ...patch });
assert.deepEqual(bad(sending({})), []);
assert.deepEqual(bad(sending({ topic: 'site/{room}', body: '{room}' }), [waiting({ picks: [{ name: 'room', from: 'topic', path: '2' }] })]), []);
assert.deepEqual(bad(sending({ topic: 'site/{nothing}', body: 'é'.repeat(4097) })), ['topic', 'body']);
const loop = [waiting({ topic: 'site/#' })];
assert.deepEqual(problems({ id: 'n2', ...sending({}) }, loop), [{ field: 'topic', said: '"Send MQTT message" sends a message this rule waits for, so it would never end.' }]);
assert.deepEqual(bad(sending({ connector: 'c2' }), loop), []);
assert.deepEqual(bad(sending({ topic: 'site/{point:x}' }), loop), []);

assert.deepEqual(connectorProblems('192.0.2.20', 1883, 'site/status').map((p) => p.field), []);
for (const status of ['a/+', 'a/#', 'x'.repeat(301)]) assert.deepEqual(connectorProblems('192.0.2.20', 1883, status).map((p) => p.field), ['statusTopic'], status);

// The stored password of a connector is for the broker, user and certificate check it was typed for.
const broker = { kind: 'mqtt', host: '192.0.2.20', port: 8883, tls: true, anyCertificate: false, user: 'rules', secret: { set: true }, statusTopic: '' };
assert.equal(retype(broker, broker), false);
assert.equal(retype(broker, { ...broker, statusTopic: 'a' }), false);
for (const patch of [{ host: '192.0.2.21' }, { port: 1883 }, { user: 'other' }, { tls: false }, { anyCertificate: true }]) {
  assert.equal(retype(broker, { ...broker, ...patch }), true, JSON.stringify(patch));
  assert.equal(retype(broker, { ...broker, ...patch, secret: { value: 'Typed-Secret-4' } }), false);
}
assert.equal(retype(broker, { ...broker, host: '192.0.2.21', user: '' }), false);
assert.equal(retype({ ...broker, tls: false }, { ...broker }), false);
assert.equal(retype({ ...broker, secret: {} }, { ...broker, port: 1 }), false);
assert.equal(retype(undefined, broker), false);
// What is sent of a connector: the fields of its kind, a stored password never by its value.
assert.deepEqual(connectorFields({ ...broker, id: 'c', name: 'n', state: {} }), { host: '192.0.2.20', port: 8883, tls: true, anyCertificate: false, user: 'rules', secret: { set: true }, statusTopic: '' });
assert.equal(connectorFields({ ...broker, tls: false, anyCertificate: true }).anyCertificate, false);
assert.deepEqual(connectorFields({ kind: 'modbus', host: 'h', port: 502, unit: 1 }), { host: 'h', port: 502 });
// An OPC UA connector: its address and security, and its password as that of a broker.
const ua = { kind: 'opcUa', address: 'opc.tcp://vms.example:4840', security: 'signEncrypt', anyCertificate: false, user: 'rules', secret: { set: true } };
assert.deepEqual(connectorFields({ ...ua, id: 'c', name: 'n', state: {} }), { address: ua.address, security: 'signEncrypt', anyCertificate: false, user: 'rules', secret: { set: true } });
// The certificate is looked at where a password is sent, also without protection; a lower security asks for the password.
assert.equal(connectorFields({ ...ua, security: 'none', anyCertificate: true }).anyCertificate, true);
assert.equal(connectorFields({ ...ua, security: 'none', user: '', anyCertificate: true }).anyCertificate, false);
assert.equal(retype(ua, ua), false);
assert.equal(retype(ua, { ...ua, security: 'sign' }), true);
assert.equal(retype({ ...ua, security: 'sign' }, { ...ua, security: 'none' }), true);
assert.equal(retype({ ...ua, security: 'sign' }, ua), false);
for (const patch of [{ address: 'opc.tcp://vms.example:4841' }, { user: 'other' }, { security: 'none' }, { anyCertificate: true }]) assert.equal(retype(ua, { ...ua, ...patch }), true, JSON.stringify(patch));
for (const good of ['opc.tcp://vms.example', 'opc.tcp://192.0.2.40:4840/path', ' opc.tcp://[2001:db8::1]:4840 ']) assert.deepEqual(opcProblems(good), [], good);
for (const wrong of ['', 'vms.example:4840', 'http://vms.example', 'opc.tcp://', 'opc.tcp:///x', 'opc.tcp://a b']) assert.equal(opcProblems(wrong)[0]?.field, 'address', wrong);

// The example of a message has what the node picks.
assert.deepEqual(message({}).gets, [['state', '21.5'], ['room', 'a1']]);
assert.deepEqual(message({ topic: 'a/+/#', picks: [{ name: 't', from: 'topic', path: '' }, { name: 'u', from: 'topic', path: '9' }, { name: 'v', from: 'text', path: '' }] }).gets, [['t', 'a/a1/a1'], ['u', null], ['v', 'Door 2 is open']]);

// The topic of a data point of an MQTT connector.
const heard = (patch) => topicProblems({ ...TOPIC, topic: 'site/a', ...patch }).map((p) => p.field);
for (const good of [{}, { path: 'items[0].id' }, { stale: 10080 }, { topic: ' site/<b>"x" ' }]) assert.deepEqual(heard(good), [], JSON.stringify(good));
for (const topic of ['', ' ', 'site/+', 'site/#', '$share/g/a', 'x'.repeat(301), 'a\nb']) assert.deepEqual(heard({ topic }), ['topic'], topic);
assert.deepEqual(heard({ path: 'a..b' }), ['path']);
for (const good of [{ factor: -0.1 }, { on: 'OPEN', off: 'CLOSED' }, { on: '0', off: '1' }, { to: 'a/set' }]) assert.deepEqual(heard(good), [], JSON.stringify(good));
for (const [field, patch] of [['factor', { factor: 0 }], ['factor', { factor: NaN }], ['on', { on: 'Off' }], ['off', { off: 'ON' }], ['on', { on: 'x'.repeat(41) }], ['to', { to: 'a/#' }]]) assert.deepEqual(heard(patch), [field], JSON.stringify(patch));
for (const stale of [-1, 1.5, 10081, NaN]) assert.deepEqual(heard({ stale }), ['stale'], String(stale));

assert.equal(topicProblems(TOPIC, 'Door')[0].said, 'The topic of "Door" is one topic of 1 to 300 characters, without + and #.');

console.log('XRules MQTT: in order.');

// ---------- OPC UA: the node of a data point, its cells and new rows, and what "Find nodes" makes of an answer

{
  const said = (patch) => nodeProblems({ ...NODE, node: 'i=2258', ...patch }).map((p) => p.field);
  for (const node of ['i=2258', 's=Counter', 'ns=2;s=Counter', 'ns=0;i=1', 'ns=3;g=09087e75-8e5e-499b-954f-f2a9603db28a', 'b=aGVsbG8=']) assert.deepEqual(said({ node }), [], node);
  for (const node of ['', 'Counter', 'ns=2', 'ns=2;', 'ns=x;i=1', 'x=1', 'i=', 'nsu=u;i=1', `s=${'x'.repeat(255)}`]) assert.deepEqual(said({ node }), ['node'], node);
  assert.deepEqual(said({ factor: 0 }), ['factor']);

  const p = { name: 'A', kind: 'number', unit: 'kW', source: {}, opcua: { ...NODE, node: 'ns=2;s=Tag1', factor: 2 } };
  assert.deepEqual([comesBy(p), blockOf('opcUa'), blockOf('mqtt')], ['opcUa', 'opcua', 'mqtt']);
  assert.equal(writable(p), false);
  assert.equal(writable({ ...p, opcua: { ...p.opcua, writable: true } }), true);
  assert.deepEqual(cellChange(p, 'writable', true).body, { name: 'A', kind: 'number', unit: 'kW', opcua: { ...p.opcua, writable: true } });
  assert.deepEqual(cellChange(p, 'holds', 'text').body, { name: 'A', kind: 'text', unit: '', opcua: { ...p.opcua, factor: 1 } });
  assert.ok(cellChange(p, 'node', 'Tag').said && editorOf(p, 'topic') === null && editorOf({ ...p, kind: 'switch' }, 'factor') === null);
  const copy = (node) => newRows({ ...p, opcua: { ...p.opcua, node, writable: true } }, [], 1).add[0].opcua;
  assert.deepEqual([copy('ns=2;s=Tag1').node, copy('ns=2;s=Tag1').writable, copy('i=9').node], ['ns=2;s=Tag2', true, 'i=10']);
  // The node that is not counted up is not written by both.
  for (const node of ['ns=2;s=Tank', 'g=09087e75-8e5e-499b-954f-f2a960300001']) assert.deepEqual([copy(node).node, copy(node).writable], [node, false]);

  const n = (node, name, folder, type, value = null) => ({ node, name, folder, type, value });
  const asked = [];
  const items = nodeItems({ nodes: [n('i=1', 'Line', true, null), n('i=2', 'Speed', true, 'number', '12'), n('i=3', 'List', false, null), n('ns=2;s=Tag1', 'A', false, 'number', '1')], cut: true }, [p], (node, at) => asked.push([node, at]));
  assert.deepEqual(items.map((i) => [i.name, !!i.kids, i.locked]), [['Line', true, undefined], ['Speed', false, undefined], ['Speed', true, undefined], ['List', false, 'Not a number, switch or text'],
    ['A', false, 'Already there'], ['Not everything is shown: the server has more than 500 here.', false, true]]);
  items[0].kids();
  nodeItems({ nodes: [n('i=1', 'Line', true, null)], cut: false }, [], (node, at) => asked.push([node, at]), items[0].id)[0].kids();
  assert.deepEqual(asked.map(([node]) => node), ['i=1', 'i=1']);
  assert.notEqual(asked[0][1], asked[1][1]); // a node under itself is another folder
  assert.deepEqual(nodeRows([n('i=2', 'a', false, 'switch'), n('i=4', ' ', false, 'text'), n('i=5', 'x'.repeat(80), false, 'number')], [p]).map((r) => [r.name, r.kind, r.opcua.node]),
    [['a 2', 'switch', 'i=2'], ['Value', 'text', 'i=4'], ['x'.repeat(60), 'number', 'i=5']]);
}

console.log('XRules OPC UA: in order.');

// ---------- SNMP: OIDs, the connector, the cells and new rows, what "Find values" makes of an answer, the node "A trap arrives"

{
  for (const good of ['1.3.6.1.2.1.1.3.0', '.1.3.6.1', '0.0', '2.999.1', Array(64).fill(1).join('.')]) assert.ok(oidOk(good), good);
  for (const wrong of ['', '1', '3.1', '1.3.', '1..3', '..1.3', '1.3.a', '1.3 6', 'sysUpTime.0', Array(65).fill(1).join('.'), `1.${'9'.repeat(254)}`]) assert.ok(!oidOk(wrong), wrong);
  const said = (patch) => snmpProblems({ ...SNMP_VALUE, oid: '1.3.6.1', ...patch }).map((p) => p.field);
  assert.deepEqual(said({}), []);
  for (const every of [0, 1.5, 3601, NaN]) assert.deepEqual(said({ every }), ['every'], String(every));
  assert.deepEqual(said({ oid: 'x', factor: 0 }), ['oid', 'factor']);
  assert.equal(snmpProblems({ ...SNMP_VALUE }, 'Load')[0].said, 'The OID of "Load" is 2 to 64 numbers with dots, the first 0, 1 or 2, such as 1.3.6.1.2.1.1.3.0.');

  const fields = (patch) => snmpConnectorProblems({ secret: { value: 'Typed-Secret-6' }, trapPort: null, ...patch }).map((p) => p.field);
  assert.deepEqual([fields({}), fields({ secret: { set: true }, trapPort: 162 })], [[], []]);
  assert.deepEqual([fields({ secret: {} }), fields({ secret: undefined }), fields({ secret: { value: 'x'.repeat(65) } })], [['community'], ['community'], ['community']]);
  for (const trapPort of [0, 65536, 1.5, NaN]) assert.deepEqual(fields({ trapPort }), ['trapPort'], String(trapPort));

  // The community is kept for the host and port it was typed for.
  const agent = { kind: 'snmp', host: 'ups.example', port: 161, version: '2c', secret: { set: true }, trapPort: 162 };
  assert.deepEqual(connectorFields({ ...agent, id: 'c', name: 'n', user: 'x', state: {} }), { host: 'ups.example', port: 161, version: '2c', secret: { set: true }, trapPort: 162 });
  assert.equal(connectorFields({ ...agent, trapPort: undefined }).trapPort, null);
  assert.equal(retype(agent, agent), false);
  assert.equal(retype(agent, { ...agent, version: '1', trapPort: null }), false);
  for (const patch of [{ host: '192.0.2.5' }, { port: 1161 }]) {
    assert.equal(retype(agent, { ...agent, ...patch }), true, JSON.stringify(patch));
    assert.equal(retype(agent, { ...agent, ...patch, secret: { value: 'Typed-Secret-6' } }), false);
  }

  const p = { name: 'A', kind: 'number', unit: 'V', source: {}, snmp: { ...SNMP_VALUE, oid: '1.3.6.1.2.1.2.2.1.8.1', factor: 0.1 } };
  assert.deepEqual([comesBy(p), blockOf('snmp'), writable(p)], ['snmp', 'snmp', false]);
  assert.deepEqual(cellChange(p, 'oid', '.1.3.6.1.4').body.snmp, { ...p.snmp, oid: '1.3.6.1.4' });
  assert.deepEqual(cellChange(p, 'holds', 'text').body, { name: 'A', kind: 'text', unit: '', snmp: { ...p.snmp, factor: 1 } });
  assert.deepEqual(editorOf(p, 'holds').options.map(([v]) => v), ['number', 'text']);
  assert.ok(cellChange(p, 'oid', 'x').said && cellChange(p, 'every', '0').said && editorOf(p, 'node') === null && editorOf({ ...p, kind: 'text' }, 'factor') === null);
  // The row of a table counts up, a single value (.0) stays and is not written twice.
  const copy = (oid) => newRows({ ...p, snmp: { ...p.snmp, oid, writable: true } }, [], 1).add[0].snmp;
  assert.deepEqual([copy('1.3.6.1.9').oid, copy('1.3.6.1.9').writable], ['1.3.6.1.10', true]);
  assert.deepEqual([copy('1.3.6.1.0').oid, copy('1.3.6.1.0').writable], ['1.3.6.1.0', false]);
  assert.equal(snmpOf({ ...SNMP_VALUE, oid: ' .1.3 ', factor: 2 }, 'text').oid, '1.3');

  const row = (oid, type, value) => ({ oid, type, value });
  const long = `1.3.6.1.4.1.${'7.'.repeat(40)}5`;
  assert.deepEqual(walkItems([row('1.3.6.1.9', 'INTEGER', '1'), row(p.snmp.oid, 'Gauge32', '2')], [p]).map((i) => [i.id, i.sub, i.locked]), [['1.3.6.1.9', '1', undefined], [p.snmp.oid, '2', 'Already there']]);
  const made = walkRows([row('1.1.1', 'Counter64', '1'), row('1.1.2', 'TimeTicks', '1'), row('1.1.3', 'OCTET STRING', 'on'), row('1.1.4', 'IpAddress', '192.0.2.1'), row(long, 'Unsigned32', '1')], [{ name: '1.1.1' }]);
  assert.deepEqual(made.map((r) => r.kind), ['number', 'number', 'text', 'text', 'number']);
  assert.equal(made[0].name, '1.1.2');
  assert.ok(made[4].name.length === 60 && long.endsWith(made[4].name.slice(1)));
  assert.deepEqual(made[2].snmp, { ...SNMP_VALUE, oid: '1.1.3' });

  const trap = (patch) => ({ kind: 'snmpTrap', connector: 'c1', oid: '', ...patch });
  assert.deepEqual(bad(trap({})), []);
  assert.deepEqual(bad(trap({ oid: '1.3.6.1.6.3.1.1.5', picks: [{ name: 'port', oid: '.1.3.6.1.2.1.2.2.1.1' }, { name: '', oid: '' }] })), []);
  assert.deepEqual(bad(trap({ oid: 'x', picks: [{ name: 'rule', oid: '1.3' }, { name: 'a', oid: '' }, { name: 'a', oid: 'x' }] })), ['oid', 'pickName:0', 'pickName:2', 'pickOid:2']);
  assert.deepEqual(bad(trap({ picks: [{ name: 'a', oid: '1' }] })), ['pickOid:0']);
  assert.deepEqual(bad(trap({ picks: Array.from({ length: 9 }, (_, i) => ({ name: `v${i}`, oid: '1.3' })) })), ['picks']);
  assert.deepEqual(pickNames([trap({ picks: [{ name: 'port', oid: '1.3' }] })]), ['port']);
  assert.deepEqual(nodeWords({ id: 'n1', ...trap({ connector: '', picks: [{ name: 'a', oid: '' }] }) }).lines.slice(0, 2), ['Choose the connector', 'Finish the values']);
  assert.deepEqual(nodeWords({ id: 'n1', ...trap({}), connectorName: 'UPS' }), { title: 'SNMP trap', lines: ['Every trap', 'UPS'], missing: false });
  assert.deepEqual(wiringLacks({ id: 'n1', ...trap({}) }, []), '');
}

console.log('XRules SNMP: in order.');

// ---------- email: the node, its connector

const mail = (patch) => ({ kind: 'email', connector: 'c1', to: ['ops@vms.example'], subject: 'Door', body: '', cameras: [], ...patch });
for (const good of ['ops@vms.example', 'a.b+c@mail', 'x'.repeat(242) + '@vms.example']) assert.ok(addressOk(good), good);
for (const bad of ['', 'ops', '@vms.example', 'ops@', 'a@b@c', 'o ps@vms.example', 'a\nb@vms.example', '{source}@vms.example', 'x'.repeat(243) + '@vms.example', 'ä@vms.example']) assert.ok(!addressOk(bad), bad);
assert.deepEqual(bad(mail({})), []);
assert.deepEqual(bad(mail({ to: [], subject: '' })), []); // what is still to be chosen is not wrong
assert.deepEqual(bad(mail({ to: ['ops@vms.example', 'ops'] })), ['to']);
assert.deepEqual(bad(mail({ to: Array(21).fill('ops@vms.example') })), ['to']);
assert.deepEqual(problems({ id: 'n1', ...mail({ to: ['{source}'], label: 'Night' }) }), [{ field: 'to', said: 'In "Night": "{source}" is not an email address.' }]);
assert.deepEqual(bad(mail({ subject: 'x'.repeat(201), body: 'é'.repeat(4097) })), ['subject', 'body']);
assert.deepEqual(bad(mail({ subject: '{nothing}', body: '{rule}' })), ['subject']);
assert.deepEqual(bad(mail({ cameras: ['a', 'b', 'c', 'event'] })), []);
assert.deepEqual(problems({ id: 'n1', ...mail({ cameras: ['a', 'b', 'c', 'd', 'event'] }) }), [{ field: 'cameras', said: 'At most 4 pictures are attached.' }]);
assert.deepEqual(wiringLacks({ id: 'n1', ...mail({}) }, []), 'Wire an event into it');
assert.deepEqual(nodeWords({ id: 'n1', ...mail({ connector: '', to: [], subject: ' ' }) }).lines, ['Choose the connector', 'Type a recipient', 'Write a subject']);
assert.deepEqual(nodeWords({ id: 'n1', ...mail({ to: ['ops@vms.example', 'a@vms.example', 'b@vms.example'], cameras: ['a', 'event'] }) }), { title: 'Send an email', lines: ['ops@vms.example and 2 more', '2 pictures'], missing: false });

assert.deepEqual(connectorProblems('192.0.2.30', 587, '', { from: 'openxclient@vms.example', fromName: '', perHour: 60 }), []);
assert.deepEqual(connectorProblems('192.0.2.30', 587, '', { from: '', fromName: 'x'.repeat(101), perHour: 1001 }).map((p) => p.field), ['from', 'fromName', 'perHour']);
for (const perHour of [0, 1.5, NaN]) assert.deepEqual(connectorProblems('192.0.2.30', 587, '', { from: 'a@vms.example', fromName: '', perHour }), [{ field: 'perHour', said: `A connector sends 1 to ${MAIL.perHour} emails an hour.` }]);

const server = { kind: 'email', host: '192.0.2.30', port: 587, security: 'starttls', anyCertificate: false, user: 'ops', secret: { set: true }, from: 'openxclient@vms.example', fromName: 'Site', perHour: 60 };
assert.deepEqual(connectorFields({ ...server, id: 'c', name: 'n', tls: true, statusTopic: 'a', state: {} }), { host: '192.0.2.30', port: 587, security: 'starttls', anyCertificate: false, user: 'ops', secret: { set: true }, from: 'openxclient@vms.example', fromName: 'Site', perHour: 60 });
assert.equal(connectorFields({ ...server, security: 'none', anyCertificate: true }).anyCertificate, false);
assert.equal(retype(server, server), false);
assert.equal(retype(server, { ...server, security: 'tls' }), false);
assert.equal(retype(server, { ...server, from: 'a@vms.example', perHour: 5 }), false);
for (const patch of [{ host: '192.0.2.31' }, { port: 465 }, { user: 'other' }, { security: 'none' }, { anyCertificate: true }]) assert.equal(retype(server, { ...server, ...patch }), true, JSON.stringify(patch));

// ---------- "Metadata arrives": paths, checks and what "Pick from recordings" makes of a packet

for (const path of ['@ObjectId', 'Appearance/Class/Type', 'Message/Message/Data/SimpleItem[Name="text"]/@Value', 'A[Name="a/b]c"]/B', 'x.y-z_1', 'a/'.repeat(15) + 'b']) assert.ok(metaPathOk(path), path);
for (const path of ['A[Name="a\nb"]', '', '/a', 'a/', 'a//b', '@a/b', 'a/@', '1a', 'a b', 'a[1]', 'a[Name=x]', 'a[Name="x"y"]', 'a/'.repeat(16) + 'b', 'a'.repeat(301)]) assert.ok(!metaPathOk(path), path);

const meta = (patch) => ({ kind: 'metadata', device: 'd', what: 'object', where: [], picks: [], fires: 'begins', ...patch });
assert.deepEqual(bad(meta({ where: [{ path: '', is: 'is', value: '' }, { path: 'a b', is: 'above', value: 'x' }] })), ['wherePath:1', 'whereValue:1']);
assert.deepEqual(bad(meta({ where: [{ path: 'a', is: 'there' }, { path: 'a', is: 'below', value: '2.5' }] })), []);
assert.deepEqual(bad(meta({ picks: [{ name: '', path: '' }, { name: 'rule', path: 'a' }, { name: 't', path: 'a//' }, { name: 't', path: 'a' }] })), ['pickName:1', 'pickPath:2', 'pickName:3']);
assert.deepEqual(bad(meta({ where: Array(5).fill({ path: 'a', is: 'there' }), picks: Array.from({ length: 9 }, (_, i) => ({ name: `v${i}`, path: 'a' })) })), ['where', 'picks']);
assert.deepEqual(bad(meta({ what: 'event', topic: 'a\nb' })), ['topic']);
assert.deepEqual(pickNames([meta({ picks: [{ name: 'plate', path: 'a' }] })]), ['plate']);

// A packet as the tree reads it, without a DOM: only localName, attributes and childNodes.
const el = (localName, attrs = {}, ...kids) => ({ nodeType: 1, localName, attributes: Object.entries(attrs).map(([name, value]) => ({ name, localName: name, prefix: null, value })),
  childNodes: kids.map((k) => (typeof k === 'string' ? { nodeType: 3, nodeValue: k } : k)) });
const packet = el('MetadataStream', {},
  el('VideoAnalytics', {}, el('Frame', { UtcTime: 'x' }, el('Object', { ObjectId: '9' }, el('Appearance', {}, el('Class', {}, el('Type', { Likelihood: '0.5' }, ' Human ')))))),
  el('Event', {}, el('NotificationMessage', {}, el('Topic', {}, ' a:B/C/Plates '), el('Message', {}, el('Message', {}, el('Data', {}, el('SimpleItem', { Name: 'text', Value: 'ABC123' })))))));
const lines = linesOf(packet);
const line1 = (name) => lines.find((l) => l.name === name);
assert.equal(line1('Frame').attrs[0].sel, null); // outside an item nothing is pressable
assert.equal(line1('Object').attrs[0].sel.path, '@ObjectId');
assert.deepEqual([line1('Type').text.value, line1('Type').text.sel.path, line1('Type').text.sel.what], ['Human', 'Appearance/Class/Type', 'object']);
assert.equal(line1('Type').attrs[0].sel.path, 'Appearance/Class/Type/@Likelihood');
const item = line1('SimpleItem').attrs[1].sel;
assert.deepEqual([item.path, item.what, item.topic], ['Message/Message/Data/SimpleItem[Name="text"]/@Value', 'event', 'a:B/C/Plates']);
assert.equal(line1('Topic').text.sel.path, 'Topic');
assert.equal(proposed(item), 'text');
assert.equal(proposed(line1('Type').text.sel), 'type');
assert.equal(proposed(line1('Type').attrs[0].sel), 'likelihood');
// Siblings of one name are told apart by Name only where they differ; a quote cannot be written.
const pair = [el('Value', { Name: 'a' }), el('Value', { Name: 'b' })];
assert.equal(segmentOf(pair[0], pair).text, 'Value[Name="a"]');
assert.equal(segmentOf(pair[0], [pair[0]]).text, 'Value');
assert.equal(segmentOf(el('SimpleItem', { Name: 'a"b' }), []).text, 'SimpleItem');
assert.equal(pathOf([{ text: 'a'.repeat(301) }]), null);
assert.deepEqual([nameFor('text', []), nameFor('text', ['text']), nameFor('1 x', []), nameFor('rule', []), nameFor('???', [])], ['text', 'text2', 'x', 'rule2', 'value']);
assert.ok(pickNameOk(nameFor('a'.repeat(40), ['a'.repeat(24)])));
assert.ok(linesOf(el('R', {}, ...Array.from({ length: 2000 }, () => el('a')))).length === LINES_AT_MOST);

// Taking a value of an object with "Human" chosen at the left adds that condition, once.
const empty = { what: 'object', topic: '', where: [], picks: [] };
const human = { what: 'object', name: 'Human' };
const first = takeValue(empty, line1('Type').attrs[0].sel, human);
assert.deepEqual(first.where, [{ path: 'Appearance/Class/Type', is: 'is', value: 'Human' }]);
assert.equal(takeValue(first, line1('Object').attrs[0].sel, human).where.length, 1);
assert.equal(takeValue(empty, line1('Type').attrs[0].sel, null).where.length, 0);
// One row alone: a condition keeps its relation, a value its name; another kind of item leaves only that row.
const typeSel = line1('Type').text.sel;
const twoRows = { what: 'object', topic: '', where: [{ path: 'a', is: 'there' }, { path: '', is: 'contains', value: '' }], picks: [{ name: 'mine', path: 'b' }, { name: '', path: '' }] };
assert.deepEqual(fillRow(twoRows, { list: 'where', at: 1 }, typeSel, 'Human').where, [{ path: 'a', is: 'there' }, { path: typeSel.path, is: 'contains', value: 'Human' }]);
assert.deepEqual(fillRow(twoRows, { list: 'where', at: 0 }, typeSel, 'Human').where[0], { path: typeSel.path, is: 'there' });
// A text a condition cannot hold leaves no value of before.
assert.equal(fillRow({ ...twoRows, where: [{ path: 'a', is: 'is', value: 'old' }] }, { list: 'where', at: 0 }, typeSel, 'x'.repeat(201)).where[0].value, '');
assert.equal(fillRow(twoRows, { list: 'picks', at: 0 }, typeSel, 'Human').picks[0].name, 'mine');
assert.deepEqual(fillRow(twoRows, { list: 'picks', at: 1 }, typeSel, 'Human').picks[1], { name: proposed(typeSel), path: typeSel.path });
assert.deepEqual(fillRow(twoRows, { list: 'picks', at: 1 }, item, 'x'), { what: 'event', topic: item.topic, where: [], picks: [{ name: proposed(item), path: item.path }] });
assert.ok(!differsItem(empty, line1('Type').text.sel) && differsItem(empty, item) && !differsItem({ what: 'event', topic: item.topic }, item));

// A node id is any word, also one every object has.
const odd = liveStatus({ nodes: [], wires: [] }, { nodes: [{ node: '__proto__', on: true }], actions: {} }, 0, { title: String, time: String });
assert.deepEqual([Object.keys(odd), odd['__proto__'].on, {}.on], [['__proto__'], true, undefined]);
assert.deepEqual(Object.keys(runStatus({ detail: { stops: [{ node: '__proto__', said: 'x' }] } })), ['__proto__']);

console.log('XRules metadata: in order.');

// ---------- "System health"

const health = (patch) => ({ id: 'n1', kind: 'health', what: 'camera', sources: [], for: 5, on: 'both', ...patch });
assert.deepEqual(bad(health({})), []);
for (const [key, most] of Object.entries({ for: 1440, below: 50, days: 3650, hours: 720 })) {
  assert.deepEqual([bad(health({ [key]: 1 })), bad(health({ [key]: most }))], [[], []], key);
  for (const wrong of [0, 1.5, most + 1]) assert.deepEqual(bad(health({ [key]: wrong })), [key], `${key} ${wrong}`);
}
assert.deepEqual(bad(health({ sources: Array(201).fill({ type: 'cameras', id: 'c' }) })), ['sources']);
assert.deepEqual(pickNames([health({})]), ['state', 'count', 'names', 'first']);
assert.deepEqual(bad(http({ url: 'http://vms.example/?n={count}' }), [health({})]), []);
// Only the fields of what is watched are sent; what both choices have stays, and sources of the same sort.
const sentOf = (n) => JSON.parse(JSON.stringify(n));
const chosenCameras = [{ type: 'cameras', id: 'c' }];
const to = (node, what) => sentOf({ ...node, ...healthPatch(node, what) });
assert.deepEqual(Object.keys(HEALTH), ['recorder', 'camera', 'storage', 'retention', 'recordings']);
assert.deepEqual(to(health({ for: 7, sources: chosenCameras }), 'recordings'), { id: 'n1', kind: 'health', what: 'recordings', sources: chosenCameras, hours: 24, on: 'both' });
assert.deepEqual(to(health({ for: 7, sources: chosenCameras }), 'storage'), { id: 'n1', kind: 'health', what: 'storage', sources: [], for: 7, below: 10, on: 'both' });
assert.deepEqual(to(health({ what: 'recordings', for: undefined, hours: 48 }), 'retention'), { id: 'n1', kind: 'health', what: 'retention', sources: [], on: 'both' });
assert.deepEqual([nodeWords(health({})), nodeWords(health({ what: 'recorder' })).lines], [{ title: 'A camera has a problem', lines: ['All cameras'], missing: false }, ['All recording servers']]);
const whom = (what, sources, sourceName) => healthWhom({ what, sources, sourceName });
const group = { type: 'cameraGroups', id: 'g' };
assert.deepEqual([whom('camera', chosenCameras, 'Gate'), whom('camera', chosenCameras), whom('camera', Array(3).fill(chosenCameras[0])), whom('camera', [group, group]), whom('camera', [group, ...chosenCameras]), whom('storage', Array(2).fill({ type: 'recordingServers', id: 'r' }))],
  ['Gate', '1 camera', '3 cameras', '2 camera groups', '2 sources', '2 recording servers']);

console.log('XRules system health: in order.');

// ---------- the help

const read = (file) => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');
const sources = Object.fromEntries(['src/xhttp.rs', 'src/api.rs', 'src/api/xrules.rs', 'src/xrules.rs', 'src/xmodbus.rs', 'src/xengine.rs', 'src/wall.rs', 'src/points.rs', 'src/xmeta.rs', 'src/connectors.rs', 'src/xmqtt.rs', 'src/xmail.rs', 'src/xhealth.rs', 'src/xsnmp.rs'].map((f) => [f, read(f)]));
// The register of a Modbus data point and the most of them, in whichever of these files the service has them.
sources.register = sources['src/xmodbus.rs'] + sources['src/points.rs'] + sources['src/connectors.rs'];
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
  acts: constant('src/xrules.rs', 'ACTS_AT_MOST'), waiting: constant('src/xrules.rs', 'WAITING_AT_MOST'), conditions: constant('src/xrules.rs', 'CONDITIONS_AT_MOST'), certificateDays: constant('src/xrules.rs', 'CERTIFICATE_DAYS_MOST'), joined: constant('src/xrules.rs', 'JOINED_AT_MOST'),
  timeEvery: rust('src/xrules.rs', /if !\(1\.\.=(\d+)\)\.contains\(every\)/),
  timeSecondsLeast: rust('src/xrules.rs', /!\((\d+)\.\.=\d+\)\.contains\(seconds\)/), timeSecondsMost: rust('src/xrules.rs', /!\(\d+\.\.=(\d+)\)\.contains\(seconds\)/),
  within: rust('src/xrules.rs', /Kind::Order \{ within \} => seconds\(\*within, 1, ([\d_]+),/),
  once: rust('src/xrules.rs', /seconds\(\*in_s, 1, ([\d_]+),/),
  quiet: rust('src/xrules.rs', /Kind::Quiet \{ for_s \} => seconds\(\*for_s, 1, ([\d_]+),/),
  wait: rust('src/xrules.rs', /seconds\(\*for_s, 1, ([\d_]+),/),
  recordFor: rust('src/xrules.rs', /for_s\.map_or\(Ok\(\(\)\), \|s\| seconds\(s, 1, ([\d_]+),/),
  around: rust('src/xrules.rs', /seconds\(\*before, 0, ([\d_]+),/),
  modbusEvery: rust('register', /\(1\.\.=(\d+)\)\.contains\(&self\.every\)/),
  mqttStale: rust('src/xmqtt.rs', /self\.stale > ([\d_]+)/),
  snmpEvery: rust('src/xsnmp.rs', /\(1\.\.=(\d+)\)\.contains\(&self\.every\)/),
  devicePoints: constant('register', 'CONNECTOR_POINTS_AT_MOST'),
  connectors: constant('src/connectors.rs', 'AT_MOST_OF_A_KIND'),
  mqttTopic: constant('src/xmqtt.rs', 'TOPIC_AT_MOST'), mqttPacketKb: constant('src/xmqtt.rs', 'PACKET_AT_MOST') / 1024, listened: constant('src/xengine.rs', 'LISTENED_AT_MOST'),
  wallCameras: constant('src/wall.rs', 'CAMERAS_AT_MOST'), wallSources: constant('src/wall.rs', 'SOURCES_AT_MOST'),
  wallCell: rust('src/wall.rs', /!\(1\.\.=(\d+)\)\.contains\(&c\)/),
  forLeast: constant('src/wall.rs', 'FOR_LEAST'), forMost: constant('src/wall.rs', 'FOR_MOST'),
  shownEvery: rust('src/wall.rs', /const ONCE_PER: Duration = Duration::from_secs\((\d+)\);/),
  metaWhere: constant('src/xmeta.rs', 'WHERE_AT_MOST'), metaPath: constant('src/xmeta.rs', 'PATH_AT_MOST'), metaSteps: constant('src/xmeta.rs', 'STEPS_AT_MOST'),
  metaValue: constant('src/xmeta.rs', 'VALUE_AT_MOST'), metaGapMs: constant('src/xmeta.rs', 'GAP_MS'), metaTopic: constant('src/xmeta.rs', 'TOPIC_AT_MOST'), metaDevices: constant('src/xengine.rs', 'FOLLOWED_AT_MOST'),
  points: constant('src/points.rs', 'POINTS_AT_MOST'), text: constant('src/points.rs', 'TEXT_MOST'),
  recipients: constant('src/xmail.rs', 'TO_AT_MOST'), subject: constant('src/xmail.rs', 'SUBJECT_AT_MOST'), pictures: constant('src/xmail.rs', 'CAMERAS_AT_MOST'),
  mailsAnHour: constant('src/connectors.rs', 'PER_HOUR_AT_MOST'),
};
assert.deepEqual(N, service);
// So are those of an OID and a community of SNMP.
assert.deepEqual(SNMP, { numbers: constant('src/xsnmp.rs', 'OID_ARCS_AT_MOST'), oid: constant('src/xsnmp.rs', 'OID_CHARS_AT_MOST'), community: constant('src/xsnmp.rs', 'COMMUNITY_AT_MOST') });
// The most of "System health" are the service's.
assert.deepEqual(HEALTH_MOST, { sources: constant('src/xhealth.rs', 'SOURCES_AT_MOST'), for: constant('src/xhealth.rs', 'MINUTES_MOST'), below: constant('src/xhealth.rs', 'BELOW_MOST'), days: constant('src/xhealth.rs', 'DAYS_MOST'), hours: constant('src/xhealth.rs', 'HOURS_MOST') });
// A new register of the page is one of the service: the same fields, the same seconds.
const struct = /struct Register \{([\s\S]*?)\n\}/.exec(sources.register);
assert.ok(struct, 'no struct Register');
assert.deepEqual([...struct[1].matchAll(/^\s*pub (\w+):/gm)].map((m) => (m[1] === 'value_type' ? 'type' : m[1])).sort(), Object.keys(REGISTER).sort());
assert.equal(rust('register', /impl Default for Register \{[\s\S]*?\bevery: (\d+)/), REGISTER.every);
assert.deepEqual(MQTT, { topic: N.mqttTopic, stale: N.mqttStale, word: constant('src/xmqtt.rs', 'WORD_AT_MOST') });
assert.deepEqual(MAIL, { to: N.recipients, subject: N.subject, pictures: N.pictures, address: constant('src/xmail.rs', 'ADDRESS_AT_MOST'), fromName: constant('src/connectors.rs', 'FROM_NAME_AT_MOST'), perHour: N.mailsAnHour });
// And a new topic of a data point: the same fields, "paths" only of an object.
const topicStruct = /struct Topic \{([\s\S]*?)\n\}/.exec(sources['src/xmqtt.rs']);
assert.ok(topicStruct, 'no struct Topic');
assert.deepEqual([...topicStruct[1].matchAll(/^\s*pub (\w+):/gm)].map((m) => m[1]).sort(), [...Object.keys(TOPIC), 'paths'].sort());
assert.deepEqual(META, { where: N.metaWhere, path: N.metaPath, steps: N.metaSteps, value: N.metaValue, picks: N.picks, topic: N.metaTopic });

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


// ---------- what the page shares: a list read from the service (state.js) and the socket that opens again (api.js)

{
  const { readStore, resetAll } = await import('../web/js/state.js');
  const { listenSocket } = await import('../web/js/api.js');

  const answers = [];
  const store = readStore(() => new Promise((ok, no) => answers.push({ ok, no })), { take: (r) => r.items, onlyChanged: true });
  let heardStore = 0;
  store.when(() => { heardStore += 1; });
  assert.ok(store.missing);
  const firstRead = store.load();
  const secondRead = store.load();
  assert.ok(!store.missing);
  answers[1].ok({ items: ['new'] });
  answers[0].ok({ items: ['old'] });
  await Promise.all([firstRead, secondRead]);
  assert.deepEqual([store.value, heardStore], [['new'], 1], 'the last reading started counts');
  const sameRead = store.load();
  answers[2].ok({ items: ['new'] });
  await sameRead;
  assert.equal(heardStore, 1, 'nothing changed, nothing said');
  const badRead = store.load();
  answers[3].no(new Error('not now'));
  await badRead;
  assert.deepEqual([store.value, store.error, heardStore], [['new'], 'not now', 2], 'what was read stays after a failure');
  const lateRead = store.load();
  store.put(['put']);
  answers[4].ok({ items: ['older'] });
  await lateRead;
  assert.deepEqual(store.value, ['put']);
  assert.ok(!store.missing);
  const afterRead = store.load();
  resetAll();
  answers[5].ok({ items: ['theirs'] });
  await afterRead;
  assert.ok(store.value === null && store.error === '' && store.missing, 'forgotten, and nothing lands afterwards');

  const sockets = [];
  const delays = [];
  const real = { setTimeout: globalThis.setTimeout, clearTimeout: globalThis.clearTimeout, WebSocket: globalThis.WebSocket };
  globalThis.document = { baseURI: 'https://vms.example/' };
  globalThis.WebSocket = class { constructor(url) { this.url = String(url); this.readyState = 0; this.sent = []; sockets.push(this); } send(x) { this.sent.push(x); } close() {} };
  globalThis.setTimeout = (fn, ms) => { delays.push({ fn, ms }); return delays.length; };
  globalThis.clearTimeout = () => {};
  const opened = [];
  const words = [];
  const link = listenSocket('wall', { open: (again) => opened.push(again), word: (w) => words.push(w) });
  link.connect();
  assert.deepEqual([sockets.length, sockets[0].url], [1, 'wss://vms.example/api/wall']);
  sockets[0].readyState = 1;
  sockets[0].onopen();
  sockets[0].onmessage({ data: '{"a":1}' });
  sockets[0].onmessage({ data: 'no json' });
  link.send({ b: 2 });
  assert.deepEqual([opened, words, sockets[0].sent], [[false], [{ a: 1 }], ['{"b":2}']]);
  sockets[0].onclose({ code: 1006 });
  link.connect(); // waited for: not opened beside the wait
  assert.equal(sockets.length, 1);
  assert.ok(delays[0].ms >= 1500 && delays[0].ms <= 2500);
  delays[0].fn();
  sockets[1].onclose({ code: 1006 });
  assert.ok(delays[1].ms >= 3000 && delays[1].ms <= 5000, 'the wait doubles');
  delays[1].fn();
  sockets[2].onopen();
  assert.deepEqual(opened, [false, true], 'after a break');
  sockets[2].onclose({ code: 4401 });
  assert.equal(delays.length, 2, 'not tried again when the session is over');
  link.connect();
  link.close();
  delays.length = 0;
  sockets[3].onclose({ code: 1006 });
  link.connect();
  assert.deepEqual([delays.length, sockets.length], [0, 4], 'closed for good');
  Object.assign(globalThis, real);
  delete globalThis.document;
}

console.log('Shared list store and socket: in order.');
