//! Other NuvoraOS machines: watch them, manage their apps, and move an app with its data from one to another.
//! Each side only needs an access token of the other one, made on its Security page.
use crate::{App, E, R, S, not_found, ok};
use anyhow::{Context, Result, bail};
use axum::{Extension, Json};
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::{Router, routing::*};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Node {
    name: String,
    url: String,
    #[serde(default)]
    token: String,
    /// The other server's own authority, once a person has compared it.
    #[serde(default)]
    ca: String,
}
impl Node {
    /// Trusts exactly the authority that was compared, or the public ones without it.
    fn http(&self, app: &App) -> Result<reqwest::Client> {
        if self.ca.is_empty() {
            return Ok(app.http.clone());
        }
        crate::offload::trusted(app, &self.ca)
    }
}
/// What the owner enters. `fingerprint` answers the question about an unknown authority.
#[derive(Deserialize)]
struct NewNode {
    name: String,
    url: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    fingerprint: String,
}
fn node(app: &App, name: &str) -> Result<Node, E> {
    app.db.get::<Vec<Node>>("cluster").into_iter().find(|n| n.name == name).ok_or(not_found("That server"))
}
pub fn names(app: &App) -> Vec<String> {
    app.db.get::<Vec<Node>>("cluster").into_iter().map(|n| n.name).collect()
}
/// Another server as a place for AI work. It needs a token there that allows AI.
pub fn provider(app: &App, name: &str) -> Result<crate::llm::Provider> {
    let n = app.db.get::<Vec<Node>>("cluster").into_iter().find(|n| n.name == name).context("That server is not in the list any more.")?;
    Ok(crate::llm::Provider { http: Some(n.http(app)?), url: format!("{}/v1", n.url), key: n.token, model: "local".into(), name: n.name, api: String::new() })
}
async fn list(State(app): S) -> R {
    let nodes: Vec<Node> = app.db.get("cluster");
    let asks = nodes.iter().map(|n| {
        let http = n.http(&app).unwrap_or_else(|_| app.http.clone());
        let r = http.get(format!("{}/api/overview", n.url)).bearer_auth(&n.token).timeout(Duration::from_secs(5)).send();
        let m = http.get(format!("{}/api/me", n.url)).bearer_auth(&n.token).timeout(Duration::from_secs(5)).send();
        async move {
            let v = match r.await.and_then(|r| r.error_for_status()) {
                Ok(r) => r.json::<Value>().await.unwrap_or_default(),
                Err(e) => json!({ "error": e.without_url().to_string() }),
            };
            let me = match m.await {
                Ok(r) => r.json::<Value>().await.unwrap_or_default(),
                Err(_) => Value::Null,
            };
            json!({ "name": n.name, "url": n.url, "status": v, "manage": me["role"] == "admin" || me["rights"]["areas"]["apps"] == 2 })
        }
    });
    Ok(Json(json!(futures_util::future::join_all(asks).await)))
}
pub fn private_host(u: &str) -> bool {
    let h = u.trim_start_matches("http://").split(['/', ':']).next().unwrap_or("");
    h.ends_with(".local") || h.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_private() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64))
}
async fn add(State(app): S, Json(b): Json<NewNode>) -> R {
    let mut n = Node { name: b.name, url: b.url.trim_end_matches('/').to_owned(), token: b.token, ca: String::new() };
    if n.name.is_empty() || n.name.len() > 40 || n.name.contains('/') {
        return Err(anyhow::anyhow!("Give the server a short name without slashes.").into());
    }
    if !(n.url.starts_with("https://") || n.url.starts_with("http://") && private_host(&n.url)) {
        return Err(anyhow::anyhow!("Use https://, or http:// with an address on your own network.").into());
    }
    // The token only goes out after the other side has proved who it is.
    if n.url.starts_with("https://") && app.http.get(format!("{}/api/health", n.url)).timeout(Duration::from_secs(10)).send().await.is_err() {
        let u = reqwest::Url::parse(&n.url)?;
        let (ca, print) = crate::tls::authority_of(u.host_str().unwrap_or("").trim_matches(['[', ']']), u.port_or_known_default().unwrap_or(443)).await?;
        if b.fingerprint != print {
            return Ok(Json(json!({ "fingerprint": print })));
        }
        n.ca = ca;
    }
    let http = n.http(&app)?;
    let r = http.get(format!("{}/api/overview", n.url)).bearer_auth(&n.token).timeout(Duration::from_secs(10)).send().await.map_err(|e| anyhow::anyhow!("{}", e.without_url()))?;
    if !r.status().is_success() || r.json::<Value>().await?["version"].is_null() {
        return Err(anyhow::anyhow!("That address did not answer as a NuvoraOS machine with this token.").into());
    }
    let mut v: Vec<Node> = app.db.get("cluster");
    v.retain(|x| x.name != n.name);
    v.push(n);
    app.db.set("cluster", &v)?;
    ok()
}
async fn remove(State(app): S, Path(name): Path<String>) -> R {
    let mut v: Vec<Node> = app.db.get("cluster");
    v.retain(|x| x.name != name);
    app.db.set("cluster", &v)?;
    ok()
}

