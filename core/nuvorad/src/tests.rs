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
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"));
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
    assert_eq!(t.send("GET", "/api/overview", &[("authorization", &ai)], Value::Null).await.0, 401);
    let (_, _, v) = t.send("POST", "/mcp", &[("authorization", &mcp)], json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await;
    let names = v.to_string();
    assert!(names.contains("status") && !names.contains("stop_app"));
    let (_, _, v) = t.send("POST", "/mcp", &[("authorization", &mcp)], json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "stop_app", "arguments": { "id": "samba" } } })).await;
    assert_eq!(v["result"]["isError"], true);
    let admin = make("admin").await;
    assert_eq!(t.send("GET", "/api/settings", &[("authorization", &admin)], Value::Null).await.0, 200);
    for (m, p) in [("POST", "/api/tokens"), ("DELETE", "/api/tokens/1"), ("GET", "/api/accounts"), ("POST", "/api/accounts"), ("POST", "/api/vault/key")] {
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
