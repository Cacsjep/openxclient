// The filters of the metadata search by what an object has (AGENTS.md 4.5.5, 6.13): colours, clothes, age, plate, speed, position
// and the rest of Milestone's document. src/metatraits.rs gives each find its traits by these names. The form stays lean (owner's
// decision): a kind shows three filters at most (`MAIN`), every other is added by hand.
import { h, ic } from './util.js';
import { onReset } from './state.js';

// The names are those of the service, the tones are for the eye; `what` has it: clothes, vehicles, hair.
const COLOURS = [['black', '#23252b', 'cvh'], ['gray', '#85898f', 'cvh'], ['white', '#eceef0', 'cvh'], ['beige', '#e6dcc0', 'cv'], ['blond', '#c9a15f', 'h'], ['brown', '#84592f', 'ch'], ['red', '#d8403a', 'cvh'], ['orange', '#f0902c', 'c'], ['yellow', '#f2d43a', 'cv'], ['green', '#3d9150', 'cv'], ['blue', '#2f6fd0', 'cv'], ['purple', '#8446a8', 'c'], ['pink', '#efa3b8', 'c']];
const PERSON = ['person'];
const HEAD = ['person', 'face'];
const CAR = ['vehicle'];
// Values as the document lists them, with its words; one it does not list is offered once a camera sent it.
const GRAIN = { purecolour: 'Solid colour', plaid: 'Plaid', stria: 'Striped', decal: 'Printed design' };
const WORN = { yes: 'Yes', no: 'No' };
const SEEN = { yes: 'Yes' }; // a camera says it or says nothing

/** [name, caption, kinds that have it, how it is chosen, more]: `c`, `v`, `h` colours, `pick` of values, `range` with a unit, `text` a part of it, `geo` round a place. */
const FILTERS = [
  ['upper', 'Upper clothing', PERSON, 'c'], ['lower', 'Lower clothing', PERSON, 'c'],
  ['gender', 'Gender', HEAD, 'pick', { male: 'Male', female: 'Female' }], ['age', 'Age', HEAD, 'range', 'years'], ['height', 'Height', PERSON, 'range', 'cm'], ['face', 'Face seen', PERSON, 'pick', SEEN],
  ['hair', 'Hair colour', HEAD, 'h'], ['hairLength', 'Hair length', HEAD, 'pick', { short: 'Short', medium: 'Medium', long: 'Long' }], ['beard', 'Beard', HEAD, 'pick', WORN], ['mustache', 'Mustache', HEAD, 'pick', WORN], ['sideburns', 'Sideburns', HEAD, 'pick', WORN],
  ['glasses', 'Glasses', HEAD, 'pick', WORN], ['hat', 'Hat', HEAD, 'pick', WORN], ['hatColor', 'Hat colour', HEAD, 'c'], ['helmet', 'Helmet', HEAD, 'pick', WORN], ['helmetColor', 'Helmet colour', HEAD, 'c'], ['mask', 'Mask', HEAD, 'pick', WORN], ['maskColor', 'Mask colour', HEAD, 'c'],
  ['upperType', 'Upper, sleeves', PERSON, 'pick', { longsleeve: 'Long sleeves', shortsleeve: 'Short sleeves' }], ['upperStyle', 'Upper, style', PERSON, 'pick', { jacket: 'Jacket', overcoat: 'Overcoat', sweater: 'Sweater', dress: 'Dress', tailor: 'Tailor' }], ['upperGrain', 'Upper, pattern', PERSON, 'pick', GRAIN],
  ['lowerType', 'Lower, kind', PERSON, 'pick', { trousers: 'Pants', shorts: 'Shorts', skirt: 'Skirt' }], ['lowerStyle', 'Lower, style', PERSON, 'pick', { jeans: 'Jeans', fornalpants: 'Dress pants' }], ['lowerGrain', 'Lower, pattern', PERSON, 'pick', GRAIN],
  ['shoes', 'Shoes', PERSON, 'pick', { sneakers: 'Sneakers', leathershoes: 'Leather shoes', sandal: 'Sandals', slipper: 'Slippers' }], ['shoesColor', 'Shoe colour', PERSON, 'c'],
  ['gloves', 'Gloves', PERSON, 'pick', WORN], ['glovesColor', 'Glove colour', PERSON, 'c'], ['scarf', 'Scarf', PERSON, 'pick', WORN], ['scarfColor', 'Scarf colour', PERSON, 'c'],
  ['bag', 'Bag', PERSON, 'pick', SEEN], ['bagType', 'Kind of bag', PERSON, 'pick', { backpack: 'Backpack', singleshoulderbag: 'Single shoulder bag' }], ['bagColor', 'Bag colour', PERSON, 'c'],
  ['plate', 'Licence plate', CAR, 'text'], ['type', 'Vehicle type', CAR, 'pick', { car: 'Car', truck: 'Truck', bus: 'Bus', motorcycle: 'Motorcycle', bicycle: 'Bicycle' }], ['color', 'Vehicle colour', CAR, 'v'], ['brand', 'Brand', CAR, 'text'], ['model', 'Model', CAR, 'text'], ['speed', 'Speed', CAR, 'range', 'km/h'],
  ['country', 'Plate, country', CAR, 'text'], ['issuer', 'Plate, issuer', CAR, 'text'], ['plateType', 'Plate, kind', CAR, 'pick', { normal: 'Standard', temporary: 'Temporary', police: 'Police', diplomat: 'Diplomatic' }],
  ['geo', 'Location', ['person', 'vehicle', 'face', 'place'], 'geo'],
];
// The filters a kind shows by itself.
const MAIN = { person: [], vehicle: ['plate', 'type', 'color'], face: [], place: ['geo'] };
const VALUES = 24; // offered of one filter besides those of the document
const PLACES = 64; // positions kept of one find
const STEP = 25; // metres: positions closer than this to one that was told are left out by the service

