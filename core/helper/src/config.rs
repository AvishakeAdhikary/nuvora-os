//! The configuration files of an app, for the editor in the dashboard. Values that look like passwords are
//! replaced on the way out and put back on the way in. The kernel refuses every link and every path that
//! leaves the app's data folder, because an app could plant one.
use crate::{apps, util};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::path::{Path, PathBuf};

const LIMIT: u64 = 512 << 10;
const KINDS: [&str; 13] = ["yaml", "yml", "json", "toml", "ini", "conf", "cfg", "xml", "env", "properties", "txt", "js", "hujson"];
const SKIP: [&str; 14] = ["cache", "logs", "log", "node_modules", "backups", "backup", "transcodes", "metadata", "tmp", "db", "uploads", "share", "ssl", "docker"];

fn base(id: &str) -> Result<PathBuf> {
    apps::get(id)?;
    Ok(apps::home(id).join("data"))
}
/// Open below `base` without following any link on the way.
fn open_in(base: &File, path: &Path, flags: i32) -> Result<File> {
    let p = std::ffi::CString::new(path.to_string_lossy().as_bytes()).context("bad file name")?;
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (flags | libc::O_CLOEXEC | libc::O_NONBLOCK) as u64;
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
    let fd = unsafe { libc::syscall(libc::SYS_openat2, base.as_raw_fd(), p.as_ptr(), &how, size_of::<libc::open_how>()) };
    if fd < 0 {
        bail!("There is no such file.");
    }
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}
fn known(p: &Path) -> bool {
    let n = p.file_name().unwrap_or_default().to_string_lossy();
    n == ".env" || p.extension().is_some_and(|e| KINDS.contains(&&*e.to_string_lossy()))
}
fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        let n = e.file_name().to_string_lossy().to_lowercase();
        if t.is_dir() && depth < 4 && !SKIP.contains(&&*n) && !n.starts_with(".git") {
            walk(&e.path(), depth + 1, out);
        } else if t.is_file() && out.len() < 300 && known(&e.path()) && !n.ends_with(".before.txt") && e.metadata().is_ok_and(|m| m.len() <= LIMIT) {
            out.push(e.path());
        }
    }
}
pub fn list(id: &str) -> Result<Value> {
    let base = base(id)?;
    let mut v = vec![];
    walk(&base, 0, &mut v);
    v.sort();
    Ok(json!(v.iter().filter_map(|p| p.strip_prefix(&base).ok()).collect::<Vec<_>>()))
}
fn text(f: &mut File) -> Result<String> {
    let m = f.metadata()?;
    if !m.is_file() || m.len() > LIMIT {
        bail!("This file cannot be edited here.");
    }
    let mut b = vec![];
    f.take(LIMIT + 1).read_to_end(&mut b)?;
    String::from_utf8(b).ok().context("This is not a text file.")
}
fn mark(text: &str) -> String {
    use sha2::{Digest, Sha256};
    util::hex(&Sha256::digest(text.as_bytes()))
}
pub fn read(id: &str, path: &str) -> Result<Value> {
    read_in(&base(id)?, Path::new(path))
}
fn read_in(base: &Path, path: &Path) -> Result<Value> {
    if !known(path) {
        bail!("This file cannot be edited here.");
    }
    let t = text(&mut open_in(&File::open(base)?, path, libc::O_RDONLY)?)?;
    let (shown, hidden) = mask(&t);
    Ok(json!({ "text": shown, "hidden": hidden.len(), "mark": mark(&t) }))
}
/// Replaces the file in one step and keeps the last version next to it.
pub fn write(id: &str, path: &str, new: &str, seen: &str) -> Result<()> {
    write_in(&base(id)?, Path::new(path), new, seen)
}
fn write_in(base: &Path, path: &Path, new: &str, seen: &str) -> Result<()> {
    if !known(path) || new.len() as u64 > LIMIT {
        bail!("This file cannot be edited here.");
    }
    let base = File::open(base)?;
    let mut f = open_in(&base, path, libc::O_RDONLY)?;
    let old = text(&mut f)?;
    if mark(&old) != seen {
        bail!("The app changed this file in the meantime. Open it again.");
    }
    let new = unmask(new, &mask(&old).1)?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir = open_in(&base, dir, libc::O_RDONLY | libc::O_DIRECTORY)?;
    // The open folder itself, whatever happens to its name meanwhile.
    let at = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let name = path.file_name().context("bad file name")?.to_string_lossy().into_owned();
    let m = f.metadata()?;
    for (to, text) in [(format!("{name}.before.txt"), &old), (name, &new)] {
        let tmp = at.join(format!(".nuvora-{}", util::random(12)?));
        let mut o = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        let r = (|| -> Result<()> {
            o.write_all(text.as_bytes())?;
            fchown(&o, Some(m.uid()), Some(m.gid()))?;
            o.set_permissions(std::fs::Permissions::from_mode(m.mode() & 0o777))?;
            o.sync_all()?;
            Ok(std::fs::rename(&tmp, at.join(&to))?)
        })();
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r?;
    }
    Ok(())
}

