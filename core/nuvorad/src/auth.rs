//! Accounts, sessions, access tokens, and the check that every API request passes through.
use crate::db::now;
use crate::rights::{DO, Need, Rights, SEE};
use crate::{App, E, R, S, ok};
use anyhow::{Result, bail};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng, rand_core::RngCore};
use argon2::{Algorithm, Argon2, Params, Version};
use axum::extract::{ConnectInfo, MatchedPath, Path, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router, routing::*};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const COOKIE: &str = "nuvora";
const IDLE: i64 = 14 * 86400;
/// Nobody stays signed in longer than this, however often they come back.
const LONGEST: i64 = 90 * 86400;
/// Sessions that one account can have at the same time.
const SESSIONS: i64 = 20;

/// The account behind a request.
#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub id: i64,
    pub name: String,
    /// Hash of the session token; empty for access tokens.
    pub session: String,
    pub rights: Rights,
    /// Has to choose a new password before anything else.
    pub must_change: bool,
    /// The group asks for a second step, and it has to be set up before anything else.
    pub must_second: bool,
}
impl Who {
    /// Signed in, not a program with a token.
    pub fn person(&self) -> bool {
        !self.session.is_empty()
    }
}

/// Accounts from before 0.5 get a group. The column `role` stays right, so that going back to an
/// older version neither locks the owner out nor gives anybody more than before.
pub fn bring_forward(c: &Connection) -> Result<()> {
    for (kind, name, rights) in crate::rights::built_in() {
        c.execute("INSERT INTO groups(name,kind,rights) SELECT ?1,?2,?3 WHERE NOT EXISTS (SELECT 1 FROM groups WHERE kind=?2)", params![name, kind, serde_json::to_string(&rights)?])?;
    }
    c.execute("INSERT INTO members SELECT u.id,g.id FROM users u JOIN groups g ON g.kind=CASE u.role WHEN 'admin' THEN 'owner' ELSE 'viewer' END WHERE u.placed=0 AND u.id NOT IN (SELECT user FROM members)", [])?;
    // Only once for each account: whoever was taken out of every group stays without one.
    c.execute("UPDATE users SET placed=1", [])?;
    crate::people::number(c)?;
    c.execute("UPDATE tokens SET user=(SELECT min(id) FROM users WHERE role='admin') WHERE user IS NULL", [])?;
    Ok(())
}
/// Everything the groups of an account allow together.
pub fn rights_of(c: &Connection, user: i64) -> rusqlite::Result<Rights> {
    let mut s = c.prepare_cached("SELECT g.kind,g.rights FROM members m JOIN groups g ON g.id=m.grp WHERE m.user=?1")?;
    let mut all = Rights::default();
    for (kind, r) in s.query_map([user], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.flatten() {
        // Text that cannot be read gives nothing. Only the built-in group makes an owner.
        let r = if kind == "owner" { Rights::all() } else { Rights { owner: false, ..serde_json::from_str(&r).unwrap_or_default() } };
        all = all.plus(&r);
    }
    Ok(all)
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

/// Failed attempts by address and by account.
#[derive(Default)]
pub struct Limits(Mutex<HashMap<String, (u32, Instant)>>);
impl Limits {
    /// Seconds to wait before the next try. One address may fail 5 times. An account may be tried
    /// 30 times from anywhere, and then waits a minute at most, so that strangers can slow its
    /// owner down but not lock them out.
    fn wait(&self, key: &str) -> Option<u64> {
        // Codes of a second step (`@2 name`) are only tried by somebody who knows the password.
        let (free, most) = if key.starts_with('@') && !key.starts_with("@2 ") { (30, 60) } else { (5, 900) };
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3600));
        let (n, t) = m.get(key)?;
        let pause = if *n < free { 0 } else { (15u64 << (n - free).min(6)).min(most) };
        pause.checked_sub(t.elapsed().as_secs()).filter(|s| *s > 0)
    }
    /// Tells how often in a row this happened for the name.
    pub fn failed(&self, ip: IpAddr, name: &str) -> u32 {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for key in [ip.to_string(), format!("@{name}")] {
            // Names that do not exist must not fill the memory.
            if m.len() < 20_000 || m.contains_key(&key) {
                let e = m.entry(key).or_insert((0, Instant::now()));
                *e = (e.0 + 1, Instant::now());
            }
        }
        m.get(&format!("@{name}")).map_or(0, |e| e.0)
    }
    pub fn clear(&self, ip: IpAddr, name: &str) {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.remove(&ip.to_string());
        m.remove(&format!("@{name}"));
    }
}
pub fn limited(app: &App, ip: IpAddr, name: &str) -> Result<(), E> {
    match app.limits.wait(&ip.to_string()).max(app.limits.wait(&format!("@{name}"))) {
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
/// Apps on other ports of this machine share its host name. The prefix keeps them from setting
/// this cookie, and as a secure cookie it is not sent to their unencrypted pages.
const SAFE: &str = "__Host-nuvora";
/// Set by the server itself, never by the other side: the request came from a program on this
/// machine, such as the text screen, without a proxy in between.
pub const NEAR: &str = "x-nuvora-near";
/// Cookies that prove who somebody is here.
pub fn ours(name: &str) -> bool {
    [SAFE, COOKIE, crate::guard::BROWSER].iter().any(|n| name.eq_ignore_ascii_case(n))
}
fn cookie_name(h: &HeaderMap) -> &'static str {
    if h.contains_key(NEAR) { COOKIE } else { SAFE }
}
fn cookie(h: &HeaderMap) -> Option<&str> {
    let name = cookie_name(h);
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('='))
}
pub fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}
/// Look up an access token: its scope, and its owner with what the scope leaves of their rights.
pub fn token(app: &App, h: &HeaderMap) -> Option<(String, Who)> {
    let t = sha(bearer(h)?);
    let c = app.db.read();
    let (name, scope, seen, id, user) = c
        .query_row(
            "SELECT t.name,t.scope,t.seen,u.id,u.name FROM tokens t JOIN users u ON u.id=t.user WHERE t.hash=?1 AND (t.expires=0 OR t.expires>?2) AND u.disabled=0 AND u.must_change=0",
            params![t, now()],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?)),
        )
        .optional()
        .ok()??;
    let [_, _, _, (_, _, look)] = crate::rights::built_in();
    let scoped = match scope.as_str() {
        "admin" => Rights::all(),
        "read" => look,
        "ai" => Rights::of(&[("ai", DO)]),
        "mcp-read" => Rights::of(&[("apps", SEE), ("system", SEE)]),
        "mcp-act" => Rights::of(&[("apps", DO), ("system", SEE), ("backups", DO)]),
        _ => Rights::default(),
    };
    let rights = rights_of(&c, id).ok()?.within(&scoped);
    drop(c);
    // Busy scripts must not cause a write to the card with every call.
    if now() - seen.unwrap_or(0) >= 60 {
        let _ = app.db.lock().execute("UPDATE tokens SET seen=?1 WHERE hash=?2", params![now(), t]);
    }
    Some((scope, Who { id, name: format!("{user} (token {name})"), session: String::new(), rights, must_change: false, must_second: false }))
}
pub fn who(app: &App, h: &HeaderMap) -> Option<Who> {
    if bearer(h).is_some() {
        return token(app, h).filter(|(s, _)| s == "admin" || s == "read").map(|(_, w)| w);
    }
    let t = sha(cookie(h)?);
    let c = app.db.read();
    let (id, name, must_change, seen, created) = c
        .query_row("SELECT u.id,u.name,u.must_change,s.seen,s.created FROM sessions s JOIN users u ON u.id=s.user WHERE s.token=?1 AND u.disabled=0", [&t], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
        })
        .optional()
        .ok()??;
    let age = now() - seen;
    if age > IDLE || now() - created > LONGEST {
        drop(c);
        let _ = app.db.lock().execute("DELETE FROM sessions WHERE token=?1", [&t]);
        return None;
    }
    let (rights, must_second) = (rights_of(&c, id).ok()?, crate::second::missing(&c, id).ok()?);
    drop(c);
    if age > 300 {
        let _ = app.db.lock().execute("UPDATE sessions SET seen=?1 WHERE token=?2", params![now(), t]);
    }
    Some(Who { id, name, session: t, rights, must_change, must_second })
}

