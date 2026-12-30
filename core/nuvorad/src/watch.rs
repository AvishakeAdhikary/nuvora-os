//! Watches cameras with object detection. When something new appears it saves a picture and a short
//! film, sends a message, and says it aloud if wanted. Everything stays on this machine.
use crate::{App, R, S, not_found, ok};
use anyhow::{Result, bail};
use axum::extract::{Path, State};
use axum::{Json, Router, routing::*};
use common::proto::Request;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::io::AsyncWriteExt;

const GO2RTC: &str = "http://127.0.0.1:1984/api";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Watch {
    #[serde(default)]
    on: bool,
    /// Kinds of object that count, such as `person`.
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    speak: bool,
    #[serde(default)]
    keep_days: u32,
}
type All = BTreeMap<String, Watch>;
type Seen = Vec<(String, [f64; 4])>;

fn overlap(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let i = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: &[f64; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    i / (area(a) + area(b) - i).max(1e-6)
}
/// Labels of objects that were not at the same place before. A parked car is news only once.
fn news(before: &Seen, now: &Seen) -> Vec<String> {
    let mut v: Vec<String> = now.iter().filter(|(l, b)| !before.iter().any(|(k, c)| k == l && overlap(b, c) > 0.5)).map(|(l, _)| l.clone()).collect();
    v.sort();
    v.dedup();
    v
}
fn folder(camera: &str) -> std::path::PathBuf {
    common::media_dir().join("Cameras").join(camera)
}
async fn look(app: &App, camera: &str, w: &Watch) -> Result<(axum::body::Bytes, Seen)> {
    let r = app.http.get(format!("{GO2RTC}/frame.jpeg")).query(&[("src", camera)]).timeout(Duration::from_secs(20)).send().await?;
    if !r.status().is_success() {
        bail!("the camera did not answer");
    }
    let jpeg = r.bytes().await?;
    let v = crate::offload::detect(app, jpeg.clone()).await?;
    let seen = v["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| Some((o["label"].as_str()?.to_owned(), serde_json::from_value::<[f64; 4]>(o["box"].clone()).ok()?)))
        .filter(|(l, _)| w.labels.is_empty() || w.labels.contains(l))
        .collect();
    Ok((jpeg, seen))
}
/// Fifteen seconds of the camera's own video. Cameras that only send pictures give no film.
async fn film(app: &App, camera: &str, to: &std::path::Path) -> Result<()> {
    let r = app.http.get(format!("{GO2RTC}/stream.mp4")).query(&[("src", camera), ("duration", "15")]).timeout(Duration::from_secs(40)).send().await?.error_for_status()?;
    let part = to.with_extension("part");
    let mut got = 0;
    let s = r.bytes_stream().take_until(Box::pin(tokio::time::sleep(Duration::from_secs(20)))).take_while(move |b| {
        got += b.as_ref().map_or(0, |b| b.len());
        std::future::ready(got <= 200 << 20)
    });
    // A film that breaks off is still a film.
    let _ = crate::system::save_stream(Box::pin(s), &part, |_| ()).await;
    let n = tokio::fs::metadata(&part).await?.len();
    if n < 10_000 {
        let _ = tokio::fs::remove_file(&part).await;
        bail!("no film");
    }
    Ok(tokio::fs::rename(&part, to).await?)
}
fn stamp() -> String {
    let t = crate::db::now() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}
async fn event(app: Arc<App>, camera: String, labels: Vec<String>, jpeg: axum::body::Bytes, speak: bool) {
    let dir = folder(&camera);
    let name = format!("{} {}", stamp(), labels.join(" "));
    let r = async {
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::write(dir.join(format!("{name}.jpg")), jpeg).await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = r {
        eprintln!("camera {camera}: {e:#}");
    }
    let what = labels.join(" and ");
    crate::jobs::notify(&app, "camera", &format!("{camera}: {what}"), &format!("{what} at {camera}. The picture is in the library under Cameras/{camera}.")).await;
    let talk = async {
        if speak {
            let text = format!("There is a {what} at the {}.", camera.replace(['-', '_'], " "));
            if let Err(e) = crate::helper(Request::Announce { text }).await {
                eprintln!("camera {camera}: could not speak: {e:#}");
            }
        }
    };
    let to = dir.join(format!("{name}.mp4"));
    let _ = tokio::join!(film(&app, &camera, &to), talk);
}
fn tidy(camera: &str, days: u32) {
    let old = Duration::from_secs(days.clamp(1, 365) as u64 * 86400);
    for e in std::fs::read_dir(folder(camera)).into_iter().flatten().flatten() {
        let ours = e.path().extension().is_some_and(|x| x == "jpg" || x == "mp4" || x == "part");
        if ours && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|a| a > old)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
pub async fn run(app: Arc<App>) {
    let mut last: BTreeMap<String, (Seen, Option<Instant>)> = BTreeMap::new();
    let mut round = 0u32;
    loop {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let all: All = app.db.get("camera_watch");
        round = round.wrapping_add(1);
        // A provider is paid for each picture, so it gets one in 32 seconds instead of one in four.
        if round % 8 != 1 && crate::offload::place(&app, "vision").is_some_and(|p| p.kind == "provider") {
            continue;
        }
        last.retain(|k, _| all.get(k).is_some_and(|w| w.on));
        for (camera, w) in all.iter().filter(|(_, w)| w.on) {
            if round % 900 == 1 {
                tidy(camera, if w.keep_days == 0 { 14 } else { w.keep_days });
            }
            let Ok((jpeg, now)) = look(&app, camera, w).await else { continue };
            let known = last.contains_key(camera);
            let (before, told) = last.entry(camera.clone()).or_default();
            let fresh = news(before, &now);
            *before = now;
            // The first look only learns what is always there. At most one event per camera in 30 seconds.
            if known && !fresh.is_empty() && told.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
                *told = Some(Instant::now());
                tokio::spawn(event(app.clone(), camera.clone(), fresh, jpeg, w.speak));
            }
        }
    }
}

async fn show(State(app): S) -> R {
    let mut events: Vec<Value> = vec![];
    for cam in std::fs::read_dir(common::media_dir().join("Cameras")).into_iter().flatten().flatten() {
        let c = cam.file_name().to_string_lossy().into_owned();
        for e in std::fs::read_dir(cam.path()).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(base) = n.strip_suffix(".jpg") {
                events.push(json!({ "camera": c, "name": base, "film": cam.path().join(format!("{base}.mp4")).exists() }));
            }
        }
    }
    events.sort_by(|a, b| b["name"].as_str().cmp(&a["name"].as_str()));
    events.truncate(60);
    Ok(Json(json!({ "ready": common::proto::installed("npu-vision").is_some_and(|i| i.enabled), "watch": app.db.get::<All>("camera_watch"), "events": events })))
}
async fn set(State(app): S, Path(name): Path<String>, Json(w): Json<Watch>) -> R {
    if name.is_empty() || name.len() > 40 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
        return Err(not_found("That camera"));
    }
    if w.on && common::proto::installed("npu-vision").is_none_or(|i| !i.enabled) {
        return Err(anyhow::anyhow!("Install the Object detection app first.").into());
    }
    if w.labels.len() > 20 || w.labels.iter().any(|l| l.len() > 30) {
        return Err(anyhow::anyhow!("Choose up to 20 kinds of object.").into());
    }
    let mut all: All = app.db.get("camera_watch");
    all.insert(name, w);
    app.db.set("camera_watch", &all)?;
    ok()
}
pub fn forget(app: &App, camera: &str) {
    let mut all: All = app.db.get("camera_watch");
    if all.remove(camera).is_some() {
        let _ = app.db.set("camera_watch", &all);
    }
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/camera-watch", get(show)).route("/camera-watch/{name}", put(set))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_new_objects_are_news() {
        let car = ("car".to_owned(), [0.0, 0.0, 100.0, 100.0]);
        let same = ("car".to_owned(), [5.0, 0.0, 104.0, 100.0]);
        let person = ("person".to_owned(), [0.0, 0.0, 50.0, 100.0]);
        assert!(news(&vec![car.clone()], &vec![same.clone()]).is_empty());
        assert_eq!(news(&vec![car.clone()], &vec![same, person.clone()]), ["person"]);
        assert_eq!(news(&vec![], &vec![car.clone(), car, person]), ["car", "person"]);
    }
}
