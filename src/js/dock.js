import { Glass } from './glass.js';
import { invoke, listen, menu, wallpaperBackdrop, applyTheme, iconUrl, setHTML } from './common.js';
import * as I from './icons.js';

const T = window.__TAURI__;
const LABEL = T.window.getCurrentWindow().label;
const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 3, refract: 14, bevel: 13, k: 16, shadow: 0.24, chroma: 0.18, sat: 1.4,
});
const backdrop = await wallpaperBackdrop(glass, (lum) => applyTheme(glass, lum));

let cfg = await invoke('get_config');
let pins = cfg.pins || [];
let apps = await invoke('list_apps');
let names = new Map(apps.map((a) => [a.id, a.name]));
let state = await invoke('get_state');
const slots = new Map();
let drag = null;
let dragJustEnded = false;

render();
listen('panels:state', (e) => {
  state = e.payload;
  render();
  backdrop.check(state.wallpaper);
});
listen('panels:config', (e) => { pins = e.payload.pins || []; render(); });

// Apps installed later show up with names after a refresh. Right at start
// the app list may still be loading, so check again soon.
async function loadApps() {
  apps = await invoke('list_apps');
  names = new Map(apps.map((a) => [a.id, a.name]));
  if (!apps.length) setTimeout(loadApps, 1000);
  else render();
}
if (!apps.length) setTimeout(loadApps, 1000);
setInterval(loadApps, 60000);

// ---------------------------------------------------------------- auto-hide

function setAway(away) {
  if (away) closePeek();
  document.body.classList.toggle('away', away);
  glass.kick(900);
  if (!away) reportRect();
}
/** An app reaches under the Dock: it only comes up when the pointer calls
 * it, and then without the files bar (that belongs to the home screen). */
let covered = await invoke('dock_covered', { label: LABEL });
let filesReady = false; // the files bar code further down has run
let filesSpan = null; // where the files bar was, while it is left out
listen(`${LABEL}:covered`, (e) => {
  covered = e.payload;
  if (!filesReady) return;
  // Going: let the Dock slide away first, so the bar doesn't blink off.
  if (covered && !document.body.classList.contains('away')) setTimeout(layoutFiles, 350);
  else layoutFiles();
});
setAway(!(await invoke('edge_shown', { label: LABEL })));
listen(`${LABEL}:edge`, (e) => setAway(!e.payload));

/** Tell Rust where the glass is (the Dock and the files bar), so it knows
 * when the pointer has left it. */
function reportRect() {
  const r = $('dock').getBoundingClientRect();
  let x = r.left, right = r.right;
  const f = $('files');
  if (f && !f.hidden) {
    const fr = f.getBoundingClientRect();
    filesSpan = [fr.left, fr.right];
  } else if (!(f && covered)) {
    filesSpan = null;
  }
  // While an app covers the bottom, the files bar is left out but its place
  // still counts, or uncovering that corner would flip it on and off.
  if (filesSpan) {
    x = Math.min(x, filesSpan[0]);
    right = Math.max(right, filesSpan[1]);
  }
  invoke('dock_rect', { x, w: right - x });
}
new ResizeObserver(reportRect).observe($('dock'));

const hold = (on) => invoke('dock_hold', { on });

// ---------------------------------------------------------------- model

function model() {
  const groups = new Map();
  for (const w of state.windows || []) {
    if (!groups.has(w.key)) groups.set(w.key, { key: w.key, name: w.name, wins: [] });
    groups.get(w.key).wins.push(w);
  }
  const items = [{ kind: 'launcher', key: '__launcher', name: 'Start' }];
  for (const id of pins) {
    const g = groups.get(id);
    items.push({ kind: 'app', key: id, name: names.get(id) || g?.name || id, pinned: true, wins: g?.wins || [] });
  }
  const extra = [...groups.values()].filter((g) => !pins.includes(g.key));
  if (extra.length) {
    items.push({ kind: 'sep', key: '__sep' });
    for (const g of extra) items.push({ kind: 'app', key: g.key, name: g.name, pinned: false, wins: g.wins });
  }
  items.push({ kind: 'sep', key: '__sep2' });
  items.push({ kind: 'trash', key: '__trash', name: 'Trash' });
  return items;
}

