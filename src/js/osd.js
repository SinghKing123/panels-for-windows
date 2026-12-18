// The volume pop-up for the volume keys.
import { Glass, luminance } from './glass.js';
import { listen, loadSnapshot, applyTheme } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);
const glass = new Glass($('glass'), {
  blur: 14, refract: 16, bevel: 16, k: 0, shadow: 0.25, chroma: 0.18, sat: 1.6,
});
const THEME = { dark: [0.03, 0.035, 0.06, 0.3], light: [1, 1, 1, 0.4] };
const root = $('root');

function show(info) {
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
