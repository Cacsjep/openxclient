import { Base, define, sheet, esc, fire, uid } from '../core/dom.js';
import { get, watch } from '../core/http.js';
import { icon } from '../core/icons.js';

const styles = sheet(`
  :host { display: inline-flex; align-items: center; gap: 6px; min-width: 220px; font: inherit; color: var(--text); }
  :host([hidden]) { display: none; }
  * { box-sizing: border-box; }
  button, input, select { font: inherit; color: inherit; letter-spacing: inherit; }
  button { cursor: pointer; border: 0; background: none; padding: 0; }
  :focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  svg { flex: none; width: 20px; height: 20px; }
  .spin { animation: turn 0.8s linear infinite; }
  @keyframes turn { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spin { animation-duration: 2.4s; } }
  /* A step of the dialog that appears comes in from the side it lies on. */
  @keyframes step { from { opacity: 0; transform: translateX(14px); } }
  @keyframes back { from { opacity: 0; transform: translateX(-14px); } }
  .keys:not([hidden]), .about:not([hidden]) { animation: step var(--t2) var(--ease-out); }
  .list:not([hidden]) { animation: back var(--t2) var(--ease-out); }

  .field { flex: 1; min-width: 0; min-height: var(--ctl-s); padding: 0 10px 0 14px; border-radius: calc(var(--ctl-s) / 2); background: var(--surface); display: flex; align-items: center; gap: 8px; text-align: left; transition: background var(--t1) var(--ease); }
  .field:hover:not(:disabled) { background: var(--surface-hover); }
  .field:disabled { cursor: default; opacity: 0.4; }
  .field .label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .field.placeholder .label { color: var(--sec); }
  .field .with { flex: none; max-width: 45%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; color: var(--sec); }
  .field svg { width: 18px; height: 18px; color: var(--sec); }

  .info { flex: none; width: var(--ctl-s); height: var(--ctl-s); border-radius: 50%; background: var(--surface); display: grid; place-items: center; color: var(--sec); transition: background var(--t1) var(--ease), color var(--t1) var(--ease); animation: pop var(--t2) var(--ease-spring); }
  @keyframes pop { from { opacity: 0; transform: scale(0.6); } }
  .info:hover { background: var(--surface-hover); color: var(--text); }
  .info svg { width: 18px; height: 18px; }

  dialog { width: min(560px, calc(100vw - 24px)); height: min(640px, calc(100vh - 24px)); max-width: none; max-height: none; padding: 0; border: 0; border-radius: 22px; background: var(--panel); color: var(--text); box-shadow: var(--shadow); overflow: hidden;
    opacity: 0; transform: translateY(10px) scale(0.98);
    transition: opacity var(--t2) var(--ease), transform var(--t2) var(--ease-out), overlay var(--t2) allow-discrete, display var(--t2) allow-discrete; }
  dialog[open] { display: flex; flex-direction: column; opacity: 1; transform: none; }
  @starting-style { dialog[open] { opacity: 0; transform: translateY(10px) scale(0.98); } }
  dialog::backdrop { background: rgba(0, 0, 0, 0.55); opacity: 0; transition: opacity var(--t2) var(--ease), overlay var(--t2) allow-discrete, display var(--t2) allow-discrete; }
  dialog[open]::backdrop { opacity: 1; }
  @starting-style { dialog[open]::backdrop { opacity: 0; } }
  .head { flex: none; display: flex; align-items: center; gap: 10px; padding: 10px 16px 6px 10px; }
  .round { width: var(--ctl-s); height: var(--ctl-s); border-radius: 50%; background: var(--surface); display: grid; place-items: center; transition: background var(--t1) var(--ease); }
  .round:hover { background: var(--surface-hover); }
  .title { flex: 1; min-width: 0; font-weight: 650; font-size: 17px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .count { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; color: var(--sec); font-variant-numeric: tabular-nums; }
  .count svg { width: 14px; height: 14px; }
  .search { flex: none; margin: 4px 10px 8px; height: var(--ctl); padding: 0 14px; border-radius: calc(var(--ctl) / 2); background: var(--field); display: flex; align-items: center; gap: 10px; color: var(--sec); }
  .search:focus-within { outline: 2px solid var(--accent); outline-offset: -2px; }
  .search input { flex: 1; min-width: 0; height: 100%; border: 0; outline: 0; background: none; color: var(--text); }
  .search input::placeholder { color: var(--sec); }
  .error { flex: none; margin: 0 10px 8px; padding: 10px 14px; border-radius: 14px; background: var(--group); color: var(--orange); font-size: 13px; display: flex; align-items: center; gap: 8px; }
  .error button { margin-left: auto; padding: 4px 12px; border-radius: 12px; background: var(--surface); color: var(--text); font-size: 12px; font-weight: 600; }
  .list { flex: 1; min-height: 0; overflow-y: auto; padding: 0 10px 10px; }
  .gname { position: sticky; top: 0; z-index: 1; padding: 10px 6px 6px; background: var(--panel); font-size: 12px; font-weight: 600; color: var(--sec); }
  .opt { min-height: var(--ctl); padding: 4px 12px 4px 14px; border-radius: 12px; display: flex; align-items: center; gap: 10px; cursor: pointer; transition: background var(--t1) var(--ease); }
  .opt.active { background: var(--group-hover); }
  .opt[aria-selected='true'] { color: var(--accent); }
  .opt .name { flex: 1; min-width: 0; }
  .opt .name b { display: block; font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .opt .name small { display: block; font: 11px/1.3 var(--mono); color: var(--sec); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tag { flex: none; padding: 2px 8px; border-radius: 9px; background: var(--surface); font-size: 11px; font-weight: 600; color: var(--sec); }
  .opt svg { width: 18px; height: 18px; }
  .more { flex: none; width: 30px; height: 30px; border-radius: 15px; display: grid; place-items: center; color: var(--sec); opacity: 0; }
  .opt.active .more, .more:focus-visible { opacity: 1; }
  .more:hover { background: var(--surface); color: var(--text); }
  .quiet { margin: 0; padding: 48px 24px; text-align: center; color: var(--sec); font-size: 13px; display: flex; flex-direction: column; align-items: center; gap: 10px; }

  .keys { flex: 1; min-height: 0; overflow-y: auto; padding: 4px 10px 10px; }
  .keys p { margin: 0 6px 12px; font-size: 13px; color: var(--sec); }
  .krow { min-height: var(--row); padding: calc((var(--row) - var(--ctl-s)) / 2) 6px calc((var(--row) - var(--ctl-s)) / 2) 16px; display: flex; align-items: center; gap: 12px; background: var(--group); margin-bottom: 2px; }
  .krow:first-of-type { border-radius: 14px 14px 0 0; }
  .krow:last-of-type { border-radius: 0 0 14px 14px; }
  .krow:only-of-type { border-radius: 14px; }
  .krow label { flex: 1; min-width: 0; }
  .krow label small { display: block; font-size: 12px; color: var(--sec); }
  .krow select, .krow input { width: 180px; height: var(--ctl-s); padding: 0 12px; border: 0; border-radius: calc(var(--ctl-s) / 2); background: var(--surface); }
  .foot { flex: none; display: flex; justify-content: flex-end; gap: 8px; padding: 8px 10px 10px; }
  .pill { height: var(--ctl); padding: 0 var(--ctl-pad); border-radius: calc(var(--ctl) / 2); background: var(--surface); font-weight: 600; transition: background var(--t1) var(--ease), transform var(--t1) var(--ease-spring); }
  .pill:active { transform: scale(0.96); }
  .pill.primary { background: var(--fill); color: var(--on-fill); }
  .pill.primary:hover { background: var(--fill-hover); }

  /* The insight: everything the camera says about one event. */
  .about { flex: 1; min-height: 0; overflow-y: auto; padding: 4px 10px 12px; }
  .about h3 { margin: 18px 6px 8px; font-size: 12px; font-weight: 600; color: var(--sec); }
  .fact { min-height: var(--ctl); padding: 8px 14px; display: flex; align-items: baseline; gap: 14px; background: var(--group); margin-bottom: 2px; }
  .fact:first-child { border-radius: 14px 14px 0 0; }
  .fact:last-child { border-radius: 0 0 14px 14px; }
  .fact > span:first-child { flex: none; width: 76px; font-size: 13px; color: var(--sec); }
  .fact > span:last-child { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .fact small { display: block; margin-top: 2px; font-size: 12px; color: var(--sec); }
  .topic { font: 13px/1.5 var(--mono); letter-spacing: 0; }
  .topic .ns { color: var(--blue); }
  .topic .sl { color: var(--sec); padding: 0 1px; }
  .ktable { border-radius: 14px; overflow: hidden; }
  .kline { padding: 9px 14px; display: grid; grid-template-columns: minmax(90px, 1.2fr) auto auto minmax(0, 2fr); align-items: center; gap: 10px; background: var(--group); margin-bottom: 2px; }
  .kline .kn { font: 13px/1.4 var(--mono); letter-spacing: 0; overflow-wrap: anywhere; }
  .kline .vals { display: flex; flex-wrap: wrap; gap: 4px; justify-content: flex-end; }
  .chip { padding: 2px 8px; border-radius: 9px; background: var(--surface); font: 11px/1.5 var(--mono); letter-spacing: 0; color: var(--sec); white-space: nowrap; }
  .chip.on { background: var(--fill); color: var(--on-fill); font-weight: 600; }
  .ty { padding: 2px 8px; border-radius: 9px; font: 600 11px/1.5 var(--mono); letter-spacing: 0; background: var(--surface); }
  .ty.flag, .json .b { color: var(--blue); }
  .ty.num, .json .n { color: var(--green); }
  .ty.text, .json .s { color: var(--orange); }
  .json .z { color: var(--sec); }
  .json .k { color: var(--text); }
  .json .p { color: var(--sec); }
  .code { position: relative; }
  .json { margin: 0; padding: 12px 52px 12px 14px; border-radius: 14px; background: var(--label); font: 12.5px/1.6 var(--mono); letter-spacing: 0; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
  .copy { position: absolute; top: 6px; right: 6px; height: 30px; min-width: 30px; padding: 0 8px; border-radius: 15px; background: var(--surface); display: inline-flex; align-items: center; gap: 5px; font-size: 11px; font-weight: 600; color: var(--sec); }
  .copy:hover { background: var(--surface-hover); color: var(--text); }
  .copy svg { width: 15px; height: 15px; }
  .none { margin: 0 6px; font-size: 13px; color: var(--sec); }
  .kn small { display: block; font: 11px/1.3 var(--font); color: var(--sec); }
  .st { margin-left: 6px; padding: 1px 6px; border-radius: 7px; background: var(--surface); font: 600 10px/1.5 var(--font); font-style: normal; color: var(--accent); }

  /* The event as it happens. */
  .live { border-radius: 14px; background: var(--group); padding: 10px 14px; }
  .lstat { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--sec); }
  .lstat b { margin-left: auto; font-weight: 500; font-variant-numeric: tabular-nums; }
  .dot { flex: none; width: 8px; height: 8px; border-radius: 50%; background: var(--sec); }
  .live[data-state='open'] .dot { background: var(--green); animation: beat 1.6s ease-in-out infinite; }
  .live[data-state='waiting'] .dot, .live[data-state='error'] .dot { background: var(--orange); }
  @keyframes beat { 50% { opacity: 0.3; } }
  @media (prefers-reduced-motion: reduce) { .live .dot { animation: none; } }
  .lvals { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 10px; transform-origin: left center; }
  .lv { display: inline-flex; align-items: center; gap: 6px; padding: 4px 10px; border-radius: 12px; background: var(--surface); font: 12px/1.5 var(--mono); letter-spacing: 0; color: var(--sec); }
  .lv b { font-weight: 600; color: var(--text); }
  .lv b.flag { color: var(--blue); }
  .lv b.num { color: var(--green); }
  .lv b.text { color: var(--orange); }
  .lv.state { transition: background var(--t2) var(--ease), color var(--t2) var(--ease); }
  .lv.state.on, .lv.state.on b { background: var(--fill); color: var(--on-fill); }
  .live.flash .lvals { animation: flash var(--t3) var(--ease-out); }
  @keyframes flash { from { transform: scale(1.04); opacity: 0.4; } }
  [hidden] { display: none !important; }
`);

