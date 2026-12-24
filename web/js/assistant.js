// The talk with the assistant, shown in the smart bar (smartbar.js): the question, what was read for it, the
// answer's words (set by saytext.js), and the things of it: figures, and rows as in the bar, flat or in groups that
// open and close. Where the bar is wide enough the things of one turn stand beside the talk. The answer comes line by line
// from `POST /api/assistant/chat`. What the model asks the page to do ("open", "show") is done here, with what
// the smart bar and nav do already. A change the model proposes comes as a card the service made: only a press on its
// button has the service make it (`assistant/proposals/<id>/apply`).
// The talk lives in this module only: never stored. It lasts while the bar is open (smartbar.js forgets it at its close), until
// it is cleared, the person signs out, another signs in or the page is loaded anew. All that comes from a model is text
// (h()), never HTML, a link or a picture.
//
//   ask(text, host)     asks, or asks on; false while an answer is still coming
//   talking()           whether there is a talk
//   working()           whether an answer is still coming
//   talkNode()          what shows it
//   talkRows(look, row, chosen, side)  fills the things of the answers (cards, figures, rows); answers { items, rows, first, split }
//   turnTo(node), stepTurn(way), turnSeen(box)  which turn's things stand beside the talk
//   thingNamed(chip)    what a name in an answer opens
//   attachTalk(host)    the bar that shows the talk now
//   forgetTalk()        ends it, a running answer too
//   readEntries()       reads the entries this person may use; offeredEntries(), chosenEntry(), chooseEntry(id)
//
// `host` is the bar: { alive(), changed(), grew(), focus(), reread(), look(kind, id), mode(), shown(), inMode(target), syncViews() }.
import { h, svg, keep, kept, toast } from './util.js';
import { get, del, stream } from './api.js';
import { devicesChanged } from './devadmin.js';
import { S, onReset } from './state.js';
import { go, view } from './nav.js';
import { client, setClient, setTheme } from './client.js';
import { build, chips, parse, splitter } from './saytext.js';

export const AI = svg('M12 2l2.2 6.3L20.5 10.5l-6.3 2.2L12 19l-2.2-6.3L3.5 10.5l6.3-2.2zM19 15l.9 2.1L22 18l-2.1.9L19 21l-.9-2.1L16 18l2.1-.9z');
const OUTSIDE = svg('M14,3V5H17.59L7.76,14.83L9.17,16.24L19,6.41V10H21V3M19,19H5V5H12V3H5C3.89,3 3,3.9 3,5V19A2,2 0 0,0 5,21H19A2,2 0 0,0 21,19V12H19V19Z');
const MARK = { run: '●', ok: '✓', no: '✕' };
const WORDS = { run: 'running', ok: 'done', no: 'failed' };
// What the service takes: 200 messages, and a body under its limit of 2 MB.
const MOST_MESSAGES = 190;
const MOST_BYTES = 1500000;
// The service's caps of one call (assistant.rs).
const MOST_ROWS = 64;
const MOST_GROUPS = 12;
const TONES = ['good', 'warn', 'bad', 'info'];
const CARD_FOR = 600000; // the service keeps a proposal ten minutes
const EXPIRED = 'This card has expired. Nothing was changed by it.';
const MOST_TURNS = 100; // shown; what is sent is measured by the two above
// What stays of a tool's answer of an earlier turn: its start, with the first names and ids, which is what the model
// needs to know what "those" were. For more it asks the tool again.
const KEPT_OF_ANSWER = 4000;
const CUT = ' … [cut: an earlier answer, ask again for the rest]';

let talk = null; // { user, messages, notes, turns, node, at, stop, host, folds }; `at` is the turn read at, null the last

export const outsideMark = () => h('span', { class: 'sb-out', role: 'img', 'aria-label': 'Outside this computer', 'data-tip': 'Outside this computer', prop: { innerHTML: OUTSIDE } });

// ---------- the entries this person may use, and the one chosen (kept in this browser for each user)

let entries = null; // { user, list: [{ id, name, outside }] }
let reading = null;
let epoch = 0;
onReset(() => { epoch++; entries = null; reading = null; });
const pickKey = () => `oxc.assistant.entry.${String(S.user || '').toLowerCase()}`;

