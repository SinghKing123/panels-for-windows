// The Panels desktop: a home screen in the style of macOS Launchpad. What's on
// your desktop comes first (apps, then folders and files), then every app from
// A to Z, in rows on one glass sheet, a page at a time.
// Click opens. Type to search. Scroll, swipe, drag sideways or use the dots to
// change page. Right-click for more. Drag files in from File Explorer to put
// them on the desktop.
import { Glass } from './glass.js';
import { invoke, listen, menu, wallpaperBackdrop, applyTheme, iconUrl } from './common.js';
import * as I from './icons.js';

const T = window.__TAURI__;
const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 9, refract: 22, bevel: 20, k: 0, shadow: 0.24, chroma: 0.16, sat: 1.45,
});
const backdrop = await wallpaperBackdrop(glass, (lum) =>
  applyTheme(glass, lum, { dark: [0.03, 0.035, 0.06, 0.2], light: [1, 1, 1, 0.24] }));

/** Desktop items by kind, in this order: apps, folders, documents, pictures, media, archives, other. */
const ORDER = [2, 1, 4, 3, 5, 6, 7];
// Sorting the Start menu's entries, as Launchpad does: help files, web links
// and uninstallers never show; system utilities and developer tools go into
// two folders at the end; everything else is an app, A to Z.
const HIDE_NAME = /\b(uninstall|uninstaller|readme|read me|release notes|documentation|module docs|manuals?|help|aide|hilfe|ayuda|tutorials?|totoriels|samples?|website|web site|licen[cs]e|changelog|what is new|what's new|support center|telemetry log|language preferences|install additional tools)\b|private browsing/i;
const HIDE_ID = /^https?:|\.(chm|txt|url|html?|pdf|rtf|md)$|\\panels\.exe$/i;
// System32, SysWOW64 and the Windows folder, as Windows writes them in app ids.
const SYSTEM_DIRS = ['{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}', '{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}', '{F38BF404-1D43-42F2-9305-67DE0B28FC23}'];
const TOOL_IDS = new Set(['Microsoft.Windows.ControlPanel', 'Microsoft.Windows.AdministrativeTools', 'Microsoft.Windows.Shell.RunDialog', 'Microsoft.Windows.RemoteDesktop', 'Microsoft.Windows.MediaPlayer32']);
const TOOL_NAME = /^(computer management|event viewer|performance monitor|resource monitor|task scheduler|task manager|disk management|print management|services)$/i;
const DEV_NAME = /application verifier|command prompt for vs|native tools command prompt|cross tools command prompt|^developer (command prompt|powershell)|^git (bash|cmd|gui)$|^node\.js|^python\b|^idle\b|cygwin|sdk shell|cloud tools for powershell|debuggable package manager|visual studio installer|^wsl$|software development kit/i;
const FOLDERS = [['tools', 'Windows Tools'], ['dev', 'Developer']];

function sortApp(a) {
  if (HIDE_NAME.test(a.name) || HIDE_ID.test(a.id)) return 'hide';
  if (a.id.includes('\\Windows Kits\\') || DEV_NAME.test(a.name)) return 'dev';
  if (TOOL_IDS.has(a.id) || TOOL_NAME.test(a.name) || SYSTEM_DIRS.some((d) => a.id.startsWith(`${d}\\`))) return 'tools';
  return 'app';
}
const CELL_W = 112;
const CELL_H = 116;
const PAD_X = 24;
const PAD_Y = 20;
/** Space between pages as they slide past each other. */
const GAP = 64;

const home = $('home');
const sheet = $('sheet');
const track = $('track');
const dots = $('dots');
const q = $('q');
$('findI').innerHTML = I.search();
$('folderBack').innerHTML = I.back();
$('folderHead').addEventListener('click', () => closeFolder());

let items = [];
let apps = [];
let cfg = await invoke('get_config');
let pages = [];
let page = 0;
let cols = 8;
let rows = 5;
/** Keyboard focus: an index into the shown page, or -1. */
let cur = -1;
/** Selected desktop items (by path), for Delete, F2 and the right-click menu. */
let sel = new Set();
let anchor = null;
let renaming = null;
let lastItems = '';
let lastApps = '';
/** The folder that's open (its entry), and the page to go back to. */
let folder = null;
let folderFrom = 0;

listen('panels:config', (e) => { cfg = e.payload; });
listen('panels:state', (e) => backdrop.check(e.payload.wallpaper));
let reloadTimer = 0;
listen('desktop:changed', () => { clearTimeout(reloadTimer); reloadTimer = setTimeout(reload, 150); });


async function reload(withApps = false) {
  const [next, nextApps] = await Promise.all([
    invoke('desktop_items'),
    withApps || !apps.length ? invoke('list_apps') : Promise.resolve(apps),
  ]);
  const ki = JSON.stringify(next);
  const ka = JSON.stringify(nextApps);
  if ((ki === lastItems && ka === lastApps) || renaming) return;
  lastItems = ki;
  lastApps = ka;
  items = next;
  apps = nextApps;
  sel = new Set([...sel].filter((p) => items.some((i) => i.path === p)));
  rebuild();
}

// ---------------------------------------------------------------- pages

const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const byName = (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' });

/** How many columns and rows fit between the bar and the Dock. */
function measure() {
  const cs = getComputedStyle(document.documentElement);
  const bar = parseFloat(cs.getPropertyValue('--bar')) || 32;
  const dock = parseFloat(cs.getPropertyValue('--dock')) || 74;
  cols = clamp(Math.floor((Math.min(innerWidth * 0.8, 8 * CELL_W + 2 * PAD_X) - 2 * PAD_X) / CELL_W), 3, 8);
  // Room left for the grid once the search field, the dots and margins are in.
  const room = innerHeight - bar - dock - 36 - 30 - 2 * 18 - 48 - 2 * PAD_Y;
  rows = clamp(Math.floor(room / CELL_H), 2, 5);
  sheet.style.width = `${cols * CELL_W + 2 * PAD_X}px`;
  document.documentElement.style.setProperty('--cols', cols);
}

function entries() {
  const desk = ORDER.flatMap((k) => items.filter((i) => i.kind === k))
    .map((i) => ({ key: `file:${i.path}`, name: i.name, path: i.path, kind: i.kind, desk: true }));
  const groups = { app: [], tools: [], dev: [] };
  const seen = new Set();
  for (const a of [...apps].sort(byName)) {
    const g = sortApp(a);
    // One of each name (Windows lists some apps twice).
    if (g === 'hide' || seen.has(a.name.toLowerCase())) continue;
    seen.add(a.name.toLowerCase());
    groups[g].push({ key: a.id, name: a.name, id: a.id, desk: false });
  }
  const folders = FOLDERS.filter(([g]) => groups[g].length)
    .map(([g, name]) => ({ key: `folder:${g}`, name, folder: true, list: groups[g] }));
  // Everything that can be found by searching, folders' insides included.
  const every = [...desk, ...groups.app, ...groups.tools, ...groups.dev];
  return { desk, all: [...groups.app, ...folders], every };
}

function score(name, query) {
  const n = name.toLowerCase();
  if (n.startsWith(query)) return 3;
  if (n.split(/[\s\-_.&()]+/).some((w) => w.startsWith(query))) return 2;
  return n.includes(query) ? 1 : 0;
}

/** Split everything into pages, or one page of matches while searching. */
function rebuild() {
  const per = cols * rows;
  const { desk, all, every } = entries();
  const query = q.value.trim().toLowerCase();
  const was = pages[page]?.list[0]?.key;
  pages = [];
  if (query) folder = null;
  showFolderHead();
  if (folder) {
    // The folder's latest contents (apps may have changed since it opened).
    const now = all.find((e) => e.key === folder.key);
    if (now) folder = now;
    for (let i = 0; i < folder.list.length; i += per) pages.push({ kind: 'folder', list: folder.list.slice(i, i + per) });
    if (!pages.length) pages.push({ kind: 'folder', list: [] });
  } else if (query) {
    const seen = new Set();
    const found = every
      .map((e) => ({ e, s: score(e.name, query) }))
      .filter((x) => x.s > 0 && !seen.has(x.e.name.toLowerCase()) && seen.add(x.e.name.toLowerCase()))
      .sort((a, b) => b.s - a.s || byName(a.e, b.e))
      .slice(0, per)
      .map((x) => x.e);
    pages.push({ kind: 'find', list: found });
  } else {
    for (let i = 0; i < desk.length; i += per) pages.push({ kind: 'desk', list: desk.slice(i, i + per) });
    for (let i = 0; i < all.length; i += per) pages.push({ kind: 'apps', list: all.slice(i, i + per) });
  }
  // Stay on the same page across reloads.
  const keep = pages.findIndex((p) => p.list[0]?.key === was);
  page = query ? 0 : keep >= 0 ? keep : clamp(page, 0, Math.max(0, pages.length - 1));
  if (query) cur = pages[0].list.length ? 0 : -1;
  render();
}

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

function render() {
  track.replaceChildren(...pages.map((p, i) => pageEl(p, i)));
  $('none').hidden = !(pages.length === 1 && pages[0].kind === 'find' && !pages[0].list.length);
  dots.replaceChildren(...pages.map((p, i) => {
    const d = el('button', 'dot');
    d.title = p.kind === 'desk' ? 'Desktop' : p.kind === 'apps' ? `Apps ${p.list[0].name[0].toUpperCase()}–${p.list[p.list.length - 1].name[0].toUpperCase()}` : p.kind === 'folder' ? folder?.name || '' : 'Matches';
    d.addEventListener('click', () => go(i));
    return d;
  }));
  dots.hidden = pages.length < 2;
  go(page, false);
  paint();
}

function pageEl(p, n) {
  const g = el('div', 'page');
  // A short page (a few matches, a small desktop) sits in the middle.
  if (p.list.length < cols) {
    g.style.gridTemplateColumns = `repeat(${Math.max(1, p.list.length)}, var(--cell-w))`;
    g.style.justifyContent = 'center';
  }
  p.list.forEach((e, i) => g.append(tile(e, i, n)));
  return g;
}

/** A folder's icon: the first nine apps inside, small, on a glass square. */
function folderIcon(e) {
  const f = el('span', 'fold');
  for (const a of e.list.slice(0, 9)) {
    const im = el('img');
    im.src = iconUrl(a.key, 48);
    im.draggable = false;
    im.onerror = () => { im.style.visibility = 'hidden'; };
    f.append(im);
  }
  return f;
}

function showFolderHead() {
  $('find').hidden = !!folder;
  $('folderHead').hidden = !folder;
  if (folder) $('folderName').textContent = folder.name;
}

function openFolder(e) {
  folderFrom = page;
  folder = e;
  page = 0;
  cur = -1;
  sel.clear();
  document.body.classList.add('infolder');
  rebuild();
  go(0, false);
}

function closeFolder() {
  if (!folder) return;
  folder = null;
  cur = -1;
  document.body.classList.remove('infolder');
  rebuild();
  go(folderFrom, false);
}

function tile(e, i, n) {
  const t = el('div', 'tile');
  t.dataset.key = e.key;
  t.dataset.i = i;
  if (e.kind === 3) t.classList.add('pic');
  t.style.setProperty('--d', `${Math.min(i, 30) * 14}ms`);
  if (e.folder) {
    t.classList.add('is-folder');
    t.append(folderIcon(e), el('span', 'label', e.name));
    return t;
  }
  const img = el('img');
  if (n > page + 1) img.loading = 'lazy';
  img.src = iconUrl(e.key, 128);
  img.draggable = false;
  // One retry (Windows can be slow to hand over an icon), then a plain one.
  img.onerror = () => {
    img.onerror = () => { img.onerror = null; img.src = iconUrl('exe:C:\\Windows\\explorer.exe', 128); };
    setTimeout(() => { img.src = `${iconUrl(e.key, 128)}&r=1`; }, 1200);
  };
  t.append(img, el('span', 'label', e.name));
  return t;
}

const pageW = () => cols * CELL_W;

/** Show page n, sliding to it. The sheet grows or shrinks to that page's rows. */
function go(n, animate = true) {
  const next = clamp(n, 0, Math.max(0, pages.length - 1));
  if (next !== page) { cur = -1; page = next; }
  track.classList.toggle('still', !animate);
  track.style.transform = `translateX(${-page * (pageW() + GAP)}px)`;
  const used = Math.max(1, Math.ceil((pages[page]?.list.length || 0) / cols));
  sheet.style.height = `${Math.min(used, rows) * CELL_H + 2 * PAD_Y}px`;
  [...dots.children].forEach((d, i) => d.classList.toggle('on', i === page));
  // Icons on the next page load before it slides in.
  for (const img of track.children[page + 1]?.querySelectorAll('img[loading="lazy"]') || []) img.loading = 'eager';
  glass.kick(900);
}

const shown = () => pages[page]?.list || [];
const tileAt = (i) => track.children[page]?.children[i];
const entryOf = (t) => pages[page]?.list[+t.dataset.i];

function paint() {
  for (const t of track.querySelectorAll('.tile')) {
    const e = t.closest('.page') === track.children[page] ? entryOf(t) : null;
    // (classList.toggle flips the class when given undefined, so always a boolean)
    t.classList.toggle('sel', !!(e && e.desk && sel.has(e.path)));
    t.classList.toggle('focus', !!(e && +t.dataset.i === cur));
  }
}

// ---------------------------------------------------------------- doing things

const itemOf = (path) => items.find((i) => i.path === path);
const selectedDesk = () => shown().filter((e) => e.desk && sel.has(e.path));

function launch(e, t) {
  if (e.folder) { openFolder(e); return; }
  if (t) { t.classList.remove('go'); void t.offsetWidth; t.classList.add('go'); }
  if (e.desk) invoke('desktop_open', { path: e.path });
  else invoke('launch', { id: e.id });
  if (q.value) setTimeout(clearSearch, 250);
}

function clearSearch() {
  q.value = '';
  q.blur();
  cur = -1;
  rebuild();
}

function trash(paths) {
  if (paths.length) invoke('trash_files', { paths });
  sel.clear();
}

let toastTimer = 0;
function toast(msg) {
  const t = $('toast');
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, 4000);
}

function rename(path) {
  const t = track.querySelector(`.tile[data-key="${CSS.escape(`file:${path}`)}"]`);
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
      } catch (err) {
        toast(String(err));
      }
    }
    lastItems = '';
    await reload();
  };
  input.addEventListener('keydown', (ev) => {
    ev.stopPropagation();
    if (ev.key === 'Enter') finish(true);
    else if (ev.key === 'Escape') finish(false);
  });
  input.addEventListener('blur', () => finish(true));
  input.addEventListener('pointerdown', (ev) => ev.stopPropagation());
  input.addEventListener('click', (ev) => ev.stopPropagation());
}

