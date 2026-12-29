//! One turn with a language model, over the OpenAI or the Anthropic protocol, with tools and streaming.
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Provider {
    pub name: String,
    /// Base address of the API, ending in `/v1`.
    pub url: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub model: String,
    /// `openai` (also the default) or `anthropic`.
    #[serde(default)]
    pub api: String,
    /// For a server with an authority of its own.
    #[serde(skip)]
    pub http: Option<reqwest::Client>,
}
impl Provider {
    pub fn anthropic(&self) -> bool {
        self.api == "anthropic"
    }
    pub fn sign(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.anthropic() {
            r.header("x-api-key", &self.key).header("anthropic-version", "2023-06-01")
        } else if self.key.is_empty() {
            r
        } else {
            r.bearer_auth(&self.key)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
}
#[derive(Debug, Clone)]
pub enum Msg {
    User(String),
    /// A question about a JPEG picture.
    Picture(String, axum::body::Bytes),
    /// `raw` holds Anthropic's own content blocks, which have to go back unchanged.
    Assistant { text: String, calls: Vec<Call>, raw: Value },
    /// Id, text and whether it worked, one for each call before.
    Results(Vec<(String, String, bool)>),
}
#[derive(Debug, Clone)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct Limits {
    pub max_tokens: u32,
    /// Absent leaves it to the provider. Some models refuse any other value than their own.
    pub temperature: Option<f32>,
}
#[derive(Debug, Default)]
pub struct Turn {
    pub text: String,
    pub calls: Vec<Call>,
    pub raw: Value,
    /// The answer was cut off at the length limit.
    pub cut: bool,
}

fn picture_kind(b: &[u8]) -> &'static str {
    if b.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" }
}
fn body(p: &Provider, system: &str, msgs: &[Msg], tools: &[Tool], l: Limits) -> Value {
    let mut b = json!({ "model": p.model, "stream": true, "max_tokens": l.max_tokens.max(1) });
    if let Some(t) = l.temperature {
        b["temperature"] = json!(t);
    }
    let mut out: Vec<Value> = vec![];
    if p.anthropic() {
        if !system.is_empty() {
            b["system"] = json!(system);
        }
        for m in msgs {
            out.push(match m {
                Msg::User(t) => json!({ "role": "user", "content": t }),
                Msg::Picture(t, b) => json!({ "role": "user", "content": [{ "type": "image", "source": { "type": "base64", "media_type": picture_kind(b), "data": B64.encode(b) } }, { "type": "text", "text": t }] }),
                Msg::Assistant { raw, .. } if raw.is_array() => json!({ "role": "assistant", "content": raw }),
                Msg::Assistant { text, calls, .. } => {
                    let mut c: Vec<Value> = if text.is_empty() { vec![] } else { vec![json!({ "type": "text", "text": text })] };
                    c.extend(calls.iter().map(|c| json!({ "type": "tool_use", "id": c.id, "name": c.name, "input": c.args })));
                    json!({ "role": "assistant", "content": c })
                }
                Msg::Results(r) => json!({ "role": "user", "content": r.iter().map(|(id, t, ok)| json!({ "type": "tool_result", "tool_use_id": id, "content": t, "is_error": !ok })).collect::<Vec<_>>() }),
            });
        }
        if !tools.is_empty() {
            b["tools"] = tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect();
        }
    } else {
        if !system.is_empty() {
            out.push(json!({ "role": "system", "content": system }));
        }
        for m in msgs {
            match m {
                Msg::User(t) => out.push(json!({ "role": "user", "content": t })),
                Msg::Picture(t, b) => out.push(json!({ "role": "user", "content": [{ "type": "text", "text": t }, { "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", picture_kind(b), B64.encode(b)) } }] })),
                Msg::Assistant { text, calls, .. } => {
                    let mut a = json!({ "role": "assistant", "content": text });
                    if !calls.is_empty() {
                        a["tool_calls"] = calls.iter().map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.args.to_string() } })).collect();
                    }
                    out.push(a);
                }
                Msg::Results(r) => out.extend(r.iter().map(|(id, t, _)| json!({ "role": "tool", "tool_call_id": id, "content": t }))),
            }
        }
        if !tools.is_empty() {
            b["tools"] = tools.iter().map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } })).collect();
        }
    }
    b["messages"] = json!(out);
    b
}

