// Moving a PTZ camera: a layer over its live picture (src/ptz.rs is the other end).
// A camera that was told to move goes on until it is told to stop. So this layer says "still
// moving" twice a second while the pointer is down, and stops on release, when the window
// loses the focus, when the tab is hidden and when the layer goes. Should all of that fail,
// the service stops the camera two seconds after the last word.
import { h, matches, toast } from './util.js';
import { get, report } from './api.js';
import { formDialog } from './ui.js';

const svg = (d) => `<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="${d}"/></svg>`;
const ARROW = svg('M7.41,15.41L12,10.83L16.59,15.41L18,14L12,8L6,14L7.41,15.41Z');
const HOME = svg('M10,20V14H14V20H19V12H22L12,3L2,12H5V20H10Z');
const PLUS = svg('M19,13H13V19H11V13H5V11H11V5H13V11H19V13Z');
const MINUS = svg('M19,13H5V11H19V13Z');
const PRESET = svg('M17,3H7A2,2 0 0,0 5,5V21L12,18L19,21V5C19,3.89 18.1,3 17,3Z');
const KEEP_EVERY = 500; // ms between two "still moving"
const SEND_EVERY = 210; // a changed direction goes out at most this often (five a second, with room)
const PAD_SPEED = 0.5;
const WHEEL_SPEED = 0.8;
const WHEEL_FOR = 450; // one notch of the wheel zooms for this long

/**
 * The layer for one camera. `picture()` gives the canvas with the live picture (for the place
 * of a press in the picture), `fills()` whether it is stretched to the whole cell. Answers { el, destroy }.
 */
