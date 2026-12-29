//! App catalogue, installs, backups and app databases.
use crate::rights::{DO, SEE};
use crate::{App, E, R, S, helper, ok};
use anyhow::Result;
use axum::extract::{Path, Query, State};
use axum::{Extension, Json, Router, routing::*};
use common::manifest::{App as Manifest, Installed, Method};
use common::proto::{Request, installed};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// An installed app with the manifest of its version.
pub fn current(id: &str) -> Result<(Manifest, Installed)> {
    let i = installed(id).ok_or_else(|| anyhow::anyhow!("This app is not installed."))?;
    Ok((Manifest::load_installed(id, &i)?, i))
}
fn catalogue() -> Result<Vec<Manifest>> {
    let mut v = Manifest::load_all(&common::share_dir().join("applications"))?;
    v.extend(Manifest::load_own());
    Ok(v)
}
pub fn installed_ids() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(common::state_dir().join("system/apps"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_string_lossy().strip_suffix(".json")?.to_owned()))
        .collect();
    v.sort();
    v
}
pub fn outdated(auto_only: bool) -> Vec<String> {
    installed_ids()
        .into_iter()
        .filter(|id| {
            let (Ok(m), Some(i)) = (Manifest::load(id), installed(id)) else { return false };
            m.version != i.version && (!auto_only || i.auto_update)
        })
        .collect()
}

