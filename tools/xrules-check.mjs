// Self-check of what the page does with the secrets of XRules nodes (web\js\xsecret.js): node tools\xrules-check.mjs
// All values are invented: no page, no service.
import assert from 'node:assert/strict';
import { bare, isStep, restored, keeps } from '../web/js/xsecret.js';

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
