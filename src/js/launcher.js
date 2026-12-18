import { Glass, luminance } from './glass.js';
import { invoke, listen, menu, loadSnapshot, applyTheme, iconUrl } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 16, refract: 26, bevel: 24, k: 0, shadow: 0.34, chroma: 0.22, sat: 1.6,
});
const THEME = { dark: [0.035, 0.04, 0.065, 0.4], light: [1, 1, 1, 0.45] };

$('sic').innerHTML = I.search();
$('allI').innerHTML = I.forward();
$('docsI').innerHTML = I.forward();
$('backI').innerHTML = I.back();
$('fFiles').innerHTML = I.folder();
$('fSet').innerHTML = I.gear();
$('fPow').innerHTML = I.power();
$('pmLock').innerHTML = I.lock();
$('pmSleep').innerHTML = I.moon();
$('pmOut').innerHTML = I.signout();
$('pmRestart').innerHTML = I.restart();
$('pmShut').innerHTML = I.power();
const root = $('root');
const q = $('q');
let apps = [];
let state = null;
let items = [];
let sel = 0;
let mode = 'list';
let confirmKey = null;
/** 'search': the search bar (Alt+Space). 'start': the Start menu (Windows key). */
let kind = 'search';
let files = [];
let filesFor = '';
let recent = [];
let docsPath = '';
const usage = JSON.parse(localStorage.getItem('panels.usage') || '{}');

const SETTINGS = [
  ['Wi-Fi', 'ms-settings:network-wifi', 'wifi wireless internet network'],
  ['Bluetooth & devices', 'ms-settings:bluetooth', 'bluetooth headphones mouse keyboard devices'],
  ['Display', 'ms-settings:display', 'display screen brightness resolution scale monitor night light'],
  ['Sound', 'ms-settings:sound', 'sound audio speaker microphone volume output'],
  ['Battery & power', 'ms-settings:powersleep', 'battery power sleep energy saver'],
  ['Wallpaper', 'ms-settings:personalization-background', 'wallpaper background picture desktop'],
  ['Colours & dark mode', 'ms-settings:colors', 'colors colours dark mode light mode theme accent'],
  ['Windows Update', 'ms-settings:windowsupdate', 'update windows updates upgrade'],
  ['Installed apps', 'ms-settings:appsfeatures', 'apps uninstall programs remove installed'],
  ['Storage', 'ms-settings:storagesense', 'storage disk space drive cleanup'],
  ['Notifications', 'ms-settings:notifications', 'notifications alerts focus do not disturb'],
  ['Mouse & touchpad', 'ms-settings:devices-touchpad', 'mouse touchpad trackpad cursor scroll'],
  ['Keyboard & language', 'ms-settings:regionlanguage', 'keyboard language typing region'],
  ['Date & time', 'ms-settings:dateandtime', 'date time clock timezone'],
  ['Privacy & security', 'ms-settings:privacy', 'privacy security permissions camera location'],
  ['Accounts', 'ms-settings:yourinfo', 'account user profile sign in password'],
  ['Printers & scanners', 'ms-settings:printers', 'printer printers scanner'],
  ['Default apps', 'ms-settings:defaultapps', 'default browser apps open with'],
  ['Startup apps', 'ms-settings:startupapps', 'startup boot launch login'],
  ['Settings', 'ms-settings:', 'settings control panel preferences'],
].map(([name, uri, keys]) => ({ name, uri, keys: keys.split(' ') }));

