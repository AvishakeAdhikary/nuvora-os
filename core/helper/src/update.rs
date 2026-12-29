//! System updates from the releases of this project's GitHub repository, written to the slot that is not running.
//! GitHub, reached over HTTPS, says which files are real: only a file whose SHA-256 is listed with a release is installed.
use crate::{Progress, util};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Part {
    sha256: String,
    size: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    version: String,
    board: String,
    kernel: String,
    root: Part,
    boot: Part,
}

/// `owner/name` of the repository that publishes the updates.
fn repo() -> Result<String> {
    let r = std::fs::read_to_string(common::share_dir().join("update-repo")).context("this image names no repository for updates")?;
    Ok(r.trim().to_owned())
}
fn token_file() -> PathBuf {
    common::state_dir().join("secrets/github/token")
}
fn curl(token: &str, url: &str, accept: &str, args: &[&str]) -> Result<String> {
    // Settings go in through standard input, because anybody on this machine can read a command line.
    let mut c = format!("url = \"{url}\"\nheader = \"Accept: {accept}\"\nuser-agent = \"NuvoraOS\"\n");
    if !token.is_empty() {
        // curl drops this header when GitHub sends it on to its storage servers.
        c += &format!("header = \"Authorization: Bearer {token}\"\n");
    }
    let mut a = vec!["-sSL", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "30", "-K", "-"];
    a.extend(args);
    util::run_in("curl", &a, Some(&c))
}
fn github(token: &str, path: &str) -> Result<Value> {
    let base = std::env::var("NUVORA_GITHUB").unwrap_or_else(|_| "https://api.github.com".into());
    let out = curl(token, &format!("{base}/repos/{}/{path}", repo()?), "application/vnd.github+json", &["-w", "\n%{http_code}"]).context("GitHub cannot be reached")?;
    let (body, code) = out.rsplit_once('\n').context("no answer from GitHub")?;
    match code {
        "200" => Ok(serde_json::from_str(body)?),
        "401" => bail!("GitHub does not accept the access token. It may have expired; enter a new one"),
        "404" if token.is_empty() => bail!("GitHub shows no release. If the repository is private, enter an access token first"),
        "404" => bail!("GitHub shows no release. Make sure that one is published and that the token may read this repository"),
        "403" | "429" => bail!("GitHub asks to wait. Try again in an hour"),
        c => bail!("GitHub answered with HTTP {c}"),
    }
}
fn token() -> Result<String> {
    if !token_file().exists() {
        return Ok(String::new());
    }
    Ok(crate::vault::read(&token_file())?.trim().to_owned())
}
/// Keep a token that can read the repository. An empty one removes it.
pub fn set_token(t: &str) -> Result<()> {
    let t = t.trim();
    if t.is_empty() {
        let _ = std::fs::remove_file(token_file());
        return Ok(());
    }
    if t.len() > 300 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        bail!("that is not a GitHub access token");
    }
    github(t, "releases?per_page=1")?;
    crate::vault::write(&token_file(), t)
}
struct Asset {
    version: String,
    sha256: String,
    size: u64,
    url: String,
}
/// The update file of a release for this board.
fn asset(release: &Value, board: &str) -> Option<Asset> {
    let end = format!("-{board}.update");
    let a = release["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(&end)))?;
    Some(Asset {
        version: release["tag_name"].as_str()?.trim_start_matches('v').to_owned(),
        sha256: a["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase(),
        size: a["size"].as_u64()?,
        url: a["url"].as_str().filter(|u| !u.contains(['"', '\n', '\\']))?.to_owned(),
    })
}
fn latest() -> Result<(Asset, Value)> {
    let board = common::release("NUVORA_BOARD").context("unknown board")?;
    let r = github(&token()?, "releases/latest")?;
    Ok((asset(&r, &board).with_context(|| format!("the newest release has no update file for {board}"))?, r))
}
pub fn look() -> Result<Value> {
    let (a, r) = latest()?;
    let now = common::release("NUVORA_VERSION").context("unknown running version")?;
    Ok(json!({ "version": a.version, "newer": version(&a.version) > version(&now), "size": a.size, "notes": r["body"], "date": r["published_at"] }))
}
/// Download the newest release and install it. A broken connection continues where it stopped.
pub fn fetch(p: &mut Progress) -> Result<Value> {
    let (a, _) = latest()?;
    let now = common::release("NUVORA_VERSION").context("unknown running version")?;
    if version(&a.version) <= version(&now) {
        bail!("this is already the newest version");
    }
    let dir = common::state_dir().join("state/updates");
    std::fs::create_dir_all(&dir)?;
    if common::hw::space(&dir).is_some_and(|s| s.available < a.size + (512 << 20)) {
        bail!("there is not enough free space for the update");
    }
    let f = dir.join("download.update");
    let _ = std::fs::remove_file(&f);
    let r = (|| {
        let token = token()?;
        let have = || f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut idle = 0;
        while have() < a.size {
            let before = have();
            p.say(format!("Downloading version {}: {} of {} MB", a.version, before >> 20, a.size >> 20), None);
            // In pieces, so that the page can show how far it is.
            let end = (before + (16 << 20)).min(a.size) - 1;
            let piece = dir.join(".piece");
            let r = curl(&token, &a.url, "application/octet-stream", &["-f", "-r", &format!("{before}-{end}"), "-o", &piece.to_string_lossy()]);
            let got = piece.metadata().map(|m| m.len()).unwrap_or(0);
            if r.is_ok() && got == end + 1 - before {
                let mut out = File::options().create(true).append(true).open(&f)?;
                std::io::copy(&mut File::open(&piece)?, &mut out)?;
                out.sync_all()?;
                idle = 0;
            } else {
                idle += 1;
                if idle == 5 {
                    let _ = std::fs::remove_file(&piece);
                    return Err(r.err().unwrap_or_else(|| anyhow::anyhow!("GitHub sent an incomplete file"))).context("the download failed");
                }
                std::thread::sleep(std::time::Duration::from_secs(idle));
            }
            let _ = std::fs::remove_file(&piece);
        }
        install(&f, &[a.sha256.clone()], p)
    })();
    let _ = std::fs::remove_file(&f);
    r
}
/// A file from the owner's computer or a drive. It has to be the update file of one of the releases.
pub fn install_file(file: &str, p: &mut Progress) -> Result<Value> {
    let path = std::fs::canonicalize(file).context("no such file")?;
    if !path.starts_with(common::state_dir().join("state/updates")) && !path.starts_with("/media") {
        bail!("updates are read from the upload folder or an external drive");
    }
    p.say("Asking GitHub for its releases", Some(0));
    let board = common::release("NUVORA_BOARD").context("unknown board")?;
    let list = github(&token()?, "releases?per_page=100")?;
    let sums: Vec<String> = list.as_array().into_iter().flatten().filter(|r| r["draft"] != true).filter_map(|r| asset(r, &board)).map(|a| a.sha256).collect();
    install(&path, &sums, p)
}
/// Passes everything on and keeps its SHA-256.
struct Hashed<R>(R, sha2::Sha256);
impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(b)?;
        sha2::Digest::update(&mut self.1, &b[..n]);
        Ok(n)
    }
}
/// The manifest of an update file, if the whole file has one of the given sums. Both come from the same pass:
/// afterwards the contents are checked against this manifest, so changing the file in between gains nothing.
fn manifest(file: impl Read, sums: &[String]) -> Result<Vec<u8>> {
    let mut h = Hashed(file, Default::default());
    let mut found = None;
    for e in tar::Archive::new(&mut h).entries()? {
        let mut e = e?;
        if e.path()?.to_string_lossy().trim_start_matches("./") == "manifest.json" && e.size() < 65536 && found.is_none() {
            let mut b = vec![];
            e.read_to_end(&mut b)?;
            found = Some(b);
        }
    }
    std::io::copy(&mut h, &mut std::io::sink())?;
    let sum: String = sha2::Digest::finalize(h.1).iter().map(|b| format!("{b:02x}")).collect();
    if !sums.contains(&sum) {
        bail!("this file is not one of the releases on GitHub, or it was damaged on the way");
    }
    found.context("the file has no manifest")
}
fn version(v: &str) -> Vec<u32> {
    v.split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).collect()
}
/// Whether this device should take the update.
fn check(manifest: &[u8], board: &str, current: &str) -> Result<Manifest> {
    let m: Manifest = serde_json::from_slice(manifest)?;
    if m.format != 1 {
        bail!("this update needs a newer NuvoraOS");
    }
    if m.board != board {
        bail!("this update is for {}, not {board}", m.board);
    }
    if version(&m.version) < version(current) {
        bail!("version {} is older than the running {current}", m.version);
    }
    Ok(m)
}

