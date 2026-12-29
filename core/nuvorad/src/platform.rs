//! Sites, deployments, documents, cameras, other NuvoraOS machines and the inbox.
use crate::system::{parse_action, save_stream, saved};
use crate::{App, E, R, S, helper, not_found, ok};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json, Router, routing::*};
use common::proto::{Deployment, Request, Site};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Host names that Caddy serves with a certificate.
pub fn https_host(host: &str) -> bool {
    let s: Value = saved("sites.json");
    common::proto::installed("caddy").is_some_and(|i| i.enabled)
        && s["sites"].as_array().into_iter().flatten().any(|s| s["host"] == host && s["tls"] != "none")
}
async fn sites() -> R {
    let s: Value = saved("sites.json");
    Ok(Json(json!({ "sites": s["sites"].as_array().cloned().unwrap_or_default(), "email": s["email"], "caddy": common::proto::installed("caddy").is_some() })))
}
#[derive(Deserialize)]
struct Sites {
    sites: Vec<Site>,
    #[serde(default)]
    email: String,
}
async fn set_sites(Json(b): Json<Sites>) -> R {
    helper(Request::SitesSet { sites: b.sites, email: b.email }).await?;
    ok()
}
async fn request_log() -> R {
    Ok(Json(helper(Request::RequestLog { lines: 300 }).await?))
}

/// Deploy hooks: name to token hash. The token is shown once.
type Hooks = HashMap<String, String>;
async fn deployments(State(app): S) -> R {
    let list: Vec<Deployment> = saved("deployments.json");
    let units = crate::system::units("nuvora-deploy-*").await.unwrap_or_default();
    let hooks: Hooks = app.db.get("hooks");
    let v: Vec<Value> = list
        .iter()
        .map(|d| {
            let mut j = json!(d);
            // Values can be secrets, so only the names leave the server.
            j["env"] = d.env.keys().map(|k| (k.clone(), json!(""))).collect();
            j["unit"] = units.iter().find(|u| u["Id"] == format!("nuvora-deploy-{}.service", d.name)).map(crate::system::unit_json).unwrap_or(Value::Null);
            j["hook"] = json!(hooks.contains_key(&d.name));
            j
        })
        .collect();
    let runtimes = std::fs::read_to_string(common::share_dir().join("applications/runtimes.toml")).unwrap_or_default();
    let names: Vec<&str> = runtimes.lines().filter_map(|l| Some(l.strip_prefix("name = \"")?.trim_end_matches('"'))).collect();
    let all = [vec!["static"], names].concat();
    Ok(Json(json!({ "deployments": v, "runtimes": all, "memory_max_mb": common::memory::total_mb() })))
}
fn deploy(app: Arc<App>, mut d: Deployment, zip: Option<String>) -> Result<u64, E> {
    if app.jobs.busy(&format!("deploy-{}", d.name)) {
        return Err(E(StatusCode::CONFLICT, "This deployment is already running.".into()));
    }
    // An empty value means "keep what is stored", because stored values are never shown.
    if let Some(old) = saved::<Vec<Deployment>>("deployments.json").into_iter().find(|o| o.name == d.name) {
        for (k, v) in d.env.iter_mut().filter(|(_, v)| v.is_empty()) {
            *v = old.env.get(k).cloned().unwrap_or_default();
        }
    }
    Ok(app.helper_job(&format!("Deploy {}", d.name), &format!("deploy-{}", d.name), Request::DeploySet { zip, deployment: d }))
}
#[derive(Deserialize)]
struct DeployReq {
    #[serde(flatten)]
    deployment: Deployment,
    upload: Option<String>,
}
fn upload_path(id: &str) -> Option<std::path::PathBuf> {
    (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| common::state_dir().join("state/uploads").join(format!("{id}.zip")))
}
async fn set_deployment(State(app): S, Json(b): Json<DeployReq>) -> R {
    let zip = b.upload.as_deref().map(|u| upload_path(u).ok_or(not_found("That upload"))).transpose()?;
    Ok(Json(json!({ "job": deploy(app, b.deployment, zip.map(|z| z.to_string_lossy().into_owned()))? })))
}
/// Save a request body in the upload folder, which the helper reads from.
pub async fn upload_file(body: Body, ending: &str) -> anyhow::Result<std::path::PathBuf> {
    let dir = common::state_dir().join("state/uploads");
    tokio::fs::create_dir_all(&dir).await?;
    // Uploads are used at once. Clear forgotten ones.
    for e in std::fs::read_dir(&dir)?.flatten() {
        if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t.as_secs() > 3600)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let to = dir.join(format!("{}.{ending}", &crate::auth::random_token()[..16]));
    save_stream(body.into_data_stream(), &to, |_| ()).await?;
    Ok(to)
}
async fn upload(body: Body) -> R {
    let f = upload_file(body, "zip").await?;
    Ok(Json(json!({ "upload": f.file_stem().map(|s| s.to_string_lossy()) })))
}
async fn remove_deployment(State(app): S, Path(name): Path<String>) -> R {
    let mut h: Hooks = app.db.get("hooks");
    h.remove(&name);
    app.db.set("hooks", &h)?;
    helper(Request::DeployRemove { name }).await?;
    ok()
}
async fn deployment_action(State(app): S, Path((name, what)): Path<(String, String)>) -> R {
    match what.as_str() {
        "hook" => {
            let t = crate::auth::random_token();
            let mut h: Hooks = app.db.get("hooks");
            h.insert(name.clone(), crate::auth::sha(&t));
            app.db.set("hooks", &h)?;
            Ok(Json(json!({ "path": format!("/hook/{name}/{t}") })))
        }
        "redeploy" => {
            let d = saved::<Vec<Deployment>>("deployments.json").into_iter().find(|d| d.name == name).ok_or(not_found("That deployment"))?;
            Ok(Json(json!({ "job": deploy(app, d, None)? })))
        }
        a => {
            helper(Request::DeployAction { name, action: parse_action(a)? }).await?;
            ok()
        }
    }
}
/// Called by CI or a Git host after a push.
async fn hook(State(app): S, Path((name, token)): Path<(String, String)>) -> R {
    let h: Hooks = app.db.get("hooks");
    if h.get(&name) != Some(&crate::auth::sha(&token)) {
        return Err(not_found("That hook"));
    }
    let d = saved::<Vec<Deployment>>("deployments.json").into_iter().find(|d| d.name == name).ok_or(not_found("That deployment"))?;
    deploy(app, d, None)?;
    ok()
}

