//! What the small OLED and the text console show without anybody being signed in.
use crate::hw;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::PathBuf;

/// Written by the dashboard service once a minute. Everything else is read from the system directly.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shared {
    /// Nobody has made the owner's account yet.
    pub setup: bool,
    pub running: u32,
    pub installed: u32,
    /// Fingerprint of the authority that signs the dashboard's certificate.
    pub authority: String,
    /// Level and text, the worst first.
    pub alerts: Vec<(String, String)>,
}
pub fn shared_file() -> PathBuf {
    std::env::var_os("NUVORA_SHARED").map(PathBuf::from).unwrap_or_else(|| "/run/nuvorad/status.json".into())
}
pub fn shared() -> Option<Shared> {
    serde_json::from_slice(&std::fs::read(shared_file()).ok()?).ok()
}
/// The one-time code, which may only be shown on something that is plugged into the board.
pub fn setup_code() -> Option<String> {
    let f = std::env::var_os("NUVORA_CODE").map(PathBuf::from).unwrap_or_else(|| "/run/nuvora-screen/code".into());
    Some(std::fs::read_to_string(f).ok()?.trim().to_owned()).filter(|c| !c.is_empty())
}
/// Addresses other computers can use, the wired one first.
pub fn addresses() -> Vec<(String, IpAddr)> {
    let mut v = vec![];
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return v;
    }
    let mut at = head;
    while let Some(a) = unsafe { at.as_ref() } {
        at = a.ifa_next;
        let name = unsafe { std::ffi::CStr::from_ptr(a.ifa_name) }.to_string_lossy().into_owned();
        let Some(s) = (unsafe { a.ifa_addr.as_ref() }) else { continue };
        let ip = match s.sa_family as i32 {
            libc::AF_INET => IpAddr::from(unsafe { (*a.ifa_addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr }.to_ne_bytes()),
            libc::AF_INET6 => IpAddr::from(unsafe { (*a.ifa_addr.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr }),
            _ => continue,
        };
        // Bridges of apps and addresses that only work on one cable help nobody.
        let inside = ["lo", "ve-", "docker", "hassio", "veth", "br-", "nvo"].iter().any(|p| name.starts_with(p));
        let local = matches!(ip, IpAddr::V6(x) if x.segments()[0] & 0xffc0 == 0xfe80) || matches!(ip, IpAddr::V4(x) if x.is_link_local());
        if !inside && !local && !ip.is_loopback() {
            v.push((name, ip));
        }
    }
    unsafe { libc::freeifaddrs(head) };
    v.sort_by_key(|(n, ip)| (ip.is_ipv6(), !n.starts_with('e'), n.clone()));
    v
}
/// Hour and minute here.
pub fn clock() -> (u32, u32) {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        (t.tm_hour as u32, t.tm_min as u32)
    }
}
pub fn hottest() -> Option<f32> {
    hw::temperatures().into_iter().map(|t| t.celsius).max_by(f32::total_cmp)
}
/// `3 d 4 h`, `4 h 5 min` or `6 min`.
pub fn uptime() -> String {
    let m = (hw::uptime().unwrap_or(0.0) / 60.0) as u64;
    if m >= 1440 { format!("{} d {} h", m / 1440, m % 1440 / 60) } else if m >= 60 { format!("{} h {} min", m / 60, m % 60) } else { format!("{m} min") }
}
