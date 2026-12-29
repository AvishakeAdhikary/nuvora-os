//! Partitions, drives that come back by themselves, and moving apps or the media library to another drive.
use crate::storage::{device, mount, mounts, system_disk};
use crate::{Progress, apps, util};
use anyhow::{Context, Result, bail};
use common::hw::{Layout, layout};
use common::manifest::Method;
use common::proto::{Drive, Places};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Only one change to mounts and to the two files below at a time.
static TABLE: Mutex<()> = Mutex::new(());
pub fn table() -> MutexGuard<'static, ()> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn known() -> Vec<Drive> {
    util::load("drives.json")
}
pub fn places() -> Places {
    util::load("places.json")
}
/// Where a thing lives as far as everybody else is concerned: `media`, or an app.
fn live(what: &str) -> PathBuf {
    if what == "media" { common::media_dir() } else { apps::home(what) }
}
pub fn is_mount(p: &Path) -> bool {
    std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default().lines().any(|l| l.split(' ').nth(4).is_some_and(|m| Path::new(m) == p))
}
/// Refuse to touch an app or the library while the drive it lives on is missing. An empty folder must never be
/// taken for its data.
pub fn ready(what: &str) -> Result<()> {
    if places().of(what).is_some() && !is_mount(&live(what)) {
        bail!("the drive with the data of {what} is not connected");
    }
    Ok(())
}
/// What would break without this drive.
pub fn users(uuid: &str) -> Vec<String> {
    let mut v: Vec<String> = places().0.into_iter().filter(|(_, u)| !uuid.is_empty() && u == uuid).map(|(w, _)| if w == "media" { "the media library".into() } else { w }).collect();
    if !uuid.is_empty() && crate::swap::uses(uuid) {
        v.push("disk memory".into());
    }
    v
}
pub fn unused(d: &Value) -> Result<()> {
    for x in std::iter::once(d).chain(d["children"].as_array().into_iter().flatten()) {
        let mut u = users(x["uuid"].as_str().unwrap_or(""));
        if crate::swap::uses(x["partuuid"].as_str().unwrap_or("")) {
            u.push("disk memory".into());
        }
        if !u.is_empty() {
            bail!("this drive is used by {}; move that away first", u.join(", "));
        }
    }
    Ok(())
}

// Partitions

