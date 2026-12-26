// Metadata search in the Archive (src/metasearch.rs; AGENTS.md 4.5.5): people, vehicles and faces the cameras recognised,
// drawn as bars on the timeline, with no list of results (owner's decision). The service sends every find of the time
// searched; kind, sureness and the filters (metafilters.js) choose among them here, so a change of those shows at once.
import { h, fill, svg, ic, toast, when, plural } from './util.js';
import { get, report, socketUrl } from './api.js';
import { openPopup } from '../kit/kit.js';
import { onReset, can } from './state.js';
import { heldReason } from './reasons.js';
import { go as goConfig } from './nav.js';
import { facts, filterRows, learn, passes, sent, together } from './metafilters.js';

/** A person with a magnifier. */
const SEARCH = svg('M10,4A4,4 0 0,1 14,8C14,8.9 13.7,9.7 13.2,10.4C12.4,10.7 11.6,11.2 11,11.9C10.7,12 10.3,12 10,12A4,4 0 0,1 6,8A4,4 0 0,1 10,4M2,20V18C2,15.9 5.3,14.1 9.5,14C9.2,14.8 9,15.6 9,16.5C9,17.8 9.4,19 10,20H2M15.5,12C18,12 20,14 20,16.5C20,17.4 19.8,18.2 19.3,18.9L22.4,22L21,23.4L17.9,20.3C17.2,20.8 16.4,21 15.5,21C13,21 11,19 11,16.5C11,14 13,12 15.5,12M15.5,14A2.5,2.5 0 0,0 13,16.5A2.5,2.5 0 0,0 15.5,19A2.5,2.5 0 0,0 18,16.5A2.5,2.5 0 0,0 15.5,14Z');
export const KINDS = [['person', 'People', 'Person'], ['vehicle', 'Vehicles', 'Vehicle'], ['face', 'Faces', 'Face'], ['place', 'Locations', 'Location']];
const GAP = 10000; // as in the service: the same object again within this is one find
const PICTURES = 40; // small pictures kept

// What was chosen last, until somebody else signs in.
const fresh = () => ({ kinds: new Set(['person']), sure: 50, by: new Map(), added: new Set() }); // `by`: as `passes` has it; `added`: the filters added to the form
let chosen = fresh();
const pictures = new Map(); // address → <img>
onReset(() => { chosen = fresh(); pictures.clear(); });

/** Adds a span to a list of spans kept in order, those that touch made one. */
export function addSpan(list, from, to) {
  const out = [];
  for (const [a, z] of [...list, [from, to]].sort((p, q) => p[0] - q[0])) {
    const last = out[out.length - 1];
    if (last && a <= last[1] + 1) last[1] = Math.max(last[1], z); else out.push([a, z]);
  }
  return out;
}

/** The longest part of a time that one of these lists of spans does not cover, or null. */
export function longestGap(lists, from, to) {
  let open = [];
  for (const list of lists) {
    let at = from;
    for (const [a, z] of list) {
      if (z <= at || a >= to) continue;
      if (a > at) open = addSpan(open, at, a);
      at = Math.max(at, z);
    }
    if (at < to) open = addSpan(open, at, to);
  }
  return open.reduce((best, s) => (!best || s[1] - s[0] > best[1] - best[0] ? s : best), null);
}

/** Puts a find among those of its camera: the same object next to it (the time was searched in two parts) is one with it. */
export function addFind(list, find) {
  const i = list.findIndex((f) => f.id === find.id && f.from <= find.to + GAP && find.from <= f.to + GAP);
  if (i < 0) { list.push(find); return; }
  const [old] = list.splice(i, 1);
  // The surer part says what it is, as in the service: but a position is the last word, and a person with a face is a person.
  const [a, b] = find.kind !== 'place' && (old.kind === 'place' || (find.sure ?? 0) > (old.sure ?? 0)) ? [find, old] : [old, find];
  const face = [a, b].some((f) => f.kind === 'person') && [a, b].some((f) => f.kind === 'face');
  const has = { ...together(a.has, b.has), ...(face ? { face: ['yes'] } : null) };
  // Once more: it may have closed the gap to another part.
  addFind(list, { ...a, kind: face ? 'person' : a.kind, from: Math.min(a.from, b.from), to: Math.max(a.to, b.to), has });
}

