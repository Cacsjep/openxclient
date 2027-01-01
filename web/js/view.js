// The Viewing mode: on the left the cameras by their groups and the views, in the middle the
// grid of what was picked, at the bottom the bar with Live | Archive, the playback controls
// and the timeline. Live cells are the live views of live.js, recordings come from archive.js,
// a PTZ camera is moved through ptz.js. A part of a picture is shown larger by zoom.js, and what
// arrives at a cell is counted by stats.js. What is shown is held by a tab of tabs.js.
import { ic, h, fill, svg, keep, kept, matches, toast, plural, bitrate, bytes, pool, byName, byNameOf } from './util.js';
import { get, post, put, del } from './api.js';
import { S, CAM_TONE } from './state.js';
import { liveView, mirrorView, streamFor, sameStep, sharpest, NO_LIVE } from './live.js';
import { client, onClient } from './client.js';
import { archiveSession, timeline, momentTimeline, pastGap, clockText, dayText } from './archive.js';
import { bookmarkBeside, bookmarkDialog, bookmarkList, readBookmark } from './bookmarks.js';
import { lockDialog, lockView, firstSpan, lockList } from './locks.js';
import { metadataSearch } from './metasearch.js';
import { objectSearch } from './objectsearch.js';
import { watchCell } from './objectwatch.js';
import { metadataBoxes } from './metaboxes.js';
import { liveOverlays } from './overlaylive.js';
import { mayRetrieve, retrieveDialog } from './retrieve.js';
import { askReason, reasonOwed, openArchive, forgetReason, heldReason, closeReasonQuestions } from './reasons.js';
import { ptzLayer, PRESET, MOVE } from './ptz.js';
import { presetMenu } from './presets.js';
import { listen } from './sound.js';
import { talk } from './speak.js';
import { zoomer } from './zoom.js';
import { meter } from './stats.js';
import { exportsCenter, lengthText } from './exports.js';
import { timeLapse } from './lapse.js';
import { formDialog, confirmDialog, menuAt, isMenuKey, divider, working, momentPopup, emptyMark } from './ui.js';
import { pickDialog } from './picker.js';
import { alarmCenter, PRIORITY } from './alarms.js';
import { alarmStats } from './alarmstats.js';
import { tabStrip } from './tabs.js';
import { dashboardShown } from './dashboard.js';
import { alarmWall } from './alarmwall.js';
import { mapShown, trailOf, GRID_AT_MOST } from './mapview.js';
import { go as goConfig } from './nav.js';
import { liftable } from './privacy.js';
import { forumPage, draftOf, dropDraft } from './forumview.js';
import { forumList, onForums, readForums } from './forumnews.js';
import { playDial, SPEEDS } from './playdial.js';

// An icon whose drawing is not in the middle of its box: (`x`, `y`) is the middle of what is drawn.
const svgAt = (d, x, y) => svg(d).replace('0 0 24 24', `${x - 12} ${y - 12} 24 24`);
const I = {
  // A hotspot without a camera yet (Material Design Icons "crosshairs").
  spot: svg('M3.05,13H1V11H3.05C3.5,6.83 6.83,3.5 11,3.05V1H13V3.05C17.17,3.5 20.5,6.83 20.95,11H23V13H20.95C20.5,17.17 17.17,20.5 13,20.95V23H11V20.95C6.83,20.5 3.5,17.17 3.05,13M12,5A7,7 0 0,0 5,12A7,7 0 0,0 12,19A7,7 0 0,0 19,12A7,7 0 0,0 12,5Z'),
  // A privacy mask lifted, and one that is painted (Material Design Icons "eye", "eye-off").
  unmask: svg('M12,9A3,3 0 0,0 9,12A3,3 0 0,0 12,15A3,3 0 0,0 15,12A3,3 0 0,0 12,9M12,17A5,5 0 0,1 7,12A5,5 0 0,1 12,7A5,5 0 0,1 17,12A5,5 0 0,1 12,17M12,4.5C7,4.5 2.73,7.61 1,12C2.73,16.39 7,19.5 12,19.5C17,19.5 21.27,16.39 23,12C21.27,7.61 17,4.5 12,4.5Z'),
  remask: svg('M11.83,9L15,12.16C15,12.11 15,12.05 15,12A3,3 0 0,0 12,9C11.94,9 11.89,9 11.83,9M7.53,9.8L9.08,11.35C9.03,11.56 9,11.77 9,12A3,3 0 0,0 12,15C12.22,15 12.44,14.97 12.65,14.92L14.2,16.47C13.53,16.8 12.79,17 12,17A5,5 0 0,1 7,12C7,11.21 7.2,10.47 7.53,9.8M2,4.27L4.28,6.55L4.73,7C3.08,8.3 1.78,10 1,12C2.73,16.39 7,19.5 12,19.5C13.55,19.5 15.03,19.2 16.38,18.66L16.81,19.08L19.73,22L21,20.73L3.27,3M12,7A5,5 0 0,1 17,12C17,12.64 16.87,13.26 16.64,13.82L19.57,16.75C21.07,15.5 22.27,13.86 23,12C21.27,7.61 17,4.5 12,4.5C10.6,4.5 9.26,4.75 8,5.2L10.17,7.35C10.74,7.13 11.35,7 12,7Z'),
  // A camera that is heard, and one that is not (Material Design Icons "volume-high", "volume-off").
  heard: svg('M14,3.23V5.29C16.89,6.15 19,8.83 19,12C19,15.17 16.89,17.84 14,18.7V20.77C18,19.86 21,16.28 21,12C21,7.72 18,4.14 14,3.23M16.5,12C16.5,10.23 15.5,8.71 14,7.97V16C15.5,15.29 16.5,13.76 16.5,12M3,9V15H7L12,20V4L7,9H3Z'),
  mute: svg('M12,4L9.91,6.09L12,8.18M4.27,3L3,4.27L7.73,9H3V15H7L12,20V13.27L16.25,17.53C15.58,18.04 14.83,18.46 14,18.7V20.77C15.38,20.45 16.63,19.82 17.68,18.96L19.73,21L21,19.73L12,10.73M19,12C19,12.94 18.8,13.82 18.46,14.64L19.97,16.15C20.62,14.91 21,13.5 21,12C21,7.72 18,4.14 14,3.23V5.29C16.89,6.15 19,8.83 19,12M16.5,12C16.5,10.23 15.5,8.71 14,7.97V10.18L16.45,12.63C16.5,12.43 16.5,12.21 16.5,12Z'),
  mic: ic('mic'),
  record: svg('M12,2A10,10 0 0,0 2,12A10,10 0 0,0 12,22A10,10 0 0,0 22,12A10,10 0 0,0 12,2M12,20A8,8 0 0,1 4,12A8,8 0 0,1 12,4A8,8 0 0,1 20,12A8,8 0 0,1 12,20M12,7A5,5 0 0,0 7,12A5,5 0 0,0 12,17A5,5 0 0,0 17,12A5,5 0 0,0 12,7Z'),
  camera: svg('M17,10.5V7A1,1 0 0,0 16,6H4A1,1 0 0,0 3,7V17A1,1 0 0,0 4,18H16A1,1 0 0,0 17,17V13.5L21,17.5V6.5L17,10.5Z'),
  move: MOVE,
  ptz: svg('M12,8A4,4 0 0,1 16,12A4,4 0 0,1 12,16A4,4 0 0,1 8,12A4,4 0 0,1 12,8M3.05,13H1V11H3.05C3.5,6.83 6.83,3.5 11,3.05V1H13V3.05C17.17,3.5 20.5,6.83 20.95,11H23V13H20.95C20.5,17.17 17.17,20.5 13,20.95V23H11V20.95C6.83,20.5 3.5,17.17 3.05,13M12,5A7,7 0 0,0 5,12A7,7 0 0,0 12,19A7,7 0 0,0 19,12A7,7 0 0,0 12,5Z'),
  folder: svg('M10,4H4C2.89,4 2,4.89 2,6V18A2,2 0 0,0 4,20H20A2,2 0 0,0 22,18V8C22,6.89 21.1,6 20,6H12L10,4Z'),
  grid: svg('M3,11H11V3H3M3,21H11V13H3M13,21H21V13H13M13,3V11H21V3'),
  dash: ic('widgets'),
  map: ic('floorplan'),
  chevron: svg('M8.59,16.58L13.17,12L8.59,7.41L10,6L16,12L10,18L8.59,16.58Z'),
  plus: svg('M19,13H13V19H11V13H5V11H11V5H13V11H19V13Z'),
  more: svg('M16,12A2,2 0 0,1 18,10A2,2 0 0,1 20,12A2,2 0 0,1 18,14A2,2 0 0,1 16,12M10,12A2,2 0 0,1 12,10A2,2 0 0,1 14,12A2,2 0 0,1 12,14A2,2 0 0,1 10,12M4,12A2,2 0 0,1 6,10A2,2 0 0,1 8,12A2,2 0 0,1 6,14A2,2 0 0,1 4,12Z'),
  jumpOn: svg('M13,6V18L21.5,12L13,6M4,18L12.5,12L4,6V18Z').replace('0 0 24 24', '4 0 17.5 24'),
  jumpBack: svg('M11.5,12L20,18V6L11.5,12M11,18V6L2.5,12L11,18Z').replace('0 0 24 24', '2.5 0 17.5 24'),
  play: svg('M8,5.14V19.14L19,12.14L8,5.14Z'),
  pause: svg('M14,19H18V5H14M6,19H10V5H6V19Z'),
  replay: svg('M13,3A9,9 0 0,0 4,12H1L4.89,15.89L4.96,16.03L9,12H6A7,7 0 0,1 13,5A7,7 0 0,1 20,12A7,7 0 0,1 13,19C11.07,19 9.32,18.21 8.06,16.94L6.64,18.36C8.27,20 10.5,21 13,21A9,9 0 0,0 22,12A9,9 0 0,0 13,3M12,8V13L16.28,15.54L17,14.33L13.5,12.25V8H12Z'),
  stepOn: svg('M5,5V19H8V5M10,5V19L21,12'),
  stepBack: svg('M19,5V19H16V5M14,5V19L3,12'),
  seqOn: svg('M16,18H18V6H16M6,18L14.5,12L6,6V18Z'),
  seqBack: svg('M6,18V6H8V18H6M9.5,12L18,6V18L9.5,12Z'),
  snapshot: svg('M4,4H7L9,2H15L17,4H20A2,2 0 0,1 22,6V18A2,2 0 0,1 20,20H4A2,2 0 0,1 2,18V6A2,2 0 0,1 4,4M12,7A5,5 0 0,0 7,12A5,5 0 0,0 12,17A5,5 0 0,0 17,12A5,5 0 0,0 12,7M12,9A3,3 0 0,1 15,12A3,3 0 0,1 12,15A3,3 0 0,1 9,12A3,3 0 0,1 12,9Z'),
  save: svg('M15,9H5V5H15M12,19A3,3 0 0,1 9,16A3,3 0 0,1 12,13A3,3 0 0,1 15,16A3,3 0 0,1 12,19M17,3H5C3.89,3 3,3.9 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V7L17,3Z'),
  out: svg('M19,6.41L17.59,5L12,10.59L6.41,5L5,6.41L10.59,12L5,17.59L6.41,19L12,13.41L17.59,19L19,17.59L13.41,12L19,6.41Z'),
  bookmark: svg('M17,3A2,2 0 0,1 19,5V21L12,18L5,21V5C5,3.89 5.9,3 7,3H17M11,7V9H9V11H11V13H13V11H15V9H13V7H11Z'),
  bookmarks: svg('M17,3A2,2 0 0,1 19,5V21L12,18L5,21V5C5,3.89 5.9,3 7,3H17M11,6A3.5,3.5 0 0,0 11,13A3.5,3.5 0 0,0 11,6M11,7.5A2,2 0 0,1 11,11.5A2,2 0 0,1 11,7.5M13,12.6L15.2,14.8L16.2,13.8L14,11.6Z'),
  lock: svgAt('M12,17A2,2 0 0,0 14,15C14,13.89 13.1,13 12,13A2,2 0 0,0 10,15A2,2 0 0,0 12,17M18,8A2,2 0 0,1 20,10V20A2,2 0 0,1 18,22H6A2,2 0 0,1 4,20V10C4,8.89 4.9,8 6,8H7V6A5,5 0 0,1 12,1A5,5 0 0,1 17,6V8H18M12,3A3,3 0 0,0 9,6V8H15V6A3,3 0 0,0 12,3Z', 12, 11.5),
  retrieve: svgAt('M2,12H4V17H20V12H22V17A2,2 0 0,1 20,19H4A2,2 0 0,1 2,17V12M12,15L17.55,9.54L16.13,8.13L13,11.25V2H11V11.25L7.88,8.13L6.46,9.55L12,15Z', 12, 10.5),
  markIn: svgAt('M7,4H13V6H9V18H13V20H7V4M13,11H19V13H13V11Z', 13, 12),
  wall: svg('M21,17H3V5H21M21,3H3A2,2 0 0,0 1,5V17A2,2 0 0,0 3,19H8V21H16V19H21A2,2 0 0,0 23,17V5A2,2 0 0,0 21,3Z'),
  markOut: svgAt('M17,4H11V6H15V18H11V20H17V4M5,11H11V13H5V11Z', 11, 12),
};

// The jumps of the Archive, back and on (owner's choice, 2026-12-20): `ms`, or one picture, or the neighbour recording or bookmark.
const JUMPS = [{ id: 'picture', text: 'Picture', label: 'One picture', key: '' }, { id: '10s', text: '10 s', label: '10 seconds', ms: 10000, key: 'Shift+' }, { id: '1m', text: '1 min', label: '1 minute', ms: 60000 },
  { id: '10m', text: '10 min', label: '10 minutes', ms: 600000 }, { id: '1h', text: '1 h', label: '1 hour', ms: 3600000 }, { id: '1d', text: '1 day', label: '1 day', ms: 86400000 }, { id: 'recording', text: 'Recording', label: '', key: 'Ctrl+' },
  { id: 'bookmark', text: 'Bookmark', label: '', of: 'camera' }, { id: 'bookmarks', text: 'Bookmark', label: '', of: 'view' }];
const MOST = GRID_AT_MOST; // cameras a group or a selection puts into a grid
/** What was shown last is kept per user: the next one who signs in at this browser does not get it. */
const lastKey = () => `oxc.view.last.${String(S.user || '').toLowerCase()}`;
const tabsKey = () => `oxc.view.tabs.${String(S.user || '').toLowerCase()}`;
const two = (n) => String(n).padStart(2, '0');

// A layout is unit squares joined to cells: { cols, rows, cells: [{ x, y, w, h }] }, the cells in
// reading order. The known layouts are such grids too, and where a drawn one starts from.
const unitGrid = (cols, rows) => ({ cols, rows, cells: Array.from({ length: cols * rows }, (_, i) => ({ x: i % cols, y: Math.floor(i / cols), w: 1, h: 1 })) });
const bigGrid = (n) => ({ cols: n, rows: n, cells: [{ x: 0, y: 0, w: n - 1, h: n - 1 }, ...Array.from({ length: n - 1 }, (_, y) => ({ x: n - 1, y, w: 1, h: 1 })), ...Array.from({ length: n }, (_, x) => ({ x, y: n - 1, w: 1, h: 1 }))] });
// Drawn minus and plus: a typed − or + sits on the font's line and never in the middle of the round button.
const STEP_LESS = svg('M5,11H19V13H5Z');
const STEP_MORE = svg('M11,5H13V11H19V13H13V19H11V13H5V11H11Z');
const PRESETS = { 1: () => unitGrid(1, 1), '2x2': () => unitGrid(2, 2), '3x3': () => unitGrid(3, 3), '4x4': () => unitGrid(4, 4), '1+5': () => bigGrid(3), '1+7': () => bigGrid(4) };
/** The grid of a layout by its name; any other name is as many equal cells as there are cameras. */
function gridOf(layout, count = 1) {
  if (PRESETS[layout]) return PRESETS[layout]();
  const cols = Math.max(1, Math.ceil(Math.sqrt(count)));
  return unitGrid(cols, Math.max(1, Math.ceil(count / cols)));
}
/** Where the cells of a grid are, as parts of the area: [{ x, y, w, h }]. */
const gridRects = (g) => g.cells.map((c) => ({ x: c.x / g.cols, y: c.y / g.rows, w: c.w / g.cols, h: c.h / g.rows }));
const inReadingOrder = (cells) => cells.sort((p, q) => p.y - q.y || p.x - q.x);
const SIDE = 8;

/**
 * The editor of a layout: squares that are dragged across to join them to one cell; a press on a
 * joined cell splits it again. With the keyboard: arrows move, Shift and arrows select, Enter
 * joins, Delete splits. With `hotspot`, a right click on a cell (or H) makes it a hotspot, or an ordinary cell again (`hot` of the cell).
 * Answers { el, value }.
 */
function layoutEditor(start, { aspect = 16 / 9, onChange = () => {}, hotspot = false } = {}) {
  let g = { cols: start.cols, rows: start.rows, cells: start.cells.map((c) => ({ ...c })) };
  let cur = { x: 0, y: 0 };
  let anchor = { x: 0, y: 0 };
  let drag = null;
  const board = h('div', { class: 'vw-ed', tabindex: '0', role: 'application', 'data-tip': 'Drag across squares to join them. A press on a joined cell splits it.', 'aria-label': 'Layout. Arrow keys move, Shift and arrow keys select squares, Enter joins them to one cell, Delete splits a cell.', style: `aspect-ratio:${Math.min(2.4, Math.max(1, aspect)).toFixed(3)}` });
  const cellAt = (x, y) => g.cells.find((c) => x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h);
  const touches = (c, r) => c.x <= r.x1 && c.x + c.w - 1 >= r.x0 && c.y <= r.y1 && c.y + c.h - 1 >= r.y0;
  // What is selected, grown until it cuts through no cell: only rectangles come of it.
  const picked = () => {
    const r = { x0: Math.min(cur.x, anchor.x), y0: Math.min(cur.y, anchor.y), x1: Math.max(cur.x, anchor.x), y1: Math.max(cur.y, anchor.y) };
    for (let grew = true; grew;) {
      grew = false;
      for (const c of g.cells) {
        if (!touches(c, r)) continue;
        const n = { x0: Math.min(r.x0, c.x), y0: Math.min(r.y0, c.y), x1: Math.max(r.x1, c.x + c.w - 1), y1: Math.max(r.y1, c.y + c.h - 1) };
        if (n.x0 !== r.x0 || n.y0 !== r.y0 || n.x1 !== r.x1 || n.y1 !== r.y1) { Object.assign(r, n); grew = true; }
      }
    }
    return r;
  };
  const changed = () => { inReadingOrder(g.cells); paint(); onChange(g); };
  const join = () => {
    const r = picked();
    const inside = g.cells.filter((c) => touches(c, r));
    if (inside.length < 2) return;
    g.cells = [...g.cells.filter((c) => !touches(c, r)), { x: r.x0, y: r.y0, w: r.x1 - r.x0 + 1, h: r.y1 - r.y0 + 1 }];
    cur = { x: r.x0, y: r.y0 };
    anchor = { ...cur };
    changed();
  };
  const split = (c) => {
    if (!c || c.w * c.h === 1) return;
    g.cells = g.cells.filter((x) => x !== c);
    for (let y = c.y; y < c.y + c.h; y++) for (let x = c.x; x < c.x + c.w; x++) g.cells.push({ x, y, w: 1, h: 1 });
    changed();
  };
  const set = (next) => { g = next; cur = { x: Math.min(cur.x, g.cols - 1), y: Math.min(cur.y, g.rows - 1) }; anchor = { ...cur }; changed(); };
  // Other numbers of columns and rows keep the cells that still fit; the rest is single squares.
  const size = (cols, rows) => {
    if (cols < 1 || rows < 1 || cols > SIDE || rows > SIDE) return;
    const kept = g.cells.filter((c) => c.x + c.w <= cols && c.y + c.h <= rows);
    const next = { cols, rows, cells: kept };
    const taken = new Set(kept.flatMap((c) => Array.from({ length: c.w * c.h }, (_, i) => `${c.x + (i % c.w)},${c.y + Math.floor(i / c.w)}`)));
    for (let y = 0; y < rows; y++) for (let x = 0; x < cols; x++) if (!taken.has(`${x},${y}`)) next.cells.push({ x, y, w: 1, h: 1 });
    set(next);
  };
  const stepper = (label, key) => {
    const number = h('strong', { 'aria-live': 'polite' });
    const btn = (by, text) => h('button', { class: 'vw-step', type: 'button', 'aria-label': `${by > 0 ? 'One more' : 'One less'}: ${label.toLowerCase()}`, onclick: () => (key === 'cols' ? size(g.cols + by, g.rows) : size(g.cols, g.rows + by)), prop: { innerHTML: text } });
    const el = h('span', { class: 'vw-steps' }, h('span', { class: 'sec' }, label), btn(-1, STEP_LESS), number, btn(1, STEP_MORE));
    return { el, paint: () => { number.textContent = String(g[key]); el.children[1].disabled = g[key] <= 1; el.children[3].disabled = g[key] >= SIDE; } };
  };
  const colsStep = stepper('Columns', 'cols');
  const rowsStep = stepper('Rows', 'rows');
  function paint() {
    const r = picked();
    const many = r.x0 !== r.x1 || r.y0 !== r.y1;
    board.style.gridTemplateColumns = `repeat(${g.cols}, minmax(0, 1fr))`;
    board.style.gridTemplateRows = `repeat(${g.rows}, minmax(0, 1fr))`;
    const here = cellAt(cur.x, cur.y);
    fill(board, ...g.cells.map((c, i) => h('i', { class: `${many && touches(c, r) ? 'in' : ''}${c === here ? ' cur' : ''}${c.w * c.h > 1 ? ' joined' : ''}`, style: `grid-area:${c.y + 1} / ${c.x + 1} / span ${c.h} / span ${c.w}` }, c.hot ? [h('span', { prop: { innerHTML: I.spot } }), 'Hotspot'] : String(i + 1))));
    colsStep.paint();
    rowsStep.paint();
  }
  const squareAt = (e) => { const b = board.getBoundingClientRect(); return { x: Math.min(g.cols - 1, Math.max(0, Math.floor(((e.clientX - b.left) / b.width) * g.cols))), y: Math.min(g.rows - 1, Math.max(0, Math.floor(((e.clientY - b.top) / b.height) * g.rows))) }; };
  board.addEventListener('pointerdown', (e) => { if (e.button) return; cur = squareAt(e); anchor = { ...cur }; drag = { moved: false }; try { board.setPointerCapture(e.pointerId); } catch { /* no capture */ } paint(); });
  board.addEventListener('pointermove', (e) => { if (!drag) return; const sq = squareAt(e); if (sq.x === cur.x && sq.y === cur.y) return; cur = sq; drag.moved = true; paint(); });
  board.addEventListener('pointerup', () => { if (!drag) return; const moved = drag.moved; drag = null; if (moved) join(); else split(cellAt(cur.x, cur.y)); if (!moved) paint(); });
  board.addEventListener('pointercancel', () => { drag = null; anchor = { ...cur }; paint(); });
  const spot = (c) => { if (!c) return; if (c.hot) delete c.hot; else c.hot = true; changed(); };
  if (hotspot) board.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    cur = squareAt(e);
    anchor = { ...cur };
    paint();
    const c = cellAt(cur.x, cur.y);
    menuAt(e.clientX, e.clientY, [{ label: c?.hot ? 'No hotspot' : 'Hotspot', key: 'H', run: () => spot(c) }], 'Cell');
  });
  board.addEventListener('keydown', (e) => {
    const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (by) { cur = { x: Math.min(g.cols - 1, Math.max(0, cur.x + by[0])), y: Math.min(g.rows - 1, Math.max(0, cur.y + by[1])) }; if (!e.shiftKey) anchor = { ...cur }; paint(); } else if (e.key === 'Enter') join(); else if (e.key === 'Delete' || e.key === 'Backspace') split(cellAt(cur.x, cur.y)); else if (hotspot && (e.key === 'h' || e.key === 'H')) spot(cellAt(cur.x, cur.y)); else return;
    e.preventDefault();
    e.stopPropagation();
  });
  const el = h('div', { class: 'vw-edit' },
    h('div', { class: 'vw-edrow' }, colsStep.el, rowsStep.el, h('span', { class: 'grow' }), h('button', { class: 'pill', type: 'button', onclick: () => set(unitGrid(g.cols, g.rows)) }, 'Reset')),
    board,
    hotspot ? h('p', { class: 'hint' }, 'Right-click a cell for a hotspot.') : null);
  paint();
  return { el, get value() { return { cols: g.cols, rows: g.rows, cells: g.cells.map((c) => ({ ...c })) }; } };
}