/// Whether a name says that its value is confidential.
pub fn confidential(name: &str) -> bool {
    let n = name.to_lowercase().replace(['-', '_', '.', ' '], "");
    ["password", "passwd", "passphrase", "secret", "token", "apikey", "privatekey", "credential", "psk", "accesskey", "authkey", "encryptionkey", "cookie", "salt", "jwt"].iter().any(|w| n.contains(w)) || ["pass", "pwd", "key", "auth"].contains(&n.as_str()) || n.ends_with("pass") || n.ends_with("pwd")
}
fn hole(n: usize) -> String {
    format!("‹hidden {n}›")
}
/// The text without confidential values, and those values in order.
fn mask(text: &str) -> (String, Vec<String>) {
    let (mut out, mut hidden) = (String::new(), vec![]);
    let mut hide = |out: &mut String, v: &str| {
        hidden.push(v.to_owned());
        out.push_str(&hole(hidden.len()));
    };
    let (mut key_block, mut deeper): (bool, Option<usize>) = (false, None);
    for line in text.split_inclusive('\n') {
        let (body, end) = line.strip_suffix('\n').map_or((line, ""), |b| (b, "\n"));
        // A private key, over many lines.
        if key_block {
            if body.contains("-----END ") {
                key_block = false;
                out.push_str(line);
            } else {
                hide(&mut out, body);
                out.push_str(end);
            }
            continue;
        }
        if body.contains("-----BEGIN ") && body.contains("PRIVATE KEY") && !body.contains("-----END ") {
            key_block = true;
            out.push_str(line);
            continue;
        }
        // Indented text or a list below a confidential name.
        let depth = body.len() - body.trim_start().len();
        if let Some(d) = deeper {
            if body.trim().is_empty() || depth > d || depth == d && body.trim_start().starts_with("- ") {
                if body.trim().is_empty() {
                    out.push_str(line);
                } else {
                    out.push_str(&body[..depth]);
                    hide(&mut out, &body[depth..]);
                    out.push_str(end);
                }
                continue;
            }
            deeper = None;
        }
        let mut at = 0;
        while at < body.len() {
            let rest = &body[at..];
            // user:password@ in an address
            if let Some(r) = rest.strip_prefix("://") {
                out.push_str("://");
                at += 3;
                let host = r.find(['/', ' ', '"', '\'', '<', '?']).unwrap_or(r.len());
                if let Some((c, a)) = r[..host].rfind('@').and_then(|a| r[..a].find(':').map(|c| (c, a))).filter(|(c, a)| c + 1 < *a) {
                    out.push_str(&r[..=c]);
                    hide(&mut out, &r[c + 1..a]);
                    at += a;
                }
                continue;
            }
            let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
            let n = rest.find(|c| !word(c)).unwrap_or(rest.len());
            if n == 0 {
                let c = rest.chars().next().unwrap();
                out.push(c);
                at += c.len_utf8();
                continue;
            }
            out.push_str(&rest[..n]);
            at += n;
            if !confidential(&rest[..n]) {
                continue;
            }
            let after = &body[at..];
            let gap = after.len() - after.trim_start_matches(['"', '\'', ' ', '\t']).len();
            let Some(sign) = after[gap..].chars().next().filter(|c| matches!(c, ':' | '=' | '>')) else { continue };
            // `</Password>` ends a value, it does not begin one.
            if sign == '>' && (gap > 0 || out[..out.len() - n].ends_with('/')) {
                continue;
            }
            let lead = gap + 1 + (after[gap + 1..].len() - after[gap + 1..].trim_start_matches([' ', '\t', '=', '>']).len());
            out.push_str(&after[..lead]);
            at += lead;
            let v = &body[at..];
            let (open, len) = match v.chars().next() {
                None => {
                    if sign == ':' {
                        deeper = Some(depth);
                    }
                    continue;
                }
                _ if sign == '>' => (0, v.find('<').unwrap_or(v.len())),
                Some(q @ ('"' | '\'')) => {
                    let mut esc = false;
                    let e = v[1..].char_indices().find(|(_, c)| {
                        let hit = *c == q && !esc;
                        esc = *c == '\\' && !esc;
                        hit
                    });
                    (1, e.map_or(v.len() - 1, |(i, _)| i))
                }
                // A list or object: its content is looked at piece by piece, after hiding what is in quotes.
                Some('[' | '{') => (0, if v.starts_with('[') { v.find(']').map_or(v.len(), |i| i + 1) } else { 0 }),
                Some('|' | '>') if v.trim_end().len() <= 2 => {
                    deeper = Some(depth);
                    (0, 0)
                }
                // Without quotes the value goes on to the end of the line, except inside one-line JSON or a list of options.
                _ => (0, if rest.starts_with(|_: char| true) && body.trim_start().starts_with(['{', '[', '<']) { v.find([',', '}', ' ', ';']).unwrap_or(v.len()) } else { v.trim_end().len() }),
            };
            let value = &v[open..open + len];
            out.push_str(&v[..open]);
            let harmless = value.is_empty() || matches!(value, "true" | "false" | "null" | "yes" | "no" | "[]" | "none") || value.len() <= 5 && value.bytes().all(|b| b.is_ascii_digit());
            if harmless { out.push_str(value) } else { hide(&mut out, value) }
            at += open + len;
        }
        out.push_str(end);
    }
    (out, hidden)
}
fn unmask(text: &str, hidden: &[String]) -> Result<String> {
    let by: BTreeMap<String, &String> = hidden.iter().enumerate().map(|(i, v)| (hole(i + 1), v)).collect();
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find("‹hidden ") {
        let Some(e) = rest[i..].find('›').map(|e| i + e + '›'.len_utf8()) else { break };
        out.push_str(&rest[..i]);
        out.push_str(by.get(&rest[i..e]).context("A hidden value does not belong to this file. Open it again.")?);
        rest = &rest[e..];
    }
    Ok(out + rest)
}

