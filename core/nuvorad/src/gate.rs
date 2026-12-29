//! The dashboard's sign-in in front of app pages. The firewall sends the port of such an app here.
//! Whoever is signed in and allowed is passed on to the app; the session itself never gets there.
use crate::auth::{self, Who};
use crate::rights::{DO, SEE};
use crate::{App, serve};
use anyhow::Result;
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use common::manifest::{App as Manifest, Installed};
use hyper_util::rt::TokioIo;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};

/// How much somebody has to be allowed to do with an app to open its page. 0: the page has no gate.
pub fn level(m: &Manifest, i: &Installed) -> u8 {
    if m.port.is_none() || m.local {
        return 0;
    }
    match i.gate.as_deref().unwrap_or(&m.gate) {
        "see" => SEE,
        "change" => DO,
        _ => 0,
    }
}
#[derive(Clone)]
struct Behind {
    id: String,
    name: String,
    port: u16,
    level: u8,
}
type Known = (Instant, HashMap<u16, Behind>);
fn behind(port: u16) -> Option<Behind> {
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut k = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if k.as_ref().is_none_or(|k| k.0.elapsed() > Duration::from_secs(3)) {
        let all = crate::apps::installed_ids().into_iter().filter_map(|id| {
            let (m, i) = crate::apps::current(&id).ok()?;
            let level = level(&m, &i);
            let port = m.port.filter(|_| level > 0)?;
            Some((port, Behind { id, name: m.name, port, level }))
        });
        *k = Some((Instant::now(), all.collect()));
    }
    k.as_ref().and_then(|k| k.1.get(&port).cloned())
}
/// The port that was asked for before the firewall changed it.
fn asked(s: &TcpStream) -> Option<u16> {
    let v6 = s.local_addr().ok()?.is_ipv6() && !s.local_addr().ok()?.ip().to_canonical().is_ipv4();
    // The kernel fills in a `sockaddr_in` or `sockaddr_in6`. The port is at the same place in both.
    let mut a = [0u8; 28];
    let mut n = a.len() as libc::socklen_t;
    const SO_ORIGINAL_DST: i32 = 80;
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), if v6 { libc::IPPROTO_IPV6 } else { libc::IPPROTO_IP }, SO_ORIGINAL_DST, a.as_mut_ptr().cast(), &mut n) };
    (r == 0).then(|| u16::from_be_bytes([a[2], a[3]]))
}

