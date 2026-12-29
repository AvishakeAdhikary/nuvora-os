use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Stdio};

/// Run a program with fixed arguments (never through a shell) and return its output.
pub fn run<S: AsRef<OsStr> + std::fmt::Debug>(program: &str, args: &[S]) -> Result<String> {
    run_in(program, args, None)
}
pub fn run_in<S: AsRef<OsStr> + std::fmt::Debug>(program: &str, args: &[S], input: Option<&str>) -> Result<String> {
    let mut c = Command::new(program);
    c.args(args).env("LC_ALL", "C").stdout(Stdio::piped()).stderr(Stdio::piped());
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = c.spawn().with_context(|| format!("cannot start {program}"))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.trim().lines().rev().take(6).collect();
        bail!("{program}: {}", tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn write(path: &Path, data: impl AsRef<[u8]>, mode: u32) -> Result<()> {
    let dir = path.parent().context("no parent directory")?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.new", path.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp)?;
    f.write_all(data.as_ref())?;
    f.sync_all()?;
    chmod(&tmp, mode)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn chmod(path: &Path, mode: u32) -> Result<()> {
    Ok(std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?)
}
pub fn chown(path: &Path, uid: u32, gid: u32) -> Result<()> {
    std::os::unix::fs::lchown(path, Some(uid), Some(gid)).with_context(|| format!("chown {}", path.display()))
}
/// Create a directory with an owner and mode. An existing directory is left as it is.
pub fn mkdir_for(path: &Path, uid: u32, mode: u32) -> Result<()> {
    if !path.exists() {
        std::fs::create_dir_all(path)?;
        chown(path, uid, uid)?;
        chmod(path, mode)?;
    }
    Ok(())
}

fn id_from(file: &str, name: &str) -> Option<u32> {
    std::fs::read_to_string(file).ok()?.lines().find_map(|l| {
        let mut f = l.split(':');
        (f.next()? == name).then(|| f.nth(1)?.parse().ok())?
    })
}
pub fn uid(name: &str) -> Option<u32> {
    id_from("/etc/passwd", name)
}
pub fn gid(name: &str) -> Option<u32> {
    id_from("/etc/group", name)
}

/// Random letters and digits from the kernel, without look-alike characters.
pub fn random(len: usize) -> Result<String> {
    const SET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut f = std::fs::File::open("/dev/urandom")?;
    let mut out = String::with_capacity(len);
    let mut b = [0u8; 1];
    while out.len() < len {
        f.read_exact(&mut b)?;
        // Reject the uneven tail so that every character is equally likely.
        if (b[0] as usize) < 256 / SET.len() * SET.len() {
            out.push(SET[b[0] as usize % SET.len()] as char);
        }
    }
    Ok(out)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
/// Copy while hashing. Returns the byte count and SHA-256.
pub fn copy_hash(mut from: impl Read, mut to: impl Write, mut tick: impl FnMut(u64)) -> Result<(u64, String)> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 0u64;
    loop {
        let r = from.read(&mut buf)?;
        if r == 0 {
            break;
        }
        h.update(&buf[..r]);
        to.write_all(&buf[..r])?;
        n += r as u64;
        tick(n);
    }
    to.flush()?;
    Ok((n, hex(&h.finalize())))
}

pub fn load<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    let f = common::state_dir().join("system").join(name);
    match std::fs::read(&f) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            eprintln!("{} is damaged ({e}); using defaults", f.display());
            T::default()
        }),
        Err(_) => T::default(),
    }
}
pub fn save<T: serde::Serialize>(name: &str, value: &T) -> Result<()> {
    write(&common::state_dir().join("system").join(name), serde_json::to_vec_pretty(value)?, 0o640)?;
    share_with_core(name)
}
/// The API service reads saved state directly but cannot change it.
pub fn share_with_core(name: &str) -> Result<()> {
    let base = common::state_dir().join("system");
    let g = gid("nuvora").unwrap_or(0);
    chown(&base.join(name), 0, g)?;
    let mut d = Path::new(name).parent();
    while let Some(p) = d.filter(|p| !p.as_os_str().is_empty()) {
        chown(&base.join(p), 0, g)?;
        chmod(&base.join(p), 0o750)?;
        d = p.parent();
    }
    Ok(())
}
/// Names used for files, units and labels.
pub fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && !s.starts_with(['-', '.'])
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn random_values_have_the_length_and_alphabet() {
        let a = random(32).unwrap();
        assert_eq!(a.len(), 32);
        assert!(!a.contains(['l', 'I', 'O', '0', '1']));
        assert_ne!(a, random(32).unwrap());
    }
    #[test]
    fn failing_program_reports_its_message() {
        let e = run("sh", &["-c", "echo broken >&2; exit 3"]).unwrap_err().to_string();
        assert!(e.contains("broken"), "{e}");
    }
}
