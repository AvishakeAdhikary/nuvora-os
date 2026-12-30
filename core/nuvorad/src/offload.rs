//! AI work on another machine. For each job the owner chooses this server, another NuvoraOS, a provider or a
//! speech server. Keys stay here: the Voice app hands its sound to this service, which passes it on.
//!
//! The other way round, `/v1` offers this server's speech, object detection and wake words to other machines.
//! That side never passes work on again, so two servers cannot send a job back and forth.
use crate::llm::{self, Limits, Msg, Provider};
use crate::wire;
use crate::{App, E, R, S, not_found, ok};
use anyhow::{Context, Result, bail};
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Json, Router, routing::*};
use common::proto::installed;
use futures_util::{SinkExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

/// The Voice app asks here. Only its user gets an answer.
pub const PORT: u16 = 10302;
const VOICE_USER: u32 = 2156;
const NPU: &str = "http://127.0.0.1:8990";
/// Two minutes of the best sound a microphone here gives.
const LONGEST: usize = 24 << 20;

/// A job and where else it can run. The names of the speech jobs are those of the Voice app's settings.
const JOBS: [(&str, &[&str]); 5] = [
    ("engine", &["server", "provider", "wyoming"]),
    ("engine_indic", &["server", "provider", "wyoming"]),
    ("engine_voice", &["server", "provider", "wyoming"]),
    // The microphone is always on, so its sound never goes to a stranger.
    ("engine_wake", &["server"]),
    ("vision", &["server", "provider"]),
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// Empty for this server, or `server`, `provider` or `wyoming`.
    pub kind: String,
    /// Name in the list of servers or providers, or `host:port` of a speech server.
    pub to: String,
    pub model: String,
    pub voice: String,
    /// Do the work here when the other side fails.
    pub fallback: bool,
}
type Places = BTreeMap<String, Place>;

#[derive(Default)]
pub struct Notes {
    /// How it went the last time, for each job.
    last: Mutex<BTreeMap<String, Value>>,
    /// Connections to servers with an authority of their own, kept open between questions.
    trusted: Mutex<BTreeMap<String, reqwest::Client>>,
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// Trusts exactly this authority.
pub fn trusted(app: &App, ca: &str) -> Result<reqwest::Client> {
    if let Some(c) = lock(&app.away.trusted).get(ca) {
        return Ok(c.clone());
    }
    let c = reqwest::Client::builder().user_agent("NuvoraOS").connect_timeout(Duration::from_secs(10)).tls_built_in_root_certs(false).add_root_certificate(reqwest::Certificate::from_pem(ca.as_bytes())?).build()?;
    lock(&app.away.trusted).insert(ca.to_owned(), c.clone());
    Ok(c)
}
pub fn place(app: &App, job: &str) -> Option<Place> {
    app.db.get::<Places>("ai_places").remove(job).filter(|p| !p.kind.is_empty())
}
/// A host in the owner's own network, by its address or its name.
pub fn at_home(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']);
    match h.parse::<std::net::IpAddr>().map(|a| a.to_canonical()) {
        Ok(std::net::IpAddr::V4(a)) => a.is_private() || a.is_loopback() || a.is_link_local() || a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64,
        Ok(std::net::IpAddr::V6(a)) => a.is_loopback() || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80,
        Err(_) => [".local", ".lan", ".home.arpa", ".internal", ".ts.net"].iter().any(|e| h.ends_with(e)) || !h.contains('.') && !h.is_empty(),
    }
}
fn host_of(url: &str) -> String {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}
/// Where the requests of this place go, with the key for it.
fn target(app: &App, p: &Place) -> Result<Provider> {
    match p.kind.as_str() {
        "server" => crate::cluster::provider(app, &p.to),
        "provider" => app.db.get::<Vec<Provider>>("ai_providers").into_iter().find(|x| x.name == p.to).map(|mut x| {
            if !p.model.is_empty() {
                x.model = p.model.clone();
            }
            x
        }).context("That provider is not set up."),
        _ => bail!("That place takes no such requests."),
    }
}
/// Send a request and explain what went wrong in words.
async fn send(p: &Provider, r: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    let r = p.sign(r).send().await.map_err(|e| anyhow::anyhow!("{} does not answer: {}", p.name, e.without_url()))?;
    let code = r.status();
    if code.is_success() {
        return Ok(r);
    }
    let t = r.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&t).unwrap_or_default();
    let why: String = v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()).unwrap_or("no reason given").chars().take(300).collect();
    bail!("{} refused (HTTP {}): {why}", p.name, code.as_u16())
}
fn http<'a>(app: &'a App, p: &'a Provider) -> &'a reqwest::Client {
    p.http.as_ref().unwrap_or(&app.http)
}
fn short_code(language: &str) -> &str {
    let l = language.split(['-', '_']).next().unwrap_or("");
    if l == "auto" { "" } else { l }
}

