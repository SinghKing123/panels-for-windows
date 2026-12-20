import { Glass, luminance } from './glass.js';
import { invoke, listen, menu, loadSnapshot, applyTheme, setText, setHTML, throttle, prop, iconUrl, clockLeft } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 14, refract: 20, bevel: 18, k: 8, shadow: 0.3, chroma: 0.2, sat: 1.6,
});
const THEME = { dark: [0.035, 0.04, 0.065, 0.36], light: [1, 1, 1, 0.42] };
const root = $('root');
let state = null;
let cfg = null;
let view = 'main';

setHTML($('btI'), I.bluetooth());
setHTML($('darkI'), I.contrast());
setHTML($('briI'), I.sun());
setHTML($('pLock'), I.lock());
setHTML($('pSleep'), I.moon());
setHTML($('pRestart'), I.restart());
setHTML($('pShut'), I.power());
setHTML($('mPrev'), I.prev());
setHTML($('mNext'), I.next());
setHTML($('panI'), I.sliders());
setHTML($('calPrev'), I.back());
setHTML($('calNext'), I.forward());
setHTML($('wBack'), I.back());
setHTML($('sBack'), I.back());
setHTML($('xBack'), I.back());
setHTML($('awakeI'), I.cup());
setHTML($('timerI'), I.timer());

const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

// ---------------------------------------------------------------- pages

function show(v) {
  view = v;
  for (const el of document.querySelectorAll('.view')) el.hidden = el.id !== `v-${v}`;
  invoke('toggle_cc', { view: v });
  if (v === 'cal') { calMonth = new Date(); calMonth.setDate(1); drawCal(); }
  if (v === 'wifi') loadNets(true);
  if (v === 'settings') showOpts();
  if (v === 'main') loadWalls();
  if (v === 'mixer') loadMixer(true);
  glass.kick(700);
}
listen('cc:view', (e) => show(e.payload));

// ---------------------------------------------------------------- sliders

function slider(el, onChange) {
  const fill = el.querySelector('.fill');
  let dragging = false;
  const set = (v) => { fill.style.width = `${Math.round(v * 100)}%`; };
  const from = (e) => {
    const r = el.getBoundingClientRect();
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
  };
  el.addEventListener('pointerdown', (e) => {
    dragging = true;
    el.classList.add('drag');
    el.setPointerCapture(e.pointerId);
    const v = from(e); set(v); onChange(v);
  });
  el.addEventListener('pointermove', (e) => { if (dragging) { const v = from(e); set(v); onChange(v); } });
  const end = () => { dragging = false; el.classList.remove('drag'); };
  el.addEventListener('pointerup', end);
  el.addEventListener('pointercancel', end);
  el.addEventListener('wheel', (e) => {
    const cur = parseFloat(fill.style.width) / 100 || 0;
    const v = Math.min(1, Math.max(0, cur + (e.deltaY < 0 ? 0.05 : -0.05)));
    set(v); onChange(v);
  }, { passive: true });
  return { set: (v) => { if (!dragging) set(v); }, get dragging() { return dragging; } };
}

const vol = slider($('volS'), throttle((v) => {
  invoke('set_volume', { v });
  setHTML($('volI'), I.volume(v, false));
}, 40));
const bri = slider($('briS'), throttle((v) => invoke('set_brightness', { v: Math.round(v * 100) }), 150));

// ---------------------------------------------------------------- state

