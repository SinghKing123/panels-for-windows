#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod desktop;
mod edge;
mod host;
mod keys;
mod peek;
mod shell;
mod switcher;
mod sys;
mod tools;
mod tray;
mod wifi;
mod win;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

use serde::Serialize;
use tauri::http::Response;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use windows::Win32::UI::Shell::{ABE_BOTTOM, ABE_TOP};

/// Heights in logical pixels.
pub const BAR_H: f64 = 32.0;
pub const DOCK_H: f64 = 74.0;
const LAUNCHER: (f64, f64) = (760.0, 560.0);
const START: (f64, f64) = (680.0, 724.0);
const CC: (f64, f64) = (384.0, 790.0);
const OSD: (f64, f64) = (300.0, 64.0);

pub struct Snap {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub struct Shared {
    pub dir: PathBuf,
    pub cfg: Mutex<config::Config>,
    pub state: Mutex<sys::State>,
    pub snaps: Mutex<HashMap<String, Snap>>,
    pub art: Mutex<Vec<u8>>,
    pub sys: Mutex<Option<Sender<sys::Cmd>>>,
    pub snap_id: AtomicU32,
    pub hide_gen: AtomicU32,
}

static CLEANED: AtomicBool = AtomicBool::new(false);
/// Search opens as the Start menu ("start") or the search bar ("search").
static LAUNCHER_MODE: Mutex<&'static str> = Mutex::new("search");
/// What Control Center shows: "main", "cal" (from the clock), "wifi", "settings".
static CC_VIEW: Mutex<String> = Mutex::new(String::new());
static OSD_GEN: AtomicU32 = AtomicU32::new(0);
static TIDY_GEN: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------- layout

/// One screen's bar and Dock.
#[derive(Clone)]
pub struct Strip {
    pub bar: String,
    pub dock: String,
    pub bar_h: isize,
    pub dock_h: isize,
    pub mon: win::Mon,
}

static STRIPS: Mutex<Vec<Strip>> = Mutex::new(Vec::new());
static OURS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static SEQ: AtomicU32 = AtomicU32::new(0);
static SYNC: Mutex<()> = Mutex::new(());

pub fn strips() -> Vec<Strip> {
    STRIPS.lock().unwrap().clone()
}

/// The Panels desktop's window (0 until it exists).
static DESK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn desk_hwnd() -> isize {
    DESK.load(Ordering::SeqCst)
}

fn desktop_on(app: &AppHandle) -> bool {
    app.try_state::<Shared>().map(|s| s.cfg.lock().unwrap().mac_desktop).unwrap_or(false)
}

/// The Panels desktop covers the main screen, down at the desktop.
fn layout_desktop(app: &AppHandle) {
    let h = desk_hwnd();
    if h == 0 {
        return;
    }
    let m = win::monitors()[0];
    for _ in 0..2 {
        win::place_desktop(h, m.x, m.y, m.w, m.h);
    }
    let on = desktop_on(app);
    if on != win::is_visible(h) {
        win::show_noactivate(h, on);
        win::keep_desktop_down(h);
    }
}

/// Windows is shutting down while Panels runs.
pub fn session_end(app: &AppHandle) {
    if let Some(sh) = app.try_state::<Shared>() {
        if sh.cfg.lock().unwrap().mac_desktop {
            desktop::session_end(&sh.dir);
        }
    }
}

/// The main screen: x, y, w, h (physical pixels) and scale.
pub fn primary(_app: &AppHandle) -> (i32, i32, i32, i32, f64) {
    let m = win::monitors()[0];
    (m.x, m.y, m.w, m.h, m.scale)
}

fn hwnd_of(w: &WebviewWindow) -> isize {
    w.hwnd().map(|h| h.0 as isize).unwrap_or(0)
}

pub fn is_ours(_app: &AppHandle, h: isize) -> bool {
    h != 0 && OURS.lock().unwrap().contains(&h)
}

fn remember(h: isize) {
    let mut o = OURS.lock().unwrap();
    if !o.contains(&h) {
        o.push(h);
    }
}

/// A bar or Dock window: part of the desktop, never focused, never closed.
fn adopt(w: &WebviewWindow) -> isize {
    let h = hwnd_of(w);
    win::make_overlay(h, true);
    w.on_window_event(|ev| {
        if let WindowEvent::CloseRequested { api, .. } = ev {
            api.prevent_close();
        }
    });
    remember(h);
    h
}

fn new_strip_window(app: &AppHandle, label: &str, page: &str) -> Option<WebviewWindow> {
    tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App(page.into()))
        .title("Panels")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()
        .ok()
}

/// Give every screen a bar and a Dock, and drop the ones for screens that
/// were unplugged. Runs at start and whenever the screens change.
/// Never call it on the main thread: making windows there can deadlock.
pub fn sync_screens(app: &AppHandle) {
    let _g = SYNC.lock().unwrap();
    let old = strips();
    let mut next: Vec<Strip> = Vec::new();
    let mut fresh: Vec<Strip> = Vec::new();
    for m in win::monitors() {
        if m.primary {
            if let Some(s) = old.iter().find(|s| s.bar == "bar") {
                next.push(Strip { mon: m, ..s.clone() });
            }
            continue;
        }
        if let Some(s) = old.iter().find(|s| s.bar != "bar" && s.mon.rect() == m.rect()) {
            next.push(Strip { mon: m, ..s.clone() });
            continue;
        }
        let n = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let (bl, dl) = (format!("bar-{n}"), format!("dock-{n}"));
        let (Some(b), Some(d)) = (new_strip_window(app, &bl, "bar.html"), new_strip_window(app, &dl, "dock.html")) else {
            continue;
        };
        let s = Strip { bar: bl, dock: dl, bar_h: adopt(&b), dock_h: adopt(&d), mon: m };
        fresh.push(s.clone());
        next.push(s);
    }
    for s in &old {
        if s.bar != "bar" && !next.iter().any(|n| n.bar == s.bar) {
            for (l, h) in [(&s.bar, s.bar_h), (&s.dock, s.dock_h)] {
                win::appbar_remove(h);
                OURS.lock().unwrap().retain(|x| *x != h);
                if let Some(w) = app.get_webview_window(l) {
                    let _ = w.destroy();
                }
            }
        }
    }
    *STRIPS.lock().unwrap() = next;
    layout_all(app);
    let (bar_auto, dock_auto) = autohide(app);
    for s in &fresh {
        if dock_auto {
            edge::set(app, &s.dock, false);
        }
        if bar_auto {
            edge::set(app, &s.bar, false);
        }
        win::show_noactivate(s.bar_h, edge::visible(&s.bar, s.mon.rect()));
        win::show_noactivate(s.dock_h, edge::visible(&s.dock, s.mon.rect()));
    }
}

fn autohide(app: &AppHandle) -> (bool, bool) {
    app.try_state::<Shared>()
        .map(|s| {
            let c = s.cfg.lock().unwrap();
            (c.bar_autohide, c.dock_autohide)
        })
        .unwrap_or((false, false))
}

/// Put every bar and Dock on its screen. A reserved strip stops maximised
/// windows short of it; an auto-hiding one floats over them instead.
pub fn layout_all(app: &AppHandle) {
    let (bar_auto, dock_auto) = autohide(app);
    win::clear_work_areas();
    for s in strips() {
        let m = s.mon;
        let bh = (BAR_H * m.scale).round() as i32;
        let dh = (DOCK_H * m.scale).round() as i32;
        // With the Windows taskbar hidden Explorer grants strips no room, so
        // Panels sets the work area itself (below) and asks Explorer for
        // nothing; with it showing, the strips are ordinary app bars.
        let own_area = win::taskbar_hidden();
        let rb = if bar_auto || m.fake || own_area {
            win::appbar_remove(s.bar_h);
            (m.x, m.y, m.w, bh)
        } else {
            win::appbar(s.bar_h, ABE_TOP, (m.x, m.y, m.w, bh))
        };
        let rd = if dock_auto || m.fake || own_area {
            win::appbar_remove(s.dock_h);
            (m.x, m.y + m.h - dh, m.w, dh)
        } else {
            win::appbar(s.dock_h, ABE_BOTTOM, (m.x, m.y + m.h - dh, m.w, dh))
        };
        // Moving to a screen with different scaling resizes the window once
        // on the way; the second pass puts it right.
        for _ in 0..2 {
            win::place(s.bar_h, rb.0, rb.1, rb.2, rb.3);
            win::place(s.dock_h, rd.0, rd.1, rd.2, rd.3);
        }
        if !m.fake {
            let top = if bar_auto { 0 } else { bh };
            let bottom = if dock_auto { 0 } else { dh };
            win::ensure_work_area(m.rect(), (m.x, m.y + top, m.x + m.w, m.y + m.h - bottom));
        }
    }
    layout_desktop(app);
}

