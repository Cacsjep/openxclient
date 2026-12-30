// Pieces several views share: a dialog with a form, a menu at the pointer, tables that are comfortable to read.
import { openPopup } from '../kit/kit.js';
import { h, fill, ic, icon, toast, byName, bytes, kept, keep, matches, findToggle } from './util.js';
import { download, putFileWatched } from './api.js';
import { isAdminUser, ADMIN_WHY } from './state.js';

/** "AB" of "Anna Berg", "AN" of "anna": the initials a face shows. */
export const initials = (name) => { const w = String(name).replace(/^.*\\/, '').split(/[\s._-]+/).filter((x) => /^\p{L}/u.test(x)); return (w.length > 1 ? w[0][0] + w[w.length - 1][0] : (w[0] || '?').slice(0, 2)).toUpperCase(); };
/** People as a row of overlapping initials, "+N" for the rest; all names are its label and its tip. */
export function faces(names, most = 7) {
  const all = [...names].sort(byName);
  return h('span', { class: 'faces', role: 'img', 'aria-label': all.join(', '), 'data-tip': all.join('\n') },
    all.slice(0, most).map((n) => h('span', { class: 'face' }, initials(n))), all.length > most ? h('span', { class: 'face more' }, `+${all.length - most}`) : null);
}

/**
 * The cameras of an export, an evidence lock or a retrieval: one a line with a small tick, the first one ticked, in a list of its
 * own height that scrolls; a name too long for the line is cut, whole in the tip. One with `off` (a word why) is greyed and cannot be ticked. `.el` is null with one camera only, `.ids()` the ticked ones.
 */
export function cameraTicks(cameras) {
  const picks = cameras.length > 1 ? cameras.map((c, i) => h('ak-check', { class: 'small', checked: (i === 0 && !c.off) || null, disabled: !!c.off, dataset: { id: c.id }, 'data-tip': c.name }, h('span', { class: 'nm' }, c.name), c.off ? h('span', { class: 'sec' }, c.off) : null)) : [];
  return {
    el: picks.length ? h('div', { class: 'cam-ticks' }, h('span', { class: 'cap' }, 'Cameras'), h('div', { class: 'cam-ticks-in', role: 'group', 'aria-label': 'Cameras' }, picks)) : null,
    ids: () => (picks.length ? picks.filter((p) => p.checked).map((p) => p.dataset.id) : cameras.map((c) => c.id)),
  };
}

/** A state with its icon and word, never by colour alone: `tone` "on", "warn", "bad", "acc" (the accent) colours the icon, "off" greys both. `cls` "wraps" for a sentence. */
export const said = (iconName, word, tone = '', cls = '') => h('span', { class: ['said', tone && `t-${tone}`, cls].filter(Boolean).join(' ') }, icon(iconName), word);
/** Whether a device or its hardware is switched on in Milestone. */
export const enabledWord = (on) => (on ? said('done', 'Enabled', 'on') : said('minuscircle', 'Disabled', 'off'));
/** A chip that names a thing: icon and name, no button. `acc` gives the icon the accent. */
export const tag = (iconName, text, { tip = null, acc = false } = {}) => h('span', { class: `tag-chip${acc ? ' acc' : ''}`, title: tip }, icon(iconName), h('span', {}, text));
export const tags = (...list) => h('span', { class: 'tag-chips' }, list);
/**
 * A thin bar of parts `[count, tone, label, text]`: `tone` "ok", "warn", "bad", "off", "fill" (how full something is while nothing is
 * wrong with it), "lock" (under evidence lock) or none (what is left). A part of nothing is left out, and with none at all the bar is its track. Its label and tip say
 * the parts (`text` instead of the count); beside "warn" and "bad" stands `said` or an icon with its words.
 */
export function shareBar(parts) {
  const shown = parts.filter((x) => x[0] > 0);
  const words = shown.map((x) => `${x[2]}: ${x[3] || x[0].toLocaleString()}`).join(', ');
  return h('span', { class: 'share-bar', role: 'img', 'aria-label': words || 'No figures', 'data-tip': words || null },
    shown.length ? shown.map((x) => h('i', { class: x[1] ? `is-${x[1]}` : null, style: `flex-grow:${x[0]}` })) : h('i', { style: 'flex-grow:1' }));
}

/**
 * How full a storage is, `used` and `free` in bytes, `tone` the colour of what is used. What evidence locks keep
 * (`locked`, a part of `used`) comes first, in blue; the rest keeps `tone`.
 */
export function storageBar(used, free, tone, locked = 0) {
  const parts = locked > 0 ? [[locked, 'lock', 'Evidence locked', bytes(locked)], [used - locked, tone, 'Used, not locked', bytes(used - locked)]] : [[used, tone, 'Used', bytes(used)]];
  return shareBar([...parts, [free, '', 'Free', bytes(free)]]);
}

/** Runs a job and says what went wrong, if anything did. Answers whether it went well. */
export async function run(job, said) {
  try {
    await job();
    if (said) toast(typeof said === 'function' ? said() : said, { kind: 'ok' });
    return true;
  } catch (e) {
    toast(e.message, { kind: 'bad' });
    return false;
  }
}

/** A button switched off while it works loses the focus, and the keys of the dialog (Escape, Tab) go nowhere: to the first control of the step then, else to `button`. */
export const keepFocus = (button, panel = null) => setTimeout(() => {
  if (document.activeElement && document.activeElement !== document.body) return;
  (panel?.querySelector('button:not([disabled]), input:not([disabled], [type=number]), textarea:not([disabled]), [tabindex="0"]') || button).focus();
}, 0);

/**
 * A field for a key that goes to another server: the browser must not put a saved password into it. The kit sets
 * autocomplete="off" on its input whatever the element says, which browsers do not heed for a password; the input is
 * there once the element is in the page.
 */
export function unfilled(field) {
  const set = () => { const input = field.querySelector('input'); input?.setAttribute('autocomplete', 'new-password'); return !!input; };
  if (!set()) {
    const made = new MutationObserver(() => { if (set()) made.disconnect(); });
    made.observe(field, { childList: true });
  }
  return field;
}

/**
 * A dialog with a form. `primary.run({ say })` saves: when it throws, the sentence is shown and the
 * dialog stays; `remove.run()` is a red button on the left that must be pressed twice.
 * Resolves to "saved", "removed" or "" when it was closed. `ready({ save, dialog })` is given the saving
 * button and the dialog before it opens, for one that enables the button only when something was typed.
 * While a job runs its button turns and the dialog cannot be closed: what was sent is not taken
 * for cancelled, and nothing is started twice. A job ends when Milestone has answered and the page
 * shows it; `say(text)` tells under the form how far it is. `enter: false` leaves saving to the
 * button alone. `cancel: null` leaves the second button out (a dialog that only shows).
 * With `discard` (`{ changed: () => bool, title }`) Cancel, ✕ and Escape ask `title` first while something was
 * changed, and a press beside it does not close then.
 * Passwords typed into it go when it closes.
 */
