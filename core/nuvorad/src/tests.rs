use crate::*;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use http_body_util::BodyExt;
use std::net::SocketAddr;
use tower::ServiceExt;

/// One state directory for all tests, because its location is a process-wide setting.
fn dir() -> &'static std::path::Path {
    static D: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    D.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        for s in ["state", "media", "share/dashboard", "drives"] {
            std::fs::create_dir_all(d.path().join(s)).unwrap();
        }
        std::fs::write(d.path().join("share/dashboard/index.html"), "<title>page</title>").unwrap();
        for (k, v) in [("NUVORA_STATE", ""), ("NUVORA_MEDIA", "media"), ("NUVORA_SHARE", "share"), ("NUVORA_DRIVES", "drives"), ("NUVORA_RUN", "run")] {
            unsafe { std::env::set_var(k, d.path().join(v)) };
        }
        d
    })
    .path()
}
struct T(Router, u8, Arc<App>);
impl T {
    fn new(host: u8) -> T {
        dir();
        let f = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        common::seal::set_key([7; 32]);
        let a = build(db::Db::open(&f).unwrap()).unwrap();
        T(router(a.clone()), host, a)
    }
    async fn send(&self, m: &str, path: &str, h: &[(&str, &str)], body: Value) -> (u16, axum::http::HeaderMap, Value) {
        let mut r = Request::builder().method(m).uri(path).header("host", "nuvora.local").header("content-type", "application/json");
        for (k, v) in h {
            r = r.header(*k, *v);
        }
        let mut r = r.body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) }).unwrap();
        r.extensions_mut().insert(ConnectInfo(SocketAddr::from(([192, 168, 1, self.1], 999))));
        if !h.iter().any(|(k, _)| *k == "x-test-plain") {
            r.extensions_mut().insert(serve::Encrypted);
        }
        let r = self.0.clone().oneshot(r).await.unwrap();
        let (code, h) = (r.status().as_u16(), r.headers().clone());
        let b = r.into_body().collect().await.unwrap().to_bytes();
        (code, h, serde_json::from_slice(&b).unwrap_or_else(|_| json!(String::from_utf8_lossy(&b))))
    }
    /// Create the owner directly and sign in.
    async fn owner(&self) -> String {
        static CODE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _one = CODE.lock().await;
        std::fs::write(dir().join("state/setup-code"), "test-code-1").unwrap();
        let (c, h, b) = self.send("POST", "/api/setup", &[], json!({ "code": "test-code-1", "name": "owner", "password": "correct horse" })).await;
        assert_eq!(c, 200, "{b}");
        assert!(!dir().join("state/setup-code").exists(), "the code must only work once");
        let c = h["set-cookie"].to_str().unwrap().to_owned();
        assert!(c.starts_with("__Host-nuvora=") && c.contains("HttpOnly") && c.contains("SameSite=Strict") && c.contains("; Secure"));
        c.split(';').next().unwrap().to_owned()
    }
}

#[tokio::test]
async fn nothing_works_without_signing_in() {
    let t = T::new(1);
    for (m, p) in [("GET", "/api/overview"), ("GET", "/api/files"), ("GET", "/api/logs"), ("POST", "/api/power/reboot"), ("GET", "/api/apps"), ("PUT", "/api/firewall"), ("GET", "/api/diagnostics"), ("GET", "/api/none")] {
        assert_eq!(t.send(m, p, &[], Value::Null).await.0, 401, "{m} {p}");
    }
    assert_eq!(t.send("POST", "/mcp", &[], json!({ "id": 1 })).await.0, 401);
    assert_eq!(t.send("GET", "/v1/models", &[], Value::Null).await.0, 401);
    assert_eq!(t.send("POST", "/hook/x/y", &[], Value::Null).await.0, 404);
    assert_eq!(t.send("GET", "/api/health", &[], Value::Null).await.0, 200);
}

#[tokio::test]
async fn sessions_and_wrong_passwords() {
    let t = T::new(2);
    let c = t.owner().await;
    let (code, h, _) = t.send("GET", "/api/overview", &[("cookie", &c)], Value::Null).await;
    assert_eq!(code, 200);
    assert!(h["content-security-policy"].to_str().unwrap().contains("frame-ancestors 'none'"));
    let bad = json!({ "name": "owner", "password": "wrong password" });
    for _ in 0..5 {
        assert_eq!(t.send("POST", "/api/login", &[], bad.clone()).await.0, 401);
    }
    assert_eq!(t.send("POST", "/api/login", &[], bad).await.0, 429, "attempts are limited");
    assert_eq!(t.send("POST", "/api/logout", &[("cookie", &c)], Value::Null).await.0, 200);
    assert_eq!(t.send("GET", "/api/overview", &[("cookie", &c)], Value::Null).await.0, 401);
}

