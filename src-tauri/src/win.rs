//! Thin wrappers over the Win32 calls Panels needs: listing app windows,
//! focusing them, reserving screen edges (app bars), hiding the taskbar and
//! copying a region of the screen.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{w, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_GETSTATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, DefSubclassProc, SetWindowSubclass,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::UI::WindowsAndMessaging::*;

pub type H = isize;

pub fn hwnd(h: H) -> HWND {
    HWND(h as *mut c_void)
}
pub fn hval(h: HWND) -> H {
    h.0 as H
}

fn text_of(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

pub fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(hp);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The app ID of a packaged (Store / MSIX) process, e.g. Windows Terminal.
pub fn aumid_of_pid(pid: u32) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    unsafe {
        let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let r = GetApplicationUserModelId(hp, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(hp);
        if r.is_err() || len == 0 {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let s = String::from_utf16_lossy(&buf[..n]);
        if s.is_empty() { None } else { Some(s) }
    }
}

fn cloaked(h: HWND) -> bool {
    let mut v: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4).is_ok()
            && v != 0
    }
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<HWND>);
    v.push(h);
    BOOL(1)
}

/// All top-level windows, front to back.
pub fn top_windows() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub struct RawWin {
    pub hwnd: H,
    pub title: String,
    pub pid: u32,
    pub minimized: bool,
    pub class: String,
}

/// Windows that would get a taskbar button, front to back.
pub fn app_windows(own_pid: u32) -> Vec<RawWin> {
    let mut out = Vec::new();
    for h in top_windows() {
        unsafe {
            if !IsWindowVisible(h).as_bool() {
                continue;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let appwin = ex & WS_EX_APPWINDOW.0 != 0;
            if ex & WS_EX_TOOLWINDOW.0 != 0 && !appwin {
                continue;
            }
            let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
            if !owner.is_invalid() && !appwin {
                continue;
            }
            if ex & WS_EX_NOACTIVATE.0 != 0 && !appwin {
                continue;
            }
            if cloaked(h) {
                continue;
            }
            let title = text_of(h);
            if title.is_empty() {
                continue;
            }
            let class = class_of(h);
            if matches!(
                class.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Windows.UI.Core.CoreWindow"
                    | "XamlExplorerHostIslandWindow"
            ) {
                continue;
            }
            let pid = pid_of(h);
            if pid == own_pid {
                continue;
            }
            out.push(RawWin {
                hwnd: hval(h),
                title,
                pid,
                minimized: IsIconic(h).as_bool(),
                class,
            });
        }
    }
    out
}

/// The explicit AppUserModelID a window carries, if any (UWP apps, Chrome, Electron apps...).
pub fn aumid_of(h: H) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd(h)).ok()?;
        let v = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let s = v.to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

struct ChildSearch {
    frame_pid: u32,
    found: u32,
}

unsafe extern "system" fn child_cb(h: HWND, lp: LPARAM) -> BOOL {
    let s = &mut *(lp.0 as *mut ChildSearch);
    let pid = pid_of(h);
    if pid != s.frame_pid {
        s.found = pid;
        return BOOL(0);
    }
    BOOL(1)
}

/// For UWP apps hosted in ApplicationFrameHost, the pid of the real app.
pub fn uwp_child_pid(h: H, frame_pid: u32) -> Option<u32> {
    let mut s = ChildSearch { frame_pid, found: 0 };
    unsafe {
        let _ = EnumChildWindows(Some(hwnd(h)), Some(child_cb), LPARAM(&mut s as *mut _ as isize));
    }
    if s.found != 0 {
        Some(s.found)
    } else {
        None
    }
}

// ---------------------------------------------------------------- monitors

/// A screen: rectangle in physical pixels and its scale (2.0 = 200%).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Mon {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f64,
    pub primary: bool,
    /// A pretend screen for testing (debug builds only): no reserved strips.
    pub fake: bool,
}

