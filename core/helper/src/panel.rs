//! The small display on pins 3 and 5. Its bus is off in the board's description, so the first use needs a restart.
use crate::util;
use anyhow::{Result, bail};
use common::proto::Panel;
use serde_json::{Value, json};
use std::path::Path;

const UNIT: &str = "nuvora-panel.service";
/// What switches on the bus on pins 3 (SDA) and 5 (SCL) of this board. None: it has no such pins, like a PC.
fn overlay_name() -> Option<String> {
    common::release("NUVORA_PANEL_OVERLAY")
}
const LIST: &str = "/boot/overlays-owner";

fn check(p: &Panel) -> Result<()> {
    if p.pages.iter().any(|x| !["address", "load", "storage", "apps"].contains(&x.as_str())) {
        bail!("unknown page");
    }
    if !(2..=120).contains(&p.seconds) || p.brightness > 100 || p.night_from > 23 || p.night_to > 23 || !["auto", "ssd1306", "sh1106"].contains(&p.chip.as_str()) {
        bail!("a value is outside its limits");
    }
    Ok(())
}
/// True when the boot files changed.
fn overlay(on: bool) -> Result<bool> {
    let Some(name) = overlay_name() else { return Ok(false) };
    let f = Path::new(LIST);
    let now = std::fs::read_to_string(f).unwrap_or_default();
    let mut names: Vec<&str> = now.split_whitespace().filter(|n| *n != name).collect();
    if on {
        names.push(&name);
    }
    let new = names.join(" ");
    if new == now.trim() || !Path::new("/boot/slots").exists() {
        return Ok(false);
    }
    util::write(f, format!("{new}\n"), 0o644)?;
    util::run("/usr/lib/nuvora/boot-config", &["/boot"])?;
    Ok(true)
}
fn bus() -> bool {
    let names = common::release("NUVORA_PANEL_BUS").unwrap_or_default();
    common::hw::list("/sys/bus/i2c/devices").iter().any(|d| std::fs::canonicalize(format!("/sys/bus/i2c/devices/{d}/of_node")).is_ok_and(|p| names.split_whitespace().any(|n| p.ends_with(format!("i2c@{n}")))))
}
/// Start or stop the display as saved. False: a restart is needed first.
pub fn apply() -> Result<bool> {
    let p: Panel = util::load("panel.json");
    let live = common::run_dir().join("panel.json");
    if !p.on {
        if live.exists() {
            util::run("systemctl", &["stop", UNIT])?;
            std::fs::remove_file(live)?;
        }
        return Ok(true);
    }
    util::write(&live, serde_json::to_vec(&p)?, 0o644)?;
    let there = bus();
    if there {
        util::run("systemctl", &["--no-block", "start", UNIT])?;
    }
    Ok(there)
}
pub fn set(p: Panel) -> Result<Value> {
    check(&p)?;
    if p.on && overlay_name().is_none() {
        bail!("this machine has no pins for a small display");
    }
    let old: Panel = util::load("panel.json");
    overlay(p.on)?;
    // The direction and the chip are only set when the display starts.
    let again = (p.flip, &p.chip) != (old.flip, &old.chip);
    util::save("panel.json", &p)?;
    let there = apply()?;
    if p.on && there && again {
        util::run("systemctl", &["restart", UNIT])?;
    }
    Ok(json!({ "restart": !there }))
}
