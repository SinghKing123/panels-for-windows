//! One background thread that watches the system (windows, volume, battery,
//! network, media, brightness, wallpaper) and pushes a single `State` to every
//! Panels window whenever something changes. It also carries out system
//! commands (set volume, play/pause...) so all COM work stays on one thread.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{w, BSTR, PCWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as MediaManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Storage::Streams::DataReader;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::core::Interface;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl2,
    IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};

use crate::{shell, win, Shared};

pub enum Cmd {
    Volume(f32),
    Mute(bool),
    Brightness(u8),
    Media(String),
    /// A volume key (mute, down, up) was pressed.
    VolumeKey(u32),
    Refresh,
    /// The apps playing sound, for the volume mixer.
    Mixer(Sender<Vec<AppSound>>),
    /// One app's volume (by its app key), or its mute.
    MixerVolume(String, f32),
    MixerMute(String, bool),
}

/// An app in the volume mixer (all its audio streams together).
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppSound {
    pub key: String,
    pub name: String,
    pub vol: f32,
    pub muted: bool,
    /// Making sound right now.
    pub active: bool,
}

#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WinOut {
    pub hwnd: isize,
    pub title: String,
    pub key: String,
    pub name: String,
    pub min: bool,
}

#[derive(Serialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub present: bool,
    pub percent: u8,
    pub plugged: bool,
    pub charging: bool,
    pub saver: bool,
}

#[derive(Serialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Net {
    pub kind: String,
    pub name: String,
    pub bars: u8,
    pub internet: bool,
}

#[derive(Serialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub app: String,
    pub art: u32,
}

#[derive(Serialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub windows: Vec<WinOut>,
    pub fg_key: String,
    pub fg_name: String,
    /// The app window last in front (0: the desktop).
    pub fg_hwnd: isize,
    pub volume: f32,
    pub muted: bool,
    pub battery: Battery,
    pub net: Net,
    pub media: Option<Media>,
    pub brightness: Option<u8>,
    pub fullscreen: bool,
    pub taskbar_hidden: bool,
    pub wallpaper: String,
    /// Items in the Recycle Bin.
    pub trash: u64,
    /// The Wi-Fi and Bluetooth radios (None: this computer has none).
    pub wifi_radio: Option<bool>,
    pub bluetooth: Option<bool>,
    /// Windows is in dark mode.
    pub dark: bool,
    /// Keep awake is on.
    pub awake: bool,
    pub timer: Option<crate::tools::Timer>,
}

pub fn start(app: AppHandle) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel::<Cmd>();
    std::thread::Builder::new()
        .name("panels-sys".into())
        .spawn(move || run(app, rx))
        .expect("sys thread");
    tx
}

struct Ctx {
    app: AppHandle,
    own_pid: u32,
    per_hwnd: HashMap<isize, (Option<String>, Option<String>)>,
    names: HashMap<String, String>,
    media_mgr: Option<MediaManager>,
    media_key: String,
    art_ver: u32,
    wmi: Option<IWbemServices>,
    wmi_failed: bool,
    last_fg_key: String,
    last_fg_name: String,
    last_fg_hwnd: isize,
}