/// Wait until these rights are no longer those of the session, or the session has ended.
/// Connections that stay open for long are cut then.
pub async fn until_changed(app: Arc<App>, w: Who) {
    let mut rx = app.access.subscribe();
    loop {
        let now = {
            let c = app.db.read();
            // Tokens have no session. Any change ends their connections.
            c.query_row("SELECT 1 FROM sessions s JOIN users u ON u.id=s.user WHERE s.token=?1 AND u.disabled=0", [&w.session], |_| Ok(())).ok().and_then(|_| rights_of(&c, w.id).ok())
        };
        if w.person() && now.as_ref() != Some(&w.rights) || rx.changed().await.is_err() || !w.person() {
            return;
        }
    }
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

pub async fn gate(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    // The address as the program knows it, such as `/api/apps/{id}/{action}`.
    let known = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned()).unwrap_or_default();
    let read = matches!(*req.method(), Method::GET | Method::HEAD);
    let socket = req.headers().contains_key(header::UPGRADE);
    let token = bearer(req.headers()).is_some();
    if (!read || socket) && !token && !same_origin(req.headers()) {
        return E(StatusCode::FORBIDDEN, "This request came from another site.".into()).into_response();
    }
    let mut w = who(&app, req.headers());
    // A server that only borrows the AI of this one still shows whether it is there and how busy it is.
    if w.is_none() && read && ["/api/overview", "/api/me"].contains(&known.as_str()) {
        w = self::token(&app, req.headers()).filter(|(s, _)| s == "ai").map(|(_, w)| w);
    }
    let need = crate::rights::need(req.method(), &known);
    if need != Some(Need::Open) {
        let Some(w) = &w else {
            return E(StatusCode::UNAUTHORIZED, "Sign in first.".into()).into_response();
        };
        let Some(need) = need else {
            return crate::not_found("That address").into_response();
        };
        if w.must_change && !["/api/password", "/api/logout", "/api/ui"].contains(&known.as_str()) {
            return E(StatusCode::FORBIDDEN, "Choose a new password first.".into()).into_response();
        }
        let own = ["/api/password", "/api/logout", "/api/ui", "/api/mine", "/api/second", "/api/passkeys", "/api/confirm"];
        if w.must_second && !own.iter().any(|p| known.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with('/'))) {
            return E(StatusCode::FORBIDDEN, "Set up a second step for signing in first.".into()).into_response();
        }
        let id = known.starts_with("/api/apps/{id}").then(|| path.trim_start_matches("/api").split('/').nth(2)).flatten();
        if !w.rights.allows(need, id, w.person()) {
            return E(StatusCode::FORBIDDEN, "Your account is not allowed to do this.".into()).into_response();
        }
        if crate::rights::careful(req.method(), &known) {
            if w.person() && let Err(e) = crate::second::ask_again(&app, w) {
                return e.into_response();
            }
            // Moving an app between two servers needs its backup, and works with a token.
            if !w.person() && !known.starts_with("/api/backups/") {
                return E(StatusCode::FORBIDDEN, "This needs a person who is signed in, not a token.".into()).into_response();
            }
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

pub type Me = Extension<Option<Who>>;
pub type Ip = Extension<IpAddr>;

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
pub fn new_session(app: &Arc<App>, user: i64, h: &HeaderMap, ip: IpAddr) -> Result<Response, E> {
    let t = random_token();
    let agent: String = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(200).collect();
    let browser = {
        let c = app.db.lock();
        c.execute("INSERT INTO sessions VALUES(?1,?2,?3,?3,?4,?5)", params![sha(&t), user, now(), agent, ip.to_string()])?;
        crate::second::mark(&c, &sha(&t))?;
        c.execute("DELETE FROM sessions WHERE user=?1 AND token<>?2 AND token NOT IN (SELECT token FROM sessions WHERE user=?1 ORDER BY token=?2 DESC, seen DESC, created DESC, rowid DESC LIMIT ?3)", params![user, sha(&t), SESSIONS])?;
        crate::guard::signed_in(app, &c, user, h, ip)?
    };
    let (name, secure) = (cookie_name(h), if h.contains_key(NEAR) { "" } else { "; Secure" });
    let c = format!("{name}={t}; Path=/; HttpOnly; SameSite=Strict; Max-Age={LONGEST}{secure}");
    let mut r = Json(json!({ "ok": true })).into_response();
    for c in [Some(c), browser].into_iter().flatten() {
        r.headers_mut().append(header::SET_COOKIE, c.parse().map_err(anyhow::Error::from)?);
    }
    Ok(r)
}

async fn me(State(app): S, Extension(w): Me) -> R {
    Ok(Json(json!({
        "user": w.as_ref().map(|w| &w.name),
        // Servers on an older version ask for this.
        "role": w.as_ref().map(|w| if w.rights.owner { "admin" } else { "viewer" }),
        "rights": w.as_ref().map(|w| &w.rights),
        "must_change": w.as_ref().is_some_and(|w| w.must_change),
        "must_second": w.as_ref().is_some_and(|w| w.must_second),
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
    limited(&app, ip, "")?;
    let code = std::fs::read_to_string(code_file()).unwrap_or_default();
    if code.trim().is_empty() || sha(code.trim()) != sha(b.code.trim()) {
        app.limits.failed(ip, "");
        return Err(E(StatusCode::FORBIDDEN, "That setup code is not right.".into()));
    }
    check_name(&b.name)?;
    check_password(&b.password)?;
    let hash = hash(b.password).await?;
    let id = {
        let mut c = app.db.lock();
        let t = c.transaction()?;
        t.execute("DELETE FROM users WHERE id IN (SELECT user FROM members WHERE grp IN (SELECT id FROM groups WHERE kind='owner'))", [])?;
        t.execute("DELETE FROM users WHERE name=?1", [&b.name])?;
        t.execute("INSERT INTO users(name,role,hash,placed) VALUES(?1,'admin',?2,1)", params![b.name, hash])?;
        let id = t.last_insert_rowid();
        t.execute("INSERT INTO members SELECT ?1,id FROM groups WHERE kind='owner'", [id])?;
        crate::people::number(&t)?;
        std::fs::remove_file(code_file())?;
        t.commit()?;
        id
    };
    app.limits.clear(ip, &b.name);
    app.access_changed();
    new_session(&app, id, &h, ip)
}
#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
}
async fn login(State(app): S, Extension(ip): Ip, h: HeaderMap, Json(mut b): Json<Login>) -> Result<Response, E> {
    // No account has such a name, and it must not count for another one.
    if check_name(&b.name).is_err() {
        b.name = "?".into();
    }
    limited(&app, ip, &b.name)?;
    let row: Option<(i64, String)> = app.db.read().query_row("SELECT id,hash FROM users WHERE name=?1 AND disabled=0", [&b.name], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if !verify(b.password, row.as_ref().map(|r| r.1.clone())).await {
        let n = app.limits.failed(ip, &b.name);
        crate::guard::failed(&app, &b.name, false, n, ip);
        return Err(E(StatusCode::UNAUTHORIZED, "Wrong user name or password.".into()));
    }
    app.limits.clear(ip, &b.name);
    let user = row.unwrap().0;
    if let Some(more) = crate::second::after_password(&app, user, &b.name)? {
        return Ok(Json(more).into_response());
    }
    new_session(&app, user, &h, ip)
}
async fn logout(State(app): S, Extension(w): Me, h: HeaderMap) -> Result<Response, E> {
    if let Some(w) = w {
        app.db.lock().execute("DELETE FROM sessions WHERE token=?1", [&w.session])?;
    }
    Ok(([(header::SET_COOKIE, format!("{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}", cookie_name(&h), if h.contains_key(NEAR) { "" } else { "; Secure" }))], Json(json!({ "ok": true }))).into_response())
}
#[derive(Deserialize)]
struct Change {
    current: String,
    new: String,
}
async fn password(State(app): S, Extension(w): Me, Extension(ip): Ip, Json(b): Json<Change>) -> R {
    let w = w.filter(|w| w.id > 0).ok_or(E(StatusCode::FORBIDDEN, "Sign in with a password first.".into()))?;
    let old = b.current.clone();
    confirm(&app, &w, ip, b.current).await?;
    check_password(&b.new)?;
    if b.new == old {
        return Err(anyhow::anyhow!("Choose a password that is different from the old one.").into());
    }
    let h = hash(b.new).await?;
    let c = app.db.lock();
    c.execute("UPDATE users SET hash=?1,must_change=0 WHERE id=?2", params![h, w.id])?;
    c.execute("DELETE FROM sessions WHERE user=?1 AND token<>?2", params![w.id, w.session])?;
    ok()
}
/// Ask for the password again before something sensitive.
pub async fn confirm(app: &App, w: &Who, ip: IpAddr, password: String) -> Result<(), E> {
    limited(app, ip, &w.name)?;
    let stored: Option<String> = app.db.read().query_row("SELECT hash FROM users WHERE id=?1", [w.id], |r| r.get(0)).optional()?;
    if !verify(password, stored).await {
        app.limits.failed(ip, &w.name);
        return Err(E(StatusCode::FORBIDDEN, "The password is not right.".into()));
    }
    Ok(())
}

type Rows = Vec<serde_json::Value>;
fn tokens(c: &Connection, of: Option<i64>) -> Result<Rows> {
    let mut s = c.prepare("SELECT t.id,t.name,t.scope,t.created,t.seen,t.expires,u.name FROM tokens t JOIN users u ON u.id=t.user WHERE ?1 IS NULL OR t.user=?1 ORDER BY t.id")?;
    let v = s.query_map([of], |r| {
        Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "scope": r.get::<_, String>(2)?, "created": r.get::<_, i64>(3)?, "seen": r.get::<_, Option<i64>>(4)?, "expires": r.get::<_, i64>(5)?, "user": r.get::<_, String>(6)? }))
    })?;
    Ok(v.flatten().collect())
}
fn sessions(c: &Connection, of: Option<i64>, mine: &str) -> Result<Rows> {
    let mut s = c.prepare("SELECT s.token,u.name,s.created,s.seen,s.agent,s.address FROM sessions s JOIN users u ON u.id=s.user WHERE ?1 IS NULL OR s.user=?1 ORDER BY s.seen DESC")?;
    let v = s.query_map([of], |r| {
        let t: String = r.get(0)?;
        Ok(json!({ "id": &t[..16], "current": t == mine, "user": r.get::<_, String>(1)?, "created": r.get::<_, i64>(2)?, "seen": r.get::<_, i64>(3)?, "agent": r.get::<_, String>(4)?, "address": r.get::<_, String>(5)? }))
    })?;
    Ok(v.flatten().collect())
}
pub fn signed(w: Option<Who>) -> Result<Who, E> {
    w.ok_or(E(StatusCode::UNAUTHORIZED, "Sign in first.".into()))
}
/// What belongs to the person who asks.
async fn mine(State(app): S, Extension(w): Me) -> R {
    let w = signed(w)?;
    let access = crate::people::own(&app, &w)?;
    let c = app.db.read();
    Ok(Json(json!({ "access": access, "tokens": tokens(&c, Some(w.id))?, "sessions": sessions(&c, Some(w.id), &w.session)?, "second": crate::second::own(&c, w.id)? })))
}
/// All accounts and groups.
async fn list(State(app): S, Extension(w): Me) -> R {
    let w = signed(w)?;
    let c = app.db.read();
    let mut s = c.prepare("SELECT u.id,u.name,u.disabled,u.must_change,(SELECT group_concat(grp) FROM members WHERE user=u.id),u.totp<>'' OR EXISTS(SELECT 1 FROM passkeys WHERE user=u.id) FROM users u ORDER BY u.id")?;
    let mut users: Rows = s
        .query_map([], |r| {
            let g: Vec<i64> = r.get::<_, Option<String>>(4)?.unwrap_or_default().split(',').filter_map(|x| x.parse().ok()).collect();
            Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "disabled": r.get::<_, bool>(2)?, "must_change": r.get::<_, bool>(3)?, "second": r.get::<_, bool>(5)?, "groups": g }))
        })?
        .flatten()
        .collect();
    for u in &mut users {
        let r = rights_of(&c, u["id"].as_i64().unwrap_or(0))?;
        u["owner"] = json!(r.owner);
        u["yours"] = json!(w.rights.covers(&r));
    }
    let mut s = c.prepare("SELECT id,name,kind,rights,second FROM groups ORDER BY kind='',id")?;
    let groups: Rows = s
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, bool>(4)?)))?
        .flatten()
        .map(|(id, name, kind, r, second)| {
            let r = if kind == "owner" { Rights::all() } else { serde_json::from_str(&r).unwrap_or_default() };
            json!({ "id": id, "name": name, "kind": kind, "second": second, "yours": w.rights.covers(&r), "rights": r })
        })
        .collect();
    Ok(Json(json!({ "users": users, "groups": groups, "areas": crate::rights::AREAS, "tokens": tokens(&c, None)?, "sessions": sessions(&c, None, &w.session)? })))
}