export function formDialog({ title, wide = false, body, primary, remove = null, ready = null, enter = true, cancel: cancelText = 'Cancel', discard = null }) {
  return new Promise((resolve) => {
    const error = h('p', { class: 'form-error', hidden: true, role: 'alert' });
    const far = h('p', { class: 'form-busy', hidden: true, role: 'status' });
    const save = h('button', { slot: 'foot', class: `pill ${primary.danger ? 'danger' : 'primary'}`, type: 'button' }, primary.label);
    const cancel = cancelText === null ? null : h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true }, cancelText); // none where the primary button only closes
    const gone = remove && h('button', { slot: 'foot', class: 'pill danger at-start', type: 'button', 'data-confirm': 'Press again to confirm' }, remove.label);
    const d = h('ak-dialog', { label: title, class: wide ? 'wide' : '' }, body, far, error, gone, cancel, save);
    let result = '';
    let busy = false;
    const say = (text) => { far.textContent = text || ''; far.hidden = !text; };
    const act = async (job, outcome, button) => {
      if (busy) return;
      busy = true;
      error.hidden = true;
      const buttons = [save, cancel, gone].filter(Boolean).map((b) => [b, b.disabled]);
      for (const [b] of buttons) b.disabled = true;
      button.classList.add('busy');
      d.toggleAttribute('fixed', true); // no close button, not by Escape, not by a press beside it
      try {
        if ((await job({ say, label: (text) => { save.textContent = text; } })) === false) return;
        result = outcome;
        busy = false;
        d.close();
      } catch (e) {
        error.textContent = e.message;
        error.hidden = false;
        keepFocus(button);
      } finally {
        busy = false;
        say('');
        button.classList.remove('busy');
        d.toggleAttribute('fixed', false);
        for (const [b, off] of buttons) b.disabled = off;
      }
    };
    save.addEventListener('click', () => act(primary.run, 'saved', save));
    gone?.addEventListener('click', () => act(remove.run, 'removed', gone));
    d.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && busy) { e.preventDefault(); return; }
      if (enter && e.key === 'Enter' && !e.shiftKey && !e.target.closest('textarea, button, [role="listbox"], [aria-haspopup], [role="searchbox"], [type="search"]') && e.target.type !== 'search' && e.target.closest('input')) {
        e.preventDefault();
        save.click();
      }
    });
    d.addEventListener('close', (e) => {
      // A select inside that closes its list makes the kit's dialog say "close" too: only a real closing counts.
      if (e.target !== d || d.querySelector('dialog')?.open) return;
      if (busy && !d.dataset.gone) { d.open(); return; } // the browser closed it all the same (Escape twice): it stays until the job is over
      resolve(result);
      // After the caller has read them: nothing of a password outlives its dialog.
      setTimeout(() => { for (const f of d.querySelectorAll('ak-field[type="password"]')) f.value = ''; }, 0);
      setTimeout(() => d.remove(), 400);
    });
    // What was typed is not lost to a press beside the dialog: from then on it closes by its buttons and Escape only.
    const typed = typedIn(d);
    let asking = false;
    const drop = async () => {
      if (busy || asking) return;
      asking = true;
      try { if (await confirmDialog('', { title: discard.title, ok: 'Discard', danger: true })) d.close(); } finally { asking = false; }
    };
    d.addEventListener('click', (e) => { // before the kit's own listener, which closes
      const beside = e.target === d.querySelector('dialog');
      const closing = e.target.closest?.('[data-close]');
      if (!beside && !closing) return;
      if (discard?.changed()) { e.stopPropagation(); if (closing) drop(); }
      else if (beside && typed()) e.stopPropagation();
    }, true);
    if (discard) d.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !e.defaultPrevented && discard.changed()) { e.preventDefault(); drop(); } });
    document.body.append(d);
    ready?.({ save, dialog: d });
    d.open();
    setTimeout(() => (d.querySelector('.ak-body input:not([type=checkbox])') || (primary.danger ? cancel : save)).focus(), 50);
  });
}

/**
 * Notes when something is typed or chosen in a dialog (its `input` and `change`), and answers whether anything was:
 * what a dialog started with and what was only looked at is no change.
 */
export function typedIn(d) {
  const typed = () => { d.dataset.typed = '1'; };
  d.addEventListener('input', typed);
  d.addEventListener('change', typed);
  return () => !!d.dataset.typed;
}

/** Asks a name in a dialog of its own; `run(name)` does the work while the dialog turns. */
export const askName = (title, start, label, run) => {
  const field = h('ak-field', { label: 'Name', value: start, maxlength: '256' });
  return formDialog({ title, body: [field], ready: () => setTimeout(() => field.focus?.(), 60), primary: { label, run: () => run(String(field.value || '').trim()) } });
};

/**
 * A question before something is done. Resolves to whether it was confirmed. With `run` the
 * confirming button does the work itself: it turns while Milestone is at it, the dialog stays
 * until `run` is over (the page shows the new state by then), and stays open with the sentence
 * should it fail. `body` are more things to show under the question, `danger` paints the button red.
 */
export async function confirmDialog(question, { title = 'Are you sure?', ok = 'OK', cancel = 'Cancel', danger = false, run = null, body = null, wide = false } = {}) {
  return (await formDialog({ title, wide, cancel, enter: false, body: [question ? h('p', { class: 'ak-ask' }, question) : null, body], primary: { label: ok, danger, run: run || (() => {}) } })) === 'saved';
}

/** Whether a key asks for the menu of what has the focus. */
export const isMenuKey = (e) => e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey);
/**
 * What cards and rows of a list share, whatever was painted into `box`: the right mouse button and the menu key open
 * `menu(row, x, y)`, the arrows go from row to row (sideways too for cards, `across`) and tell `moved(row)`, Enter runs
 * `open(row)`, the Delete key `del(row)`. What is not given does nothing.
 */
export function rowKeys(box, selector, { menu = null, del = null, open = null, moved = null, across = false }) {
  const at = (e) => { const row = e.target.closest?.(selector); return row && box.contains(row) ? row : null; };
  if (menu) box.addEventListener('contextmenu', (e) => { const row = at(e); if (!row) return; e.preventDefault(); menu(row, e.clientX, e.clientY); });
  box.addEventListener('keydown', (e) => {
    const row = at(e);
    if (!row || e.target !== row) return; // a button inside the row has the key for itself
    const step = { ArrowDown: 1, ArrowUp: -1, ...(across ? { ArrowRight: 1, ArrowLeft: -1 } : {}) }[e.key];
    if (step) {
      const rows = [...box.querySelectorAll(selector)];
      const next = rows[Math.max(0, Math.min(rows.length - 1, rows.indexOf(row) + step))];
      next.focus();
      moved?.(next);
    } else if (e.key === 'Enter' && open) open(row);
    else if (e.key === 'Delete' && del) del(row);
    else if (menu && isMenuKey(e)) { const b = row.getBoundingClientRect(); menu(row, b.left + 40, b.bottom); } else return;
    e.preventDefault();
  });
}

/**
 * A handle that is dragged to change a width: `begin(e)` at the press, `move(e)` while it is dragged, `end()` once the press is over,
 * however it ended (a release and a cancelled press both lose the pointer). `step(by)` is a step of ← and → (24 px, to the right
 * more), and those keys stay with the handle; `reset()` is a double press. It has the class `on` while it is dragged.
 */
export function divider(handle, { begin = null, move, end = null, step = null, reset = null }) {
  handle.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    handle.setPointerCapture(e.pointerId);
    begin?.(e);
    handle.classList.add('on');
    handle.addEventListener('pointermove', move);
    handle.addEventListener('lostpointercapture', () => { handle.removeEventListener('pointermove', move); handle.classList.remove('on'); end?.(); }, { once: true });
  });
  if (reset) handle.addEventListener('dblclick', reset);
  if (step) handle.addEventListener('keydown', (e) => { const by = { ArrowRight: 24, ArrowLeft: -24 }[e.key]; if (by) { e.preventDefault(); e.stopPropagation(); step(by); } });
}

/** Closes every dialog and menu, whatever it is doing: nobody is signed in any more, or the shell is built again. */
export function closeDialogs() {
  shut?.();
  for (const d of document.querySelectorAll('ak-dialog')) {
    d.dataset.gone = '1';
    d.removeAttribute('fixed');
    try { d.close(); } catch { /* not open */ }
    setTimeout(() => d.remove(), 0);
  }
  for (const d of atWork.values()) d.dataset.gone = '1'; // also one that has not come up yet
  atWork.clear();
}

const atWork = new Map(); // what `working` is doing right now, by key, with its dialog
/**
 * Something that was started without a dialog (a menu, a drop, a key): nothing else can be
 * started while it runs, a small dialog says what is being done once it takes a moment, and it
 * stays open with the sentence should it fail. `job` ends when the page shows the new state;
 * `said` is the message when it went well. Answers whether it did. `key` names what it works on:
 * a second start on the same thing while the first runs does nothing.
 */
export async function working(text, job, said = '', key = text) {
  if (atWork.has(key)) return false;
  const error = h('p', { class: 'form-error', hidden: true, role: 'alert' });
  const line = h('p', { class: 'form-busy', role: 'status' }, text);
  const close = h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true, hidden: true }, 'Close');
  const d = h('ak-dialog', { label: text.replace(/…$/, ''), fixed: true, class: 'working' }, line, error, close);
  let closed = false;
  d.addEventListener('close', (e) => { if (e.target === d && !d.querySelector('dialog')?.open) { closed = true; setTimeout(() => d.remove(), 400); } });
  // While it works it does not close: a second Escape would close a dialog that refused the first.
  d.addEventListener('keydown', (e) => { if (e.key === 'Escape' && d.hasAttribute('fixed')) e.preventDefault(); });
  let shown = false;
  const show = () => { if (shown || d.dataset.gone) return; shown = true; document.body.append(d); d.open(); };
  const late = setTimeout(show, 350); // what is over at once shows no dialog
  atWork.set(key, d);
  try {
    await job();
    clearTimeout(late);
    if (shown) d.close();
    if (said && !d.dataset.gone) toast(typeof said === 'function' ? said() : said, { kind: 'ok' });
    return true;
  } catch (e) {
    clearTimeout(late);
    if (d.dataset.gone) return false; // signed out meanwhile
    if (closed) { toast(e.message, { kind: 'bad' }); return false; } // its dialog is gone: said all the same
    show();
    line.hidden = true;
    error.textContent = e.message;
    error.hidden = false;
    close.hidden = false;
    d.toggleAttribute('fixed', false);
    return false;
  } finally { if (atWork.get(key) === d) atWork.delete(key); }
}

