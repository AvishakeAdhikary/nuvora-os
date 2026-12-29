//! What runs where: every job that can use more than one part of the chip, what the owner chose and what it
//! really uses now. Also the owner's wake words, and the finer settings of each app.
use crate::apps::current as app_get;
use crate::{App, E, R, S, helper, ok, wire};
use anyhow::{Context, Result};
use axum::extract::{Path, Query, State};
use axum::{Json, Router, routing::*};
use common::hw;
use common::manifest::{App as Manifest, Installed, Method, Tweak};
use common::proto::{Request, installed};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// One question to the speech service, over the Wyoming protocol.
async fn speech(kind: &str, data: Value, seconds: u64) -> Result<Value> {
    let work = async {
        let (mut r, mut w) = wire::open(wire::SPEECH).await.context("The voice assistant is not running.")?;
        wire::write(&mut w, kind, data, &[]).await?;
        Ok(wire::read(&mut r).await?.context("The voice assistant gave no answer.")?.data)
    };
    tokio::time::timeout(Duration::from_secs(seconds), work).await.context("The voice assistant takes too long to answer.")?
}
async fn vision(app: &App) -> Value {
    let ask = async { app.http.get("http://127.0.0.1:8990/health").timeout(Duration::from_secs(3)).send().await?.json::<Value>().await };
    ask.await.unwrap_or_default()
}
async fn show(State(app): S) -> R {
    let (said, seen, notes, npu, cards) = tokio::join!(speech("nuvora-status", json!({}), 3), vision(&app), helper(Request::Engines), helper(Request::Probe), helper(Request::Graphics));
    let (said, notes) = (said.unwrap_or_default(), notes.unwrap_or_default());
    let mut jobs = vec![];
    for m in Manifest::load_all(&common::share_dir().join("applications"))? {
        let inst = installed(&m.id);
        // The version that runs may not have this choice yet.
        let m = inst.as_ref().and_then(|i| Manifest::load_installed(&m.id, i).ok()).unwrap_or(m);
        for s in m.setting.iter().filter(|s| s.device) {
            let now = match m.id.as_str() {
                "voice" => &said["jobs"][&s.key],
                "npu-vision" => &seen,
                id => &notes[id][&s.key],
            };
            jobs.push(json!({
                "app": m.id, "app_name": m.name, "installed": inst.is_some(), "running": inst.as_ref().is_some_and(|i| i.enabled), "key": s.key, "label": s.label, "note": s.note,
                "choices": s.choices, "blocked": s.blocked, "choice": inst.as_ref().and_then(|i| i.settings.get(&s.key)).filter(|v| !v.is_empty()).unwrap_or(&s.default),
                "on": now["on"], "why": now["why"], "last": now["last"], "away": crate::offload::state(&app, if m.id == "npu-vision" { "vision" } else { &s.key }),
            }));
        }
    }
    let (gpu, engine) = (hw::gpu(), hw::npu());
    let cards = cards.unwrap_or_default();
    // The one with the most memory is the one that does the work.
    let card = cards["cards"].as_array().into_iter().flatten().max_by_key(|c| c["memory_mb"].as_u64());
    let chip = json!([
        { "id": "npu", "present": engine.present, "load": npu.ok().map(|p| p["npu_load"].clone()) },
        { "id": "gpu", "present": gpu.present || card.is_some(), "load": gpu.load.map_or_else(|| card.map_or(Value::Null, |c| c["load"].clone()), |l| json!(l)) },
        { "id": "video", "present": hw::root().join("dev/mpp_service").exists(), "load": null },
        { "id": "cpu", "present": true, "load": app.metrics.latest_cpu() },
    ]);
    Ok(Json(json!({ "chip": chip, "jobs": jobs })))
}
#[derive(Deserialize)]
struct Choice {
    app: String,
    key: String,
    value: String,
}
async fn choose(Json(c): Json<Choice>) -> R {
    let (m, _) = app_get(&c.app)?;
    let s = m.setting.iter().find(|s| s.device && s.key == c.key).context("There is no such job.")?;
    if let Some(why) = s.blocked.get(&c.value) {
        return Err(anyhow::anyhow!("{why}").into());
    }
    helper(Request::AppSettings { id: c.app, settings: [(c.key, c.value)].into(), auto_update: None }).await?;
    ok()
}

