// The Panels desktop: what's on your desktop, sorted onto glass cards by kind.
// Double-click (or Enter) opens, right-click for more, drag files in from
// File Explorer to put them on the desktop.
import { Glass } from './glass.js';
import { invoke, listen, menu, wallpaperBackdrop, applyTheme, iconUrl } from './common.js';
import * as I from './icons.js';

const T = window.__TAURI__;
const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 6, refract: 18, bevel: 16, k: 0, shadow: 0.22, chroma: 0.14, sat: 1.4,
});
const backdrop = await wallpaperBackdrop(glass, (lum) =>
  applyTheme(glass, lum, { dark: [0.03, 0.035, 0.06, 0.2], light: [1, 1, 1, 0.24] }));

const KINDS = { 2: 'Apps', 1: 'Folders', 4: 'Documents', 3: 'Pictures', 5: 'Music and video', 6: 'Archives', 7: 'Other' };
const ORDER = [2, 1, 4, 3, 5, 6, 7];
const desk = $('desk');

let items = [];
let lastKey = '';
let sel = new Set();
let anchor = null;
let renaming = null;
let cfg = await invoke('get_config');
const closed = new Set(JSON.parse(localStorage.getItem('closed') || '[]').map(Number));

listen('panels:config', (e) => { cfg = e.payload; });
listen('panels:state', (e) => backdrop.check(e.payload.wallpaper));
let reloadTimer = 0;
listen('desktop:changed', () => { clearTimeout(reloadTimer); reloadTimer = setTimeout(reload, 150); });

document.body.classList.add('intro');
await reload();
setTimeout(() => document.body.classList.remove('intro'), 1500);
// Belt and braces for changes nobody announced.
setInterval(reload, 10000);

async function reload() {
  const next = await invoke('desktop_items');
  const key = JSON.stringify(next);
  if (key === lastKey || renaming) return;
  lastKey = key;
  items = next;
  sel = new Set([...sel].filter((p) => items.some((i) => i.path === p)));
  render();
}

// ---------------------------------------------------------------- drawing

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

/** Shown order, card by card: what arrow keys and Shift-click go by. */
function visual() {
  return ORDER.flatMap((k) => (closed.has(k) ? [] : items.filter((i) => i.kind === k)));
}

function render() {
  const cards = [];
  for (const k of ORDER) {
    const list = items.filter((i) => i.kind === k);
    if (list.length) cards.push(card(k, list));
  }
  desk.replaceChildren(...cards);
}

function card(kind, list) {
  const sec = el('section', 'stack');
  sec.dataset.glass = '';
  sec.dataset.kind = kind;
  sec.classList.toggle('closed', closed.has(kind));
  const head = el('header');
  const chev = el('span', 'chev');
  chev.innerHTML = I.chevron();
  head.append(chev, el('span', 't', KINDS[kind]), el('span', 'n', String(list.length)));
  head.addEventListener('click', () => {
    if (closed.has(kind)) closed.delete(kind); else closed.add(kind);
    localStorage.setItem('closed', JSON.stringify([...closed]));
    sec.classList.toggle('closed', closed.has(kind));
  });
  const peek = el('div', 'peek');
  for (const it of list.slice(0, 9)) {
    const im = el('img');
    im.src = iconUrl(`file:${it.path}`, 64);
    peek.append(im);
  }
  peek.addEventListener('click', () => head.click());
  const grid = el('div', 'grid');
  for (const it of list) grid.append(tile(it));
  sec.append(head, peek, grid);
  return sec;
}

function tile(it) {
  const t = el('div', 'tile');
  t.dataset.path = it.path;
  t.title = it.name;
  if (it.kind === 3) t.classList.add('pic');
  t.classList.toggle('sel', sel.has(it.path));
  const img = el('img');
  img.src = iconUrl(`file:${it.path}`, 128);
  // One retry (Windows can be slow to hand over an icon), then a plain one.
  img.onerror = () => {
    img.onerror = () => { img.onerror = null; img.src = iconUrl('exe:C:\\Windows\\explorer.exe', 128); };
    setTimeout(() => { img.src = `${iconUrl(`file:${it.path}`, 128)}&r=1`; }, 1200);
  };
  t.append(img, el('span', 'label', it.name));
  return t;
}

function paintSel() {
  for (const t of desk.querySelectorAll('.tile')) t.classList.toggle('sel', sel.has(t.dataset.path));
}

let toastTimer = 0;
function toast(msg) {
  const t = $('toast');
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, 4000);
}

// ---------------------------------------------------------------- doing things

const itemOf = (path) => items.find((i) => i.path === path);
const selected = () => visual().filter((i) => sel.has(i.path));

function open(paths) {
  for (const p of paths.slice(0, 12)) invoke('desktop_open', { path: p });
}

function trash(paths) {
  if (paths.length) invoke('trash_files', { paths });
  sel.clear();
}

function rename(path) {
  const t = desk.querySelector(`.tile[data-path="${CSS.escape(path)}"]`);
  const it = itemOf(path);
  if (!t || !it) return;
  renaming = path;
  const label = t.querySelector('.label');
  const input = el('input');
  input.value = it.name;
  input.spellcheck = false;
  label.replaceWith(input);
  input.focus();
  input.select();
  let done = false;
  const finish = async (keep) => {
    if (done) return;
    done = true;
    const name = input.value.trim();
    renaming = null;
    if (keep && name && name !== it.name) {
      try {
        const np = await invoke('desktop_rename', { path, name });
        sel = new Set([np]);
      } catch (e) {
        toast(String(e));
      }
    }
    lastKey = '';
    await reload();
  };
  input.addEventListener('keydown', (e) => {
    e.stopPropagation();
    if (e.key === 'Enter') finish(true);
    else if (e.key === 'Escape') finish(false);
  });
  input.addEventListener('blur', () => finish(true));
  input.addEventListener('pointerdown', (e) => e.stopPropagation());
  input.addEventListener('dblclick', (e) => e.stopPropagation());
}

