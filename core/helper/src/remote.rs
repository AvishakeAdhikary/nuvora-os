//! Folders on other computers: SMB (Windows, NAS), NFS and SFTP. They appear under `/media` like connected drives.
//!
//! The other computer may vanish at any moment, and a program that touches its folder then waits. So nothing here
//! waits together with anything else: each remote drive has its own thread, every step has a time limit, and the
//! dashboard reads a small state file instead of the folder.
use crate::{drives, util};
use anyhow::{Context, Result, bail};
use common::proto::{Remote, RemoteState};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const SAVED: &str = "remotes.json";
const OTHER: &str = "the server has another identity than before. If you did not set it up again, somebody may be pretending to be it";
/// Programs that connect may use this many seconds.
const CONNECT: &str = "40";
#[derive(Default)]
struct Live {
    /// A step is running since then. Only one at a time for each drive.
    busy: Option<Instant>,
    next: Option<Instant>,
    fails: u32,
    state: RemoteState,
}
static LIVE: Mutex<BTreeMap<String, Live>> = Mutex::new(BTreeMap::new());
/// Changes to the saved list.
static LIST: Mutex<()> = Mutex::new(());
fn live() -> MutexGuard<'static, BTreeMap<String, Live>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn known() -> Vec<Remote> {
    util::load(SAVED)
}
/// Names under `/media` that belong to remote drives.
pub fn owns(dir: &str) -> bool {
    known().iter().any(|r| r.dir == dir)
}
fn at(r: &Remote) -> PathBuf {
    Path::new("/media").join(&r.dir)
}
fn shelf(r: &Remote) -> PathBuf {
    common::media_dir().join(&r.dir)
}
fn vault() -> PathBuf {
    common::state_dir().join("remote")
}