async fn graphics() -> R {
    Ok(Json(helper(Request::Graphics).await?))
}
#[derive(Deserialize)]
struct Driver {
    on: bool,
    #[serde(default)]
    accept: bool,
}
async fn driver(State(app): S, Json(d): Json<Driver>) -> R {
    let title = if d.on { "Set up the NVIDIA driver" } else { "Remove the NVIDIA driver" };
    Ok(Json(json!({ "job": app.helper_job(title, "graphics", Request::GraphicsDriver { on: d.on, accept: d.accept }) })))
}

async fn wake() -> R {
    let Ok((_, i)) = app_get("voice") else { return Ok(Json(json!({ "installed": false }))) };
    let said = speech("nuvora-status", json!({}), 3).await;
    let w = said.as_ref().map(|s| s["wake"].clone()).unwrap_or_default();
    let set = |k: &str, d: &str| i.settings.get(k).filter(|v| !v.is_empty()).cloned().unwrap_or(d.into());
    Ok(Json(json!({ "installed": true, "running": said.is_ok(), "words": w["words"], "listening": w["listening"] == true, "last": w["last"], "error": w["error"], "practising": w["practising"],
        "settings": { "wake": set("wake", "okay_nabu"), "wake_words": set("wake_words", ""), "wake_level": set("wake_level", "normal") } })))
}
#[derive(Deserialize)]
struct Word {
    word: String,
}
async fn lesson(Path(what): Path<String>, Json(w): Json<Word>) -> R {
    let kind = match what.as_str() {
        "teach" => "nuvora-teach",
        "forget" => "nuvora-forget",
        _ => return Err(crate::not_found("That address")),
    };
    let v = speech(kind, json!({ "word": w.word }), 40).await?;
    match v["error"].as_str() {
        Some(e) => Err(anyhow::anyhow!("{e}").into()),
        None => Ok(Json(v)),
    }
}

fn services(m: &Manifest) -> Vec<(String, u32)> {
    if m.method == Method::System { m.units.iter().map(|u| (u.clone(), 0)).collect() } else { m.service.iter().map(|s| (s.name.clone(), s.memory_mb)).collect() }
}
async fn limits(Path(id): Path<String>) -> R {
    let (m, i): (Manifest, Installed) = app_get(&id)?;
    let card = match m.service.iter().any(|s| s.gpu) {
        true => helper(Request::Graphics).await.map_or(json!(0), |g| g["memory_mb"].clone()),
        false => json!(0),
    };
    let list: Vec<Value> = services(&m).into_iter().map(|(name, memory)| {
        let mut t = i.tweaks.get(&name).cloned().unwrap_or_default();
        // Stored encrypted; the browser only learns that there is one.
        let hidden: Vec<String> = t.env.iter().filter(|(_, v)| common::seal::is_sealed(v)).map(|(k, _)| k.clone()).collect();
        for k in &hidden {
            t.env.insert(k.clone(), String::new());
        }
        json!({ "name": name, "memory_mb": memory, "tweak": t, "hidden": hidden, "gpu": m.service.iter().any(|s| s.gpu && s.name == name) })
    }).collect();
    let place = crate::system::saved::<common::proto::Places>("places.json").of(&id).cloned();
    Ok(Json(json!({ "services": list, "place": place, "max": { "memory_mb": common::memory::total_mb(), "swap_mb": common::memory::swap_mb(), "cpu_percent": common::memory::cpu_percent(), "gpu_mb": card } })))
}
#[derive(Deserialize)]
struct Limit {
    service: String,
    tweak: Tweak,
}
async fn set_limits(Path(id): Path<String>, Json(l): Json<Limit>) -> R {
    helper(Request::AppTweak { id, service: l.service, tweak: l.tweak }).await?;
    ok()
}
async fn files(Path(id): Path<String>) -> R {
    Ok(Json(helper(Request::AppFiles { id }).await?))
}
async fn file(Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> R {
    Ok(Json(helper(Request::AppFileRead { id, path: q.get("path").cloned().unwrap_or_default() }).await?))
}
#[derive(Deserialize)]
struct Text {
    path: String,
    text: String,
    mark: String,
}
async fn set_file(Path(id): Path<String>, Json(t): Json<Text>) -> Result<Json<Value>, E> {
    helper(Request::AppFileWrite { id, path: t.path, text: t.text, mark: t.mark }).await?;
    ok()
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/devices", get(show).put(choose))
        .route("/graphics", get(graphics).put(driver))
        .route("/voice/wake", get(wake))
        .route("/voice/wake/{what}", post(lesson))
        .route("/apps/{id}/advanced", get(limits).put(set_limits))
        .route("/apps/{id}/files", get(files))
        .route("/apps/{id}/file", get(file).put(set_file))
}