#[tokio::test]
async fn other_sites_cannot_make_changes() {
    let t = T::new(3);
    let c = t.owner().await;
    let doc = "/api/documents/a/b";
    assert_eq!(t.send("PUT", doc, &[("cookie", &c), ("origin", "http://evil.example")], json!(1)).await.0, 403);
    assert_eq!(t.send("PUT", doc, &[("cookie", &c), ("sec-fetch-site", "cross-site")], json!(1)).await.0, 403);
    assert_eq!(t.send("PUT", doc, &[("cookie", &c), ("origin", "http://nuvora.local")], json!({ "x": 1 })).await.0, 200);
    assert_eq!(t.send("GET", doc, &[("cookie", &c)], Value::Null).await.2, json!({ "x": 1 }));
}

#[tokio::test]
async fn viewers_and_tokens_have_limits() {
    let t = T::new(4);
    let c = t.owner().await;
    assert_eq!(t.send("POST", "/api/accounts", &[("cookie", &c)], json!({ "name": "guest", "password": "looking only" })).await.0, 200);
    let (_, h, _) = t.send("POST", "/api/login", &[], json!({ "name": "guest", "password": "looking only" })).await;
    let g = h["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
    assert_eq!(t.send("GET", "/api/overview", &[("cookie", &g)], Value::Null).await.0, 200);
    for (m, p) in [("GET", "/api/files"), ("GET", "/api/logs"), ("GET", "/api/settings"), ("POST", "/api/apps/samba/install"), ("PUT", "/api/documents/a/b"), ("GET", "/api/accounts")] {
        assert_eq!(t.send(m, p, &[("cookie", &g)], json!({})).await.0, 403, "{m} {p}");
    }
    let make = |scope: &'static str| {
        let (t, c) = (&t, c.clone());
        async move { format!("Bearer {}", t.send("POST", "/api/tokens", &[("cookie", &c)], json!({ "name": scope, "scope": scope })).await.2["token"].as_str().unwrap()) }
    };
    let (read, mcp, ai) = (make("read").await, make("mcp-read").await, make("ai").await);
    assert_eq!(t.send("GET", "/api/overview", &[("authorization", &read)], Value::Null).await.0, 200);
    assert_eq!(t.send("GET", "/api/files", &[("authorization", &read)], Value::Null).await.0, 403);
    // Whoever borrows the AI sees whether this server is there and how busy it is, and nothing else.
    for (p, code) in [("/api/overview", 200), ("/api/me", 200), ("/api/apps", 401), ("/api/ai", 401), ("/api/ai/places", 401), ("/api/history", 401), ("/api/agent", 401)] {
        assert_eq!(t.send("GET", p, &[("authorization", &ai)], Value::Null).await.0, code, "{p}");
    }
    let (_, _, v) = t.send("POST", "/mcp", &[("authorization", &mcp)], json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await;
    let names = v.to_string();
    assert!(names.contains("status") && !names.contains("stop_app"));
    let (_, _, v) = t.send("POST", "/mcp", &[("authorization", &mcp)], json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "stop_app", "arguments": { "id": "samba" } } })).await;
    assert_eq!(v["result"]["isError"], true);
    let admin = make("admin").await;
    assert_eq!(t.send("GET", "/api/settings", &[("authorization", &admin)], Value::Null).await.0, 200);
    for (m, p) in [("POST", "/api/tokens"), ("DELETE", "/api/tokens/1"), ("GET", "/api/mine"), ("POST", "/api/groups"), ("GET", "/api/accounts"), ("POST", "/api/accounts"), ("POST", "/api/vault/key")] {
        assert_eq!(t.send(m, p, &[("authorization", &admin)], json!({ "name": "more", "scope": "admin" })).await.0, 403, "{m} {p}");
    }
    // A token that has ended is as good as none.
    let (code, _, b) = t.send("POST", "/api/tokens", &[("cookie", &c)], json!({ "name": "short", "scope": "read", "days": 1 })).await;
    let short = format!("Bearer {}", b["token"].as_str().unwrap());
    assert_eq!((code, t.send("GET", "/api/overview", &[("authorization", &short)], Value::Null).await.0), (200, 200));
    t.2.db.lock().execute("UPDATE tokens SET expires=expires-86400 WHERE name='short'", []).unwrap();
    assert_eq!(t.send("GET", "/api/overview", &[("authorization", &short)], Value::Null).await.0, 401);
    assert_eq!(t.send("POST", "/api/tokens", &[("cookie", &c)], json!({ "name": "x", "scope": "read", "days": 9999 })).await.0, 400);
    let (_, _, a) = t.send("GET", "/api/accounts", &[("cookie", &c)], Value::Null).await;
    assert!(!a.to_string().contains("nvr_") && !a.to_string().contains("argon2"));
}

