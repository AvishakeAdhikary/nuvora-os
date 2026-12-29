//! App backups: one compressed archive per run with the data, settings and secrets of an app.
use crate::{Progress, apps, util};
use anyhow::{Context, Result, bail};
use common::manifest::App;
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
    // An empty folder in place of the data would push good backups out.
    crate::drives::ready(id)?;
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
    args.push(data);
    // Passwords are only encrypted for this board, so the backup gets them in plain text. It is readable by root only.
    let open = common::run_dir().join(format!("backup-{id}"));
    let made = opened(id, &open).and_then(|_| {
        args.extend(["-C".into(), open.to_string_lossy().into_owned(), ".".into()]);
        util::run("tar", &args)
    });
    let _ = std::fs::remove_dir_all(&open);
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

/// The app's settings and generated passwords, readable, in a folder in memory with the same layout as `/`.
fn opened(id: &str, to: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to)?;
    util::chmod(to, 0o700)?;
    let inside = |f: &Path| to.join(f.strip_prefix("/").unwrap_or(f));
    let mut inst = apps::get(id)?.1;
    for v in inst.settings.values_mut() {
        *v = common::seal::open(v)?;
    }
    if App::is_own(id) {
        // Only this machine knows it, so the backup has to say what it is.
        let from = App::catalogue_file(id);
        std::fs::create_dir_all(inside(&App::own_dir()))?;
        util::write(&inside(&from), std::fs::read(&from)?, 0o600)?;
    }
    let f = inside(&common::state_dir().join("system/apps").join(format!("{id}.json")));
    std::fs::create_dir_all(f.parent().unwrap())?;
    util::write(&f, serde_json::to_vec_pretty(&inst)?, 0o600)?;
    let secrets = common::state_dir().join("secrets").join(id);
    for s in std::fs::read_dir(&secrets).into_iter().flatten().flatten().filter(|s| s.file_type().is_ok_and(|t| t.is_file())) {
        std::fs::create_dir_all(inside(&secrets))?;
        util::write(&inside(&s.path()), crate::vault::read(&s.path())?, 0o600)?;
    }
    Ok(())
}
fn uploads() -> PathBuf {
    common::state_dir().join("state/uploads")
}
fn one<'a>(dir: &Path, id: &str, file: &'a str) -> Result<&'a str> {
    if !files(dir, id).iter().any(|(n, _)| n == file) {
        bail!("no such backup");
    }
    Ok(file)
}
pub fn export(id: &str, dest: &str, file: &str) -> Result<Value> {
    let dir = folder(dest)?;
    let src = dir.join(one(&dir, id, file)?);
    let (uid, gid) = (util::uid("nuvora").context("no nuvora account")?, util::gid("nuvora").unwrap_or(0));
    util::mkdir_for(&uploads(), uid, 0o700)?;
    let to = uploads().join(format!("{}.export", util::random(8)?));
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
    util::chmod(&to, 0o600)?;
    std::io::copy(&mut std::fs::File::open(src)?, &mut out)?;
    util::chown(&to, uid, gid)?;
    Ok(json!(to))
}
pub fn import(id: &str, path: &str) -> Result<Value> {
    use std::os::unix::fs::OpenOptionsExt;
    if !(App::is_own(id) && util::name_ok(id)) {
        App::load(id)?;
    }
    let path = Path::new(path);
    if path.parent() != Some(uploads().as_path()) {
        bail!("not an uploaded file");
    }
    let mut src = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)?;
    let dir = folder("")?;
    let name = format!("{id}.{}.tar.zst", SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs());
    let tmp = dir.join(format!(".{name}.partial"));
    let r = (|| {
        std::io::copy(&mut src, &mut std::fs::File::create(&tmp)?)?;
        util::chmod(&tmp, 0o600)?;
        util::run("zstd", &["-tq", &tmp.to_string_lossy()]).context("the file is damaged or not a backup")?;
        anyhow::Ok(std::fs::rename(&tmp, dir.join(&name))?)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map(|_| json!({ "file": name }))
}
/// A backup also holds the app's settings, so it can bring the app to a machine that does not have it.
fn install_saved(id: &str, archive: &str, p: &mut Progress) -> Result<()> {
    let f = common::state_dir().join("system/apps").join(format!("{id}.json"));
    let text = util::run("tar", &["-I", "zstd", "-xOf", archive, &format!("./{}", &f.to_string_lossy()[1..])]).context("this backup has no settings, so install the app first")?;
    let old: common::manifest::Installed = serde_json::from_str(&text)?;
    let mut settings = old.settings;
    if App::is_own(id) && !App::catalogue_file(id).exists() {
        let text = util::run("tar", &["-I", "zstd", "-xOf", archive, &format!("./{}", &App::catalogue_file(id).to_string_lossy()[1..])]).context("this backup does not say what the app is")?;
        crate::own::adopt(id, &text)?;
    }
    // Terms were accepted when the app was installed the first time.
    settings.insert("accept".into(), "yes".into());
    apps::install(id, settings, p).map(drop)
}

pub fn restore(id: &str, dest: &str, file: &str, p: &mut Progress) -> Result<()> {
    let dir = folder(dest)?;
    if !files(&dir, id).iter().any(|(n, _)| n == file) {
        bail!("no such backup");
    }
    let src = dir.join(file).to_string_lossy().into_owned();
    if common::proto::installed(id).is_none() {
        install_saved(id, &src, p)?;
    }
    let (app, _) = apps::get(id)?;
    crate::drives::ready(id)?;
    let home = apps::home(id);
    let stage = home.join("restore");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    p.say("Reading the backup", None);
    util::run("tar", &["-C", &stage.to_string_lossy(), "--numeric-owner", "-I", "zstd", "-xpf", &src])?;
    let plain = |f: &Path| f.symlink_metadata().is_ok_and(|m| m.is_dir());
    let inside = |f: PathBuf| stage.join(f.strip_prefix("/").unwrap_or(&f));
    let (data, new) = (home.join("data"), inside(home.join("data")));
    if !plain(&new) {
        bail!("this file is not a backup of {}", app.name);
    }
    if app.method == common::manifest::Method::Container {
        crate::own::renumber(&new, app.uid.context("no users")?)?;
    }
    p.say("Replacing the data", None);
    apps::action(id, Action::Stop)?;
    let old = home.join("data-before-restore");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(&data, &old)?;
    std::fs::rename(&new, &data)?;
    let secrets = common::state_dir().join("secrets").join(id);
    if plain(&inside(secrets.clone())) {
        let _ = std::fs::remove_dir_all(&secrets);
        std::fs::rename(inside(secrets.clone()), &secrets)?;
        crate::vault::seal_dir(&secrets)?;
    }
    std::fs::remove_dir_all(&stage)?;
    // The restored passwords have to reach the app's environment.
    let (app, inst) = apps::get(id)?;
    apps::write_units(&app, &inst)?;
    util::run("systemctl", &["daemon-reload"])?;
    apps::action(id, Action::Restart)?;
    std::fs::remove_dir_all(&old)?;
    Ok(())
}
