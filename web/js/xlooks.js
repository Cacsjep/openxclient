// How a data point looks on a dashboard and on a map: the looks a kind offers, the colours and drawings a lamp or an icon
// may have, what a widget draws and the fields its look has. The drawings of the icons are those of `mapicons.js`; the
// gauge is our own SVG, built element by element, so no text ever goes in as markup.
import { h } from './util.js';
import { mi } from './mapicons.js';
import { iconField } from './mapthings.js';
import { kindOf, numberWords, valueWords, shownName, sinceWords } from './xpoints.js';
import { rangeSays, nextRange, rangeAt, shareOf } from './xcheck.js';

const COLOURS = [['green', 'Green'], ['amber', 'Amber'], ['red', 'Red'], ['blue', 'Blue'], ['grey', 'Grey']];
/** The theme's variable for a colour as it is stored. */
export const colourVar = (c) => `var(--${{ green: 'green', amber: 'orange', red: 'red', blue: 'blue' }[c] || 'sec'})`;
/** The icons of a look "icon"; the names are what is stored and drawings of `mapicons.js`. */
export const LOOK_ICONS = [['lamp', 'Lamp'], ['door', 'Door'], ['lock', 'Lock'], ['bell', 'Bell'], ['power', 'Power'], ['shield', 'Shield'], ['person', 'Person'], ['car', 'Car'], ['barrier', 'Barrier'], ['alarm', 'Alarm'], ['fan', 'Fan'], ['flame', 'Flame'], ['thermometer', 'Thermometer'], ['drop', 'Drop'], ['gauge', 'Gauge']];
export const iconOf = (name) => (LOOK_ICONS.some(([v]) => v === name) ? name : 'lamp');

/** The looks a widget offers for a kind of data point; the first is what a new choice gets. */
const LOOKS = { number: [['number', 'Number'], ['gauge', 'Gauge'], ['bar', 'Bar']], switch: [['lamp', 'Lamp'], ['icon', 'Icon']], text: [['text', 'Text']] };
const WORDS = { number: 'Number', gauge: 'Gauge', bar: 'Bar', lamp: 'Lamp', icon: 'Icon', text: 'Text' };
const RANGES_AT_MOST = 4;
const LOOK_KEYS = ['look', 'least', 'most', 'ranges', 'onColour', 'offColour', 'onWord', 'offWord', 'icon'];

export const lookFits = (look, kind) => !!LOOKS[kind]?.some(([v]) => v === (look || 'number'));

/** Gives a widget the keys of one look and no others; the number is the look that is left out. */
export function setLook(w, look) {
  for (const k of LOOK_KEYS) delete w[k];
  if (look === 'number') return;
  w.look = look;
  if (look === 'gauge' || look === 'bar') Object.assign(w, { least: 0, most: 100, ranges: [] });
  if (look === 'lamp' || look === 'icon') Object.assign(w, { onColour: 'green', offColour: 'grey', onWord: 'On', offWord: 'Off' });
  if (look === 'icon') w.icon = 'lamp';
}

/** A widget chosen for a data point of another kind gets the first look of that kind. */
export const fitLook = (w, kind) => { if (LOOKS[kind] && !lookFits(w.look, kind)) setLook(w, LOOKS[kind][0][0]); };

/** Why the look of a widget, a map item or an overlay cannot be kept, or ''. */
export function lookProblem(w) {
  if (w.look === 'gauge' || w.look === 'bar') {
    if (![w.least, w.most].every(Number.isFinite)) return 'A gauge or bar needs a number for its start and its end.';
    if (w.least >= w.most) return 'The start of a gauge or bar is less than its end.';
  }
  const ranges = w.ranges || [];
  if (!ranges.every((r) => Number.isFinite(r.from))) return 'Each range needs the number it begins at.';
  return ranges.map((r) => rangeSays(w.least, w.most, r.from)).find(Boolean) || '';
}

// ---------- what a widget draws