function create(it) {
  const slot = document.createElement('div');
  slot.className = 'slot';
  slot.dataset.key = it.key;
  if (it.kind === 'sep') {
    slot.classList.add('sep');
    return slot;
  }
  const btn = document.createElement('button');
  btn.className = 'item';
  const bub = document.createElement('i');
  bub.className = 'bub';
  bub.dataset.glass = '';
  btn.appendChild(bub);
  if (it.kind === 'launcher' || it.kind === 'trash') {
    const g = document.createElement('span');
    g.className = 'lic';
    if (it.kind === 'launcher') g.innerHTML = I.grid();
    btn.appendChild(g);
  } else {
    const img = document.createElement('img');
    img.draggable = false;
    img.src = iconUrl(it.key, 128);
    // One retry (Windows can be slow to hand over an icon), then a plain one.
    img.onerror = () => {
      img.onerror = () => { img.onerror = null; img.src = iconUrl('exe:C:\\Windows\\explorer.exe', 128); };
      setTimeout(() => { img.src = `${iconUrl(it.key, 128)}&r=1`; }, 1200);
    };
    btn.appendChild(img);
  }
  const dot = document.createElement('span');
  dot.className = 'dot';
  btn.appendChild(dot);
  slot.appendChild(btn);

  btn.addEventListener('click', () => { if (!dragJustEnded) onClick(slot); });
  btn.addEventListener('pointerenter', () => hoverIn(slot));
  btn.addEventListener('pointerleave', () => hoverOut(slot));
  btn.addEventListener('auxclick', (e) => {
    if (e.button === 1 && slot._it.kind === 'app') launch(slot, slot._it.key);
  });
  btn.addEventListener('contextmenu', (e) => { e.preventDefault(); showMenu(slot._it, slot); });
  btn.addEventListener('pointerdown', (e) => startDrag(e, slot));
  return slot;
}

function update(slot, it) {
  slot._it = it;
  const btn = slot.firstChild;
  if (it.kind === 'trash') {
    const n = state.trash || 0;
    setHTML(btn.querySelector('.lic'), I.trash(n > 0));
    const tip = n ? `Trash (${n} item${n === 1 ? '' : 's'})` : 'Trash (empty)';
    if (btn.title !== tip) btn.title = tip;
    return;
  }
  if (it.kind !== 'app' && it.kind !== 'launcher') return;
  if (btn.getAttribute('aria-label') !== it.name) btn.setAttribute('aria-label', it.name);
  const running = it.kind === 'app' && it.wins.length > 0;
  // An open app shows its windows on hover instead of a tooltip.
  const tip = running ? '' : it.name;
  if (btn.title !== tip) btn.title = tip;
  slot.classList.toggle('running', running);
  slot.classList.toggle('active', running && state.fgKey === it.key);
  slot.classList.toggle('minimized', running && it.wins.every((w) => w.min));
  if (running && slot.classList.contains('launching')) stopHop(slot);
}

function render() {
  if (drag?.on) return; // don't shuffle icons under the pointer
  const items = model();
  const box = $('items');
  const wanted = new Set(items.map((i) => i.key));
  for (const [key, el] of slots) {
    if (!wanted.has(key) && !el.classList.contains('out')) {
      el.classList.add('out');
      setTimeout(() => {
        if (el.classList.contains('out')) { el.remove(); slots.delete(key); fit(); }
      }, 420);
    }
  }
  let prev = null;
  for (const it of items) {
    let el = slots.get(it.key);
    if (!el) {
      el = create(it);
      slots.set(it.key, el);
      el.classList.add('in');
      requestAnimationFrame(() => requestAnimationFrame(() => el.classList.remove('in')));
    } else if (el.classList.contains('out')) {
      el.classList.remove('out');
    }
    update(el, it);
    const want = prev ? prev.nextSibling : box.firstChild;
    if (want !== el) box.insertBefore(el, want);
    prev = el;
  }
  fit();
}

/** A full Dock shrinks its icons so it always fits the screen, like the Mac's. */
function fit() {
  let icons = 0, seps = 0;
  for (const el of slots.values()) {
    if (el.classList.contains('out')) continue;
    if (el.classList.contains('sep')) seps++; else icons++;
  }
  const room = innerWidth - 48 - seps * 15;
  const u = Math.max(0.45, Math.min(1, room / Math.max(1, icons * 52)));
  document.documentElement.style.setProperty('--u', u.toFixed(3));
}
addEventListener('resize', fit);

// ---------------------------------------------------------------- clicks

function stopHop(slot) {
  clearTimeout(slot._hop);
  slot.classList.remove('launching');
}

function launch(slot, key) {
  invoke('launch', { id: key });
  hop(slot);
}

