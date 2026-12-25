// What a metadata device recorded, on its page where a camera has its picture (devicepage.js): a line of where something was
// recorded, the packets newest first and the XML of the chosen one. The packets come 50 at a time from the service
// (metadata.rs); the filter and the search look through those that are loaded only. At the newest the list follows by itself.
//   recordedMetadata(id, main) → { el, stop() }; `main` is the page it is on, in the document already
import { h, fill, when, icon, bytes, labelled, toast, debounce, isoDay } from './util.js';
import { get } from './api.js';
import { rowKeys } from './ui.js';
import { EVERY, poll } from './status.js';

const HOUR = 3_600_000;
/** Longer XML is shown as it came: cut into lines and colours it would take the page long. */
const PRETTY_AT_MOST = 200_000;
const milliseconds = (t) => `${when(t, 'time')}.${String(new Date(t).getMilliseconds()).padStart(3, '0')}`;

/** The tags and texts of XML in one pass, whatever it holds: what does not end is one last piece. */
function pieces(xml) {
  const out = [];
  const past = (word, from) => { const to = xml.indexOf(word, from); return to < 0 ? xml.length : to + word.length; };
  for (let at = 0, to; at < xml.length; at = to) {
    if (xml[at] !== '<') to = past('<', at) - (xml.indexOf('<', at) < 0 ? 0 : 1);
    else if (xml.startsWith('<!--', at)) to = past('-->', at);
    else if (xml.startsWith('<![CDATA[', at)) to = past(']]>', at);
    else {
      let quote = '';
      for (to = at + 1; to < xml.length && (quote || xml[to] !== '>'); to++) {
        if (quote) quote = xml[to] === quote ? '' : quote;
        else if (xml[to] === '"' || xml[to] === "'") quote = xml[to];
      }
      to = Math.min(xml.length, to + 1);
    }
    const piece = xml.slice(at, to).trim();
    if (piece) out.push(piece);
  }
  return out;
}

/** XML with every element on a line of its own, indented; an element with nothing but a text in it stays on one line. */
function indented(xml) {
  if (xml.length > PRETTY_AT_MOST) return xml;
  const tokens = pieces(xml);
  const starts = (t) => /^<[^/!?]/.test(t) && !t.endsWith('/>');
  const ends = (t) => !!t?.startsWith('</');
  const lines = [];
  let depth = 0;
  for (let i = 0; i < tokens.length; i++) {
    const text = tokens[i];
    if (ends(text)) depth = Math.max(0, depth - 1);
    const pad = '  '.repeat(Math.min(depth, 40));
    if (!starts(text)) { lines.push(pad + text); continue; }
    const more = ends(tokens[i + 1]) ? 1 : tokens[i + 1] && !tokens[i + 1].startsWith('<') && ends(tokens[i + 2]) ? 2 : 0;
    lines.push(pad + tokens.slice(i, i + 1 + more).join(''));
    if (more) i += more;
    else depth++;
  }
  return lines.join('\n');
}

/** The text with tag names and values in their colours: nodes, never markup. */
function painted(text) {
  if (text.length > PRETTY_AT_MOST) return [text];
  const out = [];
  let at = 0;
  for (const m of text.matchAll(/(<[/?]?)([\w:.-]+)|"[^"<]*"/g)) {
    out.push(text.slice(at, m.index));
    if (m[2]) out.push(m[1], h('span', { class: 'md-t' }, m[2]));
    else out.push(h('span', { class: 'md-v' }, m[0]));
    at = m.index + m[0].length;
  }
  out.push(text.slice(at));
  return out;
}

const TONES = { Human: 'human', Vehicle: 'vehicle' };
const holds = (p) => {
  const tags = p.objects.map(([name, n]) => h('span', { class: `md-tag ${TONES[name] || ''}` }, n > 1 ? `${name} ×${n}` : name));
  if (p.event) tags.push(h('span', { class: 'md-tag event' }, 'Event'));
  return tags.length ? tags : h('span', { class: 'sec' }, 'No objects');
};

