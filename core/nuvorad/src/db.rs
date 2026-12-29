//! Core state: one SQLite file with one connection that writes and several that read.
//!
//! Nobody who reads ever waits for a write. A write itself is quick, because it only reaches the memory of the system:
//! bringing it onto the card, which can take a second on a slow one, is the work of a thread of its own.
//! Rule: never ask for the writer while holding a reader. The other way round is allowed.
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub struct Db {
    writer: Mutex<Connection>,
    readers: common::sync::Pool<Connection>,
    /// Brings the log of writes into the file.
    keeper: Mutex<Connection>,
}
fn guard(m: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// SQLite sets itself up at the first connection, and does not take care of two at once.
pub fn begin() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: may be called at any time; `Once` lets only one thread in and makes the others wait.
        unsafe { rusqlite::ffi::sqlite3_initialize() };
    });
}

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
        self.read().query_row("SELECT value FROM kv WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
    }
    /// A complete copy in one file, while others go on reading and writing.
    pub fn copy_to(&self, path: &Path) -> Result<()> {
        let _ = std::fs::remove_file(path);
        // The readers may not write anywhere, not even into a new file.
        let from = self.read().path().context("the accounts have no file")?.to_owned();
        let c = Connection::open(from)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        use std::os::unix::fs::PermissionsExt;
        Ok(std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?)
    }
    pub fn open(path: &Path) -> Result<Db> {
        begin();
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
        c.execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA busy_timeout=5000;")?;
        let reader = || -> Result<Connection> {
            let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
            c.execute_batch("PRAGMA query_only=ON; PRAGMA cache_size=-512; PRAGMA busy_timeout=5000;")?;
            Ok(c)
        };
        let keeper = Connection::open(path)?;
        keeper.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA cache_size=-256; PRAGMA busy_timeout=5000;")?;
        Ok(Db { writer: Mutex::new(c), readers: common::sync::Pool::new(vec![reader()?, reader()?, reader()?]), keeper: Mutex::new(keeper) })
    }
    /// The connection that writes. Also for reading what decides about the write that follows.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        guard(&self.writer)
    }
    /// A connection that only reads. It sees everything that was written before.
    pub fn read(&self) -> MutexGuard<'_, Connection> {
        self.readers.get()
    }
    /// Bring everything written so far onto the card. Can take long; not for a thread that answers requests.
    pub fn settle(&self) -> Result<()> {
        Ok(guard(&self.keeper).query_row("PRAGMA wal_checkpoint(FULL)", [], |_| Ok(()))?)
    }
    /// Every five minutes, if something was written.
    pub fn keep(self: &Arc<Self>) {
        let db = Arc::downgrade(self);
        std::thread::spawn(move || {
            let mut old = 0;
            loop {
                std::thread::sleep(Duration::from_secs(300));
                let Some(db) = db.upgrade() else { return };
                let c = guard(&db.keeper);
                let now = c.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0)).unwrap_or(old + 1);
                // Passive: takes what it can get without making anybody wait.
                if now != old && c.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(())).is_ok() {
                    old = now;
                }
            }
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_copy_is_complete_and_only_for_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (db, to) = (Db::open(&d.path().join("t.db")).unwrap(), d.path().join("copy.db"));
        db.set("a", &1).unwrap();
        db.copy_to(&to).unwrap();
        db.set("a", &2).unwrap();
        db.copy_to(&to).unwrap();
        assert_eq!(Db::open(&to).unwrap().get::<i32>("a"), 2);
        assert_eq!(std::fs::metadata(&to).unwrap().permissions().mode() & 0o777, 0o600);
    }
    #[test]
    fn readers_do_not_wait_for_the_writer() {
        let d = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(&d.path().join("t.db")).unwrap());
        db.set("a", &1).unwrap();
        let w = db.lock();
        w.execute_batch("BEGIN IMMEDIATE; UPDATE kv SET value='2' WHERE key='a';").unwrap();
        // From other threads, more of them than there are readers.
        std::thread::scope(|t| {
            for _ in 0..12 {
                t.spawn(|| (0..200).for_each(|_| assert_eq!(db.get::<i64>("a"), 1)));
            }
        });
        w.execute_batch("COMMIT").unwrap();
        drop(w);
        assert_eq!(db.get::<i64>("a"), 2);
        assert!(db.read().execute("DELETE FROM kv", []).is_err());
        db.settle().unwrap();
    }
    #[test]
    fn many_writers_lose_nothing() {
        let d = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(&d.path().join("t.db")).unwrap());
        std::thread::scope(|t| {
            for n in 0..8 {
                let db = &db;
                t.spawn(move || (0..50).for_each(|i| db.audit(&format!("{n}"), "::1", &format!("{i}"), 200)));
            }
            t.spawn(|| (0..20).for_each(|_| db.settle().unwrap()));
        });
        let n: i64 = db.read().query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 400);
        assert_eq!(crate::guard::problem(&db.read(), &[]).unwrap(), None);
    }
}