async fn hear(app: &App, p: &Place, rate: u32, pcm: &[u8], language: &str) -> Result<String> {
    if p.kind == "wyoming" {
        let mut d = json!({});
        if !short_code(language).is_empty() {
            d["language"] = json!(short_code(language));
        }
        if !p.model.is_empty() {
            d["name"] = json!(p.model);
        }
        return wire::transcribe(&p.to, d, rate, pcm).await.with_context(|| format!("{} did not help", p.to));
    }
    let t = target(app, p)?;
    let file = reqwest::multipart::Part::bytes(common::wav::around(rate, pcm)).file_name("speech.wav").mime_str("audio/wav")?;
    let mut f = reqwest::multipart::Form::new().part("file", file).text("model", if p.model.is_empty() { "whisper-1".to_owned() } else { p.model.clone() }).text("response_format", "json");
    if !short_code(language).is_empty() {
        f = f.text("language", short_code(language).to_owned());
    }
    let v: Value = send(&t, http(app, &t).post(format!("{}/audio/transcriptions", t.url)).multipart(f)).await?.json().await.map_err(|e| anyhow::anyhow!("{} sent no text: {}", t.name, e.without_url()))?;
    Ok(v["text"].as_str().with_context(|| format!("{} sent no text", t.name))?.trim().to_owned())
}

/// Speech as it arrives: samples per second and 16-bit samples of one channel.
type Speech = std::pin::Pin<Box<dyn Stream<Item = Result<(u32, Vec<u8>)>> + Send>>;
async fn say(app: &App, p: &Place, text: &str, want: &Value, speed: f64) -> Result<Speech> {
    let voice = if p.voice.is_empty() { None } else { Some(p.voice.as_str()) };
    if p.kind == "wyoming" {
        let (mut r, mut w) = wire::open(&p.to).await.with_context(|| format!("{} does not answer", p.to))?;
        let mut v = json!({});
        if let Some(n) = voice {
            v["name"] = json!(n);
        }
        if let Some(l) = want["language"].as_str() {
            v["language"] = json!(l);
        }
        wire::write(&mut w, "synthesize", json!({ "text": text, "voice": v }), &[]).await?;
        // The writing half has to live as long as the reading one.
        let first = wire::spoken(&mut r).await.with_context(|| format!("{} did not help", p.to))?;
        return Ok(Box::pin(futures_util::stream::try_unfold((r, w, first), |(mut r, w, now)| async move {
            let Some(now) = now else { return Ok(None) };
            let next = wire::spoken(&mut r).await?;
            Ok(Some((now, (r, w, next))))
        })));
    }
    let t = target(app, p)?;
    let ours = p.kind == "server";
    // Another NuvoraOS knows the same voices, so it can use the one that was asked for.
    let voice = voice.or(want["name"].as_str().filter(|_| ours)).unwrap_or(if ours { "" } else { "alloy" });
    let mut b = json!({ "model": if p.model.is_empty() { "tts-1" } else { &p.model }, "input": text, "voice": voice, "response_format": "wav", "speed": speed });
    if ours {
        b["language"] = want["language"].clone();
    }
    let r = send(&t, http(app, &t).post(format!("{}/audio/speech", t.url)).json(&b)).await?;
    let mut s = r.bytes_stream();
    // The head of the file says what kind of sound follows.
    let mut b = vec![];
    let (rate, channels, at) = loop {
        if let Some(h) = common::wav::head(&b) {
            break h;
        }
        match s.next().await {
            Some(c) if b.len() < 1 << 20 => b.extend(c.map_err(|e| anyhow::anyhow!("{} broke off: {}", t.name, e.without_url()))?),
            _ => bail!("{} sent no WAV sound", t.name),
        }
    };
    if !(8000..=192_000).contains(&rate) || !(1..=8).contains(&channels) {
        bail!("{} sent sound of an unknown kind", t.name);
    }
    b.drain(..at);
    let name = t.name;
    Ok(Box::pin(futures_util::stream::try_unfold((s, b, name), move |(mut s, mut b, name)| async move {
        let whole = 2 * channels;
        while b.len() < 8192.max(whole) {
            match s.next().await {
                Some(c) => b.extend(c.map_err(|e| anyhow::anyhow!("{name} broke off: {}", e.without_url()))?),
                None => break,
            }
        }
        let n = b.len() / whole * whole;
        if n == 0 {
            return Ok(None);
        }
        let mut now: Vec<u8> = b.drain(..n).collect();
        if channels > 1 {
            now = common::wav::bytes(&common::wav::mono(&now, channels));
        }
        Ok(Some(((rate, now), (s, b, name))))
    })))
}