function apply(s) {
  state = s;
  const n = s.net || {};
  const on = n.kind && n.kind !== 'none';
  const radioOn = s.wifiRadio !== false;
  setHTML($('wifiI'), n.kind === 'ethernet' ? I.ethernet() : I.wifi(on ? n.bars : 0, !radioOn));
  $('wifiI').classList.toggle('on', n.kind === 'ethernet' ? true : radioOn);
  setText($('wifiN'), n.kind === 'ethernet' ? 'Ethernet' : 'Wi-Fi');
  setText($('wifiS'), !radioOn && n.kind !== 'ethernet' ? 'Off'
    : on ? `${n.name || (n.kind === 'wifi' ? 'Connected' : 'Ethernet')}${n.internet ? '' : ' (no internet)'}` : 'Not connected');
  if (view === 'wifi') $('wSw').classList.toggle('on', radioOn);

  prop($('btT'), 'hidden', s.bluetooth == null);
  $('btI').classList.toggle('on', !!s.bluetooth);
  setText($('btS'), s.bluetooth ? 'On' : 'Off');

  $('darkI').classList.toggle('on', !!s.dark);
  setText($('darkS'), s.dark ? 'On' : 'Off');

  $('awakeI').classList.toggle('on', !!s.awake);
  setText($('awakeS'), s.awake ? 'On' : 'Off');
  tickTimer();

  const b = s.battery || {};
  prop($('batT'), 'hidden', !b.present);
  setHTML($('batI'), I.battery(b.percent || 0, b.charging, (b.percent || 0) <= 15));
  $('batI').classList.toggle('on', !!b.charging);
  setText($('batP'), b.present ? `${b.percent}%` : '');
  setText($('batS'), b.charging ? 'Charging' : b.plugged ? 'Plugged in' : b.saver ? 'Battery saver on' : 'On battery');

  vol.set(s.muted ? 0 : s.volume);
  setHTML($('volI'), I.volume(s.volume, s.muted));
  master.set(s.muted ? 0 : s.volume);
  setHTML($('xMasterI'), I.volume(s.volume, s.muted));
  prop($('briT'), 'hidden', s.brightness == null);
  if (s.brightness != null) bri.set(s.brightness / 100);

  const m = s.media;
  prop($('mediaT'), 'hidden', !m);
  if (m) {
    setText($('mTitle'), m.title);
    setText($('mArtist'), m.artist || 'Now playing');
    setHTML($('mPlay'), m.playing ? I.pause() : I.play());
    const art = $('art');
    if (art.dataset.v !== String(m.art)) {
      art.dataset.v = String(m.art);
      art.style.visibility = 'visible';
      art.onerror = () => { art.style.visibility = 'hidden'; };
      art.src = `http://snap.localhost/art?v=${m.art}`;
    }
  }
  if (view === 'settings') showOpts();
}

listen('panels:state', (e) => apply(e.payload));

// ---------------------------------------------------------------- quick settings

$('wifiI').addEventListener('click', async () => {
  if (state?.net?.kind === 'ethernet') return show('wifi');
  await invoke('set_radio', { kind: 'wifi', on: state?.wifiRadio === false });
});
$('wifiGo').addEventListener('click', () => show('wifi'));
$('btI').addEventListener('click', () => invoke('set_radio', { kind: 'bluetooth', on: !state?.bluetooth }));
$('btGo').addEventListener('click', () => go('ms-settings:bluetooth'));
$('darkT').addEventListener('click', () => {
  const on = !state?.dark;
  $('darkI').classList.toggle('on', on);
  setText($('darkS'), on ? 'On' : 'Off');
  invoke('set_dark', { on });
});
$('batT').addEventListener('click', () => go('ms-settings:powersleep'));
$('awakeT').addEventListener('click', () => {
  const on = !state?.awake;
  $('awakeI').classList.toggle('on', on);
  setText($('awakeS'), on ? 'On' : 'Off');
  invoke('set_awake', { on });
});

// ---------------------------------------------------------------- timer

function tickTimer() {
  const t = state?.timer;
  $('timerI').classList.toggle('on', !!t);
  setText($('timerN'), t?.label || 'Timer');
  setText($('timerS'), t ? `${clockLeft(t.end - Date.now())} left` : 'Off');
}
setInterval(() => { if (state?.timer) tickTimer(); }, 250);

async function popup(items) {
  const { Menu, MenuItem, PredefinedMenuItem } = menu;
  const list = [];
  for (const it of items) list.push(it === '-' ? await PredefinedMenuItem.new({ item: 'Separator' }) : await MenuItem.new(it));
  await (await Menu.new({ items: list })).popup();
}

$('timerT').addEventListener('click', () => {
  if (state?.timer) {
    popup([
      { text: 'Add 1 minute', action: () => invoke('timer_add', { secs: 60 }) },
      { text: 'Add 5 minutes', action: () => invoke('timer_add', { secs: 300 }) },
      '-',
      { text: 'Cancel timer', action: () => invoke('timer_cancel') },
    ]);
    return;
  }
  const start = (m) => ({ text: m < 60 ? `${m} minute${m === 1 ? '' : 's'}` : `${m / 60} hour`, action: () => invoke('timer_start', { secs: m * 60 }) });
  popup([
    { text: 'Start a timer', enabled: false },
    '-',
    ...[1, 3, 5, 10, 15, 25, 30, 45, 60].map(start),
    '-',
    { text: 'Other lengths: type "timer 20 min" in search', enabled: false },
  ]);
});

// ---------------------------------------------------------------- volume for each app

const master = slider($('xMaster'), throttle((v) => {
  invoke('set_volume', { v });
  setHTML($('xMasterI'), I.volume(v, false));
  setHTML($('volI'), I.volume(v, false));
  vol.set(v);
}, 40));
let mixRows = new Map();
let mixKeys = '';

