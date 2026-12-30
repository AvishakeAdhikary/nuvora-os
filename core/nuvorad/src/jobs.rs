//! Long operations with progress, and everything that happens on a schedule.
use crate::rights::{DO, Rights};
use crate::{App, R, S};
use anyhow::Result;
use axum::extract::State;
use axum::{Extension, Json, Router, routing::get};
use common::proto::{Request, call};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: u64,
    pub title: String,
    /// What the job is about: an app id, `update`, `backup`…
    pub subject: String,
    /// `running`, `done` or `failed`.
    pub state: &'static str,
    pub message: String,
    pub percent: Option<u8>,
    pub started: i64,
    pub result: Value,
}
/// What runs, in a file, so that the next start can say what a restart or a power cut interrupted.
type Note = Arc<std::sync::OnceLock<std::path::PathBuf>>;
fn note(file: &Note, l: &VecDeque<Job>) {
    let Some(f) = file.get() else { return };
    let v: Vec<&str> = l.iter().filter(|j| j.state == "running").map(|j| j.title.as_str()).collect();
    let _ = if v.is_empty() { std::fs::remove_file(f) } else { std::fs::write(f, json!(v).to_string()) };
}
pub struct Jobs {
    list: Arc<Mutex<VecDeque<Job>>>,
    file: Note,
    pub events: broadcast::Sender<Job>,
}
impl Default for Jobs {
    fn default() -> Self {
        Jobs { list: Default::default(), file: Default::default(), events: broadcast::channel(64).0 }
    }
}
#[derive(Clone)]
pub struct Handle {
    id: u64,
    list: Arc<Mutex<VecDeque<Job>>>,
    file: Note,
    events: broadcast::Sender<Job>,
}
impl Handle {
    fn change(&self, f: impl FnOnce(&mut Job)) {
        let mut l = self.list.lock().unwrap();
        if let Some(j) = l.iter_mut().find(|j| j.id == self.id) {
            f(j);
            let ended = j.state != "running";
            let _ = self.events.send(j.clone());
            if ended {
                note(&self.file, &l);
            }
        }
    }
    pub fn say(&self, message: &str, percent: Option<u8>) {
        self.change(|j| (j.message, j.percent) = (message.to_owned(), percent));
    }
    pub async fn helper(&self, req: Request) -> Result<Value> {
        let h = self.clone();
        tokio::task::spawn_blocking(move || call(&req, |m, p| h.say(m, p))).await?
    }
}
impl Jobs {
    /// Keep notes in `file` from now on. Returns what was running when they ended.
    pub fn remember(&self, file: std::path::PathBuf) -> Vec<String> {
        let old = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let _ = std::fs::remove_file(&file);
        let _ = self.file.set(file);
        old
    }
    pub fn start<F, T>(&self, title: &str, subject: &str, work: F) -> u64
    where
        F: FnOnce(Handle) -> T,
        T: Future<Output = Result<Value>> + Send + 'static,
    {
        let id = {
            let mut l = self.list.lock().unwrap();
            let id = l.back().map(|j| j.id + 1).unwrap_or(1);
            l.push_back(Job { id, title: title.into(), subject: subject.into(), state: "running", message: String::new(), percent: None, started: crate::db::now(), result: Value::Null });
            // One that still runs stays, or nobody would hear how it ends.
            while l.len() > 100 {
                let Some(i) = l.iter().position(|j| j.state != "running") else { break };
                l.remove(i);
            }
            note(&self.file, &l);
            id
        };
        let h = Handle { id, list: self.list.clone(), file: self.file.clone(), events: self.events.clone() };
        h.change(|_| ());
        let f = work(h.clone());
        tokio::spawn(async move {
            let r = f.await;
            h.change(|j| match r {
                Ok(v) => (j.state, j.percent, j.result) = ("done", Some(100), v),
                Err(e) => (j.state, j.message) = ("failed", format!("{e:#}")),
            });
        });
        id
    }
    pub fn busy(&self, subject: &str) -> bool {
        self.list.lock().unwrap().iter().any(|j| j.subject == subject && j.state == "running")
    }
    async fn finished(&self, id: u64) -> bool {
        loop {
            match self.list.lock().unwrap().iter().find(|j| j.id == id).map(|j| j.state) {
                Some("running") => {}
                Some("done") => return true,
                _ => return false,
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}
impl App {
    pub fn helper_job(self: Arc<Self>, title: &str, subject: &str, req: Request) -> u64 {
        self.jobs.start(title, subject, |h| async move { h.helper(req).await })
    }
}
impl Job {
    /// The job as this person may see it: not at all, without its result, or with it.
    pub fn seen_by(&self, r: &Rights) -> Option<Job> {
        let level = match self.subject.as_str() {
            "update" => r.level("updates"),
            "ai-model" => r.level("ai"),
            "sound" | "sound-test" | "voice-link" | "announce" | "routine" => r.level("home"),
            "media" => r.level("apps").max(r.level("storage")),
            "hardware" => r.level("system"),
            "install" => r.level("storage"),
            s if s.starts_with("deploy-") => r.level("sites"),
            s if s.starts_with("move-") => r.level("system"),
            s => r.app(s),
        };
        (level > 0).then(|| if level < DO { Job { result: Value::Null, ..self.clone() } } else { self.clone() })
    }
}
async fn list(State(app): S, Extension(w): crate::auth::Me) -> R {
    let r = w.map(|w| w.rights).unwrap_or_default();
    Ok(Json(json!(app.jobs.list.lock().unwrap().iter().rev().filter_map(|j| j.seen_by(&r)).collect::<Vec<_>>())))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/jobs", get(list))
}

/// Local time as (minutes since midnight, weekday 0–6 from Sunday, day number).
pub fn local() -> (i32, i32, i32) {
    let t = crate::db::now() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::tzset();
        libc::localtime_r(&t, &mut tm);
    }
    (tm.tm_hour * 60 + tm.tm_min, tm.tm_wday, tm.tm_year * 366 + tm.tm_yday)
}
pub fn minutes(hhmm: &str) -> Option<i32> {
    let (h, m) = hhmm.split_once(':')?;
    let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}
/// Whether a daily job set for `at` is due: past its time, within two hours, and not run today.
pub fn due(at: &str, last_day: i64, now: (i32, i32, i32)) -> bool {
    minutes(at).is_some_and(|m| now.0 >= m && now.0 < m + 120) && last_day != now.2 as i64
}

pub async fn notify(app: &App, kind: &str, title: &str, body: &str) {
    let _ = app.db.lock().execute("INSERT INTO inbox(time,kind,title,body) VALUES(?1,?2,?3,?4)", rusqlite::params![crate::db::now(), kind, title, body]);
    let _ = app.db.lock().execute("DELETE FROM inbox WHERE id <= (SELECT max(id) FROM inbox) - 500", []);
    if let Err(e) = push(app, kind, title, body).await {
        // The address can hold a secret, so leave it out of the log.
        eprintln!("notification failed: {}", e.without_url());
    }
}
pub fn discord_hook(url: &str) -> bool {
    ["https://discord.com", "https://discordapp.com", "https://ptb.discord.com", "https://canary.discord.com"]
        .iter()
        .filter_map(|h| url.strip_prefix(h)?.strip_prefix("/api/webhooks/")?.split_once('/'))
        .any(|(id, key)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && key.len() > 20 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
}
/// A coloured card. Discord refuses longer texts, and mentions in a message must not ring anybody.
fn discord(kind: &str, title: &str, body: &str) -> Value {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let colour = if matches!(kind, "alert" | "backup") { 0xE5484D } else { 0x3E63DD };
    json!({ "username": "NuvoraOS", "allowed_mentions": { "parse": [] }, "embeds": [{ "title": cut(title, 250), "description": cut(body, 4000), "color": colour }] })
}
/// Sends a message to the owner's phone or chat, if one is set.
pub async fn push(app: &App, kind: &str, title: &str, body: &str) -> reqwest::Result<()> {
    let n: Value = app.db.get("notify");
    let Some(url) = n["url"].as_str().filter(|u| !u.is_empty()) else { return Ok(()) };
    let req = app.http.post(url).timeout(Duration::from_secs(20));
    let r = match n["kind"].as_str() {
        Some("ntfy") => req.header("Title", title.replace(|c: char| !c.is_ascii() || c.is_control(), " ")).body(body.to_owned()).send().await,
        Some("telegram") => req.json(&json!({ "chat_id": n["chat"], "text": format!("{title}\n{body}").chars().take(4000).collect::<String>() })).send().await,
        Some("discord") => req.json(&discord(kind, title, body)).send().await,
        _ => req.json(&json!({ "title": title, "text": body, "content": format!("{title}\n{body}"), "kind": kind })).send().await,
    };
    r?.error_for_status().map(drop)
}

/// Tell what the last stop interrupted. Work in the helper goes on without this service, so it may be done.
pub async fn interrupted(app: Arc<App>, v: Vec<String>) {
    if !v.is_empty() {
        let body = format!("NuvoraOS started again while this was running: {}. Check whether it is done, and start it again if not.", v.join(", "));
        notify(&app, "restart", "Interrupted by a restart", &body).await;
    }
}
pub async fn scheduler(app: Arc<App>) {
    let mut known: std::collections::HashSet<String> = Default::default();
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    let mut n = 0u32;
    loop {
        tick.tick().await;
        n += 1;
        let now = local();
        // New problems are reported once, and again only after they went away.
        let alerts: std::collections::HashSet<String> =
            crate::system::alerts(&app).await.iter().filter(|a| a["level"] == "bad").filter_map(|a| a["title"].as_str().map(str::to_owned)).collect();
        for a in alerts.difference(&known) {
            notify(&app, "alert", "NuvoraOS alert", a).await;
        }
        known = alerts;

        let b: Value = app.db.get("backup");
        if b["enabled"] == true && due(b["at"].as_str().unwrap_or("03:00"), app.db.get("backup_day"), now) {
            let _ = app.db.set("backup_day", &now.2);
            backup_all(app.clone(), &b);
        }
        let u: Value = app.db.get("autoupdate");
        if u["enabled"] == true && due(u["at"].as_str().unwrap_or("04:30"), app.db.get("autoupdate_day"), now) {
            let _ = app.db.set("autoupdate_day", &now.2);
            for id in crate::apps::outdated(true) {
                app.clone().helper_job(&format!("Update {id}"), &id, Request::AppUpdate { id: id.clone() });
            }
        }
        if n % 5 == 1 {
            crate::network::ddns_run(&app).await;
        }
        // Shortly after the start and then once a day. Every new version is announced once.
        if n % 1440 == 10 {
            tokio::spawn(crate::own::check_all());
            if let Ok(v) = crate::helper(Request::UpdateCheck).await {
                let new = v["version"].as_str().unwrap_or("").to_owned();
                if v["newer"] == true && app.db.get::<String>("update_seen") != new {
                    let _ = app.db.set("update_seen", &new);
                    notify(&app, "update", "NuvoraOS update", &format!("Version {new} is available on the Updates page.")).await;
                }
            }
        }
        crate::routines::run_due(&app, now).await;
    }
}
/// One job per app, one after another, with a single report at the end.
pub fn backup_all(app: Arc<App>, b: &Value) {
    let dest = b["dest"].as_str().unwrap_or("").to_owned();
    let keep = b["keep"].as_u64().unwrap_or(3) as u32;
    let skip: Vec<String> = serde_json::from_value(b["skip"].clone()).unwrap_or_default();
    tokio::spawn(async move {
        let mut failed = vec![];
        for id in crate::apps::installed_ids().into_iter().filter(|i| !skip.contains(i)) {
            let j = app.clone().helper_job(&format!("Back up {id}"), &id, Request::BackupRun { id: id.clone(), dest: dest.clone(), keep });
            if !app.jobs.finished(j).await {
                failed.push(id);
            }
        }
        let _ = app.db.set("backup_last", &json!({ "time": crate::db::now(), "failed": failed }));
        if !failed.is_empty() {
            notify(&app, "backup", "Backup failed", &format!("These apps were not backed up: {}", failed.join(", "))).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn the_next_start_knows_what_was_interrupted() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("running.json");
        let j = Jobs::default();
        assert!(j.remember(f.clone()).is_empty());
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let short = j.start("Short", "x", |_| async { Ok(Value::Null) });
        j.start("Long", "y", |_| async move {
            let _ = wait.await;
            Ok(Value::Null)
        });
        assert!(j.finished(short).await);
        // As after a crash: another start reads what this one left.
        assert_eq!(Jobs::default().remember(f.clone()), ["Long"]);
        assert!(!f.exists());
        std::fs::write(&f, "broken").unwrap();
        assert!(Jobs::default().remember(f.clone()).is_empty());
        go.send(()).unwrap();
        assert!(j.finished(2).await && !f.exists());
    }
    #[test]
    fn discord_messages() {
        let key = "a-_B".repeat(17);
        assert!(discord_hook(&format!("https://discord.com/api/webhooks/123/{key}")));
        for bad in [format!("https://discord.com.evil.net/api/webhooks/123/{key}"), format!("http://discord.com/api/webhooks/123/{key}"), "https://discord.com/api/webhooks/123".into(), format!("https://discord.com/api/webhooks/x/{key}")] {
            assert!(!discord_hook(&bad), "{bad}");
        }
        let m = discord("alert", "t", &"ä".repeat(5000));
        assert_eq!(m["embeds"][0]["description"].as_str().unwrap().chars().count(), 4000);
        assert_eq!(m["allowed_mentions"]["parse"], json!([]));
    }
    #[test]
    fn daily_jobs_run_once_in_their_window() {
        assert!(!due("03:00", 0, (179, 0, 5)));
        assert!(due("03:00", 4, (180, 0, 5)));
        assert!(!due("03:00", 5, (200, 0, 5)), "already ran today");
        assert!(!due("03:00", 4, (400, 0, 5)), "too late");
        assert!(!due("25:00", 0, (1500, 0, 5)));
    }
}
