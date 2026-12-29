//! Graphics cards of a PC, and NVIDIA's driver. The open kernel module is part of the image. The closed libraries and
//! firmware that it needs come from NVIDIA, pinned by SHA-256, and only after the owner has accepted the licence.
use crate::{Progress, apps, unit, util};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FILE: &str = "graphics.json";
/// A card with less has no memory of its own that is worth using for a model.
const OWN_MEMORY: u32 = 2048;
/// What Vulkan, video conversion and the status need. The rest of the package stays out.
const PARTS: [&str; 15] = [
    "libEGL_nvidia.so.*", "libnvidia-eglcore.so.*", "libnvidia-gpucomp.so.*", "libnvidia-glsi.so.*", "libnvidia-glvkspirv.so.*",
    "libnvidia-tls.so.*", "libnvidia-allocator.so.*", "libcuda.so.*", "libnvidia-ptxjitcompiler.so.*", "libnvidia-encode.so.*",
    "libnvcuvid.so.*", "libnvidia-ml.so.*", "nvidia-smi", "LICENSE", "firmware/*",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    on: bool,
    /// Why the driver could not be started last time.
    why: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
struct Card {
    slot: String,
    name: String,
    maker: String,
    driver: Option<String>,
    memory_mb: Option<u32>,
    used_mb: Option<u32>,
    load: Option<u8>,
    celsius: Option<f32>,
}

/// Version and SHA-256 of the package that fits the kernel module in this image.
fn package() -> Option<(String, String)> {
    let t = std::fs::read_to_string(common::share_dir().join("nvidia")).ok()?;
    let (v, sum) = t.trim().split_once(' ')?;
    Some((v.into(), sum.into()))
}
fn store() -> PathBuf {
    common::state_dir().join("nvidia")
}
fn dir() -> Option<PathBuf> {
    Some(store().join(package()?.0))
}
fn secure_boot() -> bool {
    std::fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c").is_ok_and(|b| b.last() == Some(&1))
}
/// The libraries, when the driver is switched on and works.
fn ready() -> Option<PathBuf> {
    let d = dir()?;
    (Path::new("/dev/nvidiactl").exists() && d.join("lib/libnvidia-ml.so.1").exists() && util::load::<Saved>(FILE).on).then_some(d)
}

fn pci(text: &str) -> Vec<Card> {
    text.split("\n\n").filter_map(|b| {
        let f = |k: &str| b.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_owned());
        ["VGA", "3D", "Display"].iter().any(|c| f("Class:").is_some_and(|x| x.starts_with(c))).then_some(())?;
        Some(Card { slot: f("Slot:")?, name: f("Device:")?, maker: f("Vendor:")?, ..Card::default() })
    }).collect()
}
/// `slot, name, total, used, load, temperature` for each card.
fn smi(text: &str, cards: &mut [Card]) {
    for l in text.lines() {
        let v: Vec<&str> = l.split(',').map(str::trim).collect();
        let [slot, name, total, used, load, heat] = v[..] else { continue };
        // nvidia-smi writes the domain with eight digits, the kernel with four.
        let slot = slot.to_lowercase();
        let Some(c) = cards.iter_mut().find(|c| slot.ends_with(&c.slot)) else { continue };
        (c.name, c.memory_mb, c.used_mb, c.load, c.celsius) = (name.into(), total.parse().ok(), used.parse().ok(), load.parse().ok(), heat.parse().ok());
    }
}
fn find() -> Vec<Card> {
    let mut cards = util::run("lspci", &["-Dvmm"]).map(|t| pci(&t)).unwrap_or_default();
    for c in &mut cards {
        let at = Path::new("/sys/bus/pci/devices").join(&c.slot);
        let num = |f: &str| std::fs::read_to_string(at.join(f)).ok().and_then(|t| t.trim().parse::<u64>().ok());
        c.driver = std::fs::read_link(at.join("driver")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        c.memory_mb = num("mem_info_vram_total").map(|b| (b >> 20) as u32);
        c.used_mb = num("mem_info_vram_used").map(|b| (b >> 20) as u32);
        c.load = num("gpu_busy_percent").map(|n| n.min(100) as u8);
    }
    if let Some(d) = ready() {
        match ask(&d, &["--query-gpu=pci.bus_id,name,memory.total,memory.used,utilization.gpu,temperature.gpu", "--format=csv,noheader,nounits"]) {
            Ok(t) => smi(&t, &mut cards),
            Err(e) => eprintln!("nvidia-smi: {e:#}"),
        }
    }
    cards
}
fn ask(d: &Path, args: &[&str]) -> Result<String> {
    let (lib, bin) = (format!("LD_LIBRARY_PATH={}", d.join("lib").display()), d.join("nvidia-smi").display().to_string());
    util::run("timeout", &[&["20", "env", &lib, &bin], args].concat())
}
/// The dashboard asks every few seconds and from several windows. One answer serves them all.
fn cards() -> Vec<Card> {
    static LAST: Mutex<Option<(Instant, Vec<Card>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, c)) = &*last && t.elapsed() < Duration::from_secs(4) {
        return c.clone();
    }
    let c = find();
    *last = Some((Instant::now(), c.clone()));
    c
}
/// Memory of the largest card that programs can use, 0 without one.
pub fn memory_mb() -> u32 {
    cards().iter().filter_map(|c| c.memory_mb).filter(|m| *m >= OWN_MEMORY).max().unwrap_or(0)
}
pub fn status() -> Value {
    let (cards, saved, on) = (cards(), util::load::<Saved>(FILE), ready().is_some());
    let nvidia = cards.iter().any(|c| c.maker.starts_with("NVIDIA"));
    json!({
        "cards": cards, "memory_mb": memory_mb(),
        "nvidia": (nvidia && package().is_some()).then(|| json!({ "version": package().map(|p| p.0), "on": saved.on, "ready": on, "why": saved.why, "secure_boot": secure_boot() })),
    })
}

