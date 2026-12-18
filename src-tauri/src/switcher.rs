//! Alt+Tab: a glass panel of your open windows, each with a live picture of
//! the window (drawn by Windows' compositor straight into our panel).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY,
    DWM_TNP_VISIBLE,
};

use crate::{sys, win, Shared, Snap};

// Card layout, logical pixels.
const CW: f64 = 236.0;
const CH: f64 = 184.0;
const GAP: f64 = 12.0;
const PAD: f64 = 18.0;
const TX: f64 = 12.0;
const TY: f64 = 12.0;
const TW: f64 = 212.0;
const TH: f64 = 132.0;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    hwnd: isize,
    title: String,
    name: String,
    key: String,
    x: f64,
    y: f64,
    /// The live picture, if Windows could give one (CSS pixels in the card).
    thumb: Option<[f64; 4]>,
}

struct S {
    wins: Vec<sys::WinOut>,
    sel: usize,
    cols: usize,
    shown: bool,
    thumbs: Vec<isize>,
    cards: Vec<Card>,
}

static ST: Mutex<Option<S>> = Mutex::new(None);
static WIN: AtomicIsize = AtomicIsize::new(0);

pub fn set_window(h: isize) {
    WIN.store(h, Ordering::SeqCst);
}

pub fn active() -> bool {
    ST.lock().unwrap().is_some()
}

/// Alt+Tab pressed: work out the windows, front to back. Nothing shows yet.
pub fn begin(app: &AppHandle, back: bool) -> bool {
    let Some(sh) = app.try_state::<Shared>() else { return false };
    let wins: Vec<sys::WinOut> = sh.state.lock().unwrap().windows.clone();
    if wins.is_empty() {
        return false;
    }
    // The window in front comes first, then the one before it.
    let fg = win::foreground();
    let mut wins = wins;
    if let Some(p) = wins.iter().position(|w| w.hwnd == fg) {
        let w = wins.remove(p);
        wins.insert(0, w);
    }
    let n = wins.len();
    let sel = if back { n - 1 } else if n > 1 && wins[0].hwnd == fg { 1 } else { 0 };
    *ST.lock().unwrap() = Some(S { wins, sel, cols: 1, shown: false, thumbs: Vec::new(), cards: Vec::new() });
    true
}

pub fn show(app: &AppHandle) {
    let h = WIN.load(Ordering::SeqCst);
    if h == 0 {
        return;
    }
    let mut g = ST.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    if s.shown {
        return;
    }
    let m = win::monitor_at_cursor();
    let sc = m.scale;
    let (lw, lh) = (m.w as f64 / sc, m.h as f64 / sc);
    let max_cols = (((lw * 0.92 - 2.0 * PAD + GAP) / (CW + GAP)).floor() as usize).clamp(1, 7);
    let max_rows = (((lh * 0.86 - 2.0 * PAD + GAP) / (CH + GAP)).floor() as usize).max(1);
    s.wins.truncate(max_cols * max_rows);
    let n = s.wins.len();
    s.sel = s.sel.min(n - 1);
    let cols = n.min(max_cols);
    let rows = n.div_ceil(cols);
    s.cols = cols;
    let pw = cols as f64 * CW + (cols - 1) as f64 * GAP + 2.0 * PAD;
    let ph = rows as f64 * CH + (rows - 1) as f64 * GAP + 2.0 * PAD;
    let (ww, wh) = ((pw * sc).round() as i32, (ph * sc).round() as i32);
    let (wx, wy) = (m.x + (m.w - ww) / 2, m.y + (m.h - wh) / 2);

    // Where each card goes; a short last row is centred.
    let mut cards = Vec::with_capacity(n);
    for (i, w) in s.wins.iter().enumerate() {
        let (r, c) = (i / cols, i % cols);
        let in_row = if r == rows - 1 { n - r * cols } else { cols };
        let shift = (cols - in_row) as f64 * (CW + GAP) / 2.0;
        cards.push(Card {
            hwnd: w.hwnd,
            title: w.title.clone(),
            name: w.name.clone(),
            key: w.key.clone(),
            x: PAD + shift + c as f64 * (CW + GAP),
            y: PAD + r as f64 * (CH + GAP),
            thumb: None,
        });
    }

    // The glass needs what is behind the panel.
    if let Some(sh) = app.try_state::<Shared>() {
        let data = win::capture(wx, wy, ww, wh);
        let id = sh.snap_id.fetch_add(1, Ordering::SeqCst) + 1;
        sh.snaps.lock().unwrap().insert("switcher".into(), Snap { w: ww as u32, h: wh as u32, data });
        for _ in 0..2 {
            win::place(h, wx, wy, ww, wh);
        }
        // Live pictures of the windows, faded in once the page has drawn.
        let mut thumbs = Vec::new();
        unsafe {
            for c in cards.iter_mut() {
                let Ok(t) = DwmRegisterThumbnail(win::hwnd(h), win::hwnd(c.hwnd)) else { continue };
                let size = DwmQueryThumbnailSourceSize(t).unwrap_or_default();
                if size.cx <= 0 || size.cy <= 0 {
                    let _ = DwmUnregisterThumbnail(t);
                    continue;
                }
                let k = (TW / size.cx as f64).min(TH / size.cy as f64) * sc;
                let k = k.min(1.0);
                let (tw, th) = (size.cx as f64 * k / sc, size.cy as f64 * k / sc);
                let (tx, ty) = (c.x + TX + (TW - tw) / 2.0, c.y + TY + (TH - th) / 2.0);
                c.thumb = Some([tx - c.x, ty - c.y, tw, th]);
                set_thumb(t, [tx, ty, tw, th], sc, 0);
                thumbs.push(t);
            }
        }
        s.thumbs = thumbs;
        s.cards = cards.clone();
        let _ = app.emit(
            "switcher:show",
            serde_json::json!({ "snap": id, "w": ww, "h": wh, "cards": cards, "sel": s.sel, "cw": CW, "ch": CH }),
        );
        win::show_noactivate(h, true);
        s.shown = true;
        let list = s.thumbs.clone();
        let rects: Vec<[f64; 4]> = s
            .cards
            .iter()
            .filter_map(|c| c.thumb.map(|t| [c.x + t[0], c.y + t[1], t[2], t[3]]))
            .collect();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(70));
            for step in 1..=6u32 {
                if !still(&list) {
                    return;
                }
                for (t, r) in list.iter().zip(&rects) {
                    set_thumb(*t, *r, sc, (step * 255 / 6) as u8);
                }
                std::thread::sleep(std::time::Duration::from_millis(18));
            }
        });
    }
}

