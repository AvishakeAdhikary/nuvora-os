//! Puts the system from a USB stick on a drive of this machine: choose the drive and how much of it to use, type its
//! name, and watch. The server is set up before that, so the name, the network and the account come along.
use crate::api::Api;
use crate::menu::{call, job, s};
use crate::ui::{Ui, field, secret};
use anyhow::{Result, bail};
use serde_json::{Value, json};

fn gb(n: &Value) -> String {
    format!("{:.0} GB", n.as_u64().unwrap_or(0) as f64 / 1e9)
}
fn line(d: &Value) -> String {
    format!("{:<9}{:>8}  {}", s(&d["name"]), gb(&d["size"]), if s(&d["model"]).is_empty() { "unknown model" } else { s(&d["model"]).trim() })
}
/// What the owner typed for the size, in GB, as MB. Empty means everything.
fn space(text: &str, d: &Value, least: u64) -> Result<u64> {
    if text.is_empty() {
        return Ok(0);
    }
    let most = d["data_max_mb"].as_u64().unwrap_or(0);
    match text.parse::<u64>().ok().map(|n| n.saturating_mul(1024)) {
        Some(n) if n >= least && n <= most => Ok(n),
        _ => bail!("Use a whole number from {} to {}, or leave it empty.", least.div_ceil(1024), most / 1024),
    }
}
/// `again`: ask for the password, because the last time may be long ago.
pub fn run(ui: &mut Ui, api: &mut Api, again: bool) -> Result<()> {
    let mut at = 0;
    loop {
        let Some(v) = call(ui, api, "Looking for drives", |a| a.get("storage/install"))? else { return Ok(()) };
        if v["possible"] != true {
            return ui.note("Install on a drive", "This system is installed already, or this machine cannot start from another drive.").map(drop);
        }
        let apps: Vec<&str> = v["apps"].as_array().into_iter().flatten().map(s).collect();
        if !apps.is_empty() {
            return ui.note("Install on a drive", &format!("Apps cannot be taken along. Save what you need with Backups in the dashboard, remove them here, and install them again on the new drive.\n\nInstalled now: {}", apps.join(", "))).map(drop);
        }
        let drives: Vec<&Value> = v["drives"].as_array().into_iter().flatten().collect();
        if drives.is_empty() {
            return ui.note("Install on a drive", "No other drive was found in this machine. If there is one, look in its firmware settings: the storage mode has to be AHCI, not RAID.").map(drop);
        }
        let names: Vec<String> = drives.iter().map(|d| line(d)).chain(["Look again".into()]).collect();
        let Ok(i) = ui.pick("Install on a drive  1/3", "Choose the drive. Everything on it will be erased, also another system such as Windows.", &names, at)? else { return Ok(()) };
        let Some(d) = drives.get(i) else { continue };
        at = i;
        let name = s(&d["name"]).to_owned();
        if let Some(r) = d["reason"].as_str() {
            let _ = ui.note(&name, &format!("This drive cannot be used: {r}."))?;
            continue;
        }
        let least = v["data_min_mb"].as_u64().unwrap_or(0);
        let text = format!("The system itself always takes about 7 GB. Up to {} GB are there for apps and files. What you leave out here stays free, for a partition of its own.", d["data_max_mb"].as_u64().unwrap_or(0) / 1024);
        let Ok(size) = ui.form("How much of it?  2/3", &text, vec![field("GB for apps and files", "", "empty: everything")], |v| space(&v[0], d, least).map(drop))? else { continue };
        let data_mb = space(&size[0], d, least)?;
        let holds: Vec<&str> = d["holds"].as_array().into_iter().flatten().map(s).collect();
        let word = format!("erase {name}");
        let text = format!("{}\nOn it now: {}\n\nAll of this will be destroyed. It cannot be undone.\nType {word} to continue.", line(d), if holds.is_empty() { "nothing that is known".into() } else { holds.join(", ") });
        let mut f = vec![field("Confirm", "", &word)];
        if again {
            f.push(secret("Your password again", ""));
        }
        let Ok(typed) = ui.form("Erase this drive?  3/3", &text, f, |v| if v[0] == word { Ok(()) } else { bail!("Type {word}, exactly like this.") })? else { continue };
        let seen = d["size"].clone();
        if again && call(ui, api, "Checking your password", { let p = typed[1].clone(); move |a| a.post("confirm", json!({ "password": p })) })?.is_none() {
            continue;
        }
        let r = job(ui, api, "Installing", move |a| a.post("storage/install", json!({ "device": name, "confirm": word, "seen": seen, "data_mb": data_mb })))?;
        match r {
            Err(e) => {
                let _ = ui.note("That did not work", &format!("{e}\n\nThe stick is unchanged, and you can try again."))?;
            }
            Ok(v) => {
                let more = if v["listed"] == true { "" } else { "\n\nThis machine did not accept a new entry in its start menu. If it does not start from the drive, choose the drive in the firmware settings." };
                if let Ok(0) = ui.pick("NuvoraOS is installed", &format!("Switch off, take the USB stick out, and switch on again. Your account, name and settings are already there.{more}"), &["Switch off now".into(), "Later".into()], 0)? {
                    call(ui, api, "Switching off", |a| a.post("power/poweroff", json!({})))?;
                }
                return Ok(());
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_size_has_to_fit() {
        let d = json!({ "data_max_mb": 100 * 1024 });
        assert_eq!(space("", &d, 4096).unwrap(), 0);
        assert_eq!(space("4", &d, 4096).unwrap(), 4096);
        assert_eq!(space("100", &d, 4096).unwrap(), 102_400);
        for bad in ["3", "101", "x", "-1", "99999999999999999999", "18446744073709551615"] {
            assert!(space(bad, &d, 4096).is_err(), "{bad}");
        }
    }
}