const SYSTEM = [
  { name: 'Lock', op: 'lock', icon: I.lock, keys: ['lock', 'screen'] },
  { name: 'Sleep', op: 'sleep', icon: I.moon, keys: ['sleep', 'suspend'] },
  { name: 'Restart', op: 'restart', icon: I.restart, keys: ['restart', 'reboot'], confirm: true },
  { name: 'Shut down', op: 'shutdown', icon: I.power, keys: ['shutdown', 'power off', 'turn off'], confirm: true },
  { name: 'Sign out', op: 'signout', icon: I.signout, keys: ['sign out', 'log out', 'logout'], confirm: true },
  { name: 'Control Center', op: 'cc', icon: I.sparkle, keys: ['control center', 'quick settings', 'volume'] },
  { name: 'Windows taskbar', op: 'taskbar', icon: I.taskbar, keys: ['taskbar', 'tray', 'system tray', 'start'] },
  { name: 'Hide the Dock automatically', op: 'dockhide', icon: I.taskbar, keys: ['dock', 'hide dock', 'show dock', 'auto hide', 'autohide'] },
  { name: 'Empty Trash', op: 'trash', icon: I.trash, keys: ['empty trash', 'recycle bin', 'empty recycle bin'] },
  { name: 'Quit Panels', op: 'quit', icon: I.close, keys: ['quit panels', 'exit panels', 'close panels'] },
];

// ---------------------------------------------------------------- matching

function score(name, query) {
  const n = name.toLowerCase();
  if (n === query) return 100;
  if (n.startsWith(query)) return 85 - Math.min(10, (n.length - query.length) * 0.2);
  const words = n.split(/[\s\-_.&()]+/).filter(Boolean);
  if (words.some((w) => w.startsWith(query))) return 68;
  const initials = words.map((w) => w[0]).join('');
  if (query.length >= 2 && initials.startsWith(query)) return 62;
  const i = n.indexOf(query);
  if (i >= 0) return 48 - Math.min(10, i * 0.5);
  let j = 0, gaps = 0, last = -1;
  for (let k = 0; k < n.length && j < query.length; k++) {
    if (n[k] === query[j]) { if (last >= 0) gaps += k - last - 1; last = k; j++; }
  }
  if (j === query.length && query.length >= 2) return Math.max(1, 26 - gaps);
  return -1;
}
const boost = (id) => Math.min(18, Math.log2(1 + (usage[id] || 0)) * 5);

function mark(name, query) {
  const i = name.toLowerCase().indexOf(query);
  const e = (t) => t.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
  if (i < 0 || !query) return e(name);
  return e(name.slice(0, i)) + '<b>' + e(name.slice(i, i + query.length)) + '</b>' + e(name.slice(i + query.length));
}

// ---------------------------------------------------------------- maths

