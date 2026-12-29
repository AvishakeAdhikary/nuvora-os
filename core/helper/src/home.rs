//! Talks to Home Assistant on this machine: makes the owner's account, and connects the voice services.
use crate::{Progress, apps};
use anyhow::{Context, Result, bail};
use common::proto::installed;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const BASE: &str = "http://127.0.0.1:8123";
const CLIENT: &str = "http://127.0.0.1:8123/";
const ID: &str = "homeassistant";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).build().into()
}
fn send(token: Option<&str>, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
    let auth = format!("Bearer {}", token.unwrap_or(""));
    let a = agent();
    let mut r = match body {
        None => a.get(format!("{BASE}{path}")).header("Authorization", &auth).call()?,
        Some(b) => a.post(format!("{BASE}{path}")).header("Authorization", &auth).send_json(b)?,
    };
    Ok((r.status().as_u16(), r.body_mut().read_json().unwrap_or(Value::Null)))
}
fn exchange(kind: &str, name: &str, value: &str) -> Result<Value> {
    let mut r = agent().post(format!("{BASE}/auth/token")).send_form([("client_id", CLIENT), ("grant_type", kind), (name, value)])?;
    let code = r.status();
    let v: Value = r.body_mut().read_json().unwrap_or(Value::Null);
    if v["access_token"].is_null() {
        bail!("Home Assistant refused the login (HTTP {code})");
    }
    Ok(v)
}
fn refresh_file() -> std::path::PathBuf {
    common::state_dir().join("secrets").join(ID).join("refresh")
}
/// A short-lived access token for this machine's own use.
fn token() -> Result<String> {
    let r = crate::vault::read(&refresh_file()).context("Home Assistant's account was not made by NuvoraOS, so it has to be connected by hand")?;
    Ok(exchange("refresh_token", "refresh_token", r.trim())?["access_token"].as_str().unwrap_or("").to_owned())
}

