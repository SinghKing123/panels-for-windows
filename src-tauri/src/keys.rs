//! The Windows shortcuts Panels answers itself, so they open the glass
//! versions: the Windows key (Start), Win+S (search), Win+A (Control
//! Center), Alt+Tab (the window switcher) and the volume keys (the volume
//! pop-up), plus Panels' own Win+Shift+F11 (apps fill the screen, or fit
//! between the top bar and the Dock). Win+F11 alone is left to Windows,
//! which uses it for Xbox mode. Each can be switched off in Control Center; then Windows handles
//! it as usual. Every other key goes straight through untouched.
//!
//! The hook runs on the host thread and only flips a few flags and queues a
//! job; the jobs run on their own thread, so typing is never held up.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::Duration;

use tauri::AppHandle;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Keys Panels sends itself carry this, so the hook lets them through.
const MAGIC: usize = 0x5041_4E4C;
/// A key no keyboard has: pressing it with the Windows key held stops the
/// Start menu opening, and with Alt held stops an app's menu bar lighting up.
const MASK_VK: u16 = 0xE8;

const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_ESCAPE: u32 = 0x1B;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
const VK_DELETE: u32 = 0x2E;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LSHIFT: u32 = 0xA0;
const VK_RSHIFT: u32 = 0xA1;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;
const VK_VOLUME_MUTE: u32 = 0xAD;
const VK_VOLUME_UP: u32 = 0xAF;

/// Which shortcuts Panels takes (Control Center settings).
pub static START_KEY: AtomicBool = AtomicBool::new(true);
pub static ALT_TAB: AtomicBool = AtomicBool::new(true);
pub static VOLUME_KEYS: AtomicBool = AtomicBool::new(true);

static WIN_DOWN: AtomicBool = AtomicBool::new(false);
/// When the Windows key went down (ms tick), to spot a release that never came.
static WIN_AT: AtomicU64 = AtomicU64::new(0);
static WIN_USED: AtomicBool = AtomicBool::new(false);
static WIN_ATE: AtomicBool = AtomicBool::new(false);
static SWITCHING: AtomicBool = AtomicBool::new(false);
static ALT_MASK: AtomicBool = AtomicBool::new(false);
/// Keys whose press Panels kept, so their release is kept too.
static EATEN: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];

pub enum Job {
    Start,
    Search,
    Cc,
    SwitchOpen(bool),
    Step(i32),
    Row(i32),
    Go,
    Cancel,
    CloseSelected,
    Volume(u32),
    /// Win+Shift+F11: apps fill the screen, or fit between the bar and the Dock.
    Fit,
}

static TX: OnceLock<Sender<Job>> = OnceLock::new();

fn send(j: Job) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(j);
    }
}

/// Start the job thread and put the hook in. Call on a thread that runs a
/// message loop (the host thread).
pub fn install(app: AppHandle, hinst: HINSTANCE) {
    let (tx, rx) = mpsc::channel::<Job>();
    let _ = TX.set(tx);
    std::thread::Builder::new()
        .name("panels-keys".into())
        .spawn(move || {
            let mut next: Option<Job> = None;
            loop {
                let job = match next.take() {
                    Some(j) => j,
                    None => {
                        // While the switcher is up, keep an eye on Alt in case
                        // its release never reached the hook.
                        let wait = if crate::switcher::active() { 120 } else { 60_000 };
                        match rx.recv_timeout(Duration::from_millis(wait)) {
                            Ok(j) => j,
                            Err(RecvTimeoutError::Timeout) => {
                                if crate::switcher::active() && !held(VK_MENU) {
                                    SWITCHING.store(false, Ordering::SeqCst);
                                    crate::switcher::finish(&app);
                                }
                                continue;
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                };
                match job {
                    Job::Start => crate::toggle_start(&app),
                    Job::Search => crate::toggle_search(&app),
                    Job::Cc => crate::toggle_cc_here(&app),
                    Job::Fit => crate::toggle_fit(&app),
                    Job::SwitchOpen(back) => {
                        if !crate::switcher::begin(&app, back) {
                            continue;
                        }
                        // A quick Alt+Tab just flips to the last window; the
                        // switcher only shows if Alt is held a moment.
                        match rx.recv_timeout(Duration::from_millis(130)) {
                            Ok(Job::Go) => crate::switcher::finish(&app),
                            Ok(Job::Cancel) => crate::switcher::cancel(&app),
                            Ok(j) => {
                                crate::switcher::show(&app);
                                next = Some(j);
                            }
                            Err(_) => crate::switcher::show(&app),
                        }
                    }
                    Job::Step(d) => crate::switcher::step(&app, d),
                    Job::Row(d) => crate::switcher::row(&app, d),
                    Job::Go => crate::switcher::finish(&app),
                    Job::Cancel => crate::switcher::cancel(&app),
                    Job::CloseSelected => crate::switcher::close_selected(&app),
                    Job::Volume(vk) => crate::volume_key(&app, vk),
                }
            }
        })
        .expect("keys thread");
    unsafe {
        let _ = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(hinst), 0);
    }
}

fn tick() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn held(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16) & 0x8000 != 0 }
}

