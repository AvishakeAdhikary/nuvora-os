//! Root helper. Listens on a Unix socket for the fixed set of requests in `common::proto`.
mod apps;
mod audio;
mod backup;
mod config;
mod deploy;
mod drives;
mod graphics;
mod home;
mod install;
mod mail;
mod media;
mod net;
mod own;
mod owner;
mod panel;
mod people;
mod remote;
mod sites;
mod sqlite;
mod storage;
mod swap;
mod system;
mod term;
mod unit;
mod update;
mod util;
mod vault;

use anyhow::{Result, bail};
use common::proto::{Reply, Request};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

/// Requests that change apps, storage or boot files run one at a time.
static CHANGES: common::sync::Subjects = common::sync::Subjects::new();

/// Changes to the same thing wait for each other; a long install does not hold up anything else.
fn subject(r: &Request) -> String {
    use Request::*;
    match r {
        AppInstall { id, .. } | OwnSet { app: common::proto::Own { id, .. }, .. } | OwnCheck { id } | AppRemove { id, .. } | AppUpdate { id } | AppRollback { id } | AppAction { id, .. } | AppEnable { id, .. } | AppGate { id, .. }
        | AppSettings { id, .. } | AppTweak { id, .. } | AppFileWrite { id, .. } | Relocate { what: id, .. } | BackupRun { id, .. } | BackupRestore { id, .. } | BackupImport { id, .. } => format!("app {id}"),
        DeploySet { deployment: common::proto::Deployment { name, .. }, .. } | DeployRemove { name } | DeployAction { name, .. } => format!("deployment {name}"),
        MediaLink => "media".into(),
        Mail { .. } => "app stalwart".into(),
        VoiceLink | HomeAgent { .. } | Announce { .. } => "voice".into(),
        // A test sound goes on while the volume or delay is changed.
        Audio { action: common::proto::AudioAction::Test { .. } } => "sound test".into(),
        Audio { action: common::proto::AudioAction::Volume { .. } | common::proto::AudioAction::Delay { .. } } => "sound level".into(),
        Audio { .. } => "sound".into(),
        Diagnose => "hardware".into(),
        People { .. } | PersonPassword { .. } | PersonFiles { .. } => "people".into(),
        Reboot | PowerOff => "power".into(),
        GraphicsDriver { .. } => "graphics".into(),
        UpdateInstall { .. } | UpdateFetch | UpdateRollback | UpdateToken { .. } => "update".into(),
        _ => "system".into(),
    }
}

pub struct Progress(UnixStream);
impl Progress {
    pub fn say(&mut self, message: impl Into<String>, percent: Option<u8>) {
        let line = serde_json::to_string(&Reply::Progress { message: message.into(), percent }).unwrap_or_default();
        // The client may have gone away. The work still has to finish cleanly.
        let _ = self.0.write_all(format!("{line}\n").as_bytes());
    }
    /// For work nobody watches.
    pub fn quiet() -> Progress {
        Progress(UnixStream::pair().expect("a socket pair").0)
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--sqlite") {
        return sqlite::child(&args[2..]);
    }
    common::return_memory();
    let sock = common::helper_socket();
    std::fs::create_dir_all(common::run_dir())?;
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock)?;
    util::chown(&sock, 0, util::gid("nuvora").unwrap_or(0))?;
    util::chmod(&sock, 0o660)?;
    // Everything derived from saved settings is rebuilt on each boot, so a new system slot
    // starts with the owner's configuration.
    for (what, r) in [
        ("passwords", vault::unlock()),
        ("tuning", system::apply_tuning()),
        ("drives", drives::at_start()),
        ("disk memory", swap::apply()),
        ("display", panel::apply().map(drop)),
        ("people", people::apply().map(drop)),
        ("shares", storage::apply_shares(None)),
        ("graphics card", graphics::at_start()),
        ("apps", apps::apply_all()),
        ("deployments", deploy::apply_all()),
        ("firewall", net::apply_firewall()),
    ] {
        if let Err(e) = r {
            eprintln!("could not apply {what}: {e:#}");
        }
    }
    common::notify_ready();
    if common::proto::installed("caddy").is_some_and(|i| i.enabled) {
        // Apps start in the background. Caddy gets port 443 when it is there.
        std::thread::spawn(|| {
            let up = (0..90).any(|_| apps::runs("caddy") || { std::thread::sleep(std::time::Duration::from_secs(2)); false });
            if let Err(e) = if up { net::apply_firewall() } else { Ok(()) } {
                eprintln!("could not give port 443 to Caddy: {e:#}");
            }
        });
    }
    // Programs started from here must not talk to systemd in our name. No other thread runs yet.
    unsafe { std::env::remove_var("NOTIFY_SOCKET") };
    apps::start_enabled();
    std::thread::spawn(graphics::catch_up);
    std::thread::spawn(audio::watch);
    std::thread::spawn(mail::watch);
    std::thread::spawn(drives::watch);
    std::thread::spawn(remote::watch);
    for c in listener.incoming() {
        let c = c?;
        std::thread::spawn(move || {
            if let Err(e) = serve(c) {
                eprintln!("request failed: {e:#}");
            }
        });
    }
    Ok(())
}

