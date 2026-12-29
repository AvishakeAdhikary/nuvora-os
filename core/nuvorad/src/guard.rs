//! Tells people about sign-ins that may not be theirs, and shows when the log of changes was altered.
use crate::auth::{NEAR, random_token, sha};
use crate::db::now;
use crate::{App, R, S, helper};
use anyhow::Result;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use common::proto::{AuditMark, Request};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Remembers a browser, but proves nothing: it only decides whether a sign-in is worth a message.
pub const BROWSER: &str = "__Host-nuvora-browser";
fn browser(h: &HeaderMap) -> Option<String> {
    let all = h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'));
    all.filter_map(|c| c.trim().strip_prefix(BROWSER)?.strip_prefix('=')).find(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_owned)
}
/// "Firefox on Windows", as far as the browser says.
fn named(agent: &str) -> String {
    let find = |l: &[(&str, &'static str)]| l.iter().find(|(k, _)| agent.contains(k)).map(|(_, n)| *n);
    let what = find(&[("Edg", "Edge"), ("OPR/", "Opera"), ("SamsungBrowser", "Samsung Internet"), ("Firefox", "Firefox"), ("FxiOS", "Firefox"), ("Chrome", "Chrome"), ("CriOS", "Chrome"), ("Safari", "Safari")]).unwrap_or("a program");
    match find(&[("Android", "Android"), ("iPhone", "iPhone"), ("iPad", "iPad"), ("Windows", "Windows"), ("Mac OS", "Mac"), ("CrOS", "ChromeOS"), ("Linux", "Linux")]) {
        Some(on) => format!("{what} on {on}"),
        None => what.into(),
    }
}
/// After a sign-in: the cookie to set, and a message when this browser is new for the account.
pub fn signed_in(app: &Arc<App>, c: &Connection, user: i64, h: &HeaderMap, ip: IpAddr) -> rusqlite::Result<Option<String>> {
    if h.contains_key(NEAR) {
        return Ok(None);
    }
    let t = browser(h).unwrap_or_else(random_token);
    let known = c.execute("UPDATE browsers SET seen=?1 WHERE user=?2 AND browser=?3", params![now(), user, sha(&t)])? > 0;
    // Whoever signs in for the first time does so in a new browser. That is no news.
    let first: bool = !c.query_row("SELECT EXISTS (SELECT 1 FROM browsers WHERE user=?1)", [user], |r| r.get(0))?;
    if !known {
        c.execute("INSERT INTO browsers VALUES(?1,?2,?3)", params![user, sha(&t), now()])?;
        c.execute("DELETE FROM browsers WHERE user=?1 AND browser NOT IN (SELECT browser FROM browsers WHERE user=?1 ORDER BY seen DESC LIMIT 50)", [user])?;
    }
    if !known && !first {
        let name: String = c.query_row("SELECT name FROM users WHERE id=?1", [user], |r| r.get(0))?;
        let agent = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
        tell(app, format!("New browser signed in as {name}"), format!("{} at {ip}. If this was not {name}, change the password and end the session under Your account.", named(agent)));
    }
    Ok(Some(format!("{BROWSER}={t}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}; Secure", 400 * 86400)))
}
/// Somebody failed `n` times in a row. Messages go out once, when it stops looking like a mistake.
pub fn failed(app: &Arc<App>, name: &str, second: bool, n: u32, ip: IpAddr) {
    let exists = app.db.read().query_row("SELECT 1 FROM users WHERE name=?1", [name], |_| Ok(())).optional().ok().flatten().is_some();
    if exists && second && n == 5 {
        tell(app, format!("Somebody knows the password of {name}"), format!("The password was right, but the code was wrong five times, last from {ip}. If this was not {name}, change the password now."));
    } else if exists && !second && n == 15 {
        tell(app, format!("Many wrong passwords for {name}"), format!("The last of 15 came from {ip}. Nobody got in this way. Tries are slowed down."));
    }
}
fn tell(app: &Arc<App>, title: String, body: String) {
    let app = app.clone();
    tokio::spawn(async move {
        let _ = app.db.lock().execute("INSERT INTO inbox(time,kind,title,body) VALUES(?1,'security',?2,?3)", params![now(), title, body]);
        // Addresses stay here. The message may go through a service of somebody else.
        if let Err(e) = crate::jobs::push(&app, "alert", &title, "Details are in the inbox of the dashboard.").await {
            eprintln!("notification failed: {}", e.without_url());
        }
    });
}

/// How many entries of the log are kept.
const KEEP: i64 = 5000;
type Entry = (i64, i64, String, String, String, i64);
fn entries(c: &Connection, after: i64) -> rusqlite::Result<Vec<Entry>> {
    c.prepare_cached("SELECT id,time,who,address,action,status FROM audit WHERE id>?1 ORDER BY id")?.query_map([after], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect()
}
fn link(before: &str, e: &Entry) -> String {
    sha(&json!([before, e.0, e.1, e.2, e.3, e.4, e.5]).to_string())
}
/// Each entry of the log gets a checksum over itself and the checksum before it. Also takes in what
/// an older version wrote after going back to it.
pub fn chain(c: &Connection) -> rusqlite::Result<()> {
    let (mut last, mut sum): (i64, String) = c.query_row("SELECT id,sum FROM audit_chain ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.unwrap_or_default();
    for e in entries(c, last)? {
        sum = link(&sum, &e);
        last = e.0;
        c.execute("INSERT INTO audit_chain VALUES(?1,?2)", params![e.0, sum])?;
    }
    c.execute("DELETE FROM audit WHERE id<=?1", [last - KEEP])?;
    // One more, because the first entry that is left builds on it.
    c.execute("DELETE FROM audit_chain WHERE id<=?1", [last - KEEP - 1])?;
    Ok(())
}
/// The first problem in the log, if there is one. `marks` are the checksums that the helper wrote
/// down in a file that this service cannot change.
pub(crate) fn problem(c: &Connection, marks: &[AuditMark]) -> rusqlite::Result<Option<i64>> {
    let sums: std::collections::BTreeMap<i64, String> = c.prepare("SELECT id,sum FROM audit_chain ORDER BY id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let all = entries(c, 0)?;
    let mut next = all.first().map(|e| e.0);
    let mut before = next.and_then(|n| sums.get(&(n - 1)));
    for e in &all {
        // Without the one before, only what follows can be checked. The marks cover the rest.
        let right = before.is_none() && Some(e.0) == all.first().map(|e| e.0) && e.0 > 1 || sums.get(&e.0) == Some(&link(before.map_or("", |s| s), e));
        if Some(e.0) != next || !right {
            return Ok(Some(next.unwrap_or(e.0).min(e.0)));
        }
        (before, next) = (sums.get(&e.0), Some(e.0 + 1));
    }
    let (first, last) = (all.first().map_or(i64::MAX, |e| e.0), all.last().map_or(0, |e| e.0));
    if sums.keys().next_back().is_some_and(|n| *n > last) {
        return Ok(Some(last + 1));
    }
    Ok(marks.iter().filter(|m| m.id >= first || m.id > last).find(|m| sums.get(&m.id) != Some(&m.sum)).map(|m| m.id.min(last + 1)))
}
static FOUND: Mutex<Option<i64>> = Mutex::new(None);
/// For the alerts on the overview.
pub fn altered() -> bool {
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}
async fn look(app: &App) -> Result<Option<i64>> {
    let marks: Vec<AuditMark> = serde_json::from_value(helper(Request::AuditMarks).await?)?;
    // It adds up the whole log, so it gets a thread of its own.
    let db = app.db.clone();
    let p = tokio::task::spawn_blocking(move || problem(&db.read(), &marks)).await??;
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = p;
    Ok(p)
}
pub async fn check(State(app): S) -> R {
    Ok(Json(json!({ "altered_at": look(&app).await? })))
}
/// Check the log each hour, and have its newest checksum written down.
pub async fn keep(app: Arc<App>) {
    let mut sent = 0;
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        let good = match look(&app).await {
            Ok(p) => p.is_none(),
            Err(e) => {
                eprintln!("log of changes: {e:#}");
                false
            }
        };
        let last: Option<(i64, String)> = app.db.read().query_row("SELECT id,sum FROM audit_chain ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten();
        // Onto the card before the mark is made. After a power cut the mark must not know more than the log.
        let db = app.db.clone();
        let good = good && matches!(tokio::task::spawn_blocking(move || db.settle()).await, Ok(Ok(())));
        if let Some((id, sum)) = last.filter(|l| good && l.0 != sent)
            && helper(Request::AuditMark { mark: AuditMark { id, sum } }).await.is_ok()
        {
            sent = id;
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn log() -> Connection {
        crate::db::begin();
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE audit(id INTEGER PRIMARY KEY, time INTEGER, who TEXT, address TEXT, action TEXT, status INTEGER); CREATE TABLE audit_chain(id INTEGER PRIMARY KEY, sum TEXT NOT NULL);").unwrap();
        for i in 0..20 {
            c.execute("INSERT INTO audit(time,who,address,action,status) VALUES(?1,'ann','::1','POST /x',200)", [i]).unwrap();
            chain(&c).unwrap();
        }
        c
    }
    fn mark(c: &Connection, id: i64) -> AuditMark {
        AuditMark { id, sum: c.query_row("SELECT sum FROM audit_chain WHERE id=?1", [id], |r| r.get(0)).unwrap() }
    }
    #[test]
    fn changes_to_the_log_are_found() {
        let c = log();
        let marks = [mark(&c, 7), mark(&c, 20)];
        assert_eq!(problem(&c, &marks).unwrap(), None);
        for (sql, at) in [
            ("UPDATE audit SET who='ben' WHERE id=5", 5),
            ("DELETE FROM audit WHERE id=9", 9),
            ("DELETE FROM audit WHERE id=20", 20),
            ("DELETE FROM audit WHERE id>18; DELETE FROM audit_chain WHERE id>18", 19),
            // Somebody who also makes new checksums still cannot change the marks.
            ("DELETE FROM audit WHERE id=20; DELETE FROM audit_chain; INSERT INTO audit VALUES(20,1,'x','','',1)", 20),
            ("DELETE FROM audit; DELETE FROM audit_chain", 1),
        ] {
            let c = log();
            c.execute_batch(sql).unwrap();
            chain(&c).unwrap();
            assert_eq!(problem(&c, &marks).unwrap(), Some(at), "{sql}");
        }
    }
    #[test]
    fn old_entries_go_without_an_alarm() {
        let c = log();
        let marks = [mark(&c, 3), mark(&c, 15)];
        c.execute_batch("DELETE FROM audit WHERE id<=10; DELETE FROM audit_chain WHERE id<=9").unwrap();
        assert_eq!(problem(&c, &marks).unwrap(), None);
        // An older version adds entries without checksums and deletes old ones only from its own table.
        c.execute_batch("DELETE FROM audit WHERE id<=12; INSERT INTO audit(time,who,address,action,status) VALUES(99,'old','','',1)").unwrap();
        chain(&c).unwrap();
        assert_eq!(problem(&c, &marks).unwrap(), None);
    }
    #[test]
    fn browsers_have_names() {
        assert_eq!(named("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0 Safari/537.36 Edg/143.0"), "Edge on Windows");
        assert_eq!(named("curl/8"), "a program");
        assert!(crate::auth::ours(BROWSER), "apps must not get it");
    }
}