async function newFolder() {
  const p = await invoke('desktop_new_folder');
  if (!p) return toast("Couldn't make a new folder.");
  sel = new Set([p]);
  lastItems = '';
  await reload();
  const at = pages.findIndex((pg) => pg.list.some((e) => e.path === p));
  if (at >= 0) go(at);
  rename(p);
}

const pins = () => cfg.pins || [];
const startPins = () => cfg.startPins || [];
const dockKey = (e) => (e.desk ? `exe:${e.path}` : e.id);

// ---------------------------------------------------------------- mouse

// Press, then either a click (open) or a sideways drag (change page).
let press = null;
sheet.addEventListener('pointerdown', (ev) => {
  if (ev.button !== 0 || renaming) return;
  press = { x: ev.clientX, y: ev.clientY, id: ev.pointerId, drag: false, t: ev.target.closest('.tile') };
});
addEventListener('pointermove', (ev) => {
  if (!press || ev.pointerId !== press.id) return;
  const dx = ev.clientX - press.x;
  if (!press.drag && Math.abs(dx) > 8 && Math.abs(dx) > Math.abs(ev.clientY - press.y) && pages.length > 1) {
    press.drag = true;
    sheet.setPointerCapture(ev.pointerId);
    track.classList.add('still');
  }
  if (press.drag) {
    // Rubber band past the first and last page.
    const edge = (page === 0 && dx > 0) || (page === pages.length - 1 && dx < 0);
    track.style.transform = `translateX(${-page * (pageW() + GAP) + (edge ? dx / 3 : dx)}px)`;
    glass.kick(200);
  }
});
addEventListener('pointerup', (ev) => {
  if (!press || ev.pointerId !== press.id) return;
  const p = press;
  press = null;
  if (p.drag) {
    const dx = ev.clientX - p.x;
    go(Math.abs(dx) > 70 ? page + (dx < 0 ? 1 : -1) : page);
    return;
  }
  const t = ev.target.closest('.tile');
  if (!t || t !== p.t || t.closest('.page') !== track.children[page]) {
    if (!ev.target.closest('#find')) { sel.clear(); cur = -1; paint(); }
    return;
  }
  const e = entryOf(t);
  if (!e) return;
  cur = +t.dataset.i;
  if (e.desk && (ev.ctrlKey || ev.shiftKey)) {
    if (ev.ctrlKey) {
      if (sel.has(e.path)) sel.delete(e.path); else sel.add(e.path);
    } else if (anchor) {
      const list = shown().filter((x) => x.desk).map((x) => x.path);
      const [a, b] = [list.indexOf(anchor), list.indexOf(e.path)].sort((x, y) => x - y);
      if (a >= 0) sel = new Set(list.slice(a, b + 1));
    }
    anchor = e.path;
    paint();
    return;
  }
  sel.clear();
  anchor = e.desk ? e.path : null;
  paint();
  launch(e, t);
});
addEventListener('pointercancel', () => { if (press?.drag) go(page); press = null; });