async fn documents(State(app): S, Query(q): Query<HashMap<String, String>>) -> R {
    let c = app.db.lock();
    if let Some(col) = q.get("collection") {
        let mut s = c.prepare("SELECT key,value,updated FROM documents WHERE collection=?1 ORDER BY key LIMIT 1000")?;
        let v: Vec<Value> = s
            .query_map([col], |r| Ok(json!({ "key": r.get::<_, String>(0)?, "value": serde_json::from_str::<Value>(&r.get::<_, String>(1)?).unwrap_or_default(), "updated": r.get::<_, i64>(2)? })))?
            .flatten()
            .collect();
        return Ok(Json(json!(v)));
    }
    let mut s = c.prepare("SELECT collection,count(*) FROM documents GROUP BY collection ORDER BY collection")?;
    let v: Vec<Value> = s.query_map([], |r| Ok(json!({ "name": r.get::<_, String>(0)?, "count": r.get::<_, i64>(1)? })))?.flatten().collect();
    Ok(Json(json!(v)))
}
async fn document(State(app): S, Path((c, k)): Path<(String, String)>) -> R {
    let v: Option<String> = app.db.lock().query_row("SELECT value FROM documents WHERE collection=?1 AND key=?2", [c, k], |r| r.get(0)).optional()?;
    Ok(Json(serde_json::from_str(&v.ok_or(not_found("That document"))?)?))
}
async fn put_document(State(app): S, Path((c, k)): Path<(String, String)>, Json(v): Json<Value>) -> R {
    let t = v.to_string();
    if c.is_empty() || c.len() > 80 || k.is_empty() || k.len() > 200 || t.len() > 1 << 20 {
        return Err(anyhow::anyhow!("Names have up to 80 and 200 characters, and a document up to 1 MB.").into());
    }
    app.db.lock().execute("INSERT INTO documents VALUES(?1,?2,?3,?4) ON CONFLICT DO UPDATE SET value=?3, updated=?4", params![c, k, t, crate::db::now()])?;
    ok()
}
async fn delete_document(State(app): S, Path((c, k)): Path<(String, String)>) -> R {
    app.db.lock().execute("DELETE FROM documents WHERE collection=?1 AND key=?2", [c, k])?;
    ok()
}