// How a value is compared; the ONVIF schema misspells one, and a camera may not.
const same = (v) => { const key = String(v).toLowerCase(); return key === 'formalpants' ? 'fornalpants' : key; };

// Kinds and values the document does not list that cameras sent so far, until somebody else signs in: name → its values.
const known = new Map();
// The names of all a find had, as `kind name`.
const had = new Set();
onReset(() => { known.clear(); had.clear(); });

/** Remembers what a find has and its values that are not offered yet. Says whether something is new. */
export function learn(f) {
  let fresh = false;
  const put = (key, value, text) => {
    if (!known.has(key)) known.set(key, new Map());
    const values = known.get(key);
    if (values.size < VALUES && !values.has(value)) { values.set(value, text); fresh = true; }
  };
  put('kind', f.kind, f.kind);
  for (const key of Object.keys(f.has)) if (!had.has(`${f.kind} ${key}`)) { had.add(`${f.kind} ${key}`); fresh = true; }
  for (const [key, , , how, words] of FILTERS) if (how === 'pick') for (const v of f.has[key] || []) if (!Object.hasOwn(words, same(v))) put(key, same(v), String(v));
  return fresh;
}
/** Whether a camera sent something of a kind. */
export const sent = (kind) => !!known.get('kind')?.has(kind);

/** Whether finds of a filter's chosen kinds came and none had it. Only a hint: nobody can say what a camera sends at other times. */
const unseen = (key, its, kinds) => { const of = its.filter((kind) => kinds.has(kind) && sent(kind)); return of.length > 0 && !of.some((kind) => had.has(`${kind} ${key}`)); };

const plain = (text) => String(text).toLowerCase().replace(/[\s·.-]/g, '');

function metres([a, b], [c, d]) {
  const r = Math.PI / 180;
  const q = Math.sin((c - a) * r / 2) ** 2 + Math.cos(a * r) * Math.cos(c * r) * Math.sin((d - b) * r / 2) ** 2;
  return 2 * 6371000 * Math.asin(Math.min(1, Math.sqrt(q)));
}

/**
 * Whether a find has what is chosen (`by`: name → a Set, { from, to }, a text or { at, radius }). What its camera did not say of
 * it, it has not. A filter counts while its row is shown: one of the `kinds` chosen has it.
 */
export function passes(f, by, kinds) {
  for (const [key, , its, how] of by.size ? FILTERS : []) {
    const want = by.get(key);
    if (want === undefined || !its.includes(f.kind) || !its.some((kind) => kinds.has(kind))) continue;
    const has = f.has[key] || [];
    const ok = how === 'range' ? has.length > 0 && has[1] >= (want.from ?? -Infinity) && has[0] <= (want.to ?? Infinity)
      : how === 'text' ? has.some((v) => plain(v).includes(plain(want)))
        : how === 'geo' ? has.some((p) => metres(p, want.at) <= want.radius + STEP)
          : has.some((v) => want.has(same(v)));
    if (!ok) return false;
  }
  return true;
}