impl Mon {
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        (self.x, self.y, self.w, self.h)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

unsafe fn mon_info(hm: HMONITOR) -> Option<Mon> {
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(hm, &mut mi).as_bool() {
        return None;
    }
    let (mut dx, mut dy) = (96u32, 96u32);
    let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let r = mi.rcMonitor;
    Some(Mon {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
        scale: dx as f64 / 96.0,
        primary: mi.dwFlags & 1 != 0,
        fake: false,
    })
}

/// Every screen, the main one first.
pub fn monitors() -> Vec<Mon> {
    unsafe extern "system" fn cb(hm: HMONITOR, _dc: HDC, _r: *mut RECT, lp: LPARAM) -> BOOL {
        let v = &mut *(lp.0 as *mut Vec<Mon>);
        if let Some(m) = mon_info(hm) {
            v.push(m);
        }
        true.into()
    }
    let mut v: Vec<Mon> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v.sort_by_key(|m| (!m.primary, m.x, m.y));
    if v.is_empty() {
        v.push(Mon { x: 0, y: 0, w: 1920, h: 1080, scale: 1.0, primary: true, fake: false });
    }
    // Testing multi-screen code with one screen: PANELS_FAKE_SCREEN names a
    // file holding "x y w h scale"; while it exists, that's another screen.
    if cfg!(debug_assertions) {
        if let Some(t) = std::env::var("PANELS_FAKE_SCREEN").ok().and_then(|f| std::fs::read_to_string(f).ok()) {
            let n: Vec<f64> = t.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if n.len() == 5 {
                v.push(Mon { x: n[0] as i32, y: n[1] as i32, w: n[2] as i32, h: n[3] as i32, scale: n[4], primary: false, fake: true });
            }
        }
    }
    v
}

pub fn monitor_of(h: H) -> Mon {
    unsafe { mon_info(MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST)) }.unwrap_or_else(|| monitors()[0])
}

pub fn monitor_at_cursor() -> Mon {
    unsafe {
        let mut p = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut p);
        mon_info(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST))
    }
    .unwrap_or_else(|| monitors()[0])
}

pub fn foreground() -> H {
    unsafe { hval(GetForegroundWindow()) }
}

pub fn window_rect(h: H) -> (i32, i32, i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(h), &mut r);
    }
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

pub fn is_visible(h: H) -> bool {
    unsafe { IsWindowVisible(hwnd(h)).as_bool() }
}

/// What you see of a window: its rectangle without the invisible borders
/// Windows adds around it for resizing.
pub fn frame_rect(h: H) -> (i32, i32, i32, i32) {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if !ok || r.right <= r.left {
        return window_rect(h);
    }
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

/// Where the app windows you can see are, front to back, as their frames.
/// Stops at the desktop (Win+D lifts it over everything). Leaves out Panels'
/// own windows, the shell's (taskbar, Start, Alt+Tab), tool palettes, menus,
/// click-through overlays, and anything hidden, minimised, cloaked or of no size.
pub fn open_frames(own_pid: u32, desk: H) -> Vec<(i32, i32, i32, i32)> {
    let host = desktop_host();
    let mut out = Vec::new();
    for h in top_windows() {
        let v = hval(h);
        if v == host || (desk != 0 && v == desk && is_visible(desk)) {
            break;
        }
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                continue;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TRANSPARENT.0 != 0 {
                continue;
            }
            if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
                continue;
            }
        }
        if pid_of(h) == own_pid || cloaked(h) {
            continue;
        }
        let class = class_of(h);
        if matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "MultitaskingViewFrame"
                | "ForegroundStaging"
        ) || class.starts_with("XamlExplorerHostIslandWindow")
        {
            continue;
        }
        let f = frame_rect(v);
        if f.2 < 2 || f.3 < 2 {
            continue;
        }
        out.push(f);
    }
    out
}

