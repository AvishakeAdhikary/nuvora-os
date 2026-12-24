//! Read-only look inside an app's SQLite databases. The file is opened by a child process that
//! runs as the app's own user, so a damaged or hostile database never reaches root.
use crate::{apps, util};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::{Value, json};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() && depth < 5 {
            walk(&p, depth + 1, out);
        } else if t.is_file() && out.len() < 100 {
            use std::io::Read;
            let mut b = [0u8; 16];
            if std::fs::File::open(&p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"SQLite format 3\0" {
                out.push(p);
            }
        }
    }
}
pub fn list(id: &str) -> Result<Value> {
    apps::get(id)?;
    let base = apps::home(id).join("data");
    let mut v = vec![];
    walk(&base, 0, &mut v);
    Ok(json!(v
        .iter()
        .map(|p| json!({ "path": p.strip_prefix(&base).unwrap_or(p), "size": p.metadata().map(|m| m.len()).unwrap_or(0) }))
        .collect::<Vec<_>>()))
}
pub fn query(id: &str, path: &str, sql: &str) -> Result<Value> {
    let (app, _) = apps::get(id)?;
    let uid = app.uid.context("this app has no private data")?;
    let base = std::fs::canonicalize(apps::home(id).join("data"))?;
    let file = std::fs::canonicalize(base.join(path)).context("no such database")?;
    if !file.starts_with(&base) {
        bail!("no such database");
    }
    // Home Assistant's files belong to root. The reader still runs without rights, on a copy.
    use std::os::unix::fs::MetadataExt;
    let copy = if file.metadata()?.uid() == uid { None } else { Some(Copy::of(&file, &apps::home(id), uid)?) };
    let file = copy.as_ref().map_or(file, |c| c.0.join("copy.db"));
    let mut c = std::process::Command::new(std::env::current_exe()?);
    c.args(["--sqlite", &file.to_string_lossy(), sql]).uid(uid).gid(uid).env_clear().current_dir("/");
    let out = util_timeout(c)?;
    let v: Value = serde_json::from_slice(&out).context("the database reader gave no result")?;
    match v["error"].as_str() {
        Some(e) => bail!("{e}"),
        None => Ok(v),
    }
}
/// A private copy of a database with its write-ahead log. It is deleted after the query.
struct Copy(PathBuf);
impl Copy {
    fn of(file: &Path, home: &Path, uid: u32) -> Result<Copy> {
        let free = common::hw::space(home).map(|s| s.available).unwrap_or(0);
        if file.metadata()?.len() * 2 > free {
            bail!("there is not enough free space to look into this database");
        }
        let dir = home.join(format!("query-{}", util::random(8)?));
        std::fs::create_dir(&dir)?;
        util::chmod(&dir, 0o700)?;
        let c = Copy(dir);
        for end in ["", "-wal"] {
            let from = PathBuf::from(format!("{}{end}", file.display()));
            let to = c.0.join(format!("copy.db{end}"));
            // The log is absent when nothing has the database open.
            if from.exists() {
                std::fs::copy(&from, &to)?;
                util::chown(&to, uid, uid)?;
            }
        }
        util::chown(&c.0, uid, uid)?;
        Ok(c)
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn util_timeout(mut c: std::process::Command) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut child = c.stdout(std::process::Stdio::piped()).spawn()?;
    let mut out = child.stdout.take().unwrap();
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let guard = std::thread::spawn(move || {
        if rx.recv_timeout(std::time::Duration::from_secs(15)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            let _ = util::run("kill", &["-9", &pid.to_string()]);
        }
    });
    let mut b = vec![];
    out.read_to_end(&mut b)?;
    drop(tx);
    let _ = guard.join();
    child.wait()?;
    Ok(b)
}

/// Runs as the app user: print one result as JSON.
pub fn child(args: &[String]) -> Result<()> {
    let r = (|| -> Result<Value> {
        let [file, sql] = args else { bail!("usage: --sqlite FILE SQL") };
        read(Path::new(file), sql)
    })();
    println!("{}", r.unwrap_or_else(|e| json!({ "error": e.to_string() })));
    Ok(())
}
fn read(file: &Path, sql: &str) -> Result<Value> {
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(std::time::Duration::from_secs(3))?;
    db.pragma_update(None, "query_only", true)?;
    if sql.is_empty() {
        let mut s = db.prepare("SELECT name, type, sql FROM sqlite_schema WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
        let rows = s.query_map([], |r| Ok(json!({ "name": r.get::<_, String>(0)?, "type": r.get::<_, String>(1)?, "sql": r.get::<_, Option<String>>(2)? })))?;
        return Ok(json!({ "tables": rows.collect::<Result<Vec<_>, _>>()? }));
    }
    let mut s = db.prepare(sql)?;
    if !s.readonly() {
        bail!("only statements that read are allowed");
    }
    let cols: Vec<String> = s.column_names().iter().map(|c| c.to_string()).collect();
    let mut rows = s.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        if out.len() == 500 {
            break;
        }
        let row: Vec<Value> = (0..cols.len())
            .map(|i| match r.get_ref(i) {
                Ok(ValueRef::Integer(n)) => json!(n),
                Ok(ValueRef::Real(n)) => json!(n),
                Ok(ValueRef::Text(t)) => json!(String::from_utf8_lossy(&t[..t.len().min(4000)])),
                Ok(ValueRef::Blob(b)) => json!(format!("[{} bytes]", b.len())),
                _ => Value::Null,
            })
            .collect();
        out.push(row);
    }
    Ok(json!({ "columns": cols, "rows": out, "more": out.len() == 500 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_but_never_writes() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.db");
        Connection::open(&f).unwrap().execute_batch("CREATE TABLE t(a,b); INSERT INTO t VALUES (1,'x'),(2,NULL);").unwrap();
        assert_eq!(read(&f, "").unwrap()["tables"][0]["name"], "t");
        assert_eq!(read(&f, "SELECT * FROM t").unwrap()["rows"], json!([[1, "x"], [2, null]]));
        assert!(read(&f, "DELETE FROM t").is_err());
        assert!(read(&f, "PRAGMA journal_mode=DELETE; DROP TABLE t").is_err() || read(&f, "SELECT count(*) FROM t").unwrap()["rows"] == json!([[2]]));
        let mut v = vec![];
        walk(d.path(), 0, &mut v);
        assert_eq!(v.len(), 1);
    }
}