function hop(slot) {
  slot.classList.add('launching');
  clearTimeout(slot._hop);
  slot._hop = setTimeout(() => slot.classList.remove('launching'), 3500);
}

async function onClick(slot) {
  const it = slot._it;
  if (it.kind === 'launcher') return invoke('open_start');
  if (it.kind === 'trash') return invoke('trash', { op: 'open' });
  if (it.kind !== 'app') return;
  // Several windows: let the previews do the choosing.
  if (it.wins.length > 1) return openPeek(slot);
  closePeek();
  const r = await invoke('dock_click', { key: it.key });
  if (r === 'launched') hop(slot);
}

async function setPins(next) {
  pins = next;
  render();
  await invoke('set_pins', { pins: next });
}

// ---------------------------------------------------------------- window previews

// Rest on an open app for a moment and its windows show above it; once they
// are up, moving along the Dock switches straight to the next app's. Rust
// takes them away when the pointer has left both the icon and the previews.
let peekKey = null;
let peekTimer = 0;
let hoverSlot = null;

function openPeek(slot) {
  clearTimeout(peekTimer);
  const it = slot._it;
  if (it.kind !== 'app' || !it.wins.length || drag?.on) return;
  const r = slot.firstChild.getBoundingClientRect();
  const top = $('dock').getBoundingClientRect().top;
  peekKey = it.key;
  invoke('peek_open', { key: it.key, x: r.left + r.width / 2, l: r.left, t: r.top, r: r.right, b: r.bottom, top });
}

function closePeek() {
  clearTimeout(peekTimer);
  if (!peekKey) return;
  peekKey = null;
  invoke('peek_hide');
}

function hoverIn(slot) {
  hoverSlot = slot;
  clearTimeout(peekTimer);
  const it = slot._it;
  if (it.kind !== 'app' || !it.wins.length || drag) return;
  if (peekKey) openPeek(slot);
  else peekTimer = setTimeout(() => { if (hoverSlot === slot) openPeek(slot); }, 450);
}

function hoverOut(slot) {
  if (hoverSlot === slot) hoverSlot = null;
  clearTimeout(peekTimer);
}

listen('peek:hide', () => { peekKey = null; });

// ---------------------------------------------------------------- drag to reorder

function startDrag(e, slot) {
  if (e.button !== 0 || slot._it.kind !== 'app' || !slot._it.pinned) return;
  drag = { slot, key: slot._it.key, x0: e.clientX, id: e.pointerId, on: false };
}

addEventListener('pointermove', (e) => {
  if (!drag) return;
  const dx = e.clientX - drag.x0;
  if (!drag.on) {
    if (Math.abs(dx) < 6) return;
    drag.on = true;
    closePeek();
    drag.slot.firstChild.setPointerCapture(drag.id);
    drag.slot.classList.add('dragging');
    document.body.classList.add('dragging');
    drag.els = pins.map((p) => slots.get(p)).filter(Boolean);
    drag.from = drag.els.indexOf(drag.slot);
    drag.to = drag.from;
    drag.w = drag.slot.getBoundingClientRect().width;
    hold(true);
  }
  const last = drag.els.length - 1;
  const to = Math.max(0, Math.min(last, drag.from + Math.round(dx / drag.w)));
  const lo = -drag.from * drag.w - drag.w * 0.4;
  const hi = (last - drag.from) * drag.w + drag.w * 0.4;
  drag.slot.style.transform = `translateX(${Math.max(lo, Math.min(hi, dx))}px)`;
  if (to !== drag.to) {
    drag.to = to;
    drag.els.forEach((el, i) => {
      if (el === drag.slot) return;
      let shift = 0;
      if (drag.from < to && i > drag.from && i <= to) shift = -drag.w;
      if (drag.from > to && i >= to && i < drag.from) shift = drag.w;
      el.style.transform = shift ? `translateX(${shift}px)` : '';
    });
  }
});

function endDrag() {
  const d = drag;
  drag = null;
  if (!d?.on) return;
  hold(false);
  dragJustEnded = true;
  setTimeout(() => { dragJustEnded = false; }, 60);
  // Drop without animating: the icons are already where they end up.
  document.body.classList.add('settling');
  for (const el of d.els) el.style.transform = '';
  d.slot.classList.remove('dragging');
  document.body.classList.remove('dragging');
  if (d.to !== d.from) {
    const p = [...pins];
    p.splice(d.from, 1);
    p.splice(d.to, 0, d.key);
    setPins(p);
  } else {
    render();
  }
  requestAnimationFrame(() => requestAnimationFrame(() => document.body.classList.remove('settling')));
}
addEventListener('pointerup', endDrag);
addEventListener('pointercancel', endDrag);

