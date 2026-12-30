//! Overview, hardware, services, storage, updates and host settings.
use crate::{App, E, R, S, command, helper, ok};
use anyhow::Result;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::{Extension, Json, Router, routing::*};
use common::hw;
use common::proto::{Action, DiskMemory, Drive, Panel, Places, Request, Share, Tuning};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub async fn overview(app: &App) -> Value {
    let mut v = app.metrics.live.borrow().clone();
    if !v.is_object() {
        v = json!({});
    }
    v["hostname"] = json!(hw::read("/etc/hostname"));
    v["version"] = json!(common::release("NUVORA_VERSION"));
    v["board"] = json!(hw::board());
    v["kernel"] = json!(hw::kernel());
    // A PC has no pins, no NPU of its own and no memory card.
    v["pc"] = json!(hw::starts_with_grub());
    // The models for the NPU are made for the chip of this board. Other chips with an NPU cannot run them.
    v["npu"] = json!(common::release("NUVORA_BOARD").as_deref() == Some("radxa-zero-3e"));
    v["slot"] = json!(hw::slot());
    v["space"] = json!({ "data": hw::space(&common::apps_dir()), "system": hw::space("/".as_ref()) });
    v["reboot_needed"] = app.metrics.probe.read().unwrap()["reboot_needed"].clone();
    v
}
async fn get_overview(State(app): S) -> R {
    Ok(Json(overview(&app).await))
}
async fn history(State(app): S, Query(q): Query<HashMap<String, String>>) -> R {
    Ok(Json(json!(app.metrics.history(q.get("range").is_some_and(|r| r == "day")))))
}
/// Live updates: readings every two seconds and job progress.
async fn events(State(app): S, Extension(w): crate::auth::Me) -> Result<Sse<impl Stream<Item = Result<Event, axum::Error>>>, E> {
    let w = w.ok_or(E(axum::http::StatusCode::UNAUTHORIZED, "Sign in first.".into()))?;
    let rights = w.rights.clone();
    let live = futures_util::stream::unfold(app.metrics.live.subscribe(), |mut rx| async move {
        rx.changed().await.ok()?;
        let v = rx.borrow_and_update().clone();
        Some((Event::default().event("live").json_data(v), rx))
    });
    let jobs = futures_util::stream::unfold((app.jobs.events.subscribe(), rights), |(mut rx, rights)| async move {
        loop {
            match rx.recv().await {
                Ok(j) => if let Some(j) = j.seen_by(&rights) { return Some((Event::default().event("job").json_data(j), (rx, rights))) },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Ok(Sse::new(futures_util::stream::select(live, jobs).take_until(Box::pin(crate::auth::until_changed(app.clone(), w)))).keep_alive(KeepAlive::default()))
}

async fn hardware(State(app): S) -> R {
    let probe = app.metrics.probe.read().unwrap().clone();
    let lib = |p: &str| std::path::Path::new(p).exists();
    Ok(Json(json!({
        "board": hw::board(), "kernel": hw::kernel(), "cpu": hw::cpu(), "memory": hw::memory(),
        "gpu": { "engine": hw::gpu(), "nodes": hw::list("/dev/dri") },
        "npu": { "engine": hw::npu(), "driver": probe["npu_driver"], "load": probe["npu_load"], "runtime": hw::npu_runtime().is_some() },
        "video": { "blocks": hw::video_blocks(), "mpp": lib("/dev/mpp_service"), "rga": lib("/dev/rga"), "sessions": probe["video_sessions"], "rga_load": probe["rga_load"] },
        "temperatures": hw::temperatures(), "interfaces": hw::interfaces(),
        // Results of `nuvora-diag`, written by the owner's last test run. Absent until a test has run.
        "tests": std::fs::read("/run/nuvora-diag/results.json").ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()),
    })))
}

async fn hardware_test(State(app): S) -> R {
    Ok(Json(json!({ "job": app.helper_job("Test the hardware", "hardware", Request::Diagnose) })))
}

pub async fn units(pattern: &str) -> Result<Vec<HashMap<String, String>>> {
    let o = command("systemctl", &["show", pattern, "--all", "-p", "Id,Description,LoadState,ActiveState,SubState,UnitFileState,MemoryCurrent,CPUUsageNSec,NRestarts,ActiveEnterTimestampMonotonic,Result,ControlGroup"], 15).await?;
    Ok(String::from_utf8_lossy(&o.stdout)
        .split("\n\n")
        .map(|b| b.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect::<HashMap<_, _>>())
        .filter(|u| u.get("LoadState").is_some_and(|l| l == "loaded"))
        .collect())
}
/// Memory a unit really needs. `MemoryCurrent` also counts copies of files that the kernel drops when
/// something else needs the room, which can be gigabytes after a download.
pub fn used(cgroup: &str) -> Option<u64> {
    let dir = std::path::Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'));
    let all: u64 = std::fs::read_to_string(dir.join("memory.current")).ok()?.trim().parse().ok()?;
    let stat = std::fs::read_to_string(dir.join("memory.stat")).ok()?;
    let cache: u64 = stat.lines().find_map(|l| l.strip_prefix("inactive_file ")?.parse().ok()).unwrap_or(0);
    Some(all.saturating_sub(cache))
}
pub fn unit_json(u: &HashMap<String, String>) -> Value {
    let g = |k: &str| u.get(k).cloned().unwrap_or_default();
    // systemd prints "[not set]" or the largest number when a value is unknown.
    let n = |k: &str| g(k).parse::<u64>().ok().filter(|n| *n < u64::MAX / 2);
    json!({ "unit": g("Id"), "description": g("Description"), "state": g("ActiveState"), "detail": g("SubState"), "boot": g("UnitFileState"),
        "memory": u.get("ControlGroup").filter(|c| c.len() > 1).and_then(|c| used(c)).or(n("MemoryCurrent")), "cpu_seconds": n("CPUUsageNSec").map(|n| n as f64 / 1e9), "restarts": n("NRestarts"), "result": g("Result"),
        "since": n("ActiveEnterTimestampMonotonic").filter(|n| *n > 0).and_then(|n| Some((hw::uptime()? - n as f64 / 1e6).max(0.0) as u64)) })
}
async fn services() -> R {
    let mut v: Vec<Value> = units("*.service").await?.iter().filter(|u| u["ActiveState"] != "inactive" || !u["UnitFileState"].is_empty()).map(unit_json).collect();
    v.sort_by_key(|u| (u["state"] != "failed", u["unit"].as_str().unwrap_or("").to_owned()));
    Ok(Json(json!(v)))
}
async fn service_action(Path((unit, action)): Path<(String, String)>) -> R {
    helper(Request::Unit { unit, action: parse_action(&action)? }).await?;
    ok()
}
pub fn parse_action(a: &str) -> Result<Action> {
    Ok(serde_json::from_value(json!(a)).map_err(|_| anyhow::anyhow!("unknown action {a}"))?)
}

async fn storage() -> R {
    let o = command("lsblk", &["-J", "-b", "-o", "NAME,PATH,SIZE,TYPE,FSTYPE,LABEL,UUID,PARTLABEL,PARTUUID,PTTYPE,MOUNTPOINTS,RM,RO,TRAN,MODEL"], 10).await?;
    let mut v: Value = serde_json::from_slice(&o.stdout)?;
    let (known, places, memory): (Vec<Drive>, Places, DiskMemory) = (saved("drives.json"), saved("places.json"), saved("disk-memory.json"));
    let library = common::media_dir();
    let add = |v: &mut Value| marks(v, &known, &places, &memory, None);
    fn marks(v: &mut Value, known: &[Drive], places: &Places, memory: &DiskMemory, on: Option<&hw::Layout>) {
        for d in v.as_array_mut().into_iter().flatten() {
            let all: Vec<String> = d["mountpoints"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(str::to_owned)).collect();
            // A moved app is a second place where the same drive is mounted.
            let m = all.iter().find(|m| m.starts_with("/media/")).or(all.first()).cloned();
            d["at"] = json!(m);
            let own = if d["type"] == "disk" { hw::layout(d["name"].as_str().unwrap_or("")) } else { None };
            if let Some(l) = &own {
                d["gap"] = json!(l.largest_gap().map(|g| g.1));
            }
            if let Some((l, p)) = on.and_then(|l| Some((l, l.parts.iter().find(|p| d["name"] == p.name.as_str())?))) {
                d["behind"] = json!(l.room_behind(p));
            }
            let uuid = d["uuid"].as_str().unwrap_or("").to_owned();
            let is = |k: &str, id: &str| !id.is_empty() && memory.on && memory.place == format!("{k}:{id}");
            d["kept"] = json!(known.iter().any(|k| k.uuid == uuid));
            d["memory"] = json!(is("drive", &uuid) || is("partition", d["partuuid"].as_str().unwrap_or("")));
            d["holds"] = json!(places.0.iter().filter(|(_, u)| !uuid.is_empty() && **u == uuid).map(|(w, _)| w).collect::<Vec<_>>());
            // Files for disk memory need ext4. 0 means: not possible here.
            if let Some(m) = m.as_deref().filter(|m| m.starts_with("/media/") && d["fstype"] == "ext4") {
                let have = if is("drive", &uuid) { (memory.size_mb as u64) << 20 } else { 0 };
                d["memory_max_mb"] = json!(common::memory::file_limit(std::path::Path::new(m), false, have));
            }
            d["space"] = json!(m.and_then(|m| hw::space(m.as_ref())));
            let system = hw::own_partition(d["name"].as_str().unwrap_or(""), d["partuuid"].as_str());
            d["system"] = json!(system);
            marks(&mut d["children"], known, places, memory, own.as_ref());
            if d["children"].as_array().into_iter().flatten().any(|c| c["system"] == true) {
                d["system"] = json!(true);
            }
        }
    }
    add(&mut v["blockdevices"]);
    let shares: Vec<Share> = saved("shares.json");
    let missing: Vec<&str> = known.iter().filter(|k| !missing_from(k, &places).is_empty()).map(|k| k.dir.as_str()).collect();
    let card_have = if memory.on && memory.place == "card" { (memory.size_mb as u64) << 20 } else { 0 };
    Ok(Json(json!({ "drives": v["blockdevices"], "shares": shares, "places": places, "missing": missing, "library": library, "apps": crate::apps::installed_ids(), "card_unused": hw::card_unused(),
        "memory": { "saved": memory, "now": hw::disk_memory(), "smallest_mb": common::memory::SMALLEST_MB, "card_max_mb": common::memory::file_limit(&common::state_dir(), true, card_have) },
        "samba": common::proto::installed("samba").is_some(), "nfs": common::proto::installed("nfs").is_some() })))
}
/// What lives on a remembered drive that is not there now.
fn missing_from(k: &Drive, places: &Places) -> Vec<String> {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let at = format!("/media/{}", k.dir);
    if mounts.lines().any(|l| l.split(' ').nth(4) == Some(&at)) {
        return vec![];
    }
    places.0.iter().filter(|(_, u)| **u == k.uuid).map(|(w, _)| w.clone()).collect()
}
/// Settings the helper keeps, which this service may read.
pub fn saved<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read(common::state_dir().join("system").join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
async fn smart(Path(disk): Path<String>) -> R {
    Ok(Json(helper(Request::Smart { disk }).await?))
}
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum DriveOp {
    Mount { device: String },
    Unmount { device: String },
    Format { device: String, fs: String, label: String, confirm: String, #[serde(default)] seen: u64 },
    Create { device: String, size_mb: u64, fs: String, label: String, seen: u64 },
    Delete { device: String, confirm: String, seen: u64 },
    Enlarge { device: String, seen: u64 },
    Keep { device: String, on: bool },
    Grow,
}
/// Room and reachability of remote drives, as last seen by the helper. Asking the folder itself could hang.
pub fn remotes() -> std::collections::BTreeMap<String, common::proto::RemoteState> {
    std::fs::read(common::run_dir().join("remotes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
async fn remote_list() -> R {
    let live = remotes();
    let v: Vec<Value> = saved::<Vec<common::proto::Remote>>("remotes.json").into_iter().map(|r| json!({ "state": live.get(&r.dir), "remote": r })).collect();
    Ok(Json(json!(v)))
}
#[derive(Deserialize)]
struct NewRemote {
    remote: common::proto::Remote,
    password: Option<String>,
}
async fn remote_set(Json(n): Json<NewRemote>) -> R {
    Ok(Json(helper(Request::RemoteSet { remote: n.remote, password: n.password }).await?))
}
async fn remote_remove(Path(dir): Path<String>) -> R {
    Ok(Json(helper(Request::RemoteRemove { dir }).await?))
}
#[derive(Deserialize)]
struct Server {
    host: String,
    #[serde(default)]
    port: u16,
}
async fn remote_identity(Json(s): Json<Server>) -> R {
    Ok(Json(helper(Request::RemoteIdentity { host: s.host, port: s.port }).await?))
}
async fn drive(Json(op): Json<DriveOp>) -> R {
    Ok(Json(
        helper(match op {
            DriveOp::Mount { device } => Request::Mount { device },
            DriveOp::Unmount { device } => Request::Unmount { device },
            DriveOp::Format { device, fs, label, confirm, seen } => Request::Format { device, fs, label, confirm, seen },
            DriveOp::Create { device, size_mb, fs, label, seen } => Request::PartitionCreate { device, size_mb, fs, label, seen },
            DriveOp::Delete { device, confirm, seen } => Request::PartitionDelete { device, confirm, seen },
            DriveOp::Enlarge { device, seen } => Request::PartitionEnlarge { device, seen },
            DriveOp::Keep { device, on } => Request::DriveKeep { device, on },
            DriveOp::Grow => Request::CardGrow,
        })
        .await?,
    ))
}
#[derive(Deserialize)]
struct Move {
    what: String,
    #[serde(default)]
    device: String,
}
async fn relocate(State(app): S, Json(m): Json<Move>) -> R {
    let title = if m.what == "media" { "Move the media library".to_owned() } else { format!("Move {}", m.what) };
    Ok(Json(json!({ "job": app.helper_job(&title, &m.what, Request::Relocate { what: m.what.clone(), device: m.device }) })))
}
async fn install_targets() -> R {
    Ok(Json(helper(Request::InstallTargets).await?))
}
#[derive(Deserialize)]
struct Install {
    device: String,
    confirm: String,
    seen: u64,
    #[serde(default)]
    data_mb: u64,
}
async fn install(State(app): S, Json(i): Json<Install>) -> R {
    let id = app.clone().jobs.start("Install NuvoraOS on a drive", "install", move |h| async move {
        let copy = common::state_dir().join("state/install.db");
        let (db, to) = (app.clone(), copy.clone());
        tokio::task::spawn_blocking(move || db.db.copy_to(&to)).await??;
        let r = h.helper(Request::Install { device: i.device, confirm: i.confirm, seen: i.seen, data_mb: i.data_mb }).await;
        let _ = std::fs::remove_file(copy);
        r
    });
    Ok(Json(json!({ "job": id })))
}
#[derive(Deserialize)]
struct Memory {
    memory: DiskMemory,
    #[serde(default)]
    confirm: String,
}
async fn disk_memory(Json(m): Json<Memory>) -> R {
    helper(Request::DiskMemorySet { memory: m.memory, confirm: m.confirm }).await?;
    ok()
}
#[derive(Deserialize)]
struct Shares {
    shares: Vec<Share>,
    password: Option<String>,
}
async fn shares(Json(b): Json<Shares>) -> R {
    helper(Request::Shares { shares: b.shares, password: b.password }).await?;
    ok()
}

pub async fn alerts(app: &App) -> Vec<Value> {
    let mut a = vec![];
    let mut add = |level: &str, title: String, page: &str| a.push(json!({ "level": level, "title": title, "page": page }));
    if !common::seal::ready() {
        add("bad", "The stored passwords belong to another board. Enter the recovery key.".into(), "security");
    }
    if crate::guard::altered() {
        add("bad", "The log of changes was altered from outside.".into(), "users");
    }
    let hot = hw::temperatures().into_iter().max_by(|a, b| a.celsius.total_cmp(&b.celsius));
    if let Some(t) = hot.filter(|t| t.celsius >= 75.0) {
        add(if t.celsius >= 85.0 { "bad" } else { "warn" }, format!("{} is at {:.0} °C. The board slows down from 75 °C.", t.name, t.celsius), "temperatures");
    }
    for (name, path) in [("Data storage", common::apps_dir()), ("The system slot", "/".into())] {
        if let Some(s) = hw::space(&path).filter(|s| s.total > 0) {
            let used = 100 - s.available * 100 / s.total;
            if used >= 90 {
                add(if used >= 96 { "bad" } else { "warn" }, format!("{name} is {used}% full."), "storage");
            }
        }
    }
    let places: Places = saved("places.json");
    for k in saved::<Vec<Drive>>("drives.json") {
        let gone = missing_from(&k, &places);
        if !gone.is_empty() {
            add("bad", format!("The drive {} is not connected. It holds: {}.", k.dir, gone.join(", ")), "storage");
        }
    }
    for (dir, r) in remotes().into_iter().filter(|(_, r)| r.error.is_some()) {
        add("warn", format!("The remote drive {} is not connected: {}.", dir, r.error.unwrap_or_default()), "storage");
    }
    if saved::<DiskMemory>("disk-memory.json").on && hw::disk_memory().is_none() {
        add("warn", "Disk memory is switched on, but its drive is not connected.".into(), "storage");
    }
    let m = hw::memory();
    if m.total > 0 && m.available * 100 / m.total < 7 {
        add("warn", format!("Only {} MB of memory is available.", m.available >> 20), "memory");
    }
    for u in units("*.service").await.unwrap_or_default().iter().filter(|u| u["ActiveState"] == "failed") {
        let app = u["Id"].strip_prefix("nuvora-app-");
        add("bad", format!("{} has failed.", u["Description"]), if app.is_some() { "apps" } else { "services" });
    }
    let probe = app.metrics.probe.read().unwrap().clone();
    if probe["reboot_needed"] == true {
        add("info", "An update is ready. Restart to use it.".into(), "updates");
    }
    if let Ok(s) = helper(Request::UpdateStatus).await {
        if let Some(f) = s["failed_slot"].as_str() {
            add("bad", format!("The last update did not start, so slot {f} was left and the previous version restored."), "updates");
        }
    }
    if app.db.get::<Value>("backup")["enabled"] != true && !crate::apps::installed_ids().is_empty() {
        add("info", "No backup schedule is set.".into(), "backups");
    }
    a
}
/// What the display and the text console may show without a sign-in. Kept in memory, not on the card.
pub async fn share(app: Arc<App>) {
    loop {
        let mut a: Vec<(String, String)> = alerts(&app).await.iter().map(|a| (a["level"].as_str().unwrap_or("").to_owned(), a["title"].as_str().unwrap_or("").to_owned())).collect();
        a.sort_by_key(|(l, _)| match l.as_str() { "bad" => 0, "warn" => 1, _ => 2 });
        let targets = units("nuvora-app-*.service").await.unwrap_or_default();
        let on = |id: &str| targets.iter().any(|u| u["ActiveState"] == "active" && u["Id"].strip_prefix("nuvora-app-").is_some_and(|r| r.starts_with(id)));
        let ids = crate::apps::installed_ids();
        let s = common::screen::Shared { setup: crate::auth::needs_setup(), running: ids.iter().filter(|i| on(i)).count() as u32, installed: ids.len() as u32, authority: app.tls.fingerprint(), alerts: a };
        let f = common::screen::shared_file();
        let tmp = f.with_extension("new");
        if std::fs::write(&tmp, serde_json::to_vec(&s).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
        // The setup page has to go away soon after the account was made.
        tokio::time::sleep(std::time::Duration::from_secs(if s.setup { 5 } else { 60 })).await;
    }
}
async fn get_alerts(State(app): S) -> R {
    Ok(Json(json!(alerts(&app).await)))
}

async fn settings(State(app): S) -> R {
    let t: Tuning = saved("tuning.json");
    let zones = command("timedatectl", &["list-timezones", "--no-pager"], 10).await.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default();
    let notify: Value = app.db.get("notify");
    Ok(Json(json!({
        "hostname": hw::read("/etc/hostname"),
        "timezone": std::fs::read_to_string(common::state_dir().join("system/timezone")).unwrap_or_else(|_| "UTC".into()).trim(),
        "timezones": zones, "tuning": t, "governors": hw::cpu().governors, "governor": hw::cpu().governor,
        "tunable": { "cpu": hw::cpu(), "gpu": hw::gpu(), "npu": hw::npu(),
            "kernel": common::proto::KERNEL.iter().map(|(n, lo, hi)| json!({ "name": n, "min": lo, "max": hi, "now": hw::read(&format!("/proc/sys/{}", n.replace('.', "/"))).and_then(|v| v.parse::<i64>().ok()) })).collect::<Vec<_>>() },
        "ssh_keys": helper(Request::SshKeys { keys: None }).await.unwrap_or(Value::Null),
        "notify": { "kind": notify["kind"], "url_set": notify["url"].as_str().is_some_and(|u| !u.is_empty()) },
        "locale": app.db.get::<Option<String>>("locale"),
        "https": { "fingerprint": app.tls.fingerprint(), "plain_programs": app.db.get::<bool>("plain_programs") },
    })))
}
#[derive(Deserialize)]
struct Settings {
    hostname: Option<String>,
    timezone: Option<String>,
    tuning: Option<Tuning>,
    ssh_keys: Option<Vec<String>>,
    notify: Option<Value>,
    locale: Option<String>,
    /// Tokens and web hooks may arrive without encryption.
    plain_programs: Option<bool>,
}
async fn set_settings(State(app): S, Extension(w): crate::auth::Me, Json(b): Json<Settings>) -> R {
    // An SSH key signs in as the administrator of the whole system.
    if b.ssh_keys.is_some() || b.plain_programs.is_some() {
        let w = w.filter(|w| w.rights.owner && w.person()).ok_or(E(axum::http::StatusCode::FORBIDDEN, "Only an owner can change this.".into()))?;
        crate::second::ask_again(&app, &w)?;
    }
    if let Some(p) = b.plain_programs {
        app.db.set("plain_programs", &p)?;
    }
    if b.hostname.is_some() || b.timezone.is_some() {
        helper(Request::HostSet { hostname: b.hostname, timezone: b.timezone }).await?;
    }
    if let Some(tuning) = b.tuning {
        helper(Request::TuningSet { tuning }).await?;
    }
    if b.ssh_keys.is_some() {
        helper(Request::SshKeys { keys: b.ssh_keys }).await?;
    }
    if let Some(mut n) = b.notify {
        if n["kind"] == "telegram" && n["token"].is_string() {
            let (token, chat) = (n["token"].as_str().unwrap_or(""), n["chat"].as_str().unwrap_or("").trim());
            if !token.contains(':') || !token.bytes().all(|b| b.is_ascii_alphanumeric() || b":_-".contains(&b)) || chat.is_empty() {
                return Err(anyhow::anyhow!("Enter the token from @BotFather and the number of your chat.").into());
            }
            n = json!({ "kind": "telegram", "url": format!("https://api.telegram.org/bot{token}/sendMessage"), "chat": chat });
        }
        let url = n["url"].as_str().unwrap_or("");
        if n["kind"] == "discord" && !crate::jobs::discord_hook(url) {
            return Err(anyhow::anyhow!("Copy the whole web hook address from Discord. It starts with https://discord.com/api/webhooks/").into());
        }
        if !url.is_empty() && !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(anyhow::anyhow!("The address must start with https:// or http://").into());
        }
        app.db.set("notify", &n)?;
    }
    if let Some(l) = b.locale {
        app.db.set("locale", &l)?;
    }
    ok()
}
/// The display's settings, and the picture it shows now.
async fn panel() -> R {
    let live: Value = std::fs::read("/run/nuvora-panel/frame.json").ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let ready = std::path::Path::new("/run/nuvora/panel.json").exists();
    Ok(Json(json!({ "saved": saved::<Panel>("panel.json"), "running": ready && live["frame"].as_str().is_some_and(|f| !f.is_empty()), "frame": live["frame"], "error": live["error"] })))
}
async fn set_panel(Json(panel): Json<Panel>) -> R {
    Ok(Json(helper(Request::PanelSet { panel }).await?))
}
async fn power(Path(what): Path<String>) -> R {
    helper(match what.as_str() {
        "reboot" => Request::Reboot,
        "poweroff" => Request::PowerOff,
        _ => return Err(crate::not_found("That action")),
    })
    .await?;
    ok()
}

fn update_dir() -> std::path::PathBuf {
    common::state_dir().join("state/updates")
}
async fn updates() -> R {
    Ok(Json(helper(Request::UpdateStatus).await?))
}
/// Save a stream to disk without holding it in memory.
const STALLED: std::time::Duration = std::time::Duration::from_secs(60);

/// Download a large file. After a broken or stalled connection it continues where it stopped.
/// `tick` gets the bytes so far and the full size (0 = unknown). Nothing is left behind on failure.
pub async fn fetch_file(http: &reqwest::Client, url: &str, to: &std::path::Path, mut tick: impl FnMut(u64, u64)) -> Result<u64> {
    let _ = tokio::fs::remove_file(to).await;
    let (mut size, mut idle) = (0, 0);
    loop {
        let have = tokio::fs::metadata(to).await.map(|m| m.len()).unwrap_or(0);
        let r = fetch_part(http, url, to, have, &mut size, &mut tick).await;
        let now = tokio::fs::metadata(to).await.map(|m| m.len()).unwrap_or(0);
        let e = match r {
            Ok(n) if size == 0 || n == size => return Ok(n),
            Ok(_) => anyhow::anyhow!("The download stopped early."),
            Err(e) => e,
        };
        // Give up only when several tries in a row bring nothing new.
        idle = if now > have { 0 } else { idle + 1 };
        let refused = e.downcast_ref::<reqwest::Error>().and_then(|e| e.status()).is_some_and(|s| s.is_client_error());
        if idle == 5 || refused || (size > 0 && now > size) {
            let _ = tokio::fs::remove_file(to).await;
            return Err(e);
        }
        tokio::time::sleep(std::time::Duration::from_secs(1 + 2 * idle)).await;
    }
}
async fn fetch_part(http: &reqwest::Client, url: &str, to: &std::path::Path, have: u64, size: &mut u64, tick: &mut impl FnMut(u64, u64)) -> Result<u64> {
    let mut q = http.get(url);
    if have > 0 {
        q = q.header("Range", format!("bytes={have}-"));
    }
    let r = tokio::time::timeout(STALLED, q.send()).await.map_err(|_| anyhow::anyhow!("The server does not answer."))??.error_for_status()?;
    // A server that ignores the range sends everything again.
    let from = if r.status() == reqwest::StatusCode::PARTIAL_CONTENT { have } else { 0 };
    let full = r.content_length().map_or(0, |n| n + from);
    if from > 0 && *size > 0 && full != *size {
        anyhow::bail!("The file changed on the server during the download.");
    }
    *size = full;
    if common::hw::space(to.parent().unwrap_or(to)).is_some_and(|s| s.available < full - from + (512 << 20)) {
        anyhow::bail!("There is not enough free space for this download.");
    }
    let f = tokio::fs::OpenOptions::new().create(true).write(true).append(from > 0).truncate(from == 0).open(to).await?;
    append_stream(&mut Box::pin(r.bytes_stream()), f, from, &mut |n| tick(n, full)).await
}

pub async fn save_stream(mut s: impl Stream<Item = Result<axum::body::Bytes, impl Into<anyhow::Error>>> + Unpin, to: &std::path::Path, mut tick: impl FnMut(u64)) -> Result<u64> {
    let f = tokio::fs::File::create(to).await?;
    append_stream(&mut s, f, 0, &mut tick).await
}
/// How much of a transfer may wait in memory for the disk.
const PART: u64 = 8 << 20;
/// Add a stream to `f`, which already holds `n` bytes. A connection that stops moving is an error, not an endless wait.
/// The sender waits while the disk catches up.
async fn append_stream(s: &mut (impl Stream<Item = Result<axum::body::Bytes, impl Into<anyhow::Error>>> + Unpin), f: tokio::fs::File, mut n: u64, tick: &mut impl FnMut(u64)) -> Result<u64> {
    use tokio::io::AsyncWriteExt;
    let disk = Arc::new(f.try_clone().await?.into_std().await);
    let mut safe = n;
    let mut f = tokio::io::BufWriter::with_capacity(1 << 18, f);
    let end = loop {
        match tokio::time::timeout(STALLED, s.next()).await {
            Err(_) => break Err(anyhow::anyhow!("The transfer stopped moving.")),
            Ok(None) => break Ok(()),
            Ok(Some(Err(e))) => break Err(e.into()),
            Ok(Some(Ok(c))) => {
                n += c.len() as u64;
                f.write_all(&c).await?;
                if n - safe >= PART {
                    f.flush().await?;
                    let (disk, from) = (disk.clone(), safe);
                    tokio::task::spawn_blocking(move || common::to_disk(&disk, from, n)).await??;
                    safe = n;
                }
                tick(n);
            }
        }
    };
    // Also after an error, so that the next try can continue from here.
    f.flush().await?;
    f.get_ref().sync_all().await?;
    end.map(|()| n)
}
async fn upload_update(State(app): S, body: Body) -> R {
    tokio::fs::create_dir_all(update_dir()).await?;
    let f = update_dir().join("upload.update");
    save_stream(body.into_data_stream(), &f, |_| ()).await?;
    let file = f.to_string_lossy().into_owned();
    Ok(Json(json!({ "job": app.clone().helper_job("Install system update", "update", Request::UpdateInstall { file }) })))
}
async fn check_update() -> R {
    Ok(Json(helper(Request::UpdateCheck).await?))
}
async fn fetch_update(State(app): S) -> R {
    Ok(Json(json!({ "job": app.clone().helper_job("Download and install system update", "update", Request::UpdateFetch) })))
}
#[derive(Deserialize)]
struct Token {
    token: String,
}
async fn update_token(Json(b): Json<Token>) -> R {
    helper(Request::UpdateToken { token: b.token }).await?;
    ok()
}
async fn rollback() -> R {
    helper(Request::UpdateRollback).await?;
    ok()
}
/// Text report for a bug report, with secrets and addresses removed.
async fn diagnostics() -> Result<String, E> {
    let o = command("nuvora-diag", &["report"], 60).await?;
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/overview", get(get_overview))
        .route("/history", get(history))
        .route("/events", get(events))
        .route("/hardware", get(hardware))
        .route("/hardware/test", post(hardware_test))
        .route("/services", get(services))
        .route("/services/{unit}/{action}", post(service_action))
        .route("/storage", get(storage))
        .route("/storage/drive", post(drive))
        .route("/storage/remote", get(remote_list).put(remote_set))
        .route("/storage/remote/{dir}", delete(remote_remove))
        .route("/storage/remote-identity", post(remote_identity))
        .route("/storage/move", post(relocate))
        .route("/storage/install", get(install_targets).post(install))
        .route("/storage/memory", put(disk_memory))
        .route("/storage/smart/{disk}", get(smart))
        .route("/storage/shares", put(shares))
        .route("/alerts", get(get_alerts))
        .route("/settings", get(settings).post(set_settings))
        .route("/panel", get(panel).put(set_panel))
        .route("/power/{what}", post(power))
        .route("/updates", get(updates))
        .route("/updates/upload", post(upload_update).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/updates/check", post(check_update))
        .route("/updates/token", post(update_token))
        .route("/updates/install", post(fetch_update))
        .route("/updates/rollback", post(rollback))
        .route("/diagnostics", get(diagnostics))
}

#[cfg(test)]
mod download_tests {
    use super::*;
    use std::io::{Read, Write};

    /// A server that cuts every connection after 40,000 bytes.
    fn flaky(data: Vec<u8>, ranges: bool) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = [0; 2048];
                let n = s.read(&mut b).unwrap();
                let head = String::from_utf8_lossy(&b[..n]).to_lowercase();
                let from = head.split("bytes=").nth(1).filter(|_| ranges).map_or(0, |x| x.split('-').next().unwrap().parse::<usize>().unwrap());
                let code = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len() - from);
                let _ = s.write_all(&data[from..data.len().min(from + 40_000)]);
            }
        });
        url
    }
    #[tokio::test]
    async fn continues_after_a_broken_connection() {
        let data: Vec<u8> = (0..100_000u32).map(|n| (n * 7 / 3) as u8).collect();
        let to = std::env::temp_dir().join(format!("nuvora-fetch-{}", std::process::id()));
        let n = fetch_file(&reqwest::Client::new(), &flaky(data.clone(), true), &to, |_, _| ()).await.unwrap();
        assert_eq!(n, 100_000);
        assert!(std::fs::read(&to).unwrap() == data);
        std::fs::remove_file(&to).unwrap();
    }
    #[tokio::test]
    async fn large_files_arrive_complete() {
        // More than two parts, in pieces that do not fit them, and added to something that is there already.
        let data: Vec<u8> = (0..20_000_003u32).map(|n| (n * 31 / 7) as u8).collect();
        let to = std::env::temp_dir().join(format!("nuvora-parts-{}", std::process::id()));
        std::fs::write(&to, &data[..5]).unwrap();
        let f = tokio::fs::OpenOptions::new().append(true).open(&to).await.unwrap();
        let pieces: Vec<_> = data[5..].chunks(70_001).map(|c| Ok::<_, anyhow::Error>(axum::body::Bytes::copy_from_slice(c))).collect();
        let mut seen = 0;
        let n = append_stream(&mut futures_util::stream::iter(pieces), f, 5, &mut |n| seen = n).await.unwrap();
        assert_eq!((n, seen), (20_000_003, 20_000_003));
        assert!(std::fs::read(&to).unwrap() == data);
        std::fs::remove_file(&to).unwrap();
    }
    #[tokio::test]
    async fn gives_up_and_cleans_up() {
        let to = std::env::temp_dir().join(format!("nuvora-fetch-no-{}", std::process::id()));
        assert!(fetch_file(&reqwest::Client::new(), &flaky(vec![1; 100_000], false), &to, |_, _| ()).await.is_err());
        assert!(!to.exists());
    }
}