function calc(src) {
  if (!/[-+*/^%×÷x()]|sqrt|sin|cos|tan|log|ln|pi|abs/i.test(src) || !/\d|pi/i.test(src)) return null;
  const s = src.replace(/×|x(?=\s*[\d(])/g, '*').replace(/÷/g, '/').replace(/,/g, '').replace(/\s+/g, '');
  let i = 0;
  const fns = { sqrt: Math.sqrt, sin: Math.sin, cos: Math.cos, tan: Math.tan, log: Math.log10, ln: Math.log, abs: Math.abs, round: Math.round };
  const peek = () => s[i];
  function num() {
    const m = /^(\d+\.?\d*|\.\d+)(e[-+]?\d+)?/i.exec(s.slice(i));
    if (!m) throw 0;
    i += m[0].length;
    return parseFloat(m[0]);
  }
  function primary() {
    if (peek() === '(') { i++; const v = expr(); if (peek() !== ')') throw 0; i++; return v; }
    const m = /^[a-z]+/i.exec(s.slice(i));
    if (m) {
      const id = m[0].toLowerCase();
      i += m[0].length;
      if (id === 'pi') return Math.PI;
      if (id === 'e') return Math.E;
      if (fns[id]) { if (peek() !== '(') throw 0; i++; const v = expr(); if (peek() !== ')') throw 0; i++; return fns[id](v); }
      throw 0;
    }
    return num();
  }
  function unary() {
    if (peek() === '-') { i++; return -unary(); }
    if (peek() === '+') { i++; return unary(); }
    return power();
  }
  function power() {
    let v = primary();
    if (peek() === '%' && !/[\d(.]/.test(s[i + 1] || '')) { i++; v /= 100; }
    if (peek() === '^') { i++; return Math.pow(v, unary()); }
    return v;
  }
  function term() {
    let v = unary();
    while (peek() === '*' || peek() === '/' || peek() === '%') {
      const op = s[i++];
      const r = unary();
      v = op === '*' ? v * r : op === '/' ? v / r : v % r;
    }
    return v;
  }
  function expr() {
    let v = term();
    while (peek() === '+' || peek() === '-') { const op = s[i++]; const r = term(); v = op === '+' ? v + r : v - r; }
    return v;
  }
  try {
    const v = expr();
    if (i !== s.length || !isFinite(v)) return null;
    return v;
  } catch { return null; }
}
const fmt = (v) => (Math.abs(v) >= 1e15 || (Math.abs(v) < 1e-6 && v !== 0) ? v.toExponential(6) : String(+v.toPrecision(12)));

// ---------------------------------------------------------------- results

function suggestions() {
  const pins = state?.pins || [];
  const byId = new Map(apps.map((a) => [a.id, a]));
  const ranked = Object.entries(usage).sort((a, b) => b[1] - a[1]).map(([id]) => byId.get(id)).filter(Boolean);
  const seen = new Set();
  const out = [];
  for (const a of [...ranked, ...pins.map((p) => byId.get(p)).filter(Boolean)]) {
    if (out.length >= 12) break;
    if (seen.has(a.id)) continue;
    seen.add(a.id);
    out.push({ kind: 'app', key: a.id, title: a.name, run: () => runApp(a) });
  }
  return out;
}

function results(raw) {
  const query = raw.trim().toLowerCase();
  const out = [];
  const c = calc(raw.trim());
  if (c !== null) {
    out.push({ kind: 'calc', key: 'calc', title: `= ${fmt(c)}`, sub: 'Enter copies the answer', icon: I.calc, cls: 'calc', run: () => copy(fmt(c)) });
  }
  const scored = [];
  for (const a of apps) {
    const s = score(a.name, query);
    if (s > 0) scored.push({ s: s + boost(a.id), it: { kind: 'app', key: a.id, title: mark(a.name, query), sub: 'App', run: () => runApp(a) } });
  }
  for (const st of SETTINGS) {
    const s = Math.max(score(st.name, query), ...st.keys.map((k) => score(k, query) - 6));
    if (s > 0) scored.push({ s: s - 10, it: { kind: 'sym', key: st.uri, title: mark(st.name, query), sub: 'Settings', icon: I.gear, cls: 'set', run: () => openUri(st.uri) } });
  }
  for (const sy of SYSTEM) {
    const s = Math.max(score(sy.name, query), ...sy.keys.map((k) => score(k, query) - 4));
    if (s > 0) {
      let sub = 'System';
      if (sy.op === 'taskbar') sub = state?.taskbarHidden ? 'Hidden now. Enter shows it' : 'Shown now. Enter hides it';
      if (sy.op === 'dockhide') sub = state?.dockAutohide ? 'On now. Enter keeps the Dock showing' : 'Off now. Enter turns it on';
      if (sy.op === 'trash') sub = state?.trash ? `${state.trash} item${state.trash === 1 ? '' : 's'}. Windows asks before deleting` : 'The Trash is empty';
      if (confirmKey === sy.op) sub = `Press Enter again to ${sy.name.toLowerCase()}`;
      scored.push({ s: s - 8, it: { kind: 'sym', key: sy.op, title: mark(sy.name, query), sub, icon: sy.icon, cls: confirmKey === sy.op ? 'warn' : 'sys', run: () => runSystem(sy) } });
    }
  }
  scored.sort((a, b) => b.s - a.s);
  out.push(...scored.slice(0, files.length && filesFor === raw.trim() ? 5 : 7).map((x) => x.it));
  if (filesFor === raw.trim()) {
    for (const f of files.slice(0, 4)) {
      out.push({ kind: 'file', key: `file:${f.path}`, title: mark(f.name, query), sub: f.folder ? `File in ${esc(f.folder)}` : 'File', run: () => openPath(f.path) });
    }
  }
  if (/^(https?:\/\/)?[\w-]+(\.[\w-]+)+(:\d+)?(\/\S*)?$/i.test(raw.trim()) && !/^\d+(\.\d+)*$/.test(raw.trim())) {
    const url = /^https?:\/\//i.test(raw.trim()) ? raw.trim() : `https://${raw.trim()}`;
    out.push({ kind: 'sym', key: 'url', title: `Open ${raw.trim()}`, sub: 'Website', icon: I.link, cls: 'web', run: () => openUri(url) });
  }
  out.push({
    kind: 'sym', key: 'web', title: `Search the web for “${mark(raw.trim(), '')}”`, sub: 'Google', icon: I.globe, cls: 'web',
    run: () => openUri(`https://www.google.com/search?q=${encodeURIComponent(raw.trim())}`),
  });
  return out.slice(0, 10);
}

const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

// Files come from Windows' search index a moment after typing stops.
let fileTimer = 0;
function askFiles() {
  clearTimeout(fileTimer);
  const raw = q.value.trim();
  if (raw.length < 2 || calc(raw) !== null) { files = []; filesFor = ''; return; }
  fileTimer = setTimeout(async () => {
    const found = await invoke('search_files', { q: raw });
    if (q.value.trim() !== raw) return;
    files = found;
    filesFor = raw;
    const keep = sel;
    render();
    select(Math.min(keep, items.length - 1));
  }, 170);
}

function render() {
  const raw = q.value;
  const grid = $('grid'), list = $('list');
  root.classList.toggle('typing', !!raw.trim());
  if (kind === 'start' && !raw.trim()) {
    grid.innerHTML = '';
    list.innerHTML = '';
    renderStart();
    return;
  }
  if (!raw.trim()) {
    mode = 'grid';
    items = suggestions();
    list.innerHTML = '';
    grid.innerHTML = items.map((it, i) =>
      `<div class="tile${i === sel ? ' sel' : ''}" data-i="${i}"><img src="${iconUrl(it.key, 96)}" alt=""><span class="n">${mark(it.title, '')}</span></div>`,
    ).join('');
  } else {
    mode = 'list';
    items = results(raw);
    grid.innerHTML = '';
    list.innerHTML = items.map((it, i) => {
      const ic = it.kind === 'app' || it.kind === 'file'
        ? `<span class="ri"><img src="${iconUrl(it.key, 64)}" alt=""></span>`
        : `<span class="ri sym ${it.cls || ''}">${it.icon()}</span>`;
      return `<div class="row ${it.kind}${i === sel ? ' sel' : ''}" data-i="${i}">${ic}<span class="rt"><span class="t">${it.title}</span>${it.sub ? `<span class="s">${it.sub}</span>` : ''}</span><span class="rk">Enter</span></div>`;
    }).join('');
  }
  sel = Math.min(sel, Math.max(0, items.length - 1));
  size();
}

function size() {
  if (kind === 'start') {
    $('panel').style.height = '';
    $('body').classList.toggle('show', items.length > 0 && !!q.value.trim());
    return;
  }
  let h = 64;
  if (mode === 'grid' && items.length) h += 9 + Math.ceil(items.length / 6) * 96 + 8;
  else if (items.length) h += 9 + items.length * 48 + 10;
  $('panel').style.height = `${h}px`;
  $('body').classList.toggle('show', items.length > 0);
}

function select(i) {
  if (!items.length) return;
  sel = (i + items.length) % items.length;
  document.querySelectorAll('.sel').forEach((e) => e.classList.remove('sel'));
  const el = document.querySelector(`[data-i="${sel}"]`);
  el?.classList.add('sel');
  el?.scrollIntoView({ block: 'nearest' });
}

// ---------------------------------------------------------------- actions

function used(id) {
  usage[id] = (usage[id] || 0) + 1;
  localStorage.setItem('panels.usage', JSON.stringify(usage));
}
function runApp(a) { used(a.id); invoke('launch', { id: a.id }); close(); }
function openPath(path) { invoke('open_path', { path }); close(); }
function openUri(uri) { invoke('open_uri', { uri }); close(); }
async function copy(text) {
  try { await navigator.clipboard.writeText(text); } catch { /* ignore */ }
  const t = document.querySelector('.row.calc .s');
  if (t) t.textContent = 'Copied';
  setTimeout(close, 350);
}
function runSystem(sy) {
  if (sy.confirm && confirmKey !== sy.op) {
    confirmKey = sy.op;
    const keep = sel;
    render();
    select(keep);
    return;
  }
  confirmKey = null;
  if (sy.op === 'quit') { invoke('quit'); return; }
  if (sy.op === 'cc') { close(); setTimeout(() => invoke('toggle_cc'), 200); return; }
  if (sy.op === 'taskbar') { invoke('set_taskbar_hidden', { hidden: !state?.taskbarHidden }); close(); return; }
  if (sy.op === 'dockhide') { invoke('set_autohide', { which: 'dock', on: !state?.dockAutohide }); close(); return; }
  if (sy.op === 'trash') { close(); if (state?.trash) setTimeout(() => invoke('trash', { op: 'empty' }), 200); return; }
  close();
  setTimeout(() => invoke('power', { op: sy.op }), 180);
}

// ---------------------------------------------------------------- open / close

let closing = false;
let opened = false;

listen('launcher:show', async (e) => {
  closing = false;
  opened = true;
  confirmKey = null;
  kind = e.payload.mode === 'start' ? 'start' : 'search';
  document.body.classList.toggle('start', kind === 'start');
  $('home').hidden = false;
  $('all').hidden = true;
  $('powMenu').hidden = true;
  files = [];
  filesFor = '';
  root.classList.remove('open');
  glass.fit();
  const snap = await loadSnapshot('launcher', e.payload);
  if (snap) {
    glass.setSource(snap.data, snap.w, snap.h);
    applyTheme(glass, luminance(snap.data, snap.w, snap.h), THEME);
  }
  q.value = '';
  sel = 0;
  render();
  requestAnimationFrame(() => {
    root.classList.add('open');
    q.focus();
    glass.kick(900);
  });
  const [a, s, cfg] = await Promise.all([invoke('list_apps'), invoke('get_state'), invoke('get_config')]);
  apps = a;
  state = { ...s, pins: cfg.pins, startPins: cfg.startPins || [], dockAutohide: cfg.dockAutohide };
  if (!q.value) render();
  if (kind === 'start') {
    const [r, info] = await Promise.all([invoke('recent_files'), invoke('start_info')]);
    recent = r;
    const name = info.user || '';
    docsPath = info.docs || '';
    $('uname').textContent = name;
    $('av').textContent = (name.trim()[0] || '?').toUpperCase();
    if (!q.value) render();
  }
});

listen('launcher:hide', () => close());

function close() {
  if (closing) return;
  closing = true;
  root.classList.remove('open');
  glass.kick(300);
  setTimeout(() => {
    glass.release();
    invoke('hide_window');
    closing = false;
    opened = false;
  }, 160);
}

q.addEventListener('input', () => { sel = 0; confirmKey = null; render(); askFiles(); });
q.addEventListener('keydown', (e) => {
  const cols = mode === 'grid' ? 6 : 1;
  if (kind === 'start' && !q.value.trim() && startKeys(e)) return;
  if (e.key === 'ArrowDown') { e.preventDefault(); select(sel + cols); }
  else if (e.key === 'ArrowUp') { e.preventDefault(); select(sel - cols); }
  else if (e.key === 'ArrowRight' && mode === 'grid') { e.preventDefault(); select(sel + 1); }
  else if (e.key === 'ArrowLeft' && mode === 'grid') { e.preventDefault(); select(sel - 1); }
  else if (e.key === 'Tab') { e.preventDefault(); select(sel + (e.shiftKey ? -1 : 1)); }
  else if (e.key === 'Enter') { e.preventDefault(); items[sel]?.run(); }
  else if (e.key === 'Escape') {
    e.preventDefault();
    if (q.value) { q.value = ''; sel = 0; render(); }
    else if (kind === 'start' && !$('all').hidden) showAll(false);
    else close();
  }
});
document.addEventListener('mousemove', (e) => {
  const el = e.target.closest('[data-i]');
  if (el && +el.dataset.i !== sel) select(+el.dataset.i);
});
document.addEventListener('click', (e) => {
  if (!e.target.closest('#fPow') && !e.target.closest('#powMenu')) $('powMenu').hidden = true;
  const el = e.target.closest('[data-i]');
  if (el) { sel = +el.dataset.i; items[sel]?.run(); return; }
  if (!e.target.closest('#panel')) close();
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && document.activeElement !== q) close();
});

// Right-click an app: open it, or keep it in the Dock.
document.addEventListener('contextmenu', async (e) => {
  const el = e.target.closest('[data-i]') || e.target.closest('[data-app]');
  let it = el?.dataset.i != null ? items[+el.dataset.i] : null;
  if (!it && el?.dataset.app) {
    const a = apps.find((x) => x.id === el.dataset.app);
    if (a) it = { kind: 'app', key: a.id, run: () => runApp(a) };
  }
  if (!it || it.kind !== 'app') return;
  const pins = state?.pins || [];
  const pinned = pins.includes(it.key);
  const onStart = pinnedApps().some((a) => a.id === it.key);
  const { Menu, MenuItem } = menu;
  const m = await Menu.new({
    items: [
      await MenuItem.new({ text: 'Open', action: () => it.run() }),
      await MenuItem.new({
        text: onStart ? 'Unpin from Start' : 'Pin to Start',
        action: async () => {
          const cur = pinnedApps().map((a) => a.id);
          const next = onStart ? cur.filter((p) => p !== it.key) : [...cur, it.key];
          state.startPins = next.length ? next : ['__none'];
          await invoke('set_start_pins', { pins: state.startPins });
          render();
        },
      }),
      await MenuItem.new({
        text: pinned ? 'Remove from Dock' : 'Keep in Dock',
        action: async () => {
          const next = pinned ? pins.filter((p) => p !== it.key) : [...pins, it.key];
          state.pins = next;
          await invoke('set_pins', { pins: next });
        },
      }),
    ],
  });
  await m.popup();
});

// ---------------------------------------------------------------- the Start menu

const START_COLS = 6;

/** Apps pinned to Start: your own list, or the Dock's apps and the ones you use most. */
function pinnedApps() {
  const byId = new Map(apps.map((a) => [a.id, a]));
  const mine = (state?.startPins || []).filter((p) => p !== '__none');
  if (state?.startPins?.length) return mine.map((p) => byId.get(p)).filter(Boolean);
  const out = [];
  const seen = new Set();
  const ranked = Object.entries(usage).sort((a, b) => b[1] - a[1]).map(([id]) => id);
  for (const id of [...(state?.pins || []), ...ranked]) {
    const a = byId.get(id);
    if (!a || seen.has(id)) continue;
    seen.add(id);
    out.push(a);
    if (out.length >= START_COLS * 3) break;
  }
  return out;
}

function ago(t) {
  const m = Math.round((Date.now() - t) / 60000);
  if (m < 1) return 'Just now';
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} h ago`;
  const d = Math.round(h / 24);
  if (d === 1) return 'Yesterday';
  if (d < 7) return `${d} days ago`;
  return new Date(t).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}

function renderStart() {
  const pin = pinnedApps();
  items = [
    ...pin.map((a) => ({ kind: 'app', key: a.id, title: a.name, run: () => runApp(a) })),
    ...recent.slice(0, 6).map((f) => ({ kind: 'file', key: `file:${f.path}`, title: f.name, run: () => openPath(f.path) })),
  ];
  sel = Math.min(sel, Math.max(0, items.length - 1));
  $('pinned').innerHTML = pin.length
    ? pin.map((a, i) =>
      `<div class="tile${i === sel ? ' sel' : ''}" data-i="${i}" data-app="${esc(a.id)}"><img src="${iconUrl(a.id, 96)}" alt=""><span class="n">${esc(a.name)}</span></div>`,
    ).join('')
    : '<div class="empty">Right-click an app in All apps to pin it here.</div>';
  const off = pin.length;
  $('recent').innerHTML = recent.length
    ? recent.slice(0, 6).map((f, i) =>
      `<div class="rec${off + i === sel ? ' sel' : ''}" data-i="${off + i}"><span class="ri"><img src="${iconUrl(`file:${f.path}`, 64)}" alt=""></span><span class="rt"><span class="t">${esc(f.name)}</span><span class="s">${ago(f.time)}</span></span></div>`,
    ).join('')
    : '<div class="empty">Files you open show up here.</div>';
  $('body').classList.remove('show');
}

function renderAll() {
  const groups = new Map();
  for (const a of [...apps].sort((x, y) => x.name.localeCompare(y.name, undefined, { sensitivity: 'base' }))) {
    const c = a.name[0]?.toUpperCase() || '#';
    const k = /[A-Z]/.test(c) ? c : '#';
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(a);
  }
  $('allList').innerHTML = [...groups].map(([k, list]) =>
    `<div class="letter">${k}</div>` + list.map((a) =>
      `<div class="arow" data-app="${esc(a.id)}"><img src="${iconUrl(a.id, 64)}" alt="" loading="lazy"><span>${esc(a.name)}</span></div>`,
    ).join(''),
  ).join('');
}

function showAll(on) {
  $('home').hidden = on;
  $('all').hidden = !on;
  if (on) { renderAll(); $('allList').scrollTop = 0; }
  q.focus();
}

/** Arrow keys and Enter on the Start page. True when the key was used. */
function startKeys(e) {
  if (!$('all').hidden) return false;
  const pin = pinnedApps().length;
  const k = e.key;
  let to = sel;
  if (k === 'ArrowRight') to = sel + 1;
  else if (k === 'ArrowLeft') to = sel - 1;
  else if (k === 'ArrowDown') {
    // Pinned apps are six across, recent files two.
    if (sel < pin) { to = sel + START_COLS; if (to >= pin) to = pin + ((sel % START_COLS) >= START_COLS / 2 ? 1 : 0); }
    else to = sel + 2;
  } else if (k === 'ArrowUp') {
    if (sel < pin) to = sel - START_COLS;
    else { to = sel - 2; if (to < pin) to = Math.max(0, pin - 1); }
  } else if (k === 'Enter') { e.preventDefault(); items[sel]?.run(); return true; }
  else return false;
  e.preventDefault();
  select(Math.max(0, Math.min(items.length - 1, to)));
  return true;
}

$('allB').addEventListener('click', () => showAll(true));
$('backB').addEventListener('click', () => showAll(false));
$('docsB').addEventListener('click', () => { if (docsPath) openPath(docsPath); });
$('allList').addEventListener('click', (e) => {
  const r = e.target.closest('[data-app]');
  const a = r && apps.find((x) => x.id === r.dataset.app);
  if (a) runApp(a);
});
$('fFiles').addEventListener('click', () => { invoke('launch', { id: 'Microsoft.Windows.Explorer' }); close(); });
$('fSet').addEventListener('click', () => openUri('ms-settings:'));
$('fPow').addEventListener('click', () => { $('powMenu').hidden = !$('powMenu').hidden; });
for (const b of document.querySelectorAll('.pm')) {
  b.addEventListener('click', () => {
    const op = b.dataset.op;
    const risky = op === 'restart' || op === 'shutdown' || op === 'signout';
    if (risky && !b.classList.contains('confirm')) {
      document.querySelectorAll('.pm.confirm').forEach((x) => { x.classList.remove('confirm'); x.lastChild.textContent = x._label; });
      b._label = b._label || b.lastChild.textContent;
      b.classList.add('confirm');
      b.lastChild.textContent = `${b._label}? Click again`;
      return;
    }
    close();
    setTimeout(() => invoke('power', { op }), 180);
  });
}
