//! A hidden top-level window that hears what Windows broadcasts: shutting down
//! (put the taskbar back), Explorer restarting (hide it again, re-reserve the
//! screen edges) and the display changing (lay everything out again).
//!
//! Its thread also runs the keyboard hook for the shortcuts Panels answers
//! (see keys.rs).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use tauri::AppHandle;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

static APP: OnceLock<AppHandle> = OnceLock::new();
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

pub fn start(app: AppHandle) {
    let _ = APP.set(app);
    std::thread::Builder::new()
        .name("panels-host".into())
        .spawn(|| unsafe {
            let Ok(hinst) = GetModuleHandleW(None) else { return };
            let class = w!("PanelsHostWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::SeqCst);
            let _ = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                w!("Panels host"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            );
            if let Some(app) = APP.get() {
                crate::keys::install(app.clone(), hinst.into());
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .expect("host thread");
}

fn later(ms: u64, f: impl FnOnce(&AppHandle) + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        if let Some(app) = APP.get() {
            f(app);
        }
    });
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let tc = TASKBAR_CREATED.load(Ordering::SeqCst);
    if tc != 0 && msg == tc {
        // Panels' own "the taskbar is here" message to apps isn't Explorer restarting.
        if crate::tray::just_announced() {
            return LRESULT(0);
        }
        later(800, |app| {
            crate::win::reapply_taskbar();
            crate::sync_screens(app);
            crate::tidy_later(app, 1500);
        });
        return LRESULT(0);
    }
    match msg {
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                crate::win::restore_taskbar();
                if let Some(app) = APP.get() {
                    crate::session_end(app);
                }
            }
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            later(600, |app| {
                crate::sync_screens(app);
                crate::tidy_later(app, 800);
            });
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}
