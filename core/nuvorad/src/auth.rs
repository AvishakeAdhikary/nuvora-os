//! Accounts, sessions, access tokens, and the check that every API request passes through.
use crate::db::now;
use crate::{App, E, R, S, ok};
use anyhow::{Result, bail};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng, rand_core::RngCore};
use argon2::{Algorithm, Argon2, Params, Version};
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router, routing::*};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const COOKIE: &str = "nuvora";
const IDLE: i64 = 14 * 86400;

#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub id: i64,
    pub name: String,
    pub role: String,
    /// Hash of the session token; empty for access tokens.
    pub session: String,
}

/// Two hashes at once is all the memory limit allows.
static HASHING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
fn argon() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::new(19 * 1024, 2, 1, None).expect("fixed parameters"))
}
async fn hash(password: String) -> Result<String> {
    let _slot = HASHING.acquire().await?;
    tokio::task::spawn_blocking(move || {
        argon().hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng)).map(|h| h.to_string()).map_err(|e| anyhow::anyhow!("{e}"))
    })
    .await?
}
async fn verify(password: String, stored: Option<String>) -> bool {
    // Hash something even for unknown names, so timing does not reveal which names exist.
    const NOBODY: &str = "$argon2id$v=19$m=19456,t=2,p=1$bnV2b3Jhb3M$Zm9yIHVua25vd24gdXNlcnMgb25seSwgbm8gbWF0Y2g";
    let Ok(_slot) = HASHING.acquire().await else { return false };
    tokio::task::spawn_blocking(move || {
        let known = stored.is_some();
        let s = stored.unwrap_or_else(|| NOBODY.into());
        PasswordHash::new(&s).is_ok_and(|h| argon().verify_password(password.as_bytes(), &h).is_ok()) && known
    })
    .await
    .unwrap_or(false)
}
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}
pub fn sha(t: &str) -> String {
    Sha256::digest(t.as_bytes()).iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Default)]
pub struct Limits(Mutex<HashMap<IpAddr, (u32, Instant)>>);
impl Limits {
    /// Seconds to wait before this address may try again.
    fn wait(&self, ip: IpAddr) -> Option<u64> {
        let mut m = self.0.lock().unwrap();
        m.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3600));
        let (n, t) = m.get(&ip)?;
        let pause = if *n < 5 { 0 } else { (15u64 << (n - 5).min(6)).min(900) };
        pause.checked_sub(t.elapsed().as_secs()).filter(|s| *s > 0)
    }
    fn failed(&self, ip: IpAddr) {
        let mut m = self.0.lock().unwrap();
        let e = m.entry(ip).or_insert((0, Instant::now()));
        *e = (e.0 + 1, Instant::now());
    }
    fn clear(&self, ip: IpAddr) {
        self.0.lock().unwrap().remove(&ip);
    }
}
fn limited(app: &App, ip: IpAddr) -> Result<(), E> {
    match app.limits.wait(ip) {
        Some(s) => Err(E(StatusCode::TOO_MANY_REQUESTS, format!("Too many attempts. Try again in {s} seconds."))),
        None => Ok(()),
    }
}