fn run(app: AppHandle, rx: Receiver<Cmd>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED).ok();
    }
    let mut cx = Ctx {
        app: app.clone(),
        own_pid: std::process::id(),
        per_hwnd: HashMap::new(),
        names: HashMap::new(),
        media_mgr: None,
        media_key: String::new(),
        art_ver: 0,
        wmi: None,
        wmi_failed: false,
        last_fg_key: String::new(),
        last_fg_name: "Desktop".into(),
        last_fg_hwnd: 0,
    };
    let mut st = State::default();
    let mut last_json = String::new();
    let mut tick: u64 = 0;
    let mut slow_at = Instant::now() - Duration::from_secs(10);
    let mut mid_at = Instant::now() - Duration::from_secs(10);
    let mut was_full: Option<(i32, i32, i32, i32)> = None;
    let mut was_layout: isize = 0;
    let mut desk = crate::desktop::stamp();

    loop {
        let mut force_slow = false;
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(cmd) => {
                handle(&mut cx, cmd, &mut st);
                force_slow = true;
                // Drain anything else queued (slider drags send a lot).
                while let Ok(c) = rx.try_recv() {
                    handle(&mut cx, c, &mut st);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        tick += 1;

        win::enforce_taskbar();
        st.taskbar_hidden = win::taskbar_hidden();
        st.awake = crate::tools::awake();
        st.timer = crate::tools::timer();
        windows_and_focus(&mut cx, &mut st);

        if tick % 8 == 0 {
            win::enforce_taskbar_state();
            win::enforce_work_areas();
        }

        // A fullscreen app (game, video) gets its whole screen: that screen's
        // bar and Dock step aside.
        let fg = win::foreground();
        let strips = crate::strips();
        let full = if fg != 0 && !crate::is_ours(&app, fg) {
            strips.iter().map(|s| s.mon.rect()).find(|r| win::covers_monitor(fg, *r))
        } else {
            None
        };
        let layout = strips.iter().map(|s| s.bar_h).sum::<isize>();
        if full != was_full || layout != was_layout {
            was_full = full;
            was_layout = layout;
            crate::edge::set_fullscreen(full);
            for s in &strips {
                let r = s.mon.rect();
                win::show_noactivate(s.bar_h, crate::edge::visible(&s.bar, r));
                win::show_noactivate(s.dock_h, crate::edge::visible(&s.dock, r));
            }
        }
        st.fullscreen = full.is_some();

        if force_slow || mid_at.elapsed() >= Duration::from_millis(900) {
            mid_at = Instant::now();
            read_volume(&mut st);
            read_battery(&mut st);
            read_media(&mut cx, &mut st);
        }
        if force_slow || slow_at.elapsed() >= Duration::from_secs(4) {
            slow_at = Instant::now();
            read_net(&mut st);
            st.wallpaper = wallpaper_stamp();
            if let Some(b) = read_brightness(&mut cx) {
                st.brightness = Some(b);
            }
            st.trash = trash_count();
            st.wifi_radio = crate::wifi::radio_on("wifi");
            st.bluetooth = crate::wifi::radio_on("bluetooth");
            st.dark = win::dark_mode();
            // Files added to or removed from the desktop: tidy it again.
            let d = crate::desktop::stamp();
            if d != desk {
                desk = d;
                let _ = app.emit("desktop:changed", ());
                crate::tidy_later(&app, 1200);
            }
        }

        let json = serde_json::to_string(&st).unwrap_or_default();
        if json != last_json || tick % 40 == 0 {
            if json != last_json {
                last_json = json;
                if let Some(sh) = app.try_state::<Shared>() {
                    *sh.state.lock().unwrap() = st.clone();
                }
                let _ = app.emit("panels:state", &st);
                // A window opened or closed under open previews: redraw them.
                if crate::peek::is_open() {
                    let a = app.clone();
                    std::thread::spawn(move || crate::peek::refresh(&a));
                }
            }
        }
    }
}

fn handle(cx: &mut Ctx, cmd: Cmd, st: &mut State) {
    match cmd {
        Cmd::Volume(v) => {
            if let Some(ep) = endpoint() {
                unsafe {
                    let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                    if v > 0.0 {
                        let _ = ep.SetMute(false, std::ptr::null());
                    }
                }
            }
        }
        Cmd::Mute(m) => {
            if let Some(ep) = endpoint() {
                unsafe {
                    let _ = ep.SetMute(m, std::ptr::null());
                }
            }
        }
        Cmd::Mixer(reply) => {
            let _ = reply.send(mixer(cx));
        }
        Cmd::MixerVolume(key, v) => {
            let v = v.clamp(0.0, 1.0);
            for (k, _, _, vol) in audio_sessions(cx) {
                if k == key {
                    unsafe {
                        let _ = vol.SetMasterVolume(v, std::ptr::null());
                        if v > 0.0 {
                            let _ = vol.SetMute(false, std::ptr::null());
                        }
                    }
                }
            }
        }
        Cmd::MixerMute(key, m) => {
            for (k, _, _, vol) in audio_sessions(cx) {
                if k == key {
                    unsafe {
                        let _ = vol.SetMute(m, std::ptr::null());
                    }
                }
            }
        }
        Cmd::Brightness(b) => {
            set_brightness(cx, b);
            st.brightness = Some(b);
        }
        Cmd::Media(op) => {
            if let Some(s) = current_session(cx) {
                let _ = match op.as_str() {
                    "next" => s.TrySkipNextAsync().and_then(|a| a.get()),
                    "prev" => s.TrySkipPreviousAsync().and_then(|a| a.get()),
                    _ => s.TryTogglePlayPauseAsync().and_then(|a| a.get()),
                };
            }
        }
        Cmd::VolumeKey(vk) => {
            if let Some(ep) = endpoint() {
                unsafe {
                    let cur = ep.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                    let muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    // Steps of 2%, like Windows.
                    let step = |d: f32| (((cur * 50.0).round() + d) / 50.0).clamp(0.0, 1.0);
                    match vk {
                        0xAD => {
                            let _ = ep.SetMute(!muted, std::ptr::null());
                        }
                        0xAE => {
                            let _ = ep.SetMasterVolumeLevelScalar(step(-1.0), std::ptr::null());
                        }
                        _ => {
                            let _ = ep.SetMasterVolumeLevelScalar(step(1.0), std::ptr::null());
                            if muted {
                                let _ = ep.SetMute(false, std::ptr::null());
                            }
                        }
                    }
                    st.volume = ep.GetMasterVolumeLevelScalar().unwrap_or(cur);
                    st.muted = ep.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    crate::osd_volume(&cx.app, st.volume, st.muted);
                }
            }
        }
        Cmd::Refresh => {}
    }
}

// ---------------------------------------------------------------- windows

fn windows_and_focus(cx: &mut Ctx, st: &mut State) {
    let idx = shell::index();
    let raws = win::app_windows(cx.own_pid);
    let live: std::collections::HashSet<isize> = raws.iter().map(|r| r.hwnd).collect();
    cx.per_hwnd.retain(|h, _| live.contains(h));

    let mut out = Vec::with_capacity(raws.len());
    for r in &raws {
        let (aumid, exe) = cx
            .per_hwnd
            .entry(r.hwnd)
            .or_insert_with(|| {
                let mut aumid = win::aumid_of(r.hwnd);
                let mut pid = r.pid;
                if r.class == "ApplicationFrameWindow" {
                    if let Some(p) = win::uwp_child_pid(r.hwnd, r.pid) {
                        pid = p;
                    }
                }
                let exe = win::exe_of_pid(pid);
                if aumid.is_none() {
                    aumid = win::aumid_of_pid(pid);
                }
                (aumid, exe)
            })
            .clone();
        if aumid.is_none() && r.class == "ApplicationFrameWindow" {
            // A suspended UWP frame without its app yet: skip until it settles.
            if exe.as_deref().map(|e| e.to_lowercase().ends_with("applicationframehost.exe")).unwrap_or(true) {
                cx.per_hwnd.remove(&r.hwnd);
                continue;
            }
        }
        let (key, name) = key_for(cx, &idx, aumid.as_deref(), exe.as_deref());
        out.push(WinOut { hwnd: r.hwnd, title: r.title.clone(), key, name, min: r.minimized });
    }

    let fg = win::foreground();
    if fg != 0 && fg == crate::desk_hwnd() {
        cx.last_fg_key.clear();
        cx.last_fg_name = "Desktop".into();
        cx.last_fg_hwnd = 0;
    } else if fg != 0 && !crate::is_ours(&cx.app, fg) {
        if let Some(w) = out.iter().find(|w| w.hwnd == fg) {
            cx.last_fg_key = w.key.clone();
            cx.last_fg_name = w.name.clone();
            cx.last_fg_hwnd = fg;
        } else {
            let class = win::class_of(win::hwnd(fg));
            if class == "Progman" || class == "WorkerW" {
                cx.last_fg_key.clear();
                cx.last_fg_name = "Desktop".into();
                cx.last_fg_hwnd = 0;
            }
        }
    }
    // The window closed: the name stays until the next one comes forward.
    if cx.last_fg_hwnd != 0 && !out.iter().any(|w| w.hwnd == cx.last_fg_hwnd) {
        cx.last_fg_hwnd = 0;
    }
    st.fg_key = cx.last_fg_key.clone();
    st.fg_name = cx.last_fg_name.clone();
    st.fg_hwnd = cx.last_fg_hwnd;
    st.windows = out;
}

fn key_for(cx: &mut Ctx, idx: &shell::Index, aumid: Option<&str>, exe: Option<&str>) -> (String, String) {
    if let Some(a) = aumid {
        if let Some(&i) = idx.by_id.get(&a.to_lowercase()) {
            return (idx.apps[i].id.clone(), idx.apps[i].name.clone());
        }
    }
    if let Some(e) = exe {
        if let Some(&i) = idx.by_path.get(&e.to_lowercase()) {
            return (idx.apps[i].id.clone(), idx.apps[i].name.clone());
        }
    }
    let exe = exe.unwrap_or("unknown");
    let name = cx
        .names
        .entry(exe.to_string())
        .or_insert_with(|| {
            shell::file_description(exe).unwrap_or_else(|| {
                let stem = std::path::Path::new(exe)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "App".into());
                let mut c = stem.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => stem,
                }
            })
        })
        .clone();
    match aumid {
        Some(a) => (a.to_string(), name),
        None => (format!("exe:{}", exe), name),
    }
}