fn disk_for_change(name: &str, seen: u64) -> Result<(Value, Layout)> {
    let (d, all) = device(name)?;
    if system_disk(&d, &all) {
        bail!("{name} belongs to the system disk");
    }
    if d["ro"] == true {
        bail!("{name} is read-only");
    }
    // Names such as sda are given out again after a drive was swapped. The size the owner saw tells them apart.
    if seen != 0 && d["size"].as_u64() != Some(seen) {
        bail!("{name} is not the drive that was shown any more; look at the list again");
    }
    let disk = d["pkname"].as_str().unwrap_or(name);
    let l = layout(disk).with_context(|| format!("cannot read the partitions of {disk}"))?;
    let extended = all.iter().filter(|x| x["pkname"] == disk).any(|x| matches!(x["parttype"].as_str(), Some("0x5" | "0xf" | "0x85")));
    if extended {
        bail!("{disk} has an old layout with nested partitions; it can only be erased as a whole");
    }
    Ok((d, l))
}
fn settle() -> Result<()> {
    util::run("udevadm", &["settle", "-t", "10"]).map(drop)
}
/// While the table and the kernel do not agree, udev would take partitions for gone, and systemd would unmount them.
/// udev leaves a drive alone as long as somebody holds this lock. It has to be let go before `settle`.
fn hold(disk: &str) -> Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(disk)?;
    // SAFETY: the descriptor belongs to `f`, which lives until after the call.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
        bail!("{disk} is busy: {}", std::io::Error::last_os_error());
    }
    Ok(f)
}
fn sfdisk(args: &[&str], script: &str) -> Result<()> {
    util::run_in("sfdisk", &[&["--no-reread", "--force", "-q"], args].concat(), Some(script)).map(drop)
}
/// A new partition in the largest gap. `size_mb` 0 takes all of it.
pub fn create(disk: &str, size_mb: u64, fs: &str, label: &str, seen: u64) -> Result<Value> {
    let _t = table();
    let (d, l) = disk_for_change(disk, seen)?;
    if d["type"] != "disk" {
        bail!("{disk} is a partition; choose the drive it is on");
    }
    crate::storage::label_ok(label)?;
    crate::storage::fs_ok(fs)?;
    let path = d["path"].as_str().context("no device path")?;
    if d["pttype"].as_str().is_none() {
        if d["fstype"].as_str().is_some() {
            bail!("{disk} holds files without a partition table; erase it as a whole first");
        }
        sfdisk(&["--wipe", "never", path], "label: gpt\n")?;
    }
    let (start, room) = l.largest_gap().context("there is no free space on this drive")?;
    let size = if size_mb == 0 { room } else { size_mb << 20 };
    if size > room || size < 16 << 20 {
        bail!("a new partition here can have 16 to {} MB", room >> 20);
    }
    let held = hold(path)?;
    sfdisk(&["--append", "--wipe-partitions", "always", path], &format!("start={}, size={}\n", start / 512, size / 512))?;
    util::run("partx", &["-u", path])?;
    drop(held);
    settle()?;
    let new = layout(disk).and_then(|l| l.parts.into_iter().find(|p| p.start == start)).context("the new partition did not appear")?;
    crate::storage::make_fs(fs, label, &format!("/dev/{}", new.name))?;
    settle()?;
    Ok(json!({ "name": new.name }))
}
pub fn delete(part: &str, confirm: &str, seen: u64) -> Result<()> {
    if confirm != format!("erase {part}") {
        bail!("type \"erase {part}\" to confirm");
    }
    let _t = table();
    let (d, l) = disk_for_change(part, seen)?;
    if d["type"] != "part" {
        bail!("{part} is not a partition");
    }
    unused(&d)?;
    if !mounts(&d).is_empty() {
        bail!("eject the partition first");
    }
    let (disk, path) = (format!("/dev/{}", l.disk), d["path"].as_str().context("no device path")?);
    let n = l.parts.iter().find(|p| p.name == part).context("no such partition")?.number.to_string();
    // Otherwise a new partition in the same place would show the old files again.
    util::run("wipefs", &["-a", "-q", path])?;
    let held = hold(&disk)?;
    util::run("sfdisk", &["--no-reread", "--force", "-q", "--delete", &disk, &n])?;
    util::run("partx", &["-d", "-n", &n, &disk])?;
    drop(held);
    forget(d["uuid"].as_str().unwrap_or(""))?;
    settle()
}
/// Use the free space right behind a partition. Nothing is moved, so no file is ever at risk of a half-done copy.
pub fn enlarge(part: &str, seen: u64) -> Result<()> {
    let _t = table();
    let (d, l) = disk_for_change(part, seen)?;
    let fs = d["fstype"].as_str().unwrap_or("");
    if !matches!(fs, "ext4" | "ext3" | "ext2" | "btrfs") {
        bail!("only ext4 and btrfs partitions can be enlarged");
    }
    let me = l.parts.iter().find(|p| p.name == part).with_context(|| format!("{part} is not a partition"))?;
    if l.room_behind(me) < 1 << 20 {
        bail!("there is no free space right behind this partition");
    }
    let (disk, n, path) = (format!("/dev/{}", l.disk), me.number.to_string(), d["path"].as_str().context("no device path")?.to_owned());
    let at = mounts(&d).into_iter().next();
    if at.is_none() && fs != "btrfs" {
        util::run("e2fsck", &["-f", "-p", &path]).context("the files on this partition have errors, so nothing was changed")?;
    }
    let size = me.size + l.room_behind(me);
    let held = hold(&disk)?;
    if d["pttype"] == "gpt" {
        // The copy of the table belongs at the end, also when the drive was cloned from a smaller one.
        util::run("sfdisk", &["--no-reread", "--relocate", "gpt-bak-std", &disk])?;
    }
    sfdisk(&["-N", &n, &disk], &format!(", {}\n", size / 512))?;
    util::run("partx", &["-u", "-n", &n, &disk])?;
    drop(held);
    settle()?;
    if fs != "btrfs" {
        return util::run("resize2fs", &[&path]).map(drop);
    }
    match at {
        Some(m) => util::run("btrfs", &["filesystem", "resize", "max", &m]).map(drop),
        None => {
            let t = common::run_dir().join("enlarge");
            std::fs::create_dir_all(&t)?;
            let t = t.to_string_lossy().into_owned();
            util::run("mount", &["-t", "btrfs", "-o", "nosuid,nodev,noexec", &path, &t])?;
            let r = util::run("btrfs", &["filesystem", "resize", "max", &t]);
            util::run("umount", &[&t])?;
            r.map(drop)
        }
    }
}

