// The one round button of the corner: under the mouse, or at a press, further round buttons come out
// below it, each with its word as a tooltip to its left. Both modes have it.
//
//   dial(items, more)  the button; items() answers [{ label, icon, run(button), href }] anew at every
//                   opening, null for what is not there. `href` opens in a tab of its own. `more.badge`: an element
//                   on the button (a number); `more.card()`: an element under the buttons while it is open.
//   closeDial()     closes the one that is open, if any
import { openPopup } from '../kit/kit.js';
import { h, ic } from './util.js';

let shut = null;
export const closeDial = () => shut?.();

export function dial(items, more = {}) {
  const button = h('button', { class: 'pill icon dial-btn', type: 'button', 'aria-label': 'Menu', 'aria-haspopup': 'menu', 'aria-expanded': 'false', prop: { innerHTML: `${ic('more')}${ic('close')}` } });
  let byHover = false; // opened by the mouse passing over it: goes again when the mouse leaves
  let timer = null;
  const later = (fn, ms) => { clearTimeout(timer); timer = setTimeout(fn, ms); };
  const leave = (e) => { if (e.pointerType === 'mouse' && byHover) later(() => { if (byHover) shut?.(); }, 350); };
  const stay = () => clearTimeout(timer);
  const open = (how = 'first') => {
    clearTimeout(timer);
    byHover = how === 'hover';
    const list = items().filter(Boolean);
    const rows = list.map((item, i) => {
      const looks = { class: 'dial-row', 'aria-label': item.label, prop: { innerHTML: ic(item.icon) } };
      const row = item.href ? h('a', { ...looks, href: item.href, target: '_blank', rel: 'noopener' }) : h('button', { ...looks, type: 'button' });
      row.setAttribute('role', 'menuitem');
      row.tabIndex = -1;
      row.style.setProperty('--n', i);
      row.addEventListener('click', () => { shut?.(true); item.run?.(button); });
      return row;
    });
    const menu = h('div', { class: 'dial', role: 'menu', 'aria-label': 'Menu' }, rows, more.card?.() || null);
    document.body.append(menu);
    const gone = (why) => {
      shut = null;
      byHover = false;
      clearTimeout(timer);
      menu.remove();
      button.setAttribute('aria-expanded', 'false');
      if (why === 'escape') button.focus({ preventScroll: true });
    };
    const close = openPopup(menu, button, { align: 'end', gap: 8, onClose: gone });
    shut = (back = false) => { close(); gone(back ? 'escape' : ''); };
    button.setAttribute('aria-expanded', 'true');
    menu.addEventListener('pointerenter', stay);
    menu.addEventListener('pointerleave', leave);
    menu.addEventListener('keydown', (e) => {
      const at = rows.indexOf(document.activeElement);
      const to = { ArrowDown: (at + 1) % rows.length, ArrowUp: (at - 1 + rows.length) % rows.length, Home: 0, End: rows.length - 1 }[e.key];
      if (to !== undefined) { e.preventDefault(); rows[to].focus(); }
      if (e.key === 'Tab') { shut?.(true); return; } // goes on from the button
      if (e.key === ' ' && rows[at]?.href) { e.preventDefault(); rows[at].click(); }
      if (e.key !== 'Escape') e.stopPropagation(); // the keys of the page (play, step) are not meant
    });
    // The mouse takes the focus from nothing: somebody may be typing.
    if (!byHover && how !== 'press') rows[how === 'last' ? rows.length - 1 : 0]?.focus({ preventScroll: true });
  };
  // Opened by the mouse passing over it, a press keeps it open; the next press closes it.
  button.addEventListener('click', (e) => { if (shut && byHover) { byHover = false; stay(); } else if (shut) shut(true); else open(e.detail ? 'press' : 'first'); });
  button.addEventListener('pointerenter', (e) => {
    if (e.pointerType !== 'mouse' || e.buttons) return;
    if (shut) stay();
    else later(() => { if (!shut && button.isConnected) open('hover'); }, 80);
  });
  button.addEventListener('pointerleave', (e) => { if (shut) leave(e); else stay(); });
  button.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    e.stopPropagation();
    if (shut) shut();
    open(e.key === 'ArrowUp' ? 'last' : 'first');
  });
  if (more.badge) button.append(more.badge);
  return button;
}