/**
 * Builds the Viewing mode. `tools` is the round button of the top right corner (the other
 * mode, the settings, signing out), `configure` leads an administrator to the Configuration from the switch below, `target` is what a link asked for ("cam/<id>", "xview/<id>"…).
 */
export function mountViewing({ tools, target = '', configure = null }) {
  let dead = false;
  let cams = new Map(); // id → { id, name, ptz, live, playback, move, preset }
  const aspects = new Map(); // camera id → width / height of its first live picture (a camera turned upright is below 1); kept, see sameStep
  let groups = [];
  let xgroups = null; // the views and their folders (Milestone's view groups); null: not read yet
  let xerror = '';
  let dashes = null; // the dashboards this user sees ([{ id, name }]); null: not read yet
  let board = null; // the dashboard of a tab of its own
  const looked = new WeakMap(); // tab → { of, look }: where its dashboard or map is looked back at (timebar.js); gone with the tab
  let walls = null; // the alarm views this user sees ([{ id, name }]); null: not read yet
  let wallBoard = null; // the alarm view of a tab of its own
  let plans = null; // the maps this user sees ([{ id, name, kind }]); null: not read yet
  let mapHost = null; // the map of a tab of its own
  let forumHost = null; // the threads or the thread of a tab of its own
  let xreads = 0; // readings of the views after a change made here: one begun by itself before gives way to them
  let xTimer = null; // the cameras, then the views, are asked for again after a failure
  let term = '';
  const open = new Set(JSON.parse(kept('oxc.view.open') || '["all","views"]'));
  let picked = []; // the cameras picked in the tree, in the order they were picked
  let anchor = null;
  let shown = null; // { key, title, layout, rects?, cells, view?, dirty, more }
  let mode = 'live'; // the mode of the grid shown now
  let wanted = 'live'; // the mode the user chose: a tab without a camera to play back is shown live, the next one in Archive again
  let sel = -1; // the selected cell; -1: none, as at first in the Archive and after a press on the selected one
  let big = null;
  let cells = []; // what is on the screen: [{ box, cam, live, ptz, player }]
  let session = null;
  let line = null;
  let shutPick = null; // closes the calendar of the time, while it is open
  let speed = 1;
  let startAt = 0; // the time a link asked for
  let moment = null; // where the Archive stands while it is the chosen mode: { time, play }, also over a tab that has nothing to play back
  let figuresTimer = null;
  let frame = 0;
  let clockNote = '';
  let playMost = 16; // cameras recordings are played for at once: the service says (setting archiveMaxCells)
  let marks = { from: null, to: null }; // the span marked on the timeline for an export
  let states = null; // how the cameras are: id → { state, reason }; null until the service said it
  const exportsOf = exportsCenter();

  // ---------- the frame

  const search = h('ak-field', { type: 'search', placeholder: 'Search cameras and views…' });
  const treeBox = h('div', { class: 'tree vw-tree', role: 'tree' });
  const grid = h('div', { class: 'vw-grid' });
  const stage = h('div', { class: 'vw-stage' }, grid);
  const modeSeg = h('ak-seg', { value: 'live', label: 'Live or recordings' }, h('option', { value: 'live' }, 'Live'), h('option', { value: 'archive' }, 'Archive'), configure ? h('option', { value: 'config' }, 'Configuration') : null);
  const pickBar = h('div', { class: 'vw-pick', hidden: true });
  const ctl = (icon, label, act) => h('button', { class: 'pill icon', type: 'button', 'aria-label': label, 'data-tip': label, onclick: act, prop: { innerHTML: icon } });
  const dial = playDial({ onPlay: () => togglePlay(), onSpeed: (s) => setSpeed(s) });
  // One button a side: a press does the jump used last, which it names; the arrow beside it lists them all.
  let jumpBy = JUMPS.find((j) => j.id === kept('oxc.jump')) || JUMPS.find((j) => j.id === '10m');
  const toNext = (j) => j.id === 'recording' || !!j.of; // to the next one of a kind, not by a length
  const jumpLabel = (j, dir) => (toNext(j) ? `${dir > 0 ? 'Next' : 'Previous'} ${j.of ? `bookmark in ${j.of}` : 'recording'}` : j.label);
  const jumpIcon = (j, dir) => (j.id === 'picture' ? (dir > 0 ? I.stepOn : I.stepBack) : toNext(j) ? (dir > 0 ? I.seqOn : I.seqBack) : dir > 0 ? I.jumpOn : I.jumpBack);
  const jumpKey = (j, dir) => (j.key === undefined ? '' : `${j.key}${dir > 0 ? '→' : '←'}`);
  const jumpBtns = [-1, 1].map((dir) => {
    const goBtn = h('button', { class: 'vw-jump', type: 'button', onclick: () => (found() ? found().hop(dir, session.now(), !!session.playing) : jump(jumpBy, dir)) });
    const moreBtn = h('button', { class: 'vw-jumps', type: 'button', 'aria-haspopup': 'menu', 'aria-label': dir > 0 ? 'Other jumps on' : 'Other jumps back', 'data-tip': dir > 0 ? 'Other jumps on' : 'Other jumps back, play backwards', onclick: () => jumpMenu(dir), prop: { innerHTML: I.chevron } });
    return { dir, goBtn, el: h('div', { class: 'vw-split', role: 'group' }, dir > 0 ? [goBtn, moreBtn] : [moreBtn, goBtn]) };
  });
  // The metadata search (metasearch.js): while one is shown these buttons go from find to find.
  const searched = () => { const as = `${meta.on} ${meta.any} ${objects.on} ${objects.any}`; if (as !== jumpsAs) { jumpsAs = as; paintJumps(); } };
  const meta = metadataSearch({ cameras: () => rowsShown(), goTo: (ids, time) => goTo(ids, time), changed: searched, starting: () => objects.end() });
  // Object search (objectsearch.js) shares the timeline's one place for finds with it: starting one ends the other.
  const objects = objectSearch({ camera: () => oneCam('playback'), cell: (id) => cellOf(id), rows: () => rowsShown(), goTo: (ids, time) => goTo(ids, time), changed: searched, starting: () => { if (meta.on) meta.end(); } });
  const found = () => (meta.on ? meta : objects.on ? objects : null);
  let jumpsAs = '';
  function paintJumps() {
    for (const { dir, goBtn } of jumpBtns) {
      const search = found();
      goBtn.classList.toggle('find', !!search);
      goBtn.disabled = !!search && !search.any;
      if (search) {
        const name = dir > 0 ? 'Next find' : 'Previous find';
        const way = h('i', { prop: { innerHTML: dir > 0 ? I.seqOn : I.seqBack } });
        goBtn.replaceChildren(...(dir > 0 ? [h('span', {}, name), way] : [way, h('span', {}, name)]));
        goBtn.setAttribute('aria-label', name);
        delete goBtn.dataset.tip;
        continue;
      }
      const key = jumpKey(jumpBy, dir);
      const label = `${jumpLabel(jumpBy, dir)}${toNext(jumpBy) ? '' : dir > 0 ? ' on' : ' back'}${key ? ` (${key})` : ''}`;
      const icon = jumpIcon(jumpBy, dir);
      const sign = h('i', { prop: { innerHTML: icon } });
      const text = h('span', {}, jumpBy.text);
      goBtn.replaceChildren(...(dir > 0 ? [text, sign] : [sign, text]));
      goBtn.dataset.tip = label;
      goBtn.setAttribute('aria-label', label);
    }
  }
  paintJumps();
  // Time-lapse (lapse.js) and Object search are of one camera: their buttons are there while the Archive shows one the user
  // may export, or play, alone in the view or enlarged out of its grid.
  const oneCam = (right) => {
    if (mode !== 'archive' || !session) return null;
    const id = big !== null ? (cells[big]?.player ? cells[big].cam?.id : null) : lineRows.length === 1 ? lineRows[0].id : null;
    return id && cams.get(id)?.[right] ? cams.get(id) : null;
  };
  const lapseCam = () => oneCam('export');
  /** The cell that shows a camera of the Archive: the enlarged one, or in the grid the first that plays it. */
  const cellOf = (id) => {
    const of = (c) => !!c?.player && String(c.cam?.id).toLowerCase() === String(id).toLowerCase();
    if (big !== null) return of(cells[big]) ? cells[big] : null;
    return cells.find(of) || null;
  };
  const lapse = timeLapse({ camera: lapseCam, masked: (id) => !!cellOf(id)?.player?.privacy.mask, exports: exportsOf });
  const said = h('span', { class: 'vw-said', role: 'status' });
  // The switch sits in a tab that grows out of the bottom edge. Live: it comes when the pointer
  // is near the bottom (or it has the focus) and goes a moment after. Archive: it stays, with the
  // timeline above it and the controls on both sides.
  const tab = h('div', { class: 'notch bc vw-tab away' }, modeSeg);
  const gap = h('div', { class: 'vw-gap' }); // the room of the tab, below the controls
  // A bookmark at the time of the clock, on the selected camera: shown where its role lets the user add one.
  const bookBtn = ctl(I.bookmark, 'Add a bookmark here (B)', () => addBookmark());
  bookBtn.hidden = true;
  const booksBtn = ctl(I.bookmarks, 'Search bookmarks…', () => findBookmarks());
  booksBtn.hidden = true;
  // The span for an export: its begin and its end are set at the time of the clock, of the selected camera.
  const markIn = ctl(I.markIn, 'Start of the export here (I)', () => mark('from'));
  const markOut = ctl(I.markOut, 'End of the export here (O)', () => mark('to'));
  // A save icon (the round button beside it with the arrow lists the exports): its tip says what it exports.
  const exportBtn = h('button', { class: 'pill icon', type: 'button', disabled: true, 'aria-label': 'Export…', onclick: () => exportSpan(), prop: { innerHTML: I.save } });
  // Takes the marks away, beside Export… while one is set.
  const clearMarks = ctl(ic('close'), 'Clear the export marks', () => { marks = { from: null, to: null }; paintMarks(); });
  clearMarks.hidden = true;
  const exportBox = h('div', { class: 'vw-export', hidden: true, role: 'group', 'aria-label': 'Export' }, markIn, markOut, exportBtn, clearMarks);
  // An evidence lock for the span of the export marks (or a minute round the time shown), where the role lets the user set one.
  const lockBtn = ctl(I.lock, 'Lock evidence…', () => addLock());
  lockBtn.hidden = true;
  // Recordings of the span fetched from the selected camera's own storage, where it keeps them and the user may (6.8).
  const retrieveBtn = ctl(I.retrieve, 'Retrieve from camera…', () => addRetrieve());
  retrieveBtn.hidden = true;
  // The evidence locks of the cameras played, whenever they are (owner's wish, 2026-12-18): their number on a button; a press
  // lists them, and one chosen is gone to.
  const locksCount = h('span', {});
  const locksBtn = h('button', { class: 'pill vw-locks', type: 'button', hidden: true, onclick: () => lockMenu() }, h('span', { class: 'vw-locks-ic', prop: { innerHTML: I.lock } }), locksCount);
  // What the cameras recognised, as boxes over the pictures (metaboxes.js).
  const boxes = metadataBoxes({
    cells: () => cells.filter((c) => c.player).map((c) => ({ id: c.cam.id, el: c.mirror?.el || c.player.el, player: c.player })),
    clock: () => ({ time: session.now(), speed: session.clock.playing ? session.clock.speed : 0 }), search: meta });
  // What belongs to a time is on the left, Play under the time in the middle, what is taken out of the system on the right.
  const leftCtl = h('div', { class: 'vw-ctl left' }, said, booksBtn, bookBtn, locksBtn, lockBtn, meta.button, meta.stop, objects.button, objects.progress, objects.stop);
  const midCtl = h('div', { class: 'vw-ctl mid' }, jumpBtns[0].el, dial.el, jumpBtns[1].el);
  const rightCtl = h('div', { class: 'vw-ctl right' }, retrieveBtn, lapse.button, exportBox, exportsOf.button);
  const lineBox = h('div', { class: 'vw-line' });
  const barRow = h('div', { class: 'vw-row' }, leftCtl, midCtl, rightCtl, gap);
  const bar = h('div', { class: 'vw-bar', hidden: true }, lineBox, barRow);

  const resizer = h('div', { class: 'resizer', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': 'Width of the side', tabindex: '0' });
  // The side is the cameras and views. At its foot a strip names the newest New alarm and their number; a press on it (or Alt+A)
  // slides the alarms of Milestone up over the tree as a sheet, and its head (or Escape) lets it down again (owner's choice, 2026-12-18).
  const camBox = h('div', { class: 'vw-cams' }, search, treeBox, pickBar);
  const alarms = alarmCenter({ cameras: () => cams, quiet: (a) => !!wallBoard?.shows(a.id), onCount: (c) => paintCount(c), onDenied: (on) => { if (on === strip.hidden) return; strip.hidden = on; if (on && side.classList.contains('alarms')) sideTo('cameras'); }, onPanel: () => sideTo('alarms'), onStats: () => openTarget('alarmstats'), onGiven: () => stats.unpick(), onChanged: (list) => stats.changed(list),
    // As a link does it: the reason is asked as there, and no more cameras are taken than are played at once.
    onArchive: (ids, at) => openTarget(`cam/${ids.slice(0, Math.min(MOST, playMost)).join(',')}/archive/${Math.round(at)}`) });
  const stats = alarmStats({ cameras: () => cams, onPick: (what) => { alarms.give(what); if (what && !dead) sideTo('alarms'); } });
  const stripBell = h('span', { class: 'vw-bell', prop: { innerHTML: ic('bell') } });
  const stripText = h('span', { class: 'vw-strip-text' }, 'Alarms');
  const stripCount = h('b', { class: 'vw-count', hidden: true });
  const strip = h('button', { class: 'vw-strip', type: 'button', 'aria-expanded': 'false', 'aria-keyshortcuts': 'Alt+A', onclick: (e) => sideTo('alarms', { keys: !e.detail }) },
    stripBell, stripText, stripCount, h('span', { class: 'vw-strip-arrow', prop: { innerHTML: I.chevron } }));
  const sheetCount = h('b', { class: 'vw-count', hidden: true });
  const sheetHead = h('button', { class: 'vw-sheet-head', type: 'button', 'aria-expanded': 'true', 'aria-keyshortcuts': 'Alt+A', 'data-tip': 'Back to the cameras (Escape)', onclick: () => sideTo('cameras', { back: true }) },
    h('span', { class: 'vw-bell', prop: { innerHTML: ic('bell') } }), h('span', { class: 'vw-strip-text' }, 'Alarms'), sheetCount, h('span', { class: 'vw-strip-arrow', prop: { innerHTML: I.chevron } }));
  const dim = h('div', { class: 'vw-dim', onclick: () => sideTo('cameras', { back: true }) });
  const sheet = h('div', { class: 'vw-sheet', role: 'region', 'aria-label': 'Alarms', inert: true }, sheetHead, alarms.el);
  const sideIn = h('div', { class: 'side-in' }, camBox, strip, dim, sheet);
  const side = h('div', { class: 'pane side', density: 'compact' }, resizer, h('div', { class: 'surface' }, sideIn));
  // Escape lets the sheet down, after what lies in it had it: a menu, a list's selection, a search with text in it.
  sheet.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
    if (e.target.closest?.('input, textarea') && e.target.value) return;
    e.preventDefault();
    e.stopPropagation();
    sideTo('cameras', { back: true });
  });
  // The side folded away leaves a tab at the left edge, which comes when the pointer is near it; while there are New alarms it
  // stays and carries the bell and their number.
  const unfoldBell = h('span', { class: 'vw-bell', hidden: true, prop: { innerHTML: ic('bell') } });
  const unfoldCount = h('b', { class: 'vw-count', hidden: true });
  const unfold = h('button', { class: 'vw-unfold away', type: 'button', hidden: true, 'aria-label': 'Show cameras and views', 'data-tip': 'Show cameras and views', onclick: (e) => { fold(false); if (!e.detail) resizer.focus(); } },
    h('span', { class: 'vw-unfold-arrow', prop: { innerHTML: I.chevron } }), unfoldBell, unfoldCount);
  // The tabs: each holds what it shows; the open one is `shown`.
  const tabs = tabStrip({ key: tabsKey, show: (t) => { const r = t.shown && /^(cams|temp|forum)$/.test(t.shown.kind) ? null : resolve(t.shown ? whatOf(t.shown) : t.what); if (r) t.shown = r; picked = t.shown?.kind === 'cams' ? [...t.shown.cells] : []; apply(t.shown || null); }, look: lookOf, what: whatOf, busy: () => !!document.querySelector('dialog[open], body > [role="menu"]') });
  const el = h('div', { class: 'screen vw' }, side, unfold,
    h('div', { class: 'pane' }, tabs.el, h('div', { class: 'surface' }, h('div', { class: 'vw-main' }, stage, bar)), h('div', { class: 'notch tr' }, tools), tab));
  const pane = el.lastElementChild;
  // The pictures have the menu of what is shown: a grid that has no row in the tree (cameras dropped into cells) is kept as a view from here.
  // A cell of a view that shows a dashboard or a map (dragged in from the tree), a hotspot or something of the Smart Client has it taken
  // out here; an administrator goes to the page of a dashboard or a map; an empty cell becomes a hotspot.
  grid.addEventListener('contextmenu', (e) => {
    const i = Number(e.target.closest('.vw-cell')?.dataset.cell);
    const dash = shown?.kind === 'xview' && Number.isInteger(i) && !shown.cells[i] ? (shown.dash?.[i] ? dashEntries(i) : shown.plan?.[i] ? planEntries(i) : shown.other?.[i] ? otherEntries(i) : !shown.unseen?.[i] ? emptyEntries(i) : []) : [];
    if (mode === 'archive') e.preventDefault(); // no menu of the browser over a recording either
    // Not in the Archive (owner): there one looks at recordings, views are made in Live.
    const items = [...dash, ...(keepable() && mode !== 'archive' ? [...(dash.length ? [{ sep: true }] : []), { label: 'Save as view…', run: keepShown }] : [])];
    if (!items.length) return;
    e.preventDefault();
    menuAt(e.clientX, e.clientY, items, shown.title);
  });
  let tabTimer = null;
  const touch = window.matchMedia?.('(hover: none)').matches;
  const tabShow = (on) => { clearTimeout(tabTimer); if (on || touch || mode === 'archive') tab.classList.remove('away'); else tabTimer = setTimeout(() => { if (!tab.matches(':focus-within') && mode !== 'archive') tab.classList.add('away'); }, 1500); };
  pane.addEventListener('pointermove', (e) => tabShow(pane.getBoundingClientRect().bottom - e.clientY < 80));
  pane.addEventListener('pointerleave', () => tabShow(false));
  tab.addEventListener('focusin', () => tabShow(true));
  tab.addEventListener('focusout', () => tabShow(false));
  if (touch) tab.classList.remove('away');
  divider(resizer, {
    // Well under the least width it folds away; the same drag can bring it back, so it is taken out of the page only at the release.
    move: (e) => { const px = e.clientX - side.getBoundingClientRect().left; side.classList.toggle('folded', px < SIDE_LEAST / 2); if (px >= SIDE_LEAST / 2) sideWidth(px); },
    end: () => { if (side.classList.contains('folded')) fold(true); },
    step: (by) => { const px = side.getBoundingClientRect().width + by; if (px < SIDE_LEAST) { fold(true); unfold.focus(); } else sideWidth(px); },
  });
  const SIDE_LEAST = 240;
  const sideWidth = (px) => { side.style.width = `${Math.round(Math.min(Math.max(px, SIDE_LEAST), window.innerWidth * 0.6))}px`; keep('oxc.side', String(parseInt(side.style.width, 10))); };
  let unfoldTimer = null;
  const unfoldShow = (on, ms = 600) => { clearTimeout(unfoldTimer); if (on || touch || alarmsNew.count) unfold.classList.remove('away'); if (!on && !touch && !alarmsNew.count) unfoldTimer = setTimeout(() => unfold.classList.add('away'), ms); };
  function fold(on) {
    side.hidden = on;
    side.classList.remove('folded');
    unfold.hidden = !on;
    keep('oxc.view.side', on ? 'folded' : '');
    if (on) { unfoldShow(true); unfoldShow(false, 2500); } // seen once, so its place is known
  }
  el.addEventListener('pointermove', (e) => { if (!side.hidden) return; const near = e.clientX < 60; if (near || !unfold.classList.contains('away')) unfoldShow(near); });
  if (Number(kept('oxc.side'))) side.style.width = `${Number(kept('oxc.side'))}px`;
  let alarmsNew = { count: 0, newest: null, top: null };
  /**
   * The alarms over the tree, or the cameras again. `keys`: opened by a key, so the focus goes into the list;
   * `back`: the focus that was in the sheet goes back to the strip; `quiet`: the focus stays where it is.
   */
  function sideTo(kind, { keys = false, back = false, quiet = false } = {}) {
    const on = kind === 'alarms';
    if (on && strip.hidden) return; // Milestone lets this user see no alarms
    if (side.hidden) fold(false);
    const was = side.classList.contains('alarms');
    side.classList.toggle('alarms', on);
    sheet.inert = !on;
    camBox.inert = on;
    strip.inert = on;
    strip.setAttribute('aria-expanded', String(on));
    alarms.shown(on);
    keep('oxc.view.panel', on ? 'alarms' : null);
    if (on && keys) alarms.focusList();
    else if (on && !was && !quiet) sheetHead.focus({ preventScroll: true });
    if (!on && was && (back || sheet.contains(document.activeElement))) strip.focus({ preventScroll: true });
  }
  /**
   * The New alarms on the strip, the head of the sheet and the folded tab: their number as a pill in the colour of the highest
   * priority among them, always beside the bell, with the words in the tip and the label (an exception to "no numbers" the owner
   * made); the strip names the newest of them. With none, the bell and "Alarms" alone.
   */
  function paintCount(c = alarmsNew) {
    alarmsNew = c;
    const { newest, top } = c;
    // More open alarms than the service gives: the number is what the page holds of them, and says there are more.
    const count = c.count ? `${c.count.toLocaleString()}${c.more ? '+' : ''}` : 0;
    const words = count ? `Alarms, ${count} new${top?.name ? `, the highest ${top.name}` : ''}` : 'Alarms';
    const tone = count ? top?.level || 'low' : '';
    for (const b of [stripCount, sheetCount, unfoldCount]) {
      b.hidden = !count;
      if (b.textContent !== String(count)) b.textContent = String(count);
      b.className = `vw-count${tone ? ` ${tone}` : ''}`;
    }
    const name = newest ? [newest.name, newest.source].filter(Boolean).join(' – ') : '';
    if (stripText.textContent !== (name || 'Alarms')) stripText.textContent = name || 'Alarms';
    stripText.classList.toggle('named', !!name);
    // The bell of the strip has the colour of the alarm it names.
    stripBell.className = `vw-bell${newest ? ` ${PRIORITY[newest.priority?.level] || 'low'}` : ''}`;
    const said = name ? `${words}. The newest: ${name}` : words;
    strip.setAttribute('aria-label', `${said} (Alt+A)`);
    strip.dataset.tip = `${said} (Alt+A)`;
    sheetHead.setAttribute('aria-label', `${words}. Back to the cameras`);
    unfoldBell.hidden = !count;
    unfoldBell.className = `vw-bell ${tone}`;
    unfold.classList.toggle('tall', !!count);
    const tip = count ? `Show cameras and views. ${words}` : 'Show cameras and views';
    unfold.setAttribute('aria-label', tip);
    unfold.dataset.tip = tip;
    if (!unfold.hidden) unfoldShow(false);
  }
  paintCount();
  sideTo(kept('oxc.view.panel') === 'alarms' ? 'alarms' : 'cameras', { quiet: true });
  if (kept('oxc.view.side') === 'folded') fold(true);

  // ---------- the tree

  const camsIn = (g) => [...g.cameras, ...g.groups.flatMap(camsIn)].filter((id, i, all) => all.indexOf(id) === i && cams.has(id));
  const findGroup = (id, list = groups) => { for (const g of list) { if (g.id === id) return g; const inner = findGroup(id, g.groups); if (inner) return inner; } return null; };
  const xviews = (list = xgroups || []) => list.flatMap((g) => [...g.views, ...xviews(g.groups)]);
  /** A folder (a view group of Milestone) by its id, with whether it is in the user's private group. */
  const xfolder = (id, list = xgroups || [], mine = null) => {
    for (const g of list) {
      const own = mine ?? !!g.private;
      if (g.id === id) return { g, mine: own };
      const inner = xfolder(id, g.groups, own);
      if (inner) return inner;
    }
    return null;
  };
  // Views and folders are made in the user's private group or in a folder inside a group at the top, as the service takes them.
  const takesViews = (g) => !!g.private || !g.top;
  /** The folders a view may be saved or moved into by this user, with the way to each ("Private › Night"). */
  const xtargets = (list = xgroups || [], mine = null, way = []) => list.flatMap((g) => {
    const own = mine ?? !!g.private;
    const here = [...way, g.name];
    return [...((own || S.admin) && takesViews(g) ? [{ g, way: here.join(' › ') }] : []), ...xtargets(g.groups, own, here)];
  });
  const VIEW_DRAG = 'application/x-oxc-view';
  const hotOf = new Map(); // key of a view → what its hotspots show (cell → camera): kept while the mode is, over a save and a change of tab
  const DASH_DRAG = 'application/x-oxc-dashboard';
  const MAP_DRAG = 'application/x-oxc-map';
  /** A view with its folder, and whether it is in the user's private group (or a folder inside it). */
  const xfind = (id, list = xgroups || [], mine = null) => {
    for (const g of list) {
      const own = mine ?? !!g.private;
      const v = g.views.find((x) => x.id === id);
      if (v) return { v, g, mine: own };
      const inner = xfind(id, g.groups, own);
      if (inner) return inner;
    }
    return null;
  };

  function row({ key, depth, icon, text, has = false, sub = '', drag = null, view = null, tip = '', cls = '', more = null, menu = null }) {
    const isOpen = open.has(key) || (term && has);
    const r = h('div', { class: `tn${shown?.key === key ? ' cur' : ''}${cls}`, role: 'treeitem', tabindex: '-1', 'aria-expanded': has ? String(!!isOpen) : null, draggable: drag || view ? 'true' : null, 'data-tip': tip || null, dataset: { key } },
      h('span', { class: `tw${has ? '' : ' none'}`, prop: { innerHTML: I.chevron } }), h('span', { class: 'ti', prop: { innerHTML: icon } }), h('span', { class: 'tt' }, text),
      sub ? h('span', { class: 'ts' }, sub) : null,
      more ? h('button', { class: 'tm', type: 'button', 'aria-label': `More for ${text}`, prop: { innerHTML: I.more }, onclick: (e) => { e.stopPropagation(); const b = e.currentTarget.getBoundingClientRect(); more(b.left, b.bottom); } }) : null);
    r.style.setProperty('--d', depth);
    if (drag) r.addEventListener('dragstart', (e) => { const ids = drag(); e.dataTransfer.setData('text/plain', ids.map((id) => cams.get(id)?.name || '').join('\n')); e.dataTransfer.setData('application/x-oxc-cameras', JSON.stringify(ids)); e.dataTransfer.effectAllowed = 'copy'; });
    // A view the user may change is dragged onto another folder to move it there.
    if (view) r.addEventListener('dragstart', (e) => { e.dataTransfer.setData('text/plain', text); e.dataTransfer.setData(VIEW_DRAG, view); e.dataTransfer.effectAllowed = 'move'; });
    // The browser's own menu never shows on a row: a row without a menu of its own shows nothing.
    r.addEventListener('contextmenu', (e) => { e.preventDefault(); (more || menu)?.(e.clientX, e.clientY); });
    return r;
  }
  // How a camera is, as the tree of the Configuration says it: the colour of its icon, and always the word too
  // (by the colour of its icon, in the tip and in the name for a screen reader; no word beside the name: owner's decision).
  const WORD = { online: 'Online', offline: 'Offline', unlicensed: 'Not licensed', disabled: 'Disabled', unknown: 'State unknown' };
  const beside = (r, text) => {
    let s = r.querySelector(':scope > .ts.st');
    if (!text) { s?.remove(); return; }
    if (!s) { s = h('span', { class: 'ts st' }); r.querySelector(':scope > .tt').after(s); }
    if (s.textContent !== text) s.textContent = text;
  };
  const tipOf = (r, text) => { if (text) r.dataset.tip = text; else delete r.dataset.tip; };
  function camState(r, c) {
    const s = states?.get(c.id);
    const word = s ? WORD[s.state] || '' : '';
    const why = s?.reason && s.reason.toLowerCase() !== word.toLowerCase() ? s.reason : '';
    r.classList.remove('is-ok', 'is-bad', 'is-off');
    if (s && CAM_TONE[s.state]) r.classList.add(`is-${CAM_TONE[s.state]}`);
    tipOf(r, [c.ptz ? 'PTZ camera' : '', word, why].filter(Boolean).join('\n'));
    if (word) r.setAttribute('aria-label', [c.name, word, why].filter(Boolean).join(', ')); else r.removeAttribute('aria-label');
    return r;
  }
  /** After a reading of the states: the rows that are there are changed in place, none is built anew (one may be under the pointer or on its way to a cell). */
  function paintStates(changed = null) {
    for (const r of treeBox.querySelectorAll('.tn')) {
      const key = r.dataset.key || '';
      if (key.startsWith('c:')) { const id = key.slice(2).split('@')[0]; if (cams.has(id) && (!changed || changed.has(id))) camState(r, cams.get(id)); }
    }
    hideOffline();
  }
  /**
   * The Client Setting "Hide offline cameras in the Live tree": the rows of offline cameras, and of groups in which no other is left, are
   * there but hidden, so one that comes online is shown in its place. Not in the Archive: what it recorded is still to be found.
   */
  function hideOffline() {
    const on = client.hideOffline && mode === 'live';
    const away = (id) => states?.get(id)?.state === 'offline';
    const some = (g, test) => g.cameras.some((id) => cams.has(id) && test(id)) || g.groups.some((inner) => some(inner, test));
    const emptied = (g) => {
      const found = (id) => !term || matches(cams.get(id).name, term) || matches(g.name, term); // the cameras the search left under it
      return !!g && some(g, (id) => found(id) && away(id)) && !some(g, (id) => found(id) && !away(id));
    };
    const rows = [...treeBox.querySelectorAll('.tn')];
    const at = rows.findIndex((r) => r.tabIndex === 0);
    const held = at >= 0 && rows[at] === document.activeElement;
    for (const r of rows) {
      const key = r.dataset.key;
      r.hidden = on && (key.startsWith('c:') ? away(key.slice(2).split('@')[0]) : key.startsWith('g:') && emptied(findGroup(key.slice(2))));
    }
    if (at < 0 || !rows[at].hidden) return;
    // The stop of the Tab key, and the focus when it was there, go to the nearest row that is seen.
    const next = rows.slice(at).find((r) => !r.hidden) || rows.slice(0, at).reverse().find((r) => !r.hidden);
    if (!next) return;
    rows[at].tabIndex = -1;
    next.tabIndex = 0;
    if (held) next.focus({ preventScroll: true });
  }

  const camRow = (id, depth, parent) => {
    const c = cams.get(id);
    return camState(row({ key: `c:${id}@${parent}`, depth, icon: c.ptz ? I.ptz : I.camera, text: c.name, cls: picked.includes(id) ? ' sel' : '', tip: c.ptz ? 'PTZ camera' : '', drag: () => (picked.includes(id) && picked.length > 1 ? picked : [id]),
      menu: (x, y) => { const ids = picked.includes(id) && picked.length > 1 ? picked : [id]; menuAt(x, y, [{ label: 'Open in new tab', run: () => show(camsShown(ids, ids.length === 1 ? `c:${id}@${parent}` : 'picked'), true) }, { label: 'Save as view…', run: () => saveAs(ids, ids.length === 1 ? c.name : '') }], ids.length === 1 ? c.name : plural(ids.length, 'camera')); } }), c);
  };

  // A group with more cameras than a grid holds says in the tip of its row how many of them are shown.
  const partOf = (key, n) => (shown?.key === key && shown.more ? `${MOST} of ${n} cameras are shown` : '');
  function paintTree() {
    const out = [];
    const hit = (name) => matches(name, term);
    const all = [...cams.values()];
    const groupRows = (g, depth) => {
      const inside = camsIn(g);
      const mine = term ? inside.filter((id) => hit(cams.get(id).name)) : inside;
      if (term && !mine.length && !hit(g.name)) return;
      const key = `g:${g.id}`;
      out.push(row({ key, depth, icon: I.folder, text: g.name, has: true, tip: partOf(key, inside.length), drag: () => inside.slice(0, MOST), menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey(key, true) }, { label: 'Save as view…', run: () => saveAs(inside.slice(0, MOST), g.name) }], g.name) }));
      if (!(open.has(key) || term)) return;
      for (const inner of g.groups) groupRows(inner, depth + 1);
      for (const id of g.cameras) if (cams.has(id) && (!term || hit(cams.get(id).name) || hit(g.name))) out.push(camRow(id, depth + 1, key));
    };
    // The order of the tree (owner, 2026-12-24): views, cameras, visuals.
    // The views of Milestone in their folders (its view groups). A new view or folder goes into the user's private group from here, elsewhere from the menu of a folder.
    const privateGroup = (xgroups || []).find((g) => g.private);
    out.push(h('div', { class: 'cap vw-cap', oncontextmenu: privateGroup ? (e) => { e.preventDefault(); menuAt(e.clientX, e.clientY, folderEntries(privateGroup), 'Views'); } : null }, h('span', { class: 'grow' }, 'Views'),
      privateGroup ? h('button', { class: 'tm on', type: 'button', 'aria-label': 'New view in Private…', 'data-tip': 'New view in Private…', prop: { innerHTML: I.plus }, onclick: () => newXView(privateGroup) }) : null));
    const xRows = (g, depth, mine) => {
      const inside = xviews([g]);
      if (term && !inside.some((v) => hit(v.name)) && !hit(g.name)) return;
      const key = `xg:${g.id}`;
      const edits = mine || S.admin;
      // A group at the top takes folders (where the Smart Client keeps its views), not views of its own.
      const menu = edits && !(g.private && !mine) ? (x, y) => menuAt(x, y, folderEntries(g), g.name) : null;
      const r = row({ key, depth, icon: I.folder, text: g.name, has: true, menu });
      if (edits && takesViews(g)) takesDropped(r, g);
      out.push(r);
      if (!(open.has(key) || term)) return;
      for (const inner of g.groups) xRows(inner, depth + 1, mine);
      for (const v of g.views) {
        if (term && !hit(v.name) && !hit(g.name)) continue;
        const k = `xv:${v.id}`;
        out.push(row({ key: k, depth: depth + 1, icon: I.grid, text: v.name, view: edits ? v.id : null, more: edits ? (x, y) => xviewMenu(v, g, x, y) : null, menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey(k, true) }], v.name) }));
        if (saveSaid.key === k) beside(out[out.length - 1], saveSaid.text);
      }
    };
    if (xgroups === null) out.push(h('p', { class: 'hint' }, xerror || 'Reading…'));
    else if (!xgroups.length) out.push(h('p', { class: 'hint' }, 'There is no view for you.'));
    else for (const g of xgroups) xRows(g, 0, !!g.private);

    const some = term ? all.filter((c) => hit(c.name)) : all;
    out.push(h('div', { class: 'cap vw-cap' }, 'Cameras'));
    out.push(row({ key: 'all', depth: 0, icon: I.folder, text: 'All cameras', has: true, tip: partOf('all', all.length), drag: () => all.slice(0, MOST).map((c) => c.id),
      menu: all.length ? (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey('all', true) }, { label: 'Save as view…', run: () => saveAs(all.slice(0, MOST).map((c) => c.id), '') }], 'All cameras') : null }));
    if (open.has('all') || term) for (const c of some) out.push(camRow(c.id, 1, 'all'));
    for (const g of groups) groupRows(g, 0);
    if (!all.length) out.push(h('p', { class: 'hint' }, 'There is no camera you may see.'));

    // The dashboards shared with this user (all of them for an administrator): a press opens one in a tab, a drag puts it into a cell of a view.
    const boards = (dashes || []).filter((d) => !term || hit(d.name));
    const sirens = (walls || []).filter((v) => !term || hit(v.name));
    const atlas = (plans || []).filter((m) => !term || hit(m.name));
    // Dashboards, alarm views and maps stand under one heading, as under Visuals of the Configuration; the icon says which is which.
    if (boards.length || sirens.length || atlas.length) out.push(h('div', { class: 'cap vw-cap' }, 'Visuals'));
    if (boards.length) {
      for (const d of boards) {
        const r = row({ key: `d:${d.id}`, depth: 0, icon: I.dash, text: d.name, menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey(`d:${d.id}`, true) }, S.admin && { label: 'Change the dashboard…', icon: 'edit', run: () => goConfig(`dash:${d.id}`) }].filter(Boolean), d.name) });
        r.draggable = true;
        r.addEventListener('dragstart', (e) => { e.dataTransfer.setData('text/plain', d.name); e.dataTransfer.setData(DASH_DRAG, d.id); e.dataTransfer.effectAllowed = 'copy'; });
        out.push(r);
      }
    }
    // The alarm views shared with this user (all of them for an administrator): a press opens one in a tab.
    for (const v of sirens) out.push(row({ key: `av:${v.id}`, depth: 0, icon: ic('siren'), text: v.name, menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey(`av:${v.id}`, true) }, S.admin && { label: 'Change the alarm view…', icon: 'edit', run: () => goConfig(`alarmview:${v.id}`) }].filter(Boolean), v.name) }));
    // The maps shared with this user: a press opens one in a tab, a drag puts it into a cell of a view.
    if (atlas.length) {
      for (const m of atlas) {
        const r = row({ key: `m:${m.id}`, depth: 0, icon: I.map, text: m.name, menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey(`m:${m.id}`, true) }, S.admin && { label: 'Change the map…', icon: 'edit', run: () => goConfig(`map:${m.id}`) }].filter(Boolean), m.name) });
        r.draggable = true;
        r.addEventListener('dragstart', (e) => { e.dataTransfer.setData('text/plain', m.name); e.dataTransfer.setData(MAP_DRAG, m.id); e.dataTransfer.effectAllowed = 'copy'; });
        out.push(r);
      }
    }
    forumRows(out, boards.length || sirens.length || atlas.length);
    const top = treeBox.scrollTop;
    const had = treeBox.contains(document.activeElement) ? document.activeElement.dataset?.key : null;
    fill(treeBox, ...out);
    treeBox.scrollTop = top;
    // One row is the stop of the Tab key: the one that had the focus, else the open one, else the first.
    const rowOf = (key) => (key ? treeBox.querySelector(`.tn[data-key="${CSS.escape(key)}"]`) : null);
    const stop = rowOf(had) || treeBox.querySelector('.tn.cur') || treeBox.querySelector('.tn');
    stop?.setAttribute('tabindex', '0');
    if (had) rowOf(had)?.focus({ preventScroll: true });
    hideOffline();
  }

  /** The forums this user reads under a row of their own, in folders by group; the icon has a colour while something is new. */
  function forumRows(out, headed) {
    const all = forumList();
    const hit = (f) => !term || matches(f.name, term) || matches(f.group || '', term) || matches('Forums', term);
    const some = all.filter(hit).sort(byNameOf);
    if (!some.length) return;
    if (!headed) out.push(h('div', { class: 'cap vw-cap' }, 'Visuals'));
    const unfolded = (key) => open.has(key) || !!term;
    out.push(row({ key: 'fm:all', depth: 0, icon: ic('forums'), text: 'Forums', has: true, cls: !unfolded('fm:all') && all.some((f) => f.fresh) ? ' is-new' : '',
      menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey('fm:all', true) }], 'Forums') }));
    if (!unfolded('fm:all')) return;
    const forumRow = (f, depth) => row({ key: `fm:${f.id}`, depth, icon: ic('forum'), text: f.name, cls: f.fresh ? ' is-new' : '',
      menu: (x, y) => menuAt(x, y, [{ label: 'Open in new tab', run: () => openKey(`fm:${f.id}`, true) }, S.admin && { label: 'Change the forum…', icon: 'edit', run: () => goConfig(`forum:${f.id}`) }].filter(Boolean), f.name) });
    for (const g of [...new Set(some.map((f) => f.group).filter(Boolean))].sort(byName)) {
      const key = `fg:${g}`;
      out.push(row({ key, depth: 1, icon: I.folder, text: g, has: true, cls: !unfolded(key) && some.some((f) => f.group === g && f.fresh) ? ' is-new' : '' }));
      if (unfolded(key)) for (const f of some.filter((x) => x.group === g)) out.push(forumRow(f, 2));
    }
    for (const f of some.filter((x) => !x.group)) out.push(forumRow(f, 1));
  }

  /** A folder row takes a view dragged onto it: the view is moved there. */
  function takesDropped(r, g) {
    r.addEventListener('dragover', (e) => { if (!e.dataTransfer.types.includes(VIEW_DRAG)) return; e.preventDefault(); e.dataTransfer.dropEffect = 'move'; r.classList.add('drop'); });
    r.addEventListener('dragleave', () => r.classList.remove('drop'));
    r.addEventListener('drop', (e) => { r.classList.remove('drop'); const id = e.dataTransfer.getData(VIEW_DRAG); if (!id) return; e.preventDefault(); moveView(id, g); });
  }

  // By keyboard, as in the tree of the Configuration: arrows move and unfold, Enter and Space open (with Ctrl or Shift: pick several), the menu key opens the menu.
  treeBox.addEventListener('keydown', (e) => {
    const r = e.target.closest?.('.tn');
    if (!r || e.target !== r) return;
    const rows = [...treeBox.querySelectorAll('.tn:not([hidden])')];
    const at = rows.indexOf(r);
    const to = (row) => { if (!row) return; for (const x of rows) x.tabIndex = -1; row.tabIndex = 0; row.focus(); };
    const folds = r.getAttribute('aria-expanded');
    if (e.key === 'ArrowDown') to(rows[at + 1]);
    else if (e.key === 'ArrowUp') to(rows[at - 1]);
    else if ((e.key === 'ArrowRight' && folds === 'false') || (e.key === 'ArrowLeft' && folds === 'true')) r.querySelector('.tw').click();
    else if (e.key === 'Enter' || e.key === ' ') r.dispatchEvent(new MouseEvent('click', { bubbles: true, ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, metaKey: e.metaKey }));
    else if (isMenuKey(e)) { const b = r.getBoundingClientRect(); r.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: b.left + 40, clientY: b.bottom })); }
    else if ((e.key === 'F2' || e.key === 'Delete') && !e.ctrlKey && !e.altKey && !e.shiftKey && keyed(r.dataset.key, e.key)) { /* done by keyed */ }
    else if ((e.key === 'ArrowRight' || e.key === 'ArrowLeft') && !e.ctrlKey && !e.shiftKey) { /* nothing to fold here: the key is still the tree's, not a step in the recordings */ }
    else return;
    e.preventDefault();
    e.stopPropagation();
  });

  treeBox.addEventListener('click', (e) => {
    const r = e.target.closest('.tn');
    if (!r || e.target.closest('.tm')) return;
    const key = r.dataset.key;
    const toggles = r.hasAttribute('aria-expanded');
    // A folder of forums only folds.
    if (key.startsWith('fg:')) { if (open.has(key)) open.delete(key); else open.add(key); keep('oxc.view.open', JSON.stringify([...open])); return paintTree(); }
    if (toggles && (e.target.closest('.tw') || shown?.key === key && (!shown.thread))) {
      if (open.has(key)) open.delete(key); else open.add(key);
      keep('oxc.view.open', JSON.stringify([...open]));
      if (e.target.closest('.tw')) return paintTree();
    } else if (toggles) { open.add(key); keep('oxc.view.open', JSON.stringify([...open])); }
    if (!(key.startsWith('c:') && (e.ctrlKey || e.metaKey || e.shiftKey))) endSearch(r); // rows taken with Ctrl or Shift are chosen out of what the search found
    if (key.startsWith('c:')) {
      const id = key.slice(2).split('@')[0];
      if (e.ctrlKey || e.metaKey) picked = picked.includes(id) ? picked.filter((p) => p !== id) : [...picked, id];
      else if (e.shiftKey && anchor) {
        const order = [...treeBox.querySelectorAll('.tn[data-key^="c:"]:not([hidden])')].map((n) => n.dataset.key);
        const [a, b] = [order.indexOf(anchor), order.indexOf(key)].sort((x, y) => x - y);
        picked = a < 0 ? [id] : order.slice(a, b + 1).map((k) => k.slice(2).split('@')[0]).filter((x, i, list) => list.indexOf(x) === i);
      } else picked = [id];
      if (!e.shiftKey) anchor = key;
      if (picked.length > MOST) { picked = picked.slice(0, MOST); toast(`A grid shows at most ${MOST} cameras.`, { kind: 'bad' }); }
      // Ctrl and Shift grow the selection in its own tab; a plain press opens the camera in a tab of its own.
      return picked.length ? show(camsShown(picked, picked.length === 1 ? key : 'picked'), false, e.ctrlKey || e.metaKey || e.shiftKey) : paintTree();
    }
    picked = [];
    return openKey(key);
  });
  /** F2 renames and Delete deletes a folder or view the user may change, as their menus say; false where the key does nothing. */
  function keyed(key, which) {
    const f = key.startsWith('xg:') ? xfolder(key.slice(3)) : null;
    if (f && (f.mine || S.admin) && !f.g.top) { if (which === 'F2') renameFolder(f.g); else deleteFolder(f.g); return true; }
    const v = key.startsWith('xv:') ? xfind(key.slice(3)) : null;
    if (v && (v.mine || S.admin)) { if (which === 'F2') renameXView(v.v); else deleteXView(v.v, v.g); return true; }
    return false;
  }
  /** Who opened something is done searching: the whole tree is there again, with the way to the row that was pressed. */
  function endSearch(r = null) {
    if (!term) return;
    const rows = r ? [...treeBox.querySelectorAll('.tn')] : [];
    let depth = r ? Number(r.style.getPropertyValue('--d')) : 0;
    for (let i = rows.indexOf(r) - 1; i >= 0 && depth > 0; i -= 1) {
      const d = Number(rows[i].style.getPropertyValue('--d'));
      if (d < depth) { depth = d; open.add(rows[i].dataset.key); }
    }
    if (r) keep('oxc.view.open', JSON.stringify([...open]));
    term = '';
    search.value = '';
    paintTree();
    if (r) treeBox.querySelector(`.tn[data-key="${CSS.escape(r.dataset.key)}"]`)?.scrollIntoView({ block: 'nearest' });
  }
  // The middle button opens a row in a tab of its own.
  treeBox.addEventListener('mousedown', (e) => { if (e.button === 1 && e.target.closest('.tn')) e.preventDefault(); });
  treeBox.addEventListener('auxclick', (e) => {
    const r = e.target.closest('.tn');
    if (e.button !== 1 || !r) return;
    e.preventDefault();
    const key = r.dataset.key;
    if (key === 'all' || /^(c|g|xv|d|fm):/.test(key)) endSearch(r);
    if (key.startsWith('c:')) show(camsShown([key.slice(2).split('@')[0]], key), true);
    else if (key === 'all' || /^(g|xv|d|fm):/.test(key)) openKey(key, true);
  });

  /** One camera or several picked ones; a selection is called so in its tab. */
  function camsShown(ids, key, more = 0) {
    const list = [...ids];
    return { key: list.length === 1 ? key : 'picked', kind: 'cams', title: list.length === 1 ? cams.get(list[0])?.name || 'Camera' : 'Selection', layout: 'auto', cells: list, more };
  }

  const statsShown = () => ({ key: 'alarmstats', kind: 'alarmstats', title: 'Alarm statistics', layout: '1', cells: [], more: 0, unseen: null, view: null });
  /** A dashboard in a tab of its own. Its cell reads it, and says when it is gone or not shared: no list needs to be read first. */
  const dashShown = (id) => ({ key: `d:${id}`, kind: 'dashboard', title: dashes?.find((d) => d.id === id)?.name || 'Dashboard', dash: id, layout: '1', cells: [], more: 0, unseen: null, view: null });

  /** An alarm view in a tab of its own. The wall reads the view itself, and says when it is gone or not shared. */
  const alarmViewShown = (id) => ({ key: `av:${id}`, kind: 'alarmview', title: walls?.find((v) => v.id === id)?.name || 'Alarm view', alarmview: id, layout: '1', cells: [], more: 0, unseen: null, view: null });
  /** The open alarm view is deleted, or no longer shared: said, and its tab is closed. */
  function alarmViewGone(id) {
    toast('This alarm view is gone, or no longer shared with you.', { kind: 'warn' });
    walls = walls?.filter((v) => v.id !== id) ?? null;
    tabs.drop((w) => w === `alarmview/${id}`);
    paintTree();
  }

  /** A map in a tab of its own, from a row of the tree or a link; `pos` is where a link begins it, `trail` the maps passed to reach it. */
  const mapTabShown = (id, pos = null, trail = []) => ({ key: `m:${id}`, kind: 'map', title: plans?.find((m) => m.id === id)?.name || 'Map', map: id, pos, trail, layout: '1', cells: [], more: 0, unseen: null, view: null });
  /** A link on a map: the target replaces the map in this tab, with the way back. */
  const openMap = (id, pos, trail) => { const next = mapTabShown(String(id).toLowerCase(), pos, trailOf(trail || [])); tabs.update(next); apply(next); };

  /** The threads of a forum or of all ('all'), or one thread, in a tab of its own. `post` is where a link begins it. */
  const forumShown = (forum, thread = null, post = null, title = '') => ({ key: `fm:${forum}`, kind: 'forum', forum, thread, post,
    title: title || (thread ? 'Thread' : forum === 'all' ? 'Forums' : forumList().find((f) => f.id === forum)?.name || 'Forum'), layout: '1', cells: [], more: 0, unseen: null, view: null });
  /** `forum/all`, `forum/<id>`, `forum/<id>/<thread>`, a link also `…/<post>`. */
  const forumOfLink = (id, thread, post) => (id === 'all' || /^[0-9a-f-]{36}$/i.test(id || '')
    ? forumShown(id.toLowerCase(), /^\d{1,15}$/.test(thread || '') ? Number(thread) : null, /^\d{1,15}$/.test(post || '') ? Number(post) : null) : null);

  /** What a row of the tree shows, or null when it is gone. */
  function shownOfKey(key) {
    if (key === 'all' || key.startsWith('g:')) {
      const g = key === 'all' ? null : findGroup(key.slice(2));
      if (key !== 'all' && !g) return null;
      const ids = g ? camsIn(g) : [...cams.keys()];
      return { key, kind: 'group', title: g ? g.name : 'All cameras', layout: 'auto', cells: ids.slice(0, MOST), more: Math.max(0, ids.length - MOST) };
    }
    if (key.startsWith('xv:')) {
      const found = xfind(key.slice(3));
      if (!found) return null;
      const { v, g, mine } = found;
      // `from`: which cell of the view as Milestone has it each cell shows (what is not changed is kept as it is there).
      return { key, kind: 'xview', title: v.name, layout: 'x', rects: v.cells.map((c) => ({ x: c.x / 1000, y: c.y / 1000, w: c.w / 1000, h: c.h / 1000 })), cells: v.cells.map((c) => (c.camera && cams.has(c.camera) ? c.camera : null)), unseen: v.cells.map((c) => (c.camera && !cams.has(c.camera) ? c.camera : null)),
        other: v.cells.map((c) => c.other || (c.dashboardGone ? 'This dashboard is gone.' : null)), gis: v.cells.map((c) => !!c.map), spot: v.cells.map((c) => !!c.hotspot), hot: hotOf.get(key) || {}, dash: v.cells.map((c) => c.dashboard || null), dashChanged: v.cells.map(() => false), plan: v.cells.map((c) => c.ownMap || null), planChanged: v.cells.map(() => false), from: v.cells.map((_, i) => i), view: v, group: g, canEdit: mine || !!S.admin };
    }
    if (key.startsWith('d:')) return dashShown(key.slice(2));
    if (key.startsWith('av:')) return alarmViewShown(key.slice(3));
    if (key.startsWith('m:')) return mapTabShown(key.slice(2));
    if (key.startsWith('fm:')) return forumShown(key.slice(3));
    return null;
  }
  /** Shows a row of the tree: in the open tab, or in a new one (`fresh`, or the open tab is pinned). */
  function openKey(key, fresh = false) {
    const next = shownOfKey(key);
    return next ? show(next, fresh) : paintTree();
  }

  // ---------- what a tab holds
  // A tab keeps what it shows as the link does ("cam/<ids>", "group/<id>", "xview/<id>"); cameras dropped into a
  // grid that is no view are kept as they are ({ temp }). A tab of an own view of an earlier version ("view/<id>") is gone.
  function whatOf(s) {
    if (!s) return null;
    if (s.kind === 'cams') return `cam/${s.cells.join(',')}`;
    if (s.kind === 'group') return `group/${s.key === 'all' ? 'all' : s.key.slice(2)}`;
    if (s.kind === 'xview') return `xview/${s.key.slice(3)}`;
    if (s.kind === 'alarmstats') return 'alarmstats';
    if (s.kind === 'dashboard') return `dashboard/${s.dash}`;
    if (s.kind === 'alarmview') return `alarmview/${s.alarmview}`;
    if (s.kind === 'forum') return s.thread ? `forum/${s.forum}/${s.thread}` : `forum/${s.forum}`;
    if (s.kind === 'map') return s.pos && mode !== 'archive' ? `map/${s.map}/${s.pos.x},${s.pos.y},${s.pos.zoom}` : `map/${s.map}`;
    if (s.kind === 'temp') return { temp: { title: s.title, layout: s.layout, grid: s.grid || null, rects: s.rects || null, cells: s.cells } };
    return null;
  }
  /** The place of `x,y,zoom` in a link, when they are numbers. */
  function startOf(text) {
    const [x, y, zoom] = String(text || '').split(',').map((v) => (v.trim() === '' ? NaN : Number(v)));
    return [x, y, zoom].every(Number.isFinite) ? { x, y, zoom } : null;
  }
  /** What a kept tab shows with what is known now: null when it is gone, undefined while the views are still read. */
  function resolve(what) {
    if (what && typeof what === 'object') {
      const t = what.temp;
      if (!t || !Array.isArray(t.cells)) return null;
      const cells = t.cells.slice(0, 64).map((id) => (typeof id === 'string' && cams.has(id) ? id : null));
      return cells.some(Boolean) ? { key: 'temp', kind: 'temp', title: String(t.title || 'Selection'), layout: t.layout || 'auto', grid: t.grid || null, rects: Array.isArray(t.rects) ? t.rects : null, cells, unseen: null, view: null, more: 0 } : null;
    }
    const [kind, id, wants] = String(what || '').split('/');
    if (kind === 'forum') return forumOfLink(id, wants);
    if (kind === 'alarmstats') return statsShown();
    if (kind === 'dashboard' && /^[0-9a-f-]{36}$/i.test(id || '')) return dashShown(id.toLowerCase());
    if (kind === 'alarmview' && /^[0-9a-f-]{36}$/i.test(id || '')) return alarmViewShown(id.toLowerCase());
    if (kind === 'map' && /^[0-9a-f-]{36}$/i.test(id || '')) return mapTabShown(id.toLowerCase(), startOf(wants));
    if (kind === 'cam') { const ids = (id || '').split(',').filter((x) => cams.has(x)).slice(0, MOST); return ids.length ? camsShown(ids, `c:${ids[0]}@all`) : null; }
    if (kind === 'group' && id) return shownOfKey(id === 'all' ? 'all' : `g:${id}`);
    if (kind === 'xview' && id) return xgroups === null ? undefined : shownOfKey(`xv:${id}`);
    return null;
  }
  const KIND_ICON = { group: I.folder, xview: I.grid, temp: I.grid, cams: I.grid, wall: I.wall, alarmstats: ic('chart'), dashboard: I.dash, alarmview: ic('siren'), map: I.map, forum: ic('forum') };
  function lookOf(t) {
    const s = t.shown;
    if (!s) return { title: t.title || 'Camera', icon: typeof t.what === 'string' && /^cam\/[^,]+$/.test(t.what) ? I.camera : KIND_ICON[t.kind] || I.grid };
    if (s.kind === 'forum') return { title: s.title, icon: ic(s.thread ? 'comment' : s.forum === 'all' ? 'forums' : 'forum') };
    const one = s.kind === 'cams' && s.cells.length === 1 ? cams.get(s.cells[0]) : null;
    return { title: s.title, icon: one ? (one.ptz ? I.ptz : I.camera) : KIND_ICON[s.kind] || I.grid };
  }

  search.addEventListener('input', () => { term = search.value.trim(); paintTree(); });

  // ---------- the dialog of a view

  /** The dialog of a view: its name (unless `onlyLayout`), its layout, and what `before` adds (the folder of a new one).
   *  `send(data)` saves it at Milestone and answers the saved view; the cells are whatever stands for their contents. */
  async function viewDialog({ title, label, name = '', grid: from = gridOf('2x2'), cells = null, onlyLayout = false, before = null, hotspot = false, send }) {
    const field = h('ak-field', { label: 'Name', value: name, maxlength: '80' });
    const had = cells || [];
    const cameras = had.filter(Boolean).length;
    // Cameras keep their place by the order of the cells; those behind the last cell move up while there is room.
    const fitted = (count) => {
      const out = had.slice(0, count);
      while (out.length < count) out.push(null);
      for (const id of had.slice(count)) { const free = id ? out.indexOf(null) : -1; if (free >= 0) out[free] = id; }
      return out;
    };
    const lost = (count) => cameras - fitted(count).filter(Boolean).length;
    const fits = h('p', { class: 'hint vw-fits', role: 'status' });
    const tell = (g) => { const n = lost(g.cells.length); fits.textContent = n > 0 ? `${plural(n, 'camera')} of this view ${n === 1 ? 'does' : 'do'} not fit into this layout and ${n === 1 ? 'is' : 'are'} taken out of it.` : ''; fits.hidden = n <= 0; };
    const pick = layoutEditor(from, { aspect: stage.clientHeight > 50 ? stage.clientWidth / stage.clientHeight : 16 / 9, onChange: tell, hotspot });
    tell(from);
    let saved = null;
    const body = onlyLayout ? [pick.el, fits] : [field, before, pick.el, fits].filter(Boolean);
    await formDialog({ title, body, primary: { label, run: async () => {
      const grid = pick.value;
      const gone = lost(grid.cells.length);
      saved = await send({ grid, cells: fitted(grid.cells.length), ...(onlyLayout ? {} : { name: field.value.trim() }) });
      if (gone > 0) toast(`${plural(gone, 'camera')} did not fit into the layout and ${gone === 1 ? 'was' : 'were'} taken out of the view.`);
    } } });
    return saved;
  }

  /** Keeps some cameras (what is shown, a selection, a group) as a view at Milestone, in a folder the user chooses (their private group first). */
  async function saveAs(ids, name = '') {
    if (xgroups === null) { try { await loadX(); } catch { /* said below */ } }
    const targets = xtargets().sort((a, b) => Number(!!b.g.private) - Number(!!a.g.private));
    if (!targets.length) { toast('There is no folder you may save a view in.', { kind: 'bad' }); return; }
    const folder = h('ak-select', { label: 'Folder', value: targets[0].g.id }, targets.map((t) => h('option', { value: t.g.id }, t.way)));
    const list = ids.filter(Boolean);
    const asShown = shown?.cells === ids && !shown.rects;
    const v = await viewDialog({ title: 'Save as view', label: 'Save', name, grid: asShown ? shown.grid || gridOf(shown.layout, ids.length) : gridOf('auto', list.length), cells: asShown ? ids : list, before: folder, send: async (data) => {
      const g = folder.value;
      const r = await post(`viewing/xprotect/groups/${g}/views`, { name: data.name, grid: data.grid, cells: data.cells.map((id) => id || null) });
      await loadX();
      open.add(`xg:${g}`);
      keep('oxc.view.open', JSON.stringify([...open]));
      return r.view;
    } });
    if (v) { picked = []; toast(`Saved view “${v.name}”`, { kind: 'ok' }); openKey(`xv:${v.id}`); }
  }

  let hintTimer = null;
  let saveSaid = { key: '', text: '' }; // said on the row of the view (`xv:<id>`)
  const hint = (key, text) => {
    clearTimeout(hintTimer);
    saveSaid = { key, text };
    const r = treeBox.querySelector(`.tn[data-key="${CSS.escape(key)}"]`);
    if (r) beside(r, text);
    if (text === 'Saved') hintTimer = setTimeout(() => hint(key, ''), 2500);
  };

  // ---------- views and their folders: new, save, rename, move, delete
  // Saved to Milestone with the user's own login, which decides. Another layout, other cells or another folder make
  // the view anew under a new id (the service deletes the old one after): the tree and the tabs follow the new id.

  /** Reads the views again after a change made here. */
  async function loadX() {
    xreads++;
    const x = await get('viewing/xprotect');
    if (!dead) takeX(x);
  }
  /** The views as they were read; tabs in the back say the names as they are now. */
  function takeX(x) {
    xerror = '';
    xgroups = x.groups;
    let renamed = false;
    for (const t of tabs.all()) if (t !== tabs.active && t.shown?.kind === 'xview') { const r = shownOfKey(t.shown.key); if (r) { renamed ||= r.title !== t.shown.title; t.shown = r; } }
    if (renamed) { tabs.paint(); tabs.save(); }
  }
  /** What a cell of a view is to show, as the service takes it: a camera put in, nothing, or what cell n showed before. */
  const xcellsOf = (s) => s.cells.map((id, i) => {
    if (s.dash?.[i] && s.dashChanged?.[i]) return { dashboard: s.dash[i] };
    if (s.plan?.[i] && s.planChanged?.[i]) return { map: s.plan[i] };
    if (s.spotNew?.[i]) return { hotspot: true };
    const was = s.from[i];
    if (id) return was !== null && s.view.cells[was]?.camera === id ? { keep: was } : id;
    return was !== null ? { keep: was } : null;
  });
  const xmoved = new Map(); // id of a view → the id it was made anew under
  const xnow = (id) => { for (let n = 0; xmoved.has(id) && n < 50; n++) id = xmoved.get(id); return id; };
  /** After a save: the view under its id now, in every tab that showed it. */
  async function afterX(r, oldId) {
    const id = r.view?.id || oldId;
    if (id !== oldId) xmoved.set(oldId, id);
    if (id !== oldId && hotOf.has(`xv:${oldId}`)) { hotOf.set(`xv:${id}`, hotOf.get(`xv:${oldId}`)); hotOf.delete(`xv:${oldId}`); }
    await loadX();
    if (dead) return id; // the mode went meanwhile: nothing is drawn or connected any more
    if (r.replaced || id !== oldId) for (const t of tabs.all()) if (t.shown?.kind === 'xview' && t.shown.key === `xv:${oldId}`) t.shown = shownOfKey(`xv:${id}`) || t.shown;
    if (shown?.kind === 'xview' && (shown.key === `xv:${oldId}` || shown.key === `xv:${id}`)) { shown = shownOfKey(`xv:${id}`) || shown; tabs.update(shown); render(); writeHash(); }
    tabs.paint();
    tabs.save();
    paintTree();
    return id;
  }
  /** A failed save that left both views says so, and shows the one that was made. */
  async function failedX(e, oldId) {
    if (e.body?.made?.id) { try { await afterX({ view: { id: e.body.made.id }, replaced: oldId }, oldId); } catch { /* shown as it is */ } }
  }
  /** The entries of the menu of a cell of a view that shows a dashboard: its page for an administrator, and taking it out for who may change the view. */
  function dashEntries(i) {
    const s = shown;
    const id = s.dash[i];
    return [S.admin && { label: 'Change the dashboard…', icon: 'edit', run: () => goConfig(`dash:${id}`) },
      s.canEdit && { label: 'Take the dashboard out', icon: 'minus', danger: true, run: async () => {
        if (!(await confirmDialog('The cell is empty then; the dashboard itself stays. The view is saved at once.', { title: 'Take the dashboard out?', ok: 'Take it out', danger: true }))) return;
        if (shown !== s) return;
        s.dash[i] = null; s.dashChanged[i] = false; s.from[i] = null;
        xautosave();
        render();
      } }].filter(Boolean);
  }
  /** The same for a cell that shows what the view has of the Smart Client (a hotspot, a Smart Map, a page of a plug-in): taken out by who may change the view. */
  function otherEntries(i) {
    const s = shown;
    const what = spotAt(i) ? 'hotspot' : gisAt(i) ? 'Smart Map' : 'content';
    return [s.canEdit && { label: `Take the ${what} out`, icon: 'minus', danger: true, run: async () => {
      if (!(await confirmDialog(`The cell is empty then. The view is saved at once${what === 'hotspot' ? '' : ', and only Smart Client can put this back'}.`, { title: `Take the ${what} out?`, ok: 'Take it out', danger: true }))) return;
      if (shown !== s) return;
      s.other[i] = null; s.from[i] = null; if (s.spotNew) s.spotNew[i] = false;
      xautosave();
      render();
    } }].filter(Boolean);
  }
  /** An empty cell of a view the user may change becomes a hotspot. */
  function emptyEntries(i) {
    const s = shown;
    return [s.canEdit && { label: 'Hotspot', run: () => {
      if (shown !== s) return;
      s.other[i] = 'Hotspot'; s.spot[i] = true; s.from[i] = null; s.spotNew = s.spotNew || []; s.spotNew[i] = true;
      xautosave();
      render();
    } }].filter(Boolean);
  }
  /** The same for a cell that shows a map of ours. */
  function planEntries(i) {
    const s = shown;
    const id = s.plan[i];
    return [{ label: 'Open in new tab', run: () => openKey(`m:${id}`, true) }, S.admin && { label: 'Change the map…', icon: 'edit', run: () => goConfig(`map:${id}`) },
      s.canEdit && { label: 'Take the map out', icon: 'minus', danger: true, run: async () => {
        if (!(await confirmDialog('The cell is empty then; the map itself stays. The view is saved at once.', { title: 'Take the map out?', ok: 'Take it out', danger: true }))) return;
        if (shown !== s) return;
        s.plan[i] = null; s.planChanged[i] = false; s.from[i] = null;
        xautosave();
        render();
      } }].filter(Boolean);
  }
  /** A dashboard (or with `map` a map of ours) dragged from the tree into a cell of a view: the cell names it, and the view is saved at once. */
  function dropDash(i, id, map = false) {
    if (shown?.kind !== 'xview' || !shown.canEdit || !cells[i]) return;
    const at = (list, v) => list?.map((x, n) => (n === i ? v : x));
    shown = { ...shown, cells: at(shown.cells, null), unseen: at(shown.unseen, null), other: at(shown.other, null), dash: at(shown.dash, map ? null : id), dashChanged: at(shown.dashChanged, !map), plan: at(shown.plan, map ? id : null), planChanged: at(shown.planChanged, map), spotNew: at(shown.spotNew, false), from: at(shown.from, null) };
    tabs.update(shown);
    sel = i;
    xautosave();
    render();
    paintTree();
  }
  // Cameras dropped into a view, or taken out of it, are saved at once, one save after the other.
  let xsaving = Promise.resolve();
  function xautosave() {
    const s = shown;
    const cellsNow = xcellsOf(s);
    const first = s.key.slice(3);
    hint(s.key, 'Saving…');
    xsaving = xsaving.then(async () => {
      // An earlier save made the view anew meanwhile: this one goes to the view as it is now, whose cells are where they were.
      const id = xnow(first);
      const seen = id === first ? s.view.modified : shownOfKey(`xv:${id}`)?.view.modified;
      const r = await put(`viewing/xprotect/views/${id}`, { cells: cellsNow, seen });
      const at = await afterX(r, id);
      hint(`xv:${at}`, 'Saved');
    }).catch(async (e) => {
      hint(`xv:${xnow(first)}`, '');
      toast(`“${s.view.name}” could not be saved: ${e.message}`, { kind: 'bad' });
      await failedX(e, xnow(first));
      try { await loadX(); } catch { /* shown as it is */ }
      const back = shown?.kind === 'xview' ? shownOfKey(shown.key) : null;
      if (!dead && back) { shown = back; tabs.update(shown); render(); paintTree(); }
    });
  }
  /** A layout of Milestone (places in thousandths) as squares of the editor, when it is one: else as many equal cells. */
  function gridOfRects(rects) {
    let best = null;
    for (let rows = 1; rows <= SIDE; rows++) {
      for (let cols = 1; cols <= SIDE; cols++) {
        if (best && cols * rows >= best.cols * best.rows) continue;
        const near = (v, n) => Math.abs(v * n - Math.round(v * n)) < 0.03;
        if (!rects.every((r) => near(r.x, cols) && near(r.x + r.w, cols) && near(r.y, rows) && near(r.y + r.h, rows))) continue;
        const cells = rects.map((r) => { const x = Math.round(r.x * cols); const y = Math.round(r.y * rows); return { x, y, w: Math.round((r.x + r.w) * cols) - x, h: Math.round((r.y + r.h) * rows) - y }; });
        const taken = new Set();
        let whole = cells.every((c) => c.w > 0 && c.h > 0 && c.x + c.w <= cols && c.y + c.h <= rows);
        for (const c of cells) for (let y = c.y; whole && y < c.y + c.h; y++) for (let x = c.x; x < c.x + c.w; x++) { if (taken.has(`${x},${y}`)) whole = false; taken.add(`${x},${y}`); }
        if (whole && taken.size === cols * rows) best = { cols, rows, cells };
      }
    }
    return best || gridOf('auto', rects.length);
  }
  async function newXView(g) {
    const v = await viewDialog({ title: `New view in ${g.name}`, label: 'Create', hotspot: true, send: async (data) => {
      const r = await post(`viewing/xprotect/groups/${g.id}/views`, { name: data.name, grid: { ...data.grid, cells: data.grid.cells.map(({ x, y, w, h: tall }) => ({ x, y, w, h: tall })) }, cells: data.grid.cells.map((c) => (c.hot ? { hotspot: true } : null)) });
      await loadX();
      return r.view;
    } });
    if (v) { open.add(`xg:${g.id}`); keep('oxc.view.open', JSON.stringify([...open])); picked = []; openKey(`xv:${v.id}`); }
  }
  // A save may make the view anew under another id meanwhile: the actions work on the id it has once that save is done.
  const xnowShown = (v) => shownOfKey(`xv:${xnow(v.id)}`);
  async function renameXView(v) {
    const name = h('ak-field', { label: 'Name', value: v.name, maxlength: '80' });
    await formDialog({ title: 'Rename view', body: [name], primary: { label: 'Rename', run: async () => { await xsaving; const s = xnowShown(v); if (!s) throw new Error('This view is gone.'); const id = xnow(v.id); await afterX(await put(`viewing/xprotect/views/${id}`, { name: name.value.trim(), seen: s.view.modified }), id); } } });
  }
  async function deleteXView(v, g) {
    if (await confirmDialog(`The view is deleted at Milestone, for everyone who sees ${g.private ? 'it' : `the folder ${g.name}`}. The cameras stay as they are.`, { title: `Delete view “${v.name}”?`, ok: 'Delete view', danger: true, run: async () => {
      await xsaving;
      const id = xnow(v.id);
      await del(`viewing/xprotect/views/${id}`);
      await loadX();
      tabs.drop((w) => w === `xview/${id}` || w === `xview/${v.id}`);
      paintTree();
    } })) toast(`Deleted view “${v.name}”`, { kind: 'ok' });
  }
  /** Moves a view into another folder: Milestone makes it anew there and the old one is deleted (the service does both). */
  async function moveView(viewId, g) {
    await xsaving;
    const id = xnow(viewId);
    const found = xfind(id);
    if (!found || found.g.id === g.id) return;
    const { v } = found;
    const ok = await working(`Moving “${v.name}” to “${g.name}”…`, async () => {
      let r;
      try { r = await post(`viewing/xprotect/views/${id}/move`, { group: g.id, seen: v.modified }); } catch (e) { await failedX(e, id); throw e; }
      open.add(`xg:${g.id}`);
      keep('oxc.view.open', JSON.stringify([...open]));
      await afterX(r, id);
    });
    if (ok) toast(`Moved view “${v.name}” to “${g.name}”`, { kind: 'ok' });
  }
  async function moveTo(v, g) {
    const items = xtargets().filter((t) => t.g.id !== g.id).map((t) => ({ id: t.g.id, name: t.g.name, sub: t.way, icon: 'folder' }));
    if (!items.length) { toast('There is no other folder you may move this view to.', { kind: 'bad' }); return; }
    const p = await pickDialog({ title: `Move “${v.name}” to`, primary: 'Move', many: false, items, placeholder: 'Search folders…', label: 'Folders', need: 'Choose a folder.' });
    const to = p?.[0] && xfolder(p[0].id);
    if (to) await moveView(v.id, to.g);
  }
  function xviewMenu(v, g, x, y) {
    const key = `xv:${v.id}`;
    menuAt(x, y, [
      { label: 'Open in new tab', run: () => openKey(key, true) },
      { label: 'Rename…', key: 'F2', run: () => renameXView(v) },
      { label: 'Change layout…', run: async () => {
        await xsaving;
        const s = xnowShown(v);
        if (!s) return;
        // What each cell shows goes along with it, by the order of the cells.
        const tokens = s.view.cells.map((c, i) => (c.camera || c.other || c.dashboard || c.dashboardGone || c.ownMap || s.cells[i] ? { from: i } : null));
        await viewDialog({ title: `Layout of ${s.title}`, label: 'Change', grid: gridOfRects(s.rects), cells: tokens, onlyLayout: true, send: async (data) => {
          const cells = data.cells.map((t) => (t ? { keep: t.from } : null));
          const id = xnow(v.id); try { const r = await put(`viewing/xprotect/views/${id}`, { grid: data.grid, cells, seen: s.view.modified }); await afterX(r, id); return r.view; } catch (e) { await failedX(e, id); throw e; }
        } });
      } },
      { label: 'Move to…', run: () => moveTo(v, g) },
      { label: 'Delete…', danger: true, key: 'Del', run: () => deleteXView(v, g) },
    ], v.name);
  }

  // A folder: views and folders are made in it; one inside another is renamed, and deleted while it is empty.
  async function newFolder(g) {
    const name = h('ak-field', { label: 'Name', maxlength: '80' });
    await formDialog({ title: `New folder in ${g.name}`, body: [name], primary: { label: 'Create', run: async () => {
      await post(`viewing/xprotect/groups/${g.id}/groups`, { name: name.value.trim() });
      await loadX();
      open.add(`xg:${g.id}`);
      keep('oxc.view.open', JSON.stringify([...open]));
      paintTree();
    } } });
  }
  async function renameFolder(g) {
    const name = h('ak-field', { label: 'Name', value: g.name, maxlength: '80' });
    await formDialog({ title: 'Rename folder', body: [name], primary: { label: 'Rename', run: async () => { await put(`viewing/xprotect/groups/${g.id}`, { name: name.value.trim() }); await loadX(); paintTree(); } } });
  }
  async function deleteFolder(g) {
    if (await confirmDialog('The folder is deleted at Milestone. Only an empty folder is deleted.', { title: `Delete folder “${g.name}”?`, ok: 'Delete folder', danger: true, run: async () => {
      await del(`viewing/xprotect/groups/${g.id}`);
      await loadX();
      paintTree();
    } })) toast(`Deleted folder “${g.name}”`, { kind: 'ok' });
  }
  const folderEntries = (g) => [
    takesViews(g) ? { label: 'New view…', run: () => newXView(g) } : null,
    { label: 'New folder…', run: () => newFolder(g) },
    g.top ? null : { label: 'Rename…', key: 'F2', run: () => renameFolder(g) },
    g.top ? null : { label: 'Delete…', danger: true, key: 'Del', run: () => deleteFolder(g) },
  ];

  // ---------- the grid

  const selected = () => cells[sel] || null;

  const overlays = liveOverlays(el); // the values of data points over the pictures
  const speedOf = (s) => (s?.clock.playing ? s.clock.speed : 0);
  function endCells() {
    overlays.of([]);
    cancelAnimationFrame(frame);
    clearInterval(figuresTimer);
    resized.disconnect();
    board?.destroy();
    board = null;
    wallBoard?.destroy();
    wallBoard = null;
    mapHost?.destroy();
    mapHost = null;
    forumHost?.destroy();
    forumHost = null;
    for (const c of cells) { clearTimeout(c.resize); c.dash?.destroy(); c.map?.destroy(); c.own?.destroy(); c.zoom?.destroy(); c.watch?.destroy(); c.ptz?.destroy(); c.live?.destroy(); c.mirror?.destroy(); }
    session?.close();
    shutPick?.();
    meta.of(null);
    objects.of(null);
    boxes.reset();
    line?.destroy();
    session = line = null;
    cells = [];
    queueMicrotask(settleSound); // once the new cells are there, when some come
  }

  // ---------- sound: one camera is heard at a time
  const mics = new Map(); // camera → { name (null: none to hear), speaker (null: none to talk through), at }
  let hear = null; // { camera, index, source, player }: what is heard, `source` null is live
  const soundOf = (c) => (mode === 'archive' ? (c.player ? session : undefined) : c.own ? c.own.session : c.cam.live ? null : undefined);
  function hearNo() { hear?.player.stop(); hear = null; }
  function hearCell(c) {
    hearNo();
    const source = soundOf(c);
    if (source === undefined) return;
    const mine = { camera: c.cam.id, index: c.index, source };
    mine.player = listen({ camera: c.cam.id, source, reason: c.own ? c.own.why : heldReason(), onEnd: (text) => {
      if (hear !== mine) return;
      hear = null;
      paintSound();
      if (text) toast(`${c.cam.name}: ${text}`, { kind: 'warn' });
    } });
    hear = mine;
  }
  /** After the cells changed: what is heard goes on with its camera, live or recorded as its cell is, and ends with it. */
  function settleSound() {
    if (hear) {
      const of = dead ? [] : cells.filter((c) => c.cam?.id === hear.camera);
      const c = of.find((x) => x.index === hear.index) || of[0];
      if (!c || soundOf(c) === undefined) hearNo();
      else if (soundOf(c) !== hear.source) {
        const { auto } = hear;
        if (auto && !soundOf(c)) hearNo(); // nobody asked for it live
        else { hearCell(c); hear.auto = auto; }
      }
      else hear.index = c.index;
    }
    if (talking && (dead || !cells.some((c) => c.cam?.id === talking.camera && soundOf(c) === null))) talkNo();
    if (!dead) paintSound();
  }
  // ---------- talking: through one speaker at a time, and only beside a live picture
  let talking = null; // { camera, ready, player }
  function talkNo() { const t = talking; talking = null; t?.player.stop(); }
  function talkCell(c) {
    talkNo();
    const mine = { camera: c.cam.id, ready: false };
    talking = mine; // before it begins: it may end at once
    mine.player = talk({ camera: c.cam.id, onState: (state, text) => {
      if (talking !== mine) return;
      if (state === 'ready') mine.ready = true;
      else if (state === 'ended') { talking = null; if (text) toast(`${c.cam.name}: ${text}`, { kind: 'warn' }); }
      paintSound();
    } });
  }
  let offered = null; // the camera whose recorded sound was switched on by itself: once, so that switching it off lasts
  /** The recordings of the only camera shown are heard without a press (owner's wish); with more cameras, and live, the button decides. */
  function offerSound() {
    const shown = cells.filter((c) => c.cam);
    if (!shown.length || soundOf(shown[0]) === undefined) return; // the cells are being built
    const [{ cam }] = shown;
    if (shown.length > 1 || !soundOf(shown[0])) { offered = null; return; }
    if (offered === cam.id || !mics.get(cam.id)?.name) return;
    offered = cam.id;
    if (!hear) { hearCell(shown[0]); hear.auto = true; }
  }
  function paintSound() {
    offerSound();
    for (const c of cells) {
      const b = c.box.querySelector('.vw-tool.sound');
      if (!b) continue;
      b.hidden = !mics.get(c.cam.id)?.name || soundOf(c) === undefined;
      const on = hear?.camera === c.cam.id;
      const tip = on ? 'Switch the sound off' : 'Switch the sound on';
      if (b.dataset.tip !== tip) { b.innerHTML = on ? I.heard : I.mute; b.dataset.tip = tip; b.setAttribute('aria-label', tip); }
      b.classList.toggle('on', on);
      b.setAttribute('aria-pressed', String(on));
      const t = c.box.querySelector('.vw-tool.talk');
      const mine = talking?.camera === c.cam.id;
      const lit = mine && talking.ready;
      const says = lit ? 'Stop talking' : mine ? 'Opening the microphone…' : 'Talk through the speaker';
      // Stays while talking even when the speaker is no longer known: it is the way to stop.
      t.hidden = soundOf(c) !== null || !(mine || mics.get(c.cam.id)?.speaker);
      if (t.dataset.tip !== says) { t.dataset.tip = says; t.setAttribute('aria-label', says); }
      t.classList.toggle('on', lit);
      t.setAttribute('aria-pressed', String(lit));
    }
    paintRecording();
  }
  // ---------- recording by hand: Milestone's manual recording of a live camera
  const RECORDING_EVERY = 15000; // the camera ends one by its own setting, and others start and stop them too
  const recording = new Set(); // cameras recorded by hand, as last said
  const pressed = new Set(); // cameras with a press on its way
  let recordTimer = null;
  let recordNo = 0; // of the readings and presses: an answer that was overtaken writes nothing
  function paintRecording() {
    for (const c of cells) {
      const b = c.box.querySelector('.vw-tool.record');
      if (!b) continue;
      b.hidden = soundOf(c) !== null; // only beside a live picture
      const on = recording.has(c.cam.id);
      const says = on ? 'Stop recording' : 'Start recording';
      if (b.dataset.tip !== says) { b.dataset.tip = says; b.setAttribute('aria-label', says); }
      b.classList.toggle('on', on);
      b.setAttribute('aria-pressed', String(on));
    }
  }
  /** Asks which of the live cameras shown are recorded by hand, and again in a while as long as there are some. */
  async function readRecording() {
    clearTimeout(recordTimer);
    const ids = [...new Set(cells.filter((c) => c.cam?.live && c.cam.record).map((c) => c.cam.id))];
    if (dead || mode !== 'live' || !ids.length) return;
    if (!document.hidden) {
      const mine = ++recordNo;
      try {
        const got = await get(`viewing/recording?cameras=${ids.join(',')}`);
        if (dead || mine !== recordNo) return;
        for (const id of ids) if (got.recording[id]) recording.add(id); else recording.delete(id);
        paintRecording();
      } catch { if (dead || mine !== recordNo) return; } // what was known stays; asked again in a while
    }
    recordTimer = setTimeout(readRecording, RECORDING_EVERY);
  }
  async function pressRecord({ cam }) {
    if (pressed.has(cam.id)) return;
    pressed.add(cam.id);
    const on = !recording.has(cam.id);
    recordNo++;
    try {
      await post(`cameras/${cam.id}/recording`, { on });
      if (on) recording.add(cam.id); else recording.delete(cam.id);
    } catch (e) { if (!dead) toast(`${cam.name}: ${e.message}`, { kind: 'bad' }); }
    pressed.delete(cam.id);
    if (dead) return;
    paintRecording();
    readRecording();
  }
  /** Asks which of the cameras shown have a microphone or a speaker to talk through (Milestone's related devices); what is known counts for five minutes. */
  function readMics() {
    const ids = [...new Set(cells.filter((c) => c.cam).map((c) => c.cam.id))].filter((id) => !(performance.now() - mics.get(id)?.at < 300000));
    if (!ids.length) return;
    const at = performance.now();
    for (const id of ids) mics.set(id, { name: mics.get(id)?.name || null, speaker: mics.get(id)?.speaker || null, at });
    get(`viewing/sound?cameras=${ids.join(',')}`).then((got) => {
      if (dead) return;
      for (const id of ids) mics.set(id, { name: got.microphones[id] || null, speaker: got.speakers?.[id] || null, at });
      paintSound();
    }, () => { for (const id of ids) mics.delete(id); }); // asked again with the next change of the grid
  }

  /** One camera of the Live grid plays its recordings in its own cell, on its own clock, with a short timeline at its foot. The live
   *  picture goes on behind it (further cells of the camera show it, and it is there at once when the recordings are left). */
  function playerOf(cam, why) {
    const from = Date.now() - 30000;
    const own = { cell: null, time: from, why };
    const s = archiveSession({ cameras: [{ id: cam.id, name: cam.name }], time: from, play: 1, reason: why, onClock: (c) => { if (!c.playing) paintFigures(); },
      onEnd: (text, state) => { if (state === 'reason') setTimeout(() => { const c = own.cell; if (dead || c?.own !== own) return; endPlay(c); replay(c, text); }); } });
    own.session = s;
    own.player = s.cells[0];
    const line = momentTimeline({ moment: from, before: 8 * 60000, after: 2 * 60000, mark: false, cameras: [cam], now: () => s.now(), seek: (to, exact) => s.seek(to, exact) });
    const button = h('button', { class: 'vw-tool', type: 'button', onclick: () => (s.playing ? s.pause() : s.play(1)) });
    const clock = h('span', { class: 'vw-own-time' });
    own.el = h('div', { class: 'vw-own' }, button, clock, line.el);
    // Wheel and pointer are the timeline's here, not the zoom's of the cell; the arrows and Space not the page's.
    for (const kind of ['wheel', 'pointerdown', 'dblclick']) own.el.addEventListener(kind, (e) => { e.stopPropagation(); if (kind === 'pointerdown' && own.cell) select(own.cell.index); });
    own.el.addEventListener('keydown', (e) => { if (e.key === 'Enter') e.stopPropagation(); });
    let on = null;
    const paint = () => {
      if (on !== !!s.playing) { on = !!s.playing; button.innerHTML = on ? I.pause : I.play; button.dataset.tip = on ? 'Pause' : 'Play'; button.setAttribute('aria-label', button.dataset.tip); }
      const t = s.now();
      const text = dayText(t) === dayText(Date.now()) ? clockText(t) : `${dayText(t)} ${clockText(t)}`;
      if (clock.textContent !== text) clock.textContent = text;
    };
    paint();
    const timer = setInterval(paint, 250);
    own.destroy = () => { clearInterval(timer); line.destroy(); s.close(); own.player.el.remove(); own.el.remove(); };
    return own;
  }
  function putPlay(c, own) {
    c.own = own;
    own.cell = c;
    if (c.ptz) { c.ptz.destroy(); c.ptz = null; const b = c.box.querySelector('.vw-tool.steer'); b?.classList.remove('on'); b?.setAttribute('aria-pressed', 'false'); }
    c.box.prepend(own.player.el);
    c.box.append(own.el);
    playLooks(c);
  }
  function endPlay(c) {
    c.own?.destroy();
    c.own = null;
    playLooks(c);
  }
  function playLooks(c) {
    c.box.classList.toggle('replays', !!c.own);
    const b = c.box.querySelector('.vw-tool.replay');
    if (b) { b.classList.toggle('on', !!c.own); b.setAttribute('aria-pressed', String(!!c.own)); b.dataset.tip = c.own ? 'Back to live' : 'Play the recordings of this camera'; b.setAttribute('aria-label', b.dataset.tip); }
    if (client.stats) c.read = meter(); // another player is counted from here on
    c.zoom?.again();
    settleSound();
    paintFigures();
  }
  /** `refused`: the service's sentence when it has just refused for want of a reason. */
  async function replay(c, refused = '') {
    if (c.own) { endPlay(c); return; }
    if (c.asking) return;
    c.asking = true;
    const why = await askReason({ refused: !!refused });
    c.asking = false;
    if (dead || !cells.includes(c) || mode !== 'live' || c.own || why === null) return;
    if (refused && !why) { toast(refused, { kind: 'bad' }); return; } // no question came: it would be refused again
    putPlay(c, playerOf(c.cam, why));
  }

  /** A further cell of a camera the view shows already: the same pictures, drawn again. */
  const mirrorOf = (c, first) => mirrorView(c.cam.name, () => (first.player ? first.player.el : first.live?.el));

  const approved = new Map(); // camera → until when another user's approval of a lift holds
  /** The button that lifts the liftable areas of a camera's privacy mask, there where it has some. Who may not lift them
   * has another user approve it first (`approveLift`). */
  function liftTool(c, tool) {
    const b = tool(I.unmask, 'Lift the privacy mask', async () => {
      const first = c.same || c;
      const v = mode === 'live' ? first.live : first.player;
      if (!v) return;
      // An approval holds as long as a lift (the service keeps it as long): within it the user lifts again without asking.
      if (v.privacy.lifted || v.privacy.may || (approved.get(c.cam.id) || 0) > Date.now()) return v.lift(!v.privacy.lifted);
      if (await approveLift(c.cam)) { approved.set(c.cam.id, Date.now() + 30 * 60000); v.lift(true); }
    }, ' lift');
    b.hidden = true;
    const first = c.same || c;
    const v = mode === 'live' ? first.live : first.player;
    if (v) setTimeout(() => paintLift(c.cam.id, v.privacy));
    return b;
  }
  /** Every cell of a camera says whether its mask may be lifted and whether it is; a lift that ended or was refused says why. */
  function paintLift(id, p) {
    for (const c of cells) {
      if (c.cam?.id !== id) continue;
      const b = c.box.querySelector('.vw-tool.lift');
      if (!b) continue;
      b.hidden = !liftable(p.mask);
      const tip = p.lifted ? 'Put the privacy mask back' : 'Lift the privacy mask';
      if (b.dataset.tip !== tip) { b.innerHTML = p.lifted ? I.remask : I.unmask; b.dataset.tip = tip; b.setAttribute('aria-label', tip); }
      b.classList.toggle('on', !!p.lifted);
    }
    if (p.text) toast(p.text, { kind: 'warn' });
  }

  /** Asks for the login of another user who may lift privacy masks on this camera; true once the service took it. */
  function approveLift(cam) {
    const name = h('ak-field', { label: 'User name', placeholder: 'User name or DOMAIN\\name', autocomplete: 'off' });
    const pass = h('ak-field', { label: 'Password', type: 'password', autocomplete: 'off' });
    return formDialog({
      title: `Lift the privacy mask of ${cam.name}`,
      body: [h('p', { class: 'ak-ask' }, 'You may not lift privacy masks on this camera. Somebody who may can approve it with their user name and password. It then holds for 30 minutes.'), name, pass],
      primary: { label: 'Approve', run: async () => {
        if (!name.value.trim() || !pass.value) throw new Error('Type the user name and the password of the person who approves.');
        await post('privacy/approve', { camera: cam.id, username: name.value.trim(), password: pass.value });
      } },
    }).then((r) => r === 'saved');
  }

  function liveInto(c, size) {
    const before = c.live?.el.querySelector('canvas');
    const poster = before && before.width > 16 ? before : null;
    // The shape is learned once, of a sized stream: 'full' is the camera's default live stream, which may have another shape (6.12).
    const onSize = size === 'full' ? null : (w, ht) => {
      if (aspects.has(c.cam.id)) return;
      aspects.set(c.cam.id, w / ht);
      const now = cells.find((x) => x.live === next); // a connection kept for another tab or layout is in another cell by now
      if (now) sharpen(now);
    };
    // A lift goes along to the new connection of the camera, with its end.
    const lift = c.live?.privacy.lifted ? c.live.liftUntil : 0;
    const next = liveView({ cameraId: c.cam.id, name: c.cam.name, size, open: false, poster, onSize, large: cells.length === 1, lift, onPrivacy: (p) => paintLift(c.cam.id, p) });
    if (c.live) { c.live.el.replaceWith(next.el); c.live.destroy(); } else c.box.prepend(next.el);
    c.live = next;
    c.size = size;
    next.start();
    if (c.ptz) next.el.append(c.ptz.el);
    c.zoom?.again();
    sharpen(c);
  }
  /** A picture that is shown larger (in this cell, or in another one of the same camera) is drawn with as many more pixels,
   *  and once the zoom rests it is asked for as sharp as the camera has it: the small picture of a tile has nothing more to show. */
  function sharpen(c) {
    const first = c.same || c;
    if (!first.live) return;
    first.live.sharpen(Math.max(1, ...cells.filter((x) => (x.same || x) === first).map((x) => x.zoom?.z || 1)), client.fit === 'fill');
    clearTimeout(first.resize);
    if (!sameStep(sizeOf(first), first.size)) first.resize = setTimeout(() => { if (cells.includes(first) && !sameStep(sizeOf(first), first.size)) liveInto(first, sizeOf(first)); }, 700);
  }
  /** What the live connection of a camera asks for: the smallest stream that covers its picture as the cells of the camera show it, in the
   *  camera's own shape (16:9 until a picture said otherwise), on steps the viewers share; while zoomed the last step, which the largest
   *  stream covers (not 'full', the default live stream, which may be the smallest); 'full' beyond the last step and with the Client
   *  Setting "Adaptive streaming" off. */
  function sizeOf(first) {
    const all = cells.filter((x) => (x.same || x) === first);
    if (!client.adaptive) return 'full';
    if (all.some((x) => x.zoom?.z > 1)) return sharpest(aspects.get(first.cam.id));
    return streamFor(all.map((x) => [x.box.clientWidth, x.box.clientHeight]), aspects.get(first.cam.id), client.fit === 'fill');
  }
  // A cell that changes its size (the window, an enlarged cell, the side) may need another stream; sharpen() waits until it rests.
  const resized = new ResizeObserver(() => { for (const c of cells) if (c.live && !c.same) sharpen(c); });

  /** What the open tab keeps of looking back at its dashboard or map `id`. */
  function lookedOf(id) {
    const tab = tabs.active;
    if (!tab) return null;
    let of = looked.get(tab);
    if (of?.of !== id) looked.set(tab, (of = { of: id, look: null }));
    return of;
  }

  function render() {
    // Recordings stay where they were when the grid is built again (another layout, a camera dropped in, another view): the time, and playing.
    if (wanted !== 'archive') moment = null;
    else if (session) moment = { time: session.now(), play: session.playing };
    const zoomed = cells.filter((c) => c.zoom?.z > 1).map((c) => [c.index, c.cam.id, c.zoom.state]);
    // A camera that is live in the grid before and after (another tab, another layout) keeps its connection.
    const spare = new Map();
    for (const c of cells) if (c.live && !c.same) { spare.set(c.cam.id, { live: c.live, size: c.size }); c.live = null; }
    // So does one that plays its recordings here; XVideo-Wall shows its cameras live.
    const plays = new Map();
    if (wanted === 'live' && shown && shown.kind !== 'wall') for (const c of cells) if (c.own && !plays.has(c.cam.id)) { plays.set(c.cam.id, c.own); c.own = null; }
    // The map of a cell of Smart Map is the same in every view: it stays as it is (where it was moved to) when the grid is built again.
    const maps = cells.filter((c) => c.map).map((c) => { const m = c.map; c.map = null; m.el.remove(); return m; });
    const steered = cells.filter((c) => c.ptz).map((c) => `${c.index}:${c.cam.id}`); // a camera that is steered stays so in its cell
    const mapKept = (of) => { const n = maps.findIndex((m) => m.of === of); return n < 0 ? null : maps.splice(n, 1)[0]; };
    const onMap = { cardSize: () => (shown?.spot?.some((_, n) => spotAt(n)) ? 0.8 : 1), chosen: (id) => { if (!cams.has(id) || !shown?.spot?.some((_, n) => spotAt(n))) return false; if (fillSpots(id)) render(); return true; }, openCameras: (ids) => { const own = ids.filter((id) => cams.has(id)); if (own.length) show(camsShown(own, 'picked'), true); } };
    endCells();
    for (const { live: v } of spare.values()) { const pic = v.el.querySelector('.live-pic'); if (pic) pic.style.transform = ''; v.el.remove(); }
    delete said.dataset.own;
    said.textContent = '';
    big = null;
    stats.shown(false);
    fill(grid);
    grid.classList.remove('one-big');
    document.title = shown ? `${shown.title} · OpenXClient` : 'Viewing · OpenXClient';
    el.classList.toggle('has-tabs', !tabs.el.hidden);
    paintPick();
    if (!shown) {
      for (const m of maps) m.destroy();
      for (const v of spare.values()) v.live.destroy();
      for (const p of plays.values()) p.destroy();
      fill(grid, emptyMark(!cams.size && !S.admin ? 'Your role in Milestone shows you no cameras' : 'Pick a camera, a group or a view'));
      paintBar();
      return;
    }
    if (shown.kind === 'alarmstats' || shown.kind === 'dashboard' || shown.kind === 'alarmview' || shown.kind === 'map' || shown.kind === 'forum') {
      for (const m of maps) m.destroy();
      for (const v of spare.values()) v.live.destroy();
      for (const p of plays.values()) p.destroy();
      grid.classList.remove('lines');
      mode = 'live';
      modeSeg.value = mode;
      if (shown.kind === 'dashboard') { board = dashboardShown(shown.dash, lookedOf(shown.dash)); fill(grid, board.el); }
      else if (shown.kind === 'alarmview') {
        const mine = shown;
        wallBoard = alarmWall(mine.alarmview, { alarms, cameras: () => cams, onPanel: () => sideTo('alarms', { keys: true }), onGone: () => alarmViewGone(mine.alarmview), onName: (name) => { if (name !== mine.title) { mine.title = name; tabs.paint(); tabs.save(); } } });
        fill(grid, wallBoard.el);
      }
      else if (shown.kind === 'forum') {
        const mine = shown;
        forumHost = forumPage(mine, {
          go: ({ forum, thread = null }) => { const next = forumShown(forum, thread); tabs.update(next); apply(next); },
          title: (name) => { if (name !== mine.title) { mine.title = name; tabs.paint(); tabs.save(); document.title = `${name} · OpenXClient`; } },
        });
        mine.post = null; // the jump of a link is made once
        fill(grid, forumHost.el);
      }
      else if (shown.kind === 'map') {
        const mine = shown;
        mapHost = mapShown(mine.map, { kept: lookedOf(mine.map), pos: mine.pos, trail: mine.trail, open: openMap, openCameras: (ids) => { const own = ids.filter((id) => cams.has(id)); if (own.length) show(camsShown(own, 'picked'), true); }, named: (name) => { if (name !== mine.title) { mine.title = name; tabs.paint(); tabs.save(); } } });
        fill(grid, mapHost.el);
      } else { fill(grid, stats.el); stats.shown(true); }
      paintBar();
      return;
    }
    const lines = shown.rects ? null : shown.grid || gridOf(shown.layout, shown.cells.length);
    const places = shown.rects || gridRects(lines);
    grid.classList.toggle('lines', !!lines);
    grid.style.gridTemplateColumns = lines ? `repeat(${lines.cols}, minmax(0, 1fr))` : '';
    grid.style.gridTemplateRows = lines ? `repeat(${lines.rows}, minmax(0, 1fr))` : '';
    const list = shown.cells.slice(0, places.length);
    while (list.length < places.length) list.push(null);
    // A hotspot shows the camera last chosen in another cell of the view (`fillSpots`); the view itself keeps its hotspot.
    for (const [n, id] of Object.entries(shown.hot || {})) if (spotAt(Number(n)) && !list[n] && cams.has(id)) list[n] = id;
    const anyPlayback = list.some((id) => id && cams.get(id)?.playback);
    mode = wanted === 'archive' && anyPlayback ? 'archive' : 'live';
    // A reason first, when one is asked (reasons.js): Live until it is given, and Live it stays when it is not.
    if (mode === 'archive' && reasonOwed()) {
      mode = 'live';
      openArchive().then((ok) => {
        if (dead || wanted !== 'archive' || mode === 'archive') return; // Live chosen meanwhile, or another answer to the same question opened it
        if (!ok) { wanted = 'live'; startAt = 0; moment = null; modeSeg.value = mode; writeHash(); return; } // the time of a link goes with its Archive
        if (!shown || !cells.some((c) => c.cam?.playback)) return;
        const large = big;
        render();
        writeHash();
        if (large !== null && cells[large]) enlarge(large);
      });
    } else if (mode === 'live') startAt = 0; // a link's time is for its own Archive, not for one opened later
    modeSeg.value = mode;
    cells = places.map((p, i) => {
      const cam = list[i] ? cams.get(list[i]) : null;
      const box = h('div', { class: 'vw-cell', tabindex: '0', dataset: { cell: i }, style: lines ? `grid-area:${lines.cells[i].y + 1} / ${lines.cells[i].x + 1} / span ${lines.cells[i].h} / span ${lines.cells[i].w}` : `left:${p.x * 100}%;top:${p.y * 100}%;width:${p.w * 100}%;height:${p.h * 100}%` });
      if (tabs.el.hidden && p.y < 0.001 && p.x + p.w > 0.999) box.classList.add('at-corner'); // the round button of the corner lies over it: its tools stand beside that
      const c = { box, cam, live: null, ptz: null, player: null, same: null, mirror: null, index: i, hot: spotAt(i) };
      if (c.hot) box.classList.add('hotspot');
      // A cell of Smart Map: the cameras where Milestone places them (mapview.js); a press on one opens it as in a map of ours.
      if (!cam && gisAt(i)) { c.map = mapKept('smart') || Object.assign(mapShown(null, { smart: true, ...onMap }), { of: 'smart' }); box.append(c.map.el); } else
      // A map of ours (dragged in from the tree): as in a tab of its own; a link to another map opens that one in a tab.
      if (!cam && shown.plan?.[i]) { const of = shown.plan[i]; c.map = mapKept(of) || Object.assign(mapShown(of, { ...onMap, open: (to) => openKey(`m:${String(to).toLowerCase()}`, true) }), { of }); box.append(c.map.el); } else
      if (!cam && shown.dash?.[i]) { c.dash = dashboardShown(shown.dash[i]); box.append(c.dash.el); } else
      if (!cam) box.append(h('div', { class: 'vw-empty' }, shown.blank ? '' : shown.unseen?.[i] ? 'A camera that is not yours to see, or gone' : c.hot ? [h('span', { prop: { innerHTML: I.spot } }), h('strong', {}, 'Hotspot')] : shown.other?.[i] ? shown.other[i] : takesDrops() ? (shown.kind === 'xview' ? 'Drag a camera, a folder, a dashboard or a map here' : 'Drag a camera or a folder here') : 'No camera in this cell'));
      let press = null; // a press on the cell that was selected already: where it began
      let down = null; // any press on the cell: where it began
      box.addEventListener('pointerdown', (e) => { down = e.button === 0 ? { x: e.clientX, y: e.clientY } : null; press = i === sel ? down : null; select(i); });
      // It selects nothing then; not after dragging a zoomed picture, nor as a part of a double click.
      box.addEventListener('click', (e) => {
        // A click on a camera (no drag, not on a tool, not while it is steered) shows it in the hotspots of the view: the grid is built
        // again at the click, when the press is over, with the live connections kept.
        const still = down && e.detail === 1 && Math.hypot(e.clientX - down.x, e.clientY - down.y) < 5 && !e.target.closest('button, a, .ptz-ring');
        down = null;
        if (still && !c.hot && !c.ptz && fillSpots(c.cam?.id)) { press = null; render(); return; }
        if (press && e.detail === 1 && mode === 'archive' && big === null && cells.length > 1 && !e.target.closest('button, a') && Math.hypot(e.clientX - press.x, e.clientY - press.y) < 5) select(-1);
        press = null;
      });
      box.addEventListener('focus', () => { if (box.matches(':focus-visible')) select(i); }); // by keyboard: a window that comes back to the front selects nothing
      box.addEventListener('dblclick', (e) => { if (!e.target.closest('button, .ptz-ring, .mp-host')) enlarge(big === i ? null : i); });
      // Cameras go into any grid that takes drops; a dashboard or a map only into a view the user may change.
      const takes = (e) => takesDrops() && !c.hot && ([...e.dataTransfer.types].includes('application/x-oxc-cameras') || (shown.kind === 'xview' && [DASH_DRAG, MAP_DRAG].some((t) => [...e.dataTransfer.types].includes(t))));
      box.addEventListener('dragover', (e) => { if (takes(e)) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; box.classList.add('drop'); } });
      box.addEventListener('dragleave', () => box.classList.remove('drop'));
      box.addEventListener('drop', (e) => {
        e.preventDefault(); box.classList.remove('drop');
        if (!takes(e)) return;
        const dashId = e.dataTransfer.getData(DASH_DRAG);
        if (dashId) return dropDash(i, dashId);
        const mapId = e.dataTransfer.getData(MAP_DRAG);
        if (mapId) return dropDash(i, mapId, true);
        let ids = []; try { ids = JSON.parse(e.dataTransfer.getData('application/x-oxc-cameras')); } catch { /* not ours */ }
        if (ids.length) dropInto(i, ids);
        return undefined;
      });
      return c;
    });
    grid.append(...cells.map((c) => c.box));
    for (const c of cells) resized.observe(c.box);
    const withCam = cells.filter((c) => c.cam);
    if (mode === 'live') {
      const firstOf = new Map(); // a camera is watched once, however many cells show it
      for (const c of withCam) {
        if (!c.cam.live) { c.box.prepend(h('div', { class: 'vw-empty' }, h('strong', {}, c.cam.name), NO_LIVE)); continue; }
        if (firstOf.has(c.cam.id)) { c.same = firstOf.get(c.cam.id); c.mirror = mirrorOf(c, c.same); c.box.prepend(c.mirror.el); continue; }
        firstOf.set(c.cam.id, c);
      }
      // All cells of a camera are known now: its stream is the size the largest of them needs. A connection of before is kept
      // whatever its size, so that the picture stays; the cell asks for another stream once it rests (sharpen).
      for (const c of firstOf.values()) {
        const again = spare.get(c.cam.id);
        if (again) {
          spare.delete(c.cam.id);
          c.live = again.live;
          c.size = again.size;
          again.live.el.classList.toggle('live-full', cells.length === 1); // the look of where it is now
          again.live.el.classList.toggle('live-tile', cells.length !== 1);
          c.box.prepend(again.live.el);
        } else liveInto(c, sizeOf(c));
        // The live picture first, the tools of the cell over it (below).
      }
    } else if (withCam.length) {
      const firstOf = new Map();
      const once = withCam.filter((c) => !firstOf.has(c.cam.id) && firstOf.set(c.cam.id, c));
      const played = once.slice(0, playMost);
      if (once.length > playMost) toast(`Recordings are played for ${playMost} cameras at once: ${plural(once.length - playMost, 'camera')} of this view ${once.length - playMost === 1 ? 'is' : 'are'} not played.`, { kind: 'warn' });
      session = archiveSession({ cameras: played.map((c) => ({ id: c.cam.id, name: c.cam.name })), time: startAt || moment?.time || Date.now() - 15000, play: startAt ? 0 : moment?.play || 0, onClock, onPrivacy: (n, p) => { if (played[n]) paintLift(played[n].cam.id, p); }, onEnd: (text, state) => { if (state === 'reason') { setTimeout(() => reasonRefused(text)); return; } said.dataset.own = '1'; said.textContent = text; } });
      startAt = 0;
      played.forEach((c, n) => { c.player = session.cells[n]; c.box.prepend(c.player.el); });
      for (const c of withCam) {
        if (c.player) continue;
        const first = firstOf.get(c.cam.id);
        if (first.player) { c.same = first; c.player = first.player; c.mirror = mirrorOf(c, first); c.box.prepend(c.mirror.el); } else c.box.prepend(h('div', { class: 'vw-empty' }, h('strong', {}, c.cam.name), `Not played: recordings are played for ${playMost} cameras at once, and this view has ${once.length}.`));
      }
      line = timeline({ now: () => session.now(), seek: (time, exact) => { moved(); session.seek(time, exact); if (!said.dataset.own) said.textContent = ''; }, jump: (time, dir) => sequence(dir, time), latest: () => toLatest(), opened: (b) => (b.find ? goTo([b.camera], b.at) : b.kind === 'lock' ? openLock(b) : openBookmark(b)), booked: () => paintMarks(), pick: (b) => pickTime(b) });
      // A row per camera that is played, in the order of the cells.
      lineRows = played.map((c) => ({ id: c.cam.id, name: c.cam.name, look: c.cam.sequences !== false }));
      line.cameras(rowsShown());
      countLocks();
      fill(lineBox, line.el, meta.here);
      meta.of(line);
      objects.of(line);
      const tick = () => { if (!session) return; paintClock(); frame = requestAnimationFrame(tick); };
      frame = requestAnimationFrame(tick);
    }
    for (const m of maps) m.destroy();
    for (const v of spare.values()) v.live.destroy();
    for (const c of withCam) {
      // While the PTZ layer is open the wheel and the pointer are the camera's own.
      c.zoom = zoomer(c.box, { picture: () => c.box.querySelector(':scope > .live > .live-pic'), fills: () => client.fit === 'fill', allowed: () => !c.ptz && !objects.drawing && !c.watch?.drawing, onChange: () => sharpen(c) });
      const was = zoomed.find(([index, id]) => index === c.index && id === c.cam.id);
      if (was) c.zoom.set(was[2]);
      const tool = (icon, label, act, cls = '') => h('button', { class: `vw-tool${cls}`, type: 'button', 'aria-label': label, 'data-tip': label, prop: { innerHTML: icon }, onclick: (e) => { e.stopPropagation(); act(e.currentTarget); }, ondblclick: (e) => e.stopPropagation() });
      c.box.append(h('div', { class: 'vw-tools' },
        c.hot ? tool(I.out, 'Clear the hotspot', () => { shown.hot = {}; hotOf.delete(shown.key); render(); }) : null,
        tool(I.snapshot, 'Save this picture as a file', () => snapshot(c), ' shot'),
        mode === 'live' && c.cam.live ? (c.watch = watchCell(c, tool)).button : null,
        tool(I.mute, 'Switch the sound on', () => { if (hear?.camera === c.cam.id) hearNo(); else hearCell(c); paintSound(); }, ' sound'),
        tool(I.mic, 'Talk through the speaker', () => { if (talking?.camera === c.cam.id) talkNo(); else talkCell(c); paintSound(); }, ' talk'),
        mode === 'live' && c.cam.live && c.cam.record ? tool(I.record, 'Start recording', () => pressRecord(c), ' record') : null,
        liftTool(c, tool),
        mode === 'live' && c.cam.playback ? tool(I.replay, 'Play the recordings of this camera', () => replay(c), ' replay') : null,
        mode === 'live' && c.cam.move && c.live ? tool(I.move, 'PTZ control', (b) => togglePtz(c, b), ' steer') : null,
        mode === 'live' && c.cam.preset && c.cam.live ? tool(PRESET, 'Presets', (b) => presetMenu(c.cam, b, (name) => !!c.ptz?.go(name)), ' preset') : null,
        shown.kind === 'xview' && shown.canEdit && !c.hot ? tool(I.out, 'Take this camera out of the view', () => { shown.cells[c.index] = null; shown.unseen[c.index] = null; shown.other[c.index] = null; shown.from[c.index] = null; xautosave(); render(); }) : null));
    }
    for (const c of withCam) if (c.live && !c.ptz && steered.includes(`${c.index}:${c.cam.id}`)) { const b = c.box.querySelector('.vw-tool.steer'); if (b) togglePtz(c, b); }
    // The values of data points: now over a live picture, at the playback time over a recording (also one that plays in Live).
    overlays.of(mode === 'live'
      ? withCam.filter((c) => c.cam.live).map((c) => ({ id: c.cam.id, box: c.box, time: () => c.own?.session.now() ?? null, speed: () => speedOf(c.own?.session) }))
      : withCam.filter((c) => c.player).map((c) => ({ id: c.cam.id, box: c.box, time: () => line.centre(), speed: () => speedOf(session) })));
    // All are known before the first is put in its cell: the sound of one goes on with its own recordings.
    for (const c of withCam) { const p = mode === 'live' && c.cam.playback ? plays.get(c.cam.id) : null; if (p) { plays.delete(c.cam.id); c.own = p; } }
    for (const c of withCam) if (c.own) putPlay(c, c.own);
    for (const p of plays.values()) p.destroy();
    if (cells.length === 1) sel = 0;
    else if (sel >= 0 && !cells[sel]?.cam) sel = Math.max(0, cells.findIndex((c) => c.cam));
    select(sel, true);
    paintBar();
    dress();
    settleSound();
    readMics();
    readRecording();
  }

  /** A cell of the view as Milestone has it that is still a hotspot, or a cell of Smart Map (an `other` cell the user did not replace). */
  function spotAt(i) { return !!(shown?.spot?.[i] && shown.other?.[i]); }
  function gisAt(i) { return !!(shown?.gis?.[i] && shown.other?.[i]); }
  /** As the Smart Client does: the camera of a cell the user chooses goes into every hotspot of the view. True when one changed. */
  function fillSpots(id) {
    if (!id || !cams.has(id) || !shown?.spot) return false;
    const spots = shown.spot.map((_, n) => n).filter(spotAt);
    if (!spots.length || spots.every((n) => shown.hot?.[n] === id)) return false;
    shown.hot = { ...shown.hot };
    for (const n of spots) shown.hot[n] = id;
    hotOf.set(shown.key, shown.hot);
    return true;
  }

  function select(i, force = false) {
    if (i === sel && !force) return;
    sel = i;
    for (const c of cells) c.box.classList.toggle('sel', c.index === sel && cells.length > 1);
    // With nothing selected the timeline stays with the camera it was of, and all rows look alike.
    const kept = sel < 0 ? cells.find((c) => c.cam?.playback && c.cam.id === lineCam) : null;
    const lineOf = selected()?.cam?.playback ? selected().cam.id : (kept || cells.find((c) => c.cam?.playback))?.cam.id || null;
    if (lineCam !== lineOf) marks = { from: null, to: null };
    lineCam = lineOf;
    line?.choose(lineOf);
    line?.stress(selected()?.cam?.id === lineOf);
    paintMarks();
    // Where its recordings begin is as far as the band goes to the right.
    if (!line || !lineOf || cams.get(lineOf)?.sequences === false) return;
    const had = begins.get(lineOf);
    if (had && performance.now() - had.at < 600000) { line.choose(lineOf, had.time); return; }
    get(`archive/sequence?cameras=${lineOf}&time=86400000&dir=1`).then((found) => { const time = Number.isFinite(found?.time) ? found.time : null; begins.set(lineOf, { time, at: performance.now() }); if (lineCam === lineOf) line?.choose(lineOf, time); }, () => {});
  }
  const begins = new Map(); // camera → where its recordings begin: read when it is chosen first, and again after ten minutes

  // The rows of the timeline: every camera that is played, or only the one that is shown large.
  let lineRows = [];
  const rowsShown = () => { const id = big !== null ? cells[big]?.cam?.id : null; const one = id ? lineRows.filter((r) => r.id === id) : []; return one.length ? one : lineRows; };
  function enlarge(i) {
    const was = big;
    big = i;
    grid.classList.toggle('one-big', big !== null);
    for (const c of cells) { c.box.classList.toggle('big', c.index === big); }
    // A live cell asks at once for the stream its new size needs, when that is another step.
    if (mode === 'live' && cells.length > 1) for (const n of [was, big]) { const c = cells[n]?.same || cells[n]; if (c?.live && !sameStep(c.size, sizeOf(c))) liveInto(c, sizeOf(c)); }
    if (big !== null) select(big);
    if (mode === 'archive' && line) line.cameras(rowsShown());
    lapse.button.hidden = !lapseCam();
    objects.paint();
    paintFigures();
  }

  function togglePtz(c, button) {
    if (c.ptz) { c.ptz.destroy(); c.ptz = null; } else {
      c.ptz = ptzLayer({ cameraId: c.cam.id, name: c.cam.name, picture: () => c.live?.el.querySelector('canvas'), fills: () => client.fit === 'fill' });
      c.live.el.append(c.ptz.el);
      c.zoom.reset(); // the camera is moved by what the whole picture shows
    }
    button.setAttribute('aria-pressed', String(!!c.ptz));
    button.classList.toggle('on', !!c.ptz);
  }

  // A view the user may not change is shown as it is: nothing is dropped into it (it can be saved as another view).
  const takesDrops = () => !!shown && shown.kind !== 'wall' && shown.kind !== 'alarmstats' && shown.kind !== 'dashboard' && shown.kind !== 'alarmview' && shown.kind !== 'map' && shown.kind !== 'forum' && !(shown.kind === 'xview' && !shown.canEdit);
  function dropInto(i, ids) {
    const known = ids.filter((id) => cams.has(id));
    if (!known.length) return;
    const next = shown.cells.slice(0, cells.length);
    while (next.length < cells.length) next.push(null);
    // The first camera goes where it was dropped, the others into the cells after it.
    const into = cells.map((_, n) => (i + n) % cells.length).filter((n) => n === i || !cells[n].hot); // a hotspot is passed over
    known.slice(0, into.length).forEach((id, n) => { next[into[n]] = id; });
    if (shown.kind === 'xview') {
      // Into a view: what the cells showed before gives way to the cameras put in, and the view is saved (made anew).
      const touched = (n) => next[n] !== shown.cells[n];
      shown = { ...shown, cells: next, unseen: shown.unseen.map((id, n) => (touched(n) ? null : id)), other: shown.other.map((o, n) => (touched(n) ? null : o)), dash: shown.dash?.map((o, n) => (touched(n) ? null : o)), plan: shown.plan?.map((o, n) => (touched(n) ? null : o)), spotNew: shown.spotNew?.map((o, n) => (touched(n) ? false : o)), from: shown.from.map((f, n) => (touched(n) ? null : f)) };
      xautosave();
    }
    // Anything else is a grid for now: it stays until something else is picked, or it is saved as a view.
    else shown = { ...shown, key: 'temp', kind: 'temp', title: shown.kind === 'xview' ? `${shown.title} (changed, not saved)` : shown.kind === 'temp' ? shown.title : 'Selection', view: null, cells: next, unseen: null, more: 0 };
    tabs.update(shown);
    sel = i;
    render();
    paintTree();
  }

  // What is shown can be kept as a view.
  const keepable = () => !!shown && shown.cells.some(Boolean);
  const others = () => shown?.kind === 'xview' && !shown.canEdit;
  const keepShown = () => saveAs(shown.cells, shown.kind === 'cams' || shown.kind === 'temp' ? '' : shown.title);
  /** Under the tree, while a view the user may not change is shown: that it can be kept as another one.
   *  Cameras, a group or a selection have no such line: "Save as view…" is in the menu of their row and, in Live, in the one of the pictures. */
  function paintPick() {
    pickBar.hidden = !(keepable() && others());
    if (!pickBar.hidden) fill(pickBar, h('span', { class: 'grow' }, 'A view you may not change'), h('button', { class: 'pill tiny', type: 'button', onclick: keepShown }, 'Save as view…'));
  }

  /** Shows what was picked (in the tree, by a link): in the open tab, or in a new one when it is pinned or `fresh` is asked for. A running sequence ends. */
  function show(next, fresh = false, here = false) {
    pendingX = null; // something else was picked while the views were still read
    linkNo++;
    tabs.stop();
    if (next) tabs.put(next, fresh ? 'new' : here ? 'here' : 'auto');
    apply(next ? tabs.active?.shown || next : null);
  }
  let applied = false; // the grid showed something (or nothing) once: it no longer says it reads the cameras
  /** Puts a thing into the grid (the open tab's, or nothing). */
  function apply(next) {
    applied = true;
    shown = next;
    if (next && next.kind !== 'wall' && next.kind !== 'alarmstats' && next.kind !== 'dashboard' && next.kind !== 'alarmview' && next.kind !== 'map' && next.kind !== 'forum') beforeWall = next;
    for (const c of cells) c.zoom?.reset(); // something else is shown: nothing of it begins zoomed
    sel = -1;
    render();
    writeHash(); // after render, which decides Live or Archive (Live while a reason is asked)
    paintTree();
  }

  // ---------- XVideo-Wall (wall.js): what an entry shows this user, in the one tab of the wall
  let wallTimer = null;
  let wallLater = null; // a word that came before the cameras were read
  let beforeWall = null; // what showed last that is not the wall: cameras into one cell go into its grid
  const placesOf = (s) => s.rects?.length || (s.grid || gridOf(s.layout, s.cells.length)).cells.length;
  function wallShown(word) {
    const s = word.show || {};
    const base = { key: 'wall', kind: 'wall', title: word.name || 'XVideo-Wall', wall: word.entry, more: 0, unseen: null, other: null, view: null, blank: false };
    const alone = (text, blank = false) => ({ ...base, layout: '1', cells: [null], other: [text], blank });
    if (s.kind === 'blank') return alone('', true);
    if (s.kind === 'view') return alone('A view that is gone'); // an own view of an earlier version
    if (s.kind === 'xview') {
      const r = s.id ? shownOfKey(`xv:${s.id}`) : null;
      if (!r) return alone(xgroups === null ? 'Reading the views' : 'A view that is not yours to see, or gone');
      return { ...r, ...base, cells: [...r.cells], unseen: r.unseen ? [...r.unseen] : null, other: r.other ? [...r.other] : null };
    }
    // A camera the user may not see comes as nothing (the service leaves it out): its cell says so.
    const ids = (s.cameras || []).slice(0, MOST);
    const seen = ids.map((id) => (id && cams.has(id) ? id : null));
    const hidden = ids.map((id) => (id && cams.has(id) ? null : id || 'hidden'));
    const into = beforeWall && s.cell ? beforeWall : null;
    if (into) {
      // The cameras begin at the cell the entry names. Where the grid has too few from there on, it becomes
      // one of equal cells with room for all: none is left out.
      const had = placesOf(into);
      const from = Math.min(Math.max(1, s.cell), had) - 1;
      const n = Math.max(had, from + ids.length);
      const cells = Array.from({ length: n }, (_, i) => into.cells[i] ?? null);
      const unseen = Array.from({ length: n }, (_, i) => into.unseen?.[i] ?? null);
      const other = Array.from({ length: n }, (_, i) => into.other?.[i] ?? null);
      ids.forEach((_, k) => { const i = from + k; cells[i] = seen[k]; unseen[i] = hidden[k]; other[i] = null; });
      return { ...base, ...(n > had ? { layout: 'auto' } : { layout: into.layout, grid: into.grid || null, rects: into.rects || null }), cells, unseen, other };
    }
    return { ...base, layout: 'auto', cells: seen, unseen: hidden };
  }
  function wallWord(word) {
    if (dead) return;
    if (!applied) { wallLater = word; return; }
    const s = word.show || {};
    clearTimeout(wallTimer);
    wallTimer = null;
    const ended = () => { wallTimer = null; tabs.unwall(); el.classList.toggle('has-tabs', !tabs.el.hidden); };
    if (s.kind === 'back') { ended(); return; }
    // The Archive, a dialog, or a word that waited while the Configuration showed: a tab, and the screen stays as it is.
    const busy = !!word.waited || mode === 'archive' || wanted === 'archive' || !!document.querySelector('dialog[open], body > [role="menu"]');
    const open = !busy || tabs.active?.kind === 'wall';
    const next = wallShown(word);
    tabs.wall(next, open);
    if (open) apply(next);
    else {
      el.classList.toggle('has-tabs', !tabs.el.hidden);
      if (!word.waited) toast(`XVideo-Wall “${next.title}” is in a tab of its own`);
    }
    if (word.for > 0) wallTimer = setTimeout(ended, word.for * 1000);
  }

  // ---------- the bar

  let lineCam = null; // the camera the timeline is of
  // The figures that lie over the pictures (setting "Stream statistics"): what arrives at each cell and what is drawn of it, once a second.
  // The first rows are the ones that stay when a cell is too small for all of them (app.css cuts whole rows off).
  const CODEC = { h264: 'H.264', h265: 'H.265', av1: 'AV1', jpeg: 'JPEG' };
  const about = new Map(); // the recording server, hardware and address of a camera: read once, when they are first to be shown
  let aboutBusy = false;
  async function readAbout() {
    if (aboutBusy || !client.stats || dead) return;
    const ids = [...new Set(cells.filter((c) => c.cam).map((c) => c.cam.id))].filter((id) => !about.has(id));
    if (!ids.length) return;
    aboutBusy = true;
    await pool(ids, 4, async (id) => { try { about.set(id, await get(`status/devices/${encodeURIComponent(id)}`)); } catch { /* not known yet: asked again with the next reading of the states */ } }, () => {}, () => dead || !client.stats);
    aboutBusy = false;
    paintFigures();
    if (cells.some((c) => c.cam && !ids.includes(c.cam.id) && !about.has(c.cam.id))) readAbout(); // something else was picked meanwhile
  }
  function figuresOf(c) {
    const recorded = mode === 'archive' || !!c.own;
    const player = c.own?.player || (recorded ? c.player : (c.same || c).live);
    const info = recorded ? { config: player?.config } : player?.info;
    const t = player?.stats;
    if (!t?.got || !info?.config) return [];
    const clock = (c.own?.session || session)?.clock;
    const still = recorded && !clock?.playing;
    const m = c.read(t, recorded ? `${clock?.playing} ${clock?.speed}` : '');
    const jpeg = info.config.kind === 'jpeg';
    const fps = (v) => (v === null || still ? '–' : (v < 9.5 ? String(Number(v.toFixed(1))) : String(Math.round(v))));
    // A recording has the bit rate it was recorded with, however fast it is played.
    const rate = recorded && !jpeg ? (t.group ? (t.group.bytes * 1000) / t.group.ms : null) : still ? null : m.bytesPerSecond;
    const r = about.get(c.cam.id);
    const size = t.width ? `${t.width}×${t.height}` : '';
    const codec = CODEC[info.config.kind] || String(info.config.kind).toUpperCase();
    // Few rows: what belongs together shares one.
    const says = [
      ['FPS', `Stream ${fps(m.received)} · Rendered ${fps(m.shown)}`],
      ['Video', [[size, rate === null ? '' : bitrate(rate)].filter(Boolean).join(' @ '), codec].filter(Boolean).join(' · ')],
      ['Frames', `Dropped ${m.dropped}${jpeg ? '' : ` · Queued ${m.queue}`}`],
    ];
    if (recorded) says.unshift(['Picture of', player.shownAt ? `${dayText(player.shownAt)} ${clockText(player.shownAt)}` : '–']);
    if (!jpeg) says.push(['GOP', t.group ? `${plural(t.group.pictures, 'frame')} · ${bytes(t.group.bytes)}` : '–']);
    if (r) says.push(...[['Server', r.recorderName], ['Hardware', r.hardwareName], ['Address', r.address]].filter(([, v]) => v));
    return says;
  }
  function paintFigures() {
    if (!client.stats || document.hidden) return;
    for (const c of cells) {
      if (!c.figures || (big !== null && c.index !== big)) continue;
      const says = figuresOf(c);
      const names = says.map(([name]) => name).join();
      if (names !== c.figures.dataset.rows) {
        c.figures.dataset.rows = names;
        fill(c.figures, ...says.map(([name]) => h('div', {}, h('span', {}, name), h('b', {}))));
      }
      // Only what changed is written: nothing is laid out for the rest.
      says.forEach(([, text], i) => { const value = c.figures.children[i].lastChild; if (value.textContent !== text) value.textContent = text; });
    }
  }
  /** Brings the cells in line with the settings of this browser. The players and their connections stay as they are. */
  function dress() {
    grid.classList.toggle('fills', client.fit === 'fill');
    grid.classList.toggle('dots', client.dots);
    grid.classList.toggle('stats', client.stats);
    grid.classList.toggle('name-hover', client.name === 'hover');
    hideOffline(); // also after a change between Live and Archive
    clearInterval(figuresTimer);
    for (const c of cells) {
      if (!c.zoom) continue; // a cell without a camera
      c.zoom.again();
      sharpen(c);
      if (client.stats === !!c.figures) continue;
      if (client.stats) {
        c.read = meter();
        c.figures = h('div', { class: 'vw-figures' });
        c.box.append(h('div', { class: 'vw-over' }, c.figures));
      } else { c.figures.parentElement.remove(); c.figures = null; }
    }
    if (!client.stats) return;
    paintFigures();
    figuresTimer = setInterval(paintFigures, 1000);
    readAbout();
  }
  const undress = onClient(dress);

  // The first layout of the controls in which every button is seen: one row, closer together, the others below Play, or each side
  // in a row of its own (`.vw-row` in `app.css`). Measured, as the buttons shown change with locks, marks and rights.
  function fitBar() {
    if (bar.hidden) return;
    const r = barRow.getBoundingClientRect();
    if (!r.width) return;
    const fits = () => [...leftCtl.children, ...midCtl.children, ...rightCtl.children].every((b) => { const c = b.getBoundingClientRect(); return b === said || !c.width || (c.left >= r.left - 0.5 && c.right <= r.right + 0.5); });
    for (const how of ['', 'tight', 'two', 'two tight', 'stack']) { barRow.className = `vw-row ${how}`.trim(); if (how === 'stack' || fits()) break; }
  }
  // In the next frame: the row changes the height of the bar, which is watched itself.
  const centring = new ResizeObserver(() => requestAnimationFrame(fitBar));
  for (const x of [bar, ...leftCtl.children, ...rightCtl.children]) if (x !== said) centring.observe(x);

  function paintBar() {
    const archive = mode === 'archive' && !!session;
    bar.hidden = !archive;
    fitBar();
    tabShow(tab.matches(':hover'));
    modeSeg.toggleAttribute('disabled', !shown && !configure); // with nothing shown only the way to the Configuration is of use
    el.classList.toggle('is-archive', archive);
    paintMarks();
  }

  function paintClock() {
    const now = line.centre(); // the time in the middle of the timeline: the clock, or where the band is dragged to
    const playing = session.clock.playing;
    paintDial();
    line.follow();
    meta.follow();
    objects.follow();
    boxes.draw();
    const none = lineCam && cams.get(lineCam)?.sequences === false ? 'Milestone does not let you see where this camera has recordings: its row stays empty, the pictures are played.' : '';
    const text = clockNote || line.error || none;
    if (said.textContent !== text && !said.dataset.own) said.textContent = text;
    // The link in the address follows the clock: once a second while it plays.
    if (performance.now() - hashAt > 1000) writeHash();
  }
  let hashAt = 0;

  function onClock(c) {
    clockNote = c.note || '';
    if (c.note || !c.playing) writeHash();
    if (Math.abs(c.speed) !== speed && c.playing) { speed = Math.abs(c.speed); }
    paintDial();
    line?.show(c.time);
    if (!c.playing) paintFigures();
  }

  const togglePlay = () => { if (!session) return; if (session.clock.playing) session.pause(); else session.play(speed); };
  const step = (dir) => { const c = selected()?.player ? selected() : cells.find((x) => x.player); if (session && c) session.step(dir, c.player.index); };
  const paintDial = () => { const c = session?.clock; dial.paint({ playing: !!c?.playing, speed, back: !!c?.playing && c.speed < 0 }); };
  const setSpeed = (s) => { speed = s; paintDial(); if (session?.clock.playing) session.play(session.clock.speed < 0 ? -s : s); };
  let jumpNo = 0; // of the last time anybody asked for: the answer to an older jump moves nothing
  let aimed = null; // { s, to }: where a jump of this session went whose answer has not come: the next press counts on from there
  /** A jump back (-1) or on (1). One of a length that ends where none of the cameras recorded goes past the gap. */
  async function jump(j, dir) {
    const s = session;
    if (!s) return;
    if (j.id === 'picture') { moved(); step(dir); return; }
    if (j.id === 'recording') { sequence(dir); return; }
    if (j.of) { hopBookmark(dir, j.of); return; }
    const to = Math.max(0, (aimed?.s === s ? aimed.to : s.now()) + dir * j.ms);
    if (to >= Date.now() - 10000) { toLatest(); return; }
    moved();
    const mine = jumpNo;
    const ids = cells.filter((c) => c.cam?.playback && c.cam.sequences !== false).map((c) => c.cam.id);
    aimed = { s, to };
    s.seek(to, true);
    line?.show(to);
    // Asked when no further press follows at once (a key held down would ask thirty times a second).
    await new Promise((done) => setTimeout(done, 200));
    if (mine !== jumpNo) return;
    let past = null;
    try { past = ids.length ? await pastGap(ids, to, dir) : null; } catch { /* where there are recordings is not known: it stays where it went */ }
    if (mine !== jumpNo) return;
    aimed = null;
    if (past === null || s !== session || dead) return;
    s.seek(past, true);
    line?.show(past);
  }
  const moved = () => { jumpNo += 1; aimed = null; };
  function jumpMenu(dir) {
    const [back, on] = jumpBtns;
    const b = (dir > 0 ? on : back).el.getBoundingClientRect();
    // Always all of them: who may see bookmarks is known only with the rows, which a slow recording server holds up (`hopBookmark` says it).
    const items = JUMPS.map((j) => ({ label: `${jumpLabel(j, dir)}${j === jumpBy ? '  ✓' : ''}`, key: jumpKey(j, dir), run: () => { jumpBy = j; keep('oxc.jump', j.id); paintJumps(); jump(j, dir); } }));
    if (dir > 0) items.push({ sep: true }, { label: 'The newest recordings', key: 'End', run: () => toLatest() });
    else items.push({ sep: true }, { label: 'Play backwards (key frames)', run: () => session?.play(-speed) }, { label: 'The first recording', key: 'Home', run: () => sequence(1, 0) });
    // Away from the middle, so that the time above Play stays in sight.
    menuAt(dir > 0 ? b.left : b.right, b.top - 4, items, dir > 0 ? 'Jump on' : 'Jump back', { end: dir < 0 });
  }
  async function sequence(dir, from = null) {
    const s = session;
    if (!s) return;
    moved();
    const mine = jumpNo;
    const ids = cells.filter((c) => c.cam?.playback && c.cam.sequences !== false).map((c) => c.cam.id);
    if (!ids.length) { toast('Milestone does not allow you to read where these cameras have recordings.', { kind: 'warn' }); return; }
    const at = from ?? s.now();
    try {
      const found = await get(`archive/sequence?cameras=${ids.join(',')}&time=${Math.round(at)}&dir=${dir}`);
      if (s !== session || mine !== jumpNo) return; // another tab, or Live, meanwhile: the answer is of cameras that show no more; or another time was asked for
      if (found.time === null || found.time === undefined || (dir > 0 ? found.time <= at : found.time >= at)) { toast(dir > 0 ? 'There is no later recording.' : 'There is no earlier recording.', { kind: 'warn' }); return; }
      s.seek(found.time, true);
      line?.show(found.time);
    } catch (e) { toast(e.message, { kind: 'bad' }); }
  }
  let hopped = null; // { s, at }: the bookmark a jump of this session went to last
  /** To the next bookmark (1) or the one before (-1): `of` the 'camera' chosen, or of every one of the 'view' that is on the timeline; then a cell of its camera is chosen, as from the search. */
  async function hopBookmark(dir, of) {
    const s = session;
    const ids = of === 'view' ? rowsShown().map((r) => r.id) : lineCam ? [lineCam] : [];
    if (!s || !ids.length) return;
    moved();
    const mine = jumpNo;
    const now = s.now();
    // The clock stands on a picture beside the moment, and plays on from it: the bookmark just gone to is not the next one again.
    const past = s.clock.playing ? 2000 * Math.max(1, Math.abs(s.clock.speed)) : 300;
    const on = hopped?.s === s && now >= hopped.at - 300 && now - hopped.at < past;
    const time = on ? (dir > 0 ? Math.max(now, hopped.at) : hopped.at) : dir > 0 ? now + 300 : now - past;
    try {
      const { b, may } = await bookmarkBeside(ids, Math.round(time), dir);
      if (s !== session || mine !== jumpNo || dead) return; // as in `sequence`
      if (!b) { toast(!may ? `You may not see the bookmarks of ${of === 'view' ? 'these cameras' : 'this camera'}.` : `There is no ${dir > 0 ? 'later' : 'earlier'} bookmark in this ${of} within a year.`, { kind: 'warn' }); return; }
      hopped = { s, at: b.at };
      goTo([b.camera], b.at);
    } catch (e) { toast(e.message, { kind: 'bad' }); }
  }
  // ---------- the span for an export

  const exportCam = () => (lineCam && cams.get(lineCam)?.export ? cams.get(lineCam) : null);
  function paintMarks() {
    const cam = mode === 'archive' && session ? exportCam() : null;
    exportBox.hidden = !cam;
    lapse.button.hidden = !lapseCam();
    objects.paint();
    bookBtn.hidden = !(mode === 'archive' && session && lineCam && line?.bookmarkRights(lineCam)?.add);
    booksBtn.hidden = !bookCams().length;
    lockBtn.hidden = !(mode === 'archive' && session && lineCam && line?.lockRights(lineCam)?.add);
    retrieveBtn.hidden = !(mode === 'archive' && session && lineCam && retrievable.get(lineCam) === true);
    // One camera that is offline keeps nobody from retrieving from the others: only all of them do.
    const shownCams = cells.map((c) => c.cam?.id).filter(Boolean);
    retrieveBtn.disabled = shownCams.length > 0 && shownCams.every(isOffline);
    retrieveBtn.dataset.tip = retrieveBtn.disabled ? `Retrieve from camera: ${shownCams.length > 1 ? 'all cameras shown are' : 'the camera is'} offline` : 'Retrieve from camera…';
    if (mode === 'archive' && session && lineCam && !retrievable.has(lineCam)) askRetrievable(lineCam);
    paintLocks();
    line?.marks(cam ? marks.from : null, cam ? marks.to : null);
    const whole = marks.from !== null && marks.to !== null;
    exportBtn.disabled = !whole;
    exportBtn.dataset.tip = whole ? `Export ${lengthText(marks.to - marks.from)} of ${cam?.name || 'this camera'}` : 'Set the start and the end of the span first';
    markIn.classList.toggle('on', marks.from !== null);
    markOut.classList.toggle('on', marks.to !== null);
    clearMarks.hidden = marks.from === null && marks.to === null;
  }
  function mark(which) {
    if (!session || !exportCam()) return;
    const at = Math.round(line ? line.centre() : session.now());
    marks = { ...marks, [which]: at };
    // An end before the begin (or a begin after the end) starts the span anew from this mark.
    if (marks.from !== null && marks.to !== null && marks.to <= marks.from) marks = which === 'from' ? { from: at, to: null } : { from: null, to: at };
    paintMarks();
  }
  async function exportSpan() {
    const cam = exportCam();
    if (!cam || marks.from === null || marks.to === null) return;
    // The cameras shown beside it may go into the same export.
    const masked = new Set(cells.filter((c) => c.player?.privacy.mask).map((c) => c.cam.id));
    if (await exportsOf.ask(cam, marks.from, marks.to, cells.map((c) => c.cam).filter((c) => c?.export), masked)) { marks = { from: null, to: null }; paintMarks(); }
  }

  // ---------- bookmarks (AGENTS.md 4.5)

  const camOf = (id) => { const c = cams.get(id) || [...cams.values()].find((x) => String(x.id).toLowerCase() === String(id).toLowerCase()); return { id: c?.id || id, name: c?.name || 'Camera' }; };
  async function addBookmark() {
    if (!session || !lineCam || !line?.bookmarkRights(lineCam)?.add) return;
    const at = session.now();
    if ((await bookmarkDialog({ camera: camOf(lineCam), at, may: line.bookmarkRights(lineCam) })) === 'saved' && !dead) { toast('Bookmark added', { kind: 'ok' }); line?.reload(); }
  }
  /** The cameras played whose bookmarks the user may read. */
  const bookCams = () => (mode === 'archive' && session && line ? lineRows.filter((r) => line.bookmarkRights(r.id)) : []);
  let bookListOpen = null;
  function findBookmarks() {
    const cameras = bookCams();
    if (!cameras.length) return;
    bookListOpen?.close();
    bookListOpen = bookmarkList({ cameras: cameras.map((r) => ({ id: r.id, name: r.name })), go: (b) => goTo([b.camera], b.at) });
  }
  /** Whether a view as Milestone has it holds this camera (in small letters). */
  const holds = (view, camera) => !!view?.cells.some((c) => String(c.camera || '').toLowerCase() === camera);
  async function openBookmark(b) {
    const outcome = await bookmarkDialog({ b, camera: camOf(b.camera), may: line?.bookmarkRights(b.camera) || {}, view: shown?.kind === 'xview' && holds(shown.view, b.camera) ? shown.view.id : '' });
    if (outcome && !dead) line?.reload();
  }

  // ---------- evidence locks (AGENTS.md 4.5)

  async function addLock() {
    if (!session || !lineCam || !line?.lockRights(lineCam)?.add) return;
    // The camera of the timeline first, then the others shown that may be locked too.
    const ids = [lineCam, ...cells.map((c) => c.cam?.id).filter((id) => id && id !== lineCam && line.lockRights(id)?.add)];
    const span = firstSpan(marks, Math.round(line ? line.centre() : session.now()));
    if ((await lockDialog({ cameras: [...new Set(ids)].map(camOf), ...span })) === 'saved' && !dead) { toast('Evidence locked', { kind: 'ok' }); line?.reload(); countLocks(); }
  }
  // ---------- recordings from the camera's own storage (AGENTS.md 4.5)

  const retrievable = new Map(); // camera → whether its recordings may be retrieved from it, asked once while the Viewing mode lives
  const isOffline = (id) => states?.get(id)?.state === 'offline'; // nothing is retrieved from it: Milestone's task would stay without an end
  let retrieveTimers = [];
  function askRetrievable(id) {
    retrievable.set(id, null);
    // Not read (a 429, Milestone away): asked again when the camera is chosen next.
    mayRetrieve(id).then((may) => { if (dead) return; if (may === null) retrievable.delete(id); else { retrievable.set(id, may); paintMarks(); } });
  }
  async function addRetrieve() {
    if (!session || !lineCam || retrievable.get(lineCam) !== true) return;
    const span = firstSpan(marks, Math.round(line ? line.centre() : session.now()));
    // The cameras shown beside it may be ticked too, as in an export; one Milestone said no to is left out, one that is offline stands greyed; the service asks each.
    const others = cells.map((c) => c.cam).filter((c) => c && c.id !== lineCam && retrievable.get(c.id) !== false);
    const named = (c) => ({ id: c.id, name: c.name, off: isOffline(c.id) ? 'offline' : '' });
    if ((await retrieveDialog({ camera: named(camOf(lineCam)), others: others.map(named), ...span })) !== 'saved' || dead) return;
    // The recording server fetches them meanwhile: the timeline is read again a few times while it may.
    retrieveTimers.forEach(clearTimeout);
    retrieveTimers = [15000, 60000, 180000].map((wait) => setTimeout(() => { if (!dead) line?.reload(); }, wait));
  }

  let allLocks = [];
  let locksAsked = 0;
  /** Reads every evidence lock of the cameras played (`locks?all`), newest first; an answer overtaken by a later question writes nothing. */
  async function countLocks() {
    const mine = ++locksAsked;
    const ids = [...new Set(lineRows.map((r) => r.id))];
    if (mode !== 'archive' || !ids.length) { allLocks = []; paintLocks(); return; }
    try {
      const got = await get(`locks?cameras=${ids.map(encodeURIComponent).join(',')}&all`);
      if (dead || mine !== locksAsked) return;
      allLocks = (got.locks || []).sort((a, b) => b.begin - a.begin);
    } catch {
      if (dead || mine !== locksAsked) return;
      allLocks = [];
    }
    paintLocks();
  }
  function paintLocks() {
    locksBtn.hidden = !(mode === 'archive' && session && allLocks.length);
    locksCount.textContent = String(allLocks.length);
    locksBtn.dataset.tip = plural(allLocks.length, 'evidence lock', 'evidence locks');
    locksBtn.setAttribute('aria-label', locksBtn.dataset.tip);
  }
  let lockListOpen = null;
  function lockMenu() {
    lockListOpen?.close();
    lockListOpen = lockList({ locks: allLocks, nameOf: (id) => camOf(id).name, go: (l) => goToLock(l) });
  }
  /** Goes to the begin of a lock, with a cell of one of its cameras chosen. */
  const goToLock = (l) => goTo(l.cameras, l.begin);
  /** Goes to a time, with a cell of one of these cameras chosen. */
  function goTo(ids, time) {
    if (!session) return;
    const of = new Set((ids || []).map((id) => String(id).toLowerCase()));
    const cell = cells.find((c) => c.cam && of.has(String(c.cam.id).toLowerCase()));
    if (cell) select(cell.index);
    moved();
    session.seek(time, true);
    line?.show(time);
  }
  async function openLock(l) {
    const names = (l.cameras || []).map((id) => camOf(id).name).join(', ');
    // Lifting needs the right on every camera the lock holds.
    const may = { delete: (l.cameras || []).every((id) => line?.lockRights(id)?.delete) };
    if ((await lockView({ l, names, may })) && !dead) { line?.reload(); countLocks(); }
  }

  const toLatest = () => { if (session) { moved(); session.seek(Date.now() - 10000, true); line?.show(Date.now() - 10000); } };

  // A press on the time in the middle of the timeline: the calendar.
  function pickTime(anchor) {
    if (shutPick) { shutPick(); return; }
    shutPick = momentPopup(anchor, {
      label: 'Go to a date and time',
      value: Math.floor(line.centre() / 1000) * 1000,
      onTake: (at) => { if (!session) return; if (at >= Date.now() - 10000) { toLatest(); return; } moved(); session.seek(at, true); line?.show(at); },
      foot: [{ label: 'The newest recordings', run: () => toLatest() }],
      onClose: () => { shutPick = null; },
    });
  }
  modeSeg.addEventListener('change', (e) => { if (e.target !== modeSeg) return; if (e.detail === 'config') configure(); else setMode(e.detail); });
  // The service refused the Archive for want of a reason: Live, the question, and the Archive again with the answer.
  //  When no question comes (the session says no reason is asked now) the service's sentence is said, rather than trying again.
  function reasonRefused(text) {
    if (dead) return;
    const at = session?.now() || 0; // where it stood: the answer opens it there
    setMode('live');
    openArchive({ refused: true }).then((ok) => {
      if (dead) return;
      if (ok && heldReason()) { startAt = at; setMode('archive'); }
      else if (ok) toast(text || 'Give a reason for opening the recordings first.', { kind: 'bad' });
    });
  }
  function setMode(next) {
    if (next === 'live') { wanted = 'live'; startAt = 0; moment = null; forgetReason(); } // the reason belongs to one opening of the Archive (and closes its question)
    if (next === mode || !shown) { modeSeg.value = mode; return; }
    if (next === 'archive' && !cells.some((c) => c.cam?.playback)) { modeSeg.value = mode; toast(cells.some((c) => c.cam) ? 'Milestone does not allow you to play back the recordings of these cameras.' : 'There is no camera in this view yet.', { kind: 'bad' }); return; }
    wanted = mode = next;
    const large = big;
    if (next === 'archive') sel = -1; // nothing is selected there until a picture is pressed (owner)
    render();
    writeHash(); // after render: while the question of a reason is open the grid is Live, and so is the hash
    if (large !== null && cells[large]) enlarge(large);
  }
  async function snapshot(c) {
    const of = c?.same || c;
    const player = c?.own?.player || c?.player;
    const canvas = player?.canvas || of?.live?.el.querySelector('canvas');
    const has = player ? player.shownAt > 0 : of?.live?.info.picture;
    if (!canvas || !has || canvas.width < 32) { toast('There is no picture of this camera to save right now.', { kind: 'bad' }); return; }
    const at = player ? player.shownAt : Date.now();
    const d = new Date(at);
    const blob = await new Promise((done) => canvas.toBlob(done, 'image/jpeg', 0.92));
    if (!blob) { toast('The browser could not make a file of this picture.', { kind: 'bad' }); return; }
    const name = `${c.cam.name.replace(/[\\/:*?"<>|]+/g, '_').trim() || 'camera'}_${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}_${two(d.getHours())}-${two(d.getMinutes())}-${two(d.getSeconds())}.jpg`;
    const url = URL.createObjectURL(blob);
    const a = h('a', { href: url, download: name, hidden: true });
    document.body.append(a);
    a.click();
    setTimeout(() => { a.remove(); URL.revokeObjectURL(url); }, 2000);
    toast(`Saved as ${name}`);
    post('viewing/snapshot', { camera: c.cam.id, ...(player ? { time: at } : {}) }).catch(() => {});
  }

  // ---------- keys

  function onKey(e) {
    if (dead || el.hidden || document.querySelector('dialog[open]')) return;
    // Alt+A: the alarms over the tree, and back (also from a field: Alt with a letter types nothing; AltGr is Ctrl+Alt and is left).
    if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && (e.key || '').toLowerCase() === 'a' && !e.target.closest?.('[role="menu"]')) {
      e.preventDefault();
      if (side.classList.contains('alarms') && !side.hidden) sideTo('cameras', { back: true }); else sideTo('alarms', { keys: true });
      return;
    }
    if (e.target.closest?.('input, textarea, select, [contenteditable], [role="menu"], .vw-when, .gt')) return;
    if (tabs.key(e)) { e.preventDefault(); return; }
    if (e.key === 'Escape' && tabs.running) { tabs.stop(); return; }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') { e.preventDefault(); if (side.hidden) fold(false); if (alarms.inSight) alarms.focus(); else search.querySelector('input')?.focus(); return; }
    if (e.key === 'Escape' && selected()?.zoom?.z > 1) { selected().zoom.reset(); return; }
    if (e.key === 'Escape' && big !== null) { enlarge(null); return; }
    if (e.key.toLowerCase() === 'h' && !e.ctrlKey && !e.altKey && !e.metaKey && e.target.closest?.('.vw-cell') && !e.target.closest('button')) { const c = cells[Number(e.target.closest('.vw-cell').dataset.cell)]; if (c && !c.hot && fillSpots(c.cam?.id)) { e.preventDefault(); render(); cells[c.index]?.box.focus({ preventScroll: true }); } return; }
    if (e.key === 'Enter' && e.target.closest?.('.vw-cell') && !e.target.closest('button')) { const i = Number(e.target.closest('.vw-cell').dataset.cell); enlarge(big === i ? null : i); return; }
    if (e.key.toLowerCase() === 'l' && !e.ctrlKey && !e.altKey && !e.metaKey && shown && !tab.hidden) { e.preventDefault(); setMode(mode === 'live' ? 'archive' : 'live'); return; }
    if (mode !== 'archive' || !session) return;
    const acts = {
      ' ': () => togglePlay(),
      ArrowLeft: () => (e.ctrlKey ? sequence(-1) : e.shiftKey ? jump(JUMPS[1], -1) : step(-1)),
      ArrowRight: () => (e.ctrlKey ? sequence(1) : e.shiftKey ? jump(JUMPS[1], 1) : step(1)),
      '+': () => setSpeed(SPEEDS[Math.min(SPEEDS.length - 1, SPEEDS.indexOf(speed) + 1)]),
      '=': () => setSpeed(SPEEDS[Math.min(SPEEDS.length - 1, SPEEDS.indexOf(speed) + 1)]),
      '-': () => setSpeed(SPEEDS[Math.max(0, SPEEDS.indexOf(speed) - 1)]),
      i: () => mark('from'),
      I: () => mark('from'),
      o: () => mark('to'),
      O: () => mark('to'),
      b: () => addBookmark(),
      B: () => addBookmark(),
      Home: () => sequence(1, 0),
      End: () => toLatest(),
    };
    const act = (e.ctrlKey || e.altKey || e.metaKey) && e.key.length === 1 ? null : acts[e.key];
    if (!act || (e.key === ' ' && e.target.closest?.('button'))) return;
    e.preventDefault();
    act();
  }
  document.addEventListener('keydown', onKey);

  // ---------- links

  function writeHash() {
    if (dead) return;
    const w = whatOf(shown);
    const what = typeof w === 'string' ? w : '';
    const time = mode === 'archive' && what ? `/archive${session ? `/${Math.round(session.now())}` : ''}` : '';
    const hash = `#viewing${what ? `/${what}` : ''}${time}`;
    hashAt = performance.now();
    if (what) keep(lastKey(), what);
    if (location.hash === hash) return;
    // A forum is read like pages, and its links lead away from it: into and out of its places the browser's Back works.
    const was = /^#viewing\/(.+)$/.exec(location.hash)?.[1] || '';
    const step = was && what && (was.startsWith('forum/') || what.startsWith('forum/')) && was !== what && !was.startsWith(`${what}/`);
    history[step ? 'pushState' : 'replaceState'](null, '', hash);
  }

  function openTarget(text, quiet = false) {
    const [kind, id, wants, at] = String(text || '').split('/');
    // An alarm, or the panel of the alarms: beside the grid, which stays as it is, in its mode and with its time.
    if (kind === 'alarm' || kind === 'alarms') {
      if (kind === 'alarms') { sideTo('alarms', { quiet: true }); alarms.focus(); } else if (id && !quiet) alarms.open(id);
      if (!applied) apply(tabs.active ? tabs.active.shown ?? null : null); // a link of an alarm opened the mode: the grid shows its tab
      return undefined;
    }
    if (kind === 'bookmark') {
      if (!applied) apply(tabs.active ? tabs.active.shown ?? null : null);
      openBookmarkLink(id || '', wants === 'xview' ? at || '' : '');
      return undefined;
    }
    linkNo++;
    endSearch();
    mode = wanted = wants === 'archive' ? 'archive' : 'live';
    if (wanted === 'live') forgetReason();
    // Only a time recordings can be of (the bounds of the service): the timeline of a time no date can be never comes to its end.
    startAt = playable(at);
    picked = [];
    if (kind === 'alarmstats') return show(statsShown());
    if (kind === 'dashboard' && /^[0-9a-f-]{36}$/i.test(id || '')) return show(dashShown(id.toLowerCase()));
    if (kind === 'alarmview' && /^[0-9a-f-]{36}$/i.test(id || '')) return show(alarmViewShown(id.toLowerCase()));
    if (kind === 'forum') { const next = forumOfLink(id, wants, at); if (next) return show(next); }
    if (kind === 'map' && /^[0-9a-f-]{36}$/i.test(id || '')) {
      // `map/<id>/<x>,<y>,<zoom>`: the place a link opens it at (whether it lies on the map is checked when the map is read).
      return show(mapTabShown(id.toLowerCase(), startOf(wants)));
    }
    if (kind === 'cam') {
      const asked = (id || '').split(',').map((x) => x.toLowerCase()).filter((x, i, all) => x && all.indexOf(x) === i);
      const mine = asked.filter((x) => cams.has(x));
      const ids = mine.slice(0, MOST);
      picked = ids;
      // What a link names and the grid does not show is said: more cameras than a grid holds, cameras that are gone or not this user's to see.
      const left = [mine.length > MOST ? `A grid shows at most ${MOST} cameras: ${plural(mine.length - MOST, 'camera')} of this link ${mine.length - MOST === 1 ? 'is' : 'are'} left out.` : '', asked.length > mine.length ? `${plural(asked.length - mine.length, 'camera')} of this link ${asked.length - mine.length === 1 ? 'is' : 'are'} not shown: not yours to see, or gone.` : ''].filter(Boolean).join(' ');
      if (left && !quiet) toast(left, { kind: 'warn' }); // what the browser kept from last time is no link somebody followed
      if (ids.length) return show(camsShown(ids, `c:${ids[0]}@all`, Math.max(0, mine.length - MOST)));
    }
    // A link to what is gone, or not this user's to see, says so; the open tab stays.
    const opens = (key, what) => { if (shownOfKey(key)) { openKey(key); return true; } if (!quiet) toast(`The ${what} of this link is not yours to see, or gone.`, { kind: 'warn' }); return false; };
    if (kind === 'group' && id && opens(id === 'all' ? 'all' : `g:${id}`, 'camera group')) return undefined;
    // An own view of an earlier version: they are gone.
    if (kind === 'view' && id && !quiet) toast('The view of this link is gone.', { kind: 'warn' });
    if (kind === 'xview' && id) {
      if (xgroups === null) {
        pendingX = { id, quiet };
        if (!applied) apply(tabs.active ? tabs.active.shown ?? null : null); // not left at "Reading the cameras" until the views are read
        return undefined;
      }
      if (opens(`xv:${id}`, 'view')) return undefined;
    }
    // Nothing (else) to show: the open tab stays as it is.
    return apply(tabs.active ? tabs.active.shown ?? null : null);
  }
  const playable = (time) => (Number(time) >= 946684800000 && Number(time) <= Date.now() + 86400000 ? Number(time) : 0);
  let linkNo = 0; // of the link or pick last followed: a bookmark read for an older one opens nothing
  /**
   * A link to a bookmark (`bookmark/<id>`, `bookmark/<id>/xview/<view>`): its camera in the Archive at its moment, or the view with
   * its camera's cell chosen. The view is opened only when it holds that camera; nothing is shown before the service
   * has said that the user may see the bookmark.
   */
  async function openBookmarkLink(id, viewId) {
    const mine = ++linkNo;
    let b;
    try { b = await readBookmark(id); } catch (e) { if (!dead && mine === linkNo) toast(e.message, { kind: 'warn' }); return; }
    if (viewId && xgroups === null) { try { await loadX(); } catch { /* the view is not to be had: said below */ } }
    if (dead || mine !== linkNo) return;
    const cam = cams.get(camOf(b.camera).id);
    if (!cam) { toast('The camera of this bookmark is not shown: it is switched off, or gone.', { kind: 'warn' }); return; }
    if (!cam.playback) toast('Milestone does not allow you to play back the recordings of this camera.', { kind: 'warn' });
    let next = null;
    if (viewId) {
      const view = xfind(viewId)?.v;
      next = holds(view, b.camera) ? shownOfKey(`xv:${viewId}`) : null;
      // Recordings are played for the first cameras of a large view only.
      const unplayed = next && [...new Set(next.cells.filter(Boolean))].indexOf(cam.id) >= playMost;
      if (unplayed) next = null;
      if (!next) toast(unplayed ? 'The view of this link has too many cameras to play this one: it is shown alone.' : 'The view of this link does not have the camera of this bookmark, is gone, or is not yours to see: the camera is shown alone.', { kind: 'warn' });
    }
    endSearch();
    picked = next ? [] : [cam.id];
    mode = wanted = 'archive';
    startAt = playable(b.at);
    show(next || camsShown([cam.id], `c:${cam.id}@all`));
    const cell = cells.find((c) => c.cam?.id === cam.id);
    if (cell) select(cell.index);
    if (session) hopped = { s: session, at: b.at }; // the jump buttons go on from it
  }
  let pendingX = null;
  let loaded = false; // the cameras were read (there may be none)

  // ---------- reading

  (async () => {
    fill(grid, h('ak-empty', { kind: 'loading', heading: 'Reading the cameras' }));
    for (let wait = 5000; !loaded; wait = Math.min(wait * 2, 60000)) {
      try {
        // Milestone refuses the list to who has no role at all: they see no camera.
        const c = await get('viewing/cameras').catch((e) => { if (e.status !== 403) throw e; return { cameras: [], groups: [] }; });
        if (dead) return;
        cams = new Map(c.cameras.map((x) => [x.id, x]));
        tab.hidden = !configure && !c.cameras.some((x) => x.playback); // Live is all there is for this user: nothing to switch
        playMost = Number(c.limits?.cells) || playMost;
        groups = c.groups;
        loaded = true;
      } catch (e) {
        if (dead) return;
        fill(grid, h('ak-empty', { kind: 'error', heading: 'The cameras could not be read', text: e.message }));
        await new Promise((again) => { xTimer = setTimeout(again, wait); }); // a screen nobody sits at comes back by itself
        if (dead) return;
      }
    }
    // The tabs of last time, as far as what they show is still there; a link goes into them as a pick does.
    if (tabs.restore()) {
      const gone = [];
      for (const t of tabs.all()) { const r = resolve(t.what); if (r === null) gone.push(t); else if (r) t.shown = r.kind === 'forum' && t.title ? { ...r, title: t.title } : r; }
      tabs.forget(gone);
      tabs.paint();
      if (target) openTarget(target); else apply(tabs.active?.shown ?? null);
    } else if (/^alarms?(\/|$)/.test(target)) { openTarget(kept(lastKey()) || '', true); openTarget(target); } // the grid shows what it showed last, beside the alarm
    else openTarget(target || kept(lastKey()) || '', !target);
    readStates();
    if (wallLater) { const w = wallLater; wallLater = null; wallWord(w); }
    const xviewsRead = () => {
      // Tabs of views could be worked out only now.
      const waiting = tabs.all().filter((t) => !t.shown && typeof t.what === 'string' && t.what.startsWith('xview/'));
      const gone = waiting.filter((t) => { const r = resolve(t.what); if (r) t.shown = r; return !r; });
      const was = tabs.active;
      tabs.forget(gone);
      if (pendingX) { const { id, quiet } = pendingX; const next = shownOfKey(`xv:${id}`); pendingX = null; if (next) return show(next); if (!quiet) toast('The view of this link is not yours to see, or gone.', { kind: 'warn' }); } // a link asked for it
      // The open tab was worked out, or another one became the open tab: the grid shows it.
      if (tabs.active !== was || (waiting.includes(was) && was.shown)) return apply(tabs.active?.shown ?? null);
      return paintTree();
    };
    // Only a refusal or "not there" says the views are not to be had: else the tabs of them wait, and they are asked for again.
    let xwait = 15000;
    const readX = () => get('viewing/xprotect').then((x) => { if (dead) return; xerror = ''; xgroups = x.groups; xviewsRead(); }, (e) => {
      if (dead) return;
      if (e.status === 403 || e.status === 404) { xerror = e.status === 403 ? 'Milestone does not let you read the views.' : e.message; xgroups = []; xviewsRead(); xgroups = null; return; }
      xerror = e.message;
      paintTree();
      xTimer = setTimeout(readX, xwait);
      xwait = Math.min(xwait * 2, 300000);
    });
    readX();
    readDashes().catch(() => { /* no rows of dashboards: their tabs and cells read each one by itself */ });
    readPlans().catch(() => { /* no rows of maps: their tabs read each one by itself */ });
    readWalls().catch(() => { /* no rows of alarm views: an open one reads itself */ });
    listsNext = performance.now() + LISTS_PAUSE;
    listsTimer = setInterval(readLists, LISTS_EVERY);
  })();

  // ---------- the lists of the tree, read again
  // Milestone announces no view or folder that is made, renamed or deleted elsewhere (6.18), so the tree asks by itself:
  // when the window is come back to (from the Smart Client, say) and every five minutes in sight. Open tabs stay as they are.
  const LISTS_EVERY = 300000;
  const LISTS_PAUSE = 10000; // not more often, however often the window is come back to
  const LISTS_REST = 20; // and after a reading at least this many times as long as it took: a big system is asked less often
  let listsTimer = null;
  let listsNext = 0; // not before this moment; Infinity while a reading runs
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  // The dashboards this user sees: their rows, and the names of their tabs.
  const readDashes = () => get('viewing/dashboards').then((r) => {
    if (dead) return;
    const next = (r.items || []).map((d) => ({ ...d, id: String(d.id).toLowerCase() }));
    if (same(next, dashes)) return;
    dashes = next;
    let renamed = false;
    for (const t of tabs.all()) if (t.shown?.kind === 'dashboard') { const d = dashes.find((x) => x.id === t.shown.dash); if (d && d.name !== t.shown.title) { t.shown.title = d.name; renamed = true; } }
    if (renamed) { tabs.paint(); tabs.save(); }
    paintTree();
  });
  // The alarm views this user sees: their rows, and the names of their tabs.
  const readWalls = () => get('viewing/alarmviews').then((r) => {
    if (dead) return;
    const next = (r.items || []).map((v) => ({ id: String(v.id).toLowerCase(), name: v.name }));
    if (same(next, walls)) return;
    walls = next;
    let renamed = false;
    for (const t of tabs.all()) if (t.shown?.kind === 'alarmview') { const v = walls.find((x) => x.id === t.shown.alarmview); if (v && v.name !== t.shown.title) { t.shown.title = v.name; renamed = true; } }
    if (renamed) { tabs.paint(); tabs.save(); }
    paintTree();
  });
  // The maps this user sees: their rows, and the names of their tabs.
  const readPlans = () => get('viewing/maps').then((r) => {
    if (dead) return;
    const next = (r.items || []).map((m) => ({ ...m, id: String(m.id).toLowerCase() }));
    if (same(next, plans)) return;
    plans = next;
    let renamed = false;
    for (const t of tabs.all()) if (t.shown?.kind === 'map') { const m = plans.find((x) => x.id === t.shown.map); if (m && m.name !== t.shown.title) { t.shown.title = m.name; renamed = true; } }
    if (renamed) { tabs.paint(); tabs.save(); }
    paintTree();
  });
  let listsRun = null; // the reading that runs
  /** Reads the lists now; fails when one of them could not be read, after the others were. */
  function readNow(views = true) {
    const at = performance.now();
    listsNext = Infinity;
    const begun = xreads;
    const x = views && get('viewing/xprotect').then((r) => { if (dead || begun !== xreads || same(r.groups, xgroups)) return; takeX(r); paintTree(); });
    listsRun = Promise.allSettled([x, readDashes(), readWalls(), readPlans()]).then((reads) => {
      const now = performance.now();
      listsNext = now + Math.max(LISTS_PAUSE, (now - at) * LISTS_REST);
      listsRun = null;
      const failed = reads.find((r) => r.status === 'rejected');
      if (failed) throw failed.reason;
    });
    return listsRun;
  }
  function readLists() {
    if (dead || !loaded || document.hidden || performance.now() < listsNext) return;
    if (document.querySelector('dialog[open], body > [role="menu"]')) return; // not under an open dialog or menu
    readNow(!!xgroups).catch(() => { /* what was read stays; asked again in a while */ });
  }
  // "Sync views" of the smart bar: at once, whatever the rest. A reading that runs may have begun before the change looked for: after it.
  let syncing = null;
  const sync = () => (syncing ??= (async () => {
    if (!loaded) throw new Error('The cameras are still being read.');
    await listsRun?.catch(() => {});
    if (!dead) await readNow();
  })().finally(() => { syncing = null; }));
  window.addEventListener('focus', readLists);

  // The forums: their rows follow what is new in them. Who read none had no socket that tells of a new one.
  if (!forumList().length) readForums();
  const offForums = onForums((what) => { if (!dead && what.list) paintTree(); });
  // A reply that waits is not lost with its tab without a word: when the tab of its thread is closed, that is asked.
  let openTabs = new Set();
  const closed = new MutationObserver(() => {
    const now = new Set(tabs.all());
    for (const t of openTabs) {
      const s = now.has(t) ? null : t.shown;
      if (s?.kind !== 'forum' || !s.thread || !draftOf(s.thread) || [...now].some((o) => o.shown?.kind === 'forum' && o.shown.thread === s.thread)) continue;
      const { list, title } = draftOf(s.thread);
      confirmDialog(`The reply to “${title}” is not sent.`, { title: 'Discard your reply?', ok: 'Discard', cancel: 'Keep writing', danger: true }).then((drop) => {
        if (drop) dropDraft(s.thread);
        else if (!dead) openTarget(`forum/${list}/${s.thread}`);
      });
    }
    openTabs = now;
  });
  closed.observe(tabs.el, { childList: true, subtree: true });

  // ---------- how the cameras are
  // The Configuration rests while this mode shows, so the tree asks by itself: every 15 s while the tab is in
  // sight, two small requests that the service answers out of what it collects (no request to Milestone of their
  // own): whether that is current, and the cameras that are not online. The others of the tree are online, but
  // for those of a hardware that is switched off (the tree lists every enabled camera, also of such a hardware):
  // the hardware is read with the first reading and every five minutes, as often as the service reads it itself.
  const STATES_EVERY = 15000;
  let statesTimer = null;
  let statesAt = 0;
  let statesBusy = false;
  let notYet = 0; // readings in a row before the service had asked the recording servers
  async function readStates() {
    clearTimeout(statesTimer);
    if (dead) return;
    let wait = STATES_EVERY;
    if (!document.hidden && !statesBusy && cams.size) {
      statesBusy = true;
      statesAt = performance.now();
      try {
        const page = (n) => get(`status/devices?state=problem&sort=name&take=200&page=${n}`);
        const [sys, first] = await Promise.all([get('status/system'), page(0)]);
        if (dead) return;
        if (sys.ready && sys.sources?.inventory?.ok) {
          notYet = 0;
          const rows = [...first.rows];
          for (let n = 1; rows.length < first.total && n < 10; n++) rows.push(...(await page(n)).rows);
          if (dead) return;
          const whole = rows.length >= first.total; // else the rest is not known, rather than said to be online
          const said = new Map(rows.map((r) => [r.id.toLowerCase(), r]));
          const next = new Map();
          for (const id of cams.keys()) { const r = said.get(id); if (r) next.set(id, { state: r.state, reason: r.reason || '' }); else if (whole) next.set(id, { state: 'online', reason: '' }); }
          const changed = new Set([...cams.keys()].filter((id) => next.get(id)?.state !== states?.get(id)?.state || next.get(id)?.reason !== states?.get(id)?.reason));
          states = next;
          if (changed.size) { paintStates(changed); paintMarks(); }
        } else if (++notYet <= 5) wait = 3000; // the service begins to ask when somebody looks: soon it knows
      } catch { /* what was known stays; asked again in a while */ } finally { statesBusy = false; }
    }
    readAbout();
    if (!dead) statesTimer = setTimeout(readStates, wait);
  }
  const onVisible = () => { if (document.hidden) return; readRecording(); if (performance.now() - statesAt > 5000) readStates(); };
  document.addEventListener('visibilitychange', onVisible);

  return {
    el,
    open: (text) => { if (loaded) openTarget(text); else target = text; },
    wall: wallWord,
    sync,
    destroy() {
      dead = true;
      lockListOpen?.close();
      bookListOpen?.close();
      retrieveTimers.forEach(clearTimeout);
      clearTimeout(wallTimer);
      forgetReason(); // the next Viewing mode asks again
      closeReasonQuestions();
      clearTimeout(statesTimer);
      clearTimeout(recordTimer);
      clearTimeout(xTimer);
      clearInterval(listsTimer);
      window.removeEventListener('focus', readLists);
      offForums();
      closed.disconnect();
      document.removeEventListener('visibilitychange', onVisible);
      lapse.destroy();
      objects.destroy();
      exportsOf.destroy();
      alarms.destroy();
      stats.destroy();
      tabs.destroy();
      document.removeEventListener('keydown', onKey);
      undress();
      boxes.stop();
      endCells();
      centring.disconnect();
      el.remove();
    },
  };
}