fn refused(what: &str) -> E {
    E(StatusCode::FORBIDDEN, what.into())
}
/// Run a change of accounts or groups. It is only kept if an owner who can sign in is left, and
/// everybody's live connections start again with their new rights.
fn change<T>(app: &App, f: impl FnOnce(&Connection) -> Result<T, E>) -> Result<T, E> {
    let out = {
        let mut c = app.db.lock();
        let t = c.transaction()?;
        let out = f(&t)?;
        crate::people::number(&t)?;
        t.execute("UPDATE users SET role=CASE WHEN id IN (SELECT m.user FROM members m JOIN groups g ON g.id=m.grp WHERE g.kind='owner') THEN 'admin' ELSE 'viewer' END", [])?;
        if t.query_row("SELECT count(*) FROM users WHERE role='admin' AND disabled=0", [], |r| r.get::<_, i64>(0))? == 0 {
            return Err(E(StatusCode::CONFLICT, "The last owner has to stay.".into()));
        }
        t.commit()?;
        out
    };
    app.access_changed();
    Ok(out)
}
fn set_groups(c: &Connection, w: &Who, user: i64, groups: &[i64]) -> Result<(), E> {
    c.execute("DELETE FROM members WHERE user=?1", [user])?;
    for g in groups {
        c.execute("INSERT OR IGNORE INTO members VALUES(?1,?2)", params![user, g]).map_err(|_| crate::not_found("That group"))?;
    }
    if !w.rights.covers(&rights_of(c, user)?) {
        return Err(refused("You can only give permissions that you have yourself."));
    }
    Ok(())
}
#[derive(Deserialize)]
struct Account {
    name: Option<String>,
    password: Option<String>,
    groups: Option<Vec<i64>>,
    disabled: Option<bool>,
    /// The person has to choose a password of their own.
    must_change: Option<bool>,
    /// The phone or the passkey is lost: take the second step away.
    #[serde(default)]
    reset_second: bool,
}
async fn add_user(State(app): S, Extension(w): Me, Json(b): Json<Account>) -> R {
    let (w, name, password) = (signed(w)?, b.name.unwrap_or_default(), b.password.unwrap_or_default());
    check_name(&name)?;
    check_password(&password)?;
    let h = hash(password).await?;
    let id = change(&app, |c| {
        if c.execute("INSERT OR IGNORE INTO users(name,role,hash,must_change,placed) VALUES(?1,'viewer',?2,?3,1)", params![name, h, b.must_change.unwrap_or(false)])? == 0 {
            return Err(E(StatusCode::CONFLICT, "That name is taken.".into()));
        }
        let id = c.last_insert_rowid();
        let groups = match b.groups {
            Some(g) => g,
            None => vec![c.query_row("SELECT id FROM groups WHERE kind='viewer'", [], |r| r.get(0))?],
        };
        set_groups(c, &w, id, &groups)?;
        Ok(id)
    })?;
    Ok(Json(json!({ "id": id })))
}
/// Rights of an account that somebody wants to change. Nobody can touch accounts above their own.
fn below(c: &Connection, w: &Who, user: i64) -> Result<(), E> {
    if c.query_row("SELECT 1 FROM users WHERE id=?1", [user], |_| Ok(())).optional()?.is_none() {
        return Err(crate::not_found("That account"));
    }
    if !w.rights.covers(&rights_of(c, user)?) {
        return Err(refused("This account has more permissions than yours."));
    }
    Ok(())
}
async fn edit_user(State(app): S, Extension(w): Me, Path(id): Path<i64>, Json(b): Json<Account>) -> R {
    let w = signed(w)?;
    if id == w.id && b.password.is_some() {
        return Err(refused("Change your own password with your current one."));
    }
    let h = match b.password {
        Some(p) => {
            check_password(&p)?;
            Some(hash(p).await?)
        }
        None => None,
    };
    if let Some(n) = &b.name {
        check_name(n)?;
    }
    change(&app, |c| {
        below(c, &w, id)?;
        if let Some(n) = &b.name {
            c.execute("UPDATE users SET name=?1 WHERE id=?2", params![n, id]).map_err(|_| E(StatusCode::CONFLICT, "That name is taken.".into()))?;
        }
        if let Some(h) = h {
            c.execute("UPDATE users SET hash=?1,must_change=?2 WHERE id=?3", params![h, b.must_change.unwrap_or(true), id])?;
            c.execute("DELETE FROM sessions WHERE user=?1", [id])?;
        }
        if let Some(d) = b.disabled {
            c.execute("UPDATE users SET disabled=?1 WHERE id=?2", params![d, id])?;
            if d {
                c.execute("DELETE FROM sessions WHERE user=?1", [id])?;
            }
        }
        if b.reset_second {
            crate::second::reset(c, id)?;
        }
        if let Some(g) = &b.groups {
            set_groups(c, &w, id, g)?;
        }
        Ok(())
    })?;
    ok()
}
#[derive(Deserialize)]
struct Leave {
    /// Private files: `mine` gives them to whoever removes the account, `delete` deletes them.
    #[serde(default)]
    files: String,
}
async fn remove_user(State(app): S, Extension(w): Me, Path(id): Path<i64>, Query(q): Query<Leave>) -> R {
    let w = signed(w)?;
    if !["", "mine", "delete"].contains(&q.files.as_str()) || id == w.id && q.files == "mine" {
        return Err(anyhow::anyhow!("Choose what happens to the files.").into());
    }
    let (left, to) = change(&app, |c| {
        below(c, &w, id)?;
        let uid = |i: i64| c.query_row("SELECT uid FROM users WHERE id=?1", [i], |r| r.get::<_, u32>(0));
        let both = (uid(id)?, uid(w.id)?);
        c.execute("DELETE FROM users WHERE id=?1", [id])?;
        Ok(both)
    })?;
    if q.files.is_empty() || left == 0 {
        return ok();
    }
    crate::people::sync(&app).await?;
    crate::helper(common::proto::Request::PersonFiles { uid: left, to: (q.files == "mine").then_some(to) }).await?;
    ok()
}