/** Reads them again; what was read stays when that fails. */
export function readEntries() {
  const who = S.user;
  const mine = epoch;
  const job = get('assistant/entries')
    .then((list) => {
      if (mine !== epoch || S.user !== who) return;
      entries = { user: who, list: Array.isArray(list) ? list : [] };
      S.assistant = entries.list.length > 0; // the list says it sooner than the session, which is asked once a minute
    }, () => {})
    .finally(() => { if (reading === job) reading = null; });
  reading = job;
  return job;
}
export const offeredEntries = () => (entries && entries.user === S.user ? entries.list : []);
/** The one chosen, or the first when that is offered no longer. */
export function chosenEntry() {
  const list = offeredEntries();
  const id = kept(pickKey());
  return list.find((e) => e.id === id) || list[0] || null;
}
export const chooseEntry = (id) => keep(pickKey(), id);

/** Another user's talk is forgotten here, should no sign-out have done it. */
export const talking = () => {
  if (talk && talk.user !== S.user) forgetTalk();
  return !!talk;
};
export const talkNode = () => talk.node;
export const working = () => !!talk?.stop;
export function attachTalk(host) { if (talking()) talk.host = host; }

export function forgetTalk() {
  talk?.stop?.abort();
  for (const turn of talk?.turns || []) for (const c of turn.cards.values()) clearTimeout(c.timer);
  talk = null;
}
onReset(forgetTalk);

/**
 * Makes the talk fit into a request: the tool answers of earlier turns (all of `messages` but the new question) are cut,
 * then the oldest questions are let go, each with its answer and tool messages.
 */
function fitting(messages) {
  const size = (list) => new Blob([JSON.stringify(list)]).size;
  // Half of a surrogate pair left at the end would make the request unreadable for the service.
  const start = (text) => text.slice(0, KEPT_OF_ANSWER).replace(/[\uD800-\uDBFF]$/, '');
  let list = messages.map((m) => (m.role === 'tool' && m.content.length > KEPT_OF_ANSWER + CUT.length ? { ...m, content: start(m.content) + CUT } : m));
  while (list.length > MOST_MESSAGES || size(list) > MOST_BYTES) {
    const next = list.findIndex((m, i) => i > 0 && m.role === 'user');
    if (next < 0) break;
    list = list.slice(next);
  }
  return list;
}

