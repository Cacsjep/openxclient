// XRules: "Pick from recordings…" of the "Metadata arrives" node (xnode.js): a large dialog over the node's one, which works on a
// copy of what the node takes (what, topic, conditions, values). Left what the device sent, then the packets found, then the
// chosen one as a tree whose attributes and texts are pressed. Nothing is kept, and an answer to an earlier question writes
// nothing. The paths it makes are the ones xmeta.rs reads; what needs no DOM is exported for tools\xrules-check.mjs.
import { h, fill, icon, when, debounce, isoDay } from './util.js';
import { formDialog, confirmDialog, menuAt } from './ui.js';
import { post } from './api.js';
import { META, metaPathOk, pickNameOk } from './xcheck.js';
import { copyOf } from './xwords.js';

const RANGES = [['10', '10 minutes'], ['60', '1 hour'], ['1440', '24 hours'], ['4320', '3 days']];
/** A tree of more lines than this, or deeper, is no longer read by anybody; the XML stays. */
export const LINES_AT_MOST = 1500;
const DEPTH_AT_MOST = 40;
const SEGMENT = /^[A-Za-z_][A-Za-z0-9_.-]*$/;

// ---------- the tree of a packet, as plain functions: `root` needs only localName, attributes and childNodes

const elements = (el) => [...(el?.childNodes || [])].filter((n) => n.nodeType === 1);
/** An element's own text, trimmed: not that of its children. */
export const ownText = (el) => [...(el?.childNodes || [])].filter((n) => n.nodeType === 3 || n.nodeType === 4).map((n) => n.nodeValue).join('').trim();
const attributesOf = (el) => [...(el?.attributes || [])].filter((a) => a.name !== 'xmlns' && a.prefix !== 'xmlns');
const nameOf = (el) => attributesOf(el).find((a) => a.localName === 'Name' && !a.prefix)?.value;

/**
 * One step of a path: the element's local name, with `[Name="…"]` where its Name says which of several it is (a SimpleItem
 * is always a key and its value, so it is named by it also where it is alone). Null where no path can say it.
 */
export function segmentOf(el, siblings) {
  if (!SEGMENT.test(el.localName || '')) return null;
  const key = nameOf(el);
  const same = siblings.filter((x) => x.localName === el.localName);
  const keyed = key !== undefined && !key.includes('"')
    && (el.localName === 'SimpleItem' || el.localName === 'ElementItem' || (same.length > 1 && new Set(same.map(nameOf)).size > 1));
  return keyed ? { text: `${el.localName}[Name="${key}"]`, key } : { text: el.localName, key: null };
}

/** The path from the item down: its steps, then `@attr` where an attribute is meant; null where there is none the service reads. */
export function pathOf(segments, attr = null) {
  if (segments.some((s) => !s)) return null;
  const path = [...segments.map((s) => s.text), ...(attr === null ? [] : [`@${attr}`])].join('/');
  return metaPathOk(path) ? path : null;
}

/** What an item is: an Object of a VideoAnalytics Frame, or a NotificationMessage of an Event with its topic; else null. */
function itemOf(el, parents) {
  const [parent, above] = [parents[parents.length - 1], parents[parents.length - 2]];
  if (el.localName === 'Object' && parent?.localName === 'Frame' && above?.localName === 'VideoAnalytics') return { what: 'object', topic: '' };
  if (el.localName === 'NotificationMessage' && parent?.localName === 'Event') {
    const topic = ownText(elements(el).find((x) => x.localName === 'Topic'));
    return topic ? { what: 'event', topic } : null;
  }
  return null;
}

/**
 * The lines of a packet: [{ depth, name, attrs: [{ name, value, sel }], text: { value, sel } | null }], at most
 * LINES_AT_MOST. `sel` is what a press takes ({ what, topic, path, key, attr, element }), null outside an item.
 */
