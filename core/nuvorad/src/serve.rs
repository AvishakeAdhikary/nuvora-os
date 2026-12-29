//! Accepts connections. One address gets a limited share of them, and a request has to arrive in
//! time: otherwise a single device could hold every connection without knowing a password.
use anyhow::Result;
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

/// A browser opens up to six connections per page and one or two live channels.
const EACH: usize = 64;
/// Below the number of files that the service may have open (`LimitNOFILE`).
const ALL: usize = 2048;

/// Open connections by address.
#[derive(Default)]
pub struct Open(Mutex<(usize, HashMap<IpAddr, usize>)>);
/// Counts as one open connection until it is dropped.
pub struct Slot(Arc<Open>, Option<IpAddr>);

impl Open {
    /// `None` when this address has its share. Programs on this machine, such as a proxy or a
    /// tunnel, speak for many people and are not limited.
    pub fn enter(self: &Arc<Self>, ip: IpAddr) -> Option<Slot> {
        let ip = ip.to_canonical();
        if ip.is_loopback() {
            return Some(Slot(self.clone(), None));
        }
        let mut o = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let n = o.1.get(&ip).copied().unwrap_or(0);
        if n >= EACH || o.0 >= ALL {
            return None;
        }
        o.0 += 1;
        o.1.insert(ip, n + 1);
        Some(Slot(self.clone(), Some(ip)))
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let Some(ip) = self.1 else { return };
        let mut o = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        o.0 -= 1;
        match o.1.get_mut(&ip) {
            Some(n) if *n > 1 => *n -= 1,
            _ => {
                o.1.remove(&ip);
            }
        }
    }
}

/// Marks requests that came in over TLS.
#[derive(Clone, Copy)]
pub struct Encrypted;

pub async fn talk(io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, app: Router, peer: SocketAddr, tls: bool, header_time: Duration) {
    let service = hyper::service::service_fn(move |mut r: hyper::Request<hyper::body::Incoming>| {
        r.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer));
        if tls {
            r.extensions_mut().insert(Encrypted);
        }
        app.clone().oneshot(r.map(Body::new))
    });
    let _ = hyper::server::conn::http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(header_time).serve_connection(TokioIo::new(io), service).with_upgrades().await;
}

pub async fn serve(l: tokio::net::TcpListener, tls: Option<TlsAcceptor>, open: Arc<Open>, app: Router, header_time: Duration) -> Result<()> {
    loop {
        let (stream, peer) = match l.accept().await {
            Ok(x) => x,
            Err(_) => {
                // Too many open files, or the other side left already.
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let Some(slot) = open.enter(peer.ip()) else { continue };
        let (app, tls) = (app.clone(), tls.clone());
        tokio::spawn(async move {
            let _slot = slot;
            match tls {
                None => talk(stream, app, peer, false, header_time).await,
                Some(t) => {
                    if let Ok(Ok(s)) = tokio::time::timeout(header_time, t.accept(stream)).await {
                        talk(s, app, peer, true, header_time).await;
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn one_address_cannot_take_every_connection() {
        let open = Arc::new(Open::default());
        let (bad, good): (IpAddr, IpAddr) = ("192.168.1.9".parse().unwrap(), "192.168.1.10".parse().unwrap());
        let mut held: Vec<_> = (0..EACH).map(|_| open.enter(bad).unwrap()).collect();
        assert!(open.enter(bad).is_none());
        // The same device through the IPv6 form of its address.
        assert!(open.enter("::ffff:192.168.1.9".parse().unwrap()).is_none());
        assert!(open.enter(good).is_some());
        assert!((0..EACH * 2).map(|_| open.enter("127.0.0.1".parse().unwrap())).all(|s| s.is_some()));
        held.pop();
        held.push(open.enter(bad).unwrap());
        drop(held);
        let o = open.0.lock().unwrap();
        assert_eq!((o.0, o.1.len()), (0, 0));
    }

    #[tokio::test]
    async fn a_request_that_never_finishes_is_dropped() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        let app = Router::new().route("/", axum::routing::get(|ConnectInfo(p): ConnectInfo<SocketAddr>| async move { p.ip().to_string() }));
        tokio::spawn(serve(l, None, Default::default(), app, Duration::from_millis(300)));
        let mut slow = tokio::net::TcpStream::connect(at).await.unwrap();
        slow.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n").await.unwrap();
        let mut good = tokio::net::TcpStream::connect(at).await.unwrap();
        good.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut b = String::new();
        good.read_to_string(&mut b).await.unwrap();
        assert!(b.starts_with("HTTP/1.1 200") && b.ends_with("127.0.0.1"), "{b}");
        let mut b = vec![];
        tokio::time::timeout(Duration::from_secs(5), slow.read_to_end(&mut b)).await.expect("still open").ok();
        assert!(!b.starts_with(b"HTTP/1.1 200"));
    }
}
