//! Network tools: fixed programs with checked arguments.
use crate::{App, R, S, command};
use anyhow::{Result, bail};
use axum::extract::State;
use axum::{Json, Router, routing::post};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
struct Tool {
    tool: String,
    #[serde(default)]
    host: String,
}
fn host(h: &str) -> Result<&str> {
    if h.is_empty() || h.len() > 253 || h.starts_with('-') || !h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:_".contains(&b)) {
        bail!("Enter a host name or address.");
    }
    Ok(h)
}
async fn run(State(app): S, Json(t): Json<Tool>) -> R {
    if t.tool == "speed" {
        return Ok(Json(speed(&app).await?));
    }
    if t.tool == "discover" {
        return Ok(Json(discover().await?));
    }
    if t.tool == "http" {
        let u = if t.host.contains("://") { t.host.clone() } else { format!("http://{}", t.host) };
        let start = std::time::Instant::now();
        let r = app.http.get(&u).timeout(std::time::Duration::from_secs(20)).send().await?;
        let h: Vec<String> = r.headers().iter().map(|(k, v)| format!("{k}: {}", String::from_utf8_lossy(v.as_bytes()))).collect();
        return Ok(Json(json!({ "text": format!("{:?} {}\n{}\n\n{} ms", r.version(), r.status(), h.join("\n"), start.elapsed().as_millis()) })));
    }
    let h = host(&t.host)?;
    let (p, a, secs): (&str, Vec<&str>, u64) = match t.tool.as_str() {
        "ping" => ("ping", vec!["-c", "4", "-W", "2", h], 20),
        "traceroute" => ("traceroute", vec!["-w", "2", "-q", "1", "-m", "20", h], 60),
        "dns" => ("dig", vec!["+noall", "+answer", "+comments", "+stats", h, "A", h, "AAAA", h, "MX", h, "TXT"], 30),
        "ports" => ("nmap", vec!["-sT", "-Pn", "-F", "--open", h], 120),
        "whois" => ("whois", vec![h], 30),
        "iperf" => ("iperf3", vec!["-c", h, "-t", "5"], 20),
        _ => return Err(anyhow::anyhow!("unknown tool").into()),
    };
    let o = command(p, &a, secs).await?;
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    Ok(Json(json!({ "text": text.trim(), "ok": o.status.success() })))
}
/// Devices on the local network, from a scan plus the kernel's neighbour table.
async fn discover() -> Result<Value> {
    let r = command("ip", &["-j", "-4", "route", "show", "scope", "link"], 5).await?;
    let v: Value = serde_json::from_slice(&r.stdout)?;
    let net = v.as_array().into_iter().flatten().filter_map(|r| r["dst"].as_str()).find(|d| d.split_once('/').is_some_and(|(_, p)| p.parse::<u8>().is_ok_and(|p| p >= 22)) && !d.starts_with("169.254"));
    let Some(net) = net else { bail!("No local network of a scannable size was found.") };
    let scan = command("nmap", &["-sn", "-T4", "--max-retries", "1", "-oG", "-", net], 90).await?;
    let names: std::collections::HashMap<String, String> = String::from_utf8_lossy(&scan.stdout)
        .lines()
        .filter(|l| l.contains("Status: Up"))
        .filter_map(|l| {
            let mut f = l.split_whitespace().skip(1);
            Some((f.next()?.to_owned(), f.next()?.trim_matches(['(', ')']).to_owned()))
        })
        .collect();
    let n: Value = serde_json::from_slice(&command("ip", &["-j", "-4", "neighbour"], 5).await?.stdout)?;
    let mac: std::collections::HashMap<&str, &str> = n.as_array().into_iter().flatten().filter_map(|x| Some((x["dst"].as_str()?, x["lladdr"].as_str()?))).collect();
    let mut all: Vec<&str> = names.keys().map(String::as_str).chain(mac.keys().copied()).collect();
    all.sort_by_key(|a| a.parse::<std::net::Ipv4Addr>().map(u32::from).unwrap_or(0));
    all.dedup();
    Ok(json!({ "network": net, "devices": all.iter().map(|a| json!({ "address": a, "name": names.get(*a).filter(|n| !n.is_empty()), "mac": mac.get(a) })).collect::<Vec<_>>() }))
}
async fn speed(app: &App) -> Result<Value> {
    use futures_util::StreamExt;
    let limit = std::time::Duration::from_secs(12);
    let start = std::time::Instant::now();
    let r = app.http.get("https://speed.cloudflare.com/__down?bytes=100000000").send().await?.error_for_status()?;
    let ping = start.elapsed().as_millis();
    let mut s = r.bytes_stream();
    let (t, mut n) = (std::time::Instant::now(), 0u64);
    while let Ok(Some(c)) = tokio::time::timeout(limit, s.next()).await {
        n += c?.len() as u64;
        if t.elapsed() > limit {
            break;
        }
    }
    let down = n as f64 * 8.0 / t.elapsed().as_secs_f64() / 1e6;
    let t = std::time::Instant::now();
    let up = app.http.post("https://speed.cloudflare.com/__up").body(vec![0u8; 20_000_000]).timeout(std::time::Duration::from_secs(60)).send().await?.error_for_status().map(|_| 160.0 / t.elapsed().as_secs_f64()).ok();
    Ok(json!({ "down_mbps": down, "up_mbps": up, "first_byte_ms": ping, "server": "speed.cloudflare.com" }))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/nettools", post(run))
}
#[cfg(test)]
mod tests {
    #[test]
    fn hosts_cannot_be_options() {
        assert!(super::host("-oN/tmp/x").is_err());
        assert!(super::host("a;b").is_err());
        assert!(super::host("fe80::1").is_ok() && super::host("a.example.com").is_ok());
    }
}