/**
 * Does the same to several things, one after another, and shows how far it is ("3 of 7 · name").
 * `items` with `name(item)` and `job(item)`; `after()` runs once at the end (reading the tree
 * again) while the dialog still stands. It can be stopped: what is in work is finished, the rest
 * is left. What failed is listed, and then the dialog stays until it is closed. Resolves to
 * { done, failed: [{ item, error }], left } when it closes. `stop()` is asked before each item:
 * true ends it as the button does (the page it worked for is gone).
 */
export function progressDialog({ title, items, name, job, after = null, doing = '', stop: gone = () => false }) {
  return new Promise((resolve) => {
    const done = [];
    const failed = [];
    let stopped = false;
    let over = false;
    const bar = h('ak-progress', { label: title, value: 0 });
    const line = h('p', { class: 'form-busy', role: 'status' });
    const list = h('div', { class: 'group progress-failed', hidden: true });
    const sum = h('p', { class: 'sec', hidden: true });
    const stop = h('button', { slot: 'foot', class: 'pill', type: 'button' }, 'Stop');
    const close = h('button', { slot: 'foot', class: 'pill primary', type: 'button', 'data-close': true, hidden: true }, 'Close');
    const d = h('ak-dialog', { label: title, fixed: true, class: 'wide working' }, bar, line, sum, list, stop, close);
    stop.addEventListener('click', () => { stopped = true; stop.disabled = true; stop.textContent = 'Stopping…'; });
    d.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !over) e.preventDefault(); });
    d.addEventListener('close', (e) => {
      if (e.target !== d) return;
      if (!over && !d.dataset.gone) { d.open(); return; }
      stopped = true;
      resolve({ done, failed, left: items.length - done.length - failed.length });
      setTimeout(() => d.remove(), 400);
    });
    document.body.append(d);
    d.open();
    (async () => {
      for (let i = 0; i < items.length && !stopped && !gone(); i++) {
        line.textContent = `${i + 1} of ${items.length} · ${doing ? `${doing} ` : ''}${name(items[i])}`;
        try { await job(items[i]); done.push(items[i]); } catch (e) {
          failed.push({ item: items[i], error: e.message });
          list.hidden = false;
          list.append(h('div', { class: 'row' }, h('span', { class: 'grow' }, h('span', { class: 'title' }, name(items[i])), h('span', { class: 'sub bad' }, e.message))));
        }
        bar.value = Math.round(((i + 1) / items.length) * 100);
      }
      stop.hidden = true;
      if (after) { line.textContent = 'Reading the result…'; try { await after({ done, failed }); } catch { /* the next reading shows it */ } }
      over = true;
      const left = items.length - done.length - failed.length;
      if (!failed.length && !left) { d.close(); return; }
      // Something failed or was left: it stays open and says so.
      line.hidden = true;
      bar.hidden = true;
      sum.hidden = false;
      sum.textContent = [`${done.length} of ${items.length} done`, failed.length ? `${failed.length} failed` : null, left ? `${left} not started` : null].filter(Boolean).join(' · ');
      close.hidden = false;
      d.toggleAttribute('fixed', false);
    })();
  });
}

/**
 * Asked before a page with unsaved changes is left. Resolves to "save", "discard" or "" (stay).
 * Without `canSave` (a page that cannot save from here) only "Discard" and "Stay" are offered.
 */
export function unsavedDialog(canSave) {
  return new Promise((resolve) => {
    let result = '';
    const button = (text, cls, outcome) => h('button', { slot: 'foot', class: `pill ${cls}`, type: 'button', onclick: () => { result = outcome; d.close(); } }, text);
    const d = h('ak-dialog', { label: 'Unsaved changes' }, h('p', {}, canSave ? 'The changes on this page are not saved. Save them before leaving?' : 'The changes on this page are not saved.'),
      button('Stay', '', ''), button('Discard', 'danger', 'discard'), canSave ? button('Save', 'primary', 'save') : null);
    d.addEventListener('close', (e) => {
      if (e.target !== d || d.querySelector('dialog')?.open) return;
      resolve(result);
      setTimeout(() => d.remove(), 400);
    });
    document.body.append(d);
    d.open();
  });
}

/** A field with its caption above, for a dialog. */
export function field(label, props = {}) {
  return h('ak-field', { label, ...props });
}

// Escape closes a list, a menu or a calendar that is open, not the dialog it lies in: the kit takes the key for the panel, but
// the browser would close the dialog all the same. Here once, before the panel's own listener. A tooltip only goes away: were it
// left to take the key, a dialog would close without its question about what was changed. (The check scripts load this module without a browser.)
globalThis.addEventListener?.('keydown', (e) => {
  if (e.key !== 'Escape') return;
  dropTip();
  if (document.querySelector('.ak-pop:popover-open')) e.preventDefault();
}, true);

/** Takes the tooltip away that shows: the kit does it when the pointer leaves an element with a tip, so it is told so. */
export function dropTip() {
  if (!document.querySelector('.ak-tip:popover-open')) return;
  const left = h('i', { hidden: true, 'data-tip': ' ' });
  document.body.append(left);
  left.dispatchEvent(new PointerEvent('pointerout', { bubbles: true }));
  left.remove();
}

let shut = null;
/**
 * A short list of things to do, opened at the pointer. `items`: { label, icon, danger, disabled, key, run } or null for nothing,
 * { sep: true } for a line between groups; `tone` is a class for the icon's colour; `key` is the key that does the same where the menu was opened (shown, not bound).
 * An entry with `items` instead of `run` opens them beside it (under the mouse, at a press, by → or Enter; ← goes back).
 * With `end` its right edge lies at the point.
 * No line above the entries says what they act on (the user knows what was pressed): `title` only names the menu for a screen reader.
 */
export function menuAt(x, y, items, title = '', { end = false } = {}) {
  shut?.();
  const anchor = h('div', { class: 'menu-anchor' });
  anchor.style.left = `${x}px`;
  anchor.style.top = `${y}px`;
  const from = document.activeElement;
  let panel = null;
  const clean = () => { panel?.closeSub(); anchor.remove(); panel?.remove(); shut = null; if (panel?.contains(document.activeElement) || document.activeElement === document.body) from?.focus?.(); };
  panel = menuPanel(items, title, () => shut?.());
  if (!panel) return;
  // Over an open dialog the menu lies in it: what is outside takes no press then.
  ([...document.querySelectorAll('dialog[open]')].pop() || document.body).append(anchor, panel);
  const close = openPopup(panel, anchor, { gap: 2, align: end ? 'end' : 'start', onClose: clean });
  shut = () => { close(); clean(); };
  setTimeout(() => { if (panel.isConnected) panel.mark(0); }, 0);
}

let suggests = 0;
/**
 * Offers texts below an `ak-field` while the focus is in it: those of `options()` ([{ text, hint? }]) that contain what is typed.
 * ↑ and ↓ mark one, Enter or a press takes it: the field says "input", then `took` is called. Escape closes the list. Answers
 * what ends it.
 */
