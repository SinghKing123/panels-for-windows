//! Small tools: keep the computer awake, and a countdown timer that shows in
//! the top bar and chimes when it ends.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::AppHandle;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_NODEFAULT};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

// ---------------------------------------------------------------- keep awake

static AWAKE: AtomicBool = AtomicBool::new(false);
static AWAKE_GEN: AtomicU64 = AtomicU64::new(0);

pub fn awake() -> bool {
    AWAKE.load(Ordering::SeqCst)
}

/// Keep the screen on and the computer from sleeping. Windows ties the
/// request to a thread, so one thread holds it for as long as it is on; the
/// request ends with that thread (or with Panels).
pub fn set_awake(on: bool) {
    let gen = AWAKE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    AWAKE.store(on, Ordering::SeqCst);
    if !on {
        return;
    }
    let _ = std::thread::Builder::new().name("panels-awake".into()).spawn(move || {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        }
        while AWAKE_GEN.load(Ordering::SeqCst) == gen {
            std::thread::sleep(Duration::from_millis(400));
        }
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    });
}

// ---------------------------------------------------------------- timer

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    /// When it ends, in milliseconds since 1970 (the pages count down to it).
    pub end: u64,
    /// How long it was set for, in seconds.
    pub secs: u64,
    pub label: String,
}

static TIMER: Mutex<Option<Timer>> = Mutex::new(None);
static TIMER_GEN: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn timer() -> Option<Timer> {
    TIMER.lock().unwrap().clone()
}

/// Start a timer (replacing any running one). It keeps wall-clock time, so a
/// timer that ends while the laptop sleeps goes off when it wakes.
pub fn start_timer(app: &AppHandle, secs: u64, label: String) {
    let secs = secs.clamp(1, 24 * 3600);
    let gen = TIMER_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let end = now_ms() + secs * 1000;
    *TIMER.lock().unwrap() = Some(Timer { end, secs, label: label.clone() });
    let app = app.clone();
    let _ = std::thread::Builder::new().name("panels-timer".into()).spawn(move || {
        loop {
            if TIMER_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            let left = end.saturating_sub(now_ms());
            if left == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(left.min(250)));
        }
        {
            let mut t = TIMER.lock().unwrap();
            if TIMER_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            *t = None;
        }
        crate::timer_done(&app, &label);
        chime();
    });
}

/// Add (or take off) time from the running timer.
pub fn add_time(app: &AppHandle, secs: i64) {
    let Some(t) = timer() else { return };
    let left = (t.end.saturating_sub(now_ms()) / 1000) as i64;
    let next = (left + secs).max(1) as u64;
    let gen = TIMER_GEN.load(Ordering::SeqCst);
    start_timer(app, next, t.label);
    // Keep the original length so the bar's ring shows the whole timer.
    if let Some(n) = TIMER.lock().unwrap().as_mut() {
        if TIMER_GEN.load(Ordering::SeqCst) == gen + 1 {
            n.secs = t.secs.max(next);
        }
    }
}

pub fn cancel_timer() {
    let mut t = TIMER.lock().unwrap();
    TIMER_GEN.fetch_add(1, Ordering::SeqCst);
    *t = None;
}

/// Played on the timer's own thread, which waits for the sound to finish.
fn chime() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let file = format!("{}\\Media\\Alarm01.wav", windir);
    let wide: Vec<u16> = file.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = PlaySoundW(PCWSTR(wide.as_ptr()), None, SND_FILENAME | SND_NODEFAULT);
    }
}
