//! The Panels desktop. Panels draws the desktop's files itself (desktop.html),
//! so Windows' own desktop icons are switched off while it runs. They are kept
//! tidy underneath all the same (columns from the top-right corner, sorted by
//! kind), so they look right whenever Panels isn't running, and the Recycle Bin
//! leaves the desktop because it lives in the Dock as the Trash.
//!
//! The first time, the old layout is saved; switching the option off puts the
//! icons, the grid setting and the Recycle Bin back the way they were.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD,
};
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IFolderView2, IShellBrowser, IShellItem, IShellView, IShellWindows, ShellWindows,
    SID_STopLevelBrowser, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_NORMALDISPLAY, SVGIO_ALLVIEW, SVSI_POSITIONITEM, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    FWF_AUTOARRANGE, FWF_SNAPTOGRID,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, IsWindowVisible, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COMMAND,
};

static LOCK: Mutex<()> = Mutex::new(());

const BIN: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";
const HIDE_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\HideDesktopIcons\\NewStartPanel");
const BIN_W: PCWSTR = w!("{645FF040-5081-101B-9F08-00AA002F954E}");

/// Where icons may go, in screen pixels.
#[derive(Clone, Copy)]
pub struct Area {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    flags: u32,
    bin_hidden: bool,
    /// "Show desktop icons" was already off before Panels.
    #[serde(default)]
    icons_hidden: bool,
    items: Vec<(String, i32, i32)>,
}

const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");

fn saved_file(dir: &Path) -> PathBuf {
    dir.join("desktop-before.json")
}

/// Run shell work on its own single-threaded COM apartment.
fn sta<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        s.spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let r = f();
            CoUninitialize();
            r
        })
        .join()
        .expect("desktop thread")
    })
}

struct View {
    sv: IShellView,
    fv: IFolderView2,
    lv: HWND,
}

unsafe fn view() -> windows::core::Result<View> {
    let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    let loc = VARIANT::from(0i32); // CSIDL_DESKTOP
    let root = VARIANT::default();
    let mut hwnd = 0i32;
    let disp = sw.FindWindowSW(&loc, &root, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
    let sp: IServiceProvider = disp.cast()?;
    let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser)?;
    let sv = browser.QueryActiveShellView()?;
    let fv: IFolderView2 = sv.cast()?;
    let def = sv.GetWindow()?;
    let lv = FindWindowExW(Some(def), None, w!("SysListView32"), PCWSTR::null()).unwrap_or(def);
    Ok(View { sv, fv, lv })
}

struct Item {
    pidl: *mut ITEMIDLIST,
    id: String,
    name: String,
    kind: u8,
    pos: POINT,
}

impl Drop for Item {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.pidl as *const c_void)) };
    }
}

unsafe fn name_of(item: &IShellItem, f: SIGDN) -> String {
    match item.GetDisplayName(f) {
        Ok(p) => {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        }
        Err(_) => String::new(),
    }
}

fn kind_of(id: &str, folder: bool) -> u8 {
    if id.contains(BIN) {
        return 0;
    }
    if folder {
        return 1;
    }
    let ext = Path::new(id)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "lnk" | "url" | "exe" | "appref-ms" | "bat" | "cmd" | "msi" => 2,
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "heic" | "svg" | "tif" | "tiff" | "ico" => 3,
        "pdf" | "doc" | "docx" | "txt" | "rtf" | "md" | "odt" | "xls" | "xlsx" | "csv" | "ppt" | "pptx" => 4,
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "mp4" | "mov" | "mkv" | "avi" | "webm" => 5,
        "zip" | "rar" | "7z" | "gz" | "tar" | "iso" => 6,
        _ => 7,
    }
}

unsafe fn items(fv: &IFolderView2) -> Vec<Item> {
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0);
    let mut out = Vec::new();
    for i in 0..n {
        let Ok(pidl) = fv.Item(i) else { continue };
        let si: Option<IShellItem> = fv.GetItem(i).ok();
        let pos = fv.GetItemPosition(pidl).unwrap_or_default();
        let (id, name, folder) = match &si {
            Some(si) => {
                let attrs = si.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM).unwrap_or_default();
                let folder = attrs & SFGAO_FOLDER == SFGAO_FOLDER && attrs & SFGAO_STREAM != SFGAO_STREAM;
                (name_of(si, SIGDN_DESKTOPABSOLUTEPARSING), name_of(si, SIGDN_NORMALDISPLAY), folder)
            }
            None => (String::new(), String::new(), false),
        };
        let kind = kind_of(&id, folder);
        out.push(Item { pidl, id, name, kind, pos });
    }
    out
}

