//! Install, run, update and remove apps.
use crate::unit::{self, Place};
use crate::{Progress, net, util};
use anyhow::{Context, Result, bail};
use common::manifest::{App, Archive, Image, Installed, Method};
use common::proto::{Action, installed};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const UNITS: &str = "/run/systemd/system";
pub const ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };

pub fn home(id: &str) -> PathBuf {
    common::apps_dir().join(id)
}
fn place(app: &App, version: &str) -> Place {
    let h = home(&app.id);
    Place {
        data: h.join("data"),
        release: h.join("releases").join(version),
        media: common::media_dir(),
        run: common::run_dir().join("apps").join(&app.id),
    }
}
pub fn save(id: &str, i: &Installed) -> Result<()> {
    util::save(&format!("apps/{id}.json"), i)
}
pub fn get(id: &str) -> Result<(App, Installed)> {
    let inst = installed(id).with_context(|| format!("{id} is not installed"))?;
    Ok((App::load_installed(id, &inst)?, inst))
}
/// Store the catalogue entry next to the release it belongs to.
pub fn keep_manifest(app: &App) -> Result<()> {
    let text = if app.method == Method::Container { toml::to_string(app)?.into_bytes() } else { std::fs::read(App::catalogue_file(&app.id))? };
    util::write(&App::release_file(&app.id, &app.version), text, 0o644)
}
/// After a system update: take over corrected settings for the version that is installed. A new
/// version waits for the owner, except for apps that are part of the system image itself.
fn refresh(id: &str) -> Result<()> {
    let (Some(mut inst), Ok(new)) = (installed(id), App::load(id)) else { return Ok(()) };
    if matches!(new.method, Method::System | Method::Builtin) && inst.version != new.version {
        inst.version = new.version.clone();
        save(id, &inst)?;
    }
    if inst.version == new.version {
        keep_manifest(&new)?;
    }
    Ok(())
}
pub fn drop_units(app: &App) {
    if app.method != Method::System {
        for u in app.unit_names().into_iter().chain([app.target()]).chain(crate::own::extra(app)) {
            let _ = std::fs::remove_file(Path::new(UNITS).join(u));
        }
    }
}
pub fn all_installed() -> Vec<(App, Installed)> {
    std::fs::read_dir(common::state_dir().join("system/apps"))
        .map(|d| {
            d.flatten()
                .filter_map(|e| get(e.file_name().to_string_lossy().strip_suffix(".json")?).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn secret_file(id: &str, name: &str) -> PathBuf {
    common::state_dir().join("secrets").join(id).join(name)
}
fn secrets(app: &App) -> Result<BTreeMap<String, String>> {
    app.secrets
        .iter()
        .map(|n| {
            let f = secret_file(&app.id, n);
            if !f.exists() {
                std::fs::create_dir_all(f.parent().unwrap())?;
                util::chmod(f.parent().unwrap(), 0o700)?;
                crate::vault::write(&f, &util::random(24)?)?;
            }
            Ok((n.clone(), crate::vault::read(&f)?))
        })
        .collect()
}

/// Write the units, environment files and prepare scripts for an installed app.
pub fn write_units(app: &App, inst: &Installed) -> Result<()> {
    if app.method == Method::System {
        return write_dropins(app, inst);
    }
    crate::drives::ready(&app.id)?;
    let p = place(app, &inst.version);
    let uid = app.uid.context("no uid")?;
    if app.method != Method::Container {
        std::fs::create_dir_all(&p.run)?;
        util::chown(&p.run, uid, uid)?;
        util::chmod(&p.run, 0o750)?;
    }
    let secrets = secrets(app)?;
    let mut open = inst.clone();
    for v in open.settings.values_mut().chain(open.tweaks.values_mut().flat_map(|t| t.env.values_mut())) {
        *v = common::seal::open(v)?;
    }
    let mut vars = unit::vars(app, &open, &p, &secrets);
    for (name, value) in &secrets {
        // Hashing is slow on purpose, so only do it for apps that ask for it.
        if app.service.iter().any(|s| s.prepare.contains(&format!("{{{{bcrypt.{name}}}}}"))) {
            vars.insert(format!("bcrypt.{name}"), bcrypt::hash(value, 10)?);
        }
    }
    for s in &app.service {
        for [from, _] in &s.binds {
            let src = unit::source(&p, from);
            if from.starts_with("@release") || from == "@audio" {
                continue;
            }
            if from.starts_with("@media") {
                crate::drives::ready("media")?;
                if !src.exists() {
                    std::fs::create_dir_all(&src)?;
                    util::chown(&src, 0, util::gid("media").unwrap_or(0))?;
                    util::chmod(&src, 0o2775)?;
                }
            } else if app.method != Method::Container {
                util::mkdir_for(&src, uid, 0o750)?;
            }
        }
        if app.method == Method::Container {
            continue;
        }
        let image_env = if s.image.is_empty() { BTreeMap::new() } else { image_env(&p.release.join(&s.image)) };
        let r = unit::render(app, s, &p, &vars, &image_env, open.tweaks.get(&s.name))?;
        let mut r = r;
        if s.gpu {
            crate::graphics::join(&mut r, &image_env, open.tweaks.get(&s.name).map_or(0, |t| t.gpu_mb));
        }
        util::write(&p.run.join(format!("{}.env", s.name)), r.env, 0o600)?;
        if let Some(text) = r.prepare {
            let f = p.run.join(format!("{}.prepare", s.name));
            util::write(&f, text, 0o440)?;
            util::chown(&f, 0, uid)?;
        }
        util::write(&Path::new(UNITS).join(app.unit(&s.name)), r.unit.replacen("[Unit]\n", &format!("[Unit]\n{}", must_be_there(&app.id, s)), 1), 0o644)?;
    }
    if app.method == Method::Container {
        crate::own::write_units(app, &open, &p, &vars, |s| must_be_there(&app.id, s))?;
    }
    util::write(&Path::new(UNITS).join(app.target()), unit::target(app, &crate::own::extra(app)), 0o644)
}

/// Without its drive an app would start with empty folders and take that for a new installation.
fn must_be_there(id: &str, s: &common::manifest::Service) -> String {
    let places = crate::drives::places();
    let mut o = String::new();
    if places.of(id).is_some() {
        o += &format!("AssertPathIsMountPoint={}\n", home(id).display());
    }
    if places.of("media").is_some() && s.binds.iter().any(|b| b[0].starts_with("@media")) {
        o += &format!("AssertPathIsMountPoint={}\n", common::media_dir().display());
    }
    o
}

fn image_env(dir: &Path) -> BTreeMap<String, String> {
    let v: Value = std::fs::read(dir.join("config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    v["config"]["Env"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str()?.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
        .collect()
}

/// At boot: recreate the units of every installed app.
pub fn apply_all() -> Result<()> {
    for id in all_installed().iter().map(|(a, _)| &a.id) {
        if let Err(e) = refresh(id) {
            eprintln!("{id}: {e:#}");
        }
    }
    for (app, inst) in all_installed() {
        if let Err(e) = write_units(&app, &inst) {
            eprintln!("{}: {e:#}", app.id);
        }
    }
    util::run("systemctl", &["daemon-reload"]).map(drop)
}
pub fn start_enabled() {
    for (app, inst) in all_installed().iter().filter(|(_, i)| i.enabled) {
        // Runs in the background so that one slow app does not hold up the dashboard.
        let mut args = vec!["--no-block".to_owned(), "start".to_owned()];
        args.extend(start_units(app));
        if let Err(e) = util::run("systemctl", &args) {
            eprintln!("{} {}: {e:#}", app.id, inst.version);
        }
    }
}
fn start_units(app: &App) -> Vec<String> {
    if app.method == Method::System { app.units.clone() } else { vec![app.target()] }
}
/// The target stops its services through `PartOf=`.
pub fn stop(app: &App) -> Result<()> {
    let mut a = vec!["stop".to_owned()];
    if app.method != Method::System {
        a.push(app.target());
    }
    a.extend(app.unit_names());
    util::run("systemctl", &a)?;
    // Some apps exit with an error code when they are asked to stop. That is not a failure.
    a.retain(|x| x != "stop" && *x != app.target());
    a.insert(0, "reset-failed".into());
    let _ = util::run("systemctl", &a);
    front(app)
}
/// Start it again after its drive came back, if the owner wants it to run.
pub fn revive(id: &str) {
    let r = get(id).and_then(|(app, inst)| {
        if !inst.enabled {
            return Ok(());
        }
        write_units(&app, &inst)?;
        util::run("systemctl", &["daemon-reload"])?;
        start(&app)
    });
    if let Err(e) = r {
        eprintln!("{id}: {e:#}");
    }
}
pub fn runs(id: &str) -> bool {
    get(id).is_ok_and(|(a, _)| is_active(&a))
}
pub fn healthy(id: &str) -> Result<()> {
    wait_healthy(&get(id)?.0)
}
fn start(app: &App) -> Result<()> {
    crate::drives::ready(&app.id)?;
    let mut a = vec!["reset-failed".to_owned()];
    a.extend(app.unit_names());
    let _ = util::run("systemctl", &a);
    if app.service.iter().any(|s| s.net_admin) {
        let _ = util::run("modprobe", &["tun"]);
    }
    if app.id == "caddy" {
        crate::sites::configure()?;
    }
    let mut a = vec!["start".to_owned()];
    a.extend(start_units(app));
    util::run("systemctl", &a)?;
    front(app)
}
/// Port 443 belongs to Caddy while it runs, and to the dashboard at all other times.
fn front(app: &App) -> Result<()> {
    if app.id == "caddy" { net::apply_firewall() } else { Ok(()) }
}

pub fn install(id: &str, settings: BTreeMap<String, String>, p: &mut Progress) -> Result<Value> {
    let app = App::load(id)?;
    if installed(id).is_some() {
        bail!("{} is already installed", app.name);
    }
    if !app.accept.is_empty() && settings.get("accept").map(String::as_str) != Some("yes") {
        bail!("{} has terms that must be accepted first", app.name);
    }
    check_settings(&app, &settings)?;
    crate::own::port_free(&app)?;
    need_space(&app)?;
    let inst = Installed { version: app.version.clone(), enabled: true, settings: hide(&app, clean(&app, settings))?, ..Default::default() };
    fetch(&app, p)?;
    prepare_data(&app)?;
    keep_manifest(&app)?;
    save(id, &inst)?;
    if app.method == Method::System && id == "samba" || id == "nfs" {
        crate::storage::apply_shares(None)?;
    }
    write_units(&app, &inst)?;
    util::run("systemctl", &["daemon-reload"])?;
    net::apply_firewall()?;
    if matches!(id, "homeassistant" | "voice") {
        p.say("Turning sound on", Some(94));
        crate::audio::ensure()?;
    }
    p.say("Starting", Some(95));
    start(&app)?;
    wait_healthy(&app)?;
    crate::owner::make(id).context("The app runs, but its first account could not be made. Open it now and make one")?;
    if id == "homeassistant" {
        crate::home::onboard(p)?;
    }
    // Whichever of the two comes second connects them.
    if matches!(id, "homeassistant" | "voice") && installed("homeassistant").is_some_and(|i| i.enabled) && installed("voice").is_some_and(|i| i.enabled) {
        crate::home::link_voice(p)?;
    }
    Ok(json!({ "version": inst.version }))
}
fn clean(app: &App, mut s: BTreeMap<String, String>) -> BTreeMap<String, String> {
    s.retain(|k, _| app.setting.iter().any(|x| &x.key == k));
    s
}
/// Tokens the owner typed in are stored encrypted. `unit::vars` opens them for the app.
pub fn hide(app: &App, mut s: BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    for x in app.setting.iter().filter(|x| x.secret) {
        if let Some(v) = s.get_mut(&x.key).filter(|v| !v.is_empty() && !common::seal::is_sealed(v)) {
            *v = common::seal::seal(v)?;
        }
    }
    Ok(s)
}
fn check_settings(app: &App, s: &BTreeMap<String, String>) -> Result<()> {
    for x in &app.setting {
        let v = s.get(&x.key).map(String::as_str).unwrap_or("");
        if x.required && v.is_empty() && x.default.is_empty() {
            bail!("{} is required", x.label);
        }
        if !v.is_empty() && !x.choices.is_empty() && !x.choices.iter().any(|c| c == v) {
            bail!("{}: choose one of {}", x.label, x.choices.join(", "));
        }
        // Values for own containers never pass through a file that something else reads.
        if app.method != Method::Container && v.contains(['\n', '\r', '\0', '"', '\'', '\\', '`', '$']) || v.contains('\0') {
            bail!("{}: quotes, backslashes, dollar signs and line breaks are not allowed", x.label);
        }
    }
    Ok(())
}
fn need_space(app: &App) -> Result<()> {
    let free = common::hw::space(&common::apps_dir()).map(|s| s.available >> 20).unwrap_or(0);
    // Images are held twice for a moment while they are unpacked.
    let need = app.disk_mb as u64 * 2 + 200;
    if app.method != Method::System && app.method != Method::Builtin && free < need {
        bail!("{} needs about {need} MB free to install; {free} MB is available", app.name);
    }
    Ok(())
}
fn prepare_data(app: &App) -> Result<()> {
    let h = home(&app.id);
    std::fs::create_dir_all(&h)?;
    if app.method == Method::Container {
        // Only a frame around the folders of its containers.
        util::mkdir_for(&h.join("data"), 0, 0o711)?;
    } else if let Some(uid) = app.uid {
        util::mkdir_for(&h.join("data"), uid, 0o750)?;
    }
    Ok(())
}

/// Two downloads at a time: unpacking images is hard work for a memory card.
pub static DOWNLOADS: common::sync::Turns = common::sync::Turns::new(2);

/// Download and unpack the pinned files into a new release directory.
fn fetch(app: &App, p: &mut Progress) -> Result<()> {
    let dir = home(&app.id).join("releases").join(&app.version);
    if dir.exists() || matches!(app.method, Method::Builtin | Method::System) {
        return Ok(());
    }
    let part = dir.with_extension("partial");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part)?;
    p.say("Waiting for another download", None);
    let _turn = DOWNLOADS.take();
    let r = (|| {
        let n = app.archive.len() + app.image.len();
        let mut i = 0;
        for a in &app.archive {
            p.say(format!("Downloading {}", a.url.rsplit('/').next().unwrap_or(&a.url)), Some((i * 90 / n) as u8));
            archive(a, &part, p, (i * 90 / n, 90 / n))?;
            i += 1;
        }
        // Some projects forget the executable bit in their archives.
        for s in app.service.iter().filter(|s| s.image.is_empty()) {
            if let Some(f) = s.command[0].strip_prefix("{{release}}/").map(|f| part.join(f)).filter(|f| f.is_file()) {
                util::chmod(&f, 0o755)?;
            }
        }
        for im in &app.image {
            p.say(format!("Downloading {}", im.reference), Some((i * 90 / n) as u8));
            image(im, &part.join(&im.name), app)?;
            i += 1;
        }
        Ok(())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&part);
        return Err(e);
    }
    util::run("sync", &["-f", &part.to_string_lossy()])?;
    std::fs::rename(&part, &dir)?;
    Ok(())
}

/// Downloads a pinned file. `percent` is where the work as a whole stands meanwhile.
pub fn download(url: &str, sha256: &str, tmp: &Path, p: &mut Progress, percent: u8) -> Result<()> {
    // Written to a file so that a retry starts clean. A transfer that stops moving is given up after 30 seconds.
    let mut curl = std::process::Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "30", "--retry", "5", "--retry-delay", "2", "--retry-all-errors"])
        .args(["--proto", "=https", "--proto-redir", "=https", "-o"])
        .arg(tmp)
        .arg(url)
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let status = loop {
        if let Some(s) = curl.try_wait()? {
            break s;
        }
        let n = tmp.metadata().map(|m| m.len() >> 20).unwrap_or(0);
        p.say(format!("Downloaded {n} MB"), Some(percent));
        std::thread::sleep(Duration::from_secs(1));
    };
    if !status.success() {
        let mut why = String::new();
        let _ = curl.stderr.take().unwrap().read_to_string(&mut why);
        bail!("could not download {url}: {}", why.trim());
    }
    let (_, sum) = util::copy_hash(&mut std::fs::File::open(tmp)?, std::io::sink(), |_| {})?;
    if sum != sha256.to_lowercase() {
        bail!("{url} does not match its pinned SHA-256 (got {sum})");
    }
    Ok(())
}
fn archive(a: &Archive, part: &Path, p: &mut Progress, (from, span): (usize, usize)) -> Result<()> {
    let tmp = part.join(".download");
    download(&a.url, &a.sha256, &tmp, p, (from + span / 2) as u8)?;
    let dest = part.join(&a.dest);
    std::fs::create_dir_all(&dest)?;
    let (t, d) = (tmp.to_string_lossy().into_owned(), dest.to_string_lossy().into_owned());
    if !a.file.is_empty() {
        std::fs::rename(&tmp, dest.join(&a.file))?;
        return util::chmod(&dest.join(&a.file), 0o755);
    }
    if a.url.ends_with(".zip") {
        util::run("busybox", &["unzip", "-q", "-o", &t, "-d", &d])?;
    } else if a.url.ends_with(".gz") && !a.url.ends_with(".tar.gz") {
        bail!("{}: single compressed files are not supported", a.url);
    } else {
        util::run("tar", &["-xf", &t, "-C", &d, "--no-same-owner", &format!("--strip-components={}", a.strip)])?;
    }
    std::fs::remove_file(&tmp)?;
    Ok(())
}
/// `docker.io/library/mariadb:11.4` and a digest become a reference that can only mean one image.
fn pinned(im: &Image) -> String {
    let (dir, last) = im.reference.rsplit_once('/').unwrap_or(("", &im.reference));
    let last = last.split(['@', ':']).next().unwrap_or(last);
    format!("docker://{dir}/{last}@{}", im.digest)
}
fn size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.metadata().map(|m| if m.is_dir() { size(&e.path()) } else { m.len() }).unwrap_or(0)).sum()
}
/// Run a download and stop it when nothing has arrived in `dir` for `limit`: a dead connection can otherwise hang for an hour.
fn moving(cmd: &str, args: &[&str], dir: &Path, limit: Duration) -> Result<()> {
    // The error text goes to a file, because a full pipe would block the command.
    let log = dir.join(".errors");
    let mut c = std::process::Command::new(cmd).args(args).stdout(std::process::Stdio::null()).stderr(std::fs::File::create(&log)?).spawn()?;
    let (mut last, mut since) = (0, std::time::Instant::now());
    let r = loop {
        if let Some(s) = c.try_wait()? {
            let why = std::fs::read_to_string(&log).unwrap_or_default();
            break if s.success() { Ok(()) } else { Err(anyhow::anyhow!("{cmd}: {}", why.trim())) };
        }
        let now = size(dir);
        if now != last {
            (last, since) = (now, std::time::Instant::now());
        } else if since.elapsed() > limit {
            let _ = c.kill();
            let _ = c.wait();
            break Err(anyhow::anyhow!("the download stopped moving"));
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let _ = std::fs::remove_file(&log);
    r
}
pub fn image(im: &Image, dest: &Path, app: &App) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let layout = dest.join("oci");
    let l = layout.to_string_lossy().into_owned();
    let tmp = dest.to_string_lossy().into_owned();
    let mut tries = 0;
    let auth = crate::own::auth(&app.id, &im.reference)?;
    let (from, to) = (pinned(im), format!("oci:{l}:app"));
    let mut args = vec!["--insecure-policy", "--command-timeout", "40m", "--override-arch", ARCH, "--override-os", "linux", "--tmpdir", &tmp, "copy", "-q"];
    args.extend(auth.iter().map(String::as_str));
    args.extend([from.as_str(), to.as_str()]);
    // Finished layers stay in the folder, so a new try continues with the missing ones.
    while let Err(e) = moving(
        "skopeo",
        &args,
        dest,
        Duration::from_secs(120),
    ) {
        tries += 1;
        if tries == 5 {
            return Err(e.context(format!("could not download {}", im.reference)));
        }
        std::thread::sleep(Duration::from_secs(5 * tries));
    }
    let config = util::run("skopeo", &["inspect", "--config", &format!("oci:{l}:app")])?;
    let v: Value = serde_json::from_str(&config)?;
    // Only native code runs here: an image for another processor is refused, never emulated.
    if v["architecture"] != ARCH {
        bail!("{} is built for {}, not {ARCH}", im.reference, v["architecture"]);
    }
    plain_layers(&layout, &v)?;
    let root = dest.join("rootfs");
    let mut args: Vec<String> = vec!["raw".into(), "unpack".into()];
    if app.method == Method::Container {
        args.extend(crate::own::maps(app));
    }
    args.extend(["--image".into(), format!("{l}:app"), root.to_string_lossy().into_owned()]);
    util::run("umoci", &args)?;
    std::fs::write(dest.join("config.json"), config)?;
    std::fs::remove_dir_all(&layout)?;
    if app.method == Method::Container {
        return crate::own::finish(&root);
    }
    finish_root(&root, &app.user(), app.uid.unwrap_or(0))
}
/// Debian 12's umoci cannot read zstd layers, so store those uncompressed. The image config lists
/// the SHA-256 of every uncompressed layer, which proves that the result is the same data.
fn plain_layers(layout: &Path, config: &Value) -> Result<()> {
    let blob = |d: &str| layout.join("blobs/sha256").join(d.trim_start_matches("sha256:"));
    let index_file = layout.join("index.json");
    let mut index: Value = serde_json::from_slice(&std::fs::read(&index_file)?)?;
    let old = index["manifests"][0]["digest"].as_str().context("the image has no manifest")?.to_owned();
    let mut m: Value = serde_json::from_slice(&std::fs::read(blob(&old))?)?;
    let mut changed = false;
    let mut spent = std::collections::BTreeSet::new();
    for (i, l) in m["layers"].as_array_mut().context("the image has no layers")?.iter_mut().enumerate() {
        if !l["mediaType"].as_str().unwrap_or("").ends_with("+zstd") {
            continue;
        }
        let from = blob(l["digest"].as_str().unwrap_or(""));
        let want = config["rootfs"]["diff_ids"][i].as_str().context("the image does not list its layers")?.to_owned();
        let to = blob(&want);
        util::run("zstd", &["-dqf", &from.to_string_lossy(), "-o", &to.to_string_lossy()])?;
        let (size, sum) = util::copy_hash(&mut std::fs::File::open(&to)?, std::io::sink(), |_| {})?;
        if format!("sha256:{sum}") != want {
            bail!("layer {} does not match the image", i + 1);
        }
        // The same layer can be listed more than once, so remove the compressed files at the end.
        spent.insert(from);
        *l = json!({ "mediaType": "application/vnd.oci.image.layer.v1.tar", "digest": want, "size": size });
        changed = true;
    }
    for f in spent {
        std::fs::remove_file(f)?;
    }
    if changed {
        let b = serde_json::to_vec(&m)?;
        let (_, sum) = util::copy_hash(&mut b.as_slice(), std::io::sink(), |_| {})?;
        std::fs::write(blob(&sum), &b)?;
        index["manifests"][0]["digest"] = json!(format!("sha256:{sum}"));
        index["manifests"][0]["size"] = json!(b.len());
        std::fs::write(&index_file, serde_json::to_vec(&index)?)?;
    }
    Ok(())
}
/// Adjust an unpacked container root: name lookups and the app's own user.
pub fn finish_root(root: &Path, user: &str, uid: u32) -> Result<()> {
    // Images keep some folders private to a user of their own, which the app user replaces.
    util::run("chmod", &["-R", "a+rX", &root.to_string_lossy()])?;
    let etc = root.join("etc");
    std::fs::create_dir_all(&etc)?;
    let link = etc.join("resolv.conf");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink("/run/systemd/resolve/resolv.conf", &link)?;
    for (f, line) in [("passwd", format!("{user}:x:{uid}:{uid}::/tmp:/bin/sh\n")), ("group", format!("{user}:x:{uid}:\n"))] {
        let f = etc.join(f);
        // An image could ship a link here that points at the host's own file.
        if f.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::remove_file(&f)?;
        }
        std::fs::OpenOptions::new().append(true).create(true).open(&f)?.write_all(line.as_bytes())?;
    }
    Ok(())
}

/// Wait until the app answers on its port, or its services stay up if it has none.
fn wait_healthy(app: &App) -> Result<()> {
    let mut since = Instant::now();
    let end = Instant::now() + Duration::from_secs(app.wait as u64);
    loop {
        let states = util::run("systemctl", &[vec!["show".into(), "-p".into(), "ActiveState".into(), "--value".into()], app.unit_names()].concat())?;
        let own = app.method == Method::Container;
        // Nobody has tried an image of the owner's before. One that ends again and again will not come up. A few
        // times are normal: many programs end until their database answers.
        let again = own && util::run("systemctl", &[vec!["show".into(), "-p".into(), "NRestarts".into(), "--value".into()], app.unit_names()].concat())?.split_whitespace().any(|n| n.parse::<u32>().is_ok_and(|n| n > 8));
        let bad = again || states.split_whitespace().any(|s| s == "failed");
        let up = states.split_whitespace().all(|s| s == "active");
        if !up {
            since = Instant::now();
        }
        // It can also fail a moment after its start. Its port is opened by this system, so a connection alone
        // proves nothing.
        if up && app.port.is_none_or(|p| if own { listens(p) } else { answers(p, &app.health) }) && (!own || since.elapsed() > Duration::from_secs(4)) {
            return Ok(());
        }
        if bad || Instant::now() > end {
            let mut args: Vec<String> = ["-q", "-n", "12", "-o", "cat"].map(String::from).into();
            args.extend(app.unit_names().iter().map(|u| format!("-u{u}")));
            let log = util::run("journalctl", &args).unwrap_or_default();
            bail!("{} did not start. Last messages:\n{}", app.name, log.trim());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
/// Whether somebody is behind a port that is passed on: otherwise the connection ends at once.
fn listens(port: u16) -> bool {
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
    match s.read(&mut [0u8; 1]) {
        Ok(n) => n > 0,
        Err(e) => matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    }
}
pub fn answers(port: u16, path: &str) -> bool {
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)) else {
        return false;
    };
    if path.is_empty() {
        return true;
    }
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes());
    let mut b = [0u8; 12];
    // Any answer below 500 means the app is serving. A login redirect or 401 is healthy.
    s.read_exact(&mut b).is_ok() && b.starts_with(b"HTTP/1.") && b[9] < b'5'
}

pub fn remove(id: &str, delete_data: bool, p: &mut Progress) -> Result<()> {
    if App::is_own(id) && installed(id).is_none() {
        // Removed before, or never finished. Its description and data may still be here.
        App::load(id)?;
        if delete_data {
            crate::drives::ready(id)?;
            let _ = std::fs::remove_dir_all(home(id));
            crate::drives::drop_place(id)?;
            let _ = std::fs::remove_dir_all(common::state_dir().join("secrets").join(id));
        }
        return crate::own::forget(id);
    }
    let (app, _) = get(id)?;
    if delete_data {
        crate::drives::ready(id)?;
    }
    p.say("Stopping", None);
    stop(&app)?;
    drop_units(&app);
    prune_manifests(id, &[]);
    std::fs::remove_file(common::state_dir().join("system/apps").join(format!("{id}.json")))?;
    let _ = std::fs::remove_dir_all(common::run_dir().join("apps").join(id));
    p.say("Deleting files", None);
    // Never delete through a mount that an app left behind.
    unmount_below(&home(id));
    let _ = std::fs::remove_dir_all(home(id).join("releases"));
    if delete_data {
        let _ = std::fs::remove_dir_all(home(id));
        crate::drives::drop_place(id)?;
        let _ = std::fs::remove_dir_all(common::state_dir().join("secrets").join(id));
        if App::is_own(id) {
            crate::own::forget(id)?;
        }
    }
    util::run("systemctl", &["daemon-reload"])?;
    net::apply_firewall()
}

fn unmount_below(dir: &Path) {
    let base = format!("{}/", dir.display());
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    // The innermost come last.
    for m in mounts.lines().rev().filter_map(|l| l.split(' ').nth(1)).filter(|m| m.starts_with(&base)) {
        let _ = util::run("umount", &["-l", m]);
    }
}

pub fn update(id: &str, p: &mut Progress) -> Result<Value> {
    let (was, inst) = get(id)?;
    let running = is_active(&was);
    update_from(&was, inst.clone(), inst, running, p)
}
/// From `old` to `inst`, which has the settings for the new version. `running`: start it afterwards.
pub fn update_from(was: &App, old: Installed, mut inst: Installed, running: bool, p: &mut Progress) -> Result<Value> {
    let id = was.id.as_str();
    crate::drives::ready(id)?;
    let app = App::load(id)?;
    crate::own::port_free(&app)?;
    if inst.version == app.version {
        return Ok(json!({ "version": inst.version, "changed": false }));
    }
    need_space(&app)?;
    fetch(&app, p)?;
    keep_manifest(&app)?;
    inst.previous = Some(old.version.clone());
    inst.version = app.version.clone();
    p.say("Switching to the new version", Some(92));
    stop(was)?;
    drop_units(was);
    // A copy of the data makes a failed update reversible even when the app changed its files.
    let snap = home(id).join("data-before-update");
    let _ = std::fs::remove_dir_all(&snap);
    let data = home(id).join("data");
    if data.exists() {
        util::run("cp", &["-a", "--reflink=auto", &data.to_string_lossy(), &snap.to_string_lossy()])?;
    }
    save(id, &inst)?;
    let r = switch(&app, &inst, running);
    if let Err(e) = r {
        p.say("The new version did not start; going back", None);
        stop(&app)?;
        drop_units(&app);
        restore_snapshot(id)?;
        save(id, &old)?;
        switch(was, &old, running)?;
        prune_manifests(id, &[&old.version, old.previous.as_deref().unwrap_or("")]);
        let _ = std::fs::remove_dir_all(home(id).join("releases").join(&app.version));
        return Err(e.context("the update was undone"));
    }
    for e in std::fs::read_dir(home(id).join("releases")).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n != inst.version && Some(&n) != inst.previous.as_ref() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    prune_manifests(id, &[&inst.version, &old.version]);
    Ok(json!({ "version": inst.version, "changed": true }))
}
fn prune_manifests(id: &str, keep: &[&str]) {
    let keep: Vec<PathBuf> = keep.iter().map(|v| App::release_file(id, v)).collect();
    for e in std::fs::read_dir(common::state_dir().join("system/manifests")).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&format!("{id}@")) && !keep.contains(&e.path()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
pub fn switch(app: &App, inst: &Installed, run: bool) -> Result<()> {
    write_units(app, inst)?;
    util::run("systemctl", &["daemon-reload"])?;
    net::apply_firewall()?;
    if run {
        start(app)?;
        wait_healthy(app)?;
    }
    Ok(())
}
fn restore_snapshot(id: &str) -> Result<()> {
    let (snap, data) = (home(id).join("data-before-update"), home(id).join("data"));
    if snap.exists() {
        let broken = home(id).join("data-failed-update");
        let _ = std::fs::remove_dir_all(&broken);
        std::fs::rename(&data, &broken)?;
        std::fs::rename(&snap, &data)?;
        let _ = std::fs::remove_dir_all(&broken);
    }
    Ok(())
}
pub fn rollback(id: &str, p: &mut Progress) -> Result<()> {
    let (app, mut inst) = get(id)?;
    let old = inst.previous.take().context("there is no earlier version to go back to")?;
    if !home(id).join("releases").join(&old).exists() && !matches!(app.method, Method::Builtin | Method::System) {
        bail!("the files of version {old} are no longer on disk");
    }
    p.say(format!("Going back to {old}"), None);
    stop(&app)?;
    drop_units(&app);
    restore_snapshot(id)?;
    inst.version = old;
    save(id, &inst)?;
    let app = App::load_installed(id, &inst)?;
    switch(&app, &inst, inst.enabled)
}
/// Writes the units of an app again and restarts it if it runs.
pub fn renew(id: &str) -> Result<()> {
    let (app, inst) = get(id)?;
    write_units(&app, &inst)?;
    util::run("systemctl", &["daemon-reload"])?;
    if is_active(&app) {
        stop(&app)?;
        start(&app)?;
    }
    Ok(())
}
fn is_active(app: &App) -> bool {
    app.unit_names().iter().any(|u| util::run("systemctl", &["is-active", "-q", u]).is_ok())
}

pub fn action(id: &str, a: Action) -> Result<()> {
    let (app, inst) = get(id)?;
    match a {
        Action::Stop => stop(&app),
        Action::Start => start(&app),
        Action::Restart => {
            stop(&app)?;
            write_units(&app, &inst)?;
            util::run("systemctl", &["daemon-reload"])?;
            start(&app)
        }
    }
}
pub fn enable(id: &str, on: bool) -> Result<()> {
    let (app, mut inst) = get(id)?;
    inst.enabled = on;
    save(id, &inst)?;
    net::apply_firewall()?;
    if on { start(&app) } else { stop(&app) }
}
pub fn gate(id: &str, gate: &str) -> Result<()> {
    let (app, mut inst) = get(id)?;
    if app.port.is_none() || app.local || !["off", "see", "change"].contains(&gate) {
        bail!("this cannot be set for {}", app.name);
    }
    inst.gate = Some(gate.into());
    save(id, &inst)?;
    net::apply_firewall()
}
pub fn settings(id: &str, s: BTreeMap<String, String>, auto: Option<bool>) -> Result<()> {
    let (app, mut inst) = get(id)?;
    if let Some(a) = auto {
        inst.auto_update = a;
    }
    let mut merged = inst.settings.clone();
    merged.extend(clean(&app, s));
    check_settings(&app, &merged)?;
    let merged = hide(&app, merged)?;
    let changed = merged != inst.settings;
    inst.settings = merged;
    save(id, &inst)?;
    if changed {
        write_units(&app, &inst)?;
        util::run("systemctl", &["daemon-reload"])?;
        if is_active(&app) {
            stop(&app)?;
            start(&app)?;
            if id == "voice" {
                crate::home::link_later();
            }
        }
    }
    Ok(())
}
/// Check the owner's limits against what this board and systemd accept.
fn check_tweak(t: &common::manifest::Tweak) -> Result<()> {
    let within = |v: u32, lo: u32, hi: u32| v == 0 || (lo..=hi).contains(&v);
    let memory = common::memory::total_mb();
    if t.memory_mb > memory {
        bail!("This machine has {memory} MB of memory, so a limit cannot be higher.");
    }
    if t.swap_mb > common::memory::swap_mb() {
        bail!("There are {} MB of compressed and disk memory, so a limit cannot be higher.", common::memory::swap_mb());
    }
    let card = if t.gpu_mb > 0 { crate::graphics::memory_mb() } else { 0 };
    if t.gpu_mb > card {
        bail!("There are {card} MB of graphics memory, so a limit cannot be higher.");
    }
    if t.cpu_percent > common::memory::cpu_percent() {
        bail!("All cores together are {} %.", common::memory::cpu_percent());
    }
    if !within(t.memory_mb, 32, memory) || !within(t.gpu_mb, 256, card) || !within(t.cpu_percent, 5, common::memory::cpu_percent()) || !within(t.cpu_weight, 1, 10_000) || !within(t.io_weight, 1, 10_000) || !(-10..=19).contains(&t.nice) {
        bail!("A number is outside its limits.");
    }
    let count = std::thread::available_parallelism().map_or(1, |n| n.get());
    let core = |c: &str| c.parse::<usize>().is_ok_and(|c| c < count);
    if !t.cores.is_empty() && !t.cores.split(',').all(|p| p.split_once('-').map_or_else(|| core(p), |(a, b)| core(a) && core(b))) {
        bail!("Give processor cores as 0-1 or 0,2. This board has the cores 0 to {}.", count - 1);
    }
    for (k, v) in &t.env {
        let name = !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        // These would load foreign code into programs that run as another user.
        if !name || k.starts_with("LD_") || v.contains(['\n', '\r', '\0']) || v.len() > 4096 {
            bail!("{k} cannot be used as a variable.");
        }
    }
    Ok(())
}
pub fn tweak(id: &str, service: &str, mut t: common::manifest::Tweak) -> Result<()> {
    let (app, mut inst) = get(id)?;
    let known = if app.method == Method::System { app.units.iter().any(|u| u == service) } else { app.service.iter().any(|s| s.name == service) };
    if !known {
        bail!("{} has no service {service}", app.name);
    }
    check_tweak(&t)?;
    let old = inst.tweaks.get(service).cloned().unwrap_or_default();
    for (k, v) in t.env.iter_mut().filter(|(k, _)| crate::config::confidential(k)) {
        // The dashboard never got the stored value, so an empty one means: keep it.
        *v = if v.is_empty() { old.env.get(k).cloned().unwrap_or_default() } else { common::seal::seal(v)? };
    }
    if t == Default::default() { inst.tweaks.remove(service) } else { inst.tweaks.insert(service.into(), t) };
    save(id, &inst)?;
    renew(id)
}
/// Apps from Debian packages bring their own units. Limits are added to them.
fn write_dropins(app: &App, inst: &Installed) -> Result<()> {
    for u in &app.units {
        let f = Path::new(UNITS).join(format!("{u}.d/nuvora-limits.conf"));
        match inst.tweaks.get(u) {
            Some(t) => {
                let mut o = "[Service]\n".to_owned();
                unit::limits(&mut o, t);
                for (k, v) in &t.env {
                    o += &format!("Environment={}\n", unit::word(&format!("{k}={}", common::seal::open(v)?)));
                }
                util::write(&f, o, 0o600)?;
            }
            None if f.exists() => std::fs::remove_file(f)?,
            None => {}
        }
    }
    Ok(())
}
pub fn login(id: &str) -> Result<Value> {
    let (app, _) = get(id)?;
    let l = app.login.context("this app has no generated login")?;
    Ok(json!({ "username": l.username, "password": crate::vault::read(&secret_file(id, &l.secret))? }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_references_use_only_the_digest() {
        let d = format!("sha256:{}", "a".repeat(64));
        let r = |s: &str| pinned(&Image { name: "x".into(), reference: s.into(), digest: d.clone() });
        assert_eq!(r("docker.io/library/mariadb:11.4.8"), format!("docker://docker.io/library/mariadb@{d}"));
        assert_eq!(r("reg.example:5000/a/b:1"), format!("docker://reg.example:5000/a/b@{d}"));
    }
    #[test]
    fn container_users_never_follow_links() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        std::fs::write(&outside, "host\n").unwrap();
        let etc = t.path().join("root/etc");
        std::fs::create_dir_all(&etc).unwrap();
        std::os::unix::fs::symlink(&outside, etc.join("passwd")).unwrap();
        finish_root(&t.path().join("root"), "app-x", 2100).unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "host\n");
        assert!(std::fs::read_to_string(etc.join("passwd")).unwrap().contains("app-x:x:2100"));
    }
}
