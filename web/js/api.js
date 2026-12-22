// Requests to the service. A failure is an Error whose message is a sentence for the user.
// (The kit's own get() and send() speak of "the camera"; this app talks to a service on a PC.)
//
// Every request carries an id of its own ("X-Request-Id"): the service writes it into every line
// of its log that belongs to the request, and into Activity. When the service fails, the id is
// shown as the "reference", so that one word from a user finds the lines.

let onSignedOut = () => {};
let onHeld = () => {};

/** Called when the service says the session is over. */
export function whenSignedOut(fn) {
  onSignedOut = fn;
}

/** Called with the seconds to wait when the service says that Milestone is not answering. */
export function whenHeld(fn) {
  onHeld = fn;
}

let onNoAdmin = () => {};
/** Called when the service refuses something as "for administrators only": the page may think the user still is one. */
export function whenRefusedAsNoAdmin(fn) {
  onNoAdmin = fn;
}

const newId = () => {
  const bytes = new Uint8Array(6);
  crypto.getRandomValues(bytes);
  return [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');
};

/** The id of the last request that failed, for what is reported after it. */
let lastFailed = '';

/** Which page the service carried when this one was loaded, and whether it carries another one now. */
let build = '';
let outdated = false;
/** True when the service was upgraded since this page was loaded: its scripts are the old ones. */
export const isOutdated = () => outdated;

/** The address of a WebSocket of the service: "live/<id>" beside this page, encrypted when the page is. */
export function socketUrl(path) {
  const url = new URL(`api/${path}`, document.baseURI);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  return url;
}

async function ask(method, path, data, read = (res) => res.json(), cache = 'no-store') {
  const id = newId();
  const headers = { Accept: 'application/json', 'X-Request-Id': id };
  const bytes = data instanceof Blob; // a file goes as its bytes, never as a form
  if (data !== undefined) headers['Content-Type'] = bytes ? 'application/octet-stream' : 'application/json';
  let res;
  try {
    res = await fetch(`api/${path}`, { method, cache, credentials: 'same-origin', headers, body: data === undefined ? undefined : bytes ? data : JSON.stringify(data) });
  } catch {
    const err = new Error('The service does not answer. Is it running?');
    err.ref = id;
    throw err;
  }
  const carried = res.headers.get('X-Page-Build');
  if (carried) { if (!build) build = carried; else if (carried !== build) outdated = true; }
  let body = null;
  try { body = await (res.ok ? read(res) : res.json()); } catch { /* an answer without JSON */ }
  if (!res.ok) {
    const ref = res.headers.get('X-Request-Id') || id;
    const held = res.status === 503 && body && body.retryIn > 0;
    let text = (body && body.error) || `The service answered with an error (${res.status})`;
    // What the service could not do itself gets the reference; what it refuses says why already.
    if (res.status >= 500 && !held) text = `${text.replace(/\.$/, '')} (reference ${ref})`;
    const err = new Error(text);
    err.status = res.status;
    err.body = body;
    err.ref = ref;
    lastFailed = ref;
    if (held) onHeld(body.retryIn);
    if (res.status === 403 && /^Only members of the Administrators role/.test(text)) onNoAdmin();
    if (res.status === 401 && path !== 'login' && path !== 'setup') onSignedOut(err.message === 'Sign in first' ? '' : err.message);
    throw err;
  }
  return body;
}

export const get = (path) => ask('GET', path);
/** Reads something large that the browser may keep; it still asks the service each time whether it changed. */
export const getKept = (path) => ask('GET', path, undefined, undefined, 'default');
export const post = (path, data = {}) => ask('POST', path, data);
export const put = (path, data = {}) => ask('PUT', path, data);
export const del = (path, data) => ask('DELETE', path, data);
/** Sends a file (a Blob) as the bytes of the body. */
export const putFile = (path, file) => ask('PUT', path, file);
export const postFile = (path, file) => ask('POST', path, file);

/** Fetches a file and hands it to the browser to save: a refusal is an error as everywhere, not a page of the browser. Answers what the service says it left out, or ''. */
export async function download(path) {
  const file = await ask('GET', path, undefined, async (res) => ({ data: await res.blob(), name: /filename="([^"]+)"/.exec(res.headers.get('Content-Disposition') || '')?.[1] || '', leftOut: res.headers.get('X-Left-Out') || '' }));
  if (!file) throw new Error('The download stopped before its end.');
  const a = document.createElement('a');
  a.href = URL.createObjectURL(file.data);
  a.download = file.name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  return file.leftOut;
}

// ---------- what goes wrong in the browser is written into the log of the service
// Few and short: the service takes 20 a minute from one user and cuts what is long. The same
// thing is said once a minute. Never what a user typed: messages, where, and the stack.

const said = new Map();
let sentLately = [];

/** Reports something that went wrong in this page: `kind` is one word ("error", "decoder", "socket"). */
export function report(kind, message, more = {}) {
  try {
    const text = String(message || '').slice(0, 1000);
    if (!text) return;
    const now = Date.now();
    const key = `${kind}:${text}`;
    if (now - (said.get(key) || 0) < 60000) return;
    sentLately = sentLately.filter((at) => now - at < 60000);
    if (sentLately.length >= 10) return;
    if (said.size > 200) said.clear();
    said.set(key, now);
    sentLately.push(now);
    const body = { kind, message: text, page: `${location.pathname}${location.hash}`.slice(0, 200), ref: more.ref || lastFailed || '', source: String(more.source || '').slice(0, 200), stack: String(more.stack || '').slice(0, 2000) };
    fetch('api/clientlog', { method: 'POST', cache: 'no-store', credentials: 'same-origin', keepalive: true, headers: { 'Content-Type': 'application/json', 'X-Request-Id': newId() }, body: JSON.stringify(body) }).catch(() => {});
  } catch { /* reporting never breaks the page */ }
}

const place = (url, line, column) => (url ? `${String(url).replace(location.origin, '')}:${line || 0}:${column || 0}` : '');

if (typeof window !== 'undefined' && !window.reportsToService) {
  window.reportsToService = true;
  // An error nobody caught, and a script, style or picture that did not load (those do not bubble: capture).
  window.addEventListener('error', (e) => {
    const el = e.target;
    if (el && el !== window && el.tagName) {
      report('load', `${el.tagName.toLowerCase()} did not load`, { source: (el.src || el.href || '').replace(location.origin, '') });
      return;
    }
    report('error', e.message || 'Error', { source: place(e.filename, e.lineno, e.colno), stack: e.error && e.error.stack });
  }, true);
  window.addEventListener('unhandledrejection', (e) => {
    const why = e.reason;
    // A request the service refused has said so to the user already, and is in the log with its id.
    if (why && why.status && why.status < 500) return;
    report('rejection', (why && why.message) || String(why), { stack: why && why.stack, ref: why && why.ref });
  });
}
