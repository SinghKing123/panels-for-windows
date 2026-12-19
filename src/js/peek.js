// Window previews above a Dock icon: one card per window of that app, with a
// live picture Windows draws on top of the card. Click a card to go to the
// window; the × (or a middle click) closes it.
import { Glass, luminance } from './glass.js';
import { invoke, listen, loadSnapshot, applyTheme, iconUrl } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 18, refract: 22, bevel: 18, k: 0, shadow: 0, chroma: 0.2, sat: 1.6,
});
const THEME = { dark: [0.03, 0.035, 0.06, 0.42], light: [1, 1, 1, 0.5] };
const root = $('root');

const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

listen('peek:show', async (e) => {
  const p = e.payload;
  if (!p.again) root.classList.remove('open');
  glass.fit();
  $('cards').innerHTML = p.cards.map((c) => {
    const t = c.thumb;
    const shot = t
      ? `<div class="shot" style="left:${t[0]}px;top:${t[1]}px;width:${t[2]}px;height:${t[3]}px"></div>`
      : `<div class="big"><img src="${iconUrl(p.key, 128)}" alt=""></div>`;
    return `<div class="card" data-h="${c.hwnd}" style="left:${c.x}px;top:${c.y}px;width:${p.cw}px;height:${p.ch}px">
      <div class="cap"><img src="${iconUrl(p.key, 64)}" alt=""><span>${esc(c.title)}</span>
        <button class="x" title="Close window">${I.close()}</button></div>
      ${shot}
    </div>`;
  }).join('');
  const snap = await loadSnapshot('peek', p);
  if (snap) {
    glass.setSource(snap.data, snap.w, snap.h);
    applyTheme(glass, luminance(snap.data, snap.w, snap.h), THEME);
  }
  requestAnimationFrame(() => { root.classList.add('open'); glass.kick(500); });
});

listen('peek:hide', () => {
  root.classList.remove('open');
  $('cards').innerHTML = '';
  glass.release();
});

const hwndOf = (el) => Number(el.closest('.card')?.dataset.h || 0);

document.addEventListener('click', (e) => {
  const h = hwndOf(e.target);
  if (!h) return;
  if (e.target.closest('.x')) {
    e.target.closest('.card').classList.add('closing');
    invoke('peek_close', { hwnd: h });
  } else {
    invoke('peek_pick', { hwnd: h });
  }
});
document.addEventListener('auxclick', (e) => {
  const h = hwndOf(e.target);
  if (e.button === 1 && h) {
    e.target.closest('.card').classList.add('closing');
    invoke('peek_close', { hwnd: h });
  }
});