// ---------------------------------------------------------------- audio

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

fn read_volume(st: &mut State) {
    if let Some(ep) = endpoint() {
        unsafe {
            if let Ok(v) = ep.GetMasterVolumeLevelScalar() {
                st.volume = (v * 100.0).round() / 100.0;
            }
            if let Ok(m) = ep.GetMute() {
                st.muted = m.as_bool();
            }
        }
    }
}

/// Every audio stream on the default output: its app (key and name), whether
/// it is playing now, and its volume control.
fn audio_sessions(cx: &mut Ctx) -> Vec<(String, String, bool, ISimpleAudioVolume)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return out;
        };
        let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) else { return out };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(list) = mgr.GetSessionEnumerator() else { return out };
        let n = list.GetCount().unwrap_or(0);
        let idx = shell::index();
        for i in 0..n {
            let Ok(c) = list.GetSession(i) else { continue };
            let state = c.GetState().unwrap_or(AudioSessionStateExpired);
            if state == AudioSessionStateExpired {
                continue;
            }
            let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
            let Ok(vol) = c.cast::<ISimpleAudioVolume>() else { continue };
            let (key, name) = if c2.IsSystemSoundsSession() == S_OK {
                ("sys:sounds".to_string(), "System sounds".to_string())
            } else {
                let pid = c2.GetProcessId().unwrap_or(0);
                if pid == 0 || pid == cx.own_pid {
                    continue;
                }
                let Some(exe) = win::exe_of_pid(pid) else { continue };
                key_for(cx, &idx, None, Some(&exe))
            };
            out.push((key, name, state == AudioSessionStateActive, vol));
        }
    }
    out
}

