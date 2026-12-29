//! The owner's own apps: container images that nobody has checked. They run without Docker, under systemd
//! and `crun`. Root inside is an ordinary number outside, each app has a network of its own, and system calls
//! are limited to Moby's list for containers. Nothing from an image is trusted: neither links in its files nor names.
use crate::unit::{self, Place};
use crate::{Progress, apps, util};
use anyhow::{Context, Result, bail};
use common::manifest::{App, Image, Installed, Method, OWN, OWN_MOST, OWN_STEP, OWN_UID, Service, Setting, Tweak};
use common::proto::{Own, OwnPart, installed};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// Held while a new app looks for a free number.
static SLOTS: Mutex<()> = Mutex::new(());
/// Members of this group inside are members of `media` outside. Most images that ask for a group mean this one.
const MEDIA: u32 = 1000;
const SIZE: u32 = OWN_STEP;
/// Not one of them reaches further than the app's own users and network.
const CAPS: [&str; 10] = ["CAP_CHOWN", "CAP_DAC_OVERRIDE", "CAP_FOWNER", "CAP_FSETID", "CAP_KILL", "CAP_SETGID", "CAP_SETUID", "CAP_SETFCAP", "CAP_NET_BIND_SERVICE", "CAP_SYS_CHROOT"];
const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// Ports that this system uses itself.
const TAKEN: [u16; 9] = [5353, 8443, 8444, 8990, 10300, 10301, 10302, 11311, 8123];

fn label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !s.starts_with('-') && !s.ends_with('-')
}
fn plain(s: &str, most: usize) -> bool {
    s.len() <= most && !s.contains(|c: char| c.is_control())
}
/// `nginx`, `ghcr.io/user/app:1.2` or with a digest. Returned with the name of the registry.
pub fn reference(s: &str) -> Result<String> {
    let bad = || format!("{s:?} is not the name of an image, such as nginx:1.29 or ghcr.io/user/app:latest");
    if s.is_empty() || s.len() > 255 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b)) || s.contains("..") || s.contains("//") {
        bail!(bad());
    }
    let (name, digest) = s.split_once('@').map_or((s, None), |(n, d)| (n, Some(d)));
    if digest.is_some_and(|d| !d.strip_prefix("sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))) {
        bail!(bad());
    }
    let first = name.split('/').next().unwrap_or("");
    let host = name.contains('/') && (first.contains(['.', ':']) || first == "localhost");
    if host && first.split_once(':').is_some_and(|(h, p)| h.is_empty() || p.parse::<u16>().is_err()) {
        bail!(bad());
    }
    let path = if host { &name[first.len() + 1..] } else { name };
    let (path, tag) = path.split_once(':').map_or((path, None), |(p, t)| (p, Some(t)));
    if path.split('/').any(|p| p.is_empty() || !p.as_bytes()[0].is_ascii_alphanumeric() || p.bytes().any(|b| b.is_ascii_uppercase())) || tag.is_some_and(|t| t.is_empty() || t.contains('/') || t.len() > 128) {
        bail!(bad());
    }
    let full = if host { name.to_owned() } else if name.contains('/') { format!("docker.io/{name}") } else { format!("docker.io/library/{name}") };
    let full = if tag.is_some() || digest.is_some() { full } else { format!("{full}:latest") };
    Ok(digest.map_or(full.clone(), |d| format!("{full}@{d}")))
}