export function ask(text, host) {
  talking();
  talk ??= { user: S.user, messages: [], notes: [], turns: [], node: h('div', { class: 'sb-talk', 'aria-live': 'polite' }), at: null, stop: null, host, folds: 0 };
  talk.host = host;
  if (talk.stop) return false;
  const mine = talk;
  // `slot` is where the things of the turn stand while they are not beside the talk.
  const slot = h('div');
  const wait = h('div', { class: 'sb-step sb-wait' }, dots(), h('span', null, 'Thinking'));
  const turn = { node: h('div', { class: 'sb-turn' }, h('div', { class: 'sb-q' }, text), slot), slot, wait, running: true, things: h('div', { class: 'sb-things' }), figures: null, cards: new Map(), groups: [], names: new Map(), named: '', say: null, steps: new Map(), dropped: new Set() };
  mine.at = null;
  // What became of cards since the last question, said by the page so that the model knows: our own words and counts only.
  const notes = mine.notes.splice(0);
  const sent = fitting([...mine.messages, ...[...notes, text].map((content) => ({ role: 'user', content }))]);
  let added = null;
  let ended = false;
  const stop = new AbortController();
  mine.stop = stop;
  mine.turns.push(turn);
  mine.node.append(turn.node);
  while (mine.turns.length > MOST_TURNS) mine.turns.shift().node.remove();
  // For another user or after the talk was forgotten (Clear, a closed bar) nothing is written any more.
  const late = () => talk !== mine || S.user !== mine.user;

  // Words, steps and errors stand above the things of the turn.
  const put = (el) => { closeSay(turn); turn.node.insertBefore(el, slot); return el; };
  const failed = (why) => put(h('p', { class: 'sb-why' }, why));
  const take = (line) => {
    if (typeof line.say === 'string') {
      const piece = turn.say ? line.say : line.say.replace(/^\s+/, '');
      if (!piece) return;
      sayMore(turn, piece);
      mine.host.grew();
    } else if (line.step) {
      paintStep(turn, line.step, put);
      mine.host.grew();
    } else if (line.page) {
      const { tool, args } = line.page;
      if (tool === 'page_rows_show' || tool === 'page_figures_show') {
        closeSay(turn);
        // The things say it: the grey line of this call would say it twice.
        const last = [...turn.steps].filter(([, s]) => s.state === 'run').pop();
        if (last) { last[1].el.remove(); turn.steps.delete(last[0]); turn.dropped.add(last[0]); }
        if (tool === 'page_figures_show') showFigures(turn, args);
        else addRows(mine, turn, args);
      } else {
        // Whoever closed the bar went on to something else: the page is not taken from under them.
        try {
          if (!mine.host.alive()) throw new Error('The smart bar was closed.');
          act(String(tool), args || {}, mine.host);
        } catch (e) { paintStep(turn, { id: `page-${turn.steps.size}`, says: 'Not done by this page', state: 'no', why: e.message }, put); }
      }
      mine.host.changed();
    } else if (line.card) {
      showCard(mine, turn, line.card);
      mine.host.changed();
    } else if (Array.isArray(line.messages)) {
      added = line.messages;
    } else if (line.end) {
      ended = true;
      closeSay(turn);
      const by = String(line.end.by || '');
      if (by) turn.node.append(h('div', { class: 'sb-by' }, by, line.end.outside ? outsideMark() : null));
    } else if (typeof line.error === 'string') {
      ended = true;
      failed(line.error);
    }
  };

  const heard = (line) => {
    if (late() || !line || typeof line !== 'object') return;
    take(line);
    if (ended) turn.running = false;
    showWaiting(turn);
  };
  showWaiting(turn);

  // The list may still be on its way. Without it the kept pick is sent as it is: the service refuses what is not
  // offered, so that the words never go to another provider than the one chosen.
  const send = () => {
    if (late() || stop.signal.aborted) return undefined;
    const entry = offeredEntries().length ? chosenEntry().id : kept(pickKey());
    return stream('assistant/chat', entry ? { messages: sent, entry } : { messages: sent }, heard, stop.signal);
  };
  Promise.resolve(reading).then(send).then(
    () => { if (!late() && !ended) failed('The answer stopped before its end.'); },
    (e) => {
      if (late() || stop.signal.aborted) return;
      failed(e.message);
      // Perhaps the entry is not offered any more.
      if (e.status === 403) readEntries().then(() => { if (!late()) mine.host.changed(); });
    },
  ).finally(() => {
    closeSay(turn);
    turn.running = false;
    showWaiting(turn);
    if (talk !== mine) return;
    mine.stop = null;
    mine.node.setAttribute('aria-busy', 'false');
    // A turn that failed before it said what it added is not part of the talk: the next question stands for itself.
    if (added) mine.messages = [...sent, ...added];
    else mine.notes.unshift(...notes);
    for (const s of turn.steps.values()) if (s.state === 'run') { s.el.remove(); }
    for (const c of turn.cards.values()) drawCard(mine, turn, c); // its button works from now on
    if (!late()) mine.host.changed();
  });
  mine.host.changed();
  return true;
}

const dots = (label) => h('i', { class: 'sb-dots', role: label ? 'img' : null, 'aria-label': label, 'aria-hidden': label ? null : 'true' }, h('b'), h('b'), h('b'));

/** "Thinking" while the turn runs and neither words are coming nor a step says what is done. */
function showWaiting(turn) {
  const on = turn.running && !turn.say && ![...turn.steps.values()].some((s) => s.state === 'run');
  if (!on) turn.wait.remove();
  else if (turn.wait.nextSibling !== turn.slot) turn.node.insertBefore(turn.wait, turn.slot); // not moved while it stands there: the dots would start anew
}

