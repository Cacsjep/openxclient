// XRules, the dialog of one node: its form (xnode.js) on a copy of the node, "Apply" and "Cancel", the node's own
// buttons at the left with what came of them, and the help of its kind (xhelp.js) behind a "?". Nothing reaches the
// rule but by "Apply"; the rule is stored by Save on the page.
import { h, fill, icon, kept, keep, dated, copyText } from './util.js';
import { formDialog } from './ui.js';
import { S, onReset } from './state.js';
import { nodeForm, hookAddress } from './xnode.js';
import { kindName, familyName, ICONS } from './xcanvas.js';
import { differs } from './xwords.js';
import { draftOf } from './xsecret.js';
import { HELP } from './xhelp.js';

const HELP_KEY = 'oxc.xrules.help'; // '1': the help was open in the dialog of a node
onReset(() => keep(HELP_KEY, null));

/** The kinds a rule starts at, which is what can be tried. */
export const STARTS = ['event', 'time', 'hook', 'modbus', 'mqtt', 'metadata', 'changed', 'button'];
const TEST_TIP = 'Shows what would happen now and changes nothing.';

/** A rich text of the help: `code` and **strong** marks in a string, { code } for what somebody typed. */
const rich = (text) => [].concat(text).map((part) => (typeof part !== 'string' ? h('code', {}, part.code)
  : part.split(/(`[^`]*`|\*\*[^*]*\*\*)/).map((x) => (x.length > 1 && x.startsWith('`') ? h('code', {}, x.slice(1, -1)) : x.startsWith('**') ? h('b', {}, x.slice(2, -2)) : x))));

/** A block of the help (xhelp.js). */
function block(b) {
  if (b.p) return h('p', {}, rich(b.p));
  if (b.quiet) return h('p', { class: 'sec' }, rich(b.quiet));
  if (b.lim) return h('p', { class: 'sec xr-limits' }, b.lim);
  if (b.h) return h('h4', {}, b.h);
  if (b.ul) return h('ul', {}, b.ul.map((x) => h('li', {}, rich(x))));
  if (b.kv) return h('div', { class: 'xr-kv' }, b.kv.map(([term, text]) => [h('span', { class: 'sec' }, term), h('span', {}, rich(text))]));
  if (b.code) return h('div', { class: 'xr-snip' }, b.code);
  if (b.snip) return h('div', { class: 'xr-snip xr-copy' }, b.snip,
    navigator.clipboard ? h('button', { class: 'pill tiny icon', type: 'button', title: 'Copy', 'aria-label': 'Copy', onclick: () => copyText(b.snip) }, icon('copy')) : null);
  if (b.marked) return h('div', { class: 'xr-snip' }, b.marked.map((x) => (typeof x === 'string' ? x : h('mark', {}, x.text, h('sup', {}, `{${x.name}}`)))));
  if (b.gets) return h('div', { class: 'xr-gets' }, b.gets.map(([name, value]) => [h('code', {}, `{${name}}`), value === null ? h('span', { class: 'sec' }, 'missing') : h('code', {}, value)]));
  return h('div', { class: 'xr-pair' }, b.pair.map((side) => h('div', {}, side.map(block))));
}

/**
 * Opens the dialog of node `id`. `page`: `node(id)`, `nodes()` and `wires()` (the rule as the canvas has it),
 * `stored(id)`, `points()`, `connectors()`, `apply(node)`, `save()`, `test(id)`, `press(id)`, `readNow(id)` (each a promise),
 * `runNow(id)` (asks first; true once it ran), `blocked()` and `pressBlocked()` (why a button is off, or ''), and
 * `closed(dialog)`. Answers { changed(), apply(), close(), refresh(), redraw(), ran(row) }, or null.
 */
export function nodeDialog(id, page) {
  const original = page.node(id);
  if (!original) return null;
  const kind = original.kind;
  let copy = draftOf(original);
  let done = false; // applied or dropped: nothing more is taken from the form
  const changed = () => !done && differs(copy, original);
  const entry = HELP[kind];
  let open = !!entry && kept(HELP_KEY) === '1';
  let d = null;
  let name = null; // the node's own name in the title
  const help = h('aside', { class: 'xr-help', hidden: true, 'aria-label': 'Help' });
  const nodes = () => page.nodes().map((n) => (n.id === id ? copy : n));

  const drawHelp = () => {
    help.hidden = !open;
    d?.classList.toggle('xr-helped', open);
    if (!open) return;
    const context = { address: kind === 'hook' ? hookAddress(page.stored(id)) : '' };
    const at = help.scrollTop;
    fill(help, ['does', 'use', 'values', 'wiring', 'limits'].flatMap((part) => entry[part]?.(copy, context) || []).map(block),
      S.docs ? h('p', {}, h('a', { href: `docs/guide/xrules/index.html#${entry.doc}`, target: '_blank', rel: 'noopener' }, 'Read more in the documentation')) : null);
    help.scrollTop = at;
  };

  const makeForm = () => nodeForm({ node: () => copy, update: (next) => { copy = next; typed(); }, nodes, wires: page.wires, stored: () => page.stored(id), points: page.points, connectors: page.connectors });
  let form = null;

  // ---------- the node's own buttons

  const got = h('span', { class: 'xr-got sec', role: 'status' });
  let said = null; // { ok, text } of the last button, or null
  let awaits = null; // a run was asked for: whether its line of the log is a test, else null
  let asked = 0; // only the answer to the last question is shown
  let reading = false;
  const buttons = []; // [button, tip, why()]
  const button = (text, act, why, tip = '') => {
    const b = h('button', { class: 'pill small', type: 'button', onclick: () => { said = null; awaits = null; act(); refresh(); } }, text);
    buttons.push([b, tip, why, text]);
    return b;
  };
  const say = (ok, text) => { said = { ok, text }; refresh(); };
  const failed = (mine) => (e) => { if (mine === asked && !done) { awaits = null; reading = false; say(false, e.message); } };
  /** A run is asked for: until its line comes, it is said that it was. */
  const sent = (test, run) => {
    const mine = ++asked;
    awaits = test;
    say(true, 'Sent. What came of it is a line of the log.');
    run().catch(failed(mine));
  };
  const stored = () => (changed() ? 'Apply and save first' : page.blocked());
  const bar = h('span', { class: 'xr-runbar at-start' },
    familyName(kind) === 'Action' ? button('Run now', () => {
      awaits = true;
      page.runNow(id).then((ran) => { if (!ran) awaits = null; });
    }, stored) : null,
    kind === 'modbus' ? button('Read now', () => {
      const mine = ++asked;
      reading = true;
      page.readNow(id).then((r) => { if (mine === asked && !done) { reading = false; say(r.ok, r.ok ? `Read: ${r.said}` : r.said); } }, failed(mine));
    }, stored) : null,
    kind === 'button' ? button('Press', () => sent(false, () => page.press(id)), () => (changed() ? 'Apply and save first' : page.pressBlocked())) : null,
    STARTS.includes(kind) ? button('Test', () => sent(true, () => page.test(id)), stored, TEST_TIP) : null,
    got);

  function refresh() {
    let why = '';
    for (const [b, tip, reason, text] of buttons) {
      const off = reason();
      why ||= off;
      b.disabled = !!off || (reading && text === 'Read now');
      if (off || tip) b.dataset.tip = off || tip; else delete b.dataset.tip;
    }
    got.textContent = why || said?.text || '';
    got.title = got.textContent;
    got.classList.toggle('bad', !why && said?.ok === false);
  }

  /** Something of the node was typed or chosen. */
  function typed() {
    said = null;
    awaits = null;
    if (name) name.textContent = copy.label && copy.label !== kindName(kind) ? copy.label : '';
    refresh();
    drawHelp();
  }

  // ---------- the dialog

  const apply = () => {
    if (done) return;
    const is = changed();
    done = true;
    if (is) page.apply(copy);
  };
  const handle = {
    changed,
    apply: () => { apply(); d?.close(); },
    close: () => { done = true; d?.close(); },
    refresh,
    /** The data points or connectors arrived: the lists of the form are made anew. */
    redraw: () => {
      // Not made anew where a connector is chosen: one made from its list is chosen by the form that asked.
      if (!done && ['modbus', 'modbusWrite', 'mqtt', 'mqttSend'].includes(kind)) return form.redraw();
      // Its picker asks the service itself: the form is only drawn again, so that what the picker answers is taken.
      if (!done && kind === 'changed') return form.redraw();
      if (done || !['compare', 'point'].includes(kind)) return;
      const next = makeForm();
      form.el.replaceWith(next.el);
      form.end();
      form = next;
    },
    ran: (row) => {
      if (done || row.test !== awaits) return;
      awaits = null;
      const action = (row.detail?.actions || []).find((a) => a.node === id);
      const stop = (row.detail?.stops || [])[0];
      say(!(row.detail?.actions || []).some((a) => !a.ok), [dated(row.outcome), action?.said || stop?.said].filter(Boolean).join(': '));
    },
  };

  form = makeForm();
  formDialog({
    title: kindName(kind),
    body: [h('div', { class: 'xr-cols' }, form.el, help)],
    primary: { label: 'Apply', run: apply },
    discard: { changed, title: 'Discard the changes of this node?' },
    ready: ({ save, dialog }) => {
      d = dialog;
      d.classList.add('xr-dlg', `xr-f-${familyName(kind).toLowerCase()}`);
      const header = d.querySelector(':scope > dialog > header');
      name = h('small', { class: 'sec' });
      header.querySelector('h2').before(h('span', { class: 'xr-tint' }, icon(ICONS[kind])));
      header.querySelector('h2').after(name);
      if (entry) {
        const q = h('button', { class: 'pill small icon xr-q', type: 'button', title: 'Help', 'aria-label': 'Help', 'aria-pressed': String(open) }, icon('help'));
        q.addEventListener('click', () => {
          open = !open;
          q.setAttribute('aria-pressed', String(open));
          keep(HELP_KEY, open ? '1' : null);
          drawHelp();
        });
        header.querySelector('[data-close]').before(q);
      }
      save.parentElement.prepend(bar);
      d.addEventListener('keydown', (e) => {
        if (!(e.ctrlKey || e.metaKey) || e.altKey || e.key.toLowerCase() !== 's') return;
        e.preventDefault();
        e.stopPropagation();
        save.focus(); // what is half typed in a field is taken first
        page.save();
      });
      name.textContent = copy.label && copy.label !== kindName(kind) ? copy.label : '';
      refresh();
      drawHelp();
    },
  }).then(() => {
    done = true;
    form.end();
    page.closed(handle);
  });
  return handle;
}