/// What each installed app says about the part of the chip it uses. The app writes this file at its start.
pub fn engines() -> Value {
    let mut out = serde_json::Map::new();
    for (app, _) in apps::all_installed().iter().filter(|(a, _)| a.setting.iter().any(|s| s.device)) {
        let v = File::open(apps::home(&app.id).join("data")).map_err(anyhow::Error::from).and_then(|b| text(&mut open_in(&b, Path::new("nuvora/engine.json"), libc::O_RDONLY)?));
        if let Some(v) = v.ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            out.insert(app.id.clone(), v);
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hidden(t: &str) -> Vec<String> {
        let (shown, h) = mask(t);
        assert_eq!(unmask(&shown, &h).unwrap(), t, "putting the values back must give the same file");
        for v in &h {
            assert!(!shown.contains(v.as_str()), "{v} is still visible in {shown}");
        }
        h
    }
    #[test]
    fn passwords_are_hidden_in_every_format() {
        assert_eq!(hidden("db_password: hunter2 x # note\nport: 80\n"), ["hunter2 x # note"]);
        assert_eq!(hidden("API_KEY=\"abc def\"\nNAME=joe\n"), ["abc def"]);
        assert_eq!(hidden("{\"token\": \"a\\\"b-secret1\", \"name\": \"x\", \"apiKey\":\"kkkkkk\"}"), ["a\\\"b-secret1", "kkkkkk"]);
        assert_eq!(hidden("<Config>\n  <ApiKey>0123abcd</ApiKey>\n  <Port>7878</Port>\n</Config>"), ["0123abcd"]);
        assert_eq!(hidden("url: rtsp://joe:pa55w@10.0.0.2/stream\n"), ["pa55w"]);
        assert_eq!(hidden("[a]\npassword = 'xyzzy1'\n"), ["xyzzy1"]);
        assert_eq!(hidden("users:\n  tokens:\n    - first1\n    - second2\n  name: joe\n"), ["- first1", "- second2"]);
        assert_eq!(hidden("private_key: |\n  line-one\n  line-two\nname: joe"), ["line-one", "line-two"]);
        assert_eq!(hidden("-----BEGIN PRIVATE KEY-----\nMIIabc\n-----END PRIVATE KEY-----\n"), ["MIIabc"]);
        assert_eq!(hidden("tokens: [\"aaaaaa\", \"bbbbbb\"]\n"), ["[\"aaaaaa\", \"bbbbbb\"]"]);
    }
    #[test]
    fn plain_settings_stay_readable() {
        for t in ["port: 80\nkeyboard: us\n", "password: ''\n", "token_seconds = 3600\n", "require_password: true\n", "monkey: banana\n"] {
            assert!(mask(t).1.is_empty(), "{t}");
        }
    }
    #[test]
    fn an_invented_placeholder_is_refused() {
        assert!(unmask("a: ‹hidden 9›", &["x".into()]).is_err());
    }
    #[test]
    fn files_are_replaced_with_a_copy_and_links_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let (b, out) = (d.path().join("data"), d.path().join("outside.conf"));
        std::fs::create_dir_all(b.join("sub")).unwrap();
        std::fs::write(&out, "password=abcdef").unwrap();
        std::fs::write(b.join("sub/a.conf"), "password=abcdef\nx=1\n").unwrap();
        let v = read_in(&b, Path::new("sub/a.conf")).unwrap();
        let t = v["text"].as_str().unwrap();
        assert!(!t.contains("abcdef"));
        write_in(&b, Path::new("sub/a.conf"), &t.replace("x=1", "x=2"), v["mark"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("sub/a.conf")).unwrap(), "password=abcdef\nx=2\n");
        assert_eq!(std::fs::read_to_string(b.join("sub/a.conf.before.txt")).unwrap(), "password=abcdef\nx=1\n");
        assert!(write_in(&b, Path::new("sub/a.conf"), "x", v["mark"].as_str().unwrap()).is_err(), "changed meanwhile");
        std::os::unix::fs::symlink(&out, b.join("link.conf")).unwrap();
        std::os::unix::fs::symlink(d.path(), b.join("dir")).unwrap();
        for p in ["link.conf", "dir/outside.conf", "../outside.conf", "/etc/hosts.conf"] {
            assert!(read_in(&b, Path::new(p)).is_err(), "{p}");
        }
    }
}