fn bin_hidden() -> bool {
    let mut v = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            HIDE_KEY,
            BIN_W,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok() && v == 1
}

fn set_bin_hidden(hidden: bool) {
    let v: u32 = hidden as u32;
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            HIDE_KEY,
            BIN_W,
            REG_DWORD.0,
            Some(&v as *const u32 as *const c_void),
            4,
        );
    }
}

/// Show or hide the Recycle Bin on the desktop. True if anything changed.
fn bin(hidden: bool) -> bool {
    if bin_hidden() == hidden {
        return false;
    }
    set_bin_hidden(hidden);
    sta(|| unsafe {
        if let Ok(v) = view() {
            let _ = v.sv.Refresh();
        }
    });
    // Explorer rebuilds the view in the background.
    std::thread::sleep(std::time::Duration::from_millis(900));
    true
}

/// Windows' "Show desktop icons" switch. Same as its right-click menu, so
/// Windows remembers it the usual way.
fn icons(show: bool) {
    sta(|| unsafe {
        let Ok(v) = view() else { return };
        if IsWindowVisible(v.lv).as_bool() == show {
            return;
        }
        let Ok(def) = v.sv.GetWindow() else { return };
        let _ = SendMessageTimeoutW(def, WM_COMMAND, WPARAM(0x7402), LPARAM(0), SMTO_ABORTIFHUNG, 2000, None);
    });
}

fn icons_shown() -> bool {
    sta(|| unsafe { view().map(|v| IsWindowVisible(v.lv).as_bool()).unwrap_or(true) })
}

/// Panels draws the desktop: Windows' icons go (tidied underneath), and so
/// does the Recycle Bin. Returns how many icons were placed.
pub fn arrange(dir: &Path, area: Area) -> usize {
    let _g = LOCK.lock().unwrap();
    save_before(dir);
    bin(true);
    icons(false);
    place(area)
}

/// The first time only: write down the layout as Windows had it, before any change.
fn save_before(dir: &Path) {
    let file = saved_file(dir);
    if file.exists() {
        return;
    }
    let bin_was_hidden = bin_hidden();
    sta(|| unsafe {
        let Ok(v) = view() else { return };
        let list = items(&v.fv);
        if list.is_empty() {
            return;
        }
        let saved = Saved {
            flags: v.fv.GetCurrentFolderFlags().unwrap_or(0),
            bin_hidden: bin_was_hidden,
            icons_hidden: !IsWindowVisible(v.lv).as_bool(),
            items: list.iter().map(|i| (i.id.clone(), i.pos.x, i.pos.y)).collect(),
        };
        if let Ok(s) = serde_json::to_string_pretty(&saved) {
            let _ = std::fs::write(&file, s);
        }
    });
}

fn place(area: Area) -> usize {
    sta(|| unsafe {
        let Ok(v) = view() else { return 0 };
        let mut list = items(&v.fv);
        if list.is_empty() {
            return 0;
        }
        let flags = v.fv.GetCurrentFolderFlags().unwrap_or(0);
        // Free placement, so the spots we pick stick.
        let mask = (FWF_AUTOARRANGE.0 | FWF_SNAPTOGRID.0) as u32;
        if flags & mask != 0 {
            let _ = v.fv.SetCurrentFolderFlags(mask, 0);
        }
        let mut sp = POINT::default();
        let _ = v.fv.GetSpacing(&mut sp);
        if sp.x <= 0 || sp.y <= 0 {
            return 0;
        }
        list.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        let rows = ((area.bottom - area.top) / sp.y).max(1);
        let mut pidls = Vec::with_capacity(list.len());
        let mut pts = Vec::with_capacity(list.len());
        for (i, it) in list.iter().enumerate() {
            let (col, row) = (i as i32 / rows, i as i32 % rows);
            let mut p = POINT { x: area.right - sp.x * (col + 1), y: area.top + sp.y * row };
            let _ = ScreenToClient(v.lv, &mut p);
            pidls.push(it.pidl as *const ITEMIDLIST);
            pts.push(p);
        }
        let ok = v
            .fv
            .SelectAndPositionItems(pidls.len() as u32, pidls.as_ptr(), Some(pts.as_ptr()), SVSI_POSITIONITEM.0 as u32)
            .is_ok();
        if ok {
            pidls.len()
        } else {
            0
        }
    })
}

