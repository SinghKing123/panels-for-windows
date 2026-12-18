// Alt+Tab: one glass panel with a card per window. Windows draws the live
// pictures of the windows on top of the cards; this page draws the rest.
import { Glass, luminance } from './glass.js';
import { invoke, listen, loadSnapshot, applyTheme, iconUrl } from './common.js';

const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 18, refract: 24, bevel: 22, k: 0, shadow: 0, chroma: 0.2, sat: 1.6,
});
const THEME = { dark: [0.03, 0.035, 0.06, 0.42], light: [1, 1, 1, 0.48] };
const root = $('root');
let cards = [];

const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

listen('switcher:show', async (e) => {
  const p = e.payload;
  cards = p.cards;
  root.classList.remove('open');
  glass.fit();
  $('cards').innerHTML = cards.map((c, i) => {
    const t = c.thumb;
    const shot = t
      ? `<div class="shot" style="left:${t[0]}px;top:${t[1]}px;width:${t[2]}px;height:${t[3]}px"></div>`
      : `<div class="big"><img src="${iconUrl(c.key, 128)}" alt=""></div>`;
    return `<div class="card${i === p.sel ? ' sel' : ''}" data-i="${i}" style="left:${c.x}px;top:${c.y}px;width:${p.cw}px;height:${p.ch}px">
      ${shot}
      <div class="cap"><img src="${iconUrl(c.key, 64)}" alt=""><span>${esc(c.title || c.name)}</span></div>
    </div>`;
  }).join('');
  const snap = await loadSnapshot('switcher', p);
  if (snap) {
    glass.setSource(snap.data, snap.w, snap.h);
    applyTheme(glass, luminance(snap.data, snap.w, snap.h), THEME);
  }
  requestAnimationFrame(() => { root.classList.add('open'); glass.kick(600); });
});

listen('switcher:select', (e) => {
  document.querySelectorAll('.card.sel').forEach((c) => c.classList.remove('sel'));
  document.querySelector(`.card[data-i="${e.payload}"]`)?.classList.add('sel');
});

listen('switcher:hide', () => {
  root.classList.remove('open');
  $('cards').innerHTML = '';
  glass.release();
});

document.addEventListener('mousemove', (e) => {
  const c = e.target.closest('.card');
  if (c && !c.classList.contains('sel')) invoke('switcher_hover', { i: +c.dataset.i });
});
document.addEventListener('click', (e) => {
  const c = e.target.closest('.card');
  if (c) invoke('switcher_pick', { i: +c.dataset.i });
});