/** What two parts of one object have together; `a` is the surer one. */
export function together(a, b) {
  const out = { ...b, ...a };
  for (const [key, , , how] of FILTERS) {
    if (!a[key] || !b[key] || how === 'pick') continue;
    out[key] = key === 'speed' ? [a[key], b[key]].sort((p, q) => q[0] - p[0])[0] // how fast it was at most
      : how === 'range' ? [Math.min(a[key][0], b[key][0]), Math.max(a[key][1], b[key][1])] : how === 'geo' ? [...a[key], ...b[key]].slice(0, PLACES) : [...new Set([...a[key], ...b[key]])];
  }
  return out;
}

const valueWord = (words, v) => (words && Object.hasOwn(words, same(v)) ? words[same(v)] : String(v));

/** What a find has, in words. What it has not ("no helmet") only where that is searched for. */
export function facts(f, by) {
  const out = [];
  for (const [key, caption, , how, more] of FILTERS) {
    const has = f.has[key];
    if (!has?.length) continue;
    if (how === 'range') out.push(`${caption} ${[...new Set(has)].join(' to ')} ${more}`);
    else if (how === 'geo') out.push(has[0].map((v) => v.toFixed(5)).join(', '));
    else if (how === 'pick' && has[0] === 'yes') out.push(caption);
    else if (how === 'pick' && has[0] === 'no') { if (by.get(key)?.has('no')) out.push(`No ${caption.toLowerCase()}`); }
    else out.push(`${caption} ${has.map((v) => valueWord(how === 'pick' ? more : null, v)).join(', ')}`);
  }
  return out.join(' · ');
}

/**
 * The filters as rows, and the buttons that add one and take all away. `by` and `added` (the names of those added) are changed in place and
 * `changed()` told; `kinds()` are the kinds chosen. `draw()` adds the values sent until now and
 * takes nothing away that is under the pointer or the keyboard.
 */
