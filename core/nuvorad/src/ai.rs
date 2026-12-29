//! Local and remote language models, and image recognition on the NPU.
use crate::agent::Event;
use crate::llm::{self, Limits, Msg, Provider};
use crate::{App, E, R, S, ok};
use anyhow::{Context, Result};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json, Router, routing::*};
use common::proto::installed;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub const LOCAL: &str = "http://127.0.0.1:8085";
const NPU: &str = "http://127.0.0.1:8990";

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
        "vision": crate::offload::state(&app, "vision"),
        "servers": crate::cluster::names(&app),
        "providers": p.iter().map(|p| json!({ "name": p.name, "url": p.url, "model": p.model, "api": if p.anthropic() { "anthropic" } else { "openai" }, "key_set": !p.key.is_empty() })).collect::<Vec<_>>(),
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
        std::fs::create_dir_all(models_dir())?;
        let part = models_dir().join(format!(".{name}.part"));
        let mut last = 101;
        let j = job.clone();
        crate::system::fetch_file(&http, &b.url, &part, move |n, size| {
            let pc = if size > 0 { (n * 100 / size) as u8 } else { 0 };
            if pc != last {
                last = pc;
                j.say(&format!("{} of {} MB", n >> 20, size >> 20), Some(pc));
            }
        })
        .await?;
        let mut m = [0; 4];
        let read = std::fs::File::open(&part).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut m));
        if read.is_err() || &m != b"GGUF" {
            let _ = std::fs::remove_file(&part);
            anyhow::bail!("That file is not a GGUF model.");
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
        if !p.url.starts_with("https://") && !p.url.starts_with("http://") || p.name.is_empty() || p.name == "local" || p.name.starts_with("server:") {
            return Err(anyhow::anyhow!("Each provider needs a name and an http(s) address.").into());
        }
        if !["", "openai", "anthropic"].contains(&p.api.as_str()) {
            return Err(anyhow::anyhow!("Choose the OpenAI or the Anthropic protocol.").into());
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
/// One question, one answer. Used by routines.
pub async fn ask(app: &App, name: &str, system: &str, text: &str) -> Result<String> {
    let p = crate::agent::provider(app, name)?;
    let msgs = [Msg::User(text.into())];
    let one = llm::turn(&app.http, &p, system, &msgs, &[], Limits { max_tokens: 1500, temperature: None }, |_| true);
    let t = tokio::time::timeout(std::time::Duration::from_secs(900), one).await.context("the model took too long")??;
    if t.text.trim().is_empty() { Err(anyhow::anyhow!("the model gave no answer")) } else { Ok(t.text) }
}
#[derive(Deserialize)]
struct Chat {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    messages: Vec<Said>,
    /// Let the model use the assistant's tools. `talk` names the conversation.
    #[serde(default)]
    tools: bool,
    #[serde(default)]
    talk: String,
}
#[derive(Deserialize)]
struct Said {
    role: String,
    content: String,
}
/// Streams the answer the way OpenAI does, whatever the provider speaks. Tool use comes as `{"tool": …}` between.
async fn chat(State(app): S, Extension(w): crate::auth::Me, Json(b): Json<Chat>) -> Result<Response, E> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    let p = crate::agent::provider(&app, &b.provider)?;
    if b.messages.is_empty() {
        return Err(anyhow::anyhow!("Write something first.").into());
    }
    let w = w.ok_or(E(StatusCode::UNAUTHORIZED, "Sign in first.".into()))?;
    let work = async move {
        if b.tools {
            let mut s: crate::agent::Settings = app.db.get("agent");
            s.provider = p.name;
            let text = b.messages.last().map(|m| m.content.clone()).unwrap_or_default();
            crate::agent::run(&app, &s, crate::agent::Ask { talk: &format!("chat {} {}", w.id, b.talk), text: &text, voice: false, language: "", rights: Some(&w.rights) }, Some(&tx)).await.map(drop)
        } else {
            let sys: Vec<&str> = b.messages.iter().filter(|m| m.role == "system").map(|m| m.content.as_str()).collect();
            let msgs: Vec<Msg> = b.messages.iter().filter(|m| m.role != "system").map(|m| if m.role == "user" { Msg::User(m.content.clone()) } else { Msg::Assistant { text: m.content.clone(), calls: vec![], raw: Value::Null } }).collect();
            llm::turn(&app.http, &p, &sys.join("\n"), &msgs, &[], Limits { max_tokens: 4000, temperature: None }, |t| tx.send(Event::Text(t.into())).is_ok()).await.map(drop)
        }
    };
    // The work runs inside the answer: when the browser goes away, it ends.
    let lines = futures_util::stream::unfold((Box::pin(work), rx, false), |(mut work, mut rx, done)| async move {
        if done {
            return None;
        }
        let line = |v: Value| format!("data: {v}\n\n");
        let say = |e: Event| match e {
            Event::Text(t) => line(json!({ "choices": [{ "delta": { "content": t } }] })),
            Event::Tool(v) => line(json!({ "tool": v })),
        };
        tokio::select! {
            biased;
            Some(e) = rx.recv() => Some((say(e), (work, rx, false))),
            r = &mut work => {
                let mut o: String = std::iter::from_fn(|| rx.try_recv().ok()).map(say).collect();
                if let Err(e) = r {
                    o += &line(json!({ "error": { "message": format!("{e:#}") } }));
                }
                Some((o + "data: [DONE]\n\n", (work, rx, true)))
            }
        }
    });
    Ok(Response::builder().header("content-type", "text/event-stream").header("cache-control", "no-store").body(Body::from_stream(futures_util::StreamExt::map(lines, Ok::<_, std::convert::Infallible>)))?)
}
/// The models a provider offers. A key that is already stored is used for the same address only.
async fn offers(State(app): S, Json(mut p): Json<Provider>) -> R {
    if !p.url.starts_with("https://") && !p.url.starts_with("http://") {
        return Err(anyhow::anyhow!("Each provider needs a name and an http(s) address.").into());
    }
    p.url = p.url.trim_end_matches('/').to_owned();
    if p.key.is_empty() {
        p.key = app.db.get::<Vec<Provider>>("ai_providers").into_iter().find(|o| o.name == p.name && o.url == p.url).map(|o| o.key).unwrap_or_default();
    }
    let r = p.sign(app.http.get(format!("{}/models", p.url))).timeout(std::time::Duration::from_secs(20)).send().await.map_err(|e| anyhow::anyhow!("The provider does not answer: {}", e.without_url()))?;
    if !r.status().is_success() {
        return Err(anyhow::anyhow!("The provider refused (HTTP {}). Check the address and the key.", r.status().as_u16()).into());
    }
    let v: Value = r.json().await.unwrap_or_default();
    let mut m: Vec<&str> = v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
    m.sort_unstable();
    Ok(Json(json!(m)))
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
async fn openai(State(app): S, Path(path): Path<String>, req: axum::extract::Request) -> Result<Response, E> {
    use axum::extract::FromRequest;
    if !matches!(crate::auth::token(&app, req.headers()), Some((_, w)) if w.rights.level("ai") >= crate::rights::SEE) {
        return Err(E(StatusCode::UNAUTHORIZED, "Give an access token with the ai scope.".into()));
    }
    let read = req.method() == axum::http::Method::GET;
    let refused = |e: String| E(StatusCode::BAD_REQUEST, e);
    match (read, path.as_str()) {
        (true, "audio/wake") => Ok(crate::offload::wake_for_others(axum::extract::ws::WebSocketUpgrade::from_request(req, &app).await.map_err(|e| refused(e.to_string()))?).await),
        (false, "audio/transcriptions") => crate::offload::transcriptions(axum::extract::Multipart::from_request(req, &app).await.map_err(|e| refused(e.to_string()))?).await,
        (false, "audio/speech") => crate::offload::speech(Bytes::from_request(req, &app).await.map_err(|e| refused(e.to_string()))?).await,
        (false, "vision/detect") => Ok(axum::response::IntoResponse::into_response(crate::offload::look(&app, Bytes::from_request(req, &app).await.map_err(|e| refused(e.to_string()))?).await?)),
        // Without a language model this server still offers its speech and object detection.
        (true, "models") => match app.http.get(format!("{LOCAL}/v1/models")).send().await {
            Ok(r) if r.status().is_success() => pass(r),
            _ => Ok(axum::response::IntoResponse::into_response(Json(json!({ "object": "list", "data": [] })))),
        },
        (_, "chat/completions" | "completions" | "embeddings") => {
            let to = format!("{LOCAL}/v1/{path}");
            let body = Bytes::from_request(req, &app).await.map_err(|e| refused(e.to_string()))?;
            pass(app.http.post(to).header("content-type", "application/json").body(body).send().await.map_err(|_| E(StatusCode::BAD_GATEWAY, "The local model is not running.".into()))?)
        }
        _ => Err(crate::offload::unknown()),
    }
}
/// Find objects in a picture, where the owner chose.
async fn vision(State(app): S, body: Bytes) -> R {
    crate::offload::detect(&app, body).await.map(Json).map_err(|e| E(StatusCode::BAD_GATEWAY, format!("{e:#}")))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/ai", get(status))
        .route("/ai/models", post(download))
        .route("/ai/models/{file}", delete(delete_model))
        .route("/ai/providers", put(providers))
        .route("/ai/providers/models", post(offers))
        .route("/ai/chat", post(chat))
        .route("/ai/vision", post(vision).layer(axum::extract::DefaultBodyLimit::max(20 << 20)))
}
pub fn public_routes() -> Router<Arc<App>> {
    Router::new().route("/v1/{*path}", get(openai).post(openai)).layer(axum::extract::DefaultBodyLimit::max(32 << 20))
}
