//! Web search and page reading for the assistant.
//! Pages are read from the open internet only: an address inside the house or on this server is refused,
//! because the text of a page can try to talk the model into looking there.
use crate::App;
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Search {
    /// Empty uses the Web search app when it is installed. Otherwise `searxng`, `brave` or `tavily`.
    #[serde(default)]
    pub kind: String,
    /// Address of another SearXNG server.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub key: String,
}
pub const APP: &str = "searxng";
const LOCAL: &str = "http://127.0.0.1:8888";

impl Search {
    /// Whether a search can work at all.
    pub fn ready(&self) -> bool {
        match self.kind.as_str() {
            "brave" | "tavily" => !self.key.is_empty(),
            "searxng" => !self.url.is_empty(),
            _ => common::proto::installed(APP).is_some_and(|i| i.enabled),
        }
    }
    pub async fn run(&self, app: &App, q: &str) -> Result<Value> {
        let h = &app.http;
        let (r, at) = match self.kind.as_str() {
            "brave" => (h.get(address("https://api.search.brave.com/res/v1/web/search", &[("q", q), ("count", "8")])?).header("x-subscription-token", &self.key), "/web/results"),
            "tavily" => (h.post("https://api.tavily.com/search").bearer_auth(&self.key).json(&json!({ "query": q, "max_results": 8 })), "/results"),
            k => (h.get(address(&format!("{}/search", if k == "searxng" { self.url.trim_end_matches('/') } else { LOCAL }), &[("q", q), ("format", "json")])?), "/results"),
        };
        let r = r.timeout(Duration::from_secs(20)).send().await.map_err(|e| anyhow::anyhow!("The search service does not answer: {}", e.without_url()))?;
        let code = r.status();
        if !code.is_success() {
            bail!("The search service refused (HTTP {})", code.as_u16());
        }
        let v: Value = r.json().await.map_err(|_| anyhow::anyhow!("The search service sent something unreadable"))?;
        let list: Vec<Value> = v
            .pointer(at)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(8)
            .map(|x| json!({ "title": x["title"], "url": x["url"], "text": short(x["content"].as_str().or(x["description"].as_str()).unwrap_or(""), 500) }))
            .collect();
        if list.is_empty() {
            bail!("Nothing was found.");
        }
        Ok(json!(list))
    }
}
pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_owned() } else { s.chars().take(n).collect::<String>() + "…" }
}
fn address(base: &str, q: &[(&str, &str)]) -> Result<reqwest::Url> {
    Ok(reqwest::Url::parse_with_params(base, q)?)
}