async function loadMixer(fresh) {
  if (view !== 'mixer') return;
  const list = await invoke('mixer_list');
  if (view !== 'mixer') return;
  const keys = list.map((a) => a.key).join('|');
  const box = $('mix');
  if (fresh || keys !== mixKeys) {
    mixKeys = keys;
    mixRows = new Map();
    box.innerHTML = list.length ? '' : '<div class="empty">No apps are playing sound.</div>';
    for (const a of list) {
      const row = document.createElement('div');
      row.className = 'mx';
      const sys = a.key === 'sys:sounds';
      row.innerHTML = `<button class="mxi" title="Mute or unmute">${sys ? I.volume(1, false) : `<img src="${iconUrl(a.key, 48)}" alt="">`}</button>`
        + `<span class="mxb"><span class="mxn">${esc(a.name)}</span><span class="slider small"><span class="fill"></span></span></span>`;
      const s = slider(row.querySelector('.slider'), throttle((v) => {
        invoke('mixer_volume', { key: a.key, v });
        if (v > 0) row.classList.remove('muted');
      }, 40));
      row.querySelector('.mxi').addEventListener('click', () => {
        const m = !row.classList.contains('muted');
        row.classList.toggle('muted', m);
        invoke('mixer_mute', { key: a.key, m });
      });
      box.appendChild(row);
      mixRows.set(a.key, { row, s });
    }
  }
  for (const a of list) {
    const r = mixRows.get(a.key);
    if (!r || r.s.dragging) continue;
    r.s.set(a.vol);
    r.row.classList.toggle('muted', a.muted);
    r.row.classList.toggle('idle', !a.active);
  }
  glass.kick(300);
}
setInterval(() => loadMixer(false), 1500);
$('mixB').addEventListener('click', () => show('mixer'));
$('xBack').addEventListener('click', () => show('main'));
$('xSet').addEventListener('click', () => go('ms-settings:apps-volume'));
$('setB').addEventListener('click', () => go('ms-settings:'));
$('panB').addEventListener('click', () => show('settings'));
$('mPlay').addEventListener('click', () => invoke('media', { op: 'toggle' }));
$('mPrev').addEventListener('click', () => invoke('media', { op: 'prev' }));
$('mNext').addEventListener('click', () => invoke('media', { op: 'next' }));

async function loadWalls() {
  const list = await invoke('list_wallpapers');
  setHTML($('thumbs'), list.slice(0, 5).map((w) => {
    const src = w.id === 'original' ? 'http://wall.localhost/orig' : `http://wall.localhost/lib/${encodeURIComponent(w.id)}`;
    return `<button class="th${w.current ? ' cur' : ''}" data-id="${esc(w.id)}" title="${esc(w.name)}"><img src="${src}" alt=""></button>`;
  }).join(''));
}
$('thumbs').addEventListener('click', (e) => {
  const b = e.target.closest('.th');
  if (!b) return;
  document.querySelectorAll('.th.cur').forEach((x) => x.classList.remove('cur'));
  b.classList.add('cur');
  invoke('set_wallpaper', { id: b.dataset.id });
});
$('wallMore').addEventListener('click', () => go('ms-settings:personalization-background'));

for (const b of document.querySelectorAll('.pw')) {
  b.addEventListener('click', () => {
    const op = b.dataset.op;
    const risky = op === 'restart' || op === 'shutdown';
    if (risky && !b.classList.contains('confirm')) {
      document.querySelectorAll('.pw.confirm').forEach((x) => { x.classList.remove('confirm'); x.lastChild.textContent = x._label; });
      b._label = b._label || b.lastChild.textContent;
      b.classList.add('confirm');
      b.lastChild.textContent = 'Sure?';
      clearTimeout(b._t);
      b._t = setTimeout(() => { b.classList.remove('confirm'); b.lastChild.textContent = b._label; }, 3000);
      return;
    }
    close();
    setTimeout(() => invoke('power', { op }), 180);
  });
}

function go(uri) { invoke('open_uri', { uri }); close(); }

// ---------------------------------------------------------------- calendar

let calMonth = new Date();
calMonth.setDate(1);
const firstDay = (() => {
  try { return new Intl.Locale(navigator.language).weekInfo?.firstDay % 7 || 0; } catch { return 0; }
})();