fn peer_allowed(c: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe {
        libc::getsockopt(c.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len)
    };
    r == 0 && (cred.uid == 0 || Some(cred.uid) == util::uid("nuvora"))
}

fn serve(c: UnixStream) -> Result<()> {
    if !peer_allowed(&c) {
        bail!("refused a connection from another user");
    }
    let mut line = String::new();
    let mut r = BufReader::new(c.try_clone()?);
    r.read_line(&mut line)?;
    let req: Request = serde_json::from_str(&line)?;
    let mut out = c.try_clone()?;
    let mut answer = |r: Reply| Ok(out.write_all(format!("{}\n", serde_json::to_string(&r)?).as_bytes())?);
    match &req {
        Request::Terminal { cols, rows, uid } => {
            let shell = match uid.map_or(Ok(term::admin()), people::shell) {
                Ok(s) => s,
                Err(e) => return answer(Reply::Err(format!("{e:#}"))),
            };
            answer(Reply::Ok(Value::Null))?;
            return term::run(shell, r, out, *cols, *rows);
        }
        Request::PersonZip { uid, path } => {
            let zip = match people::zip(*uid, path) {
                Ok(z) => z,
                Err(e) => return answer(Reply::Err(format!("{e:#}"))),
            };
            answer(Reply::Ok(Value::Null))?;
            return people::pass_on(zip, out);
        }
        _ => {}
    }
    let reply = match handle(req, &mut Progress(c)) {
        Ok(v) => Reply::Ok(v),
        Err(e) => Reply::Err(format!("{e:#}")),
    };
    answer(reply)
}