const NS = 'http://www.w3.org/2000/svg';
const shape = (tag, attrs, text) => {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  if (text !== undefined) el.textContent = text;
  return el;
};
/** The ring of the gauge, in the units of its drawing: middle and radius; it goes 120 degrees to each side of the top. */
const [MID_X, MID_Y, RING] = [85, 80, 73];
const SWEEP = 120;
const onRing = (deg, r = RING) => [MID_X + r * Math.sin((deg * Math.PI) / 180), MID_Y - r * Math.cos((deg * Math.PI) / 180)].map((n) => n.toFixed(2));
const arc = (from, to, attrs) => shape('path', { d: `M ${onRing(from).join(' ')} A ${RING} ${RING} 0 ${to - from > 180 ? 1 : 0} 1 ${onRing(to).join(' ')}`, ...attrs });

/** The parts of the scale of a gauge or bar: { from, to } as shares 0 to 1, each with its colour. */
function parts(w) {
  if (!(w.most - w.least > 0)) return { share: () => 0, list: [] };
  const share = (v) => shareOf(w.least, w.most, v);
  const ranges = (w.ranges || []).filter((r) => Number.isFinite(r.from)).sort((a, b) => a.from - b.from);
  const list = ranges.map((r, i) => ({ from: share(r.from), to: i + 1 < ranges.length ? share(ranges[i + 1].from) : 1, colour: colourVar(r.colour) })).filter((r) => r.to > r.from);
  return { share, list };
}

/** An end of a scale in words, with the decimals it has itself. */
const endWords = (v) => (Number.isFinite(v) ? numberWords(v) : '');

/**
 * A thin ring of the coloured ranges with a small pointer at the value, the number in the middle and the ends of the scale
 * under the ends of the ring. Without ranges the ring fills up to the value.
 */
function gauge(w, p) {
  const { share, list } = parts(w);
  const deg = (s) => -SWEEP + s * 2 * SWEEP;
  const none = unknown(p);
  const value = none ? DASH : numberWords(p.value, w.decimals || 0);
  const at = none ? 0 : share(p.value);
  const svg = shape('svg', { class: `dw-gauge${none ? ' dw-unknown' : ''}`, viewBox: '0 4 170 134', 'aria-hidden': 'true' });
  // A gap of two degrees between two ranges.
  const gap = (s) => (s > 0 && s < 1 ? 1 : 0);
  svg.append(...(list[0]?.from === 0 ? [] : [arc(-SWEEP, SWEEP, { class: 'dw-track' })]),
    ...list.map((r) => [deg(r.from) + gap(r.from), deg(r.to) - gap(r.to), r.colour]).filter(([a, b]) => b > a).map(([a, b, colour]) => arc(a, b, { stroke: colour })),
    ...(!list.length && at > 0 ? [arc(-SWEEP, deg(at), { stroke: 'var(--accent)' })] : []),
    ...(none ? [] : [shape('polygon', { points: [onRing(deg(at), 67), onRing(deg(at) - 5, 57), onRing(deg(at) + 5, 57)].join(' ') })]),
    shape('text', { x: MID_X, y: 84, class: 'dw-gval', 'font-size': Math.min(24, 170 / value.length).toFixed(1) }, value),
    ...(p.unit && !none ? [shape('text', { x: MID_X, y: 101, class: 'dw-gunit', 'font-size': 12 }, p.unit)] : []),
    ...[[w.least, -SWEEP], [w.most, SWEEP]].map(([v, a]) => shape('text', { x: onRing(a)[0], y: 133, class: 'dw-gend', 'font-size': 11 }, endWords(v))));
  return svg;
}

/** The figures of a value and its unit; `--n`: how many figures wide the line is, for the size of the number (app.css). */
function figures(w, p, least) {
  const none = unknown(p);
  const value = none ? DASH : numberWords(p.value, w.decimals || 0);
  const unit = none ? '' : p.unit;
  return h('div', { class: `dw-num${none ? ' dw-unknown' : ''}`, style: `--n:${Math.max(least, value.length + (unit ? (unit.length + 1) * 0.45 : 0))}` }, h('b', {}, value), unit ? h('small', {}, unit) : null);
}