/** One grey line per tool call: running, done, or failed with why. */
function paintStep(turn, step, put) {
  const id = String(step.id ?? '');
  if (turn.dropped.has(id)) return;
  let had = turn.steps.get(id);
  if (!had) { had = { el: put(h('div', { class: 'sb-step' })) }; turn.steps.set(id, had); }
  had.state = MARK[step.state] ? step.state : 'run';
  had.el.className = `sb-step is-${had.state}`;
  had.el.replaceChildren(had.state === 'run' ? dots(WORDS.run) : h('i', { role: 'img', 'aria-label': WORDS[had.state] }, MARK[had.state]), h('span', null, step.why ? `${step.says}: ${step.why}` : String(step.says ?? '')));
}

// ---------- the words of an answer

/**
 * More of the text being written. What is finished is set and not touched again; the rest stays plain text that only
 * grows, so nothing flickers and the reader's selection and place stay.
 */
function sayMore(turn, piece) {
  let say = turn.say;
  if (!say) {
    const tail = document.createTextNode('');
    const rest = h('p', { class: 'sy-tail' }, tail);
    say = turn.say = { el: h('div', { class: 'sy' }, rest), rest, tail, text: '', done: 0, finished: splitter() };
    turn.node.insertBefore(say.el, turn.slot);
  }
  say.text += piece;
  const to = say.finished(say.text);
  if (to > say.done) {
    const made = build(parse(say.text.slice(say.done, to)), h);
    say.rest.before(...made);
    say.done = to;
    say.tail.data = say.text.slice(to);
    nameChips(turn, made); // only what was just built: the rest has its chips
  } else say.tail.appendData(piece);
}

/** The text ends here: the rest of it is set too. */
function closeSay(turn) {
  const say = turn.say;
  if (!say) return;
  turn.say = null;
  const made = build(parse(say.text.slice(say.done)), h);
  say.rest.before(...made);
  say.rest.remove();
  nameChips(turn, made);
}

/** A name of a row of this turn, where it stands in the words, opens what the row opens. */
function nameChips(turn, parts = turn.node.querySelectorAll('.sy')) {
  // Longest first; a name of two rows says nothing about which one is meant.
  const names = [...turn.names].filter(([, x]) => x).map(([name]) => name).sort((a, b) => b.length - a.length);
  if (!names.length) return;
  for (const el of parts) {
    chips(el, names, (name) => h('span', { class: 'sy-chip', role: 'button', tabindex: '0', 'data-tip': `Open ${name}`, 'data-name': name }, name));
  }
}

export function thingNamed(chip) {
  const turn = talk?.turns.find((t) => t.node.contains(chip));
  return turn?.names.get(chip.dataset.name) || null;
}

// ---------- a card of proposed changes: every word of it is the service's

/** A card as the service sends it, again with the same id as it grows. It stands first among the things of its turn. */
function showCard(mine, turn, card) {
  if (typeof card.id !== 'string' || !Array.isArray(card.items)) return;
  let c = turn.cards.get(card.id);
  if (!c) {
    c = { id: card.id, state: 'open', results: new Map(), why: '', typed: {}, el: h('div', { class: 'sb-card', role: 'group' }), timer: 0 };
    turn.cards.set(card.id, c);
    turn.things.prepend(c.el);
  }
  c.card = card;
  c.until = Date.now() + CARD_FOR;
  expireLater(mine, turn, c);
  drawCard(mine, turn, c);
}

function expireLater(mine, turn, c) {
  clearTimeout(c.timer);
  c.timer = setTimeout(() => { if (c.state === 'open') { c.state = 'expired'; drawCard(mine, turn, c); } }, Math.max(0, c.until - Date.now()));
}

/** Whether everything a card asks the person to type is there. */
const typedAll = (c) => c.card.items.filter((x) => !x.cannot).every((x, i) => (x.asks || []).every((a) => c.typed[i]?.[a.key]));

/** "created" for a card that only makes new things, else "changed". */
const wordOf = (c) => (c.card.items.length && c.card.items.every((x) => x.new || x.cannot) && c.card.items.some((x) => x.new) ? 'created' : 'changed');

