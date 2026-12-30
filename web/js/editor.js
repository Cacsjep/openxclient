// The text of a forum post (AGENTS.md 4.5.18): a list of blocks, never HTML. Here are the drawing of blocks (with h()
// only) and the editor. The browser does the typing (contenteditable), the reader decides what is kept: it takes what is
// on a list of what is known, anything else gives its text only. Both go through one plain tree of nodes ({ n: tag, k: kids }
// or a string), so that blocks and elements can be compared without a browser (tools\editor-check.mjs).
//
//   treeOf(doc)                    the blocks as plain nodes, as the editor holds them
//   blocksOf(nodes)                what is kept of such nodes: the blocks of the contract
//   wordsOf(doc)                   the plain words of a doc
//   quoteRuns(doc, most)           the runs of a quote of a doc: it links what was opened and calls nobody
//   hasKept(doc)                   whether a link goes back as a number of the text it was read in
//   drawBlocks(doc, how)           the blocks as elements, to read: { onLink(e, name, el), may(e), ticks, onTick(block, item, done, button), onPicture(id) }
//   editor({ doc, placeholder, least, forum(), onInput(), onSend() })  { el, ed, value(), busy(), reset(doc), focusEnd(), stop() }
import { h, fill, svg, ic, toast, pictureCanvas } from './util.js';
import { get, postFile } from './api.js';
import { menuAt, formDialog } from './ui.js';
import { pickDialog } from './picker.js';
import { openPopup } from '../kit/kit.js';

export const COLOURS = [['red', 'Red', '#e00001'], ['orange', 'Orange', '#e00002'], ['green', 'Green', '#e00003'], ['blue', 'Blue', '#e00004']];
const PLAIN = '#e00005';
export const PICTURE_WAIT = 'A picture is still being uploaded.';
export const PICTURE = (id) => `api/viewing/forums/pictures/${encodeURIComponent(id)}`;
/** The sign of each kind of thing a text can link to, and its word. */
export const KINDS = {
  camera: ['cctv', 'Camera'], hardware: ['chip', 'Hardware'], recorder: ['server', 'Recording server'], microphone: ['mic', 'Microphone'], speaker: ['sound', 'Speaker'], input: ['input', 'Input'],
  output: ['output', 'Output'], metadata: ['braces', 'Metadata'], user: ['user', 'User'], role: ['shield', 'Role'], usergroup: ['group', 'User group'], dashboard: ['widgets', 'Dashboard'],
  alarmview: ['siren', 'Alarm view'], map: ['map', 'Map'], xrule: ['flow', 'XRule'],
};
/** The tabs of the picker behind "#": what they are called and the kinds they hold. */
const TABS = [['All', Object.keys(KINDS)], ['Cameras', ['camera']], ['Hardware', ['hardware']], ['Servers', ['recorder']], ['Other devices', ['microphone', 'speaker', 'input', 'output', 'metadata']],
  ['Users', ['user', 'usergroup']], ['Roles', ['role']], ['Visuals', ['dashboard', 'alarmview', 'map']], ['XRules', ['xrule']]];
const kindSign = (kind) => KINDS[kind]?.[0] || 'link';
const BLOCK = new Set(['ul', 'ol', 'p', 'div', 'h3', 'blockquote']);

// ---------- blocks and plain nodes

/** The service refuses a text with control characters in it but line breaks and tabs. */
const clean = (s) => s.replace(/\r\n?/g, '\n').replace(/(?![\n\t])\p{Cc}/gu, ' ');

const textNodes = (s) => s.split('\n').flatMap((part, i) => [i ? { n: 'br', k: [] } : null, part || null]).filter((x) => x !== null);

function runNodes(runs) {
  const out = [];
  for (const r of runs) {
    if (r.e) { out.push({ n: 'chip', e: r.e, s: r.s, k: [] }); continue; }
    let inside = textNodes(r.s);
    if (r.i) inside = [{ n: 'i', k: inside }];
    if (r.b) inside = [{ n: 'b', k: inside }];
    if (r.c) inside = [{ n: 'font', color: r.c, k: inside }];
    out.push(...inside);
  }
  return out;
}

/** The blocks of a doc as plain nodes. */
export function treeOf(doc) {
  return (doc || []).map((b) => {
    if (b.t === 'img') return { n: 'img', id: b.id, k: [] };
    if (b.t === 'todo') return { n: 'ul', todo: true, k: b.i.map((it) => ({ n: 'li', done: !!it.done, k: runNodes(it.r) })) };
    if (b.t === 'ul' || b.t === 'ol') return { n: b.t, k: b.i.map((runs) => ({ n: 'li', k: runNodes(runs) })) };
    return { n: { h: 'h3', quote: 'blockquote' }[b.t] || 'p', k: b.r.length ? runNodes(b.r) : [{ n: 'br', k: [] }] };
  });
}

/** A link as it is sent: one that was not opened for this reader goes back as it came (`keep`). */
function linkRun(n) {
  const e = n.e || {};
  if (e.keep !== undefined) return { s: n.s, e };
  if (!e.id) return { s: `${e.call ? '@' : ''}${n.s}` };
  return { s: n.s, e: { kind: e.kind, id: e.id, ...(e.call ? { call: true } : {}) } };
}

