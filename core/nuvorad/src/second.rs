//! Passkeys, codes from an authenticator app, backup codes, and asking again before something
//! dangerous.
use crate::auth::{Ip, Me, Who, new_session, sha};
use crate::db::now;
use crate::{App, E, R, S, ok};
use anyhow::{Context, Result};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Extension, Json, Router, routing::*};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use webauthn_rs::prelude::*;

/// How long a check counts before something dangerous asks again.
pub const FRESH: i64 = 15 * 60;
const WAIT: Duration = Duration::from_secs(300);

enum Step {
    /// The password was right; a code is still missing.
    Code { user: i64, name: String, tries: u8 },
    Totp { session: String, secret: String },
    Register { session: String, host: String, state: PasskeyRegistration },
    Login { host: String, state: DiscoverableAuthentication },
    Confirm { session: String, host: String, state: PasskeyAuthentication },
}
/// Conversations that wait for their second half. Each works once and for five minutes.
#[derive(Default)]
pub struct Steps(Mutex<HashMap<String, (Instant, Step)>>);
impl Steps {
    fn put(&self, s: Step) -> String {
        let id = crate::auth::random_token();
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|_, (t, _)| t.elapsed() < WAIT);
        // Anybody can begin a sign-in. The oldest makes room, so that memory stays bounded.
        if m.len() >= 2000 && let Some(old) = m.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone()) {
            m.remove(&old);
        }
        m.insert(id.clone(), (Instant::now(), s));
        id
    }
    fn take(&self, id: &str) -> Result<Step, E> {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        s.filter(|(t, _)| t.elapsed() < WAIT).map(|(_, s)| s).ok_or_else(late)
    }
}
fn late() -> E {
    E(StatusCode::FORBIDDEN, "This took too long. Start again.".into())
}
fn wrong(e: WebauthnError) -> E {
    // The browser only gets a plain answer. The reason is for the log.
    eprintln!("passkey: {e:?}");
    E(StatusCode::FORBIDDEN, "The passkey was not accepted.".into())
}
fn person(w: Option<Who>) -> Result<Who, E> {
    w.filter(Who::person).ok_or(E(StatusCode::UNAUTHORIZED, "Sign in first.".into()))
}

