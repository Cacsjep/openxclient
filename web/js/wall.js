// XVideo-Wall on the page of a signed-in user: one socket for the whole session (`/api/wall`), through which the service
// says what an entry shows this user. The page tells it whether the Viewing mode is on the screen (the service listens to
// Milestone only while somebody of an entry views). What comes is handed to the Viewing mode while it shows; in the
// Configuration it waits, said once by a toast, and becomes a tab when the Viewing mode opens within the entry's time.
import { toast } from './util.js';
import { listenSocket } from './api.js';

let link = null; // there while signed in
let viewing = false;
let handler = null; // the Viewing mode's: (word) => void
let waiting = null; // { word, until } a word that came while the Configuration showed

/** Opens the socket after the sign-in; again after a break, waiting longer each time (2 s to a minute). */
export function startWall() {
  link ||= listenSocket('wall', { open: () => tell(), word: heard });
  link.connect();
}

/** Closes it at sign-out (and forgets what waited). */
export function stopWall() {
  waiting = null;
  handler = null;
  link?.close();
  link = null;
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

const tell = () => link?.send({ type: 'mode', viewing });

function heard(word) {
  if (word?.type !== 'wall') return;
  if (handler) { handler(word); return; }
  // Nothing of the screen is taken: the wall waits for the Viewing mode.
  if (word.show?.kind === 'back') { waiting = null; return; }
  waiting = { word, until: word.for ? Date.now() + word.for * 1000 : 0 };
  toast(`XVideo-Wall “${word.name}” is waiting in the Viewing mode`);
}