/** The name and the number in one line, under it a thin line of the coloured ranges with a small mark at the value. */
function bar(w, p, name) {
  const { share, list } = parts(w);
  const at = unknown(p) ? 0 : share(p.value);
  const piece = (from, to, c) => h('i', { class: 'dw-range', style: `left:${from * 100}%;width:${(to - from) * 100}%;--c:${c}` });
  return h('div', { class: 'dw-line' },
    h('div', { class: 'dw-head' }, name, figures(w, p, 2)),
    h('div', { class: 'dw-bar' }, list.map((r) => piece(r.from, r.to, r.colour)), !list.length && at > 0 ? piece(0, at, 'var(--accent)') : null, unknown(p) ? null : h('i', { class: 'dw-at', style: `left:${at * 100}%` })));
}

/** A lamp or an icon in the colour of its state, with the word of it; of a value that is not known the off look, muted. */
function onOff(w, p) {
  const on = !unknown(p) && !!p.value;
  const c = colourVar(on ? w.onColour || 'green' : w.offColour || 'grey');
  const drawing = w.look === 'icon' ? mi(iconOf(w.icon), 'dw-pico') : h('span', { class: 'dw-lamp' });
  return h('div', { class: `dw-onoff${on ? ' on' : ''}${unknown(p) ? ' dw-unknown' : ''}`, style: `--lc:${c}` }, drawing, h('span', { class: 'dw-word-big' }, unknown(p) ? '—' : (on ? w.onWord : w.offWord) || (on ? 'On' : 'Off')));
}

/** What stands for a value of which nothing is known (a moment looked back at). */
const DASH = '—';
const unknown = (p) => p.state === 'unknown';

/** What a data point widget shows of the point `p`, under it the label. */
export function drawPoint(w, p) {
  const kind = kindOf(p);
  const look = w.look || 'number';
  const since = sinceWords(p);
  // Beside the name, so that nothing moves when a value gets old.
  const name = h('div', { class: 'dw-sub dw-name' }, w.label || shownName(p), since ? h('span', {}, ` · ${since}`) : null);
  // A kind without looks (an object, which a dashboard is not saved with) shows its words.
  if (!LOOKS[kind]) return [h('div', { class: 'dw-tval' }, valueWords(p)), name];
  if (!lookFits(look, kind)) return [h('div', { class: 'dw-sub dw-said' }, `The look “${WORDS[look] || look}” does not fit this data point.`)];
  if (p.state === 'waiting') return [h('div', { class: 'dw-tval dw-waiting' }, valueWords(p)), name];
  if (look === 'gauge') return [h('div', { class: 'dw-dial' }, name, gauge(w, p))];
  if (look === 'bar') return [bar(w, p, name)];
  if (look === 'lamp' || look === 'icon') return [onOff(w, p), name];
  if (look === 'text') return [h('div', { class: `dw-tval${unknown(p) ? ' dw-unknown' : ''}` }, valueWords(p)), name];
  return [figures(w, p, 2), name];
}

// ---------- a number on a map item or an overlay

/** The colour of the range the number `p` is in ('' in none) and, of the look "bar", its thin bar (else null). */
export function valueLook(look, p) {
  if (kindOf(p) !== 'number' || p.state === 'waiting' || unknown(p)) return { colour: '', bar: null };
  const range = rangeAt(look.ranges, p.value);
  const colour = range ? colourVar(range.colour) : '';
  const bar = look.look === 'bar' ? h('i', { class: 'pt-bar' }, h('i', { style: `width:${shareOf(look.least, look.most, p.value) * 100}%;background:${colour || 'var(--accent)'}` })) : null;
  return { colour, bar };
}

// ---------- the fields of a look

const numberIn = (text) => { const t = String(text ?? '').trim().replace(',', '.'); return t ? Number(t) : NaN; };

function colourSelect(label, value, set) {
  const s = h('ak-select', { value, 'aria-label': label }, COLOURS.map(([v, t]) => h('option', { value: v }, t)));
  s.addEventListener('change', () => set(s.value));
  return s;
}
function input(label, value, set, more = {}) {
  const f = h('ak-field', { value: String(value ?? ''), 'aria-label': label, maxlength: '20', ...more });
  f.addEventListener('input', () => set(String(f.value ?? '')));
  return f;
}
/** A row of a few fields, each with the word before it that says what it is. */
const line = (...kids) => h('div', { class: 'dash-row' }, kids);