// ---------------------------------------------------------------- drop files on the Trash

const trashSlot = () => slots.get('__trash');
function overTrash(pos) {
  const el = trashSlot();
  if (!el || !pos) return false;
  const r = el.getBoundingClientRect();
  const x = pos.x / devicePixelRatio, y = pos.y / devicePixelRatio;
  return x >= r.left - 6 && x <= r.right + 6 && y >= r.top - 12 && y <= r.bottom + 6;
}
T.webview.getCurrentWebview().onDragDropEvent((e) => {
  const p = e.payload;
  const el = trashSlot();
  if (p.type === 'enter' || p.type === 'over') {
    hold(true);
    el?.classList.toggle('drop', overTrash(p.position));
  } else if (p.type === 'drop') {
    hold(false);
    if (overTrash(p.position) && p.paths?.length) invoke('trash_files', { paths: p.paths });
    el?.classList.remove('drop');
  } else {
    hold(false);
    el?.classList.remove('drop');
  }
});

// ---------------------------------------------------------------- right-click menus

async function showMenu(it, slot) {
  closePeek();
  const { Menu, MenuItem, PredefinedMenuItem } = menu;
  const items = [];
  if (it.kind === 'launcher') {
    items.push(await MenuItem.new({ text: 'Start', action: () => invoke('open_start') }));
    items.push(await MenuItem.new({ text: 'Search (Alt+Space)', action: () => invoke('toggle_launcher') }));
    items.push(await MenuItem.new({ text: 'Control Center', action: () => invoke('toggle_cc') }));
    items.push(await PredefinedMenuItem.new({ item: 'Separator' }));
    items.push(await MenuItem.new({
      text: cfg.dockAutohide ? 'Keep the Dock showing' : 'Hide the Dock automatically',
      action: () => invoke('set_autohide', { which: 'dock', on: !cfg.dockAutohide }),
    }));
    items.push(await PredefinedMenuItem.new({ item: 'Separator' }));
    items.push(await MenuItem.new({ text: 'Quit Panels', action: () => invoke('quit') }));
  } else if (it.kind === 'trash') {
    const n = state.trash || 0;
    items.push(await MenuItem.new({ text: 'Open', action: () => invoke('trash', { op: 'open' }) }));
    items.push(await MenuItem.new({ text: 'Empty Trash...', enabled: n > 0, action: () => invoke('trash', { op: 'empty' }) }));
  } else if (it.kind === 'app') {
    items.push(await MenuItem.new({ text: it.name, enabled: false }));
    if (it.wins.length) {
      items.push(await PredefinedMenuItem.new({ item: 'Separator' }));
      for (const w of it.wins.slice(0, 10)) {
        const t = w.title.length > 60 ? `${w.title.slice(0, 57)}...` : w.title;
        items.push(await MenuItem.new({ text: t, action: () => invoke('focus_window', { hwnd: w.hwnd }) }));
      }
    }
    items.push(await PredefinedMenuItem.new({ item: 'Separator' }));
    items.push(await MenuItem.new({ text: 'New window', action: () => launch(slot, it.key) }));
    if (it.pinned) {
      items.push(await MenuItem.new({ text: 'Remove from Dock', action: () => setPins(pins.filter((p) => p !== it.key)) }));
    } else {
      items.push(await MenuItem.new({ text: 'Keep in Dock', action: () => setPins([...pins, it.key]) }));
    }
    if (it.wins.length) {
      items.push(await PredefinedMenuItem.new({ item: 'Separator' }));
      items.push(await MenuItem.new({
        text: it.wins.length > 1 ? `Close ${it.wins.length} windows` : 'Close window',
        action: () => it.wins.forEach((w) => invoke('close_window', { hwnd: w.hwnd })),
      }));
    }
  } else {
    return;
  }
  const m = await Menu.new({ items });
  hold(true);
  try { await m.popup(); } finally { hold(false); }
}

listen('panels:config', (e) => { cfg = e.payload; });

// ---------------------------------------------------------------- files bar

