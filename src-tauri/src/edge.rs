//! Hiding the top bar and the Dock when an app needs the room, on every screen.
//!
//! With "hide automatically" on, neither strip is reserved, so a maximised
//! window gets the whole screen. Each strip stays up until an app window
//! reaches under it (a maximised, fullscreen or snapped app, or one dragged
//! there); then it slides away, so the top and bottom of the app can be
//! clicked. The top bar stays away until the top of the screen is clear again
//! (restore the app to a smaller window, or minimise it). The Dock can be
//! called back over the app by pushing the pointer against the bottom edge,
//! and goes again when the pointer leaves it. Once a strip has slid out its
//! window is hidden, so clicks go to the app.
//!
//! (Tauri's own click-through switch is not used: it rewrites the window's
//! styles from its own idea of them, which made the Dock invisible.)

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::{win, Shared};

/// Labels of bars and Docks that are slid away right now.
static HIDDEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// Keep the Docks up (a right-click menu is open, or a file is being dragged).
static HOLD: AtomicBool = AtomicBool::new(false);
/// Keep the Docks up while window previews are showing above one.
static PEEK: AtomicBool = AtomicBool::new(false);
/// Each Dock's glass, physical pixels from its window's left edge: x, width.
static RECTS: Mutex<Option<HashMap<String, (i32, i32)>>> = Mutex::new(None);
/// The screen a fullscreen app is using, if any: nothing slides in there.
static FULL: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
/// Bumped on every slide, so a late "hide the window now" for an old slide-out is dropped.
static SEQ: AtomicU64 = AtomicU64::new(0);
static LAST: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
static CC: AtomicIsize = AtomicIsize::new(0);
/// Docks that have an app window reaching under them, so they are only up
/// because the pointer called them. Their page leaves the files bar out then.
static COVERED: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

pub fn covered(label: &str) -> bool {
    COVERED.lock().unwrap().as_ref().and_then(|m| m.get(label).copied()).unwrap_or(false)
}

fn set_covered(app: &AppHandle, label: &str, on: bool) {
    let changed = {
        let mut g = COVERED.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        m.insert(label.to_string(), on) != Some(on)
    };
    if changed {
        let _ = app.emit(&format!("{label}:covered"), on);
    }
}
/// Which strips hide when an app needs the room (the Control Center switches).
static BAR_AUTO: AtomicBool = AtomicBool::new(false);
static DOCK_AUTO: AtomicBool = AtomicBool::new(false);

pub fn shown(label: &str) -> bool {
    !HIDDEN.lock().unwrap().as_ref().map(|s| s.contains(label)).unwrap_or(false)
}

pub fn set_dock_rect(label: &str, r: (i32, i32)) {
    let old = RECTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(label.to_string(), r);
    if cfg!(debug_assertions) && old != Some(r) {
        eprintln!("[edge] {label} glass at {r:?}");
    }
}

pub fn hold(on: bool) {
    HOLD.store(on, Ordering::SeqCst);
}

pub fn peek_hold(on: bool) {
    PEEK.store(on, Ordering::SeqCst);
}

pub fn set_fullscreen(mon: Option<(i32, i32, i32, i32)>) {
    *FULL.lock().unwrap() = mon;
}

pub fn set_auto(bar: bool, dock: bool) {
    BAR_AUTO.store(bar, Ordering::SeqCst);
    DOCK_AUTO.store(dock, Ordering::SeqCst);
}

/// Should this bar or Dock's window be on screen: not slid away, and (when it
/// isn't one that hides by itself) no fullscreen app on its screen.
pub fn visible(label: &str, mon: (i32, i32, i32, i32)) -> bool {
    let auto = if label.starts_with("dock") { &DOCK_AUTO } else { &BAR_AUTO };
    shown(label) && (auto.load(Ordering::SeqCst) || *FULL.lock().unwrap() != Some(mon))
}

fn window_of(app: &AppHandle, label: &str) -> Option<(win::H, (i32, i32, i32, i32))> {
    let w = app.get_webview_window(label)?;
    let h = crate::hwnd_of(&w);
    let mon = crate::strips()
        .into_iter()
        .find(|s| s.bar == label || s.dock == label)
        .map(|s| s.mon.rect())
        .unwrap_or_else(|| win::monitor_of(h).rect());
    Some((h, mon))
}

/// Slide one bar or Dock in or out now and tell its page.
pub fn set(app: &AppHandle, label: &str, show: bool) {
    if cfg!(debug_assertions) {
        eprintln!("[edge] {label} {}", if show { "slides in" } else { "slides away" });
    }
    {
        let mut g = HIDDEN.lock().unwrap();
        let s = g.get_or_insert_with(HashSet::new);
        if show {
            s.remove(label);
        } else {
            s.insert(label.to_string());
        }
    }
    let seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    LAST.lock().unwrap().get_or_insert_with(HashMap::new).insert(label.to_string(), seq);
    let Some((h, mon)) = window_of(app, label) else { return };
    if show {
        // Window first, then the page slides its glass in.
        if visible(label, mon) {
            win::show_noactivate(h, true);
        }
        let _ = app.emit(&format!("{label}:edge"), true);
    } else {
        // The page slides out (0.32 s), then the window goes, unless it was
        // called back in meanwhile.
        let _ = app.emit(&format!("{label}:edge"), false);
        let label = label.to_string();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(380));
            let last = LAST.lock().unwrap().as_ref().and_then(|m| m.get(&label).copied());
            if last == Some(seq) && !shown(&label) {
                win::show_noactivate(h, false);
            }
        });
    }
}