fn handle(req: Request, p: &mut Progress) -> Result<Value> {
    use Request::*;
    // Reads never wait for a long install.
    match &req {
        Probe => return Ok(system::probe()),
        Smart { disk } => return storage::smart(disk),
        InstallTargets => return install::targets(),
        Graphics => return Ok(graphics::status()),
        AppLogin { id } => return apps::login(id),
        AppFiles { id } => return config::list(id),
        AppFileRead { id, path } => return config::read(id, path),
        Engines => return Ok(config::engines()),
        AppDatabases { id } => return sqlite::list(id),
        AppDatabaseQuery { id, path, sql } => return sqlite::query(id, path, sql),
        BackupList { dest } => return backup::list(dest),
        UpdateStatus => return update::status(),
        UpdateCheck => return update::look(),
        HomeStatus => return home::status(),
        HomeTool { method, params } => return home::tool(method, params),
        HomeStates => return home::states(),
        HomeAction { domain, service, data } => return home::run(domain, service, data),
        HomeAutomation { id, config } => return home::automation(id, config),
        VaultStatus => return Ok(vault::status()),
        VaultKey => return vault::recovery(),
        AudioStatus => return audio::status(),
        MailStatus => return mail::status(),
        NetworkKeep => return net::keep(),
        RequestLog { lines } => return sites::request_log(*lines),
        SshKeys { keys: None } => return system::ssh_keys(None),
        SshCheck { keys } => return system::ssh_lines(keys).map(|_| Value::Null),
        // A long copy holds nothing up.
        PersonCopy { uid, from, to } => return people::copy(*uid, from, to).map(|()| Value::Null),
        _ => {}
    }
    CHANGES.alone(&subject(&req), || change(req, p))
}
fn change(req: Request, p: &mut Progress) -> Result<Value> {
    use Request::*;
    let done = |r: Result<()>| r.map(|()| Value::Null);
    match req {
        Unit { unit, action } => done(system::unit_action(&unit, action)),
        Diagnose => {
            p.say("Testing the processor, GPU, NPU and video hardware", None);
            // A failed test is a result, not an error, so read the output whatever the exit code is.
            let o = std::process::Command::new("nuvora-diag").arg("all").output()?;
            Ok(serde_json::from_slice(&o.stdout)?)
        }
        Reboot => done(util::run("systemctl", &["--no-block", "reboot"]).map(drop)),
        PowerOff => done(util::run("systemctl", &["--no-block", "poweroff"]).map(drop)),
        Mount { device } => storage::mount(&device),
        Unmount { device } => done(storage::unmount(&device)),
        Format { device, fs, label, confirm, seen } => done(storage::format(&device, &fs, &label, &confirm, seen)),
        PartitionCreate { device, size_mb, fs, label, seen } => drives::create(&device, size_mb, &fs, &label, seen),
        PartitionDelete { device, confirm, seen } => done(drives::delete(&device, &confirm, seen)),
        PartitionEnlarge { device, seen } => done(drives::enlarge(&device, seen)),
        RemoteSet { remote, password } => remote::set(remote, password),
        RemoteRemove { dir } => done(remote::remove(&dir)),
        RemoteIdentity { host, port } => remote::identity(&host, port),
        DriveKeep { device, on } => done(drives::keep(&device, on)),
        Relocate { what, device } => done(drives::relocate(&what, &device, p)),
        CardGrow => done(install::grow()),
        GraphicsDriver { on, accept } => graphics::switch(on, accept, p),
        Install { device, confirm, seen, data_mb } => install::run(&device, &confirm, seen, data_mb, p),
        PanelSet { panel } => panel::set(panel),
        DiskMemorySet { memory, confirm } => done(swap::set(memory, &confirm)),
        Shares { shares, password } => done(storage::set_shares(shares, password)),
        NetworkSet { network } => done(net::set_network(network)),
        FirewallSet { firewall } => done(net::set_firewall(firewall)),
        HostSet { hostname, timezone } => done(system::set_host(hostname, timezone)),
        SshKeys { keys } => system::ssh_keys(keys),
        People { people } => people::set(people),
        AuditMark { mark } => done(system::audit_mark(mark)),
        AuditMarks => Ok(serde_json::to_value(util::load::<Vec<common::proto::AuditMark>>(system::MARKS))?),
        PersonPassword { uid, password } => people::password(uid, &password),
        PersonFiles { uid, to } => done(people::files(uid, to)),
        TuningSet { tuning } => done(system::set_tuning(tuning)),
        SitesSet { sites, email } => done(sites::set(sites, &email)),
        DashboardCert { cert, key } => done(sites::certificate(&cert, &key)),
        AppInstall { id, settings } => apps::install(&id, settings, p),
        OwnSet { app, new } => own::set(app, new, p),
        OwnCheck { id } => own::check(&id),
        AppRemove { id, delete_data } => done(apps::remove(&id, delete_data, p)),
        AppUpdate { id } => apps::update(&id, p),
        AppRollback { id } => done(apps::rollback(&id, p)),
        AppAction { id, action } => done(apps::action(&id, action)),
        AppGate { id, gate } => done(apps::gate(&id, &gate)),
        AppEnable { id, enabled } => done(apps::enable(&id, enabled)),
        AppSettings { id, settings, auto_update } => done(apps::settings(&id, settings, auto_update)),
        AppTweak { id, service, tweak } => done(apps::tweak(&id, &service, tweak)),
        AppFileWrite { id, path, text, mark } => done(config::write(&id, &path, &text, &mark)),
        MediaLink => media::link(p),
        VaultRecover { key } => done(vault::recover(&key)),
        Audio { action } => audio::act(action, p),
        Mail { action } => mail::act(action, p),
        VoiceLink => home::link_voice(p),
        HomeAgent { on } => home::set_agent(on, p),
        Announce { text } => done(home::announce(&text)),
        BackupRun { id, dest, keep } => backup::run(&id, &dest, keep, p),
        BackupRestore { id, dest, file } => done(backup::restore(&id, &dest, &file, p)),
        BackupExport { id, dest, file } => backup::export(&id, &dest, &file),
        BackupImport { id, path } => backup::import(&id, &path),
        DeploySet { deployment, zip } => done(deploy::set(deployment, zip, p)),
        DeployRemove { name } => done(deploy::remove(&name)),
        DeployAction { name, action } => done(deploy::action(&name, action)),
        UpdateInstall { file } => update::install_file(&file, p),
        UpdateFetch => update::fetch(p),
        UpdateToken { token } => done(update::set_token(&token)),
        UpdateRollback => done(update::rollback()),
        _ => Ok(json!(null)),
    }
}