/// The real client when Caddy on this machine forwards the request.
pub fn client(h: &HeaderMap, peer: SocketAddr) -> IpAddr {
    let ip = peer.ip().to_canonical();
    if ip.is_loopback() {
        if let Some(f) = h.get("x-forwarded-for").and_then(|v| v.to_str().ok()?.rsplit(',').next()?.trim().parse().ok()) {
            return f;
        }
    }
    ip
}
fn cookie(h: &HeaderMap) -> Option<&str> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}
pub fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}
/// Look up an access token and return its name and scope.
pub fn token(app: &App, h: &HeaderMap) -> Option<(String, String)> {
    let t = sha(bearer(h)?);
    let c = app.db.lock();
    let (name, scope, seen) = c
        .query_row("SELECT name,scope,seen FROM tokens WHERE hash=?1 AND (expires=0 OR expires>?2)", params![t, now()], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<i64>>(2)?)))
        .optional()
        .ok()??;
    // Busy scripts must not cause a write to the card with every call.
    if now() - seen.unwrap_or(0) >= 60 {
        let _ = c.execute("UPDATE tokens SET seen=?1 WHERE hash=?2", params![now(), t]);
    }
    Some((name, scope))
}
fn who(app: &App, h: &HeaderMap) -> Option<Who> {
    if bearer(h).is_some() {
        let (name, scope) = token(app, h)?;
        let role = match scope.as_str() {
            "admin" => "admin",
            "read" => "viewer",
            _ => return None,
        };
        return Some(Who { id: 0, name: format!("token {name}"), role: role.into(), session: String::new() });
    }
    let t = sha(cookie(h)?);
    let c = app.db.lock();
    let (w, seen) = c
        .query_row("SELECT u.id,u.name,u.role,s.seen FROM sessions s JOIN users u ON u.id=s.user WHERE s.token=?1", [&t], |r| {
            Ok((Who { id: r.get(0)?, name: r.get(1)?, role: r.get(2)?, session: t.clone() }, r.get::<_, i64>(3)?))
        })
        .optional()
        .ok()??;
    let age = now() - seen;
    if age > IDLE {
        let _ = c.execute("DELETE FROM sessions WHERE token=?1", [&t]);
        return None;
    }
    if age > 300 {
        let _ = c.execute("UPDATE sessions SET seen=?1 WHERE token=?2", params![now(), t]);
    }
    Some(w)
}

/// Browsers say where a request came from. Refuse changes that another site started.
pub fn same_origin(h: &HeaderMap) -> bool {
    let get = |k: header::HeaderName| h.get(k).and_then(|v| v.to_str().ok());
    match (get(header::ORIGIN), get(header::HOST)) {
        (Some(o), Some(host)) => o.split_once("://").is_some_and(|(_, o)| o == host),
        (None, _) => h.get("sec-fetch-site").is_none_or(|v| v == "same-origin" || v == "none"),
        _ => false,
    }
}

const OPEN: [&str; 4] = ["/health", "/me", "/login", "/setup"];
/// Only for people who signed in, never for tokens.
const KEYS: [&str; 5] = ["/accounts", "/tokens", "/sessions", "/password", "/vault"];
/// What a read-only account may see. Everything else is refused by default.
const VIEWER: [&str; 10] = ["/ui", "/overview", "/history", "/hardware", "/apps", "/services", "/alerts", "/events", "/password", "/logout"];

pub async fn gate(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let read = matches!(*req.method(), Method::GET | Method::HEAD);
    let socket = req.headers().contains_key(header::UPGRADE);
    let token = bearer(req.headers()).is_some();
    if (!read || socket) && !token && !same_origin(req.headers()) {
        return E(StatusCode::FORBIDDEN, "This request came from another site.".into()).into_response();
    }
    let w = who(&app, req.headers());
    let open = OPEN.contains(&path.as_str()) || path.starts_with("/share/join/");
    if !open {
        let Some(w) = &w else {
            return E(StatusCode::UNAUTHORIZED, "Sign in first.".into()).into_response();
        };
        let allowed = VIEWER.contains(&path.as_str()) && (read || path == "/password" || path == "/logout");
        if w.role != "admin" && !allowed {
            return E(StatusCode::FORBIDDEN, "This account can only look.".into()).into_response();
        }
        // A token that got into the wrong hands must not make itself more ways in.
        if w.session.is_empty() && KEYS.iter().any(|k| path == *k || path.strip_prefix(k).is_some_and(|r| r.starts_with('/'))) {
            return E(StatusCode::FORBIDDEN, "Accounts and tokens can only be managed after signing in, not with a token.".into()).into_response();
        }
    }
    let ip = client(req.headers(), peer);
    let line = format!("{} {path}", req.method());
    let name = w.as_ref().map(|w| w.name.clone()).unwrap_or_else(|| "-".into());
    req.extensions_mut().insert(w);
    req.extensions_mut().insert(ip);
    let r = next.run(req).await;
    if !read {
        app.db.audit(&name, &ip.to_string(), &line, r.status().as_u16());
    }
    r
}