async function newFolder() {
  const p = await invoke('desktop_new_folder');
  if (!p) return toast("Couldn't make a new folder.");
  if (closed.has(1)) { closed.delete(1); localStorage.setItem('closed', JSON.stringify([...closed])); }
  sel = new Set([p]);
  lastKey = '';
  await reload();
  rename(p);
}

function keepInDock(paths) {
  const add = paths.map((p) => `exe:${p}`).filter((k) => !(cfg.pins || []).includes(k));
  if (add.length) invoke('set_pins', { pins: [...(cfg.pins || []), ...add] });
}

// ---------------------------------------------------------------- mouse and keys

desk.addEventListener('pointerdown', (e) => {
  if (e.button !== 0 && e.button !== 2) return;
  const t = e.target.closest('.tile');
  if (!t) {
    if (!e.target.closest('header, .peek')) { sel.clear(); paintSel(); }
    return;
  }
  const p = t.dataset.path;
  if (e.button === 2) {
    if (!sel.has(p)) { sel = new Set([p]); anchor = p; }
  } else if (e.ctrlKey) {
    if (sel.has(p)) sel.delete(p); else sel.add(p);
    anchor = p;
  } else if (e.shiftKey && anchor) {
    const v = visual().map((i) => i.path);
    const [a, b] = [v.indexOf(anchor), v.indexOf(p)].sort((x, y) => x - y);
    if (a >= 0) sel = new Set(v.slice(a, b + 1));
  } else {
    sel = new Set([p]);
    anchor = p;
  }
  paintSel();
});

desk.addEventListener('dblclick', (e) => {
  const t = e.target.closest('.tile');
  if (t) open([t.dataset.path]);
});

document.addEventListener('keydown', (e) => {
  if (renaming) return;
  const v = visual();
  const cur = v.findIndex((i) => i.path === anchor);
  const move = (to) => {
    const it = v[Math.max(0, Math.min(v.length - 1, to))];
    if (!it) return;
    anchor = it.path;
    sel = new Set([it.path]);
    paintSel();
    desk.querySelector(`.tile[data-path="${CSS.escape(it.path)}"]`)?.scrollIntoView({ block: 'nearest' });
  };
  if (e.key === 'Enter') open(selected().map((i) => i.path));
  else if (e.key === 'Delete') trash(selected().map((i) => i.path));
  else if (e.key === 'F2' && sel.size === 1) rename([...sel][0]);
  else if (e.key === 'Escape') { sel.clear(); paintSel(); }
  else if (e.key === 'a' && e.ctrlKey) { sel = new Set(v.map((i) => i.path)); paintSel(); }
  else if (e.key === 'ArrowRight') move(cur < 0 ? 0 : cur + 1);
  else if (e.key === 'ArrowLeft') move(cur < 0 ? 0 : cur - 1);
  else if (e.key === 'ArrowDown') move(cur < 0 ? 0 : cur + 4);
  else if (e.key === 'ArrowUp') move(cur < 0 ? 0 : cur - 4);
  else return;
  e.preventDefault();
});

// ---------------------------------------------------------------- right-click

desk.addEventListener('contextmenu', async (e) => {
  const { Menu, MenuItem, PredefinedMenuItem } = menu;
  const sep = () => PredefinedMenuItem.new({ item: 'Separator' });
  const t = e.target.closest('.tile');
  const list = [];
  if (t) {
    const paths = selected().map((i) => i.path);
    const one = paths.length === 1 ? itemOf(paths[0]) : null;
    list.push(await MenuItem.new({ text: paths.length > 1 ? `Open ${paths.length} items` : 'Open', action: () => open(paths) }));
    if (one) {
      list.push(await MenuItem.new({ text: 'Show in File Explorer', action: () => invoke('desktop_reveal', { path: one.path }) }));
      list.push(await MenuItem.new({ text: 'Rename', action: () => rename(one.path) }));
    }
    if (selected().every((i) => i.kind === 2)) {
      list.push(await MenuItem.new({ text: 'Keep in Dock', action: () => keepInDock(paths) }));
    }
    list.push(await sep());
    list.push(await MenuItem.new({ text: 'Move to Trash', action: () => trash(paths) }));
  } else {
    list.push(await MenuItem.new({ text: 'New Folder', action: newFolder }));
    list.push(await sep());
    list.push(await MenuItem.new({ text: 'Change Wallpaper...', action: () => invoke('toggle_cc') }));
    list.push(await MenuItem.new({ text: 'Display Settings', action: () => invoke('open_uri', { uri: 'ms-settings:display' }) }));
    list.push(await sep());
    list.push(await MenuItem.new({ text: 'Use Windows desktop icons', action: () => invoke('set_mac_desktop', { on: false }) }));
  }
  const m = await Menu.new({ items: list });
  await m.popup();
});

// ---------------------------------------------------------------- drag in from File Explorer

T.webview.getCurrentWebview().onDragDropEvent((e) => {
  const p = e.payload;
  if (p.type === 'enter' || p.type === 'over') {
    document.body.classList.add('dropping');
  } else {
    document.body.classList.remove('dropping');
    if (p.type === 'drop' && p.paths?.length) invoke('desktop_drop', { paths: p.paths });
  }
});
