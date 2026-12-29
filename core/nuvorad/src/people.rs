//! Accounts of the dashboard as unprivileged accounts of the system: private files, a command line
//! of one's own, SSH keys and network drives. The helper makes them from the list that is sent here.
use crate::auth::{Me, Who, rights_of, signed};
use crate::{App, R, S, helper, ok};
use anyhow::Result;
use axum::{Extension, Json, Router, routing::*};
use common::proto::{PEOPLE, Person, Request};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Logins(Mutex<HashMap<u32, (String, bool)>>, tokio::sync::Mutex<()>);
impl Logins {
    fn get(&self, uid: u32) -> Option<(String, bool)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&uid).cloned()
    }
    /// Empty while the account is not made yet.
    pub fn login(&self, app: &App, user: i64) -> String {
        let id = uid(&app.db.read(), user).unwrap_or(0);
        self.get(id).map(|l| l.0).unwrap_or_default()
    }
}

/// Give everybody without a number the next one. Numbers of removed accounts are not used again,
/// because files may still carry them.
pub fn number(c: &Connection) -> rusqlite::Result<()> {
    let new: Vec<i64> = c.prepare("SELECT id FROM users WHERE uid=0 ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for user in new {
        let last: u32 = c.query_row("SELECT max(coalesce((SELECT CAST(value AS INTEGER) FROM kv WHERE key='last_person'),0),(SELECT max(uid) FROM users))", [], |r| r.get(0))?;
        let next = (last + 1).max(*PEOPLE.start());
        if !PEOPLE.contains(&next) {
            break;
        }
        c.execute("UPDATE users SET uid=?1 WHERE id=?2", params![next, user])?;
        c.execute("INSERT INTO kv VALUES('last_person',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [next.to_string()])?;
    }
    Ok(())
}
pub fn uid(c: &Connection, user: i64) -> rusqlite::Result<u32> {
    c.query_row("SELECT uid FROM users WHERE id=?1", [user], |r| r.get(0))
}
/// The number of somebody. An account that is new gets its place in the system first.
pub async fn ready(app: &App, user: i64) -> Result<u32> {
    let id = uid(&app.db.read(), user)?;
    if app.people.get(id).is_none() {
        // Without it only the own files are missing. The library works.
        let _ = sync(app).await;
    }
    Ok(id)
}
fn all(app: &App) -> Result<Vec<Person>> {
    let on = app.db.get::<bool>("terminal");
    let c = app.db.read();
    let mut s = c.prepare("SELECT id,uid,name,ssh FROM users WHERE disabled=0 AND uid>0 ORDER BY uid")?;
    let rows: Vec<(i64, u32, String, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
    rows.into_iter()
        .map(|(id, uid, name, ssh)| {
            let r = rights_of(&c, id)?;
            Ok(Person { uid, name, shell: on && r.level("terminal") >= crate::rights::DO, files: r.level("files"), keys: ssh.lines().map(str::to_owned).collect() })
        })
        .collect()
}
pub async fn sync(app: &App) -> Result<()> {
    // One after the other, so that an older list never arrives last.
    let _one = app.people.1.lock().await;
    let people = all(app)?;
    take(app, helper(Request::People { people }).await?);
    Ok(())
}
fn take(app: &App, v: Value) {
    let map = v.as_object().into_iter().flatten().filter_map(|(u, x)| Some((u.parse().ok()?, (x["login"].as_str()?.to_owned(), x["drive"] == true)))).collect();
    *app.people.0.lock().unwrap_or_else(|e| e.into_inner()) = map;
}
/// Tell the helper about every change of accounts and rights.
pub async fn keep(app: Arc<App>) {
    let mut rx = app.access.subscribe();
    loop {
        rx.borrow_and_update();
        let wait = match sync(&app).await {
            Ok(()) => Duration::from_secs(6 * 3600),
            Err(e) => {
                eprintln!("accounts in the system: {e:#}");
                Duration::from_secs(60)
            }
        };
        if let Ok(Err(_)) = tokio::time::timeout(wait, rx.changed()).await {
            return;
        }
    }
}

/// What somebody can see and change about their own access.
pub fn own(app: &App, w: &Who) -> Result<Value> {
    let (id, ssh): (u32, String) = app.db.read().query_row("SELECT uid,ssh FROM users WHERE id=?1", [w.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let (login, drive) = app.people.get(id).unwrap_or_default();
    let shell = app.db.get::<bool>("terminal") && w.rights.level("terminal") >= crate::rights::DO;
    Ok(json!({ "login": login, "keys": ssh.lines().collect::<Vec<_>>(), "shell": shell, "files": w.rights.level("files"), "drive": drive, "samba": common::proto::installed("samba").is_some_and(|i| i.enabled) }))
}
#[derive(Deserialize)]
struct Access {
    keys: Option<Vec<String>>,
    /// Password for network drives; empty ends the access.
    drive: Option<String>,
}
async fn change(axum::extract::State(app): S, Extension(w): Me, Json(b): Json<Access>) -> R {
    let w = signed(w)?;
    if let Some(keys) = b.keys {
        let keys: Vec<String> = keys.iter().map(|k| k.trim().to_owned()).filter(|k| !k.is_empty()).collect();
        if keys.len() > 20 || keys.iter().any(|k| k.len() > 5000) {
            return Err(anyhow::anyhow!("That are too many keys.").into());
        }
        helper(Request::SshCheck { keys: keys.clone() }).await?;
        app.db.lock().execute("UPDATE users SET ssh=?1 WHERE id=?2", params![keys.join("\n"), w.id])?;
        sync(&app).await?;
    }
    if let Some(password) = b.drive {
        let id = uid(&app.db.read(), w.id)?;
        sync(&app).await?;
        let _one = app.people.1.lock().await;
        let v = helper(Request::PersonPassword { uid: id, password }).await?;
        take(&app, v);
    }
    ok()
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/mine/access", put(change))
}
