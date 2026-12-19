//! Window previews from the Dock: rest the pointer on an app that has windows
//! open and a glass strip above it shows a live picture of each one. Click a
//! picture to go to that window, or its × to close it. Clicking an app with
//! several windows opens the strip straight away.
//!
//! The strip goes when the pointer has left both it and the app's icon for a
//! moment; a watcher thread checks the pointer, so it never depends on a
//! "mouse left" message reaching a window that isn't focused.

use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY,
    DWM_TNP_VISIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::{edge, win, Shared, Snap};

// Card layout, logical pixels. The title row is on top, the picture below it.
const CW: f64 = 220.0;
const CH: f64 = 168.0;
const GAP: f64 = 8.0;
const PAD: f64 = 10.0;
const TX: f64 = 10.0;
const TY: f64 = 38.0;
const TW: f64 = 200.0;
const TH: f64 = 120.0;
/// Space between the strip and the Dock's glass.
const LIFT: f64 = 10.0;
/// How long the pointer may be away before the strip goes.
const GRACE: Duration = Duration::from_millis(380);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    hwnd: isize,
    title: String,
    x: f64,
    y: f64,
    /// The live picture, if Windows could give one (CSS pixels in the card).
    thumb: Option<[f64; 4]>,
}

/// Where the app's icon is on screen (physical pixels): left, top, right, bottom.
#[derive(Clone, Copy, Default)]
struct Area(i32, i32, i32, i32);

impl Area {
    fn grow(self, d: i32) -> Area {
        Area(self.0 - d, self.1 - d, self.2 + d, self.3 + d)
    }
    fn has(self, p: POINT) -> bool {
        p.x >= self.0 && p.x < self.2 && p.y >= self.1 && p.y < self.3
    }
}

struct Open {
    key: String,
    dock: isize,
    icon: Area,
    strip: Area,
    hwnds: Vec<isize>,
    thumbs: Vec<isize>,
    /// What the Dock asked for (x, icon box, top), to show the strip again after a close.
    at: (f64, (f64, f64, f64, f64), f64),
}

/// What was on screen behind where strips go, taken while none is showing,
/// so moving between icons doesn't picture the strip itself.
struct Back {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    data: Vec<u8>,
}

static ST: Mutex<Option<Open>> = Mutex::new(None);
static BACK: Mutex<Option<Back>> = Mutex::new(None);
static WIN: AtomicIsize = AtomicIsize::new(0);
/// Bumped on every show and hide, so an old picture fade-in stops.
static GEN: AtomicU64 = AtomicU64::new(0);
/// One show or hide at a time (the Dock, the window watcher and a close can all ask at once).
static BUSY: Mutex<()> = Mutex::new(());

pub fn set_window(h: isize) {
    WIN.store(h, Ordering::SeqCst);
}

pub fn is_open() -> bool {
    ST.lock().unwrap().is_some()
}

/// Show the strip for `key` above its icon in the Dock window `dock`.
/// `x` is the icon's middle and `top` the Dock glass's top edge, both in the
/// Dock page's CSS pixels; `icon` is the icon's box in the same pixels.
pub fn show(app: &AppHandle, dock: isize, key: &str, x: f64, icon_css: (f64, f64, f64, f64), top: f64) {
    let _busy = BUSY.lock().unwrap();
    show_now(app, dock, key, x, icon_css, top);
}

