//! Makes the first account of apps that would otherwise give it to whoever opens them first.
use crate::apps;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn ask(base: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
    let a: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).build().into();
    let mut r = match body {
        None => a.get(format!("{base}{path}")).call()?,
        Some(b) => a.post(format!("{base}{path}")).send_json(b)?,
    };
    Ok((r.status().as_u16(), r.body_mut().read_json().unwrap_or(Value::Null)))
}
fn must(base: &str, path: &str, body: &Value) -> Result<Value> {
    match ask(base, path, Some(body))? {
        (200..=299, v) => Ok(v),
        (code, v) => bail!("{path}: HTTP {code} {}", v["message"].as_str().unwrap_or("")),
    }
}
/// The apps answer their health check a little before they accept a setup request.
fn until<T>(mut f: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let end = Instant::now() + Duration::from_secs(180);
    loop {
        match f() {
            Ok(Some(v)) => return Ok(v),
            Err(e) if Instant::now() > end => return Err(e),
            _ if Instant::now() > end => bail!("the app is still starting"),
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
    }
}
pub fn make(id: &str) -> Result<()> {
    if !matches!(id, "jellyfin" | "immich") {
        return Ok(());
    }
    let base = format!("http://127.0.0.1:{}", apps::get(id)?.0.port.context("no port")?);
    let login = apps::login(id)?;
    if id == "immich" {
        // Data from an earlier installation keeps its accounts.
        let v = until(|| Ok(ask(&base, "/api/server/config", None).ok().filter(|r| r.0 == 200).map(|r| r.1)))?;
        if v["isInitialized"] != true {
            must(&base, "/api/auth/admin-sign-up", &json!({ "email": login["username"], "password": login["password"], "name": "Admin" }))?;
        }
        return Ok(());
    }
    let info = until(|| Ok(ask(&base, "/System/Info/Public", None).ok().filter(|r| r.0 == 200).map(|r| r.1)))?;
    if info["StartupWizardCompleted"] == true {
        return Ok(());
    }
    // It answers "503" for a while after its database is ready.
    until(|| must(&base, "/Startup/Configuration", &json!({ "UICulture": "en-US", "MetadataCountryCode": "US", "PreferredMetadataLanguage": "en" })).map(Some))?;
    // Reading the first user creates it.
    until(|| Ok((ask(&base, "/Startup/User", None)?.0 == 200).then_some(())))?;
    must(&base, "/Startup/User", &json!({ "Name": login["username"], "Password": login["password"] }))?;
    for (name, kind) in [("Movies", "movies"), ("Shows", "tvshows"), ("Music", "music")] {
        must(&base, &format!("/Library/VirtualFolders?name={name}&collectionType={kind}&refreshLibrary=false"), &json!({ "LibraryOptions": { "PathInfos": [{ "Path": format!("/media/{name}") }] } }))?;
    }
    must(&base, "/Startup/Complete", &json!({})).map(drop)
}