export function suggest(el, options, took) {
  const input = el.querySelector('input');
  const id = `suggest-${suggests += 1}`;
  let panel = null;
  let close = null;
  let marked = -1;
  const end = () => {
    close?.();
    panel?.remove();
    panel = close = null;
    input.setAttribute('aria-expanded', 'false');
    input.removeAttribute('aria-activedescendant');
  };
  const mark = (at) => {
    marked = at;
    [...panel.children].forEach((o, i) => { o.classList.toggle('on', i === at); o.setAttribute('aria-selected', String(i === at)); });
    input.setAttribute('aria-activedescendant', `${id}-${at}`);
    panel.children[at].scrollIntoView({ block: 'nearest' });
  };
  const take = (text) => { end(); el.value = text; el.dispatchEvent(new Event('input', { bubbles: true })); took?.(); };
  const show = () => {
    end();
    const typed = input.value.trim().toLowerCase();
    const list = options().filter((o) => o.text.toLowerCase().includes(typed) && o.text.toLowerCase() !== typed).slice(0, 8);
    if (!list.length) return;
    marked = -1;
    // Inside the field, so that a press in it does not leave the field.
    panel = h('div', { class: 'ak-list menu', role: 'listbox', id, 'aria-label': 'Suggestions' }, list.map((o, i) => h('div', { class: `ak-opt${o.hint ? ' has-hint' : ''}`, role: 'option', id: `${id}-${i}`, 'aria-selected': 'false',
      onpointerdown: (e) => e.preventDefault(), onpointermove: () => { if (marked !== i) mark(i); }, onclick: (e) => { e.stopPropagation(); take(o.text); } }, h('span', {}, o.text, o.hint ? h('small', {}, o.hint) : null))));
    el.append(panel);
    close = openPopup(panel, el.querySelector('.ak-fb'), { match: true, gap: 4, onClose: end });
    input.setAttribute('aria-expanded', 'true');
  };
  const keys = (e) => {
    const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (by) {
      e.preventDefault();
      if (!panel) show();
      if (panel) mark((marked < 0 ? (by > 0 ? 0 : panel.children.length - 1) : marked + by + panel.children.length) % panel.children.length);
    } else if (e.key === 'Enter' && panel && marked >= 0) {
      e.preventDefault();
      e.stopPropagation();
      take(panel.children[marked].querySelector('span').firstChild.data);
    }
  };
  for (const [name, value] of Object.entries({ role: 'combobox', 'aria-expanded': 'false', 'aria-controls': id, 'aria-autocomplete': 'list' })) input.setAttribute(name, value);
  input.addEventListener('focus', show);
  input.addEventListener('input', show);
  input.addEventListener('blur', end);
  input.addEventListener('keydown', keys);
  if (document.activeElement === input) show();
  return end;
}

/** The panel of a menu with its keys; a further panel of an entry lies inside it, so a press there is no press outside. */
function menuPanel(items, title, end, back = null) {
  // What deletes or removes stands apart below a line. Lines only between entries: none at either end and never two together.
  const given = items.filter(Boolean);
  const bad = given.findIndex((x) => x.danger);
  if (bad > 0) given.splice(bad, 0, { sep: true });
  const list = [];
  for (const x of given) if (!x.sep || (list.length && !list[list.length - 1].sep)) list.push(x);
  if (list[list.length - 1]?.sep) list.pop();
  if (!list.some((x) => !x.sep)) return null;
  // The column of icons is there only when an entry has one.
  const icons = list.some((x) => x.icon);
  const panel = h('div', { class: `ak-list menu${icons ? ' ak-icons' : ''}`, role: 'menu', 'aria-label': title || null }, list.map((item, i) => item.sep ? h('div', { class: 'menu-sep', role: 'separator' }) : h('div', { class: `ak-opt${item.danger ? ' danger' : ''}${item.items ? ' has-sub' : ''}`, role: 'menuitem', tabindex: '-1', 'aria-disabled': item.disabled ? 'true' : null, 'aria-haspopup': item.items ? 'menu' : null, 'aria-keyshortcuts': item.key || null, dataset: { at: i }, prop: { innerHTML: `${icons ? (item.icon ? ic(item.icon, item.tone) : '<i></i>') : ''}<span></span>${item.key ? '<kbd class="menu-key"></kbd>' : ''}${item.items ? ic('chevron', 'sub') : ''}` } })));
  const all = [...panel.querySelectorAll(':scope > .ak-opt')];
  all.forEach((o) => { const item = list[Number(o.dataset.at)]; o.querySelector('span').textContent = item.label; if (item.hint) { o.classList.add('has-hint'); o.querySelector('span').append(h('small', {}, item.hint)); } if (item.key) o.querySelector('.menu-key').textContent = item.key; });
  // The keys pass over what cannot be chosen.
  const opts = all.filter((o) => o.getAttribute('aria-disabled') !== 'true');
  const mine = (e) => e.target.closest?.('[role="menu"]') === panel;
  let sub = null; // { o, close }
  let timer = null;
  const subClose = () => { clearTimeout(timer); if (!sub) return; const s = sub; sub = null; s.panel.closeSub(); s.close(); s.o.setAttribute('aria-expanded', 'false'); };
  const subOpen = (o, focus) => {
    clearTimeout(timer);
    if (sub?.o === o) { if (focus) sub.panel.mark(0); return; }
    subClose();
    const r = o.getBoundingClientRect();
    const at = h('div', { class: 'menu-anchor' });
    at.style.left = `${r.right + 2}px`;
    at.style.top = `${r.top - 4}px`;
    const inner = menuPanel(list[Number(o.dataset.at)].items, '', end, () => { subClose(); mark(o); });
    if (!inner) return;
    panel.append(at, inner);
    const close = openPopup(inner, at, { gap: 0 });
    // No room on the right: it opens on the left of the entry.
    const w = inner.getBoundingClientRect().width;
    if (r.right + 2 + w > innerWidth - 8 && r.left - 2 - w >= 8) inner.style.left = `${Math.round(r.left - 2 - w)}px`;
    sub = { o, panel: inner, close: () => { close(); at.remove(); inner.remove(); } };
    o.setAttribute('aria-expanded', 'true');
    if (focus) inner.mark(0);
  };
  const mark = (o) => { if (!o) return; panel.querySelector(':scope > .ak-opt.on')?.classList.remove('on'); o.classList.add('on'); o.focus(); };
  panel.mark = (i) => { if (opts[i]) mark(opts[i]); };
  panel.closeSub = subClose;
  panel.addEventListener('pointerover', (e) => {
    // The pointer reached the open submenu (crossing another entry on its way): it stays open, its entry marked.
    if (sub && sub.panel.contains(e.target)) { clearTimeout(timer); if (!sub.o.classList.contains('on')) { panel.querySelector(':scope > .ak-opt.on')?.classList.remove('on'); sub.o.classList.add('on'); } return; }
    if (!mine(e)) return;
    const o = opts.includes(e.target.closest('.ak-opt')) ? e.target.closest('.ak-opt') : null;
    panel.querySelector(':scope > .ak-opt.on')?.classList.remove('on');
    o?.classList.add('on');
    clearTimeout(timer);
    if (o?.classList.contains('has-sub')) timer = setTimeout(() => subOpen(o, false), 180);
    else if (o && sub) timer = setTimeout(subClose, 250);
  });
  // By keyboard: arrows move, Enter chooses, Escape closes.
  panel.addEventListener('keydown', (e) => {
    if (!mine(e)) return;
    const at = opts.indexOf(panel.querySelector(':scope > .ak-opt.on'));
    const o = opts[at];
    if (e.key === 'ArrowDown') { e.preventDefault(); mark(opts[(at + 1) % opts.length]); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); mark(opts[(at - 1 + opts.length) % opts.length]); }
    else if (e.key === 'Home') { e.preventDefault(); mark(opts[0]); }
    else if (e.key === 'End') { e.preventDefault(); mark(opts[opts.length - 1]); }
    else if (e.key === 'ArrowRight' && o?.classList.contains('has-sub')) { e.preventDefault(); subOpen(o, true); }
    else if (e.key === 'ArrowLeft' && back) { e.preventDefault(); back(); }
    else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); o?.click(); }
    else if (e.key === 'Escape' || e.key === 'Tab') { e.preventDefault(); end(); }
    else return;
    e.stopPropagation();
  });
  panel.addEventListener('click', (e) => {
    if (!mine(e)) return;
    const o = e.target.closest('.ak-opt');
    if (!o || !opts.includes(o)) return;
    const item = list[Number(o.dataset.at)];
    if (item.items) { subOpen(o, !e.detail); return; }
    end();
    item.run();
  });
  return panel;
}

/** A chip that is on or off. */
export function chip(label, on, change) {
  const b = h('button', { class: 'pill tiny chip', type: 'button', 'aria-pressed': String(!!on) }, label);
  b.addEventListener('click', () => {
    const next = b.getAttribute('aria-pressed') !== 'true';
    b.setAttribute('aria-pressed', String(next));
    change(next);
  });
  return b;
}

/** For a user picker: administrators cannot be ticked. One that is ticked already can still be unticked. */
export function adminsLocked(users, picked) {
  return new Map(users.filter((u) => isAdminUser(u.sid) && !picked.has(u.sid.toUpperCase())).map((u) => [u.sid.toUpperCase(), ADMIN_WHY]));
}

/** What a save would change: "+2 / −1", or nothing. */
export function delta(now, before) {
  const added = [...now].filter((x) => !before.has(x)).length;
  const removed = [...before].filter((x) => !now.has(x)).length;
  return added || removed ? `+${added} / −${removed}` : '';
}