/// Search sits in the upper middle of a screen; Control Center under its bar.
fn layout_overlay(app: &AppHandle, label: &str, m: win::Mon) {
    let Some(w) = app.get_webview_window(label) else { return };
    let sc = m.scale;
    let bar = (BAR_H * sc).round() as i32;
    let r = if label == "launcher" && *LAUNCHER_MODE.lock().unwrap() == "start" {
        // Start rises from the Dock, in the middle of the screen.
        let dock = (DOCK_H * sc).round() as i32;
        let gap = (10.0 * sc).round() as i32;
        let lw = (START.0 * sc).round() as i32;
        let lh = ((START.1 * sc).round() as i32).min(m.h - bar - dock - 2 * gap);
        (m.x + (m.w - lw) / 2, m.y + m.h - dock - gap - lh, lw, lh)
    } else if label == "launcher" {
        let lw = (LAUNCHER.0 * sc).round() as i32;
        let lh = (LAUNCHER.1 * sc).round() as i32;
        let y = m.y + ((m.h as f64 * 0.15).max((BAR_H + 40.0) * sc)) as i32;
        (m.x + (m.w - lw) / 2, y, lw, lh)
    } else {
        let cw = (CC.0 * sc).round() as i32;
        let ch = ((CC.1 * sc).round() as i32).min(m.h - bar);
        (m.x + m.w - cw, m.y + bar, cw, ch)
    };
    let h = hwnd_of(&w);
    for _ in 0..2 {
        win::place(h, r.0, r.1, r.2, r.3);
    }
}

/// Where desktop icons go: below the bar, clear of the Dock, from the right edge.
pub fn desktop_area(app: &AppHandle) -> desktop::Area {
    let (mx, my, mw, mh, sc) = primary(app);
    let m = (14.0 * sc) as i32;
    desktop::Area {
        top: my + (BAR_H * sc) as i32 + m,
        right: mx + mw - m,
        bottom: my + mh - (DOCK_H * sc) as i32,
    }
}

/// Re-tidy the desktop a little later (several triggers in a row count once).
pub fn tidy_later(app: &AppHandle, ms: u64) {
    let Some(sh) = app.try_state::<Shared>() else { return };
    if !sh.cfg.lock().unwrap().mac_desktop {
        return;
    }
    let gen = TIDY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        if TIDY_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let sh = app.state::<Shared>();
        if sh.cfg.lock().unwrap().mac_desktop {
            desktop::arrange(&sh.dir, desktop_area(&app));
        }
    });
}

fn wall_dir() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
        Some(PathBuf::from(s).join("Panels Wallpapers"))
    }
}

/// A file name from the wallpaper folder, never a path.
fn wall_file(id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains(['/', '\\', ':']) || id.contains("..") {
        return None;
    }
    let p = wall_dir()?.join(id);
    p.is_file().then_some(p)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    mon_x: i32,
    mon_y: i32,
    mon_w: i32,
    mon_h: i32,
    scale: f64,
}

// ---------------------------------------------------------------- overlays

fn open_overlay(app: &AppHandle, label: &str, m: win::Mon) {
    let Some(w) = app.get_webview_window(label) else { return };
    layout_overlay(app, label, m);
    let h = hwnd_of(&w);
    let (x, y, ww, hh) = win::window_rect(h);
    let data = win::capture(x, y, ww, hh);
    let sh = app.state::<Shared>();
    let id = sh.snap_id.fetch_add(1, Ordering::SeqCst) + 1;
    sh.hide_gen.fetch_add(1, Ordering::SeqCst);
    sh.snaps.lock().unwrap().insert(label.to_string(), Snap { w: ww as u32, h: hh as u32, data });
    let _ = w.show();
    let _ = w.set_focus();
    win::activate(h);
    let mode = *LAUNCHER_MODE.lock().unwrap();
    let view = CC_VIEW.lock().unwrap().clone();
    let _ = app.emit(
        &format!("{label}:show"),
        serde_json::json!({ "snap": id, "w": ww, "h": hh, "mode": mode, "view": view }),
    );
}

fn request_hide(app: &AppHandle, label: &str) {
    let Some(w) = app.get_webview_window(label) else { return };
    if !w.is_visible().unwrap_or(false) {
        return;
    }
    let _ = app.emit(&format!("{label}:hide"), ());
    // If the page doesn't answer, hide it anyway.
    let gen = app.state::<Shared>().hide_gen.load(Ordering::SeqCst);
    let app = app.clone();
    let label = label.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        let sh = app.state::<Shared>();
        if sh.hide_gen.load(Ordering::SeqCst) == gen {
            if let Some(w) = app.get_webview_window(&label) {
                if !w.is_focused().unwrap_or(false) {
                    let _ = w.hide();
                }
            }
        }
    });
}

/// Open or close search / Control Center on a screen (the pointer's if none given).
fn toggle(app: &AppHandle, label: &str, on: Option<win::Mon>) {
    let Some(w) = app.get_webview_window(label) else { return };
    let m = on.unwrap_or_else(win::monitor_at_cursor);
    if w.is_visible().unwrap_or(false) {
        if win::monitor_of(hwnd_of(&w)).rect() == m.rect() {
            request_hide(app, label);
            return;
        }
        // Open on another screen: move it there.
        let _ = w.hide();
        std::thread::sleep(std::time::Duration::from_millis(70));
        open_overlay(app, label, m);
    } else {
        let other = if label == "launcher" { "cc" } else { "launcher" };
        if let Some(o) = app.get_webview_window(other) {
            if o.is_visible().unwrap_or(false) {
                let _ = o.hide();
                // Let the screen repaint so the snapshot doesn't catch the other panel.
                std::thread::sleep(std::time::Duration::from_millis(70));
            }
        }
        open_overlay(app, label, m);
    }
}

/// Open search as the Start menu or as the search bar. Asking for the other
/// one while it's open switches over.
fn toggle_mode(app: &AppHandle, mode: &'static str, on: Option<win::Mon>) {
    let Some(w) = app.get_webview_window("launcher") else { return };
    let cur = *LAUNCHER_MODE.lock().unwrap();
    if w.is_visible().unwrap_or(false) && cur != mode {
        let _ = w.hide();
        std::thread::sleep(std::time::Duration::from_millis(70));
        *LAUNCHER_MODE.lock().unwrap() = mode;
        open_overlay(app, "launcher", on.unwrap_or_else(win::monitor_at_cursor));
        return;
    }
    *LAUNCHER_MODE.lock().unwrap() = mode;
    toggle(app, "launcher", on);
}

pub fn toggle_start(app: &AppHandle) {
    toggle_mode(app, "start", None);
}

pub fn toggle_search(app: &AppHandle) {
    toggle_mode(app, "search", None);
}

/// Control Center on a given page. Asking for another page while it's open
/// turns to that page.
fn toggle_cc_view(app: &AppHandle, view: &str, on: Option<win::Mon>) {
    let Some(w) = app.get_webview_window("cc") else { return };
    let m = on.unwrap_or_else(win::monitor_at_cursor);
    let same_screen = win::monitor_of(hwnd_of(&w)).rect() == m.rect();
    let cur = CC_VIEW.lock().unwrap().clone();
    if w.is_visible().unwrap_or(false) && same_screen && cur != view {
        *CC_VIEW.lock().unwrap() = view.to_string();
        let _ = app.emit("cc:view", view);
        return;
    }
    *CC_VIEW.lock().unwrap() = view.to_string();
    toggle(app, "cc", Some(m));
}

