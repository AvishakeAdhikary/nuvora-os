//! Drives and network shares.
use crate::{drives, util};
use anyhow::{Context, Result, bail};
use common::proto::{Share, installed};
use serde_json::{Value, json};
use std::fmt::Write;
use std::path::{Path, PathBuf};

fn lsblk() -> Result<Value> {
    let t = util::run("lsblk", &["-J", "-b", "-o", "NAME,KNAME,PATH,SIZE,TYPE,FSTYPE,LABEL,UUID,PARTUUID,PARTTYPE,PTTYPE,MOUNTPOINTS,RM,RO,TRAN,MODEL,PKNAME"])?;
    Ok(serde_json::from_str(&t)?)
}
fn flatten(v: &Value, out: &mut Vec<Value>) {
    for d in v.as_array().into_iter().flatten() {
        out.push(d.clone());
        flatten(&d["children"], out);
    }
}
/// Every drive and partition in one list.
pub fn all() -> Result<Vec<Value>> {
    let mut all = vec![];
    flatten(&lsblk()?["blockdevices"], &mut all);
    Ok(all)
}
pub fn device(name: &str) -> Result<(Value, Vec<Value>)> {
    let all = all()?;
    let d = all.iter().find(|d| d["name"] == name).cloned().with_context(|| format!("no drive called {name}"))?;
    Ok((d, all))
}
pub fn mounts(d: &Value) -> Vec<String> {
    d["mountpoints"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(str::to_owned)).collect()
}
/// The disk NuvoraOS runs from. It can never be mounted, unmounted or erased from the dashboard.
pub fn system_disk(d: &Value, all: &[Value]) -> bool {
    let disk = d["pkname"].as_str().or(d["name"].as_str()).unwrap_or("");
    all.iter().any(|x| {
        (x["name"] == disk || x["pkname"] == disk)
            && (common::hw::own_partition(x["name"].as_str().unwrap_or(""), x["partuuid"].as_str())
                || mounts(x).iter().any(|m| ["/", "/boot", "/data", "/config", "/boot/efi", "[SWAP]"].contains(&m.as_str())))
    })
}