fn show_now(app: &AppHandle, dock: isize, key: &str, x: f64, icon_css: (f64, f64, f64, f64), top: f64) {
    let h = WIN.load(Ordering::SeqCst);
    let Some(sh) = app.try_state::<Shared>() else { return };
    if h == 0 || dock == 0 {
        return;
    }
    let wins: Vec<_> = sh.state.lock().unwrap().windows.iter().filter(|w| w.key == key).cloned().collect();
    if wins.is_empty() {
        hide_now(app);
        return;
    }

    let m = win::monitor_of(dock);
    let sc = m.scale;
    let (dx, dy, _, _) = win::window_rect(dock);
    let px = |v: f64| (v * sc).round() as i32;
    let icon = Area(dx + px(icon_css.0), dy + px(icon_css.1), dx + px(icon_css.2), dy + px(icon_css.3));
    let hwnds: Vec<isize> = wins.iter().map(|w| w.hwnd).collect();

    let was_open = {
        let mut g = ST.lock().unwrap();
        match g.as_mut() {
            // Same app, same windows: the strip is already right.
            Some(o) if o.key == key && o.dock == dock && o.hwnds == hwnds => {
                o.icon = icon;
                return;
            }
            Some(_) => true,
            None => false,
        }
    };

    // Lay the cards out in rows that fit the screen.
    let lw = m.w as f64 / sc;
    let max_cols = (((lw - 16.0 - 2.0 * PAD + GAP) / (CW + GAP)).floor() as usize).clamp(1, 12);
    let n = wins.len().min(max_cols * 3);
    let cols = n.min(max_cols);
    let rows = n.div_ceil(cols);
    let pw = cols as f64 * CW + (cols - 1) as f64 * GAP + 2.0 * PAD;
    let ph = rows as f64 * CH + (rows - 1) as f64 * GAP + 2.0 * PAD;
    let (ww, wh) = (px(pw), px(ph));
    let margin = px(8.0);
    let wx = (dx + px(x) - ww / 2).clamp(m.x + margin, (m.x + m.w - ww - margin).max(m.x + margin));
    let wy = dy + px(top) - px(LIFT) - wh;

    let mut cards = Vec::with_capacity(n);
    for (i, w) in wins.iter().take(n).enumerate() {
        let (r, c) = (i / cols, i % cols);
        let in_row = if r == rows - 1 { n - r * cols } else { cols };
        let shift = (cols - in_row) as f64 * (CW + GAP) / 2.0;
        cards.push(Card {
            hwnd: w.hwnd,
            title: if w.title.is_empty() { w.name.clone() } else { w.title.clone() },
            x: PAD + shift + c as f64 * (CW + GAP),
            y: PAD + r as f64 * (CH + GAP),
            thumb: None,
        });
    }

    // The glass needs what is behind the strip.
    let data = {
        let mut b = BACK.lock().unwrap();
        let fits = b.as_ref().map(|b| wx >= b.x && wy >= b.y && wx + ww <= b.x + b.w && wy + wh <= b.y + b.h);
        if fits != Some(true) {
            if was_open {
                win::show_noactivate(h, false);
                std::thread::sleep(Duration::from_millis(45));
            }
            // A strip the width of the screen, so the next icon can reuse it.
            let (bx, bw) = (m.x, m.w);
            *b = Some(Back { x: bx, y: wy, w: bw, h: wh, data: win::capture(bx, wy, bw, wh) });
        }
        crop(b.as_ref().unwrap(), wx, wy, ww, wh)
    };
    let id = sh.snap_id.fetch_add(1, Ordering::SeqCst) + 1;
    sh.snaps.lock().unwrap().insert("peek".into(), Snap { w: ww as u32, h: wh as u32, data });

    // Swap the old pictures for new ones.
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(old) = ST.lock().unwrap().take() {
        unregister(&old.thumbs);
    }
    for _ in 0..2 {
        win::place(h, wx, wy, ww, wh);
    }
    let mut thumbs = Vec::new();
    let mut rects = Vec::new();
    unsafe {
        for c in cards.iter_mut() {
            let Ok(t) = DwmRegisterThumbnail(win::hwnd(h), win::hwnd(c.hwnd)) else { continue };
            let size = DwmQueryThumbnailSourceSize(t).unwrap_or_default();
            // A minimised window has no picture worth showing, only a sliver.
            if size.cx < 80 || size.cy < 60 {
                let _ = DwmUnregisterThumbnail(t);
                continue;
            }
            let k = ((TW / size.cx as f64).min(TH / size.cy as f64) * sc).min(1.0);
            let (tw, th) = (size.cx as f64 * k / sc, size.cy as f64 * k / sc);
            let (tx, ty) = (c.x + TX + (TW - tw) / 2.0, c.y + TY + (TH - th) / 2.0);
            c.thumb = Some([tx - c.x, ty - c.y, tw, th]);
            set_thumb(t, [tx, ty, tw, th], sc, 0);
            thumbs.push(t);
            rects.push([tx, ty, tw, th]);
        }
    }
    *ST.lock().unwrap() = Some(Open {
        key: key.to_string(),
        dock,
        icon,
        strip: Area(wx, wy, wx + ww, wy + wh),
        hwnds,
        thumbs: thumbs.clone(),
        at: (x, icon_css, top),
    });
    let _ = app.emit(
        "peek:show",
        serde_json::json!({ "snap": id, "w": ww, "h": wh, "key": key, "cards": cards, "cw": CW, "ch": CH, "again": was_open }),
    );
    win::show_noactivate(h, true);
    edge::peek_hold(true);

    // Fade the pictures in once the page has drawn the cards.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(if was_open { 40 } else { 70 }));
        for step in 1..=5u32 {
            if GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            for (t, r) in thumbs.iter().zip(&rects) {
                set_thumb(*t, *r, sc, (step * 255 / 5) as u8);
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });

    if !was_open {
        let app = app.clone();
        std::thread::spawn(move || watch(app));
    }
}