export function recordedMetadata(id, main) {
  const base = `devices/metadata/${encodeURIComponent(id)}`;
  let hours = 24;
  let line = null; // { begin, interval, recorded }
  let packets = [];
  let older = null;
  let chosen = null;
  let at = null; // the time asked for; null is the newest
  let only = false;
  let turn = 0; // an answer to an earlier question writes nothing
  let reading = false; // a question of read() is on its way
  let held = false; // a packet was picked or older ones were loaded: the list stays as it is until Newest

  const range = h('ak-seg', { value: '24', label: 'Range' }, h('option', { value: '24' }, '24 hours'), h('option', { value: '72' }, '3 days'));
  const newest = h('button', { class: 'pill small', type: 'button', onclick: () => read(null, true) }, 'Newest');
  const track = h('div', { class: 'md-line', role: 'slider', tabindex: '0', 'aria-label': 'Time', 'aria-valuemin': '0', 'aria-valuemax': '100' });
  const scale = h('div', { class: 'md-scale' });
  const lineError = h('p', { class: 'hint', hidden: true });
  const find = labelled(h('ak-field', { type: 'search', placeholder: 'Search in the XML…', class: 'grow' }), 'Search in the XML');
  const objects = h('button', { class: 'pill small chip', type: 'button', 'aria-pressed': 'false', onclick: () => { only = !only; objects.setAttribute('aria-pressed', String(only)); paintList(); } }, 'Only with objects');
  const list = h('div', { class: 'md-list' });
  const head = h('span', { class: 'grow sec mono' });
  const copy = navigator.clipboard ? h('button', { class: 'pill tiny', type: 'button', onclick: () => copyShown() }, 'Copy') : null;
  const large = h('button', { class: 'pill tiny', type: 'button', onclick: () => enlarge() }, 'Enlarge');
  const xml = h('pre', { class: 'md-xml', tabindex: '0', 'aria-label': 'XML of the packet' });
  const there = h('div', { class: 'md-there' }, h('div', {}, track, scale, lineError), h('div', { class: 'md-tools' }, find, objects), list, h('div', { class: 'md-packet' }, h('div', { class: 'md-head' }, head, copy, large), xml));
  const nothing = h('div', { class: 'md-none', hidden: true });
  const el = h('section', { class: 'md', 'aria-label': 'Recorded metadata' }, h('div', { class: 'md-tools' }, h('div', { class: 'cap grow' }, 'Recorded metadata'), range, newest), there, nothing);

  const copyShown = () => chosen && navigator.clipboard.writeText(indented(chosen.xml)).then(() => toast('Copied', { kind: 'ok' }), (e) => toast(e.message, { kind: 'bad' }));
  const title = (p) => `${when(p.time, 'date')}, ${milliseconds(p.time)}, ${bytes(p.size)}${p.cut ? ', only its begin is shown' : ''}`;

  function enlarge() {
    if (!chosen) return;
    const d = h('ak-dialog', { label: title(chosen), class: 'md-large' }, h('pre', { class: 'md-xml', tabindex: '0', 'aria-label': 'XML of the packet' }, painted(indented(chosen.xml))),
      navigator.clipboard ? h('button', { slot: 'foot', class: 'pill', type: 'button', onclick: copyShown }, 'Copy') : null, h('button', { slot: 'foot', class: 'pill primary', type: 'button', 'data-close': true }, 'Close'));
    d.addEventListener('close', (e) => { if (e.target === d) setTimeout(() => d.remove(), 400); });
    document.body.append(d);
    d.open();
  }

  const end = () => line.begin + hours * HOUR;
  function paintLine() {
    track.hidden = scale.hidden = !line;
    if (!line) return;
    const spans = [];
    const marks = line.recorded;
    for (let i = marks.indexOf('1'); i >= 0;) {
      const stop = marks.indexOf('0', i);
      const to = stop < 0 ? marks.length : stop;
      spans.push(h('i', { style: `left:${(i / marks.length) * 100}%;width:${((to - i) / marks.length) * 100}%` }));
      i = stop < 0 ? -1 : marks.indexOf('1', to);
    }
    const time = Math.min(end(), Math.max(line.begin, chosen?.time ?? at ?? end()));
    const share = ((time - line.begin) / (hours * HOUR)) * 100;
    fill(track, spans, h('b', { style: `left:${share}%` }));
    track.setAttribute('aria-valuenow', String(Math.round(share)));
    track.setAttribute('aria-valuetext', when(time, 'near'));
    fill(scale, [0, 1, 2, 3, 4].map((i) => h('span', {}, i === 4 ? 'Now' : when(line.begin + (hours * HOUR * i) / 4, hours > 24 ? 'short' : 'minute'))));
  }

  function choose(p) {
    chosen = p;
    head.textContent = p ? title(p) : '';
    fill(xml, p ? painted(indented(p.xml)) : null);
    xml.scrollTop = 0;
    large.disabled = !p;
    if (copy) copy.disabled = !p;
    for (const row of list.querySelectorAll('.md-row')) row.setAttribute('aria-current', String(row.packet === p));
    paintLine();
  }

  function paintList() {
    const word = find.value.trim().toLowerCase();
    const shown = packets.filter((p) => (!only || p.objects.length) && (!word || p.xml.toLowerCase().includes(word)));
    const filtered = only || !!word;
    let day = '';
    fill(list, shown.map((p) => {
      const of = isoDay(new Date(p.time));
      const caption = of === day ? null : h('div', { class: 'md-day sec' }, when(p.time, 'weekday'));
      day = of;
      return [caption, h('button', { class: 'md-row', type: 'button', prop: { packet: p }, onclick: () => { held = true; choose(p); } }, h('span', { class: 'mono' }, milliseconds(p.time)), h('span', { class: 'md-holds' }, holds(p)), h('span', { class: 'sec md-size' }, bytes(p.size)))];
    }), shown.length ? null : h('p', { class: 'hint center' }, filtered && packets.length ? 'No loaded packet matches.' : 'Nothing was recorded before this time in this range.'),
    filtered && older ? h('p', { class: 'hint center' }, 'Only the loaded packets are looked through.') : null,
    older ? h('button', { class: 'pill small md-more', type: 'button', onclick: more }, 'Load older') : null);
    if (!shown.includes(chosen)) choose(shown.find((p) => p.objects.length) || shown[0] || null);
    else choose(chosen);
  }

  const ask = (before) => get(`${base}/packets?hours=${hours}${before === null ? '' : `&before=${Math.round(before)}`}`);

  async function more(e) {
    const mine = turn;
    const button = e.currentTarget;
    button.disabled = true;
    try {
      const got = await ask(older);
      if (mine !== turn) return;
      held = true;
      packets = packets.concat(got.packets);
      older = got.older;
      const top = list.scrollTop;
      paintList();
      list.scrollTop = top;
    } catch (err) {
      if (mine !== turn) return;
      button.disabled = false;
      toast(err.message, { kind: 'bad' });
    }
  }

  /** The packets before a time (null: the newest), and with `fresh` where something was recorded too. */
  async function read(time, fresh = false) {
    const mine = ++turn;
    at = time;
    held = false;
    reading = true;
    if (fresh) {
      const got = await get(`${base}/recorded?hours=${hours}`).catch((e) => e);
      if (mine !== turn) return;
      line = got instanceof Error ? null : got;
      fill(lineError, got instanceof Error ? got.message : null);
      lineError.hidden = !!line;
      const none = !!line && !line.recorded.includes('1');
      there.hidden = none;
      nothing.hidden = !none;
      if (none) {
        reading = false;
        fill(nothing, h('b', {}, `Nothing was recorded in the last ${hours > 24 ? '3 days' : '24 hours'}.`), h('span', { class: 'sec' }, 'Recording has to be on for this device, and a rule has to record it.'));
        return;
      }
    }
    chosen = null;
    paintLine();
    fill(list, h('p', { class: 'hint center' }, 'Reading…'));
    try {
      const got = await ask(time);
      if (mine !== turn) return;
      [packets, older] = [got.packets, got.older];
      paintList();
      list.scrollTop = 0;
    } catch (e) {
      if (mine !== turn) return;
      [packets, older] = [[], null];
      choose(null);
      fill(list, h('p', { class: 'hint center' }, icon('warn'), ' ', e.message));
    }
    reading = false;
  }

  /**
   * The list follows what is recorded while it stands at the newest and nobody works in it: not after a packet was picked or
   * older ones were loaded (until Newest), and not while it is scrolled, searched, filtered or has the focus.
   */
  const following = () => at === null && !held && !reading && !there.hidden && list.scrollTop === 0 && !only && !find.value.trim() && !list.contains(document.activeElement);
  const follow = poll(main, async () => {
    if (!following()) return EVERY;
    const mine = turn;
    try {
      const got = await ask(null);
      if (mine !== turn || !following() || got.packets[0]?.time === packets[0]?.time) return EVERY;
      [packets, older] = [got.packets, got.older];
      paintList();
    } catch { /* what is shown stays; the next round asks again */ }
    return EVERY;
  });

  const later = debounce((time) => read(time), 250);
  const jump = (time) => { at = Math.min(end(), Math.max(line.begin, time)); chosen = null; paintLine(); later(at); };
  range.addEventListener('change', () => { hours = Number(range.value); read(null, true); });
  find.addEventListener('input', () => paintList());
  track.addEventListener('click', (e) => { const r = track.getBoundingClientRect(); jump(line.begin + ((e.clientX - r.left) / r.width) * hours * HOUR); });
  track.addEventListener('keydown', (e) => {
    const now = chosen?.time ?? at ?? end();
    const to = { ArrowLeft: now - (hours * HOUR) / 96, ArrowRight: now + (hours * HOUR) / 96, Home: line.begin, End: end() }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    jump(to);
  });
  rowKeys(list, '.md-row', { moved: (row) => { held = true; choose(row.packet); } });
  choose(null);
  read(null, true);
  return { el, stop: () => { turn++; later.cancel(); follow.stop(); } };
}