pub fn mount(name: &str) -> Result<Value> {
    let _t = drives::table();
    let (d, all) = device(name)?;
    if system_disk(&d, &all) {
        bail!("{name} belongs to the system disk");
    }
    if let Some(k) = drives::known().iter().find(|k| d["uuid"] == k.uuid.as_str()) {
        return mount_at(&d, &Path::new("/media").join(&k.dir));
    }
    let label: String = d["label"].as_str().unwrap_or(name).chars().map(|c| if c.is_ascii_alphanumeric() || "-_".contains(c) { c } else { '-' }).collect();
    let mut dir = PathBuf::from("/media").join(if util::name_ok(&label) { &label } else { name });
    if crate::remote::owns(&dir.file_name().unwrap_or_default().to_string_lossy()) || std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
        dir = PathBuf::from("/media").join(name);
    }
    mount_at(&d, &dir)
}
pub fn mount_at(d: &Value, dir: &Path) -> Result<Value> {
    if let Some(m) = mounts(d).iter().find(|m| m.starts_with("/media/")) {
        return Ok(json!({ "path": m }));
    }
    if drives::is_mount(dir) {
        bail!("another drive is mounted at {}", dir.display());
    }
    let fs = d["fstype"].as_str().context("this drive has no file system yet")?;
    std::fs::create_dir_all(dir)?;
    let media = util::gid("media").unwrap_or(0);
    let base = "nosuid,nodev,noatime";
    let (kind, opts) = match fs {
        "vfat" | "exfat" => (fs, format!("{base},gid={media},umask=0002")),
        "ntfs" => ("ntfs-3g", format!("{base},gid={media},umask=0002")),
        "ext2" | "ext3" | "ext4" => ("ext4", base.to_owned()),
        "btrfs" | "f2fs" => (fs, base.to_owned()),
        f => bail!("{f} drives are not supported"),
    };
    let path = d["path"].as_str().context("no device path")?;
    util::run("mount", &["-t", kind, "-o", &opts, path, &dir.to_string_lossy()])?;
    if matches!(kind, "ext4" | "btrfs" | "f2fs") && std::fs::read_dir(dir)?.flatten().all(|e| e.file_name() == "lost+found") {
        util::chown(dir, 0, media)?;
        util::chmod(dir, 0o2775)?;
    }
    Ok(json!({ "path": dir }))
}
pub fn unmount(name: &str) -> Result<()> {
    let _t = drives::table();
    let (d, all) = device(name)?;
    if system_disk(&d, &all) {
        bail!("{name} belongs to the system disk");
    }
    drives::unused(&d)?;
    for m in mounts(&d) {
        util::run("umount", &[&m]).with_context(|| "the drive is in use; stop the apps that use it first")?;
        let _ = std::fs::remove_dir(&m);
    }
    util::run("sync", &[] as &[&str]).map(drop)
}
pub fn label_ok(label: &str) -> Result<()> {
    if util::name_ok(label) && label.len() <= 11 { Ok(()) } else { bail!("a label has up to 11 letters, digits, - or _") }
}
pub fn fs_ok(fs: &str) -> Result<()> {
    if matches!(fs, "ext4" | "exfat" | "btrfs") { Ok(()) } else { bail!("cannot create {fs}; choose ext4, exfat or btrfs") }
}
pub fn make_fs(fs: &str, label: &str, path: &str) -> Result<()> {
    match fs {
        "ext4" => util::run("mkfs.ext4", &["-q", "-F", "-L", label, path])?,
        "exfat" => util::run("mkfs.exfat", &["-L", label, path])?,
        "btrfs" => util::run("mkfs.btrfs", &["-q", "-f", "-L", label, path])?,
        _ => return fs_ok(fs),
    };
    Ok(())
}
pub fn format(name: &str, fs: &str, label: &str, confirm: &str, seen: u64) -> Result<()> {
    if confirm != format!("erase {name}") {
        bail!("type \"erase {name}\" to confirm");
    }
    let _t = drives::table();
    let (d, all) = device(name)?;
    if system_disk(&d, &all) {
        bail!("{name} belongs to the system disk and will not be erased");
    }
    if seen != 0 && d["size"].as_u64() != Some(seen) {
        bail!("{name} is not the drive that was shown any more; look at the list again");
    }
    drives::unused(&d)?;
    if !matches!(d["type"].as_str(), Some("disk" | "part")) || d["ro"] == true {
        bail!("{name} is not a drive that can be erased");
    }
    if !mounts(&d).is_empty() || d["children"].as_array().into_iter().flatten().any(|c| !mounts(c).is_empty()) {
        bail!("unmount the drive first");
    }
    label_ok(label)?;
    fs_ok(fs)?;
    let mut path = d["path"].as_str().context("no device path")?.to_owned();
    if d["type"] == "disk" {
        util::run_in("sfdisk", &["--wipe", "always", "-q", &path], Some("label: gpt\n,\n"))?;
        util::run("udevadm", &["settle", "-t", "10"])?;
        path = if path.ends_with(|c: char| c.is_ascii_digit()) { format!("{path}p1") } else { format!("{path}1") };
    }
    make_fs(fs, label, &path)?;
    util::run("udevadm", &["settle", "-t", "10"]).map(drop)
}
pub fn smart(disk: &str) -> Result<Value> {
    if !util::name_ok(disk) || !Path::new("/sys/block").join(disk).exists() {
        bail!("no disk called {disk}");
    }
    if disk.starts_with("mmcblk") {
        let r = |f: &str| common::hw::read(&format!("/sys/block/{disk}/device/{f}"));
        return Ok(json!({ "kind": "card", "name": r("name"), "manufacturer": r("manfid"), "date": r("date"),
            "note": "SD cards do not report wear, so there is no health value to show." }));
    }
    // smartctl uses its exit code for disk status, so read the JSON whatever the code is.
    let out = std::process::Command::new("smartctl").args(["-j", "-a", &format!("/dev/{disk}")]).output()?;
    let v: Value = serde_json::from_slice(&out.stdout).context("smartctl gave no result")?;
    Ok(json!({ "kind": "disk", "passed": v["smart_status"]["passed"], "model": v["model_name"], "serial": v["serial_number"],
        "temperature": v["temperature"]["current"], "hours": v["power_on_time"]["hours"],
        "message": v["smartctl"]["messages"][0]["string"], "attributes": v["ata_smart_attributes"]["table"] }))
}

