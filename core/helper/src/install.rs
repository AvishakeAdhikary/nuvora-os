//! Puts the system that was started from a stick on a drive of this machine: a new set of partitions with a number
//! of their own, a copy of the running system, its settings and accounts, and the loader.
use crate::{Progress, apps, drives, storage, util};
use anyhow::{Context, Result, bail};
use common::hw;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
/// Two systems, their boot files, and enough room to do something useful.
const SMALLEST: u64 = 16_000_000_000;
/// The smallest data partition that somebody may ask for.
const DATA: u64 = 4 * GIB;
/// Holds the size of the data partition when it must not grow.
const FIXED: &str = "/boot/data-fixed";

/// Whether this system can be put on a drive: it starts with UEFI and runs from an image, not from an installed drive.
pub fn possible() -> bool {
    hw::starts_with_grub() && hw::disk_id() == hw::IMAGE_ID && hw::slot().is_some()
}
fn reason(d: &Value, all: &[Value]) -> Option<String> {
    if d["ro"] == true {
        return Some("it cannot be written to".into());
    }
    if d["size"].as_u64().unwrap_or(0) < SMALLEST {
        return Some("it is smaller than 16 GB".into());
    }
    if let Err(e) = drives::unused(d) {
        return Some(format!("{e:#}"));
    }
    let disk = d["name"].as_str().unwrap_or("");
    let mut used = vec![];
    // Also what lies on top of a partition, such as an encrypted volume that is open.
    let mut look = vec![disk.to_owned()];
    while let Some(n) = look.pop() {
        for x in all.iter().filter(|x| x["name"] == n.as_str() || x["pkname"] == n.as_str()) {
            used.extend(storage::mounts(x));
            if x["pkname"] == n.as_str() && x["name"] != n.as_str() {
                look.push(x["name"].as_str().unwrap_or("").to_owned());
            }
        }
    }
    (!used.is_empty()).then(|| format!("it is in use at {}; eject it first", used.join(", ")))
}
/// The drives of this machine, and why one of them cannot be used.
pub fn targets() -> Result<Value> {
    let all = storage::all()?;
    let list: Vec<Value> = all
        .iter()
        .filter(|d| d["type"] == "disk" && !d["name"].as_str().unwrap_or("").starts_with("zram") && !storage::system_disk(d, &all) && d["size"].as_u64().unwrap_or(0) > 0)
        .map(|d| {
            let holds: Vec<String> = all.iter().filter(|x| x["pkname"] == d["name"]).map(|x| x["label"].as_str().or(x["fstype"].as_str()).unwrap_or("unknown contents").to_owned()).collect();
            json!({ "name": d["name"], "model": d["model"], "size": d["size"], "tran": d["tran"], "holds": holds, "reason": reason(d, &all), "data_max_mb": room(d["size"].as_u64().unwrap_or(0)).unwrap_or(0) / MIB })
        })
        .collect();
    Ok(json!({ "possible": possible(), "installed": hw::disk_id() != hw::IMAGE_ID, "drives": list, "apps": blockers(), "data_min_mb": DATA / MIB }))
}
/// Only settings, accounts and files are taken along. Programs that run while they are copied could be damaged by it.
fn blockers() -> Vec<String> {
    let mut v: Vec<String> = apps::all_installed().into_iter().map(|(a, _)| a.name).collect();
    v.extend(util::load::<Vec<common::proto::Deployment>>("deployments.json").into_iter().map(|d| d.name));
    v
}
/// Sizes in bytes of the partitions of the running system: loader, config, boot, system.
fn sizes() -> Result<[u64; 4]> {
    let one = |n: &str| -> Result<u64> {
        let p = std::fs::canonicalize(hw::own_path(n)).with_context(|| format!("partition {n} of this system was not found"))?;
        let name = p.file_name().and_then(|n| n.to_str()).context("no name")?.to_owned();
        Ok(hw::read(&format!("/sys/class/block/{name}/size")).and_then(|s| s.parse::<u64>().ok()).context("no size")? * 512)
    };
    Ok([one("e")?, one("1")?, one("2")?, one("a")?])
}
/// What is left for the data partition.
fn room(size: u64) -> Option<u64> {
    let [e, c, b, r] = sizes().ok()?;
    // One MiB at the beginning, and one at the end for the copy of the table.
    size.checked_sub(e + c + b + 2 * r + 2 * MIB).map(|n| n / MIB * MIB)
}
/// The partition table, for sfdisk. `data` in bytes; 0 for all that is left.
fn table(id: &str, [e, c, b, r]: [u64; 4], data: u64) -> String {
    let mut at = MIB / 512;
    let mut o = format!("label: gpt\nlabel-id: {}\nunit: sectors\n", hw::own_id(id, "0"));
    for (part, size, kind, name) in [
        ("e", e, "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "efi"),
        ("1", c, "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", "config"),
        ("2", b, "0fc63daf-8483-4772-8e79-3d69d8477de4", "boot"),
        ("a", r, "0fc63daf-8483-4772-8e79-3d69d8477de4", "root-a"),
        ("b", r, "0fc63daf-8483-4772-8e79-3d69d8477de4", "root-b"),
        ("d", data, "0fc63daf-8483-4772-8e79-3d69d8477de4", "data"),
    ] {
        let size = size / 512;
        o += &format!("start={at}, {}type={kind}, uuid={}, name={name}\n", if size > 0 { format!("size={size}, ") } else { String::new() }, hw::own_id(id, part));
        at += size;
    }
    o
}
/// A number that no connected drive has.
fn fresh_id(all: &[Value]) -> Result<String> {
    loop {
        let mut b = [0u8; 2];
        std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut b)?;
        let id = util::hex(&b);
        let start = hw::own_id(&id, "0")[..23].to_owned();
        if id != hw::IMAGE_ID && !all.iter().any(|d| d["partuuid"].as_str().is_some_and(|u| u.to_lowercase().starts_with(&start))) {
            return Ok(id);
        }
    }
}