#[derive(Deserialize)]
struct Group {
    name: String,
    rights: Rights,
    /// Its members need a passkey or a code to sign in.
    second: Option<bool>,
}
fn check_group(w: &Who, g: &Group) -> Result<(), E> {
    if g.name.trim().is_empty() || g.name.chars().count() > 40 || g.name.chars().any(char::is_control) {
        return Err(anyhow::anyhow!("Give the group a name with up to 40 characters.").into());
    }
    g.rights.check()?;
    if g.rights.owner || !w.rights.covers(&g.rights) {
        return Err(refused("You can only give permissions that you have yourself."));
    }
    Ok(())
}
fn group(c: &Connection, w: &Who, id: i64) -> Result<String, E> {
    let (kind, r): (String, String) = c.query_row("SELECT kind,rights FROM groups WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or(crate::not_found("That group"))?;
    if kind == "owner" || !w.rights.covers(&serde_json::from_str(&r).unwrap_or_default()) {
        return Err(refused("This group cannot be changed."));
    }
    Ok(kind)
}
async fn add_group(State(app): S, Extension(w): Me, Json(g): Json<Group>) -> R {
    check_group(&signed(w)?, &g)?;
    let r = serde_json::to_string(&g.rights)?;
    let id = change(&app, |c| {
        c.execute("INSERT INTO groups(name,kind,rights,second) VALUES(?1,'',?2,?3)", params![g.name.trim(), r, g.second.unwrap_or(false)]).map_err(|_| E(StatusCode::CONFLICT, "That name is taken.".into()))?;
        Ok(c.last_insert_rowid())
    })?;
    Ok(Json(json!({ "id": id })))
}
async fn edit_group(State(app): S, Extension(w): Me, Path(id): Path<i64>, Json(g): Json<Group>) -> R {
    let w = signed(w)?;
    if w.rights.owner && app.db.read().query_row("SELECT kind='owner' FROM groups WHERE id=?1", [id], |r| r.get::<_, bool>(0)).optional()? == Some(true) {
        // Nothing else about this group can change.
        let on = g.second.unwrap_or(false);
        change(&app, |c| Ok(c.execute("UPDATE groups SET second=?1 WHERE id=?2", params![on, id])?))?;
        return ok();
    }
    check_group(&w, &g)?;
    let r = serde_json::to_string(&g.rights)?;
    change(&app, |c| {
        group(c, &w, id)?;
        if let Some(on) = g.second {
            c.execute("UPDATE groups SET second=?1 WHERE id=?2", params![on, id])?;
        }
        c.execute("UPDATE groups SET name=?1,rights=?2 WHERE id=?3", params![g.name.trim(), r, id]).map_err(|_| E(StatusCode::CONFLICT, "That name is taken.".into()))?;
        Ok(())
    })?;
    ok()
}
async fn remove_group(State(app): S, Extension(w): Me, Path(id): Path<i64>) -> R {
    let w = signed(w)?;
    change(&app, |c| {
        if !group(c, &w, id)?.is_empty() {
            return Err(refused("This group belongs to the system."));
        }
        c.execute("DELETE FROM groups WHERE id=?1", [id])?;
        Ok(())
    })?;
    ok()
}

/// Whether `w` may end something that belongs to `owner`: their own, or that of an account below theirs.
fn reach(c: &Connection, w: &Who, owner: i64) -> Result<(), E> {
    if owner == w.id || w.rights.level("users") >= DO && w.rights.covers(&rights_of(c, owner)?) { Ok(()) } else { Err(refused("This belongs to somebody else.")) }
}
async fn end_session(State(app): S, Extension(w): Me, Path(id): Path<String>) -> R {
    let w = signed(w)?;
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(crate::not_found("That session"));
    }
    {
        let c = app.db.lock();
        let user: i64 = c.query_row("SELECT user FROM sessions WHERE substr(token,1,16)=?1", [&id], |r| r.get(0)).optional()?.ok_or(crate::not_found("That session"))?;
        reach(&c, &w, user)?;
        c.execute("DELETE FROM sessions WHERE substr(token,1,16)=?1", [&id])?;
    }
    app.access_changed();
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
async fn add_token(State(app): S, Extension(w): Me, Json(b): Json<NewToken>) -> R {
    let w = signed(w)?;
    if !["read", "admin", "ai", "mcp-read", "mcp-act"].contains(&b.scope.as_str()) || b.name.is_empty() || b.name.len() > 60 {
        return Err(anyhow::anyhow!("Give the token a name and a known scope.").into());
    }
    if b.days > 3650 {
        return Err(anyhow::anyhow!("A token can last up to 3650 days, or have no end.").into());
    }
    let c = app.db.lock();
    if c.query_row("SELECT count(*) FROM tokens WHERE user=?1", [w.id], |r| r.get::<_, i64>(0))? >= 50 {
        return Err(anyhow::anyhow!("You have 50 tokens. Remove one that you no longer use first.").into());
    }
    let end = if b.days == 0 { 0 } else { now() + b.days as i64 * 86400 };
    let t = format!("nvr_{}", random_token());
    c.execute("INSERT INTO tokens(name,hash,scope,created,expires,user) VALUES(?1,?2,?3,?4,?5,?6)", params![b.name, sha(&t), b.scope, now(), end, w.id])?;
    Ok(Json(json!({ "token": t })))
}
async fn remove_token(State(app): S, Extension(w): Me, Path(id): Path<i64>) -> R {
    let w = signed(w)?;
    {
        let c = app.db.lock();
        let user: i64 = c.query_row("SELECT user FROM tokens WHERE id=?1", [id], |r| r.get(0)).optional()?.ok_or(crate::not_found("That token"))?;
        reach(&c, &w, user)?;
        c.execute("DELETE FROM tokens WHERE id=?1", [id])?;
    }
    app.access_changed();
    ok()
}
async fn audit(State(app): S) -> R {
    let c = app.db.read();
    let mut s = c.prepare("SELECT time,who,address,action,status FROM audit ORDER BY id DESC LIMIT 300")?;
    let v: Vec<_> = s
        .query_map([], |r| Ok(json!({ "time": r.get::<_, i64>(0)?, "who": r.get::<_, String>(1)?, "address": r.get::<_, String>(2)?, "action": r.get::<_, String>(3)?, "status": r.get::<_, i64>(4)? })))?
        .flatten()
        .collect();
    Ok(Json(json!(v)))
}

/// How the dashboard looks. Everybody has their own; the first one comes from the owner's choice before 0.5.
async fn ui(State(app): S, Extension(w): Me) -> R {
    let own: serde_json::Value = app.db.get(&format!("ui:{}", signed(w)?.id));
    Ok(Json(if own.is_null() { app.db.get("ui") } else { own }))
}
async fn set_ui(State(app): S, Extension(w): Me, Json(v): Json<serde_json::Value>) -> R {
    if !v.is_object() || v.to_string().len() > 4000 {
        return Err(anyhow::anyhow!("These settings cannot be saved.").into());
    }
    app.db.set(&format!("ui:{}", signed(w)?.id), &v)?;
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
        .route("/accounts", get(list).post(add_user))
        .route("/accounts/{id}", put(edit_user).delete(remove_user))
        .route("/groups", post(add_group))
        .route("/groups/{id}", put(edit_group).delete(remove_group))
        .route("/mine", get(mine))
        .route("/sessions/{id}", delete(end_session))
        .route("/tokens", post(add_token))
        .route("/tokens/{id}", delete(remove_token))
        .route("/audit", get(audit))
        .route("/audit/check", get(crate::guard::check))
}
