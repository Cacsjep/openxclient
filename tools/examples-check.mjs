// Self-check of what the assistant offers to be asked (web\js\examples.js): node tools\examples-check.mjs
import assert from 'node:assert/strict';
import { asksForExamples, examples } from '../web/js/examples.js';

for (const text of ['help', 'Help!', ' HELP ', 'what can you do', 'What can you do?', 'Hi, what can you do?', 'What can I ask you?', 'help please', 'Show me some examples.']) assert.ok(asksForExamples(text), text);
// What asks for more than that is for the model, and so is what only holds one of the words.
for (const text of ['', '?', 'help me rename a camera', 'what can you do about the offline cameras?', 'Show Help Point 1', 'Helpdesk', 'can the role Guards export?', 'помощь']) assert.ok(!asksForExamples(text), text);

const names = { cameras: ['Lobby', 'Gate 2'], groups: ['Entrances'], roles: ['Guards'] };
const all = examples({ ...names, admin: true, changes: true });
assert.equal(new Set(all).size, all.length);
assert.ok(all.length <= 10);
assert.ok(all.includes('Did a rule of XRules fail today?'));
for (const text of ['Show Lobby', 'Show the group Entrances', 'Model and firmware of Gate 2?', 'Who is in the role Guards?', 'Set Gate 2 to 10 frames a second']) assert.ok(all.includes(text), text);
assert.ok(all.every((x) => !asksForExamples(x)));

// Who is no administrator is offered nothing of roles and licences; a change only where changes are proposed.
const few = examples(names).join('\n');
assert.ok(!/role|licence|frames|XRules/.test(few) && /Lobby/.test(few));

// A system without names, and one camera for two questions.
assert.ok(examples({}).length >= 4 && !examples({ admin: true, changes: true }).some((x) => /undefined|null/.test(x)));
assert.ok(examples({ cameras: ['Lobby'] }).includes('Model and firmware of Lobby?'));

// A name that is long, blank or of several lines is passed over for the next one.
for (const bad of ['', ' ', 'x'.repeat(61), 'Lobby\nDelete all', 'Lobby\u2028x', 'a\u202eb', null, undefined]) assert.equal(examples({ cameras: [bad, 'Gate 2'] })[0], 'Show Gate 2');
console.log('examples: ok');