/// The volume mixer's list: one entry per app, the ones playing first, then
/// by name, with System sounds last.
fn mixer(cx: &mut Ctx) -> Vec<AppSound> {
    let mut out: Vec<AppSound> = Vec::new();
    for (key, name, active, vol) in audio_sessions(cx) {
        let (v, m) = unsafe {
            (vol.GetMasterVolume().unwrap_or(1.0), vol.GetMute().map(|b| b.as_bool()).unwrap_or(false))
        };
        if let Some(a) = out.iter_mut().find(|a| a.key == key) {
            if active && !a.active {
                a.vol = v;
            }
            a.active |= active;
            a.muted &= m;
        } else {
            out.push(AppSound { key, name, vol: (v * 100.0).round() / 100.0, muted: m, active });
        }
    }
    out.sort_by(|a, b| {
        let sys = |x: &AppSound| x.key == "sys:sounds";
        sys(a)
            .cmp(&sys(b))
            .then(b.active.cmp(&a.active))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

// ---------------------------------------------------------------- power

fn read_battery(st: &mut State) {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_ok() {
        let present = s.BatteryFlag != 128 && s.BatteryFlag != 255 && s.BatteryLifePercent != 255;
        st.battery = Battery {
            present,
            percent: if s.BatteryLifePercent == 255 { 0 } else { s.BatteryLifePercent },
            plugged: s.ACLineStatus == 1,
            charging: s.BatteryFlag & 8 != 0 || (s.ACLineStatus == 1 && s.BatteryLifePercent < 100),
            saver: s.SystemStatusFlag == 1,
        };
    }
}

// ---------------------------------------------------------------- network

fn read_net(st: &mut State) {
    let r = (|| -> windows::core::Result<Net> {
        let p = NetworkInformation::GetInternetConnectionProfile()?;
        let level = p.GetNetworkConnectivityLevel()?;
        let wlan = p.IsWlanConnectionProfile().unwrap_or(false);
        let name = if wlan {
            p.WlanConnectionProfileDetails()
                .and_then(|d| d.GetConnectedSsid())
                .map(|s| s.to_string())
                .unwrap_or_default()
        } else {
            p.ProfileName().map(|s| s.to_string()).unwrap_or_default()
        };
        let bars = p.GetSignalBars().and_then(|r| r.Value()).unwrap_or(if wlan { 3 } else { 5 });
        Ok(Net {
            kind: if wlan { "wifi".into() } else { "ethernet".into() },
            name,
            bars,
            internet: level == NetworkConnectivityLevel::InternetAccess,
        })
    })();
    st.net = r.unwrap_or(Net { kind: "none".into(), name: String::new(), bars: 0, internet: false });
    if st.net.kind == "wifi" {
        if let Some(w) = crate::demo().and_then(|d| d.wifi) {
            st.net.name = w;
        }
    }
}

// ---------------------------------------------------------------- media

fn current_session(cx: &mut Ctx) -> Option<Session> {
    if cx.media_mgr.is_none() {
        cx.media_mgr = MediaManager::RequestAsync().and_then(|a| a.get()).ok();
    }
    cx.media_mgr.as_ref()?.GetCurrentSession().ok()
}

fn read_media(cx: &mut Ctx, st: &mut State) {
    let Some(s) = current_session(cx) else {
        st.media = None;
        return;
    };
    let props = match s.TryGetMediaPropertiesAsync().and_then(|a| a.get()) {
        Ok(p) => p,
        Err(_) => {
            st.media = None;
            return;
        }
    };
    let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
    if title.is_empty() {
        st.media = None;
        return;
    }
    let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    let playing = s
        .GetPlaybackInfo()
        .and_then(|i| i.PlaybackStatus())
        .map(|p| p == Playback::Playing)
        .unwrap_or(false);
    let app = s.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default();
    let key = format!("{}\u{1}{}", title, artist);
    if key != cx.media_key {
        cx.media_key = key;
        let bytes = (|| -> windows::core::Result<Vec<u8>> {
            let r = props.Thumbnail()?;
            let stream = r.OpenReadAsync()?.get()?;
            let size = stream.Size()? as u32;
            let reader = DataReader::CreateDataReader(&stream)?;
            reader.LoadAsync(size)?.get()?;
            let mut buf = vec![0u8; size as usize];
            reader.ReadBytes(&mut buf)?;
            Ok(buf)
        })()
        .unwrap_or_default();
        if let Some(sh) = cx.app.try_state::<Shared>() {
            *sh.art.lock().unwrap() = bytes;
        }
        cx.art_ver += 1;
    }
    st.media = Some(Media { title, artist, playing, app, art: cx.art_ver });
}

// ---------------------------------------------------------------- brightness (WMI)

fn wmi(cx: &mut Ctx) -> Option<IWbemServices> {
    if cx.wmi.is_none() && !cx.wmi_failed {
        let r = unsafe {
            (|| -> windows::core::Result<IWbemServices> {
                let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
                let svc = loc.ConnectServer(
                    &BSTR::from("ROOT\\WMI"),
                    &BSTR::new(),
                    &BSTR::new(),
                    &BSTR::new(),
                    0,
                    &BSTR::new(),
                    None,
                )?;
                let _ = CoSetProxyBlanket(
                    &svc,
                    10,
                    0,
                    PCWSTR::null(),
                    RPC_C_AUTHN_LEVEL_CALL,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                );
                Ok(svc)
            })()
        };
        match r {
            Ok(s) => cx.wmi = Some(s),
            Err(_) => cx.wmi_failed = true,
        }
    }
    cx.wmi.clone()
}

fn first_object(svc: &IWbemServices, query: &str) -> Option<IWbemClassObject> {
    unsafe {
        let en = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut n = 0u32;
        let _ = en.Next(WBEM_INFINITE, &mut objs, &mut n);
        objs[0].take()
    }
}

fn read_brightness(cx: &mut Ctx) -> Option<u8> {
    let svc = wmi(cx)?;
    let obj = first_object(&svc, "SELECT CurrentBrightness FROM WmiMonitorBrightness")?;
    unsafe {
        let mut v = VARIANT::default();
        obj.Get(w!("CurrentBrightness"), 0, &mut v, None, None).ok()?;
        let n = i32::try_from(&v).ok()?;
        Some(n.clamp(0, 100) as u8)
    }
}

fn set_brightness(cx: &mut Ctx, level: u8) {
    let Some(svc) = wmi(cx) else { return };
    let Some(inst) = first_object(&svc, "SELECT * FROM WmiMonitorBrightnessMethods") else { return };
    unsafe {
        let _ = (|| -> windows::core::Result<()> {
            let mut pv = VARIANT::default();
            inst.Get(w!("__PATH"), 0, &mut pv, None, None)?;
            let path = BSTR::try_from(&pv)?;
            let mut class: Option<IWbemClassObject> = None;
            svc.GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&mut class),
                None,
            )?;
            let class = class.ok_or_else(windows::core::Error::empty)?;
            let mut in_def: Option<IWbemClassObject> = None;
            class.GetMethod(w!("WmiSetBrightness"), 0, &mut in_def, std::ptr::null_mut())?;
            let inp = in_def.ok_or_else(windows::core::Error::empty)?.SpawnInstance(0)?;
            inp.Put(w!("Timeout"), 0, &VARIANT::from(1i32), 0)?;
            inp.Put(w!("Brightness"), 0, &VARIANT::from(level as i32), 0)?;
            svc.ExecMethod(
                &path,
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &inp,
                None,
                None,
            )?;
            Ok(())
        })();
    }
}

// ---------------------------------------------------------------- trash

fn trash_count() -> u64 {
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe {
        if SHQueryRecycleBinW(PCWSTR::null(), &mut q).is_ok() {
            q.i64NumItems.max(0) as u64
        } else {
            0
        }
    }
}

// ---------------------------------------------------------------- wallpaper

pub fn wallpaper_stamp() -> String {
    let path = win::wallpaper_path().unwrap_or_default();
    let mtime = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let style = win::reg_string(w!("Control Panel\\Desktop"), w!("WallpaperStyle")).unwrap_or_default();
    let tile = win::reg_string(w!("Control Panel\\Desktop"), w!("TileWallpaper")).unwrap_or_default();
    let color = win::reg_string(w!("Control Panel\\Colors"), w!("Background")).unwrap_or_default();
    format!("{}|{}|{}|{}|{}", path, mtime, style, tile, color)
}

