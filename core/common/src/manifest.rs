//! App manifests: `applications/<id>/app.toml`.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// Debian package that ships in the image; NuvoraOS writes the unit.
    Builtin,
    /// Debian package that ships in the image and runs from its own units.
    System,
    /// Pinned upstream ARM64 archives.
    Archive,
    /// Pinned container images, unpacked once and run by systemd.
    Oci,
    /// The owner's own container images. Nobody has checked them, so each app gets users, a network and
    /// a list of allowed system calls of its own.
    Container,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
// Tests refuse misspelt fields. A running system ignores them: after going back to an older version,
// it still has to read the apps that the newer one installed.
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct App {
    pub id: String,
    pub name: String,
    pub category: String,
    pub summary: String,
    pub method: Method,
    pub licence: String,
    pub website: String,
    /// Changes whenever the pinned files or the way the app runs changes.
    pub version: String,
    #[serde(default)]
    pub uid: Option<u32>,
    /// Web page port, if the app has one.
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub path: String,
    /// Who gets to the page after signing in to the dashboard, until the owner chooses: `see` or
    /// `change` as in the permissions. Empty: the page is open to the network.
    #[serde(default)]
    pub gate: String,
    /// The port only listens on this machine: no firewall opening and no link.
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub tcp: Vec<u16>,
    #[serde(default)]
    pub udp: Vec<u16>,
    /// `method = "container"`: ports of this machine and where they lead inside.
    #[serde(default)]
    pub map: Vec<Map>,
    /// Typical memory use in MB: idle and busy.
    pub ram_mb: [u32; 2],
    /// Approximate installed size in MB.
    #[serde(default)]
    pub disk_mb: u32,
    #[serde(default)]
    pub groups: Vec<String>,
    /// Names of generated secrets.
    #[serde(default)]
    pub secrets: Vec<String>,
    /// Told to the owner before install and on the app page.
    #[serde(default)]
    pub notice: String,
    /// The owner has to accept this text before install (licences, EULAs).
    #[serde(default)]
    pub accept: String,
    #[serde(default)]
    pub login: Option<Login>,
    /// Settings the owner can change; available to templates as `{set.<key>}`.
    #[serde(default)]
    pub setting: Vec<Setting>,
    #[serde(default)]
    pub image: Vec<Image>,
    #[serde(default)]
    pub archive: Vec<Archive>,
    #[serde(default)]
    pub service: Vec<Service>,
    /// `method = "system"`: the units to control.
    #[serde(default)]
    pub units: Vec<String>,
    /// Seconds to wait for the app to answer after a start.
    #[serde(default = "default_wait")]
    pub wait: u32,
    /// Path requested on `port` to check health; empty means a TCP connection is enough.
    #[serde(default)]
    pub health: String,
    /// Files in the data directory that can be rebuilt and are left out of backups.
    #[serde(default)]
    pub backup_exclude: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct Map {
    pub host: u16,
    pub to: u16,
    #[serde(default)]
    pub udp: bool,
}
/// Marks the owner's own apps. No app of the catalogue may start with it.
pub const OWN: &str = "own-";
/// The first user of every own app; each app has 65,536 of them.
pub const OWN_UID: u32 = 600_000_000;
pub const OWN_STEP: u32 = 65_536;
pub const OWN_MOST: u32 = 64;

fn default_wait() -> u32 {
    120
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct Login {
    pub username: String,
    pub secret: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct Setting {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub default: String,
    /// Never sent back to the browser once stored.
    #[serde(default)]
    pub secret: bool,
    /// The app cannot start while this is empty.
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub choices: Vec<String>,
    /// Shown below the field.
    #[serde(default)]
    pub note: String,
    /// Kept apart from the settings that most people need.
    #[serde(default)]
    pub advanced: bool,
    /// Chooses the part of the chip that does this job. The choices are `auto`, `cpu`, `gpu`, `npu` and `video`.
    #[serde(default)]
    pub device: bool,
    /// Why a part of the chip cannot do this job.
    #[serde(default)]
    pub blocked: BTreeMap<String, String>,
}
/// Parts of the chip that a job can run on.
pub const DEVICES: [&str; 5] = ["auto", "npu", "gpu", "video", "cpu"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct Image {
    pub name: String,
    /// Image name with tag, for people.
    pub reference: String,
    /// Digest of the published image index. It fixes the arm64 image that gets installed.
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct Archive {
    pub url: String,
    pub sha256: String,
    /// Directory below the release to unpack into.
    #[serde(default)]
    pub dest: String,
    /// Leading path parts to drop.
    #[serde(default)]
    pub strip: u32,
    /// The download is one file, saved under this name instead of unpacked.
    #[serde(default)]
    pub file: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct Service {
    pub name: String,
    #[serde(default)]
    pub image: String,
    /// `method = "container"`: may be empty, which means what the image says.
    #[serde(default)]
    pub command: Vec<String>,
    /// `method = "container"`: replaces the arguments of the image.
    #[serde(default)]
    pub args: Vec<String>,
    /// `method = "container"`: name or number, instead of the user of the image.
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// `[source, target]`. Sources are relative to the data directory, or start with
    /// `@media`, `@release` or `@run`.
    #[serde(default)]
    pub binds: Vec<[String; 2]>,
    /// Shell script run as the app user, in the same sandbox, before every start.
    #[serde(default)]
    pub prepare: String,
    #[serde(default)]
    pub workdir: String,
    pub memory_mb: u32,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub devices: Vec<String>,
    /// Gets the driver of a graphics card when the owner has switched it on, and may be given a limit for its memory.
    #[serde(default)]
    pub gpu: bool,
    /// May listen on ports below 1024.
    #[serde(default)]
    pub low_ports: bool,
    /// May send raw network packets.
    #[serde(default)]
    pub raw_net: bool,
    /// Needs `CAP_NET_ADMIN` and `/dev/net/tun`.
    #[serde(default)]
    pub net_admin: bool,
    /// Runs as root without a sandbox. Only for apps that manage containers themselves.
    #[serde(default)]
    pub root: bool,
    /// Tells systemd when it is ready.
    #[serde(default)]
    pub notify: bool,
    /// Command that stops the service, for `root` services.
    #[serde(default)]
    pub stop: Vec<String>,
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
}

impl App {
    pub fn parse(text: &str) -> Result<App> {
        let app: App = toml::from_str(text)?;
        app.check()?;
        Ok(app)
    }

    pub fn load(id: &str) -> Result<App> {
        if !token(id) {
            bail!("not an app id: {id}");
        }
        App::load_file(&App::catalogue_file(id), id)
    }
    pub fn is_own(id: &str) -> bool {
        id.starts_with(OWN)
    }
    pub fn own_dir() -> PathBuf {
        crate::state_dir().join("system/own")
    }
    /// The owner's own apps. A damaged file hides that app only.
    pub fn load_own() -> Vec<App> {
        let ids = std::fs::read_dir(App::own_dir()).into_iter().flatten().flatten().filter_map(|e| Some(e.file_name().to_string_lossy().strip_suffix(".toml")?.to_owned()));
        let mut v: Vec<App> = ids.filter_map(|id| App::load(&id).map_err(|e| eprintln!("{id}: {e:#}")).ok()).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
    pub fn catalogue_file(id: &str) -> PathBuf {
        if App::is_own(id) {
            return App::own_dir().join(format!("{id}.toml"));
        }
        crate::share_dir().join("applications").join(id).join("app.toml")
    }
    /// Each installed release keeps the manifest it came with. The catalogue is replaced by every
    /// system update and may already describe a newer version that starts differently.
    pub fn release_file(id: &str, version: &str) -> PathBuf {
        crate::state_dir().join("system/manifests").join(format!("{id}@{version}.toml"))
    }
    /// The manifest of the version that is installed.
    pub fn load_installed(id: &str, inst: &Installed) -> Result<App> {
        let f = App::release_file(id, &inst.version);
        if token(id) && f.exists() { App::load_file(&f, id) } else { App::load(id) }
    }
    fn load_file(f: &Path, id: &str) -> Result<App> {
        let text = std::fs::read_to_string(f).with_context(|| format!("no app called {id}"))?;
        let app = App::parse(&text).with_context(|| f.display().to_string())?;
        if app.id != id {
            bail!("{} says its id is {}", f.display(), app.id);
        }
        Ok(app)
    }

    pub fn load_all(dir: &Path) -> Result<Vec<App>> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir)?.flatten() {
            let f = e.path().join("app.toml");
            if f.is_file() {
                let app = App::parse(&std::fs::read_to_string(&f)?).with_context(|| f.display().to_string())?;
                if *app.id != *e.file_name() {
                    bail!("{}: id does not match the directory", f.display());
                }
                out.push(app);
            }
        }
        out.sort_by(|a, b| (&a.category, &a.name).cmp(&(&b.category, &b.name)));
        Ok(out)
    }

    fn check(&self) -> Result<()> {
        if !token(&self.id) {
            bail!("bad id");
        }
        let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        for i in &self.image {
            if !token(&i.name) || !i.digest.strip_prefix("sha256:").is_some_and(hex) {
                bail!("image {} needs a sha256 digest", i.name);
            }
        }
        for a in &self.archive {
            if !hex(&a.sha256) || !a.url.starts_with("https://") {
                bail!("archive {} needs https and a sha256", a.url);
            }
            if a.dest.contains("..") || a.file.contains('/') {
                bail!("archive paths must stay inside the release");
            }
        }
        match self.method {
            Method::System if self.units.is_empty() => bail!("system apps need units"),
            Method::Oci | Method::Container if self.image.is_empty() => bail!("container apps need images"),
            Method::Archive if self.archive.is_empty() => bail!("archive apps need archives"),
            _ => {}
        }
        if self.method != Method::System && (self.service.is_empty() || self.uid.is_none()) {
            bail!("needs a service and a uid");
        }
        let own = self.method == Method::Container;
        if own != App::is_own(&self.id) || !own && !self.map.is_empty() {
            bail!("ids that start with {OWN} are for the owner's own apps, and only they have a network of their own");
        }
        if own && !self.uid.is_some_and(|u| u >= OWN_UID && (u - OWN_UID).is_multiple_of(OWN_STEP) && (u - OWN_UID) / OWN_STEP < OWN_MOST) {
            bail!("bad range of users");
        }
        for s in &self.service {
            if !token(&s.name) || s.command.is_empty() && !own {
                bail!("bad service {}", s.name);
            }
            if own && (s.image.is_empty() || s.root || s.low_ports || s.raw_net || s.net_admin || !s.devices.is_empty() || !s.prepare.is_empty()) {
                bail!("service {}: own apps get no rights on this machine", s.name);
            }
            if own && s.binds.iter().any(|[from, _]| from.starts_with('@') && from != "@media" && !from.starts_with("@media/")) {
                bail!("service {}: own apps only see their own folders and the media library", s.name);
            }
            if s.root && !s.image.is_empty() || !s.root && (s.notify || !s.stop.is_empty()) {
                bail!("service {}: root services run without an image, and only they have notify and stop", s.name);
            }
            if !s.image.is_empty() && !self.image.iter().any(|i| i.name == s.image) {
                bail!("service {} names an unknown image", s.name);
            }
            for [from, to] in &s.binds {
                if from.starts_with('/') || from.contains("..") || !to.starts_with('/') {
                    bail!("bad bind {from} -> {to}");
                }
            }
        }
        for s in self.setting.iter().filter(|s| s.device) {
            let known = |d: &String| DEVICES.contains(&d.as_str());
            if !s.choices.iter().chain(s.blocked.keys()).all(known) || s.blocked.keys().any(|b| s.choices.contains(b)) {
                bail!("setting {}: a device is either a choice or blocked", s.key);
            }
            // The owner is told why a device is missing.
            if let Some(d) = ["npu", "gpu", "cpu"].iter().find(|d| !s.choices.iter().any(|c| c == *d) && !s.blocked.contains_key(**d)) {
                bail!("setting {}: say why it cannot run on the {d}", s.key);
            }
        }
        if let Some(l) = &self.login {
            if !self.secrets.contains(&l.secret) {
                bail!("login uses an unknown secret");
            }
        }
        Ok(())
    }

    pub fn user(&self) -> String {
        format!("app-{}", self.id)
    }
    pub fn target(&self) -> String {
        format!("nuvora-app-{}.target", self.id)
    }
    /// Number of an own app, for its users and its network.
    pub fn slot(&self) -> u32 {
        self.uid.unwrap_or(OWN_UID).saturating_sub(OWN_UID) / OWN_STEP
    }
    pub fn unit(&self, service: &str) -> String {
        format!("nuvora-app-{}-{service}.service", self.id)
    }
    /// Units that make up this app.
    pub fn unit_names(&self) -> Vec<String> {
        if self.method == Method::System {
            self.units.clone()
        } else {
            self.service.iter().map(|s| self.unit(&s.name)).collect()
        }
    }
}

/// What is installed, stored in `/data/nuvora/system/apps/<id>.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Installed {
    pub version: String,
    pub enabled: bool,
    /// Version kept for rollback after an update.
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    #[serde(default)]
    pub auto_update: bool,
    /// The owner's choice for the sign-in in front of the page: `off`, `see` or `change`.
    #[serde(default)]
    pub gate: Option<String>,
    /// The owner's limits, by service name.
    #[serde(default)]
    pub tweaks: BTreeMap<String, Tweak>,
}
/// Changes to how a service runs. Empty and zero mean: as the app comes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tweak {
    pub memory_mb: u32,
    /// Largest part that may lie in compressed or disk memory.
    pub swap_mb: u32,
    /// Always stay in real memory.
    pub no_swap: bool,
    /// Largest part of the graphics memory, for services with `gpu`.
    pub gpu_mb: u32,
    /// 100 is one full core.
    pub cpu_percent: u32,
    /// Share of the processor when it is busy. Normal is 100.
    pub cpu_weight: u32,
    /// Share of the drive when it is busy. Normal is 100.
    pub io_weight: u32,
    pub nice: i32,
    /// Such as `0-1` or `3`.
    pub cores: String,
    /// Extra environment for the program.
    pub env: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_shipped_manifest_is_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../applications");
        let apps = App::load_all(&dir).unwrap();
        let mut uids = std::collections::HashSet::new();
        let mut ports = std::collections::HashMap::new();
        for a in &apps {
            if let Some(u) = a.uid {
                assert!(uids.insert(u), "{} reuses uid {u}", a.id);
            }
            for p in a.port.iter().chain(&a.tcp) {
                let other = ports.insert(*p, a.id.clone());
                assert!(other.is_none() || other.as_deref() == Some(&a.id), "{} and {other:?} share port {p}", a.id);
            }
        }
    }
    #[test]
    fn rejects_paths_that_escape() {
        let base = |bind: &str| format!("id='x'\nname='x'\ncategory='x'\nsummary=''\nmethod='builtin'\nlicence=''\nwebsite=''\nversion='1'\nuid=2100\nram_mb=[1,2]\n[[service]]\nname='s'\ncommand=['/bin/true']\nmemory_mb=10\nbinds=[['{bind}','/x']]");
        assert!(App::parse(&base("data")).is_ok());
        assert!(App::parse(&base("../secrets")).is_err());
        assert!(App::parse(&base("/etc")).is_err());
    }
}