/** The last part of a topic, for showing an event whose name is not known yet. */
const tail = (topic) => String(topic || '').split('/').pop().replace(/^[a-z0-9]+:/i, '');

/** A key's chosen text as the value a filter carries. */
function typed(key, text) {
  if (text === '') return null;
  if (key.type === 'boolean') return text === '1';
  if (/^(int|integer|long|short|double|float|decimal|unsignedInt)$/i.test(key.type) && text.trim() !== '' && !Number.isNaN(Number(text))) return Number(text);
  return text;
}

/** The family of a key's type, for its colour: flag, num or text. */
const family = (type) => (type === 'boolean' ? 'flag' : /^(int|integer|long|short|double|float|decimal|unsignedInt)$/i.test(type) ? 'num' : 'text');

/** A topic with its namespaces and slashes marked. */
const topicHtml = (topic) => String(topic).split('/').map((part) => {
  const colon = part.indexOf(':');
  return colon > 0 ? `<span class="ns">${esc(part.slice(0, colon + 1))}</span>${esc(part.slice(colon + 1))}` : esc(part);
}).join('<span class="sl">/</span>');

/** A filter as JSON, with a colour per kind of value. */
function filterHtml(filter) {
  const lines = Object.entries(filter).map(([k, v]) => {
    const cls = v === null ? 'z' : typeof v === 'boolean' ? 'b' : typeof v === 'number' ? 'n' : 's';
    return `  <span class="k">${esc(JSON.stringify(k))}</span><span class="p">: </span><span class="${cls}">${esc(JSON.stringify(v))}</span>`;
  });
  return `<span class="p">{</span>\n${lines.join('<span class="p">,</span>\n')}\n<span class="p">}</span>`;
}