fn auth_file(id: &str) -> PathBuf {
    common::run_dir().join("apps").join(id).join("registry.json")
}
fn secret(id: &str) -> PathBuf {
    common::state_dir().join("secrets").join(id).join("registry")
}
/// Arguments for skopeo that sign in at the registry, if the owner gave a password.
pub fn auth(id: &str, reference: &str) -> Result<Vec<String>> {
    let f = secret(id);
    if !App::is_own(id) || !f.exists() {
        return Ok(vec![]);
    }
    let (host, pair) = crate::vault::read(&f)?.split_once(' ').map(|(h, p)| (h.to_owned(), p.to_owned())).context("the stored password is damaged")?;
    // A password never goes to another registry than the one it was given for.
    if reference.split('/').next() != Some(&host) {
        return Ok(vec![]);
    }
    let key = if host == "docker.io" { "https://index.docker.io/v1/".to_owned() } else { host };
    let to = auth_file(id);
    let mut auths = serde_json::Map::new();
    auths.insert(key, json!({ "auth": base64(pair.as_bytes()) }));
    util::write(&to, json!({ "auths": auths }).to_string(), 0o600)?;
    Ok(vec!["--authfile".into(), to.to_string_lossy().into_owned()])
}
fn base64(b: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { SET[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    o
}
fn raw(id: &str, reference: &str) -> Result<Vec<u8>> {
    let o = Command::new("skopeo")
        .args(["--insecure-policy", "--command-timeout", "60s", "inspect", "--raw"])
        .args(auth(id, reference)?)
        .arg(format!("docker://{reference}"))
        .stdin(std::process::Stdio::null())
        .output()?;
    if !o.status.success() {
        let e = String::from_utf8_lossy(&o.stderr);
        let why = ["unauthorized", "denied"].iter().any(|w| e.contains(w));
        bail!("{}", if why { format!("{reference}: the registry does not know this image, or it needs a user name and password") } else { format!("{reference}: {}", e.trim().rsplit("msg=").next().unwrap_or("").chars().take(300).collect::<String>()) });
    }
    Ok(o.stdout)
}
/// The digest that this name means now, and about how many MB the image takes unpacked.
fn resolve(id: &str, name: &str) -> Result<(String, u32)> {
    // A name with a digest and a tag is fine for people, but not for skopeo.
    let ask = match name.split_once('@') {
        Some((n, d)) => format!("{}@{d}", untagged(n)),
        None => name.to_owned(),
    };
    let b = raw(id, &ask)?;
    let (_, sum) = util::copy_hash(b.as_slice(), std::io::sink(), |_| {})?;
    let digest = format!("sha256:{sum}");
    let mut v: Value = serde_json::from_slice(&b)?;
    if let Some(all) = v["manifests"].as_array() {
        let mine = all.iter().find(|m| m["platform"]["os"] == "linux" && m["platform"]["architecture"] == apps::ARCH).with_context(|| {
            let has: BTreeSet<&str> = all.iter().filter_map(|m| m["platform"]["architecture"].as_str()).filter(|a| *a != "unknown").collect();
            format!("{name} is not made for this machine ({}). It exists for: {}", apps::ARCH, has.into_iter().collect::<Vec<_>>().join(", "))
        })?;
        let d = mine["digest"].as_str().context("the registry sent no digest")?.to_owned();
        v = serde_json::from_slice(&raw(id, &format!("{}@{d}", untagged(ask.split('@').next().unwrap_or(""))))?)?;
    }
    let packed: u64 = v["layers"].as_array().context("this image has a format that is too old")?.iter().filter_map(|l| l["size"].as_u64()).sum();
    Ok((digest, (packed * 5 / 2 / 1_048_576) as u32 + 1))
}
fn untagged(n: &str) -> &str {
    match n.rsplit_once(':') {
        Some((a, tag)) if !tag.contains('/') => a,
        _ => n,
    }
}

fn version(images: &[Image]) -> String {
    let mut all = String::new();
    for i in images {
        let _ = writeln!(all, "{} {}", i.name, i.digest);
    }
    let sum = util::copy_hash(all.as_bytes(), std::io::sink(), |_| {}).map(|r| r.1).unwrap_or_default();
    let tag = images.first().and_then(|i| i.reference.split('@').next()?.rsplit_once(':')).map(|(_, t)| t).filter(|t| !t.contains('/')).unwrap_or("image");
    format!("{}-{}", tag.chars().filter(|c| c.is_ascii_alphanumeric() || "._".contains(*c)).take(30).collect::<String>(), &sum[..8])
}
/// A folder inside the container. The places that a system needs itself stay as they are.
fn target(p: &str) -> Result<()> {
    let parts: Vec<&str> = p.split('/').skip(1).collect();
    if !p.starts_with('/') || !plain(p, 200) || p.contains([':', '\\']) || parts.iter().any(|x| x.is_empty() || *x == "." || *x == "..") {
        bail!("{p:?} is not a folder inside a container, such as /config");
    }
    if ["proc", "sys", "dev", "run"].contains(&parts[0]) && !(parts[0] == "run" && parts.len() > 1 && parts[1] != "systemd") || ["/etc", "/bin", "/sbin", "/lib", "/lib64", "/usr", "/etc/hosts", "/etc/resolv.conf"].contains(&p) {
        bail!("the folder {p} belongs to the system inside the container");
    }
    Ok(())
}
fn shown(part: &OwnPart, many: bool, key: &str) -> String {
    if many { format!("{}: {key}", part.name) } else { key.to_owned() }
}
fn used_by(port: u16, id: &str) -> Option<String> {
    if TAKEN.contains(&port) {
        return Some("this system".into());
    }
    if crate::sites::ports().contains(&port) {
        return Some("a site".into());
    }
    if let Some(d) = crate::deploy::load().into_iter().find(|d| d.port == port) {
        return Some(d.name);
    }
    let other = |a: &App| a.id != id && (a.port == Some(port) || a.tcp.contains(&port) || a.udp.contains(&port));
    apps::all_installed().into_iter().map(|(a, _)| a).chain(App::load_own()).find(other).map(|a| a.name)
}
/// For apps of the catalogue: an own app may already have their port.
pub fn port_free(app: &App) -> Result<()> {
    for o in App::load_own().iter().filter(|o| o.id != app.id) {
        if let Some(p) = app.port.iter().chain(&app.tcp).chain(&app.udp).find(|p| o.tcp.contains(p) || o.udp.contains(p) || o.port == Some(**p)) {
            bail!("port {p} is already used by {}", o.name);
        }
    }
    Ok(())
}

/// The description of an app, without the values of its variables. `digest` names the image of each part.
fn manifest(o: &Own, uid: u32, mut digest: impl FnMut(&str) -> Result<(String, u32)>) -> Result<App> {
    if !o.id.strip_prefix(OWN).is_some_and(label) {
        bail!("a name needs letters or digits");
    }
    if o.name.trim().is_empty() || !plain(&o.name, 60) || !plain(&o.summary, 240) {
        bail!("Give the app a name of up to 60 characters.");
    }
    if o.parts.is_empty() || o.parts.len() > 12 {
        bail!("An app has 1 to 12 containers.");
    }
    if o.ports.len() > 32 {
        bail!("An app can open up to 32 ports.");
    }
    let mut hosts = BTreeSet::new();
    for m in &o.ports {
        if m.host < 1024 || m.to == 0 {
            bail!("Port {} cannot be used: choose 1024 to 65535 on this machine", m.host);
        }
        if !hosts.insert((m.host, m.udp)) {
            bail!("port {} is listed twice", m.host);
        }
        if let Some(who) = used_by(m.host, &o.id) {
            bail!("port {} is already used by {who}", m.host);
        }
    }
    if o.port != 0 && !o.ports.iter().any(|m| m.host == o.port && !m.udp) {
        bail!("the port of the web page has to be one of the TCP ports");
    }
    let many = o.parts.len() > 1;
    let (mut image, mut service, mut setting) = (vec![], vec![], vec![]);
    let (mut names, mut disk) = (BTreeSet::new(), 0u32);
    for p in &o.parts {
        if !label(&p.name) || !names.insert(&p.name) {
            bail!("{:?}: each container needs a name of its own with lower-case letters, digits and hyphens", p.name);
        }
        let name = reference(&p.image)?;
        let (d, mb) = digest(&name)?;
        disk = disk.saturating_add(mb);
        image.push(Image { name: p.name.clone(), reference: name, digest: d });
        let total = common::memory::total_mb();
        if p.memory_mb != 0 && !(32..=total).contains(&p.memory_mb) {
            bail!("{}: the memory limit has to be between 32 and {total} MB", p.name);
        }
        for a in p.command.iter().chain(&p.args) {
            if a.contains('\0') || a.len() > 8192 {
                bail!("{}: this command cannot be used", p.name);
            }
        }
        if p.command.len() + p.args.len() > 128 || p.env.len() > 128 || p.folders.len() > 32 {
            bail!("{}: too many arguments, variables or folders", p.name);
        }
        if !p.workdir.is_empty() && (!p.workdir.starts_with('/') || !plain(&p.workdir, 200)) {
            bail!("{}: the working folder has to start with /", p.name);
        }
        if !plain(&p.user, 70) || p.user.contains([' ', '/']) {
            bail!("{}: that is not a user", p.name);
        }
        let mut env = BTreeMap::new();
        for k in p.env.keys() {
            if k.is_empty() || k.len() > 128 || k.starts_with(|c: char| c.is_ascii_digit()) || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                bail!("{k:?} is not a usable variable name");
            }
            let key = format!("{}.{k}", p.name);
            env.insert(k.clone(), format!("{{{{set.{key}}}}}"));
            setting.push(Setting { key, label: shown(p, many, k), secret: crate::config::confidential(k), ..Default::default() });
        }
        let mut binds: Vec<[String; 2]> = vec![];
        for f in &p.folders {
            target(&f.path)?;
            if binds.iter().any(|b| b[1] == f.path) {
                bail!("{}: {} is listed twice", p.name, f.path);
            }
            let from = if f.media {
                if f.name.split('/').any(|x| x.starts_with('.')) || !plain(&f.name, 200) || f.name.starts_with('/') {
                    bail!("{:?} is not a folder of the media library", f.name);
                }
                if f.name.is_empty() { "@media".into() } else { format!("@media/{}", f.name) }
            } else {
                if !util::name_ok(&f.name) {
                    bail!("{:?}: a folder name uses letters, digits, hyphens and underscores", f.name);
                }
                f.name.clone()
            };
            binds.push([from, f.path.clone()]);
        }
        service.push(Service {
            name: p.name.clone(), image: p.name.clone(), command: p.command.clone(), args: p.args.clone(), user: p.user.clone(), env, binds,
            workdir: p.workdir.clone(), memory_mb: if p.memory_mb == 0 { total.min(1024) } else { p.memory_mb }, after: p.after.clone(), ..Default::default()
        });
    }
    if let Some(a) = o.parts.iter().flat_map(|p| p.after.iter().map(move |a| (a, &p.name))).find(|(a, me)| !names.contains(a) || a == me) {
        bail!("{} waits for {}, which is not in this app", a.1, a.0);
    }
    let tcp = |udp: bool| o.ports.iter().filter(|m| m.udp == udp && (udp || m.host != o.port)).map(|m| m.host).collect::<Vec<_>>();
    let busy = service.iter().map(|s| s.memory_mb).sum::<u32>();
    let media = service.iter().any(|s| s.binds.iter().any(|b| b[0].starts_with("@media")));
    let app = App {
        id: o.id.clone(), name: o.name.trim().into(), category: "Your own".into(), summary: o.summary.trim().into(), method: Method::Container, licence: String::new(), website: String::new(),
        version: version(&image), uid: Some(uid), port: (o.port != 0).then_some(o.port), path: String::new(), gate: String::new(), local: false, tcp: tcp(false), udp: tcp(true), map: o.ports.clone(),
        ram_mb: [0, busy], disk_mb: disk, groups: if media { vec!["media".into()] } else { vec![] }, secrets: vec![], notice: String::new(), accept: String::new(), login: None, setting, image, archive: vec![],
        service, units: vec![], wait: 180, health: String::new(), backup_exclude: vec![],
    };
    // What is written has to be readable, and pass the same checks.
    App::parse(&toml::to_string(&app)?)
}
fn store(app: &App) -> Result<()> {
    let f = App::catalogue_file(&app.id);
    util::write(&f, toml::to_string(app)?, 0o640)?;
    util::share_with_core(&format!("own/{}.toml", app.id))
}
fn free_slot() -> Result<u32> {
    // Also those that were removed and left their data.
    let used: BTreeSet<u32> = App::load_own().iter().map(App::slot).chain(apps::all_installed().iter().filter(|(a, _)| a.method == Method::Container).map(|(a, _)| a.slot())).collect();
    Ok(OWN_UID + OWN_STEP * (0..OWN_MOST).find(|n| !used.contains(n)).context("there can be 64 apps of your own")?)
}

pub fn set(o: Own, new: bool, p: &mut Progress) -> Result<Value> {
    let file = App::catalogue_file(&o.id);
    if !o.id.strip_prefix(OWN).is_some_and(label) {
        bail!("a name needs letters or digits");
    }
    let old = App::load(&o.id).ok();
    if new && (old.is_some() || file.exists()) {
        bail!("there is already an app called {}", old.map_or(o.id.clone(), |a| a.name));
    }
    if !new && old.is_none() {
        bail!("there is no such app");
    }
    if !o.registry_password.is_empty() || !o.registry_user.is_empty() {
        let host = reference(&o.parts.first().context("no container")?.image)?.split('/').next().unwrap_or("").to_owned();
        if o.registry_user.is_empty() || o.registry_password.is_empty() || o.registry_user.contains([':', ' ']) || !plain(&o.registry_user, 128) || !plain(&o.registry_password, 4096) {
            bail!("the registry needs a user name and a password");
        }
        let f = secret(&o.id);
        std::fs::create_dir_all(f.parent().unwrap())?;
        util::chmod(f.parent().unwrap(), 0o700)?;
        crate::vault::write(&f, &format!("{host} {}:{}", o.registry_user, o.registry_password))?;
    }
    let many = o.parts.len() > 1;
    let mut values = BTreeMap::new();
    for part in &o.parts {
        for (k, v) in &part.env {
            if v.contains('\0') || v.len() > 32_768 {
                bail!("{}: this value cannot be used", shown(part, many, k));
            }
            values.insert(format!("{}.{k}", part.name), v.clone());
        }
    }
    p.say("Looking for the images", None);
    let known: BTreeMap<String, (String, u32)> = old.iter().flat_map(|a| a.image.iter().map(|i| (i.reference.clone(), (i.digest.clone(), a.disk_mb / a.image.len() as u32)))).collect();
    let app = {
        let _one = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        let uid = match &old {
            Some(a) => a.uid.unwrap_or(OWN_UID),
            None => free_slot()?,
        };
        // An image stays the one that runs until the owner asks for a newer one.
        let app = manifest(&o, uid, |name| known.get(name).cloned().map_or_else(|| resolve(&o.id, name), Ok))?;
        store(&app)?;
        app
    };
    let Some(mut inst) = installed(&o.id) else { return apps::install(&o.id, values, p) };
    // The dashboard never got the stored secrets. An empty one means: keep it.
    for (k, v) in &mut values {
        if v.is_empty() && app.setting.iter().any(|s| s.secret && &s.key == k) {
            *v = inst.settings.get(k).cloned().unwrap_or_default();
        }
    }
    let was = App::load_installed(&o.id, &inst)?;
    let before = inst.clone();
    inst.settings = apps::hide(&app, values)?;
    inst.tweaks.retain(|s, _| app.service.iter().any(|x| &x.name == s));
    let (run, same) = (inst.enabled, inst.version == app.version);
    let r = if same {
        apps::stop(&was)?;
        apps::drop_units(&was);
        apps::save(&o.id, &inst)?;
        apps::keep_manifest(&app)?;
        p.say("Starting", Some(95));
        apps::switch(&app, &inst, run).map(|_| json!({ "version": app.version, "changed": true }))
    } else {
        apps::update_from(&was, before.clone(), inst, run, p)
    };
    if r.is_err() {
        // What worked before comes back, also in the form.
        store(old.as_ref().unwrap_or(&was))?;
        if same {
            p.say("The change did not work; going back", None);
            apps::stop(&app)?;
            apps::drop_units(&app);
            apps::save(&o.id, &before)?;
            apps::keep_manifest(&was)?;
            apps::switch(&was, &before, run)?;
        }
    }
    r
}
/// Look for newer images. The app itself is changed by an update, as with every other app.
pub fn check(id: &str) -> Result<Value> {
    let mut app = App::load(id)?;
    if app.method != Method::Container {
        bail!("{} is not one of your own apps", app.name);
    }
    let mut disk = 0;
    for i in &mut app.image {
        let (digest, mb) = resolve(id, &i.reference)?;
        i.digest = digest;
        disk += mb;
    }
    let v = version(&app.image);
    let newer = v != app.version;
    if newer {
        (app.version, app.disk_mb) = (v, disk);
        store(&app)?;
    }
    Ok(json!({ "newer": installed(id).is_some_and(|i| i.version != app.version) }))
}
/// Forget an app that is not installed any more.
pub fn forget(id: &str) -> Result<()> {
    match std::fs::remove_file(App::catalogue_file(id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
/// The description out of a backup, for a machine that does not have this app. Numbers of users can be
/// taken here, so it gets free ones; `renumber` changes the files to match.
pub fn adopt(id: &str, text: &str) -> Result<()> {
    if App::catalogue_file(id).exists() {
        return Ok(());
    }
    let mut app = App::parse(text)?;
    if app.id != id {
        bail!("this backup belongs to {}", app.name);
    }
    for m in &app.map {
        if let Some(who) = used_by(m.host, id) {
            bail!("port {} is already used by {who}", m.host);
        }
    }
    let _one = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    app.uid = Some(free_slot()?);
    store(&app)
}
/// Move all files below `dir` from any range of own apps to this one.
pub fn renumber(dir: &Path, uid: u32) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let m = dir.symlink_metadata()?;
    let to = |n: u32| if (OWN_UID..OWN_UID + OWN_STEP * OWN_MOST).contains(&n) { uid + (n - OWN_UID) % OWN_STEP } else { n };
    let (u, g) = (to(m.uid()), to(m.gid()));
    if (u, g) != (m.uid(), m.gid()) {
        util::chown(dir, u, g)?;
        if !m.file_type().is_symlink() {
            // Changing the owner takes these away.
            util::chmod(dir, m.mode() & 0o7777)?;
        }
    }
    if m.is_dir() {
        for e in std::fs::read_dir(dir)? {
            renumber(&e?.path(), uid)?;
        }
    }
    Ok(())
}

/// A path below `root` that does not leave it through a link.
fn inside(root: &Path, path: &str) -> Option<PathBuf> {
    let mut p = root.to_owned();
    for part in path.split('/').filter(|x| !x.is_empty()) {
        p.push(part);
        if part == ".." || p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
    }
    Some(p)
}
/// Name lookups inside use the servers of this machine.
pub fn finish(root: &Path) -> Result<()> {
    let etc = inside(root, "etc").context("the image has a link in place of /etc")?;
    std::fs::create_dir_all(&etc)?;
    let f = etc.join("resolv.conf");
    if f.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
        std::fs::remove_file(&f)?;
    }
    std::os::unix::fs::symlink("/run/systemd/resolve/resolv.conf", &f).context("the image has a folder in place of /etc/resolv.conf")
}
fn ids(root: &Path, who: &str) -> Result<(u32, u32, String)> {
    let read = |f: &str| inside(root, f).filter(|p| p.is_file()).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let (passwd, group) = (read("etc/passwd"), read("etc/group"));
    let (u, g) = who.split_once(':').map_or((who, ""), |(u, g)| (u, g));
    let u = if u.is_empty() { "0" } else { u };
    let line = passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|l| l.len() > 5 && (l[0] == u || l[2] == u));
    let uid = match u.parse() {
        Ok(n) => n,
        Err(_) => line.as_ref().and_then(|l| l[2].parse().ok()).with_context(|| format!("the image has no user {u}"))?,
    };
    let gid = match (g, g.parse()) {
        ("", _) => line.as_ref().and_then(|l| l[3].parse().ok()).unwrap_or(0),
        (_, Ok(n)) => n,
        (g, _) => group.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|l| l.len() > 2 && l[0] == g).and_then(|l| l[2].parse().ok()).with_context(|| format!("the image has no group {g}"))?,
    };
    if uid >= SIZE || gid >= SIZE {
        bail!("the image wants a user number above {}", SIZE - 1);
    }
    Ok((uid, gid, line.map(|l| l[5].to_owned()).filter(|h| h.starts_with('/')).unwrap_or_else(|| "/".into())))
}
fn space(app: &App) -> String {
    format!("nvo{}", app.slot())
}
fn net_unit(app: &App) -> String {
    format!("nuvora-app-{}-net.service", app.id)
}
/// Everything besides the containers: the network, and a small program for each TCP port.
pub fn extra(app: &App) -> Vec<String> {
    if app.method != Method::Container {
        return vec![];
    }
    let ports = app.map.iter().filter(|m| !m.udp).flat_map(|m| ["socket", "service"].map(|k| format!("nuvora-app-{}-port-{}.{k}", app.id, m.host)));
    std::iter::once(net_unit(app)).chain(ports).collect()
}
/// Addresses of the two ends of an app's cable.
pub fn addresses(slot: u32) -> (String, String) {
    (format!("10.213.{slot}.1"), format!("10.213.{slot}.2"))
}