/// `m` describes what runs now, `newest` is the version in the catalogue.
fn view(m: &Manifest, newest: &str, inst: Option<&Installed>, units: &[HashMap<String, String>]) -> Value {
    let mine: Vec<Value> = m.unit_names().iter().filter_map(|n| units.iter().find(|u| u.get("Id") == Some(n))).map(crate::system::unit_json).collect();
    let state = match inst {
        None => "available",
        Some(_) if mine.iter().any(|u| u["state"] == "failed") => "failed",
        Some(_) if !mine.is_empty() && mine.iter().all(|u| u["state"] == "active") => "running",
        Some(_) if mine.iter().any(|u| matches!(u["state"].as_str(), Some("activating" | "active"))) => "starting",
        Some(_) => "stopped",
    };
    let secret: Vec<&str> = m.setting.iter().filter(|s| s.secret).map(|s| s.key.as_str()).collect();
    json!({
        "id": m.id, "name": m.name, "category": m.category, "summary": m.summary, "licence": m.licence, "website": m.website,
        "method": m.method, "port": m.port, "path": m.path, "local": m.local, "tcp": m.tcp, "udp": m.udp, "ram_mb": m.ram_mb, "disk_mb": m.disk_mb, "notice": m.notice, "accept": m.accept,
        "has_login": m.login.is_some(), "has_data": m.method != Method::System, "settings": m.setting, "version": newest, "state": state, "services": mine,
        "memory": mine.iter().filter_map(|u| u["memory"].as_u64()).sum::<u64>()
            // Containers that an app starts itself run in a slice of its own.
            + if mine.is_empty() { 0 } else { crate::system::used(&format!("nuvora.slice/nuvora-{}.slice", m.id)).unwrap_or(0) },
        "installed": inst.map(|i| json!({ "version": i.version, "gate": crate::gate::level(m, i), "enabled": i.enabled, "previous": i.previous, "auto_update": i.auto_update, "outdated": i.version != newest,
            // Secret settings are write-only: the dashboard only learns whether one is set.
            "settings": i.settings.iter().map(|(k, v)| (k.clone(), if secret.contains(&k.as_str()) { json!({ "set": !v.is_empty() }) } else { json!(v) })).collect::<BTreeMap<_, _>>() })),
    })
}
pub async fn all() -> Result<Vec<Value>> {
    let mut units = crate::system::units("nuvora-app-*").await?;
    let list = catalogue()?;
    for u in list.iter().filter(|m| m.method == Method::System && installed(&m.id).is_some()).flat_map(|m| &m.units) {
        units.extend(crate::system::units(u).await?);
    }
    Ok(list
        .iter()
        .map(|m| {
            let inst = installed(&m.id);
            let now = inst.as_ref().and_then(|i| Manifest::load_installed(&m.id, i).ok());
            view(now.as_ref().unwrap_or(m), &m.version, inst.as_ref(), &units)
        })
        .collect())
}
async fn list(Extension(w): crate::auth::Me) -> R {
    let r = w.map(|w| w.rights).unwrap_or_default();
    let mut v = all().await?;
    v.retain(|a| r.app(a["id"].as_str().unwrap_or("")) >= SEE);
    for a in v.iter_mut().filter(|a| r.app(a["id"].as_str().unwrap_or("")) < DO && a["installed"].is_object()) {
        a["installed"]["settings"] = json!({});
    }
    Ok(Json(json!(v)))
}
#[derive(Deserialize)]
struct Install {
    #[serde(default)]
    settings: BTreeMap<String, String>,
}
fn free(app: &App, id: &str) -> Result<Manifest> {
    let m = Manifest::load(id)?;
    if app.jobs.busy(id) {
        anyhow::bail!("{} is already being changed.", m.name);
    }
    Ok(m)
}
async fn install(State(app): S, Path(id): Path<String>, Json(b): Json<Install>) -> R {
    let m = free(&app, &id)?;
    Ok(Json(json!({ "job": app.helper_job(&format!("Install {}", m.name), &id, Request::AppInstall { id: id.clone(), settings: b.settings }) })))
}
#[derive(Deserialize)]
struct Remove {
    #[serde(default)]
    delete_data: bool,
    #[serde(default)]
    confirm: String,
}
async fn remove(State(app): S, Path(id): Path<String>, Json(b): Json<Remove>) -> R {
    let m = free(&app, &id)?;
    if b.delete_data && b.confirm != "delete" {
        return Err(anyhow::anyhow!("Type \"delete\" to remove the app's data.").into());
    }
    Ok(Json(json!({ "job": app.helper_job(&format!("Remove {}", m.name), &id, Request::AppRemove { id: id.clone(), delete_data: b.delete_data }) })))
}
#[derive(Deserialize)]
struct Gate {
    gate: String,
}
async fn gate(Path(id): Path<String>, Json(b): Json<Gate>) -> R {
    helper(Request::AppGate { id, gate: b.gate }).await?;
    ok()
}
async fn act(State(app): S, Path((id, what)): Path<(String, String)>) -> R {
    let m = free(&app, &id)?;
    let (title, req) = match what.as_str() {
        "update" => ("Update", Request::AppUpdate { id: id.clone() }),
        "rollback" => ("Roll back", Request::AppRollback { id: id.clone() }),
        "enable" => ("Turn on", Request::AppEnable { id: id.clone(), enabled: true }),
        "disable" => ("Turn off", Request::AppEnable { id: id.clone(), enabled: false }),
        a => ("Restart", Request::AppAction { id: id.clone(), action: crate::system::parse_action(a)? }),
    };
    Ok(Json(json!({ "job": app.helper_job(&format!("{title} {}", m.name), &id, req) })))
}
#[derive(Deserialize)]
struct Settings {
    #[serde(default)]
    settings: BTreeMap<String, String>,
    auto_update: Option<bool>,
}
async fn settings(Path(id): Path<String>, Json(b): Json<Settings>) -> R {
    helper(Request::AppSettings { id, settings: b.settings, auto_update: b.auto_update }).await?;
    ok()
}
/// A POST, so that showing a password is recorded in the audit log.
async fn login(Path(id): Path<String>) -> R {
    Ok(Json(helper(Request::AppLogin { id }).await?))
}
async fn update_all(State(app): S) -> R {
    let jobs: Vec<u64> = outdated(false).into_iter().filter(|id| !app.jobs.busy(id)).map(|id| app.clone().helper_job(&format!("Update {id}"), &id, Request::AppUpdate { id: id.clone() })).collect();
    Ok(Json(json!({ "jobs": jobs })))
}
async fn media_link(State(app): S) -> R {
    Ok(Json(json!({ "job": app.helper_job("Connect the media apps", "media", Request::MediaLink) })))
}

async fn databases(Path(id): Path<String>) -> R {
    Ok(Json(helper(Request::AppDatabases { id }).await?))
}
#[derive(Deserialize)]
struct Sql {
    path: String,
    #[serde(default)]
    sql: String,
}
async fn query(Path(id): Path<String>, Json(b): Json<Sql>) -> R {
    Ok(Json(helper(Request::AppDatabaseQuery { id, path: b.path, sql: b.sql }).await?))
}