/// Objects in a picture, where the owner wants that done.
pub async fn detect(app: &App, jpeg: Bytes) -> Result<Value> {
    let Some(p) = place(app, "vision") else { return near(app, jpeg).await };
    let t0 = Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(60), far(app, &p, jpeg.clone())).await.unwrap_or_else(|_| Err(anyhow::anyhow!("{} took too long", p.to)));
    note(app, "vision", &p, r.as_ref().err(), t0);
    match r {
        Err(e) if p.fallback => near(app, jpeg).await.context(format!("{e:#}")),
        r => r,
    }
}
async fn near(app: &App, jpeg: Bytes) -> Result<Value> {
    let r = app.http.post(format!("{NPU}/detect")).body(jpeg).timeout(Duration::from_secs(60)).send().await.map_err(|_| anyhow::anyhow!("Object detection is not running."))?;
    let good = r.status().is_success();
    let v: Value = r.json().await.unwrap_or_default();
    if good { Ok(v) } else { bail!("{}", v["error"].as_str().unwrap_or("Object detection refused the picture.")) }
}
async fn far(app: &App, p: &Place, jpeg: Bytes) -> Result<Value> {
    let t = target(app, p)?;
    if p.kind == "server" {
        return Ok(send(&t, http(app, &t).post(format!("{}/vision/detect", t.url)).body(jpeg)).await?.json().await.map_err(|e| anyhow::anyhow!("{}", e.without_url()))?);
    }
    let names = common::vision::LABELS;
    let system = format!("You name what is in a picture. Answer with a JSON list of words and nothing else. Use only words from this list, each at most once: {}. If none fits, answer [].", names.join(", "));
    let t0 = Instant::now();
    let r = llm::turn(&app.http, &t, &system, &[Msg::Picture("What is in this picture?".into(), jpeg)], &[], Limits { max_tokens: 1000, temperature: None }, |_| true).await?;
    Ok(json!({ "objects": named(&r.text)?, "engine": t.name, "ms": t0.elapsed().as_millis() as u64 }))
}
/// The model says what there is, not where. `whole` marks a box that is only the picture itself.
fn named(answer: &str) -> Result<Vec<Value>> {
    let list = answer.find('[').and_then(|a| answer.rfind(']').filter(|b| *b > a).map(|b| &answer[a..=b])).context("the model did not answer with a list")?;
    let said: Vec<String> = serde_json::from_str(list).context("the model did not answer with a list of words")?;
    Ok(common::vision::LABELS.iter().filter(|l| said.iter().any(|s| s.trim().eq_ignore_ascii_case(l))).map(|l| json!({ "label": l, "score": 1.0, "box": [0, 0, 1, 1], "whole": true })).collect())
}

fn note(app: &App, job: &str, p: &Place, wrong: Option<&anyhow::Error>, t: Instant) {
    if let Some(e) = wrong {
        eprintln!("{job}: {}: {e:#}", p.to);
    }
    lock(&app.away.last).insert(job.into(), json!({ "at": crate::db::now(), "ok": wrong.is_none(), "why": wrong.map(|e| format!("{e:#}")), "to": p.to, "ms": t.elapsed().as_millis() as u64 }));
}