/** The foot of the card of something shared with roles: the roles as chips (`nameOf(id)`), or that only administrators see it. */
export const roleTags = (roles, nameOf) => (roles.length ? tags(...roles.map((r) => tag('shield', nameOf(r)))) : h('span', { class: 'lc-foot' }, said('lock', 'Administrators only', 'off')));

/**
 * The page of a list that is cards (the lists under Visuals): the search, a magnifier in the page actions before the
 * `buttons` that make a new one, then a card each. A press opens one (`show(item)`); the menu (`actions(item)`) and the
 * Delete key (`remove(item)`) do what they do in the tree. `store` is the `readStore` of the list, read again when the page
 * opens. `sign` (an icon), `sub` and `foot` make a card, `words` is what the search looks through, `none` is said where it
 * finds nothing and `empty` (of `ak-empty`) where there is nothing to find.
 */
export function cardsPage(main, { chrome }, { title, icon: glyph, buttons, store, words, sign, sub, foot, show, actions, remove, none, empty }) {
  let term = '';
  const what = `Search ${title.toLowerCase()}`;
  const search = h('ak-field', { type: 'search', placeholder: `${what}…`, oninput: (e) => { term = e.currentTarget.value; paint(); } });
  const find = findToggle(search, what);
  chrome({ title, icon: glyph, actions: [find, ...buttons] });
  const box = h('div', { class: 'lc-cards' });
  let chosenId = null;
  const card = (x) => h('button', { class: `lc-card${x.id === chosenId ? ' sel' : ''}`, type: 'button', dataset: { id: x.id } },
    h('span', { class: 'lc-head' }, icon(sign(x), 'go lc-go'), h('span', { class: 'grow' }, h('span', { class: 'title' }, x.name), h('span', { class: 'sub' }, sub(x)))),
    foot(x));
  const paint = () => {
    const list = store.value;
    if (!list) { fill(box, store.error ? h('ak-empty', { heading: store.error }) : h('ak-empty', { kind: 'loading', heading: 'Reading' })); find.hidden = true; return; }
    const rows = list.filter((x) => matches(words(x).join(' '), term));
    fill(box, rows.length ? rows.map(card) : h('ak-empty', list.length ? { heading: none } : empty));
    find.hidden = !list.length;
  };
  const of = (el) => store.value?.find((x) => x.id === el?.dataset.id);
  const choose = (c) => { chosenId = c.dataset.id; box.querySelectorAll('.lc-card').forEach((x) => x.classList.toggle('sel', x === c)); };
  const menu = (c, x, y) => { const item = of(c); if (!item) return; choose(c); menuAt(x, y, actions(item).map((it) => (it.label === 'Delete…' ? { ...it, key: 'Del' } : it)), item.name); };
  box.addEventListener('click', (e) => { const item = of(e.target.closest('.lc-card')); if (item) show(item); });
  rowKeys(box, '.lc-card', { across: true, menu, moved: choose, del: (c) => { const item = of(c); if (item) remove(item); } });
  const off = store.when(paint);
  fill(main, box);
  paint();
  store.load(); // whoever opens the list sees it as it is now
  return { update: () => true, stop: off };
}

/**
 * One file at a time from this computer to the service, of one page. `choose(accept, take)` asks for a file and hands it to
 * `take` unless the page is gone (`alive()`) or an upload runs; `send(run)` is that upload, `run(end)` with the
 * AbortController that ends it. `busy()` is the page's `dirty`, `stop()` ends what runs, in the page's `stop`.
 */
export function oneUpload(alive) {
  let sending = null;
  return {
    choose(accept, take) {
      const input = h('input', { type: 'file', accept });
      input.addEventListener('change', () => { const file = input.files[0]; if (file && alive() && !sending) take(file); });
      input.click();
    },
    async send(run) {
      sending = new AbortController();
      try { return await run(sending); } finally { sending = null; }
    },
    busy: () => !!sending,
    stop: () => sending?.abort(),
  };
}

/**
 * Sends a large file to `path` (putFileWatched) in a dialog that says how far it is; Cancel ends it through `end` (an
 * AbortController, as leaving the page does). Once all is out the dialog says `checking`, and stays while `then(answer)` reads
 * or stores what belongs to the file (`say(text)` in it). Answers what the service answered; a failure is thrown.
 */
export async function uploadDialog({ title, path, file, end, checking, then = null }) {
  const bar = h('ak-progress', { label: title, value: 0 });
  const line = h('p', { class: 'form-busy', role: 'status' }, `0 B of ${bytes(file.size)}`);
  const cancel = h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: () => end.abort() }, 'Cancel');
  const d = h('ak-dialog', { label: title, fixed: true, class: 'working' }, bar, line, cancel);
  let over = false;
  d.addEventListener('keydown', (e) => { if (e.key === 'Escape') e.preventDefault(); });
  d.addEventListener('close', (e) => { if (e.target === d && !over && !d.dataset.gone) d.open(); }); // Escape twice closes it all the same
  document.body.append(d);
  d.open();
  setTimeout(() => cancel.focus(), 50);
  try {
    const answer = await putFileWatched(path, file, {
      signal: end.signal,
      onProgress: (sent) => {
        bar.value = Math.floor((Math.min(sent, file.size) / file.size) * 100) || 0;
        line.textContent = `${bytes(Math.min(sent, file.size))} of ${bytes(file.size)}`;
      },
      // All of it is there: the service checks the file now, and ending the request would not stop that.
      onSent: () => { bar.value = null; line.textContent = checking; cancel.disabled = true; },
    });
    if (then) await then(answer, (text) => { line.textContent = text; });
    return answer;
  } finally {
    over = true;
    d.close();
    setTimeout(() => d.remove(), 400);
  }
}

/** A place that says something is being read, with how far it is when that is known. */
export function loading(text) {
  const bar = h('ak-progress', { label: text });
  const line = h('p', { class: 'hint center' }, text);
  const why = h('p', { class: 'hint center' });
  const el = h('div', { class: 'loading' }, bar, line, why);
  return {
    el,
    step(done, total, unit) {
      bar.value = total ? Math.round((done / total) * 100) : null;
      line.textContent = `${text} · ${done} / ${total} ${unit}`;
    },
    /** A second line: why it takes this long, and a way out. */
    note(text, cancel) {
      fill(why, text, cancel ? [' ', h('button', { class: 'pill tiny', type: 'button', onclick: cancel }, 'Cancel')] : null);
    },
  };
}

/** "about 40 seconds", "about 8 minutes". */
export function about(seconds) {
  if (seconds < 90) return `about ${Math.max(1, Math.round(seconds))} seconds`;
  return `about ${Math.round(seconds / 60)} minutes`;
}

/**
 * All of one record of a log in a dialog: `fields` are `[name, value]` (text or a node), and `buttons` (with
 * `slot: 'foot'`) stand after Close. Answers the dialog.
 */
export function recordDialog(label, fields, buttons = []) {
  const d = h('ak-dialog', { label, class: 'record' },
    h('div', { class: 'record-fields' }, fields.map(([name, value]) => [h('b', {}, name), h('span', {}, value)])),
    h('button', { slot: 'foot', class: 'pill', type: 'button', 'data-close': true }, 'Close'),
    buttons);
  d.addEventListener('close', (e) => { if (e.target === d) setTimeout(() => d.remove(), 400); });
  document.body.append(d);
  d.open();
  return d;
}

/**
 * "‹ 101–200 of 2,340 ›": moves through pages that the service cuts. `go(page)` is called with the new page, from 0.
 * `names` says what the two buttons are called: a list by time has "Newer" and "Older".
 */
export function pager(go, names = ['Previous page', 'Next page']) {
  const text = h('span', { class: 'pager-text' });
  const back = h('button', { class: 'pill icon small', type: 'button', 'aria-label': names[0], 'data-tip': names[0], prop: { innerHTML: ic('back') } });
  const next = h('button', { class: 'pill icon small', type: 'button', 'aria-label': names[1], 'data-tip': names[1], prop: { innerHTML: ic('next') } });
  const el = h('div', { class: 'pager' }, back, text, next);
  let at = 0;
  back.addEventListener('click', () => go(at - 1));
  next.addEventListener('click', () => go(at + 1));
  return {
    el,
    /** `total`, or without one (null) `shown` rows on this page and whether there are `more`. */
    set({ page, take, total, shown = 0, more = false }) {
      at = page;
      if (total == null) {
        text.textContent = shown ? `${(page * take + 1).toLocaleString()}–${(page * take + shown).toLocaleString()}` : '';
        back.disabled = page <= 0;
        next.disabled = !more;
        el.hidden = !more && page === 0;
        return;
      }
      const first = total ? page * take + 1 : 0;
      text.textContent = `${first.toLocaleString()}–${Math.min(total, (page + 1) * take).toLocaleString()} of ${total.toLocaleString()}`;
      back.disabled = page <= 0;
      next.disabled = (page + 1) * take >= total;
      el.hidden = total <= take && page === 0;
    },
  };
}

