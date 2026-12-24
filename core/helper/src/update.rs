//! Signed system updates written to the slot that is not running.
use crate::{Progress, util};
use anyhow::{Context, Result, bail};
use ed25519_dalek::{Signature, VerifyingKey};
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

fn public_key() -> Result<VerifyingKey> {
    let text = std::fs::read_to_string(common::share_dir().join("update-key.pub")).context("this image has no update key")?;
    let t = text.trim();
    if t.len() != 64 || !t.is_ascii() {
        bail!("the update key is damaged");
    }
    let b: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>()?;
    Ok(VerifyingKey::from_bytes(&b.try_into().unwrap())?)
}
fn version(v: &str) -> Vec<u32> {
    v.split(['.', '-', '+']).map(|p| p.parse().unwrap_or(0)).collect()
}
/// Check the signature, then whether this device should take the update.
fn check(manifest: &[u8], sig: &[u8], key: &VerifyingKey, board: &str, current: &str) -> Result<Manifest> {
    let sig = Signature::from_slice(sig).context("the update has no valid signature")?;
    key.verify_strict(manifest, &sig).context("the update is not signed with the NuvoraOS key")?;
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
        bail!("{what}: the contents do not match the signed manifest");
    }
    keep.sync_all()?;
    Ok(keep)
}

pub fn install(file: &str, p: &mut Progress) -> Result<Value> {
    let path = std::fs::canonicalize(file).context("no such file")?;
    if !path.starts_with(common::state_dir().join("state/updates")) && !path.starts_with("/media") {
        bail!("updates are read from the upload folder or an external drive");
    }
    let (cur, other) = slots()?;
    let now = common::release("NUVORA_VERSION").context("unknown running version")?;
    let board = common::release("NUVORA_BOARD").context("unknown board")?;
    if state().get("trial").is_some_and(|t| *t == cur) {
        bail!("the running version is still on trial; wait until it is marked healthy");
    }
    p.say("Checking the signature", Some(0));
    let mut small = std::collections::HashMap::new();
    for e in tar::Archive::new(File::open(&path)?).entries()? {
        let mut e = e?;
        let name = e.path()?.to_string_lossy().trim_start_matches("./").to_owned();
        if name.starts_with("manifest.") && e.size() < 65536 {
            let mut b = vec![];
            e.read_to_end(&mut b)?;
            small.insert(name, b);
        }
    }
    let get = |n: &str| small.get(n).with_context(|| format!("the file has no {n}"));
    let m = check(get("manifest.json")?, get("manifest.sig")?, &public_key()?, &board, &now)?;

    let dev = device(&other);
    let real = std::fs::canonicalize(&dev).context("the second system slot was not found")?;
    let mounted = std::fs::read_to_string("/proc/mounts")?.lines().any(|l| Path::new(l.split(' ').next().unwrap_or("")) == real);
    if mounted {
        bail!("the second system slot is in use");
    }
    // From here the other slot is incomplete, so make sure nothing selects it.
    boot_config(&[&format!("default={cur}"), &format!("good={cur}"), "trial=", "tries=0"])?;
    let boot_new = Path::new("/boot").join(format!("{other}.new"));
    let _ = std::fs::remove_dir_all(&boot_new);
    let tarball = Path::new("/boot").join(".boot.tar");
    let mut seen = 0;
    for e in tar::Archive::new(File::open(&path)?).entries()? {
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
    use ed25519_dalek::{Signer, SigningKey};
    fn signed(board: &str, version: &str) -> (Vec<u8>, Vec<u8>, VerifyingKey) {
        let k = SigningKey::from_bytes(&[7; 32]);
        let m = format!(r#"{{"format":1,"version":"{version}","board":"{board}","kernel":"k","root":{{"sha256":"","size":1}},"boot":{{"sha256":"","size":1}}}}"#).into_bytes();
        let s = k.sign(&m).to_bytes().to_vec();
        (m, s, k.verifying_key())
    }
    #[test]
    fn accepts_only_signed_updates_for_this_board() {
        let (m, s, k) = signed("radxa-zero-3e", "0.2.0");
        assert!(check(&m, &s, &k, "radxa-zero-3e", "0.1.0").is_ok());
        assert!(check(&m, &s, &k, "rock-5", "0.1.0").is_err());
        assert!(check(&m, &s, &k, "radxa-zero-3e", "0.10.0").is_err(), "older version");
        let mut t = m.clone();
        t[20] ^= 1;
        assert!(check(&t, &s, &k, "radxa-zero-3e", "0.1.0").is_err(), "changed manifest");
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key();
        assert!(check(&m, &s, &other, "radxa-zero-3e", "0.1.0").is_err(), "wrong key");
        assert!(check(&m, &[], &k, "radxa-zero-3e", "0.1.0").is_err(), "unsigned");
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