/// What may be passed on to another machine. Files, passwords, accounts and storage are not on the list.
fn passes(method: &Method, path: &str) -> bool {
    let p: Vec<&str> = path.split('/').collect();
    if p.iter().any(|s| s.is_empty() || s.starts_with('.') || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))) {
        return false;
    }
    match (method, p.as_slice()) {
        (&Method::GET, ["apps" | "cameras" | "jobs"] | ["cameras", _, "still.jpg" | "live.mp4"]) => true,
        (&Method::POST, ["apps", _, "start" | "stop" | "restart" | "enable" | "disable" | "update" | "rollback"]) => true,
        (&Method::POST, ["apps", "update-all"] | ["power", "reboot"]) => true,
        _ => false,
    }
}
async fn pass(State(app): S, Path((name, path)): Path<(String, String)>, req: Request) -> Result<axum::response::Response, E> {
    if !passes(req.method(), &path) {
        return Err(not_found("That address"));
    }
    let n = node(&app, &name)?;
    let url = format!("{}/api/{path}", n.url);
    let http = n.http(&app)?;
    let r = if req.method() == Method::GET { http.get(url) } else { http.post(url).json(&json!({})) };
    let r = r.bearer_auth(&n.token).send().await.map_err(|e| E(StatusCode::BAD_GATEWAY, format!("{name} does not answer: {}", e.without_url())))?;
    if r.status() == 401 || r.status() == 403 {
        // Passed on as it is, this code would sign the user out here.
        return Err(E(StatusCode::BAD_GATEWAY, format!("{name} does not allow this. Its token must be of the type admin.")));
    }
    let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).filter(|k| ["application/json", "image/jpeg", "video/mp4"].contains(k)).unwrap_or("application/octet-stream").to_owned();
    Ok(axum::response::Response::builder().status(r.status().as_u16()).header("content-type", kind).header("cache-control", "no-store").body(Body::from_stream(r.bytes_stream()))?)
}