export function ptzLayer({ cameraId, name, picture, fills = () => false }) {
  let ws = null;
  let dead = false;
  let ready = false;
  let caps = { center: false, home: false, diagonal: true, preset: false };
  let want = null; // the move the pointer asks for right now
  let keyOn = null; // the element a held key moves the camera from
  let sent = null;
  let sentAt = 0;
  let keep = null;
  let later = null;
  let wheelEnd = null;
  let saidAt = 0;
  let presetsFor = null;
  // The recording server refused the move (someone with a higher priority has the camera):
  // nothing more is asked while this gesture lasts. Letting go ends it; the next one tries again.
  let refused = false;
  let fatal = false; // the service said this camera cannot be moved by this user at all: not connected again
  let tries = 0;
  let again = null;

  const status = h('span', { class: 'ptz-say', role: 'status' });
  const knob = h('i', {});
  const ring = h('div', { class: 'ptz-ring', 'data-tip': 'Drag to move: the further, the faster' }, knob);
  const dir = (label, pan, tilt, turn) => h('button', { class: 'ptz-b', type: 'button', 'aria-label': label, 'data-tip': label, style: `--turn:${turn}deg`, dataset: { pan, tilt }, prop: { innerHTML: ARROW } });
  const pad = h('div', { class: 'ptz-pad' },
    dir('Up and left', -1, 1, -45), dir('Up', 0, 1, 0), dir('Up and right', 1, 1, 45),
    dir('Left', -1, 0, -90), h('button', { class: 'ptz-b home', type: 'button', 'aria-label': 'Home position', 'data-tip': 'Home position', hidden: true, prop: { innerHTML: HOME } }), dir('Right', 1, 0, 90),
    dir('Down and left', -1, -1, -135), dir('Down', 0, -1, 180), dir('Down and right', 1, -1, 135));
  const zoomIn = h('button', { class: 'ptz-b', type: 'button', 'aria-label': 'Zoom in', 'data-tip': 'Zoom in', dataset: { zoom: 1 }, prop: { innerHTML: PLUS } });
  const zoomOut = h('button', { class: 'ptz-b', type: 'button', 'aria-label': 'Zoom out', 'data-tip': 'Zoom out', dataset: { zoom: -1 }, prop: { innerHTML: MINUS } });
  const presets = h('button', { class: 'ptz-b', type: 'button', 'aria-label': 'Presets', 'data-tip': 'Go to a preset', prop: { innerHTML: PRESET } });
  const side = h('div', { class: 'ptz-side' }, zoomIn, zoomOut, presets);
  const el = h('div', { class: 'ptz', tabindex: '0', 'aria-label': `Move ${name}` }, ring, h('div', { class: 'ptz-tools' }, pad, side), status);
  const home = pad.querySelector('.home');

  let quiet = null; // a word of what is going on goes again by itself; what came after it stays
  const say = (text, bad = false) => { clearTimeout(quiet); status.textContent = text; status.classList.toggle('bad', bad); status.hidden = !text; };
  const send = (m) => { try { if (ws && ws.readyState === 1) { ws.send(JSON.stringify(m)); return true; } } catch { /* the close that follows is handled */ } return false; };
  const same = (a, b) => a && b && a.pan === b.pan && a.tilt === b.tilt && a.zoom === b.zoom;

  /** Sends what the pointer asks for: a new direction not more often than the service lets through. */
  function push() {
    clearTimeout(later);
    if (!want) return;
    const now = performance.now();
    if (!same(want, sent) && now - sentAt < SEND_EVERY) { later = setTimeout(push, SEND_EVERY - (now - sentAt)); return; }
    sent = want;
    sentAt = now;
    send({ type: 'move', ...want });
  }
  function move(m) {
    const r = (v) => Math.round(v * 20) / 20;
    if (refused) return undefined;
    want = { pan: r(m.pan || 0), tilt: r(m.tilt || 0), zoom: r(m.zoom || 0) };
    if (!want.pan && !want.tilt && !want.zoom) return stop();
    if (!keep) keep = setInterval(() => { if (want) { sent = null; push(); } }, KEEP_EVERY);
    return push();
  }
  function stop() {
    clearInterval(keep);
    clearTimeout(later);
    clearTimeout(wheelEnd);
    keep = later = wheelEnd = null;
    const was = want || sent || refused;
    want = sent = null;
    refused = false;
    if (was) send({ type: 'stop' });
    knob.style.transform = '';
    el.classList.remove('moving');
  }

  // The ring: from its middle, the direction and how far.
  ring.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || !ready) return;
    e.preventDefault();
    e.stopPropagation();
    ring.setPointerCapture(e.pointerId);
    const box = ring.getBoundingClientRect();
    const reach = box.width / 2;
    const at = (m) => {
      let dx = (m.clientX - box.left - reach) / reach;
      let dy = (m.clientY - box.top - reach) / reach;
      const far = Math.hypot(dx, dy);
      if (far > 1) { dx /= far; dy /= far; }
      knob.style.transform = `translate(${dx * reach * 0.7}px, ${dy * reach * 0.7}px)`;
      if (far < 0.15) return stopMove();
      // Without diagonal moves the stronger direction wins.
      if (!caps.diagonal) { if (Math.abs(dx) >= Math.abs(dy)) dy = 0; else dx = 0; }
      return move({ pan: dx, tilt: -dy, zoom: 0 });
    };
    const stopMove = () => { if (want) { const k = knob.style.transform; stop(); knob.style.transform = k; } };
    el.classList.add('moving');
    at(e);
    const moved = (m) => at(m);
    const end = () => { ring.removeEventListener('pointermove', moved); stop(); };
    ring.addEventListener('pointermove', moved);
    ring.addEventListener('pointerup', end, { once: true });
    // Follows on every release and every cancelled press: nothing of this gesture stays behind.
    ring.addEventListener('lostpointercapture', end, { once: true });
  });

  // The buttons: held down they move, let go they stop.
  for (const b of [...pad.querySelectorAll('[data-pan]'), zoomIn, zoomOut]) {
    b.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || !ready) return;
      e.preventDefault();
      e.stopPropagation();
      b.setPointerCapture(e.pointerId);
      el.classList.add('moving');
      move(b.dataset.zoom ? { zoom: Number(b.dataset.zoom) * PAD_SPEED } : { pan: Number(b.dataset.pan) * PAD_SPEED, tilt: Number(b.dataset.tilt) * PAD_SPEED });
      const end = () => stop();
      b.addEventListener('pointerup', end, { once: true });
      b.addEventListener('lostpointercapture', end, { once: true });
    });
    b.addEventListener('click', (e) => e.stopPropagation());
    b.addEventListener('dblclick', (e) => e.stopPropagation());
    // By keyboard: held down (Space or Enter) it moves, let go it stops, as with the pointer.
    b.addEventListener('keydown', (e) => {
      if ((e.key !== ' ' && e.key !== 'Enter') || !ready) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      keyOn = b;
      el.classList.add('moving');
      move(b.dataset.zoom ? { zoom: Number(b.dataset.zoom) * PAD_SPEED } : { pan: Number(b.dataset.pan) * PAD_SPEED, tilt: Number(b.dataset.tilt) * PAD_SPEED });
    });
    b.addEventListener('keyup', (e) => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); keyOn = null; stop(); } });
    // Losing the focus ends a move that a key of this button began, and no other: a press of the
    // pointer elsewhere moves the focus too (in Firefox at once), and must not stop what it just started.
    b.addEventListener('blur', () => { if (keyOn === b) { keyOn = null; if (want) stop(); } });
  }
  // On the layer itself the arrow keys move and + and − zoom, while they are held.
  const KEYS = { ArrowLeft: { pan: -PAD_SPEED }, ArrowRight: { pan: PAD_SPEED }, ArrowUp: { tilt: PAD_SPEED }, ArrowDown: { tilt: -PAD_SPEED }, '+': { zoom: PAD_SPEED }, '=': { zoom: PAD_SPEED }, '-': { zoom: -PAD_SPEED } };
  el.addEventListener('keydown', (e) => {
    if (e.target !== el || !KEYS[e.key] || !ready || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;
    keyOn = el;
    el.classList.add('moving');
    move(KEYS[e.key]);
  });
  el.addEventListener('keyup', (e) => { if (e.target === el && KEYS[e.key]) { e.preventDefault(); e.stopPropagation(); keyOn = null; stop(); } });
  el.addEventListener('blur', () => { if (keyOn === el) { keyOn = null; if (want) stop(); } });
  home.addEventListener('click', (e) => { e.stopPropagation(); stop(); if (send({ type: 'home' })) say('Going to the home position…'); });
  presets.addEventListener('click', (e) => { e.stopPropagation(); stop(); send({ type: 'presets' }); presetsFor = 'list'; });
  for (const b of [home, presets, ring]) b.addEventListener('dblclick', (e) => e.stopPropagation());

  // The wheel: a short zoom per notch; notches that follow each other are one longer zoom.
  el.addEventListener('wheel', (e) => {
    if (!ready || !e.deltaY) return;
    e.preventDefault();
    clearTimeout(wheelEnd);
    move({ zoom: e.deltaY < 0 ? WHEEL_SPEED : -WHEEL_SPEED });
    wheelEnd = setTimeout(stop, WHEEL_FOR);
  }, { passive: false });

  // A press on the picture itself: that point becomes its middle (when the camera can).
  el.addEventListener('click', (e) => {
    if (e.target !== el || !ready || !caps.center || e.detail > 1) return;
    const canvas = picture();
    if (!canvas || canvas.width < 32) return;
    const box = el.getBoundingClientRect();
    // The picture is fitted into the cell: where it really is.
    const k = Math.min(box.width / canvas.width, box.height / canvas.height);
    const [w, ht] = [canvas.width * k, canvas.height * k];
    const full = fills();
    // A stretched picture is the whole layer; the place in it is said in the shape the camera sees.
    const px = full ? ((e.clientX - box.left) / box.width) * w : e.clientX - box.left - (box.width - w) / 2;
    const py = full ? ((e.clientY - box.top) / box.height) * ht : e.clientY - box.top - (box.height - ht) / 2;
    if (px < 0 || py < 0 || px > w || py > ht) return;
    send({ type: 'center', width: Math.round(w), height: Math.round(ht), x: Math.round(px), y: Math.round(py) });
  });

  function connect() {
    const url = new URL(`api/ptz/${encodeURIComponent(cameraId)}`, document.baseURI);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    const socket = new WebSocket(url);
    ws = socket;
    say('Connecting…');
    socket.onmessage = (e) => {
      if (ws !== socket || typeof e.data !== 'string') return;
      let m = null;
      try { m = JSON.parse(e.data); } catch { return; }
      if (m.type === 'ready') { ready = true; tries = 0; el.classList.add('ready'); say(''); }
      else if (m.type === 'moving') say('');
      else if (m.type === 'stopped') { if (m.text) { stop(); say(m.text, true); } }
      else if (m.type === 'done') say(m.what === 'preset' ? `Going to ${m.name}…` : m.what === 'home' ? 'Going to the home position…' : '');
      else if (m.type === 'presets') { if (presetsFor) { presetsFor = null; pickPreset(m.presets || [], m.allowed !== false); } }
      else if (m.type === 'error') {
        want = sent = null;
        clearInterval(keep);
        clearTimeout(later);
        keep = later = null;
        if (m.refused) refused = true;
        say(m.text, true);
        // The same sentence is not said in a toast again and again while the pointer is held.
        if (performance.now() - saidAt > 4000) { saidAt = performance.now(); toast(m.text, { kind: 'bad' }); }
        if (m.fatal) { ready = false; fatal = true; }
      }
      if (m.type === 'done' || m.type === 'moving') quiet = setTimeout(() => { if (!want) say(''); }, 2500);
    };
    socket.onclose = (e) => {
      if (ws !== socket) return;
      ws = null;
      if (e.code === 1006 && !dead) report('socket', 'PTZ: the connection broke');
      ready = false;
      el.classList.remove('ready');
      want = sent = null;
      refused = false;
      clearInterval(keep);
      keep = null;
      if (dead) return;
      // Connected again by itself (the service restarted, the network broke), a few times and each time later; not after the service said why not.
      if (fatal || tries >= 6) { say('No connection for moving the camera.', true); return; }
      tries += 1;
      say('No connection for moving the camera. Connecting again…', true);
      again = setTimeout(() => { if (!dead && !ws) connect(); }, Math.min(20000, 1500 * 2 ** (tries - 1)));
    };
  }

  async function pickPreset(list, allowed) {
    if (!list.length) return toast('This camera has no presets. Presets are made in XProtect.', { kind: 'bad' });
    if (!allowed) return toast('Milestone does not allow you to send this camera to a preset.', { kind: 'bad' });
    let picked = null;
    const rows = h('div', { class: 'group ptz-presets' });
    const find = h('ak-field', { type: 'search', placeholder: 'Search presets…' });
    const paint = () => {
      const shown = list.filter((p) => matches(p, find.value || ''));
      rows.replaceChildren(...(shown.length ? shown.map((p) => h('button', { class: `row${p === picked ? ' on' : ''}`, type: 'button', 'aria-pressed': p === picked ? 'true' : 'false', onclick: () => { picked = p; paint(); } }, h('span', { class: 'grow title' }, p))) : [h('ak-empty', { heading: 'No preset with this name' })]));
    };
    find.addEventListener('input', paint);
    paint();
    await formDialog({ title: `Presets of ${name}`, body: [find, rows], enter: false, primary: { label: 'Go to preset', run: () => {
      if (!picked) throw new Error('Pick a preset first.');
      if (!send({ type: 'preset', name: picked })) throw new Error('There is no connection for moving the camera.');
    } } });
    return undefined;
  }

  const away = () => stop();
  const hidden = () => { if (document.hidden) stop(); };
  window.addEventListener('blur', away);
  window.addEventListener('pagehide', away);
  document.addEventListener('visibilitychange', hidden);
  el.addEventListener('keydown', (e) => { if (e.key === 'Escape') stop(); });

  get(`ptz/${encodeURIComponent(cameraId)}/capabilities`).then((c) => {
    if (dead) return;
    caps = { center: !!c.center, home: !!c.home, diagonal: c.diagonal !== false, preset: !!c.preset };
    home.hidden = !caps.home;
    el.classList.toggle('can-center', caps.center);
    for (const b of pad.querySelectorAll('[data-pan]')) if (Number(b.dataset.pan) && Number(b.dataset.tilt)) b.style.visibility = caps.diagonal ? '' : 'hidden';
  }, () => {});
  connect();

  return {
    el,
    destroy() {
      if (dead) return;
      stop();
      dead = true;
      clearTimeout(again);
      window.removeEventListener('blur', away);
      window.removeEventListener('pagehide', away);
      document.removeEventListener('visibilitychange', hidden);
      const socket = ws;
      ws = null;
      try { socket?.close(); } catch { /* gone already */ }
      el.remove();
    },
  };
}
