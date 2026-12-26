// Privacy masks over a camera's picture (AGENTS.md 4.5, 6.12). The service tells the mask of a
// camera before its first picture: { size, cells, methods }, `cells` one hex digit per cell from the
// top left, row by row (0 free, n the method n - 1), `methods` [{ solid, color: [r, g, b], level
// (1 lightest to 10 strongest, as the Privacy tab of a camera shows it), removable }]. The page paints
// it into the canvas right after each picture, so every copy of the canvas (mirrored cells, a
// snapshot, a poster) has it too. A lifted mask leaves out only the removable areas.

/** How long a lift lasts (LIFT_FOR of privacy.rs): the service puts the mask back after it, and the page too. */
export const LIFT_FOR = 30 * 60 * 1000;

/** How strongly a blurring of a level blurs, in pixels of a picture whose shorter side is `side`. The one place this is decided. */
export const blurRadius = (level, side) => Math.max(1, (side * Math.min(10, Math.max(1, level))) / 200);

// A worker (objects-worker.js) has neither the page's canvas nor its context, only the offscreen ones.
const CONTEXT = typeof CanvasRenderingContext2D !== 'undefined' ? CanvasRenderingContext2D : typeof OffscreenCanvasRenderingContext2D !== 'undefined' ? OffscreenCanvasRenderingContext2D : null;
const FILTERS = !!CONTEXT && 'filter' in CONTEXT.prototype;
let small = null; // the canvas of a picture made small, where the browser cannot blur on a canvas

/** The cells of one method as runs of a row: [x from, x to (behind), y]. */
function runs(mask, m) {
  const n = mask.size;
  const want = (m + 1).toString(16);
  const out = [];
  for (let y = 0; y < n; y += 1) {
    for (let x = 0; x < n; x += 1) {
      if (mask.cells[y * n + x] !== want) continue;
      const from = x;
      while (x + 1 < n && mask.cells[y * n + x + 1] === want) x += 1;
      out.push([from, x + 1, y]);
    }
  }
  return out;
}

/** Paints `mask` into `ctx` over `image`, drawn already at `w` × `h`. */
export function paintMask(ctx, image, mask, lifted, w, h) {
  if (!mask || !mask.size || !Array.isArray(mask.methods)) return;
  const n = mask.size;
  const at = (i, whole) => Math.round((i * whole) / n);
  // Blurred first, solid last: a solid area always covers whole.
  const order = mask.methods.map((m, i) => i).sort((a, b) => Number(mask.methods[a].solid) - Number(mask.methods[b].solid));
  for (const i of order) {
    const m = mask.methods[i];
    if (lifted && m.removable) continue;
    const parts = runs(mask, i);
    if (!parts.length) continue;
    ctx.save();
    ctx.beginPath();
    for (const [x0, x1, y] of parts) ctx.rect(at(x0, w), at(y, h), at(x1, w) - at(x0, w), at(y + 1, h) - at(y, h));
    ctx.clip();
    if (m.solid) {
      const [r, g, b] = Array.isArray(m.color) ? m.color : [169, 169, 169];
      ctx.fillStyle = `rgb(${r}, ${g}, ${b})`;
      ctx.fillRect(0, 0, w, h);
    } else if (FILTERS) {
      ctx.filter = `blur(${blurRadius(m.level, Math.min(w, h))}px)`;
      try { ctx.drawImage(image, 0, 0, w, h); } catch { ctx.fillStyle = 'rgb(169, 169, 169)'; ctx.fillRect(0, 0, w, h); }
    } else {
      // Made small and drawn large again: as strong as the blur would be.
      const k = Math.max(2, blurRadius(m.level, Math.min(w, h)) * 2);
      small ||= typeof document === 'undefined' ? new OffscreenCanvas(1, 1) : document.createElement('canvas');
      small.width = Math.max(1, Math.round(w / k));
      small.height = Math.max(1, Math.round(h / k));
      const sx = small.getContext('2d');
      try {
        sx.drawImage(image, 0, 0, small.width, small.height);
        ctx.imageSmoothingEnabled = true;
        ctx.drawImage(small, 0, 0, w, h);
      } catch { ctx.fillStyle = 'rgb(169, 169, 169)'; ctx.fillRect(0, 0, w, h); }
    }
    ctx.restore();
  }
}

/** Takes away what is drawn over the covered cells of a picture that lies at `x`, `y` with `w` × `h`. */
export function cutMask(ctx, mask, lifted, x, y, w, h) {
  if (!mask?.size || !Array.isArray(mask.methods)) return;
  const [cw, ch] = [w / mask.size, h / mask.size];
  mask.methods.forEach((m, i) => {
    if (lifted && m.removable) return;
    for (const [x0, x1, row] of runs(mask, i)) ctx.clearRect(x + x0 * cw, y + row * ch, (x1 - x0) * cw, ch);
  });
}

/** Whether all of a rectangle of the picture (its sides from 0 to 1) lies in covered cells. */
export function covered(mask, lifted, l, t, r, b) {
  if (!mask?.size || !Array.isArray(mask.methods)) return false;
  const n = mask.size;
  const last = (v) => Math.min(n - 1, Math.max(0, Math.ceil(v * n) - 1));
  for (let y = Math.min(n - 1, Math.floor(t * n)); y <= last(b); y += 1) {
    for (let x = Math.min(n - 1, Math.floor(l * n)); x <= last(r); x += 1) {
      const m = mask.methods[parseInt(mask.cells[y * n + x], 16) - 1];
      if (!m || (lifted && m.removable)) return false;
    }
  }
  return true;
}

let copy = null;
/** Paints the whole mask again over what a canvas shows now: a lift that ends while no new picture comes (paused). */
export function coverAgain(canvas, ctx, mask) {
  if (!mask || canvas.width < 4) return;
  copy ||= document.createElement('canvas');
  copy.width = canvas.width;
  copy.height = canvas.height;
  try {
    copy.getContext('2d').drawImage(canvas, 0, 0);
    paintMask(ctx, copy, mask, false, canvas.width, canvas.height);
  } catch { /* the next picture is painted with its mask */ }
  copy.width = copy.height = 1;
}

/** Whether a mask has an area that can be lifted. */
export const liftable = (mask) => !!mask?.methods?.some((m, i) => m.removable && mask.cells.includes((i + 1).toString(16)));