/// Holds a remote drive for one step.
struct Busy(String);
impl Busy {
    fn take(dir: &str) -> Option<Busy> {
        let mut l = live();
        let x = l.entry(dir.to_owned()).or_default();
        if x.busy.is_some() {
            return None;
        }
        x.busy = Some(Instant::now());
        Some(Busy(dir.to_owned()))
    }
    fn wait(dir: &str) -> Result<Busy> {
        for _ in 0..90 {
            if let Some(b) = Busy::take(dir) {
                return Ok(b);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        bail!("this server is still waiting for {dir}; try again in a minute")
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(x) = live().get_mut(&self.0) {
            x.busy = None;
        }
        publish();
    }
}
fn publish() {
    let all: BTreeMap<String, RemoteState> = live().iter().map(|(k, v)| (k.clone(), v.state.clone())).collect();
    if let Err(e) = serde_json::to_vec(&all).map_err(Into::into).and_then(|b| util::write(&common::run_dir().join("remotes.json"), b, 0o644)) {
        eprintln!("remote drives: {e:#}");
    }
}

// What may be asked for

fn check(r: &Remote) -> Result<()> {
    if !util::name_ok(&r.dir) || r.dir == "nuvora" {
        bail!("a name has up to 40 letters, digits, - or _");
    }
    let h = &r.host;
    if h.is_empty() || h.len() > 253 || h.starts_with(['-', '.']) || !h.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b)) {
        bail!("write the server as a name or an IPv4 address, such as nas.local or 192.168.1.20");
    }
    let f = &r.folder;
    if f.len() > 500 || f.chars().any(|c| c.is_control() || c == '\\') || f.split('/').any(|p| p == "..") {
        bail!("this folder cannot be used; separate its parts with /");
    }
    match r.kind.as_str() {
        "smb" if f.is_empty() || f.starts_with('/') => bail!("write the name of the share, such as Films or Films/New"),
        "nfs" if !f.starts_with('/') => bail!("write the exported folder from the beginning, such as /volume1/films"),
        "sftp" if r.user.is_empty() => bail!("SFTP needs a user name"),
        "sftp" if !key_ok(&r.host_key) => bail!("confirm the identity of the server first"),
        "smb" | "nfs" | "sftp" => {}
        _ => bail!("choose SMB, NFS or SFTP"),
    }
    if [&r.user, &r.domain].iter().any(|u| u.len() > 100 || u.starts_with('-') || !u.chars().all(|c| c.is_alphanumeric() || "-_.@ $".contains(c))) || (r.kind == "sftp" && r.user.contains([' ', '@', '$'])) {
        bail!("this user name cannot be used");
    }
    Ok(())
}
/// `ssh-ed25519 AAAA…`: the kind and the key, nothing else.
fn key_ok(k: &str) -> bool {
    k.split_once(' ').is_some_and(|(t, b)| ["ssh-ed25519", "ssh-rsa", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521"].contains(&t) && b.len() > 40 && b.len() < 2000 && b.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)))
}
fn password_ok(p: &str) -> Result<()> {
    if p.len() > 256 || p.chars().any(char::is_control) { bail!("this password cannot be used") } else { Ok(()) }
}

// Connecting

/// Like `util::run`, but programs that stay in the background may keep their output open.
fn quiet(program: &str, args: &[String], input: Option<&str>) -> Result<()> {
    use std::io::{Read, Seek, Write};
    let f = common::run_dir().join(format!(".remote-{}", util::random(12)?));
    let mut err = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&f)?;
    std::fs::remove_file(&f)?;
    let mut child = Command::new(program).args(args).env("LC_ALL", "C").stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::null()).stderr(err.try_clone()?).spawn().with_context(|| format!("cannot start {program}"))?;
    if let (Some(t), Some(mut i)) = (input, child.stdin.take()) {
        let _ = writeln!(i, "{t}");
    }
    let status = child.wait()?;
    if status.success() {
        return Ok(());
    }
    let mut t = String::new();
    err.rewind()?;
    let _ = err.take(4000).read_to_string(&mut t);
    bail!("{}", explain(&t, status.code()))
}
/// These programs answer with numbers. People need words.
fn explain(t: &str, code: Option<i32>) -> String {
    let l = t.to_lowercase();
    let has = |v: &[&str]| v.iter().any(|x| l.contains(x));
    if code == Some(124) || code == Some(137) || has(&["error(110)", "error(112)", "error(115)", "timed out"]) {
        "the server does not answer".into()
    } else if has(&["could not resolve", "name or service not known", "failed to resolve", "temporary failure in name"]) {
        "there is no server with this name in your network".into()
    } else if has(&["error(111)", "error(113)", "error(101)", "connection refused", "no route to host", "network is unreachable", "unable to find suitable address"]) {
        "the server cannot be reached, or this service is off there".into()
    } else if has(&["host key verification failed", "host identification has changed"]) {
        OTHER.into()
    } else if has(&["error(13)", "error(1)", "error(126)", "error(127)", "error(128)", "permission denied", "access denied", "operation not permitted", "connection reset by peer"]) {
        "the server refuses. Check the user name, the password and who may use this folder".into()
    } else if has(&["error(2)", "error(6)", "no such file", "no such device"]) {
        "the server has no such folder".into()
    } else if has(&["error(95)", "error(22)", "not supported"]) {
        "the server does not support what was asked for. Older devices cannot encrypt SMB".into()
    } else {
        t.lines().rfind(|l| !l.trim().is_empty() && !l.contains("Refer to")).unwrap_or("it did not work").trim().chars().take(300).collect()
    }
}
fn secret(r: &Remote) -> Result<String> {
    match std::fs::read_to_string(vault().join(&r.dir)) {
        Ok(s) => common::seal::open(s.trim()),
        Err(_) => Ok(String::new()),
    }
}
/// Where the SFTP program, which has no rights, finds its key. In memory only.
fn stage() -> Result<(PathBuf, u32)> {
    let uid = util::uid("nuvora-remote").context("the user for remote drives is missing")?;
    let d = common::run_dir().join("sftp");
    util::mkdir_for(&d, uid, 0o700)?;
    Ok((d, uid))
}
/// This server's own key for SFTP, made at the first use.
fn own_key() -> Result<(String, String)> {
    let f = vault().join(".key");
    if let Ok(s) = std::fs::read_to_string(&f) {
        if let Some((a, b)) = common::seal::open(s.trim())?.split_once("\n--\n") {
            return Ok((a.to_owned(), b.to_owned()));
        }
    }
    let tmp = common::run_dir().join(format!(".key-{}", util::random(12)?));
    util::run("ssh-keygen", &["-q", "-t", "ed25519", "-N", "", "-C", "nuvoraos", "-f", &tmp.to_string_lossy()])?;
    let public = tmp.with_extension("pub");
    let (a, b) = (std::fs::read_to_string(&tmp), std::fs::read_to_string(&public));
    let _ = (std::fs::remove_file(&tmp), std::fs::remove_file(&public));
    let (a, b) = (a?, b?.trim().to_owned());
    std::fs::create_dir_all(vault())?;
    util::chmod(&vault(), 0o700)?;
    util::write(&f, common::seal::seal(&format!("{a}\n--\n{b}"))?, 0o600)?;
    Ok((a, b))
}
fn connect(r: &Remote, password: &str) -> Result<()> {
    let dir = at(r);
    let media = util::gid("media").unwrap_or(0);
    std::fs::create_dir_all(&dir)?;
    if std::fs::read_dir(&dir)?.next().is_some() {
        bail!("{} is not empty", dir.display());
    }
    let d = dir.to_string_lossy().into_owned();
    // Nothing on another computer may become a program or a device here.
    let mut o = format!("nosuid,nodev,noexec,noatime,{}", if r.read_only { "ro" } else { "rw" });
    let s = |v: &[&str]| -> Vec<String> { v.iter().map(|x| x.to_string()).collect() };
    match r.kind.as_str() {
        "smb" => {
            o += &format!(",soft,echo_interval=10,vers=3,uid=0,gid={media},forceuid,forcegid,file_mode=0664,dir_mode=0775");
            if r.port > 0 {
                o += &format!(",port={}", r.port);
            }
            let file = common::run_dir().join(format!(".smb-{}", r.dir));
            if r.user.is_empty() {
                o += ",guest";
            } else {
                o += if r.encrypt { ",seal" } else { ",sec=ntlmsspi" };
                // Not on the command line, where every program could read it.
                let mut c = format!("username={}\npassword={password}\n", r.user);
                if !r.domain.is_empty() {
                    c += &format!("domain={}\n", r.domain);
                }
                util::write(&file, c, 0o600)?;
                o += &format!(",credentials={}", file.display());
            }
            let e = quiet("timeout", &s(&["-k", "2", CONNECT, "mount", "-t", "cifs", "-o", &o, &format!("//{}/{}", r.host, r.folder), &d]), None);
            let _ = std::fs::remove_file(file);
            e
        }
        "nfs" => {
            o += ",soft,timeo=100,retrans=2,retry=0";
            if r.port > 0 {
                o += &format!(",port={}", r.port);
            }
            let go = |v: &str| quiet("timeout", &s(&["-k", "2", CONNECT, "mount", "-t", "nfs", "-o", &format!("{o},{v}"), &format!("{}:{}", r.host, r.folder), &d]), None);
            // Older devices only know version 3.
            go("nfsvers=4").or_else(|e| if e.to_string().contains("does not support") { go("nfsvers=3,nolock") } else { Err(e) })
        }
        _ => {
            let (tmp, uid) = stage()?;
            let (k, h) = (tmp.join(format!("{}.key", r.dir)), tmp.join(format!("{}.host", r.dir)));
            let name = if r.port > 0 && r.port != 22 { format!("[{}]:{}", r.host, r.port) } else { r.host.clone() };
            util::write(&h, format!("{name} {}\n", r.host_key), 0o600)?;
            util::chown(&h, uid, media)?;
            o += &format!(",allow_other,uid=0,gid={media},idmap=none,reconnect,ServerAliveInterval=10,ServerAliveCountMax=3,ConnectTimeout=15,StrictHostKeyChecking=yes,UserKnownHostsFile={},GlobalKnownHostsFile=/dev/null,NumberOfPasswordPrompts=1", h.display());
            if r.port > 0 {
                o += &format!(",port={}", r.port);
            }
            if password.is_empty() {
                util::write(&k, own_key()?.0, 0o600)?;
                util::chown(&k, uid, media)?;
                o += &format!(",IdentityFile={},IdentitiesOnly=yes,PreferredAuthentications=publickey,PasswordAuthentication=no", k.display());
            } else {
                o += ",password_stdin,PubkeyAuthentication=no";
            }
            // It reads what a foreign computer sends, so it runs as a user that owns nothing. Its own scope keeps it
            // alive when this service restarts.
            util::chown(&dir, uid, media)?;
            quiet("timeout", &s(&["-k", "2", CONNECT, "systemd-run", "--scope", "--quiet", "--collect", &format!("--unit=nuvora-remote-{}-{}", r.dir, util::random(6)?), "--", "setpriv", &format!("--reuid={uid}"), &format!("--regid={media}"), "--clear-groups", "--inh-caps=-all", "sshfs", "-o", &o, &format!("{}@{}:{}", r.user, r.host, r.folder), &d]), (!password.is_empty()).then_some(password)).map_err(|e| {
                // The program only says that the connection ended. This is the one reason that must not be missed.
                let keys = scan(&r.host, r.port);
                if !keys.is_empty() && !keys.contains(&r.host_key) { anyhow::anyhow!(OTHER) } else { e }
            })
        }
    }?;
    if r.library { show(r) } else { Ok(()) }
}
/// The media library is what apps such as Jellyfin see, so the folder appears there a second time.
fn show(r: &Remote) -> Result<()> {
    let to = shelf(r);
    if drives::is_mount(&to) {
        return Ok(());
    }
    if std::fs::read_dir(&to).is_ok_and(|mut d| d.next().is_some()) {
        bail!("the media library already has a folder called {}", r.dir);
    }
    std::fs::create_dir_all(&to)?;
    util::run("mount", &["--bind", &at(r).to_string_lossy(), &to.to_string_lossy()]).map(drop)
}
/// Also works when the other computer is gone, and frees whoever is waiting for it.
fn let_go(r: &Remote) -> Result<()> {
    for m in [shelf(r), at(r)] {
        while drives::is_mount(&m) {
            let p = m.to_string_lossy();
            if util::run("timeout", &["-k", "2", "15", "umount", &p]).is_err() {
                util::run("timeout", &["-k", "2", "15", "umount", "-l", &p])?;
            }
        }
    }
    Ok(())
}
fn tidy(r: &Remote) {
    // Only ever removes empty folders.
    let _ = (std::fs::remove_dir(shelf(r)), std::fs::remove_dir(at(r)));
}
/// Room on the other computer: total and free bytes.
fn room(r: &Remote) -> Result<common::hw::Space> {
    let t = util::run("timeout", &["-k", "2", "12", "stat", "-f", "-c", "%S %b %a", &at(r).to_string_lossy()]).context("the server does not answer")?;
    let n: Vec<u64> = t.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    let [size, blocks, free] = n[..] else { bail!("the server gave no answer about its room") };
    Ok(common::hw::Space { total: size * blocks, available: size * free, ..Default::default() })
}