/// Panels is quitting: Windows' icons and the Recycle Bin come back, in the
/// tidy layout.
pub fn on_quit(dir: &Path, area: Area) {
    let _g = LOCK.lock().unwrap();
    let Some(saved) = load(dir) else { return };
    if !saved.icons_hidden {
        icons(true);
    }
    if !saved.bin_hidden && bin(false) {
        place(area);
    }
}

/// For the emergency restore: bring the desktop icons and the Recycle Bin
/// back if Panels hid them. Icons stay where they are.
pub fn rescue(dir: &Path) {
    if let Some(saved) = load(dir) {
        if !saved.icons_hidden && !icons_shown() {
            icons(true);
        }
        if !saved.bin_hidden {
            bin(false);
        }
    }
}

/// Windows is shutting down with Panels running. Explorer may already be
/// going, so only write the settings it reads when it starts next time.
pub fn session_end(dir: &Path) {
    let Some(saved) = load(dir) else { return };
    unsafe {
        if !saved.icons_hidden {
            let v: u32 = 0;
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                ADVANCED,
                w!("HideIcons"),
                REG_DWORD.0,
                Some(&v as *const u32 as *const c_void),
                4,
            );
        }
    }
    if !saved.bin_hidden {
        set_bin_hidden(false);
    }
}

/// Panels started again.
pub fn on_start(dir: &Path, area: Area) {
    arrange(dir, area);
}

fn load(dir: &Path) -> Option<Saved> {
    std::fs::read_to_string(saved_file(dir)).ok().and_then(|s| serde_json::from_str(&s).ok())
}

/// Switch the Mac layout off: icons, grid and Recycle Bin as they were.
pub fn restore(dir: &Path) {
    let _g = LOCK.lock().unwrap();
    let Some(saved) = load(dir) else { return };
    icons(!saved.icons_hidden);
    bin(saved.bin_hidden);
    sta(|| unsafe {
        let Ok(v) = view() else { return };
        let mask = (FWF_AUTOARRANGE.0 | FWF_SNAPTOGRID.0) as u32;
        let _ = v.fv.SetCurrentFolderFlags(mask, saved.flags & mask);
        let list = items(&v.fv);
        let mut pidls = Vec::new();
        let mut pts = Vec::new();
        for it in &list {
            if let Some((_, x, y)) = saved.items.iter().find(|(id, _, _)| *id == it.id) {
                pidls.push(it.pidl as *const ITEMIDLIST);
                pts.push(POINT { x: *x, y: *y });
            }
        }
        if !pidls.is_empty() {
            let _ = v.fv.SelectAndPositionItems(
                pidls.len() as u32,
                pidls.as_ptr(),
                Some(pts.as_ptr()),
                SVSI_POSITIONITEM.0 as u32,
            );
        }
    });
    let _ = std::fs::remove_file(saved_file(dir));
}

