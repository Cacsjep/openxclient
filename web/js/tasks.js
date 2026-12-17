// The tasks Milestone is working on (the Management Client's "Current tasks"): a number on the round button of the
// corner while there are any, and a card of them below its buttons while it is open. Read every 10 s while the tab is in
// sight, for the whole session, with the user's own login: Milestone decides who sees which. After a refusal it is not
// asked again until the next sign-in.
//
//   startTasks() / stopTasks()   after the sign-in, at sign-out
//   taskCount()                  an element for the button: the number, hidden at 0
//   taskCard()                   an element for the open menu: the tasks, hidden while there are none
import { get } from './api.js';
import { h, fill } from './util.js';

const EVERY = 10000;
let timer = null;
let asking = false;
let refused = false;
let shown = { count: 0, tasks: [] };
const drawn = new Set(); // (state) => void of the elements in the page

const tell = () => {
  for (const draw of drawn) draw(shown);
};

async function read() {
  if (asking || refused || document.hidden) return;
  asking = true;
  try {
    const now = await get('tasks');
    if (timer === null) return; // signed out meanwhile
    shown = { count: now.count || 0, tasks: now.tasks || [] };
    tell();
  } catch (e) {
    if (e.status === 403 || e.status === 404) {
      refused = true;
      shown = { count: 0, tasks: [] };
      tell();
    }
  } finally {
    asking = false;
  }
}

const seen = () => { if (!document.hidden) read(); };

export function startTasks() {
  if (timer !== null) return;
  refused = false;
  timer = setInterval(read, EVERY);
  document.addEventListener('visibilitychange', seen);
  read();
}

export function stopTasks() {
  clearInterval(timer);
  timer = null;
  document.removeEventListener('visibilitychange', seen);
  shown = { count: 0, tasks: [] };
  tell();
  drawn.clear();
}

// An element is drawn while it is in the page; one that left it is forgotten at the next reading.
function follow(el, draw) {
  const once = (state) => { if (!el.isConnected && el.dataset.placed) { drawn.delete(once); return; } el.dataset.placed = '1'; draw(state); };
  drawn.add(once);
  draw(shown);
  return el;
}

export function taskCount() {
  const el = h('span', { class: 'dial-count', hidden: true });
  return follow(el, ({ count }) => {
    el.hidden = !count;
    el.textContent = count > 99 ? '99+' : String(count);
  });
}

const percent = (p) => (typeof p === 'number' ? `${Math.round(p)} %` : '');

export function taskCard() {
  const list = h('div', { class: 'task-list' });
  const el = h('div', { class: 'task-card', role: 'group', 'aria-label': 'Current tasks' }, h('div', { class: 'cap' }, 'Current tasks'), list);
  return follow(el, ({ count, tasks }) => {
    el.hidden = !count;
    fill(list, ...tasks.map((t) => h('div', { class: 'task-row' },
      h('div', { class: 'task-head' }, h('span', { class: 'task-name' }, t.name || t.kind || 'Task'), h('span', { class: 'sec' }, percent(t.progress) || t.state)),
      h('div', { class: 'task-bar', 'aria-hidden': 'true' }, h('i', { style: `width:${typeof t.progress === 'number' ? t.progress : 0}%` })))),
      count > tasks.length ? h('div', { class: 'sec' }, `${count - tasks.length} more`) : null);
  });
}
