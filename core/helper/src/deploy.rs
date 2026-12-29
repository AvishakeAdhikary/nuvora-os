//! Web apps deployed from Git or a ZIP file. Each runs under its own numeric user inside a pinned
//! language image, with the same sandbox as catalogue apps.
use crate::unit::{self, Sandbox};
use crate::{Progress, apps, net, sites, util};
use anyhow::{Context, Result, bail};
use common::manifest::{App, Image, Method};
use common::proto::{Action, Deployment};
use serde::Deserialize;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Held while the list of deployments, the accounts in use or a runtime download change.
/// Requests for one deployment already run one at a time; several deployments may run together.
static LIST: Mutex<()> = Mutex::new(());
static RUNTIMES: Mutex<()> = Mutex::new(());
fn held(m: &'static Mutex<()>) -> std::sync::MutexGuard<'static, ()> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn put(name: &str, d: Option<&Deployment>) -> Result<()> {
    let _l = held(&LIST);
    let mut all = load();
    all.retain(|x| x.name != name);
    all.extend(d.cloned());
    util::save("deployments.json", &all)
}

/// The accounts made by `scripts/app-users.py`.
const FIRST_UID: u32 = 2300;
const MOST: u32 = 32;

#[derive(Debug, Clone, Deserialize)]
pub struct Runtime {
    pub name: String,
    #[serde(flatten)]
    pub image: Image2,
    pub build: String,
    pub start: String,
}
#[derive(Debug, Clone, Deserialize)]
pub struct Image2 {
    pub reference: String,
    pub digest: String,
}
#[derive(Deserialize)]
struct Runtimes {
    runtime: Vec<Runtime>,
}
fn runtimes() -> Result<Vec<Runtime>> {
    let f = common::share_dir().join("applications/runtimes.toml");
    Ok(toml::from_str::<Runtimes>(&std::fs::read_to_string(f)?)?.runtime)
}

pub fn load() -> Vec<Deployment> {
    util::load("deployments.json")
}
fn home(name: &str) -> PathBuf {
    common::apps_dir().join(format!("deploy-{name}"))
}
pub fn site_dir(name: &str) -> PathBuf {
    home(name).join("src")
}
fn unit_name(name: &str) -> String {
    format!("nuvora-deploy-{name}.service")
}
/// Slot in the uid range, fixed for the life of the deployment.
fn uid(name: &str) -> Result<u32> {
    let f = home(name).join("uid");
    if let Ok(t) = std::fs::read_to_string(&f) {
        return Ok(t.trim().parse()?);
    }
    let _l = held(&LIST);
    let used: Vec<u32> = std::fs::read_dir(common::apps_dir())?
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("uid")).ok()?.trim().parse().ok())
        .collect();
    let u = (FIRST_UID..FIRST_UID + MOST).find(|u| !used.contains(u)).context("there can be 32 deployments")?;
    util::write(&f, u.to_string(), 0o644)?;
    Ok(u)
}

fn check(d: &Deployment) -> Result<()> {
    if !util::name_ok(&d.name) || d.name.bytes().any(|b| b.is_ascii_uppercase() || b == b'_') {
        bail!("a name uses lower-case letters, digits and hyphens");
    }
    if d.port < 1024 {
        bail!("choose a port above 1023");
    }
    if load().iter().any(|o| o.port == d.port && o.name != d.name) || apps::all_installed().iter().any(|(a, _)| a.port == Some(d.port) || a.tcp.contains(&d.port)) {
        bail!("port {} is already used", d.port);
    }
    if let Some(o) = App::load_own().iter().find(|o| o.port == Some(d.port) || o.tcp.contains(&d.port)) {
        bail!("port {} is already used by {}", d.port, o.name);
    }
    if !d.git.is_empty() && !d.git.starts_with("https://") {
        bail!("use an https:// Git address");
    }
    if d.branch.starts_with('-') || d.subdir.contains("..") || d.subdir.starts_with('/') {
        bail!("bad branch or folder");
    }
    if let Some(k) = d.env.keys().find(|k| k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
        bail!("{k} is not a usable variable name");
    }
    if d.runtime != "static" && !runtimes()?.iter().any(|r| r.name == d.runtime) {
        bail!("unknown runtime {}", d.runtime);
    }
    if d.memory_mb > common::memory::total_mb() {
        bail!("this machine has {} MB of memory, so a limit cannot be higher", common::memory::total_mb());
    }
    Ok(())
}