/// While a strip is up: take it away once the pointer has been off both the
/// strip and its icon (and the gap between them) for a moment.
fn watch(app: AppHandle) {
    let mut away: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(40));
        let zone = {
            let g = ST.lock().unwrap();
            let Some(o) = g.as_ref() else { return };
            (o.icon, o.strip)
        };
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (icon, strip) = zone;
        // The bridge: straight up from the icon to the strip.
        let bridge = Area(icon.0, strip.3, icon.2, icon.1 + 2);
        let inside = strip.grow(6).has(p) || icon.grow(6).has(p) || bridge.grow(4).has(p);
        if inside {
            away = None;
        } else if away.get_or_insert_with(Instant::now).elapsed() >= GRACE {
            hide(&app);
            return;
        }
    }
}

pub fn hide(app: &AppHandle) {
    let _busy = BUSY.lock().unwrap();
    hide_now(app);
}

fn hide_now(app: &AppHandle) {
    let Some(o) = ST.lock().unwrap().take() else { return };
    GEN.fetch_add(1, Ordering::SeqCst);
    unregister(&o.thumbs);
    let h = WIN.load(Ordering::SeqCst);
    if h != 0 {
        win::show_noactivate(h, false);
    }
    *BACK.lock().unwrap() = None;
    if let Some(sh) = app.try_state::<Shared>() {
        sh.snaps.lock().unwrap().remove("peek");
    }
    edge::peek_hold(false);
    let _ = app.emit("peek:hide", ());
}

/// A picture was clicked: go to that window.
pub fn pick(app: &AppHandle, hwnd: isize) {
    hide(app);
    win::activate(hwnd);
}

/// The × on a picture: close that window, then show what's left.
pub fn close(app: &AppHandle, hwnd: isize) {
    win::close(hwnd);
    let app = app.clone();
    std::thread::spawn(move || {
        // Give the app a moment to go (or to ask about unsaved work), then
        // redraw from the window list as it is now.
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(120));
            let gone = app
                .try_state::<Shared>()
                .map(|sh| !sh.state.lock().unwrap().windows.iter().any(|w| w.hwnd == hwnd))
                .unwrap_or(true);
            if gone {
                break;
            }
        }
        refresh(&app);
    });
}

/// The window list changed while a strip is up: show it again as it is now.
pub fn refresh(app: &AppHandle) {
    let again = {
        let g = ST.lock().unwrap();
        g.as_ref().map(|o| (o.key.clone(), o.dock, o.at))
    };
    if let Some((key, dock, (x, icon, top))) = again {
        show(app, dock, &key, x, icon, top);
    }
}

fn unregister(list: &[isize]) {
    unsafe {
        for t in list {
            let _ = DwmUnregisterThumbnail(*t);
        }
    }
}

fn crop(b: &Back, x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4).max(0) as usize);
    for row in 0..h {
        let s = (((y - b.y + row) * b.w + (x - b.x)) * 4) as usize;
        let e = s + (w * 4) as usize;
        if e <= b.data.len() {
            out.extend_from_slice(&b.data[s..e]);
        } else {
            out.resize(out.len() + (w * 4) as usize, 0);
        }
    }
    out
}

fn set_thumb(t: isize, r: [f64; 4], sc: f64, opacity: u8) {
    let p = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT {
            left: (r[0] * sc).round() as i32,
            top: (r[1] * sc).round() as i32,
            right: ((r[0] + r[2]) * sc).round() as i32,
            bottom: ((r[1] + r[3]) * sc).round() as i32,
        },
        opacity,
        fVisible: true.into(),
        fSourceClientAreaOnly: false.into(),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(t, &p);
    }
}