/**
 * Chooses one of the camera's events.
 */
export class EventPicker extends Base {
  static describe = {
    tag: 'ak-event-picker',
    purpose: "Lets the user choose one of the camera's events, and optionally values of its keys. Closed, it is a field that shows the choice; open, it is a dialog with search, where the events are listed by group. Opening reads the camera's events again, because an app that started since the last read brings its own.",
    level: 'operator',
    crate: 'acapkit-event',
    routes: [
      {
        method: 'GET',
        path: 'api/op/events',
        answer: '{ "events": [ { "topic": string, "name": string, "group": string, "state": boolean, "keys": [ { "name": string, "type": string, "values": string[], "source": boolean, "state": boolean, "nice": string | null } ], "filter": { [key: string]: string | number | boolean | null } } ] }',
      },
      {
        method: 'GET',
        path: 'api/op/events/watch?topic=<topic>&<key>=<value>',
        answer: 'server-sent events: "ready" once, then per occurrence { "time": number (ms), "values": { [key: string]: string | number | boolean } }. In Rust: acapkit_event::routes adds both routes.',
      },
    ],
    attributes: [
      { name: 'value', type: 'string', description: 'The topic of the chosen event, for example "tns1:Device/tnsaxis:IO/VirtualInput". Set the property instead to choose key values as well.' },
      { name: 'src', type: 'string', default: 'api/op/events', description: 'Where the list of events is read from, relative to the page.' },
      { name: 'keys', type: 'boolean', description: 'After an event is chosen, ask for values of its keys (for example which input port). Without it the event is chosen with every key open.' },
      { name: 'only', type: '"state" | "pulse"', description: 'List only events that have an on/off state, or only events that just happen.' },
      { name: 'placeholder', type: 'string', default: 'Pick an event', description: 'The text shown while nothing is chosen.' },
      { name: 'label', type: 'string', default: 'Event', description: 'What the choice is for. It is the title of the dialog and the accessible name of the field.' },
      { name: 'disabled', type: 'boolean', description: 'The field cannot be opened.' },
      { name: 'no-insight', type: 'boolean', description: 'Leaves out the info buttons that show everything the camera says about an event.' },
      { name: 'no-live', type: 'boolean', description: 'The insight does not watch the event as it happens.' },
    ],
    properties: [
      { name: 'value', type: '{ topic: string, filter: object } | null', description: 'The choice. `filter` holds the topic parts and the chosen key values; a key that is null matches any value. It is the filter that acapkit-event subscribes with.' },
      { name: 'events', type: 'object[]', description: 'The list as last read. Setting it shows a list without asking the backend.' },
      { name: 'chosen', type: 'object | null', readonly: true, description: 'The whole entry of the chosen event, once the list is read.' },
    ],
    methods: [
      { name: 'open()', description: 'Opens the dialog and reads the list again.' },
      { name: 'close()', description: 'Closes the dialog without changing the choice.' },
      { name: 'reload()', returns: 'Promise<void>', description: 'Reads the list again.' },
      { name: 'inspect(topic)', description: 'Opens the insight of an event: topic, kind, keys with their types and possible values, and the filter as JSON. Without a topic it shows the chosen event.' },
    ],
    events: [
      { name: 'change', detail: '{ topic, filter } | null', description: 'The user chose an event.' },
      { name: 'open', description: 'The dialog opened.' },
      { name: 'close', description: 'The dialog closed.' },
      { name: 'loaded', detail: 'object[]', description: 'The list was read.' },
      { name: 'live', detail: '{ time, values }', description: 'The event shown in the insight happened. The detail holds the time in milliseconds and the values of its keys.' },
      { name: 'error', detail: 'string', description: 'The list could not be read. The detail is a sentence for the user. The earlier list stays.' },
    ],
    slots: [],
    parts: [
      { name: 'field', description: 'The closed field.' },
      { name: 'dialog', description: 'The dialog.' },
      { name: 'info', description: 'The info button beside the field.' },
    ],
    states: ['nothing chosen', 'chosen', 'chosen with key values', 'reading', 'no events', 'no match', 'could not be read', 'not allowed', 'disabled', 'insight of an event', 'insight with the event live', 'live not connected'],
    keyboard: 'Enter or Space opens. In the dialog: type to search, Arrow keys move, Enter chooses, Shift+Enter shows the insight of the marked event, Escape closes or goes one step back. Focus stays in the dialog and returns to where it came from.',
    example: '<ak-event-picker src="../api/op/events" keys></ak-event-picker>',
  };