fn runtime_root(r: &Runtime) -> PathBuf {
    common::apps_dir().join(".runtimes").join(format!("{}-{}", r.name, &r.image.digest[7..19]))
}
fn ensure_runtime(r: &Runtime, p: &mut Progress) -> Result<()> {
    let dir = runtime_root(r);
    let _l = held(&RUNTIMES);
    if dir.exists() {
        return Ok(());
    }
    p.say(format!("Downloading the {} runtime", r.name), None);
    let part = dir.with_extension("partial");
    let _ = std::fs::remove_dir_all(&part);
    let holder = App {
        id: "deploy".into(), name: r.name.clone(), category: String::new(), summary: String::new(), method: Method::Oci, licence: String::new(),
        website: String::new(), version: "1".into(), uid: Some(FIRST_UID), port: None, path: String::new(), local: true, tcp: vec![], udp: vec![], ram_mb: [0, 0], disk_mb: 0,
        groups: vec![], secrets: vec![], gate: String::new(), map: vec![], notice: String::new(), accept: String::new(), login: None, setting: vec![], image: vec![], archive: vec![], service: vec![],
        units: vec![], wait: 0, health: String::new(), backup_exclude: vec![],
    };
    apps::image(&Image { name: r.name.clone(), reference: r.image.reference.clone(), digest: r.image.digest.clone() }, &part, &holder)?;
    std::fs::rename(&part, &dir)?;
    Ok(())
}

/// Unit text for running (`build` false) or building an app.
fn render(d: &Deployment, r: &Runtime, uid: u32, build: bool) -> String {
    let user = uid.to_string();
    let mem = if d.memory_mb == 0 { 512 } else { d.memory_mb.clamp(64, common::memory::total_mb().max(64)) };
    let h = home(&d.name);
    let mut o = format!(
        "# Generated by NuvoraOS\n[Unit]\nDescription=Deployment {}{}\nRequiresMountsFor=/data\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\n",
        d.name, if build { " (build)" } else { "" }
    );
    o.push_str(if build { "Type=oneshot\nTimeoutStartSec=1800\n" } else { "Type=exec\nRestart=always\nRestartSec=5\n" });
    unit::sandbox(&mut o, &Sandbox { user: &user, groups: &[], memory_mb: if build { 2048 } else { mem }, devices: &[], caps: vec![] });
    let _ = write!(
        o,
        "RootDirectory={}\nMountAPIVFS=yes\n{}BindPaths={}:/app {}:/home/app\nWorkingDirectory=/app/{}\nEnvironmentFile={}\n\
         ExecStart=/bin/sh -c \"exec /bin/sh /home/app/.nuvora-{}\"\n",
        runtime_root(r).join("rootfs").display(),
        unit::HOST_FILES,
        h.join("src").display(),
        h.join("home").display(),
        d.subdir,
        common::run_dir().join("apps").join(format!("deploy-{}.env", d.name)).display(),
        if build { "build" } else { "start" },
    );
    if !build {
        o.push_str("\n[Install]\nWantedBy=multi-user.target\n");
    }
    o
}
fn write_unit(d: &Deployment) -> Result<()> {
    if d.runtime == "static" {
        return Ok(());
    }
    let r = runtimes()?.into_iter().find(|r| r.name == d.runtime).context("unknown runtime")?;
    let u = uid(&d.name)?;
    let config: serde_json::Value = serde_json::from_slice(&std::fs::read(runtime_root(&r).join("config.json"))?)?;
    let mut env: std::collections::BTreeMap<String, String> = config["config"]["Env"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str()?.split_once('=').map(|(k, v)| (k.into(), v.into())))
        .collect();
    env.insert("HOME".into(), "/home/app".into());
    env.insert("PORT".into(), d.port.to_string());
    env.insert("HOST".into(), "0.0.0.0".into());
    env.extend(d.env.clone());
    util::write(&common::run_dir().join("apps").join(format!("deploy-{}.env", d.name)), unit::env_file(&env), 0o600)?;
    let h = home(&d.name).join("home");
    util::mkdir_for(&h, u, 0o750)?;
    for (n, own, default) in [("build", &d.build, &r.build), ("start", &d.start, &r.start)] {
        let f = h.join(format!(".nuvora-{n}"));
        util::write(&f, format!("set -e\n{}\n", if own.is_empty() { default } else { own }), 0o440)?;
        util::chown(&f, 0, u)?;
    }
    util::write(&Path::new(apps::UNITS).join(unit_name(&d.name)), render(d, &r, u, false), 0o644)?;
    util::write(&Path::new(apps::UNITS).join(format!("nuvora-build-{}.service", d.name)), render(d, &r, u, true), 0o644)
}
pub fn apply_all() -> Result<()> {
    let all = load();
    for d in &all {
        if let Err(e) = write_unit(d) {
            eprintln!("deployment {}: {e:#}", d.name);
        }
    }
    util::run("systemctl", &["daemon-reload"])?;
    for d in all.iter().filter(|d| d.runtime != "static") {
        let _ = util::run("systemctl", &["--no-block", "start", &unit_name(&d.name)]);
    }
    Ok(())
}

