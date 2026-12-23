//! Journal access.
use crate::{App, R, command};
use axum::extract::Query;
use axum::{Json, Router, routing::get};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
struct Q {
    #[serde(default)]
    unit: String,
    #[serde(default)]
    app: String,
    #[serde(default)]
    level: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    boot: bool,
    lines: Option<u32>,
}
async fn logs(Query(q): Query<Q>) -> R {
    let n = q.lines.unwrap_or(200).min(2000).to_string();
    let name = |s: &str| s.len() < 120 && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.@:\\".contains(&b));
    if !name(&q.unit) && !q.unit.is_empty() || !name(&q.app) && !q.app.is_empty() {
        return Err(anyhow::anyhow!("unknown service").into());
    }
    let mut a = vec!["-o".to_owned(), "json".into(), "--no-pager".into(), "-n".into(), n, "--output-fields=MESSAGE,PRIORITY,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER".into()];
    if !q.unit.is_empty() {
        a.push(format!("--unit={}", q.unit));
    }
    if !q.app.is_empty() {
        a.push(format!("--unit=nuvora-app-{}-*", q.app));
    }
    if ["err", "warning", "info"].contains(&q.level.as_str()) {
        a.push(format!("--priority={}", q.level));
    }
    if q.boot {
        a.push("--boot".into());
    }
    if !q.q.is_empty() {
        // Search for the words as typed, not as a pattern.
        let lit: String = q.q.chars().take(100).flat_map(|c| if c.is_alphanumeric() || c == ' ' { vec![c] } else { vec!['\\', c] }).collect();
        a.extend([format!("--grep={lit}"), "--case-sensitive=no".into()]);
    }
    let o = command("journalctl", &a.iter().map(String::as_str).collect::<Vec<_>>(), 30).await?;
    let v: Vec<Value> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|l| {
            // journalctl gives messages with unusual bytes as a list of numbers.
            let m = match &l["MESSAGE"] {
                Value::Array(b) => String::from_utf8_lossy(&b.iter().filter_map(|x| x.as_u64().map(|x| x as u8)).collect::<Vec<_>>()).into_owned(),
                m => m.as_str().unwrap_or("").to_owned(),
            };
            json!({ "time": l["__REALTIME_TIMESTAMP"].as_str().and_then(|t| t.parse::<u64>().ok()).map(|t| t / 1000), "level": l["PRIORITY"].as_str().and_then(|p| p.parse::<u8>().ok()),
                "from": l["_SYSTEMD_UNIT"].as_str().or(l["SYSLOG_IDENTIFIER"].as_str()), "text": m })
        })
        .collect();
    Ok(Json(json!(v)))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/logs", get(logs))
}
