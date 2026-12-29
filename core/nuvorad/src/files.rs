//! File manager over private files, the media library and external drives.
use crate::{App, E, R, S, helper, ok};
use crate::auth::{Me, Who};
use anyhow::{Context, Result, bail};
use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router, routing::*};
use common::proto;
use serde::Deserialize;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

fn drives() -> PathBuf {
    std::env::var_os("NUVORA_DRIVES").map(PathBuf::from).unwrap_or_else(|| "/media".into())
}
/// A file or folder that was found, held open. Whoever has a command line could put a link in its
/// place at any moment, and this service can read more than they can. So nothing is opened by name
/// after the check: `at()` leads to exactly what was checked.
struct Place {
    root: String,
    base: PathBuf,
    /// Path below `base`, without any links on the way.
    rel: PathBuf,
    fd: OwnedFd,
    /// Something inside of `fd` that may not exist yet. It is never followed if it is a link.
    name: Option<OsString>,
}
impl Place {
    fn at(&self) -> PathBuf {
        let p = PathBuf::from(format!("/proc/self/fd/{}", self.fd.as_raw_fd()));
        match &self.name {
            Some(n) => p.join(n),
            None => p,
        }
    }
    /// For programs that run with the person's own rights.
    fn real(&self) -> String {
        let p = self.base.join(&self.rel);
        self.name.as_ref().map(|n| p.join(n)).unwrap_or(p).to_string_lossy().into_owned()
    }
    fn exists(&self) -> bool {
        self.at().symlink_metadata().is_ok()
    }
}
/// Open something below `base` without following a single link.
fn below(base: &Path, rel: &Path) -> Result<OwnedFd> {
    use std::os::unix::ffi::OsStrExt;
    let mut fd: OwnedFd = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY).open(base)?.into();
    // Step by step: `openat2` could do it in one, but systemd's RestrictSUIDSGID switches it off.
    for c in rel.components() {
        let Component::Normal(c) = c else { bail!("bad path") };
        let name = std::ffi::CString::new(c.as_bytes())?;
        let next = unsafe { libc::openat(fd.as_raw_fd(), name.as_ptr(), libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if next < 0 {
            return Err(std::io::Error::last_os_error()).context("that cannot be opened");
        }
        let f = unsafe { std::fs::File::from_raw_fd(next) };
        // With these flags a link opens as itself.
        if f.metadata()?.is_symlink() {
            bail!("that link points outside");
        }
        fd = f.into();
    }
    Ok(fd)
}
/// Splits `mine/…`, `library/…` or `drives/<name>/…` into the root, its folder and the rest.
fn split(mine: Option<u32>, p: &str) -> Result<(String, PathBuf, PathBuf)> {
    let p = Path::new(p.trim_matches('/'));
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("bad path");
    }
    let mut it = p.components();
    let first = it.next().and_then(|c| c.as_os_str().to_str()).unwrap_or("").to_owned();
    Ok(match first.as_str() {
        "mine" => (first, common::proto::people_dir().join(mine.filter(|u| *u > 0).context("this account has no private files")?.to_string()).join("files"), it.as_path().into()),
        "library" => (first, common::media_dir(), it.as_path().into()),
        "drives" => {
            let d = it.next().context("choose a drive")?.as_os_str();
            (format!("drives/{}", d.to_string_lossy()), drives().join(d), it.as_path().into())
        }
        _ => bail!("choose your files, the library or a drive"),
    })
}
/// Something that exists. Links are followed as long as they stay inside.
fn find(mine: Option<u32>, p: &str) -> Result<Place> {
    let (root, base, rel) = split(mine, p)?;
    let base = std::fs::canonicalize(&base).context("that folder does not exist")?;
    let real = std::fs::canonicalize(base.join(rel)).context("that does not exist")?;
    let rel = real.strip_prefix(&base).ok().context("that link points outside")?.to_owned();
    let fd = below(&base, &rel)?;
    Ok(Place { root, base, rel, fd, name: None })
}
/// A name in a folder that exists, for changes. The name itself may be free or a link.
fn spot(mine: Option<u32>, p: &str) -> Result<Place> {
    let (_, _, rel) = split(mine, p)?;
    let name = rel.file_name().context("The top folder cannot be changed.")?.to_owned();
    let parent = p.trim_matches('/').rsplit_once('/').context("bad path")?.0;
    let folder = find(mine, parent)?;
    Ok(Place { name: Some(name), ..folder })
}
async fn uid(app: &App, w: Option<Who>) -> Result<Option<u32>, E> {
    Ok(match w {
        Some(w) => Some(crate::people::uid(&app.db.lock(), w.id)?),
        None => None,
    })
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
fn entry(p: &Path, base: &Path) -> Option<Value> {
    let l = p.symlink_metadata().ok()?;
    // Of a link that leads out, not even the size is told.
    let m = if l.is_symlink() && !std::fs::canonicalize(p).is_ok_and(|t| t.starts_with(base)) { l.clone() } else { p.metadata().unwrap_or(l.clone()) };
    let time = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(json!({ "name": p.file_name()?.to_string_lossy(), "dir": m.is_dir(), "link": l.is_symlink(), "size": m.len(), "time": time }))
}
async fn list(State(app): S, Extension(w): Me, Query(q): Query<P>) -> R {
    let mine = uid(&app, w).await?;
    tokio::task::spawn_blocking(move || {
        let path = q.path.trim_matches('/');
        if path.is_empty() {
            let mut roots = vec![];
            if split(mine, "mine").is_ok_and(|(_, b, _)| b.is_dir()) {
                // It is on the same drive as the library.
                roots.push(json!({ "name": "mine", "label": "My files", "private": true }));
            }
            roots.push(json!({ "name": "library", "label": "Media library", "space": common::hw::space(&common::media_dir()) }));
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
        let dir = find(mine, path)?;
        let mut v: Vec<Value> = std::fs::read_dir(dir.at())?.flatten().filter_map(|e| entry(&e.path(), &dir.base)).collect();
        v.sort_by_key(|e| (e["dir"] != true, e["name"].as_str().unwrap_or("").to_lowercase()));
        Ok(Json(json!({ "path": path, "entries": v, "space": common::hw::space(&dir.at()) })))
    })
    .await?
}
async fn search(State(app): S, Extension(w): Me, Query(q): Query<P>) -> R {
    let mine = uid(&app, w).await?;
    tokio::task::spawn_blocking(move || {
        let top = find(mine, &q.path)?;
        let want = q.q.to_lowercase();
        if want.len() < 2 {
            return Err(anyhow::anyhow!("Type at least two characters.").into());
        }
        let (mut out, mut todo) = (vec![], vec![PathBuf::new()]);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while let Some(d) = todo.pop() {
            let Ok(fd) = below(&top.base, &top.rel.join(&d)) else { continue };
            for e in std::fs::read_dir(format!("/proc/self/fd/{}", fd.as_raw_fd())).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().to_lowercase().contains(&want) {
                    if let Some(mut v) = entry(&e.path(), &top.base) {
                        v["path"] = json!(d.join(e.file_name()));
                        out.push(v);
                    }
                }
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    todo.push(d.join(e.file_name()));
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
async fn content(State(app): S, Extension(w): Me, Query(q): Query<P>, req: Request) -> Result<Response, E> {
    let f = find(uid(&app, w).await?, &q.path)?;
    if !f.at().is_file() {
        return Err(crate::not_found("That file"));
    }
    let mut r = tower_http::services::ServeFile::new_with_mime(f.at(), &mime_guess::from_path(&f.rel).first_or_octet_stream()).try_call(req).await?.into_response();
    let h = r.headers_mut();
    let kind = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    // Stored files must never run as part of the dashboard, so only passive types open in place.
    let passive = ["image/", "video/", "audio/", "text/plain", "application/pdf"].iter().any(|k| kind.starts_with(k)) && !kind.contains("svg");
    if q.download || !passive {
        h.insert(header::CONTENT_DISPOSITION, attachment(&f.rel.file_name().unwrap_or_default().to_string_lossy()));
    }
    if kind != "application/pdf" {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox; default-src 'none'; media-src 'self'; img-src 'self'; style-src 'unsafe-inline'"));
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    Ok(r)
}
async fn zip(State(app): S, Extension(w): Me, Query(q): Query<P>) -> Result<Response, E> {
    let id = uid(&app, w).await?;
    let d = find(id, &q.path)?;
    let name = d.rel.file_name().or(d.base.file_name()).context("bad path")?.to_string_lossy().into_owned();
    let shown = if d.root == "mine" && d.rel.as_os_str().is_empty() { "My files".into() } else { name.clone() };
    let real = PathBuf::from(d.real());
    let dir = real.parent().context("bad path")?.to_string_lossy().into_owned();
    // The program walks through the folder by itself, so it does that with the rights of the person.
    let mut c = tokio::net::UnixStream::connect(common::helper_socket()).await?;
    c.write_all(format!("{}\n", serde_json::to_string(&proto::Request::PersonZip { uid: id.unwrap_or(0), dir, name })?).as_bytes()).await?;
    let mut r = tokio::io::BufReader::new(c);
    let mut line = String::new();
    r.read_line(&mut line).await?;
    if let proto::Reply::Err(e) = serde_json::from_str(&line)? {
        return Err(anyhow::anyhow!(e).into());
    }
    // The program stops when the browser does, because the connection closes.
    Ok(([(header::CONTENT_TYPE, HeaderValue::from_static("application/zip")), (header::CONTENT_DISPOSITION, attachment(&format!("{shown}.zip")))], Body::from_stream(tokio_util::io::ReaderStream::new(r))).into_response())
}
async fn upload(State(app): S, Extension(w): Me, Query(q): Query<P>, req: Request) -> R {
    let place = spot(uid(&app, w).await?, &q.path)?;
    let f = place.at();
    let name = f.file_name().context("bad path")?.to_string_lossy().into_owned();
    if place.exists() {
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
async fn change(State(app): S, Extension(w): Me, Json(b): Json<Op>) -> R {
    let id = uid(&app, w).await?;
    let from = spot(id, &b.path)?;
    match b.op.as_str() {
        "mkdir" => tokio::fs::create_dir(from.at()).await?,
        "move" | "copy" => {
            let to = spot(id, &b.to)?;
            if to.exists() {
                return Err(E(StatusCode::CONFLICT, "Something with that name already exists.".into()));
            }
            if Path::new(&to.real()).starts_with(from.real()) {
                return Err(anyhow::anyhow!("A folder cannot go inside itself.").into());
            }
            // Moving keeps the access rules, so between private files and the library it has to be a copy.
            if b.op == "copy" || from.root != to.root || tokio::fs::rename(from.at(), to.at()).await.is_err() {
                helper(proto::Request::PersonCopy { uid: id.unwrap_or(0), from: from.real(), to: to.real() }).await?;
                if b.op == "move" {
                    delete(&from.at()).await?;
                }
            }
        }
        "delete" => {
            if from.at().symlink_metadata()?.is_dir() && b.confirm != "delete" {
                return Err(anyhow::anyhow!("Type \"delete\" to remove a folder and everything in it.").into());
            }
            delete(&from.at()).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_never_lead_out() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("base");
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::fs::write(t.path().join("secret"), "x").unwrap();
        std::os::unix::fs::symlink(t.path(), base.join("a/out")).unwrap();
        std::os::unix::fs::symlink("b", base.join("a/in")).unwrap();
        for bad in ["a/out/secret", "a/out", "../secret", "a/in", "/etc/passwd"] {
            assert!(below(&base, Path::new(bad)).is_err(), "{bad}");
        }
        let d = below(&base, Path::new("a/b")).unwrap();
        // Whatever takes its place later, the folder that was checked is the one that is used.
        std::fs::rename(base.join("a/b"), base.join("a/moved")).unwrap();
        std::os::unix::fs::symlink(t.path(), base.join("a/b")).unwrap();
        std::fs::write(format!("/proc/self/fd/{}/new", d.as_raw_fd()), "y").unwrap();
        assert!(base.join("a/moved/new").exists() && !t.path().join("new").exists());
        assert!(entry(&base.join("a/out"), &base).unwrap()["dir"] == false && entry(&base.join("a/in"), &base).is_some());
    }
    #[test]
    fn roots() {
        assert!(split(None, "mine/x").is_err() && split(Some(0), "mine").is_err() && split(Some(3000), "library/../x").is_err() && split(None, "etc").is_err() && split(None, "drives").is_err());
        let (r, b, p) = split(Some(3001), "/mine/a/b/").unwrap();
        assert!(r == "mine" && b.ends_with("3001/files") && p == Path::new("a/b"));
        assert_eq!(split(None, "drives/usb/x").unwrap().0, "drives/usb");
    }
}