function drawCard(mine, turn, c) {
  const title = String(c.card.title ?? '');
  const can = c.card.items.filter((x) => !x.cannot);
  const not = c.card.items.filter((x) => x.cannot);
  const mark = (r) => (r ? h('i', { class: r.ok ? 'is-ok' : 'is-no', role: 'img', 'aria-label': r.ok ? 'done' : 'failed' }, r.ok ? MARK.ok : MARK.no) : null);
  const rows = can.map((x, i) => {
    const r = c.results.get(i);
    return h('div', { class: 'sb-change' },
      h('div', { class: 'sb-change-name' }, mark(r), String(x.name ?? '')),
      (x.changes || []).map((y) => h('div', null, x.new ? `${y.what}: ${y.after}` : `${y.what}: ${y.before || '(empty)'} → ${y.after || '(empty)'}`)),
      x.note ? h('div', null, x.note) : null,
      // What only the person knows (a password): typed here, sent with the press, never part of the talk.
      c.state === 'open' ? (x.asks || []).map((a) => h('label', { class: 'sb-ask' }, `${a.label} `, h('input', {
        type: 'password', autocomplete: 'new-password', maxlength: 200, value: c.typed[i]?.[a.key] || '',
        oninput: (e) => { (c.typed[i] ||= {})[a.key] = e.target.value; const b = c.el.querySelector('.sb-accept'); if (b) b.disabled = turn.running || !typedAll(c); },
      }))) : null,
      r && !r.ok ? h('div', { class: 'is-no' }, String(r.why ?? '')) : null);
  });
  const said = c.state === 'applying' ? `${wordOf(c) === 'created' ? 'Creating' : 'Changing'}… ${c.results.size} of ${can.length}`
    : c.state === 'done' ? `Done: ${c.end.done} ${wordOf(c)}, ${c.end.failed} failed`
      : c.state === 'dismissed' ? 'Dismissed. Nothing was changed.'
        : c.state === 'expired' ? EXPIRED : c.why;
  const open = c.state === 'open' && can.length > 0;
  const had = c.el.contains(document.activeElement);
  c.el.setAttribute('aria-label', title);
  c.el.replaceChildren(...[
    h('div', { class: 'cap' }, title),
    ...rows,
    not.length ? h('details', { open: c.el.querySelector('details')?.open ? true : null }, h('summary', null, `Cannot be ${wordOf(c)} (${not.length})`), not.map((x) => h('div', { class: 'sb-change' }, h('div', { class: 'sb-change-name' }, String(x.name ?? '')), h('div', null, String(x.cannot))))) : null,
    said ? h('div', { class: 'sb-card-say', role: 'status' }, said) : null,
    open ? h('div', { class: 'sb-card-acts' },
      // Off while the answer still runs: the card may grow.
      h('button', { class: 'pill primary sb-accept', type: 'button', disabled: turn.running || !typedAll(c) ? true : null, onclick: () => accept(mine, turn, c) }, title),
      h('button', { class: 'pill', type: 'button', disabled: turn.running ? true : null, onclick: () => dismiss(mine, turn, c) }, 'Dismiss')) : null,
  ].filter(Boolean));
  // A pressed button is gone: the keys stay in the bar.
  if (had && !c.el.contains(document.activeElement)) mine.host.focus();
}

function dismiss(mine, turn, c) {
  if (c.state !== 'open') return;
  c.state = 'dismissed';
  mine.notes.push(`[Note of the page: the person dismissed the card "${c.card.title}". Nothing was changed.]`);
  del(`assistant/proposals/${encodeURIComponent(c.id)}`).catch(() => { /* it expires by itself */ });
  drawCard(mine, turn, c);
}