/// The pointer is on screen and free to roam. A game hides it or keeps it
/// inside its own window; then the Dock shouldn't come up under it.
pub fn pointer_free() -> bool {
    unsafe {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        let showing = GetCursorInfo(&mut ci).is_err() || ci.flags.0 & CURSOR_SHOWING.0 != 0;
        let mut clip = RECT::default();
        let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (vw, vh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let free = GetClipCursor(&mut clip).is_err()
            || (clip.left <= vx && clip.top <= vy && clip.right >= vx + vw && clip.bottom >= vy + vh);
        showing && free
    }
}

// ---------------------------------------------------------------- the desktop layer

/// The shell window that holds the desktop icons: Progman, or a WorkerW.
pub fn desktop_host() -> H {
    unsafe {
        let has_view =
            |w: HWND| FindWindowExW(Some(w), None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok();
        let pm = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
        if !pm.is_invalid() && has_view(pm) {
            return hval(pm);
        }
        let mut after: Option<HWND> = None;
        while let Ok(x) = FindWindowExW(None, after, w!("WorkerW"), PCWSTR::null()) {
            if x.is_invalid() {
                break;
            }
            if has_view(x) {
                return hval(x);
            }
            after = Some(x);
        }
        hval(pm)
    }
}

/// Where the Panels desktop belongs in the stack of windows: straight above the
/// shell's desktop, under every app. None when it is already there.
fn desk_after(me: HWND) -> Option<HWND> {
    unsafe {
        let host = hwnd(desktop_host());
        if host.is_invalid() {
            return None;
        }
        let prev = GetWindow(host, GW_HWNDPREV).unwrap_or_default();
        if prev == me {
            return None;
        }
        // Never slot in under an always-on-top window: that would make us one.
        let topmost = !prev.is_invalid() && GetWindowLongPtrW(prev, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0;
        if prev.is_invalid() || topmost {
            Some(HWND_TOP)
        } else {
            Some(prev)
        }
    }
}

/// Keeps the Panels desktop down at the desktop when Windows tries to lift it
/// (clicking it activates it, and activation brings a window to the front).
///
/// It also gives the focus back to the shell's desktop when Windows hands it
/// to the Panels desktop by itself (not by a click): after Show desktop (Win+D)
/// has minimised everything, Windows picks the next window in line. Explorer
/// only undoes Show desktop while its own desktop has the focus, so keeping it
/// would stop the second Win+D bringing your windows back.
unsafe extern "system" fn desk_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg == WM_ACTIVATE && wp.0 & 0xFFFF == WA_ACTIVE as usize {
        let _ = PostMessageW(Some(h), DESK_PASS_FOCUS, WPARAM(0), LPARAM(0));
    }
    if msg == DESK_PASS_FOCUS {
        if GetForegroundWindow() == h {
            focus_shell_desktop();
        }
        return LRESULT(0);
    }
    if msg == WM_WINDOWPOSCHANGING && lp.0 != 0 {
        let pos = &mut *(lp.0 as *mut WINDOWPOS);
        if pos.flags & SWP_NOZORDER != SWP_NOZORDER {
            match desk_after(h) {
                Some(a) => pos.hwndInsertAfter = a,
                None => pos.flags |= SWP_NOZORDER,
            }
        }
    }
    DefSubclassProc(h, msg, wp, lp)
}

const DESK_PASS_FOCUS: u32 = WM_APP + 0x52;

/// Give the focus to the shell's own desktop window.
pub fn focus_shell_desktop() {
    let host = desktop_host();
    if host != 0 {
        unsafe {
            let _ = SetForegroundWindow(hwnd(host));
        }
    }
}

/// Make the shell's desktop the owner of the Panels desktop. An owned window
/// always sits on top of its owner and moves with it, so when Show desktop
/// (Win+D) lifts the shell's desktop, ours comes along without Panels touching
/// the window order (moving windows then would end Show desktop for real, and
/// Win+D could no longer bring your windows back). Explorer restarting just
/// leaves it without an owner until this runs again.
fn own_by_desktop(hw: HWND) {
    unsafe {
        let host = desktop_host();
        if host != 0 && GetWindowLongPtrW(hw, GWLP_HWNDPARENT) != host {
            SetWindowLongPtrW(hw, GWLP_HWNDPARENT, host);
        }
    }
}

/// Turn a window into the Panels desktop. Call it on the window's own thread.
pub fn make_desktop(h: H) {
    unsafe {
        let hw = hwnd(h);
        let ex = GetWindowLongPtrW(hw, GWL_EXSTYLE);
        let nex = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize | WS_EX_TOPMOST.0 as isize);
        SetWindowLongPtrW(hw, GWL_EXSTYLE, nex);
        let pref: u32 = DWMWCP_DONOTROUND.0 as u32;
        let _ = DwmSetWindowAttribute(hw, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const c_void, 4);
        let off: i32 = 1;
        let _ = DwmSetWindowAttribute(hw, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const c_void, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(hw, DWMWA_BORDER_COLOR, &none as *const _ as *const c_void, 4);
        let _ = SetWindowSubclass(hw, Some(desk_proc), 0x6c67, 0);
        own_by_desktop(hw);
        let _ = SetWindowPos(hw, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

/// Size the Panels desktop to a screen, down at the desktop.
pub fn place_desktop(h: H, x: i32, y: i32, w: i32, hh: i32) {
    unsafe {
        let hw = hwnd(h);
        match desk_after(hw) {
            Some(a) => {
                let _ = SetWindowPos(hw, Some(a), x, y, w, hh, SWP_NOACTIVATE);
            }
            None => {
                let _ = SetWindowPos(hw, None, x, y, w, hh, SWP_NOACTIVATE | SWP_NOZORDER);
            }
        }
    }
}

/// Keep the Panels desktop owned by the shell's desktop (Explorer may have
/// restarted) and sitting straight on top of it.
pub fn keep_desktop_down(h: H) {
    unsafe {
        let hw = hwnd(h);
        own_by_desktop(hw);
        if let Some(a) = desk_after(hw) {
            let _ = SetWindowPos(hw, Some(a), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// True when the window covers the whole monitor (a game or a fullscreen video).
/// The work area (left, top, right, bottom) of the screen at this point: the
/// part maximised apps get.
pub fn work_area_at(x: i32, y: i32) -> (i32, i32, i32, i32) {
    unsafe {
        let hm = MonitorFromPoint(windows::Win32::Foundation::POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        let r = mi.rcWork;
        (r.left, r.top, r.right, r.bottom)
    }
}

/// A screen's work area changed from `old` to `new` (the bar and Dock started
/// or stopped keeping their room). Windows leaves apps that already filled the
/// old area at their old size, so resize them to the new one, keeping each
/// window's own border overhang: maximised apps on every side (they stay
/// maximised), full-height ones (snapped to a side) at the top and bottom.
pub fn refit_windows(own_pid: u32, mon: (i32, i32, i32, i32), old: (i32, i32, i32, i32), new: (i32, i32, i32, i32)) {
    if old == new {
        return;
    }
    let near = |d: i32| (0..=48).contains(&d);
    for w in app_windows(own_pid) {
        let h = hwnd(w.hwnd);
        if w.minimized {
            continue;
        }
        let zoomed = unsafe { IsZoomed(h) }.as_bool();
        let (x, y, ww, hh) = window_rect(w.hwnd);
        let (cx, cy) = (x + ww / 2, y + hh / 2);
        if cx < mon.0 || cx >= mon.0 + mon.2 || cy < mon.1 || cy >= mon.1 + mon.3 {
            continue;
        }
        // How far it reaches past the old area on each side (its frame).
        let over = (old.0 - x, old.1 - y, x + ww - old.2, y + hh - old.3);
        let (l, t, r, b) = if zoomed && near(over.0) && near(over.1) && near(over.2) && near(over.3) {
            (new.0 - over.0, new.1 - over.1, new.2 + over.2, new.3 + over.3)
        } else if !zoomed && near(over.1) && near(over.3) {
            (x, new.1 - over.1, x + ww, new.3 + over.3)
        } else {
            continue;
        };
        unsafe {
            let _ = SetWindowPos(h, None, l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}

/// A plain maximised window doesn't count, even when nothing is reserved.
pub fn covers_monitor(h: H, mon: (i32, i32, i32, i32)) -> bool {
    if h == 0 {
        return false;
    }
    let class = class_of(hwnd(h));
    if class == "Progman" || class == "WorkerW" || class.is_empty() {
        return false;
    }
    unsafe {
        let style = GetWindowLongPtrW(hwnd(h), GWL_STYLE) as u32;
        if IsZoomed(hwnd(h)).as_bool() && style & WS_CAPTION.0 == WS_CAPTION.0 {
            return false;
        }
    }
    let (x, y, w, hh) = window_rect(h);
    x <= mon.0 && y <= mon.1 && x + w >= mon.0 + mon.2 && y + hh >= mon.1 + mon.3
}

pub fn activate(h: H) {
    unsafe {
        let hw = hwnd(h);
        if IsIconic(hw).as_bool() {
            let _ = ShowWindow(hw, SW_RESTORE);
        }
        if SetForegroundWindow(hw).as_bool() && GetForegroundWindow() == hw {
            return;
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        if fg_thread != 0 && fg_thread != me {
            let _ = AttachThreadInput(me, fg_thread, true);
            let _ = SetForegroundWindow(hw);
            let _ = BringWindowToTop(hw);
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        if GetForegroundWindow() != hw {
            SwitchToThisWindow(hw, true);
        }
    }
}

pub fn minimize(h: H) {
    unsafe {
        let _ = ShowWindow(hwnd(h), SW_MINIMIZE);
    }
}

pub fn close(h: H) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Make one of our windows behave like part of the desktop: no Alt+Tab entry,
/// no DWM rounding/border/animation, and (for the bar and dock) never takes focus.
pub fn make_overlay(h: H, noactivate: bool) {
    unsafe {
        let hw = hwnd(h);
        let ex = GetWindowLongPtrW(hw, GWL_EXSTYLE);
        let mut nex = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        if noactivate {
            nex |= WS_EX_NOACTIVATE.0 as isize;
        }
        SetWindowLongPtrW(hw, GWL_EXSTYLE, nex);
        let pref: u32 = DWMWCP_DONOTROUND.0 as u32;
        let _ = DwmSetWindowAttribute(hw, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const c_void, 4);
        let off: i32 = 1;
        let _ = DwmSetWindowAttribute(hw, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const c_void, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(hw, DWMWA_BORDER_COLOR, &none as *const _ as *const c_void, 4);
        let _ = SetWindowPos(
            hw,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Move/resize without activating, and keep it above normal windows.
pub fn place(h: H, x: i32, y: i32, w: i32, hh: i32) {
    unsafe {
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), x, y, w, hh, SWP_NOACTIVATE);
    }
}

pub fn show_noactivate(h: H, show: bool) {
    unsafe {
        if show {
            not_an_app(h);
        }
        let _ = ShowWindow(hwnd(h), if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

/// Make sure Windows doesn't take a Panels strip for an app window (the
/// webview library marks its windows as apps, and may do so again). An app
/// window appearing while Show desktop (Win+D) is still minimising things
/// stops the next Win+D bringing them back, and Windows may hand it the focus.
fn not_an_app(h: H) {
    unsafe {
        let hw = hwnd(h);
        let ex = GetWindowLongPtrW(hw, GWL_EXSTYLE);
        if ex & WS_EX_APPWINDOW.0 as isize != 0 {
            SetWindowLongPtrW(hw, GWL_EXSTYLE, ex & !(WS_EX_APPWINDOW.0 as isize));
        }
    }
}

const APPBAR_MSG: u32 = WM_APP + 0x51;

fn abd(h: H) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd(h),
        uCallbackMessage: APPBAR_MSG,
        ..Default::default()
    }
}

/// Reserve a strip of the screen edge so maximised windows stop short of it.
/// `rc` is x, y, w, h in physical pixels. Returns the strip Windows granted.
pub fn appbar(h: H, edge: u32, rc: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    unsafe {
        let mut d = abd(h);
        SHAppBarMessage(ABM_NEW, &mut d);
        d.uEdge = edge;
        d.rc = RECT { left: rc.0, top: rc.1, right: rc.0 + rc.2, bottom: rc.1 + rc.3 };
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        if edge == ABE_TOP {
            d.rc.bottom = d.rc.top + rc.3;
        } else {
            d.rc.top = d.rc.bottom - rc.3;
        }
        SHAppBarMessage(ABM_SETPOS, &mut d);
        let got = (d.rc.left, d.rc.top, d.rc.right - d.rc.left, d.rc.bottom - d.rc.top);
        // Explorer may grant nothing (it does while its own taskbar is set
        // to hide); the strip still goes where it was asked for.
        if got.2 <= 0 || got.3 != rc.3 {
            rc
        } else {
            got
        }
    }
}

/// Work areas Panels set itself: each screen (x, y, w, h) and the area it
/// wants there (left, top, right, bottom).
static WORK: Mutex<Vec<((i32, i32, i32, i32), (i32, i32, i32, i32))>> = Mutex::new(Vec::new());

fn set_work_area(r: (i32, i32, i32, i32)) {
    let mut rc = RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
}

/// Forget the screens (they are about to be laid out again).
pub fn clear_work_areas() {
    WORK.lock().unwrap().clear();
}

/// Make a screen's work area (the part maximised apps get) `want`. While its
/// taskbar is set to hide, Explorer grants other strips no room, so a
/// reserved bar and Dock wouldn't keep apps out from under them; Panels sets
/// the area itself instead. Only while the Windows taskbar is hidden: with it
/// showing, Explorer looks after the area as usual.
pub fn ensure_work_area(mon: (i32, i32, i32, i32), want: (i32, i32, i32, i32)) {
    if !TASKBAR_HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    {
        let mut w = WORK.lock().unwrap();
        w.retain(|(m, _)| *m != mon);
        w.push((mon, want));
    }
    if work_area_at(mon.0 + mon.2 / 2, mon.1 + mon.3 / 2) != want {
        set_work_area(want);
    }
}

/// Explorer puts its own idea of the work area back now and then (a setting
/// changes, a screen wakes up); put Panels' back.
pub fn enforce_work_areas() {
    if !TASKBAR_HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    let list = WORK.lock().unwrap().clone();
    for (mon, want) in list {
        let now = work_area_at(mon.0 + mon.2 / 2, mon.1 + mon.3 / 2);
        if now != want {
            set_work_area(want);
            // Apps maximised meanwhile took Explorer's area; fit them again.
            refit_windows(std::process::id(), mon, now, want);
        }
    }
}

/// Quitting: every screen gets its whole area back (Explorer then makes room
/// for its own taskbar again).
pub fn release_work_areas() {
    // Also called from the panic hook, so a poisoned lock is still read.
    let list: Vec<_> = WORK.lock().unwrap_or_else(|p| p.into_inner()).drain(..).collect();
    for (mon, _) in list {
        set_work_area((mon.0, mon.1, mon.0 + mon.2, mon.1 + mon.3));
    }
}

pub fn appbar_remove(h: H) {
    unsafe {
        let mut d = abd(h);
        SHAppBarMessage(ABM_REMOVE, &mut d);
    }
}

// ---------------------------------------------------------------- taskbar

static TASKBAR_HIDDEN: AtomicBool = AtomicBool::new(false);
static TASKBAR_ORIG: AtomicU32 = AtomicU32::new(u32::MAX);
static STATE_FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn set_state_file(p: PathBuf) {
    let _ = STATE_FILE.set(p);
}

/// Explorer's taskbar. (Panels has a hidden window of the same name for the
/// tray icons, so this skips our own.)
pub fn tray() -> Option<HWND> {
    let me = std::process::id();
    top_windows().into_iter().find(|&h| class_of(h) == "Shell_TrayWnd" && pid_of(h) != me)
}

fn secondary_trays() -> Vec<HWND> {
    let mut v = Vec::new();
    for h in top_windows() {
        if class_of(h) == "Shell_SecondaryTrayWnd" {
            v.push(h);
        }
    }
    v
}

fn tray_state() -> u32 {
    let Some(t) = tray() else { return ABS_ALWAYSONTOP };
    let mut d = abd(hval(t));
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 }
}

fn set_tray_state(state: u32) {
    let Some(t) = tray() else { return };
    let mut d = abd(hval(t));
    d.lParam = LPARAM(state as isize);
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut d);
    }
}

pub fn taskbar_hidden() -> bool {
    TASKBAR_HIDDEN.load(Ordering::SeqCst)
}

/// Hide the Windows taskbar on the main screen. The original setting is kept in a
/// small file so a crash can never leave the taskbar lost for good.
pub fn hide_taskbar() {
    let saved = STATE_FILE
        .get()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<u32>().ok());
    let orig = saved.unwrap_or_else(tray_state);
    TASKBAR_ORIG.store(orig, Ordering::SeqCst);
    if let Some(p) = STATE_FILE.get() {
        let _ = std::fs::write(p, orig.to_string());
    }
    set_tray_state(ABS_AUTOHIDE | (orig & ABS_ALWAYSONTOP));
    TASKBAR_HIDDEN.store(true, Ordering::SeqCst);
    enforce_taskbar();
}

/// Called often: Explorer likes to show the taskbars again (Start menu,
/// restarts, a screen being plugged in). Every screen's taskbar is hidden.
pub fn enforce_taskbar() {
    if !TASKBAR_HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    for t in tray().into_iter().chain(secondary_trays()) {
        unsafe {
            if IsWindowVisible(t).as_bool() {
                let _ = ShowWindow(t, SW_HIDE);
            }
        }
    }
}

/// Explorer drops the auto-hide setting when screens change; put it back so
/// the hidden taskbars don't keep their strip of the screen.
pub fn enforce_taskbar_state() {
    if !TASKBAR_HIDDEN.load(Ordering::SeqCst) {
        return;
    }
    if tray_state() & ABS_AUTOHIDE == 0 {
        let orig = TASKBAR_ORIG.load(Ordering::SeqCst);
        let orig = if orig == u32::MAX { ABS_ALWAYSONTOP } else { orig };
        set_tray_state(ABS_AUTOHIDE | (orig & ABS_ALWAYSONTOP));
    }
}

/// Re-apply after Explorer restarts (it forgets nothing but visibility).
pub fn reapply_taskbar() {
    if TASKBAR_HIDDEN.load(Ordering::SeqCst) {
        let orig = TASKBAR_ORIG.load(Ordering::SeqCst);
        let orig = if orig == u32::MAX { ABS_ALWAYSONTOP } else { orig };
        set_tray_state(ABS_AUTOHIDE | (orig & ABS_ALWAYSONTOP));
        enforce_taskbar();
    }
}

/// Put the taskbar back exactly as it was. Safe to call more than once.
pub fn restore_taskbar() {
    let was_hidden = TASKBAR_HIDDEN.swap(false, Ordering::SeqCst);
    let mut orig = TASKBAR_ORIG.load(Ordering::SeqCst);
    if orig == u32::MAX {
        if let Some(s) = STATE_FILE.get().and_then(|p| std::fs::read_to_string(p).ok()) {
            orig = s.trim().parse().unwrap_or(ABS_ALWAYSONTOP);
        }
    }
    if was_hidden || orig != u32::MAX {
        set_tray_state(if orig == u32::MAX { ABS_ALWAYSONTOP } else { orig });
        if let Some(t) = tray() {
            unsafe {
                let _ = ShowWindow(t, SW_SHOW);
            }
        }
        for t in secondary_trays() {
            unsafe {
                let _ = ShowWindow(t, SW_SHOW);
            }
        }
    }
    if let Some(p) = STATE_FILE.get() {
        let _ = std::fs::remove_file(p);
    }
}

/// Recovery path: show the taskbar and turn auto-hide off unless the saved
/// state says the user had it on before Panels.
pub fn force_restore_taskbar() {
    let saved = STATE_FILE
        .get()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(ABS_ALWAYSONTOP);
    TASKBAR_ORIG.store(saved, Ordering::SeqCst);
    TASKBAR_HIDDEN.store(true, Ordering::SeqCst);
    restore_taskbar();
}

// ---------------------------------------------------------------- capture

/// Copy a screen region as RGBA (top row first).
pub fn capture(x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    let mut buf = vec![0u8; (w.max(1) * h.max(1) * 4) as usize];
    unsafe {
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let bmp = CreateCompatibleBitmap(sdc, w, h);
        let old = SelectObject(mdc, bmp.into());
        let _ = BitBlt(mdc, 0, 0, w, h, Some(sdc), x, y, SRCCOPY);
        SelectObject(mdc, old);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        GetDIBits(mdc, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
    }
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    buf
}

// ---------------------------------------------------------------- wallpaper & registry

pub fn reg_string(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let n = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
}

pub fn wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let s = String::from_utf16_lossy(&buf[..n]);
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub fn reg_set_string(key: PCWSTR, name: PCWSTR, value: &str) -> bool {
    let val: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_SZ.0,
            Some(val.as_ptr() as *const c_void),
            (val.len() * 2) as u32,
        )
        .is_ok()
    }
}

/// Set the desktop picture, filling the screen.
pub fn set_wallpaper(path: &str) -> bool {
    reg_set_string(w!("Control Panel\\Desktop"), w!("WallpaperStyle"), "10");
    reg_set_string(w!("Control Panel\\Desktop"), w!("TileWallpaper"), "0");
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_ptr() as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .is_ok()
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

// ---------------------------------------------------------------- account and theme

/// The name Windows shows for you (falls back to the sign-in name).
pub fn user_name() -> String {
    use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut n) };
    let s = if ok { String::from_utf16_lossy(&buf[..n as usize]).trim().to_string() } else { String::new() };
    if s.is_empty() {
        std::env::var("USERNAME").unwrap_or_default()
    } else {
        s
    }
}

const THEME_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn reg_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            windows::Win32::System::Registry::RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

/// Windows' apps are in dark mode.
pub fn dark_mode() -> bool {
    reg_dword(THEME_KEY, w!("AppsUseLightTheme")) == Some(0)
}

/// Dark or light mode for Windows and its apps, like the switch in Settings.
pub fn set_dark_mode(dark: bool) {
    let v: u32 = if dark { 0 } else { 1 };
    unsafe {
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                THEME_KEY,
                name,
                windows::Win32::System::Registry::REG_DWORD.0,
                Some(&v as *const u32 as *const c_void),
                4,
            );
        }
        let msg: Vec<u16> = "ImmersiveColorSet".encode_utf16().chain(Some(0)).collect();
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(msg.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
}

/// Panels used to be called Glass: move its "start with Windows" entry over.
pub fn migrate_autostart() {
    if cfg!(debug_assertions) {
        return;
    }
    if reg_string(RUN_KEY, w!("Glass")).is_some() {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Glass"));
        }
        set_autostart(true);
    }
}

pub fn autostart_enabled() -> bool {
    reg_string(RUN_KEY, w!("Panels")).is_some()
}

pub fn set_autostart(on: bool) -> bool {
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else { return false };
            let val: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain(Some(0)).collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                w!("Panels"),
                REG_SZ.0,
                Some(val.as_ptr() as *const c_void),
                (val.len() * 2) as u32,
            )
            .is_ok()
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Panels"));
            true
        }
    }
}