pub fn toggle_cc_here(app: &AppHandle) {
    toggle_cc_view(app, "main", None);
}

/// The volume keys: change it the way Windows does, and show the pop-up.
pub fn volume_key(app: &AppHandle, vk: u32) {
    if let Some(sh) = app.try_state::<Shared>() {
        sys_send(&sh, sys::Cmd::VolumeKey(vk));
    }
}

/// The volume pop-up, low in the middle of the screen with the pointer.
pub fn osd_volume(app: &AppHandle, v: f32, muted: bool) {
    osd_show(app, serde_json::json!({ "kind": "volume", "v": v, "muted": muted }));
}

/// The pop-up low in the middle of the screen: the volume, or a short note.
fn osd_show(app: &AppHandle, info: serde_json::Value) {
    osd_show_for(app, info, 1600);
}

fn osd_show_for(app: &AppHandle, info: serde_json::Value, ms: u64) {
    let Some(w) = app.get_webview_window("osd") else { return };
    let h = hwnd_of(&w);
    let gen = OSD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if !win::is_visible(h) {
        let m = win::monitor_at_cursor();
        let sc = m.scale;
        let (ow, oh) = ((OSD.0 * sc).round() as i32, (OSD.1 * sc).round() as i32);
        let x = m.x + (m.w - ow) / 2;
        let y = m.y + m.h - ((DOCK_H + 22.0 + OSD.1) * sc).round() as i32;
        for _ in 0..2 {
            win::place(h, x, y, ow, oh);
        }
        let sh = app.state::<Shared>();
        let data = win::capture(x, y, ow, oh);
        let id = sh.snap_id.fetch_add(1, Ordering::SeqCst) + 1;
        sh.snaps.lock().unwrap().insert("osd".into(), Snap { w: ow as u32, h: oh as u32, data });
        let _ = app.emit("osd:show", serde_json::json!({ "snap": id, "w": ow, "h": oh, "info": info }));
        win::show_noactivate(h, true);
    } else {
        let _ = app.emit("osd:update", info);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        if OSD_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let _ = app.emit("osd:hide", ());
        std::thread::sleep(std::time::Duration::from_millis(260));
        if OSD_GEN.load(Ordering::SeqCst) == gen {
            win::show_noactivate(h, false);
        }
    });
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn get_layout(window: WebviewWindow) -> Layout {
    let h = hwnd_of(&window);
    let m = win::monitor_of(h);
    let (x, y, w, hh) = win::window_rect(h);
    Layout { x, y, w, h: hh, mon_x: m.x, mon_y: m.y, mon_w: m.w, mon_h: m.h, scale: m.scale }
}

#[tauri::command]
fn get_state(sh: tauri::State<Shared>) -> sys::State {
    sh.state.lock().unwrap().clone()
}

#[tauri::command]
fn list_apps() -> Vec<shell::App> {
    shell::index().apps.clone()
}

#[tauri::command]
fn refresh_apps() {
    shell::reindex();
}

#[tauri::command]
fn get_config(sh: tauri::State<Shared>) -> config::Config {
    let mut c = sh.cfg.lock().unwrap().clone();
    c.autostart = win::autostart_enabled();
    c
}

#[tauri::command]
fn set_pins(app: AppHandle, sh: tauri::State<Shared>, pins: Vec<String>) {
    let c = {
        let mut c = sh.cfg.lock().unwrap();
        c.pins = pins;
        config::save(&sh.dir, &c);
        c.clone()
    };
    let _ = app.emit("panels:config", c);
}

#[tauri::command]
fn launch(id: String) {
    shell::launch(&id);
}

/// Taskbar-style click: open it, bring it forward, or minimise it if it's already in front.
#[tauri::command]
fn dock_click(app: AppHandle, sh: tauri::State<Shared>, key: String) -> String {
    let wins = sh.state.lock().unwrap().windows.clone();
    let group: Vec<&sys::WinOut> = wins.iter().filter(|w| w.key == key).collect();
    if group.is_empty() {
        shell::launch(&key);
        return "launched".into();
    }
    let fg = win::foreground();
    let fg = if is_ours(&app, fg) { 0 } else { fg };
    if let Some(pos) = group.iter().position(|w| w.hwnd == fg) {
        if group.len() == 1 {
            win::minimize(fg);
            return "minimized".into();
        }
        win::activate(group[(pos + 1) % group.len()].hwnd);
    } else {
        win::activate(group[0].hwnd);
    }
    "focused".into()
}

#[tauri::command]
fn focus_window(hwnd: isize) {
    win::activate(hwnd);
}

#[tauri::command]
fn close_window(hwnd: isize) {
    win::close(hwnd);
}

#[tauri::command]
fn minimize_window(hwnd: isize) {
    win::minimize(hwnd);
}

/// The apps playing sound. Async: the answer comes from the system thread.
#[tauri::command(async)]
fn mixer_list(sh: tauri::State<'_, Shared>) -> Vec<sys::AppSound> {
    let (tx, rx) = std::sync::mpsc::channel();
    sys_send(&sh, sys::Cmd::Mixer(tx));
    rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or_default()
}

#[tauri::command]
fn mixer_volume(sh: tauri::State<Shared>, key: String, v: f32) {
    sys_send(&sh, sys::Cmd::MixerVolume(key, v));
}

#[tauri::command]
fn mixer_mute(sh: tauri::State<Shared>, key: String, m: bool) {
    sys_send(&sh, sys::Cmd::MixerMute(key, m));
}

#[tauri::command]
fn set_awake(sh: tauri::State<Shared>, on: bool) {
    tools::set_awake(on);
    sys_send(&sh, sys::Cmd::Refresh);
}

#[tauri::command]
fn timer_start(app: AppHandle, sh: tauri::State<Shared>, secs: u64, label: Option<String>) {
    tools::start_timer(&app, secs, label.unwrap_or_default());
    sys_send(&sh, sys::Cmd::Refresh);
}

#[tauri::command]
fn timer_add(app: AppHandle, sh: tauri::State<Shared>, secs: i64) {
    tools::add_time(&app, secs);
    sys_send(&sh, sys::Cmd::Refresh);
}

#[tauri::command]
fn timer_cancel(sh: tauri::State<Shared>) {
    tools::cancel_timer();
    sys_send(&sh, sys::Cmd::Refresh);
}

/// The timer ran out: a note low on the screen (the timer's thread chimes).
pub fn timer_done(app: &AppHandle, label: &str) {
    osd_show_for(app, serde_json::json!({ "kind": "timer", "label": label }), 6000);
    if let Some(sh) = app.try_state::<Shared>() {
        sys_send(&sh, sys::Cmd::Refresh);
    }
}

fn sys_send(sh: &Shared, c: sys::Cmd) {
    if let Some(tx) = sh.sys.lock().unwrap().as_ref() {
        let _ = tx.send(c);
    }
}

#[tauri::command]
fn set_volume(sh: tauri::State<Shared>, v: f32) {
    sys_send(&sh, sys::Cmd::Volume(v));
}

#[tauri::command]
fn set_mute(sh: tauri::State<Shared>, m: bool) {
    sys_send(&sh, sys::Cmd::Mute(m));
}

#[tauri::command]
fn set_brightness(sh: tauri::State<Shared>, v: u8) {
    sys_send(&sh, sys::Cmd::Brightness(v.min(100)));
}

#[tauri::command]
fn media(sh: tauri::State<Shared>, op: String) {
    sys_send(&sh, sys::Cmd::Media(op));
}

#[tauri::command]
fn refresh(sh: tauri::State<Shared>) {
    sys_send(&sh, sys::Cmd::Refresh);
}