async fn backups(State(app): S, Query(q): Query<HashMap<String, String>>) -> R {
    let schedule: Value = app.db.get("backup");
    let dest = q.get("dest").cloned().unwrap_or_else(|| schedule["dest"].as_str().unwrap_or("").to_owned());
    let files = helper(Request::BackupList { dest: dest.clone() }).await;
    Ok(Json(json!({ "schedule": schedule, "last": app.db.get::<Value>("backup_last"), "dest": dest, "autoupdate": app.db.get::<Value>("autoupdate"),
        "files": files.as_ref().unwrap_or(&Value::Null), "error": files.as_ref().err().map(|e| e.to_string()) })))
}
#[derive(Deserialize)]
struct Schedule {
    enabled: bool,
    at: String,
    #[serde(default)]
    dest: String,
    #[serde(default = "three")]
    keep: u32,
    #[serde(default)]
    skip: Vec<String>,
}
fn three() -> u32 {
    3
}
async fn set_schedule(State(app): S, Json(b): Json<Schedule>) -> R {
    if crate::jobs::minutes(&b.at).is_none() || !(1..=60).contains(&b.keep) {
        return Err(anyhow::anyhow!("Give the time as HH:MM and keep 1 to 60 backups.").into());
    }
    app.db.set("backup", &json!({ "enabled": b.enabled, "at": b.at, "dest": b.dest, "keep": b.keep, "skip": b.skip }))?;
    ok()
}
async fn set_autoupdate(State(app): S, Json(b): Json<Schedule>) -> R {
    if crate::jobs::minutes(&b.at).is_none() {
        return Err(anyhow::anyhow!("Give the time as HH:MM.").into());
    }
    app.db.set("autoupdate", &json!({ "enabled": b.enabled, "at": b.at }))?;
    ok()
}
#[derive(Deserialize)]
struct Backup {
    #[serde(default)]
    id: String,
    #[serde(default)]
    dest: String,
    #[serde(default)]
    file: String,
}
async fn backup_now(State(app): S, Json(b): Json<Backup>) -> R {
    let keep = app.db.get::<Value>("backup")["keep"].as_u64().unwrap_or(3) as u32;
    if b.id.is_empty() {
        crate::jobs::backup_all(app.clone(), &json!({ "dest": b.dest, "keep": keep }));
        return ok();
    }
    let m = free(&app, &b.id)?;
    Ok(Json(json!({ "job": app.helper_job(&format!("Back up {}", m.name), &b.id, Request::BackupRun { id: b.id.clone(), dest: b.dest, keep }) })))
}
/// An app of the owner's own that was removed. Only its backup still says what it was.
fn gone(id: &str) -> bool {
    Manifest::is_own(id) && !Manifest::catalogue_file(id).exists()
}
async fn restore(State(app): S, Json(b): Json<Backup>) -> R {
    let name = if gone(&b.id) && !app.jobs.busy(&b.id) { b.id.clone() } else { free(&app, &b.id)?.name };
    Ok(Json(json!({ "job": app.helper_job(&format!("Restore {name}"), &b.id, Request::BackupRestore { id: b.id.clone(), dest: b.dest, file: b.file }) })))
}

/// Download one backup, for example to keep it somewhere else.
async fn backup_file(Query(b): Query<Backup>) -> Result<axum::response::Response, E> {
    let v = helper(Request::BackupExport { id: b.id, dest: b.dest, file: b.file.clone() }).await?;
    let path = v.as_str().unwrap_or("");
    let f = tokio::fs::File::open(path).await?;
    // The open file stays readable until the download ends; its name is not needed any more.
    tokio::fs::remove_file(path).await?;
    let len = f.metadata().await?.len();
    Ok(axum::response::Response::builder()
        .header("content-type", "application/zstd")
        .header("content-length", len)
        .header("content-disposition", format!("attachment; filename=\"{}\"", b.file))
        .header("cache-control", "no-store")
        .body(axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(f)))?)
}
async fn backup_upload(Query(b): Query<Backup>, body: axum::body::Body) -> R {
    if !gone(&b.id) {
        Manifest::load(&b.id).map_err(|_| crate::not_found("That app"))?;
    }
    let path = crate::platform::upload_file(body, "backup").await?;
    let r = helper(Request::BackupImport { id: b.id, path: path.to_string_lossy().into_owned() }).await;
    let _ = tokio::fs::remove_file(&path).await;
    Ok(Json(r?))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/apps", get(list))
        .route("/apps/update-all", post(update_all))
        .route("/apps/media-link", post(media_link))
        .route("/apps/{id}/install", post(install))
        .route("/apps/{id}/remove", post(remove))
        .route("/apps/{id}/settings", post(settings))
        .route("/apps/{id}/gate", put(gate))
        .route("/apps/{id}/login", post(login))
        .route("/apps/{id}/databases", get(databases))
        .route("/apps/{id}/query", post(query))
        .route("/apps/{id}/{action}", post(act))
        .route("/backups", get(backups).post(backup_now))
        .route("/backups/schedule", put(set_schedule))
        .route("/backups/restore", post(restore))
        .route("/backups/file", get(backup_file).put(backup_upload).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/apps-autoupdate", put(set_autoupdate))
}