fn key(vk: u16, scan: u16, up: bool, ext: bool) -> INPUT {
    let mut f = KEYBD_EVENT_FLAGS(0);
    if up {
        f |= KEYEVENTF_KEYUP;
    }
    if ext {
        f |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: f, time: 0, dwExtraInfo: MAGIC },
        },
    }
}

/// Release a modifier key we held back, with the mask key tapped first so
/// Windows (or the app) doesn't treat it as pressed on its own.
fn masked_release(k: &KBDLLHOOKSTRUCT) {
    let ext = k.flags.contains(LLKHF_EXTENDED);
    let seq = [
        key(MASK_VK, 0, false, false),
        key(MASK_VK, 0, true, false),
        key(k.vkCode as u16, k.scanCode as u16, true, ext),
    ];
    unsafe {
        SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
    }
}

fn eat(vk: u32) -> LRESULT {
    if let Some(e) = EATEN.get(vk as usize) {
        e.store(true, Ordering::SeqCst);
    }
    LRESULT(1)
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 || lp.0 == 0 {
        return CallNextHookEx(None, code, wp, lp);
    }
    let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    if k.dwExtraInfo == MAGIC {
        return CallNextHookEx(None, code, wp, lp);
    }
    if let Some(r) = decide(k, matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)) {
        return r;
    }
    CallNextHookEx(None, code, wp, lp)
}

