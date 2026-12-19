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
setAway(!(await invoke('edge_shown', { label: LABEL })));
listen(`${LABEL}:edge`, (e) => setAway(!e.payload));

/** Tell Rust where the glass is, so it knows when the pointer has left it. */
function reportRect() {
  const r = $('dock').getBoundingClientRect();
  invoke('dock_rect', { x: r.left, w: r.width });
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