// Left of the Dock: the folders you used lately or, with the switch, the
// files, newest first. A few show at a time; scroll over the bar, drag it, or
// use the arrows for more. Click opens; right-click for more.
const IW = 64; // one item's width
const MAX_SHOWN = 6;
const files = $('files');
const fview = $('fview');
const frow = $('frow');
const fclamp = (v, a, b) => Math.max(a, Math.min(b, v));
let fmode = localStorage.getItem('panels.filesMode') === 'files' ? 'files' : 'folders';
const flists = { folders: [], files: [] };
const fkeys = { folders: '', files: '' };
let fpos = 0;
let fshown = 0;
let fover = false;
let fstale = false;
let floaded = 0;
let frendered = false;
let fdrag = null;
$('fFolders').innerHTML = I.folder();
$('fFiles').innerHTML = I.doc();
$('fPrev').innerHTML = I.back();
$('fNext').innerHTML = I.forward();

const filesOn = () => cfg.filesBar !== false;
const dirOf = (p) => p.replace(/[\\/][^\\/]*$/, '') || p;

async function loadRecent() {
  if (!filesOn()) return;
  floaded = Date.now();
  const [fo, fi] = await Promise.all([
    invoke('recent_items', { folders: true }),
    invoke('recent_items', { folders: false }),
  ]);
  let changed = false;
  for (const [m, list] of [['folders', fo], ['files', fi]]) {
    const k = JSON.stringify(list.map((x) => x.path));
    if (k === fkeys[m]) continue;
    fkeys[m] = k;
    flists[m] = list;
    if (m === fmode) changed = true;
  }
  // Don't move things about under the pointer.
  if (changed || !frendered) { if (fover) fstale = true; else renderFiles(); }
}

function fitem(f) {
  const b = document.createElement('button');
  b.className = 'fit';
  b.title = `${f.name}\n${fmode === 'files' ? dirOf(f.path) : f.path}`;
  b.setAttribute('aria-label', f.name);
  const img = document.createElement('img');
  img.draggable = false;
  img.src = iconUrl(`file:${f.path}`, 64);
  img.onerror = () => { img.onerror = null; img.src = iconUrl('exe:C:\\Windows\\explorer.exe', 64); };
  const l = document.createElement('span');
  l.className = 'fl';
  l.textContent = f.name;
  b.append(img, l);
  b.addEventListener('click', () => { if (!fdrag?.moved) openRecent(f, b); });
  b.addEventListener('contextmenu', (e) => { e.preventDefault(); e.stopPropagation(); filesMenu(f); });
  return b;
}

function renderFiles(swap = false) {
  frendered = true;
  const list = flists[fmode];
  files.classList.toggle('filemode', fmode === 'files');
  $('fFolders').classList.toggle('on', fmode === 'folders');
  $('fFiles').classList.toggle('on', fmode === 'files');
  frow.replaceChildren(...list.map(fitem));
  $('fnone').hidden = list.length > 0;
  $('fnone').textContent = fmode === 'files' ? 'No recent files' : 'No recent folders';
  fpos = 0;
  if (swap) { frow.classList.remove('swap'); void frow.offsetWidth; frow.classList.add('swap'); }
  layoutFiles();
}

/** As many as fit between the screen's left edge and the Dock, up to six. */
function layoutFiles() {
  const n = flists[fmode].length;
  const room = $('dock').getBoundingClientRect().left - 14 - 8 - (30 + 5 + 14);
  const fits = Math.floor(room / IW);
  const show = filesOn() && floaded > 0 && fits >= 2 && !covered;
  if (files.hidden !== !show) { files.hidden = !show; setTimeout(reportRect, 30); }
  if (!show) return;
  fshown = Math.min(MAX_SHOWN, fits, n);
  fview.style.width = n ? `${fshown * IW}px` : '';
  fpos = fclamp(fpos, 0, Math.max(0, n - fshown));
  frow.classList.remove('still');
  frow.style.transform = `translateX(${-fpos * IW}px)`;
  const back = fpos > 0, more = fpos + fshown < n;
  fview.classList.toggle('l', back);
  fview.classList.toggle('r', more);
  $('fPrev').classList.toggle('can', back);
  $('fNext').classList.toggle('can', more);
  const what = fmode === 'files' ? 'Recent files' : 'Recent folders';
  fview.setAttribute('aria-label', n ? `${what}, ${fpos + 1} to ${fpos + fshown} of ${n}` : `${what}, none`);
  glass.kick(800);
  setTimeout(reportRect, 500);
}

function fscroll(by) {
  const n = flists[fmode].length;
  const next = fclamp(fpos + by, 0, Math.max(0, n - fshown));
  if (next !== fpos) { fpos = next; layoutFiles(); }
}

