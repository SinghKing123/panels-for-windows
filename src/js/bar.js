import { Glass } from './glass.js';
import { invoke, listen, wallpaperBackdrop, applyTheme, setText, setHTML, prop } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);

const glass = new Glass($('glass'), {
  blur: 2.5, refract: 9, bevel: 8, k: 9, shadow: 0.16, chroma: 0.16, sat: 1.4,
});
const backdrop = await wallpaperBackdrop(glass, (lum) => applyTheme(glass, lum));

const LABEL = window.__TAURI__.window.getCurrentWindow().label;
function setAway(away) {
  document.body.classList.toggle('away', away);
  glass.kick(900);
}
setAway(!(await invoke('edge_shown', { label: LABEL })));
listen(`${LABEL}:edge`, (e) => setAway(!e.payload));

let state = await invoke('get_state');
apply(state);
listen('panels:state', (e) => { state = e.payload; apply(state); });

function apply(s) {
  setText($('app'), s.fgName || 'Desktop');

  const n = s.net || {};
  if (n.kind === 'wifi') setHTML($('net'), I.wifi(n.bars, !n.internet));
  else if (n.kind === 'ethernet') setHTML($('net'), I.ethernet());
  else setHTML($('net'), I.wifi(0, true));
  prop($('netIt'), 'title', n.kind === 'none' || !n.kind
    ? 'Not connected'
    : `${n.name || (n.kind === 'wifi' ? 'Wi-Fi' : 'Ethernet')}${n.internet ? '' : ' (no internet)'}`);

  setHTML($('vol'), I.volume(s.volume, s.muted));
  prop($('volIt'), 'title', s.muted ? 'Muted (scroll to change)' : `Volume ${Math.round(s.volume * 100)}% (scroll to change)`);

  const b = s.battery || {};
  prop($('batIt'), 'hidden', !b.present);
  if (b.present) {
    setHTML($('bat'), I.battery(b.percent, b.charging, b.percent <= 15));
    setText($('batPct'), `${b.percent}%`);
    prop($('batIt'), 'title', b.charging ? 'Charging' : b.plugged ? 'Plugged in' : 'On battery');
  }

  const m = s.media;
  prop($('media'), 'hidden', !m);
  if (m) {
    const art = $('art');
    const src = `http://snap.localhost/art?v=${m.art}`;
    if (art.dataset.v !== String(m.art)) {
      art.dataset.v = String(m.art);
      art.classList.remove('none');
      art.onerror = () => art.classList.add('none');
      art.src = src;
    }
    setHTML($('track'), `${esc(m.title)}${m.artist ? ` <span class="by">· ${esc(m.artist)}</span>` : ''}`);
    setHTML($('mPlay'), m.playing ? I.pause() : I.play());
  }

  backdrop.check(s.wallpaper);
}

function esc(t) {
  return String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
}

setHTML($('mPrev'), I.prev());
setHTML($('mNext'), I.next());

function clock() {
  const d = new Date();
  const day = d.toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
  const time = d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  setText($('clock'), `${day}   ${time}`);
}
clock();
setInterval(clock, 1000);

$('orb').addEventListener('click', () => invoke('open_start'));
$('app').addEventListener('click', () => invoke('toggle_launcher'));
for (const id of ['netIt', 'volIt', 'batIt']) {
  $(id).addEventListener('click', () => invoke('toggle_cc', { view: 'main' }));
}
$('clockIt').addEventListener('click', () => invoke('toggle_cc', { view: 'cal' }));
$('clockIt').title = 'Calendar';

// ---------------------------------------------------------------- tray icons

const MAX_TRAY = 8;
let trayList = [];
let trayOpen = false;
const trayEls = new Map();

function trayButton(id) {
  const b = document.createElement('button');
  b.className = 'it ti';
  b.innerHTML = '<i class="bub" data-glass></i><img alt="">';
  const where = () => {
    const r = b.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  };
  b.addEventListener('click', () => invoke('tray_click', { id, button: 'left', ...where() }));
  b.addEventListener('dblclick', () => invoke('tray_click', { id, button: 'double', ...where() }));
  b.addEventListener('contextmenu', (e) => { e.preventDefault(); invoke('tray_click', { id, button: 'right', ...where() }); });
  b.addEventListener('auxclick', (e) => { if (e.button === 1) invoke('tray_click', { id, button: 'middle', ...where() }); });
  return b;
}

function renderTray(list) {
  trayList = list || [];
  const box = $('tray');
  const many = trayList.length > MAX_TRAY;
  const shown = many && !trayOpen ? trayList.slice(0, MAX_TRAY - 1) : trayList;
  const keep = new Set(shown.map((t) => t.id));
  for (const [id, el] of trayEls) {
    if (!keep.has(id)) { el.remove(); trayEls.delete(id); }
  }
  let prev = null;
  for (const t of shown) {
    let el = trayEls.get(t.id);
    if (!el) { el = trayButton(t.id); trayEls.set(t.id, el); }
    const img = el.lastChild;
    const src = `http://snap.localhost/tray/${encodeURIComponent(t.id)}?v=${t.v}`;
    if (img.dataset.src !== src) { img.dataset.src = src; img.src = src; }
    prop(el, 'title', t.tip || '');
    const want = prev ? prev.nextSibling : box.firstChild;
    if (want !== el) box.insertBefore(el, want);
    prev = el;
  }
  let more = $('trayMore');
  if (many) {
    if (!more) {
      more = document.createElement('button');
      more.id = 'trayMore';
      more.className = 'it ti more';
      more.innerHTML = '<i class="bub" data-glass></i><span class="ic"></span>';
      more.addEventListener('click', () => { trayOpen = !trayOpen; renderTray(trayList); });
    }
    setHTML(more.lastChild, trayOpen ? I.forward() : I.back());
    prop(more, 'title', trayOpen ? 'Fewer icons' : `${trayList.length - (MAX_TRAY - 1)} more`);
    box.appendChild(more);
  } else if (more) {
    more.remove();
  }
  box.classList.toggle('has', trayList.length > 0);
}

renderTray(await invoke('tray_list'));
listen('panels:tray', (e) => renderTray(e.payload));
$('volIt').addEventListener('wheel', (e) => {
  const v = Math.min(1, Math.max(0, (state.volume || 0) + (e.deltaY < 0 ? 0.04 : -0.04)));
  state.volume = v;
  setHTML($('vol'), I.volume(v, false));
  invoke('set_volume', { v });
}, { passive: true });
$('mPlay').addEventListener('click', (e) => { e.stopPropagation(); invoke('media', { op: 'toggle' }); });
$('mPrev').addEventListener('click', (e) => { e.stopPropagation(); invoke('media', { op: 'prev' }); });
$('mNext').addEventListener('click', (e) => { e.stopPropagation(); invoke('media', { op: 'next' }); });
$('track').addEventListener('click', () => invoke('media', { op: 'toggle' }));
