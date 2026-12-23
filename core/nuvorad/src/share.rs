//! Direct share: two browsers exchange files over WebRTC. The server only passes on the
//! connection setup messages; files never touch it.
use crate::{App, E, R, S, not_found};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use axum::{Json, Router, routing::*};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

struct Room {
    made: Instant,
    people: u32,
    line: broadcast::Sender<(u32, Message)>,
}
#[derive(Default)]
pub struct Rooms(Mutex<HashMap<String, Room>>);
const LIFE: Duration = Duration::from_secs(15 * 60);

async fn create(State(app): S) -> R {
    let mut m = app.rooms.0.lock().unwrap();
    m.retain(|_, r| r.made.elapsed() < LIFE);
    if m.len() >= 20 {
        return Err(anyhow::anyhow!("Too many shares are open.").into());
    }
    let code = crate::auth::random_token()[..10].to_owned();
    m.insert(code.clone(), Room { made: Instant::now(), people: 0, line: broadcast::channel(64).0 });
    Ok(Json(json!({ "code": code, "minutes": 15 })))
}
async fn join(State(app): S, Path(code): Path<String>, ws: WebSocketUpgrade) -> Result<Response, E> {
    let (me, line) = {
        let mut m = app.rooms.0.lock().unwrap();
        let r = m.get_mut(&code).filter(|r| r.made.elapsed() < LIFE && r.people < 2).ok_or(not_found("That share"))?;
        r.people += 1;
        (r.people, r.line.clone())
    };
    let app = app.clone();
    Ok(ws.max_message_size(64 << 10).on_upgrade(move |s| async move {
        relay(s, me, line).await;
        // A share is used once. The second visitor leaving closes it.
        app.rooms.0.lock().unwrap().remove(&code);
    }))
}
async fn relay(mut s: WebSocket, me: u32, line: broadcast::Sender<(u32, Message)>) {
    let mut rx = line.subscribe();
    let _ = line.send((me, Message::Text(r#"{"kind":"joined"}"#.into())));
    let end = tokio::time::sleep(LIFE);
    tokio::pin!(end);
    loop {
        tokio::select! {
            _ = &mut end => return,
            m = s.recv() => match m {
                Some(Ok(m @ Message::Text(_))) => { let _ = line.send((me, m)); }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return,
            },
            m = rx.recv() => match m {
                Ok((from, m)) if from != me => if s.send(m).await.is_err() { return },
                Ok(_) => {}
                Err(_) => return,
            },
        }
    }
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/share", post(create)).route("/share/join/{code}", any(join))
}