function drawCal() {
  const now = new Date();
  setText($('calTime'), now.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' }));
  setText($('calDate'), now.toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }));
  setText($('calMonth'), calMonth.toLocaleDateString(undefined, { month: 'long', year: 'numeric' }));
  const names = [];
  for (let i = 0; i < 7; i++) {
    const d = new Date(2023, 0, 1 + ((i + firstDay) % 7));
    names.push(d.toLocaleDateString(undefined, { weekday: 'narrow' }));
  }
  setHTML($('calDays'), names.map((n) => `<span>${n}</span>`).join(''));
  const y = calMonth.getFullYear(), m = calMonth.getMonth();
  const lead = (new Date(y, m, 1).getDay() - firstDay + 7) % 7;
  const cells = [];
  for (let i = 0; i < 42; i++) {
    const d = new Date(y, m, 1 - lead + i);
    const cls = [d.getMonth() !== m ? 'out' : '', d.toDateString() === now.toDateString() ? 'today' : ''].join(' ');
    cells.push(`<span class="${cls}">${d.getDate()}</span>`);
  }
  setHTML($('calGrid'), cells.join(''));
}
$('calPrev').addEventListener('click', () => { calMonth.setMonth(calMonth.getMonth() - 1); drawCal(); });
$('calNext').addEventListener('click', () => { calMonth.setMonth(calMonth.getMonth() + 1); drawCal(); });
$('calToday').addEventListener('click', () => { calMonth = new Date(); calMonth.setDate(1); drawCal(); });
$('calSet').addEventListener('click', () => go('ms-settings:dateandtime'));
$('calQuick').addEventListener('click', () => show('main'));
setInterval(() => { if (view === 'cal' && root.classList.contains('open')) drawCal(); }, 15000);

// ---------------------------------------------------------------- Wi-Fi networks

let nets = [];
let joining = null;
let netTimer = 0;

function bars(signal) {
  return signal >= 75 ? 4 : signal >= 50 ? 3 : signal >= 25 ? 2 : 1;
}

function drawNets() {
  const radioOn = state?.wifiRadio !== false;
  $('wSw').classList.toggle('on', radioOn);
  if (!radioOn) { setHTML($('nets'), '<div class="empty">Wi-Fi is off.</div>'); return; }
  if (!nets.length) { setHTML($('nets'), '<div class="empty">Looking for networks...</div>'); return; }
  setHTML($('nets'), nets.map((n, i) => {
    const open = joining && joining.ssid === n.ssid;
    const sub = n.connected ? (state?.net?.internet === false ? 'Connected, no internet' : 'Connected')
      : open && joining.busy ? 'Connecting...'
        : open && joining.error ? esc(joining.error)
          : n.saved ? 'Saved' : n.secure ? 'Secured' : 'Open';
    let body = '';
    if (open && !joining.busy) {
      if (n.connected) {
        body = `<div class="act"><button class="fb solid" data-op="disconnect">Disconnect</button></div>`;
      } else if (n.enterprise) {
        body = `<div class="act"><span class="note">This network needs a sign-in.</span><button class="fb solid" data-op="settings">Open settings</button></div>`;
      } else if (n.secure && !n.saved) {
        body = `<div class="act"><input type="password" class="pw-in" id="pwIn" placeholder="Password" spellcheck="false"><button class="fb solid" data-op="join">Join</button></div>`;
      } else {
        body = `<div class="act"><button class="fb solid" data-op="join">Connect</button></div>`;
      }
    }
    return `<div class="net${n.connected ? ' on' : ''}${open ? ' open' : ''}" data-i="${i}">
      <div class="nh"><span class="ni">${I.wifi(bars(n.signal) + 1)}</span><span class="tx"><span class="t">${esc(n.ssid)}</span><span class="s">${sub}</span></span>${n.secure ? `<span class="lk">${I.padlock()}</span>` : ''}</div>
      ${body}
    </div>`;
  }).join(''));
  const pw = $('pwIn');
  if (pw) {
    pw.focus();
    pw.addEventListener('keydown', (e) => { if (e.key === 'Enter') join(); });
  }
}

async function loadNets(first) {
  clearTimeout(netTimer);
  if (first) { nets = []; joining = null; drawNets(); }
  const typing = document.activeElement?.id === 'pwIn';
  const list = await invoke('wifi_list');
  if (view !== 'wifi') return;
  nets = list;
  if (!typing) drawNets();
  netTimer = setTimeout(() => loadNets(false), first ? 2500 : 5000);
}