fn slots() -> Result<(String, String)> {
    let cur = common::hw::slot().context("this system was not started from a NuvoraOS slot")?;
    let other = if cur == "a" { "b" } else { "a" };
    Ok((cur, other.to_owned()))
}
fn device(slot: &str) -> PathBuf {
    format!("/dev/disk/by-partuuid/4e55564f-5241-4f53-8000-00000000000{slot}").into()
}
fn boot_config(args: &[&str]) -> Result<()> {
    let mut a = vec!["/boot"];
    a.extend(args);
    util::run("/usr/lib/nuvora/boot-config", &a).map(drop)
}
fn state() -> std::collections::HashMap<String, String> {
    std::fs::read_to_string("/boot/slots")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
        .collect()
}

/// Decompress one member of the bundle into `out`, checking size and hash.
fn unpack(entry: &mut impl Read, want: &Part, out: File, p: &mut Progress, what: &str, span: (u64, u64)) -> Result<File> {
    let mut z = Command::new("zstd").args(["-dcq"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (mut zin, zout) = (z.stdin.take().unwrap(), z.stdout.take().unwrap());
    let (size, limit) = (want.size, want.size + 1);
    let keep = out.try_clone()?;
    let mut last = 255;
    let (n, sum) = std::thread::scope(|s| -> Result<_> {
        let writer = s.spawn(move || {
            util::copy_hash(zout.take(limit), out, |n| {
                let pc = (span.0 + n * (span.1 - span.0) / size.max(1)).min(100) as u8;
                if pc != last {
                    last = pc;
                    p.say(what, Some(pc));
                }
            })
        });
        let fed = std::io::copy(entry, &mut zin);
        drop(zin);
        let r = writer.join().map_err(|_| anyhow::anyhow!("the writer stopped"))?;
        fed.or_else(|e| if e.kind() == std::io::ErrorKind::BrokenPipe { Ok(0) } else { Err(e) })?;
        r
    })?;
    let _ = z.wait();
    if n != want.size || sum != want.sha256 {
        bail!("{what}: the contents do not match the manifest");
    }
    keep.sync_all()?;
    Ok(keep)
}

fn install(path: &Path, sums: &[String], p: &mut Progress) -> Result<Value> {
    let (cur, other) = slots()?;
    let now = common::release("NUVORA_VERSION").context("unknown running version")?;
    let board = common::release("NUVORA_BOARD").context("unknown board")?;
    if state().get("trial").is_some_and(|t| *t == cur) {
        bail!("the running version is still on trial; wait until it is marked healthy");
    }
    p.say("Checking the file", Some(1));
    let m = check(&manifest(File::open(path)?, sums)?, &board, &now)?;

    let dev = device(&other);
    let real = std::fs::canonicalize(&dev).context("the second system slot was not found")?;
    let mounted = std::fs::read_to_string("/proc/mounts")?.lines().any(|l| Path::new(l.split(' ').next().unwrap_or("")) == real);
    if mounted {
        bail!("the second system slot is in use");
    }
    let room = std::io::Seek::seek(&mut File::open(&real)?, std::io::SeekFrom::End(0))?;
    if m.root.size > room {
        bail!("this update needs a system slot of {} MB, but this card has {} MB; write the new image to the card instead", m.root.size >> 20, room >> 20);
    }
    // From here the other slot is incomplete, so make sure nothing selects it.
    boot_config(&[&format!("default={cur}"), &format!("good={cur}"), "trial=", "tries=0"])?;
    let boot_new = Path::new("/boot").join(format!("{other}.new"));
    let _ = std::fs::remove_dir_all(&boot_new);
    let tarball = Path::new("/boot").join(".boot.tar");
    let mut seen = 0;
    for e in tar::Archive::new(File::open(path)?).entries()? {
        let mut e = e?;
        match e.path()?.to_string_lossy().trim_start_matches("./") {
            "root.ext4.zst" => {
                unpack(&mut e, &m.root, File::options().write(true).open(&dev)?, p, "Writing the system", (2, 75))?;
                p.say("Checking what was written", Some(76));
                std::fs::write("/proc/sys/vm/drop_caches", "1").ok();
                let (n, sum) = util::copy_hash(File::open(&dev)?.take(m.root.size), std::io::sink(), |_| {})?;
                if n != m.root.size || sum != m.root.sha256 {
                    bail!("the card did not store the update correctly; it may be failing");
                }
                seen += 1;
            }
            "boot.tar.zst" => {
                unpack(&mut e, &m.boot, File::create(&tarball)?, p, "Writing the boot files", (90, 97))?;
                std::fs::create_dir_all(&boot_new)?;
                util::run("tar", &["-C", &boot_new.to_string_lossy(), "--no-same-owner", "-xf", &tarball.to_string_lossy()])?;
                seen += 1;
            }
            _ => {}
        }
    }
    let _ = std::fs::remove_file(&tarball);
    if seen != 2 {
        bail!("the update file is incomplete");
    }
    let boot = Path::new("/boot").join(&other);
    let _ = std::fs::remove_dir_all(&boot);
    std::fs::rename(&boot_new, &boot)?;
    let _ = std::fs::remove_file("/boot/failed-slot");
    util::run("sync", &[] as &[&str])?;
    boot_config(&[&format!("trial={other}"), "tries=3"])?;
    std::fs::write(common::run_dir().join("reboot-needed"), &m.version)?;
    p.say("Ready to restart", Some(100));
    Ok(json!({ "version": m.version, "slot": other }))
}

pub fn status() -> Result<Value> {
    let s = state();
    Ok(json!({
        "version": common::release("NUVORA_VERSION"),
        "commit": common::release("NUVORA_COMMIT"),
        "repo": repo().ok(),
        "token": token_file().exists(),
        "slot": common::hw::slot(),
        "slots": s,
        "other_available": common::hw::slot().is_some_and(|c| Path::new("/boot").join(if c == "a" { "b" } else { "a" }).join("vmlinuz").exists()),
        "failed_slot": std::fs::read_to_string("/boot/failed-slot").ok().map(|s| s.trim().to_owned()),
        "waiting": std::fs::read_to_string(common::run_dir().join("reboot-needed")).ok(),
    }))
}
/// Make the other slot the default. Takes effect at the next restart.
pub fn rollback() -> Result<()> {
    let (_, other) = slots()?;
    if !Path::new("/boot").join(&other).join("vmlinuz").exists() {
        bail!("there is no other version installed");
    }
    boot_config(&[&format!("trial={other}"), "tries=3"])?;
    Ok(std::fs::write(common::run_dir().join("reboot-needed"), "previous version")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(board: &str, version: &str) -> Vec<u8> {
        format!(r#"{{"format":1,"version":"{version}","board":"{board}","kernel":"k","root":{{"sha256":"","size":1}},"boot":{{"sha256":"","size":1}}}}"#).into_bytes()
    }
    #[test]
    fn accepts_only_newer_updates_for_this_board() {
        let m = text("radxa-zero-3e", "0.2.0");
        assert!(check(&m, "radxa-zero-3e", "0.1.0").is_ok());
        assert!(check(&m, "rock-5", "0.1.0").is_err());
        assert!(check(&m, "radxa-zero-3e", "0.10.0").is_err(), "older version");
    }
    #[test]
    fn accepts_only_files_of_a_release() {
        let mut t = tar::Builder::new(vec![]);
        for (name, data) in [("root.ext4.zst", vec![7u8; 5000]), ("manifest.json", text("b", "1.0.0")), ("boot.tar.zst", vec![8; 700])] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_cksum();
            t.append_data(&mut h, name, &data[..]).unwrap();
        }
        let file = t.into_inner().unwrap();
        let (_, sum) = util::copy_hash(&mut &file[..], std::io::sink(), |_| {}).unwrap();
        assert_eq!(manifest(&file[..], &["0".repeat(64), sum.clone()]).unwrap(), text("b", "1.0.0"));
        assert!(manifest(&file[..], &[]).is_err(), "no release");
        let mut changed = file.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(manifest(&changed[..], &[sum]).is_err(), "one changed byte at the end");
    }
    #[test]
    fn finds_the_file_for_this_board() {
        let r = json!({ "tag_name": "v1.2.3", "assets": [
            { "name": "nuvoraos-1.2.3-other.update", "size": 1, "url": "https://x/1", "digest": "sha256:aa" },
            { "name": "nuvoraos-1.2.3-zero.update", "size": 5, "url": "https://x/2", "digest": "sha256:BB" }] });
        let a = asset(&r, "zero").unwrap();
        assert_eq!((a.version.as_str(), a.sha256.as_str(), a.size, a.url.as_str()), ("1.2.3", "bb", 5, "https://x/2"));
        assert!(asset(&r, "missing").is_none());
        assert!(asset(&json!({ "tag_name": "v1", "assets": [{ "name": "a-zero.update", "size": 1, "url": "u", "digest": null }] }), "zero").is_none(), "no checksum, no update");
    }
    #[test]
    fn unpack_rejects_changed_contents() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("x");
        std::fs::write(&src, vec![9u8; 100_000]).unwrap();
        util::run("zstd", &["-q", src.to_str().unwrap()]).unwrap();
        let (_, sum) = util::copy_hash(File::open(&src).unwrap(), std::io::sink(), |_| {}).unwrap();
        let go = |sha: &str, size: u64| {
            let out = File::create(dir.path().join("out")).unwrap();
            unpack(&mut File::open(dir.path().join("x.zst")).unwrap(), &Part { sha256: sha.into(), size }, out, &mut Progress::quiet(), "t", (0, 1))
        };
        assert!(go(&sum, 100_000).is_ok());
        assert!(go(&sum, 99_999).is_err());
        assert!(go(&"0".repeat(64), 100_000).is_err());
    }
}