export function filterRows({ by, added, kinds, changed }) {
  const list = h('div', { class: 'ms-rows' });
  const offer = h('div', { class: 'chips ms-offer', role: 'group', 'aria-label': 'Filters to add', hidden: true });
  const open = (on) => { offer.hidden = !on; more.setAttribute('aria-expanded', String(on)); };
  const more = h('button', { class: 'pill tiny', type: 'button', 'aria-expanded': 'false', onclick: () => { open(offer.hidden); told(); } }, 'Add filter');
  const wipe = h('button', { class: 'pill tiny', type: 'button', onclick: () => clear() }, 'Clear the filters');
  const foot = h('div', { class: 'ms-more' }, more, wipe);
  const el = h('div', { class: 'ms-filters' }, list, foot, offer);
  const rows = new Map(); // name → { el, off, draw }
  let offered = ''; // the names in the list of those to add
  // One that is set stays when the kinds change, with the way to take it off.
  const put = (key, value) => { if (value === undefined) by.delete(key); else { by.set(key, value); added.add(key); } told(); };
  function feet() {
    wipe.hidden = !by.size;
    foot.hidden = more.hidden && wipe.hidden;
    el.hidden = list.hidden && foot.hidden;
  }
  const told = () => { feet(); changed(); };
  const main = (key) => [...kinds()].some((kind) => MAIN[kind]?.includes(key));
  const fitting = (its) => its.some((kind) => kinds().has(kind));
  function add(key) {
    added.add(key);
    open(false);
    draw();
    told();
    rows.get(key).el.querySelector('input, button')?.focus();
  }
  function remove(key) {
    by.delete(key);
    added.delete(key);
    rows.get(key).el.remove();
    rows.delete(key);
    draw();
    told();
    more.focus();
  }
  const toggle = (key, value, b) => {
    const set = new Set(by.get(key));
    if (!set.delete(value)) set.add(value);
    b.setAttribute('aria-pressed', String(set.has(value)));
    put(key, set.size ? set : undefined);
  };
  const pressed = (key, value) => String(!!by.get(key)?.has(value));
  const field = (placeholder, value, unit) => h('ak-field', { placeholder, value, unit, maxlength: 64 });

  const makers = {
    pick(key, caption, words) {
      const chips = h('div', { class: 'chips', role: 'group', 'aria-label': caption });
      const there = new Set();
      const draw = () => {
        for (const [value, text] of [...Object.entries(words), ...(known.get(key) || [])]) {
          if (there.has(value)) continue;
          there.add(value);
          const b = h('button', { class: 'pill small chip', type: 'button', 'aria-pressed': pressed(key, value), onclick: () => toggle(key, value, b) }, text);
          chips.append(b);
        }
      };
      return [chips, draw];
    },
    range(key, caption, unit) {
      const now = by.get(key) || {};
      const ends = ['from', 'to'].map((end) => {
        const f = field(`${caption} ${end}`, now[end] === undefined ? '' : String(now[end]), unit);
        f.addEventListener('input', () => {
          const text = f.value.trim().replace(',', '.');
          const n = Number(text);
          f.error = text && !Number.isFinite(n) ? 'Enter a number' : '';
          const next = { ...by.get(key) };
          if (text && Number.isFinite(n)) next[end] = n; else delete next[end];
          put(key, next.from === undefined && next.to === undefined ? undefined : next);
        });
        return f;
      });
      return [h('div', { class: 'ms-two' }, ends)];
    },
    text(key, caption) {
      const f = field(`${caption}, or a part of it`, by.get(key) || '');
      f.addEventListener('input', () => put(key, plain(f.value) ? f.value : undefined));
      return [f];
    },
    geo(key) {
      const now = by.get(key);
      const at = field('Latitude, longitude', now ? now.at.join(', ') : '');
      const round = field('Within', String(now?.radius ?? 100), 'm');
      const read = () => {
        const m = at.value.trim().match(/^(-?\d+(?:\.\d+)?)\s*[,; ]\s*(-?\d+(?:\.\d+)?)$/);
        const place = m && [Number(m[1]), Number(m[2])];
        const good = place && Math.abs(place[0]) <= 90 && Math.abs(place[1]) <= 180;
        const radius = Number(round.value.trim().replace(',', '.'));
        const wide = round.value.trim() !== '' && radius > 0 && Number.isFinite(radius);
        at.error = at.value.trim() && !good ? 'Enter it like 48.2, 16.4' : '';
        round.error = wide ? '' : 'Enter a number';
        put(key, good && wide ? { at: place, radius } : undefined);
      };
      at.addEventListener('input', read);
      round.addEventListener('input', read);
      return [h('div', { class: 'ms-two ms-geo' }, at, round)];
    },
  };
  const swatches = (key, caption, what) => h('div', { class: 'ms-colours', role: 'group', 'aria-label': caption }, COLOURS.filter(([, , of]) => of.includes(what)).map(([name, tone]) => {
    const b = h('button', { class: 'ms-colour', type: 'button', style: `--c:${tone}`, 'aria-label': name, 'data-tip': name, 'aria-pressed': pressed(key, name), onclick: () => toggle(key, name, b) });
    return b;
  }));

  function draw() {
    let before = null;
    const rest = [];
    for (const [key, caption, its, how, words] of FILTERS) {
      const there = fitting(its);
      const own = main(key);
      let row = rows.get(key);
      if (there && !own && !added.has(key)) rest.push([key, caption, its]);
      if (!row) {
        if (!there || !(own || added.has(key))) continue;
        const [control, redraw] = makers[how] ? makers[how](key, caption, words) : [swatches(key, caption, how)];
        const off = h('button', { class: 'pill icon tiny ms-off', type: 'button', 'aria-label': `Remove the filter ${caption}`, onclick: () => remove(key), prop: { innerHTML: ic('close') } });
        row = { el: h('div', { class: how === 'pick' ? 'ms-row ms-side' : 'ms-row' }, h('span', { class: 'cap' }, caption), control, off), off, draw: redraw };
        rows.set(key, row);
        if (before) before.after(row.el); else list.prepend(row.el);
      }
      row.draw?.();
      row.el.hidden = !there || !(own || added.has(key));
      row.off.hidden = own;
      before = row.el;
    }
    // Other ones only when a kind was chosen or a filter added or removed.
    const names = rest.map(([key]) => key).join();
    if (offered !== names) {
      offered = names;
      offer.replaceChildren(...rest.map(([key, caption]) => h('button', { class: 'pill small chip', type: 'button', onclick: () => add(key) }, caption)));
    }
    // Grayed, but to be used: the cameras may send it at another time.
    rest.forEach(([key, , its], i) => {
      const b = offer.children[i];
      const gray = unseen(key, its, kinds());
      b.classList.toggle('ms-unseen', gray);
      if (gray) b.dataset.tip = 'Nothing found so far has this'; else delete b.dataset.tip;
    });
    more.hidden = !rest.length;
    if (!rest.length) open(false);
    list.hidden = ![...rows.values()].some((row) => !row.el.hidden);
    feet();
  }
  /** Takes every filter away: the form is as lean as at first. */
  function clear() {
    by.clear();
    added.clear();
    rows.clear();
    list.replaceChildren();
    draw();
    told();
    (more.hidden ? list.querySelector('button, input') : more)?.focus();
  }
  draw();
  return { el, draw };
}