async function join() {
  const n = nets.find((x) => x.ssid === joining?.ssid);
  if (!n) return;
  const password = $('pwIn')?.value || null;
  joining = { ssid: n.ssid, busy: true };
  drawNets();
  try {
    await invoke('wifi_connect', { ssid: n.ssid, password });
  } catch (err) {
    joining = { ssid: n.ssid, error: String(err) };
    drawNets();
    return;
  }
  // Windows takes a few seconds; watch for it.
  for (let i = 0; i < 12; i++) {
    await new Promise((r) => setTimeout(r, 1500));
    nets = await invoke('wifi_list');
    if (nets.find((x) => x.ssid === n.ssid)?.connected) { joining = null; drawNets(); return; }
  }
  if (password) await invoke('wifi_forget_new', { ssid: n.ssid });
  joining = { ssid: n.ssid, error: password ? "Couldn't connect. Check the password." : "Couldn't connect." };
  drawNets();
}

$('nets').addEventListener('click', async (e) => {
  const op = e.target.closest('[data-op]')?.dataset.op;
  if (op === 'join') return join();
  if (op === 'disconnect') { joining = null; await invoke('wifi_disconnect'); setTimeout(() => loadNets(false), 800); return; }
  if (op === 'settings') return go('ms-settings:network-wifi');
  if (e.target.closest('.act')) return;
  const row = e.target.closest('.net');
  if (!row) return;
  const n = nets[+row.dataset.i];
  joining = joining?.ssid === n.ssid ? null : { ssid: n.ssid };
  drawNets();
});
$('wBack').addEventListener('click', () => show('main'));
$('wSw').addEventListener('click', async () => {
  const on = state?.wifiRadio === false;
  $('wSw').classList.toggle('on', on);
  await invoke('set_radio', { kind: 'wifi', on });
  setTimeout(() => loadNets(true), 1200);
});
$('wSet').addEventListener('click', () => go('ms-settings:network-wifi'));

// ---------------------------------------------------------------- Panels settings

const OPTS = {
  optStart: ['startMenu', 'set_option'],
  optAltTab: ['altTab', 'set_option'],
  optVol: ['volumePopup', 'set_option'],
  optTray: ['trayIcons', 'set_option'],
  optDock: ['dockAutohide', 'dock'],
  optBar: ['barAutohide', 'bar'],
  optDesk: ['macDesktop', 'desk'],
};

function showOpts() {
  if (!cfg) return;
  for (const [id, [key]] of Object.entries(OPTS)) $(id).lastChild.classList.toggle('on', !!cfg[key]);
  $('optTb').lastChild.classList.toggle('on', state ? !state.taskbarHidden : false);
  $('autoW').classList.toggle('on', !!cfg.autostart);
}

for (const [id, [key, how]] of Object.entries(OPTS)) {
  $(id).addEventListener('click', async () => {
    const on = !cfg[key];
    cfg[key] = on;
    showOpts();
    if (how === 'set_option') await invoke('set_option', { key, on });
    else if (how === 'desk') await invoke('set_mac_desktop', { on });
    else await invoke('set_autohide', { which: how, on });
    cfg = await invoke('get_config');
    showOpts();
  });
}
$('optTb').addEventListener('click', async () => {
  const show = !!state?.taskbarHidden;
  $('optTb').lastChild.classList.toggle('on', show);
  await invoke('set_taskbar_hidden', { hidden: !show });
});
$('autoB').addEventListener('click', async () => {
  await invoke('set_autostart', { on: !cfg.autostart });
  cfg = await invoke('get_config');
  showOpts();
});
$('sBack').addEventListener('click', () => show('main'));
$('quitB').addEventListener('click', () => invoke('quit'));
$('tourB').addEventListener('click', () => invoke('show_tour'));

// ---------------------------------------------------------------- open / close

let closing = false;
listen('cc:show', async (e) => {
  closing = false;
  root.classList.remove('open');
  glass.fit();
  const v = ['cal', 'wifi', 'settings'].includes(e.payload.view) ? e.payload.view : 'main';
  for (const el of document.querySelectorAll('.view')) el.hidden = el.id !== `v-${v}`;
  view = v;
  const [snap, s, c] = await Promise.all([loadSnapshot('cc', e.payload), invoke('get_state'), invoke('get_config')]);
  cfg = c;
  apply(s);
  if (snap) {
    glass.setSource(snap.data, snap.w, snap.h);
    applyTheme(glass, luminance(snap.data, snap.w, snap.h), THEME);
  }
  show(v);
  invoke('refresh');
  requestAnimationFrame(() => { root.classList.add('open'); glass.kick(900); });
});
listen('cc:hide', () => close());

function close() {
  if (closing) return;
  closing = true;
  clearTimeout(netTimer);
  root.classList.remove('open');
  glass.kick(300);
  setTimeout(() => { glass.release(); invoke('hide_window'); closing = false; }, 150);
}

document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  if (view !== 'main' && view !== 'cal') show('main'); else close();
});
document.addEventListener('click', (e) => { if (!e.target.closest('.view')) close(); });
