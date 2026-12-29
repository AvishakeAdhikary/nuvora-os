//! Everybody with an account in the dashboard also has one in the system, without a password and
//! without any administrator rights. It owns their private files and runs their command line.
use crate::{storage, system, term::Shell, util};
use anyhow::{Context, Result, bail};
use common::proto::{PEOPLE, Person, installed, people_dir};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const FILE: &str = "people.json";
/// Everybody; those who see the library and drives; those whose SSH only reaches their files.
const ALL: &str = "nuvora-people";
const SEE: &str = "nuvora-files";
const SFTP: &str = "nuvora-sftp";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    people: Vec<Person>,
    /// Number to login name. It stays the same when the dashboard name changes, and is never given to somebody else.
    logins: BTreeMap<u32, String>,
}
fn home(uid: u32) -> PathBuf {
    people_dir().join(uid.to_string()).join("files")
}
fn known(uid: u32) -> Result<(Person, String)> {
    let s: Saved = util::load(FILE);
    let p = s.people.into_iter().find(|p| p.uid == uid).context("this account is not set up yet")?;
    Ok((p, s.logins.get(&uid).cloned().context("this account is not set up yet")?))
}
/// The dashboard name if Linux can use it and nothing else has it.
fn login(name: &str, uid: u32, taken: impl Fn(&str) -> bool) -> String {
    let n = name.to_lowercase();
    let good = n.starts_with(|c: char| c.is_ascii_lowercase()) && n.len() <= 32 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b));
    if good && !["admin", "root", "nuvora", "homes", "global"].contains(&n.as_str()) && !taken(&n) { n } else { format!("p{uid}") }
}

pub fn set(people: Vec<Person>) -> Result<Value> {
    let mut seen = BTreeSet::new();
    if people.iter().any(|p| !PEOPLE.contains(&p.uid) || p.files > 2 || !seen.insert(p.uid)) {
        bail!("bad number for an account");
    }
    let old: Saved = util::load(FILE);
    let logins = old.logins;
    if old.people != people {
        util::save(FILE, &Saved { people, logins })?;
    }
    apply()
}