/** What is kept of plain nodes: the blocks of the contract, without empty ones. */
export function blocksOf(nodes) {
  const out = [];
  let open = null; // the paragraph that is being filled
  const put = (list, run) => {
    const last = list[list.length - 1];
    if (last && !last.e && !run.e && !!last.b === !!run.b && !!last.i === !!run.i && last.c === run.c) last.s += run.s;
    else list.push(run);
  };
  const filled = (runs) => runs.some((r) => r.e || r.s.trim());
  const image = (n) => { open = null; if (n.id) out.push({ t: 'img', id: n.id }); };
  // The break that only holds a line open is the last of its block, wherever it is nested: one is taken off there.
  const trim = (runs) => {
    const last = runs[runs.length - 1];
    if (last && !last.e && last.s.endsWith('\n')) { last.s = last.s.slice(0, -1); if (!last.s) runs.pop(); }
    return runs;
  };
  const inline = (kids, how, list, flat, outer) => {
    for (const n of kids) {
      if (typeof n === 'string') { if (n) put(list(), { s: clean(n).replace(/\u00a0/g, ' '), ...how }); continue; }
      if (n.n === 'chip') { put(list(), linkRun(n)); continue; }
      if (n.n === 'br') { put(list(), { s: '\n', ...how }); continue; }
      if (n.n === 'img') { if (!flat) image(n); continue; }
      if (BLOCK.has(n.n) && !flat) { block(n, outer); continue; }
      const next = { ...how };
      if (n.n === 'b' || n.n === 'strong') next.b = true;
      if (n.n === 'i' || n.n === 'em') next.i = true;
      if (n.n === 'font') { if (n.color) next.c = n.color; else delete next.c; }
      inline(n.k || [], next, list, flat, outer);
    }
  };
  function block(n, outer) {
    open = null;
    if (n.n === 'ul' || n.n === 'ol') {
      const items = (n.k || []).filter((li) => li.n === 'li').map((li) => { const runs = []; inline(li.k || [], {}, () => runs, true); return { runs: trim(runs), done: !!li.done }; }).filter((it) => filled(it.runs));
      if (items.length) out.push(n.todo ? { t: 'todo', i: items.map((it) => ({ r: it.runs, done: it.done })) } : { t: n.n, i: items.map((it) => it.runs) });
      return;
    }
    const t = { h3: 'h', blockquote: 'quote' }[n.n] || outer || 'p';
    inline(n.k || [], {}, () => { if (!open) { open = { t, r: [] }; out.push(open); } return open.r; }, false, t === 'quote' ? t : undefined);
    open = null;
  }
  block({ n: 'p', k: nodes });
  for (const b of out) if (b.r) trim(b.r);
  return out.filter((b) => b.t === 'img' || b.i || filled(b.r));
}

const runWords = (runs) => runs.map((r) => (r.e?.call ? `@${r.s}` : r.s)).join('');
export const wordsOf = (doc) => (doc || []).map((b) => (b.t === 'img' ? '' : b.t === 'todo' ? b.i.map((x) => runWords(x.r)).join(' ') : b.i ? b.i.map(runWords).join(' ') : runWords(b.r))).filter(Boolean).join(' ').replace(/\s+/g, ' ').trim();

export const hasKept = (doc) => doc.some((b) => (b.t === 'img' ? [] : b.t === 'todo' ? b.i.flatMap((x) => x.r) : b.i ? b.i.flat() : b.r).some((r) => r.e?.keep !== undefined));

/** `most` characters of a doc for a quote. A link that was opened stays a link, one that was not says its kind only (the
 * quoter may see a name others may not), and a call is the name alone: a quote calls nobody. */
export function quoteRuns(doc, most) {
  const gap = { s: ' ' };
  const all = (doc || []).flatMap((b) => (b.t === 'img' ? [] : b.t === 'todo' ? b.i.flatMap((x) => [...x.r, gap]) : b.i ? b.i.flatMap((r) => [...r, gap]) : [...b.r, gap]));
  const out = [];
  let left = most;
  let text = '';
  const flush = () => { if (text) out.push({ s: text }); text = ''; };
  for (const r of all) {
    const link = r.e && !r.e.call && r.e.id ? r.e : null;
    const word = link ? r.s : r.e?.call ? `@${r.s}` : r.e ? KINDS[r.e.kind]?.[1] || 'Link' : r.s.replace(/\s+/g, ' ');
    const points = [...word]; // never cut inside a surrogate pair
    if (link) {
      if (points.length > left) break;
      flush();
      out.push({ s: r.s, e: link });
    } else text += points.slice(0, left).join('');
    left -= points.length;
    if (left <= 0) break;
  }
  text = text.trimEnd();
  flush();
  return out;
}

// ---------- drawing

/** A link in the text being edited: a chip that is one thing for the caret, and carries what it stands for. */
function editChip(e, name) {
  const data = { dataset: { e: JSON.stringify(e), name }, contenteditable: 'false' };
  if (e.call) return h('span', { class: `fm-at${e.me ? ' is-me' : ''}`, ...data }, `@${name}`);
  return h('span', { class: `fm-link${e.gone ? ' is-gone' : ''}`, ...data }, h('span', { class: 'i', prop: { innerHTML: ic(kindSign(e.kind)) } }), h('span', {}, name));
}

