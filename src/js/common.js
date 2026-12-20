// Shared helpers for every Panels window.
import { luminance } from './glass.js';

const T = window.__TAURI__;
export const invoke = T.core.invoke;
export const listen = T.event.listen;
export const menu = T.menu;

// Page errors go to the Panels log instead of vanishing.
const where = location.pathname.replace(/^\//, '');
addEventListener('error', (e) => invoke('log', { msg: `${where}: ${e.message} (${e.filename?.split('/').pop()}:${e.lineno})` }));
addEventListener('unhandledrejection', (e) => invoke('log', { msg: `${where}: ${e.reason?.stack || e.reason}` }));

export const iconUrl = (key, s = 128) => `http://icon.localhost/${encodeURIComponent(key)}?s=${s}`;

export function setText(el, text) {
  if (el.textContent !== text) el.textContent = text;
}
/** Set a property only when it changes, so the page stays idle. */
export function prop(el, key, value) {
  if (el[key] !== value) el[key] = value;
}
export function setHTML(el, html) {
  if (el._html !== html) { el._html = html; el.innerHTML = html; }
}

/** Light glass with dark text over bright backgrounds, and the reverse. */
export function applyTheme(glass, lum, { dark = [0.03, 0.035, 0.06, 0.14], light = [1, 1, 1, 0.2] } = {}) {
  const isLight = lum > 0.58;
  document.body.classList.toggle('light', isLight);
  glass.set({ tint: isLight ? light : dark });
  return isLight;
}

/**
 * Feed the wallpaper that sits behind this window into the glass.
 * Windows draws the wallpaper with one of several fit modes; we redo the same
 * maths so the glass lines up with what's really there.
 */
export async function wallpaperBackdrop(glass, onLum) {
  let stamp = null;
  let img = null;
  let wp = null;

  async function build() {
    const L = await invoke('get_layout');
    wp = await invoke('get_wallpaper');
    stamp = wp.stamp;
    const cw = Math.max(1, L.w), ch = Math.max(1, L.h);
    if (!img && wp.ok) {
      const im = new Image();
      im.crossOrigin = 'anonymous';
      im.src = `http://wall.localhost/img?v=${encodeURIComponent(stamp)}`;
      try { await im.decode(); img = im; } catch (e) { console.warn('wallpaper load failed', e); }
    }
    const c = new OffscreenCanvas(cw, ch);
    // A CPU canvas: only the small crop goes to the GPU, not the whole wallpaper.
    const g = c.getContext('2d', { willReadFrequently: true });
    g.imageSmoothingQuality = 'high';
    g.fillStyle = `rgb(${wp.color.join(',')})`;
    g.fillRect(0, 0, cw, ch);
    const mw = L.monW, mh = L.monH;
    g.translate(-(L.x - L.monX), -(L.y - L.monY));
    if (img) {
      const iw = img.naturalWidth, ih = img.naturalHeight;
      const style = wp.style;
      if (style === 0 && wp.tile) {
        g.fillStyle = g.createPattern(img, 'repeat');
        g.fillRect(0, 0, mw, mh);
      } else if (style === 0) {
        g.drawImage(img, Math.round((mw - iw) / 2), Math.round((mh - ih) / 2));
      } else if (style === 2) {
        g.drawImage(img, 0, 0, mw, mh);
      } else {
        const s = style === 6 ? Math.min(mw / iw, mh / ih) : Math.max(mw / iw, mh / ih);
        const dw = iw * s, dh = ih * s;
        g.drawImage(img, (mw - dw) / 2, (mh - dh) / 2, dw, dh);
      }
    }
    glass.setSource(c);
    onLum?.(luminance(c));
    img = null; // let the full-size picture be freed; it is reloaded if needed
  }

  let timer = 0;
  const later = () => { clearTimeout(timer); timer = setTimeout(build, 120); };
  addEventListener('resize', later);
  await build();
  return {
    refresh: build,
    check(s) { if (s && s !== stamp) later(); },
  };
}

/** Load the screen snapshot Rust took just before showing this window. */
export async function loadSnapshot(label, payload) {
  const r = await fetch(`http://snap.localhost/${label}?n=${payload.snap}`);
  if (!r.ok) return null;
  const buf = new Uint8Array(await r.arrayBuffer());
  return { data: buf, w: payload.w, h: payload.h };
}

export function throttle(fn, ms) {
  let last = 0, timer = 0, lastArgs;
  return (...args) => {
    lastArgs = args;
    const now = performance.now();
    const run = () => { last = performance.now(); timer = 0; fn(...lastArgs); };
    if (now - last >= ms) run();
    else if (!timer) timer = setTimeout(run, ms - (now - last));
  };
}

/** Time left on a timer, from milliseconds: "4:05" or "1:02:00". */
export function clockLeft(ms) {
  const t = Math.max(0, Math.ceil(ms / 1000));
  const h = Math.floor(t / 3600), m = Math.floor((t % 3600) / 60), s = t % 60;
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
}