/// go2rtc listens on this machine only. Its stream list holds camera passwords, so sources stay here.
const GO2RTC: &str = "http://127.0.0.1:1984/api";
/// USB cameras: a name to show and the address to add them with. The address names the camera, not the
/// socket or the order of plugging in, whenever the camera has an identity of its own.
fn webcams(root: &std::path::Path) -> Vec<(String, String)> {
    let mut out = vec![];
    for e in std::fs::read_dir(root.join("sys/class/video4linux")).into_iter().flatten().flatten() {
        let (p, node) = (e.path(), e.file_name().to_string_lossy().into_owned());
        let read = |f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default().trim().to_owned();
        // A webcam has more than one device file; pictures come from the first. The board's own video units are not USB.
        if read("index") != "0" || !std::fs::canonicalize(&p).is_ok_and(|p| p.to_string_lossy().contains("/usb")) {
            continue;
        }
        let id = std::fs::read_dir(root.join("dev/v4l/by-id")).into_iter().flatten().flatten().find(|l| std::fs::read_link(l.path()).is_ok_and(|t| t.file_name().is_some_and(|f| f == node.as_str())));
        let dev = id.map(|l| format!("/dev/v4l/by-id/{}", l.file_name().to_string_lossy())).unwrap_or(format!("/dev/{node}"));
        if dev.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-:+".contains(&b)) {
            out.push((read("name"), format!("usb:{dev}")));
        }
    }
    out.sort();
    out
}
async fn cameras(State(app): S) -> R {
    if common::proto::installed("go2rtc").is_none() {
        return Ok(Json(json!({ "installed": false, "cameras": [] })));
    }
    let v: Value = app.http.get(format!("{GO2RTC}/streams")).timeout(std::time::Duration::from_secs(5)).send().await?.json().await?;
    let list: Vec<Value> = v.as_object().into_iter().flatten().map(|(n, s)| json!({ "name": n, "viewers": s["consumers"].as_array().map(|c| c.len()).unwrap_or(0), "usb": s["producers"].as_array().is_some_and(|p| p.iter().any(|p| p["url"].as_str().is_some_and(|u| u.starts_with("v4l2:")))) })).collect();
    let usb: Vec<Value> = webcams(&common::hw::root()).into_iter().map(|(name, source)| json!({ "name": name, "source": source })).collect();
    Ok(Json(json!({ "installed": true, "cameras": list, "usb": usb })))
}
#[derive(Deserialize)]
struct Camera {
    name: String,
    #[serde(default)]
    source: String,
}
fn camera_name(n: &str) -> Result<(), E> {
    if n.is_empty() || n.len() > 40 || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
        return Err(anyhow::anyhow!("A camera name uses letters, digits, hyphens and underscores.").into());
    }
    Ok(())
}
async fn add_camera(State(app): S, Json(b): Json<Camera>) -> R {
    camera_name(&b.name)?;
    // go2rtc also accepts exec: and ffmpeg: sources, which would run programs.
    let source = if let Some(dev) = b.source.strip_prefix("usb:") {
        if !webcams(&common::hw::root()).iter().any(|w| w.1 == b.source) {
            return Err(anyhow::anyhow!("That USB camera is not connected.").into());
        }
        format!("v4l2:device?video={dev}&input_format=mjpeg&video_size=1280x720")
    } else if !["rtsp://", "rtsps://", "http://", "https://", "onvif://"].iter().any(|p| b.source.starts_with(p)) || b.source.contains(['#', '\n']) {
        return Err(anyhow::anyhow!("Use an rtsp://, http://, https:// or onvif:// address.").into());
    } else {
        b.source.clone()
    };
    let r = app.http.put(format!("{GO2RTC}/streams")).query(&[("name", &b.name), ("src", &source)]).send().await?;
    if !r.status().is_success() {
        return Err(anyhow::anyhow!("The camera service refused that address.").into());
    }
    ok()
}
async fn remove_camera(State(app): S, Path(name): Path<String>) -> R {
    camera_name(&name)?;
    crate::watch::forget(&app, &name);
    app.http.delete(format!("{GO2RTC}/streams")).query(&[("src", &name)]).send().await.map_err(|e| anyhow::anyhow!("{}", e.without_url()))?;
    ok()
}
async fn camera_media(State(app): S, Path((name, kind)): Path<(String, String)>) -> Result<axum::response::Response, E> {
    camera_name(&name)?;
    let (path, mime) = match kind.as_str() {
        "still.jpg" => ("frame.jpeg", "image/jpeg"),
        "live.mp4" => ("stream.mp4", "video/mp4"),
        "live.mjpeg" => ("stream.mjpeg", ""),
        _ => return Err(not_found("That stream")),
    };
    let r = app.http.get(format!("{GO2RTC}/{path}")).query(&[("src", &name)]).send().await?;
    if !r.status().is_success() {
        return Err(E(StatusCode::BAD_GATEWAY, "The camera did not answer.".into()));
    }
    let mime = if mime.is_empty() { r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("multipart/x-mixed-replace").to_owned() } else { mime.into() };
    Ok(axum::response::Response::builder().header("content-type", mime).header("cache-control", "no-store").body(Body::from_stream(r.bytes_stream()))?)
}