/** A link in a text that is read. `may(e)` says whether a press leads somewhere. */
function readChip(e, name, how) {
  const press = !!e.id && !!how.may?.(e);
  if (e.call) {
    const cls = `fm-at${e.me ? ' is-me' : ''}`;
    return press ? h('button', { class: cls, type: 'button', onclick: (ev) => how.onLink(e, name, ev.currentTarget) }, `@${name}`) : h('span', { class: cls }, `@${name}`);
  }
  const words = [h('span', { class: 'i', prop: { innerHTML: ic(kindSign(e.kind)) } }), h('span', {}, name)];
  if (e.gone) return h('span', { class: 'fm-link is-none is-gone', 'data-tip': 'Is gone' }, words);
  if (e.keep !== undefined && !e.id) return h('span', { class: 'fm-link is-none', 'data-tip': 'You may not see this' }, words);
  return press ? h('button', { class: 'fm-link', type: 'button', onclick: (ev) => how.onLink(e, name, ev.currentTarget) }, words) : h('span', { class: 'fm-link is-still' }, words);
}

/** A plain node as an element, in the editor (`how` null) or to read. */
function element(n, how) {
  if (typeof n === 'string') return n;
  if (n.n === 'chip') return how ? readChip(n.e, n.s, how) : editChip(n.e, n.s);
  const kids = (n.k || []).map((k) => element(k, how));
  if (n.n === 'br') return h('br', {});
  if (n.n === 'font') {
    const colour = COLOURS.find(([k]) => k === n.color);
    if (!colour) return h('span', {}, kids);
    return how ? h('span', { class: `fm-c-${colour[0]}` }, kids) : h('font', { color: colour[2] }, kids);
  }
  if (n.n === 'img') {
    // In a text that is read, a picture is fetched when it comes near: a page of a thread may hold many.
    const img = h('img', { src: PICTURE(n.id), alt: 'Picture', dataset: { id: n.id }, loading: how ? 'lazy' : null });
    if (!how?.onPicture) return img;
    return h('button', { class: 'fm-pic', type: 'button', 'aria-label': 'Show the picture large', onclick: () => how.onPicture(n.id) }, img);
  }
  if (n.n === 'ul') return h('ul', { class: n.todo ? 'fm-todo' : null }, kids);
  if (n.n === 'li') return h('li', { 'data-done': n.done ? '' : null }, kids);
  return h(n.n, {}, kids);
}

/** The blocks of a post as elements to read; `how` says what can be pressed and ticked. */
export function drawBlocks(doc, how = {}) {
  return treeOf(doc).map((node, b) => {
    if (!node.todo) return element(node, how);
    return h('ul', { class: 'fm-todo' }, node.k.map((li, i) => {
      const done = li.done;
      const row = element(li, how);
      row.prepend(h('button', { class: 'fm-tick', type: 'button', role: 'checkbox', disabled: !how.ticks, 'aria-checked': String(done), 'aria-label': runWords(doc[b].i[i].r), onclick: (e) => how.onTick(b, i, e.currentTarget.getAttribute('aria-checked') !== 'true', e.currentTarget) }));
      return row;
    }));
  });
}

// ---------- the pictures

/** A picture made smaller before it is sent, as for a dashboard (dashboard.js): drawn anew, so nothing of the file but the picture stays. */
async function shrunk(file) {
  const c = await pictureCanvas(file, 1600);
  const blob = (type, q) => new Promise((done) => c.toBlob(done, type, q));
  let out = file.type === 'image/png' ? await blob('image/png') : null;
  if (!out || out.size > 2e6) {
    // JPEG has no transparency: what is clear would come out black.
    const g = c.getContext('2d');
    g.globalCompositeOperation = 'destination-over';
    g.fillStyle = '#fff';
    g.fillRect(0, 0, c.width, c.height);
    for (const q of [0.85, 0.6]) if (!out || out.size > 2e6) out = await blob('image/jpeg', q);
  }
  if (!out) throw new Error('This picture cannot be read.');
  if (out.size > 2e6) throw new Error('This picture is too large.');
  return out;
}

// ---------- the editor