/// Wait until Home Assistant accepts our login. In recovery mode it answers requests but runs nothing.
fn ready(p: &mut Progress) -> Result<String> {
    let end = Instant::now() + Duration::from_secs(600);
    p.say("Waiting for Home Assistant", None);
    loop {
        let r = token().and_then(|t| Ok((send(Some(&t), "/api/config", None)?.1, t)));
        match r {
            Ok((v, t)) if v["state"] == "RUNNING" && v["recovery_mode"] != true => return Ok(t),
            Ok((v, _)) if v["recovery_mode"] == true => bail!("Home Assistant started in recovery mode. Its log says why"),
            Err(e) if Instant::now() > end => return Err(e),
            _ if Instant::now() > end => bail!("Home Assistant is still starting"),
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
    }
}

/// Make the owner's account as soon as Home Assistant can, so that nobody else on the network gets there first.
pub fn onboard(p: &mut Progress) -> Result<()> {
    if refresh_file().exists() {
        return ready(p).map(drop);
    }
    let end = Instant::now() + Duration::from_secs(2400);
    let steps = loop {
        // While it downloads itself, a placeholder page answers on the same port.
        if let Ok((200, v)) = send(None, "/api/onboarding", None) {
            if v.is_array() {
                break v;
            }
        }
        if Instant::now() > end {
            bail!("Home Assistant is still not ready. Look at its log, and at the free space on the card");
        }
        p.say("Home Assistant is downloading its parts. This takes a while the first time", Some(96));
        std::thread::sleep(Duration::from_secs(3));
    };
    let todo = |s: &str| steps.as_array().into_iter().flatten().any(|x| x["step"] == s && x["done"] == false);
    if !todo("user") {
        return Ok(());
    }
    p.say("Making your account", Some(97));
    let login = apps::login(ID)?;
    let (code, v) = send(None, "/api/onboarding/users", Some(&json!({ "client_id": CLIENT, "name": "Admin", "username": login["username"], "password": login["password"], "language": "en" })))?;
    let auth = v["auth_code"].as_str().with_context(|| format!("Home Assistant did not make the account (HTTP {code})"))?;
    let t = exchange("authorization_code", "code", auth)?;
    crate::vault::write(&refresh_file(), t["refresh_token"].as_str().context("no refresh token")?)?;
    let access = t["access_token"].as_str();
    std::thread::spawn(|| {
        // The warnings appear some time after the first start.
        for _ in 0..60 {
            std::thread::sleep(Duration::from_secs(10));
            if token().and_then(|t| quiet(&t)).unwrap_or(false) {
                std::thread::sleep(Duration::from_secs(60));
                let _ = token().and_then(|t| quiet(&t));
                return;
            }
        }
    });
    // Analytics stay off: finishing this step sends nothing.
    for (step, body) in [("core_config", json!({})), ("analytics", json!({})), ("integration", json!({ "client_id": CLIENT, "redirect_uri": CLIENT }))] {
        let (code, _) = send(access, &format!("/api/onboarding/{step}"), Some(&body))?;
        if code != 200 && code != 403 {
            bail!("Home Assistant's first setup stopped at {step} (HTTP {code})");
        }
    }
    let zone = std::fs::read_to_string("/data/nuvora/system/timezone").unwrap_or_default();
    if !zone.trim().is_empty() {
        let _ = Socket::open(access.unwrap_or(""))?.ask(json!({ "type": "config/core/update", "time_zone": zone.trim() }));
    }
    Ok(())
}

/// Home Assistant shows a warning on every system except its own, although its apps work here. It lets the owner
/// ignore such a warning, and this does it for them. Any other warning stays visible.
fn quiet(token: &str) -> Result<bool> {
    let mut s = Socket::open(token)?;
    let v = s.ask(json!({ "type": "repairs/list_issues" }))?;
    let mut seen = false;
    for i in v["issues"].as_array().into_iter().flatten() {
        if i["domain"] == "hassio" && matches!(i["issue_id"].as_str(), Some("unsupported_system_os" | "unsupported_system_network_manager")) {
            seen = true;
            if i["ignored"] != true {
                s.ask(json!({ "type": "repairs/ignore_issue", "domain": "hassio", "issue_id": i["issue_id"], "ignore": true }))?;
            }
        }
    }
    Ok(seen)
}

struct Socket {
    ws: tungstenite::WebSocket<std::net::TcpStream>,
    id: u64,
}
impl Socket {
    fn open(token: &str) -> Result<Socket> {
        let s = std::net::TcpStream::connect(("127.0.0.1", 8123))?;
        s.set_read_timeout(Some(Duration::from_secs(1200)))?;
        let (ws, _) = tungstenite::client("ws://127.0.0.1:8123/api/websocket", s).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut s = Socket { ws, id: 0 };
        s.read()?;
        s.ws.send(json!({ "type": "auth", "access_token": token }).to_string().into())?;
        if s.read()?["type"] != "auth_ok" {
            bail!("Home Assistant refused the login");
        }
        Ok(s)
    }
    fn read(&mut self) -> Result<Value> {
        loop {
            if let tungstenite::Message::Text(t) = self.ws.read()? {
                return Ok(serde_json::from_str(&t)?);
            }
        }
    }
    fn ask(&mut self, mut m: Value) -> Result<Value> {
        self.id += 1;
        m["id"] = json!(self.id);
        self.ws.send(m.to_string().into())?;
        loop {
            let v = self.read()?;
            if v["id"] == self.id && v["type"] == "result" {
                if v["success"] == true {
                    return Ok(v["result"].clone());
                }
                bail!("{}", v["error"]["message"].as_str().unwrap_or("Home Assistant refused"));
            }
        }
    }
    /// Home Assistant's Supervisor, for apps and system state.
    fn supervisor(&mut self, method: &str, endpoint: &str, data: Value) -> Result<Value> {
        self.ask(json!({ "type": "supervisor/api", "endpoint": endpoint, "method": method, "data": data, "timeout": 1100 }))
    }
}

/// Go through a setup dialog of an integration. Fields it asks for beyond `data` keep their defaults.
fn add(token: &str, handler: &str, data: Value) -> Result<bool> {
    let base = "/api/config/config_entries/flow";
    let (_, mut v) = send(Some(token), base, Some(&json!({ "handler": handler, "show_advanced_options": false })))?;
    let mut body = data;
    for _ in 0..5 {
        match v["type"].as_str() {
            Some("create_entry") => return Ok(true),
            Some("abort") if matches!(v["reason"].as_str(), Some("already_configured" | "already_configured_updates" | "single_instance_allowed")) => return Ok(false),
            Some("form") if v["errors"].as_object().is_none_or(|e| e.is_empty()) => {
                let id = v["flow_id"].as_str().context("no flow")?.to_owned();
                (_, v) = send(Some(token), &format!("{base}/{id}"), Some(&body))?;
                body = json!({});
            }
            _ => bail!("{handler}: {}", if v["errors"].is_null() { &v["reason"] } else { &v["errors"] }),
        }
    }
    bail!("{handler}: the setup did not finish")
}
/// Wait for an entity such as `stt.` whose name contains `word`.
fn entity(token: &str, prefix: &str, word: &str) -> Result<Value> {
    for _ in 0..40 {
        if let (200, v) = send(Some(token), "/api/states", None)? {
            if let Some(e) = v.as_array().into_iter().flatten().find(|e| e["entity_id"].as_str().is_some_and(|i| i.starts_with(prefix) && i.contains(word))) {
                return Ok(e["entity_id"].clone());
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    bail!("Home Assistant did not add {prefix}{word}")
}
fn waiting(port: u16) -> bool {
    (0..60).any(|n| {
        if n > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        apps::answers(port, "")
    })
}

/// Give Home Assistant the speech services and the speaker of the Voice app, and make them its default assistant.
pub fn link_voice(p: &mut Progress) -> Result<Value> {
    // A new microphone, an installation and the button can all ask for this at the same moment.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if installed(ID).is_none_or(|i| !i.enabled) || installed("voice").is_none_or(|i| !i.enabled) {
        bail!("Install Home Assistant and the Voice assistant first");
    }
    let (_, voice) = apps::get("voice")?;
    let lang = voice.settings.get("language").cloned().filter(|l| !l.is_empty()).unwrap_or_else(|| "en".into());
    onboard(p)?;
    let t = ready(p)?;
    let mut done = vec![];
    p.say("Connecting the speech service", None);
    if !waiting(10300) {
        bail!("The speech service does not answer. Look at the log of the Voice assistant");
    }
    if add(&t, "wyoming", json!({ "host": "127.0.0.1", "port": 10300 }))? {
        done.push("Speech recognition and speech output are connected".to_owned());
    }
    // The speaker part restarts when a microphone appears, so give it time to come back.
    if waiting(6053) {
        p.say("Connecting the speaker", None);
        if add(&t, "esphome", json!({ "host": "127.0.0.1", "port": 6053 }))? {
            done.push("The speaker and its microphone are connected".into());
        }
    } else {
        done.push("The speaker part does not answer yet, so only phones and browsers can speak with it. It is connected when you plug in a microphone".into());
    }
    let (stt, tts) = (entity(&t, "stt.", "nuvora")?, entity(&t, "tts.", "nuvora")?);
    let mut s = Socket::open(&t)?;
    let list = s.ask(json!({ "type": "assist_pipeline/pipeline/list" }))?;
    let old = list["pipelines"].as_array().into_iter().flatten().find(|x| x["name"] == "NuvoraOS").map(|x| x["id"].clone());
    let engine = engine(&t, p)?;
    let mut want = json!({ "name": "NuvoraOS", "language": lang, "conversation_engine": engine, "conversation_language": lang, "prefer_local_intents": true,
        "stt_engine": stt, "stt_language": lang, "tts_engine": tts, "tts_language": lang, "tts_voice": null, "wake_word_entity": null, "wake_word_id": null });
    let id = match old {
        Some(id) => {
            want["type"] = json!("assist_pipeline/pipeline/update");
            want["pipeline_id"] = id.clone();
            s.ask(want)?;
            id
        }
        None => {
            want["type"] = json!("assist_pipeline/pipeline/create");
            let v = s.ask(want)?;
            done.push("Home Assistant answers with NuvoraOS's own speech services".into());
            v["id"].clone()
        }
    };
    s.ask(json!({ "type": "assist_pipeline/pipeline/set_preferred", "pipeline_id": id }))?;
    if done.is_empty() {
        done.push("Everything is already connected".into());
    }
    Ok(json!(done))
}

const OWN: &str = "conversation.home_assistant";
fn agent_on() -> bool {
    crate::util::load::<Value>("agent.json")["on"] == true
}
/// The entity that answers. With the agent on, Home Assistant also gets the two connections the agent needs:
/// one to ask it, and one that lets it use what Home Assistant exposes to assistants.
fn engine(t: &str, p: &mut Progress) -> Result<Value> {
    if !agent_on() {
        return Ok(json!(OWN));
    }
    p.say("Connecting the agent", None);
    add(t, "mcp_server", json!({}))?;
    add(t, "wyoming", json!({ "host": "127.0.0.1", "port": 10301 }))?;
    entity(t, "conversation.", "nuvoraos")
}
/// Switch between the agent and Home Assistant's own assistant.
pub fn set_agent(on: bool, p: &mut Progress) -> Result<Value> {
    crate::util::save("agent.json", &json!({ "on": on }))?;
    if installed(ID).is_none_or(|i| !i.enabled) {
        return Ok(Value::Null);
    }
    if installed("voice").is_some_and(|i| i.enabled) {
        return link_voice(p);
    }
    // Without the Voice app, phones and browsers still use Home Assistant's preferred assistant.
    onboard(p)?;
    let t = ready(p)?;
    let e = engine(&t, p)?;
    let mut s = Socket::open(&t)?;
    let list = s.ask(json!({ "type": "assist_pipeline/pipeline/list" }))?;
    let mut x = list["pipelines"].as_array().into_iter().flatten().find(|x| x["id"] == list["preferred_pipeline"]).cloned().context("Home Assistant has no assistant yet")?;
    let id = x["id"].take();
    let o = x.as_object_mut().context("no assistant")?;
    o.remove("id");
    o.insert("type".into(), json!("assist_pipeline/pipeline/update"));
    o.insert("pipeline_id".into(), id);
    o.insert("conversation_engine".into(), e);
    o.insert("prefer_local_intents".into(), json!(on));
    s.ask(x)?;
    Ok(Value::Null)
}

fn words(s: &str) -> bool {
    !s.is_empty() && s.len() < 80 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
/// One request to Home Assistant's own MCP server. It only reaches what the owner exposed to assistants there.
fn mcp(t: &str, method: &str, params: &Value) -> Result<Value> {
    let ask = || -> Result<(u16, Value)> {
        let mut r = agent().post(format!("{BASE}/api/mcp/assist")).header("Authorization", &format!("Bearer {t}")).header("Accept", "application/json").send_json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))?;
        Ok((r.status().as_u16(), r.body_mut().read_json().unwrap_or(Value::Null)))
    };
    let (mut code, mut v) = ask()?;
    // The chat page can use tools while the agent is off, so the connection may not be there yet.
    if code == 404 && add(t, "mcp_server", json!({}))? {
        (code, v) = ask()?;
    }
    if let Some(e) = v["error"]["message"].as_str() {
        bail!("Home Assistant: {e}");
    }
    if code != 200 {
        bail!("Home Assistant does not offer its tools (HTTP {code})");
    }
    Ok(v["result"].clone())
}
/// `offer` returns everything it has at once: tools, resources, and its description of the house.
pub fn tool(method: &str, params: &Value) -> Result<Value> {
    match method {
        "tools/call" | "resources/read" => mcp(&token()?, method, params),
        "offer" => {
            let t = token()?;
            let tools = mcp(&t, "tools/list", &json!({}))?["tools"].clone();
            // Older versions have no resources, and the tools work without the rest.
            let resources = mcp(&t, "resources/list", &json!({})).map(|v| v["resources"].clone()).unwrap_or(json!([]));
            let prompts = mcp(&t, "prompts/list", &json!({})).map(|v| v["prompts"].clone()).unwrap_or(json!([]));
            let mut text = vec![];
            for p in prompts.as_array().into_iter().flatten() {
                if let Ok(v) = mcp(&t, "prompts/get", &json!({ "name": p["name"] })) {
                    text.extend(v["messages"].as_array().into_iter().flatten().filter_map(|m| m["content"]["text"].as_str()).map(str::to_owned));
                }
            }
            Ok(json!({ "tools": tools, "resources": resources, "prompts": prompts, "prompt": text.join("\n") }))
        }
        _ => bail!("not a tool request"),
    }
}
pub fn states() -> Result<Value> {
    Ok(send(Some(&token()?), "/api/states", None)?.1)
}
pub fn run(domain: &str, service: &str, data: &Value) -> Result<Value> {
    if !words(domain) || !words(service) {
        bail!("write the action like light.turn_on");
    }
    let data = if data.is_object() { data.clone() } else { json!({}) };
    match send(Some(&token()?), &format!("/api/services/{domain}/{service}"), Some(&data))? {
        (200, v) => Ok(v),
        (c, v) => bail!("Home Assistant refused {domain}.{service} (HTTP {c}): {}", v["message"].as_str().unwrap_or("")),
    }
}
pub fn automation(id: &str, config: &Value) -> Result<Value> {
    if !words(id) {
        bail!("an automation's id has lower-case letters, digits and underscores");
    }
    match send(Some(&token()?), &format!("/api/config/automation/config/{id}"), Some(config))? {
        (200, v) => Ok(v),
        (c, v) => bail!("Home Assistant refused the automation (HTTP {c}): {}", v["message"].as_str().unwrap_or("")),
    }
}

/// Plugging in a microphone or choosing another language is all the owner has to do: this tells Home Assistant.
pub fn link_later() {
    // Without our own account Home Assistant is still being installed, which connects them itself.
    if installed(ID).is_none_or(|i| !i.enabled) || !refresh_file().exists() {
        return;
    }
    std::thread::spawn(|| {
        for n in 0..3 {
            std::thread::sleep(Duration::from_secs(5 + 60 * n));
            match link_voice(&mut Progress::quiet()) {
                Ok(v) => return println!("voice: {v}"),
                Err(e) => eprintln!("voice: {e:#}"),
            }
        }
    });
}

/// State of the Supervisor and its apps, for the dashboard.
pub fn status() -> Result<Value> {
    let t = token()?;
    let _ = quiet(&t);
    let mut s = Socket::open(&t)?;
    let sup = s.supervisor("get", "/supervisor/info", json!({}))?;
    let res = s.supervisor("get", "/resolution/info", json!({}))?;
    let apps = s.supervisor("get", "/addons", json!({}))?;
    Ok(json!({ "supervisor": sup["version"], "healthy": sup["healthy"], "unhealthy": res["unhealthy"], "unsupported": res["unsupported"],
        "apps": apps["addons"].as_array().into_iter().flatten().map(|a| json!({ "slug": a["slug"], "name": a["name"], "state": a["state"], "version": a["version"] })).collect::<Vec<_>>() }))
}
/// Speak on the speaker of the Voice app.
pub fn announce(text: &str) -> Result<()> {
    let t = token()?;
    let e = entity(&t, "assist_satellite.", "")?;
    match send(Some(&t), "/api/services/assist_satellite/announce", Some(&json!({ "entity_id": e, "message": text })))? {
        (200, _) => Ok(()),
        (c, v) => bail!("Home Assistant did not speak (HTTP {c}): {}", v["message"].as_str().unwrap_or("")),
    }
}
