//! Everything that talks to the Windows shell: the installed-apps list (the same
//! list the Start menu's "All apps" shows), app icons, and launching things.
//! Shell objects want a single-threaded COM apartment, so it all runs on one thread.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock, RwLock};

use serde::Serialize;
use windows::core::{Interface, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Storage::EnhancedStorage::{PKEY_FileDescription, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, IBindCtx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, SHGetKnownFolderPath, ShellExecuteW,
    BHID_EnumItems, KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[derive(Clone, Serialize)]
pub struct App {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub path: Option<String>,
}

#[derive(Default)]
pub struct Index {
    pub apps: Vec<App>,
    pub by_id: HashMap<String, usize>,
    pub by_path: HashMap<String, usize>,
}

static INDEX: OnceLock<RwLock<Arc<Index>>> = OnceLock::new();
static READY: (std::sync::Mutex<bool>, std::sync::Condvar) = (std::sync::Mutex::new(false), std::sync::Condvar::new());
static TX: OnceLock<Sender<Req>> = OnceLock::new();

/// A file or folder you opened lately (from Windows' Recent folder).
#[derive(Clone, Serialize)]
pub struct Recent {
    pub name: String,
    pub path: String,
    /// When, in ms since 1970.
    pub time: u64,
}

/// A file Windows' search index found.
#[derive(Clone, Serialize, Default)]
pub struct Found {
    pub name: String,
    pub path: String,
    pub folder: String,
}

enum Req {
    /// How many, folders (true) or files, and where to send them.
    Recent(usize, bool, Sender<Vec<Recent>>),
    Icon(String, u32, Sender<Option<Vec<u8>>>),
    Open(String),
    Reindex(Option<Sender<()>>),
}

pub fn index() -> Arc<Index> {
    INDEX
        .get()
        .map(|l| l.read().unwrap().clone())
        .unwrap_or_default()
}

/// Wait (up to `t`) for the first app list.
pub fn wait_ready(t: std::time::Duration) {
    let g = READY.0.lock().unwrap();
    let _ = READY.1.wait_timeout_while(g, t, |ready| !*ready);
}

/// Start the shell thread. The app list loads in the background; icon
/// requests queue up behind it.
pub fn start() {
    let (tx, rx) = mpsc::channel::<Req>();
    let _ = INDEX.set(RwLock::new(Arc::new(Index::default())));
    let _ = TX.set(tx.clone());
    std::thread::Builder::new()
        .name("panels-shell".into())
        .spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok();
            }
            let mut icons: HashMap<(String, u32), Vec<u8>> = HashMap::new();
            let mut items: HashMap<String, IShellItem> = HashMap::new();
            while let Ok(req) = rx.recv() {
                match req {
                    Req::Recent(n, folders, reply) => {
                        let _ = reply.send(unsafe { recent_files(n, folders) });
                    }
                    Req::Icon(key, size, reply) => {
                        // Only good icons are kept, so a failed one is tried again next time.
                        let k = (key.clone(), size);
                        let png = match icons.get(&k) {
                            Some(p) => Some(p.clone()),
                            None => {
                                let p = unsafe { icon_png(&key, size, items.get(&key.to_lowercase())) };
                                if let Some(p) = &p {
                                    icons.insert(k, p.clone());
                                }
                                p
                            }
                        };
                        let _ = reply.send(png);
                    }
                    Req::Open(target) => unsafe {
                        let t = HSTRING::from(target.as_str());
                        ShellExecuteW(None, windows::core::w!("open"), &t, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                    },
                    Req::Reindex(done) => {
                        let (apps, found) = unsafe { enum_apps() }.unwrap_or_default();
                        items = found;
                        icons.clear();
                        let mut idx = Index::default();
                        for (i, a) in apps.iter().enumerate() {
                            idx.by_id.entry(a.id.to_lowercase()).or_insert(i);
                            if let Some(p) = &a.path {
                                idx.by_path.entry(p.to_lowercase()).or_insert(i);
                            }
                        }
                        idx.apps = apps;
                        *INDEX.get().unwrap().write().unwrap() = Arc::new(idx);
                        *READY.0.lock().unwrap() = true;
                        READY.1.notify_all();
                        if let Some(d) = done {
                            let _ = d.send(());
                        }
                    }
                }
            }
        })
        .expect("shell thread");
    let _ = tx.send(Req::Reindex(None));
}

/// The files you opened most lately, newest first.
pub fn recent(n: usize) -> Vec<Recent> {
    recent_of(n, false)
}

