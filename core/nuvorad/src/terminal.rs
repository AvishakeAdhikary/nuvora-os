//! Web terminal. Off until the owner turns it on, and every session asks for the password.
use crate::auth::Who;
use crate::{App, E, R, S, ok};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json, Router, routing::*};
use common::proto::Request;
use serde::Deserialize;
use serde_json::json;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

static TICKETS: Mutex<Vec<(String, Instant, Who)>> = Mutex::new(vec![]);

#[derive(Deserialize)]
struct Open {
    password: String,
    enable: Option<bool>,
}
async fn state(State(app): S) -> R {
    Ok(Json(json!({ "enabled": app.db.get::<bool>("terminal") })))
}
async fn open(State(app): S, Extension(w): Extension<Option<Who>>, Extension(ip): Extension<IpAddr>, Json(b): Json<Open>) -> R {
    let w = w.ok_or(E(StatusCode::UNAUTHORIZED, "Sign in first.".into()))?;
    crate::auth::confirm(&app, &w, ip, b.password).await?;
    if let Some(on) = b.enable {
        app.db.set("terminal", &on)?;
        return ok();
    }
    if !app.db.get::<bool>("terminal") {
        return Err(E(StatusCode::FORBIDDEN, "The terminal is turned off.".into()));
    }
    let t = crate::auth::random_token();
    let mut v = TICKETS.lock().unwrap();
    v.retain(|(_, at, _)| at.elapsed() < Duration::from_secs(30));
    v.push((t.clone(), Instant::now(), w));
    Ok(Json(json!({ "ticket": t })))
}
#[derive(Deserialize)]
struct Q {
    ticket: String,
    cols: u16,
    rows: u16,
}
async fn socket(State(app): S, Query(q): Query<Q>, ws: WebSocketUpgrade) -> Result<Response, E> {
    let w = {
        let mut v = TICKETS.lock().unwrap();
        let i = v.iter().position(|(t, at, _)| *t == q.ticket && at.elapsed() < Duration::from_secs(30));
        v.remove(i.ok_or(E(StatusCode::FORBIDDEN, "Open the terminal again.".into()))?).2
    };
    Ok(ws.on_upgrade(move |s| async move {
        tokio::select! {
            r = run(s, q.cols, q.rows) => if let Err(e) = r { eprintln!("terminal: {e:#}") },
            // Signed out, or no longer allowed.
            _ = crate::auth::until_changed(app, w) => {}
        }
    }))
}
fn frame(kind: u8, d: &[u8]) -> Vec<u8> {
    [&[kind], &(d.len() as u16).to_be_bytes()[..], d].concat()
}
async fn run(mut ws: WebSocket, cols: u16, rows: u16) -> anyhow::Result<()> {
    let s = tokio::net::UnixStream::connect(common::helper_socket()).await?;
    let (r, mut w) = s.into_split();
    let mut r = BufReader::new(r);
    w.write_all(format!("{}\n", serde_json::to_string(&Request::Terminal { cols, rows })?).as_bytes()).await?;
    let mut line = String::new();
    r.read_line(&mut line).await?;
    let mut buf = vec![0u8; 8192];
    loop {
        tokio::select! {
            n = r.read(&mut buf) => match n? {
                0 => break,
                n => ws.send(Message::Binary(buf[..n].to_vec().into())).await?,
            },
            m = ws.recv() => match m {
                Some(Ok(Message::Binary(d))) => for c in d.chunks(32768) { w.write_all(&frame(0, c)).await? },
                // "cols,rows"
                Some(Ok(Message::Text(t))) => if let Some((c, r)) = t.split_once(',').and_then(|(c, r)| Some((c.parse::<u16>().ok()?, r.parse::<u16>().ok()?))) {
                    w.write_all(&frame(1, &[c.to_be_bytes(), r.to_be_bytes()].concat())).await?;
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => break,
            },
        }
    }
    let _ = ws.send(Message::Close(None)).await;
    Ok(())
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/terminal", get(state).post(open)).route("/terminal/socket", any(socket))
}