const T = {
  bold: svg('M13.5,15.5H10V12.5H13.5A1.5,1.5 0 0,1 15,14A1.5,1.5 0 0,1 13.5,15.5M10,6.5H13A1.5,1.5 0 0,1 14.5,8A1.5,1.5 0 0,1 13,9.5H10M15.6,10.79C16.57,10.11 17.25,9 17.25,8C17.25,5.74 15.5,4 13.25,4H7V18H14.04C16.14,18 17.75,16.3 17.75,14.21C17.75,12.69 16.89,11.39 15.6,10.79Z'),
  italic: svg('M10,4V7H12.21L8.79,15H6V18H14V15H11.79L15.21,7H18V4H10Z'),
  head: svg('M5,4V7H10.5V19H13.5V7H19V4H5Z'),
  colour: svg('M9.62,12L12,5.67L14.37,12M11,3L5.5,17H7.75L8.87,14H15.12L16.25,17H18.5L13,3H11ZM4,20H20V22H4Z'),
  ul: svg('M7,5H21V7H7V5M7,13V11H21V13H7M4,4.5A1.5,1.5 0 0,1 5.5,6A1.5,1.5 0 0,1 4,7.5A1.5,1.5 0 0,1 2.5,6A1.5,1.5 0 0,1 4,4.5M4,10.5A1.5,1.5 0 0,1 5.5,12A1.5,1.5 0 0,1 4,13.5A1.5,1.5 0 0,1 2.5,12A1.5,1.5 0 0,1 4,10.5M7,19V17H21V19H7M4,16.5A1.5,1.5 0 0,1 5.5,18A1.5,1.5 0 0,1 4,19.5A1.5,1.5 0 0,1 2.5,18A1.5,1.5 0 0,1 4,16.5Z'),
  ol: svg('M7,13V11H21V13H7M7,19V17H21V19H7M7,7V5H21V7H7M3,8V5H2V4H4V8H3M2,17V16H5V20H2V19H4V18.5H3V17.5H4V17H2M4.25,10A0.75,0.75 0 0,1 5,10.75C5,10.95 4.92,11.14 4.79,11.27L3.12,13H5V14H2V13.08L4,11H2V10H4.25Z'),
  todo: svg('M10,17L5,12L6.41,10.58L10,14.17L17.59,6.58L19,8M19,3H5C3.89,3 3,3.89 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V5C21,3.89 20.1,3 19,3Z'),
  at: svg('M12,15C12.81,15 13.5,14.7 14.11,14.11C14.7,13.5 15,12.81 15,12C15,11.19 14.7,10.5 14.11,9.89C13.5,9.3 12.81,9 12,9C11.19,9 10.5,9.3 9.89,9.89C9.3,10.5 9,11.19 9,12C9,12.81 9.3,13.5 9.89,14.11C10.5,14.7 11.19,15 12,15M12,2C14.75,2 17.1,3 19.05,4.95C21,6.9 22,9.25 22,12V13.45C22,14.45 21.65,15.3 21,16C20.3,16.67 19.5,17 18.5,17C17.3,17 16.31,16.5 15.56,15.5C14.56,16.5 13.38,17 12,17C10.63,17 9.45,16.5 8.46,15.54C7.5,14.55 7,13.38 7,12C7,10.63 7.5,9.45 8.46,8.46C9.45,7.5 10.63,7 12,7C13.38,7 14.55,7.5 15.54,8.46C16.5,9.45 17,10.63 17,12V13.45C17,13.86 17.16,14.22 17.46,14.53C17.76,14.84 18.11,15 18.5,15C18.92,15 19.27,14.84 19.57,14.53C19.87,14.22 20,13.86 20,13.45V12C20,9.81 19.23,7.93 17.65,6.35C16.07,4.77 14.19,4 12,4C9.81,4 7.93,4.77 6.35,6.35C4.77,7.93 4,9.81 4,12C4,14.19 4.77,16.07 6.35,17.65C7.93,19.23 9.81,20 12,20H17V22H12C9.25,22 6.9,21 4.95,19.05C3,17.1 2,14.75 2,12C2,9.25 3,6.9 4.95,4.95C6.9,3 9.25,2 12,2Z'),
};

/** What can be written, each with an example drawn as it looks in a post. */
function help() {
  const who = (s) => ({ s, e: { kind: 'user', id: 'x', call: true } });
  const todo = (...i) => ({ t: 'todo', i: i.map((r) => ({ r, done: false })) });
  const p = (...r) => ({ t: 'p', r });
  const part = (title, doc, ...lines) => h('section', { class: 'fm-how' }, h('div', { class: 'fm-text' }, drawBlocks(doc)), h('div', {}, h('b', {}, title), lines.map((l) => h('p', {}, l))));
  const key = (keys, what) => h('span', { class: 'fm-key' }, keys.map((k) => h('kbd', {}, k)), what);
  formDialog({ title: 'How to write a post', wide: true, cancel: null, primary: { label: 'Close', run: () => {} }, body: [
    part('Mention people: @', [p(who('Anna'), { s: ' can you look?' })], 'Type @ and choose a user or a role. They get a message at once, or find it under the bell when they sign in.'),
    part('Link to a thing: #', [p({ s: 'Dirty: ' }, { s: 'Gate 1', e: { kind: 'camera', id: 'x' } })], 'Type # and choose a camera, hardware, a server, a user and more. A click on it leads there. Nobody is told.'),
    part('A to-do for somebody', [todo([who('Anna'), { s: ' clean the lens' }], [who('Ben'), { s: ' order a cable' }])], 'Start a to-do list and mention somebody in the line. They find it under the bell in "My to-dos" until it is ticked. You can mention yourself.'),
    part('A whole list for somebody', [p(who('Anna')), todo([{ s: 'clean the lens' }], [{ s: 'check the time' }])], 'Mention them in the line right above the list. It counts for every entry that mentions nobody itself.'),
    part('Pictures', [p({ s: 'Ctrl+V', b: true })], 'Paste a picture, drop it into the text, or use the button.'),
    h('p', { class: 'hint fm-hint fm-keys' }, key(['Ctrl', 'Enter'], 'send'), key(['Ctrl', 'Space'], 'tick the to-do you are in'), key(['Ctrl', 'B'], 'bold'), key(['Ctrl', 'I'], 'italic')),
  ] });
}

