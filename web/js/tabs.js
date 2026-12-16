// The tabs of the Viewing mode: each holds one thing to show (cameras, a group, a view), in a row at the top
// beside the round button of the corner. What is picked in the tree goes into the open tab, or into a new one
// when the open tab is pinned. A sequence goes through the tabs, one after the other, at a pace.
//
//   tabStrip({ key, show, look, what, busy })
//     key()            where the tabs are kept in this browser (per user)
//     show(tab)        the tab was chosen: view.js shows tab.shown (and works it out from tab.what first)
//     look(tab)        { title, icon } of a tab
//     what(shown)      how a shown thing is kept ('cam/<ids>', 'view/<id>'… or { temp }), null for nothing
//     busy()           a dialog or a menu is open: a sequence waits
//   .el              the row (hidden while there is no tab)
//   .put(shown, how)  shows a thing in a tab of its own (a tab that shows it already is chosen instead);
//                    how 'here': in the open tab when it is not pinned (a selection that grows), 'new': a new tab always
//   .update(shown)   what the open tab shows was changed (a camera dropped into it)
//   .restore()       the tabs of last time: answers whether there were any
//   .drop(test)      closes the tabs whose `what` passes the test
//   .wall(shown, open) the one tab of XVideo-Wall (kind 'wall'), put in or filled anew; `open` shows it, and the tab
//                    shown before is remembered for .unwall()
//   .unwall()        closes the wall's tab; when it was the open one, the tab before it is shown again
//   .running         a sequence goes on; .stop() ends it
//   .key(e)          Alt+1…9 choose a tab; answers whether the key was taken
//   .paint(), .destroy()
import { h } from './util.js';
import { menuAt } from './ui.js';
import { keep, kept } from './client.js';

const svg = (d) => `<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="${d}"/></svg>`;
const PIN = svg('M16,12V4H17V2H7V4H8V12L6,14V16H11.2V22H12.8V16H18V14L16,12Z');
const CLOSE = svg('M19,6.41L17.59,5L12,10.59L6.41,5L5,6.41L10.59,12L5,17.59L6.41,19L12,13.41L17.59,19L19,17.59L13.41,12L19,6.41Z');
export const EVERY = [10, 30, 60]; // seconds a sequence stays on a tab
const STEP = 250;
const same = (a, b) => a !== null && b !== null && typeof a === 'string' && a === b;