/// Make the system match the list. Also at each start, because a new system version comes without the accounts.
pub fn apply() -> Result<Value> {
    let base = people_dir();
    std::fs::create_dir_all(&base)?;
    util::chmod(&base, 0o711)?;
    let mut s: Saved = util::load(FILE);
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    let groups = std::fs::read_to_string("/etc/group")?;
    let (mut changed, mut out) = (false, serde_json::Map::new());
    // First those who have to go.
    for (uid, name) in accounts(&passwd) {
        if !s.people.iter().any(|p| p.uid == uid) {
            end(uid);
            util::run("userdel", &[&name])?;
            changed = true;
        }
    }
    for (uid, name) in &s.logins {
        if !s.people.iter().any(|p| p.uid == *uid) {
            let _ = std::fs::remove_file(keys_file(name));
        }
    }
    for p in &s.people {
        let other = |n: &str| {
            let not_mine = |id: Option<u32>| id.is_some_and(|i| i != p.uid);
            not_mine(util::uid(n)) || not_mine(util::gid(n)) || s.logins.iter().any(|(u, l)| *u != p.uid && l == n)
        };
        let name = match s.logins.get(&p.uid) {
            Some(l) if !other(l) => l.clone(),
            _ => login(&p.name, p.uid, other),
        };
        let mut want: Vec<&str> = vec![ALL];
        want.extend((p.files > 0).then_some(SEE));
        want.extend((p.files > 1).then_some("media"));
        want.extend((!p.shell).then_some(SFTP));
        let shell = if p.shell { "/bin/bash" } else { "/usr/sbin/nologin" };
        let (h, id) = (home(p.uid), p.uid.to_string());
        match accounts(&passwd).into_iter().find(|a| a.0 == p.uid) {
            None => {
                if util::gid(&name).is_none() {
                    util::run("groupadd", &["-g", &id, &name])?;
                }
                util::run("useradd", &["-u", &id, "-g", &id, "-G", &want.join(","), "-M", "-d", &h.to_string_lossy(), "-s", shell, &name])?;
                changed = true;
            }
            Some(_) => {
                let has: BTreeSet<&str> = groups.lines().filter(|l| l.rsplit(':').next().is_some_and(|m| m.split(',').any(|m| m == name))).filter_map(|l| l.split(':').next()).collect();
                let now = passwd.lines().find(|l| l.split(':').next() == Some(&name)).and_then(|l| l.rsplit(':').next());
                if has != want.iter().copied().collect() || now != Some(shell) {
                    // What is running keeps its old rights, so it ends.
                    end(p.uid);
                    util::run("usermod", &["-G", &want.join(","), "-s", shell, &name])?;
                    changed = true;
                }
            }
        }
        if !h.exists() {
            // The folder above belongs to root: SSH needs that to lock somebody in there.
            std::fs::create_dir_all(&h)?;
            util::chmod(h.parent().unwrap(), 0o711)?;
            hand_over(&h, p.uid)?;
        }
        // A line that is no key any more must not take the others away.
        let keys: String = p.keys.iter().filter_map(|k| system::ssh_lines(std::slice::from_ref(k)).ok()).collect();
        if std::fs::read_to_string(keys_file(&name)).unwrap_or_default() != keys {
            util::write(&keys_file(&name), keys, 0o644)?;
        }
        s.logins.insert(p.uid, name);
    }
    util::save(FILE, &s)?;
    let drive = network_drives(&s, changed);
    for p in &s.people {
        let l = &s.logins[&p.uid];
        out.insert(p.uid.to_string(), json!({ "login": l, "drive": drive.contains(l) }));
    }
    Ok(Value::Object(out))
}
fn accounts(passwd: &str) -> Vec<(u32, String)> {
    passwd.lines().filter_map(|l| {
        let mut f = l.split(':');
        let name = f.next()?;
        Some((f.nth(1)?.parse().ok()?, name.to_owned()))
    }).filter(|(u, _)| PEOPLE.contains(u)).collect()
}
fn keys_file(login: &str) -> PathBuf {
    common::state_dir().join("ssh/authorized_keys").join(login)
}
/// Stop everything that runs for somebody.
fn end(uid: u32) {
    let _ = util::run("systemctl", &["stop", &format!("nuvora-terminal-{uid}-*.service")]);
    for _ in 0..20 {
        // The exit code says that nothing was left.
        if util::run("pkill", &["-KILL", "-U", &uid.to_string()]).is_err() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
/// Take the password for network drives from everybody who may not have one. Returns who has one.
fn network_drives(s: &Saved, changed: bool) -> BTreeSet<String> {
    if installed("samba").is_none() {
        return BTreeSet::new();
    }
    let may: BTreeSet<&String> = s.people.iter().filter(|p| p.files > 0).filter_map(|p| s.logins.get(&p.uid)).collect();
    let mut has = BTreeSet::new();
    for l in util::run("pdbedit", &["-L"]).unwrap_or_default().lines() {
        let Some(n) = l.split(':').next().filter(|n| *n != "admin") else { continue };
        if may.contains(&n.to_owned()) {
            has.insert(n.to_owned());
        } else if let Err(e) = util::run("pdbedit", &["-x", "-u", n]) {
            eprintln!("could not take the network drive from {n}: {e:#}");
        }
    }
    if changed {
        storage::cut_shares();
    }
    has
}
pub fn password(uid: u32, password: &str) -> Result<Value> {
    let (p, login) = known(uid)?;
    if installed("samba").is_none() {
        bail!("install the app for network folders first");
    }
    if password.is_empty() {
        let _ = util::run("pdbedit", &["-x", "-u", &login]);
        storage::cut_shares();
    } else {
        if p.files == 0 {
            bail!("this account may not use files");
        }
        if password.len() < 10 || password.len() > 128 || password.contains(['\n', '\r']) {
            bail!("the password for network drives needs at least 10 characters");
        }
        util::run_in("smbpasswd", &["-s", "-a", &login], Some(&format!("{password}\n{password}\n")))?;
    }
    apply()
}

/// Let the owner and the dashboard's service into a file or folder, and nobody else. New files inside get the same.
fn acl(uid: u32, service: u32, folder: bool) -> Vec<u8> {
    let rw: u16 = if folder { 7 } else { 6 };
    let mut named = [uid, service];
    named.sort();
    let none = u32::MAX;
    let mut o = 2u32.to_le_bytes().to_vec();
    for (tag, perm, id) in [(0x01u16, rw, none), (0x02, rw, named[0]), (0x02, rw, named[1]), (0x04, 0, none), (0x10, rw, none), (0x20, 0, none)] {
        o.extend(tag.to_le_bytes());
        o.extend(perm.to_le_bytes());
        o.extend(id.to_le_bytes());
    }
    o
}
fn hand_over(p: &Path, uid: u32) -> Result<()> {
    let service = util::uid("nuvora").context("no nuvora account")?;
    let m = p.symlink_metadata()?;
    util::chown(p, uid, uid)?;
    if !(m.is_dir() || m.is_file()) {
        return Ok(());
    }
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p)?;
    if f.metadata()?.ino() != m.ino() {
        bail!("{} changed meanwhile", p.display());
    }
    if m.is_dir() {
        util::chmod(p, 0o2770)?;
    }
    let mut names = vec![c"system.posix_acl_access"];
    names.extend(m.is_dir().then_some(c"system.posix_acl_default"));
    let v = acl(uid, service, m.is_dir());
    for n in names {
        if unsafe { libc::fsetxattr(f.as_raw_fd(), n.as_ptr(), v.as_ptr().cast(), v.len(), 0) } != 0 {
            return Err(std::io::Error::last_os_error()).with_context(|| format!("cannot set who may open {}", p.display()));
        }
    }
    if m.is_dir() {
        for e in std::fs::read_dir(p)? {
            hand_over(&e?.path(), uid)?;
        }
    }
    Ok(())
}
/// The files of somebody whose account is gone go to another person, or away.
pub fn files(uid: u32, to: Option<u32>) -> Result<()> {
    let mut s: Saved = util::load(FILE);
    if !PEOPLE.contains(&uid) || s.people.iter().any(|p| p.uid == uid) {
        bail!("this account still exists");
    }
    let from = home(uid);
    if !from.exists() {
        return Ok(());
    }
    let own = from.parent().unwrap();
    // Out of everybody's reach while it changes hands.
    util::chmod(own, 0o700)?;
    if let Some(to) = to {
        known(to)?;
        if std::fs::read_dir(&from)?.next().is_some() {
            hand_over(&from, to)?;
            let label = s.logins.get(&uid).cloned().unwrap_or_else(|| uid.to_string());
            let goal = (0..).map(|n| home(to).join(if n == 0 { format!("From {label}") } else { format!("From {label} {n}") })).find(|p| p.symlink_metadata().is_err()).unwrap();
            std::fs::rename(&from, goal)?;
        }
    }
    std::fs::remove_dir_all(own)?;
    // Nothing carries the number any more, so the name is free again.
    s.logins.remove(&uid);
    util::save(FILE, &s)
}

/// Start a program with nothing but the rights of a person.
fn as_person(uid: u32, dir: &str) -> Result<Command> {
    let (p, _) = known(uid)?;
    let id = uid.to_string();
    let mut groups = vec![uid];
    if p.files > 0 {
        // Only for the fixed programs below. Whoever may just look never gets as far as the copy.
        groups.extend(util::gid("media"));
    }
    let groups: Vec<String> = groups.iter().map(u32::to_string).collect();
    let mut c = Command::new("setpriv");
    c.args(["--reuid", &id, "--regid", &id, "--groups", &groups.join(","), "--no-new-privs", "--inh-caps=-all", "--bounding-set=-all", "--", "env", "-i", "-C", dir, "PATH=/usr/bin:/bin", "LC_ALL=C.UTF-8"]);
    c.stdin(Stdio::null());
    Ok(c)
}
fn place(p: &str) -> Result<()> {
    let q = Path::new(p);
    let inside = [people_dir(), common::media_dir(), "/media".into()].iter().any(|b| q.starts_with(b));
    if !inside || q.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        bail!("not a place for files");
    }
    Ok(())
}
pub fn copy(uid: u32, from: &str, to: &str) -> Result<()> {
    place(from)?;
    place(to)?;
    if known(uid)?.0.files < 2 {
        bail!("this account may not change files");
    }
    // Not `-a`: a copy gets the access rules of the folder where it ends up.
    let o = as_person(uid, "/")?.args(["sh", "-c", "umask 002; exec cp -R -P --preserve=timestamps --no-preserve=mode --reflink=auto -- \"$1\" \"$2\"", "sh", from, to]).output()?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("the copy failed").trim());
    }
    Ok(())
}
pub fn zip(uid: u32, path: &str) -> Result<std::process::Child> {
    place(path)?;
    let (dir, name) = path.rsplit_once('/').context("bad path")?;
    Ok(as_person(uid, dir)?.args(["zip", "-r", "-q", "-y", "-1", "-", "--", name]).stdout(Stdio::piped()).spawn()?)
}
pub fn pass_on(mut c: std::process::Child, mut out: impl std::io::Write) -> Result<()> {
    let mut from = c.stdout.take().context("no output")?;
    if std::io::copy(&mut from, &mut out).is_err() {
        // The browser went away.
        let _ = c.kill();
    }
    c.wait()?;
    Ok(())
}
/// A command line in a closed room: own files, the library as far as allowed, no way to more rights.
pub fn shell(uid: u32) -> Result<Shell> {
    let (p, login) = known(uid)?;
    if !p.shell {
        bail!("this account may not use the terminal");
    }
    let unit = format!("nuvora-terminal-{uid}-{}.service", util::random(8)?.to_lowercase());
    let h = home(uid);
    let write = format!("ReadWritePaths={}{}", h.display(), if p.files > 1 { " -/data/media -/media" } else { "" });
    let mut argv: Vec<String> = ["/usr/bin/systemd-run", "--pty", "--quiet", "--collect", "--service-type=exec", "--unit", &unit].map(String::from).into();
    for x in [
        &format!("User={login}"), &format!("WorkingDirectory={}", h.display()), &write, "UMask=0007", "NoNewPrivileges=yes", "CapabilityBoundingSet=", "ProtectSystem=strict",
        "ProtectHome=yes", "PrivateTmp=yes", "PrivateDevices=yes", "ProtectProc=invisible", "ProtectKernelTunables=yes", "ProtectKernelModules=yes", "ProtectKernelLogs=yes",
        "ProtectControlGroups=yes", "ProtectClock=yes", "ProtectHostname=yes", "RestrictSUIDSGID=yes", "RestrictNamespaces=yes", "RestrictRealtime=yes", "LockPersonality=yes",
        "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6", "InaccessiblePaths=-/data/nuvora -/data/apps -/data/backups -/data/log -/run/nuvora", "TasksMax=256", "MemoryMax=25%", "CPUWeight=30", "KillMode=control-group", "TimeoutStopSec=3",
    ] {
        argv.extend(["-p".into(), x.to_owned()]);
    }
    argv.extend([format!("--setenv=HOME={}", h.display()), "--".into(), "/bin/bash".into(), "-l".into()]);
    Ok(Shell { argv, unit: Some(unit) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn login_names() {
        let taken = |n: &str| ["daemon", "media"].contains(&n);
        assert_eq!(login("Anna", 3001, taken), "anna");
        for n in ["root", "Admin", "daemon", "media", "4you", "a.b", "-x", "homes", ""] {
            assert_eq!(login(n, 3001, taken), "p3001", "{n}");
        }
    }
    #[test]
    fn only_people_are_touched() {
        let p = "root:x:0:0::/root:/bin/bash\nadmin:x:1000:1000::/data/home/admin:/bin/bash\nanna:x:3001:3001::/data/people/3001/files:/bin/bash\n";
        assert_eq!(accounts(p), [(3001, "anna".to_owned())]);
        assert!(set(vec![Person { uid: 1000, ..Default::default() }]).is_err());
        assert!(place("/data/people/3001/files/../../3002/files").is_err() && place("/etc").is_err() && place("/data/people/3001/files/a").is_ok());
    }
    #[test]
    fn access_list_has_the_form_the_kernel_wants() {
        let v = acl(3001, 2000, true);
        assert_eq!(v.len(), 4 + 6 * 8);
        assert_eq!(&v[12..20], [2, 0, 7, 0, 0xd0, 0x07, 0, 0], "sorted by number");
    }
}