// ---- Codes from an authenticator app (RFC 6238: SHA-1, 6 digits, 30 seconds) ----

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
fn base32(b: &[u8]) -> String {
    let (mut out, mut n, mut bits) = (String::new(), 0u32, 0);
    for x in b {
        n = n << 8 | *x as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[(n >> bits & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32[(n << (5 - bits) & 31) as usize] as char);
    }
    out
}
fn unbase32(s: &str) -> Vec<u8> {
    let (mut out, mut n, mut bits) = (vec![], 0u32, 0);
    for v in s.bytes().filter_map(|c| B32.iter().position(|b| *b == c)) {
        n = n << 5 | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    out
}
fn code_at(secret: &[u8], step: i64) -> String {
    let h = ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret), &step.to_be_bytes());
    let (h, at) = (h.as_ref(), (h.as_ref()[19] & 15) as usize);
    let n = u32::from_be_bytes([h[at] & 0x7f, h[at + 1], h[at + 2], h[at + 3]]);
    format!("{:06}", n % 1_000_000)
}
#[cfg(test)]
pub fn code_for(secret: &str, time: i64) -> String {
    code_at(&unbase32(secret), time / 30)
}
/// The step that a code belongs to. One step before and after count too, but none that was used.
fn step_of(secret: &str, code: &str, used: i64, now: i64) -> Option<i64> {
    let s = unbase32(secret);
    (now / 30 - 1..=now / 30 + 1).filter(|n| *n > used).find(|n| sha(&code_at(&s, *n)) == sha(code))
}
fn backup_codes() -> Result<(Vec<String>, String)> {
    let mut v = vec![];
    for _ in 0..10 {
        // Without letters and digits that look alike.
        const A: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz23456789+";
        let mut c = String::new();
        while c.len() < 14 {
            for b in common::seal::random::<32>()? {
                let x = A[(b & 31) as usize] as char;
                if x != '+' && c.len() < 14 {
                    c.push(x);
                    if c.len() == 4 || c.len() == 9 {
                        c.push('-');
                    }
                }
            }
        }
        v.push(c);
    }
    let h: Vec<String> = v.iter().map(|c| sha(c)).collect();
    Ok((v, serde_json::to_string(&h)?))
}
/// Try a code of either kind. A right one is used up.
fn try_code(c: &Connection, user: i64, code: &str, now: i64) -> Result<bool> {
    let code: String = code.trim().to_lowercase().replace(' ', "");
    let (secret, used, backup): (String, i64, String) = c.query_row("SELECT totp,totp_used,backup FROM users WHERE id=?1", [user], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    if secret.is_empty() {
        return Ok(false);
    }
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
        let Some(step) = step_of(&common::seal::open(&secret)?, &code, used, now) else { return Ok(false) };
        // The condition makes sure that two requests at once cannot both use it.
        return Ok(c.execute("UPDATE users SET totp_used=?1 WHERE id=?2 AND totp_used<?1", params![step, user])? == 1);
    }
    let mut left: Vec<String> = serde_json::from_str(&backup).unwrap_or_default();
    let n = left.len();
    left.retain(|h| *h != sha(&code));
    Ok(left.len() < n && c.execute("UPDATE users SET backup=?1 WHERE id=?2 AND backup=?3", params![serde_json::to_string(&left)?, user, backup])? == 1)
}
pub fn has_code(c: &Connection, user: i64) -> rusqlite::Result<bool> {
    c.query_row("SELECT totp<>'' FROM users WHERE id=?1", [user], |r| r.get(0))
}
/// Whether a group of this account asks for more than a password.
pub fn required(c: &Connection, user: i64) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM members m JOIN groups g ON g.id=m.grp WHERE m.user=?1 AND g.second=1)", [user], |r| r.get(0))
}
fn has_passkey(c: &Connection, user: i64) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM passkeys WHERE user=?1)", [user], |r| r.get(0))
}
/// The group asks for a second step and the account has none yet.
pub fn missing(c: &Connection, user: i64) -> rusqlite::Result<bool> {
    Ok(required(c, user)? && !has_code(c, user)? && !has_passkey(c, user)?)
}
/// What comes after the right password: `None` is a session, otherwise the answer that asks for more.
pub fn after_password(app: &App, user: i64, name: &str) -> Result<Option<Value>, E> {
    let c = app.db.lock();
    if has_code(&c, user)? {
        return Ok(Some(json!({ "code": app.steps.put(Step::Code { user, name: name.into(), tries: 0 }) })));
    }
    if required(&c, user)? && has_passkey(&c, user)? {
        return Err(E(StatusCode::FORBIDDEN, "Your group asks for more than a password. Sign in with your passkey.".into()));
    }
    Ok(None)
}
#[derive(Deserialize)]
struct Code {
    #[serde(default)]
    id: String,
    code: String,
}
async fn login_code(State(app): S, Extension(ip): Ip, h: HeaderMap, Json(b): Json<Code>) -> Result<Response, E> {
    let Step::Code { user, name, tries } = app.steps.take(&b.id)? else { return Err(late()) };
    // Whoever gets here knows the password, so guesses are counted strictly and on their own.
    let key = format!("2 {name}");
    crate::auth::limited(&app, ip, &key)?;
    let good = {
        let c = app.db.lock();
        try_code(&c, user, &b.code, now())?
    };
    if !good {
        let n = app.limits.failed(ip, &key);
        crate::guard::failed(&app, &name, true, n, ip);
        let id = if tries < 4 { app.steps.put(Step::Code { user, name, tries: tries + 1 }) } else { String::new() };
        return Err(E(StatusCode::UNAUTHORIZED, json!({ "error": "This code is not right.", "code": id }).to_string()));
    }
    app.limits.clear(ip, &key);
    new_session(&app, user, &h, ip)
}
async fn code_start(State(app): S, Extension(w): Me) -> R {
    let w = person(w)?;
    let secret = base32(&common::seal::random::<20>()?);
    let host = common::hw::read("/etc/hostname").unwrap_or_else(|| "nuvora".into());
    let uri = format!("otpauth://totp/{host}:{}?secret={secret}&issuer={host}", w.name);
    let svg = qrcode::QrCode::new(&uri)?.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).build();
    Ok(Json(json!({ "id": app.steps.put(Step::Totp { session: w.session, secret: secret.clone() }), "secret": secret, "qr": svg })))
}
async fn code_finish(State(app): S, Extension(w): Me, Json(b): Json<Code>) -> R {
    let w = person(w)?;
    let s = app.steps.take(&b.id)?;
    let Step::Totp { session, secret } = &s else { return Err(late()) };
    if *session != w.session {
        return Err(late());
    }
    let Some(step) = step_of(secret, b.code.trim(), 0, now()) else {
        // Typing it wrong must not mean scanning again.
        return Err(E(StatusCode::BAD_REQUEST, json!({ "error": "This code is not right. Check that the clocks of your phone and this server agree.", "id": app.steps.put(s) }).to_string()));
    };
    let (codes, hashes) = backup_codes()?;
    app.db.lock().execute("UPDATE users SET totp=?1,totp_used=?2,backup=?3 WHERE id=?4", params![common::seal::seal(secret)?, step, hashes, w.id])?;
    Ok(Json(json!({ "codes": codes })))
}
async fn code_off(State(app): S, Extension(w): Me) -> R {
    app.db.lock().execute("UPDATE users SET totp='',totp_used=0,backup='' WHERE id=?1", [person(w)?.id])?;
    ok()
}
async fn new_codes(State(app): S, Extension(w): Me) -> R {
    let w = person(w)?;
    let (codes, hashes) = backup_codes()?;
    if app.db.lock().execute("UPDATE users SET backup=?1 WHERE id=?2 AND totp<>''", params![hashes, w.id])? == 0 {
        return Err(crate::not_found("The second step"));
    }
    Ok(Json(json!({ "codes": codes })))
}
/// The second step of an account that lost its phone. The caller has checked who may do this.
pub fn reset(c: &Connection, user: i64) -> rusqlite::Result<()> {
    c.execute("DELETE FROM passkeys WHERE user=?1", [user])?;
    c.execute("UPDATE users SET totp='',totp_used=0,backup='' WHERE id=?1", [user]).map(drop)
}
/// For the page of the account itself.
pub fn own(c: &Connection, user: i64) -> Result<Value> {
    let (code, backup): (bool, String) = c.query_row("SELECT totp<>'',backup FROM users WHERE id=?1", [user], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut s = c.prepare("SELECT id,name,host,created,seen FROM passkeys WHERE user=?1 ORDER BY id")?;
    let keys: Vec<Value> = s.query_map([user], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "host": r.get::<_, String>(2)?, "created": r.get::<_, i64>(3)?, "seen": r.get::<_, i64>(4)? })))?.flatten().collect();
    Ok(json!({ "code": code, "backup": serde_json::from_str::<Vec<String>>(&backup).unwrap_or_default().len(), "passkeys": keys, "required": required(c, user)? }))
}