/// The folders you used most lately, newest first: ones you opened, and the
/// ones holding files you opened.
pub fn recent_folders(n: usize) -> Vec<Recent> {
    recent_of(n, true)
}

fn recent_of(n: usize, folders: bool) -> Vec<Recent> {
    let (tx, rx) = mpsc::channel();
    let Some(t) = TX.get() else { return Vec::new() };
    if t.send(Req::Recent(n, folders, tx)).is_err() {
        return Vec::new();
    }
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or_default()
}

/// Folders whose files are the system's or the apps' own, not yours: app
/// data, temporary files, Windows itself.
fn behind_the_scenes() -> Vec<String> {
    let mut v: Vec<String> = ["LOCALAPPDATA", "APPDATA", "TEMP", "WINDIR", "ProgramData"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .filter(|d| d.len() > 3)
        .map(|d| format!("{}\\", d.trim_end_matches('\\').to_lowercase()))
        .collect();
    if let Ok(home) = std::env::var("USERPROFILE") {
        v.push(format!("{}\\appdata\\", home.to_lowercase()));
    }
    v
}

unsafe fn recent_files(n: usize, folders: bool) -> Vec<Recent> {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;
    use windows::Win32::UI::Shell::FOLDERID_Recent;
    thread_local! {
        /// Each shortcut's target as of the shortcut's last change: reading
        /// hundreds of them every time would hold up the icons.
        static TARGETS: RefCell<HashMap<PathBuf, (SystemTime, Option<String>)>> = RefCell::new(HashMap::new());
    }
    let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DEFAULT, None) else { return Vec::new() };
    let dir = take_pwstr(p);
    let mut links: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("lnk")).unwrap_or(false))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect()
        })
        .unwrap_or_default();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let skip = behind_the_scenes();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (when, lnk) in links.into_iter().take(if folders { 400 } else { 120 }) {
        if out.len() >= n {
            break;
        }
        let target = TARGETS.with(|t| {
            let mut t = t.borrow_mut();
            if let Some((w, tg)) = t.get(&lnk) {
                if *w == when {
                    return tg.clone();
                }
            }
            let tg = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(lnk.as_os_str()), None::<&IBindCtx>)
                .ok()
                .and_then(|item| item.GetString(&PKEY_Link_TargetParsingPath).ok())
                .map(|t| take_pwstr(t))
                .filter(|t| !t.is_empty());
            t.insert(lnk.clone(), (when, tg.clone()));
            tg
        });
        // Network places can take seconds to answer when they're away.
        let Some(target) = target.filter(|t| !t.starts_with("\\\\")) else { continue };
        let tp = Path::new(&target);
        let path = if !folders {
            if !tp.is_file() {
                continue;
            }
            target.clone()
        } else if tp.is_dir() {
            target.clone()
        } else if tp.is_file() {
            match tp.parent() {
                Some(d) => d.to_string_lossy().to_string(),
                None => continue,
            }
        } else {
            continue;
        };
        let low = format!("{}\\", path.trim_end_matches('\\').to_lowercase());
        if skip.iter().any(|s| low.starts_with(s)) || !seen.insert(low) {
            continue;
        }
        let pp = Path::new(&path);
        out.push(Recent {
            name: pp.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| path.clone()),
            path: path.clone(),
            time: when.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
        });
    }
    out
}

