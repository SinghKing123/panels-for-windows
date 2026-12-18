//! The system tray: the little icons apps keep by the clock (Discord, Steam,
//! OneDrive...), shown in the top bar.
//!
//! Apps hand their icons to whichever window called "Shell_TrayWnd" Windows
//! finds first, normally Explorer's taskbar. Panels makes a hidden window of
//! that name in front of Explorer's, so the icons come to Panels; every
//! message is then passed on to Explorer unchanged, so Explorer's own
//! (hidden) tray stays complete and nothing is lost when Panels quits.
//! Clicking an icon in the bar sends the app the same mouse messages
//! Explorer would.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::win;

/// Marks the data the shell sends with a tray message.
const SIG: u32 = 0x3475_3423;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 0x01;
/// What a click is called once an app has asked for the newer tray behaviour.
const NIN_SELECT: u32 = WM_USER;

/// NOTIFYICONDATAW as it travels between processes: handles are 32 bits wide
/// whatever the app's own bitness.
#[repr(C)]
#[derive(Clone, Copy)]
struct Nid32 {
    cb_size: u32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TrayData {
    sig: u32,
    msg: u32,
    nid: Nid32,
}

/// Offset of `guid` inside Nid32: older, smaller structs end before it.
const GUID_END: u32 = 4 * 6 + 256 + 8 + 512 + 4 + 128 + 4 + 16;

struct Icon {
    id: String,
    hwnd: isize,
    uid: u32,
    callback: u32,
    version: u32,
    tip: String,
    png: Vec<u8>,
    ver: u32,
    hidden: bool,
    pid: u32,
}

/// What the bar gets for each icon.
#[derive(Serialize, Clone, PartialEq)]
pub struct TrayOut {
    pub id: String,
    pub tip: String,
    pub v: u32,
}

static ICONS: Mutex<Vec<Icon>> = Mutex::new(Vec::new());
static DIRTY: AtomicBool = AtomicBool::new(false);
static VER: AtomicU32 = AtomicU32::new(0);
static OURS: AtomicIsize = AtomicIsize::new(0);
static EXPLORER: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// When Panels last told every app the taskbar had been created (ms since start).
static ANNOUNCED: AtomicU64 = AtomicU64::new(0);
/// Explorer restarted: tell the apps again once our window is back in front.
static REANNOUNCE: AtomicBool = AtomicBool::new(false);
static ICON_PX: AtomicU32 = AtomicU32::new(32);
static T0: OnceLock<Instant> = OnceLock::new();

fn now_ms() -> u64 {
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// True for a few seconds after Panels itself sent "TaskbarCreated", so the
/// rest of Panels doesn't take it for Explorer restarting.
pub fn just_announced() -> bool {
    let a = ANNOUNCED.load(Ordering::SeqCst);
    a != 0 && now_ms().saturating_sub(a) < 4000
}

pub fn list() -> Vec<TrayOut> {
    ICONS
        .lock()
        .unwrap()
        .iter()
        .filter(|i| !i.hidden && !i.png.is_empty())
        .map(|i| TrayOut { id: i.id.clone(), tip: i.tip.clone(), v: i.ver })
        .collect()
}

pub fn png(id: &str) -> Option<Vec<u8>> {
    ICONS.lock().unwrap().iter().find(|i| i.id == id).map(|i| i.png.clone())
}

/// Start Panels' tray: the bars hear about icons from here on, and if `on`
/// (the "App icons in the top bar" setting) the icons start coming to Panels.
pub fn start(app: AppHandle, icon_px: u32, on: bool) {
    let _ = T0.set(Instant::now());
    ICON_PX.store(icon_px.clamp(16, 64), Ordering::SeqCst);
    // Tell the bars about changes, a few times a second at most. Kept off the
    // tray thread so a busy page can never hold up an app talking to the tray.
    std::thread::Builder::new()
        .name("panels-tray-notify".into())
        .spawn(move || {
            let mut last: Vec<TrayOut> = Vec::new();
            loop {
                std::thread::sleep(Duration::from_millis(180));
                if DIRTY.swap(false, Ordering::SeqCst) {
                    let l = list();
                    if l != last {
                        let _ = app.emit("panels:tray", &l);
                        last = l;
                    }
                }
            }
        })
        .expect("tray notify thread");
    if on {
        enable();
    }
}

/// Start taking the icons (if not already).
pub fn enable() {
    if OURS.load(Ordering::SeqCst) != 0 {
        return;
    }
    let _ = std::thread::Builder::new().name("panels-tray".into()).spawn(|| unsafe { run() });
}

/// Stop taking tray icons: our window goes, so apps talk to Explorer again
/// (it has every icon, since we passed them all on).
pub fn stop() {
    let h = OURS.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(win::hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    ICONS.lock().unwrap().clear();
    DIRTY.store(true, Ordering::SeqCst);
}

unsafe fn run() {
    let Ok(hinst) = GetModuleHandleW(None) else { return };
    let class = w!("Shell_TrayWnd");
    let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
    RegisterClassW(&wc);
    TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::SeqCst);
    // Same place and size as Explorer's taskbar, for apps that look at it.
    let mut r = RECT::default();
    if let Some(t) = win::tray() {
        let _ = GetWindowRect(t, &mut r);
        EXPLORER.store(win::hval(t), Ordering::SeqCst);
    }
    let Ok(h) = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        class,
        w!(""),
        WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        r.left,
        r.top,
        (r.right - r.left).max(1),
        (r.bottom - r.top).max(1),
        None,
        None,
        Some(hinst.into()),
        None,
    ) else {
        return;
    };
    OURS.store(win::hval(h), Ordering::SeqCst);
    // Apps running at a lower integrity level may talk to the tray too.
    let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
    let _ = ChangeWindowMessageFilterEx(h, TASKBAR_CREATED.load(Ordering::SeqCst), MSGFLT_ALLOW, None);
    to_front(h);
    SetTimer(Some(h), 1, 2000, None);
    announce();

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// Keep our window in front of Explorer's, so apps find it first.
unsafe fn to_front(h: HWND) {
    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
}

/// Ask every app to hand over its tray icons again (what Explorer does when it
/// starts). They come to us, and we pass them on to Explorer.
unsafe fn announce() {
    ANNOUNCED.store(now_ms().max(1), Ordering::SeqCst);
    let m = TASKBAR_CREATED.load(Ordering::SeqCst);
    if m != 0 {
        let _ = SendNotifyMessageW(HWND_BROADCAST, m, WPARAM(0), LPARAM(0));
    }
}

fn explorer_tray() -> Option<HWND> {
    let h = EXPLORER.load(Ordering::SeqCst);
    unsafe {
        if h != 0 && IsWindow(Some(win::hwnd(h))).as_bool() && win::class_of(win::hwnd(h)) == "Shell_TrayWnd" {
            return Some(win::hwnd(h));
        }
    }
    let t = win::tray()?;
    EXPLORER.store(win::hval(t), Ordering::SeqCst);
    Some(t)
}

/// Pass a message on to Explorer's taskbar and hand back its answer.
unsafe fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(t) = explorer_tray() else { return LRESULT(0) };
    if msg == WM_COPYDATA || InSendMessage().as_bool() {
        let mut out = 0usize;
        let r = SendMessageTimeoutW(t, msg, wp, lp, SMTO_ABORTIFHUNG, 4000, Some(&mut out));
        if r.0 == 0 {
            return LRESULT(0);
        }
        LRESULT(out as isize)
    } else {
        let _ = PostMessageW(Some(t), msg, wp, lp);
        LRESULT(0)
    }
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let tc = TASKBAR_CREATED.load(Ordering::SeqCst);
    if tc != 0 && msg == tc {
        // Explorer started again (not our own announcement): its taskbar may
        // now be in front of ours. Sort it out on the next tick.
        if !just_announced() {
            REANNOUNCE.store(true, Ordering::SeqCst);
        }
        return LRESULT(0);
    }
    match msg {
        WM_COPYDATA if lp.0 != 0 => {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            let passed = forward(msg, wp, lp);
            if cds.dwData == 1 && !cds.lpData.is_null() && cds.cbData >= 8 {
                return LRESULT(handle(cds) as isize);
            }
            passed
        }
        WM_TIMER => {
            tick(h);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        // Commands some programs send "the taskbar" go to Explorer's.
        WM_COMMAND => forward(msg, wp, lp),
        m if (WM_USER..0xC000).contains(&m) => forward(msg, wp, lp),
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Every two seconds: drop icons whose app has gone, stay in front of
/// Explorer's taskbar, and after an Explorer restart ask for the icons again.
unsafe fn tick(h: HWND) {
    {
        let mut icons = ICONS.lock().unwrap();
        let before = icons.len();
        icons.retain(|i| IsWindow(Some(win::hwnd(i.hwnd))).as_bool());
        if icons.len() != before {
            DIRTY.store(true, Ordering::SeqCst);
        }
    }
    let first = FindWindowW(w!("Shell_TrayWnd"), windows::core::PCWSTR::null()).unwrap_or_default();
    if first != h {
        to_front(h);
    }
    let old = EXPLORER.load(Ordering::SeqCst);
    let restarted = REANNOUNCE.swap(false, Ordering::SeqCst)
        || (old != 0 && !IsWindow(Some(win::hwnd(old))).as_bool());
    if restarted {
        EXPLORER.store(0, Ordering::SeqCst);
        let _ = explorer_tray();
        to_front(h);
        announce();
    }
}

fn wstr(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// One tray message from an app. Returns what Shell_NotifyIcon returns.
unsafe fn handle(cds: &COPYDATASTRUCT) -> bool {
    // Copy what was sent into a full-size struct: older apps send less.
    let mut d: TrayData = std::mem::zeroed();
    let n = (cds.cbData as usize).min(std::mem::size_of::<TrayData>());
    std::ptr::copy_nonoverlapping(cds.lpData as *const u8, &mut d as *mut _ as *mut u8, n);
    if d.sig != SIG {
        return false;
    }
    let nid = d.nid;
    let has_guid = nid.flags & NIF_GUID != 0 && nid.cb_size >= GUID_END && nid.guid != [0u8; 16];
    let hwnd = nid.hwnd as i32 as isize;
    let id = if has_guid {
        nid.guid.iter().map(|b| format!("{b:02x}")).collect::<String>()
    } else {
        format!("h{hwnd:x}u{}", nid.uid)
    };
    let mut icons = ICONS.lock().unwrap();
    let pos = icons.iter().position(|i| i.id == id);
    match d.msg {
        NIM_ADD | NIM_MODIFY => {
            let i = match pos {
                Some(p) => p,
                None => {
                    // A modify for an icon we never saw (it was added before
                    // Panels started) counts as an add if it has enough to show.
                    if d.msg == NIM_MODIFY && nid.flags & NIF_ICON == 0 {
                        return false;
                    }
                    icons.push(Icon {
                        id: id.clone(),
                        hwnd,
                        uid: nid.uid,
                        callback: 0,
                        version: 0,
                        tip: String::new(),
                        png: Vec::new(),
                        ver: 0,
                        hidden: false,
                        pid: win::pid_of(win::hwnd(hwnd)),
                    });
                    icons.len() - 1
                }
            };
            let ic = &mut icons[i];
            ic.hwnd = hwnd;
            ic.uid = nid.uid;
            if nid.flags & NIF_MESSAGE != 0 {
                ic.callback = nid.callback;
            }
            if nid.flags & NIF_TIP != 0 {
                ic.tip = wstr(&nid.tip);
            }
            if nid.flags & NIF_STATE != 0 {
                let mask = nid.state_mask & NIS_HIDDEN;
                ic.hidden = (ic.hidden && mask == 0) || (nid.state & mask != 0);
            }
            if nid.flags & NIF_ICON != 0 && nid.hicon != 0 {
                let hi = HICON(nid.hicon as i32 as isize as *mut c_void);
                if let Some(p) = icon_png(hi, ICON_PX.load(Ordering::SeqCst) as i32) {
                    if p != ic.png {
                        ic.png = p;
                        ic.ver = VER.fetch_add(1, Ordering::SeqCst) + 1;
                    }
                }
            }
            DIRTY.store(true, Ordering::SeqCst);
            true
        }
        NIM_DELETE => {
            if let Some(p) = pos {
                icons.remove(p);
                DIRTY.store(true, Ordering::SeqCst);
            }
            true
        }
        NIM_SETVERSION => {
            if let Some(p) = pos {
                icons[p].version = nid.version;
            }
            true
        }
        _ => true,
    }
}

/// Draw an icon onto black and onto white: the difference gives its
/// transparency, which works for every kind of icon.
unsafe fn icon_png(hi: HICON, size: i32) -> Option<Vec<u8>> {
    let dc = CreateCompatibleDC(None);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let Ok(hb) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(dc);
        return None;
    };
    let old = SelectObject(dc, hb.into());
    let n = (size * size * 4) as usize;
    let buf = std::slice::from_raw_parts_mut(bits as *mut u8, n);
    buf.fill(0);
    let ok1 = DrawIconEx(dc, 0, 0, hi, size, size, 0, None, DI_NORMAL).is_ok();
    let _ = GdiFlush();
    let black = buf.to_vec();
    buf.fill(255);
    let ok2 = DrawIconEx(dc, 0, 0, hi, size, size, 0, None, DI_NORMAL).is_ok();
    let _ = GdiFlush();
    let white = buf.to_vec();
    SelectObject(dc, old);
    let _ = DeleteObject(hb.into());
    let _ = DeleteDC(dc);
    if !ok1 || !ok2 {
        return None;
    }
    let mut out = vec![0u8; n];
    let mut seen = false;
    for i in (0..n).step_by(4) {
        let diff = ((white[i] as i32 - black[i] as i32)
            + (white[i + 1] as i32 - black[i + 1] as i32)
            + (white[i + 2] as i32 - black[i + 2] as i32))
            / 3;
        let a = (255 - diff).clamp(0, 255);
        if a == 0 {
            continue;
        }
        seen = true;
        let un = |c: u8| ((c as i32 * 255 + a / 2) / a).min(255) as u8;
        out[i] = un(black[i + 2]);
        out[i + 1] = un(black[i + 1]);
        out[i + 2] = un(black[i]);
        out[i + 3] = a as u8;
    }
    if !seen {
        return None;
    }
    crate::shell::encode_png(size as u32, size as u32, &out)
}

/// A click on an icon in the bar. `x`, `y`: the icon's middle on screen.
pub fn click(id: &str, button: &str, x: i32, y: i32) {
    let (h, uid, cb, ver, pid) = {
        let icons = ICONS.lock().unwrap();
        let Some(i) = icons.iter().find(|i| i.id == id) else { return };
        (i.hwnd, i.uid, i.callback, i.version, i.pid)
    };
    if cb == 0 {
        return;
    }
    unsafe {
        // Let the app bring its menu or window to the front.
        let _ = AllowSetForegroundWindow(pid);
        let post = |m: u32| {
            let (wp, lp) = if ver >= 4 {
                let xy = ((x as u32) & 0xFFFF) | (((y as u32) & 0xFFFF) << 16);
                (xy as usize, ((m & 0xFFFF) | ((uid & 0xFFFF) << 16)) as isize)
            } else {
                (uid as usize, m as isize)
            };
            let _ = PostMessageW(Some(win::hwnd(h)), cb, WPARAM(wp), LPARAM(lp));
        };
        match button {
            "right" => {
                post(WM_RBUTTONDOWN);
                post(WM_RBUTTONUP);
                if ver >= 3 {
                    post(WM_CONTEXTMENU);
                }
            }
            "middle" => {
                post(WM_MBUTTONDOWN);
                post(WM_MBUTTONUP);
            }
            "double" => {
                post(WM_LBUTTONDBLCLK);
                post(WM_LBUTTONUP);
            }
            _ => {
                post(WM_LBUTTONDOWN);
                post(WM_LBUTTONUP);
                if ver >= 3 {
                    post(NIN_SELECT);
                }
            }
        }
    }
}