#[tauri::command]
fn power(app: AppHandle, op: String) {
    use std::process::Command;
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    match op.as_str() {
        "lock" => unsafe {
            let _ = windows::Win32::System::Shutdown::LockWorkStation();
        },
        "sleep" => unsafe {
            let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
        },
        "restart" | "shutdown" | "signout" => {
            cleanup(&app);
            let args: &[&str] = match op.as_str() {
                "restart" => &["/r", "/t", "0"],
                "shutdown" => &["/s", "/t", "0"],
                _ => &["/l"],
            };
            let _ = Command::new("shutdown").args(args).creation_flags(NO_WINDOW).spawn();
        }
        _ => {}
    }
}

#[tauri::command]
fn open_uri(uri: String) -> bool {
    let lower = uri.to_lowercase();
    let ok = ["ms-settings:", "https://", "http://", "mailto:"].iter().any(|p| lower.starts_with(p));
    if ok {
        shell::open(&uri);
    }
    ok
}

/// From a bar or Dock: open on that window's screen.
#[tauri::command]
fn toggle_launcher(app: AppHandle, window: WebviewWindow) {
    toggle_mode(&app, "search", Some(win::monitor_of(hwnd_of(&window))));
}

#[tauri::command]
fn open_start(app: AppHandle, window: WebviewWindow) {
    let m = if window.label() == "launcher" || window.label() == "cc" {
        win::monitor_at_cursor()
    } else {
        win::monitor_of(hwnd_of(&window))
    };
    toggle_mode(&app, "start", Some(m));
}

#[tauri::command]
fn toggle_cc(app: AppHandle, window: WebviewWindow, view: Option<String>) {
    let view = view.unwrap_or_else(|| "main".into());
    if window.label() == "cc" {
        // Turning pages inside Control Center itself.
        *CC_VIEW.lock().unwrap() = view;
        return;
    }
    toggle_cc_view(&app, &view, Some(win::monitor_of(hwnd_of(&window))));
}

#[tauri::command]
fn hide_window(app: AppHandle, window: WebviewWindow) {
    let sh = app.state::<Shared>();
    sh.hide_gen.fetch_add(1, Ordering::SeqCst);
    sh.snaps.lock().unwrap().remove(window.label());
    let _ = window.hide();
}

#[tauri::command]
fn set_taskbar_hidden(app: AppHandle, sh: tauri::State<Shared>, hidden: bool) {
    if hidden {
        win::hide_taskbar();
    } else {
        win::release_work_areas();
        win::restore_taskbar();
    }
    {
        let mut c = sh.cfg.lock().unwrap();
        c.hide_taskbar = hidden;
        config::save(&sh.dir, &c);
    }
    // Re-reserve the edges now the taskbar's space changed.
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        layout_all(&app2);
    });
    sys_send(&sh, sys::Cmd::Refresh);
}

#[tauri::command]
fn set_autostart(sh: tauri::State<Shared>, on: bool) -> bool {
    let ok = win::set_autostart(on);
    let mut c = sh.cfg.lock().unwrap();
    c.autostart = win::autostart_enabled();
    config::save(&sh.dir, &c);
    ok
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Wallpaper {
    stamp: String,
    style: i32,
    tile: bool,
    color: [u8; 3],
    ok: bool,
}

#[tauri::command]
fn get_wallpaper() -> Wallpaper {
    use windows::core::w;
    let stamp = sys::wallpaper_stamp();
    let style = win::reg_string(w!("Control Panel\\Desktop"), w!("WallpaperStyle"))
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(10);
    let tile = win::reg_string(w!("Control Panel\\Desktop"), w!("TileWallpaper"))
        .map(|s| s.trim() == "1")
        .unwrap_or(false);
    let mut color = [0u8; 3];
    if let Some(c) = win::reg_string(w!("Control Panel\\Colors"), w!("Background")) {
        for (i, p) in c.split_whitespace().take(3).enumerate() {
            color[i] = p.parse().unwrap_or(0);
        }
    }
    let ok = win::wallpaper_path().map(|p| std::path::Path::new(&p).exists()).unwrap_or(false);
    Wallpaper { stamp, style, tile, color, ok }
}

#[tauri::command]
fn set_autohide(app: AppHandle, which: String, on: bool) {
    if which == "bar" {
        apply_autohide(&app, Some(on), None);
    } else {
        apply_autohide(&app, None, Some(on));
    }
}

/// Switch hiding the top bar and/or the Dock. Off means the strip keeps its
/// room, so a maximised app fits between the two.
fn apply_autohide(app: &AppHandle, bar: Option<bool>, dock: Option<bool>) {
    let sh = app.state::<Shared>();
    let c = {
        let mut c = sh.cfg.lock().unwrap();
        if let Some(on) = bar {
            c.bar_autohide = on;
        }
        if let Some(on) = dock {
            c.dock_autohide = on;
        }
        config::save(&sh.dir, &c);
        c.clone()
    };
    edge::set_auto(c.bar_autohide, c.dock_autohide);
    let before: Vec<(win::Mon, (i32, i32, i32, i32))> = strips()
        .iter()
        .filter(|s| !s.mon.fake)
        .map(|s| (s.mon, win::work_area_at(s.mon.x + s.mon.w / 2, s.mon.y + s.mon.h / 2)))
        .collect();
    for s in strips() {
        if let Some(on) = bar {
            edge::set(app, &s.bar, !on);
        }
        if let Some(on) = dock {
            edge::set(app, &s.dock, !on);
        }
    }
    layout_all(app);
    let _ = app.emit("panels:config", c);
    // Apps that were already maximised take the new room too.
    std::thread::spawn(move || {
        let own = std::process::id();
        for (m, old) in before {
            let (cx, cy) = (m.x + m.w / 2, m.y + m.h / 2);
            let mut new = old;
            for _ in 0..20 {
                new = win::work_area_at(cx, cy);
                if new != old {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            win::refit_windows(own, m.rect(), old, new);
        }
    });
}

/// Apps fit between the bar and the Dock (neither hides), or fill the screen
/// (both slide away when an app needs the room).
fn fitted(app: &AppHandle) -> bool {
    let c = app.state::<Shared>().cfg.lock().unwrap().clone();
    !c.bar_autohide && !c.dock_autohide
}

#[tauri::command]
fn set_fit(app: AppHandle, fit: bool) {
    apply_autohide(&app, Some(!fit), Some(!fit));
}

/// Win+Shift+F11.
pub fn toggle_fit(app: &AppHandle) {
    let fit = !fitted(app);
    apply_autohide(app, Some(!fit), Some(!fit));
    osd_show(app, serde_json::json!({ "kind": "fit", "fit": fit }));
}

#[tauri::command]
fn edge_shown(label: String) -> bool {
    edge::shown(&label)
}

/// Whether an app window reaches under this Dock (it's only up when called).
#[tauri::command]
fn dock_covered(label: String) -> bool {
    edge::covered(&label)
}

/// The Dock page reports where its glass is across its window (CSS pixels).
#[tauri::command]
fn dock_rect(window: WebviewWindow, x: f64, w: f64) {
    let sc = win::monitor_of(hwnd_of(&window)).scale;
    edge::set_dock_rect(window.label(), ((x * sc).round() as i32, (w * sc).round() as i32));
}

#[tauri::command]
fn dock_hold(on: bool) {
    edge::hold(on);
}

#[tauri::command]
fn set_mac_desktop(app: AppHandle, sh: tauri::State<Shared>, on: bool) {
    let c = {
        let mut c = sh.cfg.lock().unwrap();
        c.mac_desktop = on;
        config::save(&sh.dir, &c);
        c.clone()
    };
    let _ = app.emit("panels:config", c);
    let app2 = app.clone();
    std::thread::spawn(move || {
        let sh = app2.state::<Shared>();
        if on {
            // Panels' desktop first, then Windows' icons go.
            layout_desktop(&app2);
            let _ = app2.emit("desktop:changed", ());
            desktop::arrange(&sh.dir, desktop_area(&app2));
        } else {
            desktop::restore(&sh.dir);
            layout_desktop(&app2);
        }
    });
}

// ---------------------------------------------------------------- the Panels desktop

#[tauri::command]
fn desktop_items() -> Vec<desktop::DeskItem> {
    desktop::list()
}

#[tauri::command]
fn desktop_open(path: String) -> bool {
    if !desktop::is_item(&path) {
        return false;
    }
    shell::open(&path);
    true
}

/// Open a file or folder from search or Start's recent list.
#[tauri::command]
fn open_path(path: String) -> bool {
    let ok = std::path::Path::new(&path).exists();
    if ok {
        shell::open(&path);
    }
    ok
}

#[tauri::command]
fn desktop_reveal(path: String) {
    use std::os::windows::process::CommandExt;
    if desktop::is_item(&path) {
        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
    }
}

#[tauri::command]
fn desktop_rename(app: AppHandle, path: String, name: String) -> Result<String, String> {
    let r = desktop::rename(&path, &name);
    let _ = app.emit("desktop:changed", ());
    r
}

#[tauri::command]
fn desktop_new_folder(app: AppHandle) -> Option<String> {
    let r = desktop::new_folder();
    let _ = app.emit("desktop:changed", ());
    r
}

/// Files dropped on the desktop: moved there from the same drive, copied from
/// another one (what Explorer does). Both can be undone in Explorer.
#[tauri::command]
fn desktop_drop(app: AppHandle, paths: Vec<String>) {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FO_COPY, FO_MOVE, SHFILEOPSTRUCTW};
    let Some(dir) = desktop::user_dir() else { return };
    let dir_s = dir.to_string_lossy().to_string();
    let drive = |p: &str| p.get(..2).map(|d| d.to_uppercase());
    let (mut mv, mut cp): (Vec<u16>, Vec<u16>) = (Vec::new(), Vec::new());
    for p in &paths {
        let path = std::path::Path::new(p);
        if !path.is_absolute() || !path.exists() || desktop::is_item(p) || path.components().count() < 2 {
            continue;
        }
        let list = if drive(p) == drive(&dir_s) { &mut mv } else { &mut cp };
        list.extend(p.encode_utf16());
        list.push(0);
    }
    std::thread::spawn(move || {
        let mut to: Vec<u16> = dir_s.encode_utf16().collect();
        to.extend([0, 0]);
        for (func, mut from) in [(FO_MOVE, mv), (FO_COPY, cp)] {
            if from.is_empty() {
                continue;
            }
            from.push(0);
            let mut op = SHFILEOPSTRUCTW {
                wFunc: func,
                pFrom: windows::core::PCWSTR(from.as_ptr()),
                pTo: windows::core::PCWSTR(to.as_ptr()),
                fFlags: FOF_ALLOWUNDO.0 as u16,
                ..Default::default()
            };
            unsafe {
                let _ = SHFileOperationW(&mut op);
            }
        }
        let _ = app.emit("desktop:changed", ());
    });
}

#[tauri::command]
fn tidy_desktop(app: AppHandle) {
    std::thread::spawn(move || {
        let sh = app.state::<Shared>();
        desktop::arrange(&sh.dir, desktop_area(&app));
    });
}

#[tauri::command]
fn trash(sh: tauri::State<Shared>, op: String) {
    match op.as_str() {
        "open" => shell::open("shell:RecycleBinFolder"),
        "empty" => {
            let tx = sh.sys.lock().unwrap().clone();
            std::thread::spawn(move || {
                // Windows asks "Are you sure?" itself.
                unsafe {
                    let _ = windows::Win32::UI::Shell::SHEmptyRecycleBinW(None, windows::core::PCWSTR::null(), 0);
                }
                if let Some(tx) = tx {
                    let _ = tx.send(sys::Cmd::Refresh);
                }
            });
        }
        _ => {}
    }
}

/// Files dropped on the Trash go to the Recycle Bin (they can be put back).
#[tauri::command]
fn trash_files(app: AppHandle, sh: tauri::State<Shared>, paths: Vec<String>) -> bool {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FO_DELETE, SHFILEOPSTRUCTW};
    let mut from: Vec<u16> = Vec::new();
    for p in &paths {
        let path = std::path::Path::new(p);
        // Real files and folders only, never a whole drive.
        if !path.is_absolute() || !path.exists() || path.parent().is_none() || path.components().count() < 2 {
            continue;
        }
        from.extend(p.encode_utf16());
        from.push(0);
    }
    if from.is_empty() {
        return false;
    }
    from.push(0);
    let tx = sh.sys.lock().unwrap().clone();
    std::thread::spawn(move || unsafe {
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: windows::core::PCWSTR(from.as_ptr()),
            fFlags: FOF_ALLOWUNDO.0 as u16,
            ..Default::default()
        };
        let _ = SHFileOperationW(&mut op);
        if let Some(tx) = tx {
            let _ = tx.send(sys::Cmd::Refresh);
        }
        let _ = app.emit("desktop:changed", ());
    });
    true
}