#[tokio::test]
async fn files_stay_inside_the_library() {
    let t = T::new(5);
    let c = t.owner().await;
    let h = [("cookie", c.as_str())];
    let m = dir().join("media");
    std::fs::write(dir().join("secret"), "s").unwrap();
    std::os::unix::fs::symlink(dir(), m.join("out")).ok();
    for p in ["library/../secret", "library/out/secret", "drives", "etc/passwd", "library/%2e%2e/secret"] {
        assert_ne!(t.send("GET", &format!("/api/files/content?path={p}"), &h, Value::Null).await.0, 200, "{p}");
    }
    assert_eq!(t.send("PUT", "/api/files/content?path=library/a.html", &h, json!("<script>")).await.0, 200);
    assert_eq!(t.send("PUT", "/api/files/content?path=library/a.html", &h, json!("again")).await.0, 409, "uploads never replace files");
    let (_, head, _) = t.send("GET", "/api/files/content?path=library/a.html", &h, Value::Null).await;
    assert!(head["content-disposition"].to_str().unwrap().starts_with("attachment") && head["content-security-policy"].to_str().unwrap().starts_with("sandbox"));
    let op = |v: Value| t.send("POST", "/api/files", &h, v);
    assert_eq!(op(json!({ "op": "mkdir", "path": "library/d" })).await.0, 200);
    assert_eq!(op(json!({ "op": "move", "path": "library/a.html", "to": "library/d/b.html" })).await.0, 200);
    assert_eq!(op(json!({ "op": "delete", "path": "library/d" })).await.0, 400, "folders need confirmation");
    assert_eq!(op(json!({ "op": "delete", "path": "library", "confirm": "delete" })).await.0, 400);
    assert_eq!(op(json!({ "op": "delete", "path": "library/d", "confirm": "delete" })).await.0, 200);
    assert!(!m.join("d").exists());
}

#[tokio::test]
async fn stored_secrets_are_not_returned() {
    let t = T::new(6);
    let c = t.owner().await;
    let h = [("cookie", c.as_str())];
    assert_eq!(t.send("PUT", "/api/ai/providers", &h, json!([{ "name": "cloud", "url": "https://api.example.com/v1", "key": "sk-hidden", "model": "m" }])).await.0, 200);
    let (_, _, v) = t.send("GET", "/api/ai", &h, Value::Null).await;
    assert!(v.to_string().contains("\"key_set\":true") && !v.to_string().contains("sk-hidden"));
    // Changing the address must not send the stored key to the new one.
    t.send("PUT", "/api/ai/providers", &h, json!([{ "name": "cloud", "url": "https://other.example.com/v1", "key": "", "model": "m" }])).await;
    assert!(t.send("GET", "/api/ai", &h, Value::Null).await.2.to_string().contains("\"key_set\":false"));
    let (code, _, v) = t.send("POST", "/api/cameras", &h, json!({ "name": "x", "source": "exec:/bin/sh" })).await;
    assert_eq!(code, 400, "{v}");
}

#[tokio::test]
async fn the_dashboard_is_served() {
    let t = T::new(7);
    let (c, _, b) = t.send("GET", "/apps/jellyfin", &[], Value::Null).await;
    assert_eq!((c, b), (200, json!("<title>page</title>")));
}

