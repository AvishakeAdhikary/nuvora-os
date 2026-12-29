//! The key for stored passwords. A random main key encrypts them; the main key itself is stored encrypted
//! with a value that only this board has, so the memory card alone does not give them away.
//! With the recovery key, the owner can use the card in another board.
use crate::util;
use anyhow::{Context, Result, bail};
use common::seal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Vault {
    salt: String,
    main: String,
    /// A known word, to check a recovery key.
    check: String,
}
fn file() -> PathBuf {
    common::state_dir().join("vault.json")
}
fn board() -> String {
    // PCs have no serial number in a device tree, but a number in their firmware that only root can read.
    let files = std::env::var("NUVORA_BOARD_SERIAL").map_or_else(|_| vec!["/proc/device-tree/serial-number".into(), "/sys/class/dmi/id/product_uuid".into()], |f| vec![f]);
    files.iter().map(|f| std::fs::read_to_string(f).unwrap_or_default().trim_matches(['\0', '\n', ' ']).to_owned()).find(|s| !s.is_empty()).unwrap_or_default()
}
fn wrap_key(salt: &str) -> [u8; 32] {
    seal::derive(salt.as_bytes(), &format!("nuvora board {}", board()))
}
fn store(main: &[u8; 32]) -> Result<()> {
    let salt = seal::hex(&seal::random::<16>()?);
    let v = Vault { main: seal::seal_with(&wrap_key(&salt), &seal::hex(main))?, salt, check: seal::seal_with(main, "nuvora")? };
    util::write(&file(), serde_json::to_vec(&v)?, 0o600)
}
fn load() -> Result<Vault> {
    Ok(serde_json::from_slice(&std::fs::read(file())?)?)
}
fn main_key() -> Result<[u8; 32]> {
    let v = load()?;
    let hex = seal::open_with(&wrap_key(&v.salt), &v.main).context("this system was moved here from another machine. Enter the recovery key on the Security page")?;
    seal::unhex(&hex).and_then(|b| b.try_into().ok()).context("the key file is damaged")
}
fn use_key(main: &[u8; 32]) -> Result<()> {
    seal::set_key(seal::derive(main, "helper"));
    let f = common::run_dir().join("key");
    util::write(&f, seal::hex(&seal::derive(main, "api")), 0o400)?;
    util::chown(&f, util::uid("nuvora").unwrap_or(0), 0)
}
/// At start. Values that are still readable from before are encrypted here.
pub fn unlock() -> Result<()> {
    if !file().exists() {
        store(&seal::random()?)?;
    }
    use_key(&main_key()?)?;
    for d in std::fs::read_dir(common::state_dir().join("secrets")).into_iter().flatten().flatten() {
        seal_dir(&d.path())?;
    }
    Ok(())
}
pub fn seal_dir(dir: &Path) -> Result<()> {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_file())) {
        let text = std::fs::read_to_string(f.path())?;
        if !seal::is_sealed(&text) {
            write(&f.path(), &text)?;
        }
    }
    Ok(())
}
pub fn write(f: &Path, text: &str) -> Result<()> {
    util::write(f, seal::seal(text)?, 0o600)
}
pub fn read(f: &Path) -> Result<String> {
    seal::open(&std::fs::read_to_string(f)?)
}

pub fn status() -> Value {
    json!({ "locked": !seal::ready(), "bound": !board().is_empty() })
}
pub fn recovery() -> Result<Value> {
    let h = seal::hex(&main_key()?);
    Ok(json!(h.as_bytes().chunks(8).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")))
}
pub fn recover(text: &str) -> Result<()> {
    let clean: String = text.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_lowercase();
    let main: [u8; 32] = seal::unhex(&clean).and_then(|b| b.try_into().ok()).context("a recovery key has 64 letters and digits")?;
    if seal::open_with(&main, &load()?.check).is_err() {
        bail!("this is not the recovery key of this system");
    }
    store(&main)?;
    use_key(&main)?;
    crate::apps::apply_all()?;
    crate::apps::start_enabled();
    Ok(())
}