#[derive(Serialize)]
struct WallItem {
    id: String,
    name: String,
    current: bool,
}

#[tauri::command]
fn list_wallpapers(sh: tauri::State<Shared>) -> Vec<WallItem> {
    let cur = win::wallpaper_path().unwrap_or_default().to_lowercase();
    let mut out = Vec::new();
    if let Some(dir) = wall_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        files.sort();
        for f in files {
            let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !f.is_file() || !["jpg", "jpeg", "png"].contains(&ext.as_str()) {
                continue;
            }
            let id = f.file_name().unwrap_or_default().to_string_lossy().to_string();
            let stem = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let name = stem.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '-').to_string();
            out.push(WallItem { id, name, current: f.to_string_lossy().to_lowercase() == cur });
        }
    }
    if let Some(o) = sh.cfg.lock().unwrap().orig_wallpaper.clone() {
        if std::path::Path::new(&o).is_file() {
            out.push(WallItem { id: "original".into(), name: "Windows".into(), current: o.to_lowercase() == cur });
        }
    }
    out
}

#[tauri::command]
fn set_wallpaper(sh: tauri::State<Shared>, id: String) -> bool {
    let path = if id == "original" {
        sh.cfg.lock().unwrap().orig_wallpaper.clone().map(PathBuf::from)
    } else {
        wall_file(&id)
    };
    let Some(path) = path else { return false };
    let tx = sh.sys.lock().unwrap().clone();
    std::thread::spawn(move || {
        win::set_wallpaper(&path.to_string_lossy());
        if let Some(tx) = tx {
            let _ = tx.send(sys::Cmd::Refresh);
        }
    });
    true
}

// ---------------------------------------------------------------- tray, switcher, Start

#[tauri::command]
fn tray_list() -> Vec<tray::TrayOut> {
    tray::list()
}

/// A click on a tray icon in a bar; `x`, `y` is the icon's middle in the page.
#[tauri::command]
fn tray_click(window: WebviewWindow, id: String, button: String, x: f64, y: f64) {
    let h = hwnd_of(&window);
    let sc = win::monitor_of(h).scale;
    let (wx, wy, _, _) = win::window_rect(h);
    tray::click(&id, &button, wx + (x * sc).round() as i32, wy + (y * sc).round() as i32);
}

// ---------------------------------------------------------------- the tour

/// The first-run tour: a glass card over a dimmed screen. The page asks for
/// the window to be shown (`tour_ready`) once it has drawn, so a page that
/// failed to load never leaves an invisible window over the screen.
pub fn open_tour(app: &AppHandle) {
    let Some(w) = app.get_webview_window("tour") else { return };
    let h = hwnd_of(&w);
    let m = win::monitor_at_cursor();
    if w.is_visible().unwrap_or(false) {
        let _ = w.set_focus();
        return;
    }
    for _ in 0..2 {
        win::place(h, m.x, m.y, m.w, m.h);
    }
    let data = win::capture(m.x, m.y, m.w, m.h);
    let sh = app.state::<Shared>();
    let id = sh.snap_id.fetch_add(1, Ordering::SeqCst) + 1;
    sh.snaps.lock().unwrap().insert("tour".into(), Snap { w: m.w as u32, h: m.h as u32, data });
    let first = !sh.cfg.lock().unwrap().toured;
    let _ = app.emit("tour:show", serde_json::json!({ "snap": id, "w": m.w, "h": m.h, "fit": fitted(app), "first": first }));
}