/** Whether a find is one of those chosen. One whose camera does not say how sure it is is not left out for that. */
export function fits(f, c = chosen) {
  // A person whose face was seen is a face too.
  return (c.kinds.has(f.kind) || (!!f.has.face && c.kinds.has('face'))) && (f.sure === null || Math.round(f.sure * 100) >= c.sure) && passes(f, c.by, c.kinds);
}

export const lengthOf = (ms) => { const s = Math.max(1, Math.round(ms / 1000)); return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}`; };

/** A small picture and, on it, the box of what was found (fractions of the picture), or none. */
export function framed(img, box) {
  const at = (v) => `${(v * 100).toFixed(2)}%`;
  const [l, t, r, b] = box || [];
  return [img, box ? h('i', { style: `left:${at(l)};top:${at(t)};width:${at(r - l)};height:${at(b - t)}` }) : null];
}

/**
 * The find to go to from `time`: the next one (1) or the one before (-1) of a list ordered by `at`; `hopped` is the one gone to
 * last, `playing` whether the time went on since. Says so when there is none, and answers nothing.
 */
export function nextFind(list, hopped, dir, time, playing) {
  // From the find gone to last to the one beside it, however close: two cameras see one person at the same moment.
  const i = hopped && time >= hopped.at - 300 && time - hopped.at < (playing ? 2000 : 300) ? list.indexOf(hopped) : -1;
  // While it plays on, what went by on the same camera was seen.
  const f = i >= 0 ? (dir > 0 && playing ? list.find((x, n) => n > i && (x.at > time || x.camera !== hopped.camera)) : list[i + dir]) : dir > 0 ? list.find((x) => x.at > time + 300) : list.findLast((x) => x.at < time - (playing ? 2000 : 300));
  if (!f) toast(dir > 0 ? 'There is no later find in the time searched.' : 'There is no earlier find in the time searched.', { kind: 'warn' });
  return f;
}

/** The card of a find under the pointer: its picture with the place of the object, what it is, when, what it has. */
export function findCard(f, camera) {
  const one = KINDS.find(([id]) => id === f.kind)?.[2] || '';
  const has = facts(f, chosen.by);
  const box = h('div', { class: 'ms-pic', hidden: true });
  const reason = heldReason();
  const url = `/api/archive/search/picture?camera=${encodeURIComponent(f.camera)}&time=${Math.round(f.at)}${reason ? `&reason=${encodeURIComponent(reason)}` : ''}`;
  const show = (img) => {
    fill(box, ...framed(img, f.box));
    box.hidden = false;
  };
  const had = pictures.get(url);
  if (had) show(had);
  // Not for every bar the pointer passes over.
  else setTimeout(() => {
    if (!box.isConnected) return;
    const img = h('img', { alt: '' });
    img.onload = () => { pictures.set(url, img); if (pictures.size > PICTURES) pictures.delete(pictures.keys().next().value); show(img); };
    img.src = url; // where there is no picture (a privacy mask, nothing recorded) the card has none
  }, 180);
  return h('div', { class: 'tl-card ms-find', role: 'tooltip' }, box,
    h('b', {}, f.sure === null ? one : `${one}, ${Math.round(f.sure * 100)} % sure`),
    h('div', { class: 'sec' }, [camera, when(f.from), lengthOf(f.to - f.from)].filter(Boolean).join(' · ')),
    has ? h('div', { class: 'sec' }, has) : null);
}

/** What a check found when no camera can be searched, all for one reason. */
const NOBODY = {
  none: 'None of these cameras has a metadata device.',
  off: 'The metadata devices of these cameras are disabled.',
  unrecorded: 'The metadata of these cameras is not recorded.',
  empty: 'No metadata was recorded in this time.',
  right: 'Milestone does not allow you to play the metadata of these cameras.',
};

/**
 * The search of the Archive. `cameras()` are the rows of the timeline (`{id, name}`), `goTo(ids, time)` selects a camera
 * and goes to a time, `changed()` is told when the jump buttons may mean something else. `button` and `stop` stand in the row of
 * the controls, `here` over the timeline; `of(line)` is called with the timeline of an Archive that opens, `follow()` with every frame.
 */
export function metadataSearch({ cameras, goTo, changed, starting = () => {} }) {
  let line = null;
  let on = false; // a search is shown
  let drew = false; // the timeline shows our finds: its one place for them is Object search's too (objectsearch.js)
  let job = null; // the one that runs: { ws, to, at: camera → searched down to, whole: camera → every find after this came }
  let searched = new Map(); // camera → spans searched
  let finds = new Map(); // camera → its finds
  let notes = new Map(); // camera → why (a part of) it was not searched
  let barred = new Set(); // the cameras of which there was nothing to search
  let seen = []; // the finds that fit, by time
  let objects = null; // camera and number of an object → its finds, made when the boxes ask
  let not = new Map(); // camera → { why, said, device }: what cannot be searched in the time shown, by the last check
  let checked = ''; // what that check was of
  let checkTimer = 0;
  let hopped = null; // the find gone to last
  let card = null; // the open card: { draw, reasons, close }
  let frame = 0;
  const low = (id) => String(id).toLowerCase();
  const rows = () => cameras().map((c) => ({ ...c, id: low(c.id) }));
  // Also where the role may not see when the camera recorded: the metadata has rights of its own.
  const playable = () => rows().map((c) => c.id);

  const word = h('span', { hidden: true });
  const button = h('button', { class: 'pill icon ms-open', type: 'button', hidden: true, 'aria-label': 'Metadata search', 'aria-haspopup': 'dialog', 'aria-expanded': 'false', 'data-tip': 'Metadata search', onclick: () => (card ? card.close() : open()), prop: { innerHTML: SEARCH } });
  button.append(word);
  const stop = h('button', { class: 'pill icon', type: 'button', hidden: true, onclick: () => (job ? ask() : end()), prop: { innerHTML: ic('close') } });
  const here = h('button', { class: 'ms-here', type: 'button', hidden: true, onclick: () => { const gap = gapNow(); if (gap) search(...gap); } }, 'Search here too');

  /** What is drawn: the finds that fit, and what was searched of each camera, with what is being searched now. */
  function paint() {
    objects = null;
    seen = on ? [...finds.values()].flat().filter((f) => fits(f)).sort((a, b) => a.at - b.at) : [];
    const spans = new Map(searched);
    if (job) for (const [id, at] of job.at) if (at < job.to) spans.set(id, addSpan(spans.get(id) || [], at, job.to));
    if (on || drew) line?.searched(on ? { spans, finds: seen, not: barred } : null);
    drew = on;
    const kinds = KINDS.filter(([id]) => chosen.kinds.has(id)).map(([, many]) => many);
    const text = !on ? '' : job ? 'Searching…' : seen.length ? kinds.join(', ') : 'Nothing found';
    // Short on the button: with every kind named it pushed the row of the controls into two.
    const short = text && !job && seen.length && kinds.length > 1 ? `${kinds[0]} +${kinds.length - 1}` : text;
    if (word.textContent !== short) word.textContent = short;
    word.hidden = !on;
    button.classList.toggle('icon', !on);
    button.classList.toggle('on', on);
    button.setAttribute('aria-label', text ? `Metadata search, ${text}` : 'Metadata search');
    stop.hidden = !on;
    const tip = job ? 'Stop the search' : 'End the search';
    stop.dataset.tip = tip;
    stop.setAttribute('aria-label', tip);
    changed();
  }
  const paintSoon = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; paint(); }); };

  function search(from, to) {
    halt(true);
    const ids = playable();
    if (!ids.length || !(to > from)) return;
    starting();
    on = true;
    const reason = heldReason();
    const ws = new WebSocket(socketUrl(`archive/search?cameras=${ids.join(',')}&from=${Math.ceil(from)}&to=${Math.floor(to)}${reason ? `&reason=${encodeURIComponent(reason)}` : ''}`));
    const mine = { ws, to, at: new Map(ids.map((id) => [id, to])), whole: new Map() };
    job = mine;
    let told = false;
    ws.onmessage = (e) => {
      if (job !== mine) return;
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      if (m.type === 'session') {
        if (m.state !== 'end') toast(m.text, { kind: 'warn' });
        halt();
        return;
      }
      const id = ids[m.camera];
      if (!id) return;
      if (m.type === 'finds') {
        if (!finds.has(id)) finds.set(id, []);
        let fresh = false;
        for (const f of m.finds) { addFind(finds.get(id), { ...f, find: true, camera: id }); fresh = learn(f) || fresh; }
        if (fresh) card?.learned();
      } else { mine.at.set(id, m.time); mine.whole.set(id, m.whole ?? m.time); }
      if (m.type === 'done') {
        // Nothing to search in this part, but there was in another: it is a camera that can be searched, and nothing went wrong.
        if (m.none && searched.has(id) && !barred.has(id)) { paintSoon(); return; }
        if (m.none) barred.add(id); else barred.delete(id);
        const why = m.said || (m.unnamed && !m.found ? 'It sends objects without saying what they are' : '');
        if (why) notes.set(id, why); else notes.delete(id);
        // What the card had not said already is said once, of the first camera it happens to.
        if (m.said && !not.has(id) && !told) { told = true; toast(`${rows().find((c) => c.id === id)?.name || 'A camera'}: ${m.said}`, { kind: 'warn' }); }
      }
      paintSoon();
    };
    ws.onclose = () => {
      if (job !== mine) return;
      report('socket', 'Metadata search: the connection broke');
      toast('The search was interrupted.', { kind: 'warn' });
      halt();
    };
    paint();
  }
  /** Stops the search: the service sends what it followed until then and says how far it came. */
  function ask() {
    const mine = job;
    try { mine.ws.send('stop'); } catch { /* not connected yet: ended below */ }
    setTimeout(() => { if (job === mine) halt(); }, mine.ws.readyState === 1 ? 2000 : 0);
  }
  /** Ends what runs; what was searched until then stays, as far as all was sent that was found there. */
  function halt(quiet = false) {
    if (!job) return;
    const was = job;
    job = null;
    for (const id of was.at.keys()) {
      const at = was.whole.get(id) ?? Infinity; // the connection broke before a word of how far it is
      const spans = searched.get(id) || [];
      // The way of a camera is cut elsewhere the next time: its pieces from a part that counts as not searched would stand twice.
      if (finds.has(id)) finds.set(id, finds.get(id).filter((f) => f.kind !== 'place' || f.to >= at || spans.some(([a, z]) => f.to >= a && f.from <= z)));
      if (at < was.to) searched.set(id, addSpan(spans, at, was.to));
    }
    try { was.ws.close(); } catch { /* closed already */ }
    if (quiet) return;
    // Nothing was searched at all: that is not "Nothing found".
    if (searched.size) paint(); else end();
  }
  /** Takes everything of the search away. */
  function end() {
    halt(true);
    const back = document.activeElement === stop;
    on = false;
    hopped = null;
    [searched, finds, notes, barred] = [new Map(), new Map(), new Map(), new Set()];
    pictures.clear();
    paint();
    if (back) button.focus();
  }

  /** The longest part of what the timeline shows that was not searched, when it is worth a button. */
  function gapNow() {
    if (!on || job || !line) return null;
    const { from, to, span } = line.range();
    const gap = longestGap(playable().map((id) => searched.get(id) || []), from, to);
    return gap && gap[1] - gap[0] > span * 0.12 ? gap : null;
  }

  // ---------- the card

  function open() {
    const flip = (id, b) => { if (!chosen.kinds.delete(id)) chosen.kinds.add(id); b.setAttribute('aria-pressed', String(chosen.kinds.has(id))); learned(); card?.draw(); paint(); };
    const start = h('button', { class: 'pill primary', type: 'button', onclick: () => { const { from, to } = line.range(); card.close(); end(); search(from, to); } });
    const filters = filterRows({ by: chosen.by, added: chosen.added, kinds: () => chosen.kinds, changed: () => { if (el.isConnected) stand(); paintSoon(); } });
    const chips = h('div', { class: 'chips' }, KINDS.map(([id, many]) => h('button', { class: 'pill small chip', type: 'button', 'data-kind': id, 'aria-pressed': String(chosen.kinds.has(id)), onclick: (e) => flip(id, e.currentTarget) }, many)));
    // What the cameras sent by now: its filters, and locations only where there are any.
    const learned = () => { filters.draw(); chips.querySelector('[data-kind="place"]').hidden = !sent('place') && !chosen.kinds.has('place'); stand(); };
    const sure = h('ak-slider', { label: 'The camera is at least this sure', min: '0', max: '95', step: '5', unit: '%', value: String(chosen.sure) });
    sure.addEventListener('input', (e) => { chosen.sure = Number(e.target.value); paintSoon(); }); // while it is dragged too
    const what = h('div', { class: 'ms-what' },
      chips, sure, filters.el, h('div', { class: 'ms-foot' }, start));
    const none = h('div', { class: 'ms-none', hidden: true });
    const warn = h('div', { class: 'ms-warn', hidden: true });
    const el = h('div', { class: 'ak-list ms', role: 'dialog', 'aria-label': 'Metadata search' },
      h('div', { class: 'ms-head' }, h('h2', {}, 'Metadata search'), h('button', { class: 'pill icon tiny', type: 'button', 'aria-label': 'Close', onclick: () => card.close(), prop: { innerHTML: ic('close') } })), warn, none, what);
    let unfolded = false;
    const draw = () => {
      start.disabled = !chosen.kinds.size;
      const { from, to } = line.range();
      const how = when(from, 'date') === when(to, 'date') ? 'minute' : 'short';
      const text = `Search ${when(from, how)} to ${when(to, how)}`;
      if (start.textContent === text) return false;
      start.textContent = text;
      return true;
    };
    const reasons = () => {
      const all = rows();
      const list = all.map((c) => ({ name: c.name, ...(not.get(c.id) || { said: notes.get(c.id) }) })).filter((c) => c.said);
      const nobody = all.length > 0 && all.every((c) => not.has(c.id));
      const whys = new Set([...not.values()].map((n) => n.why));
      what.hidden = nobody;
      none.hidden = !nobody;
      none.textContent = (whys.size === 1 && NOBODY[[...whys][0]]) || 'None of these cameras can be searched.';
      const devices = list.some((c) => c.device && can('metadata'));
      // None of them, for one reason: the sentence says it all, but for the way to the devices.
      warn.hidden = !list.length || (nobody && whys.size === 1 && !devices);
      const text = nobody ? 'Show the cameras' : list.length === not.size ? `${list.length} of ${plural(all.length, 'camera')} cannot be searched` : `${plural(list.length, 'camera')} not searched completely`;
      const rest = h('div', { class: 'ms-whys', hidden: !unfolded }, list.map((c) => h('div', { class: 'ms-why' }, h('b', {}, c.name), h('span', { class: 'sec' }, c.said),
        c.device && can('metadata') ? h('button', { class: 'pill tiny', type: 'button', onclick: () => { card.close(); goConfig(`status/dev:metadata:${c.device}`); } }, 'Open device') : null)));
      const head = h('button', { class: 'ms-warn-head', type: 'button', 'aria-expanded': String(unfolded), onclick: () => { unfolded = !unfolded; rest.hidden = !unfolded; head.setAttribute('aria-expanded', String(unfolded)); stand(); } },
        h('span', { prop: { innerHTML: ic('warn') } }), h('span', { class: 'grow' }, text), h('span', { class: 'ms-arrow', prop: { innerHTML: ic('next') } }));
      fill(warn, head, rest);
      stand();
    };
    // The card grew or shrank: the popup puts it on its button again.
    const stand = () => window.dispatchEvent(new Event('resize'));
    const gone = () => {
      if (!card) return;
      card = null;
      clearTimeout(checkTimer);
      button.setAttribute('aria-expanded', 'false');
      const back = el.contains(document.activeElement) || document.activeElement === document.body;
      el.remove();
      if (back) button.focus();
    };
    document.body.append(el);
    learned();
    draw();
    const hide = openPopup(el, button, { side: 'top', align: 'center', gap: 10, onClose: gone });
    // So does its button, when its words or the others of the row change.
    let stood = '';
    const follow = () => { const r = button.getBoundingClientRect(); const at = `${r.left} ${r.top}`; if (at === stood) return; stood = at; stand(); };
    card = { draw, learned, reasons, follow, close: () => { hide(); gone(); } };
    button.setAttribute('aria-expanded', 'true');
    reasons();
    (el.querySelector('.chip') || el).focus();
    checked = '';
    check();
  }

  /** Asks which cameras cannot be searched in the time shown. */
  async function check() {
    const { from, to } = line.range();
    const ids = rows().map((c) => c.id);
    const key = `${ids}|${Math.round(from / 60000)}|${Math.round(to / 60000)}`;
    if (key === checked || !ids.length) return;
    checked = key;
    let next = new Map(); // when it cannot be asked, the search itself says what fails
    try { next = new Map((await get(`archive/search/check?cameras=${ids.join(',')}&from=${Math.ceil(from)}&to=${Math.floor(to)}`)).not.map((n) => [low(n.camera), n])); } catch { /* as above */ }
    if (checked !== key) return;
    not = next;
    card?.reasons();
  }

  return {
    button, stop, here, end,
    get on() { return on; },
    get any() { return seen.length > 0; },
    /** The finds that fit of a camera whose best picture is within `near` ms of `time`, with their box (metaboxes.js). */
    landed(camera, time, near) {
      const id = low(camera);
      return seen.filter((f) => f.camera === id && f.box && Math.abs(f.at - time) <= near);
    },
    /** What an object in a picture (metaboxes.js) is for the search: its find, or the object where nothing was found of it, when that fits. */
    shows(camera, who, time) {
      if (!objects) {
        objects = new Map();
        for (const f of [...finds.values()].flat()) { const key = `${f.camera} ${f.id}`; if (!objects.has(key)) objects.set(key, []); objects.get(key).push(f); }
      }
      // The whole find knows more than the few seconds round the picture: a plate is read once.
      const f = objects.get(`${low(camera)} ${who.device}/${who.id}`)?.find((x) => time >= x.from - 2000 && time <= x.to + 2000);
      return fits(f || who) ? f || who : null;
    },
    /** To the next find (1) or the one before (-1); its camera is selected. `playing`: the time went on since the last jump. */
    hop(dir, time, playing) {
      const ids = new Set(playable());
      const list = seen.filter((f) => ids.has(f.camera));
      const f = nextFind(list, hopped, dir, time, playing);
      if (!f) return;
      hopped = f;
      goTo([f.camera], f.at);
    },
    follow() {
      if (!line) return;
      card?.follow();
      const gap = gapNow();
      here.hidden = !gap;
      if (gap) here.style.left = `${line.place((gap[0] + gap[1]) / 2, here.offsetWidth / 2)}px`;
      // The timeline went on under the open card: other cameras may be searchable there.
      if (card?.draw()) { clearTimeout(checkTimer); checkTimer = setTimeout(check, 800); }
    },
    /** The timeline of an Archive that opened, or null when it is left: what was searched is gone with it. */
    of(next) {
      card?.close();
      if (on) end();
      cancelAnimationFrame(frame);
      frame = 0;
      line = next;
      drew = false;
      not = new Map();
      checked = '';
      here.hidden = true;
      button.hidden = !next || !playable().length;
    },
  };
}