export function linesOf(root) {
  const out = [];
  const walk = (el, parents, siblings, item, segments) => {
    if (out.length >= LINES_AT_MOST || parents.length >= DEPTH_AT_MOST) return;
    const found = item ? null : itemOf(el, parents);
    const at = found || item;
    // The path begins below the item.
    const down = found || !item ? [] : [...segments, segmentOf(el, siblings)];
    const key = down[down.length - 1]?.key ?? null;
    const sel = (value, attr) => {
      const path = at && value ? pathOf(down, attr) : null;
      return path ? { what: at.what, topic: at.topic, path, key, attr, element: el.localName } : null;
    };
    const text = ownText(el);
    out.push({
      depth: parents.length,
      name: el.localName,
      attrs: attributesOf(el).map((a) => ({ name: a.localName, value: a.value, sel: sel(a.value.trim(), a.localName) })),
      text: text ? { value: text, sel: sel(text, null) } : null,
    });
    const inside = elements(el);
    for (const child of inside) walk(child, [...parents, el], inside, at, down);
  };
  if (root) walk(root, [], [root], null, []);
  return out;
}

/** A name for a value: the key of a SimpleItem, else the attribute's or element's own. */
export function proposed(sel) {
  const base = sel.attr === null ? sel.key ?? sel.element : sel.key !== null && sel.attr === 'Value' ? sel.key : sel.attr === 'Value' ? sel.element : sel.attr;
  return base.charAt(0).toLowerCase() + base.slice(1);
}

/** `base` as a name the service takes that none of `taken` has. */
export function nameFor(base, taken) {
  const clean = String(base).replace(/[^A-Za-z0-9_]/g, '_').replace(/^[^A-Za-z]+/, '').slice(0, 24) || 'value';
  if (pickNameOk(clean) && !taken.includes(clean)) return clean;
  for (let n = 2; ; n += 1) {
    const name = `${clean.slice(0, 24 - String(n).length)}${n}`;
    if (pickNameOk(name) && !taken.includes(name)) return name;
  }
}

/** Whether a value of an item of `sel` can be added to what `draft` has, or what was chosen has to go first. */
export const differsItem = (draft, sel) => (draft.what || 'object') !== sel.what || (sel.what === 'event' && (draft.topic || '') !== sel.topic);
export const hasChosen = (draft) => !!(draft.where.length || draft.picks.length);

/** The draft with a value taken. `kind` is what was chosen at the left: "Human" makes the condition where there is none. */
export function takeValue(draft, sel, kind) {
  const picks = [...draft.picks, { name: nameFor(proposed(sel), draft.picks.map((p) => p.name)), path: sel.path }];
  const where = !draft.where.length && sel.what === 'object' && kind?.what === 'object' && kind.name
    ? [{ path: 'Appearance/Class/Type', is: 'is', value: kind.name }] : draft.where;
  return { ...draft, where, picks };
}

/**
 * The draft with one row filled by a press: `row` is { list: 'where' | 'picks', at }. A condition keeps its relation, a value the
 * name it has. A value of another kind of item leaves nothing of what was chosen but this row.
 */
export function fillRow(draft, row, sel, text) {
  const other = differsItem(draft, sel);
  const was = draft[row.list][row.at] || {};
  const names = other ? [] : draft.picks.filter((_, at) => at !== row.at).map((p) => p.name);
  const now = row.list === 'picks' ? { name: was.name || nameFor(proposed(sel), names), path: sel.path }
    : { ...was, path: sel.path, is: was.is || 'is', ...(was.is !== 'there' && oneLine(text) ? { value: text } : {}) };
  if (other) return { what: sel.what, topic: sel.topic, where: [], picks: [], [row.list]: [now] };
  return { ...draft, [row.list]: draft[row.list].map((x, at) => (at === row.at ? now : x)) };
}

/** The last part of a topic, which is what tells them apart. */
const lastPart = (topic) => (String(topic).split('/').filter(Boolean).pop() || String(topic)).replace(/^[\w.-]+:(?=.)/, '');
const short = (text, most = 40) => (text.length > most ? `${text.slice(0, most - 1)}…` : text);
const oneLine = (text) => [...text].length <= META.value && !/\p{Cc}/u.test(text);
const IS_WORDS = { is: 'is', not: 'is not', contains: 'contains', above: 'above', below: 'below', there: 'is there' };

// ---------- the dialog

/**
 * `node` is the node as the form has it, `apply({ what, topic, where, picks })` puts what "Use" took into it.
 * With `row` ({ list, at }) a press fills that row of the form and closes the dialog. Answers { end() }, which closes it.
 */