/// Addresses on the open internet.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_broadcast() || a.is_documentation() || a.is_multicast() || o[0] == 0 || o[0] >= 240 || o[0] == 100 && (64..128).contains(&o[1]) || o[0] == 192 && o[1] == 0 && o[2] == 0 || o[0] == 198 && (o[1] & 254) == 18)
        }
        IpAddr::V6(a) => {
            // Only global unicast, without the ranges that carry an IPv4 address inside.
            let s = a.segments();
            s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] == 0 || s[1] == 0xdb8))
        }
    }
}
/// The text of a web page.
pub async fn read(url: &str) -> Result<Value> {
    let mut url = reqwest::Url::parse(url).context("That is not a web address")?;
    for _ in 0..5 {
        if !matches!(url.scheme(), "http" | "https") || !matches!(url.port_or_known_default(), Some(80 | 443)) {
            bail!("Only ordinary web addresses can be read");
        }
        let host = url.host_str().context("no host")?.trim_matches(['[', ']']).to_owned();
        let port = url.port_or_known_default().unwrap_or(443);
        let all: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port)).await.with_context(|| format!("{host} was not found"))?.collect();
        if all.is_empty() || all.iter().any(|a| !public(a.ip())) {
            bail!("{host} is not on the open internet, so it is not read");
        }
        // The checked addresses are used for the connection, so the name cannot point elsewhere a moment later.
        let c = reqwest::Client::builder().user_agent("Mozilla/5.0 (compatible; NuvoraOS)").redirect(reqwest::redirect::Policy::none()).no_proxy().resolve_to_addrs(&host, &all).timeout(Duration::from_secs(20)).build()?;
        let r = c.get(url.clone()).header("accept", "text/html,text/plain,application/json;q=0.8").send().await.map_err(|e| anyhow::anyhow!("The page could not be read: {}", e.without_url()))?;
        if r.status().is_redirection() {
            let to = r.headers().get("location").and_then(|l| l.to_str().ok()).context("a redirect without an address")?;
            url = url.join(to)?;
            continue;
        }
        if !r.status().is_success() {
            bail!("The page answered with HTTP {}", r.status().as_u16());
        }
        let kind = r.headers().get("content-type").and_then(|k| k.to_str().ok()).unwrap_or("text/html").to_owned();
        if !(kind.starts_with("text/") || kind.contains("json") || kind.contains("xml")) {
            bail!("The address holds {kind}, not text");
        }
        let (mut s, mut b) = (r.bytes_stream(), Vec::new());
        while let Some(c) = s.next().await {
            b.extend(c.map_err(|e| anyhow::anyhow!("{}", e.without_url()))?);
            if b.len() > 2 << 20 {
                break;
            }
        }
        let t = String::from_utf8_lossy(&b);
        let title = if kind.contains("html") { title(&t) } else { String::new() };
        return Ok(json!({ "url": url.as_str(), "title": title, "text": short(&if kind.contains("html") { plain(&t) } else { t.into_owned() }, 9000) }));
    }
    bail!("The page sends its visitors around in circles")
}
/// The page's name, which is often missing from its text.
fn title(html: &str) -> String {
    let at = |s: &str, from: usize| html.as_bytes()[from..].windows(s.len()).position(|w| w.eq_ignore_ascii_case(s.as_bytes())).map(|i| from + i);
    let Some(i) = at("<title", 0).and_then(|i| at(">", i)) else { return String::new() };
    at("</title", i).map(|e| short(&plain(&html[i + 1..e]), 200)).unwrap_or_default()
}
/// The readable text of an HTML page.
fn plain(html: &str) -> String {
    let (mut o, mut rest) = (String::new(), html);
    while let Some(i) = rest.find('<') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        let name: String = rest[1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let Some(end) = rest.find('>') else { break };
        rest = &rest[end + 1..];
        if matches!(name.as_str(), "script" | "style" | "noscript" | "svg" | "nav" | "footer" | "template" | "head") {
            let close = format!("</{name}");
            // Compare without copying the whole page in lower case.
            rest = rest.match_indices('<').find(|(i, _)| rest.as_bytes()[*i..].get(..close.len()).is_some_and(|b| b.eq_ignore_ascii_case(close.as_bytes()))).map_or("", |(i, _)| rest[i..].split_once('>').map_or("", |x| x.1));
        }
        let line = matches!(name.as_str(), "p" | "br" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "article" | "section" | "");
        o.push(if line { '\n' } else { ' ' });
    }
    if !rest.starts_with('<') {
        o.push_str(rest);
    }
    let o = o.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&amp;", "&");
    o.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_inside_the_house_are_refused() {
        for a in ["127.0.0.1", "192.168.1.1", "10.0.0.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::"] {
            assert!(!public(a.parse().unwrap()), "{a}");
        }
        for a in ["1.1.1.1", "93.184.216.34", "2606:4700::1111"] {
            assert!(public(a.parse().unwrap()), "{a}");
        }
    }
    #[tokio::test]
    async fn pages_in_the_house_are_not_read() {
        for u in ["http://127.0.0.1/", "http://localhost/", "http://[::1]/", "file:///etc/passwd", "http://1.1.1.1:8123/", "http://192.168.0.1/"] {
            assert!(read(u).await.is_err(), "{u}");
        }
    }
    #[test]
    fn page_text_without_code() {
        let t = plain("<html><HEAD><title>x</title></HEAD><body><script>var a = '<b>';</script><h1>Rain &amp; sun</h1><p>Two<br>lines</p><!-- no --><STYLE>p{}</STYLE>end</body>");
        assert_eq!(t, "Rain & sun\nTwo\nlines\nend");
        assert_eq!(plain("a < b"), "a");
        assert_eq!(title("<head><TITLE lang=en>Rain &amp; sun\n</Title></head>é"), "Rain & sun");
        assert_eq!(title("<title>open"), "");
    }
}
