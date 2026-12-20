// The pop-up low on the screen: the volume (volume keys), or a short note
// such as the full-screen mode after Win+Shift+F11 or a timer running out.
import { Glass, luminance } from './glass.js';
import { listen, loadSnapshot, applyTheme } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);
const glass = new Glass($('glass'), {
  blur: 14, refract: 16, bevel: 16, k: 0, shadow: 0.25, chroma: 0.18, sat: 1.6,
});
const THEME = { dark: [0.03, 0.035, 0.06, 0.3], light: [1, 1, 1, 0.4] };
const root = $('root');

// Fill: arrows out to the corners. Fit: a window between a bar and a Dock.
const FILL = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg>';
const FIT = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3.5h18M7 20.5h10"/><rect x="4" y="7" width="16" height="10" rx="2"/></svg>';

function show(info) {
  document.body.classList.toggle('note', info.kind === 'fit' || info.kind === 'timer');
  if (info.kind === 'timer') {
    $('ic').innerHTML = I.timer();
    $('msg').textContent = info.label ? `Time's up: ${info.label}` : "Time's up";
    glass.kick(400);
    return;
  }
  if (info.kind === 'fit') {
    $('ic').innerHTML = info.fit ? FIT : FILL;
    $('msg').textContent = info.fit ? 'Apps fit between the bars' : 'Apps fill the screen';
    glass.kick(400);
    return;
  }
  const v = info.muted ? 0 : info.v;
  $('ic').innerHTML = I.volume(info.v, info.muted);
  $('fill').style.width = `${Math.round(v * 100)}%`;
  $('num').textContent = info.muted ? 'Muted' : `${Math.round(info.v * 100)}`;
  glass.kick(400);
}

listen('osd:show', async (e) => {
  const p = e.payload;
  root.classList.remove('open', 'out');
  glass.fit();
  show(p.info);
  const snap = await loadSnapshot('osd', p);
  if (snap) {
    glass.setSource(snap.data, snap.w, snap.h);
    applyTheme(glass, luminance(snap.data, snap.w, snap.h), THEME);
  }
  requestAnimationFrame(() => { root.classList.add('open'); glass.kick(700); });
});
listen('osd:update', (e) => show(e.payload));
listen('osd:hide', () => {
  root.classList.add('out');
  root.classList.remove('open');
  glass.kick(300);
  setTimeout(() => glass.release(), 240);
});
