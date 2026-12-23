// A model's words, set as chat programs set them (conventions 4.5.8). A small, fixed part of Markdown is read here;
// everything else stays the characters it is. It reads hostile text (a name of a camera that tries to break out), so:
// there is no link, no picture and no HTML among the blocks it can make, every piece reaches the page as text (h()),
// nothing is thrown, and the time is linear in the length (no regular expression that can run long, nesting capped).
// `parse`, `splitter` and `cut` touch no page: tools\saytext-check.mjs runs them with node.
//
//   parse(text)               text -> blocks
//   splitter()                -> (text so far) -> how much of it is finished and will read the same from now on
//   build(blocks, h)          blocks -> elements
//   cut(text, names)          a text in pieces, those that are one of the names marked
//   chips(root, names, make)  replaces the names in the texts below `root` by make(name)
//
// Blocks: { t: 'p' | 'h' | 'note', c }, { t: 'list', ordered, start, items: [{ c, sub }] }, { t: 'code', text },
// { t: 'table', head, rows, right, moreRows, moreCols }. Inline (`c`): { t: 'text' | 'code', s }, { t: 'b' | 'i', c }.

const COLUMNS = 8;
const ROWS = 60;
const DEEP = 8; // openers of bold and italic waiting at once, so the deepest nesting too

const WORD = /[\p{L}\p{N}_]/u;
const word = (ch) => ch !== undefined && ch !== '' && WORD.test(ch);
const space = (ch) => ch === undefined || ch === '' || ch === ' ' || ch === '\t' || ch === '\n';

// ---------- inline

/** Where the code spans are: start -> { from, to, end } (of the content, and behind the closing run). */
function codeSpans(s) {
  const runs = [];
  const byLength = new Map();
  for (let i = s.indexOf('`'); i >= 0; i = s.indexOf('`', i)) {
    let n = 1;
    while (s[i + n] === '`') n++;
    if (!byLength.has(n)) byLength.set(n, { list: [], next: 0 });
    byLength.get(n).list.push(i);
    runs.push([i, n]);
    i += n;
  }
  const spans = new Map();
  let free = 0;
  for (const [i, n] of runs) {
    if (i < free) continue;
    const same = byLength.get(n);
    while (same.next < same.list.length && same.list[same.next] <= i) same.next++;
    if (same.next >= same.list.length) continue;
    const close = same.list[same.next];
    spans.set(i, { from: i + n, to: close, end: close + n });
    free = close + n;
  }
  return spans;
}

/** What of links and pictures is left out: position -> where to go on. Their words stay. */
function linkMarks(s, spans) {
  const squares = [];
  const rounds = [];
  const pairs = []; // [ '[', ']' ]
  const closes = new Map(); // '(' -> ')'
  for (let i = 0; i < s.length; i++) {
    const span = spans.get(i);
    if (span) { i = span.end - 1; continue; }
    const ch = s[i];
    if (ch === '[') squares.push(i);
    else if (ch === ']') { if (squares.length) pairs.push([squares.pop(), i]); }
    else if (ch === '(') rounds.push(i);
    else if (ch === ')') { if (rounds.length) closes.set(rounds.pop(), i); }
    else if (ch === '\n') rounds.length = 0; // an address has one line
  }
  const marks = new Map();
  for (const [open, close] of pairs) {
    const end = s[close + 1] === '(' ? closes.get(close + 1) : undefined;
    if (end === undefined) continue;
    const picture = s[open - 1] === '!';
    marks.set(picture ? open - 1 : open, open + 1);
    marks.set(close, end + 1);
  }
  return marks;
}