/**
 * Where the scale of a look starts and ends (`scaled`: a gauge or bar) and its coloured ranges. `draw` draws the fields anew.
 * Without a scale no empty list of ranges is left behind: the service answers none.
 */
function scaleRows(w, scaled, changed, draw) {
  const froms = [];
  // Also after a change of the start or end, which moves what lies within the scale.
  const mark = () => froms.forEach((f, i) => { f.error = rangeSays(w.least, w.most, w.ranges[i].from); });
  const rows = scaled ? [line(h('span', {}, 'From'), input('Start of the scale', Number.isFinite(w.least) ? w.least : '', (v) => { w.least = numberIn(v); mark(); changed(); }), h('span', {}, 'to'), input('End of the scale', Number.isFinite(w.most) ? w.most : '', (v) => { w.most = numberIn(v); mark(); changed(); }))] : [];
  (w.ranges || []).forEach((r, i) => {
    froms.push(input(`Range ${i + 1} begins at`, Number.isFinite(r.from) ? r.from : '', (v) => { r.from = numberIn(v); mark(); changed(); }));
    rows.push(line(h('span', {}, 'From'), froms[i],
      colourSelect(`Colour of range ${i + 1}`, r.colour, (c) => { r.colour = c; changed(); }),
      h('button', { type: 'button', class: 'pill icon small', 'aria-label': `Remove range ${i + 1}`, 'data-tip': 'Remove', onclick: () => { w.ranges.splice(i, 1); if (!scaled && !w.ranges.length) delete w.ranges; changed(); draw(); } }, '×')));
  });
  mark();
  if ((w.ranges?.length || 0) < RANGES_AT_MOST) {
    rows.push(h('button', { type: 'button', class: 'pill small', onclick: () => {
      w.ranges ||= [];
      w.ranges.push({ from: nextRange(w.least, w.most, w.ranges, RANGES_AT_MOST), colour: ['green', 'amber', 'red', 'blue'][w.ranges.length] });
      changed();
      draw();
    } }, 'Add range'));
  }
  return rows;
}

/** The select "Look" of a data point widget and the fields of the chosen look. `changed()` after every change. */
export function lookFields(w, kind, changed) {
  const box = h('div', { class: 'dash-col dash-gap dash-looks' });
  const draw = () => {
    const look = w.look || 'number';
    const select = h('ak-select', { value: lookFits(look, kind) ? look : '', 'aria-label': 'Look', placeholder: 'Choose a look…' }, LOOKS[kind].map(([v, t]) => h('option', { value: v }, t)));
    select.addEventListener('change', () => { setLook(w, select.value); changed(); draw(); });
    const rows = [line(h('span', {}, 'Look'), select)];
    if (look === 'number' || look === 'gauge' || look === 'bar') {
      const decimals = h('ak-select', { value: String(w.decimals || 0), 'aria-label': 'Decimals' }, [0, 1, 2, 3].map((n) => h('option', { value: String(n) }, String(n))));
      decimals.addEventListener('change', () => { w.decimals = Number(decimals.value); changed(); });
      rows.push(line(h('span', {}, 'Decimals'), decimals));
    }
    if (look === 'gauge' || look === 'bar') rows.push(...scaleRows(w, true, changed, draw));
    if (look === 'lamp' || look === 'icon') {
      for (const [key, colour, word, label] of [['on', 'onColour', 'onWord', 'On'], ['off', 'offColour', 'offWord', 'Off']]) {
        rows.push(line(h('span', {}, label), input(`Word while ${key}`, w[word], (v) => { w[word] = v; changed(); }), colourSelect(`Colour while ${key}`, w[colour], (c) => { w[colour] = c; changed(); })));
      }
    }
    if (look === 'icon') rows.push(iconField(LOOK_ICONS, iconOf(w.icon), (v) => { w.icon = v; changed(); }));
    box.replaceChildren(...rows);
  };
  draw();
  return box;
}