#[tauri::command]
fn tour_ready(app: AppHandle) {
    let Some(w) = app.get_webview_window("tour") else { return };
    let h = hwnd_of(&w);
    let _ = w.show();
    let _ = w.set_focus();
    win::activate(h);
}

#[tauri::command]
fn tour_done(app: AppHandle, sh: tauri::State<Shared>) {
    {
        let mut c = sh.cfg.lock().unwrap();
        if !c.toured {
            c.toured = true;
            config::save(&sh.dir, &c);
        }
    }
    if let Some(w) = app.get_webview_window("tour") {
        let _ = w.hide();
    }
    sh.snaps.lock().unwrap().remove("tour");
}

#[tauri::command]
fn show_tour(app: AppHandle) {
    std::thread::spawn(move || open_tour(&app));
}

/// Window previews above a Dock icon. `x` is the icon's middle, `l t r b` its
/// box and `top` the Dock glass's top edge, all in the Dock page's CSS pixels.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn peek_open(app: AppHandle, window: WebviewWindow, key: String, x: f64, l: f64, t: f64, r: f64, b: f64, top: f64) {
    let dock = hwnd_of(&window);
    std::thread::spawn(move || peek::show(&app, dock, &key, x, (l, t, r, b), top));
}

// These run off the main thread (`async`): showing, moving or hiding a
// Panels window from another thread needs the main thread free to answer,
// so it must never sit waiting on a lock such code holds. That wait froze
// Panels when a Dock icon was clicked just as its previews were opening.
#[tauri::command(async)]
fn peek_hide(app: AppHandle) {
    peek::hide(&app);
}

#[tauri::command(async)]
fn peek_pick(app: AppHandle, hwnd: isize) {
    peek::pick(&app, hwnd);
}

#[tauri::command(async)]
fn peek_close(app: AppHandle, hwnd: isize) {
    peek::close(&app, hwnd);
}

// Off the main thread for the same reason as the previews: the switcher
// moves its window while holding its lock.
#[tauri::command(async)]
fn switcher_hover(app: AppHandle, i: usize) {
    switcher::hover(&app, i);
}

#[tauri::command(async)]
fn switcher_pick(app: AppHandle, i: usize) {
    switcher::pick(&app, i);
}

/// Recording mode: a `demo.json` in the settings folder swaps personal
/// details for sample ones, for screenshots and videos. Fields (all optional):
/// `user` (name in Start), `recent` (file paths for Start), `wifi` (network
/// name in Control Center), `files` (false hides file results in search).
#[derive(serde::Deserialize)]
#[serde(default)]
pub struct Demo {
    pub user: Option<String>,
    pub recent: Vec<String>,
    pub wifi: Option<String>,
    pub files: bool,
}

impl Default for Demo {
    fn default() -> Self {
        Demo { user: None, recent: Vec::new(), wifi: None, files: false }
    }
}

pub fn demo() -> Option<Demo> {
    let appdata = std::env::var("APPDATA").ok()?;
    let text = std::fs::read_to_string(PathBuf::from(appdata).join("app.panels.desktop").join("demo.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// The sample recent files from `demo.json`, if it has any.
fn demo_recent() -> Option<Vec<shell::Recent>> {
    let d = demo().filter(|d| !d.recent.is_empty())?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_millis() as u64)
        .unwrap_or(0);
    Some(
        d.recent
            .iter()
            .enumerate()
            .map(|(i, p)| shell::Recent {
                name: std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                path: p.clone(),
                time: now - (i as u64 * 47 + 6) * 60_000,
            })
            .collect(),
    )
}

// (async: these wait for the shell thread, and must not hold up the windows)
#[tauri::command(async)]
fn recent_files() -> Vec<shell::Recent> {
    demo_recent().unwrap_or_else(|| shell::recent(9))
}

/// For the files bar: the folders (or files) you used most lately.
#[tauri::command(async)]
fn recent_items(folders: bool) -> Vec<shell::Recent> {
    if let Some(files) = demo_recent() {
        if !folders {
            return files;
        }
        // The sample files' folders, newest first.
        let mut seen = std::collections::HashSet::new();
        return files
            .into_iter()
            .filter_map(|f| {
                let d = std::path::Path::new(&f.path).parent()?.to_string_lossy().to_string();
                seen.insert(d.to_lowercase()).then(|| shell::Recent {
                    name: std::path::Path::new(&d).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| d.clone()),
                    path: d,
                    time: f.time,
                })
            })
            .collect();
    }
    if folders {
        shell::recent_folders(24)
    } else {
        shell::recent(24)
    }
}

/// Show a file or folder in File Explorer, selected.
#[tauri::command]
fn reveal_path(path: String) {
    use std::os::windows::process::CommandExt;
    if std::path::Path::new(&path).exists() {
        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
    }
}

#[derive(Serialize)]
struct StartInfo {
    user: String,
    docs: String,
}

#[tauri::command]
fn start_info() -> StartInfo {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let docs = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None)
            .ok()
            .map(|p| {
                let s = p.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
                s
            })
            .unwrap_or_default()
    };
    let user = demo().and_then(|d| d.user).unwrap_or_else(win::user_name);
    StartInfo { user, docs }
}

#[tauri::command]
fn set_start_pins(app: AppHandle, sh: tauri::State<Shared>, pins: Vec<String>) {
    let c = {
        let mut c = sh.cfg.lock().unwrap();
        c.start_pins = pins;
        config::save(&sh.dir, &c);
        c.clone()
    };
    let _ = app.emit("panels:config", c);
}

/// Files whose name or contents match, from Windows' search index.
#[tauri::command]
async fn search_files(q: String) -> Vec<shell::Found> {
    if demo().is_some_and(|d| !d.files) {
        return Vec::new();
    }
    tauri::async_runtime::spawn_blocking(move || shell::search_files(&q, 6)).await.unwrap_or_default()
}

// ---------------------------------------------------------------- Wi-Fi, Bluetooth, dark mode

#[tauri::command]
async fn wifi_list() -> Vec<wifi::Network> {
    tauri::async_runtime::spawn_blocking(wifi::list).await.unwrap_or_default()
}

#[tauri::command]
async fn wifi_connect(ssid: String, password: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || wifi::connect(&ssid, password.as_deref()))
        .await
        .unwrap_or_else(|_| Err("Couldn't connect".into()))
}

#[tauri::command]
async fn wifi_forget_new(ssid: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || wifi::forget_new(&ssid)).await;
}

#[tauri::command]
async fn wifi_disconnect() {
    let _ = tauri::async_runtime::spawn_blocking(wifi::disconnect).await;
}

#[tauri::command]
async fn set_radio(sh: tauri::State<'_, Shared>, kind: String, on: bool) -> Result<bool, ()> {
    let ok = tauri::async_runtime::spawn_blocking(move || wifi::set_radio(&kind, on)).await.unwrap_or(false);
    sys_send(&sh, sys::Cmd::Refresh);
    Ok(ok)
}

#[tauri::command]
fn set_dark(sh: tauri::State<Shared>, on: bool) {
    win::set_dark_mode(on);
    sys_send(&sh, sys::Cmd::Refresh);
}

/// The on/off settings in Control Center's Panels page.
#[tauri::command]
fn set_option(app: AppHandle, sh: tauri::State<Shared>, key: String, on: bool) {
    let c = {
        let mut c = sh.cfg.lock().unwrap();
        match key.as_str() {
            "startMenu" => c.start_menu = on,
            "altTab" => c.alt_tab = on,
            "volumePopup" => c.volume_popup = on,
            "trayIcons" => c.tray_icons = on,
            "filesBar" => c.files_bar = on,
            _ => return,
        }
        config::save(&sh.dir, &c);
        c.clone()
    };
    apply_keys(&c);
    if key == "trayIcons" {
        if on {
            tray::enable();
        } else {
            tray::stop();
        }
    }
    let _ = app.emit("panels:config", c);
}

fn apply_keys(c: &config::Config) {
    keys::START_KEY.store(c.start_menu, Ordering::SeqCst);
    keys::ALT_TAB.store(c.alt_tab, Ordering::SeqCst);
    keys::VOLUME_KEYS.store(c.volume_popup, Ordering::SeqCst);
}

