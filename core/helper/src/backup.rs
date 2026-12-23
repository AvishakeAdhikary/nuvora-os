//! App backups: one compressed archive per run with the data, settings and secrets of an app.
use crate::{Progress, apps, util};
use anyhow::{Context, Result, bail};
use common::proto::Action;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Backups go to the data partition or to a `nuvora-backups` folder on a mounted drive.
fn folder(dest: &str) -> Result<PathBuf> {
    if dest.is_empty() || dest == "/data/backups" {
        std::fs::create_dir_all("/data/backups")?;
        util::chmod("/data/backups".as_ref(), 0o700)?;
        return Ok("/data/backups".into());
    }
    let drive = std::fs::canonicalize(dest).with_context(|| format!("{dest} is not available"))?;
    let name = drive.strip_prefix("/media").ok().filter(|p| p.components().count() == 1);
    if name.is_none() || util::run("mountpoint", &["-q", &drive.to_string_lossy()]).is_err() {
        bail!("choose /data/backups or a mounted drive under /media");
    }
    let d = drive.join("nuvora-backups");
    std::fs::create_dir_all(&d)?;
    let _ = util::chmod(&d, 0o700);
    Ok(d)
}
fn files(dir: &Path, id: &str) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let (app, time) = n.strip_suffix(".tar.zst")?.rsplit_once('.')?;
            time.parse::<u64>().ok()?;
            (id.is_empty() || app == id).then(|| (n, e.metadata().map(|m| m.len()).unwrap_or(0)))
        })
        .collect();
    v.sort();
    v
}
pub fn list(dest: &str) -> Result<Value> {
    Ok(json!(files(&folder(dest)?, "")
        .into_iter()
        .rev()
        .map(|(n, size)| {
            let (app, time) = n.trim_end_matches(".tar.zst").rsplit_once('.').unwrap_or(("", "0"));
            json!({ "file": n, "app": app, "time": time.parse::<u64>().unwrap_or(0), "size": size })
        })
        .collect::<Vec<_>>()))
}

pub fn run(id: &str, dest: &str, keep: u32, p: &mut Progress) -> Result<Value> {
    let (app, _) = apps::get(id)?;
    let dir = folder(dest)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let name = format!("{id}.{now}.tar.zst");
    let tmp = dir.join(format!(".{name}.partial"));
    let running = app.unit_names().iter().any(|u| util::run("systemctl", &["is-active", "-q", u]).is_ok());
    // Databases are only safe to copy while nothing writes to them.
    if running {
        p.say(format!("Pausing {}", app.name), None);
        apps::action(id, Action::Stop)?;
    }
    p.say(format!("Saving {}", app.name), None);
    let rel = |f: PathBuf| f.strip_prefix("/").map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let mut args: Vec<String> = ["-C", "/", "--numeric-owner", "--sparse", "-I", "zstd -T2 -3", "-cf"].map(String::from).into();
    args.push(tmp.to_string_lossy().into_owned());
    let data = rel(apps::home(id).join("data"));
    args.extend(app.backup_exclude.iter().map(|x| format!("--exclude={data}/{x}")));
    for f in [apps::home(id).join("data"), common::state_dir().join("system/apps").join(format!("{id}.json")), common::state_dir().join("secrets").join(id)] {
        if f.exists() {
            args.push(rel(f));
        }
    }
    let made = util::run("tar", &args);
    let started = if running { apps::action(id, Action::Start) } else { Ok(()) };
    if let Err(e) = made {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.context("the backup failed"));
    }
    let _ = util::chmod(&tmp, 0o600);
    util::run("zstd", &["-tq", &tmp.to_string_lossy()]).context("the finished backup could not be read back")?;
    util::run("sync", &["-f", &tmp.to_string_lossy()])?;
    std::fs::rename(&tmp, dir.join(&name))?;
    let old = files(&dir, id);
    for (n, _) in old.iter().take(old.len().saturating_sub(keep.max(1) as usize)) {
        std::fs::remove_file(dir.join(n))?;
    }
    started?;
    Ok(json!({ "file": name, "size": std::fs::metadata(dir.join(&name))?.len() }))
}

pub fn restore(id: &str, dest: &str, file: &str, p: &mut Progress) -> Result<()> {
    let dir = folder(dest)?;
    if !files(&dir, id).iter().any(|(n, _)| n == file) {
        bail!("no such backup");
    }
    let (app, _) = apps::get(id).context("install the app first, then restore its data")?;
    let src = dir.join(file).to_string_lossy().into_owned();
    let home = apps::home(id);
    let stage = home.join("restore");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    p.say("Reading the backup", None);
    util::run("tar", &["-C", &stage.to_string_lossy(), "--numeric-owner", "-I", "zstd", "-xpf", &src])?;
    let inside = |f: PathBuf| stage.join(f.strip_prefix("/").unwrap_or(&f));
    let (data, new) = (home.join("data"), inside(home.join("data")));
    if !new.is_dir() {
        bail!("this file is not a backup of {}", app.name);
    }
    p.say("Replacing the data", None);
    apps::action(id, Action::Stop)?;
    let old = home.join("data-before-restore");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(&data, &old)?;
    std::fs::rename(&new, &data)?;
    let secrets = common::state_dir().join("secrets").join(id);
    if inside(secrets.clone()).is_dir() {
        let _ = std::fs::remove_dir_all(&secrets);
        std::fs::rename(inside(secrets.clone()), &secrets)?;
    }
    std::fs::remove_dir_all(&stage)?;
    apps::action(id, Action::Restart)?;
    std::fs::remove_dir_all(&old)?;
    Ok(())
}
