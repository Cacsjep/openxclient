// The digital zoom of a cell of the Viewing mode (live and recordings): the picture that is there is
// shown larger, in the browser alone. Nothing is asked of the camera or of the service.
//
//   const zoom = zoomer(box, { picture, fills, allowed, onChange });
//   picture()   the canvas of the cell as it is now (it is another one after a live view began anew), or null
//   fills()     the picture is stretched to the cell, with no bars beside it
//   allowed()   false while something else has the wheel and the pointer (the PTZ layer)
//
// The wheel zooms towards the pointer, a drag moves the picture while it is zoomed, two fingers do both. With a mouse or a pen, a
// drag over the whole picture draws a rectangle that is zoomed to fill the cell when it is let go; a click on a zoomed picture
// shows the whole of it again.
// What is kept is the scale and the point of the picture in the middle of the cell, so the same part
// stays in sight when the cell changes its size or the picture its number of pixels.
import { h } from './util.js';

const MOST = 8;
const PRESS = 4; // px a pointer may wander before a press is a drag
const OURS = 'button, .live-card'; // what lies over the picture has a press for itself; the wheel goes through it

export function zoomer(box, { picture, fills = () => false, allowed = () => true, onChange = () => {} }) {
  let z = 1;
  let cx = 0.5;
  let cy = 0.5;
  let done = null; // the canvas that has the transform
  const points = new Map(); // the pointers that are down: id → { x, y, x0, y0 }
  let panning = false;
  let framing = null; // the rectangle a drag draws over the whole picture: { id, x0, y0, x, y }
  const frame = h('div', { class: 'vw-frame', hidden: true, 'aria-hidden': 'true' });
  // A press on the cell that closes a menu or a dialog (a right click opened one) only closes it: it neither zooms nor unzooms.
  // Seen before the menu takes it away: this listener of the document was added before the menu's own.
  let menued = false; // a menu was asked for on the cell since its last press
  let dismissing = false; // this press of the cell closes something
  const firstSees = (e) => { dismissing = box.contains(e.target) && (menued || !!document.querySelector('dialog[open], body > [role="menu"]')); menued = false; };
  document.addEventListener('pointerdown', firstSees, true);
  box.addEventListener('contextmenu', () => { menued = true; });

  const badge = h('button', { class: 'vw-zoom', type: 'button', hidden: true, 'data-tip': 'Back to the whole picture (Esc)', onclick: (e) => { e.stopPropagation(); reset(); box.focus({ preventScroll: true }); } });
  box.append(badge, frame);

  /** Where the whole picture lies in its canvas: it is fitted into it, with bars at two sides when the shapes differ, or fills it. */
  function lie(canvas) {
    const w = canvas.clientWidth;
    const ht = canvas.clientHeight;
    if (fills()) return { w, h: ht, pw: w, ph: ht };
    const k = Math.min(w / canvas.width, ht / canvas.height);
    return { w, h: ht, pw: canvas.width * k, ph: canvas.height * k };
  }
  /** The middle that is nearest to the one wanted and leaves no edge of the picture inside the cell. */
  const kept = (c, room, size) => { const half = room / (2 * z * size); return half >= 0.5 ? 0.5 : Math.min(1 - half, Math.max(half, c)); };

  function apply() {
    const canvas = picture();
    if (done && done !== canvas) done.style.transform = '';
    done = canvas;
    if (!canvas) return;
    if (z === 1) { canvas.style.transform = ''; return; }
    const p = lie(canvas);
    if (!p.pw || !p.ph) return;
    cx = kept(cx, p.w, p.pw);
    cy = kept(cy, p.h, p.ph);
    // The canvas is scaled round its middle.
    canvas.style.transform = `translate(${((0.5 - cx) * p.pw * z).toFixed(2)}px, ${((0.5 - cy) * p.ph * z).toFixed(2)}px) scale(${z.toFixed(4)})`;
  }

  // Only while it is zoomed: another size of the cell, another number of pixels of the picture.
  const sizes = new ResizeObserver(apply);
  const pixels = new MutationObserver(apply);
  function follow() {
    sizes.disconnect();
    pixels.disconnect();
    const canvas = z > 1 ? picture() : null;
    if (!canvas) return;
    sizes.observe(canvas);
    pixels.observe(canvas, { attributes: true, attributeFilter: ['width', 'height'] });
  }

  function set(next, x = cx, y = cy) {
    const was = z;
    z = next < 1.02 ? 1 : Math.min(MOST, next);
    cx = z === 1 ? 0.5 : x;
    cy = z === 1 ? 0.5 : y;
    apply();
    if (z === was) return;
    if ((z > 1) !== (was > 1)) follow();
    box.classList.toggle('zoomed', z > 1);
    badge.hidden = z === 1;
    badge.textContent = `${z.toFixed(1)}×`;
    badge.setAttribute('aria-label', `Zoomed ${z.toFixed(1)} times: back to the whole picture`);
    onChange(z);
  }
  const reset = () => set(1);

  /** Scales by `by` so that the point of the picture under (x, y) of the window stays there. */
  function at(x, y, by) {
    const canvas = picture();
    if (!canvas) return;
    const p = lie(canvas);
    if (!p.pw || !p.ph) return;
    const b = canvas.parentElement.getBoundingClientRect(); // the canvas fills it; its own rectangle is the scaled one
    const dx = x - b.left - p.w / 2;
    const dy = y - b.top - p.h / 2;
    const next = Math.min(MOST, Math.max(1, z * by));
    const move = 1 / z - 1 / next;
    set(next, cx + (dx / p.pw) * move, cy + (dy / p.ph) * move);
  }
  function pan(dx, dy) {
    const canvas = picture();
    if (!canvas || z === 1) return;
    const p = lie(canvas);
    if (!p.pw || !p.ph) return;
    cx -= dx / (p.pw * z);
    cy -= dy / (p.ph * z);
    apply();
  }

  /** Zooms so that the rectangle between two points of the window fills the cell, as far as `MOST` goes; from the whole picture. */
  function to(x0, y0, x1, y1) {
    const canvas = picture();
    if (!canvas || z !== 1) return;
    const p = lie(canvas);
    if (!p.pw || !p.ph) return;
    const b = canvas.parentElement.getBoundingClientRect();
    const left = b.left + (p.w - p.pw) / 2;
    const top = b.top + (p.h - p.ph) / 2;
    const w = Math.abs(x1 - x0);
    const ht = Math.abs(y1 - y0);
    set(Math.min(p.w / w, p.h / ht), ((x0 + x1) / 2 - left) / p.pw, ((y0 + y1) / 2 - top) / p.ph);
  }
  function drawFrame() {
    const b = box.getBoundingClientRect();
    const { x0, y0, x, y } = framing;
    frame.style.cssText = `left:${Math.min(x0, x) - b.left}px;top:${Math.min(y0, y) - b.top}px;width:${Math.abs(x - x0)}px;height:${Math.abs(y - y0)}px`;
    frame.hidden = false;
  }
  function endFrame(e, zoom) {
    if (!framing || framing.id !== e.pointerId) return;
    const f = framing;
    framing = null;
    frame.hidden = true;
    box.classList.remove('framing');
    if (zoom && Math.abs(f.x - f.x0) >= PRESS && Math.abs(f.y - f.y0) >= PRESS) to(f.x0, f.y0, f.x, f.y);
  }

  const shows = () => picture()?.parentElement?.dataset.shows === 'pic';
  const mine = (e) => allowed() && !e.target.closest?.(OURS);

  box.addEventListener('wheel', (e) => {
    if (!allowed() || !e.deltaY || !shows()) return;
    e.preventDefault(); // also with Ctrl, which is how a touchpad says that two fingers pinch
    const px = e.deltaY * (e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 100 : 1);
    at(e.clientX, e.clientY, Math.exp(-Math.min(240, Math.max(-240, px)) * (e.ctrlKey && Math.abs(px) < 50 ? 0.01 : 0.002)));
  }, { passive: false });

  box.addEventListener('pointerdown', (e) => {
    if (dismissing) { dismissing = false; return; }
    if (!mine(e) || (e.pointerType !== 'touch' && e.button !== 0) || points.size > 1) return;
    // The whole picture, a mouse or a pen: a drag draws the rectangle to zoom to.
    if (z === 1 && e.pointerType !== 'touch' && !points.size && shows()) {
      framing = { id: e.pointerId, x0: e.clientX, y0: e.clientY, x: e.clientX, y: e.clientY };
      return;
    }
    points.set(e.pointerId, { x: e.clientX, y: e.clientY, x0: e.clientX, y0: e.clientY, at: z });
  });
  box.addEventListener('pointermove', (e) => {
    if (framing?.id === e.pointerId) {
      if (!e.buttons || !allowed()) { endFrame(e, false); return; }
      framing.x = e.clientX;
      framing.y = e.clientY;
      if (frame.hidden && Math.hypot(framing.x - framing.x0, framing.y - framing.y0) < PRESS) return; // a press, and no drag yet
      if (frame.hidden) { box.classList.add('framing'); try { box.setPointerCapture(e.pointerId); } catch { /* gone already */ } }
      drawFrame();
      return;
    }
    const p = points.get(e.pointerId);
    if (!p) return;
    if (!e.buttons) { end(e); return; } // let go outside the cell, which said nothing of it: no drag
    if (!allowed()) { points.clear(); panning = false; box.classList.remove('panning'); return; }
    const before = [...points.values()].map((q) => ({ x: q.x, y: q.y }));
    const dx = e.clientX - p.x;
    const dy = e.clientY - p.y;
    if (!panning && points.size === 1) {
      if (z === 1 || Math.hypot(e.clientX - p.x0, e.clientY - p.y0) < PRESS) return; // a press, and no drag yet
    }
    if (!panning) {
      panning = true;
      box.classList.add('panning');
      for (const id of points.keys()) try { box.setPointerCapture(id); } catch { /* gone already */ }
    }
    p.x = e.clientX;
    p.y = e.clientY;
    if (points.size === 1) { pan(dx, dy); return; }
    if (!shows()) return;
    const [a, b] = before;
    const [c, d] = [...points.values()];
    const far = Math.hypot(a.x - b.x, a.y - b.y);
    const mid = [(c.x + d.x) / 2, (c.y + d.y) / 2];
    pan(mid[0] - (a.x + b.x) / 2, mid[1] - (a.y + b.y) / 2);
    if (far > 10) at(mid[0], mid[1], Math.hypot(c.x - d.x, c.y - d.y) / far);
  });
  function end(e) {
    const p = points.get(e.pointerId);
    if (!points.delete(e.pointerId) || points.size) return;
    // A click of a mouse or a pen on a picture that was zoomed when it was pressed: the whole picture again.
    if (e.type === 'pointerup' && !panning && p.at > 1 && e.pointerType !== 'touch' && allowed()) reset();
    panning = false;
    box.classList.remove('panning');
  }
  box.addEventListener('pointerup', (e) => { endFrame(e, true); end(e); });
  box.addEventListener('pointercancel', (e) => { endFrame(e, false); end(e); });
  box.addEventListener('lostpointercapture', (e) => { if (e.target === box) { endFrame(e, false); end(e); } }); // a finger is held by what it touched first, until the cell takes it over

  return {
    get z() { return z; },
    get state() { return { z, cx, cy }; },
    set: (s) => set(s.z, s.cx, s.cy),
    reset,
    /** The cell has another canvas, or the picture another place in it: it is shown as it was before. */
    again() { apply(); follow(); },
    destroy() { sizes.disconnect(); pixels.disconnect(); document.removeEventListener('pointerdown', firstSees, true); },
  };
}