/// Ask Windows' search index for files in your folders matching `q`.
pub fn search_files(q: &str, n: u32) -> Vec<Found> {
    use windows::Storage::Search::{FolderDepth, IndexerOption, QueryOptions};
    use windows::Storage::StorageFolder;
    let q = q.trim();
    if q.len() < 2 {
        return Vec::new();
    }
    // Match file names only: a plain search also matches file contents, which
    // fills the list with code files that merely mention the word.
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let run = |filter: String| -> windows::core::Result<Vec<Found>> {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(home))?.get()?;
        let opts = QueryOptions::new()?;
        opts.SetFolderDepth(FolderDepth::Deep)?;
        opts.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
        opts.SetUserSearchFilter(&HSTRING::from(filter))?;
        // Newest first: name order puts build files ("drawable-...") on top.
        let order = opts.SortOrder()?;
        order.Clear()?;
        order.Append(&windows::Storage::Search::SortEntry {
            PropertyName: HSTRING::from("System.DateModified"),
            AscendingOrder: false,
        })?;
        let files = folder.CreateFileQueryWithOptions(&opts)?.GetFilesAsync(0, n * 8)?.get()?;
        let mut out: Vec<(u8, Found)> = Vec::new();
        for i in 0..files.Size()? {
            let f = files.GetAt(i)?;
            let path = f.Path()?.to_string();
            let low = path.to_lowercase();
            if SKIP.iter().any(|s| low.contains(s)) || low.contains("\\.") {
                continue;
            }
            let name = f.Name()?.to_string();
            let lname = name.to_lowercase();
            if !words.iter().all(|w| lname.contains(w.as_str())) {
                continue;
            }
            let rank = if lname.starts_with(&words[0]) { 0 } else { 1 };
            let folder = std::path::Path::new(&path)
                .parent()
                .and_then(|p| p.file_name())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push((rank, Found { name, path, folder }));
        }
        out.sort_by_key(|(r, _)| *r);
        Ok(out.into_iter().take(n as usize).map(|(_, f)| f).collect())
    };
    const SKIP: [&str; 10] = [
        "\\appdata\\",
        "\\node_modules\\",
        "\\target\\",
        "\\build\\",
        "\\intermediates\\",
        ".flat",
        "\\site-packages\\",
        "\\__pycache__\\",
        "\\.git\\",
        "\\vendor\\",
    ];
    let quoted: Vec<String> = words.iter().map(|w| format!("System.FileName:~=\"{}\"", w.replace('"', ""))).collect();
    match run(quoted.join(" AND ")) {
        Ok(v) if !v.is_empty() => v,
        _ => run(q.to_string()).unwrap_or_default(),
    }
}

pub fn reindex() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Req::Reindex(None));
    }
}

pub fn icon(key: &str, size: u32) -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    TX.get()?.send(Req::Icon(key.to_string(), size, tx)).ok()?;
    rx.recv_timeout(std::time::Duration::from_secs(5)).ok().flatten()
}

/// Open an app by its id (or `exe:<path>` for apps not in the Start menu).
pub fn launch(key: &str) {
    let target = if let Some(p) = key.strip_prefix("exe:") {
        p.to_string()
    } else {
        format!("shell:AppsFolder\\{}", key)
    };
    open(&target);
}

pub fn open(target: &str) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Req::Open(target.to_string()));
    }
}

unsafe fn take_pwstr(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const c_void));
    s
}

unsafe fn disp(item: &IShellItem, f: windows::Win32::UI::Shell::SIGDN) -> Option<String> {
    let p = item.GetDisplayName(f).ok()?;
    Some(take_pwstr(p))
}

fn resolve_id_path(id: &str) -> Option<String> {
    if id.eq_ignore_ascii_case("Microsoft.Windows.Explorer") {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        return Some(format!("{}\\explorer.exe", windir));
    }
    if id.starts_with('{') {
        if let Some(end) = id.find("}\\") {
            let guid = GUID::try_from(&id[1..end]).ok()?;
            let base = unsafe { SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()? };
            let base = unsafe { take_pwstr(base) };
            return Some(format!("{}\\{}", base, &id[end + 2..]));
        }
    }
    let b = id.as_bytes();
    if b.len() > 3 && b[1] == b':' && b[2] == b'\\' {
        return Some(id.to_string());
    }
    None
}

unsafe fn enum_apps() -> windows::core::Result<(Vec<App>, HashMap<String, IShellItem>)> {
    let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
    let en: IEnumShellItems = folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)?;
    let mut out = Vec::new();
    let mut found = HashMap::new();
    loop {
        let mut items: [Option<IShellItem>; 1] = [None];
        let mut fetched = 0u32;
        let hr = en.Next(&mut items, Some(&mut fetched));
        if hr.is_err() || fetched == 0 {
            break;
        }
        let Some(item) = items[0].take() else { continue };
        let name = disp(&item, SIGDN_NORMALDISPLAY).unwrap_or_default();
        let id = disp(&item, SIGDN_PARENTRELATIVEPARSING).unwrap_or_default();
        if id.is_empty() || name.is_empty() {
            continue;
        }
        let mut path = resolve_id_path(&id);
        if path.is_none() {
            if let Ok(i2) = item.cast::<IShellItem2>() {
                if let Ok(p) = i2.GetString(&PKEY_Link_TargetParsingPath) {
                    let s = take_pwstr(p);
                    if s.len() > 3 && s.as_bytes()[1] == b':' {
                        path = Some(s);
                    }
                }
            }
        }
        found.insert(id.to_lowercase(), item);
        out.push(App { id, name, path });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok((out, found))
}

