//! Disk memory: programs that do nothing at the moment move to a drive, which leaves more real memory for the rest.
//! Memory holds passwords, so everything is encrypted with a key that is made at each start and never stored.
use crate::storage::{all, system_disk};
use crate::{drives, util};
use anyhow::{Context, Result, bail};
use common::hw;
use common::proto::DiskMemory;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const NAME: &str = "nuvora-memory";
static ONE: Mutex<()> = Mutex::new(());

pub fn saved() -> DiskMemory {
    util::load("disk-memory.json")
}
/// Whether it lies on the file system or partition with this identity.
pub fn uses(uuid: &str) -> bool {
    let m = saved();
    !uuid.is_empty() && m.on && m.place.split_once(':').is_some_and(|(_, u)| u == uuid)
}
/// The folder for the file, or the partition itself.
enum Place {
    File(PathBuf),
    Partition(String),
}
fn place(m: &DiskMemory) -> Result<Place> {
    if m.place == "card" {
        return Ok(Place::File(common::state_dir().join("disk-memory")));
    }
    let (kind, id) = m.place.split_once(':').context("choose where the disk memory goes")?;
    let list = all()?;
    let found = |key: &str| list.iter().find(|d| d[key] == id && !system_disk(d, &list)).context("the drive for the disk memory is not connected");
    match kind {
        "drive" => {
            let k = drives::known().into_iter().find(|k| k.uuid == id).context("this drive does not come back after a restart; switch that on first")?;
            if found("uuid")?["fstype"] != "ext4" {
                bail!("a file for disk memory needs a drive with ext4");
            }
            let root = Path::new("/media").join(&k.dir);
            if !drives::is_mount(&root) {
                bail!("the drive for the disk memory is not mounted");
            }
            Ok(Place::File(drives::own_folder(&root)?.join("disk-memory")))
        }
        "partition" => {
            let d = found("partuuid")?;
            if d["type"] != "part" || !crate::storage::mounts(d).iter().all(|m| m == "[SWAP]") {
                bail!("this partition is in use; eject it first");
            }
            Ok(Place::Partition(d["path"].as_str().context("no device path")?.into()))
        }
        _ => bail!("choose where the disk memory goes"),
    }
}
fn mapped() -> bool {
    Path::new("/dev/mapper").join(NAME).exists()
}
fn off() -> Result<()> {
    if !mapped() {
        return Ok(());
    }
    let dev = format!("/dev/mapper/{NAME}");
    if let Some(s) = hw::disk_memory() {
        let m = hw::memory();
        // What lies there has to fit back into memory, or programs would be stopped.
        if s.used > m.available * 9 / 10 {
            bail!("{} MB lie in disk memory, but only {} MB of memory are free; stop some apps first", s.used >> 20, m.available >> 20);
        }
        util::run("swapoff", &[&dev])?;
    }
    // The loop device under a file goes away by itself with its last user.
    util::run("cryptsetup", &["close", NAME]).map(drop)
}
fn file(f: &Path, size: u64) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    if f.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        bail!("{} is not a file of NuvoraOS", f.display());
    }
    if f.metadata().map_or(0, |m| m.len()) != size {
        let _ = std::fs::remove_file(f);
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(f)?;
        // Real blocks, so that a full drive cannot break the memory later.
        if let Err(e) = util::run("fallocate", &["-l", &size.to_string(), &f.to_string_lossy()]) {
            let _ = std::fs::remove_file(f);
            return Err(e);
        }
    }
    let dev = util::run("losetup", &["-f", "--show", "--direct-io=on", &f.to_string_lossy()]).or_else(|_| util::run("losetup", &["-f", "--show", &f.to_string_lossy()]))?;
    Ok(dev.trim().to_owned())
}
fn on(m: &DiskMemory) -> Result<()> {
    let (dev, looped) = match place(m)? {
        Place::File(f) => (file(&f, (m.size_mb as u64) << 20)?, true),
        Place::Partition(p) => (p, false),
    };
    let r = (|| {
        let _ = util::run("modprobe", &["dm-crypt"]);
        // Discards are not passed on: they would show which parts are in use.
        util::run("cryptsetup", &["open", "--type", "plain", "--cipher", "aes-xts-plain64", "--key-size", "256", "--key-file", "/dev/urandom", &dev, NAME])?;
        let map = format!("/dev/mapper/{NAME}");
        // Below compressed memory, which is much faster and stays the first choice.
        util::run("mkswap", &["-L", NAME, &map]).and_then(|_| util::run("swapon", &["-p", "5", &map])).inspect_err(|_| {
            let _ = util::run("cryptsetup", &["close", NAME]);
        })
    })();
    if looped {
        // Marked to go away with its last user: now after an error, otherwise when the memory is switched off.
        let _ = util::run("losetup", &["-d", &dev]);
    }
    r.map(drop)
}
/// Bring the saved choice into effect.
pub fn apply() -> Result<()> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let m = saved();
    if m.on && hw::disk_memory().is_none() { on(&m) } else { Ok(()) }
}
pub fn set(m: DiskMemory, confirm: &str) -> Result<()> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let old = saved();
    if !m.on {
        off()?;
        if let Ok(Place::File(f)) = place(&old) {
            let _ = std::fs::remove_file(f);
        }
        return util::save("disk-memory.json", &DiskMemory { on: false, ..m });
    }
    let target = place(&m)?;
    match &target {
        Place::Partition(p) => {
            let name = p.trim_start_matches("/dev/");
            let again = old.on && old.place == m.place;
            if !again && confirm != format!("erase {name}") {
                bail!("everything on {name} will be overwritten; type \"erase {name}\" to confirm");
            }
            if !again {
                drives::unused(&crate::storage::device(name)?.0)?;
            }
        }
        Place::File(f) => {
            let have = f.metadata().map_or(0, |m| m.len());
            let max = common::memory::file_limit(f.parent().context("no folder")?, m.place == "card", have);
            if !(common::memory::SMALLEST_MB..=max).contains(&m.size_mb) {
                bail!("disk memory here can have {} to {max} MB", common::memory::SMALLEST_MB);
            }
        }
    }
    off()?;
    if old.place != m.place {
        if let Ok(Place::File(f)) = place(&old) {
            let _ = std::fs::remove_file(f);
        }
    }
    if let Err(e) = on(&m) {
        util::save("disk-memory.json", &DiskMemory { on: false, ..old })?;
        return Err(e);
    }
    util::save("disk-memory.json", &m)
}
