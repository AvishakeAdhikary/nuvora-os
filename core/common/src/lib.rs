//! Types shared by the API service, the privileged helper and the diagnostics tool.
pub mod dl;
pub mod hw;
pub mod manifest;
pub mod memory;
pub mod npu;
pub mod proto;
pub mod screen;
pub mod seal;
pub mod sync;
pub mod vision;
pub mod wav;

use std::path::PathBuf;

/// Directory from an environment variable, or the path used on the device. Tests override these.
fn dir(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| default.into())
}
/// Core state on the data partition.
pub fn state_dir() -> PathBuf {
    dir("NUVORA_STATE", "/data/nuvora")
}
/// Installed apps and their data.
pub fn apps_dir() -> PathBuf {
    dir("NUVORA_APPS", "/data/apps")
}
/// Files shipped in the system image: app manifests and the dashboard.
pub fn share_dir() -> PathBuf {
    dir("NUVORA_SHARE", "/usr/share/nuvora")
}
/// Media library shared by apps.
pub fn media_dir() -> PathBuf {
    dir("NUVORA_MEDIA", "/data/media")
}
pub fn run_dir() -> PathBuf {
    dir("NUVORA_RUN", "/run/nuvora")
}
pub fn helper_socket() -> PathBuf {
    run_dir().join("helper.sock")
}

/// Tell systemd that a `Type=notify` service is ready.
/// Give large blocks back to the system as soon as they are free. By default glibc keeps them:
/// a few logins, at 19 MB each for Argon2, would otherwise hold over 200 MB for good.
pub fn return_memory() {
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 << 10);
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}
pub fn notify_ready() {
    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else { return };
    let Ok(sock) = std::os::unix::net::UnixDatagram::unbound() else { return };
    let name = path.to_string_lossy();
    if let Some(abs) = name.strip_prefix('@') {
        use std::os::linux::net::SocketAddrExt;
        if let Ok(addr) = std::os::unix::net::SocketAddr::from_abstract_name(abs) {
            let _ = sock.send_to_addr(b"READY=1", &addr);
        }
    } else {
        let _ = sock.send_to(b"READY=1", &*name);
    }
}

/// Put bytes `from` to `to` of a file on the disk now, and give back the memory they took. Until then they count as
/// memory of the service that writes: a fast network with a slower disk can fill its limit, and the kernel ends it.
pub fn to_disk(f: &std::fs::File, from: u64, to: u64) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let from = from & !4095;
    let all = libc::SYNC_FILE_RANGE_WAIT_BEFORE | libc::SYNC_FILE_RANGE_WRITE | libc::SYNC_FILE_RANGE_WAIT_AFTER;
    // SAFETY: both calls only take numbers, and the file stays open during them.
    if unsafe { libc::sync_file_range(f.as_raw_fd(), from as i64, (to - from) as i64, all) } != 0 {
        // Not every file system can do it for a part.
        f.sync_data()?;
    }
    unsafe { libc::posix_fadvise(f.as_raw_fd(), from as i64, (to - from) as i64, libc::POSIX_FADV_DONTNEED) };
    Ok(())
}

/// Values from `/etc/nuvora-release`.
pub fn release(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir("NUVORA_RELEASE", "/etc/nuvora-release")).ok()?;
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(|v| v.trim_matches('"').to_owned())
}
