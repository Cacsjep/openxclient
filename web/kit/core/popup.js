// A floating panel beside its anchor: the list of a select, a menu, a tooltip.
// It is shown in the browser's top layer (the popover attribute), so no surface can cut it off.

/**
 * Shows `panel` beside `anchor` and keeps it there. Returns a function that hides it.
 * - `side`: "bottom" (default) or "top"; it flips when there is no room.
 * - `align`: "start" (default), "center" or "end".
 * - `match`: the panel is at least as wide as the anchor.
 * - `onClose(reason)`: called when it closes by itself: "outside" (a press elsewhere) or "escape".
 */
export function openPopup(panel, anchor, { side = 'bottom', align = 'start', match = false, gap = 6, onClose } = {}) {
  panel.classList.add('ak-pop');
  if (panel.showPopover) {
    panel.popover = 'manual';
    if (!panel.matches(':popover-open')) panel.showPopover();
  } else {
    panel.classList.add('ak-pop-fixed');
    panel.hidden = false;
  }

  const place = () => {
    const a = anchor.getBoundingClientRect();
    if (match) panel.style.minWidth = `${Math.round(a.width)}px`;
    const p = { width: panel.offsetWidth, height: panel.offsetHeight }; // not its rectangle: it is smaller while the panel grows in
    const room = { top: a.top, bottom: innerHeight - a.bottom };
    const where = side === 'bottom' ? (room.bottom < p.height + gap + 8 && room.top > room.bottom ? 'top' : 'bottom') : room.top < p.height + gap + 8 && room.bottom > room.top ? 'bottom' : 'top';
    let left = align === 'end' ? a.right - p.width : align === 'center' ? a.left + (a.width - p.width) / 2 : a.left;
    left = Math.max(8, Math.min(left, innerWidth - p.width - 8));
    const top = where === 'bottom' ? a.bottom + gap : a.top - gap - p.height;
    panel.style.left = `${Math.round(left)}px`;
    panel.style.top = `${Math.round(Math.max(8, top))}px`;
    panel.style.maxHeight = `${Math.max(120, Math.round((where === 'bottom' ? room.bottom : room.top) - gap - 12))}px`;
    panel.dataset.side = where;
  };

  let closed = false;
  const close = (reason) => {
    if (closed) return;
    closed = true;
    removeEventListener('pointerdown', onPress, true);
    removeEventListener('keydown', onKey, true);
    removeEventListener('scroll', place, true);
    removeEventListener('resize', place);
    if (panel.hidePopover) {
      if (panel.matches(':popover-open')) panel.hidePopover();
    } else panel.hidden = true;
    if (reason) onClose?.(reason);
  };
  const onPress = (e) => {
    const path = e.composedPath();
    if (!path.includes(panel) && !path.includes(anchor)) close('outside');
  };
  const onKey = (e) => {
    if (e.key === 'Escape') {
      e.stopPropagation();
      close('escape');
    }
  };
  addEventListener('pointerdown', onPress, true);
  addEventListener('keydown', onKey, true);
  addEventListener('scroll', place, true);
  addEventListener('resize', place);
  place();
  return () => close(null);
}
