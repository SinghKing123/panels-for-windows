// Small line icons, drawn to match the glass look. 24x24, currentColor.
const svg = (body, extra = '') =>
  `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" ${extra}>${body}</svg>`;

export function wifi(bars = 5, off = false) {
  const lit = bars >= 4 ? 3 : bars >= 2 ? 2 : bars >= 1 ? 1 : 0;
  const o = (i) => (off ? 0.3 : lit >= i ? 1 : 0.28);
  return svg(
    `<path d="M2.5 9a14 14 0 0 1 19 0" opacity="${o(3)}"/>` +
    `<path d="M5.6 12.4a9.5 9.5 0 0 1 12.8 0" opacity="${o(2)}"/>` +
    `<path d="M8.7 15.8a5 5 0 0 1 6.6 0" opacity="${o(1)}"/>` +
    `<circle cx="12" cy="19.2" r="1.2" fill="currentColor" stroke="none"/>` +
    (off ? `<path d="M4 4l16 16"/>` : ''),
  );
}
export const ethernet = () => svg(`<rect x="4" y="4" width="16" height="11" rx="2"/><path d="M8 15v4h8v-4M9 8v3M12 8v3M15 8v3"/>`);
export const globe = () => svg(`<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>`);

export function volume(level = 0.5, muted = false) {
  const body = `<path d="M4 9.5h3.2L11.5 6v12l-4.3-3.5H4z" fill="currentColor" stroke-width="1.4"/>`;
  if (muted || level <= 0.001) return svg(body + `<path d="M15.5 9.5l5 5M20.5 9.5l-5 5"/>`);
  const w1 = `<path d="M15 9.6a3.4 3.4 0 0 1 0 4.8"/>`;
  const w2 = `<path d="M17.6 7.2a7 7 0 0 1 0 9.6" opacity="${level > 0.34 ? 1 : 0.28}"/>`;
  const w3 = `<path d="M20.2 4.8a10.5 10.5 0 0 1 0 14.4" opacity="${level > 0.67 ? 1 : 0.28}"/>`;
  return svg(body + w1 + w2 + w3);
}

export function battery(pct = 100, charging = false, low = false) {
  const w = Math.max(1.5, Math.round((pct / 100) * 14 * 10) / 10);
  const fill = low && !charging ? '#ff5a52' : 'currentColor';
  return svg(
    `<rect x="2.5" y="7" width="18" height="10" rx="3" opacity="0.55"/>` +
    `<path d="M22.2 10.4v3.2" opacity="0.55"/>` +
    `<rect x="4.5" y="9" width="${w}" height="6" rx="1.4" fill="${fill}" stroke="none"/>` +
    (charging ? `<path d="M12.6 8.2l-3 4.4h3l-1.4 3.6 3.4-4.8h-3z" fill="#fff" stroke="rgba(0,0,0,.45)" stroke-width=".6"/>` : ''),
  );
}