fn still(list: &[isize]) -> bool {
    ST.lock().unwrap().as_ref().map(|s| s.thumbs == list).unwrap_or(false)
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

pub fn step(app: &AppHandle, d: i32) {
    let mut g = ST.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    let n = s.wins.len() as i32;
    s.sel = ((s.sel as i32 + d).rem_euclid(n)) as usize;
    if s.shown {
        let _ = app.emit("switcher:select", s.sel);
    }
}

pub fn row(app: &AppHandle, d: i32) {
    let cols = ST.lock().unwrap().as_ref().map(|s| s.cols).unwrap_or(1) as i32;
    let n = ST.lock().unwrap().as_ref().map(|s| s.wins.len()).unwrap_or(0) as i32;
    let sel = ST.lock().unwrap().as_ref().map(|s| s.sel).unwrap_or(0) as i32;
    let to = sel + d * cols;
    if to >= 0 && to < n {
        step(app, d * cols);
    }
}

/// The mouse is over a card.
pub fn hover(app: &AppHandle, i: usize) {
    let mut g = ST.lock().unwrap();
    let Some(s) = g.as_mut() else { return };
    if i < s.wins.len() && s.sel != i {
        s.sel = i;
        let _ = app.emit("switcher:select", s.sel);
    }
}

fn take(app: &AppHandle) -> Option<S> {
    let s = ST.lock().unwrap().take()?;
    unsafe {
        for t in &s.thumbs {
            let _ = DwmUnregisterThumbnail(*t);
        }
    }
    if s.shown {
        let h = WIN.load(Ordering::SeqCst);
        let _ = app.emit("switcher:hide", ());
        if h != 0 {
            win::show_noactivate(h, false);
        }
        if let Some(sh) = app.try_state::<Shared>() {
            sh.snaps.lock().unwrap().remove("switcher");
        }
    }
    Some(s)
}

/// Alt let go: switch to the chosen window.
pub fn finish(app: &AppHandle) {
    if let Some(s) = take(app) {
        if let Some(w) = s.wins.get(s.sel) {
            win::activate(w.hwnd);
        }
    }
}

pub fn cancel(app: &AppHandle) {
    let _ = take(app);
}

/// A card was clicked.
pub fn pick(app: &AppHandle, i: usize) {
    let mut g = ST.lock().unwrap();
    if let Some(s) = g.as_mut() {
        if i < s.wins.len() {
            s.sel = i;
        }
    }
    drop(g);
    finish(app);
}

/// Delete pressed in the switcher: close that window and show the rest.
pub fn close_selected(app: &AppHandle) {
    let hwnd = {
        let g = ST.lock().unwrap();
        let Some(s) = g.as_ref() else { return };
        s.wins.get(s.sel).map(|w| w.hwnd)
    };
    let Some(hwnd) = hwnd else { return };
    win::close(hwnd);
    let Some(mut s) = take(app) else { return };
    s.wins.retain(|w| w.hwnd != hwnd);
    if s.wins.is_empty() {
        return;
    }
    let sel = s.sel.min(s.wins.len() - 1);
    *ST.lock().unwrap() = Some(S { wins: s.wins, sel, cols: 1, shown: false, thumbs: Vec::new(), cards: Vec::new() });
    show(app);
}