/** The press on the button. The service goes on to the end also when the bar is closed meanwhile. */
async function accept(mine, turn, c) {
  if (c.state !== 'open' || turn.running || !typedAll(c)) return;
  const who = S.user;
  // Taken out of the page with the press: what was typed is sent once and kept nowhere.
  const typed = c.typed;
  c.typed = {};
  c.state = 'applying';
  c.why = '';
  c.results.clear();
  clearTimeout(c.timer);
  drawCard(mine, turn, c);
  const ids = c.card.items.filter((x) => !x.cannot).map((x) => x.id);
  try {
    await stream(`assistant/proposals/${encodeURIComponent(c.id)}/apply`, { typed }, (line) => {
      if (S.user !== who) return;
      if (line?.item) c.results.set(line.item.i, line.item);
      else if (line?.end) c.end = line.end;
      drawCard(mine, turn, c);
    });
    if (!c.end) throw new Error('The answer stopped before its end.');
    c.state = 'done';
  } catch (e) {
    if (e.status === 404) c.state = 'expired';
    else if (e.status === 403 || e.status === 429) { c.state = 'open'; c.why = e.message; } // nothing was taken: it can be pressed again
    else { c.state = 'broken'; c.why = `${e.message} Look in Activity for what was changed.`; }
  }
  if (S.user !== who) return;
  drawCard(mine, turn, c);
  // A card nobody sees any more (the bar closed, the talk cleared) says what became of the press in a toast.
  const unseen = talk !== mine || !mine.host.alive();
  if (c.state !== 'done') {
    if (c.state === 'open') expireLater(mine, turn, c); // refused: the card still runs out when it would have
    if (unseen) toast(`${c.card.title}: ${c.state === 'expired' ? EXPIRED : c.why}`, { kind: 'warn' });
    if (c.state !== 'broken') return;
  }
  if (c.end) {
    const result = `${c.end.done} ${wordOf(c)}, ${c.end.failed} failed`;
    mine.notes.push(`[Note of the page: the person accepted the card "${c.card.title}": ${result}.]`);
    if (unseen && c.state === 'done') toast(`${c.card.title}: ${result}`, { kind: c.end.failed ? 'warn' : 'ok' });
  }
  // The tree and the pages are read again, as after an edit of their own.
  await devicesChanged(ids).catch(() => {});
  if (S.user === who) mine.host.reread();
}

// ---------- the things of an answer: figures and rows

/** 2 to 6 figures, as tiles under a bar of their shares. */
function showFigures(turn, args) {
  const list = (Array.isArray(args?.figures) ? args.figures : []).slice(0, 6)
    .filter((f) => f && typeof f.label === 'string' && Number.isFinite(f.value))
    .map((f) => ({ label: f.label.slice(0, 40), value: f.value, tone: TONES.includes(f.tone) ? f.tone : null }));
  if (!list.length) return;
  const sum = list.reduce((n, f) => n + f.value, 0);
  const tone = (f) => (f.tone ? ` is-${f.tone}` : '');
  const bar = sum > 0 && Number.isFinite(sum) && list.every((f) => f.value >= 0)
    ? h('div', { class: 'sb-bar', 'aria-hidden': 'true' }, list.map((f) => h('span', { class: `sb-part${tone(f)}`, style: `flex:${f.value / sum} 1 0` })))
    : null;
  const title = typeof args.title === 'string' && args.title ? args.title.slice(0, 100) : null;
  const made = h('div', { class: 'sb-figures', role: 'group', 'aria-label': title || 'Figures' },
    title ? h('div', { class: 'cap' }, title) : null,
    bar,
    h('div', { class: 'sb-tiles' }, list.map((f) => h('div', { class: 'sb-tile' }, h('b', null, f.value.toLocaleString()), h('span', null, h('i', { class: `sb-part${tone(f)}` }), f.label)))));
  if (turn.figures) turn.figures.replaceWith(made);
  else turn.things.insertBefore(made, [...turn.things.children].find((el) => !el.classList.contains('sb-card')) || null);
  turn.figures = made;
}

/** The rows of one call: the flat ones, then the named groups. */
function addRows(mine, turn, args) {
  let room = MOST_ROWS;
  const add = (items, head) => {
    const refs = refsOf(items, room);
    room -= refs.length;
    const group = { refs, ...head, el: h('div', { class: 'sb-group', role: 'group', 'aria-label': head.title || 'Named in the answer' }), sig: null };
    turn.groups.push(group);
    turn.things.append(group.el);
  };
  if (Array.isArray(args?.items) && args.items.length) add(args.items, {});
  for (const g of (Array.isArray(args?.groups) ? args.groups : []).slice(0, MOST_GROUPS)) {
    if (!g || typeof g.title !== 'string' || !g.title) continue;
    add(g.rows, { id: `fold:${++mine.folds}`, title: g.title.slice(0, 100), note: typeof g.note === 'string' ? g.note.slice(0, 200) : '', open: g.open === true });
  }
}