/// A cheap fingerprint of both desktop folders, to notice files coming and going.
pub fn stamp() -> String {
    let mut out = String::new();
    for p in folders() {
        let n = std::fs::read_dir(&p).map(|d| d.count()).unwrap_or(0);
        let t = std::fs::metadata(&p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        out.push_str(&format!("{}:{}|", n, t));
    }
    out
}

fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

/// Your own desktop folder (new things go here).
pub fn user_dir() -> Option<PathBuf> {
    known(&windows::Win32::UI::Shell::FOLDERID_Desktop)
}

/// Both folders the desktop shows: yours, and the one shared by every user.
fn folders() -> Vec<PathBuf> {
    [user_dir(), known(&windows::Win32::UI::Shell::FOLDERID_PublicDesktop)].into_iter().flatten().collect()
}

// ---------------------------------------------------------------- what Panels draws

/// One thing on the desktop, for desktop.html.
#[derive(Serialize, Clone)]
pub struct DeskItem {
    pub path: String,
    pub name: String,
    /// 1 folders, 2 apps, 3 pictures, 4 documents, 5 music and video, 6 archives, 7 other.
    pub kind: u8,
}

fn reg_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

/// Explorer's "hide extensions for known file types" (on unless changed).
fn hide_ext() -> bool {
    reg_dword(ADVANCED, w!("HideFileExt")).unwrap_or(1) != 0
}

/// The extension a name is shown without, if any: shortcuts always, other
/// files when Explorer hides extensions.
fn hidden_ext(path: &Path, folder: bool, hide: bool) -> Option<String> {
    if folder {
        return None;
    }
    let ext = path.extension()?.to_string_lossy().to_string();
    let low = ext.to_lowercase();
    (low == "lnk" || low == "url" || hide).then_some(ext)
}

/// Everything on the desktop, sorted by kind, then name.
pub fn list() -> Vec<DeskItem> {
    use std::os::windows::fs::MetadataExt;
    let hide = hide_ext();
    let mut out = Vec::new();
    for dir in folders() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            // Hidden and system files (desktop.ini and friends) stay hidden.
            if md.file_attributes() & 0x6 != 0 {
                continue;
            }
            let file = e.file_name().to_string_lossy().to_string();
            if file.eq_ignore_ascii_case("desktop.ini") || file.starts_with("~$") {
                continue;
            }
            let path = e.path();
            let folder = md.is_dir();
            let name = match hidden_ext(&path, folder, hide) {
                Some(_) => path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(file.clone()),
                None => file.clone(),
            };
            let p = path.to_string_lossy().to_string();
            out.push(DeskItem { kind: kind_of(&p, folder), path: p, name });
        }
    }
    out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// True for a file or folder that sits right on the desktop.
pub fn is_item(path: &str) -> bool {
    let p = Path::new(path);
    let Some(parent) = p.parent() else { return false };
    let parent = parent.to_string_lossy().to_lowercase();
    p.exists() && folders().iter().any(|d| d.to_string_lossy().to_lowercase() == parent)
}

/// Rename something on the desktop. The name is given as shown, so a hidden
/// extension is kept. Returns the new path, or what went wrong.
pub fn rename(path: &str, name: &str) -> Result<String, String> {
    if !is_item(path) {
        return Err("That isn't on the desktop any more.".into());
    }
    let name = name.trim();
    let bad = |c: char| "<>:\"/\\|?*".contains(c) || (c as u32) < 32;
    if name.is_empty() || name == "." || name == ".." || name.ends_with('.') || name.chars().any(bad) {
        return Err("A name can't be empty or use any of these: < > : \" / \\ | ? *".into());
    }
    let old = Path::new(path);
    let folder = old.is_dir();
    let mut file = name.to_string();
    if let Some(ext) = hidden_ext(old, folder, hide_ext()) {
        if !file.to_lowercase().ends_with(&format!(".{}", ext.to_lowercase())) {
            file = format!("{file}.{ext}");
        }
    }
    let new = old.with_file_name(&file);
    if new == old {
        return Ok(path.to_string());
    }
    // A change of case only is allowed; any other clash is not.
    let same = new.to_string_lossy().to_lowercase() == path.to_lowercase();
    if new.exists() && !same {
        return Err(format!("There's already something called \"{name}\" on the desktop."));
    }
    std::fs::rename(old, &new).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            "Windows didn't allow that. Things every user shares need an administrator to rename.".to_string()
        } else {
            format!("Couldn't rename it: {e}")
        }
    })?;
    Ok(new.to_string_lossy().to_string())
}

/// Make "New folder" (or "New folder (2)", ...) on your desktop.
pub fn new_folder() -> Option<String> {
    let dir = user_dir()?;
    for i in 1..100 {
        let name = if i == 1 { "New folder".to_string() } else { format!("New folder ({i})") };
        let p = dir.join(name);
        if !p.exists() {
            std::fs::create_dir(&p).ok()?;
            return Some(p.to_string_lossy().to_string());
        }
    }
    None
}