const keptJson = (key, none) => { try { return JSON.parse(kept(key, 'null')) ?? none; } catch { return none; } };
const keepJson = (key, value) => keep(key, JSON.stringify(value));

/**
 * The columns of a plain table sorted by a press on their head, in the look of the kit's `ak-table`. `key` keeps the
 * choice in this browser (`oxc.sort.<key>`); a page calls it again whenever it drew the body anew, and the choice is
 * applied again. A cell sorts by its `data-value` when it has one, else by its text, naturally; an empty cell (or
 * "–") is last either way. Rows of a tree (`aria-level`) are sorted among their siblings, each with what is under
 * it; a row with `data-follows` stays under the row before it, one with `data-pinned` stays on top. A head with `data-nosort`, or without text, is not
 * offered. Without a choice the rows stay in the order they were drawn. `changed(column, desc)` is told of a press, for a
 * page that shows only a part of its rows and must choose them anew by the order (`sortChoice` reads the choice).
 */
export function sortChoice(key) {
  const [c, d] = kept(`oxc.sort.${key}`).split(':');
  return c === '' || c === undefined || !(Number(c) >= 0) ? null : { column: Number(c), desc: d === 'desc' };
}

export function sortable(table, key, changed = null) {
  const store = `oxc.sort.${key}`;
  const head = table.tHead?.rows[0];
  if (!head) return;
  const [c, d] = kept(store).split(':');
  let col = c === '' || c === undefined ? -1 : Number(c);
  let dir = d === 'desc' ? 'desc' : 'asc';
  const mark = () => [...head.cells].forEach((th, i) => { if (th.querySelector(':scope > .sort-head')) th.setAttribute('aria-sort', i === col ? (dir === 'desc' ? 'descending' : 'ascending') : 'none'); });
  [...head.cells].forEach((th, i) => {
    if (th.querySelector(':scope > .sort-head') || th.hasAttribute('data-nosort') || !th.textContent.trim()) return;
    const b = h('button', { type: 'button', class: 'sort-head' }, ...th.childNodes, icon('down', 'ak-ts'));
    b.addEventListener('click', (e) => {
      e.stopPropagation();
      [dir, col] = col === i ? [dir === 'asc' ? 'desc' : 'asc', i] : ['asc', i];
      keep(store, `${col}:${dir}`);
      mark();
      apply();
      changed?.(col, dir === 'desc');
    });
    th.append(b);
  });
  function apply() {
    const body = table.tBodies[0];
    if (!body || !(col >= 0)) return;
    const root = { kids: [] };
    const stack = [{ node: root, level: 0 }];
    let last = null;
    const pinned = [];
    for (const tr of body.rows) {
      if (tr.dataset.pinned !== undefined) { pinned.push(tr); continue; }
      if (tr.dataset.follows !== undefined && last) { last.tail.push(tr); continue; }
      const level = Number(tr.getAttribute('aria-level')) || 1;
      while (stack.length > 1 && stack[stack.length - 1].level >= level) stack.pop();
      last = { tr, tail: [], kids: [] };
      stack[stack.length - 1].node.kids.push(last);
      stack.push({ node: last, level });
    }
    const value = (tr) => {
      const td = tr.cells[col];
      const v = td ? (td.dataset.value ?? td.textContent.trim()) : '';
      return v === '' || v === '–' ? null : v;
    };
    const cmp = (a, b) => {
      const [x, y] = [value(a.tr), value(b.tr)];
      if (x === null || y === null) return (x === null) - (y === null);
      const [nx, ny] = [Number(x), Number(y)];
      const r = Number.isFinite(nx) && Number.isFinite(ny) ? nx - ny : byName(x, y);
      return dir === 'desc' ? -r : r;
    };
    const order = [...pinned];
    const walk = (n) => { for (const k of [...n.kids].sort(cmp)) { order.push(k.tr, ...k.tail); walk(k); } };
    walk(root);
    // Moved only when the order differs: a row that keeps its place keeps the focus.
    if (order.some((tr, i) => body.rows[i] !== tr)) body.append(...order);
  }
  mark();
  apply();
}

/**
 * Comfort for a table with many columns or long lines: it scrolls inside itself both ways with its
 * head in place (the class `comfy`), "Columns" chooses which columns are shown, and the width of a
 * column is dragged at the right edge of its head (a double click gives it back to the table).
 * The choice and the widths are kept in this browser under the keys `hidden` and `widths`.
 * `show(columns)` is how the page gives the table its columns from then on; `button` goes into its bar.
 * `fixed`: keys of columns that are always shown. A column with `narrow` (px) is that wide until its width is dragged: the
 * table gives it no share of the room that is left (an icon).
 * `message`: the key of the column that holds the message of a row. While the table is narrower
 * than 1000 px (a container query in app.css) every row puts it on a second line across the whole
 * width; the other columns share the first line by their widths, and the message's own width is not used.
 */
export function tableComfort(table, { hidden: hiddenKey, widths: widthsKey, fixed = [], message = null }) {
  table.classList.add('comfy');
  let all = []; // every column the page has, in its order
  const list = keptJson(hiddenKey, []);
  let hidden = new Set(Array.isArray(list) ? list : []);
  const stored = keptJson(widthsKey, {});
  const widths = stored && typeof stored === 'object' && !Array.isArray(stored) ? stored : {};
  const shown = () => all.filter((c) => !hidden.has(c.key));
  const setColumn = (i, px) => { for (const tr of table.querySelectorAll('tr')) { const c = tr.children[i]; if (c && c.colSpan === 1) { c.style.boxSizing = 'border-box'; c.style.minWidth = px ? `${px}px` : ''; c.style.maxWidth = px ? `${px}px` : ''; } } };
  const fit = () => {
    // A head is known by what it says (the table may have a column of its own).
    const byLabel = new Map(shown().map((c) => [c.label || c.key, c.key]));
    [...table.querySelectorAll('thead th')].forEach((th, i) => {
      const key = byLabel.get((th.firstChild?.textContent || '').trim());
      if (!key) return;
      const narrow = all.find((c) => c.key === key)?.narrow || 0;
      const px = widths[key] || narrow;
      if (!th.querySelector('.col-grip')) {
        const grip = h('span', { class: 'col-grip', 'aria-hidden': 'true' });
        grip.addEventListener('click', (e) => e.stopPropagation());
        let from = 0; let was = 0;
        divider(grip, {
          begin: (e) => { e.stopPropagation(); from = e.clientX; was = th.getBoundingClientRect().width; },
          move: (e) => { widths[key] = Math.round(Math.max(48, was + e.clientX - from)); setColumn(i, widths[key]); lay(); },
          end: () => keepJson(widthsKey, widths),
          reset: (e) => { e.stopPropagation(); delete widths[key]; keepJson(widthsKey, widths); setColumn(i, narrow); lay(); },
        });
        th.append(grip);
      }
      if (px && th.style.maxWidth !== `${px}px`) setColumn(i, px);
      else if (px) for (const tr of table.querySelectorAll('tbody tr')) { const c = tr.children[i]; if (c && c.colSpan === 1 && !c.style.maxWidth) { setColumn(i, px); break; } }
    });
  };
  // The message cells are marked and the first line laid out as soon as the table is painted (a
  // mutation is told before the next frame), so a narrow table never shows one row of the wide form.
  const lay = () => {
    const named = message && shown().find((c) => c.key === message);
    const heads = [...table.querySelectorAll('thead th')];
    const at = named ? heads.findIndex((th) => (th.firstChild?.textContent || '').trim() === (named.label || named.key)) : -1;
    const byLabel = new Map(shown().map((c) => [c.label || c.key, c]));
    // Each column shares the first line by its width; a column that is always shown keeps all of
    // it, the others at least a little, and the first line scrolls sideways when even that is too much.
    let least = 0;
    const tracks = heads.map((th, i) => {
      th.classList.toggle('comfy-msg', i === at);
      if (i === at) return '';
      if (th.classList.contains('ak-tcut')) return 'var(--row)';
      const c = byLabel.get((th.firstChild?.textContent || '').trim());
      const w = widths[c?.key] || c?.narrow || parseInt(c?.width, 10) || 160;
      const floor = fixed.includes(c?.key) ? w : Math.min(w, 88);
      least += floor;
      return `minmax(${floor}px, ${w}fr)`;
    }).filter(Boolean);
    table.style.setProperty('--comfy-cols', tracks.join(' ') || '1fr');
    table.style.setProperty('--comfy-least', `calc(${least}px + ${heads.filter((th) => th.classList.contains('ak-tcut')).length} * var(--row))`);
    for (const tr of table.querySelectorAll('tbody tr')) [...tr.children].forEach((td, i) => td.classList.toggle('comfy-msg', i === at && td.colSpan === 1));
  };
  // How wide the table is in sight, without its scroll bar: a message is no wider while its first line scrolls sideways.
  // Set a frame later, as a message that wraps anew changes the height of the table.
  new ResizeObserver(() => requestAnimationFrame(() => table.style.setProperty('--comfy-seen', `${table.clientWidth}px`))).observe(table);
  let fitting = 0;
  // New rows get their widths before the next frame too (a list that follows what happens would flash
  // otherwise: rows first as wide as their words, then as wide as their columns); once more a moment later,
  // when the table has finished writing itself.
  new MutationObserver(() => { lay(); fit(); clearTimeout(fitting); fitting = setTimeout(fit, 30); }).observe(table, { childList: true, subtree: true });
  const button = h('button', { class: 'pill', type: 'button', 'aria-haspopup': 'dialog' }, 'Columns');
  button.addEventListener('click', async () => {
    const free = all.filter((c) => !fixed.includes(c.key));
    if (!free.length) return;
    const ticks = free.map((c) => h('ak-check', { checked: !hidden.has(c.key), dataset: { key: c.key } }, c.label || c.key));
    await formDialog({ title: 'Columns', body: [h('div', { class: 'picklist table-cols', role: 'group' }, ticks)], primary: { label: 'Show', run() {
      // A column that this reading does not have keeps its choice.
      hidden = new Set([...[...hidden].filter((key) => !free.some((c) => c.key === key)), ...ticks.filter((t) => !t.checked).map((t) => t.dataset.key)]);
      keepJson(hiddenKey, [...hidden]);
      const rows = table.rows;
      table.columns = shown();
      table.rows = rows;
    } } });
  });
  return { button, show(columns) { all = columns; table.columns = shown(); } };
}

