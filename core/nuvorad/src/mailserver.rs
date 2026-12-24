//! The mail server's page: setup, mailboxes, and a check of the domain's DNS records.
use crate::{App, R, S, command, helper};
use axum::extract::State;
use axum::{Json, Router, routing::*};
use common::proto::{MailAction, Request};
use serde_json::{Value, json};
use std::sync::Arc;

async fn show() -> R {
    Ok(Json(helper(Request::MailStatus).await?))
}
async fn act(State(app): S, Json(a): Json<MailAction>) -> R {
    if matches!(a, MailAction::Setup { .. }) {
        return Ok(Json(json!({ "job": app.helper_job("Set up the mail server", "stalwart", Request::Mail { action: a }) })));
    }
    Ok(Json(helper(Request::Mail { action: a }).await?))
}
#[derive(Debug, PartialEq)]
struct Record {
    name: String,
    kind: String,
    value: String,
}
/// The records of a zone file. Long texts are split over several quoted parts there.
fn records(zone: &str) -> Vec<Record> {
    let mut one = String::new();
    let mut out = vec![];
    for l in zone.lines() {
        one += l.trim();
        one.push(' ');
        if one.contains('(') && !one.contains(')') {
            continue;
        }
        let line = std::mem::take(&mut one);
        let Some((name, rest)) = line.split_once(" IN ") else { continue };
        let Some((kind, value)) = rest.trim().split_once(' ') else { continue };
        let value = value.trim().trim_start_matches('(').trim_end_matches(')').trim();
        out.push(Record { name: name.trim().trim_end_matches('.').into(), kind: kind.into(), value: plain(value) });
    }
    out
}
/// Joins the quoted parts of a text record and removes final dots of names.
fn plain(v: &str) -> String {
    if v.starts_with('"') { v.split('"').skip(1).step_by(2).collect() } else { v.trim_end_matches('.').to_lowercase() }
}
async fn look(kind: &str, name: &str) -> Vec<String> {
    // A public resolver shows what the rest of the world sees, whatever the own network answers.
    let args = ["@1.1.1.1", "+short", "+time=3", "+tries=2", "-t", kind, "-q", name];
    match command("dig", &args, 10).await {
        Ok(o) => String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.starts_with(';')).map(plain).collect(),
        Err(_) => vec![],
    }
}
async fn check() -> R {
    let s = helper(Request::MailStatus).await?;
    let host = s["host"].as_str().unwrap_or("").to_owned();
    let list = records(s["zone"].as_str().unwrap_or(""));
    let domain = s["domain"].as_str().unwrap_or("").to_owned();
    let seen = futures_util::future::join_all(list.iter().map(|r| look(&r.kind, &r.name))).await;
    let rows: Vec<Value> = list
        .iter()
        .zip(seen)
        .map(|(r, found)| {
            let needed = r.kind == "MX" || r.name.contains("_domainkey") || r.name == domain || r.name == format!("_dmarc.{domain}");
            json!({ "name": r.name, "type": r.kind, "value": r.value, "ok": found.contains(&r.value), "found": found, "needed": needed })
        })
        .collect();
    let address = look("A", &host).await;
    let back = match address.first() {
        Some(a) => {
            let o = command("dig", &["@1.1.1.1", "+short", "+time=3", "-x", a], 10).await;
            o.map(|o| plain(String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or(""))).unwrap_or_default()
        }
        None => String::new(),
    };
    // Many home lines block outgoing mail. A connection to a large provider's mail port shows it; nothing is sent.
    let out = tokio::time::timeout(std::time::Duration::from_secs(6), tokio::net::TcpStream::connect("gmail-smtp-in.l.google.com:25")).await;
    Ok(Json(json!({ "records": rows, "address": address, "reverse": back, "reverse_ok": back == host, "port25": matches!(out, Ok(Ok(_))) })))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/mail", get(show).post(act)).route("/mail/dns", get(check))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zone_files_are_read() {
        let z = "a._domainkey.x.test. IN TXT (\n    \"v=DKIM1; p=AB\"\n    \"/CD\"\n)\nx.test. IN MX 10 Mail.x.test.\nx.test. IN TXT \"v=spf1 mx -all\"\n";
        let r = records(z);
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].name.as_str(), r[0].value.as_str()), ("a._domainkey.x.test", "v=DKIM1; p=AB/CD"));
        assert_eq!((r[1].kind.as_str(), r[1].value.as_str()), ("MX", "10 mail.x.test"));
        assert_eq!(plain("\"v=DKIM1; p=AB\" \"/CD\""), r[0].value);
    }
}