// Scroll wheel and two-finger swipes turn the page: one page per gesture (a
// gesture ends when the wheel has been still for a moment), so a trackpad's
// coasting doesn't skip pages.
let wheelSum = 0;
let wheelLast = 0;
let wheelUsed = false;
addEventListener('wheel', (ev) => {
  if (pages.length < 2 || renaming) return;
  const d = Math.abs(ev.deltaX) > Math.abs(ev.deltaY) ? ev.deltaX : ev.deltaY;
  const now = performance.now();
  if (now - wheelLast > 220) { wheelUsed = false; wheelSum = 0; }
  wheelLast = now;
  if (wheelUsed) return;
  wheelSum += d;
  if (Math.abs(wheelSum) >= 40) {
    go(page + (wheelSum > 0 ? 1 : -1));
    wheelUsed = true;
  }
}, { passive: true });

// ---------------------------------------------------------------- keys

q.addEventListener('input', () => { cur = -1; rebuild(); });
q.addEventListener('keydown', (ev) => {
  if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); clearSearch(); }
});

document.addEventListener('keydown', (ev) => {
  if (renaming) return;
  const k = ev.key;
  const typing = document.activeElement === q;
  if (folder && (k === 'Escape' || k === 'Backspace')) { ev.preventDefault(); closeFolder(); return; }
  // Typing anywhere starts a search, as in Launchpad.
  if (!typing && k.length === 1 && !ev.ctrlKey && !ev.altKey && !ev.metaKey && k !== ' ') {
    if (folder) { folder = null; document.body.classList.remove('infolder'); showFolderHead(); }
    q.focus();
    return;
  }
  const list = shown();
  const move = (to) => {
    if (!list.length) return;
    if (to >= list.length && page < pages.length - 1) { go(page + 1); cur = 0; }
    else if (to < 0 && page > 0) { go(page - 1); cur = shown().length - 1; }
    else cur = clamp(to, 0, list.length - 1);
    const e = shown()[cur];
    if (e?.desk && !typing) { sel = new Set([e.path]); anchor = e.path; } else sel.clear();
    paint();
  };
  if (k === 'Enter') {
    const pick = selectedDesk();
    if (pick.length > 1 && !typing) pick.forEach((e) => launch(e));
    else if (list[cur]) launch(list[cur], tileAt(cur));
    else if (typing && list[0]) launch(list[0], tileAt(0));
  } else if (k === 'ArrowRight' && !(typing && q.selectionStart < q.value.length)) move(cur < 0 ? 0 : cur + 1);
  else if (k === 'ArrowLeft' && !(typing && q.selectionStart > 0)) move(cur < 0 ? 0 : cur - 1);
  else if (k === 'ArrowDown') move(cur < 0 ? 0 : cur + cols);
  else if (k === 'ArrowUp') move(cur < 0 ? 0 : cur - cols);
  else if (k === 'PageDown' || (k === ' ' && !typing)) go(page + 1);
  else if (k === 'PageUp') go(page - 1);
  else if (k === 'Home' && !typing) go(0);
  else if (k === 'End' && !typing) go(pages.length - 1);
  else if (typing) return;
  else if (k === 'Delete') trash(selectedDesk().map((e) => e.path));
  else if (k === 'F2' && sel.size === 1) rename([...sel][0]);
  else if (k === 'Escape') { sel.clear(); cur = -1; paint(); }
  else if (k === 'a' && ev.ctrlKey) { sel = new Set(list.filter((e) => e.desk).map((e) => e.path)); paint(); }
  else return;
  ev.preventDefault();
});