pub fn start(app: AppHandle) {
    if let Some(h) = app.get_webview_window("cc").and_then(|w| w.hwnd().ok()) {
        CC.store(h.0 as isize, Ordering::SeqCst);
    }
    std::thread::Builder::new()
        .name("panels-edge".into())
        .spawn(move || run(app))
        .expect("edge thread");
}

#[derive(Default)]
struct Timers {
    enter: Option<Instant>,
    leave: Option<Instant>,
    /// The steadied answer to "is this strip clear of app windows".
    clear: Option<bool>,
    flip: Option<Instant>,
    /// The pointer has been on the Dock since it came up, so it gets a moment
    /// before going (no need when it was only up because the screen was clear).
    used: bool,
}

/// Count how long the pointer has been in (or out of) a zone; true once it's long enough.
fn after(slot: &mut Option<Instant>, now: Instant, ms: u64) -> bool {
    let t = *slot.get_or_insert(now);
    if now - t >= Duration::from_millis(ms) {
        *slot = None;
        true
    } else {
        false
    }
}

/// "Is the strip clear", steadied: a window arriving under it counts after a
/// tenth of a second, the strip being clear again after half a second. That
/// stops flicker when switching windows, and lets Show desktop (Win+D) finish
/// minimising everything before a strip appears (one appearing midway stops
/// the next Win+D bringing the windows back).
fn steady(t: &mut Timers, clear: bool, now: Instant) -> bool {
    let cur = *t.clear.get_or_insert(clear);
    if clear == cur {
        t.flip = None;
        return cur;
    }
    if after(&mut t.flip, now, if clear { 500 } else { 100 }) {
        t.clear = Some(clear);
        return clear;
    }
    cur
}

type Rect = (i32, i32, i32, i32);

fn overlaps(a: Rect, b: Rect) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn run(app: AppHandle) {
    let own = std::process::id();
    let mut timers: HashMap<String, Timers> = HashMap::new();
    let mut frames: Vec<Rect> = Vec::new();
    let mut tick = 0u32;
    loop {
        std::thread::sleep(Duration::from_millis(35));
        tick = tick.wrapping_add(1);
        // Every third of a second: Win+D lifts the shell's desktop over the
        // Panels one, so follow it.
        if tick % 10 == 0 {
            let d = crate::desk_hwnd();
            if d != 0 && win::is_visible(d) {
                win::keep_desktop_down(d);
            }
        }
        let Some(sh) = app.try_state::<Shared>() else { continue };
        let (dock_auto, bar_auto) = {
            let c = sh.cfg.lock().unwrap();
            (c.dock_autohide, c.bar_autohide)
        };
        set_auto(bar_auto, dock_auto);
        if !dock_auto {
            // Fit mode: the Dock always has its own room.
            for s in crate::strips() {
                set_covered(&app, &s.dock, false);
            }
        }
        if !dock_auto && !bar_auto {
            continue;
        }
        // Where the app windows are: ten times a second is plenty.
        if tick % 3 == 0 {
            frames = win::open_frames(own, crate::desk_hwnd());
        }
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() {
            continue;
        }
        let full = *FULL.lock().unwrap();
        let cc = CC.load(Ordering::SeqCst);
        let cc_at = (cc != 0 && win::is_visible(cc)).then(|| {
            let (x, y, w, hh) = win::window_rect(cc);
            (x + w / 2, y + hh / 2)
        });
        let free = win::pointer_free();
        let now = Instant::now();
        for s in crate::strips() {
            let m = s.mon;
            let filled = full == Some(m.rect());
            let on = m.contains(p.x, p.y);
            let pad = (18.0 * m.scale) as i32;

            if dock_auto {
                let dh = (crate::DOCK_H * m.scale).round() as i32;
                let (dx, dw) = RECTS.lock().unwrap().as_ref().and_then(|r| r.get(&s.dock).copied()).unwrap_or_default();
                let zone = if dw > 0 {
                    (win::window_rect(s.dock_h).0 + dx, m.y + m.h - dh, dw, dh)
                } else {
                    (m.x, m.y + m.h - dh, m.w, dh)
                };
                let t = timers.entry(s.dock.clone()).or_default();
                let clear = steady(t, !filled && !frames.iter().any(|f| overlaps(*f, zone)), now);
                set_covered(&app, &s.dock, !clear);
                let at_edge = on && free && p.y >= m.y + m.h - 2;
                if !shown(&s.dock) {
                    t.leave = None;
                    t.used = false;
                    if clear {
                        set(&app, &s.dock, true);
                    } else if !at_edge {
                        t.enter = None;
                    } else if after(&mut t.enter, now, 60) {
                        set(&app, &s.dock, true);
                    }
                } else {
                    t.enter = None;
                    let over = on
                        && p.x >= zone.0 - pad
                        && p.x <= zone.0 + zone.2 + pad
                        && p.y >= zone.1 - pad;
                    if clear {
                        t.leave = None;
                        t.used = false;
                    } else if at_edge || over || HOLD.load(Ordering::SeqCst) || PEEK.load(Ordering::SeqCst) {
                        t.leave = None;
                        t.used = true;
                    } else if !t.used || after(&mut t.leave, now, 420) {
                        set(&app, &s.dock, false);
                    }
                }
            }

            if bar_auto {
                // No pushing at the top edge: that's where the app's own tabs
                // and title bar are.
                let bh = (crate::BAR_H * m.scale).round() as i32;
                let zone = (m.x, m.y, m.w, bh);
                let t = timers.entry(s.bar.clone()).or_default();
                let clear = steady(t, !filled && !frames.iter().any(|f| overlaps(*f, zone)), now);
                let cc_here = cc_at.map(|(x, y)| m.contains(x, y)).unwrap_or(false);
                let want = clear || cc_here;
                if want != shown(&s.bar) {
                    set(&app, &s.bar, want);
                }
            }
        }
    }
}