type Me = Extension<Option<Who>>;
type Ip = Extension<IpAddr>;

fn code_file() -> std::path::PathBuf {
    common::state_dir().join("state/setup-code")
}
pub fn needs_setup() -> bool {
    code_file().exists()
}
fn check_password(p: &str) -> Result<()> {
    if p.chars().count() < 10 {
        bail!("Use at least 10 characters for the password.");
    }
    if p.len() > 1024 {
        bail!("That password is too long.");
    }
    Ok(())
}
fn check_name(n: &str) -> Result<()> {
    if n.is_empty() || n.len() > 32 || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        bail!("A user name has up to 32 letters, digits, dots, hyphens or underscores.");
    }
    Ok(())
}
fn new_session(app: &App, user: i64, h: &HeaderMap, ip: IpAddr) -> Result<Response, E> {
    let t = random_token();
    let agent: String = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(200).collect();
    app.db.lock().execute("INSERT INTO sessions VALUES(?1,?2,?3,?3,?4,?5)", params![sha(&t), user, now(), agent, ip.to_string()])?;
    let secure = if h.get("x-forwarded-proto").is_some_and(|p| p == "https") { "; Secure" } else { "" };
    let c = format!("{COOKIE}={t}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}", 90 * 86400);
    Ok(([(header::SET_COOKIE, c)], Json(json!({ "ok": true }))).into_response())
}