/// Everything mounted below here goes away again, whatever happens.
struct Mounts(PathBuf, Vec<PathBuf>);
impl Mounts {
    fn add(&mut self, name: &str, args: &[&str], what: &str) -> Result<PathBuf> {
        let at = self.0.join(name);
        std::fs::create_dir_all(&at)?;
        let to = at.to_string_lossy().into_owned();
        let mut a = args.to_vec();
        a.extend([what, &to]);
        util::run("mount", &a)?;
        self.1.push(at.clone());
        Ok(at)
    }
    fn close(&mut self) -> Result<()> {
        while let Some(m) = self.1.pop() {
            if let Err(e) = util::run("umount", &[&m]) {
                let _ = util::run("umount", &["-l", &m.to_string_lossy()]);
                return Err(e);
            }
            let _ = std::fs::remove_dir(&m);
        }
        Ok(())
    }
}
impl Drop for Mounts {
    fn drop(&mut self) {
        while !self.1.is_empty() {
            let _ = self.close();
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}
fn copy(from: &Path, to: &Path, p: &mut Progress, what: &str, span: (u64, u64)) -> Result<()> {
    let used = |d: &Path| hw::space(d).map_or(0, |s| s.total.saturating_sub(s.available));
    let (size, before) = (used(from).max(1), used(to));
    let errors = common::run_dir().join("copy-errors");
    let mut c = Command::new("cp").args(["-ax", "-T"]).args([from, to]).stdout(Stdio::null()).stderr(std::fs::File::create(&errors)?).spawn()?;
    let s = loop {
        if let Some(s) = c.try_wait()? {
            break s;
        }
        let n = used(to).saturating_sub(before).min(size);
        p.say(format!("{what}: {} of {} MB", n / MIB, size / MIB), Some((span.0 + n * (span.1 - span.0) / size) as u8));
        std::thread::sleep(Duration::from_secs(1));
    };
    if !s.success() {
        bail!("the copy failed: {}", std::fs::read_to_string(&errors).unwrap_or_default().lines().take(3).collect::<Vec<_>>().join("; "));
    }
    Ok(())
}

/// `data_mb` is the size of the data partition; 0 for the rest of the drive.
pub fn run(name: &str, confirm: &str, seen: u64, data_mb: u64, p: &mut Progress) -> Result<Value> {
    if confirm != format!("erase {name}") {
        bail!("type \"erase {name}\" to confirm");
    }
    if !possible() {
        bail!("this system cannot be put on another drive: it was not started from a NuvoraOS stick on a machine with UEFI");
    }
    let b = blockers();
    if !b.is_empty() {
        bail!("apps are not taken along. Save what you need from {} with Backups, remove them here, and install them again on the new drive", b.join(", "));
    }
    let _t = drives::table();
    let (d, all) = storage::device(name)?;
    if d["type"] != "disk" || storage::system_disk(&d, &all) {
        bail!("{name} is not a drive that can be used");
    }
    if seen == 0 || d["size"].as_u64() != Some(seen) {
        bail!("{name} is not the drive that was shown any more; look at the list again");
    }
    if let Some(r) = reason(&d, &all) {
        bail!("{name} cannot be used: {r}");
    }
    let most = room(seen).context("the drive is too small")?;
    let data = data_mb * MIB;
    if data != 0 && !(DATA..=most).contains(&data) {
        bail!("the space for apps and files can be {} to {} MB on this drive", DATA / MIB, most / MIB);
    }
    let have = hw::space(&common::state_dir()).map_or(0, |s| s.total.saturating_sub(s.available));
    if have + GIB > if data == 0 { most } else { data } {
        bail!("the files on this stick do not fit on {name}");
    }
    let disk = d["path"].as_str().context("no device path")?.to_owned();
    let id = fresh_id(&all)?;

    p.say("Making the partitions", Some(1));
    util::run_in("sfdisk", &["--wipe", "always", "--wipe-partitions", "always", "-q", &disk], Some(&table(&id, sizes()?, data)))?;
    let _ = util::run("partprobe", &[&disk]);
    util::run("udevadm", &["settle", "-t", "20"])?;
    let part = |n: u32| if disk.ends_with(|c: char| c.is_ascii_digit()) { format!("{disk}p{n}") } else { format!("{disk}{n}") };
    for n in 1..=6 {
        let at = part(n);
        for _ in 0..50 {
            if Path::new(&at).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if !Path::new(&at).exists() {
            bail!("the new partition {at} did not appear; restart and try again");
        }
    }
    p.say("Making the file systems", Some(3));
    util::run("mkfs.vfat", &["-F", "32", "-n", "NUVORA-EFI", &part(1)])?;
    util::run("mkfs.vfat", &["-n", "NUVORA", &part(2)])?;
    for (n, label) in [(3, "nuvora-boot"), (4, "nuvora-root-a"), (6, "nuvora-data")] {
        // Without what the signed GRUB of Debian 12 cannot read.
        util::run("mkfs.ext4", &["-q", "-F", "-O", "^orphan_file,^metadata_csum_seed", "-m", "1", "-L", label, &part(n)])?;
    }
    let mut m = Mounts(common::run_dir().join("install"), vec![]);
    std::fs::create_dir_all(&m.0)?;
    util::chmod(&m.0, 0o700)?;

    // The system, without what is mounted into it.
    let from = m.add("from", &["--bind"], "/")?;
    let root = m.add("root", &["-t", "ext4", "-o", "noatime"], &part(4))?;
    copy(&from, &root, p, "Copying the system", (5, 60))?;
    // This is what tells two machines apart.
    std::fs::write(root.join("etc/machine-id"), "")?;
    let _ = std::fs::remove_file(root.join("var/lib/dbus/machine-id"));
    let _ = std::fs::remove_file(root.join("var/lib/systemd/random-seed"));

    p.say("Copying settings and files", Some(62));
    let files = m.add("data", &["-t", "ext4", "-o", "noatime"], &part(6))?;
    settings(&files)?;
    for folder in ["media", "home"] {
        let src = Path::new("/data").join(folder);
        if src.is_dir() {
            util::run("cp", &["-ax", "-T", &src.to_string_lossy(), &files.join(folder).to_string_lossy()])?;
        }
    }
    let config = m.add("config", &["-t", "vfat", "-o", "umask=0077"], &part(2))?;
    for e in std::fs::read_dir("/config")?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
        if !["setup-code.txt", "boot-log.txt", "boot-log-previous.txt"].contains(&e.file_name().to_string_lossy().as_ref()) {
            std::fs::copy(e.path(), config.join(e.file_name()))?;
        }
    }

    p.say("Making it start", Some(70));
    let slot = hw::slot().context("this system was not started from a NuvoraOS slot")?;
    let boot = m.add("boot", &["-t", "ext4"], &part(3))?;
    util::run("cp", &["-a", "-T", &format!("/boot/{slot}"), &boot.join("a").to_string_lossy()])?;
    std::fs::create_dir_all(boot.join("grub"))?;
    std::fs::write(boot.join("disk-id"), format!("{id}\n"))?;
    std::fs::write(boot.join("slots"), "default=a\ntrial=\ntries=0\ngood=a\n")?;
    if data != 0 {
        std::fs::write(boot.join("data-fixed"), format!("{data_mb}\n"))?;
    }
    util::run("/usr/lib/nuvora/boot-config", &[boot.to_string_lossy().as_ref(), "trial="])?;
    let uuid = util::run("blkid", &["-p", "-s", "UUID", "-o", "value", &part(3)])?.trim().to_owned();
    if uuid.is_empty() {
        bail!("the boot partition has no identity");
    }
    let efi = m.add("efi", &["-t", "vfat", "-o", "umask=0077"], &part(1))?;
    util::run("/usr/lib/nuvora/efi-files", &[efi.to_string_lossy().as_ref(), &uuid])?;

    p.say("Checking the copy", Some(75));
    util::run("sync", &[] as &[&str])?;
    let _ = std::fs::write("/proc/sys/vm/drop_caches", "1");
    drives::same(&Path::new("/boot").join(&slot), &boot.join("a"))?;
    drives::same(&from.join("usr"), &root.join("usr"))?;
    m.close()?;
    for n in [3, 4, 6] {
        util::run("e2fsck", &["-f", "-n", &part(n)]).context("the new file system has errors; the drive may be failing")?;
    }
    p.say("Adding it to the start menu of this machine", Some(97));
    let listed = entry(&disk);
    if let Err(e) = &listed {
        eprintln!("start entry: {e:#}");
    }
    p.say("Installed", Some(100));
    Ok(json!({ "drive": name, "listed": listed.is_ok() }))
}
/// The settings without what belongs to the stick only. The database of the dashboard is taken from the copy that
/// the API service made, because the file itself changes all the time.
fn settings(to: &Path) -> Result<()> {
    let (src, dst) = (common::state_dir(), to.join("nuvora"));
    util::run("cp", &["-ax", "-T", &src.to_string_lossy(), &dst.to_string_lossy()])?;
    let state = dst.join("state");
    for f in ["nuvora.db", "nuvora.db-wal", "nuvora.db-shm", "setup-code"] {
        let _ = std::fs::remove_file(state.join(f));
    }
    let _ = std::fs::remove_dir_all(state.join("updates"));
    std::fs::rename(state.join("install.db"), state.join("nuvora.db")).context("the copy of the accounts is missing")?;
    std::fs::File::open(state.join("nuvora.db"))?.sync_all()?;
    Ok(())
}
/// The firmware also finds the loader without this entry, but then a drive that is asked earlier may win.
fn entry(disk: &str) -> Result<()> {
    if !Path::new("/sys/firmware/efi/efivars").exists() {
        bail!("this machine was not started with UEFI");
    }
    let list = util::run("efibootmgr", &[] as &[&str])?;
    for n in old_entries(&list) {
        let _ = util::run("efibootmgr", &["-q", "-b", &n, "-B"]);
    }
    let loader = std::fs::read_dir("/usr/lib/shim")?.flatten().find_map(|e| match e.file_name().to_string_lossy().as_ref() {
        "shimx64.efi.signed" => Some(r"\EFI\BOOT\BOOTX64.EFI"),
        "shimaa64.efi.signed" => Some(r"\EFI\BOOT\BOOTAA64.EFI"),
        _ => None,
    });
    util::run("efibootmgr", &["-q", "-c", "-d", disk, "-p", "1", "-L", "NuvoraOS", "-l", loader.context("no loader")?]).map(drop)
}
fn old_entries(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|l| {
            let (n, name) = l.strip_prefix("Boot")?.split_at_checked(4)?;
            let name = name.trim_start_matches('*').trim_start().split('\t').next()?.trim();
            (name == "NuvoraOS" && n.bytes().all(|b| b.is_ascii_hexdigit())).then(|| n.to_owned())
        })
        .collect()
}
/// "Grow now" also ends a size that was chosen at installation.
pub fn grow() -> Result<()> {
    let _ = std::fs::remove_file(FIXED);
    util::run("/usr/lib/nuvora/grow-data", &[] as &[&str]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partitions_follow_each_other_and_keep_the_order_of_the_image() {
        let t = table("beef", [64 * MIB, 16 * MIB, 768 * MIB, 3072 * MIB], 0);
        let l: Vec<&str> = t.lines().skip(3).collect();
        assert_eq!(l.len(), 6);
        assert!(l[0].starts_with("start=2048, size=131072, ") && l[0].contains("uuid=4e55564f-5241-4f53-beef-00000000000e"));
        assert!(l[1].starts_with("start=133120, size=32768, ") && l[1].contains("beef-000000000001"));
        assert!(l[5].starts_with("start=14321664, type=") && l[5].contains("beef-00000000000d"), "{}", l[5]);
        assert!(table("beef", [64 * MIB, 16 * MIB, 768 * MIB, 3072 * MIB], 8 * GIB).lines().last().unwrap().contains("size=16777216, "));
    }
    #[test]
    fn only_our_own_start_entries_are_replaced() {
        let l = "BootCurrent: 0003\nBootOrder: 0003,0001\nBoot0001* Windows Boot Manager\tHD(1,GPT)\nBoot0003* NuvoraOS\tHD(1,GPT)\nBoot000A  NuvoraOS\tHD(1)\nBoot0004* NuvoraOS old\tHD(1)";
        assert_eq!(old_entries(l), ["0003", "000A"]);
    }
    #[test]
    fn nothing_happens_without_the_typed_name() {
        assert!(run("sda", "sda", 1, 0, &mut Progress::quiet()).unwrap_err().to_string().contains("erase sda"));
    }
}