/// Puts the pieces of a streamed answer together.
#[derive(Default)]
struct Reader {
    anthropic: bool,
    text: String,
    /// OpenAI: id, name and arguments of each call. Anthropic: whole blocks, with the JSON text of a tool's input.
    calls: BTreeMap<u64, (String, String, String)>,
    blocks: BTreeMap<u64, (Value, String)>,
    cut: bool,
}
impl Reader {
    /// Returns new text, if any.
    fn take(&mut self, v: &Value) -> Result<Option<String>> {
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            bail!("{}", e["message"].as_str().or(e.as_str()).unwrap_or("the model stopped with an error"));
        }
        if self.anthropic {
            let i = v["index"].as_u64().unwrap_or(0);
            match v["type"].as_str().unwrap_or("") {
                "content_block_start" => {
                    self.blocks.insert(i, (v["content_block"].clone(), String::new()));
                }
                "content_block_delta" => {
                    let (b, input) = self.blocks.entry(i).or_default();
                    let d = &v["delta"];
                    let mut add = |k: &str| {
                        let more = d[k].as_str().unwrap_or("").to_owned();
                        b[k] = json!(format!("{}{more}", b[k].as_str().unwrap_or("")));
                        more
                    };
                    match d["type"].as_str().unwrap_or("") {
                        "text_delta" => return Ok(Some(add("text"))),
                        "thinking_delta" => drop(add("thinking")),
                        "signature_delta" => drop(add("signature")),
                        "input_json_delta" => input.push_str(d["partial_json"].as_str().unwrap_or("")),
                        _ => {}
                    }
                }
                "message_delta" => self.cut |= v["delta"]["stop_reason"] == "max_tokens",
                _ => {}
            }
            return Ok(None);
        }
        let c = &v["choices"][0];
        self.cut |= c["finish_reason"] == "length";
        for t in c["delta"]["tool_calls"].as_array().into_iter().flatten() {
            let (id, name, args) = self.calls.entry(t["index"].as_u64().unwrap_or(0)).or_default();
            let f = &t["function"];
            id.push_str(t["id"].as_str().unwrap_or(""));
            name.push_str(f["name"].as_str().unwrap_or(""));
            args.push_str(f["arguments"].as_str().unwrap_or(""));
        }
        Ok(c["delta"]["content"].as_str().filter(|t| !t.is_empty()).map(|t| {
            self.text.push_str(t);
            t.to_owned()
        }))
    }
    fn end(self) -> Turn {
        let args = |s: &str| if s.trim().is_empty() { json!({}) } else { serde_json::from_str(s).unwrap_or_else(|_| json!({ "_unreadable": s })) };
        if !self.anthropic {
            let calls = self.calls.into_values().enumerate().filter(|(_, c)| !c.1.is_empty()).map(|(n, (id, name, a))| Call { id: if id.is_empty() { format!("call_{n}") } else { id }, name, args: args(&a) }).collect();
            return Turn { text: self.text, calls, raw: Value::Null, cut: self.cut };
        }
        let (mut t, mut raw) = (Turn { cut: self.cut, ..Default::default() }, vec![]);
        for (mut b, input) in self.blocks.into_values() {
            match b["type"].as_str().unwrap_or("") {
                "text" => {
                    let s = b["text"].as_str().unwrap_or("");
                    // The API refuses empty texts in a request.
                    if s.is_empty() {
                        continue;
                    }
                    t.text.push_str(s);
                }
                "tool_use" => {
                    b["input"] = if input.is_empty() && b["input"].is_object() { b["input"].clone() } else { args(&input) };
                    t.calls.push(Call { id: b["id"].as_str().unwrap_or("").into(), name: b["name"].as_str().unwrap_or("").into(), args: b["input"].clone() });
                }
                _ => {}
            }
            raw.push(b);
        }
        t.raw = json!(raw);
        t
    }
}

/// Ask once. `say` gets the text as it arrives and returns false to stop.
pub async fn turn(http: &reqwest::Client, p: &Provider, system: &str, msgs: &[Msg], tools: &[Tool], l: Limits, mut say: impl FnMut(&str) -> bool) -> Result<Turn> {
    let mut b = body(p, system, msgs, tools, l);
    let url = format!("{}/{}", p.url, if p.anthropic() { "messages" } else { "chat/completions" });
    let mut tries = 0;
    let r = loop {
        let r = p.sign(p.http.as_ref().unwrap_or(http).post(&url)).json(&b).send().await.map_err(|e| anyhow::anyhow!("The model is not reachable: {}", e.without_url()))?;
        if r.status().is_success() {
            break r;
        }
        let code = r.status();
        let t = r.text().await.unwrap_or_default();
        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        let why = v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()).unwrap_or("no reason given").to_owned();
        tries += 1;
        let o = b.as_object_mut().context("no request")?;
        // Newer OpenAI models want another name for the limit, and some models take no temperature.
        if tries < 3 && code == 400 && why.contains("max_completion_tokens") && o.contains_key("max_tokens") {
            let n = o.remove("max_tokens").unwrap_or_default();
            o.insert("max_completion_tokens".into(), n);
            continue;
        }
        if tries < 3 && code == 400 && why.contains("temperature") && o.remove("temperature").is_some() {
            continue;
        }
        bail!("The model refused (HTTP {}): {}", code.as_u16(), why.chars().take(300).collect::<String>());
    };
    let mut rd = Reader { anthropic: p.anthropic(), ..Default::default() };
    let (mut s, mut rest) = (r.bytes_stream(), Vec::<u8>::new());
    'all: while let Some(c) = s.next().await {
        rest.extend(c.map_err(|e| anyhow::anyhow!("The answer was cut off: {}", e.without_url()))?);
        while let Some(n) = rest.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = rest.drain(..=n).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(d) = line.trim().strip_prefix("data:").map(str::trim) else { continue };
            if d == "[DONE]" {
                break 'all;
            }
            if let Ok(v) = serde_json::from_str::<Value>(d) {
                if let Some(t) = rd.take(&v)? {
                    if !say(&t) {
                        bail!("stopped");
                    }
                }
            }
        }
        if rest.len() > 4 << 20 {
            bail!("the model sent a line that is too long");
        }
    }
    Ok(rd.end())
}