/// "Google Chrome" for chrome.exe and so on. Works from any COM thread.
pub fn file_description(path: &str) -> Option<String> {
    unsafe {
        let i2: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None::<&IBindCtx>).ok()?;
        let p = i2.GetString(&PKEY_FileDescription).ok()?;
        let s = take_pwstr(p);
        let s = s.trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

unsafe fn icon_png(key: &str, size: u32, known: Option<&IShellItem>) -> Option<Vec<u8>> {
    // `file:<path>` is anything on disk, shown as a thumbnail when it has one.
    let thumb = key.starts_with("file:");
    let f: IShellItemImageFactory = match known {
        Some(item) => item.cast().ok()?,
        None => {
            let parse = if let Some(p) = key.strip_prefix("exe:").or_else(|| key.strip_prefix("file:")) {
                p.to_string()
            } else {
                format!("shell:AppsFolder\\{}", key)
            };
            SHCreateItemFromParsingName(&HSTRING::from(parse.as_str()), None::<&IBindCtx>).ok()?
        }
    };
    let flags = if thumb { SIIGBF_BIGGERSIZEOK } else { SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK };
    let hb = f.GetImage(SIZE { cx: size as i32, cy: size as i32 }, flags).ok()?;
    let (w, h, rgba) = hbitmap_rgba(hb)?;
    let (w, h, rgba) = unframe(w, h, rgba);
    encode_png(w, h, &rgba)
}

/// Apps without a big icon come back as a small icon inside a thin square frame.
/// Spot that frame and cut the real icon out of it.
fn unframe(w: u32, h: u32, px: Vec<u8>) -> (u32, u32, Vec<u8>) {
    let (wi, hi) = (w as usize, h as usize);
    if wi < 64 || hi < 64 {
        return (w, h, px);
    }
    let a = |x: usize, y: usize| px[(y * wi + x) * 4 + 3];
    let mut edge = 0usize;
    let mut inner = 0usize;
    let mut total = 0usize;
    for i in 0..wi {
        total += 2;
        edge += (a(i, 0) > 0) as usize + (a(i, hi - 1) > 0) as usize;
        inner += (a(i.clamp(4, wi - 5), 4) > 0) as usize + (a(i.clamp(4, wi - 5), hi - 5) > 0) as usize;
    }
    // A frame: nearly the whole outer ring is drawn, yet just inside it is empty.
    if edge * 10 < total * 8 || inner * 10 > total * 3 {
        return (w, h, px);
    }
    let (mut x0, mut y0, mut x1, mut y1) = (wi, hi, 0, 0);
    for y in 3..hi - 3 {
        for x in 3..wi - 3 {
            if a(x, y) > 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return (w, h, px);
    }
    let side = (x1 - x0 + 1).max(y1 - y0 + 1);
    let cx = (x0 + x1 + 1) / 2;
    let cy = (y0 + y1 + 1) / 2;
    let sx = cx.saturating_sub(side / 2);
    let sy = cy.saturating_sub(side / 2);
    let mut out = vec![0u8; side * side * 4];
    for y in 0..side {
        for x in 0..side {
            let (ox, oy) = (sx + x, sy + y);
            if ox >= 3 && oy >= 3 && ox < wi - 3 && oy < hi - 3 {
                let s = (oy * wi + ox) * 4;
                let d = (y * side + x) * 4;
                out[d..d + 4].copy_from_slice(&px[s..s + 4]);
            }
        }
    }
    (side as u32, side as u32, out)
}

unsafe fn hbitmap_rgba(hb: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut bm = BITMAP::default();
    let got = GetObjectW(hb.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
    if got == 0 || bm.bmWidth <= 0 {
        let _ = DeleteObject(hb.into());
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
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
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(None);
    let lines = GetDIBits(dc, hb, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    let _ = DeleteObject(hb.into());
    if lines == 0 {
        return None;
    }
    // BGRA -> RGBA. Shell bitmaps carry premultiplied alpha; icons with no alpha
    // channel at all come back with alpha 0 everywhere.
    let any_alpha = buf.chunks_exact(4).any(|p| p[3] != 0);
    let premult = buf.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
    for p in buf.chunks_exact_mut(4) {
        p.swap(0, 2);
        if !any_alpha {
            p[3] = 255;
        } else if premult && p[3] > 0 && p[3] < 255 {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some((w as u32, h as u32, buf))
}

pub(crate) fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().ok()?;
        wr.write_image_data(rgba).ok()?;
    }
    Some(out)
}