/**
 * The fields of the look of a data point on a map item: for on/off the look badge (left out), lamp or icon and its colours;
 * for a number badge or bar, the scale of the bar and the coloured ranges of both; the icon of a badge or bar (or none) or of
 * the look icon; whether the name is shown. `words`: a lamp or an icon has words of its own for
 * on and off, over a live picture (overlays.js) and not on a map. `changed()` after every change.
 */
export function mapLookFields(item, kind, changed, { words = false } = {}) {
  const box = h('div', { class: 'mp-looks' });
  const drop = (...keys) => { for (const k of keys) delete item[k]; };
  // What the kind has no use for goes: a text is always a badge, a number a badge or a bar.
  if (kind !== 'switch') drop('onColour', 'offColour', 'onWord', 'offWord');
  if (item.look && (item.look === 'bar' ? kind !== 'number' : kind !== 'switch')) drop('look');
  if (item.look !== 'bar') drop('least', 'most');
  if (kind !== 'number') drop('ranges');
  const draw = () => {
    const look = item.look || 'badge';
    const rows = [];
    const lit = look === 'lamp' || look === 'icon';
    if (kind === 'number') {
      const seg = h('ak-seg', { value: look, label: 'Look' }, [['badge', 'Badge'], ['bar', 'Bar']].map(([v, t]) => h('option', { value: v }, t)));
      seg.addEventListener('change', (e) => {
        if (String(e.detail ?? seg.value) === 'bar') Object.assign(item, { look: 'bar', least: 0, most: 100, ranges: item.ranges || [] });
        else { drop('look', 'least', 'most'); if (!item.ranges?.length) drop('ranges'); }
        changed();
        draw();
      });
      rows.push(h('div', { class: 'mp-f' }, h('span', {}, 'Look'), seg), ...scaleRows(item, look === 'bar', changed, draw));
    }
    if (kind === 'switch') {
      const seg = h('ak-seg', { value: look, label: 'Look' }, [['badge', 'Badge'], ['lamp', 'Lamp'], ['icon', 'Icon']].map(([v, t]) => h('option', { value: v }, t)));
      seg.addEventListener('change', (e) => {
        const next = String(e.detail ?? seg.value);
        if (next === 'badge') for (const k of ['look', 'onColour', 'offColour', 'onWord', 'offWord']) delete item[k];
        else {
          item.look = next;
          item.onColour ||= 'green';
          item.offColour ||= 'grey';
          if (words) { item.onWord ||= 'On'; item.offWord ||= 'Off'; }
          if (next === 'icon') item.icon ||= 'lamp'; else delete item.icon;
        }
        changed();
        draw();
      });
      rows.push(h('div', { class: 'mp-f' }, h('span', {}, 'Look'), seg));
    }
    if (lit && words) {
      for (const [key, colour, word, label, first] of [['on', 'onColour', 'onWord', 'On', 'green'], ['off', 'offColour', 'offWord', 'Off', 'grey']]) {
        rows.push(line(h('span', {}, label), input(`Word while ${key}`, item[word] || label, (v) => { item[word] = v.trim() || label; changed(); }), colourSelect(`Colour while ${key}`, item[colour] || first, (c) => { item[colour] = c; changed(); })));
      }
    } else if (lit) {
      rows.push(line(h('span', {}, 'On'), colourSelect('Colour while on', item.onColour || 'green', (c) => { item.onColour = c; changed(); }),
        h('span', {}, 'Off'), colourSelect('Colour while off', item.offColour || 'grey', (c) => { item.offColour = c; changed(); })));
    }
    if (look === 'icon') rows.push(iconField(LOOK_ICONS, iconOf(item.icon), (v) => { item.icon = v; changed(); }));
    if (!lit) {
      rows.push(iconField([['none', 'None'], ...LOOK_ICONS], item.icon ? iconOf(item.icon) : 'none', (v) => { if (v === 'none') delete item.icon; else item.icon = v; changed(); }));
    }
    const named = h('ak-check', { checked: item.hideName ? null : true }, 'Show the name');
    named.addEventListener('change', () => { if (named.checked) delete item.hideName; else item.hideName = true; changed(); });
    rows.push(h('div', { class: 'mp-f' }, named));
    box.replaceChildren(...rows);
  };
  draw();
  return box;
}