  static observedAttributes = ['value', 'src', 'keys', 'only', 'placeholder', 'label', 'disabled', 'no-insight', 'no-live'];

  #value = null;
  #events = [];
  #read = false; // the list was read at least once
  #loading = false;
  #error = '';
  #asked = 0;
  #matches = [];
  #active = 0;
  #step = null; // the event whose keys are being chosen
  #about = null; // the event whose insight is shown
  #live = null; // the watch of that event as it happens
  #aboutFrom = ''; // 'field' or 'list': where Back leads
  #listId = uid('events');
  #$ = {};

  constructor() {
    super();
    const root = this.attachShadow({ mode: 'open', delegatesFocus: true });
    root.adoptedStyleSheets = [styles()];
    root.innerHTML = `
      <button class="field" part="field" type="button" aria-haspopup="dialog" aria-expanded="false"><span class="label"></span><span class="with" hidden></span>${icon('search')}</button>
      <button class="info" part="info" type="button" aria-label="About this event" hidden>${icon('info')}</button>
      <dialog part="dialog">
        <div class="head">
          <button class="round" type="button" data-do="back" aria-label="Close">${icon('close')}</button>
          <span class="title"></span>
          <span class="count" role="status"></span>
        </div>
        <label class="search">${icon('search')}<input type="text" inputmode="search" enterkeyhint="search" autocomplete="off" spellcheck="false" role="combobox" aria-autocomplete="list" aria-expanded="true" aria-controls="${this.#listId}" placeholder="Search, for example motion, input, schedule"></label>
        <p class="error" role="alert" hidden></p>
        <div class="list" id="${this.#listId}" role="listbox" aria-label="Events"></div>
        <div class="keys" hidden></div>
        <div class="about" hidden></div>
        <div class="foot" hidden><button class="pill" type="button" data-do="back">Back</button><button class="pill primary" type="button" data-do="use">Use this event</button></div>
      </dialog>`;
    const q = (s) => root.querySelector(s);
    this.#$ = { field: q('.field'), label: q('.label'), with: q('.with'), dialog: q('dialog'), back: q('.round'), title: q('.title'), count: q('.count'), search: q('.search'), input: q('input'), error: q('.error'), list: q('.list'), keys: q('.keys'), foot: q('.foot'), info: q('.info'), about: q('.about') };
    const $ = this.#$;
    $.field.addEventListener('click', () => this.open());
    $.info.addEventListener('click', () => this.inspect());
    $.input.addEventListener('input', () => { this.#active = 0; this.#renderList(); });
    $.input.addEventListener('keydown', (e) => this.#onKey(e));
    $.list.addEventListener('click', (e) => {
      const more = e.target.closest('.more');
      if (more) return this.#showAbout(this.#matches[+more.dataset.i], 'list');
      const o = e.target.closest('.opt');
      if (o) this.#pick(this.#matches[+o.dataset.i]);
    });
    $.list.addEventListener('pointermove', (e) => { const o = e.target.closest('.opt'); if (o && +o.dataset.i !== this.#active) { this.#active = +o.dataset.i; this.#mark(); } });
    $.dialog.addEventListener('click', (e) => {
      if (e.target === $.dialog) return this.close(); // the backdrop
      const b = e.target.closest('[data-do]');
      if (!b) return;
      if (b.dataset.do === 'use') return this.#use();
      if (b.dataset.do === 'retry') return this.reload();
      if (b.dataset.do === 'copy') return this.#copy(b);
      this.#back();
    });
    $.dialog.addEventListener('cancel', (e) => { if (this.#step || (this.#about && this.#aboutFrom === 'list')) { e.preventDefault(); this.#back(); } });
    $.dialog.addEventListener('close', () => { $.field.setAttribute('aria-expanded', 'false'); this.#step = null; this.#about = null; this.#stopLive(); fire(this, 'close'); });
    $.keys.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target.tagName !== 'BUTTON') { e.preventDefault(); this.#use(); } });
  }

  connectedCallback() {
    this.#renderField();
    if (this.#value && !this.#read && !this.#loading) this.reload(); // to show the event's name instead of its topic
  }

  attributeChangedCallback(name, old, now) {
    if (old === now) return;
    if (name === 'value') this.#value = now ? { topic: now, filter: this.#find(now)?.filter ?? {} } : null;
    if (name === 'src') { this.#read = false; if (this.isConnected && (this.#value || this.#$.dialog.open)) this.reload(); }
    this.#renderField();
    if (this.#$.dialog?.open) this.#renderList();
  }

  get value() { return this.#value; }
  set value(v) {
    this.#value = v && v.topic ? { topic: String(v.topic), filter: { ...(v.filter ?? this.#find(v.topic)?.filter ?? {}) } } : null;
    this.#renderField();
    if (this.#value && !this.#read && !this.#loading && this.isConnected) this.reload();
  }
  get events() { return this.#events; }
  set events(list) { this.#events = Array.isArray(list) ? list : []; this.#read = true; this.#renderField(); if (this.#$.dialog.open) this.#renderList(); }
  get chosen() { return this.#value ? this.#find(this.#value.topic) ?? null : null; }

  open() {
    const $ = this.#$;
    if (this.hasAttribute('disabled') || $.dialog.open) return;
    $.input.value = '';
    this.#about = null;
    this.#showStep(null);
    this.#active = Math.max(0, this.#filtered().findIndex((e) => e.topic === this.#value?.topic));
    $.dialog.showModal();
    $.field.setAttribute('aria-expanded', 'true');
    this.#renderList();
    $.input.focus();
    fire(this, 'open');
    this.reload();
  }

  close() {
    if (this.#$.dialog.open) this.#$.dialog.close();
  }

  async reload() {
    const mine = ++this.#asked;
    this.#loading = true;
    this.#error = '';
    this.#renderList();
    try {
      const answer = await get(this.getAttribute('src') || 'api/op/events');
      if (mine !== this.#asked) return;
      this.#events = Array.isArray(answer?.events) ? answer.events : [];
      this.#read = true;
      fire(this, 'loaded', this.#events);
    } catch (e) {
      if (mine !== this.#asked) return;
      this.#error = (e && e.message) || 'The camera did not list its events';
      fire(this, 'error', this.#error);
    }
    this.#loading = false;
    this.#renderField();
    this.#renderList();
  }

  #find(topic) { return this.#events.find((e) => e.topic === topic); }

  #filtered() {
    const only = this.getAttribute('only');
    const words = (this.#$.input?.value || '').toLowerCase().split(/\s+/).filter(Boolean);
    return this.#events.filter((e) => {
      if (only === 'state' && !e.state) return false;
      if (only === 'pulse' && e.state) return false;
      const text = `${e.group} ${e.name} ${e.topic}`.toLowerCase();
      return words.every((w) => text.includes(w));
    });
  }

  #renderField() {
    const $ = this.#$;
    if (!$.field) return;
    const what = this.getAttribute('label') || 'Event';
    const e = this.chosen;
    const picked = this.#value ? (e ? e.name : tail(this.#value.topic)) : '';
    $.field.disabled = this.hasAttribute('disabled');
    $.info.hidden = !this.#value || this.hasAttribute('no-insight') || this.hasAttribute('disabled');
    $.info.setAttribute('aria-label', `About the event ${picked}`);
    $.field.classList.toggle('placeholder', !picked);
    $.label.textContent = picked || this.getAttribute('placeholder') || 'Pick an event';
    $.field.setAttribute('aria-label', picked ? `${what}: ${picked}` : what);
    $.field.title = this.#value ? this.#value.topic : '';
    // The chosen key values, in words.
    const keys = e ? e.keys.filter((k) => this.#value.filter[k.name] !== null && this.#value.filter[k.name] !== undefined) : [];
    $.with.hidden = !keys.length;
    $.with.textContent = keys.map((k) => `${k.name} ${this.#value.filter[k.name] === true ? 'yes' : this.#value.filter[k.name] === false ? 'no' : this.#value.filter[k.name]}`).join(', ');
    $.title.textContent = this.#about ? this.#about.name : this.#step ? this.#step.name : what;
    $.dialog.setAttribute('aria-label', this.#about ? `About the event ${this.#about.name}` : this.#step ? `Values of ${this.#step.name}` : `Pick: ${what}`);
  }

  #renderList() {
    const $ = this.#$;
    if (!$.dialog?.open || this.#step) return;
    if (this.#about) return this.#renderAbout();
    const all = this.#events.length;
    this.#matches = this.#filtered();
    const n = this.#matches.length;
    this.#active = Math.min(this.#active, Math.max(0, n - 1));
    $.count.innerHTML = this.#loading ? `${icon('spinner')}Reading the camera…` : `${n} of ${all}`;
    $.error.hidden = !this.#error;
    if (this.#error) $.error.innerHTML = `${icon('warn')}<span>${esc(this.#error)}.${all ? ' Showing the events read earlier.' : ''}</span><button type="button" data-do="retry">Try again</button>`;
    if (!n) {
      const query = $.input.value.trim();
      const text = this.#loading && !all ? 'Reading the camera…' : this.#error && !all ? 'The events could not be read.' : all && query ? `No event matches “${esc(query)}”.` : all ? 'No event of this kind.' : 'This camera offers no events.';
      $.list.innerHTML = `<p class="quiet">${this.#loading && !all ? icon('spinner') : ''}${text}</p>`;
      $.input.removeAttribute('aria-activedescendant');
      return;
    }
    let html = '';
    let group = null;
    this.#matches.forEach((e, i) => {
      if (e.group !== group) { group = e.group; html += `<div class="gname" role="presentation">${esc(group || 'Other')}</div>`; }
      const mine = e.topic === this.#value?.topic;
      html += `<div class="opt" role="option" id="${this.#listId}-${i}" data-i="${i}" aria-selected="${mine}"><span class="name"><b>${esc(e.name)}</b><small>${esc(e.topic)}</small></span>`
        + `${e.state ? '' : '<span class="tag" title="It happens at a moment and has no on or off">Happens only</span>'}${mine ? icon('check') : ''}${this.hasAttribute('no-insight') ? '' : `<button class="more" type="button" tabindex="-1" data-i="${i}" aria-label="About ${esc(e.name)}">${icon('info')}</button>`}</div>`;
    });
    $.list.innerHTML = html;
    this.#mark(true);
  }

  #mark(scroll) {
    const $ = this.#$;
    $.list.querySelectorAll('.opt.active').forEach((o) => o.classList.remove('active'));
    const o = $.list.querySelector(`[data-i="${this.#active}"]`);
    if (!o) return;
    o.classList.add('active');
    $.input.setAttribute('aria-activedescendant', o.id);
    if (scroll) o.scrollIntoView({ block: 'nearest' });
  }

  #onKey(e) {
    const n = this.#matches.length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (n) { this.#active = (this.#active + (e.key === 'ArrowDown' ? 1 : -1) + n) % n; this.#mark(true); }
    } else if (e.key === 'PageDown' || e.key === 'PageUp') {
      e.preventDefault();
      if (n) { this.#active = Math.max(0, Math.min(n - 1, this.#active + (e.key === 'PageDown' ? 8 : -8))); this.#mark(true); }
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (n && e.shiftKey && !this.hasAttribute('no-insight')) this.#showAbout(this.#matches[this.#active], 'list');
      else if (n) this.#pick(this.#matches[this.#active]);
    }
  }

  #pick(e) {
    if (!e) return;
    if (this.hasAttribute('keys') && e.keys.length) return this.#showStep(e);
    this.#set({ topic: e.topic, filter: { ...e.filter } });
  }

  /** The second step: values for the keys of one event. null goes back to the list. */
  #showStep(e) {
    const $ = this.#$;
    this.#step = e;
    $.search.hidden = $.list.hidden = !!e;
    $.keys.hidden = $.foot.hidden = !e;
    $.count.hidden = !!e;
    $.error.hidden = !!e || !this.#error;
    $.about.hidden = true;
    $.back.setAttribute('aria-label', e ? 'Back to the events' : 'Close');
    $.back.innerHTML = icon(e ? 'back' : 'close');
    this.#renderField();
    if (!e) {
      if ($.dialog.open) { this.#renderList(); $.input.focus(); }
      return;
    }
    const had = this.#value?.topic === e.topic ? this.#value.filter : {};
    const rows = e.keys.map((k, i) => {
      const id = `${this.#listId}-k${i}`;
      const now = had[k.name];
      const text = now === null || now === undefined ? '' : now === true ? '1' : now === false ? '0' : String(now);
      const choices = k.type === 'boolean' ? [['1', 'Yes'], ['0', 'No']] : k.values.map((v) => [v, v]);
      const control = choices.length
        ? `<select id="${id}" data-key="${i}"><option value="">Any</option>${choices.map(([v, t]) => `<option value="${esc(v)}"${v === text ? ' selected' : ''}>${esc(t)}</option>`).join('')}</select>`
        : `<input id="${id}" data-key="${i}" value="${esc(text)}" placeholder="Any" autocomplete="off" spellcheck="false">`;
      return `<div class="krow"><label for="${id}">${esc(k.name)}<small>${k.source ? 'Says which one' : 'Says what happened'} · ${esc(k.type)}</small></label>${control}</div>`;
    }).join('');
    $.keys.innerHTML = `<p>Leave a value on “Any” to react to every value.</p>${rows}`;
    $.keys.querySelector('select, input')?.focus();
  }

  inspect(topic) {
    if (this.hasAttribute('disabled')) return;
    const t = topic || this.#value?.topic;
    if (!t) return;
    const known = this.#find(t);
    // Not read yet: show what is known and fill in the rest when the list arrives.
    const e = known || { topic: t, name: tail(t), group: '', state: true, keys: [], filter: this.#value?.topic === t ? this.#value.filter : {}, unread: true };
    if (!this.#$.dialog.open) {
      this.#$.dialog.showModal();
      fire(this, 'open');
    }
    this.#showAbout(e, this.#aboutFrom === 'list' && this.#about ? 'list' : 'field');
    if (!known) this.reload();
  }

  #back() {
    if (this.#about && this.#aboutFrom === 'list') {
      this.#about = null;
      this.#stopLive();
      return this.#showStep(null);
    }
    if (this.#step) return this.#showStep(null);
    this.close();
  }

  /** The insight of one event. `from` says where Back leads: to the list, or out of the dialog. */
  #showAbout(e, from) {
    if (!e) return;
    const $ = this.#$;
    this.#step = null;
    this.#about = e;
    this.#aboutFrom = from;
    $.search.hidden = $.list.hidden = $.keys.hidden = $.foot.hidden = $.count.hidden = $.error.hidden = true;
    $.about.hidden = false;
    $.back.setAttribute('aria-label', from === 'list' ? 'Back to the events' : 'Close');
    $.back.innerHTML = icon(from === 'list' ? 'back' : 'close');
    this.#renderField();
    this.#renderAbout();
    $.back.focus();
  }

  #renderAbout() {
    const $ = this.#$;
    let e = this.#about;
    if (e.unread && this.#find(e.topic)) e = this.#about = this.#find(e.topic); // the list arrived
    if (this.#live?.event.topic !== e.topic) this.#startLive(e);
    const chosen = this.#value?.topic === e.topic ? this.#value.filter : null;
    const filter = chosen || e.filter;
    $.title.textContent = e.name;
    const kind = e.unread
      ? (this.#loading ? `${icon('spinner')} Reading the camera…` : esc(this.#error || 'The camera does not list this event.'))
      : e.state ? '<span class="tag">Has a state</span><small>It is on or off, and stays so until it changes. A rule can hold something while it is on.</small>'
      : '<span class="tag">Happens only</span><small>It happens at a moment and has no on or off. A rule can start something, not hold it.</small>';
    const keys = e.keys.length
      ? `<div class="ktable">${e.keys.map((k) => {
          const now = chosen ? chosen[k.name] : null;
          const picked = now === null || now === undefined ? '' : now === true ? '1' : now === false ? '0' : String(now);
          const values = k.type === 'boolean' ? [['1', 'true'], ['0', 'false']] : k.values.map((v) => [v, v]);
          const chips = values.map(([v, t]) => `<span class="chip${v === picked ? ' on' : ''}">${esc(t)}</span>`).join('') || (picked ? `<span class="chip on">${esc(picked)}</span>` : '<span class="chip">any value</span>');
          return `<div class="kline"><span class="kn">${esc(k.name)}${k.state ? '<i class="st">state</i>' : ''}${k.nice ? `<small>${esc(k.nice)}</small>` : ''}</span><span class="ty ${family(k.type)}">${esc(k.type)}</span><span class="tag" title="${k.source ? 'Says which one: the port, the channel, the profile' : 'Says what happened: the new state or a measured value'}">${k.source ? 'source' : 'data'}</span><span class="vals">${chips}</span></div>`;
        }).join('')}</div>`
      : `<p class="none">${e.unread ? 'Not read yet.' : 'This event carries no keys.'}</p>`;
    $.about.innerHTML = `
      <div class="facts">
        <div class="fact"><span>Topic</span><span class="topic">${topicHtml(e.topic)}</span></div>
        ${e.group ? `<div class="fact"><span>Group</span><span>${esc(e.group)}</span></div>` : ''}
        <div class="fact"><span>Kind</span><span>${kind}</span></div>
      </div>
      ${e.unread || this.hasAttribute('no-live') ? '' : '<h3>Live</h3><div class="live" role="status"></div>'}
      <h3>Keys</h3>${keys}
      <h3>${chosen ? 'Filter, as chosen' : 'Filter'}</h3>
      <div class="code"><pre class="json" tabindex="0">${filterHtml(filter)}</pre><button class="copy" type="button" data-do="copy" aria-label="Copy the filter">${icon('copy')}<span>Copy</span></button></div>`;
    this.#paintLive(false);
  }

  /** Starts watching the shown event as it happens. */
  #startLive(e) {
    this.#stopLive();
    if (this.hasAttribute('no-live') || e.unread) return;
    const chosen = this.#value?.topic === e.topic ? this.#value.filter : {};
    const query = new URLSearchParams({ topic: e.topic });
    for (const k of e.keys) {
      const v = chosen[k.name];
      if (v !== null && v !== undefined) query.set(k.name, String(v));
    }
    const base = (this.getAttribute('src') || 'api/op/events').split('?')[0];
    const live = (this.#live = { event: e, state: 'connecting', count: 0, last: null, error: '' });
    live.stop = watch(`${base}/watch?${query}`, (m) => {
      live.last = m;
      live.count += 1;
      live.state = 'open';
      if (this.#live === live) { this.#paintLive(true); fire(this, 'live', m); }
    }, (state, err) => {
      live.state = state;
      live.error = err?.message || '';
      if (this.#live === live) this.#paintLive(false);
    });
  }

  #stopLive() {
    this.#live?.stop?.();
    this.#live = null;
  }

  #paintLive(happened) {
    const box = this.#$.about.querySelector('.live');
    const live = this.#live;
    if (!box || !live) return;
    box.dataset.state = live.state;
    const text = live.state === 'connecting' ? 'Connecting…'
      : live.state === 'waiting' ? 'Not connected. Trying again.'
      : live.state === 'error' ? esc(live.error || 'The event cannot be watched.')
      : live.last ? `Last at ${new Date(live.last.time).toLocaleTimeString()}`
      : 'Watching. Nothing has happened yet.';
    const values = live.last
      ? `<div class="lvals">${live.event.keys.filter((k) => k.name in live.last.values).map((k) => {
          const v = live.last.values[k.name];
          return `<span class="lv${k.state ? ' state' : ''}${k.state && v === true ? ' on' : ''}">${esc(k.name)} <b class="${family(k.type)}">${esc(String(v))}</b></span>`;
        }).join('')}</div>`
      : '';
    box.innerHTML = `<div class="lstat"><span class="dot"></span><span>${text}</span>${live.count ? `<b>${live.count} so far</b>` : ''}</div>${values}`;
    if (happened) {
      box.classList.remove('flash');
      box.offsetWidth; // the browser must see the class gone before it comes back
      box.classList.add('flash');
    }
  }

  disconnectedCallback() {
    this.#stopLive();
  }

  /** Copies the filter. On a page without HTTPS the browser has no clipboard, so the text is selected instead. */
  async #copy(button) {
    const pre = this.#$.about.querySelector('.json');
    const word = button.querySelector('span');
    try {
      await navigator.clipboard.writeText(pre.textContent);
      word.textContent = 'Copied';
    } catch {
      const range = document.createRange();
      range.selectNodeContents(pre);
      const sel = getSelection();
      sel.removeAllRanges();
      sel.addRange(range);
      word.textContent = 'Selected, press Ctrl+C';
    }
    setTimeout(() => { word.textContent = 'Copy'; }, 2000);
  }

  #use() {
    const e = this.#step;
    if (!e) return;
    const filter = { ...e.filter };
    this.#$.keys.querySelectorAll('[data-key]').forEach((c) => { const k = e.keys[+c.dataset.key]; filter[k.name] = typed(k, c.value); });
    this.#set({ topic: e.topic, filter });
  }

  #set(value) {
    this.#value = value;
    this.#renderField();
    this.close();
    this.#$.field.focus();
    fire(this, 'change', value);
  }
}

define('ak-event-picker', EventPicker);
