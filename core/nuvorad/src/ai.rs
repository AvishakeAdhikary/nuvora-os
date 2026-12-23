//! Local and remote language models, and image recognition on the NPU.
use crate::{App, E, R, S, not_found, ok};
use anyhow::{Context, Result};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Json, Router, routing::*};
use common::proto::installed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

const LOCAL: &str = "http://127.0.0.1:8085";
const NPU: &str = "http://127.0.0.1:8990";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Provider {
    name: String,
    /// Base address of an OpenAI-compatible API, ending in `/v1`.
    url: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    model: String,
}
fn models_dir() -> std::path::PathBuf {
    common::media_dir().join("Models")
}
/// Small instruction models that fit this board. Sizes are approximate.
fn suggested() -> Value {
    let hf = |repo: &str, file: &str| format!("https://huggingface.co/{repo}/resolve/main/{file}");
    json!([
        { "name": "Qwen2.5 0.5B Instruct", "file": "qwen2.5-0.5b-instruct-q4_k_m.gguf", "mb": 490, "url": hf("Qwen/Qwen2.5-0.5B-Instruct-GGUF", "qwen2.5-0.5b-instruct-q4_k_m.gguf"), "note": "Fastest. Good for short summaries." },
        { "name": "Qwen2.5 1.5B Instruct", "file": "qwen2.5-1.5b-instruct-q4_k_m.gguf", "mb": 1120, "url": hf("Qwen/Qwen2.5-1.5B-Instruct-GGUF", "qwen2.5-1.5b-instruct-q4_k_m.gguf"), "note": "Better answers at about a third of the speed." },
    ])
}
async fn status(State(app): S) -> R {
    let models: Vec<Value> = std::fs::read_dir(models_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "gguf"))
        .map(|e| json!({ "file": e.file_name().to_string_lossy(), "size": e.metadata().map(|m| m.len()).unwrap_or(0) }))
        .collect();
    let up = |u: &str| app.http.get(format!("{u}/health")).timeout(std::time::Duration::from_secs(2)).send();
    let (llm, npu) = tokio::join!(up(LOCAL), up(NPU));
    let fine = |r: Result<reqwest::Response, reqwest::Error>| r.is_ok_and(|r| r.status().is_success());
    let p: Vec<Provider> = app.db.get("ai_providers");
    Ok(Json(json!({
        "local": { "installed": installed("llama").is_some(), "ready": fine(llm), "model": installed("llama").and_then(|i| i.settings.get("model").cloned()), "models": models, "suggested": suggested() },
        "npu": { "installed": installed("npu-vision").is_some(), "ready": fine(npu) },
        "providers": p.iter().map(|p| json!({ "name": p.name, "url": p.url, "model": p.model, "key_set": !p.key.is_empty() })).collect::<Vec<_>>(),
    })))
}
#[derive(Deserialize)]
struct Download {
    url: String,
}
async fn download(State(app): S, Json(b): Json<Download>) -> R {
    let name = b.url.rsplit('/').next().unwrap_or("").split('?').next().unwrap_or("").to_owned();
    if !b.url.starts_with("https://") || !name.ends_with(".gguf") || name.starts_with('.') || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        return Err(anyhow::anyhow!("Give an https:// address of a .gguf file.").into());
    }
    let http = app.http.clone();
    let id = app.jobs.start(&format!("Download {name}"), "ai-model", move |job| async move {
        let r = http.get(&b.url).send().await?.error_for_status()?;
        let size = r.content_length().unwrap_or(0);
        std::fs::create_dir_all(models_dir())?;
        if common::hw::space(&models_dir()).is_some_and(|s| s.available < size + (512 << 20)) {
            anyhow::bail!("There is not enough free space for this model.");
        }
        let part = models_dir().join(format!(".{name}.part"));
        let mut last = 101;
        let j = job.clone();
        let r = crate::system::save_stream(Box::pin(r.bytes_stream()), &part, move |n| {
            let pc = if size > 0 { (n * 100 / size) as u8 } else { 0 };
            if pc != last {
                last = pc;
                j.say(&format!("{} of {} MB", n >> 20, size >> 20), Some(pc));
            }
        })
        .await;
        let good = match &r {
            Ok(n) if size > 0 && *n != size => Err(anyhow::anyhow!("The download stopped early.")),
            Ok(_) => std::fs::File::open(&part).and_then(|mut f| { let mut m = [0; 4]; std::io::Read::read_exact(&mut f, &mut m)?; Ok(m) }).map_err(Into::into)
                .and_then(|m| if &m == b"GGUF" { Ok(()) } else { Err(anyhow::anyhow!("That file is not a GGUF model.")) }),
            Err(e) => Err(anyhow::anyhow!("{e:#}")),
        };
        if let Err(e) = good {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        std::fs::rename(&part, models_dir().join(&name))?;
        Ok(json!({ "file": name }))
    });
    Ok(Json(json!({ "job": id })))
}
async fn delete_model(Path(file): Path<String>) -> R {
    if !file.ends_with(".gguf") || file.contains('/') || installed("llama").is_some_and(|i| i.settings.get("model") == Some(&file)) {
        return Err(anyhow::anyhow!("That model is in use or does not exist.").into());
    }
    std::fs::remove_file(models_dir().join(file))?;
    ok()
}
async fn providers(State(app): S, Json(mut new): Json<Vec<Provider>>) -> R {
    let old: Vec<Provider> = app.db.get("ai_providers");
    for p in &mut new {
        if !p.url.starts_with("https://") && !p.url.starts_with("http://") || p.name.is_empty() || p.name == "local" {
            return Err(anyhow::anyhow!("Each provider needs a name and an http(s) address.").into());
        }
        p.url = p.url.trim_end_matches('/').to_owned();
        if p.key.is_empty() {
            // Keep a stored key only while the address stays the same, so it cannot be sent elsewhere.
            p.key = old.iter().find(|o| o.name == p.name && o.url == p.url).map(|o| o.key.clone()).unwrap_or_default();
        }
    }
    app.db.set("ai_providers", &new)?;
    ok()
}
fn target(app: &App, provider: &str) -> Result<(String, String, String)> {
    if provider.is_empty() || provider == "local" {
        return Ok((format!("{LOCAL}/v1"), String::new(), "local".into()));
    }
    let p = app.db.get::<Vec<Provider>>("ai_providers").into_iter().find(|p| p.name == provider).context("That provider is not set up.")?;
    Ok((p.url, p.key, p.model))
}
/// One question, one answer. Used by routines.
pub async fn ask(app: &App, provider: &str, system: &str, text: &str) -> Result<String> {
    let (url, key, model) = target(app, provider)?;
    let body = json!({ "model": model, "messages": [{ "role": "system", "content": system }, { "role": "user", "content": text }], "max_tokens": 600 });
    let r = app.http.post(format!("{url}/chat/completions")).bearer_auth(key).json(&body).timeout(std::time::Duration::from_secs(900)).send().await.map_err(|e| anyhow::anyhow!("{}", e.without_url()))?;
    let code = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    v["choices"][0]["message"]["content"].as_str().map(str::to_owned).with_context(|| format!("the model gave no answer (HTTP {code})"))
}
#[derive(Deserialize)]
struct Chat {
    #[serde(default)]
    provider: String,
    messages: Value,
}
async fn chat(State(app): S, Json(b): Json<Chat>) -> Result<Response, E> {
    let (url, key, model) = target(&app, &b.provider)?;
    let r = app.http.post(format!("{url}/chat/completions")).bearer_auth(key).json(&json!({ "model": model, "messages": b.messages, "stream": true })).send().await.map_err(|e| anyhow::anyhow!("The model is not reachable: {}", e.without_url()))?;
    pass(r)
}
fn pass(r: reqwest::Response) -> Result<Response, E> {
    let kind = r.headers().get("content-type").cloned();
    let mut b = Response::builder().status(r.status().as_u16()).header("cache-control", "no-store");
    if let Some(k) = kind {
        b = b.header("content-type", k);
    }
    Ok(b.body(Body::from_stream(r.bytes_stream()))?)
}
/// OpenAI-compatible API for other programs. Needs an access token with the `ai` scope.
async fn openai(State(app): S, Path(path): Path<String>, h: HeaderMap, m: axum::http::Method, body: Bytes) -> Result<Response, E> {
    if !matches!(crate::auth::token(&app, &h), Some((_, s)) if s == "ai" || s == "admin") {
        return Err(E(StatusCode::UNAUTHORIZED, "Give an access token with the ai scope.".into()));
    }
    if !["chat/completions", "completions", "embeddings", "models"].contains(&path.as_str()) {
        return Err(not_found("That address"));
    }
    let req = if m == "GET" { app.http.get(format!("{LOCAL}/v1/{path}")) } else { app.http.post(format!("{LOCAL}/v1/{path}")).header("content-type", "application/json").body(body) };
    pass(req.send().await.map_err(|_| E(StatusCode::BAD_GATEWAY, "The local model is not running.".into()))?)
}
/// Find objects in a picture, on the NPU.
async fn vision(State(app): S, body: Bytes) -> Result<Response, E> {
    pass(app.http.post(format!("{NPU}/detect")).body(body).timeout(std::time::Duration::from_secs(30)).send().await.map_err(|_| E(StatusCode::BAD_GATEWAY, "The NPU service is not running.".into()))?)
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/ai", get(status))
        .route("/ai/models", post(download))
        .route("/ai/models/{file}", delete(delete_model))
        .route("/ai/providers", put(providers))
        .route("/ai/chat", post(chat))
        .route("/ai/vision", post(vision).layer(axum::extract::DefaultBodyLimit::max(20 << 20)))
}
pub fn public_routes() -> Router<Arc<App>> {
    Router::new().route("/v1/{*path}", get(openai).post(openai))
}
