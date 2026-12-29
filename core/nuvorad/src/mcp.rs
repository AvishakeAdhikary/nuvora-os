//! Model Context Protocol server, so an assistant can read status and, if allowed, act.
//! Tokens with the `mcp-read` scope only see the reading tools.
use crate::rights::{DO, Rights, SEE};
use crate::{App, helper};
use anyhow::{Result, bail};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::post};
use common::proto::Request;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn tools(act: bool) -> Value {
    let id = json!({ "type": "object", "properties": { "id": { "type": "string", "description": "App id, as given by list_apps" } }, "required": ["id"] });
    let none = json!({ "type": "object", "properties": {} });
    let mut v = vec![
        json!({ "name": "status", "description": "Processor, memory, temperature, storage and network readings", "inputSchema": none }),
        json!({ "name": "alerts", "description": "Current problems", "inputSchema": none }),
        json!({ "name": "list_apps", "description": "Installed apps and their state", "inputSchema": none }),
    ];
    if act {
        for (n, d) in [("start_app", "Start an installed app"), ("stop_app", "Stop an installed app"), ("restart_app", "Restart an installed app"), ("back_up_app", "Back up an installed app now")] {
            v.push(json!({ "name": n, "description": d, "inputSchema": id }));
        }
    }
    json!(v)
}
pub async fn call(app: &Arc<App>, name: &str, args: &Value, act: bool, rights: &Rights) -> Result<Value> {
    let id = args["id"].as_str().unwrap_or("").to_owned();
    if matches!(name, "start_app" | "stop_app" | "restart_app") && rights.app(&id) < DO || name == "back_up_app" && rights.level("backups") < DO {
        bail!("this account is not allowed to do that");
    }
    Ok(match name {
        "status" => crate::system::overview(app).await,
        "alerts" => json!(crate::system::alerts(app).await),
        "list_apps" => {
            let v = crate::apps::all().await?;
            v.into_iter().filter(|a| !a["installed"].is_null() && rights.app(a["id"].as_str().unwrap_or("")) >= SEE).map(|a| json!({ "id": a["id"], "name": a["name"], "state": a["state"], "memory": a["memory"], "version": a["installed"]["version"] })).collect()
        }
        "start_app" | "stop_app" | "restart_app" if act => {
            helper(Request::AppAction { id, action: crate::system::parse_action(name.trim_end_matches("_app"))? }).await?;
            json!("done")
        }
        "back_up_app" if act => {
            let b: Value = app.db.get("backup");
            helper(Request::BackupRun { id, dest: b["dest"].as_str().unwrap_or("").into(), keep: b["keep"].as_u64().unwrap_or(3) as u32 }).await?
        }
        _ => bail!("no tool called {name}"),
    })
}
async fn mcp(State(app): State<Arc<App>>, h: HeaderMap, Json(m): Json<Value>) -> Response {
    let Some((scope, w)) = crate::auth::token(&app, &h).filter(|(s, _)| s.starts_with("mcp-")) else {
        return (StatusCode::UNAUTHORIZED, [("www-authenticate", "Bearer")]).into_response();
    };
    let act = scope == "mcp-act";
    let Some(id) = m.get("id").filter(|i| !i.is_null()).cloned() else { return StatusCode::ACCEPTED.into_response() };
    let p = &m["params"];
    let r = match m["method"].as_str().unwrap_or("") {
        "initialize" => json!({ "protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": { "tools": {} }, "serverInfo": { "name": "NuvoraOS", "version": common::release("NUVORA_VERSION") } }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools(act) }),
        "tools/call" => {
            let tool = p["name"].as_str().unwrap_or("");
            let r = call(&app, tool, &p["arguments"], act, &w.rights).await;
            app.db.audit(&w.name, "mcp", &format!("tool {}", tool.chars().take(40).collect::<String>()), if r.is_ok() { 200 } else { 400 });
            match r {
                Ok(v) => json!({ "content": [{ "type": "text", "text": v.to_string() }] }),
                Err(e) => json!({ "isError": true, "content": [{ "type": "text", "text": format!("{e:#}") }] }),
            }
        }
        _ => return Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "unknown method" } })).into_response(),
    };
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": r })).into_response()
}
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/mcp", post(mcp))
}
