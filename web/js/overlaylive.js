// Data point overlays over the live pictures (api\overlays.rs): which stand on a cell, the pill of one, and how many find
// room. They let every press through, stand beside what a cell has at its corners, and are away while the picture is
// drawn on, steered or replayed (app.css, `.dpo`). Values are read every 5 s while a live picture is in sight.
import { h, fill } from './util.js';
import { share } from './dashboard.js';
import { asOld } from './xwords.js';
import { mi } from './mapicons.js';
import { iconOf, colourVar, valueLook } from './xlooks.js';
import { kindOf, valueWords, sinceWords, pointsById } from './xpoints.js';

/** The corners and edges, as the service takes them, in the order of reading. */
export const PLACES = [['top-left', 'Top left'], ['top', 'Top'], ['top-right', 'Top right'], ['left', 'Left'], ['right', 'Right'], ['bottom-left', 'Bottom left'], ['bottom', 'Bottom'], ['bottom-right', 'Bottom right']];
const ROW = 29; // px a pill takes with the gap under it, as app.css has it
const TOP = 46; // px at the top and bottom that belong to the tools, the marks and the name
const FOOT = 34;
const NARROW = 110; // px a pill needs to be read
const SLIM = 190; // px under which a pill says no time of an old value
const WIDE = 900; // px from which the tools at the top right leave the middle free

/**
 * The pill of an overlay: the sign of a lamp or an icon in the colour of its state, the value, the name; of an old value since
 * when. A number in a coloured range has its sign and value in that colour, and with the look "bar" a bar under the value.
 */
export function overlayPill(p, style = {}) {
  const sign = (style.look === 'lamp' || style.look === 'icon') && kindOf(p) === 'switch' ? style.look : '';
  const waiting = p.state === 'waiting';
  const words = sign && !waiting ? (p.value ? style.onWord : style.offWord) || valueWords(p) : valueWords(p);
  const since = sinceWords(p);
  const { colour, bar } = valueLook(style, p);
  const el = h('span', { class: `dpo-pill${p.state === 'old' ? ' old' : ''}${colour ? ' ranged' : ''}${bar ? ' barred' : ''}` },
    sign === 'lamp' ? h('i', { class: 'dpo-lamp' }) : sign === 'icon' || style.icon ? mi(iconOf(style.icon), 'dpo-ic') : null,
    h('b', {}, words, bar), style.hideName ? null : h('span', {}, p.name), since ? h('em', { class: 'since' }, since) : null);
  if (sign) el.style.setProperty('--lc', colourVar(waiting ? 'grey' : p.value ? style.onColour || 'green' : style.offColour || 'grey'));
  else if (colour) el.style.setProperty('--lc', colour);
  return el;
}

const COLUMN = (place) => (place.endsWith('left') ? 'left' : place.endsWith('right') ? 'right' : 'middle');
const BAND = (place) => (place.startsWith('top') ? 'top' : place.startsWith('bottom') ? 'bottom' : 'middle');
/** How wide the stacks beside each other in a band of the cell may be: one in the middle leaves a third for each side. */
const wideOf = (width, beside) => {
  const share = beside.length === 1 ? 1 : beside.some((x) => COLUMN(x) === 'middle') ? 3 : 2;
  return Math.floor((width - 16 - (share - 1) * 8) / share);
};
/** Where each place stands in a cell this wide: stacks that would be too narrow to read join the one at the side. Place -> place. */
export function standsAt(width, places) {
  const at = new Map(places.map((x) => [x, x]));
  for (const band of ['top', 'middle', 'bottom']) {
    let beside = places.filter((x) => BAND(x) === band);
    while (beside.length > 1 && wideOf(width, beside) < NARROW) {
      const goes = beside.find((x) => COLUMN(x) === 'middle') || beside.at(-1);
      beside = beside.filter((x) => x !== goes);
      for (const [x, to] of at) if (to === goes) at.set(x, beside[0]);
    }
  }
  return at;
}
/** How many pills each stack finds room for in a cell of this size, and how wide they may be: { rows, width } by place. */
export function roomOf(width, height, places) {
  const free = height - TOP - FOOT;
  return new Map(places.map((place) => {
    const inColumn = places.filter((x) => COLUMN(x) === COLUMN(place)).length;
    return [place, { rows: free < ROW - 5 || width < 90 ? 0 : Math.max(1, Math.floor((free + 5) / inColumn / ROW)), width: wideOf(width, places.filter((x) => BAND(x) === BAND(place))) }];
  }));
}

/** The overlays of the live cells of a view: `of(cells)` with { id, box } of every live cell, none ends the reading. */
export function liveOverlays(view) {
  let items = [];
  let values = new Map();
  let cells = [];
  let stop = null;
  const drawn = new WeakMap(); // box -> { el, sig }
  const paint = ({ id, box }) => {
    // What always shows is nearest the edge: what comes with the pointer moves nothing.
    const mine = items.filter((o) => o.cameras.some((c) => c.toLowerCase() === id.toLowerCase()) && values.has(String(o.point).toLowerCase())).sort((a, b) => a.hover - b.hover);
    const [width, height] = [box.clientWidth, box.clientHeight];
    const at = standsAt(width, PLACES.map(([place]) => place).filter((place) => mine.some((o) => o.place === place)));
    const places = [...new Set(at.values())];
    const room = roomOf(width, height, places);
    const stacks = places.map((place) => {
      const all = mine.filter((o) => at.get(o.place) === place);
      const { rows, width: most } = room.get(place);
      return { place, most, more: all.length - rows, shown: all.slice(0, rows).map((o) => [o.hover, o.style, values.get(String(o.point).toLowerCase())]) };
    }).filter((s) => s.shown.length);
    const sig = JSON.stringify([stacks, width < WIDE]);
    const had = drawn.get(box);
    if (had?.sig === sig && had.el.isConnected) return;
    const el = had?.el || h('div', { class: 'dpo' });
    drawn.set(box, { el, sig });
    el.classList.toggle('tight', width < WIDE);
    fill(el, stacks.map((s) => h('div', { class: `dpo-stack${s.most < SLIM ? ' slim' : ''}`, dataset: { place: s.place }, style: `max-width:${s.most}px` }, s.shown.map(([hover, style, p], n) => {
      const pill = overlayPill(p, style);
      if (hover) pill.classList.add('hover');
      if (s.more > 0 && n === s.shown.length - 1) pill.append(h('em', {}, `+${s.more}`));
      return pill;
    }))));
    if (!el.isConnected) box.append(el);
  };
  const sized = new ResizeObserver((all) => { for (const { target } of all) { const c = cells.find((x) => x.box === target); if (c) paint(c); } });
  const take = (got, why, stale) => {
    if (!got) return; // refused before the first reading: nothing shows
    items = got.items || [];
    values = stale ? asOld(pointsById(got), stale) : pointsById(got);
    cells.forEach(paint);
  };
  return {
    of(next) {
      sized.disconnect();
      cells = next;
      for (const c of cells) sized.observe(c.box); // draws each once it has its size
      if (cells.length && !stop) stop = share('viewing/overlays', 5000, take, view);
      else if (!cells.length && stop) { stop(); stop = null; }
    },
  };
}