pub async fn serve(l: TcpListener, tls: tokio_rustls::TlsAcceptor, open: Arc<serve::Open>, app: Arc<App>, wait: Duration) -> Result<()> {
    loop {
        let Ok((stream, peer)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let (Some(slot), Some(b)) = (open.enter(peer.ip()), asked(&stream).and_then(behind)) else { continue };
        let _ = stream.set_nodelay(true);
        let (pages, tls) = (Router::new().fallback(pass).with_state((app.clone(), b)), tls.clone());
        tokio::spawn(async move {
            let _slot = slot;
            let mut first = [0u8; 1];
            if !matches!(tokio::time::timeout(wait, stream.peek(&mut first)).await, Ok(Ok(1))) {
                return;
            }
            if first[0] != 0x16 {
                return serve::talk(stream, pages, peer, false, wait).await;
            }
            if let Ok(Ok(s)) = tokio::time::timeout(wait, tls.accept(stream)).await {
                serve::talk(s, pages, peer, true, wait).await;
            }
        });
    }
}

fn page(code: StatusCode, text: &str) -> Response {
    (code, [(header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'")], axum::response::Html(format!("<!doctype html><html lang=\"en\"><meta name=\"viewport\" content=\"width=device-width\"><title>NuvoraOS</title><body style=\"font:1.1rem system-ui;max-width:32rem;margin:20vh auto;padding:0 1rem;background:#0a0707;color:#f1eeee\"><p>{text}</p>"))).into_response()
}
/// Without the port.
fn host(h: &HeaderMap) -> Option<&str> {
    let h = h.get(header::HOST)?.to_str().ok()?;
    let good = !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b));
    let name = if h.ends_with(']') { h } else { h.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(h, |x| x.0) };
    good.then_some(name)
}
async fn pass(State((app, b)): State<(Arc<App>, Behind)>, ConnectInfo(peer): ConnectInfo<SocketAddr>, mut req: Request) -> Response {
    let look = matches!(*req.method(), Method::GET | Method::HEAD);
    let Some(name) = host(req.headers()).map(str::to_owned) else { return page(StatusCode::BAD_REQUEST, "This request names no server.") };
    if req.extensions().get::<serve::Encrypted>().is_none() {
        // The session is only sent over HTTPS.
        return if look { Redirect::permanent(&format!("https://{name}:{}{}", b.port, req.uri().path_and_query().map_or("/", |p| p.as_str()))).into_response() } else { page(StatusCode::FORBIDDEN, "This address needs HTTPS.") };
    }
    req.headers_mut().remove(auth::NEAR);
    let who = auth::who(&app, req.headers()).filter(|w| w.person() && !w.must_change && !w.must_second);
    let Some(w) = who else {
        let person = look && req.headers().get(header::ACCEPT).and_then(|a| a.to_str().ok()).is_some_and(|a| a.contains("text/html"));
        return if person { Redirect::temporary(&format!("https://{name}/open/{}", b.id)).into_response() } else { (StatusCode::UNAUTHORIZED, axum::Json(json!({ "error": "Sign in to NuvoraOS first." }))).into_response() };
    };
    if w.rights.app(&b.id) < b.level {
        return page(StatusCode::FORBIDDEN, &format!("Your account may not open {}. An owner can change that on the Users page of the dashboard.", b.name));
    }
    // Pages on other ports of this server count as the same site for the browser, so it sends the session with their requests.
    if (!look || req.headers().contains_key(header::UPGRADE)) && !auth::same_origin(req.headers()) {
        return page(StatusCode::FORBIDDEN, "This request came from another page.");
    }
    match forward(app, w, &b, &name, peer, req).await {
        Ok(r) => r,
        Err(_) => page(StatusCode::BAD_GATEWAY, &format!("{} does not answer. It may still be starting.", b.name)),
    }
}
/// Take out everything that names or proves who somebody is. Some apps believe such headers.
fn clean(h: &mut HeaderMap) {
    for n in ["forwarded", "x-forwarded-for", "x-forwarded-proto", "x-forwarded-host", "x-forwarded-user", "x-forwarded-server", "x-forwarded-port", "x-real-ip", "remote-user", "remote-groups", "remote-email", "remote-name", "x-webauth-user", "x-auth-request-user", "x-authentik-username", "keep-alive", "proxy-authorization", "proxy-connection", "te"] {
        h.remove(n);
    }
    let kept: Vec<String> = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|c| c.to_str().ok())
        .flat_map(|c| c.split(';'))
        .map(str::trim)
        .filter(|c| !c.is_empty() && !auth::ours(c.split('=').next().unwrap_or("").trim()))
        .map(str::to_owned)
        .collect();
    h.remove(header::COOKIE);
    if let Some(v) = (!kept.is_empty()).then(|| HeaderValue::from_str(&kept.join("; ")).ok()).flatten() {
        h.insert(header::COOKIE, v);
    }
}
/// An app cannot replace the dashboard's session, and its links stay on HTTPS.
fn clean_answer(h: &mut HeaderMap, name: &str, port: u16) {
    let set: Vec<HeaderValue> = h.get_all(header::SET_COOKIE).iter().filter(|v| !auth::ours(String::from_utf8_lossy(v.as_bytes()).split('=').next().unwrap_or("").trim())).cloned().collect();
    h.remove(header::SET_COOKIE);
    for v in set {
        h.append(header::SET_COOKIE, v);
    }
    h.remove(header::STRICT_TRANSPORT_SECURITY);
    let to = h.get(header::LOCATION).and_then(|l| l.to_str().ok()).and_then(|l| l.strip_prefix("http://")).filter(|l| l.strip_prefix(&format!("{name}:{port}")).is_some_and(|r| r.is_empty() || r.starts_with(['/', '?']))).map(|l| format!("https://{l}"));
    if let Some(v) = to.and_then(|t| HeaderValue::from_str(&t).ok()) {
        h.insert(header::LOCATION, v);
    }
}
async fn forward(app: Arc<App>, w: Who, b: &Behind, name: &str, peer: SocketAddr, mut req: Request) -> Result<Response> {
    let s = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(("127.0.0.1", b.port))).await??;
    s.set_nodelay(true)?;
    let (mut to, conn) = hyper::client::conn::http1::handshake(TokioIo::new(s)).await?;
    tokio::spawn(conn.with_upgrades());
    let live = req.headers().contains_key(header::UPGRADE);
    let here = hyper::upgrade::on(&mut req);
    let h = req.headers_mut();
    clean(h);
    if !live {
        h.remove(header::CONNECTION);
    }
    h.insert("x-forwarded-for", HeaderValue::from_str(&peer.ip().to_canonical().to_string())?);
    h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    if let Some(v) = h.get(header::HOST).cloned() {
        h.insert("x-forwarded-host", v);
    }
    let mut r = to.send_request(req).await?;
    if r.status() == StatusCode::SWITCHING_PROTOCOLS {
        let there = hyper::upgrade::on(&mut r);
        tokio::spawn(async move {
            let Ok((a, b)) = tokio::try_join!(here, there) else { return };
            let (mut a, mut b) = (TokioIo::new(a), TokioIo::new(b));
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut a, &mut b) => {}
                // Signed out, or no longer allowed.
                _ = auth::until_changed(app, w) => {}
            }
        });
    } else {
        r.headers_mut().remove(header::CONNECTION);
    }
    clean_answer(r.headers_mut(), name, b.port);
    Ok(r.map(Body::new).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn map(v: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, x) in v {
            h.append(*k, HeaderValue::from_str(x).unwrap());
        }
        h
    }
    #[test]
    fn the_session_never_reaches_an_app() {
        let mut h = map(&[("cookie", "a=1; __Host-nuvora=secret;b=2"), ("cookie", "nuvora=secret"), ("remote-user", "admin"), ("x-forwarded-for", "127.0.0.1"), ("authorization", "Basic eA==")]);
        clean(&mut h);
        assert_eq!(h.get_all("cookie").iter().collect::<Vec<_>>(), ["a=1; b=2"]);
        assert!(!format!("{h:?}").contains("secret") && !h.contains_key("remote-user") && !h.contains_key("x-forwarded-for") && h.contains_key("authorization"));
        let mut h = map(&[("cookie", "__Host-nuvora=secret")]);
        clean(&mut h);
        assert!(h.is_empty());
    }
    #[test]
    fn an_app_cannot_set_the_session() {
        let mut h = map(&[("set-cookie", "sid=1; Path=/"), ("set-cookie", "__Host-nuvora=evil; Secure; Path=/"), ("set-cookie", " nuvora =evil"), ("location", "http://nuvora.local:3000/login")]);
        clean_answer(&mut h, "nuvora.local", 3000);
        assert_eq!(h.get_all("set-cookie").iter().collect::<Vec<_>>(), ["sid=1; Path=/"]);
        assert_eq!(h["location"], "https://nuvora.local:3000/login");
        let mut h = map(&[("location", "http://nuvora.local:30001/x")]);
        clean_answer(&mut h, "nuvora.local", 3000);
        assert_eq!(h["location"], "http://nuvora.local:30001/x");
    }
    #[test]
    fn hosts() {
        for (h, want) in [("nuvora.local:3000", Some("nuvora.local")), ("192.168.1.5", Some("192.168.1.5")), ("[fd00::1]:3000", Some("[fd00::1]")), ("[fd00::1]", Some("[fd00::1]")), ("a/b", None), ("x\"y", None)] {
            assert_eq!(host(&map(&[("host", h)])), want, "{h}");
        }
    }
}