/** The elements of the editor as plain nodes, for the reader. */
function plainOf(node) {
  if (node.nodeType === 3) return node.data;
  if (node.nodeType !== 1) return '';
  const tag = node.tagName.toLowerCase();
  if (node.matches('.fm-link, .fm-at')) return { n: 'chip', e: JSON.parse(node.dataset.e || '{}'), s: node.dataset.name || '', k: [] };
  return { n: tag, todo: tag === 'ul' && node.classList.contains('fm-todo'), done: node.hasAttribute('data-done'), id: node.dataset.id,
    color: tag === 'font' ? COLOURS.find(([, , v]) => v === node.getAttribute('color'))?.[0] : undefined, k: [...node.childNodes].map(plainOf) };
}

export function editor({ doc = [], placeholder = '', least = 84, forum = () => '', onInput = () => {}, onSend = null }) {
  let gone = false;
  let uploads = 0;
  const ed = h('div', { class: 'sy fm-text fm-ed', contenteditable: 'true', role: 'textbox', 'aria-multiline': 'true', 'aria-label': placeholder.replace('…', ''), 'data-placeholder': placeholder, style: `--least:${least}px` });
  const empty = () => ed.classList.toggle('is-empty', !ed.textContent && !ed.querySelector('img, li, h3, blockquote'));
  const changed = () => { empty(); onInput(); };
  const reset = (d) => { shut(); const nodes = treeOf(d).map((n) => element(n, null)); fill(ed, nodes.length ? nodes : h('p', {}, h('br', {}))); empty(); };
  const inside = () => { const s = getSelection(); return s.rangeCount && ed.contains(s.anchorNode) ? s.getRangeAt(0).cloneRange() : null; };
  const within = (selector) => { const s = getSelection(); const n = s?.anchorNode; const e = n && (n.nodeType === 1 ? n : n.parentElement); return e && ed.contains(e) ? e.closest(`.fm-ed ${selector}`) : null; };
  const back = (range) => { ed.focus(); if (range) { const s = getSelection(); s.removeAllRanges(); s.addRange(range); } else if (!inside()) { getSelection().selectAllChildren(ed); getSelection().collapseToEnd(); } };
  /** How many characters of a line stand before the caret, and the way back to that place. */
  const caretIn = (line) => { const r = inside(); if (!r || !line) return null; r.setStart(line, 0); return r.toString().length; };
  const caretTo = (line, n) => {
    const texts = line && document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    for (let x = texts?.nextNode(); x; x = texts.nextNode()) {
      if (n > x.length) { n -= x.length; continue; }
      const chip = x.parentElement.closest('.fm-link, .fm-at');
      if (chip) getSelection().collapse(chip.parentNode, [...chip.parentNode.childNodes].indexOf(chip) + 1);
      else getSelection().collapse(x, n);
      return;
    }
  };
  const run = (command, value = null) => {
    ed.focus();
    const was = command.endsWith('List') && getSelection().isCollapsed ? caretIn(within('li, p, h3, blockquote')) : null;
    document.execCommand('defaultParagraphSeparator', false, 'p');
    document.execCommand('styleWithCSS', false, false);
    document.execCommand(command, false, value);
    if (was) caretTo(within('li, p'), was); // Chrome writes the line anew and puts the caret before it
    changed();
    mark();
  };
  /** The browser joins a new list to the one above it: a to-do list and a plain one are taken apart again. */
  const apart = (ul, there, kind) => {
    if (!ul) return;
    const fresh = [...ul.children].filter((x) => !there.has(x));
    if (!fresh.length || fresh.length === ul.children.length || ul.classList.contains('fm-todo') === (kind === 'todo')) { ul.classList.toggle('fm-todo', kind === 'todo'); return; }
    const s = getSelection();
    const at = [s.anchorNode, s.anchorOffset];
    const rest = [...ul.children].slice([...ul.children].indexOf(fresh[fresh.length - 1]) + 1);
    const own = h('ul', { class: kind === 'todo' ? 'fm-todo' : null }, fresh);
    ul.after(own);
    if (rest.length) own.after(h('ul', { class: ul.className || null }, rest));
    s.collapse(...at);
  };
  const list = (kind) => {
    const ul = within('ul, ol');
    const is = !ul ? '' : ul.classList.contains('fm-todo') ? 'todo' : ul.tagName.toLowerCase();
    if (within('h3')) run('formatBlock', 'p');
    if (is === kind) { run(kind === 'ol' ? 'insertOrderedList' : 'insertUnorderedList'); return; }
    if (kind === 'ol') { ul?.classList.remove('fm-todo'); run('insertOrderedList'); return; }
    const there = new Set(ed.querySelectorAll('li'));
    if (is === '' || is === 'ol') run('insertUnorderedList');
    apart(within('ul'), there, kind);
    changed();
    mark();
  };

  // ---------- "@" for people: a list at the caret, typing goes on filtering

  let at = null; // { node, start, anchor, panel, close, items, on, q, painted }
  let people = null; // { forum, list } of the forum that is written in
  function shut() {
    if (!at) return;
    const was = at;
    at = null;
    was.close?.();
    was.panel.remove();
    was.anchor.remove();
    ed.removeAttribute('aria-activedescendant');
    ed.removeAttribute('aria-controls');
  }
  const query = () => {
    const s = getSelection();
    if (!at || !at.node.isConnected || s.anchorNode !== at.node || !s.isCollapsed || s.anchorOffset <= at.start || at.node.data[at.start] !== '@') return null;
    const q = at.node.data.slice(at.start + 1, s.anchorOffset).replace(/\u00a0/g, ' ');
    return /^\s|\n/.test(q) || q.length > 60 ? null : q;
  };
  const marked = (i) => {
    at.on = i;
    [...at.panel.children].forEach((o, n) => { o.classList.toggle('on', n === i); o.setAttribute('aria-selected', String(n === i)); });
    at.panel.children[i]?.scrollIntoView({ block: 'nearest' });
    if (at.items[i]) ed.setAttribute('aria-activedescendant', `${at.panel.id}-${i}`);
    else ed.removeAttribute('aria-activedescendant');
  };
  const place = () => {
    const r = document.createRange();
    r.setStart(at.node, at.start);
    r.setEnd(at.node, at.start + 1);
    const box = r.getBoundingClientRect();
    at.anchor.style.left = `${box.left}px`;
    at.anchor.style.top = `${box.top}px`;
    at.anchor.style.height = `${box.height}px`; // the list opens under the line, or over it, never on it
    at.close?.();
    const mine = at;
    mine.close = openPopup(mine.panel, mine.anchor, { gap: 4, onClose: () => { if (at === mine) shut(); } });
  };
  const paint = (items, say = 'Nothing matches.') => {
    at.items = items;
    at.painted = at.q; // Enter takes from this list only while it is the one of what is typed
    fill(at.panel, items.length ? items.map((it, i) => h('div', { class: 'ak-opt', role: 'option', id: `${at.panel.id}-${i}`, 'aria-selected': 'false', onpointerdown: (e) => e.preventDefault(), onpointermove: () => { if (at.on !== i) marked(i); }, onclick: () => take(i), prop: { innerHTML: ic(it.icon) } }, h('span', {}, it.name, it.sub ? h('small', {}, it.sub) : null)))
      : h('div', { class: 'ak-opt', 'aria-disabled': 'true' }, h('span', {}, say)));
    marked(0);
    place();
  };
  async function filterPeople(q) {
    const mine = at;
    const id = forum();
    if (!people || people.forum !== id) {
      try {
        const got = await get(`viewing/forums/people?forum=${encodeURIComponent(id)}`);
        people = { forum: id, list: [...(got.users || []).map((u) => ({ kind: 'user', id: u.id, name: u.name, icon: 'user' })), ...(got.roles || []).map((r) => ({ kind: 'role', id: r.id, name: r.name, icon: 'shield', sub: 'Role' }))] };
      } catch (e) { if (at === mine) paint([], e.message); return; }
    }
    if (at !== mine || query() !== q) return;
    const found = people.list.filter((p) => p.name.toLowerCase().includes(q.toLowerCase())).slice(0, 50);
    if (!found.length && q.includes(' ')) shut();
    else paint(found);
  }
  function seek() {
    if (!at) return;
    const q = query();
    if (q === null) { shut(); return; }
    if (at.q === q) return;
    at.q = q;
    filterPeople(q);
  }
  /** What the sign just before the caret asks for, when it begins a word: the list of people, or the picker of things. */
  function open(sign) {
    shut();
    const s = getSelection();
    const node = s.anchorNode;
    if (!node || node.nodeType !== 3 || !ed.contains(node)) return;
    const start = s.anchorOffset - 1;
    if (node.data[start] !== sign || (start > 0 && !/\s/.test(node.data[start - 1]))) return;
    if (sign === '#') {
      const range = document.createRange();
      range.setStart(node, start);
      range.setEnd(node, start + 1);
      link(range);
      return;
    }
    const anchor = h('div', { class: 'menu-anchor' });
    const panel = h('div', { class: 'ak-list menu ak-icons fm-pick', role: 'listbox', id: `fm-pick-${++pickNo}`, 'aria-label': 'Mention' });
    (ed.closest('dialog') || document.body).append(anchor, panel);
    at = { node, start, anchor, panel, items: [], on: 0, q: null };
    ed.setAttribute('aria-controls', panel.id);
    seek();
  }
  function take(i) {
    const it = at?.items[i];
    if (!it) return;
    const s = getSelection();
    const range = document.createRange();
    range.setStart(at.node, at.start);
    range.setEnd(at.node, Math.min(s.anchorOffset, at.node.length));
    shut();
    put(range, { kind: it.kind, id: it.id, call: true }, it.name);
  }
  /** Puts a chip in the place of `range`. */
  function put(range, e, name) {
    back(range);
    // Through the browser's own insert, so that Undo knows it. It takes a node that cannot be edited out of its line and
    // a span in a list for looks: a bare <a> goes in, and gets the rest of the chip in its place. Its markup is the
    // browser's writing of a node built with h(), so a name in it stays text.
    const chip = editChip(e, name);
    document.execCommand('insertHTML', false, `${h('a', { class: chip.className, 'data-e': chip.dataset.e, 'data-name': chip.dataset.name }, chip.textContent).outerHTML}&nbsp;`);
    ed.querySelector('a.fm-link:not(:has(.i))')?.replaceChildren(...chip.childNodes);
    changed();
  }
  /** Asks for a thing and links it in the place of `range`; without a choice everything stays as it was typed. */
  let asking = false;
  async function link(range) {
    if (asking) return;
    asking = true;
    const read = async (tab, term) => {
      const got = await get(`viewing/forums/things?kind=${TABS[tab][1].join(',')}&q=${encodeURIComponent(term || '')}`);
      return { kinds: got.kinds || [], list: (got.things || []).map((t) => ({ id: `${t.kind}:${t.id}`, name: t.name, sub: [TABS[tab][1].length > 1 && KINDS[t.kind]?.[1], t.at].filter(Boolean).join(' · '), icon: kindSign(t.kind), off: t.off, tone: t.off ? 'off' : '' })) };
    };
    try {
      const all = await read(0, '');
      if (gone) return;
      const tabs = TABS.map(([label, kinds], i) => ({ value: String(i), label, has: kinds.some((k) => all.kinds.includes(k)) })).filter((t) => t.has);
      const got = await pickDialog({ title: 'Link to', primary: 'Link', many: false, need: 'Choose something.', empty: 'Nothing matches.', none: 'There is nothing to link to.', label: 'Things', sort: false,
        kinds: tabs, again: () => true, items: async (tab, term) => (tab === '0' && !term ? all : await read(Number(tab), term)).list });
      if (gone) return;
      if (!got?.[0]) { back(range); return; }
      const [kind, id] = got[0].id.split(/:(.*)/s);
      put(range, { kind, id }, got[0].name);
    } catch (e) { if (!gone) { toast(e.message, { kind: 'bad' }); back(range); } } finally { asking = false; }
  }
  /** The button "@" of the bar types the sign and opens the same list. */
  const type = () => {
    back(inside());
    const s = getSelection();
    const before = s.anchorNode?.nodeType === 3 ? s.anchorNode.data.slice(0, s.anchorOffset) : '';
    document.execCommand('insertText', false, `${before && !/\s$/.test(before) ? ' ' : ''}@`);
    changed();
    open('@');
  };

  // ---------- pictures

  async function picture(file, last = null) {
    // A picture is a block of its own: after the block the caret was in when it was given, with a paragraph to go on.
    const s = getSelection();
    const was = inside() ? [s.anchorNode, s.anchorOffset] : [null, 0];
    let top = last || was[0]; // several at once: one after the other
    while (top && top.parentNode !== ed) top = top.parentNode;
    uploads += 1;
    try {
      const got = await postFile('viewing/forums/pictures', await shrunk(file));
      if (gone) return null;
      // The writer may have gone on: the caret moves with the picture only when it is where it was.
      const still = document.activeElement === ed && s.anchorNode === was[0] && s.anchorOffset === was[1];
      const img = h('img', { src: PICTURE(got.id), alt: 'Picture', dataset: { id: got.id } });
      if (top?.parentNode === ed) top.after(img); else ed.append(img);
      let next = img.nextSibling;
      if (!next) { next = h('p', {}, h('br', {})); img.after(next); }
      if (still) s.collapse(next, 0);
      changed();
      return img;
    } catch (e) { if (!gone) toast(e.message, { kind: 'bad' }); return last; } finally { uploads -= 1; }
  }
  const choose = () => {
    const range = inside();
    const f = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/webp,image/gif' });
    f.onchange = () => { if (gone || !f.files[0]) return; back(range); picture(f.files[0]); };
    f.click();
  };

  // ---------- the bar

  const tool = (icon, label, act) => h('button', { class: 'pill tiny icon', type: 'button', 'aria-label': label, 'data-tip': label, 'aria-pressed': 'false', prop: { innerHTML: icon }, onmousedown: (e) => e.preventDefault(), onclick: act });
  const b = {
    head: tool(T.head, 'Headline', () => { if (!within('ul, ol')) run('formatBlock', within('h3') ? 'p' : 'h3'); }),
    bold: tool(T.bold, 'Bold (Ctrl+B)', () => run('bold')),
    italic: tool(T.italic, 'Italic (Ctrl+I)', () => run('italic')),
    colour: tool(T.colour, 'Colour', (e) => {
      const range = inside();
      const box = e.currentTarget.getBoundingClientRect();
      const paintIn = (v) => () => setTimeout(() => { if (gone) return; back(range); run('foreColor', v); }, 0);
      menuAt(box.left, box.bottom, [...COLOURS.map(([k, word, v]) => ({ label: word, icon: 'square', tone: `fm-c-${k}`, run: paintIn(v) })), { label: 'No colour', icon: 'close', run: paintIn(PLAIN) }], 'Colour');
    }),
    ul: tool(T.ul, 'List', () => list('ul')), ol: tool(T.ol, 'Numbered list', () => list('ol')), todo: tool(T.todo, 'To-do list', () => list('todo')),
  };
  function mark() {
    if (!inside()) return;
    const ul = within('ul, ol');
    const is = !ul ? '' : ul.classList.contains('fm-todo') ? 'todo' : ul.tagName.toLowerCase();
    const say = (x, v) => x.setAttribute('aria-pressed', String(!!v));
    say(b.head, within('h3'));
    b.head.disabled = !!ul; // a list has no headlines
    say(b.bold, !within('h3') && document.queryCommandState('bold'));
    say(b.italic, document.queryCommandState('italic'));
    const colour = within('font')?.getAttribute('color');
    say(b.colour, colour && colour !== PLAIN);
    for (const k of ['ul', 'ol', 'todo']) say(b[k], is === k);
  }
  const moved = () => { if (!ed.isConnected) return; mark(); seek(); };
  document.addEventListener('selectionchange', moved);

  // The browser's own keys and menu know more formats than a post has.
  ed.addEventListener('beforeinput', (e) => { if (e.inputType.startsWith('format') && !['formatBold', 'formatItalic'].includes(e.inputType)) e.preventDefault(); });
  ed.addEventListener('input', (e) => {
    // Joining blocks, Chrome writes the looks of the one into the other as styles, which a post does not keep.
    for (const x of ed.querySelectorAll('[style]')) x.removeAttribute('style');
    for (const x of ed.querySelectorAll('a:not([contenteditable])')) x.contentEditable = 'false'; // a chip that was put in, or that Redo brought back
    if (e.inputType === 'insertParagraph') { const li = within('li'); if (li && !li.textContent) li.removeAttribute('data-done'); }
    changed();
    if (e.data === '@' || e.data === '#') open(e.data);
    else seek();
  });
  ed.addEventListener('keydown', (e) => {
    const pick = e.key === 'Enter' || e.key === 'Tab';
    const q = at && pick ? query() : null;
    const reading = q !== null && q !== at.painted; // the list is not yet that of what is typed
    if (at && (pick || e.key === 'ArrowDown' || e.key === 'ArrowUp') && !e.ctrlKey && !e.shiftKey && (reading || at.items.length)) {
      e.preventDefault();
      e.stopPropagation();
      if (reading) return;
      if (pick) take(at.on);
      else marked((at.on + (e.key === 'ArrowDown' ? 1 : -1) + at.items.length) % at.items.length);
      return;
    }
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); e.stopPropagation(); onSend?.(); return; }
    // By keyboard, what a press on the box of a to-do does with the mouse.
    if (e.key === ' ' && e.ctrlKey) { const li = within('.fm-todo > li'); if (li) { e.preventDefault(); li.toggleAttribute('data-done'); changed(); } }
  });
  ed.addEventListener('blur', () => shut());
  ed.addEventListener('mousedown', (e) => { const li = e.target.closest('.fm-todo > li'); if (li && e.clientX < li.getBoundingClientRect().left) { e.preventDefault(); li.toggleAttribute('data-done'); changed(); } });
  // What is pasted comes as plain text or as a picture: nothing of another page's looks, and none of its HTML.
  const taken = (e, data, textFirst) => {
    e.preventDefault();
    const text = data.getData('text/plain');
    const files = [...data.files].filter((f) => f.type.startsWith('image/'));
    // Copied text often comes with a picture of itself: the text is what was meant.
    if (files.length && !(textFirst && text)) (async () => { let last = null; for (const f of files) last = await picture(f, last); })();
    else { document.execCommand('insertText', false, clean(text)); changed(); }
  };
  ed.addEventListener('paste', (e) => taken(e, e.clipboardData, true));
  // A drag inside the editor would move elements past the reader: it is not begun.
  ed.addEventListener('dragstart', (e) => e.preventDefault());
  ed.addEventListener('drop', (e) => {
    ed.focus();
    const r = document.caretRangeFromPoint?.(e.clientX, e.clientY);
    if (r && ed.contains(r.startContainer)) {
      const at = r.startContainer.nodeType === 1 ? r.startContainer : r.startContainer.parentElement;
      const chip = at.closest('.fm-link, .fm-at');
      if (chip) { r.setStartAfter(chip); r.collapse(true); }
      getSelection().removeAllRanges();
      getSelection().addRange(r);
    }
    taken(e, e.dataTransfer, false);
  });

  const gap = () => h('span', { class: 'gap' });
  const el = h('div', { class: 'fm-write' },
    h('div', { class: 'fm-field' }, h('div', { class: 'fm-tools' }, b.head, b.bold, b.italic, b.colour, gap(), b.ul, b.ol, b.todo, gap(), tool(ic('image'), 'Picture…', choose), tool(T.at, 'Mention somebody (@)', type), tool(ic('hash'), 'Link to a camera, hardware, a server… (#)', () => link(inside())),
      h('button', { class: 'pill tiny icon fm-help', type: 'button', 'aria-label': 'How to write a post', 'data-tip': 'Help', prop: { innerHTML: ic('help') }, onmousedown: (e) => e.preventDefault(), onclick: help })), ed),
    h('p', { class: 'hint fm-hint' }, h('kbd', {}, '@'), ' mentions people and tells them', h('span', { class: 'gap' }), h('kbd', {}, '#'), ' links to a camera or another thing'));
  reset(doc);
  return {
    el, ed, reset,
    busy: () => uploads > 0,
    value: () => blocksOf([...ed.childNodes].map(plainOf)),
    focusEnd: () => { ed.focus(); getSelection().selectAllChildren(ed); getSelection().collapseToEnd(); },
    stop: () => { gone = true; shut(); document.removeEventListener('selectionchange', moved); },
  };
}
let pickNo = 0;