/**
 * Filters that are added from a menu, so a bar holds only those somebody wants. `button` ("Filter")
 * opens the menu of the fields that `offer()` names ({ key, label }) and that are not in the bar;
 * `el` holds the added ones, each made by `build(key)` (null: nothing to show now) with a button
 * that takes it away, which tells `removed(key)`. Which fields were added (not their values) is kept
 * in this browser under `store`. `add(key)` puts one there from the page; `paint()` builds them again.
 */
export function filterMenu({ store, offer, label, build, removed }) {
  const was = keptJson(store, []);
  let added = Array.isArray(was) ? was.filter((key) => typeof key === 'string').slice(0, 40) : [];
  const el = h('div', { class: 'filters' });
  const button = h('button', { class: 'pill', type: 'button', 'aria-haspopup': 'menu' }, icon('filter'), 'Filter');
  const left = () => offer().filter((f) => !added.includes(f.key));
  const paint = () => {
    fill(el, added.map((key) => {
      const control = build(key);
      if (!control) return null;
      const name = label(key);
      return h('span', { class: 'filter-one', dataset: { key } }, control,
        h('button', { class: 'pill icon tiny filter-x', type: 'button', 'aria-label': `Remove the filter ${name}`, 'data-tip': 'Remove', prop: { innerHTML: ic('close') }, onclick: () => { added = added.filter((k) => k !== key); keepJson(store, added); removed(key); paint(); button.focus(); } }));
    }));
    button.disabled = !left().length;
  };
  /** Puts the field into the bar, with its list open or the cursor in it. `quiet`: only there, nothing opened. */
  const add = (key, quiet = false) => {
    if (!added.includes(key)) { added.push(key); keepJson(store, added); paint(); }
    if (quiet) return;
    const control = [...el.children].find((c) => c.dataset.key === key)?.firstElementChild;
    setTimeout(() => { if (!control?.isConnected) return; if (typeof control.open === 'function') { control.querySelector('button')?.focus(); control.open(); } else (control.querySelector('input') || control).focus(); }, 0);
  };
  button.addEventListener('click', () => {
    const r = button.getBoundingClientRect();
    menuAt(r.left, r.bottom + 4, left().map((f) => ({ label: f.label, run: () => add(f.key) })));
  });
  paint();
  return { el, button, add, paint, has: (key) => added.includes(key) };
}

/**
 * A date and a time to type, written like every other moment of the page (`when`): the order of
 * day and month and 24 hours or a.m. and p.m. are those of the browser's language, which a
 * native date field does not follow. One small field per part: digits go on to the next part,
 * ↑ and ↓ count, ← and → change the part, Enter takes it and Escape puts it back. `value` is the
 * moment in milliseconds (NaN while what is typed is no moment), `set(ms)` shows one, `editing`
 * says whether somebody is in it, and "change" comes when a moment was taken. `date` leaves the
 * time out: the moment is midnight of the day typed.
 */
