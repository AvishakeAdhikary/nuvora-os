//! Unread mail for routines: a small, read-only IMAP client. It never marks, moves or deletes anything.
use crate::{App, R, S, ok};
use anyhow::{Context, Result, bail};
use axum::extract::State;
use axum::{Json, Router, routing::*};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Account {
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}
trait Wire: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Wire for T {}
struct Imap {
    s: BufReader<Box<dyn Wire>>,
    n: u32,
}
impl Imap {
    async fn open(a: &Account) -> Result<Imap> {
        let tcp = tokio::net::TcpStream::connect((a.host.as_str(), a.port)).await.context("the mail server does not answer")?;
        let near = match tcp.peer_addr()?.ip() {
            std::net::IpAddr::V4(i) => i.is_loopback() || i.is_private(),
            std::net::IpAddr::V6(i) => i.is_loopback(),
        };
        let s: Box<dyn Wire> = if a.port == 143 || a.port == 1143 {
            // Passwords only travel without encryption inside the own network.
            if !near {
                bail!("use port 993 for mail servers on the internet");
            }
            Box::new(tcp)
        } else {
            let roots = tokio_rustls::rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            // The same small crypto library that the rest of the program already uses.
            #[allow(deprecated)]
            let crypto = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
            let c = tokio_rustls::rustls::ClientConfig::builder_with_provider(crypto).with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
            Box::new(tokio_rustls::TlsConnector::from(Arc::new(c)).connect(a.host.clone().try_into()?, tcp).await.context("no secure connection to the mail server")?)
        };
        let mut i = Imap { s: BufReader::new(s), n: 0 };
        i.line().await?;
        Ok(i)
    }
    /// One line. A `{n}` at its end announces n raw bytes, which are kept as part of the text.
    async fn line(&mut self) -> Result<String> {
        let mut all = vec![];
        loop {
            let mut l = vec![];
            if (&mut self.s).take(64 << 10).read_until(b'\n', &mut l).await? == 0 {
                bail!("the mail server closed the connection");
            }
            let n = std::str::from_utf8(&l).ok().and_then(|t| t.trim_end().strip_suffix('}')?.rsplit_once('{')?.1.parse::<usize>().ok());
            all.extend(l);
            let Some(n) = n else { return Ok(String::from_utf8_lossy(&all).into_owned()) };
            if n > 64 << 10 || all.len() > 256 << 10 {
                bail!("the mail server sent too much");
            }
            let mut b = vec![0; n];
            self.s.read_exact(&mut b).await?;
            all.extend(b);
        }
    }
    async fn ask(&mut self, cmd: &str) -> Result<Vec<String>> {
        self.n += 1;
        let tag = format!("n{} ", self.n);
        self.s.get_mut().write_all(format!("{tag}{cmd}\r\n").as_bytes()).await?;
        self.s.get_mut().flush().await?;
        let mut out = vec![];
        loop {
            let l = self.line().await?;
            if let Some(end) = l.strip_prefix(&tag) {
                if !end.starts_with("OK") {
                    // Never repeat the command: it can hold the password.
                    bail!("the mail server refused: {}", end.trim());
                }
                return Ok(out);
            }
            if out.len() < 500 {
                out.push(l);
            }
        }
    }
}
fn quote(s: &str) -> Result<String> {
    if s.chars().any(char::is_control) {
        bail!("control characters are not allowed");
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}
fn base64(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}
/// `=?utf-8?B?…?=` and `=?utf-8?Q?…?=` inside a header. Other character sets lose their special letters.
fn decode(h: &str) -> String {
    let mut out = String::new();
    let mut rest = h;
    while let Some(i) = rest.find("=?") {
        let Some((word, after)) = (|| {
            let mut p = rest[i + 2..].splitn(3, '?');
            let (set, kind, tail) = (p.next()?, p.next()?, p.next()?);
            let end = tail.find("?=")?;
            let b = match kind {
                "B" | "b" => base64(&tail[..end]),
                "Q" | "q" => {
                    let t = tail[..end].as_bytes();
                    let (mut o, mut k) = (vec![], 0);
                    while k < t.len() {
                        match t[k] {
                            b'_' => o.push(b' '),
                            b'=' if k + 2 < t.len() => {
                                o.push(u8::from_str_radix(std::str::from_utf8(&t[k + 1..k + 3]).ok()?, 16).ok()?);
                                k += 2;
                            }
                            c => o.push(c),
                        }
                        k += 1;
                    }
                    o
                }
                _ => return None,
            };
            let text = if set.to_lowercase().starts_with("iso-8859-1") { b.iter().map(|c| *c as char).collect() } else { String::from_utf8_lossy(&b).into_owned() };
            Some((text, &tail[end + 2..]))
        })() else {
            break;
        };
        // White space between two encoded words does not count.
        if !(rest[..i].trim().is_empty() && !out.is_empty()) {
            out += &rest[..i];
        }
        out += &word;
        rest = after;
    }
    (out + rest).split_whitespace().collect::<Vec<_>>().join(" ")
}
fn header(block: &str, name: &str) -> String {
    let mut v = String::new();
    let mut on = false;
    for l in block.lines() {
        if l.starts_with([' ', '\t']) && on {
            v += l;
        } else {
            on = l.get(..name.len()).is_some_and(|x| x.eq_ignore_ascii_case(name)) && l[name.len()..].starts_with(':');
            if on {
                v = l[name.len() + 1..].to_owned();
            }
        }
    }
    decode(&v).chars().take(160).collect()
}
/// Sender and subject of the newest unread messages.
pub async fn unread(a: &Account, max: usize) -> Result<Vec<String>> {
    let work = async {
        let mut i = Imap::open(a).await?;
        i.ask(&format!("LOGIN {} {}", quote(&a.user)?, quote(&a.password)?)).await?;
        i.ask("EXAMINE INBOX").await?;
        let found = i.ask("UID SEARCH UNSEEN").await?;
        let mut ids: Vec<u32> = found.iter().filter_map(|l| l.strip_prefix("* SEARCH")).flat_map(|l| l.split_whitespace().filter_map(|x| x.parse().ok()).collect::<Vec<_>>()).collect();
        ids.sort_unstable();
        let last: Vec<String> = ids.iter().rev().take(max).map(u32::to_string).collect();
        let mut out = vec![];
        if !last.is_empty() {
            for m in i.ask(&format!("UID FETCH {} (BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])", last.join(","))).await?.iter().rev().filter(|m| m.contains("FETCH")) {
                let from = header(m, "From");
                let from = from.split('<').next().map(|f| f.trim().trim_matches('"')).filter(|f| !f.is_empty()).unwrap_or(&from).to_owned();
                out.push(format!("{from}: {}", header(m, "Subject")));
            }
        }
        let _ = i.ask("LOGOUT").await;
        if ids.len() > max {
            out.push(format!("and {} more", ids.len() - max));
        }
        Ok(out)
    };
    tokio::time::timeout(Duration::from_secs(30), work).await.context("the mail server took too long")?
}

async fn show(State(app): S) -> R {
    let a: Account = app.db.get("mail_account");
    Ok(Json(json!({ "host": a.host, "port": a.port, "user": a.user, "password_set": !a.password.is_empty() })))
}
async fn set(State(app): S, Json(mut a): Json<Account>) -> R {
    if a.host.is_empty() {
        app.db.set("mail_account", &Account::default())?;
        return ok();
    }
    let old: Account = app.db.get("mail_account");
    // A stored password only goes to the server it was typed for.
    if a.password.is_empty() && a.host == old.host && a.user == old.user {
        a.password = old.password;
    }
    if a.port == 0 {
        a.port = 993;
    }
    let n = unread(&a, 5).await?;
    app.db.set("mail_account", &a)?;
    Ok(Json(json!({ "ok": true, "unread": n })))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/mail-account", get(show).put(set))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headers_are_decoded() {
        assert_eq!(decode("=?UTF-8?B?R3LDvMOfZQ==?= =?utf-8?Q?_aus_K=C3=B6ln?= ok"), "Grüße aus Köln ok");
        assert_eq!(decode("plain =? text"), "plain =? text");
        let m = "* 1 FETCH (UID 5 BODY[HEADER.FIELDS (FROM SUBJECT)] {60}\r\nFrom: \"Ann\" <a@x.y>\r\nSubject: A long\r\n subject\r\n\r\n)";
        assert_eq!((header(m, "From").as_str(), header(m, "subject").as_str()), ("\"Ann\" <a@x.y>", "A long subject"));
        assert!(quote("a\r\nb").is_err());
    }
    #[tokio::test]
    async fn reads_unread_mail_without_changing_it() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:1143").await.unwrap();
        let server = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let mut s = BufReader::new(s);
            s.get_mut().write_all(b"* OK hi\r\n").await.unwrap();
            let mut seen = String::new();
            loop {
                let mut c = String::new();
                if s.read_line(&mut c).await.unwrap() == 0 {
                    return seen;
                }
                let tag = c.split(' ').next().unwrap().to_owned();
                let body = if c.contains("SEARCH") { "* SEARCH 7 9\r\n" } else if c.contains("FETCH") { "* 1 FETCH (UID 7 X {30}\r\nFrom: Bob <b@x>\r\nSubject: Hi\r\n)\r\n" } else { "" };
                seen += &c;
                s.get_mut().write_all(format!("{body}{tag} OK\r\n").as_bytes()).await.unwrap();
            }
        });
        let a = Account { host: "127.0.0.1".into(), port: 1143, user: "u".into(), password: "p\"w".into() };
        assert_eq!(unread(&a, 5).await.unwrap(), ["Bob: Hi"]);
        let seen = server.await.unwrap();
        assert!(seen.contains("LOGIN \"u\" \"p\\\"w\"") && seen.contains("EXAMINE") && seen.contains("BODY.PEEK") && !seen.contains("SELECT"));
    }
}