#[tauri::command]
fn log(window: WebviewWindow, msg: String) {
    eprintln!("[{}] {}", window.label(), msg);
}

#[tauri::command]
fn quit(app: AppHandle) {
    cleanup(&app);
    app.exit(0);
}

// ---------------------------------------------------------------- protocols

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn respond(body: Vec<u8>, mime: &str, status: u16) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap()
}

fn sniff(b: &[u8]) -> &'static str {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if b.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if b.starts_with(b"BM") {
        "image/bmp"
    } else if b.starts_with(b"GIF") {
        "image/gif"
    } else if b.len() > 12 && &b[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

// ---------------------------------------------------------------- lifecycle

fn cleanup(app: &AppHandle) {
    if CLEANED.swap(true, Ordering::SeqCst) {
        return;
    }
    tray::stop();
    for s in strips() {
        win::appbar_remove(s.bar_h);
        win::appbar_remove(s.dock_h);
    }
    win::release_work_areas();
    win::restore_taskbar();
    // Without Panels there's no Trash in a Dock, so the Recycle Bin comes back.
    if let Some(sh) = app.try_state::<Shared>() {
        if sh.cfg.lock().unwrap().mac_desktop {
            desktop::on_quit(&sh.dir, desktop_area(app));
        }
    }
}

/// Where Panels keeps its settings: %APPDATA%\\app.panels.desktop. Panels
/// was called Glass at first; its folder moves over the first time.
fn data_dir() -> PathBuf {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return std::env::temp_dir().join("panels");
    };
    let dir = PathBuf::from(&appdata).join("app.panels.desktop");
    let old = PathBuf::from(&appdata).join("app.glass.desktop");
    if !dir.exists() && old.is_dir() && std::fs::rename(&old, &dir).is_err() {
        // Something holds the old folder open: copy the files instead.
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(rd) = std::fs::read_dir(&old) {
            for e in rd.flatten() {
                if e.path().is_file() {
                    let _ = std::fs::copy(e.path(), dir.join(e.file_name()));
                }
            }
        }
    }
    dir
}

/// The rest of the move from the Glass name: the wallpaper folder and the
/// "start with Windows" entry.
fn migrate_from_glass() {
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let pictures = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok().map(|p| {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
            PathBuf::from(s)
        })
    };
    if let Some(pics) = pictures {
        let (old, new) = (pics.join("Glass Wallpapers"), pics.join("Panels Wallpapers"));
        if old.is_dir() && !new.exists() && std::fs::rename(&old, &new).is_ok() {
            // If the desktop picture was one of them, point Windows at its new home.
            if let Some(cur) = win::wallpaper_path() {
                let o = old.to_string_lossy().to_lowercase();
                if cur.to_lowercase().starts_with(&o) {
                    if let Some(rest) = cur.get(o.len()..) {
                        win::set_wallpaper(&new.join(rest.trim_start_matches('\\')).to_string_lossy());
                    }
                }
            }
        }
    }
    win::migrate_autostart();
}

/// Add a line to crash.log in the settings folder (UTC time; no date library).
fn crash_note(dir: &std::path::Path, text: &str) {
    use std::io::Write;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    // Days since 1970 to a calendar date (Howard Hinnant's method).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) else {
        return;
    };
    let _ = writeln!(
        f,
        "{y}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC  Panels {}  thread {}\n{}\n",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        env!("CARGO_PKG_VERSION"),
        std::thread::current().name().unwrap_or("?"),
        text
    );
}