/** "<kind>:<id>" or "<kind>:<id>|<note>". */
function refsOf(items, most) {
  return (Array.isArray(items) ? items : []).slice(0, most).map((text) => {
    const [ref, ...note] = String(text).split('|');
    const cut = ref.indexOf(':');
    return { kind: ref.slice(0, cut), id: ref.slice(cut + 1).trim(), note: note.join('|').trim().slice(0, 60) };
  }).filter((r) => r.kind && r.id);
}

// ---------- which turn's things stand beside the talk

const hasThings = (turn) => !!(turn.figures || turn.groups.length || turn.cards.size);
const turnAt = () => (talk.turns.includes(talk.at) ? talk.at : talk.turns[talk.turns.length - 1]);
/** The last one is kept as "the last", so that the next answer's things are shown when they come. */
const setTurn = (turn) => {
  const changed = turn !== turnAt();
  talk.at = turn === talk.turns[talk.turns.length - 1] ? null : turn;
  return changed;
};

/** The turn that was pressed; true when that is another one. */
export function turnTo(node) {
  const turn = talk?.turns.find((t) => t.node === node);
  return !!turn && setTurn(turn);
}

/** The next turn that has things, down (1) or up (-1); with `any` the next one at all. */
export function stepTurn(way, any = false) {
  if (!talk) return false;
  for (let i = talk.turns.indexOf(turnAt()) + way; talk.turns[i]; i += way) {
    if (any || hasThings(talk.turns[i])) return setTurn(talk.turns[i]);
  }
  return false;
}

/** After the text was scrolled: the turn a third down the box, or the last one at the end. */
export function turnSeen(box) {
  if (!talk) return false;
  const line = box.getBoundingClientRect().top + box.clientHeight / 3;
  const end = box.scrollTop + box.clientHeight >= box.scrollHeight - 2;
  const turn = end ? talk.turns[talk.turns.length - 1] : talk.turns.find((t) => t.node.getBoundingClientRect().bottom > line);
  return !!turn && setTurn(turn);
}

/**
 * Looks each named thing up (what the page does not know is left out) and puts its row under its answer, or with `side`
 * the things of the turn read at beside the talk (`split`). A list is built again only when it changed, so that a row
 * under the pointer stays. `items` and `rows` are those the keys move in; `first` is where the latest answer begins.
 */
export function talkRows(look, row, chosen, side) {
  const items = [];
  const rows = [];
  let first = -1;
  if (!talk) return { items, rows, first, split: false };
  const split = !!side && talk.turns.some(hasThings);
  const now = turnAt();
  // What stood beside the talk and is not of this turn goes: it is put back under its own turn below.
  if (side) for (const el of [...side.children]) if (!split || el !== now.things) el.remove();
  for (const turn of talk.turns) {
    const home = split && turn === now ? side : turn.slot;
    if (turn.things.parentNode !== home) home.append(turn.things);
    turn.things.hidden = split && turn !== now;
    turn.node.classList.toggle('is-at', split && turn === now && talk.turns.length > 1);
    const from = items.length;
    const names = new Map();
    for (const group of turn.groups) {
      const found = [];
      for (const r of group.refs) {
        const x = look(r.kind, r.id);
        if (!x) continue;
        const name = String(x.title || '');
        if (name.length > 1) names.set(name, names.has(name) && names.get(name)?.id !== x.id ? null : x);
        found.push({ ...x, sub: r.note || x.sub, fold: group.id });
      }
      const head = group.title ? { id: group.id, kind: 'fold', title: group.title, count: found.length, open: group.open, toggle: () => { group.open = !group.open; } } : null;
      const shown = head ? (group.open ? [head, ...found] : [head]) : found;
      const sig = JSON.stringify([group.open, found.length, shown.map((x) => [x.id, x.title, x.sub, x.state, chosen(x)])]);
      if (sig !== group.sig) {
        group.sig = sig;
        const made = shown.map(row);
        if (head && group.open && group.note) made.splice(1, 0, h('div', { class: 'sb-note' }, group.note));
        group.el.replaceChildren(...made);
      }
      if (split && turn !== now) {
        // Hidden in its turn: the numbers of an earlier painting would be taken for those of the rows shown.
        for (const el of group.el.querySelectorAll('.sb-row')) { el.removeAttribute('id'); delete el.dataset.i; }
        continue;
      }
      items.push(...shown);
      rows.push(...group.el.querySelectorAll('.sb-row'));
    }
    turn.names = names;
    const named = JSON.stringify([...names.keys()]);
    if (named !== turn.named) { turn.named = named; nameChips(turn); }
    if (turn === (split ? now : talk.turns[talk.turns.length - 1]) && items.length > from) {
      // The first thing to open, not the line of a group.
      const open = items.findIndex((x, i) => i >= from && x.kind !== 'fold');
      first = open < 0 ? from : open;
    }
  }
  return { items, rows, first, split };
}