export function tabStrip({ key, show, look, what, busy = () => false }) {
  let tabs = []; // { id, shown, what, title, kind, pinned }
  let at = -1;
  let ids = 0;
  let seq = null; // { every, spent, timer }
  let dragged = null;
  let before = null; // the tab that showed when the wall's tab was opened
  const strip = h('div', { class: 'vw-tablist', role: 'tablist', 'aria-label': 'Tabs' });
  const el = h('div', { class: 'vw-tabs', hidden: true }, strip);
  const active = () => tabs[at] || null;
  const made = (shown, pinned = false) => ({ id: ++ids, shown, what: what(shown), title: '', kind: shown?.kind || '', pinned });

  function save() {
    const list = tabs.map((t) => ({ t, what: t.shown ? what(t.shown) : t.what })).filter((x) => x.what);
    // The wall's tab is not kept: while it is open, the tab it came over is the open one of next time.
    const open = active()?.kind === 'wall' ? before : active();
    keep(key(), JSON.stringify({ at: Math.max(0, list.findIndex((x) => x.t === open)), tabs: list.map(({ t, what: w }) => ({ what: w, title: look(t).title, kind: t.shown?.kind || t.kind, pinned: t.pinned })) }));
  }
  /** Pinned tabs come first. */
  const order = () => { const was = active(); tabs = [...tabs.filter((t) => t.pinned), ...tabs.filter((t) => !t.pinned)]; at = tabs.indexOf(was); };

  function choose(i, focus = false) {
    if (!tabs[i]) return;
    if (tabs[i].kind === 'wall' && active() !== tabs[i]) before = active(); // chosen by hand: the tab before it comes back after it all the same
    at = i;
    save();
    paint();
    if (seq) { seq.spent = 0; progress(); }
    show(tabs[i]);
    if (focus) strip.children[i]?.focus({ preventScroll: true });
  }

  function close(list) {
    const gone = new Set(list);
    if (!gone.size) return;
    const was = active();
    const left = tabs.filter((t) => !gone.has(t));
    // The open tab is closed: its neighbour to the right is shown, else the one to the left.
    let next = was && !gone.has(was) ? was : null;
    if (!next && was) { const i = tabs.indexOf(was); next = tabs.slice(i + 1).find((t) => !gone.has(t)) || tabs.slice(0, i).reverse().find((t) => !gone.has(t)) || null; }
    tabs = left;
    at = next ? tabs.indexOf(next) : -1;
    if (tabs.length < 2) stop();
    save();
    paint();
    if (next !== was) show(next || { shown: null, what: null });
  }

  function pin(t, on) {
    t.pinned = on;
    order();
    save();
    paint();
  }

  // ---------- the sequence

  function start(every) {
    stop();
    if (tabs.length < 2) return;
    seq = { every, spent: 0, timer: setInterval(tick, STEP) };
    el.classList.add('seq');
    strip.setAttribute('aria-label', `Tabs, in sequence every ${every} s`);
    progress();
  }
  function stop() {
    if (!seq) return;
    clearInterval(seq.timer);
    seq = null;
    el.classList.remove('seq');
    strip.setAttribute('aria-label', 'Tabs');
    progress();
  }
  // It waits while a dialog or a menu is open, while the browser does not show the page, and while the wall's tab shows.
  function tick() {
    if (!seq || busy() || document.hidden || active()?.kind === 'wall') return;
    seq.spent += STEP;
    if (seq.spent >= seq.every * 1000) choose((at + 1) % tabs.length);
    else progress();
  }
  function progress() {
    for (const [i, b] of [...strip.children].entries()) {
      const p = seq && i === at ? Math.min(1, (seq.spent + STEP) / (seq.every * 1000)) : 0;
      // A new tab starts its line from nothing, without the transition back.
      if (p && seq.spent === 0) { b.style.transition = 'none'; b.style.setProperty('--p', '0'); void b.offsetWidth; b.style.transition = ''; }
      b.style.setProperty('--p', p.toFixed(3));
    }
  }

  // ---------- the row

  function menu(t, x, y) {
    const i = tabs.indexOf(t);
    const many = tabs.length > 1;
    menuAt(x, y, [
      { label: t.pinned ? 'Unpin tab' : 'Pin tab', run: () => pin(t, !t.pinned) },
      { label: 'Close tab', key: t.pinned ? null : 'Del', run: () => close([t]) },
      many ? { label: 'Close other tabs', run: () => close(tabs.filter((o) => o !== t)) } : null,
      { label: 'Close all tabs', run: () => close(tabs) },
      { sep: true },
      many ? { label: 'Sequence', items: EVERY.map((s) => ({ label: `Every ${s} s${seq?.every === s ? '  ✓' : ''}`, run: () => { if (tabs.indexOf(t) !== at) choose(tabs.indexOf(t)); start(s); } })) } : null,
      seq ? { label: 'Stop sequence', run: stop } : null,
    ], look(tabs[i]).title);
  }

  let painted = '';
  function paint() {
    el.hidden = !tabs.length;
    const looks = tabs.map(look);
    // The same tabs as before (a step of the sequence, a choice): only what marks the open one changes, nothing is built anew under the pointer.
    const sign = JSON.stringify(tabs.map((t, i) => [t.id, looks[i].title, looks[i].icon, t.pinned]));
    if (sign === painted && strip.children.length === tabs.length) {
      for (const [i, b] of [...strip.children].entries()) {
        const on = i === at;
        b.classList.toggle('on', on);
        b.tabIndex = on || (at < 0 && !i) ? 0 : -1;
        b.setAttribute('aria-selected', String(on));
      }
      progress();
      inSight();
      return;
    }
    painted = sign;
    const had = strip.contains(document.activeElement) ? [...strip.children].indexOf(document.activeElement.closest('.vw-tab-one')) : -1;
    const rows = tabs.map((t, i) => {
      const { title, icon } = looks[i];
      const on = i === at;
      const b = h('div', { class: `vw-tab-one${on ? ' on' : ''}${t.pinned ? ' pinned' : ''}`, role: 'tab', tabindex: on || (at < 0 && !i) ? '0' : '-1', 'aria-selected': String(on), draggable: 'true', dataset: { at: i } },
        h('span', { class: 'vw-tab-i', prop: { innerHTML: icon } }), h('span', { class: 'vw-tab-t' }, title),
        t.pinned ? h('span', { class: 'vw-tab-x pin', 'aria-label': 'Pinned', prop: { innerHTML: PIN } })
          : h('button', { class: 'vw-tab-x', type: 'button', tabindex: '-1', 'aria-label': `Close ${title}`, prop: { innerHTML: CLOSE } }));
      if (t.pinned) b.setAttribute('aria-label', `${title}, pinned`);
      return b;
    });
    strip.replaceChildren(...rows);
    // A name that is cut off is said whole in the tip.
    for (const b of rows) { const t = b.querySelector('.vw-tab-t'); if (t.scrollWidth > t.clientWidth) b.dataset.tip = t.textContent; }
    if (had >= 0) (strip.children[Math.min(had, rows.length - 1)] || null)?.focus({ preventScroll: true });
    progress();
    inSight();
  }
  /** The open tab is scrolled into the row; nothing else of the page moves. */
  function inSight() {
    const b = strip.children[at];
    if (!b) return;
    if (b.offsetLeft < strip.scrollLeft) strip.scrollLeft = b.offsetLeft;
    else if (b.offsetLeft + b.offsetWidth > strip.scrollLeft + strip.clientWidth) strip.scrollLeft = b.offsetLeft + b.offsetWidth - strip.clientWidth;
  }

  const tabOf = (e) => { const b = e.target.closest?.('.vw-tab-one'); return b ? tabs[Number(b.dataset.at)] : null; };
  strip.addEventListener('click', (e) => {
    const t = tabOf(e);
    if (!t) return;
    if (e.target.closest('button.vw-tab-x')) { close([t]); return; }
    // A press on a tab while the sequence runs stops it there.
    stop();
    choose(tabs.indexOf(t));
  });
  // The middle button closes a tab that is not pinned, as in a browser.
  strip.addEventListener('mousedown', (e) => { if (e.button === 1) e.preventDefault(); });
  strip.addEventListener('auxclick', (e) => { const t = tabOf(e); if (e.button === 1 && t && !t.pinned) { e.preventDefault(); close([t]); } });
  strip.addEventListener('contextmenu', (e) => { const t = tabOf(e); if (!t) return; e.preventDefault(); menu(t, e.clientX, e.clientY); });
  strip.addEventListener('keydown', (e) => {
    const t = tabOf(e);
    if (!t) return;
    const i = tabs.indexOf(t);
    const to = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to !== undefined) { if (tabs[to]) { stop(); choose(to, true); } }
    else if (e.key === 'Delete' && !t.pinned) close([t]);
    else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) { const r = e.target.getBoundingClientRect(); menu(t, r.left + 12, r.bottom); }
    else if (e.key === 'Enter' || e.key === ' ') { stop(); choose(i); }
    else return;
    e.preventDefault();
    e.stopPropagation(); // the arrows are the steps of the Archive elsewhere
  });
  // The wheel scrolls a long row sideways.
  strip.addEventListener('wheel', (e) => { if (strip.scrollWidth <= strip.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return; e.preventDefault(); strip.scrollLeft += e.deltaY; }, { passive: false });
  // Dragged along the row, a tab takes another place; a pinned one stays among the pinned.
  strip.addEventListener('dragstart', (e) => { const t = tabOf(e); if (!t) return; dragged = t; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('application/x-oxc-tab', String(t.id)); });
  strip.addEventListener('dragover', (e) => { if (!dragged) return; const t = tabOf(e); if (!t || t.pinned !== dragged.pinned) return; e.preventDefault(); e.dataTransfer.dropEffect = 'move'; });
  strip.addEventListener('drop', (e) => {
    const t = tabOf(e);
    if (!dragged || !t || t === dragged || t.pinned !== dragged.pinned) return;
    e.preventDefault();
    const was = active();
    const r = e.target.closest('.vw-tab-one').getBoundingClientRect();
    tabs.splice(tabs.indexOf(dragged), 1);
    tabs.splice(tabs.indexOf(t) + (e.clientX > r.left + r.width / 2 ? 1 : 0), 0, dragged);
    at = tabs.indexOf(was);
    save();
    paint();
  });
  strip.addEventListener('dragend', () => { dragged = null; });

  return {
    el,
    get running() { return !!seq; },
    get active() { return active(); },
    get count() { return tabs.length; },
    stop,
    put(shown, how = 'auto') {
      const w = what(shown);
      const there = tabs.findIndex((t) => same(t.shown ? what(t.shown) : t.what, w));
      const t = active();
      if (there >= 0 && !(how === 'new' && there === at)) { tabs[there].shown = shown; at = there; }
      else if (how === 'here' && t && !t.pinned && t.kind !== 'wall') Object.assign(t, made(shown), { id: t.id });
      else {
        // A new tab comes after the open one, and after the pinned ones.
        const after = Math.max(at + 1, tabs.filter((x) => x.pinned).length);
        tabs.splice(after, 0, made(shown));
        at = after;
      }
      save();
      paint();
    },
    update(shown) {
      const t = active();
      if (!t) { this.put(shown); return; }
      t.shown = shown;
      t.what = what(shown);
      save();
      paint();
    },
    restore() {
      let had = null;
      try { had = JSON.parse(kept(key()) || 'null'); } catch { /* none that can be read */ }
      if (!Array.isArray(had?.tabs) || !had.tabs.length) return false;
      tabs = had.tabs.filter((t) => t && t.what).map((t) => ({ id: ++ids, shown: null, what: t.what, title: String(t.title || ''), kind: String(t.kind || ''), pinned: !!t.pinned }));
      at = Math.min(Math.max(0, Number(had.at) || 0), tabs.length - 1);
      order();
      paint();
      return tabs.length > 0;
    },
    /** Tabs whose thing is gone (a deleted view) are closed; `test(what)` says which. */
    drop(test) { close(tabs.filter((t) => test(t.shown ? what(t.shown) : t.what))); },
    /** Forgets tabs that could not be worked out (gone since last time), without showing anything. */
    forget(list) { const gone = new Set(list); const was = active(); tabs = tabs.filter((t) => !gone.has(t)); at = was && !gone.has(was) ? tabs.indexOf(was) : Math.min(at, tabs.length - 1); if (tabs.length < 2) stop(); save(); paint(); },
    all: () => [...tabs],
    wall(shown, open) {
      let t = tabs.find((x) => x.kind === 'wall');
      const was = active();
      if (t) Object.assign(t, made(shown), { id: t.id });
      else { t = made(shown); tabs.splice(Math.max(at + 1, tabs.filter((x) => x.pinned).length), 0, t); }
      if (open && was !== t) before = was;
      at = open ? tabs.indexOf(t) : tabs.indexOf(was);
      paint();
      return t;
    },
    unwall() {
      const t = tabs.find((x) => x.kind === 'wall');
      if (!t) return false;
      const back = active() === t && before && tabs.includes(before) ? before : null;
      before = null;
      if (back) { at = tabs.indexOf(back); tabs = tabs.filter((x) => x !== t); at = tabs.indexOf(back); save(); paint(); show(back); return true; }
      close([t]);
      return true;
    },
    choose,
    key(e) {
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !/^Digit[1-9]$/.test(e.code || '')) return false;
      const n = Number(e.code.slice(5));
      const i = n === 9 ? tabs.length - 1 : n - 1;
      if (!tabs[i]) return false;
      stop();
      choose(i);
      return true;
    },
    paint,
    save,
    destroy() { stop(); },
  };
}