fn share_path(p: &str) -> Result<PathBuf> {
    let c = std::fs::canonicalize(p).with_context(|| format!("{p} does not exist"))?;
    if !(c.starts_with(common::media_dir()) || c.starts_with("/media")) || c.to_string_lossy().contains(['\n', '"', '\\']) {
        bail!("only folders in the media library or on external drives can be shared");
    }
    Ok(c)
}
pub fn smb_conf(shares: &[Share]) -> Result<String> {
    let base = common::state_dir().join("samba");
    let mut o = format!(
        "# Generated by NuvoraOS\n[global]\nserver string = NuvoraOS\nworkgroup = WORKGROUP\nserver role = standalone server\n\
         server min protocol = SMB2\nmap to guest = never\nload printers = no\ndisable spoolss = yes\nlog level = 1\nlogging = systemd\n\
         passdb backend = tdbsam:{b}/passdb.tdb\nprivate dir = {b}\nstate directory = {b}\n\
         use sendfile = yes\naio read size = 1\naio write size = 1\nvfs objects = catia fruit streams_xattr\nfruit:metadata = stream\n",
        b = base.display()
    );
    for s in shares.iter().filter(|s| s.smb) {
        if !util::name_ok(&s.name) || ["global", "homes", "printers"].contains(&s.name.to_lowercase().as_str()) {
            bail!("{} is not a usable share name", s.name);
        }
        let _ = write!(
            o,
            "\n[{}]\npath = {}\nread only = yes\nvalid users = admin, @nuvora-files\n{}force group = media\ncreate mask = 0664\ndirectory mask = 2775\n",
            s.name,
            share_path(&s.path)?.display(),
            // Members of `media` may change files, the others in `nuvora-files` may only see them.
            if s.writable { "write list = admin, @media\n" } else { "" }
        );
    }
    // Everybody's private files, under their login name. Nobody sees that others exist.
    o.push_str("\n[homes]\ncomment = Private files\nbrowseable = no\nread only = no\nvalid users = %S\ninvalid users = admin, root\ncreate mask = 0660\ndirectory mask = 2770\n");
    Ok(o)
}
pub fn exports(shares: &[Share]) -> Result<String> {
    let mut o = String::from("# Generated by NuvoraOS\n");
    for s in shares.iter().filter(|s| !s.nfs.is_empty()) {
        let ok = s.nfs.split_once('/').is_some_and(|(a, p)| a.parse::<std::net::IpAddr>().is_ok() && p.parse::<u8>().is_ok_and(|p| p <= 128));
        if !ok {
            bail!("{}: give the NFS clients as a network, such as 192.168.1.0/24", s.name);
        }
        let _ = writeln!(o, "\"{}\" {}({},sync,no_subtree_check,root_squash)", share_path(&s.path)?.display(), s.nfs, if s.writable { "rw" } else { "ro" });
    }
    Ok(o)
}
pub fn set_shares(shares: Vec<Share>, password: Option<String>) -> Result<()> {
    smb_conf(&shares)?;
    exports(&shares)?;
    util::save("shares.json", &shares)?;
    apply_shares(password)
}
pub fn apply_shares(password: Option<String>) -> Result<()> {
    let shares: Vec<Share> = util::load("shares.json");
    // A share on a drive that is not plugged in is skipped, not a reason to stop the rest.
    let here: Vec<Share> = shares.into_iter().filter(|s| share_path(&s.path).is_ok()).collect();
    if installed("samba").is_some() {
        let dir = common::state_dir().join("samba");
        std::fs::create_dir_all(&dir)?;
        util::chmod(&dir, 0o700)?;
        util::write("/etc/samba/smb.conf".as_ref(), smb_conf(&here)?, 0o644)?;
        if let Some(p) = password.filter(|p| !p.is_empty()) {
            if p.len() < 8 || p.contains(['\n', '\r']) {
                bail!("the share password needs at least 8 characters");
            }
            util::run_in("smbpasswd", &["-s", "-a", "admin"], Some(&format!("{p}\n{p}\n")))?;
        }
        let _ = util::run("smbcontrol", &["smbd", "reload-config"]);
    }
    if installed("nfs").is_some() {
        util::write("/etc/exports.d/nuvora.exports".as_ref(), exports(&here)?, 0o644)?;
        let _ = util::run("exportfs", &["-ra"]);
    }
    Ok(())
}
/// End the use of every network folder, so that everybody comes back with the rights of today.
pub fn cut_shares() {
    let shares: Vec<Share> = util::load("shares.json");
    for n in shares.iter().filter(|s| s.smb).map(|s| s.name.as_str()).chain(["homes", "*"]) {
        let _ = util::run("smbcontrol", &["smbd", "close-share", n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_disk_is_recognised_by_partition_and_mount() {
        let all: Vec<Value> = serde_json::from_str(r#"[
            {"name":"mmcblk1","pkname":null,"mountpoints":[null]},
            {"name":"mmcblk1p5","pkname":"mmcblk1","partuuid":"4e55564f-5241-4f53-8000-00000000000d","mountpoints":[null]},
            {"name":"sda","pkname":null,"mountpoints":[null]},{"name":"sda1","pkname":"sda","partuuid":"1","mountpoints":["/media/x"]},
            {"name":"sdb","pkname":null,"mountpoints":[null]},{"name":"sdb1","pkname":"sdb","partuuid":"2","mountpoints":["/data"]},
            {"name":"sdc","pkname":null,"mountpoints":[null]},{"name":"sdc5","pkname":"sdc","partuuid":"4e55564f-5241-4f53-8000-00000000000d","mountpoints":[null]}]"#).unwrap();
        let is = |n: &str| system_disk(all.iter().find(|d| d["name"] == n).unwrap(), &all);
        assert!(is("mmcblk1") && is("mmcblk1p5") && is("sdb") && is("sdb1"));
        assert!(!is("sda") && !is("sda1"));
        assert!(!is("sdc5"), "another NuvoraOS card in a USB reader is an ordinary drive");
    }
    #[test]
    fn erase_needs_the_typed_name() {
        let e = format("sda", "ext4", "x", "yes", 0).unwrap_err().to_string();
        assert!(e.contains("erase sda"));
    }
    #[test]
    fn shares_stay_in_allowed_folders() {
        let s = |p: &str| vec![Share { name: "x".into(), path: p.into(), smb: true, ..Default::default() }];
        assert!(smb_conf(&s("/etc")).is_err());
        assert!(smb_conf(&[]).unwrap().contains("map to guest = never"));
    }
}