// ---------- what the model asks the page to do: checked here again, and only showing things or settings of this browser

function idOf(v) {
  if (typeof v !== 'string' || !/^[0-9a-z-]{1,200}$/i.test(v)) throw new Error('That is not an id.');
  return v.toLowerCase();
}

function timeOf(v) {
  const at = typeof v === 'string' ? Date.parse(v) : NaN;
  if (!(at >= 946684800000)) throw new Error('That is not a time.');
  return Math.min(at, Date.now());
}

function onScreen(host) {
  const now = host.shown();
  if (!now) throw new Error('Nothing is shown in the Viewing mode.');
  return now.what;
}

function configure(kind, id, host) {
  if (kind === 'group') return go(`dg:cameras:${idOf(id)}`);
  if (kind === 'dashboard' || kind === 'map') {
    if (!S.admin) throw new Error('This page is for administrators.');
    return go(`${kind === 'map' ? 'map' : 'dash'}:${idOf(id)}`);
  }
  const x = typeof id === 'string' ? host.look(kind, id) : null;
  const run = kind === 'camera' ? x?.page : x?.run;
  if (!run) throw new Error('There is no such page here.');
  return run();
}

function act(tool, args, host) {
  // Without a time, Live or Archive stays as it is, as a pick in the smart bar does.
  const show = (target) => view(args.at ? `${target}/archive/${timeOf(args.at)}` : host.inMode(target));
  switch (tool) {
    case 'page_camera_open': {
      const ids = (Array.isArray(args.cameras) ? args.cameras : []).map(idOf);
      if (!ids.length || ids.length > 16) throw new Error('One to 16 cameras can be shown.');
      return show(`cam/${ids.join(',')}`);
    }
    case 'page_group_open': return show(`group/${args.group === 'all' ? 'all' : idOf(args.group)}`);
    case 'page_view_open': return show(`xview/${idOf(args.view)}`);
    case 'page_dashboard_open': return view(`dashboard/${idOf(args.dashboard)}`);
    case 'page_map_open': return view(`map/${idOf(args.map)}`);
    case 'page_alarms_open': return view('alarms');
    case 'page_alarm_open': return view(`alarm/${idOf(args.alarm)}`);
    case 'page_alarm_stats_open': return view('alarmstats');
    case 'page_config_open': return configure(args.kind, args.id, host);
    case 'page_live_show': return view(onScreen(host));
    case 'page_archive_goto': return view(`${onScreen(host)}/archive/${timeOf(args.at)}`);
    case 'page_theme_set':
      if (args.theme !== 'dark' && args.theme !== 'light') throw new Error('The theme is dark or light.');
      return setTheme(args.theme);
    case 'page_client_setting_set': {
      const key = String(args.setting);
      if (key === 'keys' || !Object.hasOwn(client, key)) throw new Error('There is no such setting.');
      const text = String(args.value).toLowerCase();
      const value = typeof client[key] !== 'boolean' ? text : text === 'true' || text === 'on' ? true : text === 'false' || text === 'off' ? false : null;
      setClient(key, value);
      if (client[key] !== value) throw new Error('This setting does not take that value.');
      return undefined;
    }
    case 'page_views_sync':
      if (host.mode() !== 'viewing') throw new Error('Views are read again in the Viewing mode only.');
      return host.syncViews();
    default: throw new Error('This page cannot do that.');
  }
}
