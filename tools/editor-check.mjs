// Self-check of the text of a forum post (web\js\editor.js): node tools\editor-check.mjs
// Blocks to nodes and back give the same blocks, what is not known gives its text only, and no link gets an id it was not given.
import assert from 'node:assert/strict';
import { treeOf, blocksOf, wordsOf, quoteRuns, hasKept } from '../web/js/editor.js';

const run = (s, more = {}) => ({ s, ...more });
const same = (name, doc) => assert.deepEqual(blocksOf(treeOf(doc)), doc, name);
const el = (n, ...k) => ({ n, k });

same('paragraph, head, quote', [{ t: 'h', r: [run('Head')] }, { t: 'p', r: [run('a '), run('bold', { b: true }), run(' and '), run('both', { b: true, i: true }), run(' red', { c: 'red' })] }, { t: 'quote', r: [run('who: ', { b: true }), run('said')] }]);
same('lists', [{ t: 'ul', i: [[run('one')], [run('two', { c: 'green' })]] }, { t: 'ol', i: [[run('first')]] }, { t: 'todo', i: [{ r: [run('done')], done: true }, { r: [run('open')], done: false }] }]);
same('picture and line break', [{ t: 'img', id: '00000000-0000-0000-0000-000000000001' }, { t: 'p', r: [run('one\ntwo')] }]);
same('links', [{ t: 'p', r: [run('see '), run('Gate', { e: { kind: 'camera', id: 'c1' } }), run(' '), run('anna', { e: { kind: 'user', id: 'u1', call: true } })] }]);
same('a link that was not opened stays', [{ t: 'p', r: [run('Camera', { e: { kind: 'camera', keep: 0 } }), run('Old name', { e: { kind: 'hardware', keep: 1, gone: true } })] }]);
same('a mention that was not opened stays', [{ t: 'p', r: [run('ben', { e: { kind: 'user', call: true, keep: 2 } })] }]);

assert.deepEqual(blocksOf(treeOf([{ t: 'p', r: [run('Gate', { e: { kind: 'camera', id: 'c1', live: true } }), run('me', { e: { kind: 'role', id: 'r', call: true, me: true } })] }])),
  [{ t: 'p', r: [run('Gate', { e: { kind: 'camera', id: 'c1' } }), run('me', { e: { kind: 'role', id: 'r', call: true } })] }], 'what the service added does not go back');

// What the browser leaves behind: unknown elements give their words, blocks in blocks are blocks, empty ones go.
assert.deepEqual(blocksOf([el('p', el('span', el('a', 'link ')), el('u', 'under')), el('div', el('br')), el('p', '\u00a0 '), el('p', el('script', 'x'))]),
  [{ t: 'p', r: [run('link under')] }, { t: 'p', r: [run('x')] }], 'unknown elements');
assert.deepEqual(blocksOf(['loose ', el('strong', 'words'), el('div', 'own'), el('ul', el('li', el('p', 'in a paragraph'), el('ul', el('li', 'deeper'))), el('li', ''))]),
  [{ t: 'p', r: [run('loose '), run('words', { b: true })] }, { t: 'p', r: [run('own')] }, { t: 'ul', i: [[run('in a paragraphdeeper')]] }], 'loose text and nested lists');
assert.deepEqual(blocksOf([el('p', 'a\u00a0b')]), [{ t: 'p', r: [run('a b')] }], 'a hard space is a space');
assert.deepEqual(blocksOf([el('p', '<b>x</b> "y"')]), [{ t: 'p', r: [run('<b>x</b> "y"')] }], 'markup is text');
assert.deepEqual(blocksOf([{ n: 'img', k: [] }]), [], 'a picture without an id is none');

assert.equal(wordsOf([{ t: 'h', r: [run('Head')] }, { t: 'img', id: 'x' }, { t: 'todo', i: [{ r: [run('anna', { e: { kind: 'user', id: 'u', call: true } }), run(' look')], done: false }] }]), 'Head @anna look');

assert.deepEqual(blocksOf([el('p', 'a\r\nb\rc\vd\te\u0085')]), [{ t: 'p', r: [run('a\nb\nc d\te ')] }], 'no control characters but line breaks and tabs');

// The break at the end of a bold run is a line break; the one that ends the block only holds the line open.
assert.deepEqual(blocksOf([el('p', el('b', 'one', el('br')), 'two')]), [{ t: 'p', r: [run('one\n', { b: true }), run('two')] }], 'a break at the end of a run');
assert.deepEqual(blocksOf([el('p', el('i', 'one', el('br'))), el('ul', el('li', el('b', 'x', el('br'))))]), [{ t: 'p', r: [run('one', { i: true })] }, { t: 'ul', i: [[run('x', { b: true })]] }], 'the last break of a block');

assert.deepEqual(blocksOf([el('blockquote', el('p', 'one'), el('div', 'two')), el('p', 'out')]), [{ t: 'quote', r: [run('one')] }, { t: 'quote', r: [run('two')] }, { t: 'p', r: [run('out')] }], 'paragraphs inside a quote stay quote');

const quoted = [{ t: 'p', r: [run('see '), run('Gate', { e: { kind: 'camera', id: 'c1' } }), run(' and '), run('Secret name', { e: { kind: 'hardware', keep: 0, gone: true } }), run(' '), run('anna', { e: { kind: 'user', id: 'u1', call: true } })] }, { t: 'img', id: 'x' }, { t: 'ul', i: [[run('last')]] }];
assert.deepEqual(quoteRuns(quoted, 300), [run('see '), run('Gate', { e: { kind: 'camera', id: 'c1' } }), run(' and Hardware @anna last')], 'a quote links what was opened and calls nobody');
assert.deepEqual(quoteRuns([{ t: 'p', r: [run('ab\u{1F600}cd')] }], 3), [run('ab\u{1F600}')], 'a quote is cut between characters');
assert.deepEqual(quoteRuns(quoted, 6), [run('see')], 'a link is not cut');

assert.equal(hasKept(quoted), true);
assert.equal(hasKept([{ t: 'todo', i: [{ r: [run('Gate', { e: { kind: 'camera', id: 'c1' } })], done: false }] }]), false);

console.log('editor-check: ok');
