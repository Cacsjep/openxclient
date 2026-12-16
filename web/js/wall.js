// XVideo-Wall on the page of a signed-in user: one socket for the whole session (`/api/wall`), through which the service
// says what an entry shows this user. The page tells it whether the Viewing mode is on the screen (the service listens to
// Milestone only while somebody of an entry views). What comes is handed to the Viewing mode while it shows; in the
// Configuration it waits, said once by a toast, and becomes a tab when the Viewing mode opens within the entry's time.
import { toast } from './util.js';

let socket = null;
let wanted = false; // signed in: the socket is kept open
let viewing = false;
let wait = 2000;
let timer = null;
let handler = null; // the Viewing mode's: (word) => void
let waiting = null; // { word, until } a word that came while the Configuration showed

/** Opens the socket after the sign-in; again after a break, waiting longer each time (2 s to a minute). */
export function startWall() {
  wanted = true;
  if (!socket) connect();
}

/** Closes it at sign-out (and forgets what waited). */
export function stopWall() {
  wanted = false;
  waiting = null;
  handler = null;
  clearTimeout(timer);
  timer = null;
  const s = socket;
  socket = null;
  try { s?.close(1000); } catch { /* gone already */ }
}

/** The Viewing mode came or went: `on(word)` takes what an entry shows; a word that waited is handed over at once. */
export function wallViewing(on) {
  handler = on || null;
  viewing = !!on;
  tell();
  if (handler && waiting) {
    const w = waiting;
    waiting = null;
    if (!w.until || Date.now() < w.until) handler({ ...w.word, waited: true, for: w.until ? Math.ceil((w.until - Date.now()) / 1000) : null });
  }
}

const tell = () => { if (socket?.readyState === 1) socket.send(JSON.stringify({ type: 'mode', viewing })); };

function connect() {
  clearTimeout(timer);
  timer = null;
  let s;
  try {
    const url = new URL('api/wall', document.baseURI);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    s = new WebSocket(url);
  } catch { later(); return; }
  socket = s;
  s.onopen = () => { if (socket !== s) return; wait = 2000; tell(); };
  s.onmessage = (m) => {
    if (socket !== s) return;
    let word = null;
    try { word = JSON.parse(m.data); } catch { return; }
    if (word?.type !== 'wall') return;
    if (handler) { handler(word); return; }
    // Nothing of the screen is taken: the wall waits for the Viewing mode.
    if (word.show?.kind === 'back') { waiting = null; return; }
    waiting = { word, until: word.for ? Date.now() + word.for * 1000 : 0 };
    toast(`XVideo-Wall “${word.name}” is waiting in the Viewing mode`);
  };
  s.onclose = (e) => {
    if (socket !== s) return;
    socket = null;
    // The session is over: the page learns it from its next request; nothing is tried again here.
    if (e.code === 4401) return;
    later();
  };
}

function later() {
  if (!wanted || timer) return;
  timer = setTimeout(() => { timer = null; if (wanted && !socket) connect(); }, wait);
  wait = Math.min(wait * 2, 60000);
}