/// Folders, `config.json` for each container, and all units.
pub fn write_units(app: &App, inst: &Installed, place: &Place, vars: &BTreeMap<String, String>, must: impl Fn(&Service) -> String) -> Result<()> {
    let base = app.uid.context("no users")?;
    std::fs::create_dir_all(&place.run)?;
    util::chmod(&place.run, 0o711)?;
    let hosts: String = format!("127.0.0.1 localhost {}\n::1 localhost\n", app.service.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" "));
    util::write(&place.run.join("hosts"), hosts, 0o644)?;
    let (ns, dir) = (space(app), Path::new(apps::UNITS));
    let (here, there) = addresses(app.slot());
    let net = format!(
        "# Generated by NuvoraOS\n[Unit]\nDescription={name} (network)\nPartOf={target}\nAfter=network.target nftables.service\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\n\
         ExecStartPre=-/usr/sbin/ip netns del {ns}\nExecStartPre=-/usr/sbin/ip link del {ns}\nExecStart=/usr/sbin/ip netns add {ns}\nExecStart=/usr/sbin/ip link add {ns} type veth peer name eth0 netns {ns}\n\
         ExecStart=/usr/sbin/ip address add {here}/30 dev {ns}\nExecStart=/usr/sbin/ip link set {ns} up\nExecStart=/usr/sbin/ip -n {ns} link set lo up\nExecStart=/usr/sbin/ip -n {ns} address add {there}/30 dev eth0\n\
         ExecStart=/usr/sbin/ip -n {ns} link set eth0 up\nExecStart=/usr/sbin/ip -n {ns} route add default via {here}\n\
         ExecStart=/usr/sbin/ip netns exec {ns} /usr/sbin/sysctl -qw net.ipv4.ip_unprivileged_port_start=0 \"net.ipv4.ping_group_range=0 2147483647\"\n\
         ExecStop=/usr/sbin/ip netns del {ns}\n",
        name = title(app), target = app.target(),
    );
    util::write(&dir.join(net_unit(app)), net, 0o644)?;
    for m in app.map.iter().filter(|m| !m.udp) {
        let name = format!("nuvora-app-{}-port-{}", app.id, m.host);
        util::write(&dir.join(format!("{name}.socket")), format!("# Generated by NuvoraOS\n[Unit]\nDescription={} (port {})\nPartOf={}\n\n[Socket]\nListenStream={}\nNoDelay=yes\n", title(app), m.host, app.target(), m.host), 0o644)?;
        util::write(
            &dir.join(format!("{name}.service")),
            format!(
                "# Generated by NuvoraOS\n[Unit]\nDescription={} (port {} to {})\nPartOf={}\nRequires={net}\nAfter={net}\n\n[Service]\nExecStart=/usr/lib/systemd/systemd-socket-proxyd 127.0.0.1:{}\nNetworkNamespacePath=/run/netns/{ns}\n\
                 DynamicUser=yes\nSlice=nuvora-apps.slice\nMemoryMax=64M\nNoNewPrivileges=yes\nProtectHome=yes\nPrivateDevices=yes\nCapabilityBoundingSet=\nRestrictAddressFamilies=AF_UNIX AF_INET AF_INET6\nSystemCallFilter=@system-service\n",
                title(app), m.host, m.to, app.target(), m.to, net = net_unit(app),
            ),
            0o644,
        )?;
    }
    for s in &app.service {
        let bundle = place.run.join(&s.name);
        let c = config(app, s, place, vars, inst.tweaks.get(&s.name)).with_context(|| s.name.clone())?;
        std::fs::create_dir_all(&bundle)?;
        util::chmod(&bundle, 0o700)?;
        // Holds the values of all variables.
        util::write(&bundle.join("config.json"), serde_json::to_vec(&c.0)?, 0o600)?;
        for [from, to] in &s.binds {
            seed(&unit::source(place, from), from, &place.release.join(&s.image).join("rootfs"), to, base)?;
        }
        util::write(&dir.join(app.unit(&s.name)), container(app, s, place, &c.1, inst.tweaks.get(&s.name)).replacen("[Unit]\n", &format!("[Unit]\n{}", must(s)), 1), 0o644)?;
    }
    Ok(())
}
/// Names come from people, and a unit file is read line by line.
fn title(app: &App) -> String {
    app.name.replace('%', "%%").replace('\\', "")
}
fn container(app: &App, s: &Service, place: &Place, signal: &str, tweak: Option<&Tweak>) -> String {
    let id = format!("{}-{}", app.id, s.name);
    let net = net_unit(app);
    let mut o = format!(
        "# Generated by NuvoraOS\n[Unit]\nDescription={name} ({svc})\nPartOf={target}\nRequiresMountsFor={data}\nRequires={net}\nAfter={net} network-online.target nss-lookup.target\nWants=network-online.target\nStartLimitIntervalSec=300\nStartLimitBurst=12\n",
        name = title(app), svc = s.name, target = app.target(), data = place.data.display(),
    );
    for a in &s.after {
        let u = app.unit(a);
        let _ = writeln!(o, "After={u}\nWants={u}");
    }
    let crun = "/usr/bin/crun --root /run/nuvora-crun";
    // Programs open /dev/stderr again, which works with a pipe and not with the journal's socket.
    // crun waits for all of its children and adopts orphans, so the two readers must have left before it starts:
    // each runs one level deeper, and `wait` ends when the level between is gone.
    let _ = write!(
        o,
        "\n[Service]\nType=exec\nRestart=always\nRestartSec=5\nTimeoutStopSec=30\nKillMode=mixed\nSlice=nuvora-apps.slice\nMemoryHigh={high}M\nMemoryMax={max}M\nTasksMax=2048\nOOMPolicy=stop\nDevicePolicy=closed\nDeviceAllow=char-pts rw\n\
         ExecStartPre=-{crun} delete -f {id}\nExecStart=/bin/bash -c 'exec > >( (exec cat <&3 &) 3<&0 ); wait $$!; exec 2> >( (exec cat <&3 >&2 &) 3<&0 ); wait $$!; exec {crun} --cgroup-manager=disabled run --bundle {bundle} {id}'\nExecStop=-{crun} kill {id} {signal}\nExecStopPost=-{crun} delete -f {id}\n",
        high = s.memory_mb * 9 / 10, max = s.memory_mb, bundle = place.run.join(&s.name).display(),
    );
    if let Some(t) = tweak {
        unit::limits(&mut o, t);
    }
    o
}
/// As with Docker, a new folder starts with what the image has in that place.
fn seed(to: &Path, from: &str, root: &Path, path: &str, base: u32) -> Result<()> {
    if from.starts_with("@media") || to.exists() {
        return Ok(());
    }
    let part = to.with_extension("new");
    let _ = std::fs::remove_dir_all(&part);
    util::mkdir_for(&part, base, 0o755)?;
    if let Some(has) = inside(root, path).filter(|p| p.is_dir()) {
        util::run("cp", &["-a", "--reflink=auto", &format!("{}/.", has.display()), &part.to_string_lossy()])?;
    }
    Ok(std::fs::rename(&part, to)?)
}
/// `config.json` as crun reads it, and the signal that asks the program to end.
fn config(app: &App, s: &Service, place: &Place, vars: &BTreeMap<String, String>, tweak: Option<&Tweak>) -> Result<(Value, String)> {
    let base = app.uid.context("no users")?;
    let release = place.release.join(&s.image);
    let image: Value = serde_json::from_slice(&std::fs::read(release.join("config.json"))?)?;
    let image = &image["config"];
    let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect::<Vec<_>>();
    let args = match (s.command.is_empty(), s.args.is_empty()) {
        (true, true) => [words(&image["Entrypoint"]), words(&image["Cmd"])].concat(),
        (true, false) => [words(&image["Entrypoint"]), s.args.clone()].concat(),
        _ => [s.command.clone(), s.args.clone()].concat(),
    };
    if args.first().is_none_or(String::is_empty) {
        bail!("the image does not say what to start, so give a command");
    }
    let root = release.join("rootfs");
    let who = if s.user.is_empty() { image["User"].as_str().unwrap_or("") } else { &s.user };
    let (uid, gid, home) = ids(&root, who)?;
    let mut env: BTreeMap<String, String> = [("PATH".into(), PATH.into()), ("HOME".into(), home), ("HOSTNAME".into(), s.name.clone()), ("TZ".into(), vars.get("tz").cloned().unwrap_or_else(|| "UTC".into()))].into();
    env.extend(words(&image["Env"]).iter().filter_map(|e| e.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())));
    for (k, v) in &s.env {
        env.insert(k.clone(), unit::template(v, vars)?);
    }
    env.extend(tweak.map(|t| t.env.clone()).unwrap_or_default());
    let cwd = if s.workdir.is_empty() { image["WorkingDir"].as_str().filter(|w| w.starts_with('/')).unwrap_or("/") } else { &s.workdir };
    let media = s.binds.iter().any(|b| b[0].starts_with("@media")).then(|| util::gid("media")).flatten();
    let gids = match media {
        Some(m) => json!([{ "containerID": 0, "hostID": base, "size": MEDIA }, { "containerID": MEDIA, "hostID": m, "size": 1 }, { "containerID": MEDIA + 1, "hostID": base + MEDIA + 1, "size": SIZE - MEDIA - 1 }]),
        None => json!([{ "containerID": 0, "hostID": base, "size": SIZE }]),
    };
    let quiet = ["nosuid", "noexec", "nodev"];
    let mut mounts = vec![
        json!({ "destination": "/proc", "type": "proc", "source": "proc", "options": quiet }),
        json!({ "destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "strictatime", "mode=755", "size=65536k"] }),
        json!({ "destination": "/dev/pts", "type": "devpts", "source": "devpts", "options": ["nosuid", "noexec", "newinstance", "ptmxmode=0666", "mode=0620"] }),
        json!({ "destination": "/dev/shm", "type": "tmpfs", "source": "shm", "options": ["nosuid", "noexec", "nodev", "mode=1777", "size=262144k"] }),
        json!({ "destination": "/dev/mqueue", "type": "mqueue", "source": "mqueue", "options": quiet }),
        json!({ "destination": "/sys", "type": "sysfs", "source": "sysfs", "options": ["nosuid", "noexec", "nodev", "ro"] }),
        json!({ "destination": "/etc/hosts", "type": "bind", "source": place.run.join("hosts"), "options": ["bind", "ro", "nosuid", "nodev", "noexec"] }),
        json!({ "destination": "/run/systemd/resolve", "type": "bind", "source": "/run/systemd/resolve", "options": ["bind", "ro", "nosuid", "nodev", "noexec"] }),
    ];
    for [from, to] in &s.binds {
        mounts.push(json!({ "destination": to, "type": "bind", "source": unit::source(place, from), "options": ["rbind", "rw", "nosuid", "nodev"] }));
    }
    let list = std::fs::read(common::share_dir().join("seccomp.json")).context("the list of allowed system calls is missing")?;
    let namespaces: Vec<Value> = ["pid", "ipc", "uts", "mount", "user", "cgroup"].iter().map(|t| json!({ "type": t })).chain([json!({ "type": "network", "path": format!("/run/netns/{}", space(app)) })]).collect();
    let c = json!({
        "ociVersion": "1.0.2",
        "process": {
            "terminal": false, "cwd": cwd, "args": args, "env": env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(), "noNewPrivileges": true,
            "user": { "uid": uid, "gid": gid, "umask": if media.is_some() { 0o002 } else { 0o022 }, "additionalGids": if media.is_some() { vec![MEDIA] } else { vec![] } },
            // Only root inside has them, and only over things that belong to this app.
            "capabilities": { "bounding": CAPS, "permitted": if uid == 0 { &CAPS[..] } else { &[] }, "effective": if uid == 0 { &CAPS[..] } else { &[] } },
            "rlimits": [{ "type": "RLIMIT_NOFILE", "soft": 65536, "hard": 65536 }],
        },
        "root": { "path": root, "readonly": false }, "hostname": s.name, "mounts": mounts,
        "linux": {
            "uidMappings": [{ "containerID": 0, "hostID": base, "size": SIZE }], "gidMappings": gids, "namespaces": namespaces, "seccomp": serde_json::from_slice::<Value>(&list)?,
            "maskedPaths": ["/proc/acpi", "/proc/asound", "/proc/interrupts", "/proc/kcore", "/proc/keys", "/proc/latency_stats", "/proc/sched_debug", "/proc/scsi", "/proc/timer_list", "/proc/timer_stats", "/sys/devices/virtual/powercap", "/sys/firmware", "/sys/kernel/debug", "/sys/class/net", "/sys/devices/virtual/net"],
            "readonlyPaths": ["/proc/bus", "/proc/fs", "/proc/irq", "/proc/sys", "/proc/sysrq-trigger"],
        },
    });
    let signal = image["StopSignal"].as_str().filter(|x| x.len() <= 12 && x.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("SIGTERM").to_owned();
    Ok((c, signal))
}
/// For the firewall: UDP goes straight to the container.
pub fn udp(list: &[(App, Installed)]) -> Vec<(u16, String, u16)> {
    list.iter().filter(|(a, i)| a.method == Method::Container && i.enabled).flat_map(|(a, _)| a.map.iter().filter(|m| m.udp).map(|m| (m.host, addresses(a.slot()).1, m.to))).collect()
}
/// The numbers that users inside get outside, for unpacking.
pub fn maps(app: &App) -> [String; 4] {
    let m = format!("0:{}:{SIZE}", app.uid.unwrap_or(OWN_UID));
    ["--uid-map".into(), m.clone(), "--gid-map".into(), m]
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::manifest::Map;
    fn sample() -> Own {
        let part = |name: &str, image: &str| OwnPart { name: name.into(), image: image.into(), ..Default::default() };
        let mut web = part("web", "ghcr.io/me/app:2");
        web.env = [("DB_PASSWORD".into(), "x".into()), ("MODE".into(), "y".into())].into();
        web.folders = vec![common::proto::OwnFolder { name: "config".into(), path: "/config".into(), media: false }, common::proto::OwnFolder { name: "Music".into(), path: "/music".into(), media: true }];
        web.after = vec!["db".into()];
        Own { id: "own-test".into(), name: "Test 50%".into(), port: 18080, ports: vec![Map { host: 18080, to: 80, udp: false }, Map { host: 18081, to: 53, udp: true }], parts: vec![web, part("db", "postgres")], ..Default::default() }
    }
    fn make(o: &Own) -> Result<App> {
        manifest(o, OWN_UID + OWN_STEP, |_| Ok((format!("sha256:{}", "a".repeat(64)), 10)))
    }
    #[test]
    fn names_of_images() {
        assert_eq!(reference("nginx").unwrap(), "docker.io/library/nginx:latest");
        assert_eq!(reference("me/app:1").unwrap(), "docker.io/me/app:1");
        assert_eq!(reference("nas.local:5000/app").unwrap(), "nas.local:5000/app:latest");
        assert_eq!(reference(&format!("a/b@sha256:{}", "0".repeat(64))).unwrap(), format!("docker.io/a/b@sha256:{}", "0".repeat(64)));
        for bad in ["", "-x", "a b", "../x", "a//b", "a@sha256:12", "oci:/etc", "a:", "UP/x", "docker://x", "a/-b", "$(id)"] {
            assert!(reference(bad).is_err(), "{bad}");
        }
        assert_eq!((untagged("nas:5000/app"), untagged("nas:5000/app:1")), ("nas:5000/app", "nas:5000/app"));
    }
    #[test]
    fn an_app_from_what_the_owner_wrote() {
        let a = make(&sample()).unwrap();
        assert_eq!((a.port, a.udp.as_slice(), a.slot()), (Some(18080), &[18081][..], 1));
        let s = |k: &str| a.setting.iter().find(|s| s.key == k).unwrap().secret;
        assert!(s("web.DB_PASSWORD") && !s("web.MODE"));
        assert_eq!(a.service[0].binds, [["config".to_owned(), "/config".to_owned()], ["@media/Music".into(), "/music".into()]]);
        assert_eq!(a.version, make(&sample()).unwrap().version);
        assert!(!toml::to_string(&a).unwrap().contains("\"x\""), "values do not belong in the description");
    }
    #[test]
    fn what_is_refused() {
        type Change = fn(&mut Own);
        let bad: [(&str, Change); 15] = [
            ("a folder of the system", |o| o.parts[0].folders[0].path = "/proc/x".into()),
            ("the passwords of the container", |o| o.parts[0].folders[0].path = "/etc".into()),
            ("a way out", |o| o.parts[0].folders[0].path = "/a/../../b".into()),
            ("an absolute folder here", |o| o.parts[0].folders[0].name = "/etc".into()),
            ("a way out of the media library", |o| o.parts[0].folders[1].name = "../secrets".into()),
            ("a port of the system", |o| o.ports[1].host = 443),
            ("the dashboard's port", |o| o.ports[1].host = 8443),
            ("the same port twice", |o| o.ports[1] = o.ports[0].clone()),
            ("a page without a port", |o| o.port = 1999),
            ("two containers with one name", |o| o.parts[1].name = "web".into()),
            ("a name that is a path", |o| o.parts[1].name = "../x".into()),
            ("another id", |o| o.id = "jellyfin".into()),
            ("a line break in the name", |o| o.name = "x\nExecStart=/bin/sh".into()),
            ("a variable that is none", |o| { o.parts[0].env.insert("A B".into(), String::new()); }),
            ("waiting for nobody", |o| o.parts[0].after = vec!["nobody".into()]),
        ];
        for (what, change) in bad {
            let mut o = sample();
            change(&mut o);
            assert!(make(&o).is_err(), "{what} was accepted");
        }
    }
    #[test]
    fn a_container_gets_no_rights_outside() {
        let (a, d) = (make(&sample()).unwrap(), tempfile::tempdir().unwrap());
        let place = Place { data: d.path().join("data"), release: d.path().join("r"), media: d.path().join("media"), run: d.path().join("run") };
        let root = place.release.join("web/rootfs");
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/passwd"), "root:x:0:0::/root:/bin/sh\napp:x:70:71::/home/app:/bin/sh\n").unwrap();
        std::fs::write(place.release.join("web/config.json"), r#"{"config":{"Entrypoint":["/start"],"Cmd":["now"],"User":"app","StopSignal":"SIGQUIT","Env":["A=1"]}}"#).unwrap();
        let vars = [("set.web.DB_PASSWORD".to_owned(), "p$\n\"".to_owned()), ("set.web.MODE".into(), "m".into())].into();
        // The list of system calls is part of the image. Tests read it from the source.
        let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rootfs/usr/share/nuvora/seccomp.json");
        let seccomp: Value = serde_json::from_slice(&std::fs::read(list).unwrap()).unwrap();
        let allowed: Vec<&str> = seccomp["syscalls"].as_array().unwrap().iter().filter(|s| s["action"] == "SCMP_ACT_ALLOW" && s["args"].is_null()).flat_map(|s| s["names"].as_array().unwrap()).filter_map(Value::as_str).collect();
        assert!(allowed.contains(&"read") && seccomp["defaultAction"] == "SCMP_ACT_ERRNO");
        for no in ["mount", "unshare", "setns", "bpf", "keyctl", "init_module", "kexec_load", "open_by_handle_at", "perf_event_open", "io_uring_setup", "reboot", "clone", "pivot_root", "userfaultfd"] {
            assert!(!allowed.contains(&no), "{no} is allowed");
        }
        assert_eq!(ids(&root, "app").unwrap(), (70, 71, "/home/app".into()));
        assert_eq!(ids(&root, "5:6").unwrap().1, 6);
        assert!(ids(&root, "nobody").is_err() && ids(&root, "70000").is_err());
        if common::share_dir().join("seccomp.json").exists() {
            let (c, signal) = config(&a, &a.service[0], &place, &vars, None).unwrap();
            assert_eq!((signal.as_str(), &c["process"]["args"]), ("SIGQUIT", &json!(["/start", "now"])));
            assert!(c["process"]["env"].as_array().unwrap().contains(&json!("DB_PASSWORD=p$\n\"")));
        }
        let u = container(&a, &a.service[0], &place, "SIGTERM", None);
        assert!(u.contains("DevicePolicy=closed") && u.contains("Description=Test 50%% (web)"));
    }
    #[test]
    fn links_in_an_image_lead_nowhere() {
        let d = tempfile::tempdir().unwrap();
        let (root, out) = (d.path().join("root"), d.path().join("host"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("resolv.conf"), "keep").unwrap();
        std::os::unix::fs::symlink(&out, root.join("etc")).unwrap();
        assert!(finish(&root).is_err() && inside(&root, "/etc/passwd").is_none() && inside(&root, "a/../..").is_none());
        assert_eq!(std::fs::read_to_string(out.join("resolv.conf")).unwrap(), "keep");
    }
    #[test]
    fn passwords_for_registries() {
        assert_eq!((base64(b"a:b"), base64(b"user:pass"), base64(b"ab")), ("YTpi".into(), "dXNlcjpwYXNz".into(), "YWI=".into()));
    }
}
