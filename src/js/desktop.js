// The Panels desktop: a home screen in the style of macOS Launchpad. Every app
// from A to Z, in rows on one glass sheet, a page at a time, with Windows'
// system tools and developer tools in two folders at the end. (Recent files
// and folders are in the files bar beside the Dock.)
// Click opens. Type to search. Scroll, swipe, drag sideways or use the dots to
// change page. Right-click for more.
import { Glass } from './glass.js';
import { invoke, listen, menu, wallpaperBackdrop, applyTheme, iconUrl } from './common.js';
import * as I from './icons.js';

const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 9, refract: 22, bevel: 20, k: 0, shadow: 0.24, chroma: 0.16, sat: 1.45,
});
const backdrop = await wallpaperBackdrop(glass, (lum) =>
  applyTheme(glass, lum, { dark: [0.03, 0.035, 0.06, 0.2], light: [1, 1, 1, 0.24] }));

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

let apps = [];
let cfg = await invoke('get_config');
let pages = [];
let page = 0;
let cols = 8;
let rows = 5;
/** Keyboard focus: an index into the shown page, or -1. */
let cur = -1;
let lastApps = '';
/** The folder that's open (its entry), and the page to go back to. */
let folder = null;
let folderFrom = 0;

listen('panels:config', (e) => { cfg = e.payload; });
listen('panels:state', (e) => backdrop.check(e.payload.wallpaper));
async function reload() {
  const next = await invoke('list_apps');
  const k = JSON.stringify(next);
  if (k === lastApps) return;
  lastApps = k;
  apps = next;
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
  const groups = { app: [], tools: [], dev: [] };
  const seen = new Set();
  for (const a of [...apps].sort(byName)) {
    const g = sortApp(a);
    // One of each name (Windows lists some apps twice).
    if (g === 'hide' || seen.has(a.name.toLowerCase())) continue;
    seen.add(a.name.toLowerCase());
    groups[g].push({ key: a.id, name: a.name, id: a.id });
  }
  const folders = FOLDERS.filter(([g]) => groups[g].length)
    .map(([g, name]) => ({ key: `folder:${g}`, name, folder: true, list: groups[g] }));
  // Everything that can be found by searching, folders' insides included.
  const every = [...groups.app, ...groups.tools, ...groups.dev];
  return { all: [...groups.app, ...folders], every };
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
  const { all, every } = entries();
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
    d.title = p.kind === 'apps' ? `Apps ${p.list[0].name[0].toUpperCase()}–${p.list[p.list.length - 1].name[0].toUpperCase()}` : p.kind === 'folder' ? folder?.name || '' : 'Matches';
    d.addEventListener('click', () => go(i));
    return d;
  }));
  dots.hidden = pages.length < 2;
  go(page, false);
  paint();
}

function pageEl(p, n) {
  const g = el('div', 'page');
  // A short page (a few matches) sits in the middle.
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
    t.classList.toggle('focus', t.closest('.page') === track.children[page] && +t.dataset.i === cur);
  }
}

// ---------------------------------------------------------------- doing things

function launch(e, t) {
  if (e.folder) { openFolder(e); return; }
  if (t) { t.classList.remove('go'); void t.offsetWidth; t.classList.add('go'); }
  invoke('launch', { id: e.id });
  if (q.value) setTimeout(clearSearch, 250);
}

function clearSearch() {
  q.value = '';
  q.blur();
  cur = -1;
  rebuild();
}

const pins = () => cfg.pins || [];
const startPins = () => cfg.startPins || [];

// ---------------------------------------------------------------- mouse

// Press, then either a click (open) or a sideways drag (change page).
let press = null;
sheet.addEventListener('pointerdown', (ev) => {
  if (ev.button !== 0) return;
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
    if (!ev.target.closest('#find')) { cur = -1; paint(); }
    return;
  }
  const e = entryOf(t);
  if (!e) return;
  cur = +t.dataset.i;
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
  if (pages.length < 2) return;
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
    paint();
  };
  if (k === 'Enter') {
    if (list[cur]) launch(list[cur], tileAt(cur));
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
  else if (k === 'Escape') { cur = -1; paint(); }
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
  } else if (e) {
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
    list.push(await MenuItem.new({ text: 'Change Wallpaper...', action: () => invoke('toggle_cc') }));
    list.push(await MenuItem.new({ text: 'Display Settings', action: () => invoke('open_uri', { uri: 'ms-settings:display' }) }));
    list.push(await sep());
    list.push(await MenuItem.new({ text: 'Use Windows desktop icons', action: () => invoke('set_mac_desktop', { on: false }) }));
  }
  const m = await Menu.new({ items: list });
  await m.popup();
});

// ---------------------------------------------------------------- start

document.body.classList.add('intro');
measure();
await reload();
setTimeout(() => document.body.classList.remove('intro'), 1600);
// Apps installed or removed while Panels runs.
setInterval(reload, 30000);
addEventListener('resize', () => { measure(); rebuild(); });
