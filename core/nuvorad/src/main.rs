//! NuvoraOS API and dashboard. Runs without privileges; anything that needs root goes to
//! `nuvora-helper` as one of the requests in `common::proto`.
mod agent;
mod ai;
mod apps;
mod auth;
mod cluster;
mod db;
mod devices;
mod files;
mod gate;
mod guard;
mod jobs;
mod llm;
mod logs;
mod mail;
mod mailserver;
mod mcp;
mod metrics;
mod nettools;
mod network;
mod offload;
mod own;
mod platform;
mod rights;
mod routines;
mod second;
mod serve;
mod people;
mod share;
mod sound;
mod system;
mod terminal;
mod tls;
mod watch;
mod web;
mod wire;

use anyhow::Result;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Json, Router, middleware, routing::get};
use common::proto;
use serde_json::{Value, json};
use std::os::fd::FromRawFd;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};

pub struct App {
    pub db: Arc<db::Db>,
    pub metrics: metrics::Metrics,
    pub jobs: jobs::Jobs,
    pub limits: auth::Limits,
    pub rooms: share::Rooms,
    pub http: reqwest::Client,
    pub agent: agent::Memory,
    pub away: offload::Notes,
    pub tls: tls::Tls,
    pub steps: second::Steps,
    /// Login names in the system, by number.
    pub people: people::Logins,
    /// Counts up when anybody's rights change, so that live connections end and start again.
    pub access: tokio::sync::watch::Sender<u64>,
}
impl App {
    pub fn access_changed(&self) {
        self.access.send_modify(|n| *n += 1);
    }
}
pub type S = axum::extract::State<Arc<App>>;

/// An error shown to the user as a plain message.
#[derive(Debug)]
pub struct E(pub StatusCode, pub String);
impl<T: Into<anyhow::Error>> From<T> for E {
    fn from(e: T) -> E {
        E(StatusCode::BAD_REQUEST, format!("{:#}", e.into()))
    }
}
impl IntoResponse for E {
    fn into_response(self) -> Response {
        // A few answers carry more than a text.
        let more = self.1.starts_with('{').then(|| serde_json::from_str::<Value>(&self.1).ok()).flatten().filter(|v| v["error"].is_string());
        (self.0, Json(more.unwrap_or_else(|| json!({ "error": self.1 })))).into_response()
    }
}
pub type R = Result<Json<Value>, E>;
pub fn ok() -> R {
    Ok(Json(json!({ "ok": true })))
}
pub fn not_found(what: &str) -> E {
    E(StatusCode::NOT_FOUND, format!("{what} was not found"))
}

/// Ask the helper and wait without blocking the server.
pub async fn helper(req: proto::Request) -> Result<Value> {
    tokio::task::spawn_blocking(move || proto::call(&req, |_, _| ())).await?
}
/// Run a program with fixed arguments and a time limit.
pub async fn command(program: &str, args: &[&str], seconds: u64) -> Result<std::process::Output> {
    let c = tokio::process::Command::new(program).args(args).env("LC_ALL", "C").kill_on_drop(true).stdin(std::process::Stdio::null()).output();
    Ok(tokio::time::timeout(std::time::Duration::from_secs(seconds), c).await.map_err(|_| anyhow::anyhow!("{program} took too long"))??)
}

