//! Who may do what. Every API address is listed in [`TABLE`] with the permission it needs. An
//! address that is not listed is refused, and a test compares the table with the program's routes.
use anyhow::{Result, bail};
use axum::http::Method;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SEE: u8 = 1;
pub const DO: u8 = 2;

/// Parts of the server that a group can see (1) or change (2).
pub const AREAS: [&str; 13] = ["apps", "files", "storage", "backups", "network", "sites", "home", "ai", "system", "logs", "updates", "users", "terminal"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Need {
    /// Works without signing in.
    Open,
    /// Any account.
    Signed,
    /// Any account, but signed in as a person and not with a token.
    Person,
    See(&'static str),
    Do(&'static str),
    /// The app named in the address.
    DoApp,
    /// Holds or gives away control over the whole server.
    Owner,
}
use Need::*;

const R: &[Method] = &[Method::GET, Method::HEAD];
const W: &[Method] = &[Method::POST, Method::PUT, Method::DELETE, Method::PATCH];
const ANY: &[Method] = &[Method::GET, Method::HEAD, Method::POST, Method::PUT, Method::DELETE, Method::PATCH];

/// `(methods, address, permission)`. The first line that fits counts.
#[rustfmt::skip]
pub const TABLE: &[(&[Method], &str, Need)] = &[
    (R, "/health", Open), (R, "/nuvora-ca.crt", Open), (R, "/me", Open), (W, "/login", Open), (W, "/setup", Open),
    (W, "/login/code", Open), (W, "/login/passkey-start", Open), (W, "/login/passkey", Open),
    (ANY, "/share/join/{code}", Open),
    (W, "/logout", Signed), (W, "/password", Person), (ANY, "/ui", Signed),
    // Users
    (R, "/accounts", See("users")), (W, "/accounts", Do("users")), (W, "/accounts/{id}", Do("users")),
    (W, "/groups", Do("users")), (W, "/groups/{id}", Do("users")),
    (R, "/audit", See("users")), (R, "/audit/check", See("users")),
    // Everybody manages their own; the handlers check whose it is.
    (R, "/mine", Person), (W, "/second/start", Person), (W, "/second", Person), (W, "/second/codes", Person),
    (W, "/passkeys/start", Person), (W, "/passkeys", Person), (W, "/passkeys/{id}", Person),
    (ANY, "/confirm", Person), (W, "/confirm/start", Person), (W, "/confirm/passkey", Person),
    (W, "/sessions/{id}", Person), (W, "/tokens", Person), (W, "/tokens/{id}", Person), (W, "/mine/access", Person),
    (R, "/vault", Do("system")), (W, "/vault/key", Owner), (W, "/vault/recover", Owner),
    // Overview
    (R, "/overview", Signed), (R, "/history", Signed), (R, "/hardware", Signed), (R, "/alerts", Signed), (R, "/events", Signed), (R, "/jobs", Signed),
    // Apps
    (R, "/apps", See("apps")), (W, "/apps/update-all", Do("apps")), (W, "/apps/media-link", Do("apps")), (W, "/apps-autoupdate", Do("apps")),
    (W, "/apps/{id}/{action}", DoApp), (W, "/apps/{id}/install", DoApp), (W, "/apps/{id}/remove", DoApp), (W, "/apps/{id}/settings", DoApp),
    (W, "/apps/{id}/login", DoApp), (R, "/apps/{id}/databases", DoApp), (W, "/apps/{id}/query", DoApp),
    (ANY, "/apps/{id}/advanced", DoApp), (W, "/apps/{id}/gate", DoApp), (R, "/apps/{id}/files", DoApp), (ANY, "/apps/{id}/file", DoApp),
    (W, "/own", Do("apps")), (W, "/own/import", Do("apps")), (R, "/own/{id}", Do("apps")), (W, "/own/{id}/check", Do("apps")),
    // Backups hold passwords and the data of every app.
    (R, "/backups", See("backups")), (W, "/backups", Do("backups")), (W, "/backups/schedule", Do("backups")), (W, "/backups/restore", Do("backups")), (ANY, "/backups/file", Do("backups")),
    // Files
    (R, "/files", See("files")), (W, "/files", Do("files")), (R, "/files/search", See("files")), (R, "/files/content", See("files")), (W, "/files/content", Do("files")), (R, "/files/zip", See("files")),
    (W, "/share", See("files")),
    // Storage
    (R, "/storage", See("storage")), (R, "/storage/smart/{disk}", See("storage")), (R, "/storage/remote", See("storage")),
    (W, "/storage/drive", Do("storage")), (W, "/storage/remote", Do("storage")), (W, "/storage/remote/{dir}", Do("storage")), (W, "/storage/remote-identity", Do("storage")),
    (R, "/storage/install", See("storage")), (W, "/storage/install", Owner),
    (W, "/storage/move", Do("storage")), (W, "/storage/memory", Do("storage")), (W, "/storage/shares", Do("storage")),
    // Network
    (R, "/network", See("network")), (W, "/network", Do("network")), (W, "/network/keep", Do("network")), (W, "/firewall", Do("network")), (W, "/nettools", Do("network")),
    (R, "/wol", See("network")), (W, "/wol", Do("network")), (W, "/wol/{mac}", See("network")), (ANY, "/ddns", Do("network")),
    // Sites, deployments and mail
    (R, "/sites", See("sites")), (W, "/sites", Do("sites")), (R, "/sites/requests", Do("sites")),
    (R, "/deployments", See("sites")), (W, "/deployments", Do("sites")), (W, "/deployments-upload", Do("sites")), (W, "/deployments/{name}", Do("sites")), (W, "/deployments/{name}/{action}", Do("sites")),
    (ANY, "/mail", Do("sites")), (R, "/mail/dns", Do("sites")),
    // Home
    (R, "/homeassistant", See("home")), (R, "/audio", See("home")), (W, "/audio", Do("home")), (W, "/voice/link", Do("home")), (W, "/voice/announce", Do("home")),
    (R, "/voice/wake", See("home")), (W, "/voice/wake/{what}", Do("home")),
    (R, "/cameras", See("home")), (W, "/cameras", Do("home")), (W, "/cameras/{name}", Do("home")), (R, "/cameras/{name}/{kind}", See("home")),
    (R, "/camera-watch", See("home")), (W, "/camera-watch/{name}", Do("home")),
    (R, "/inbox", See("home")), (W, "/inbox", Do("home")), (W, "/inbox/test", Do("home")),
    (R, "/routines", See("home")), (W, "/routines", Do("home")), (W, "/routines/{id}", Do("home")), (W, "/routines/{id}/run", Do("home")), (ANY, "/mail-account", Do("home")),
    // AI
    (R, "/ai", See("ai")), (W, "/ai/chat", See("ai")), (W, "/ai/vision", See("ai")),
    (ANY, "/ai/places", Do("ai")), (W, "/ai/places/test", Do("ai")),
    (W, "/ai/models", Do("ai")), (W, "/ai/models/{file}", Do("ai")), (W, "/ai/providers", Do("ai")), (W, "/ai/providers/models", Do("ai")),
    (ANY, "/agent", Do("ai")), (W, "/agent/notes", Do("ai")), (R, "/agent/runs", Do("ai")), (ANY, "/agent/tools", Do("ai")), (W, "/agent/try", Do("ai")), (W, "/agent/talks/{id}", See("ai")),
    // System
    (R, "/services", See("system")), (W, "/services/{unit}/{action}", Do("system")), (ANY, "/devices", Do("system")), (R, "/graphics", See("system")), (W, "/graphics", Owner), (W, "/hardware/test", Do("system")),
    (ANY, "/settings", Do("system")), (ANY, "/panel", Do("system")), (W, "/power/{what}", Do("system")),
    (R, "/documents", Do("system")), (ANY, "/documents/{collection}/{key}", Do("system")),
    // Other servers are reached with a token that is kept here.
    (R, "/cluster", See("system")), (W, "/cluster", Do("system")), (W, "/cluster/{name}", Do("system")), (W, "/cluster-move", Do("system")), (ANY, "/cluster/{name}/node/{*path}", Do("system")),
    (R, "/logs", See("logs")), (R, "/diagnostics", See("logs")),
    (R, "/updates", See("updates")), (W, "/updates/upload", Owner), (W, "/updates/check", Do("updates")), (W, "/updates/token", Do("updates")), (W, "/updates/install", Do("updates")), (W, "/updates/rollback", Do("updates")),
    (ANY, "/terminal", Do("terminal")), (ANY, "/terminal/socket", Do("terminal")),
];
/// `None` means that nobody thought about this address, and nobody gets in.
pub fn need(method: &Method, address: &str) -> Option<Need> {
    let a = address.strip_prefix("/api").unwrap_or(address);
    TABLE.iter().find(|(m, p, _)| *p == a && m.contains(method)).map(|t| t.2)
}

/// Addresses that ask again when the last check is older than 15 minutes, so that an open browser
/// or a stolen session is not enough for them.
#[rustfmt::skip]
const CAREFUL: &[(&[Method], &str)] = &[
    (W, "/accounts"), (W, "/accounts/{id}"), (W, "/groups"), (W, "/groups/{id}"), (W, "/tokens"), (W, "/mine/access"),
    (W, "/second/start"), (W, "/second"), (W, "/second/codes"), (W, "/passkeys/start"), (W, "/passkeys"), (W, "/passkeys/{id}"), (R, "/confirm"),
    (W, "/vault/key"), (W, "/vault/recover"),
    (W, "/storage/drive"), (W, "/storage/install"), (W, "/graphics"), (W, "/storage/memory"), (W, "/apps/{id}/gate"), (W, "/own"),
    (W, "/updates/upload"), (W, "/updates/install"), (W, "/updates/rollback"), (W, "/updates/token"),
    (R, "/backups/file"), (W, "/backups/restore"), (W, "/terminal"),
];
pub fn careful(method: &Method, address: &str) -> bool {
    let a = address.strip_prefix("/api").unwrap_or(address);
    CAREFUL.iter().any(|(m, p)| *p == a && m.contains(method))
}

/// What one group allows, or one person in all of their groups together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rights {
    pub owner: bool,
    /// Area to 1 (see) or 2 (change).
    pub areas: BTreeMap<String, u8>,
    /// Single apps, on top of what the area `apps` gives for all of them.
    pub apps: BTreeMap<String, u8>,
}
impl Rights {
    pub fn all() -> Rights {
        Rights { owner: true, areas: AREAS.iter().map(|a| ((*a).to_owned(), DO)).collect(), apps: BTreeMap::new() }
    }
    pub fn of(areas: &[(&str, u8)]) -> Rights {
        Rights { owner: false, areas: areas.iter().map(|(a, n)| ((*a).to_owned(), *n)).collect(), apps: BTreeMap::new() }
    }
    pub fn check(&self) -> Result<()> {
        if self.areas.iter().any(|(a, n)| !AREAS.contains(&a.as_str()) || *n > DO) {
            bail!("That is not a permission.");
        }
        if self.apps.iter().any(|(a, n)| *n > DO || a.is_empty() || a.len() > 40 || !a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
            bail!("That is not an app.");
        }
        Ok(())
    }
    pub fn level(&self, area: &str) -> u8 {
        if self.owner { DO } else { self.areas.get(area).copied().unwrap_or(0) }
    }
    /// How far this reaches for one app.
    pub fn app(&self, id: &str) -> u8 {
        self.level("apps").max(self.apps.get(id).copied().unwrap_or(0))
    }
    /// Together with the rights of a further group. Nothing gets lost and nothing mixes: each app
    /// and each area gets the higher of the two levels.
    pub fn plus(mut self, o: &Rights) -> Rights {
        self.owner |= o.owner;
        for (mine, more) in [(&mut self.areas, &o.areas), (&mut self.apps, &o.apps)] {
            for (k, n) in more {
                let e = mine.entry(k.clone()).or_default();
                *e = (*e).max(*n);
            }
        }
        self
    }
    /// What both allow, for tokens.
    pub fn within(&self, o: &Rights) -> Rights {
        let apps = self.apps.keys().chain(o.apps.keys()).map(|a| (a.clone(), self.app(a).min(o.app(a)))).filter(|(_, n)| *n > 0).collect();
        Rights { owner: self.owner && o.owner, areas: AREAS.iter().map(|a| ((*a).to_owned(), self.level(a).min(o.level(a)))).filter(|(_, n)| *n > 0).collect(), apps }
    }
    /// Nobody can give away more than they have.
    pub fn covers(&self, o: &Rights) -> bool {
        self.owner || !o.owner && AREAS.iter().all(|a| self.level(a) >= o.level(a)) && o.apps.iter().all(|(a, n)| self.app(a) >= *n)
    }
    /// `app` is the `{id}` of the address. `person` is false for tokens.
    pub fn allows(&self, need: Need, app: Option<&str>, person: bool) -> bool {
        match need {
            Open | Signed => true,
            Person => person,
            // The user list and the owner's keys are not for programs, which may leak their token.
            See("users") | Do("users") if !person => false,
            Do("terminal") if !person => false,
            Owner => self.owner && person,
            // The list itself only shows the apps that the person may see.
            See("apps") => self.level("apps") >= SEE || self.apps.values().any(|n| *n >= SEE),
            See(a) => self.level(a) >= SEE,
            Do(a) => self.level(a) >= DO,
            DoApp => app.is_some_and(|i| self.app(i) >= DO),
        }
    }
}
/// Groups that every server has: kind, name and rights.
pub fn built_in() -> [(&'static str, &'static str, Rights); 4] {
    [
        ("owner", "Owner", Rights::all()),
        ("manager", "Manager", Rights::of(&[("apps", DO), ("files", DO), ("storage", DO), ("backups", DO), ("network", DO), ("sites", DO), ("home", DO), ("ai", DO), ("system", DO), ("logs", SEE), ("updates", DO)])),
        ("member", "Member", Rights::of(&[("apps", SEE), ("files", DO), ("home", DO), ("ai", SEE)])),
        ("viewer", "Viewer", Rights::of(&[("apps", SEE), ("system", SEE)])),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `.route("…")` in the program must have a permission, and every line in the table a route.
    #[test]
    fn every_address_has_a_permission() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut seen = std::collections::BTreeSet::new();
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let name = f.file_name().into_string().unwrap();
            if ["mcp.rs", "serve.rs", "rights.rs", "tests.rs"].contains(&name.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(f.path()).unwrap();
            let text = text.split("pub fn public_routes").next().unwrap();
            for part in text.split(".route(\"").skip(1) {
                let (path, rest) = part.split_once('"').unwrap();
                let rest = rest.lines().next().unwrap().split(".route(").next().unwrap();
                let before = seen.len();
                for (word, m) in [("get(", Method::GET), ("post(", Method::POST), ("put(", Method::PUT), ("delete(", Method::DELETE), ("any(", Method::GET), ("any(", Method::POST)] {
                    if rest.contains(word) {
                        assert!(need(&m, path).is_some(), "{m} {path} in {name} has no permission");
                        seen.insert(path.to_owned());
                    }
                }
                assert!(seen.len() > before, "no method found for {path} in {name}, or listed twice");
            }
        }
        assert!(seen.len() > 100, "the routes were not found: {}", seen.len());
        for (_, p, _) in TABLE {
            assert!(seen.contains(*p), "{p} is in the table but not in the program");
        }
        assert_eq!(need(&Method::GET, "/new-and-forgotten"), None);
    }
    #[test]
    fn only_harmless_addresses_are_open() {
        let open: Vec<_> = TABLE.iter().filter(|t| t.2 == Open).map(|t| t.1).collect();
        assert_eq!(open, ["/health", "/nuvora-ca.crt", "/me", "/login", "/setup", "/login/code", "/login/passkey-start", "/login/passkey", "/share/join/{code}"]);
    }
    #[test]
    fn groups_add_up_and_tokens_cut_down() {
        let [_, manager, member, viewer] = built_in().map(|g| g.2);
        let one = |n| Rights { apps: [("jellyfin".to_owned(), n)].into(), ..Default::default() };
        assert_eq!((one(DO).app("jellyfin"), one(DO).app("vaultwarden")), (DO, 0));
        // Changing one app and seeing all of them must not add up to changing all of them.
        for r in [one(DO).plus(&viewer), viewer.clone().plus(&one(DO))] {
            assert_eq!((r.app("jellyfin"), r.app("vaultwarden")), (DO, SEE));
            assert!(r.allows(DoApp, Some("jellyfin"), true) && !r.allows(DoApp, Some("samba"), true) && !r.allows(Do("apps"), None, true));
        }
        assert_eq!(member.clone().plus(&viewer).level("system"), SEE);
        assert!(manager.covers(&member) && !member.covers(&manager) && !manager.covers(&Rights::all()));
        assert!(!viewer.covers(&one(DO)) && viewer.covers(&one(SEE)) && Rights::all().covers(&manager));
        let both = one(DO).within(&viewer);
        assert_eq!((both.app("jellyfin"), both.app("samba")), (SEE, 0));
        let t = Rights::all().within(&viewer);
        assert!(!t.owner && t.level("apps") == SEE && t.level("files") == 0);
        assert!(!Rights::all().allows(Owner, None, false) && !Rights::all().allows(Do("users"), None, false));
        assert!(!member.allows(DoApp, Some("samba"), true) && member.allows(See("ai"), None, true));
        assert!(Rights::of(&[("root", 2)]).check().is_err() && Rights::of(&[("apps", 3)]).check().is_err());
    }
}
