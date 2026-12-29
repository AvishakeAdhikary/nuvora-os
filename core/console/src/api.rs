//! The dashboard's own interface, used from this machine. The console has no rights of its own: what the signed-in
//! account may not do, it cannot do here either, and everything appears in the same log.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Default, Clone)]
pub struct Api {
    /// Only in memory, and gone after signing out.
    cookie: String,
}
pub fn address() -> String {
    std::env::var("NUVORA_API").unwrap_or_else(|_| "127.0.0.1:80".into())
}
impl Api {
    pub fn signed_in(&self) -> bool {
        !self.cookie.is_empty()
    }
    pub fn cookie(&self) -> &str {
        &self.cookie
    }
    fn send(&mut self, method: &str, path: &str, body: &Value) -> Result<Value> {
        let mut s = TcpStream::connect(address()).context("the dashboard service does not answer")?;
        // An update check or a new network can take a while.
        s.set_read_timeout(Some(Duration::from_secs(120)))?;
        s.set_write_timeout(Some(Duration::from_secs(20)))?;
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let cookie = if self.cookie.is_empty() { String::new() } else { format!("Cookie: nuvora={}\r\n", self.cookie) };
        // HTTP 1.0 keeps the answer in one piece.
        s.write_all(format!("{method} /api/{path} HTTP/1.0\r\nHost: 127.0.0.1\r\nUser-Agent: NuvoraOS console\r\n{cookie}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes())?;
        let mut raw = vec![];
        s.take(16 << 20).read_to_end(&mut raw)?;
        let (status, set, body) = parse(&raw)?;
        if let Some(c) = set {
            self.cookie = c;
        }
        let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        if status == 401 && self.signed_in() && path != "login" {
            self.cookie.clear();
        }
        if !(200..300).contains(&status) {
            bail!("{}", v["error"].as_str().map(str::to_owned).unwrap_or_else(|| format!("the server answered with {status}")));
        }
        Ok(v)
    }
    pub fn get(&mut self, path: &str) -> Result<Value> {
        self.send("GET", path, &Value::Null)
    }
    pub fn post(&mut self, path: &str, body: Value) -> Result<Value> {
        self.send("POST", path, &body)
    }
    pub fn put(&mut self, path: &str, body: Value) -> Result<Value> {
        self.send("PUT", path, &body)
    }
    /// `Some` is the number of a conversation that still needs a code.
    pub fn sign_in(&mut self, name: &str, password: &str) -> Result<Option<String>> {
        let r = self.post("login", json!({ "name": name, "password": password }))?;
        match r["code"].as_str() {
            Some(c) => Ok(Some(c.to_owned())),
            None => self.ready().map(|_| None),
        }
    }
    pub fn sign_in_code(&mut self, id: &str, code: &str) -> Result<()> {
        self.post("login/code", json!({ "id": id, "code": code }))?;
        self.ready()
    }
    fn ready(&mut self) -> Result<()> {
        let me = self.get("me")?;
        if me["must_second"] == true {
            self.sign_out();
            bail!("Set up your second step first: sign in to the dashboard in a browser.");
        }
        if me["must_change"] == true {
            self.sign_out();
            bail!("Choose your own password first: sign in to the dashboard in a browser.");
        }
        Ok(())
    }
    pub fn sign_out(&mut self) {
        if self.signed_in() {
            let _ = self.post("logout", json!({}));
        }
        self.cookie.clear();
    }
}
/// Status, new session if there is one, and the body.
fn parse(raw: &[u8]) -> Result<(u16, Option<String>, &[u8])> {
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").context("the answer was cut off")?;
    let head = String::from_utf8_lossy(&raw[..at]);
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).context("not an answer")?;
    let set = head.lines().filter_map(|l| l.split_once(':')).filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).find_map(|(_, v)| Some(v.trim().strip_prefix("nuvora=")?.split(';').next()?.to_owned()));
    Ok((status, set, &raw[at + 4..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answers_are_taken_apart() {
        let (s, c, b) = parse(b"HTTP/1.0 200 OK\r\nset-cookie: nuvora=abc; Path=/; HttpOnly\r\n\r\n{\"ok\":true}").unwrap();
        assert_eq!((s, c.as_deref(), b), (200, Some("abc"), &b"{\"ok\":true}"[..]));
        assert_eq!(parse(b"HTTP/1.1 401 No\r\nx: y\r\n\r\n").unwrap().1, None);
        assert!(parse(b"HTTP/1.0 200").is_err());
    }
}