pub fn set(d: Deployment, zip: Option<String>, p: &mut Progress) -> Result<()> {
    check(&d)?;
    let h = home(&d.name);
    std::fs::create_dir_all(&h)?;
    let u = uid(&d.name)?;
    let (src, new) = (h.join("src"), h.join("src.new"));
    let _ = std::fs::remove_dir_all(&new);
    util::mkdir_for(&new, u, 0o755)?;
    let n = new.to_string_lossy().into_owned();
    // Fetching runs as the deployment's own user, never as root.
    let own = [format!("--reuid={u}"), format!("--regid={u}"), "--clear-groups".into(), "--no-new-privs".into(), "--".into(), "env".into(), "-i".into(), "PATH=/usr/bin:/bin".into(), "HOME=/tmp".into(), "GIT_TERMINAL_PROMPT=0".into()];
    let as_user = |args: &[&str]| util::run("setpriv", &[own.to_vec(), args.iter().map(|s| s.to_string()).collect()].concat());
    if let Some(z) = zip {
        let z = std::fs::canonicalize(&z)?;
        if !z.starts_with(common::state_dir().join("state/uploads")) {
            bail!("not an uploaded file");
        }
        p.say("Unpacking", None);
        let copy = h.join("upload.zip");
        std::fs::copy(&z, &copy)?;
        util::chown(&copy, u, u)?;
        let r = as_user(&["busybox", "unzip", "-q", "-o", &copy.to_string_lossy(), "-d", &n]);
        let _ = std::fs::remove_file(&copy);
        r?;
        // Most ZIP files hold one top folder. Use its contents.
        let e: Vec<_> = std::fs::read_dir(&new)?.flatten().collect();
        if e.len() == 1 && e[0].file_type()?.is_dir() {
            let inner = h.join("src.inner");
            let _ = std::fs::remove_dir_all(&inner);
            std::fs::rename(e[0].path(), &inner)?;
            std::fs::remove_dir_all(&new)?;
            std::fs::rename(&inner, &new)?;
        }
    } else if !d.git.is_empty() {
        p.say("Fetching the code", None);
        let mut a = vec!["git", "clone", "-q", "--depth", "1", "--recurse-submodules", "--shallow-submodules"];
        if !d.branch.is_empty() {
            a.extend(["--branch", &d.branch]);
        }
        a.extend(["--", &d.git, &n]);
        as_user(&a)?;
    } else if src.exists() {
        // Settings changed only; keep the current code.
        std::fs::remove_dir_all(&new)?;
        util::run("cp", &["-a", &src.to_string_lossy(), &n])?;
    } else {
        bail!("give a Git address or upload a ZIP file");
    }
    if d.runtime == "static" {
        // Caddy reads these files under its own account, and ZIP files can carry private modes.
        util::run("chmod", &["-R", "u+rwX,go+rX", &n])?;
    }
    let prev = h.join("src.previous");
    let _ = std::fs::remove_dir_all(&prev);
    if d.runtime == "static" {
        let served = if d.subdir.is_empty() { new.clone() } else { new.join(&d.subdir) };
        if !std::fs::canonicalize(&served).is_ok_and(|s| s.starts_with(&new) && s.is_dir()) {
            bail!("the folder {} is not in the code", d.subdir);
        }
        if common::proto::installed("caddy").is_none() {
            bail!("install Caddy first; it serves static sites");
        }
    } else {
        let r = runtimes()?.into_iter().find(|r| r.name == d.runtime).context("unknown runtime")?;
        ensure_runtime(&r, p)?;
    }
    if src.exists() {
        std::fs::rename(&src, &prev)?;
    }
    std::fs::rename(&new, &src)?;
    let was = load().into_iter().find(|x| x.name == d.name);
    let result = (|| {
        put(&d.name, Some(&d))?;
        write_unit(&d)?;
        util::run("systemctl", &["daemon-reload"])?;
        if d.runtime == "static" {
            return sites::apply();
        }
        p.say("Building", None);
        let since = format!("--since=@{}", std::time::UNIX_EPOCH.elapsed()?.as_secs());
        let b = format!("nuvora-build-{}.service", d.name);
        if util::run("systemctl", &["start", &b]).is_err() {
            bail!("the build failed:\n{}", util::run("journalctl", &["-q", "-o", "cat", "-n", "30", &since, "-u", &b])?.trim());
        }
        p.say("Starting", None);
        util::run("systemctl", &["restart", &unit_name(&d.name)])?;
        net::apply_firewall()?;
        for _ in 0..60 {
            if apps::answers(d.port, "") {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        bail!("nothing answered on port {}:\n{}", d.port, util::run("journalctl", &["-q", "-o", "cat", "-n", "20", &since, "-u", &unit_name(&d.name)])?.trim())
    })();
    if let Err(e) = result {
        // Put the last working version back.
        if prev.exists() {
            p.say("Going back to the previous version", None);
            let _ = std::fs::remove_dir_all(&src);
            std::fs::rename(&prev, &src)?;
            put(&d.name, was.as_ref())?;
            if let Some(o) = &was {
                write_unit(o)?;
                util::run("systemctl", &["daemon-reload"])?;
                if o.runtime != "static" {
                    util::run("systemctl", &["restart", &unit_name(&o.name)])?;
                }
            }
        }
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&prev);
    Ok(())
}
fn find(name: &str) -> Result<Deployment> {
    load().into_iter().find(|d| d.name == name).with_context(|| format!("no deployment called {name}"))
}
pub fn remove(name: &str) -> Result<()> {
    find(name)?;
    let _ = util::run("systemctl", &["stop", &unit_name(name)]);
    for u in [unit_name(name), format!("nuvora-build-{name}.service")] {
        let _ = std::fs::remove_file(Path::new(apps::UNITS).join(u));
    }
    put(name, None)?;
    std::fs::remove_dir_all(home(name))?;
    util::run("systemctl", &["daemon-reload"])?;
    sites::apply()?;
    net::apply_firewall()
}
pub fn action(name: &str, a: Action) -> Result<()> {
    if find(name)?.runtime == "static" {
        bail!("static sites are served by Caddy and have no process");
    }
    let verb = match a {
        Action::Start => "start",
        Action::Stop => "stop",
        Action::Restart => "restart",
    };
    util::run("systemctl", &[verb, &unit_name(name)]).map(drop)
}
