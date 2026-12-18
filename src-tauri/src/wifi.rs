//! Wi-Fi and Bluetooth for Control Center: the list of networks around,
//! joining one (with its password the first time), and switching the Wi-Fi
//! and Bluetooth radios on and off.

use std::sync::Mutex;

use serde::Serialize;
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub ssid: String,
    /// 0 to 100.
    pub signal: u32,
    pub secure: bool,
    pub connected: bool,
    pub saved: bool,
    /// Needs a company login rather than a password: Windows' own settings do that.
    pub enterprise: bool,
}

/// Profiles Panels made this session, so a wrong password can be forgotten again.
static MADE: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Client {
    h: HANDLE,
    iface: GUID,
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.h, None);
        }
    }
}

fn client() -> Option<Client> {
    unsafe {
        let mut ver = 0u32;
        let mut h = HANDLE::default();
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return None;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) != 0 || list.is_null() {
            WlanCloseHandle(h, None);
            return None;
        }
        let n = (*list).dwNumberOfItems;
        let iface = if n > 0 { Some((*list).InterfaceInfo[0].InterfaceGuid) } else { None };
        WlanFreeMemory(list as *const _);
        match iface {
            Some(iface) => Some(Client { h, iface }),
            None => {
                WlanCloseHandle(h, None);
                None
            }
        }
    }
}

fn ssid_text(s: &DOT11_SSID) -> String {
    let n = (s.uSSIDLength as usize).min(32);
    String::from_utf8_lossy(&s.ucSSID[..n]).to_string()
}

fn wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// Networks in range, best first. Also asks the card to look again, so the
/// next call sees fresh results.
pub fn list() -> Vec<Network> {
    let Some(c) = client() else { return Vec::new() };
    let mut out: Vec<Network> = Vec::new();
    unsafe {
        let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        if WlanGetAvailableNetworkList(c.h, &c.iface, 0, None, &mut nl) == 0 && !nl.is_null() {
            let n = (*nl).dwNumberOfItems as usize;
            let first = (*nl).Network.as_ptr();
            for i in 0..n {
                let a = &*first.add(i);
                let ssid = ssid_text(&a.dot11Ssid);
                if ssid.trim().is_empty() {
                    continue;
                }
                let auth = a.dot11DefaultAuthAlgorithm;
                let net = Network {
                    ssid,
                    signal: a.wlanSignalQuality.min(100),
                    secure: a.bSecurityEnabled.as_bool(),
                    connected: a.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    saved: a.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                    enterprise: a.bSecurityEnabled.as_bool()
                        && ![DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA_PSK, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_AUTH_ALGO_80211_OPEN]
                            .contains(&auth),
                };
                // The same network can be listed once per saved profile.
                if let Some(o) = out.iter_mut().find(|o| o.ssid == net.ssid) {
                    o.connected |= net.connected;
                    o.saved |= net.saved;
                    o.signal = o.signal.max(net.signal);
                    continue;
                }
                out.push(net);
            }
            WlanFreeMemory(nl as *const _);
        }
        WlanScan(c.h, &c.iface, None, None, None);
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.saved.cmp(&a.saved)).then(b.signal.cmp(&a.signal)));
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The saved profile for a network, if Windows has one.
fn profile_for(c: &Client, ssid: &str) -> Option<(String, DOT11_AUTH_ALGORITHM, DOT11_CIPHER_ALGORITHM, bool)> {
    unsafe {
        let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        if WlanGetAvailableNetworkList(c.h, &c.iface, 0, None, &mut nl) != 0 || nl.is_null() {
            return None;
        }
        let n = (*nl).dwNumberOfItems as usize;
        let first = (*nl).Network.as_ptr();
        let mut found = None;
        let mut fallback = None;
        for i in 0..n {
            let a = &*first.add(i);
            if ssid_text(&a.dot11Ssid) != ssid {
                continue;
            }
            let prof = wide(&a.strProfileName);
            let entry = (prof.clone(), a.dot11DefaultAuthAlgorithm, a.dot11DefaultCipherAlgorithm, a.bSecurityEnabled.as_bool());
            if !prof.is_empty() {
                found = Some(entry);
                break;
            }
            fallback.get_or_insert(entry);
        }
        WlanFreeMemory(nl as *const _);
        found.or(fallback)
    }
}