/// A tool's name as every provider accepts it.
pub fn clean_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(60).collect();
    if n.is_empty() { "tool".into() } else { n }
}
/// Providers want an object schema, even for a tool without arguments.
pub fn clean_schema(s: &Value) -> Value {
    let mut m = s.as_object().cloned().unwrap_or_default();
    m.insert("type".into(), json!("object"));
    if !m.get("properties").is_some_and(Value::is_object) {
        m.insert("properties".into(), Value::Object(Map::new()));
    }
    m.remove("$schema");
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn provider(api: &str) -> Provider {
        Provider { model: "m".into(), api: api.into(), ..Default::default() }
    }
    #[test]
    fn openai_answers_are_put_together() {
        let mut r = Reader::default();
        assert_eq!(r.take(&json!({ "choices": [{ "delta": { "content": "Hi" } }] })).unwrap().unwrap(), "Hi");
        for d in [json!({ "index": 0, "id": "a", "function": { "name": "light", "arguments": "{\"on\"" } }), json!({ "index": 0, "function": { "arguments": ":true}" } }), json!({ "index": 1, "id": "b", "function": { "name": "time", "arguments": "" } })] {
            r.take(&json!({ "choices": [{ "delta": { "tool_calls": [d] } }] })).unwrap();
        }
        let t = r.end();
        assert_eq!(t.text, "Hi");
        assert_eq!(t.calls, [Call { id: "a".into(), name: "light".into(), args: json!({ "on": true }) }, Call { id: "b".into(), name: "time".into(), args: json!({}) }]);
    }
    #[test]
    fn anthropic_blocks_go_back_unchanged() {
        let mut r = Reader { anthropic: true, ..Default::default() };
        for v in [
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "", "signature": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "hm" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "sig" } }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "tool_use", "id": "t1", "name": "light", "input": {} } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "{\"on\":" } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "true}" } }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" } }),
        ] {
            assert!(r.take(&v).unwrap().is_none());
        }
        let t = r.end();
        assert_eq!(t.calls[0].args, json!({ "on": true }));
        assert_eq!(t.raw[0], json!({ "type": "thinking", "thinking": "hm", "signature": "sig" }));
        let m = [Msg::User("x".into()), Msg::Assistant { text: t.text, calls: t.calls, raw: t.raw }, Msg::Results(vec![("t1".into(), "done".into(), true)])];
        let b = body(&provider("anthropic"), "sys", &m, &[], Limits::default());
        assert_eq!((&b["system"], &b["messages"][1]["content"][1]["input"]["on"], &b["messages"][2]["content"][0]["tool_use_id"]), (&json!("sys"), &json!(true), &json!("t1")));
    }
    #[test]
    fn openai_gets_arguments_as_text() {
        let m = [Msg::Assistant { text: String::new(), calls: vec![Call { id: "a".into(), name: "n".into(), args: json!({ "q": 1 }) }], raw: Value::Null }, Msg::Results(vec![("a".into(), "r".into(), true)])];
        let b = body(&provider(""), "s", &m, &[Tool { name: "n".into(), description: String::new(), schema: clean_schema(&Value::Null) }], Limits::default());
        assert_eq!(b["messages"][1]["tool_calls"][0]["function"]["arguments"], "{\"q\":1}");
        assert_eq!(b["messages"][2]["role"], "tool");
        assert_eq!(b["tools"][0]["function"]["parameters"], json!({ "type": "object", "properties": {} }));
        assert!(b.get("temperature").is_none());
    }
    #[test]
    fn errors_in_a_stream_are_errors() {
        assert!(Reader::default().take(&json!({ "error": { "message": "overloaded" } })).unwrap_err().to_string().contains("overloaded"));
    }
}