/// The Voice app's side.
pub async fn listen(app: Arc<App>, l: tokio::net::TcpListener) {
    loop {
        let Ok((c, from)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            if !wire::is_from(VOICE_USER, from, PORT).await {
                return eprintln!("speech elsewhere: refused a connection from another app");
            }
            if let Err(e) = voice(app, c).await {
                eprintln!("speech elsewhere: {e:#}");
            }
        });
    }
}
async fn voice(app: Arc<App>, c: TcpStream) -> Result<()> {
    c.set_nodelay(true)?;
    let (r, mut w) = c.into_split();
    let mut r = tokio::io::BufReader::new(r);
    let (mut asked, mut rate, mut pcm) = (json!({}), 16000, vec![]);
    while let Some(e) = wire::read(&mut r).await? {
        let of = |v: &Value| v["job"].as_str().unwrap_or("").to_owned();
        match e.kind.as_str() {
            "nuvora-where" => {
                let p = place(&app, &of(&e.data));
                wire::write(&mut w, "nuvora-where", json!({ "away": p.is_some(), "fallback": p.as_ref().is_some_and(|p| p.fallback), "to": p.map(|p| p.to) }), &[]).await?;
            }
            "transcribe" => asked = e.data,
            "audio-start" => pcm.clear(),
            "audio-chunk" => {
                rate = e.data["rate"].as_u64().unwrap_or(16000) as u32;
                if pcm.len() < LONGEST {
                    pcm.extend(e.sound);
                }
            }
            "audio-stop" => {
                let (job, t0) = (of(&asked), Instant::now());
                let p = place(&app, &job).context("this job runs here")?;
                let r = tokio::time::timeout(Duration::from_secs(60), hear(&app, &p, rate, &pcm, asked["language"].as_str().unwrap_or(""))).await.unwrap_or_else(|_| Err(anyhow::anyhow!("{} took too long", p.to)));
                note(&app, &job, &p, r.as_ref().err(), t0);
                match r {
                    Ok(t) => wire::write(&mut w, "transcript", json!({ "text": t }), &[]).await?,
                    Err(e) => wire::write(&mut w, "error", json!({ "text": format!("{e:#}") }), &[]).await?,
                }
                pcm.clear();
            }
            "synthesize" => {
                let (job, t0) = ("engine_voice", Instant::now());
                let p = place(&app, job).context("this job runs here")?;
                let work = async {
                    let mut s = tokio::time::timeout(Duration::from_secs(30), say(&app, &p, e.data["text"].as_str().unwrap_or(""), &e.data["voice"], e.data["speed"].as_f64().unwrap_or(1.0))).await.with_context(|| format!("{} took too long", p.to))??;
                    while let Some(c) = tokio::time::timeout(Duration::from_secs(30), s.next()).await.with_context(|| format!("{} took too long", p.to))? {
                        let (rate, pcm) = c?;
                        wire::write(&mut w, "audio-chunk", json!({ "rate": rate, "width": 2, "channels": 1 }), &pcm).await?;
                    }
                    anyhow::Ok(())
                };
                let r = work.await;
                note(&app, job, &p, r.as_ref().err(), t0);
                match r {
                    Ok(()) => wire::write(&mut w, "audio-stop", json!({}), &[]).await?,
                    Err(e) => wire::write(&mut w, "error", json!({ "text": format!("{e:#}") }), &[]).await?,
                }
            }
            "nuvora-spot" => {
                let p = place(&app, "engine_wake").context("this job runs here")?;
                let r = wake(&app, &p, e.data["words"].as_str().unwrap_or(""), &mut r, &mut w).await;
                note(&app, "engine_wake", &p, r.as_ref().err(), Instant::now());
                if let Err(e) = r {
                    wire::write(&mut w, "error", json!({ "text": format!("{e:#}") }), &[]).await?;
                }
                return Ok(());
            }
            _ => {}
        }
    }
    Ok(())
}
/// Sound from the microphone goes over, numbers of wake words come back, for as long as both sides want.
async fn wake(app: &App, p: &Place, words: &str, r: &mut (impl tokio::io::AsyncBufRead + Unpin), w: &mut (impl tokio::io::AsyncWrite + Unpin)) -> Result<()> {
    let t = target(app, p)?;
    if !at_home(&host_of(&t.url)) {
        bail!("{} is not in your own network, so the microphone stays off for it", t.name);
    }
    let up = http(app, &t).get(format!("{}/audio/wake", t.url)).header("connection", "Upgrade").header("upgrade", "websocket").header("sec-websocket-version", "13").header("sec-websocket-key", {
        let mut k = [0u8; 16];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut k).map_err(|_| anyhow::anyhow!("no random numbers"))?;
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, k)
    });
    let a = send_upgrade(&t, up).await?;
    let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(a, tokio_tungstenite::tungstenite::protocol::Role::Client, None).await;
    use tokio_tungstenite::tungstenite::Message as M;
    ws.send(M::text(words)).await?;
    // No sound is sent before the other side is ready, so this has to be waited for here. Loading a model takes a while.
    let ready = async {
        loop {
            if let M::Text(x) = ws.next().await.with_context(|| format!("{} ended the connection", t.name))?.map_err(|e| anyhow::anyhow!("{}: {e}", t.name))? {
                let v: Value = serde_json::from_str(&x).unwrap_or_default();
                match v["error"].as_str() {
                    Some(e) => bail!("{}: {e}", t.name),
                    None if v["ready"] == true => return Ok(v),
                    None => {}
                }
            }
        }
    };
    let v = tokio::time::timeout(Duration::from_secs(50), ready).await.with_context(|| format!("{} did not get ready", t.name))??;
    wire::write(w, "nuvora-ready", v, &[]).await?;
    let mut quiet = Instant::now();
    // Sound arrives ten times in a second. That is often enough to look at what came back.
    while let Some(e) = wire::read(r).await? {
        if e.kind == "audio-chunk" {
            tokio::time::timeout(Duration::from_secs(5), ws.send(M::binary(e.sound))).await.with_context(|| format!("{} stopped listening", t.name))??;
        }
        while let Some(m) = futures_util::FutureExt::now_or_never(ws.next()) {
            let m = m.with_context(|| format!("{} ended the connection", t.name))?.map_err(|e| anyhow::anyhow!("{}: {e}", t.name))?;
            quiet = Instant::now();
            if let M::Text(x) = m {
                let v: Value = serde_json::from_str(&x).unwrap_or_default();
                if let Some(e) = v["error"].as_str() {
                    bail!("{}: {e}", t.name);
                }
                wire::write(w, "nuvora-heard", v, &[]).await?;
            }
        }
        // The other side says that it is there every five seconds.
        if quiet.elapsed() > Duration::from_secs(20) {
            bail!("{} went away", t.name);
        }
    }
    Ok(())
}
async fn send_upgrade(p: &Provider, r: reqwest::RequestBuilder) -> Result<reqwest::Upgraded> {
    let r = p.sign(r).timeout(Duration::from_secs(3600 * 24 * 365)).send().await.map_err(|e| anyhow::anyhow!("{} does not answer: {}", p.name, e.without_url()))?;
    if r.status() != StatusCode::SWITCHING_PROTOCOLS {
        bail!("{} refused (HTTP {}). It needs NuvoraOS 0.6 and a token that allows AI.", p.name, r.status().as_u16());
    }
    r.upgrade().await.map_err(|e| anyhow::anyhow!("{}: {}", p.name, e.without_url()))
}