export function pickFromRecordings({ node, apply, row = null }) {
  const kept = { what: node.what || 'object', topic: node.topic || '', where: copyOf(node.where || []), picks: copyOf(node.picks || []) };
  const original = JSON.stringify(kept);
  let draft = copyOf(kept);
  let minutes = '60';
  let kind = null; // { what, name } chosen at the left, null for everything
  let kinds = null; // what `sends` answered
  let packets = [];
  let older = null;
  let chosen = null;
  let raw = false; // the XML instead of the tree
  let sendsTurn = 0; // an answer to an earlier question writes nothing
  let findTurn = 0;
  let found = false; // the packets asked for last are there
  let ended = false;
  let dialog = null;
  let painting = null; // indented and painted of metadata.js, which needs a document to be read

  const range = h('ak-seg', { value: minutes, label: 'Time range' }, RANGES.map(([v, text]) => h('option', { value: v }, text)));
  const search = h('ak-field', { type: 'search', 'aria-label': 'Search in the XML', placeholder: 'Search in the XML…', class: 'grow', maxlength: '200' });
  const left = h('div', { class: 'xr-meta-col', 'aria-label': 'What the device sent' });
  const middle = h('div', { class: 'xr-meta-col', 'aria-label': 'Packets' });
  const head = h('span', { class: 'grow sec mono' });
  const asXml = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': 'false', onclick: () => { raw = !raw; asXml.setAttribute('aria-pressed', String(raw)); paintPacket(); } }, 'XML');
  const packet = h('div', { class: 'xr-meta-tree', tabindex: '0', 'aria-label': 'The chosen packet' });
  const strip = h('div', { class: 'xr-meta-strip' });
  const body = [
    h('div', { class: 'xr-meta-bar' }, range, search),
    h('div', { class: 'xr-meta-cols' }, left, middle, h('div', { class: 'xr-meta-col xr-meta-packet' }, h('div', { class: 'xr-meta-head' }, head, asXml), packet)),
    row ? null : strip,
  ];

  const note = (text, ...more) => h('p', { class: 'hint center' }, text, more);
  const failed = (e) => note('', icon('warn'), ' ', e.message);

  // ---------- left: what the device sent

  function paintKinds() {
    const rows = [{ label: 'Everything', of: null, count: null }, ...(kinds?.sends || []).map((s) => ({
      label: s.what === 'event' ? lastPart(s.name) : s.name || 'Object without a class', tip: s.what === 'event' ? s.name : null, of: { what: s.what, name: s.name }, count: s.packets }))];
    fill(left, rows.map((r) => h('button', { class: 'xr-meta-row', type: 'button', title: r.tip, 'aria-current': String(JSON.stringify(r.of) === JSON.stringify(kind)),
      onclick: () => { kind = r.of; paintKinds(); clear(); soon(); } }, h('span', {}, r.label), h('span', { class: 'sec' }, r.count === null ? '' : r.count.toLocaleString()))));
  }

  async function sends() {
    const mine = ++sendsTurn;
    kinds = null;
    paintKinds();
    try {
      const got = await post('xrules/metadata/sends', { device: node.device, minutes: Number(minutes) });
      if (ended || mine !== sendsTurn) return;
      kinds = got;
      paintKinds();
      // Where nothing was found, why is said by what this answer holds.
      if (!packets.length && found) paintPackets();
    } catch (e) {
      if (!ended && mine === sendsTurn) fill(left, failed(e));
    }
  }

  // ---------- middle: the packets

  const question = () => {
    const text = String(search.value || '').trim();
    return { device: node.device, minutes: Number(minutes), ...(kind ? { what: kind.what, name: kind.name } : {}), ...(text ? { text } : {}) };
  };

  function paintPackets() {
    let day = '';
    const rows = packets.map((p) => {
      const of = isoDay(new Date(p.time));
      const caption = of === day ? null : h('div', { class: 'md-day sec' }, when(p.time, 'weekshort'));
      day = of;
      return [caption, h('button', { class: 'xr-meta-row mono', type: 'button', 'aria-current': String(p === chosen), onclick: () => { chosen = p; paintPackets(); paintPacket(); } },
        `${when(p.time, 'time')}.${String(new Date(p.time).getMilliseconds()).padStart(3, '0')}`)];
    });
    // Nothing at all in the time is told from nothing that matches by what the left column heard.
    const empty = packets.length ? null : note(kinds && !kinds.packets ? 'Nothing was recorded in this time.' : older ? 'Nothing matches so far.' : 'Nothing matches in this time.');
    const top = middle.scrollTop;
    fill(middle, rows, empty, older ? h('button', { class: 'pill small md-more', type: 'button', onclick: (e) => more(e.currentTarget) }, 'Load older') : null);
    middle.scrollTop = top;
  }

  /** The newest packet with an item in it: a device sends empty frames too. */
  const firstWith = (list) => list.find((p) => /<(?:[\w.-]+:)?(?:Object|NotificationMessage)[\s>]/.test(p.xml)) || list[0] || null;

  /** What was found before goes at once: a value of it is not of what is chosen now. */
  function clear() {
    findTurn += 1;
    [packets, older, chosen, found] = [[], null, null, false];
    paintPacket();
    fill(middle, note('Reading…'));
  }

  async function find() {
    clear();
    const mine = findTurn;
    try {
      const got = await post('xrules/metadata/find', question());
      if (ended || mine !== findTurn) return;
      found = true;
      [packets, older, chosen] = [got.packets || [], got.older ?? null, firstWith(got.packets || [])];
      paintPackets();
      middle.scrollTop = 0;
      paintPacket();
    } catch (e) {
      if (!ended && mine === findTurn) fill(middle, failed(e));
    }
  }

  async function more(button) {
    const mine = findTurn;
    button.disabled = true;
    try {
      const got = await post('xrules/metadata/find', { ...question(), before: older });
      if (ended || mine !== findTurn) return;
      packets = packets.concat(got.packets || []);
      older = got.older ?? null;
      chosen ||= firstWith(packets);
      paintPackets();
      paintPacket();
    } catch (e) {
      if (ended || mine !== findTurn) return;
      button.disabled = false;
      button.after(failed(e));
    }
  }

  // ---------- right: the chosen packet

  /** A value of the tree: a button where it can be taken, else plain text. */
  const value = (text, sel, label) => (sel
    ? h('button', { class: 'xr-meta-val', type: 'button', title: text.length > 60 ? text.slice(0, 1000) : null, 'aria-label': `${label} ${short(text)}`, onclick: (e) => (row ? takeRow(sel, text) : offer(e.currentTarget, sel, text)) }, short(text, 60))
    : h('span', { class: 'sec' }, short(text, 60)));

  function paintPacket() {
    head.textContent = chosen ? `${when(chosen.time, 'date')}, ${when(chosen.time, 'time')}${chosen.cut ? ', only its begin is shown' : ''}` : '';
    asXml.disabled = !chosen;
    if (!chosen) { fill(packet); return; }
    const doc = raw ? null : new DOMParser().parseFromString(chosen.xml, 'text/xml');
    // A packet that was cut, or is no XML, has no tree: it is shown as it came.
    if (!doc || doc.getElementsByTagName('parsererror').length) {
      fill(packet, h('pre', { class: 'md-xml' }, painting.painted(painting.indented(chosen.xml))));
      return;
    }
    const lines = linesOf(doc.documentElement);
    fill(packet, lines.map((l) => h('div', { class: 'xr-meta-line', style: `padding-left:${Math.min(l.depth, 20) * 12}px` },
      h('span', { class: 'md-t' }, l.name),
      l.attrs.map((a) => h('span', { class: 'xr-meta-attr' }, h('span', { class: 'sec' }, a.name), value(a.value, a.sel, a.name))),
      l.text ? value(l.text.value, l.text.sel, l.name) : null)),
    lines.length >= LINES_AT_MOST ? note('The rest of this packet is in its XML.') : null);
    packet.scrollTop = 0;
  }

  // ---------- what is taken

  /** A value belongs to one kind of item: of another, what was chosen goes, after one question. */
  const replaces = (sel) => confirmDialog('Replace what was chosen?', { title: sel.what !== 'event' ? 'This is an object' : draft.what === 'event' ? 'This is another event' : 'This is an event', ok: 'Replace' });
  async function fit(sel) {
    if (!differsItem(draft, sel)) return true;
    if (hasChosen(draft) && !(await replaces(sel))) return false;
    if (ended) return false;
    draft = { what: sel.what, topic: sel.topic, where: [], picks: [] };
    return true;
  }

  /** One row is picked for: the press is all there is to do. Rows with nothing in them are nothing that is lost. */
  async function takeRow(sel, text) {
    const others = { where: draft.where, picks: draft.picks, [row.list]: draft[row.list].filter((_, at) => at !== row.at) };
    if (differsItem(draft, sel) && [...others.where, ...others.picks].some((x) => x.path) && !(await replaces(sel))) return;
    if (ended) return;
    apply(fillRow(draft, row, sel, text));
    close();
    dialog.close();
  }

  function offer(at, sel, text) {
    const rect = at.getBoundingClientRect();
    const same = !differsItem(draft, sel);
    const taken = same ? draft : { where: [], picks: [] };
    menuAt(rect.left, rect.bottom, [
      { label: 'Take as a value', disabled: taken.picks.length >= META.picks, run: async () => {
        if (!(await fit(sel))) return;
        draft = takeValue(draft, sel, kind);
        paintStrip();
        const fields = strip.querySelectorAll('ak-field');
        fields[fields.length - 1]?.focus?.();
      } },
      { label: `Only when it is “${short(text, 30)}”`, disabled: !oneLine(text) || taken.where.length >= META.where, run: async () => {
        if (!(await fit(sel))) return;
        if (!draft.where.some((w) => w.path === sel.path && w.value === text)) draft = { ...draft, where: [...draft.where, { path: sel.path, is: 'is', value: text }] };
        paintStrip();
      } },
    ], 'Value');
  }

  function paintStrip() {
    const cross = (label, run) => h('button', { class: 'xr-x', type: 'button', title: label, 'aria-label': label, onclick: run }, icon('close'));
    fill(strip,
      draft.where.map((w, i) => h('span', { class: 'xr-meta-chip', title: w.path }, h('span', {}, [w.path, IS_WORDS[w.is] || w.is, w.is === 'there' ? '' : `“${short(w.value || '', 30)}”`].filter(Boolean).join(' ')),
        cross(`Remove condition ${i + 1}`, () => { draft.where = draft.where.filter((_, at) => at !== i); paintStrip(); }))),
      draft.picks.map((p, i) => {
        const field = h('ak-field', { 'aria-label': `Name of value ${i + 1}`, value: p.name, maxlength: '24' });
        field.addEventListener('input', () => { p.name = String(field.value || ''); field.error = pickNameOk(p.name) ? '' : 'This name cannot be used.'; });
        return h('span', { class: 'xr-meta-chip', title: p.path }, field, h('span', { class: 'sec' }, p.path),
          cross(`Remove value ${i + 1}`, () => { draft.picks = draft.picks.filter((_, at) => at !== i); paintStrip(); }));
      }));
  }

  /** "Use": the names are the ones a rule writes into its texts, so they have to be good ones. */
  function use() {
    const names = draft.picks.map((p) => p.name);
    const wrong = names.find((n) => !pickNameOk(n));
    if (wrong !== undefined) throw new Error(`The name “${wrong}” cannot be used: a letter, then letters, digits and underscores, at most 24.`);
    const twice = names.find((n, i) => names.indexOf(n) !== i);
    if (twice !== undefined) throw new Error(`Two values are called “${twice}”.`);
    apply(draft);
  }

  const reread = () => { kind = null; sends(); find(); };
  range.addEventListener('change', () => { minutes = String(range.value); reread(); });
  const later = debounce(() => find(), 500);
  // Presses in quick succession are one question: the service reads every one to its end.
  const soon = debounce(() => find(), 200);
  search.addEventListener('input', () => later());

  const close = () => { ended = true; later.cancel(); soon.cancel(); };
  import('./metadata.js').then((m) => {
    if (ended) return;
    painting = m;
    formDialog({
      title: 'Pick from recordings',
      body,
      enter: false,
      // A press fills the one row: there is nothing to confirm.
      ...(row ? { primary: { label: 'Close', run: () => {} }, cancel: null } : { primary: { label: 'Use', run: use } }),
      discard: { changed: () => JSON.stringify(draft) !== original, title: 'Discard what was picked?' },
      ready: ({ dialog: d }) => {
        dialog = d;
        d.classList.add('xr-meta');
        paintStrip();
        reread();
      },
    }).then(close);
  }, () => {});
  return { end: () => { close(); dialog?.close(); } };
}