// Looking after them

fn note(dir: &str, r: &Result<common::hw::Space>) {
    let mut l = live();
    let x = l.entry(dir.to_owned()).or_default();
    match r {
        Ok(s) => {
            x.fails = 0;
            x.state = RemoteState { on: true, error: None, space: Some(*s) };
        }
        Err(e) => {
            x.fails += 1;
            x.state = RemoteState { on: false, error: Some(format!("{e:#}")), space: None };
        }
    }
    x.next = Some(Instant::now() + Duration::from_secs(if r.is_ok() { 20 } else { (15 * x.fails as u64).min(120) }));
}
fn step(r: &Remote) {
    let mut now = if drives::is_mount(&at(r)) {
        room(r).and_then(|s| if r.library { show(r).map(|()| s) } else { Ok(s) })
    } else {
        secret(r).and_then(|p| connect(r, &p)).and_then(|()| room(r))
    };
    let fails = live().get(&r.dir).map_or(0, |x| x.fails);
    if now.is_err() && fails >= 1 {
        // Connect again from the start next time, instead of hoping that the old connection recovers.
        if let Err(e) = let_go(r) {
            now = Err(e);
        }
    }
    note(&r.dir, &now);
}
/// Runs for ever. A thread that hangs only ever holds up its own drive.
pub fn watch() {
    loop {
        for r in known() {
            let due = {
                let mut l = live();
                let x = l.entry(r.dir.clone()).or_default();
                if x.busy.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) && x.state.on {
                    x.state = RemoteState { on: false, error: Some("the server does not answer".into()), space: None };
                }
                x.busy.is_none() && x.next.is_none_or(|t| t <= Instant::now())
            };
            if due && let Some(b) = Busy::take(&r.dir) {
                std::thread::spawn(move || {
                    // It may have been removed while this was waiting.
                    if known().contains(&r) {
                        step(&r);
                    }
                    drop(b);
                });
            }
        }
        publish();
        std::thread::sleep(Duration::from_secs(3));
    }
}