// ---------------------------------------------------------------- right-click

home.addEventListener('contextmenu', async (ev) => {
  if (ev.target.closest('#find')) return;
  const { Menu, MenuItem, PredefinedMenuItem } = menu;
  const sep = () => PredefinedMenuItem.new({ item: 'Separator' });
  const t = ev.target.closest('.tile');
  const e = t && t.closest('.page') === track.children[page] ? entryOf(t) : null;
  const list = [];
  if (e && e.folder) {
    list.push(await MenuItem.new({ text: 'Open', action: () => openFolder(e) }));
  } else if (e && e.desk) {
    if (!sel.has(e.path)) { sel = new Set([e.path]); anchor = e.path; }
    cur = +t.dataset.i;
    paint();
    const paths = selectedDesk().map((x) => x.path);
    const one = paths.length === 1 ? itemOf(paths[0]) : null;
    list.push(await MenuItem.new({ text: paths.length > 1 ? `Open ${paths.length} items` : 'Open', action: () => selectedDesk().forEach((x) => launch(x)) }));
    if (one) {
      list.push(await MenuItem.new({ text: 'Show in File Explorer', action: () => invoke('desktop_reveal', { path: one.path }) }));
      list.push(await MenuItem.new({ text: 'Rename', action: () => rename(one.path) }));
    }
    if (selectedDesk().every((x) => x.kind === 2)) {
      const add = selectedDesk().map(dockKey).filter((k) => !pins().includes(k));
      if (add.length) list.push(await MenuItem.new({ text: 'Keep in Dock', action: () => invoke('set_pins', { pins: [...pins(), ...add] }) }));
    }
    list.push(await sep());
    list.push(await MenuItem.new({ text: 'Move to Trash', action: () => trash(paths) }));
  } else if (e) {
    sel.clear();
    cur = +t.dataset.i;
    paint();
    list.push(await MenuItem.new({ text: 'Open', action: () => launch(e, t) }));
    list.push(await sep());
    const docked = pins().includes(e.id);
    list.push(await MenuItem.new({
      text: docked ? 'Remove from Dock' : 'Keep in Dock',
      action: () => invoke('set_pins', { pins: docked ? pins().filter((k) => k !== e.id) : [...pins(), e.id] }),
    }));
    const started = startPins().includes(e.id);
    list.push(await MenuItem.new({
      text: started ? 'Unpin from Start' : 'Pin to Start',
      action: () => invoke('set_start_pins', { pins: started ? startPins().filter((k) => k !== e.id) : [...startPins(), e.id] }),
    }));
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

T.webview.getCurrentWebview().onDragDropEvent((ev) => {
  const p = ev.payload;
  if (p.type === 'enter' || p.type === 'over') {
    document.body.classList.add('dropping');
  } else {
    document.body.classList.remove('dropping');
    if (p.type === 'drop' && p.paths?.length) invoke('desktop_drop', { paths: p.paths });
  }
});

// ---------------------------------------------------------------- start

document.body.classList.add('intro');
measure();
await reload();
setTimeout(() => document.body.classList.remove('intro'), 1600);
// Belt and braces for changes nobody announced; apps change less often.
setInterval(reload, 10000);
setInterval(() => reload(true), 60000);
addEventListener('resize', () => { measure(); rebuild(); });
