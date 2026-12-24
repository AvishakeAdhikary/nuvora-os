//! Sets up the Stalwart mail server through its own management interface: domain, mailboxes, certificate.
use crate::{Progress, apps, util};
use anyhow::{Context, Result, bail};
use common::proto::{Action, MailAction, installed};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ID: &str = "stalwart";
const PORT: u16 = 8825;

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    domain: String,
    host: String,
    /// SHA-256 of the certificate that was handed over last, and its id there.
    #[serde(default)]
    certificate: String,
    #[serde(default)]
    certificate_id: String,
}
/// Kept with the app's data, so that backups and moves take it along.
fn file() -> PathBuf {
    data().join("nuvora.json")
}
fn load() -> Saved {
    let s: Saved = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // The app could change this file, and the name becomes part of a path.
    if name_ok(&s.host) && name_ok(&s.domain) { s } else { Saved::default() }
}
fn save(s: &Saved) -> Result<()> {
    util::write(&file(), serde_json::to_vec(s)?, 0o600)
}
fn data() -> PathBuf {
    apps::home(ID).join("data")
}
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).build().into()
}
fn auth() -> Result<String> {
    let l = apps::login(ID)?;
    Ok(format!("Basic {}", base64(format!("{}:{}", l["username"].as_str().unwrap_or(""), l["password"].as_str().unwrap_or("")).as_bytes())))
}
fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3)
        .flat_map(|c| {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            (0..4).map(move |i| if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
        })
        .collect()
}
/// One request about one kind of object. Changes that the server refuses become errors.
fn ask(kind: &str, method: &str, args: Value) -> Result<Value> {
    let name = format!("x:{kind}/{method}");
    let body = json!({ "using": ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"], "methodCalls": [[name, args, "0"]] });
    let mut r = agent().post(format!("http://127.0.0.1:{PORT}/jmap")).header("Authorization", &auth()?).send_json(&body)?;
    if !r.status().is_success() {
        bail!("the mail server answered with HTTP {}", r.status());
    }
    let v: Value = r.body_mut().read_json()?;
    let v = v["methodResponses"][0][1].clone();
    for k in ["notCreated", "notUpdated", "notDestroyed"] {
        if let Some((_, e)) = v[k].as_object().and_then(|o| o.iter().next()) {
            bail!("the mail server refused: {}", e["description"].as_str().or(e["type"].as_str()).unwrap_or("unknown reason"));
        }
    }
    if v["list"].is_null() && v["type"].is_string() {
        bail!("the mail server refused: {}", v["description"].as_str().or(v["type"].as_str()).unwrap_or(""));
    }
    Ok(v)
}
fn list(kind: &str) -> Result<Vec<Value>> {
    Ok(ask(kind, "get", json!({ "ids": null }))?["list"].as_array().cloned().unwrap_or_default())
}
fn wait() -> Result<()> {
    let end = Instant::now() + Duration::from_secs(90);
    while agent().get(format!("http://127.0.0.1:{PORT}/jmap/session")).header("Authorization", &auth()?).call().is_err() {
        if Instant::now() > end {
            bail!("the mail server does not start. Its log says why");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}
/// In recovery mode only the management interface runs, on our port, with full rights.
fn restart(recovery: bool) -> Result<()> {
    let f = Path::new(apps::UNITS).join("nuvora-app-stalwart-server.service.d/recovery.conf");
    if recovery {
        util::write(&f, "[Service]\nEnvironment=STALWART_RECOVERY_MODE=1\n", 0o644)?;
    } else if f.exists() {
        std::fs::remove_file(&f)?;
    }
    util::run("systemctl", &["daemon-reload"])?;
    apps::action(ID, Action::Restart)?;
    wait()
}
fn name_ok(s: &str) -> bool {
    s.len() <= 200 && s.contains('.') && s.split('.').all(|l| !l.is_empty() && l.len() < 64 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}
fn setup(domain: &str, host: &str, p: &mut Progress) -> Result<Value> {
    if !name_ok(domain) || !name_ok(host) || domain == host {
        bail!("give a domain such as example.com and a server name such as mail.example.com, in small letters");
    }
    let config = data().join("etc/config.json");
    if config.exists() && !load().domain.is_empty() {
        bail!("the mail server is already set up");
    }
    p.say("Making the domain and its signing keys", Some(10));
    wait()?;
    if !config.exists() {
        ask("Bootstrap", "set", json!({ "update": { "singleton": {
            "defaultHostname": host, "defaultDomain": domain, "requestTlsCertificate": false, "generateDkimKeys": true,
            "dataStore": { "@type": "RocksDb", "path": format!("{}/data/", data().display()), "bufferSize": 33554432 },
            "tracer": { "@type": "Stdout", "enable": true, "level": "info", "ansi": false },
        } } }))?;
    }
    if !config.exists() {
        bail!("the mail server did not save its configuration");
    }
    p.say("Choosing its ports", Some(40));
    let r = restart(true).and_then(|_| {
        // Ports 80 and 443 belong to the dashboard and the web server. The web interface stays on our port.
        let old: Vec<Value> = list("NetworkListener")?.iter().map(|l| l["id"].clone()).collect();
        let mut new = serde_json::Map::new();
        for (name, protocol, port, implicit) in [("smtp", "smtp", 25, false), ("submission", "smtp", 587, false), ("submissions", "smtp", 465, true), ("imaps", "imap", 993, true), ("sieve", "manageSieve", 4190, false), ("http", "http", PORT, false)] {
            new.insert(name.into(), json!({ "name": name, "protocol": protocol, "bind": { format!("[::]:{port}"): true }, "useTls": protocol != "http", "implicitTls": implicit }));
        }
        ask("NetworkListener", "set", json!({ "destroy": old, "create": new }))
    });
    p.say("Starting the mail services", Some(70));
    restart(false)?;
    r?;
    save(&Saved { domain: domain.into(), host: host.into(), ..Default::default() })?;
    let _ = certificate();
    status()
}
fn domain_id() -> Result<Value> {
    let s = load();
    list("Domain")?.iter().find(|d| d["name"] == s.domain.as_str()).map(|d| d["id"].clone()).context("set the mail server up first")
}
pub fn status() -> Result<Value> {
    if installed(ID).is_none() {
        return Ok(json!({ "installed": false }));
    }
    let s = load();
    let out = json!({ "installed": true, "domain": s.domain, "host": s.host, "certificate": !s.certificate.is_empty() });
    if s.domain.is_empty() {
        return Ok(out);
    }
    let mut out = out;
    match list("Domain").and_then(|d| Ok((d, list("Account")?))) {
        Ok((d, a)) => {
            out["zone"] = d.iter().find(|d| d["name"] == s.domain.as_str()).map(|d| d["dnsZoneFile"].clone()).unwrap_or_default();
            out["mailboxes"] = a.iter().map(|a| json!({ "id": a["id"], "address": a["emailAddress"], "name": a["description"], "used": a["usedDiskQuota"], "admin": a["roles"]["@type"] == "Admin" })).collect();
        }
        Err(e) => out["error"] = json!(format!("{e:#}")),
    }
    Ok(out)
}
pub fn act(a: MailAction, p: &mut Progress) -> Result<Value> {
    if installed(ID).is_none_or(|i| !i.enabled) {
        bail!("install Stalwart Mail and turn it on first");
    }
    let secret = |s: &str| json!({ "0": { "@type": "Password", "secret": s } });
    match a {
        MailAction::Setup { domain, host } => setup(domain.trim(), host.trim(), p),
        MailAction::Add { address, name } => {
            if address.is_empty() || address.len() > 60 || !address.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)) {
                bail!("the part before the @ uses small letters, digits, dots and dashes");
            }
            let pw = util::random(20)?;
            ask("Account", "set", json!({ "create": { "a": { "@type": "User", "name": address, "domainId": domain_id()?, "description": name, "credentials": secret(&pw) } } }))?;
            Ok(json!({ "password": pw }))
        }
        MailAction::Password { id } => {
            let pw = util::random(20)?;
            ask("Account", "set", json!({ "update": { id: { "credentials": secret(&pw) } } }))?;
            Ok(json!({ "password": pw }))
        }
        MailAction::Remove { id } => {
            if list("Account")?.iter().any(|a| a["id"] == id.as_str() && a["roles"]["@type"] == "Admin") {
                bail!("the administrator's mailbox stays");
            }
            ask("Account", "set", json!({ "destroy": [id] })).map(|_| Value::Null)
        }
        MailAction::Certificate => Ok(json!(certificate()?)),
    }
}

/// Caddy keeps `<name>/<name>.crt` and `.key` in a folder per certificate authority.
fn caddy_files(host: &str) -> Option<(String, String)> {
    let base = apps::home("caddy").join("data/share/caddy/certificates");
    std::fs::read_dir(base).ok()?.flatten().find_map(|ca| {
        let f = |end: &str| std::fs::read_to_string(ca.path().join(host).join(format!("{host}.{end}"))).ok();
        Some((f("crt")?, f("key")?))
    })
}
/// Hands the web server's certificate for the mail name to the mail server when it is new.
fn certificate() -> Result<bool> {
    use sha2::{Digest, Sha256};
    let mut s = load();
    if s.host.is_empty() {
        return Ok(false);
    }
    let (crt, key) = caddy_files(&s.host).with_context(|| format!("the web server has no certificate for {} yet. Add that name on the Sites page, pointing to port {PORT}", s.host))?;
    let sum = util::hex(&Sha256::digest(crt.as_bytes()));
    if sum == s.certificate {
        return Ok(true);
    }
    let v = ask("Certificate", "set", json!({ "create": { "c": { "certificate": { "@type": "Text", "value": crt }, "privateKey": { "@type": "Text", "secret": key } } } }))?;
    let old = std::mem::replace(&mut s.certificate_id, v["created"]["c"]["id"].as_str().unwrap_or("").to_owned());
    s.certificate = sum;
    save(&s)?;
    if !old.is_empty() {
        let _ = ask("Certificate", "set", json!({ "destroy": [old] }));
    }
    apps::action(ID, Action::Restart)?;
    wait()?;
    Ok(true)
}
/// Certificates are renewed by the web server every two months or so.
pub fn watch() {
    loop {
        std::thread::sleep(Duration::from_secs(3600));
        if installed(ID).is_some_and(|i| i.enabled) && caddy_files(&load().host).is_some() {
            if let Err(e) = certificate() {
                eprintln!("mail certificate: {e:#}");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_login_encoding() {
        assert!(name_ok("mail.example.com") && !name_ok("example") && !name_ok("a..b") && !name_ok("a.b/c") && !name_ok("-a.b"));
        assert_eq!(base64(b"admin:pw"), "YWRtaW46cHc=");
        assert_eq!(base64(b"admin:p"), "YWRtaW46cA==");
        assert_eq!(base64(b"admin:pwd"), "YWRtaW46cHdk");
    }
}