async fn me(State(app): S, Extension(w): Me) -> R {
    Ok(Json(json!({
        "user": w.as_ref().map(|w| &w.name),
        "role": w.as_ref().map(|w| &w.role),
        "setup": code_file().exists(),
        "hostname": common::hw::read("/etc/hostname"),
        "locale": app.db.get::<Option<String>>("locale"),
    })))
}
#[derive(Deserialize)]
struct Setup {
    code: String,
    name: String,
    password: String,
}
/// Create the owner's account with the one-time code. Also used to regain access, because the
/// code can only be made again by someone who can write to the card.
async fn setup(State(app): S, Extension(ip): Ip, h: HeaderMap, Json(b): Json<Setup>) -> Result<Response, E> {
    limited(&app, ip)?;
    let code = std::fs::read_to_string(code_file()).unwrap_or_default();
    if code.trim().is_empty() || sha(code.trim()) != sha(b.code.trim()) {
        app.limits.failed(ip);
        return Err(E(StatusCode::FORBIDDEN, "That setup code is not right.".into()));
    }
    check_name(&b.name)?;
    check_password(&b.password)?;
    let hash = hash(b.password).await?;
    let id = {
        let mut c = app.db.lock();
        let t = c.transaction()?;
        t.execute("DELETE FROM users WHERE role='admin'", [])?;
        t.execute("DELETE FROM users WHERE name=?1", [&b.name])?;
        t.execute("INSERT INTO users(name,role,hash) VALUES(?1,'admin',?2)", params![b.name, hash])?;
        let id = t.last_insert_rowid();
        std::fs::remove_file(code_file())?;
        t.commit()?;
        id
    };
    app.limits.clear(ip);
    new_session(&app, id, &h, ip)
}
#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
}
async fn login(State(app): S, Extension(ip): Ip, h: HeaderMap, Json(b): Json<Login>) -> Result<Response, E> {
    limited(&app, ip)?;
    let row: Option<(i64, String)> = app.db.lock().query_row("SELECT id,hash FROM users WHERE name=?1", [&b.name], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if !verify(b.password, row.as_ref().map(|r| r.1.clone())).await {
        app.limits.failed(ip);
        return Err(E(StatusCode::UNAUTHORIZED, "Wrong user name or password.".into()));
    }
    app.limits.clear(ip);
    new_session(&app, row.unwrap().0, &h, ip)
}
async fn logout(State(app): S, Extension(w): Me) -> Result<Response, E> {
    if let Some(w) = w {
        app.db.lock().execute("DELETE FROM sessions WHERE token=?1", [&w.session])?;
    }
    Ok(([(header::SET_COOKIE, format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"))], Json(json!({ "ok": true }))).into_response())
}
#[derive(Deserialize)]
struct Change {
    current: String,
    new: String,
}
async fn password(State(app): S, Extension(w): Me, Extension(ip): Ip, Json(b): Json<Change>) -> R {
    let w = w.filter(|w| w.id > 0).ok_or(E(StatusCode::FORBIDDEN, "Sign in with a password first.".into()))?;
    confirm(&app, &w, ip, b.current).await?;
    check_password(&b.new)?;
    let h = hash(b.new).await?;
    let c = app.db.lock();
    c.execute("UPDATE users SET hash=?1 WHERE id=?2", params![h, w.id])?;
    c.execute("DELETE FROM sessions WHERE user=?1 AND token<>?2", params![w.id, w.session])?;
    ok()
}
/// Ask for the password again before something sensitive.
pub async fn confirm(app: &App, w: &Who, ip: IpAddr, password: String) -> Result<(), E> {
    limited(app, ip)?;
    let stored: Option<String> = app.db.lock().query_row("SELECT hash FROM users WHERE id=?1", [w.id], |r| r.get(0)).optional()?;
    if !verify(password, stored).await {
        app.limits.failed(ip);
        return Err(E(StatusCode::FORBIDDEN, "The password is not right.".into()));
    }
    Ok(())
}

async fn list(State(app): S, Extension(w): Me) -> R {
    let c = app.db.lock();
    let mut s = c.prepare("SELECT id,name,role FROM users ORDER BY id")?;
    let users: Vec<_> = s.query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)? })))?.flatten().collect();
    let mut s = c.prepare("SELECT id,name,scope,created,seen,expires FROM tokens ORDER BY id")?;
    let tokens: Vec<_> = s
        .query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "scope": r.get::<_, String>(2)?, "created": r.get::<_, i64>(3)?, "seen": r.get::<_, Option<i64>>(4)?, "expires": r.get::<_, i64>(5)? })))?
        .flatten()
        .collect();
    let mine = w.map(|w| w.session).unwrap_or_default();
    let mut s = c.prepare("SELECT s.token,u.name,s.created,s.seen,s.agent,s.address FROM sessions s JOIN users u ON u.id=s.user ORDER BY s.seen DESC")?;
    let sessions: Vec<_> = s
        .query_map([], |r| {
            let t: String = r.get(0)?;
            Ok(json!({ "id": &t[..16], "current": t == mine, "user": r.get::<_, String>(1)?, "created": r.get::<_, i64>(2)?, "seen": r.get::<_, i64>(3)?, "agent": r.get::<_, String>(4)?, "address": r.get::<_, String>(5)? }))
        })?
        .flatten()
        .collect();
    Ok(Json(json!({ "users": users, "tokens": tokens, "sessions": sessions })))
}
/// Only read-only accounts can be added; the owner's account comes from setup.
async fn add_viewer(State(app): S, Json(b): Json<Login>) -> R {
    check_name(&b.name)?;
    check_password(&b.password)?;
    let h = hash(b.password).await?;
    if app.db.lock().execute("INSERT OR IGNORE INTO users(name,role,hash) VALUES(?1,'viewer',?2)", params![b.name, h])? == 0 {
        return Err(E(StatusCode::CONFLICT, "That name is taken.".into()));
    }
    ok()
}
async fn remove_user(State(app): S, Path(id): Path<i64>) -> R {
    if app.db.lock().execute("DELETE FROM users WHERE id=?1 AND role<>'admin'", [id])? == 0 {
        return Err(crate::not_found("That account"));
    }
    ok()
}
async fn end_session(State(app): S, Path(id): Path<String>) -> R {
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(crate::not_found("That session"));
    }
    app.db.lock().execute("DELETE FROM sessions WHERE substr(token,1,16)=?1", [id])?;
    ok()
}
#[derive(Deserialize)]
struct NewToken {
    name: String,
    scope: String,
    /// Days until it ends; 0 is never.
    #[serde(default)]
    days: u32,
}
async fn add_token(State(app): S, Json(b): Json<NewToken>) -> R {
    if !["read", "admin", "ai", "mcp-read", "mcp-act"].contains(&b.scope.as_str()) || b.name.is_empty() || b.name.len() > 60 {
        return Err(anyhow::anyhow!("Give the token a name and a known scope.").into());
    }
    if b.days > 3650 {
        return Err(anyhow::anyhow!("A token can last up to 3650 days, or have no end.").into());
    }
    let end = if b.days == 0 { 0 } else { now() + b.days as i64 * 86400 };
    let t = format!("nvr_{}", random_token());
    app.db.lock().execute("INSERT INTO tokens(name,hash,scope,created,expires) VALUES(?1,?2,?3,?4,?5)", params![b.name, sha(&t), b.scope, now(), end])?;
    Ok(Json(json!({ "token": t })))
}
async fn remove_token(State(app): S, Path(id): Path<i64>) -> R {
    app.db.lock().execute("DELETE FROM tokens WHERE id=?1", [id])?;
    ok()
}
async fn audit(State(app): S) -> R {
    let c = app.db.lock();
    let mut s = c.prepare("SELECT time,who,address,action,status FROM audit ORDER BY id DESC LIMIT 300")?;
    let v: Vec<_> = s
        .query_map([], |r| Ok(json!({ "time": r.get::<_, i64>(0)?, "who": r.get::<_, String>(1)?, "address": r.get::<_, String>(2)?, "action": r.get::<_, String>(3)?, "status": r.get::<_, i64>(4)? })))?
        .flatten()
        .collect();
    Ok(Json(json!(v)))
}

