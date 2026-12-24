//! Sound, Bluetooth speakers, and Home Assistant with its voice assistant.
use crate::{App, R, S, helper, ok};
use axum::extract::State;
use axum::{Json, Router, routing::*};
use common::proto::{AudioAction, Request, installed};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

async fn status() -> R {
    Ok(Json(helper(Request::AudioStatus).await?))
}
/// Slow steps run as a job, so that the dashboard can show how far they are.
async fn act(State(app): S, Json(action): Json<AudioAction>) -> R {
    let title = match &action {
        AudioAction::Power { on: true } => "Turn sound on",
        AudioAction::Power { on: false } => "Turn sound off",
        AudioAction::Scan => "Look for speakers",
        AudioAction::Pair { .. } => "Pair a speaker",
        AudioAction::Connect { .. } => "Connect a speaker",
        AudioAction::Test { .. } => "Play a test sound",
        _ => {
            helper(Request::Audio { action }).await?;
            return ok();
        }
    };
    let subject = if matches!(action, AudioAction::Test { .. }) { "sound-test" } else { "sound" };
    if app.jobs.busy(subject) {
        return Err(anyhow::anyhow!("Wait until the last step is done.").into());
    }
    Ok(Json(json!({ "job": app.helper_job(title, subject, Request::Audio { action }) })))
}

/// Versions, health and apps of Home Assistant, and how the voice assistant is set up.
async fn home() -> R {
    let on = |id: &str| installed(id).is_some_and(|i| i.enabled);
    let hass = if on("homeassistant") { Some(helper(Request::HomeStatus).await) } else { None };
    Ok(Json(json!({
        "homeassistant": installed("homeassistant").is_some(), "voice": installed("voice").is_some(),
        "status": hass.as_ref().and_then(|h| h.as_ref().ok()), "error": hass.as_ref().and_then(|h| h.as_ref().err()).map(|e| format!("{e:#}")),
    })))
}
async fn link(State(app): S) -> R {
    Ok(Json(json!({ "job": app.helper_job("Connect the voice assistant", "voice-link", Request::VoiceLink) })))
}
#[derive(Deserialize)]
struct Say {
    text: String,
}
async fn announce(State(app): S, Json(b): Json<Say>) -> R {
    let text = b.text.trim().to_owned();
    if text.is_empty() || text.len() > 1000 {
        return Err(anyhow::anyhow!("Give a text of up to 1000 characters.").into());
    }
    Ok(Json(json!({ "job": app.helper_job("Speak", "announce", Request::Announce { text }) })))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/audio", get(status).post(act))
        .route("/homeassistant", get(home))
        .route("/voice/link", post(link))
        .route("/voice/announce", post(announce))
}