/// One end of a move. This machine is spoken to through its own API as well, so that both ends work the same way.
struct Side {
    http: reqwest::Client,
    name: String,
    url: String,
    token: String,
}
impl Side {
    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut r = self.http.request(method, format!("{}/api/{path}", self.url)).bearer_auth(&self.token).timeout(Duration::from_secs(60));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.map_err(|e| anyhow::anyhow!("{} does not answer: {}", self.name, e.without_url()))?;
        let good = r.status().is_success();
        let v: Value = r.json().await.unwrap_or_default();
        if !good {
            bail!("{}: {}", self.name, v["error"].as_str().unwrap_or("refused"));
        }
        Ok(v)
    }
    async fn app(&self, id: &str) -> Result<Value> {
        self.ask(Method::GET, "apps", None).await?.as_array().into_iter().flatten().find(|a| a["id"] == id).cloned().with_context(|| format!("{} does not know this app", self.name))
    }
    /// Wait for work on the app that is still going on there, such as a restart. Jobs that change an app carry its id.
    async fn idle(&self, h: &crate::jobs::Handle, id: &str) -> Result<()> {
        for _ in 0..300 {
            let jobs = self.ask(Method::GET, "jobs", None).await?;
            if !jobs.as_array().into_iter().flatten().any(|j| j["subject"] == id && j["state"] == "running") {
                return Ok(());
            }
            h.say(&format!("Waiting for other work on {}", self.name), None);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        bail!("{} is still busy with this app. Try again later", self.name)
    }
    /// Start a job there and wait for its end.
    async fn job(&self, h: &crate::jobs::Handle, path: &str, body: Value) -> Result<Value> {
        let id = self.ask(Method::POST, path, Some(body)).await?["job"].clone();
        let mut lost = 0;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let jobs = match self.ask(Method::GET, "jobs", None).await {
                Ok(j) => j,
                Err(e) if lost >= 30 => return Err(e),
                Err(_) => {
                    lost += 1;
                    continue;
                }
            };
            lost = 0;
            let j = jobs.as_array().into_iter().flatten().find(|j| j["id"] == id).cloned().with_context(|| format!("{} was restarted", self.name))?;
            let message = j["message"].as_str().unwrap_or("");
            match j["state"].as_str() {
                Some("running") => h.say(&format!("{}: {message}", self.name), None),
                Some("done") => return Ok(j["result"].clone()),
                _ => bail!("{}: {message}", self.name),
            }
        }
    }
}
async fn transfer(h: &crate::jobs::Handle, from: &Side, to: &Side, id: &str) -> Result<Value> {
    from.idle(h, id).await?;
    to.idle(h, id).await?;
    let (a, b) = (from.app(id).await?, to.app(id).await?);
    if a["installed"].is_null() {
        bail!("the app is not installed on {}", from.name);
    }
    if !b["installed"].is_null() {
        bail!("the app is already installed on {}. Remove it there first", to.name);
    }
    if a["installed"]["version"] != b["version"] {
        bail!("{} has version {} and {} offers {}. Update both first", from.name, a["installed"]["version"].as_str().unwrap_or("?"), to.name, b["version"].as_str().unwrap_or("?"));
    }
    let file = from.job(h, "backups", json!({ "id": id })).await?["file"].as_str().context("the backup has no name")?.to_owned();
    h.say(&format!("Copying to {}", to.name), None);
    let r = from.http.get(format!("{}/api/backups/file", from.url)).query(&[("id", id), ("file", &file)]).bearer_auth(&from.token).send().await.map_err(|e| e.without_url())?;
    if !r.status().is_success() {
        bail!("{} did not hand over the backup", from.name);
    }
    let r = to.http.put(format!("{}/api/backups/file", to.url)).query(&[("id", id)]).bearer_auth(&to.token).body(reqwest::Body::wrap_stream(r.bytes_stream())).send().await.map_err(|e| e.without_url())?;
    let good = r.status().is_success();
    let v: Value = r.json().await.unwrap_or_default();
    if !good {
        bail!("{} did not accept the backup: {}", to.name, v["error"].as_str().unwrap_or("refused"));
    }
    to.job(h, "backups/restore", json!({ "id": id, "file": v["file"] })).await.context("the app still runs where it was")?;
    // Two copies of an app must not run side by side. The old data stays until the owner removes it.
    from.idle(h, id).await?;
    from.job(h, &format!("apps/{id}/disable"), json!({})).await?;
    Ok(json!({ "from": from.name, "to": to.name }))
}
#[derive(Deserialize)]
struct Move {
    id: String,
    /// Empty means this machine.
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}
async fn move_app(State(app): S, Extension(w): crate::auth::Me, Json(m): Json<Move>) -> R {
    if m.from == m.to {
        return Err(anyhow::anyhow!("Choose two different servers.").into());
    }
    let user = w.map(|w| w.id);
    let local = crate::auth::random_token();
    let side = |name: &str| -> Result<Side, E> {
        Ok(if name.is_empty() {
            Side { http: app.http.clone(), name: "this server".into(), url: "http://127.0.0.1".into(), token: local.clone() }
        } else {
            let n = node(&app, name)?;
            Side { http: n.http(&app)?, name: n.name, url: n.url, token: n.token }
        })
    };
    let (from, to) = (side(&m.from)?, side(&m.to)?);
    let name = common::manifest::App::load(&m.id).map(|a| a.name).map_err(|_| not_found("That app"))?;
    let id = m.id;
    let a = app.clone();
    // The subject differs from the app's id: the steps on this machine are jobs of their own.
    Ok(Json(json!({ "job": app.jobs.start(&format!("Move {name} to {}", to.name), &format!("move-{id}"), |h| async move {
        a.db.lock().execute("INSERT INTO tokens(name,hash,scope,created,expires,user) VALUES('moving an app',?1,'admin',?2,?2+86400,?3)", rusqlite::params![crate::auth::sha(&local), crate::db::now(), user])?;
        let r = transfer(&h, &from, &to, &id).await;
        a.db.lock().execute("DELETE FROM tokens WHERE hash=?1", [crate::auth::sha(&local)])?;
        r
    }) })))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/cluster", get(list).post(add))
        .route("/cluster/{name}", delete(remove))
        .route("/cluster-move", post(move_app))
        .route("/cluster/{name}/node/{*path}", get(pass).post(pass))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_listed_requests_are_passed_on() {
        for p in ["apps", "cameras/door/still.jpg"] {
            assert!(passes(&Method::GET, p));
        }
        assert!(passes(&Method::POST, "apps/caddy/restart"));
        for p in ["files/content", "apps/caddy/login", "apps/../tokens", "apps/caddy/remove", "power/poweroff", "accounts", "apps//restart"] {
            assert!(!passes(&Method::POST, p) && !passes(&Method::GET, p), "{p}");
        }
    }
}
