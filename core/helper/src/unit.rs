//! Turns an app manifest into sandboxed systemd units.
use anyhow::{Context, Result};
use common::manifest::{App, Installed, Method, Service, Tweak};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// Everything a unit needs to know about where an app lives.
pub struct Place {
    pub data: PathBuf,
    pub release: PathBuf,
    pub media: PathBuf,
    /// Runtime directory for this app: environment files, prepare scripts and sockets.
    pub run: PathBuf,
}

pub fn template(text: &str, vars: &BTreeMap<String, String>) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let end = rest[i..].find("}}").context("unclosed {{ in a template")? + i;
        let key = rest[i + 2..end].trim();
        out.push_str(vars.get(key).with_context(|| format!("unknown template value {key}"))?);
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Quote one word for an Exec line.
pub fn word(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '%' => o.push_str("%%"),
            '$' => o.push_str("$$"),
            '\n' => o.push_str("\\n"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
pub fn env_file(env: &BTreeMap<String, String>) -> String {
    let mut o = String::new();
    for (k, v) in env {
        let v = v.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
        let _ = writeln!(o, "{k}=\"{v}\"");
    }
    o
}

pub fn source(place: &Place, from: &str) -> PathBuf {
    let join = |base: &Path, rest: &str| {
        let rest = rest.trim_start_matches('/');
        if rest.is_empty() { base.to_owned() } else { base.join(rest) }
    };
    if let Some(r) = from.strip_prefix("@media") {
        join(&place.media, r)
    } else if let Some(r) = from.strip_prefix("@release") {
        join(&place.release, r)
    } else if from == "@audio" {
        "/run/nuvora-audio/pulse".into()
    } else if let Some(r) = from.strip_prefix("@run") {
        join(&place.run, r)
    } else {
        join(&place.data, from)
    }
}

/// The owner's limits. Later lines win over those of the app.
pub fn limits(o: &mut String, t: &Tweak) {
    if t.memory_mb > 0 {
        let _ = writeln!(o, "MemoryHigh={}M\nMemoryMax={}M", t.memory_mb * 9 / 10, t.memory_mb);
    }
    if t.no_swap {
        o.push_str("MemorySwapMax=0\n");
    } else if t.swap_mb > 0 {
        let _ = writeln!(o, "MemorySwapMax={}M", t.swap_mb);
    }
    if t.cpu_percent > 0 {
        let _ = writeln!(o, "CPUQuota={}%", t.cpu_percent);
    }
    if t.cpu_weight > 0 {
        let _ = writeln!(o, "CPUWeight={}", t.cpu_weight);
    }
    if t.io_weight > 0 {
        let _ = writeln!(o, "IOWeight={}", t.io_weight);
    }
    if t.nice != 0 {
        let _ = writeln!(o, "Nice={}", t.nice);
    }
    if !t.cores.is_empty() {
        let _ = writeln!(o, "CPUAffinity={}", t.cores.replace(',', " "));
    }
}

/// Sandbox settings common to apps and deployments.
pub struct Sandbox<'a> {
    pub user: &'a str,
    pub groups: &'a [String],
    pub memory_mb: u32,
    pub devices: &'a [String],
    pub caps: Vec<&'a str>,
}
pub fn sandbox(o: &mut String, s: &Sandbox) {
    let shared = s.groups.iter().any(|g| g == "media");
    let _ = write!(
        o,
        "User={u}\nGroup={u}\nSlice=nuvora-apps.slice\nUMask={mask}\n\
         MemoryHigh={high}M\nMemoryMax={max}M\nTasksMax=1024\nOOMPolicy=stop\n\
         NoNewPrivileges=yes\nProtectSystem=strict\nPrivateTmp=yes\n\
         ProtectKernelModules=yes\nProtectKernelTunables=yes\nProtectKernelLogs=yes\nProtectControlGroups=yes\n\
         ProtectClock=yes\nProtectHostname=yes\nRestrictSUIDSGID=yes\nRestrictRealtime=yes\nLockPersonality=yes\n\
         RestrictNamespaces=yes\nRestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK{packet}\n\
         SystemCallArchitectures=native\nSystemCallFilter=@system-service\nSystemCallErrorNumber=EPERM\n",
        u = s.user,
        mask = if shared { "0002" } else { "0027" },
        high = s.memory_mb * 9 / 10,
        max = s.memory_mb,
        packet = if s.caps.contains(&"CAP_NET_RAW") { " AF_PACKET" } else { "" },
    );
    if !s.groups.is_empty() {
        let _ = writeln!(o, "SupplementaryGroups={}", s.groups.join(" "));
    }
    let _ = writeln!(o, "CapabilityBoundingSet={0}\nAmbientCapabilities={0}", s.caps.join(" "));
    if s.devices.is_empty() {
        o.push_str("PrivateDevices=yes\n");
    } else {
        o.push_str("DevicePolicy=closed\n");
        for d in s.devices {
            let _ = writeln!(o, "DeviceAllow={d} rw");
        }
    }
}
/// Name lookup files for a container root. `/etc/resolv.conf` in the root is a link into this directory.
pub const HOST_FILES: &str = "BindReadOnlyPaths=-/run/systemd/resolve -/etc/hosts -/etc/localtime -/etc/ssl/certs/ca-certificates.crt\n";

/// Unit text plus the environment file and prepare script it refers to.
pub struct Rendered {
    pub unit: String,
    pub env: String,
    pub prepare: Option<String>,
}

pub fn render(
    app: &App,
    svc: &Service,
    place: &Place,
    vars: &BTreeMap<String, String>,
    image_env: &BTreeMap<String, String>,
    tweak: Option<&Tweak>,
) -> Result<Rendered> {
    let rooted = !svc.image.is_empty();
    let mut o = String::new();
    let _ = write!(
        o,
        "# Generated by NuvoraOS from applications/{id}/app.toml\n[Unit]\nDescription={name} ({svc})\n\
         PartOf={target}\nRequiresMountsFor={data}\nAfter=network-online.target nss-lookup.target\nWants=network-online.target\n\
         StartLimitIntervalSec=300\nStartLimitBurst=12\n",
        id = app.id,
        name = app.name,
        svc = svc.name,
        target = app.target(),
        data = place.data.display(),
    );
    for a in &svc.after {
        let u = app.unit(a);
        let _ = writeln!(o, "After={u}\nWants={u}");
    }
    // Sound is a service of the machine. Apps in its group can play and listen.
    if app.groups.iter().any(|g| g == "nuvora-audio") {
        o.push_str("After=nuvora-audio.target\nWants=nuvora-audio.target\n");
    }
    if svc.root {
        return root_unit(o, svc, place, vars, tweak);
    }
    o.push_str("\n[Service]\nType=exec\nRestart=always\nRestartSec=5\nTimeoutStopSec=60\nTimeoutStartSec=600\n");
    let mut caps = vec![];
    if svc.low_ports {
        caps.push("CAP_NET_BIND_SERVICE");
    }
    if svc.raw_net || svc.net_admin {
        caps.push("CAP_NET_RAW");
    }
    if svc.net_admin {
        caps.push("CAP_NET_ADMIN");
    }
    sandbox(
        &mut o,
        &Sandbox { user: &app.user(), groups: &app.groups, memory_mb: svc.memory_mb, devices: &svc.devices, caps },
    );
    if let Some(t) = tweak {
        limits(&mut o, t);
    }
    let mut env = BTreeMap::new();
    env.insert("HOME".into(), if rooted { "/tmp".into() } else { place.data.display().to_string() });
    env.insert("TZ".into(), vars.get("tz").cloned().unwrap_or_else(|| "UTC".into()));
    env.extend(image_env.clone());
    for (k, v) in &svc.env {
        env.insert(k.clone(), template(v, vars).with_context(|| format!("{}: {k}", app.id))?);
    }
    env.extend(tweak.map(|t| t.env.clone()).unwrap_or_default());
    let _ = writeln!(o, "EnvironmentFile={}", place.run.join(format!("{}.env", svc.name)).display());
    if rooted {
        let _ = writeln!(
            o,
            "RootDirectory={}\nMountAPIVFS=yes\n{HOST_FILES}WorkingDirectory={}",
            place.release.join(&svc.image).join("rootfs").display(),
            if svc.workdir.is_empty() { "/" } else { &svc.workdir }
        );
    } else {
        let _ = writeln!(o, "ProtectHome=yes\nReadWritePaths={}", place.data.display());
        if app.groups.iter().any(|g| g == "media") {
            let _ = writeln!(o, "ReadWritePaths={} -/media", place.media.display());
        }
        let dir = if svc.workdir.is_empty() { place.data.display().to_string() } else { template(&svc.workdir, vars)? };
        let _ = writeln!(o, "WorkingDirectory={dir}");
    }
    for [from, to] in &svc.binds {
        let ro = from.starts_with("@release");
        let _ = writeln!(o, "Bind{}Paths={}:{to}", if ro { "ReadOnly" } else { "" }, source(place, from).display());
    }
    let prepare = if svc.prepare.is_empty() { None } else { Some(template(&svc.prepare, vars)?) };
    if prepare.is_some() {
        let f = place.run.join(format!("{}.prepare", svc.name));
        let _ = writeln!(o, "BindReadOnlyPaths={}:/run/nuvora-prepare\nExecStartPre=/bin/sh -eu /run/nuvora-prepare", f.display());
    }
    let cmd: Vec<String> =
        svc.command.iter().map(|c| template(c, vars).map(|c| word(&c))).collect::<Result<_>>()?;
    let _ = writeln!(o, "ExecStart={}", cmd.join(" "));
    Ok(Rendered { unit: o, env: env_file(&env), prepare })
}

/// A service that manages containers itself. It has its own slice, so that its limits do not count
/// against the other apps, and gets its cgroup delegated.
fn root_unit(mut o: String, svc: &Service, place: &Place, vars: &BTreeMap<String, String>, tweak: Option<&Tweak>) -> Result<Rendered> {
    let line = |c: &[String]| -> Result<String> { Ok(c.iter().map(|c| template(c, vars).map(|c| word(&c))).collect::<Result<Vec<_>>>()?.join(" ")) };
    let _ = write!(
        o,
        "\n[Service]\nType={}\nRestart=always\nRestartSec=5\nTimeoutStopSec=150\nTimeoutStartSec=1800\nKillMode=mixed\nDelegate=yes\nTasksMax=infinity\nLimitNOFILE=1048576\nOOMScoreAdjust=-250\n\
         EnvironmentFile={}\nExecStart={}\n",
        if svc.notify { "notify" } else { "exec" },
        place.run.join(format!("{}.env", svc.name)).display(),
        line(&svc.command)?,
    );
    if svc.memory_mb > 0 {
        let _ = writeln!(o, "MemoryMax={}M", svc.memory_mb);
    }
    if let Some(t) = tweak {
        limits(&mut o, t);
    }
    if !svc.stop.is_empty() {
        let _ = writeln!(o, "ExecStop={}", line(&svc.stop)?);
    }
    let mut env = svc.env.iter().map(|(k, v)| Ok((k.clone(), template(v, vars)?))).collect::<Result<BTreeMap<_, _>>>()?;
    env.extend(tweak.map(|t| t.env.clone()).unwrap_or_default());
    Ok(Rendered { unit: o, env: env_file(&env), prepare: None })
}

pub fn target(app: &App, more: &[String]) -> String {
    // Services behind a port are started by the first connection.
    let units = [app.unit_names(), more.iter().filter(|u| !u.contains("-port-") || u.ends_with(".socket")).cloned().collect()].concat().join(" ");
    format!("# Generated by NuvoraOS\n[Unit]\nDescription={}\nWants={units}\nAfter={units}\n", app.name)
}

/// Template values for an app.
pub fn vars(app: &App, inst: &Installed, place: &Place, secrets: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut v: BTreeMap<String, String> = [
        ("data", place.data.display().to_string()),
        ("release", place.release.display().to_string()),
        ("media", place.media.display().to_string()),
        ("port", app.port.map(|p| p.to_string()).unwrap_or_default()),
        ("host", std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_owned()),
        ("tz", std::fs::read_to_string("/data/nuvora/system/timezone").unwrap_or_else(|_| "UTC".into()).trim().to_owned()),
        ("uid", app.uid.unwrap_or(0).to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    for (k, s) in secrets {
        v.insert(format!("secret.{k}"), s.clone());
    }
    for s in &app.setting {
        let value = inst.settings.get(&s.key).filter(|x| !x.is_empty()).unwrap_or(&s.default);
        v.insert(format!("set.{}", s.key), value.clone());
    }
    if app.method == Method::Builtin {
        v.insert("release".into(), "/usr".into());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn place() -> Place {
        Place {
            data: "/data/apps/x/data".into(),
            release: "/data/apps/x/releases/1".into(),
            media: "/data/media".into(),
            run: "/run/nuvora/apps/x".into(),
        }
    }
    #[test]
    fn every_manifest_renders() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../applications");
        for app in App::load_all(&dir).unwrap() {
            let secrets = app.secrets.iter().map(|s| (s.clone(), "s3cret".to_owned())).collect();
            let mut v = vars(&app, &Installed::default(), &place(), &secrets);
            for s in &app.secrets {
                v.insert(format!("bcrypt.{s}"), "s3cret".into());
            }
            for s in &app.service {
                let r = render(&app, s, &place(), &v, &BTreeMap::new(), None).unwrap_or_else(|e| panic!("{}: {e:#}", app.id));
                assert_eq!(r.unit.contains("NoNewPrivileges=yes"), !s.root);
                assert!(!s.root || app.id == "homeassistant", "{} may not run as root", app.id);
                assert!(!r.unit.contains("s3cret"), "{}: a secret would be readable in the unit file", app.id);
            }
        }
    }
    #[test]
    fn the_owners_limits_come_after_those_of_the_app() {
        let app = App::load_all(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../applications")).unwrap().into_iter().find(|a| a.id == "llama").unwrap();
        let t = Tweak { memory_mb: 1000, cpu_percent: 150, cores: "0,2".into(), env: [("MODEL".to_owned(), "mine".to_owned())].into(), ..Default::default() };
        let v = vars(&app, &Installed::default(), &place(), &BTreeMap::new());
        let r = render(&app, &app.service[0], &place(), &v, &BTreeMap::new(), Some(&t)).unwrap();
        assert!(r.unit.rfind("MemoryMax=1000M") > r.unit.find("MemoryMax=4096M"));
        assert!(r.unit.contains("CPUQuota=150%\n") && r.unit.contains("CPUAffinity=0 2\n") && r.env.contains("MODEL=\"mine\""));
    }
    #[test]
    fn values_cannot_add_directives() {
        assert_eq!(word("a\nExecStart=/bin/x \"$HOME\" %h"), "\"a\\nExecStart=/bin/x \\\"$$HOME\\\" %%h\"");
        let env = [("A".to_owned(), "x\"\nB=\"y$(z)".to_owned())].into_iter().collect();
        assert_eq!(env_file(&env), "A=\"x\\\"\nB=\\\"y\\$(z)\"\n");
    }
    #[test]
    fn templates_fail_on_unknown_names() {
        let v = [("port".to_owned(), "80".to_owned())].into_iter().collect();
        assert_eq!(template("p={{port}}", &v).unwrap(), "p=80");
        assert!(template("{{secret.nope}}", &v).is_err());
    }
}
