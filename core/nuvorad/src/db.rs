//! Core state: one SQLite file.
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Db(Mutex<Connection>);

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users(id INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL, role TEXT NOT NULL, hash TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY, user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, created INTEGER NOT NULL, seen INTEGER NOT NULL, agent TEXT NOT NULL, address TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS tokens(id INTEGER PRIMARY KEY, name TEXT NOT NULL, hash TEXT UNIQUE NOT NULL, scope TEXT NOT NULL, created INTEGER NOT NULL, seen INTEGER, expires INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS groups(id INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL, kind TEXT NOT NULL, rights TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS members(user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, grp INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE, PRIMARY KEY(user, grp));
CREATE TABLE IF NOT EXISTS passkeys(id INTEGER PRIMARY KEY, user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, name TEXT NOT NULL, host TEXT NOT NULL, cred TEXT UNIQUE NOT NULL, data TEXT NOT NULL, created INTEGER NOT NULL, seen INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS checks(session TEXT PRIMARY KEY REFERENCES sessions(token) ON DELETE CASCADE, time INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY, time INTEGER NOT NULL, who TEXT NOT NULL, address TEXT NOT NULL, action TEXT NOT NULL, status INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS audit_chain(id INTEGER PRIMARY KEY, sum TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS browsers(user INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, browser TEXT NOT NULL, seen INTEGER NOT NULL, PRIMARY KEY(user, browser));
CREATE TABLE IF NOT EXISTS kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS inbox(id INTEGER PRIMARY KEY, time INTEGER NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL, read INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS documents(collection TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, updated INTEGER NOT NULL, PRIMARY KEY(collection, key));
";

/// Entries that hold passwords or tokens. They are stored encrypted.
const SECRET: [&str; 8] = ["agent", "ai_providers", "cluster", "ddns", "mail_account", "notify", "tls_authority", "tls_leaf"];

impl Db {
    /// Encrypt entries that are still readable from before.
    pub fn seal_old(&self) -> Result<()> {
        for k in SECRET {
            if self.raw(k).is_some_and(|v| !common::seal::is_sealed(&v)) {
                self.set(k, &self.get::<serde_json::Value>(k))?;
            }
        }
        Ok(())
    }
    fn raw(&self, key: &str) -> Option<String> {
        self.lock().query_row("SELECT value FROM kv WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn open(path: &Path) -> Result<Db> {
        let c = Connection::open(path)?;
        // WAL with normal sync keeps writes to the SD card low.
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA cache_size=-1024;")?;
        c.execute_batch(SCHEMA)?;
        for (table, column, kind) in [
            ("tokens", "expires", "INTEGER NOT NULL DEFAULT 0"),
            ("tokens", "user", "INTEGER REFERENCES users(id) ON DELETE CASCADE"),
            // Never add one to `sessions`: versions before 0.5 fill it by position, and could not
            // sign anybody in after a rollback.
            ("groups", "second", "INTEGER NOT NULL DEFAULT 0"),
            // The number in the system, for private files. Never given to somebody else.
            ("users", "uid", "INTEGER NOT NULL DEFAULT 0"),
            ("users", "ssh", "TEXT NOT NULL DEFAULT ''"),
            ("users", "totp", "TEXT NOT NULL DEFAULT ''"),
            ("users", "totp_used", "INTEGER NOT NULL DEFAULT 0"),
            ("users", "backup", "TEXT NOT NULL DEFAULT ''"),
            ("users", "handle", "TEXT NOT NULL DEFAULT ''"),
            ("users", "placed", "INTEGER NOT NULL DEFAULT 0"),
            ("users", "disabled", "INTEGER NOT NULL DEFAULT 0"),
            ("users", "must_change", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if c.prepare(&format!("SELECT {column} FROM {table}")).is_err() {
                c.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
            }
        }
        crate::auth::bring_forward(&c)?;
        crate::guard::chain(&c)?;
        Ok(Db(Mutex::new(c)))
    }
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn get<T: DeserializeOwned + Default>(&self, key: &str) -> T {
        self.raw(key).and_then(|v| serde_json::from_str(&common::seal::open(&v).ok()?).ok()).unwrap_or_default()
    }
    /// Whether something is saved, even if it cannot be read now.
    pub fn has(&self, key: &str) -> bool {
        self.raw(key).is_some()
    }
    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let mut v = serde_json::to_string(value)?;
        if SECRET.contains(&key) {
            v = common::seal::seal(&v)?;
        }
        self.lock().execute("INSERT INTO kv VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2", params![key, v])?;
        Ok(())
    }
    pub fn audit(&self, who: &str, address: &str, action: &str, status: u16) {
        let c = self.lock();
        // Both or none, also when the power goes.
        let Ok(t) = c.unchecked_transaction() else { return };
        let _ = t.execute("INSERT INTO audit(time,who,address,action,status) VALUES(?1,?2,?3,?4,?5)", params![now(), who, address, action, status]);
        let _ = crate::guard::chain(&t).and_then(|()| t.commit());
    }
}