// Requests

/// `None` keeps the saved password. The drive is only saved once it works.
pub fn set(r: Remote, password: Option<String>) -> Result<Value> {
    check(&r)?;
    if let Some(p) = &password {
        password_ok(p)?;
    }
    let b = Busy::wait(&r.dir)?;
    let old = known().into_iter().find(|x| x.dir == r.dir);
    if old.is_none() && (drives::known().iter().any(|k| k.dir == r.dir) || drives::is_mount(&at(&r)) || std::fs::read_dir(at(&r)).is_ok_and(|mut d| d.next().is_some())) {
        bail!("another drive already uses the name {}", r.dir);
    }
    // A saved password is never sent to a server it was not made for.
    let same = old.as_ref().is_some_and(|o| (&o.kind, &o.host, o.port, &o.user) == (&r.kind, &r.host, r.port, &r.user));
    let pass = match password {
        Some(p) => p,
        None if same => secret(&r)?,
        None if old.is_some() => bail!("the server or the user changed, so type the password again"),
        None => String::new(),
    };
    if let Some(o) = &old {
        let_go(o)?;
    }
    let tried = connect(&r, &pass).and_then(|()| room(&r));
    if tried.is_err() {
        let _ = let_go(&r);
        match &old {
            // Go back to what worked.
            Some(o) => drop(secret(o).and_then(|p| connect(o, &p))),
            None => {
                tidy(&r);
                live().remove(&r.dir);
            }
        }
    }
    let space = tried?;
    std::fs::create_dir_all(vault())?;
    util::chmod(&vault(), 0o700)?;
    let f = vault().join(&r.dir);
    if pass.is_empty() {
        let _ = std::fs::remove_file(f);
    } else {
        util::write(&f, common::seal::seal(&pass)?, 0o600)?;
    }
    {
        let _l = LIST.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = known();
        all.retain(|x| x.dir != r.dir);
        all.push(r.clone());
        util::save(SAVED, &all)?;
    }
    if let Some(o) = old.filter(|o| o.library && !r.library) {
        let _ = std::fs::remove_dir(shelf(&o));
    }
    note(&r.dir, &Ok(space));
    drop(b);
    Ok(json!({ "path": at(&r) }))
}
/// Forgets the drive. Its files stay where they are, on the other computer.
pub fn remove(dir: &str) -> Result<()> {
    let _b = Busy::wait(dir)?;
    let r = known().into_iter().find(|r| r.dir == dir).with_context(|| format!("no remote drive called {dir}"))?;
    let_go(&r)?;
    {
        let _l = LIST.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = known();
        all.retain(|x| x.dir != dir);
        util::save(SAVED, &all)?;
    }
    tidy(&r);
    let _ = std::fs::remove_file(vault().join(dir));
    for e in ["key", "host"] {
        let _ = std::fs::remove_file(common::run_dir().join("sftp").join(format!("{dir}.{e}")));
    }
    live().remove(dir);
    Ok(())
}
fn scan(host: &str, port: u16) -> Vec<String> {
    let port = if port == 0 { 22 } else { port }.to_string();
    let t = util::run("timeout", &["-k", "2", "20", "ssh-keyscan", "-T", "8", "-p", &port, "-t", "ed25519,ecdsa,rsa", host]).unwrap_or_default();
    t.lines().filter(|l| !l.starts_with('#')).filter_map(|l| Some(l.split_once(' ')?.1.trim().to_owned())).filter(|k| key_ok(k)).collect()
}
/// The identity an SFTP server shows, for the owner to compare, and this server's own public key.
pub fn identity(host: &str, port: u16) -> Result<Value> {
    let probe = Remote { dir: "x".into(), kind: "nfs".into(), host: host.into(), folder: "/".into(), ..Default::default() };
    check(&probe)?;
    let keys = scan(host, port);
    let key = ["ssh-ed25519", "ecdsa", "ssh-rsa"].iter().find_map(|k| keys.iter().find(|x| x.starts_with(k))).context("no SFTP server answers there")?;
    let f = util::run_in("ssh-keygen", &["-l", "-f", "-"], Some(&format!("{key}\n")))?;
    Ok(json!({ "host_key": key, "fingerprint": f.split(' ').nth(1).unwrap_or(""), "own_key": own_key()?.1 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(kind: &str, host: &str, folder: &str, user: &str) -> Remote {
        Remote { dir: "nas".into(), kind: kind.into(), host: host.into(), folder: folder.into(), user: user.into(), host_key: format!("ssh-ed25519 {}", "A".repeat(68)), ..Default::default() }
    }
    #[test]
    fn nothing_typed_can_become_an_option() {
        for ok in [r("smb", "nas.local", "Films/New ones", "me"), r("smb", "192.168.1.2", "a", ""), r("nfs", "nas", "/volume1/x", ""), r("sftp", "h", "", "me"), r("smb", "h", "Fotos für alle", "me@home")] {
            check(&ok).unwrap();
        }
        for bad in [r("smb", "-o", "a", ""), r("smb", "a,b", "a", ""), r("smb", "a b", "a", ""), r("smb", "a/b", "a", ""), r("smb", "a", "../b", ""), r("smb", "a", "/b", ""), r("smb", "a", "", ""), r("smb", "a", "b\nc", ""), r("smb", "a", "b\\c", ""), r("smb", "a", "b", "me\npassword=x"), r("smb", "a", "b", "me,sec=none"), r("nfs", "a", "b", ""), r("sftp", "a", "", ""), r("sftp", "a", "", "me@evil"), r("sftp", "a", "", "-oProxyCommand=x"), r("ftp", "a", "b", "")] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
        assert!(check(&Remote { dir: "../x".into(), ..r("smb", "a", "b", "") }).is_err());
        assert!(check(&Remote { host_key: "ssh-ed25519 AAAA\nother".into(), ..r("sftp", "a", "", "me") }).is_err());
        assert!(password_ok("a\nb").is_err() && password_ok("a, b=c").is_ok());
    }
    #[test]
    fn errors_are_words() {
        assert!(explain("mount error(13): Permission denied\nRefer to the mount.cifs(8) manual page", Some(32)).contains("password"));
        assert!(explain("", Some(124)).contains("does not answer"));
        assert!(explain("mount.nfs: access denied by server while mounting", Some(32)).contains("refuses"));
        assert_eq!(explain("something new\nRefer to the manual", Some(1)), "something new");
    }
}
