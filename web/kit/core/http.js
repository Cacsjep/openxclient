// Reading from the app's backend. Every component goes through here.

let fake = null;

/**
 * Serves requests from a function instead of the network: the gallery and the tests use it.
 * The function gets (method, path) and returns the answer, an Error to fail with, or undefined to
 * let the request through.
 */
export function setFake(fn) {
  fake = fn;
}

/**
 * The same address for the user levels below: "../api/admin/files" gives "../api/op/files" and
 * "../api/view/files". An app's routes are levelled by this part of the address.
 */
export function lower(path) {
  const m = /^(.*\/)(admin|op)(\/.*)$/.exec(path);
  if (!m) return [];
  return (m[2] === 'admin' ? ['op', 'view'] : ['view']).map((level) => m[1] + level + m[3]);
}

/**
 * Reads `path`; when this user is not allowed there (401 or 403), reads the same address of a
 * lower level. Answers { doc, path, lowered }: `path` is the address that answered. For a component
 * that changes things at one level and can show them at a lower one.
 */
export async function getAllowed(path, options) {
  try {
    return { doc: await get(path, options), path, lowered: false };
  } catch (err) {
    if (err.status !== 401 && err.status !== 403) throw err;
    for (const low of lower(path)) {
      try { return { doc: await get(low, options), path: low, lowered: true }; } catch (e) { if (e.status !== 401 && e.status !== 403 && e.status !== 404) throw e; }
    }
    throw err;
  }
}

/**
 * GET a JSON document.
 * - Adds a changing query: AXIS OS blocks a client that asks for the same address about five times in 30 seconds.
 * - Never uses the browser's cache.
 * - A failure is an Error whose message is a sentence for the user; `status` holds the HTTP status when there was one.
 */
export function get(path, { signal } = {}) {
  return ask('GET', path, undefined, signal);
}

/**
 * A request that changes something: POST, PUT or DELETE. `data`, when given, is sent as JSON;
 * a Blob (a file or a piece of one) is sent as its bytes.
 * Answers and failures are as with `get`.
 */
export function send(method, path, data, { signal } = {}) {
  return ask(method, path, data, signal);
}

/**
 * GET a text, such as the camera's log or its parameters. The address is asked as it is, with no
 * changing query added: some of the camera's own addresses refuse one. Failures are as with `get`.
 */
export async function getText(path, { signal } = {}) {
  if (fake) {
    const hit = await fake('GET', path);
    if (signal?.aborted) throw new DOMException('Stopped', 'AbortError');
    if (hit instanceof Error) throw hit;
    if (hit !== undefined) return typeof hit === 'string' ? hit : JSON.stringify(hit);
  }
  let res;
  try {
    res = await fetch(path, { signal, cache: 'no-store' });
  } catch (e) {
    if (e.name === 'AbortError') throw e;
    throw new Error('The camera did not answer');
  }
  if (!res.ok) {
    const denied = res.status === 401 || res.status === 403;
    // The app says why in {"error": "a sentence"}; the camera's own error pages are not JSON.
    let said = '';
    try { said = JSON.parse(await res.text())?.error || ''; } catch { /* not the app's answer */ }
    const err = new Error(denied ? 'Your user is not allowed to see this' : (typeof said === 'string' && said) || `The camera answered with an error (${res.status})`);
    err.status = res.status;
    throw err;
  }
  return res.text();
}

async function ask(method, path, data, signal) {
  if (fake) {
    const hit = await fake(method, path, data);
    if (signal?.aborted) throw new DOMException('Stopped', 'AbortError');
    if (hit instanceof Error) throw hit;
    if (hit !== undefined) return hit;
  }
  const url = method === 'GET' ? path + (path.includes('?') ? '&' : '?') + 'n=' + Date.now().toString(36) : path;
  const headers = { Accept: 'application/json' };
  const bytes = typeof Blob !== 'undefined' && data instanceof Blob;
  if (data !== undefined) headers['Content-Type'] = bytes ? 'application/octet-stream' : 'application/json';
  let res;
  try {
    res = await fetch(url, { method, signal, cache: 'no-store', headers, body: data === undefined ? undefined : bytes ? data : JSON.stringify(data) });
  } catch (e) {
    if (e.name === 'AbortError') throw e;
    throw new Error('The camera did not answer');
  }
  let body = null;
  try {
    body = await res.json();
  } catch {
    /* an answer without JSON */
  }
  if (!res.ok) {
    const denied = res.status === 401 || res.status === 403;
    const err = new Error((body && body.error) || (denied ? (method === 'GET' ? 'Your user is not allowed to see this' : 'Your user is not allowed to do this') : `The camera answered with an error (${res.status})`));
    err.status = res.status;
    throw err;
  }
  return body;
}

/**
 * Watches a stream of server-sent events. `onEvent` gets each message as an object; `onState`
 * gets "open", "waiting" (not connected, trying again) or "error" with an Error.
 * Returns a function that stops it.
 * A lost connection is opened again after 1, 2, 5, 10, then every 30 seconds, each time with
 * another address: AXIS OS blocks a client that asks for the same address too often.
 */
export function watch(path, onEvent, onState = () => {}) {
  const waits = [1, 2, 5, 10, 30];
  let stopped = false;
  let source = null;
  let timer = null;
  let tries = 0;
  async function start() {
    if (fake) {
      const hit = await fake('WATCH', path);
      if (stopped) return;
      if (hit instanceof Error) return onState('error', hit);
      if (hit !== undefined) {
        onState('open');
        let i = 0;
        timer = setInterval(() => onEvent(hit.make(i++)), hit.every);
        return;
      }
    }
    source = new EventSource(path + (path.includes('?') ? '&' : '?') + 'n=' + Date.now().toString(36));
    source.addEventListener('ready', () => { tries = 0; onState('open'); });
    source.addEventListener('failed', (m) => { stopped = true; source.close(); onState('error', new Error(m.data)); });
    source.onmessage = (m) => {
      let data;
      try { data = JSON.parse(m.data); } catch { return; }
      onEvent(data);
    };
    source.onerror = () => {
      source.close();
      if (stopped) return;
      onState('waiting');
      timer = setTimeout(start, waits[Math.min(tries++, waits.length - 1)] * 1000);
    };
  }
  start();
  return () => {
    stopped = true;
    source?.close();
    clearInterval(timer);
    clearTimeout(timer);
  };
}