/// Text of a recording, for other machines and programs.
pub async fn transcriptions(mut form: Multipart) -> Result<Response, E> {
    let (mut file, mut language, mut plain) = (None, String::new(), false);
    while let Some(f) = form.next_field().await? {
        match f.name().unwrap_or("") {
            "file" => file = Some(f.bytes().await?),
            "language" => language = f.text().await?,
            "response_format" => plain = f.text().await? == "text",
            _ => {}
        }
    }
    let (rate, pcm) = common::wav::read_wav(&file.context("There is no file in this request.")?).context("Send the recording as a WAV file")?;
    if !(8000..=192_000).contains(&rate) {
        return Err(anyhow::anyhow!("Send the recording as a WAV file").into());
    }
    let pcm = common::wav::bytes(&pcm);
    let ask = wire::transcribe(wire::SPEECH, json!({ "language": short_code(&language), "here": true }), rate, &pcm);
    let text = tokio::time::timeout(Duration::from_secs(120), ask).await.map_err(|_| busy())?.map_err(|e| down(&e))?;
    let (kind, body) = if plain { ("text/plain; charset=utf-8", text) } else { ("application/json", json!({ "text": text }).to_string()) };
    Ok(Response::builder().header("content-type", kind).body(body.into())?)
}
fn down(e: &anyhow::Error) -> E {
    E(StatusCode::BAD_GATEWAY, format!("The voice assistant of this server did not answer: {e:#}"))
}
fn busy() -> E {
    E(StatusCode::GATEWAY_TIMEOUT, "The voice assistant of this server takes too long.".into())
}
#[derive(Deserialize)]
struct Say {
    input: String,
    #[serde(default)]
    voice: Value,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    speed: Option<f64>,
    #[serde(default)]
    response_format: String,
}
/// Speech as a WAV file or as bare samples, sent as it is made.
pub async fn speech(body: Bytes) -> Result<Response, E> {
    let s: Say = serde_json::from_slice(&body)?;
    let raw = s.response_format == "pcm";
    if s.input.trim().is_empty() || s.input.len() > 20_000 {
        return Err(anyhow::anyhow!("Give a text of up to 20,000 bytes.").into());
    }
    if !["", "wav", "pcm"].contains(&s.response_format.as_str()) {
        return Err(anyhow::anyhow!("This server makes wav and pcm.").into());
    }
    let begin = async {
        let (mut r, mut w) = wire::open(wire::SPEECH).await?;
        wire::write(&mut w, "synthesize", json!({ "text": s.input, "voice": { "name": s.voice.as_str(), "language": s.language }, "speed": s.speed, "here": true }), &[]).await?;
        let first = wire::spoken(&mut r).await?.context("it made no sound")?;
        anyhow::Ok((r, w, first))
    };
    let (r, w, first) = tokio::time::timeout(Duration::from_secs(60), begin).await.map_err(|_| busy())?.map_err(|e| down(&e))?;
    let head = if raw { vec![] } else { common::wav::endless(first.0) };
    let b = futures_util::stream::try_unfold((r, w, Some([head, first.1].concat())), |(mut r, w, now)| async move {
        let Some(now) = now else { return anyhow::Ok(None) };
        let next = wire::spoken(&mut r).await?.map(|x| x.1);
        Ok(Some((Bytes::from(now), (r, w, next))))
    });
    Ok(Response::builder().header("content-type", if raw { "audio/pcm" } else { "audio/wav" }).header("cache-control", "no-store").body(Body::from_stream(b))?)
}
/// Objects in a picture, found on this machine only.
pub async fn look(app: &App, body: Bytes) -> R {
    near(app, body).await.map(Json).map_err(|e| E(StatusCode::BAD_GATEWAY, format!("{e:#}")))
}
/// How many machines may leave their wake words to this one. Each needs a model of its own.
static GUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
pub async fn wake_for_others(ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(1 << 18).on_upgrade(|mut s| async move {
        let r = match GUESTS.try_acquire() {
            Ok(_place) => guest(&mut s).await,
            Err(_) => Err(anyhow::anyhow!("this server already listens for four others")),
        };
        if let Err(e) = r {
            let _ = s.send(Message::Text(json!({ "error": format!("{e:#}") }).to_string().into())).await;
        }
    })
}
async fn guest(s: &mut WebSocket) -> Result<()> {
    let Some(Ok(Message::Text(words))) = tokio::time::timeout(Duration::from_secs(10), s.recv()).await? else { bail!("send the words first") };
    let (r, mut w) = wire::open(wire::SPEECH).await.context("the voice assistant is not running")?;
    wire::write(&mut w, "nuvora-spot", json!({ "words": words.as_str(), "here": true }), &[]).await?;
    // Reading in a task of its own: a line must not be lost when sound arrives meanwhile.
    let (tx, mut heard) = tokio::sync::mpsc::channel::<Result<wire::Event>>(8);
    let reader = tokio::spawn(async move {
        let mut r = r;
        while let Some(e) = wire::read(&mut r).await.transpose() {
            let end = e.is_err();
            if tx.send(e).await.is_err() || end {
                break;
            }
        }
    });
    let mut beat = tokio::time::interval(Duration::from_secs(5));
    let work = async {
        loop {
            tokio::select! {
                e = heard.recv() => {
                    let e = e.context("the voice assistant ended")??;
                    match e.kind.as_str() {
                        "nuvora-ready" => s.send(Message::Text(json!({ "ready": true }).to_string().into())).await?,
                        "nuvora-heard" => s.send(Message::Text(json!({ "n": e.data["n"] }).to_string().into())).await?,
                        "error" => bail!("{}", e.data["text"].as_str().unwrap_or("it stopped with an error")),
                        _ => {}
                    }
                }
                m = tokio::time::timeout(Duration::from_secs(30), s.recv()) => match m.context("no sound arrives any more")? {
                    Some(Ok(Message::Binary(b))) => wire::write(&mut w, "audio-chunk", json!({ "rate": 16000, "width": 2, "channels": 1 }), &b).await?,
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return Ok(()),
                    _ => {}
                },
                _ = beat.tick() => s.send(Message::Ping(Bytes::new())).await?,
            }
        }
    };
    let r = work.await;
    reader.abort();
    r
}