function inline(s) {
  const spans = codeSpans(s);
  const marks = linkMarks(s, spans);
  const out = [];
  const open = []; // { mark, at } : at = its place in `out`
  let plain = 0; // from here on not yet in `out`
  const flush = (to) => { if (to > plain) out.push({ t: 'text', s: s.slice(plain, to) }); };
  let i = 0;
  while (i < s.length) {
    const mark = marks.get(i);
    if (mark !== undefined) { flush(i); i = plain = mark; continue; }
    const span = spans.get(i);
    if (span) {
      flush(i);
      let code = s.slice(span.from, span.to).replaceAll('\n', ' ');
      if (code.length > 2 && code.startsWith(' ') && code.endsWith(' ')) code = code.slice(1, -1);
      out.push({ t: 'code', s: code });
      i = plain = span.end;
      continue;
    }
    const ch = s[i];
    if (ch === '\\' && '*_`[]()#|>\\-!.'.includes(s[i + 1] || ' ')) { flush(i); plain = i + 1; i += 2; continue; }
    if (ch === '`') { while (s[i] === '`') i++; continue; }
    if (ch !== '*' && ch !== '_') { i++; continue; }
    let n = 1;
    while (s[i + n] === ch) n++;
    if (n > 3) { i += n; continue; }
    const before = s[i - 1];
    const after = s[i + n];
    // `_` inside a word is part of a name.
    const canClose = !space(before) && !(ch === '_' && word(after));
    const canOpen = !space(after) && !(ch === '_' && word(before));
    let at = i;
    let left = n;
    while (left) {
      const top = open[open.length - 1];
      let k = -1;
      if (canClose) {
        if (top && top.mark[0] === ch && top.mark.length <= left) k = open.length - 1;
        else for (let j = open.length - 1; j >= 0; j--) if (open[j].mark[0] === ch && open[j].mark.length <= left) { k = j; break; }
      }
      // A closer with nothing between it and its opener closes nothing.
      if (k >= 0 && (at > plain || out.length > open[k].at + 1)) {
        flush(at);
        const from = open[k];
        const inside = out.splice(from.at);
        inside.shift(); // the opener's own characters
        out.push({ t: from.mark.length === 2 ? 'b' : 'i', c: joined(inside) });
        open.length = k;
        at += from.mark.length;
        left -= from.mark.length;
        plain = at;
        continue;
      }
      const take = left >= 2 ? 2 : 1;
      if (canOpen && open.length < DEEP) {
        flush(at);
        open.push({ mark: ch.repeat(take), at: out.length });
        out.push({ t: 'text', s: ch.repeat(take) });
        plain = at + take;
      }
      at += take;
      left -= take;
    }
    i += n;
  }
  flush(s.length);
  return joined(out);
}

/** Texts beside each other as one. */
function joined(list) {
  const out = [];
  let run = [];
  const end = () => { if (run.length) out.push({ t: 'text', s: run.join('') }); run = []; };
  for (const node of list) {
    if (node.t === 'text') run.push(node.s);
    else { end(); out.push(node); }
  }
  end();
  return out;
}

// ---------- blocks