function setMode(m) {
  if (m === fmode) return;
  fmode = m;
  localStorage.setItem('panels.filesMode', m);
  renderFiles(true);
}
$('fFolders').addEventListener('click', () => setMode('folders'));
$('fFiles').addEventListener('click', () => setMode('files'));
$('fPrev').addEventListener('click', (e) => { e.stopPropagation(); fscroll(-Math.max(1, fshown - 1)); });
$('fNext').addEventListener('click', (e) => { e.stopPropagation(); fscroll(Math.max(1, fshown - 1)); });

async function openRecent(f, b) {
  b.classList.remove('go');
  void b.offsetWidth;
  b.classList.add('go');
  // Gone since (moved or deleted): the list catches up.
  if (!(await invoke('open_path', { path: f.path }))) loadRecent();
}

// Scrolling: one item per wheel notch (a big step in one event), or per
// stretch of a two-finger swipe (many small ones).
let fwheel = 0;
let fwheelAt = 0;
files.addEventListener('wheel', (e) => {
  e.preventDefault();
  const d = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
  if (Math.abs(d) >= 40) { fwheel = 0; fscroll(Math.sign(d)); return; }
  const now = performance.now();
  if (now - fwheelAt > 300) fwheel = 0;
  fwheelAt = now;
  fwheel += d;
  if (Math.abs(fwheel) >= 60) { fscroll(Math.sign(fwheel)); fwheel = 0; }
}, { passive: false });

// Dragging sideways scrolls too, and lands on a whole item.
fview.addEventListener('pointerdown', (e) => {
  if (e.button !== 0 || e.target.closest('.farr')) return;
  fdrag = { x: e.clientX, id: e.pointerId, moved: false };
});
fview.addEventListener('pointermove', (e) => {
  if (!fdrag || e.pointerId !== fdrag.id) return;
  // The button came up somewhere we didn't hear about: not a drag.
  if (!(e.buttons & 1)) { if (fdrag.moved) layoutFiles(); fdrag = null; return; }
  const dx = e.clientX - fdrag.x;
  if (!fdrag.moved && Math.abs(dx) < 6) return;
  if (!fdrag.moved) { fdrag.moved = true; fview.setPointerCapture(e.pointerId); frow.classList.add('still'); }
  const max = Math.max(0, flists[fmode].length - fshown) * IW;
  let x = fpos * IW - dx;
  if (x < 0) x /= 3; else if (x > max) x = max + (x - max) / 3;
  frow.style.transform = `translateX(${-x}px)`;
  glass.kick(200);
});
const fdrop = (e) => {
  if (!fdrag || e.pointerId !== fdrag.id) return;
  const d = fdrag;
  if (d.moved) { fpos = Math.round((fpos * IW - (e.clientX - d.x)) / IW); layoutFiles(); }
  // The click that ends a drag doesn't open anything.
  setTimeout(() => { if (fdrag === d) fdrag = null; }, 0);
};
fview.addEventListener('pointerup', fdrop);
fview.addEventListener('pointercancel', fdrop);

files.addEventListener('pointerenter', () => {
  fover = true;
  if (Date.now() - floaded > 4000) loadRecent();
});
files.addEventListener('pointerleave', () => {
  fover = false;
  if (fstale) { fstale = false; renderFiles(); }
});
files.addEventListener('contextmenu', (e) => { e.preventDefault(); filesMenu(null); });

async function filesMenu(f) {
  closePeek();
  const { Menu, MenuItem, PredefinedMenuItem } = menu;
  const items = [];
  if (f) {
    items.push(await MenuItem.new({ text: 'Open', action: () => invoke('open_path', { path: f.path }) }));
    items.push(await MenuItem.new({ text: 'Show in File Explorer', action: () => invoke('reveal_path', { path: f.path }) }));
    items.push(await PredefinedMenuItem.new({ item: 'Separator' }));
  }
  const other = fmode === 'files' ? 'folders' : 'files';
  items.push(await MenuItem.new({ text: `Show recent ${other}`, action: () => setMode(other) }));
  items.push(await MenuItem.new({ text: 'Hide the files bar', action: () => invoke('set_option', { key: 'filesBar', on: false }) }));
  const m = await Menu.new({ items });
  hold(true);
  try { await m.popup(); } finally { hold(false); }
}

listen('panels:config', (e) => {
  const was = filesOn();
  cfg = e.payload;
  if (filesOn() && !was) loadRecent();
  else layoutFiles();
});
new ResizeObserver(() => layoutFiles()).observe($('dock'));
addEventListener('resize', () => layoutFiles());
filesReady = true;
loadRecent();
setInterval(loadRecent, 20000);