// Drives that come back by themselves

/// Called with the table locked.
fn remember(d: &Value) -> Result<Drive> {
    let uuid = d["uuid"].as_str().filter(|u| u.len() >= 4 && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).context("this drive has no identity of its own; format it first")?;
    if uuid.to_ascii_lowercase().starts_with("4e55564f-5241-4f53-8000") {
        bail!("this drive holds another NuvoraOS; its partitions cannot be told apart from those of this system");
    }
    let mut all = known();
    if let Some(k) = all.iter().find(|k| k.uuid == uuid) {
        return Ok(k.clone());
    }
    let at = mounts(d).into_iter().find_map(|m| m.strip_prefix("/media/").map(str::to_owned)).context("mount the drive first")?;
    if all.iter().any(|k| k.dir == at) {
        bail!("another remembered drive already uses the name {at}; give this one another name");
    }
    let k = Drive { uuid: uuid.into(), dir: at, label: d["label"].as_str().or(d["model"].as_str()).unwrap_or("").into() };
    all.push(k.clone());
    util::save("drives.json", &all)?;
    Ok(k)
}
fn forget(uuid: &str) -> Result<()> {
    let mut all = known();
    let n = all.len();
    all.retain(|k| k.uuid != uuid);
    if n != all.len() { util::save("drives.json", &all) } else { Ok(()) }
}
pub fn keep(name: &str, on: bool) -> Result<()> {
    if on {
        mount(name)?;
    }
    let _t = table();
    let (d, all) = device(name)?;
    if system_disk(&d, &all) {
        bail!("{name} belongs to the system disk");
    }
    if on {
        return remember(&d).map(drop);
    }
    let uuid = d["uuid"].as_str().unwrap_or("");
    let u = users(uuid);
    if !u.is_empty() {
        bail!("this drive is used by {}; move that away first", u.join(", "));
    }
    forget(uuid)
}
/// The folder on a drive that belongs to NuvoraOS. Everybody in the media group may write next to it, so it is
/// only used when it is a real folder of root.
pub fn own_folder(root: &Path) -> Result<PathBuf> {
    let d = root.join("nuvora");
    match std::fs::create_dir(&d) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
        r => {
            let m = d.symlink_metadata()?;
            if !m.is_dir() || m.uid() != 0 {
                bail!("{} was not made by NuvoraOS; rename it first", d.display());
            }
            if r.is_ok() || m.mode() & 0o777 != 0o711 {
                util::chmod(&d, 0o711)?;
            }
        }
    }
    Ok(d)
}
fn on_drive(k: &Drive, what: &str) -> Result<PathBuf> {
    let root = Path::new("/media").join(&k.dir);
    if !is_mount(&root) {
        bail!("the drive {} is not connected", k.dir);
    }
    let n = own_folder(&root)?;
    if what == "media" {
        return Ok(n.join("media"));
    }
    let a = n.join("apps");
    util::mkdir_for(&a, 0, 0o711)?;
    if a.symlink_metadata().is_ok_and(|m| !m.is_dir() || m.uid() != 0) {
        bail!("{} was not made by NuvoraOS", a.display());
    }
    Ok(a.join(what))
}
/// An empty folder that nothing can write to, not even by mistake, while its drive is missing.
fn lock_folder(d: &Path, on: bool) {
    // Not every file system knows this flag. The check in the units works without it.
    let _ = util::run("chattr", &[if on { "+i" } else { "-i" }, &d.to_string_lossy()]);
}
fn bind(from: &Path, what: &str) -> Result<()> {
    let to = live(what);
    if is_mount(&to) {
        return Ok(());
    }
    if !from.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        bail!("{} is missing on the drive", from.display());
    }
    util::run("mount", &["--bind", &from.to_string_lossy(), &to.to_string_lossy()]).map(drop)
}
/// Mount what is connected and belongs to us. Returns the things whose data has just arrived.
fn bring_back(only: Option<&str>) -> Vec<String> {
    let mut came = vec![];
    for k in known().iter().filter(|k| only.is_none_or(|u| u == k.uuid)) {
        let r = (|| {
            let all = crate::storage::all()?;
            let Some(d) = all.iter().find(|d| d["uuid"] == k.uuid.as_str() && !system_disk(d, &all)) else { return anyhow::Ok(()) };
            crate::storage::mount_at(d, &Path::new("/media").join(&k.dir))?;
            for (what, _) in places().0.iter().filter(|(_, u)| **u == k.uuid) {
                if !is_mount(&live(what)) {
                    bind(&on_drive(k, what)?, what)?;
                    came.push(what.clone());
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            eprintln!("drive {}: {e:#}", k.dir);
        }
    }
    came
}
/// At start, before any app and before the dashboard. A USB drive needs a few seconds to appear, which is only
/// waited for when something lives on it.
pub fn at_start() -> Result<()> {
    let need: BTreeSet<String> = known().into_iter().map(|k| k.uuid).filter(|u| !users(u).is_empty()).collect();
    for _ in 0..40 {
        if need.iter().all(|u| link(u).exists()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let _t = table();
    undo_half_moves();
    bring_back(None);
    Ok(())
}
/// The power went away in the middle of a move. The original is complete until the very end, so it goes back.
fn undo_half_moves() {
    let all = places();
    for dir in [common::apps_dir(), common::media_dir().parent().unwrap_or(Path::new("/data")).to_owned()] {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let Some(what) = n.strip_prefix('.').and_then(|n| n.strip_suffix(".before-move")) else { continue };
            let live = live(what);
            // Recorded as moved: the copy was compared and is in use. The original is left for the owner to delete.
            if all.of(what).is_some() || live.parent() != Some(&dir) {
                continue;
            }
            lock_folder(&live, false);
            // Only succeeds when it is empty.
            let _ = std::fs::remove_dir(&live);
            if !live.exists() {
                match std::fs::rename(e.path(), &live) {
                    Ok(()) => eprintln!("{what}: a move was cut off, the original is back"),
                    Err(e) => eprintln!("{what}: {e}"),
                }
            }
        }
    }
}
fn link(uuid: &str) -> PathBuf {
    Path::new("/dev/disk/by-uuid").join(uuid)
}
/// Apps that use the media library.
fn media_apps() -> Vec<String> {
    apps::all_installed().into_iter().filter(|(a, _)| a.method == Method::System || a.groups.iter().any(|g| g == "media") || a.service.iter().any(|s| s.binds.iter().any(|b| b[0].starts_with("@media")))).map(|(a, _)| a.id).collect()
}
fn affected(what: &str) -> Vec<String> {
    if what == "media" { media_apps() } else { vec![what.to_owned()] }
}
/// Remembered drives come back when they are plugged in, and are let go when they were pulled out.
pub fn watch() {
    let mut there: BTreeMap<String, bool> = known().into_iter().map(|k| (k.uuid.clone(), link(&k.uuid).exists())).collect();
    loop {
        std::thread::sleep(Duration::from_secs(4));
        for k in known() {
            let now = link(&k.uuid).exists();
            // A drive that was just remembered is mounted already.
            let before = there.insert(k.uuid.clone(), now).unwrap_or(now);
            if now && !before {
                let came = {
                    let _t = table();
                    bring_back(Some(&k.uuid))
                };
                if let Err(e) = crate::swap::apply() {
                    eprintln!("disk memory: {e:#}");
                }
                for w in &came {
                    for id in affected(w) {
                        apps::revive(&id);
                    }
                }
                if came.iter().any(|w| w == "media") {
                    let _ = util::run("systemctl", &["--no-block", "restart", "nuvorad.service"]);
                }
            } else if before && !now {
                lost(&k);
            }
        }
    }
}
fn lost(k: &Drive) {
    eprintln!("drive {} was disconnected", k.dir);
    let gone: Vec<String> = places().0.into_iter().filter(|(_, u)| *u == k.uuid).map(|(w, _)| w).collect();
    for id in gone.iter().flat_map(|w| affected(w)) {
        let _ = apps::action(&id, common::proto::Action::Stop);
    }
    let _t = table();
    for m in gone.iter().map(|w| live(w)).chain([Path::new("/media").join(&k.dir)]) {
        if is_mount(&m) {
            let _ = util::run("umount", &["-l", &m.to_string_lossy()]);
        }
    }
}

// Moving

fn size_of(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.metadata().map_or(0, |m| if m.is_dir() { 4096 + size_of(&e.path()) } else { m.blocks() * 512 })).sum()
}
/// Both trees have the same names, kinds, owners, rights and contents.
pub fn same(a: &Path, b: &Path) -> Result<()> {
    let (x, y) = (a.symlink_metadata()?, b.symlink_metadata().with_context(|| format!("{} was not copied", a.display()))?);
    if x.file_type() != y.file_type() || x.mode() != y.mode() || (x.uid(), x.gid()) != (y.uid(), y.gid()) {
        bail!("{} was not copied correctly", a.display());
    }
    if x.is_dir() {
        let names = |d: &Path| -> Result<BTreeSet<std::ffi::OsString>> { Ok(std::fs::read_dir(d)?.map(|e| e.map(|e| e.file_name())).collect::<std::io::Result<_>>()?) };
        let n = names(a)?;
        if n != names(b)? {
            bail!("the folder {} was not copied completely", a.display());
        }
        return n.iter().try_for_each(|n| same(&a.join(n), &b.join(n)));
    }
    if x.is_symlink() && std::fs::read_link(a)? != std::fs::read_link(b)? {
        bail!("the link {} was not copied correctly", a.display());
    }
    if x.is_file() && (x.len() != y.len() || !contents(a, b)?) {
        bail!("{} was not copied correctly", a.display());
    }
    debug_assert!(x.is_file() || x.is_symlink() || x.file_type().is_fifo() || x.file_type().is_socket() || x.file_type().is_char_device() || x.file_type().is_block_device());
    Ok(())
}
fn contents(a: &Path, b: &Path) -> Result<bool> {
    use std::io::Read;
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut p, mut q) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = a.read(&mut p)?;
        if n == 0 {
            return Ok(b.read(&mut q)? == 0);
        }
        if b.read_exact(&mut q[..n]).is_err() || p[..n] != q[..n] {
            return Ok(false);
        }
    }
}
fn copy(from: &Path, to: &Path, size: u64, p: &mut Progress) -> Result<()> {
    let parent = to.parent().context("no folder")?;
    let free = || common::hw::space(parent).map_or(0, |s| s.available);
    let before = free();
    let errors = common::run_dir().join("copy-errors");
    let mut c = std::process::Command::new("cp").args(["-ax", "--sparse=auto", "-T"]).args([from, to]).stdout(std::process::Stdio::null()).stderr(std::fs::File::create(&errors)?).spawn()?;
    let status = loop {
        if let Some(s) = c.try_wait()? {
            break s;
        }
        let done = before.saturating_sub(free());
        p.say(format!("Copying: {} of {} MB", done.min(size) >> 20, size >> 20), Some((done * 60 / size.max(1)).min(60) as u8));
        std::thread::sleep(Duration::from_secs(1));
    };
    if !status.success() {
        bail!("the copy failed: {}", std::fs::read_to_string(&errors).unwrap_or_default().lines().take(3).collect::<Vec<_>>().join("; "));
    }
    util::run("sync", &["-f", &to.to_string_lossy()])?;
    // Compare with what the drive really holds, not with what is still in memory.
    let _ = std::fs::write("/proc/sys/vm/drop_caches", "1");
    p.say("Comparing the copy with the original", Some(65));
    same(from, to)
}

/// Move an app, or `media`, to a mounted drive, or back to the card when `to` is empty. The original is only
/// deleted after the copy was compared and the app runs from it.
pub fn relocate(what: &str, to: &str, p: &mut Progress) -> Result<()> {
    if what != "media" {
        apps::get(what)?;
    }
    // The move copies the library and then deletes the original. That must never reach files of another computer.
    if what == "media" && crate::remote::known().iter().any(|r| r.library) {
        bail!("the media library shows a remote drive; switch that off first");
    }
    ready(what)?;
    let live = live(what);
    let from = places().of(what).cloned();
    let target = if to.is_empty() {
        None
    } else {
        let _t = table();
        let (d, all) = device(to)?;
        if system_disk(&d, &all) {
            bail!("{to} belongs to the system disk");
        }
        if !matches!(d["fstype"].as_str(), Some("ext4" | "btrfs" | "f2fs")) {
            bail!("this needs a drive with ext4 or btrfs, because the others cannot store owners and rights");
        }
        Some(remember(&d)?)
    };
    if from == target.as_ref().map(|k| k.uuid.clone()) {
        bail!("it is already there");
    }
    let old_on_drive = match &from {
        Some(u) => Some(on_drive(known().iter().find(|k| k.uuid == *u).context("the old drive is not known any more")?, what)?),
        None => None,
    };
    let parent = live.parent().context("no folder")?;
    let hidden = |s: &str| parent.join(format!(".{what}.{s}"));
    let (dest, copying) = match &target {
        Some(k) => {
            let d = on_drive(k, what)?;
            if d.exists() {
                bail!("there is already data at {}; rename or delete it first", d.display());
            }
            let c = d.with_file_name(format!(".{what}.copying"));
            (Some(d), c)
        }
        None => (None, hidden("copying")),
    };
    let _ = std::fs::remove_dir_all(&copying);
    p.say("Counting the files", Some(1));
    let size = size_of(&live);
    let free = common::hw::space(copying.parent().context("no folder")?).map_or(0, |s| s.available);
    if free < size + size / 20 + (200 << 20) {
        bail!("this needs {} MB of free space, but there are only {} MB", (size + size / 20 >> 20) + 200, free >> 20);
    }
    let running: Vec<String> = affected(what).into_iter().filter(|id| apps::runs(id)).collect();
    p.say("Stopping what uses it", Some(2));
    for id in &running {
        apps::action(id, common::proto::Action::Stop)?;
    }
    let start = |list: &[String]| -> Result<()> {
        let mut r = Ok(());
        for id in list {
            r = r.and(apps::action(id, common::proto::Action::Restart));
        }
        r
    };
    if let Err(e) = copy(&live, &copying, size, p) {
        let _ = std::fs::remove_dir_all(&copying);
        start(&running)?;
        return Err(e.context("nothing was changed"));
    }
    p.say("Switching to the copy", Some(85));
    let before = hidden("before-move");
    let mut plan = places();
    let mut steps = vec![];
    let r = (|| {
        let _t = table();
        if from.is_some() {
            util::run("umount", &[&live])?;
            steps.push("unmounted");
            lock_folder(&live, false);
        }
        match (&target, &dest) {
            (Some(k), Some(d)) => {
                std::fs::rename(&copying, d)?;
                if from.is_none() {
                    std::fs::rename(&live, &before)?;
                    steps.push("renamed");
                    std::fs::create_dir(&live)?;
                }
                lock_folder(&live, true);
                bind(d, what)?;
                steps.push("bound");
                plan.0.insert(what.into(), k.uuid.clone());
            }
            _ => {
                std::fs::remove_dir(&live)?;
                std::fs::rename(&copying, &live)?;
                steps.push("placed");
                plan.0.remove(what);
            }
        }
        util::save("places.json", &plan)
    })()
    // Every app that uses it has to know whether to wait for a drive, also those that do not run now.
    .and_then(|()| apps::apply_all())
    .and_then(|()| start(&running))
    .and_then(|()| if what != "media" && running.iter().any(|r| r == what) { apps::healthy(what) } else { Ok(()) });
    if let Err(e) = r {
        p.say("That did not work; going back", Some(90));
        for id in &running {
            let _ = apps::action(id, common::proto::Action::Stop);
        }
        {
            let _t = table();
            if steps.contains(&"bound") {
                util::run("umount", &[&live])?;
            }
            lock_folder(&live, false);
            if steps.contains(&"renamed") {
                let _ = std::fs::remove_dir(&live);
                std::fs::rename(&before, &live)?;
            }
            if steps.contains(&"placed") {
                std::fs::remove_dir_all(&live)?;
            }
            let mut back = places();
            match &from {
                Some(u) => back.0.insert(what.into(), u.clone()),
                None => back.0.remove(what),
            };
            util::save("places.json", &back)?;
            if let Some(o) = &old_on_drive {
                let _ = std::fs::create_dir(&live);
                lock_folder(&live, true);
                bind(o, what)?;
            }
            for d in dest.iter().chain([&copying]) {
                let _ = std::fs::remove_dir_all(d);
            }
        }
        start(&running)?;
        return Err(e.context("it did not work from the new place, so everything is back where it was"));
    }
    let old = old_on_drive.unwrap_or(before);
    if what == "media" {
        // The dashboard still looks at the old folder until it restarts. What arrived there meanwhile comes along.
        p.say("Restarting the dashboard", Some(92));
        util::run("systemctl", &["restart", "nuvorad.service"])?;
        util::run("cp", &["-axu", "-T", &old.to_string_lossy(), &live.to_string_lossy()])?;
    }
    p.say("Deleting the original", Some(95));
    std::fs::remove_dir_all(&old)?;
    Ok(())
}
/// After an app was removed with its data.
pub fn drop_place(id: &str) -> Result<()> {
    let mut all = places();
    let Some(u) = all.0.remove(id) else { return Ok(()) };
    let _t = table();
    let on = known().iter().find(|k| k.uuid == u).map(|k| on_drive(k, id));
    if is_mount(&live(id)) {
        util::run("umount", &[&live(id)])?;
    }
    if let Some(d) = on.transpose()? {
        let _ = std::fs::remove_dir_all(d);
    }
    lock_folder(&live(id), false);
    let _ = std::fs::remove_dir(live(id));
    util::save("places.json", &all)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_damaged_copy_is_noticed() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(a.join("x/y")).unwrap();
        std::fs::write(a.join("x/f"), vec![7u8; 3 << 20]).unwrap();
        std::os::unix::fs::symlink("f", a.join("x/l")).unwrap();
        let copy = || { let _ = std::fs::remove_dir_all(&b); util::run("cp", &["-a", "-T", a.to_str().unwrap(), b.to_str().unwrap()]).unwrap(); };
        copy();
        same(&a, &b).unwrap();
        let mut v = vec![7u8; 3 << 20];
        v[2 << 20] = 8;
        std::fs::write(b.join("x/f"), v).unwrap();
        assert!(same(&a, &b).is_err(), "one other byte");
        copy();
        util::chmod(&b.join("x/f"), 0o600).unwrap();
        assert!(same(&a, &b).is_err(), "other rights");
        copy();
        std::fs::remove_dir(b.join("x/y")).unwrap();
        assert!(same(&a, &b).is_err(), "a folder is missing");
        copy();
        std::fs::write(b.join("more"), "").unwrap();
        assert!(same(&a, &b).is_err(), "something extra");
        copy();
        std::fs::remove_file(b.join("x/l")).unwrap();
        std::os::unix::fs::symlink("/etc/shadow", b.join("x/l")).unwrap();
        assert!(same(&a, &b).is_err(), "another link");
    }
}