/** The indent and the marker of a list item, or null. */
const itemOf = (line) => /^([ \t]*)([-*]|(\d{1,9})\.)(?:[ \t]+|$)/.exec(line);
const headingOf = (line) => /^ {0,3}#{1,3}[ \t]+/.exec(line);
const fenceOf = (line) => /^[ \t]*(```|~~~)/.exec(line)?.[1] || null;

function ruleLine(line) {
  const t = line.replaceAll(' ', '').replaceAll('\t', '');
  if (t.length < 3 || !'-*_'.includes(t[0])) return false;
  for (const ch of t) if (ch !== t[0]) return false;
  return true;
}

/** The cells of a table's line; `\|` is a bar in a cell. */
function cells(line) {
  const t = line.trim();
  const out = [];
  let cell = '';
  let from = 0;
  for (let i = 0; i < t.length; i++) {
    if (t[i] === '\\' && t[i + 1] === '|') { cell += `${t.slice(from, i)}|`; i++; from = i + 1; }
    else if (t[i] === '|') { out.push((cell + t.slice(from, i)).trim()); cell = ''; from = i + 1; }
  }
  out.push((cell + t.slice(from)).trim());
  if (t.startsWith('|')) out.shift();
  if (t.endsWith('|') && !t.endsWith('\\|') && out.length) out.pop();
  return out;
}

const delimiters = (line) => {
  if (line === undefined || !line.includes('-') || !line.includes('|')) return null;
  const list = cells(line);
  return list.length && list.every((c) => /^:?-+:?$/.test(c)) ? list : null;
};
const tableAt = (lines, i) => lines[i].includes('|') && !!delimiters(lines[i + 1]);

const startsBlock = (lines, i) => {
  const line = lines[i];
  const item = itemOf(line);
  return !!fenceOf(line) || !!headingOf(line) || ruleLine(line) || line.startsWith('>') || (!!item && (!item[3] || item[3] === '1')) || tableAt(lines, i);
};

function table(lines, i) {
  const head = cells(lines[i]);
  const ends = delimiters(lines[i + 1]);
  const body = [];
  let moreRows = 0;
  let wide = head.length;
  let at = i + 2;
  for (; at < lines.length && lines[at].includes('|') && lines[at].trim(); at++) {
    const row = cells(lines[at]);
    wide = Math.max(wide, row.length);
    if (body.length < ROWS) body.push(row.slice(0, COLUMNS));
    else moreRows++;
  }
  const columns = Math.max(1, Math.min(COLUMNS, wide));
  const fill = (row) => Array.from({ length: columns }, (_, c) => row[c] || '');
  const rows = body.map(fill);
  // To the right: where the model said so, or a column of numbers.
  const right = fill(head).map((_, c) => !!ends[c]?.endsWith(':') && !ends[c].startsWith(':')
    || (rows.some((r) => r[c]) && rows.every((r) => !r[c] || /^[+-]?\d[\d.,]{0,20} ?%?$/.test(r[c]))));
  return { at, block: { t: 'table', head: fill(head).map(inline), rows: rows.map((r) => r.map(inline)), right, moreRows, moreCols: Math.max(0, wide - columns) } };
}

function list(lines, i) {
  const first = itemOf(lines[i]);
  const block = { t: 'list', ordered: !!first[3], start: Number(first[3] || 1), items: [] };
  let last = null; // the item being read, of either level
  let at = i;
  while (at < lines.length) {
    const line = lines[at];
    if (!line.trim()) {
      // A blank line between two items, or before an indented line, does not end the list.
      let next = at + 1;
      while (next < lines.length && !lines[next].trim()) next++;
      if (next < lines.length && (itemOf(lines[next]) || /^(\t| {2})/.test(lines[next])) && !ruleLine(lines[next])) { at = next; continue; }
      break;
    }
    const item = ruleLine(line) ? null : itemOf(line);
    if (item) {
      const nested = item[1].length >= 2 && block.items.length > 0;
      const ordered = !!item[3];
      if (!nested && ordered !== block.ordered) break;
      const made = { text: [line.slice(item[0].length)] };
      if (nested) {
        const parent = block.items[block.items.length - 1];
        parent.sub ??= { ordered, start: Number(item[3] || 1), items: [] };
        parent.sub.items.push(made);
      } else block.items.push(made);
      last = made;
    } else if (/^(\t| {2})/.test(line) && !fenceOf(line)) last.text.push(line.trim());
    else break;
    at++;
  }
  const done = (item) => ({ c: inline(item.text.join('\n')), sub: item.sub ? { ...item.sub, items: item.sub.items.map(done) } : null });
  block.items = block.items.map(done);
  return { at, block };
}

/** The blocks of a whole text. What fits nowhere is a paragraph: nothing is dropped. */
export function parse(text) {
  const lines = String(text ?? '').replace(/\r\n?/g, '\n').split('\n');
  const out = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const fence = fenceOf(line);
    if (!line.trim()) i++;
    else if (fence) {
      // The language named behind the fence is not shown; a fence never closed holds the rest.
      let end = i + 1;
      while (end < lines.length && !lines[end].trim().startsWith(fence)) end++;
      out.push({ t: 'code', text: lines.slice(i + 1, end).join('\n') });
      i = end + 1;
    } else if (headingOf(line)) {
      out.push({ t: 'h', c: inline(line.slice(headingOf(line)[0].length).trim()) });
      i++;
    } else if (ruleLine(line)) i++;
    else if (line.startsWith('>')) {
      const said = [];
      for (; i < lines.length && lines[i].startsWith('>'); i++) said.push(lines[i].slice(lines[i][1] === ' ' ? 2 : 1));
      out.push({ t: 'note', c: inline(said.join('\n').trim()) });
    } else if (tableAt(lines, i)) {
      const made = table(lines, i);
      out.push(made.block);
      i = made.at;
    } else if (itemOf(line)) {
      const made = list(lines, i);
      out.push(made.block);
      i = made.at;
    } else {
      const said = [line];
      for (i++; i < lines.length && lines[i].trim() && !startsBlock(lines, i); i++) said.push(lines[i]);
      out.push({ t: 'p', c: inline(said.join('\n').trimEnd()) });
    }
  }
  return out;
}

/**
 * While an answer streams: a part is finished at the start of a line that follows a blank one, outside a fence, when
 * that line cannot go on a list. Each line is looked at once. Give it the whole text so far, which only grows.
 */
export function splitter() {
  let at = 0; // the first line not yet looked at
  let done = 0;
  let fence = null;
  let blank = false;
  const fresh = (text) => blank && !fence && at < text.length && !' \t-*\n\r0123456789'.includes(text[at]);
  return (text) => {
    for (let end = text.indexOf('\n', at); end >= 0; end = text.indexOf('\n', at)) {
      const line = text.slice(at, end);
      if (fresh(text)) done = at;
      if (fence) { if (line.trim().startsWith(fence)) fence = null; blank = false; }
      else { fence = fenceOf(line); blank = !line.trim(); }
      at = end + 1;
    }
    // The line still coming: its first character says enough.
    if (fresh(text)) done = at;
    return done;
  };
}

// ---------- the elements

/** `h` of util.js, handed in so that this file needs no page to be read. */
export function build(blocks, h) {
  const said = (list) => list.map((n) => (n.t === 'text' ? n.s : n.t === 'code' ? h('code', null, n.s) : h(n.t === 'b' ? 'strong' : 'em', null, said(n.c))));
  const listed = (b) => h(b.ordered ? 'ol' : 'ul', { start: b.ordered && b.start !== 1 ? String(b.start) : null }, b.items.map((x) => h('li', null, said(x.c), x.sub ? listed(x.sub) : null)));
  const more = (n, one) => (n ? `${n} more ${n === 1 ? one : `${one}s`}` : null);
  const tabled = (b) => {
    const cell = (tag, c, i) => h(tag, { class: b.right[i] ? 'is-num' : null }, said(c));
    const left = [more(b.moreRows, 'row'), more(b.moreCols, 'column')].filter(Boolean).join(', ');
    return h('div', { class: 'sy-table' },
      h('table', null, h('thead', null, h('tr', null, b.head.map((c, i) => cell('th', c, i)))), h('tbody', null, b.rows.map((r) => h('tr', null, r.map((c, i) => cell('td', c, i)))))),
      left ? h('div', { class: 'sy-more' }, left) : null);
  };
  return blocks.map((b) => {
    if (b.t === 'list') return listed(b);
    if (b.t === 'table') return tabled(b);
    if (b.t === 'code') return h('pre', null, b.text);
    if (b.t === 'h') return h('h4', null, said(b.c));
    return h('p', { class: b.t === 'note' ? 'sy-note' : null }, said(b.c));
  });
}

// ---------- names

/** `text` in pieces: a string, or { name } where one of `names` stands as words of its own. Longer names first. */
export function cut(text, names) {
  const found = [];
  for (const name of names) {
    if (!name) continue;
    for (let i = text.indexOf(name); i >= 0; i = text.indexOf(name, i + name.length)) {
      if (!word(text[i - 1]) && !word(text[i + name.length])) found.push([i, name]);
    }
  }
  found.sort((a, b) => a[0] - b[0] || b[1].length - a[1].length);
  const out = [];
  let at = 0;
  for (const [i, name] of found) {
    if (i < at) continue;
    if (i > at) out.push(text.slice(at, i));
    out.push({ name });
    at = i + name.length;
  }
  if (at < text.length) out.push(text.slice(at));
  return out;
}

/** Only texts that hold a name are touched, so the reader's selection elsewhere stays. */
export function chips(root, names, make) {
  if (!names.length) return;
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const texts = [];
  while (walk.nextNode()) if (!walk.currentNode.parentElement.closest('.sy-chip, pre, .sy-tail')) texts.push(walk.currentNode);
  for (const node of texts) {
    const pieces = cut(node.data, names);
    if (pieces.some((p) => p.name)) node.replaceWith(...pieces.map((p) => (p.name ? make(p.name) : p)));
  }
}