impl T {
    /// A new account in these groups, signed in.
    async fn person(&self, owner: &str, name: &str, groups: Value) -> (i64, String) {
        let (c, _, b) = self.send("POST", "/api/accounts", &[("cookie", owner)], json!({ "name": name, "password": "a password 1", "groups": groups })).await;
        assert_eq!(c, 200, "{b}");
        let (_, h, _) = self.send("POST", "/api/login", &[], json!({ "name": name, "password": "a password 1" })).await;
        (b["id"].as_i64().unwrap(), h["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned())
    }
    async fn group(&self, owner: &str, kind: &str) -> i64 {
        let (_, _, v) = self.send("GET", "/api/accounts", &[("cookie", owner)], Value::Null).await;
        v["groups"].as_array().unwrap().iter().find(|g| g["kind"] == kind).unwrap()["id"].as_i64().unwrap()
    }
}

/// Every group, and nobody at all, against every address. Refused requests never reach the program.
#[tokio::test]
async fn every_group_against_every_address() {
    use crate::rights::*;
    let t = T::new(20);
    let c = t.owner().await;
    let mut people = vec![("nobody", None, String::new())];
    for (kind, _, rights) in built_in().into_iter().skip(1) {
        let g = t.group(&c, kind).await;
        people.push((kind, Some(rights), t.person(&c, kind, json!([g])).await.1));
    }
    let mut n = (0, 0);
    for (methods, path, need) in TABLE {
        for m in methods.iter().filter(|m| *m != "HEAD") {
            let real = path.replace("{id}", "17").replace("{action}", "restart").replace("{*path}", "apps").replace(['{', '}'], "x");
            for (who, rights, cookie) in &people {
                let allowed = match rights {
                    Some(r) => r.allows(*need, Some("17"), true),
                    None => *need == Need::Open,
                };
                // What is allowed would really act on this machine, so only refusals are sent, and open doors that only read.
                if allowed {
                    n.0 += 1;
                    continue;
                }
                let h: &[(&str, &str)] = if cookie.is_empty() { &[] } else { &[("cookie", cookie)] };
                let (code, _, b) = t.send(m.as_str(), &format!("/api{real}"), h, json!({})).await;
                assert_eq!(code, if cookie.is_empty() { 401 } else { 403 }, "{who} {m} {real}: {b}");
                n.1 += 1;
            }
        }
    }
    assert!(n.0 > 100 && n.1 > 250, "{n:?}");
    assert_eq!(t.send("GET", "/api/forgotten", &[("cookie", &c)], Value::Null).await.0, 404);
}

#[tokio::test]
async fn nobody_can_raise_their_own_rights() {
    let t = T::new(21);
    let c = t.owner().await;
    let own = [("cookie", c.as_str())];
    let (owners, managers) = (t.group(&c, "owner").await, t.group(&c, "manager").await);
    // Somebody who may manage users, but little else.
    let desk = json!({ "name": "Front desk", "rights": { "areas": { "users": 2, "files": 1 }, "apps": { "jellyfin": 2 } } });
    let g = t.send("POST", "/api/groups", &own, desk.clone()).await.2["id"].as_i64().unwrap();
    let (id, d) = t.person(&c, "desk", json!([g])).await;
    let me = [("cookie", d.as_str())];
    let boss = t.send("GET", "/api/accounts", &me, Value::Null).await.2["users"][0]["id"].as_i64().unwrap();
    for (m, p, b) in [
        ("PUT", format!("/api/accounts/{id}"), json!({ "groups": [owners] })),
        ("PUT", format!("/api/accounts/{id}"), json!({ "groups": [g, managers] })),
        ("POST", "/api/accounts".into(), json!({ "name": "helper", "password": "a password 1", "groups": [managers] })),
        ("PUT", format!("/api/groups/{g}"), json!({ "name": "x", "rights": { "areas": { "users": 2, "files": 2 } } })),
        ("PUT", format!("/api/groups/{g}"), json!({ "name": "x", "rights": { "owner": true } })),
        ("PUT", format!("/api/groups/{managers}"), json!({ "name": "x", "rights": {} })),
        ("POST", "/api/groups".into(), json!({ "name": "x", "rights": { "apps": { "samba": 1 } } })),
        ("PUT", format!("/api/accounts/{boss}"), json!({ "password": "taken over 1" })),
        ("PUT", format!("/api/accounts/{boss}"), json!({ "disabled": true })),
        ("DELETE", format!("/api/accounts/{boss}"), Value::Null),
        ("DELETE", format!("/api/groups/{owners}"), Value::Null),
        ("PUT", format!("/api/accounts/{id}"), json!({ "password": "without the old one" })),
        ("GET", "/api/vault/key".into(), Value::Null),
    ] {
        let (code, _, r) = t.send(m, &p, &me, b).await;
        assert!([403, 404].contains(&code), "{m} {p}: {code} {r}");
    }
    // Refused changes leave nothing behind.
    let (_, _, v) = t.send("GET", "/api/accounts", &own, Value::Null).await;
    assert_eq!((v["users"].as_array().unwrap().len(), v["groups"].as_array().unwrap().len()), (2, 5), "{v}");
    assert_eq!(v["users"][1]["groups"], json!([g]));
    // What they may do works.
    let (code, _, b) = t.send("POST", "/api/accounts", &me, json!({ "name": "guest", "password": "a password 1", "groups": [g] })).await;
    assert_eq!(code, 200, "{b}");
    assert_eq!(t.send("PUT", "/api/groups/9999", &own, json!({ "name": "x", "rights": {} })).await.0, 404);
    assert_eq!(t.send("POST", "/api/groups", &own, json!({ "name": "y", "rights": { "areas": { "root": 2 } } })).await.0, 400);
}

#[tokio::test]
async fn the_last_owner_stays_and_changes_count_at_once() {
    let t = T::new(22);
    let c = t.owner().await;
    let own = [("cookie", c.as_str())];
    let (owners, viewers) = (t.group(&c, "owner").await, t.group(&c, "viewer").await);
    let me = t.send("GET", "/api/accounts", &own, Value::Null).await.2["users"][0]["id"].as_i64().unwrap();
    for (m, b) in [("DELETE", Value::Null), ("PUT", json!({ "groups": [viewers] })), ("PUT", json!({ "disabled": true })), ("PUT", json!({ "groups": [] }))] {
        assert_eq!(t.send(m, &format!("/api/accounts/{me}"), &own, b).await.0, 409, "{m}");
    }
    let (two, d) = t.person(&c, "second", json!([owners])).await;
    let other = [("cookie", d.as_str())];
    let (_, _, tok) = t.send("POST", "/api/tokens", &other, json!({ "name": "x", "scope": "admin" })).await;
    let tok = format!("Bearer {}", tok["token"].as_str().unwrap());
    let bearer = [("authorization", tok.as_str())];
    assert_eq!(t.send("GET", "/api/settings", &bearer, Value::Null).await.0, 200);
    // A live connection of the second owner ends when they are made a viewer.
    let w = crate::auth::who(&t.2, &[(axum::http::header::COOKIE, d.parse().unwrap())].into_iter().collect()).unwrap();
    let end = tokio::spawn(crate::auth::until_changed(t.2.clone(), w));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!end.is_finished());
    assert_eq!(t.send("PUT", &format!("/api/accounts/{two}"), &own, json!({ "groups": [viewers] })).await.0, 200);
    tokio::time::timeout(std::time::Duration::from_secs(2), end).await.unwrap().unwrap();
    // The session and the token go down with their owner's rights.
    assert_eq!((t.send("GET", "/api/settings", &other, Value::Null).await.0, t.send("GET", "/api/settings", &bearer, Value::Null).await.0), (403, 403));
    assert_eq!(t.send("GET", "/api/overview", &bearer, Value::Null).await.0, 200);
    // An account that is switched off is out at once, with its tokens.
    assert_eq!(t.send("PUT", &format!("/api/accounts/{two}"), &own, json!({ "disabled": true })).await.0, 200);
    assert_eq!((t.send("GET", "/api/overview", &other, Value::Null).await.0, t.send("GET", "/api/overview", &bearer, Value::Null).await.0), (401, 401));
    assert_eq!(t.send("POST", "/api/login", &[], json!({ "name": "second", "password": "a password 1" })).await.0, 401);
    // A new password from somebody else has to be changed before anything else.
    assert_eq!(t.send("PUT", &format!("/api/accounts/{two}"), &own, json!({ "disabled": false, "password": "from the owner" })).await.0, 200);
    let (_, h, _) = t.send("POST", "/api/login", &[], json!({ "name": "second", "password": "from the owner" })).await;
    let n = h["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
    let n = [("cookie", n.as_str())];
    assert_eq!(t.send("GET", "/api/overview", &n, Value::Null).await.0, 403);
    assert_eq!(t.send("POST", "/api/password", &n, json!({ "current": "from the owner", "new": "from the owner" })).await.0, 400);
    assert_eq!(t.send("POST", "/api/password", &n, json!({ "current": "from the owner", "new": "my own choice" })).await.0, 200);
    assert_eq!(t.send("GET", "/api/overview", &n, Value::Null).await.0, 200);
}
#[tokio::test]
async fn accounts_from_older_versions_keep_their_place() {
    dir();
    let f = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let old = "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL, role TEXT NOT NULL, hash TEXT NOT NULL);
        CREATE TABLE sessions(token TEXT PRIMARY KEY, user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, created INTEGER NOT NULL, seen INTEGER NOT NULL, agent TEXT NOT NULL, address TEXT NOT NULL);
        CREATE TABLE tokens(id INTEGER PRIMARY KEY, name TEXT NOT NULL, hash TEXT UNIQUE NOT NULL, scope TEXT NOT NULL, created INTEGER NOT NULL, seen INTEGER);
        INSERT INTO users VALUES(1,'ann','admin','x'),(2,'ben','viewer','x');
        INSERT INTO tokens VALUES(1,'script','h','admin',1,NULL);";
    db::begin();
    rusqlite::Connection::open(&f).unwrap().execute_batch(old).unwrap();
    // Twice, as after going back to the older version and forward again.
    for _ in 0..2 {
        let d = db::Db::open(&f).unwrap();
        let c = d.lock();
        let kinds: Vec<(String, String)> = c.prepare("SELECT u.name,g.kind FROM members m JOIN users u ON u.id=m.user JOIN groups g ON g.id=m.grp ORDER BY u.id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
        assert_eq!(kinds, [("ann".into(), "owner".into()), ("ben".into(), "viewer".into())]);
        assert_eq!(c.query_row("SELECT user FROM tokens", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        // The older version still reads and writes its own columns.
        c.execute("INSERT OR IGNORE INTO users(name,role,hash) VALUES('ben','viewer','y')", []).unwrap();
    }
    // Taken out of every group: a restart must not give anything back.
    db::Db::open(&f).unwrap().lock().execute("DELETE FROM members WHERE user=2", []).unwrap();
    let d = db::Db::open(&f).unwrap();
    assert_eq!(d.lock().query_row("SELECT count(*) FROM members WHERE user=2", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[tokio::test]
async fn without_encryption_nobody_signs_in() {
    let t = T::new(61);
    let c = t.owner().await;
    let p = ("x-test-plain", "1");
    assert_eq!(t.send("GET", "/api/health", &[p], Value::Null).await.0, 200);
    for (m, path) in [("GET", "/api/me"), ("POST", "/api/login"), ("GET", "/api/overview"), ("POST", "/api/setup"), ("GET", "/v1/models"), ("POST", "/mcp"), ("POST", "/hook/a/b")] {
        // Neither a cookie nor a header that only a proxy on this machine may send helps.
        for h in [vec![p, ("cookie", c.as_str())], vec![p, ("cookie", c.as_str()), ("x-forwarded-proto", "https"), ("x-nuvora-near", "1")]] {
            let r = t.send(m, path, &h, if m == "GET" { Value::Null } else { json!({}) }).await;
            assert_eq!((r.0, &r.2["https"]), (403, &json!(true)), "{m} {path}");
        }
    }
    // The cookie that any app on this host could set is not accepted over the network.
    let plain = c.replace("__Host-", "");
    assert_eq!(t.send("GET", "/api/overview", &[("cookie", &plain), ("x-nuvora-near", "1")], Value::Null).await.0, 401);
    // Tokens only work without encryption when the owner allows it.
    let k = t.send("POST", "/api/tokens", &[("cookie", &c)], json!({ "name": "x", "scope": "admin" })).await.2["token"].as_str().unwrap().to_owned();
    let k = format!("Bearer {k}");
    assert_eq!(t.send("GET", "/api/overview", &[p, ("authorization", &k)], Value::Null).await.0, 403);
    t.2.db.set("plain_programs", &true).unwrap();
    assert_eq!(t.send("GET", "/api/overview", &[p, ("authorization", &k)], Value::Null).await.0, 200);
    assert_eq!(t.send("GET", "/api/overview", &[p, ("cookie", &c)], Value::Null).await.0, 403);
}

/// The code of an authenticator app for this moment, or for a later one.
fn code(secret: &str, later: i64) -> String {
    second::code_for(secret, db::now() + later * 30)
}
#[tokio::test]
async fn a_password_is_not_enough_with_a_second_step() {
    let t = T::new(62);
    let c = t.owner().await;
    let h = [("cookie", c.as_str())];
    let login = json!({ "name": "owner", "password": "correct horse" });
    let s = t.send("POST", "/api/second/start", &h, json!({})).await.2;
    assert!(s["qr"].as_str().unwrap().contains("<svg"));
    let secret = s["secret"].as_str().unwrap().to_owned();
    // A wrong code gives a new number for the same secret.
    let again = t.send("POST", "/api/second", &h, json!({ "id": s["id"], "code": "000000" })).await;
    assert_eq!(again.0, 400);
    // Kept, because a moment later the time may give another one.
    let first = code(&secret, 0);
    let r = t.send("POST", "/api/second", &h, json!({ "id": again.2["id"], "code": first })).await;
    assert_eq!(r.0, 200, "{}", r.2);
    let backup = r.2["codes"][3].as_str().unwrap().to_owned();
    let stored: String = t.2.db.lock().query_row("SELECT totp||backup FROM users", [], |r| r.get(0)).unwrap();
    assert!(!stored.contains(&secret) && !stored.contains(&backup));

    let (n, h1, b) = t.send("POST", "/api/login", &[], login.clone()).await;
    assert!(n == 200 && !h1.contains_key("set-cookie"), "{b}");
    // The code that switched it on is used up. The next one works once.
    let r = t.send("POST", "/api/login/code", &[], json!({ "id": b["code"], "code": first })).await;
    assert!(r.0 == 401 && r.2["code"].is_string(), "{}", r.2);
    let next = code(&secret, 1);
    let r = t.send("POST", "/api/login/code", &[], json!({ "id": r.2["code"], "code": next })).await;
    assert!(r.0 == 200 && r.1.contains_key("set-cookie"), "{}", r.2);
    let b = t.send("POST", "/api/login", &[], login.clone()).await.2;
    assert_eq!(t.send("POST", "/api/login/code", &[], json!({ "id": b["code"], "code": next })).await.0, 401);
    // A backup code works once as well.
    for good in [200, 401] {
        let b = t.send("POST", "/api/login", &[], login.clone()).await.2;
        assert_eq!(t.send("POST", "/api/login/code", &[], json!({ "id": b["code"], "code": backup.to_uppercase() })).await.0, good);
    }
    // A stranger without the password cannot use up the tries.
    for i in 0..12u8 {
        T(t.0.clone(), 80 + i, t.2.clone()).send("POST", "/api/login", &[], json!({ "name": "2 owner", "password": "x" })).await;
    }
    let b = t.send("POST", "/api/login", &[], login.clone()).await.2;
    assert_eq!(t.send("POST", "/api/login/code", &[], json!({ "id": b["code"], "code": "123456" })).await.0, 401);
    // Guessing ends soon, whoever tries and from wherever.
    let mut n = 0;
    for i in 0..12u8 {
        let other = T(t.0.clone(), 100 + i, t.2.clone());
        let b = other.send("POST", "/api/login", &[], login.clone()).await.2;
        n += (other.send("POST", "/api/login/code", &[], json!({ "id": b["code"], "code": "123456" })).await.0 == 401) as u8;
    }
    assert!(n < 6, "{n} guesses");
}
#[tokio::test]
async fn a_group_can_ask_for_a_second_step() {
    let t = T::new(63);
    let c = t.owner().await;
    let h = [("cookie", c.as_str())];
    let owners = t.send("GET", "/api/accounts", &h, Value::Null).await.2["groups"][0]["id"].clone();
    let r = t.send("PUT", &format!("/api/groups/{owners}"), &h, json!({ "name": "x", "rights": { "areas": {}, "apps": {} }, "second": true })).await;
    assert_eq!(r.0, 200, "{}", r.2);
    // Nothing else opens until it is set up, but that and leaving do.
    assert_eq!(t.send("GET", "/api/me", &h, Value::Null).await.2["must_second"], true);
    for p in ["/api/overview", "/api/apps", "/api/settings", "/api/secondary", "/api/accounts"] {
        assert_eq!(t.send("GET", p, &h, Value::Null).await.0, if p.ends_with("ary") { 404 } else { 403 }, "{p}");
    }
    let s = t.send("POST", "/api/second/start", &h, json!({})).await.2;
    assert_eq!(t.send("POST", "/api/second", &h, json!({ "id": s["id"], "code": code(s["secret"].as_str().unwrap(), 0) })).await.0, 200);
    assert_eq!(t.send("GET", "/api/overview", &h, Value::Null).await.0, 200);
    let g = t.send("GET", "/api/accounts", &h, Value::Null).await.2["groups"][0].clone();
    assert!(g["name"] != "x" && g["rights"]["owner"] == true && g["second"] == true, "{g}");
}
#[tokio::test]
async fn dangerous_things_ask_again() {
    let t = T::new(64);
    let c = t.owner().await;
    let h = [("cookie", c.as_str())];
    let token = json!({ "name": "x", "scope": "admin" });
    assert_eq!(t.send("POST", "/api/tokens", &h, token.clone()).await.0, 200);
    let k = format!("Bearer {}", t.send("POST", "/api/tokens", &h, token.clone()).await.2["token"].as_str().unwrap());
    // Too old, and also from a clock that ran ahead.
    for time in [db::now() - second::FRESH - 1, db::now() + 9999] {
        t.2.db.lock().execute("UPDATE checks SET time=?1", [time]).unwrap();
        for (m, p) in [("POST", "/api/tokens"), ("POST", "/api/accounts"), ("POST", "/api/storage/drive"), ("POST", "/api/updates/install"), ("POST", "/api/vault/key"), ("POST", "/api/terminal"), ("DELETE", "/api/second"), ("GET", "/api/backups/file?id=a&file=b")] {
            let r = t.send(m, p, &h, if m == "POST" { token.clone() } else { Value::Null }).await;
            assert!(r.0 == 403 && r.2["confirm"] == true, "{p} {}", r.2);
        }
        let r = t.send("POST", "/api/settings", &h, json!({ "ssh_keys": [] })).await;
        assert!(r.0 == 403 && r.2["confirm"] == true);
        assert_eq!(t.send("GET", "/api/overview", &h, Value::Null).await.0, 200);
    }
    assert_eq!(t.send("POST", "/api/confirm", &h, json!({ "password": "wrong" })).await.0, 403);
    assert_eq!(t.send("GET", "/api/confirm", &h, Value::Null).await.0, 403);
    assert_eq!(t.send("POST", "/api/confirm", &h, json!({ "password": "correct horse" })).await.0, 200);
    assert_eq!(t.send("POST", "/api/tokens", &h, token).await.0, 200);
    // A program cannot confirm anything, so it does not get this far.
    let r = t.send("POST", "/api/storage/drive", &[("authorization", &k)], json!({})).await;
    assert!(r.0 == 403 && r.2["confirm"].is_null(), "{}", r.2);
}
/// Many people at once, on real threads. Also the test that runs under ThreadSanitizer.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn many_people_at_the_same_time() {
    let t = Arc::new(T::new(40));
    let owner = t.owner().await;
    let managers = t.group(&owner, "manager").await;
    let mut people = vec![];
    for n in 0..6 {
        people.push(t.person(&owner, &format!("person{n}"), json!([managers])).await);
    }
    let mut work = tokio::task::JoinSet::new();
    for (n, (id, cookie)) in people.into_iter().enumerate() {
        let (t, owner) = (t.clone(), owner.clone());
        work.spawn(async move {
            let me = [("cookie", cookie.as_str())];
            for i in 0..12 {
                let doc = format!("/api/documents/load{n}/{i}");
                assert_eq!(t.send("PUT", &doc, &me, json!({ "n": n, "i": i })).await.0, 200);
                assert_eq!(t.send("GET", &doc, &me, Value::Null).await.2, json!({ "n": n, "i": i }), "somebody else's answer");
                for p in ["/api/overview", "/api/jobs", "/api/me", "/api/ui"] {
                    assert_eq!(t.send("GET", p, &me, Value::Null).await.0, 200, "{p}");
                }
                t.2.jobs.start("load", &format!("load-{n}"), |h| async move {
                    h.say("half", Some(50));
                    Ok(json!(i))
                });
            }
            // Rights go away while the others keep working.
            assert_eq!(t.send("PUT", &format!("/api/accounts/{id}"), &[("cookie", owner.as_str())], json!({ "disabled": true })).await.0, 200);
            assert_eq!(t.send("GET", "/api/overview", &me, Value::Null).await.0, 401);
        });
    }
    while let Some(r) = work.join_next().await {
        r.unwrap();
    }
    assert_eq!(guard::problem(&t.2.db.read(), &[]).unwrap(), None, "the log is whole");
    let l = t.send("GET", "/api/jobs", &[("cookie", owner.as_str())], Value::Null).await.2;
    assert!(l.as_array().unwrap().iter().all(|j| j["state"] == "done"), "{l}");
}