/// Everything the page needs: jobs, choices, and how it went the last time.
async fn show(State(app): S) -> R {
    let all: Places = app.db.get("ai_places");
    let last = lock(&app.away.last).clone();
    let providers: Vec<Provider> = app.db.get("ai_providers");
    let has = |id: &str| installed(id).is_some_and(|i| i.enabled);
    let jobs: Vec<Value> = JOBS.iter().map(|(job, kinds)| {
        let p = all.get(*job).cloned().unwrap_or_default();
        // Whether what is sent stays in the owner's own network.
        let home = match p.kind.as_str() {
            "" => None,
            "wyoming" => Some(at_home(p.to.rsplit_once(':').map_or("", |x| x.0))),
            _ => target(&app, &p).ok().map(|t| at_home(&host_of(&t.url))),
        };
        json!({ "job": job, "kinds": kinds, "place": p, "home": home, "missing": !p.kind.is_empty() && home.is_none(), "last": last.get(*job).filter(|l| l["to"] == json!(p.to)), "here": has(if *job == "vision" { "npu-vision" } else { "voice" }) })
    }).collect();
    Ok(Json(json!({
        "jobs": jobs,
        "servers": crate::cluster::names(&app),
        "providers": providers.iter().map(|p| json!({ "name": p.name, "api": if p.anthropic() { "anthropic" } else { "openai" } })).collect::<Vec<_>>(),
    })))
}
#[derive(Deserialize)]
struct Choice {
    job: String,
    place: Place,
}
fn check(app: &App, job: &str, p: &Place) -> Result<()> {
    let (_, kinds) = JOBS.iter().find(|(j, _)| *j == job).context("There is no such job.")?;
    if p.kind.is_empty() {
        return Ok(());
    }
    if !kinds.contains(&p.kind.as_str()) {
        bail!("This job cannot run there.");
    }
    if p.model.len() > 200 || p.voice.len() > 200 {
        bail!("That name is too long.");
    }
    if p.kind == "wyoming" {
        let (h, port) = p.to.rsplit_once(':').context("Write the address like 192.168.1.20:10300")?;
        if h.is_empty() || h.contains(['/', ' ']) || port.parse::<u16>().is_err() {
            bail!("Write the address like 192.168.1.20:10300");
        }
        if !at_home(h) {
            bail!("This protocol has no encryption and no key, so it is only for your own network.");
        }
        return Ok(());
    }
    let t = target(app, p)?;
    if t.anthropic() && job != "vision" {
        bail!("Anthropic offers no speech. Choose a provider that speaks the OpenAI protocol.");
    }
    if job == "engine_wake" && !at_home(&host_of(&t.url)) {
        bail!("The microphone is always on for this job, so it only goes to a server in your own network.");
    }
    Ok(())
}
async fn choose(State(app): S, Json(mut c): Json<Choice>) -> R {
    c.place.to = c.place.to.trim().to_owned();
    check(&app, &c.job, &c.place)?;
    let mut all: Places = app.db.get("ai_places");
    if c.place.kind.is_empty() { all.remove(&c.job) } else { all.insert(c.job.clone(), c.place) };
    app.db.set("ai_places", &all)?;
    lock(&app.away.last).remove(&c.job);
    ok()
}
#[derive(Deserialize)]
struct Try {
    job: String,
}
/// Do the job once over there, with a sentence of our own.
async fn attempt(State(app): S, Json(t): Json<Try>) -> R {
    let p = place(&app, &t.job).context("This job runs on this server.")?;
    let t0 = Instant::now();
    let work = async {
        anyhow::Ok(match t.job.as_str() {
            "engine" | "engine_indic" => {
                let (text, lang) = if t.job == "engine" { ("What time is it?", "en") } else { ("कितने बजे हैं", "hi") };
                let (mut r, mut w) = wire::open(wire::SPEECH).await.context("The Voice app of this server says the test sentence, and it is not running")?;
                wire::write(&mut w, "synthesize", json!({ "text": text, "voice": { "language": lang }, "here": true }), &[]).await?;
                let (mut rate, mut pcm) = (16000, vec![]);
                while let Some((n, s)) = wire::spoken(&mut r).await? {
                    rate = n;
                    pcm.extend(s);
                }
                let t1 = Instant::now();
                let heard = hear(&app, &p, rate, &pcm, lang).await?;
                json!({ "said": text, "heard": heard, "ms": t1.elapsed().as_millis() as u64 })
            }
            "engine_voice" => {
                let mut s = say(&app, &p, "Hello from NuvoraOS.", &json!({ "language": "en" }), 1.0).await?;
                let mut long = 0.0;
                while let Some(c) = s.next().await {
                    let (rate, b) = c?;
                    long += b.len() as f64 / 2.0 / rate as f64;
                }
                if long < 0.3 {
                    bail!("it sent no sound");
                }
                json!({ "sound_s": (long * 10.0).round() / 10.0, "ms": t0.elapsed().as_millis() as u64 })
            }
            "engine_wake" | "vision" => {
                // Asking for the models costs nothing and shows that address and token are right.
                let x = target(&app, &p)?;
                send(&x, http(&app, &x).get(format!("{}/models", x.url))).await?;
                json!({ "ms": t0.elapsed().as_millis() as u64 })
            }
            _ => bail!("There is no such job."),
        })
    };
    let r = tokio::time::timeout(Duration::from_secs(90), work).await.unwrap_or_else(|_| Err(anyhow::anyhow!("{} took too long", p.to)));
    note(&app, &t.job, &p, r.as_ref().err(), t0);
    Ok(Json(r?))
}
/// Where a speech job last ran, when it is not here.
pub fn state(app: &App, job: &str) -> Option<Value> {
    let p = place(app, job)?;
    Some(json!({ "to": p.to, "fallback": p.fallback, "last": lock(&app.away.last).get(job) }))
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/ai/places", get(show).put(choose)).route("/ai/places/test", post(attempt))
}
pub fn unknown() -> E {
    not_found("That address")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_own_network_is_known() {
        for h in ["192.168.1.4", "10.0.0.2", "100.101.1.1", "127.0.0.1", "fd00::1", "[fe80::1]", "nas.local", "nas", "::ffff:192.168.1.1"] {
            assert!(at_home(h), "{h}");
        }
        for h in ["8.8.8.8", "api.openai.com", "2001:db8::1", "172.32.0.1", "", "local.example.com", "::ffff:8.8.8.8"] {
            assert!(!at_home(h), "{h}");
        }
    }
    #[test]
    fn a_model_can_only_name_known_things() {
        let v = named("Sure: [\"Person\", \"unicorn\", \"dog\", \"dog\"]").unwrap();
        assert_eq!(v.iter().map(|o| o["label"].as_str().unwrap()).collect::<Vec<_>>(), ["person", "dog"]);
        assert!(named("[]").unwrap().is_empty());
        assert!(named("a dog").is_err() && named("][").is_err() && named("[1]").is_err());
    }
}