async fn inbox(State(app): S, Extension(w): crate::auth::Me) -> R {
    // Who signs in from where is only for those who look after the accounts.
    let all = w.is_some_and(|w| w.rights.level("users") > 0);
    let c = app.db.lock();
    let mut s = c.prepare("SELECT id,time,kind,title,body,read FROM inbox WHERE ?1 OR kind<>'security' ORDER BY id DESC LIMIT 100")?;
    let v: Vec<Value> = s
        .query_map([all], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "time": r.get::<_, i64>(1)?, "kind": r.get::<_, String>(2)?, "title": r.get::<_, String>(3)?, "body": r.get::<_, String>(4)?, "read": r.get::<_, i64>(5)? == 1 })))?
        .flatten()
        .collect();
    Ok(Json(json!(v)))
}
async fn inbox_read(State(app): S) -> R {
    app.db.lock().execute("UPDATE inbox SET read=1", [])?;
    ok()
}
async fn inbox_clear(State(app): S) -> R {
    app.db.lock().execute("DELETE FROM inbox", [])?;
    ok()
}
async fn notify_test(State(app): S) -> R {
    crate::jobs::push(&app, "test", "NuvoraOS test", "Notifications work.").await.map_err(|e| anyhow::anyhow!("The message was not accepted: {}", e.without_url()))?;
    app.db.lock().execute("INSERT INTO inbox(time,kind,title,body) VALUES(?1,'test','NuvoraOS test','Notifications work.')", [crate::db::now()])?;
    ok()
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/sites", get(sites).put(set_sites))
        .route("/sites/requests", get(request_log))
        .route("/deployments", get(deployments).post(set_deployment))
        .route("/deployments-upload", post(upload).layer(axum::extract::DefaultBodyLimit::max(1 << 30)))
        .route("/deployments/{name}", delete(remove_deployment))
        .route("/deployments/{name}/{action}", post(deployment_action))
        .route("/documents", get(documents))
        .route("/documents/{collection}/{key}", get(document).put(put_document).delete(delete_document))
        .route("/cameras", get(cameras).post(add_camera))
        .route("/cameras/{name}", delete(remove_camera))
        .route("/cameras/{name}/{kind}", get(camera_media))
        .route("/inbox", get(inbox).post(inbox_read).delete(inbox_clear))
        .route("/inbox/test", post(notify_test))
}
pub fn public_routes() -> Router<Arc<App>> {
    Router::new().route("/hook/{name}/{token}", post(hook))
}
#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn only_usb_cameras_are_offered() {
        let t = std::env::temp_dir().join(format!("nuvora-webcam-{}", std::process::id()));
        let put = |real: &str, n: &str, index: &str, name: &str| {
            let d = t.join("sys/devices").join(real).join(n);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("index"), format!("{index}\n")).unwrap();
            std::fs::write(d.join("name"), format!("{name}\n")).unwrap();
            std::fs::create_dir_all(t.join("sys/class/video4linux")).unwrap();
            std::os::unix::fs::symlink(d, t.join("sys/class/video4linux").join(n)).unwrap();
        };
        put("platform/rkisp", "video0", "0", "rkisp_mainpath");
        put("platform/usb1/1-1", "video1", "0", "HD Webcam");
        put("platform/usb1/1-1", "video2", "1", "HD Webcam");
        std::fs::create_dir_all(t.join("dev/v4l/by-id")).unwrap();
        std::os::unix::fs::symlink("../../video1", t.join("dev/v4l/by-id/usb-Maker_HD-video-index0")).unwrap();
        let w = super::webcams(&t);
        std::fs::remove_dir_all(&t).unwrap();
        assert_eq!(w, [("HD Webcam".to_string(), "usb:/dev/v4l/by-id/usb-Maker_HD-video-index0".to_string())]);
    }
    #[test]
    fn plain_http_only_inside_the_network() {
        assert!(crate::cluster::private_host("http://192.168.1.4:80") && crate::cluster::private_host("http://nuvora.local"));
        assert!(!crate::cluster::private_host("http://example.com") && !crate::cluster::private_host("http://8.8.8.8"));
    }
}