/// Gives a service the card: devices, libraries, and in its environment what kind of card it is.
pub fn join(r: &mut unit::Rendered, image_env: &BTreeMap<String, String>, limit_mb: u32) {
    let nvidia = ready();
    let amd = || common::hw::list("/sys/class/drm").iter().any(|c| std::fs::read_to_string(format!("/sys/class/drm/{c}/device/mem_info_vram_total")).ok().and_then(|t| t.trim().parse::<u64>().ok()).is_some_and(|b| (b >> 20) as u32 >= OWN_MEMORY));
    let mut env = BTreeMap::new();
    if let Some(d) = &nvidia {
        for n in common::hw::list("/dev").iter().filter(|n| n.starts_with("nvidia") && !n.starts_with("nvidia-caps")) {
            r.unit += &format!("DeviceAllow=/dev/{n} rw\n");
        }
        r.unit += &format!("BindReadOnlyPaths={}:/run/nuvora-nvidia\n", d.display());
        let libs = "/run/nuvora-nvidia/lib".to_owned();
        env.insert("LD_LIBRARY_PATH".into(), image_env.get("LD_LIBRARY_PATH").map_or(libs.clone(), |l| format!("{l}:{libs}")));
        env.insert("VK_ADD_DRIVER_FILES".into(), "/run/nuvora-nvidia/vulkan.json".into());
        env.insert("CARD".into(), "nvidia".into());
    } else if amd() {
        env.insert("CARD".into(), "amd".into());
    }
    if limit_mb > 0 && !env.is_empty() {
        env.insert("GPU_MB".into(), limit_mb.to_string());
    }
    r.env += &unit::env_file(&env);
}

