//! Interfaces, addresses, firewall, Wake-on-LAN and dynamic DNS.
use crate::{App, R, S, command, helper, ok};
use anyhow::{Context, Result, bail};
use axum::extract::{Path, State};
use axum::{Json, Router, routing::*};
use common::proto::{Firewall, Request};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

async fn json_cmd(p: &str, a: &[&str]) -> Value {
    command(p, a, 10).await.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or(Value::Null)
}
async fn status() -> R {
    let (addr, routes, neigh) = tokio::join!(json_cmd("ip", &["-j", "address"]), json_cmd("ip", &["-j", "route"]), json_cmd("ip", &["-j", "neighbour"]));
    let dns = common::hw::read("/run/systemd/resolve/resolv.conf").unwrap_or_default();
    let ports = command("ss", &["-H", "-tuln"], 10).await.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut listening: Vec<(u16, &str, &str)> = ports
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (a, p) = f.get(4)?.rsplit_once(':')?;
            Some((p.parse().ok()?, f[0], a))
        })
        .collect();
    // Some programs open the same port several times.
    listening.sort_unstable();
    listening.dedup();
    let listening: Vec<Value> = listening.iter().map(|(port, proto, a)| json!({ "proto": proto, "address": a, "port": port })).collect();
    let fixed = std::fs::read_to_string(common::state_dir().join("system/network")).unwrap_or_default();
    let get = |k: &str| fixed.lines().filter_map(|l| l.strip_prefix(k)).collect::<Vec<_>>();
    Ok(Json(json!({
        "interfaces": common::hw::interfaces(), "addresses": addr, "routes": routes, "neighbours": neigh, "listening": listening,
        "dns": dns.lines().filter_map(|l| l.strip_prefix("nameserver ")).collect::<Vec<_>>(),
        "saved": { "address": get("Address=").first(), "gateway": get("Gateway=").first(), "dns": get("DNS=") },
        "pending": common::state_dir().join("system/network.pending").exists(),
        "firewall": crate::system::saved::<Firewall>("firewall.json"),
    })))
}
async fn set(Json(network): Json<common::proto::Network>) -> R {
    helper(Request::NetworkSet { network }).await?;
    ok()
}
async fn keep() -> R {
    helper(Request::NetworkKeep).await?;
    ok()
}
async fn firewall(Json(firewall): Json<Firewall>) -> R {
    helper(Request::FirewallSet { firewall }).await?;
    ok()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Machine {
    name: String,
    mac: String,
}
pub fn magic(mac: &str) -> Result<Vec<u8>> {
    let m: Vec<u8> = mac.split([':', '-']).map(|b| u8::from_str_radix(b, 16)).collect::<Result<_, _>>().ok().filter(|m: &Vec<u8>| m.len() == 6).context("write the MAC address like 00:11:22:aa:bb:cc")?;
    Ok([vec![0xff; 6], m.repeat(16)].concat())
}
async fn wol(State(app): S) -> R {
    Ok(Json(json!(app.db.get::<Vec<Machine>>("wol"))))
}
async fn wol_save(State(app): S, Json(v): Json<Vec<Machine>>) -> R {
    for m in &v {
        magic(&m.mac)?;
    }
    app.db.set("wol", &v)?;
    ok()
}
async fn wake(Path(mac): Path<String>) -> R {
    let p = magic(&mac)?;
    let s = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    s.set_broadcast(true)?;
    for port in [9, 7] {
        s.send_to(&p, ("255.255.255.255", port)).await?;
    }
    ok()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Ddns {
    /// `duckdns`, `cloudflare` or empty for off.
    #[serde(default)]
    provider: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    zone: String,
}
async fn ddns(State(app): S) -> R {
    let d: Ddns = app.db.get("ddns");
    Ok(Json(json!({ "provider": d.provider, "name": d.name, "zone": d.zone, "token_set": !d.token.is_empty(), "status": app.db.get::<Value>("ddns_status") })))
}
async fn ddns_save(State(app): S, Json(mut d): Json<Ddns>) -> R {
    let old: Ddns = app.db.get("ddns");
    if d.token.is_empty() && d.provider == old.provider {
        d.token = old.token;
    }
    let plain = |s: &str, extra: &[u8]| s.bytes().all(|b| b.is_ascii_alphanumeric() || extra.contains(&b));
    if !["", "duckdns", "cloudflare"].contains(&d.provider.as_str()) || !plain(&d.name, b"-.") || !plain(&d.zone, b"") || !plain(&d.token, b"-_") {
        return Err(anyhow::anyhow!("Check the provider, name and token.").into());
    }
    app.db.set("ddns", &d)?;
    app.db.set("ddns_status", &Value::Null)?;
    ddns_run(&app).await;
    ddns(State(app)).await
}
/// Update the record when the public address changed.
pub async fn ddns_run(app: &App) {
    let d: Ddns = app.db.get("ddns");
    if d.provider.is_empty() {
        return;
    }
    let old: Value = app.db.get("ddns_status");
    let r = ddns_update(app, &d, old["ip"].as_str().filter(|_| old["error"].is_null())).await;
    let s = match r {
        Ok(None) => return,
        Ok(Some(ip)) => json!({ "ip": ip, "time": crate::db::now() }),
        Err(e) => json!({ "error": e.to_string(), "time": crate::db::now() }),
    };
    let _ = app.db.set("ddns_status", &s);
}
async fn ddns_update(app: &App, d: &Ddns, last: Option<&str>) -> Result<Option<String>> {
    let limit = std::time::Duration::from_secs(20);
    // Request errors carry the address, which holds the DuckDNS token.
    let hide = |e: reqwest::Error| anyhow::anyhow!("{}", e.without_url());
    let t = app.http.get("https://1.1.1.1/cdn-cgi/trace").timeout(limit).send().await.map_err(hide)?.text().await.map_err(hide)?;
    let ip = t.lines().find_map(|l| l.strip_prefix("ip=")).context("could not find the public address")?.to_owned();
    if last == Some(&ip) {
        return Ok(None);
    }
    let v6 = ip.contains(':');
    if d.provider == "duckdns" {
        let name = d.name.trim_end_matches(".duckdns.org");
        let key = if v6 { "ipv6" } else { "ip" };
        let u = format!("https://www.duckdns.org/update?domains={name}&token={}&{key}={ip}", d.token);
        let r = app.http.get(u).timeout(limit).send().await.map_err(hide)?.text().await.map_err(hide)?;
        if !r.starts_with("OK") {
            bail!("DuckDNS refused the name or token");
        }
    } else {
        let base = format!("https://api.cloudflare.com/client/v4/zones/{}/dns_records", d.zone);
        let kind = if v6 { "AAAA" } else { "A" };
        let found: Value = app.http.get(format!("{base}?type={kind}&name={}", d.name)).bearer_auth(&d.token).timeout(limit).send().await.map_err(hide)?.json().await.map_err(hide)?;
        if found["success"] != true {
            bail!("Cloudflare refused the token or zone");
        }
        let body = json!({ "type": kind, "name": d.name, "content": ip, "ttl": 300, "proxied": found["result"][0]["proxied"].as_bool().unwrap_or(false) });
        let req = match found["result"][0]["id"].as_str() {
            Some(id) => app.http.put(format!("{base}/{id}")),
            None => app.http.post(&base),
        };
        let r: Value = req.bearer_auth(&d.token).json(&body).timeout(limit).send().await.map_err(hide)?.json().await.map_err(hide)?;
        if r["success"] != true {
            bail!("Cloudflare did not accept the record");
        }
    }
    Ok(Some(ip))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/network", get(status).put(set))
        .route("/network/keep", post(keep))
        .route("/firewall", put(firewall))
        .route("/wol", get(wol).put(wol_save))
        .route("/wol/{mac}", post(wake))
        .route("/ddns", get(ddns).put(ddns_save))
}

#[cfg(test)]
mod tests {
    #[test]
    fn magic_packet() {
        let p = super::magic("00:11:22:aa:bb:cc").unwrap();
        assert_eq!(p.len(), 102);
        assert_eq!(p[96..], [0, 0x11, 0x22, 0xaa, 0xbb, 0xcc]);
        assert!(super::magic("00:11:22:aa:bb").is_err());
    }
}