export function momentField({ label, value = null, date = false }) {
  const D2 = '2-digit';
  const form = new Intl.DateTimeFormat(undefined, { year: 'numeric', month: D2, day: D2, ...(date ? {} : { hour: D2, minute: D2, second: D2, hourCycle: 'h23' }), calendar: 'gregory', numberingSystem: 'latn' });
  const NAMES = { day: 'Day', month: 'Month', year: 'Year', hour: 'Hour', minute: 'Minute', second: 'Second' };
  const STEP = { second: 1000, minute: 60000, hour: 3600000, day: 86400000 };
  const at = {};
  let shown = NaN;
  const el = h('span', { class: 'vw-when', role: 'group', 'aria-label': label });
  for (const part of form.formatToParts(new Date(2026, 10, 22, 13, 44, 55))) {
    if (NAMES[part.type]) at[part.type] = el.appendChild(h('input', { type: 'text', inputmode: 'numeric', autocomplete: 'off', maxlength: part.type === 'year' ? 4 : 2, class: part.type === 'year' ? 'y' : '', 'aria-label': NAMES[part.type], dataset: { part: part.type } }));
    else if (part.type === 'literal') el.append(h('span', { 'aria-hidden': 'true' }, part.value.replace(/\s+/g, ' ')));
  }
  const fields = [...el.querySelectorAll('input')];
  const read = () => {
    const n = (name) => (!at[name] ? 0 : /^\d+$/.test(at[name].value.trim()) ? Number(at[name].value) : NaN);
    return moment(n('year'), n('month'), n('day'), n('hour'), n('minute'), n('second'));
  };
  const moment = (y, mo, d, hr, mi, s) => {
    const made = new Date(y, mo - 1, d, hr, mi, s);
    // 31.02. and 25:00 are no moment: a Date would count on from them.
    return y >= 1971 && made.getFullYear() === y && made.getMonth() === mo - 1 && made.getDate() === d && made.getHours() === hr && made.getMinutes() === mi && made.getSeconds() === s ? made.getTime() : NaN;
  };
  const show = (ms) => {
    shown = ms;
    el.classList.remove('bad');
    for (const part of form.formatToParts(new Date(ms))) {
      if (at[part.type] && at[part.type].value !== part.value) at[part.type].value = part.value;
    }
  };
  const take = () => {
    const ms = read();
    el.classList.toggle('bad', Number.isNaN(ms));
    if (Number.isNaN(ms) || ms === shown) return;
    show(ms);
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  const go = (from, by) => { const next = fields[fields.indexOf(from) + by]; if (next) { next.focus(); next.select?.(); } return !!next; };
  el.addEventListener('focusin', (e) => e.target.select?.());
  el.addEventListener('focusout', (e) => { if (!el.contains(e.relatedTarget)) take(); });
  // Only a moment that was taken is a "change" of the field: that of one part stays inside.
  el.addEventListener('change', (e) => { if (e.target !== el) e.stopPropagation(); }, true);
  // A whole moment pasted ("2026-12-24 18:30:00", or as this field writes it) is taken as one; digits that fit the part go into it; anything else is left out.
  el.addEventListener('paste', (e) => {
    const i = e.target;
    const text = (e.clipboardData?.getData('text') || '').trim();
    e.preventDefault();
    if (i.tagName === 'INPUT' && /^\d+$/.test(text) && text.length <= i.maxLength) { i.value = text; i.dispatchEvent(new Event('input', { bubbles: true })); return; }
    const n = (text.match(/\d+/g) || []).map(Number);
    if (n.length < (date ? 3 : 5)) return;
    let ms = NaN;
    if (/^\d{4}-\d\d-\d\d[T ]\d\d:\d\d/.test(text)) ms = /T/.test(text) ? Date.parse(text) : moment(n[0], n[1], n[2], n[3], n[4], n[5] || 0);
    else {
      const got = {};
      fields.forEach((f, k) => { got[f.dataset.part] = n[k] ?? 0; });
      // The field is on a 24-hour clock; a moment pasted from elsewhere may still say a.m. or p.m.
      const half = /\bp\.?\s?m\b/i.test(text) ? 12 : /\ba\.?\s?m\b/i.test(text) ? 0 : null;
      ms = moment(got.year, got.month, got.day, half === null ? got.hour : (got.hour % 12) + half, got.minute, got.second);
    }
    if (!(ms >= Date.UTC(1971, 0, 2))) return;
    ms = Math.floor(ms / 1000) * 1000;
    const same = ms === shown;
    show(ms);
    el.dispatchEvent(new Event(same ? 'input' : 'change', { bubbles: true }));
  });
  el.addEventListener('input', (e) => {
    const i = e.target;
    if (i === el) return; // said by the field itself (Escape, a paste)
    i.value = i.value.replace(/\D/g, '');
    el.classList.toggle('bad', Number.isNaN(read()));
    if (i.value.length >= i.maxLength && i.selectionStart === i.value.length) go(i, 1);
  });
  el.addEventListener('keydown', (e) => {
    const i = e.target;
    const part = i.dataset?.part;
    if (!part || e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); take(); return; }
    if (e.key === 'Escape' && (el.classList.contains('bad') || read() !== shown) && !Number.isNaN(shown)) { e.preventDefault(); e.stopPropagation(); show(shown); i.select?.(); el.dispatchEvent(new Event('input', { bubbles: true })); return; }
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      e.preventDefault();
      e.stopPropagation();
      let now = read();
      const by = e.key === 'ArrowUp' ? 1 : -1;
      if (Number.isNaN(now)) return;
      // The hour that comes twice when the clocks go back: what is typed reads as the first of the two, so counting goes on from the one that is shown.
      if (Number.isFinite(shown) && form.format(new Date(shown)) === form.format(new Date(now))) now = shown;
      const d = new Date(now);
      if (part === 'month' || part === 'year') {
        // The 31st stays in the month that is counted to (its last day), and no year before the first one the field takes.
        const [y, m] = part === 'year' ? [d.getFullYear() + by, d.getMonth()] : [d.getFullYear(), d.getMonth() + by];
        const day = d.getDate();
        d.setDate(1);
        d.setFullYear(y, m);
        d.setDate(Math.min(day, new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate()));
      } else if (part === 'day') d.setDate(d.getDate() + by); // a calendar day, also the day the clocks go back
      else d.setTime(now + by * STEP[part]);
      if (d.getFullYear() < 1971) return;
      show(d.getTime());
      i.select?.();
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return;
    }
    const edge = (end) => i.tagName !== 'INPUT' || (i.selectionStart === i.selectionEnd ? i.selectionStart === (end ? i.value.length : 0) : true);
    if ((e.key === 'ArrowRight' && edge(true)) || (e.key === 'ArrowLeft' && edge(false))) { e.stopPropagation(); if (go(i, e.key === 'ArrowRight' ? 1 : -1)) e.preventDefault(); return; }
    if (e.key.startsWith('Arrow')) { e.stopPropagation(); return; }
    // The sign between two parts goes on to the next one, as in a native field.
    if (i.tagName === 'INPUT' && e.key.length === 1 && /[^\d]/.test(e.key)) { e.preventDefault(); if (i.value) go(i, 1); }
  });
  Object.defineProperty(el, 'value', { get: read });
  Object.defineProperty(el, 'editing', { get: () => el.contains(document.activeElement) });
  el.set = (ms) => { if (ms !== shown || el.classList.contains('bad')) show(ms); };
  if (value !== null) show(value);
  return el;
}

/**
 * The calendar of a moment above (or below) `anchor`, with a `momentField` for what is typed. A day goes there at once at
 * the time of day of the field, and it stays open for another; Enter in the field, Escape or a press elsewhere closes it.
 * `foot` are further buttons `{ label, run }`. Gives what closes it. Days after today cannot be chosen.
 */
export function momentPopup(anchor, { label, value, onTake, foot = [], onClose = () => {} }) {
  const day = (ms) => { const d = new Date(ms); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`; };
  const field = momentField({ label, value });
  // The month of the kit's date control, without the button it has elsewhere.
  const month = h('ak-date', { class: 'gt-month', required: true, value: day(value), max: day(Date.now()) });
  const panel = h('div', { class: 'ak-list gt', role: 'dialog', 'aria-label': label }, month, field,
    foot.length ? h('div', { class: 'gt-foot' }, foot.map((b) => h('button', { class: 'pill tiny', type: 'button', onclick: () => { end(); b.run(); } }, b.label))) : null);
  let over = false;
  let last = value;
  const from = document.activeElement;
  const escape = (e) => { if (e.key === 'Escape') { e.preventDefault(); over = true; } }; // what is half typed is not taken, and nothing below closes
  const clean = () => {
    over = true;
    window.removeEventListener('keydown', escape, true);
    const back = panel.contains(document.activeElement) || document.activeElement === document.body;
    panel.remove();
    if (back) from?.focus?.();
    onClose();
  };
  const show = (focus) => { month.value = day(last); month.fill(); if (focus) month.first()?.focus(); };
  const take = (ms) => { last = ms; onTake(ms); };
  field.addEventListener('change', () => { if (!over) { take(field.value); show(false); } });
  month.addEventListener('change', (e) => {
    e.stopPropagation();
    const [y, m, d] = String(month.value).split('-').map(Number);
    const at = new Date(last);
    field.set(new Date(y, m - 1, d, at.getHours(), at.getMinutes(), at.getSeconds()).getTime());
    take(field.value);
    show(true);
  });
  (document.querySelector('dialog[open]') || document.body).append(panel);
  month.panel.hidden = false;
  show(false);
  window.addEventListener('keydown', escape, true);
  const close = openPopup(panel, anchor, { side: 'top', align: 'center', gap: 8, onClose: clean });
  const end = () => { if (over) return; close(); clean(); };
  field.addEventListener('keydown', (e) => { if (e.key === 'Enter') queueMicrotask(() => { if (!field.classList.contains('bad')) end(); }); });
  month.first()?.focus();
  return end;
}

/** A button that downloads a file of the service ("CSV", "PDF"): `path()` says the route with everything that is set at the press. */
export function downloadButton(kind, what, path) {
  const b = h('button', { class: 'pill', type: 'button', 'aria-label': `Download the ${what}`, 'data-tip': `Download the ${what}` }, icon('download'), kind);
  b.addEventListener('click', async () => {
    b.disabled = true;
    let leftOut = '';
    await working(`Writing the ${kind} file…`, async () => { leftOut = await download(path()); });
    b.disabled = false;
    keepFocus(b);
    if (leftOut) toast(leftOut, { kind: 'warn' });
  });
  return b;
}

/** The mark: an X of boxes, 5 by 5, one stroke in the fill colour, the other in the ink. Each box knows its place (--c column, --n along its stroke, --d from the middle) for the motion in app.css. */
export function brandMark(cls = 'mark') {
  const [s, g] = [48 / 5, (48 / 5) * 0.16];
  let out = '';
  for (let r = 0; r < 5; r++) for (let c = 0; c < 5; c++) {
    if (r !== c && r + c !== 4) continue;
    out += `<rect class="${r === c ? '' : 'ink'}" style="--c:${c};--n:${r === c ? r : 5 + r};--d:${Math.max(Math.abs(r - 2), Math.abs(c - 2))}" x="${(c * s + g / 2).toFixed(2)}" y="${(r * s + g / 2).toFixed(2)}" width="${(s - g).toFixed(2)}" height="${(s - g).toFixed(2)}" rx="${((s - g) * 0.14).toFixed(2)}" fill="${r === c ? 'var(--fill)' : 'currentColor'}"/>`;
  }
  return h('span', { class: cls, 'aria-hidden': 'true', prop: { innerHTML: `<svg viewBox="0 0 48 48">${out}</svg>` } });
}

/** A page or a pane with nothing in it at all: the mark, moving slowly as on the sign-in card, and one sentence (owner, 2026-12-23). */
export const emptyMark = (heading) => h('div', { class: 'empty-mark' }, brandMark(), h('p', {}, heading));