export const sun = () => svg(`<circle cx="12" cy="12" r="3.6"/><path d="M12 2.8v2M12 19.2v2M2.8 12h2M19.2 12h2M5.5 5.5l1.4 1.4M17.1 17.1l1.4 1.4M5.5 18.5l1.4-1.4M17.1 6.9l1.4-1.4"/>`);
export const moon = () => svg(`<path d="M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z"/>`);
export const play = () => svg(`<path d="M8 5.5v13l10.5-6.5z" fill="currentColor"/>`);
export const pause = () => svg(`<rect x="6.5" y="5.5" width="3.8" height="13" rx="1" fill="currentColor" stroke="none"/><rect x="13.7" y="5.5" width="3.8" height="13" rx="1" fill="currentColor" stroke="none"/>`);
export const next = () => svg(`<path d="M5 6.5v11l7.5-5.5zM12.5 6.5v11L20 12z" fill="currentColor" stroke-width="1.2"/>`);
export const prev = () => svg(`<path d="M19 6.5v11L11.5 12zM11.5 6.5v11L4 12z" fill="currentColor" stroke-width="1.2"/>`);
export const lock = () => svg(`<rect x="5" y="10.5" width="14" height="10" rx="2.5"/><path d="M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5"/>`);
export const restart = () => svg(`<path d="M20 12a8 8 0 1 1-2.4-5.7"/><path d="M20 4v4.5h-4.5"/>`);
export const power = () => svg(`<path d="M12 3v8.5"/><path d="M6.6 6.6a8 8 0 1 0 10.8 0"/>`);
export const signout = () => svg(`<path d="M14 4H6.5A2.5 2.5 0 0 0 4 6.5v11A2.5 2.5 0 0 0 6.5 20H14"/><path d="M10 12h10M16.5 8.5 20 12l-3.5 3.5"/>`);
export const gear = () => svg(`<circle cx="12" cy="12" r="3.2"/><path d="M12 2.8l1.7 2.3 2.8-.6.6 2.8 2.3 1.7-1.2 2.6 1.2 2.6-2.3 1.7-.6 2.8-2.8-.6L12 21.2l-1.7-2.3-2.8.6-.6-2.8L4.6 15l1.2-2.6L4.6 9.8l2.3-1.7.6-2.8 2.8.6z"/>`);
export const bluetooth = () => svg(`<path d="M7 7.5l10 9-5 4.5V3l5 4.5-10 9"/>`);
export const search = () => svg(`<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5 20.5 20.5"/>`, 'stroke-width="2.2"');
export const calc = () => svg(`<rect x="5" y="3" width="14" height="18" rx="3"/><path d="M8.5 7.5h7M8.5 12h.01M12 12h.01M15.5 12h.01M8.5 15.5h.01M12 15.5h.01M15.5 15.5h.01"/>`);
export const grid = () => svg(
  [5, 12, 19].flatMap((y) => [5, 12, 19].map((x) => `<circle cx="${x}" cy="${y}" r="1.9" fill="currentColor" stroke="none"/>`)).join(''),
);
export const taskbar = () => svg(`<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M3 16h18M8 18h.01M11 18h.01"/>`);
export const close = () => svg(`<path d="M6 6l12 12M18 6 6 18"/>`);
export const link = () => svg(`<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>`);
export const sparkle = () => svg(`<path d="M12 3c.6 4.6 2.4 6.4 7 7-4.6.6-6.4 2.4-7 7-.6-4.6-2.4-6.4-7-7 4.6-.6 6.4-2.4 7-7z" fill="currentColor" stroke-width="1"/>`);
export const music = () => svg(`<path d="M9 18V6l10-2v12"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="16.5" cy="16" r="2.5"/>`);
export const plug = () => svg(`<path d="M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4"/>`);
export function trash(full = false) {
  return svg(
    `<path d="M4.5 6.5h15"/><path d="M9.5 6.5V4.8c0-.7.5-1.3 1.2-1.3h2.6c.7 0 1.2.6 1.2 1.3v1.7"/>` +
    `<path d="M6.3 6.5l.9 12.4c.1 1 .9 1.6 1.8 1.6h6c.9 0 1.7-.6 1.8-1.6l.9-12.4"/>` +
    (full
      ? `<path d="M8.6 10.2l2.6 2.3 2-1.8 2.3 2.1M9 15.6h6" stroke-width="1.6"/>`
      : `<path d="M10 10v7M14 10v7" stroke-width="1.6" opacity=".7"/>`),
  );
}
export const chevron = () => svg(`<path d="M7 9.5l5 5 5-5"/>`, 'stroke-width="2.2"');
export const back = () => svg(`<path d="M14.5 6l-6 6 6 6"/>`, 'stroke-width="2.2"');
export const forward = () => svg(`<path d="M9.5 6l6 6-6 6"/>`, 'stroke-width="2.2"');
export const folder = () => svg(`<path d="M3.5 7.5A2 2 0 0 1 5.5 5.5h4l2 2.2h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>`);
export const download = () => svg(`<path d="M12 4v11M7.5 10.5 12 15l4.5-4.5M5 19.5h14"/>`);
export const doc = () => svg(`<path d="M7 3.5h7l4.5 4.5v11A1.5 1.5 0 0 1 17 20.5H7A1.5 1.5 0 0 1 5.5 19V5A1.5 1.5 0 0 1 7 3.5z"/><path d="M13.5 3.5V8.5h5M8.5 12.5h7M8.5 16h5"/>`);
export const picture = () => svg(`<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><circle cx="9" cy="10" r="1.6"/><path d="M4 17l5-4.5 4 3.5 3-2.5 4 3.5"/>`);
export const contrast = () => svg(`<circle cx="12" cy="12" r="8.5"/><path d="M12 3.5a8.5 8.5 0 0 1 0 17z" fill="currentColor"/>`);
export const padlock = () => svg(`<rect x="6.5" y="11" width="11" height="8.5" rx="2"/><path d="M9 11V8.5a3 3 0 0 1 6 0V11"/>`, 'stroke-width="2"');
export const check = () => svg(`<path d="M5 12.5l4.5 4.5L19 7.5"/>`, 'stroke-width="2.4"');
export const apps = () => svg(`<rect x="4" y="4" width="6.5" height="6.5" rx="1.8"/><rect x="13.5" y="4" width="6.5" height="6.5" rx="1.8"/><rect x="4" y="13.5" width="6.5" height="6.5" rx="1.8"/><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.8"/>`);
export const sliders = () => svg(`<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>`);
export const calendar = () => svg(`<rect x="3.5" y="5" width="17" height="15" rx="2.5"/><path d="M3.5 10h17M8 3v4M16 3v4"/>`);
export const more = () => svg(`<circle cx="6" cy="12" r="1.6" fill="currentColor" stroke="none"/><circle cx="12" cy="12" r="1.6" fill="currentColor" stroke="none"/><circle cx="18" cy="12" r="1.6" fill="currentColor" stroke="none"/>`);
export const timer = () => svg(`<circle cx="12" cy="13.5" r="7.5"/><path d="M12 13.5V9.5M9.5 2.8h5M18.6 6.4l1.4-1.4"/>`);
export const cup = () => svg(`<path d="M4.5 9.5h12v5a5 5 0 0 1-5 5h-2a5 5 0 0 1-5-5z"/><path d="M16.5 11h1.3a2.6 2.6 0 0 1 0 5.2h-1.6M8.5 3.5c-.8 1 .8 2-.1 3M12.5 3.5c-.8 1 .8 2-.1 3"/>`);
export const swap = () => svg(`<path d="M5 8.5h13.5M15 5l3.5 3.5L15 12M19 15.5H5.5M9 12l-3.5 3.5L9 19"/>`);
export const windowed = () => svg(`<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><path d="M3.5 9h17"/>`);
