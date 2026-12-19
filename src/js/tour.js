// The first-run tour: a few short pages on a glass card over the dimmed
// screen. Arrow keys or Enter move on, Esc skips. The full-screen page sets
// the mode straight away.
import { Glass } from './glass.js';
import { invoke, listen, loadSnapshot } from './common.js';

const $ = (id) => document.getElementById(id);
document.addEventListener('contextmenu', (e) => e.preventDefault());

const glass = new Glass($('glass'), {
  blur: 22, refract: 26, bevel: 22, k: 0, shadow: 0.35, chroma: 0.2, sat: 1.5, tint: [0.03, 0.035, 0.07, 0.55],
});

const pages = [...document.querySelectorAll('.page')];
const last = pages.length - 1;
let at = 0;
let fit = false;
let closing = false;

$('dots').innerHTML = pages.map(() => '<i></i>').join('');
const dots = [...$('dots').children];

function go(i) {
  at = Math.max(0, Math.min(last, i));
  pages.forEach((p, j) => {
    p.classList.toggle('on', j === at);
    p.classList.toggle('before', j < at);
  });
  dots.forEach((d, j) => d.classList.toggle('on', j === at));
  $('back').style.visibility = at === 0 ? 'hidden' : '';
  $('skip').style.visibility = at === last ? 'hidden' : '';
  $('next').textContent = at === 0 ? 'Show me' : at === last ? 'Start using Panels' : 'Next';
  glass.kick(500);
}

function markFit() {
  document.querySelectorAll('.choice').forEach((c) => c.classList.toggle('sel', (c.dataset.fit === '1') === fit));
}

function done() {
  if (closing) return;
  closing = true;
  document.body.classList.remove('open');
  glass.kick(400);
  setTimeout(() => { invoke('tour_done'); glass.release(); }, 260);
}

listen('tour:show', async (e) => {
  const p = e.payload;
  closing = false;
  fit = !!p.fit;
  markFit();
  go(0);
  glass.fit();
  const snap = await loadSnapshot('tour', p);
  if (snap) glass.setSource(snap.data, snap.w, snap.h);
  await invoke('tour_ready');
  setTimeout(() => { document.body.classList.add('open'); glass.kick(900); $('next').focus(); }, 40);
});

listen('panels:config', (e) => {
  fit = !e.payload.barAutohide && !e.payload.dockAutohide;
  markFit();
});

$('next').addEventListener('click', () => (at === last ? done() : go(at + 1)));
$('back').addEventListener('click', () => go(at - 1));
$('skip').addEventListener('click', done);
document.querySelectorAll('.choice').forEach((c) => c.addEventListener('click', () => {
  fit = c.dataset.fit === '1';
  markFit();
  invoke('set_fit', { fit });
}));

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') done();
  // Enter on a button presses that button; anywhere else it means Next.
  else if (e.key === 'ArrowRight' || (e.key === 'Enter' && !e.target.closest('button'))) {
    e.preventDefault();
    if (at === last) done(); else go(at + 1);
  } else if (e.key === 'ArrowLeft') go(at - 1);
});