/// NVIDIA's package is a shell script with an archive behind it. The script never runs; only the archive is read.
fn unpack(package: &Path, to: &Path) -> Result<()> {
    let mut f = BufReader::new(std::fs::File::open(package)?);
    let (mut line, mut n, mut start) = (vec![], 1u32, None);
    while start.is_none_or(|s| n < s) {
        line.clear();
        if f.read_until(b'\n', &mut line)? == 0 || n > 100_000 {
            bail!("the package of NVIDIA has another layout than expected");
        }
        start = start.or_else(|| std::str::from_utf8(&line).ok()?.strip_prefix("skip=")?.trim().parse().ok());
        n += 1;
    }
    let mut tar = std::process::Command::new("tar").args(["--zstd", "-xf", "-", "--no-same-owner", "--wildcards", "-C"]).arg(to).args(PARTS).stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn()?;
    let sent = std::io::copy(&mut f, &mut tar.stdin.take().context("no input")?);
    let out = tar.wait_with_output()?;
    if !out.status.success() {
        bail!("the package of NVIDIA cannot be unpacked: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    sent.map(drop).context("unpacking")
}
fn fetch(p: &mut Progress) -> Result<PathBuf> {
    let (version, sum) = package().context("This version of NuvoraOS has no driver for NVIDIA cards.")?;
    let to = store().join(&version);
    if to.join("lib/libnvidia-ml.so.1").exists() {
        return Ok(to);
    }
    if common::hw::space(&common::state_dir()).is_some_and(|s| s.available < 3 << 30) {
        bail!("The driver needs 3 GB of free space while it is installed.");
    }
    let part = store().join(".new");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(part.join("lib"))?;
    let run = part.join("package");
    apps::download(&format!("https://download.nvidia.com/XFree86/Linux-x86_64/{version}/NVIDIA-Linux-x86_64-{version}.run"), &sum, &run, p, 40)?;
    p.say("Unpacking the driver", Some(60));
    unpack(&run, &part)?;
    std::fs::remove_file(&run)?;
    // The kernel module asks for its firmware under this name.
    let fw = part.join("nvidia");
    std::fs::create_dir_all(&fw)?;
    std::fs::rename(part.join("firmware"), fw.join(&version))?;
    for e in std::fs::read_dir(&part)?.flatten() {
        if e.file_name().to_string_lossy().starts_with("lib") && e.file_type()?.is_file() {
            std::fs::rename(e.path(), part.join("lib").join(e.file_name()))?;
        }
    }
    util::run("ldconfig", &["-n", &part.join("lib").to_string_lossy()])?;
    util::write(&part.join("vulkan.json"), r#"{"file_format_version":"1.0.1","ICD":{"library_path":"/run/nuvora-nvidia/lib/libEGL_nvidia.so.0","api_version":"1.4.0"}}"#, 0o644)?;
    util::run("chmod", &["-R", "u=rwX,go=rX", &part.to_string_lossy()])?;
    util::run("sync", &["-f", &part.to_string_lossy()])?;
    let _ = std::fs::remove_dir_all(&to);
    std::fs::rename(&part, &to)?;
    // The other installed version of the system may need the one before. Anything older goes.
    let mut old: Vec<_> = std::fs::read_dir(store())?.flatten().filter(|e| e.path() != to).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    old.sort();
    old.pop();
    for (_, d) in old {
        let _ = std::fs::remove_dir_all(d);
    }
    Ok(to)
}

fn major(devices: &str, name: &str) -> Option<u32> {
    devices.lines().filter_map(|l| l.trim().split_once(' ')).find(|(_, n)| *n == name)?.0.parse().ok()
}
/// Loads the kernel module and makes its device files, which NVIDIA leaves to a program with root rights of its own.
fn load(d: &Path) -> Result<()> {
    if secure_boot() {
        bail!("Secure Boot is on, so the kernel only starts drivers signed by Debian. Switch Secure Boot off in the firmware settings of this machine to use the NVIDIA driver.");
    }
    std::fs::write("/sys/module/firmware_class/parameters/path", d.to_string_lossy().as_bytes()).context("the path for firmware")?;
    util::run("timeout", &["60", "modprobe", "nvidia", "NVreg_ModifyDeviceFiles=0"]).context("The driver found no card that it supports. It needs a GeForce GTX 16, RTX 20 or newer.")?;
    for m in ["nvidia-uvm", "nvidia-modeset"] {
        util::run("timeout", &["60", "modprobe", m])?;
    }
    let devices = std::fs::read_to_string("/proc/devices")?;
    let (card, uvm) = (major(&devices, "nvidia").or_else(|| major(&devices, "nvidia-frontend")).unwrap_or(195), major(&devices, "nvidia-uvm").context("nvidia-uvm has no number")?);
    let mut nodes = vec![("nvidiactl".to_owned(), card, 255), ("nvidia-modeset".into(), card, 254), ("nvidia-uvm".into(), uvm, 0), ("nvidia-uvm-tools".into(), uvm, 1)];
    for c in common::hw::list("/proc/driver/nvidia/gpus") {
        let info = std::fs::read_to_string(format!("/proc/driver/nvidia/gpus/{c}/information")).unwrap_or_default();
        if let Some(n) = info.lines().find_map(|l| l.strip_prefix("Device Minor:")?.trim().parse::<u32>().ok()) {
            nodes.push((format!("nvidia{n}"), card, n));
        }
    }
    let video = util::gid("video").context("no group video")?;
    for (name, major, minor) in nodes {
        let path = Path::new("/dev").join(&name);
        if !path.exists() {
            let c = std::ffi::CString::new(path.to_string_lossy().as_bytes())?;
            // SAFETY: `c` is a valid path that ends in a zero byte and lives until the call returns.
            if unsafe { libc::mknod(c.as_ptr(), libc::S_IFCHR | 0o600, libc::makedev(major, minor)) } != 0 {
                return Err(std::io::Error::last_os_error()).with_context(|| format!("mknod {name}"));
            }
        }
        util::chown(&path, 0, video)?;
        util::chmod(&path, 0o660)?;
    }
    ask(d, &["-L"]).map(drop).context("The card does not answer.")
}
fn unload() {
    for n in common::hw::list("/dev").iter().filter(|n| n.starts_with("nvidia")) {
        let _ = std::fs::remove_file(Path::new("/dev").join(n));
    }
    if let Err(e) = util::run("timeout", &["30", "modprobe", "-r", "nvidia-uvm", "nvidia-modeset", "nvidia"]) {
        eprintln!("the NVIDIA driver stays loaded until the next start: {e:#}");
    }
}
/// Apps that can use a card get it, or lose it.
fn tell_apps() {
    for (app, _) in apps::all_installed().into_iter().filter(|(a, _)| a.service.iter().any(|s| s.gpu)) {
        if let Err(e) = crate::CHANGES.alone(&format!("app {}", app.id), || apps::renew(&app.id)) {
            eprintln!("{}: {e:#}", app.id);
        }
    }
}

pub fn switch(on: bool, accept: bool, p: &mut Progress) -> Result<Value> {
    if on {
        if !cards().iter().any(|c| c.maker.starts_with("NVIDIA")) {
            bail!("This machine has no NVIDIA card.");
        }
        if !accept {
            bail!("NVIDIA's licence has to be accepted first.");
        }
        if secure_boot() {
            bail!("Secure Boot is on, so the kernel only starts drivers signed by Debian. Switch Secure Boot off in the firmware settings of this machine to use the NVIDIA driver.");
        }
        let d = fetch(p)?;
        p.say("Starting the driver", Some(80));
        load(&d)?;
        util::save(FILE, &Saved { on: true, why: None })?;
    } else {
        util::save(FILE, &Saved::default())?;
    }
    p.say("Restarting the apps that use the card", Some(90));
    tell_apps();
    if !on {
        unload();
        let _ = std::fs::remove_dir_all(store());
    }
    Ok(status())
}
/// Before the apps get their units. Never waits for the network.
pub fn at_start() -> Result<()> {
    if !util::load::<Saved>(FILE).on {
        return Ok(());
    }
    let Some(d) = dir().filter(|d| d.join("lib/libnvidia-ml.so.1").exists()) else { return Ok(()) };
    let r = load(&d);
    util::save(FILE, &Saved { on: true, why: r.as_ref().err().map(|e| format!("{e:#}")) })?;
    r
}
/// After an update the new kernel module needs the package of its own version.
pub fn catch_up() {
    let Some(d) = dir().filter(|d| util::load::<Saved>(FILE).on && !d.join("lib/libnvidia-ml.so.1").exists()) else { return };
    let mut why = String::new();
    for wait in [5, 30, 60, 300, 900, 3600] {
        std::thread::sleep(Duration::from_secs(wait));
        let done = crate::CHANGES.alone("graphics", || {
            // Switched off in the meantime.
            if !util::load::<Saved>(FILE).on { return Ok(false); }
            fetch(&mut Progress::quiet()).and_then(|_| load(&d)).map(|()| true)
        });
        match done {
            Ok(true) => {
                let _ = util::save(FILE, &Saved { on: true, why: None });
                return tell_apps();
            }
            Ok(false) => return,
            Err(e) => why = format!("{e:#}"),
        }
        eprintln!("NVIDIA driver: {why}");
        let _ = util::save(FILE, &Saved { on: true, why: Some(why.clone()) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PCI: &str = "Slot:\t0000:00:02.0\nClass:\tVGA compatible controller\nVendor:\tIntel Corporation\nDevice:\tUHD Graphics 770\n\nSlot:\t0000:00:1f.3\nClass:\tAudio device\nVendor:\tIntel Corporation\nDevice:\tSound\n\nSlot:\t0000:01:00.0\nClass:\tVGA compatible controller\nVendor:\tNVIDIA Corporation\nDevice:\tGA106 [GeForce RTX 3050]\nRev:\ta1\n";
    #[test]
    fn cards_and_their_readings_are_matched() {
        let mut c = pci(PCI);
        assert_eq!(c.iter().map(|c| c.slot.as_str()).collect::<Vec<_>>(), ["0000:00:02.0", "0000:01:00.0"]);
        smi("00000000:01:00.0, NVIDIA GeForce RTX 3050, 8192, 311, 7, 41\n00000000:09:00.0, other, 1, 1, 1, 1\nbroken line\n", &mut c);
        assert_eq!((c[1].name.as_str(), c[1].memory_mb, c[1].used_mb, c[1].load, c[1].celsius), ("NVIDIA GeForce RTX 3050", Some(8192), Some(311), Some(7), Some(41.0)));
        assert_eq!(c[0].memory_mb, None);
        smi("00000000:01:00.0, X, 8192, [N/A], [N/A], 41\n", &mut c);
        assert_eq!((c[1].used_mb, c[1].load), (None, None), "missing readings are not zero");
    }
    #[test]
    fn device_numbers_come_from_the_kernel() {
        let t = "Character devices:\n  1 mem\n195 nvidia\n236 nvidia-uvm\n\nBlock devices:\n259 blkext\n";
        assert_eq!((major(t, "nvidia"), major(t, "nvidia-uvm"), major(t, "nvidia-frontend")), (Some(195), Some(236), None));
    }
    #[test]
    fn only_the_archive_of_the_package_is_read() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        std::fs::create_dir_all(from.join("firmware")).unwrap();
        std::fs::create_dir_all(from.join("32")).unwrap();
        std::fs::create_dir(&to).unwrap();
        for p in PARTS {
            std::fs::write(from.join(p.replace('*', "1")), "x").unwrap();
        }
        std::fs::write(from.join("32/libcuda.so.1"), "wrong").unwrap();
        std::fs::write(from.join("nvidia-installer"), "no").unwrap();
        let a = d.path().join("a.tar.zst");
        util::run("tar", &["--zstd", "-cf", &a.to_string_lossy(), "-C", &from.to_string_lossy(), "32", "firmware", "nvidia-installer", "nvidia-smi", "LICENSE", "libcuda.so.1", "libEGL_nvidia.so.1", "libnvidia-eglcore.so.1", "libnvidia-gpucomp.so.1", "libnvidia-glsi.so.1", "libnvidia-glvkspirv.so.1", "libnvidia-tls.so.1", "libnvidia-allocator.so.1", "libnvidia-ptxjitcompiler.so.1", "libnvidia-encode.so.1", "libnvcuvid.so.1", "libnvidia-ml.so.1"]).unwrap();
        let run = d.path().join("package");
        let mut b = b"#!/bin/sh\nskip=5\ntouch /tmp/this-must-never-run\nexit 1\n".to_vec();
        b.extend(std::fs::read(&a).unwrap());
        std::fs::write(&run, b).unwrap();
        unpack(&run, &to).unwrap();
        assert!(to.join("firmware/1").exists() && to.join("libcuda.so.1").exists());
        assert!(!to.join("nvidia-installer").exists() && !to.join("32").exists());
        std::fs::write(&run, "not a package\n").unwrap();
        assert!(unpack(&run, &to).is_err());
    }
}