/// Join a network. A saved one just connects; a new one needs its password
/// (none for open networks). Ok means Windows is trying; check `list` to
/// see if it worked.
pub fn connect(ssid: &str, password: Option<&str>) -> Result<(), String> {
    let c = client().ok_or("No Wi-Fi adapter")?;
    let (mut prof, auth, cipher, secure) = profile_for(&c, ssid).ok_or("That network isn't in range any more")?;
    unsafe {
        if prof.is_empty() {
            let (a, e) = if !secure {
                ("open", "none")
            } else if auth == DOT11_AUTH_ALGO_WPA3_SAE {
                ("WPA3SAE", "AES")
            } else if auth == DOT11_AUTH_ALGO_WPA_PSK {
                ("WPAPSK", if cipher == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" })
            } else if auth == DOT11_AUTH_ALGO_RSNA_PSK {
                ("WPA2PSK", if cipher == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" })
            } else {
                return Err("This network needs a sign-in. Use Wi-Fi settings.".into());
            };
            let key = if secure {
                let p = password.unwrap_or("");
                if p.len() < 8 {
                    return Err("The password is at least 8 characters".into());
                }
                format!(
                    "<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
                    esc(p)
                )
            } else {
                String::new()
            };
            let hex: String = ssid.as_bytes().iter().map(|b| format!("{b:02X}")).collect();
            let xml = format!(
                "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{a}</authentication><encryption>{e}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>",
                name = esc(ssid)
            );
            let mut reason = 0u32;
            let r = WlanSetProfile(c.h, &c.iface, 0, &HSTRING::from(xml), PCWSTR::null(), true, None, &mut reason);
            if r != 0 {
                return Err("Windows didn't accept that network's settings".into());
            }
            prof = ssid.to_string();
            MADE.lock().unwrap().push(prof.clone());
        }
        let name = HSTRING::from(prof.as_str());
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(name.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        if WlanConnect(c.h, &c.iface, &params, None) != 0 {
            return Err("Couldn't connect".into());
        }
    }
    Ok(())
}

/// Joining didn't work: if Panels saved this network a moment ago (so the
/// password was probably wrong), forget it again.
pub fn forget_new(ssid: &str) {
    let mut made = MADE.lock().unwrap();
    if !made.iter().any(|m| m == ssid) {
        return;
    }
    made.retain(|m| m != ssid);
    if let Some(c) = client() {
        unsafe {
            WlanDeleteProfile(c.h, &c.iface, &HSTRING::from(ssid), None);
        }
    }
}

pub fn disconnect() {
    if let Some(c) = client() {
        unsafe {
            WlanDisconnect(c.h, &c.iface, None);
        }
    }
}

// ---------------------------------------------------------------- radios

fn radio(kind: RadioKind) -> Option<Radio> {
    let _ = Radio::RequestAccessAsync().ok()?.get();
    let all = Radio::GetRadiosAsync().ok()?.get().ok()?;
    (0..all.Size().ok()?).filter_map(|i| all.GetAt(i).ok()).find(|r| r.Kind().ok() == Some(kind))
}

/// Is the radio on? None when the computer doesn't have one.
pub fn radio_on(kind: &str) -> Option<bool> {
    let r = radio(if kind == "bluetooth" { RadioKind::Bluetooth } else { RadioKind::WiFi })?;
    Some(r.State().ok()? == RadioState::On)
}

pub fn set_radio(kind: &str, on: bool) -> bool {
    let Some(r) = radio(if kind == "bluetooth" { RadioKind::Bluetooth } else { RadioKind::WiFi }) else {
        return false;
    };
    r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })
        .and_then(|a| a.get())
        .is_ok()
}

