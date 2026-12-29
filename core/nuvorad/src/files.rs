//! File manager over the media library and external drives.
use crate::{App, E, R, command, ok};
use anyhow::{Context, Result, bail};
use axum::body::Body;
use axum::extract::{Query, Request};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::*};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

fn drives() -> PathBuf {
    std::env::var_os("NUVORA_DRIVES").map(PathBuf::from).unwrap_or_else(|| "/media".into())
}
/// `library/…` or `drives/<name>/…` to a real path. Links that lead outside are refused.
fn resolve(p: &str) -> Result<PathBuf> {
    let p = Path::new(p.trim_start_matches('/'));
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("bad path");
    }
    let mut it = p.components();
    let (base, depth) = match it.next().and_then(|c| c.as_os_str().to_str()) {
        Some("library") => (common::media_dir(), 0),
        Some("drives") => (drives(), 1),
        _ => bail!("choose the library or a drive"),
    };
    let rest = it.as_path();
    if rest.components().count() < depth {
        bail!("choose a drive");
    }
    let full = base.join(rest);
    // The last part may not exist yet. Its parent has to.
    let known = if full.symlink_metadata().is_ok() { full.clone() } else { full.parent().context("bad path")?.to_owned() };
    let real = std::fs::canonicalize(&known).context("that folder does not exist")?;
    if !real.starts_with(std::fs::canonicalize(&base)?) {
        bail!("that link points outside the library");
    }
    Ok(full)
}
#[derive(Deserialize)]
struct P {
    #[serde(default)]
    path: String,
    #[serde(default)]
    download: bool,
    #[serde(default)]
    q: String,
}
fn entry(p: &Path) -> Option<Value> {
    let l = p.symlink_metadata().ok()?;
    let m = p.metadata().unwrap_or(l.clone());
    let time = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(json!({ "name": p.file_name()?.to_string_lossy(), "dir": m.is_dir(), "link": l.is_symlink(), "size": m.len(), "time": time }))
}
async fn list(Query(q): Query<P>) -> R {
    tokio::task::spawn_blocking(move || {
        let path = q.path.trim_matches('/');
        if path.is_empty() {
            let mut roots = vec![json!({ "name": "library", "label": "Media library", "space": common::hw::space(&common::media_dir()) })];
            // A remote drive is only listed while it answers. Touching it otherwise could hang.
            let away = crate::system::remotes();
            for e in std::fs::read_dir(drives()).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                let space = match away.get(&n) {
                    Some(r) if !r.on => continue,
                    Some(r) => r.space,
                    None => common::hw::space(&e.path()),
                };
                roots.push(json!({ "name": format!("drives/{n}"), "label": n, "space": space }));
            }
            return Ok(Json(json!({ "roots": roots })));
        }
        let dir = resolve(path)?;
        let mut v: Vec<Value> = std::fs::read_dir(&dir)?.flatten().filter_map(|e| entry(&e.path())).collect();
        v.sort_by_key(|e| (e["dir"] != true, e["name"].as_str().unwrap_or("").to_lowercase()));
        Ok(Json(json!({ "path": path, "entries": v, "space": common::hw::space(&dir) })))
    })
    .await?
}
async fn search(Query(q): Query<P>) -> R {
    tokio::task::spawn_blocking(move || {
        let base = resolve(&q.path)?;
        let want = q.q.to_lowercase();
        if want.len() < 2 {
            return Err(anyhow::anyhow!("Type at least two characters.").into());
        }
        let (mut out, mut todo) = (vec![], vec![base.clone()]);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().to_lowercase().contains(&want) {
                    if let Some(mut v) = entry(&e.path()) {
                        v["path"] = json!(e.path().strip_prefix(&base).unwrap_or(&e.path()));
                        out.push(v);
                    }
                }
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    todo.push(e.path());
                }
            }
            if out.len() >= 200 || std::time::Instant::now() > end {
                break;
            }
        }
        Ok(Json(json!(out)))
    })
    .await?
}
fn attachment(name: &str) -> HeaderValue {
    let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{enc}")).unwrap_or(HeaderValue::from_static("attachment"))
}
/// Serves ranges, so video can be played while it downloads.
async fn content(Query(q): Query<P>, req: Request) -> Result<Response, E> {
    let f = resolve(&q.path)?;
    if !f.is_file() {
        return Err(crate::not_found("That file"));
    }
    let mut r = tower_http::services::ServeFile::new(&f).try_call(req).await?.into_response();
    let h = r.headers_mut();
    let kind = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    // Stored files must never run as part of the dashboard, so only passive types open in place.
    let passive = ["image/", "video/", "audio/", "text/plain", "application/pdf"].iter().any(|k| kind.starts_with(k)) && !kind.contains("svg");
    if q.download || !passive {
        h.insert(header::CONTENT_DISPOSITION, attachment(&f.file_name().unwrap_or_default().to_string_lossy()));
    }
    if kind != "application/pdf" {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox; default-src 'none'; media-src 'self'; img-src 'self'; style-src 'unsafe-inline'"));
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    Ok(r)
}
async fn zip(Query(q): Query<P>) -> Result<Response, E> {
    let d = resolve(&q.path)?;
    let name = d.file_name().context("bad path")?.to_string_lossy().into_owned();
    let mut c = tokio::process::Command::new("zip")
        .args(["-r", "-q", "-y", "-1", "-", "--", &name])
        .current_dir(d.parent().context("bad path")?)
        .stdout(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let out = c.stdout.take().context("no output")?;
    // Keep the process with the stream, so that it stops when the browser does.
    let s = futures_util::stream::unfold((tokio_util::io::ReaderStream::new(out), c), |(mut s, c)| async move {
        use futures_util::StreamExt;
        s.next().await.map(|x| (x, (s, c)))
    });
    Ok(([(header::CONTENT_TYPE, HeaderValue::from_static("application/zip")), (header::CONTENT_DISPOSITION, attachment(&format!("{name}.zip")))], Body::from_stream(s)).into_response())
}
async fn upload(Query(q): Query<P>, req: Request) -> R {
    let f = resolve(&q.path)?;
    let name = f.file_name().context("bad path")?.to_string_lossy().into_owned();
    if f.exists() {
        return Err(E(StatusCode::CONFLICT, format!("{name} already exists.")));
    }
    let size = req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0);
    if common::hw::space(f.parent().unwrap()).is_some_and(|s| s.available < size + (64 << 20)) {
        return Err(E(StatusCode::INSUFFICIENT_STORAGE, "There is not enough free space.".into()));
    }
    let part = f.with_file_name(format!(".{name}.{}.part", &crate::auth::random_token()[..8]));
    if let Err(e) = crate::system::save_stream(req.into_body().into_data_stream(), &part, |_| ()).await {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    // link() fails if the name was taken meanwhile. Drives without hard links use a rename.
    if std::fs::hard_link(&part, &f).is_ok() {
        std::fs::remove_file(&part)?;
    } else {
        std::fs::rename(&part, &f)?;
    }
    ok()
}
#[derive(Deserialize)]
struct Op {
    op: String,
    path: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    confirm: String,
}
async fn change(Json(b): Json<Op>) -> R {
    let from = resolve(&b.path)?;
    let depth = Path::new(b.path.trim_matches('/')).components().count();
    if b.op != "mkdir" && depth < if b.path.trim_start_matches('/').starts_with("drives") { 3 } else { 2 } {
        return Err(anyhow::anyhow!("The top folder cannot be changed.").into());
    }
    let s = |p: &Path| p.to_string_lossy().into_owned();
    match b.op.as_str() {
        "mkdir" => tokio::fs::create_dir(&from).await?,
        "move" | "copy" => {
            let to = resolve(&b.to)?;
            if to.symlink_metadata().is_ok() {
                return Err(E(StatusCode::CONFLICT, "Something with that name already exists.".into()));
            }
            if to.starts_with(&from) {
                return Err(anyhow::anyhow!("A folder cannot go inside itself.").into());
            }
            if b.op == "copy" || tokio::fs::rename(&from, &to).await.is_err() {
                let o = command("cp", &["-a", "--no-preserve=ownership", "--reflink=auto", "--", &s(&from), &s(&to)], 6 * 3600).await?;
                if !o.status.success() {
                    return Err(anyhow::anyhow!("{}", String::from_utf8_lossy(&o.stderr).trim()).into());
                }
                if b.op == "move" {
                    delete(&from).await?;
                }
            }
        }
        "delete" => {
            if from.is_dir() && b.confirm != "delete" {
                return Err(anyhow::anyhow!("Type \"delete\" to remove a folder and everything in it.").into());
            }
            delete(&from).await?;
        }
        _ => return Err(anyhow::anyhow!("unknown action").into()),
    }
    ok()
}
async fn delete(p: &Path) -> Result<()> {
    if p.symlink_metadata()?.is_dir() { tokio::fs::remove_dir_all(p).await? } else { tokio::fs::remove_file(p).await? }
    Ok(())
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/files", get(list).post(change))
        .route("/files/search", get(search))
        .route("/files/content", get(content).put(upload).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/files/zip", get(zip))
}
