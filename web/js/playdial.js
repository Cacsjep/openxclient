// The button Play / Pause of the Archive with the speed as an arc round it (owner's choice, 2026-12-20): eight parts from
// the slowest at the left to the fastest at the right, the number in the opening below. Play is always play and pause.
import { h, svg } from './util.js';

export const SPEEDS = [0.25, 0.5, 1, 2, 4, 8, 16, 32];
export const speedText = (s) => ({ 0.25: '¼×', 0.5: '½×' }[s] || `${s}×`);

// A triangle looks centred a little right of the middle of its box.
const I = { play: svg('M8,5.14V19.14L19,12.14L8,5.14Z').replace('0 0 24 24', '0.4 0.14 24 24'),
  pause: svg('M14,19H18V5H14M6,19H10V5H6V19Z') };
const FROM = -140; // degrees from the top, clockwise
const STEP = 280 / SPEEDS.length;
const point = (deg, r) => { const a = ((deg - 90) * Math.PI) / 180; return `${(28 + r * Math.cos(a)).toFixed(2)} ${(28 + r * Math.sin(a)).toFixed(2)}`; };
const arc = (r, a, b) => `M${point(a, r)}A${r} ${r} 0 0 1 ${point(b, r)}`;
// Each part is a thin line, and an unseen broad one that takes the press.
const ARC = `<svg viewBox="0 0 56 56" aria-hidden="true">${SPEEDS.map((_, i) => {
  const a = FROM + i * STEP;
  return `<g><path class="hit" d="${arc(27, a, a + STEP)}"/><path class="arc" d="${arc(24.5, a + 5, a + STEP - 5)}"/></g>`;
}).join('')}</svg>`;

/**
 * `onPlay()` at a press of Play, `onSpeed(speed)` when another speed was chosen. `.paint({ playing, speed, back })` shows how
 * it stands; with `says` there is no speed to choose and the words stand in its place (time-lapse).
 */
export function playDial({ onPlay, onSpeed }) {
  let speed = 1;
  let shown = '';
  let drag = false;
  let turned = 0;
  let fixed = ''; // `says` of the last paint
  const play = h('button', { class: 'vw-play', type: 'button', onclick: () => onPlay() });
  const number = h('button', { class: 'vw-dial-n', type: 'button', onclick: () => choose(1) });
  const ring = h('span', { class: 'vw-arc', role: 'slider', tabindex: '0', 'aria-label': 'Speed', 'aria-valuemin': '0', 'aria-valuemax': String(SPEEDS.length - 1), prop: { innerHTML: ARC } });
  const parts = [...ring.querySelectorAll('g')];
  const el = h('div', { class: 'vw-dial', role: 'group', 'aria-label': 'Play and speed' }, ring, play, number);
  const choose = (s) => { if (!fixed && s !== speed) onSpeed(s); };
  const by = (d) => choose(SPEEDS[Math.max(0, Math.min(SPEEDS.length - 1, SPEEDS.indexOf(speed) + d))]);
  const partAt = (e) => {
    const r = el.getBoundingClientRect();
    const deg = (Math.atan2(e.clientX - (r.left + r.width / 2), r.top + r.height / 2 - e.clientY) * 180) / Math.PI;
    return Math.max(0, Math.min(SPEEDS.length - 1, Math.floor((deg - FROM) / STEP)));
  };
  // The part under the pointer, and its speed in place of the one that is set.
  const point_ = (i) => { if (fixed) return; parts.forEach((g, k) => g.classList.toggle('at', k === i)); number.textContent = i === null ? number.dataset.now || '' : speedText(SPEEDS[i]); };
  ring.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    drag = true;
    ring.setPointerCapture(e.pointerId);
    choose(SPEEDS[partAt(e)]);
  });
  ring.addEventListener('pointermove', (e) => { const i = partAt(e); if (drag) choose(SPEEDS[i]); point_(i); });
  for (const end of ['pointerup', 'pointercancel']) ring.addEventListener(end, () => { drag = false; });
  ring.addEventListener('pointerleave', () => point_(null));
  // By keyboard up and down; left and right stay one picture back and on.
  ring.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
    e.preventDefault();
    e.stopPropagation();
    by(e.key === 'ArrowUp' ? 1 : -1);
  });
  el.addEventListener('contextmenu', (e) => { e.preventDefault(); choose(1); });
  el.addEventListener('wheel', (e) => {
    e.preventDefault();
    const now = performance.now();
    if (now - turned < 90 || !e.deltaY) return; // a touchpad sends many
    turned = now;
    by(e.deltaY < 0 ? 1 : -1);
  }, { passive: false });
  return {
    el,
    paint({ playing, speed: s, back, says = '' }) {
      // Only when it changes: an icon that is built anew under a pressed pointer takes the press with it (no click follows).
      const now = `${playing}|${s}|${back}|${says}`;
      if (now === shown) return;
      const was = shown.split('|')[0];
      shown = now;
      speed = s;
      fixed = says;
      el.classList.toggle('fixed', !!says);
      ring.setAttribute('aria-disabled', String(!!says));
      ring.tabIndex = says ? -1 : 0;
      if (was !== String(playing)) {
        play.innerHTML = playing ? I.pause : I.play;
        play.dataset.tip = playing ? 'Pause (Space)' : 'Play (Space)';
        play.setAttribute('aria-label', play.dataset.tip);
      }
      const at = SPEEDS.indexOf(s);
      const text = says || `${back ? '−' : ''}${speedText(s)}`;
      parts.forEach((g, k) => { g.classList.toggle('on', !says && k <= at); if (says) g.classList.remove('at'); });
      el.classList.toggle('other', !says && (s !== 1 || back));
      number.dataset.now = text;
      if (!parts.some((g) => g.classList.contains('at'))) number.textContent = text;
      if (says) delete number.dataset.tip; else number.dataset.tip = s === 1 ? 'Speed (+ and −)' : 'Back to normal speed';
      number.setAttribute('aria-label', says || `Speed ${text}`);
      ring.setAttribute('aria-valuenow', String(at));
      ring.setAttribute('aria-valuetext', `${text}${s > 4 || back ? ', key frames only' : ''}`);
    },
  };
}