fn main() {
    // `panels --restore`: put the taskbar back after a crash, no UI.
    if std::env::args().any(|a| a == "--restore") {
        let dir = data_dir();
        win::set_state_file(dir.join("taskbar-state.txt"));
        win::force_restore_taskbar();
        desktop::rescue(&dir);
        return;
    }
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);

    // Whatever happens, never leave the user without a taskbar, and leave a
    // note saying what went wrong.
    let default_hook = std::panic::take_hook();
    let crash_dir = dir.clone();
    std::panic::set_hook(Box::new(move |info| {
        win::release_work_areas();
        win::restore_taskbar();
        crash_note(&crash_dir, &info.to_string());
        default_hook(info);
    }));

    // Settings are loaded before any window exists: the pages ask for them
    // the moment they load, before setup has run.
    migrate_from_glass();
    win::set_state_file(dir.join("taskbar-state.txt"));
    let mut cfg = config::load(&dir);
    // Remember the wallpaper from before Panels, so it can be picked again.
    if cfg.orig_wallpaper.is_none() {
        let ours = wall_dir().map(|d| d.to_string_lossy().to_lowercase());
        if let Some(cur) = win::wallpaper_path() {
            let mine = ours.map(|o| cur.to_lowercase().starts_with(&o)).unwrap_or(false);
            if !mine && std::path::Path::new(&cur).is_file() {
                cfg.orig_wallpaper = Some(cur);
                config::save(&dir, &cfg);
            }
        }
    }
    // The app list and icons too: the Dock asks for icons as soon as it loads.
    shell::start();
    let shared = Shared {
        dir,
        cfg: Mutex::new(cfg),
        state: Mutex::new(sys::State::default()),
        snaps: Mutex::new(HashMap::new()),
        art: Mutex::new(Vec::new()),
        sys: Mutex::new(None),
        snap_id: AtomicU32::new(0),
        hide_gen: AtomicU32::new(0),
    };

    let alt_space = Shortcut::new(Some(Modifiers::ALT), Code::Space);
    let panic_key = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyQ);

    let app = tauri::Builder::default()
        .manage(shared)
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if args.iter().any(|a| a == "--quit") {
                cleanup(app);
                app.exit(0);
            } else if args.iter().any(|a| a == "--rescan") {
                // Look at the screens again (also happens by itself when they change).
                let app = app.clone();
                std::thread::spawn(move || sync_screens(&app));
            } else if let Some(a) = args.iter().find(|a| a.starts_with("--cc")) {
                // --cc, or --cc=cal / wifi / settings for one page.
                let view = a.strip_prefix("--cc=").unwrap_or("main").to_string();
                toggle_cc_view(app, &view, None);
            } else if args.iter().any(|a| a == "--tour") {
                let app = app.clone();
                std::thread::spawn(move || open_tour(&app));
            } else if args.iter().any(|a| a == "--fit") {
                toggle_fit(app);
            } else if args.iter().any(|a| a == "--start") {
                toggle_start(app);
            } else {
                toggle(app, "launcher", None);
            }
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, sc, ev| {
                    if ev.state() != ShortcutState::Pressed {
                        return;
                    }
                    if sc == &alt_space {
                        toggle(app, "launcher", None);
                    } else if sc == &panic_key {
                        cleanup(app);
                        app.exit(0);
                    }
                })
                .build(),
        )
        .register_asynchronous_uri_scheme_protocol("icon", |_ctx, req, responder| {
            let path = req.uri().path().trim_start_matches('/').to_string();
            let size = req
                .uri()
                .query()
                .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("s=")))
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(96)
                .clamp(16, 256);
            std::thread::spawn(move || {
                let key = decode(&path);
                match shell::icon(&key, size) {
                    Some(png) => responder.respond(respond(png, "image/png", 200)),
                    None => responder.respond(respond(Vec::new(), "text/plain", 404)),
                }
            });
        })
        .register_asynchronous_uri_scheme_protocol("wall", |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let path = req.uri().path().to_string();
            std::thread::spawn(move || {
                // /img: the current wallpaper. /lib/<file>: a picture from the
                // wallpaper folder (its thumbnail if there is one). /orig: the old one.
                let file = if let Some(id) = path.strip_prefix("/lib/") {
                    let id = decode(id);
                    wall_dir()
                        .map(|d| d.join("thumbs").join(&id))
                        .filter(|p| p.is_file() && wall_file(&id).is_some())
                        .or_else(|| wall_file(&id))
                } else if path == "/orig" {
                    wall_dir()
                        .map(|d| d.join("thumbs").join("original.jpg"))
                        .filter(|p| p.is_file())
                        .or_else(|| app.state::<Shared>().cfg.lock().unwrap().orig_wallpaper.clone().map(PathBuf::from))
                } else {
                    win::wallpaper_path().map(PathBuf::from)
                };
                let bytes = file.and_then(|p| std::fs::read(p).ok());
                match bytes {
                    Some(b) => {
                        let mime = sniff(&b);
                        responder.respond(respond(b, mime, 200))
                    }
                    None => responder.respond(respond(Vec::new(), "text/plain", 404)),
                }
            });
        })
        .register_uri_scheme_protocol("snap", |ctx, req| {
            let app = ctx.app_handle();
            let sh = app.state::<Shared>();
            let what = req.uri().path().trim_start_matches('/').to_string();
            if let Some(id) = what.strip_prefix("tray/") {
                return match tray::png(id) {
                    Some(p) => respond(p, "image/png", 200),
                    None => respond(Vec::new(), "text/plain", 404),
                };
            }
            if what == "art" {
                let art = sh.art.lock().unwrap().clone();
                if art.is_empty() {
                    return respond(Vec::new(), "text/plain", 404);
                }
                let mime = sniff(&art);
                return respond(art, mime, 200);
            }
            let snaps = sh.snaps.lock().unwrap();
            match snaps.get(&what) {
                Some(s) => {
                    let mut r = respond(s.data.clone(), "application/octet-stream", 200);
                    let hdr = r.headers_mut();
                    hdr.insert("x-w", s.w.to_string().parse().unwrap());
                    hdr.insert("x-h", s.h.to_string().parse().unwrap());
                    r
                }
                None => respond(Vec::new(), "text/plain", 404),
            }
        })
        .invoke_handler(tauri::generate_handler![
            minimize_window,
            mixer_list,
            mixer_volume,
            mixer_mute,
            set_awake,
            timer_start,
            timer_add,
            timer_cancel,
            get_layout,
            get_state,
            list_apps,
            refresh_apps,
            get_config,
            set_pins,
            launch,
            dock_click,
            focus_window,
            close_window,
            set_volume,
            set_mute,
            set_brightness,
            media,
            refresh,
            power,
            open_uri,
            toggle_launcher,
            open_start,
            toggle_cc,
            tray_list,
            tray_click,
            switcher_hover,
            switcher_pick,
            peek_open,
            set_fit,
            tour_ready,
            tour_done,
            show_tour,
            peek_hide,
            peek_pick,
            peek_close,
            recent_files,
            recent_items,
            reveal_path,
            start_info,
            set_start_pins,
            search_files,
            open_path,
            wifi_list,
            wifi_connect,
            wifi_forget_new,
            wifi_disconnect,
            set_radio,
            set_dark,
            set_option,
            desktop_items,
            desktop_open,
            desktop_reveal,
            desktop_rename,
            desktop_new_folder,
            desktop_drop,
            hide_window,
            set_taskbar_hidden,
            set_autostart,
            get_wallpaper,
            set_autohide,
            edge_shown,
            dock_covered,
            dock_rect,
            dock_hold,
            set_mac_desktop,
            tidy_desktop,
            trash,
            trash_files,
            list_wallpapers,
            set_wallpaper,
            log,
            quit
        ])
        .setup(move |app| {
            let t0 = std::time::Instant::now();
            let step = move |what: &str| {
                if cfg!(debug_assertions) {
                    eprintln!("[setup] {what} at {} ms", t0.elapsed().as_millis());
                }
            };
            step("start");
            let handle = app.handle().clone();
            let sh = app.state::<Shared>();
            let dir = sh.dir.clone();
            let (hide, dock_auto, bar_auto, mac, seeded, tray_on) = {
                let c = sh.cfg.lock().unwrap();
                apply_keys(&c);
                (c.hide_taskbar, c.dock_autohide, c.bar_autohide, c.mac_desktop, c.seeded, c.tray_icons)
            };

            if !seeded {
                shell::wait_ready(std::time::Duration::from_secs(8));
                let sh = app.state::<Shared>();
                let mut c = sh.cfg.lock().unwrap();
                c.pins = config::default_pins(&shell::index());
                c.seeded = true;
                config::save(&dir, &c);
            }

            if let Some(w) = app.get_webview_window("tour") {
                let h = hwnd_of(&w);
                win::make_overlay(h, false);
                remember(h);
                w.on_window_event(|ev| {
                    if let WindowEvent::CloseRequested { api, .. } = ev {
                        api.prevent_close();
                    }
                });
            }
            for label in ["launcher", "cc"] {
                if let Some(w) = app.get_webview_window(label) {
                    let h = hwnd_of(&w);
                    win::make_overlay(h, false);
                    remember(h);
                    let h2 = handle.clone();
                    let l2 = label.to_string();
                    w.on_window_event(move |ev| match ev {
                        WindowEvent::Focused(false) => request_hide(&h2, &l2),
                        WindowEvent::CloseRequested { api, .. } => {
                            api.prevent_close();
                            request_hide(&h2, &l2);
                        }
                        _ => {}
                    });
                }
            }
            // The Alt+Tab switcher and the volume pop-up never take the focus.
            for label in ["switcher", "osd", "peek"] {
                if let Some(w) = app.get_webview_window(label) {
                    let h = hwnd_of(&w);
                    win::make_overlay(h, true);
                    remember(h);
                    if label == "switcher" {
                        switcher::set_window(h);
                    }
                    if label == "peek" {
                        peek::set_window(h);
                    }
                    w.on_window_event(|ev| {
                        if let WindowEvent::CloseRequested { api, .. } = ev {
                            api.prevent_close();
                        }
                    });
                }
            }
            // The Panels desktop: down at the desktop, under every app.
            if let Some(w) = app.get_webview_window("desktop") {
                let h = hwnd_of(&w);
                win::make_desktop(h);
                remember(h);
                DESK.store(h, Ordering::SeqCst);
                w.on_window_event(|ev| {
                    if let WindowEvent::CloseRequested { api, .. } = ev {
                        api.prevent_close();
                    }
                });
            }
            // The main screen's bar and Dock come from the config file; other
            // screens get theirs a moment later.
            if let (Some(b), Some(d)) = (app.get_webview_window("bar"), app.get_webview_window("dock")) {
                let s = Strip {
                    bar: "bar".into(),
                    dock: "dock".into(),
                    bar_h: adopt(&b),
                    dock_h: adopt(&d),
                    mon: win::monitors()[0],
                };
                *STRIPS.lock().unwrap() = vec![s];
            }

            step("windows ready");
            if hide {
                win::hide_taskbar();
            }
            step("taskbar hidden");
            layout_all(&handle);
            step("laid out");
            edge::set_auto(bar_auto, dock_auto);
            if dock_auto {
                edge::set(&handle, "dock", false);
            }
            if bar_auto {
                edge::set(&handle, "bar", false);
            }
            for s in strips() {
                win::show_noactivate(s.bar_h, edge::visible(&s.bar, s.mon.rect()));
                win::show_noactivate(s.dock_h, edge::visible(&s.dock, s.mon.rect()));
            }
            step("shown");
            edge::start(handle.clone());
            step("edge started");
            let h3 = handle.clone();
            std::thread::spawn(move || sync_screens(&h3));

            let px = (16.0 * win::monitors()[0].scale).round() as u32;
            tray::start(handle.clone(), px, tray_on);
            let tx = sys::start(handle.clone());
            *app.state::<Shared>().sys.lock().unwrap() = Some(tx);
            host::start(handle.clone());

            if mac {
                let h2 = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let sh = h2.state::<Shared>();
                    desktop::on_start(&sh.dir, desktop_area(&h2));
                });
            }

            // First run: show the tour once everything is up.
            if !app.state::<Shared>().cfg.lock().unwrap().toured {
                let h4 = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(3000));
                    open_tour(&h4);
                });
            }

            let gs = app.global_shortcut();
            let _ = gs.register(alt_space);
            let _ = gs.register(panic_key);
            step("done");
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Panels");

    app.run(|app, ev| match ev {
        RunEvent::ExitRequested { .. } | RunEvent::Exit => cleanup(app),
        _ => {}
    });
}