/// How the dashboard looks. It holds nothing secret, so read-only accounts get it too.
async fn ui(State(app): S) -> R {
    Ok(Json(app.db.get("ui")))
}
async fn set_ui(State(app): S, Json(v): Json<serde_json::Value>) -> R {
    if !v.is_object() || v.to_string().len() > 4000 {
        return Err(anyhow::anyhow!("These settings cannot be saved.").into());
    }
    app.db.set("ui", &v)?;
    ok()
}
/// The helper leaves our key here once it could open the main key.
pub fn take_key() -> bool {
    let key = std::fs::read_to_string(common::run_dir().join("key")).ok().and_then(|k| common::seal::unhex(k.trim())?.try_into().ok());
    key.map(common::seal::set_key).is_some()
}
async fn vault() -> R {
    let mut v = crate::helper(common::proto::Request::VaultStatus).await?;
    v["locked"] = json!(v["locked"] == true || !common::seal::ready());
    Ok(Json(v))
}
async fn vault_key() -> R {
    Ok(Json(json!({ "key": crate::helper(common::proto::Request::VaultKey).await? })))
}
#[derive(Deserialize)]
struct Recover {
    key: String,
}
async fn vault_recover(Json(b): Json<Recover>) -> R {
    crate::helper(common::proto::Request::VaultRecover { key: b.key }).await?;
    take_key();
    ok()
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/me", get(me))
        .route("/ui", get(ui).put(set_ui))
        .route("/vault", get(vault))
        .route("/vault/key", post(vault_key))
        .route("/vault/recover", post(vault_recover))
        .route("/setup", post(setup))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/password", post(password))
        .route("/accounts", get(list).post(add_viewer))
        .route("/accounts/{id}", delete(remove_user))
        .route("/sessions/{id}", delete(end_session))
        .route("/tokens", post(add_token))
        .route("/tokens/{id}", delete(remove_token))
        .route("/audit", get(audit))
}
