//! Overview, hardware, services, storage, updates and host settings.
use crate::{App, E, R, S, command, helper, ok};
use anyhow::Result;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::{Json, Router, routing::*};
use common::hw;
use common::proto::{Action, Request, Share, Tuning};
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
async fn events(State(app): S) -> Sse<impl Stream<Item = Result<Event, axum::Error>>> {
    let live = futures_util::stream::unfold(app.metrics.live.subscribe(), |mut rx| async move {
        rx.changed().await.ok()?;
        let v = rx.borrow_and_update().clone();
        Some((Event::default().event("live").json_data(v), rx))
    });
    let jobs = futures_util::stream::unfold(app.jobs.events.subscribe(), |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(j) => return Some((Event::default().event("job").json_data(j), rx)),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(futures_util::stream::select(live, jobs)).keep_alive(KeepAlive::default())
}

async fn hardware(State(app): S) -> R {
    let probe = app.metrics.probe.read().unwrap().clone();
    let lib = |p: &str| std::path::Path::new(p).exists();
    Ok(Json(json!({
        "board": hw::board(), "kernel": hw::kernel(), "cpu": hw::cpu(), "memory": hw::memory(),
        "gpu": { "engine": hw::gpu(), "nodes": hw::list("/dev/dri") },
        "npu": { "engine": hw::npu(), "driver": probe["npu_driver"], "load": probe["npu_load"], "runtime": lib("/usr/lib/librknnrt.so") },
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
    let o = command("lsblk", &["-J", "-b", "-o", "NAME,PATH,SIZE,TYPE,FSTYPE,LABEL,PARTLABEL,PARTUUID,MOUNTPOINTS,RM,RO,TRAN,MODEL"], 10).await?;
    let mut v: Value = serde_json::from_slice(&o.stdout)?;
    fn add(v: &mut Value) {
        for d in v.as_array_mut().into_iter().flatten() {
            let m = d["mountpoints"][0].as_str().map(str::to_owned);
            d["space"] = json!(m.and_then(|m| hw::space(m.as_ref())));
            let system = hw::own_partition(d["name"].as_str().unwrap_or(""), d["partuuid"].as_str());
            d["system"] = json!(system);
            add(&mut d["children"]);
            if d["children"].as_array().into_iter().flatten().any(|c| c["system"] == true) {
                d["system"] = json!(true);
            }
        }
    }
    add(&mut v["blockdevices"]);
    let shares: Vec<Share> = saved("shares.json");
    Ok(Json(json!({ "drives": v["blockdevices"], "shares": shares, "samba": common::proto::installed("samba").is_some(), "nfs": common::proto::installed("nfs").is_some() })))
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
    Format { device: String, fs: String, label: String, confirm: String },
}
async fn drive(Json(op): Json<DriveOp>) -> R {
    Ok(Json(
        helper(match op {
            DriveOp::Mount { device } => Request::Mount { device },
            DriveOp::Unmount { device } => Request::Unmount { device },
            DriveOp::Format { device, fs, label, confirm } => Request::Format { device, fs, label, confirm },
        })
        .await?,
    ))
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
        "ssh_keys": helper(Request::SshKeys { keys: None }).await.unwrap_or(Value::Null),
        "notify": { "kind": notify["kind"], "url_set": notify["url"].as_str().is_some_and(|u| !u.is_empty()) },
        "update_url": app.db.get::<String>("update_url"),
        "locale": app.db.get::<Option<String>>("locale"),
    })))
}
#[derive(Deserialize)]
struct Settings {
    hostname: Option<String>,
    timezone: Option<String>,
    tuning: Option<Tuning>,
    ssh_keys: Option<Vec<String>>,
    notify: Option<Value>,
    update_url: Option<String>,
    locale: Option<String>,
}
async fn set_settings(State(app): S, Json(b): Json<Settings>) -> R {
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
        if !url.is_empty() && !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(anyhow::anyhow!("The address must start with https:// or http://").into());
        }
        app.db.set("notify", &n)?;
    }
    if let Some(u) = b.update_url {
        if !u.is_empty() && !u.starts_with("https://") {
            return Err(anyhow::anyhow!("Use an https:// address for updates.").into());
        }
        app.db.set("update_url", &u)?;
    }
    if let Some(l) = b.locale {
        app.db.set("locale", &l)?;
    }
    ok()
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
async fn updates(State(app): S) -> R {
    let mut v = helper(Request::UpdateStatus).await?;
    v["update_url"] = json!(app.db.get::<String>("update_url"));
    Ok(Json(v))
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
/// Add a stream to `f`, which already holds `n` bytes. A connection that stops moving is an error, not an endless wait.
async fn append_stream(s: &mut (impl Stream<Item = Result<axum::body::Bytes, impl Into<anyhow::Error>>> + Unpin), f: tokio::fs::File, mut n: u64, tick: &mut impl FnMut(u64)) -> Result<u64> {
    use tokio::io::AsyncWriteExt;
    let mut f = tokio::io::BufWriter::with_capacity(1 << 18, f);
    let end = loop {
        match tokio::time::timeout(STALLED, s.next()).await {
            Err(_) => break Err(anyhow::anyhow!("The transfer stopped moving.")),
            Ok(None) => break Ok(()),
            Ok(Some(Err(e))) => break Err(e.into()),
            Ok(Some(Ok(c))) => {
                n += c.len() as u64;
                f.write_all(&c).await?;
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
/// The address returns `{"version": "...", "url": "https://..."}`.
async fn check_update(State(app): S) -> R {
    let u: String = app.db.get("update_url");
    if u.is_empty() {
        return Err(anyhow::anyhow!("Set an update address first, or upload an update file.").into());
    }
    let v: Value = app.http.get(&u).send().await?.error_for_status()?.json().await?;
    let version = v["version"].as_str().unwrap_or("").to_owned();
    Ok(Json(json!({ "version": version, "newer": Some(&version) != common::release("NUVORA_VERSION").as_ref() })))
}
async fn fetch_update(State(app): S) -> R {
    let u: String = app.db.get("update_url");
    let app2 = app.clone();
    let id = app.jobs.start("Download and install system update", "update", move |job| async move {
        let v: Value = app2.http.get(&u).send().await?.error_for_status()?.json().await?;
        let url = v["url"].as_str().filter(|u| u.starts_with("https://")).ok_or(anyhow::anyhow!("The update address gave no download"))?.to_owned();
        tokio::fs::create_dir_all(update_dir()).await?;
        let f = update_dir().join("download.update");
        let j = job.clone();
        let mut last = 101;
        fetch_file(&app2.http, &url, &f, move |n, size| {
            let pc = if size > 0 { (n * 100 / size) as u8 } else { 0 };
            if pc != last {
                last = pc;
                j.say("Downloading", Some(pc));
            }
        })
        .await?;
        let r = job.helper(Request::UpdateInstall { file: f.to_string_lossy().into_owned() }).await;
        let _ = tokio::fs::remove_file(&f).await;
        r
    });
    Ok(Json(json!({ "job": id })))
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
        .route("/storage/smart/{disk}", get(smart))
        .route("/storage/shares", put(shares))
        .route("/alerts", get(get_alerts))
        .route("/settings", get(settings).post(set_settings))
        .route("/power/{what}", post(power))
        .route("/updates", get(updates))
        .route("/updates/upload", post(upload_update).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/updates/check", post(check_update))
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
    async fn gives_up_and_cleans_up() {
        let to = std::env::temp_dir().join(format!("nuvora-fetch-no-{}", std::process::id()));
        assert!(fetch_file(&reqwest::Client::new(), &flaky(vec![1; 100_000], false), &to, |_, _| ()).await.is_err());
        assert!(!to.exists());
    }
}
