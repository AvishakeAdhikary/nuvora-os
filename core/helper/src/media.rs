//! Connects the media apps to each other through their own APIs, as HomeDroid's media stack did.
use crate::{Progress, apps};
use anyhow::{Context, Result, bail};
use common::proto::installed;
use serde_json::{Value, json};

struct Api {
    base: String,
    key: String,
}
impl Api {
    fn new(id: &str, version: &str) -> Result<Api> {
        let (app, _) = apps::get(id)?;
        let key = std::fs::read_to_string(common::state_dir().join("secrets").join(id).join("api"))?;
        Ok(Api { base: format!("http://127.0.0.1:{}/api/{version}", app.port.context("no port")?), key })
    }
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(60))).http_status_as_error(false).build().into()
    }
    fn get(&self, path: &str) -> Result<Value> {
        let mut r = Self::agent().get(format!("{}/{path}", self.base)).header("X-Api-Key", &self.key).call()?;
        if !r.status().is_success() {
            bail!("{path}: HTTP {}", r.status());
        }
        Ok(r.body_mut().read_json()?)
    }
    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let mut r = Self::agent().post(format!("{}/{path}", self.base)).header("X-Api-Key", &self.key).send_json(body)?;
        let ok = r.status().is_success();
        let v: Value = r.body_mut().read_json().unwrap_or(Value::Null);
        if !ok {
            let why = v[0]["errorMessage"].as_str().or(v["message"].as_str()).unwrap_or("refused").to_owned();
            bail!("{path}: {why}");
        }
        Ok(v)
    }
    fn has(&self, path: &str, name: &str) -> Result<bool> {
        Ok(self.get(path)?.as_array().into_iter().flatten().any(|x| x["name"] == name || x["path"] == name))
    }
}
fn fields(list: &[(&str, Value)]) -> Value {
    list.iter().map(|(n, v)| json!({ "name": n, "value": v })).collect()
}

pub fn link(p: &mut Progress) -> Result<Value> {
    let mut done = vec![];
    let have = |id: &str| installed(id).is_some_and(|i| i.enabled);
    let media = common::media_dir();
    let qbt = if have("qbittorrent") { Some(apps::login("qbittorrent")?) } else { None };
    for (id, name, folder, category) in [("radarr", "Radarr", "Movies", "movieCategory"), ("sonarr", "Sonarr", "Shows", "tvCategory")] {
        if !have(id) {
            continue;
        }
        p.say(format!("Setting up {name}"), None);
        let api = Api::new(id, "v3")?;
        let dir = media.join(folder).to_string_lossy().into_owned();
        if !api.has("rootfolder", &dir)? && !api.has("rootfolder", &format!("{dir}/"))? {
            api.post("rootfolder", &json!({ "path": dir }))?;
            done.push(format!("{name} saves to {folder}"));
        }
        if let Some(q) = &qbt {
            if !api.has("downloadclient", "qBittorrent")? {
                api.post("downloadclient", &json!({
                    "enable": true, "protocol": "torrent", "priority": 1, "removeCompletedDownloads": true, "removeFailedDownloads": true,
                    "name": "qBittorrent", "implementation": "QBittorrent", "configContract": "QBittorrentSettings", "tags": [],
                    "fields": fields(&[("host", json!("127.0.0.1")), ("port", json!(8081)), ("username", q["username"].clone()), ("password", q["password"].clone()), (category, json!(id))]),
                }))?;
                done.push(format!("{name} downloads with qBittorrent"));
            }
        }
        if have("prowlarr") {
            let pr = Api::new("prowlarr", "v1")?;
            if !pr.has("applications", name)? {
                pr.post("applications", &json!({
                    "name": name, "implementation": name, "configContract": format!("{name}Settings"), "syncLevel": "fullSync", "tags": [],
                    "fields": fields(&[("prowlarrUrl", json!("http://127.0.0.1:9696")), ("baseUrl", json!(api.base.trim_end_matches("/api/v3"))), ("apiKey", json!(api.key))]),
                }))?;
                done.push(format!("Prowlarr sends indexers to {name}"));
            }
        }
    }
    if have("prowlarr") && have("flaresolverr") {
        let pr = Api::new("prowlarr", "v1")?;
        if !pr.has("indexerProxy", "FlareSolverr")? {
            // Prowlarr sends only indexers with this tag through the solver.
            let tag = match pr.get("tag")?.as_array().into_iter().flatten().find(|t| t["label"] == "flaresolverr") {
                Some(t) => t["id"].clone(),
                None => pr.post("tag", &json!({ "label": "flaresolverr" }))?["id"].clone(),
            };
            pr.post("indexerProxy", &json!({
                "name": "FlareSolverr", "implementation": "FlareSolverr", "configContract": "FlareSolverrSettings", "tags": [tag],
                "fields": fields(&[("host", json!("http://127.0.0.1:8191/")), ("requestTimeout", json!(120))]),
            }))?;
            done.push("Prowlarr uses FlareSolverr for indexers with the tag flaresolverr".into());
        }
    }
    if have("seerr") {
        let f = apps::home("seerr").join("data/config/settings.json");
        let s: Value = std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if s["public"]["initialized"] == true {
            let seerr = Api { base: "http://127.0.0.1:5055/api/v1".into(), key: s["main"]["apiKey"].as_str().unwrap_or("").into() };
            for (id, name, folder) in [("radarr", "Radarr", "Movies"), ("sonarr", "Sonarr", "Shows")] {
                if !have(id) || seerr.has(&format!("settings/{id}"), name)? {
                    continue;
                }
                let api = Api::new(id, "v3")?;
                let q = api.get("qualityprofile")?[0].clone();
                let mut body = json!({
                    "name": name, "hostname": "127.0.0.1", "port": if id == "radarr" { 7878 } else { 8989 }, "apiKey": api.key, "useSsl": false,
                    "activeProfileId": q["id"], "activeProfileName": q["name"], "activeDirectory": media.join(folder), "is4k": false, "isDefault": true,
                    "syncEnabled": true, "preventSearch": false, "tags": [],
                });
                if id == "radarr" {
                    body["minimumAvailability"] = json!("released");
                } else {
                    body["enableSeasonFolders"] = json!(true);
                }
                seerr.post(&format!("settings/{id}"), &body)?;
                done.push(format!("Jellyseerr sends requests to {name}"));
            }
        } else {
            done.push("Open Jellyseerr and sign in with Jellyfin, then run this again to connect it".into());
        }
    }
    if done.is_empty() {
        done.push("Everything is already connected".into());
    }
    Ok(json!(done))
}
