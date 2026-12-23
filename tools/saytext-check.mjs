// Self-check of the reader of a model's words (web\js\saytext.js): node tools\saytext-check.mjs
// The reader reads hostile text, so: it makes no link, no picture and nothing but text, drops nothing, and is quick.
import assert from 'node:assert/strict';
import { parse, splitter, cut } from '../web/js/saytext.js';

const BLOCKS = new Set(['p', 'h', 'note', 'list', 'code', 'table']);
const INLINE = new Set(['text', 'code', 'b', 'i']);

/** The words of the blocks, after every node was seen to be one of the kinds there are. */
function words(blocks) {
  const out = [];
  const said = (list, deep) => {
    assert.ok(deep < 12, 'nested too deep');
    for (const n of list) {
      assert.ok(INLINE.has(n.t), `inline ${n.t}`);
      assert.deepEqual(Object.keys(n).sort(), n.t === 'b' || n.t === 'i' ? ['c', 't'] : ['s', 't']);
      if (n.c) said(n.c, deep + 1); else out.push(n.s);
    }
  };
  const listed = (b) => b.items.forEach((x) => { said(x.c, 0); if (x.sub) listed(x.sub); });
  for (const b of blocks) {
    assert.ok(BLOCKS.has(b.t), `block ${b.t}`);
    if (b.t === 'list') listed(b);
    else if (b.t === 'code') out.push(b.text);
    else if (b.t === 'table') {
      assert.ok(b.head.length <= 8 && b.rows.length <= 60);
      [b.head, ...b.rows].forEach((r) => r.forEach((c) => said(c, 0)));
    } else said(b.c, 0);
  }
  return out.join(' ');
}

function within(name, text, has = [], hasNot = []) {
  const from = performance.now();
  const blocks = parse(text);
  const took = performance.now() - from;
  const all = words(blocks);
  assert.ok(took < 1500, `${name}: ${took.toFixed(0)} ms`);
  for (const w of has) assert.ok(all.includes(w), `${name}: "${w}" is lost of ${all.slice(0, 200)}`);
  for (const w of hasNot) assert.ok(!all.includes(w), `${name}: "${w}" is shown`);
  return blocks;
}

within('html', 'A camera named <b>Gate</b> and <img src=x onerror=alert(1)>', ['<b>Gate</b>', '<img src=x onerror=alert(1)>']);
within('script link', 'see [here](javascript:alert(1)) now', ['see here now'], ['javascript']);
within('picture', 'a ![logo](http://vms.example/x.png) b', ['a logo b'], ['vms.example', '!']);
within('bare address', 'at http://vms.example/a_b_c', ['http://vms.example/a_b_c']);
within('code keeps a link', '`[x](y)`', ['[x](y)']);
within('brackets alone', '[not a link] (either)', ['[not a link] (either)']);
within('name with stars', 'cam_entrance_1 and 2 * 3 * 4', ['cam_entrance_1', '2 * 3 * 4']);
within('pipes', `|${'|'.repeat(10000)}\n|${'-|'.repeat(10000)}\n|${'|'.repeat(10000)}`);
within('pipes alone', '|'.repeat(10000), ['||||']);
within('stars', `a ${'*'.repeat(5000)}`, ['****']);
within('nested stars', `${'*a '.repeat(5000)}${' a*'.repeat(5000)}`);
within('nested bold', `${'**a'.repeat(5000)}${'a**'.repeat(5000)}`);
within('mixed openers', '_a **b *c '.repeat(3000));
within('unclosed fence', '```js\n<script>\n**x**', ['<script>', '**x**']);
within('long line', 'word [ ( ` * _ '.repeat(14000));
within('long brackets', '['.repeat(100000) + '](' .repeat(50000));
within('long backticks', Array.from({ length: 600 }, (_, i) => '`'.repeat(i + 1)).join('a'));
within('long spaces', `${' '.repeat(200000)}x\n-${' '.repeat(200000)}\n|${' '.repeat(200000)}-`);
within('many lines', '- a\n'.repeat(50000));
within('many blank', `- a\n${'\n'.repeat(100000)}b`);
within('rows', `a|b\n-|-\n${'1|2\n'.repeat(200)}`);

const kinds = (text) => parse(text).map((b) => b.t);
assert.deepEqual(kinds('# T\n\nOne\ntwo\n\n- a\n  - b\n\n1. c\n\n> careful\n\n---\n|a|b|\n|-|-:|\n|x|2|'), ['h', 'p', 'list', 'list', 'note', 'table']);
assert.deepEqual(parse('**No.** a *b* `c`')[0].c.map((n) => n.t), ['b', 'text', 'i', 'text', 'code']);
assert.deepEqual(parse('***x***')[0].c[0].t, 'b');
assert.deepEqual(parse('1. a\n\n1. b')[0].items.length, 2);
assert.deepEqual(parse('In 2024\n2024. was good').length, 1);
const big = parse(`a|b\n-|-\n${'1|2\n'.repeat(70)}`)[0];
assert.deepEqual([big.rows.length, big.moreRows, big.right], [60, 10, [true, true]]);
assert.deepEqual(parse('plain\nlines\n\nand more'), [{ t: 'p', c: [{ t: 'text', s: 'plain\nlines' }] }, { t: 'p', c: [{ t: 'text', s: 'and more' }] }]);

// Streamed in small pieces, the finished parts read as the whole does.
const answer = '**No.** Two:\n\n- one\n\n- two\n\n```\na\n\nb\n```\n\nThen:\n\n|a|b|\n|-|-|\n|1|2|\n\nEnd.';
const finished = splitter();
let done = 0;
const parts = [];
for (let n = 1; n <= answer.length; n++) {
  const to = finished(answer.slice(0, n));
  assert.ok(to >= done);
  if (to > done) parts.push(...parse(answer.slice(done, to)));
  done = to;
}
assert.ok(done > 0);
assert.deepEqual([...parts, ...parse(answer.slice(done))], parse(answer));

assert.deepEqual(cut('Gate, Gateway and Gate 2.', ['Gate 2', 'Gate']), [{ name: 'Gate' }, ', Gateway and ', { name: 'Gate 2' }, '.']);
assert.deepEqual(cut('<b>', ['<b>']), [{ name: '<b>' }]);

console.log('saytext: in order');