async fn headers(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    let set = |h: &mut axum::http::HeaderMap, k, v| {
        if !h.contains_key(&k) {
            h.insert(k, HeaderValue::from_static(v));
        }
    };
    set(h, header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'");
    set(h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(h, header::REFERRER_POLICY, "no-referrer");
    set(h, header::X_FRAME_OPTIONS, "DENY");
    set(h, header::HeaderName::from_static("cross-origin-opener-policy"), "same-origin");
    set(h, header::HeaderName::from_static("cross-origin-resource-policy"), "same-origin");
    set(h, header::HeaderName::from_static("permissions-policy"), "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=()");
    r
}

/// Whether nobody on the way can read along: TLS here, or in a proxy on this machine.
pub fn encrypted(req: &Request) -> bool {
    let near = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().is_some_and(|p| p.0.ip().to_canonical().is_loopback());
    req.extensions().get::<serve::Encrypted>().is_some() || near && req.headers().get("x-forwarded-proto").is_some_and(|p| p == "https")
}
/// Without encryption there is no sign-in. What is left is the way to HTTPS, and the guests of a
/// direct share, who have no account. Programs on this machine speak to it directly.
async fn plain(axum::extract::State(app): S, mut req: Request, next: Next) -> Response {
    let near = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().is_some_and(|p| p.0.ip().to_canonical().is_loopback());
    let direct = near && !req.headers().contains_key("x-forwarded-for");
    req.headers_mut().remove(auth::NEAR);
    if direct {
        req.headers_mut().insert(auth::NEAR, HeaderValue::from_static("1"));
    }
    let path = req.uri().path();
    let closed = path.starts_with("/api/") && path != "/api/health" && !path.starts_with("/api/share/join/") || ["/v1/", "/mcp", "/hook/"].iter().any(|p| path.starts_with(p));
    if !closed || direct || encrypted(&req) {
        return next.run(req).await;
    }
    // Some programs cannot be told to trust a certificate. An owner may let them in with a token.
    if (auth::bearer(req.headers()).is_some() || path.starts_with("/hook/")) && app.db.get::<bool>("plain_programs") {
        return next.run(req).await;
    }
    (StatusCode::FORBIDDEN, Json(json!({ "error": "This address needs HTTPS.", "https": true }))).into_response()
}
/// Open to everybody. The fingerprint is for comparing by eye, for example with the text screen.
async fn health(axum::extract::State(app): S) -> Json<Value> {
    Json(json!({ "ok": true, "version": common::release("NUVORA_VERSION"), "authority": app.tls.fingerprint() }))
}
async fn certificate(axum::extract::State(app): S) -> Response {
    ([(header::CONTENT_TYPE, "application/x-x509-ca-cert"), (header::CONTENT_DISPOSITION, "attachment; filename=\"nuvora-ca.crt\""), (header::CACHE_CONTROL, "no-store")], app.tls.authority()).into_response()
}

/// Caddy cannot use port 80, so send requests for its host names to HTTPS from here.
async fn sites(req: Request, next: Next) -> Response {
    let via_proxy = req.headers().contains_key("x-forwarded-for");
    if let (false, Some(host)) = (via_proxy, req.headers().get(header::HOST).and_then(|h| h.to_str().ok())) {
        if let Some(name) = host.split(':').next().filter(|h| h.contains('.') && platform::https_host(h)) {
            return Redirect::temporary(&format!("https://{name}{}", req.uri())).into_response();
        }
    }
    next.run(req).await
}

pub fn router(app: Arc<App>) -> Router {
    let web = common::share_dir().join("dashboard");
    let api = Router::new()
        .route("/health", get(health))
        .merge(auth::routes())
        .merge(second::routes())
        .merge(system::routes())
        .merge(apps::routes())
        .merge(files::routes())
        .merge(people::routes())
        .merge(logs::routes())
        .merge(network::routes())
        .merge(nettools::routes())
        .merge(platform::routes())
        .merge(ai::routes())
        .merge(agent::routes())
        .merge(offload::routes())
        .merge(own::routes())
        .merge(devices::routes())
        .merge(routines::routes())
        .merge(share::routes())
        .merge(sound::routes())
        .merge(mail::routes())
        .merge(mailserver::routes())
        .merge(cluster::routes())
        .merge(watch::routes())
        .merge(terminal::routes())
        .merge(jobs::routes())
        .fallback(|| async { not_found("that API address") })
        .layer(middleware::from_fn_with_state(app.clone(), auth::gate));
    Router::new()
        .nest("/api", api)
        .merge(mcp::routes())
        .merge(ai::public_routes())
        .merge(platform::public_routes())
        .route("/nuvora-ca.crt", get(certificate))
        .fallback_service(ServeDir::new(&web).precompressed_gzip().fallback(ServeFile::new(web.join("index.html"))))
        .layer(middleware::from_fn_with_state(app.clone(), plain))
        .layer(middleware::from_fn(headers))
        .layer(middleware::from_fn(sites))
        .with_state(app)
}

pub fn build(db: db::Db) -> Result<Arc<App>> {
    Ok(Arc::new(App {
        db: Arc::new(db),
        metrics: Default::default(),
        jobs: Default::default(),
        limits: Default::default(),
        rooms: Default::default(),
        agent: Default::default(),
        away: Default::default(),
        tls: Default::default(),
        steps: Default::default(),
        people: Default::default(),
        access: Default::default(),
        http: reqwest::Client::builder().user_agent("NuvoraOS").connect_timeout(std::time::Duration::from_secs(10)).build()?,
    }))
}

/// The plain port, the one with TLS, the one for pages of apps, and two for this machine only: the assistant, and
/// speech that is recognised elsewhere. systemd holds them all from the first moment on, so that no app can take one.
fn listeners() -> Result<[std::net::TcpListener; 5]> {
    // Sockets passed by systemd (sd_listen_fds protocol), in the order of the unit file.
    if std::env::var("LISTEN_PID").ok().and_then(|p| p.parse().ok()) == Some(std::process::id()) {
        if std::env::var("LISTEN_FDS").ok().as_deref() != Some("5") {
            anyhow::bail!("nuvorad.socket passed another number of sockets than expected");
        }
        return Ok([3, 4, 5, 6, 7].map(|n| unsafe { std::net::TcpListener::from_raw_fd(n) }));
    }
    let at = |name: &str, usual: String| std::net::TcpListener::bind(std::env::var(name).unwrap_or(usual));
    let near = |port: u16| format!("127.0.0.1:{port}");
    Ok([at("NUVORA_LISTEN", near(8700))?, at("NUVORA_LISTEN_TLS", near(8743))?, at("NUVORA_LISTEN_APPS", near(8744))?, at("NUVORA_LISTEN_AGENT", near(agent::PORT))?, at("NUVORA_LISTEN_SPEECH", near(offload::PORT))?])
}

fn main() -> Result<()> {
    common::return_memory();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4))).enable_all().build()?;
    let r = rt.block_on(run());
    // Work in the helper goes on without us. Waiting for it here would block a restart.
    rt.shutdown_background();
    r
}
async fn run() -> Result<()> {
    let dir = common::state_dir().join("state");
    std::fs::create_dir_all(&dir)?;
    let db = db::Db::open(&dir.join("nuvora.db"))?;
    if auth::take_key() {
        db.seal_old()?;
    }
    let app = build(db)?;
    app.db.keep();
    // Before anybody can start a new one.
    let before = app.jobs.remember(dir.join("running.json"));
    tokio::spawn(jobs::interrupted(app.clone(), before));
    tokio::spawn(metrics::sampler(app.clone()));
    tokio::spawn(jobs::scheduler(app.clone()));
    tokio::spawn(watch::run(app.clone()));
    tokio::spawn(system::share(app.clone()));
    tokio::spawn(people::keep(app.clone()));
    tokio::spawn(guard::keep(app.clone()));
    tls::refresh(&app, db::now())?;
    tokio::spawn(tls::keep(app.clone()));
    let [plain, secure, apps, home, speech] = listeners()?.map(|l| l.set_nonblocking(true).and_then(|_| tokio::net::TcpListener::from_std(l)));
    tokio::spawn(agent::listen(app.clone(), home?));
    tokio::spawn(offload::listen(app.clone(), speech?));
    let acceptor = tokio_rustls::TlsAcceptor::from(tls::config(app.tls.shown.clone())?);
    let me = app.clone();
    let (open, pages, wait) = (Arc::<serve::Open>::default(), router(app), std::time::Duration::from_secs(30));
    let gate = gate::serve(apps?, acceptor.clone(), open.clone(), me, wait);
    common::notify_ready();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    // Open event streams would hold a graceful stop forever, so stop as soon as we are asked to.
    tokio::select! {
        r = serve::serve(plain?, None, open.clone(), pages.clone(), wait) => r?,
        r = serve::serve(secure?, Some(acceptor), open, pages, wait) => r?,
        r = gate => r?,
        _ = term.recv() => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
