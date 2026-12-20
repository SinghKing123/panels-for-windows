use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub pins: Vec<String>,
    pub hide_taskbar: bool,
    pub autostart: bool,
    pub seeded: bool,
    /// The Dock slides away while an app window reaches under it; pushing
    /// the pointer against the bottom edge calls it back.
    pub dock_autohide: bool,
    /// The top bar slides away while an app window reaches under it, and
    /// stays away until the top of the screen is clear.
    pub bar_autohide: bool,
    /// Desktop icons in columns from the top-right, Recycle Bin in the Dock.
    pub mac_desktop: bool,
    /// The wallpaper that was set before Panels changed it, to offer it back.
    pub orig_wallpaper: Option<String>,
    /// Apps pinned to Start (empty: the Dock's apps and the ones you use most).
    pub start_pins: Vec<String>,
    /// The Windows key opens the Panels Start menu (and Win+S search, Win+A
    /// Control Center).
    pub start_menu: bool,
    /// Alt+Tab shows the Panels switcher.
    pub alt_tab: bool,
    /// The volume keys show the Panels pop-up.
    pub volume_popup: bool,
    /// The apps' tray icons sit in the top bar.
    pub tray_icons: bool,
    /// The first-run tour has been seen (finished or skipped).
    pub toured: bool,
    /// Recent folders and files in a glass bar beside the Dock.
    pub files_bar: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            pins: Vec::new(),
            hide_taskbar: true,
            autostart: false,
            seeded: false,
            dock_autohide: true,
            bar_autohide: true,
            mac_desktop: true,
            orig_wallpaper: None,
            start_pins: Vec::new(),
            start_menu: true,
            alt_tab: true,
            volume_popup: true,
            tray_icons: true,
            toured: false,
            files_bar: true,
        }
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("config.json")
}

pub fn load(dir: &Path) -> Config {
    std::fs::read_to_string(file(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, c: &Config) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(s) = serde_json::to_string_pretty(c) {
        let _ = std::fs::write(file(dir), s);
    }
}

/// First-run dock: common apps that are actually installed here.
pub fn default_pins(idx: &crate::shell::Index) -> Vec<String> {
    let wanted = [
        "Microsoft.Windows.Explorer",
        "Chrome",
        "MSEdge",
        "Spotify",
        "C:\\Bambu Studio\\bambu-studio.exe",
        "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
        "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    ];
    let mut out: Vec<String> = Vec::new();
    for w in wanted {
        if let Some(&i) = idx.by_id.get(&w.to_lowercase()) {
            let id = idx.apps[i].id.clone();
            // Only one browser by default: Chrome if present, else Edge.
            if id == "MSEdge" && out.iter().any(|p| p == "Chrome") {
                continue;
            }
            out.push(id);
        }
    }
    out
}