/// What to do with one key event: `Some` keeps it from Windows and apps.
unsafe fn decide(k: &KBDLLHOOKSTRUCT, down: bool) -> Option<LRESULT> {
    let vk = k.vkCode;
    if !down {
        if let Some(e) = EATEN.get(vk as usize) {
            if e.swap(false, Ordering::SeqCst) {
                return Some(LRESULT(1));
            }
        }
    }

    // ---- the Windows key
    if vk == VK_LWIN || vk == VK_RWIN {
        if down {
            if !WIN_DOWN.swap(true, Ordering::SeqCst) {
                WIN_AT.store(tick(), Ordering::SeqCst);
                WIN_USED.store(false, Ordering::SeqCst);
                WIN_ATE.store(false, Ordering::SeqCst);
            }
            return None;
        }
        if !WIN_DOWN.swap(false, Ordering::SeqCst) {
            return None;
        }
        let lone = !WIN_USED.load(Ordering::SeqCst);
        let take_lone = lone && START_KEY.load(Ordering::SeqCst);
        if take_lone || WIN_ATE.load(Ordering::SeqCst) {
            masked_release(k);
            if take_lone {
                send(Job::Start);
            }
            return Some(LRESULT(1));
        }
        return None;
    }
    if WIN_DOWN.load(Ordering::SeqCst) {
        // Trust our own record of the key: Windows' key state can lag behind
        // the hook. Only after a few seconds ask Windows whether it's still down.
        if tick().saturating_sub(WIN_AT.load(Ordering::SeqCst)) > 3000 && !held(VK_LWIN as i32) && !held(VK_RWIN as i32) {
            // Its release never came (Win+L locks the screen first, say).
            WIN_DOWN.store(false, Ordering::SeqCst);
        } else if down {
            WIN_USED.store(true, Ordering::SeqCst);
            match vk {
                0x53 if START_KEY.load(Ordering::SeqCst) => {
                    WIN_ATE.store(true, Ordering::SeqCst);
                    send(Job::Search);
                    return Some(eat(vk));
                }
                0x41 if START_KEY.load(Ordering::SeqCst) => {
                    WIN_ATE.store(true, Ordering::SeqCst);
                    send(Job::Cc);
                    return Some(eat(vk));
                }
                // Win+Shift+F11 is Panels' own, whatever the other switches
                // say. Win+F11 without Shift goes on to Windows (Xbox mode).
                0x7A if held(VK_SHIFT) => {
                    WIN_ATE.store(true, Ordering::SeqCst);
                    send(Job::Fit);
                    return Some(eat(vk));
                }
                0x44 => {
                    // Win+D after clicking the Panels desktop: Explorer only
                    // brings the windows back while its own desktop has the focus.
                    let d = crate::desk_hwnd();
                    if d != 0 && GetForegroundWindow().0 as isize == d {
                        crate::win::focus_shell_desktop();
                    }
                }
                _ => {}
            }
            return None;
        }
    }

    // ---- Alt+Tab
    let is_alt = matches!(vk, VK_LMENU | VK_RMENU) || vk == VK_MENU as u32;
    if SWITCHING.load(Ordering::SeqCst) {
        if !held(VK_MENU) && !(is_alt && !down) {
            SWITCHING.store(false, Ordering::SeqCst);
            send(Job::Go);
        } else if is_alt && !down {
            SWITCHING.store(false, Ordering::SeqCst);
            masked_release(k);
            send(Job::Go);
            return Some(LRESULT(1));
        } else if down {
            let shift = held(VK_SHIFT);
            match vk {
                VK_TAB => send(Job::Step(if shift { -1 } else { 1 })),
                VK_LEFT => send(Job::Step(-1)),
                VK_RIGHT => send(Job::Step(1)),
                VK_UP => send(Job::Row(-1)),
                VK_DOWN => send(Job::Row(1)),
                VK_DELETE => send(Job::CloseSelected),
                VK_ESCAPE => {
                    SWITCHING.store(false, Ordering::SeqCst);
                    ALT_MASK.store(true, Ordering::SeqCst);
                    send(Job::Cancel);
                }
                VK_RETURN => {
                    SWITCHING.store(false, Ordering::SeqCst);
                    ALT_MASK.store(true, Ordering::SeqCst);
                    send(Job::Go);
                }
                VK_LSHIFT | VK_RSHIFT => return None,
                _ if is_alt => return None,
                _ => {}
            }
            return Some(eat(vk));
        }
    } else if down && vk == VK_TAB && k.flags.contains(LLKHF_ALTDOWN) && ALT_TAB.load(Ordering::SeqCst) {
        if !held(VK_CONTROL) && !held(VK_LWIN as i32) && !held(VK_RWIN as i32) {
            SWITCHING.store(true, Ordering::SeqCst);
            send(Job::SwitchOpen(held(VK_SHIFT)));
            return Some(eat(vk));
        }
    }
    if is_alt && !down && ALT_MASK.swap(false, Ordering::SeqCst) {
        masked_release(k);
        return Some(LRESULT(1));
    }

    // ---- volume keys
    if (VK_VOLUME_MUTE..=VK_VOLUME_UP).contains(&vk) && VOLUME_KEYS.load(Ordering::SeqCst) {
        if down {
            send(Job::Volume(vk));
        }
        return Some(LRESULT(1));
    }
    None
}