// ---- Passkeys ----

/// The name in the address bar. Passkeys belong to it, and browsers want a real name there.
fn host(h: &HeaderMap) -> Result<String, E> {
    let h = h.get("host").and_then(|h| h.to_str().ok()).unwrap_or("").to_lowercase();
    let name = h.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(h.as_str(), |(n, _)| n);
    if name.parse::<std::net::IpAddr>().is_ok() || name.starts_with('[') || name.is_empty() {
        let own = common::hw::read("/etc/hostname").unwrap_or_else(|| "nuvora".into());
        return Err(E(StatusCode::BAD_REQUEST, format!("Browsers allow passkeys only with a name. Open https://{own}.local instead of the address with numbers.")));
    }
    Ok(name.to_owned())
}
fn webauthn(host: &str) -> Result<Webauthn, E> {
    Ok(WebauthnBuilder::new(host, &Url::parse(&format!("https://{host}"))?)?.allow_any_port(true).rp_name("NuvoraOS").build()?)
}
fn keys(c: &Connection, user: i64, host: &str) -> Result<Vec<Passkey>> {
    let mut s = c.prepare("SELECT data FROM passkeys WHERE user=?1 AND host=?2")?;
    Ok(s.query_map(params![user, host], |r| r.get::<_, String>(0))?.flatten().filter_map(|d| serde_json::from_str(&d).ok()).collect())
}
/// Remember that a passkey was used. Its counter shows copies of it.
fn used(c: &Connection, mut key: Passkey, r: &AuthenticationResult) -> Result<()> {
    key.update_credential(r);
    c.execute("UPDATE passkeys SET data=?1,seen=?2 WHERE cred=?3", params![serde_json::to_string(&key)?, now(), common::seal::hex(r.cred_id())])?;
    Ok(())
}
async fn passkey_start(State(app): S, Extension(w): Me, h: HeaderMap) -> R {
    let (w, host) = (person(w)?, host(&h)?);
    let (handle, old) = {
        let c = app.db.lock();
        let handle: String = c.query_row("SELECT handle FROM users WHERE id=?1", [w.id], |r| r.get(0))?;
        let handle = match Uuid::parse_str(&handle) {
            Ok(u) => u,
            Err(_) => {
                let u = Uuid::new_v4();
                c.execute("UPDATE users SET handle=?1 WHERE id=?2", params![u.to_string(), w.id])?;
                u
            }
        };
        let old = keys(&c, w.id, &host)?;
        if old.len() >= 20 {
            return Err(anyhow::anyhow!("You have 20 passkeys. Remove one that you no longer use first.").into());
        }
        (handle, old)
    };
    let (o, state) = webauthn(&host)?.start_passkey_registration(handle, &w.name, &w.name, Some(old.iter().map(|k| k.cred_id().clone()).collect())).map_err(wrong)?;
    let mut o = serde_json::to_value(o)?;
    // Stored in the device with the name, so that signing in needs no user name.
    o["publicKey"]["authenticatorSelection"]["residentKey"] = json!("required");
    o["publicKey"]["authenticatorSelection"]["requireResidentKey"] = json!(true);
    Ok(Json(json!({ "id": app.steps.put(Step::Register { session: w.session, host, state }), "options": o })))
}
#[derive(Deserialize)]
struct NewKey {
    id: String,
    name: String,
    credential: RegisterPublicKeyCredential,
}
async fn passkey_finish(State(app): S, Extension(w): Me, Json(b): Json<NewKey>) -> R {
    let w = person(w)?;
    let Step::Register { session, host, state } = app.steps.take(&b.id)? else { return Err(late()) };
    if session != w.session {
        return Err(late());
    }
    let key = webauthn(&host)?.finish_passkey_registration(&b.credential, &state).map_err(wrong)?;
    let name: String = b.name.chars().filter(|c| !c.is_control()).take(60).collect();
    app.db.lock().execute("INSERT INTO passkeys(user,name,host,cred,data,created,seen) VALUES(?1,?2,?3,?4,?5,?6,?6)", params![w.id, name, host, common::seal::hex(key.cred_id()), serde_json::to_string(&key)?, now()]).context("this passkey is already saved")?;
    ok()
}
async fn passkey_remove(State(app): S, Extension(w): Me, Path(id): Path<i64>) -> R {
    if app.db.lock().execute("DELETE FROM passkeys WHERE id=?1 AND user=?2", params![id, person(w)?.id])? == 0 {
        return Err(crate::not_found("That passkey"));
    }
    ok()
}
async fn login_start(State(app): S, h: HeaderMap) -> R {
    let host = host(&h)?;
    let (o, state) = webauthn(&host)?.start_discoverable_authentication().map_err(wrong)?;
    Ok(Json(json!({ "id": app.steps.put(Step::Login { host, state }), "options": o })))
}
#[derive(Deserialize)]
struct Shown {
    id: String,
    credential: PublicKeyCredential,
}
async fn login_passkey(State(app): S, Extension(ip): Ip, h: HeaderMap, Json(b): Json<Shown>) -> Result<Response, E> {
    crate::auth::limited(&app, ip, "")?;
    let Step::Login { host, state } = app.steps.take(&b.id)? else { return Err(late()) };
    let a = webauthn(&host)?;
    let user = {
        let c = app.db.lock();
        let found = a.identify_discoverable_authentication(&b.credential).ok().and_then(|(handle, cred)| {
            c.query_row(
                "SELECT u.id,p.data FROM passkeys p JOIN users u ON u.id=p.user WHERE p.cred=?1 AND p.host=?2 AND u.handle=?3 AND u.disabled=0",
                params![common::seal::hex(cred), host, handle.to_string()],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .ok()
        });
        let r = found.and_then(|(user, data)| {
            let key: Passkey = serde_json::from_str(&data).ok()?;
            let r = a.finish_discoverable_authentication_v2(&b.credential, state, &key).map_err(wrong).ok()?;
            r.user_verified().then_some((user, key, r))
        });
        let Some((user, key, r)) = r else {
            drop(c);
            app.limits.failed(ip, "");
            return Err(E(StatusCode::UNAUTHORIZED, "This passkey does not belong to an account here.".into()));
        };
        used(&c, key, &r)?;
        user
    };
    new_session(&app, user, &h, ip)
}

// ---- Asking again ----

pub fn mark(c: &Connection, session: &str) -> rusqlite::Result<()> {
    c.execute("INSERT INTO checks VALUES(?1,?2) ON CONFLICT(session) DO UPDATE SET time=?2", params![session, now()]).map(drop)
}
pub fn fresh(c: &Connection, session: &str) -> bool {
    // A clock that went back must not make a check last for ever.
    c.query_row("SELECT time FROM checks WHERE session=?1", [session], |r| r.get::<_, i64>(0)).optional().ok().flatten().is_some_and(|t| (0..FRESH).contains(&(now() - t)))
}
/// For handlers where only a part of the request is dangerous.
pub fn ask_again(app: &App, w: &Who) -> Result<(), E> {
    if fresh(&app.db.lock(), &w.session) { Ok(()) } else { Err(E(StatusCode::FORBIDDEN, json!({ "error": "Confirm that it is you.", "confirm": true }).to_string())) }
}
#[derive(Deserialize)]
struct Again {
    password: String,
}
async fn confirm(State(app): S, Extension(w): Me, Extension(ip): Ip, Json(b): Json<Again>) -> R {
    let w = person(w)?;
    crate::auth::confirm(&app, &w, ip, b.password).await?;
    mark(&app.db.lock(), &w.session)?;
    ok()
}
async fn confirm_start(State(app): S, Extension(w): Me, h: HeaderMap) -> R {
    let (w, host) = (person(w)?, host(&h)?);
    let k = keys(&app.db.lock(), w.id, &host)?;
    if k.is_empty() {
        return Err(crate::not_found("A passkey for this address"));
    }
    let (o, state) = webauthn(&host)?.start_passkey_authentication(&k).map_err(wrong)?;
    Ok(Json(json!({ "id": app.steps.put(Step::Confirm { session: w.session, host, state }), "options": o })))
}
async fn confirm_passkey(State(app): S, Extension(w): Me, Json(b): Json<Shown>) -> R {
    let w = person(w)?;
    let Step::Confirm { session, host, state } = app.steps.take(&b.id)? else { return Err(late()) };
    if session != w.session {
        return Err(late());
    }
    let r = webauthn(&host)?.finish_passkey_authentication(&b.credential, &state).map_err(wrong)?;
    let c = app.db.lock();
    let key = keys(&c, w.id, &host)?.into_iter().find(|k| k.cred_id() == r.cred_id()).filter(|_| r.user_verified()).ok_or(E(StatusCode::FORBIDDEN, "The passkey was not accepted.".into()))?;
    used(&c, key, &r)?;
    mark(&c, &w.session)?;
    ok()
}
/// Only for the question itself: the gate refuses this when the last check is too old.
async fn still_fresh() -> R {
    ok()
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/login/code", post(login_code))
        .route("/login/passkey-start", post(login_start))
        .route("/login/passkey", post(login_passkey))
        .route("/second/start", post(code_start))
        .route("/second", post(code_finish).delete(code_off))
        .route("/second/codes", post(new_codes))
        .route("/passkeys/start", post(passkey_start))
        .route("/passkeys", post(passkey_finish))
        .route("/passkeys/{id}", delete(passkey_remove))
        .route("/confirm", post(confirm).get(still_fresh))
        .route("/confirm/start", post(confirm_start))
        .route("/confirm/passkey", post(confirm_passkey))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes_as_in_the_standard() {
        let s = b"12345678901234567890";
        assert_eq!(unbase32(&base32(s)), s);
        // RFC 6238, appendix B, last six digits
        for (t, c) in [(59, "287082"), (1_111_111_109, "081804"), (1_234_567_890, "005924"), (20_000_000_000, "353130")] {
            assert_eq!(code_at(s, t / 30), c);
        }
        let b = base32(s);
        let at = 1_234_567_890;
        assert_eq!(step_of(&b, "005924", 0, at), Some(at / 30));
        assert!(step_of(&b, "005924", 0, at + 30).is_some() && step_of(&b, "005924", 0, at + 60).is_none());
        // Used once, it never works again.
        assert!(step_of(&b, "005924", at / 30, at).is_none());
    }
    #[test]
    fn backup_codes_are_long_and_different() {
        let (c, h) = backup_codes().unwrap();
        assert!(c.iter().all(|c| c.len() == 14 && c.matches('-').count() == 2 && !c.contains('+')), "{c:?}");
        assert_eq!(c.iter().collect::<std::collections::HashSet<_>>().len(), 10);
        assert!(!h.contains(&c[0]));
    }
    #[test]
    fn passkeys_need_a_name() {
        let h = |v: &str| host(&HeaderMap::from_iter([("host".parse().unwrap(), v.parse().unwrap())]));
        assert_eq!(h("nuvora.local:8443").unwrap(), "nuvora.local");
        assert_eq!(h("Nuvora.local").unwrap(), "nuvora.local");
        for bad in ["192.168.1.5", "192.168.1.5:443", "[fd00::1]", "[fd00::1]:443", ""] {
            assert!(h(bad).is_err(), "{bad}");
        }
    }
}
