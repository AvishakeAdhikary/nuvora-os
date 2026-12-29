//! Guided setup at the first start, on the screen or over the serial cable. Nothing is changed before the summary
//! was confirmed. Whoever sits here has the board in their hands, which is what the setup code stands for.
use crate::api::Api;
use crate::ui::{Answer, Left, Ui, field, secret};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::net::Ipv4Addr;

#[derive(Default, Clone)]
struct Plan {
    host: String,
    zone: String,
    fixed: bool,
    address: String,
    gateway: String,
    dns: String,
    name: String,
    password: String,
    keys: Vec<String>,
    panel: bool,
}
pub fn host_ok(h: &str) -> Result<()> {
    if h.is_empty() || h.len() > 63 || h.starts_with('-') || h.ends_with('-') || !h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        bail!("Use lower-case letters, digits and hyphens.");
    }
    Ok(())
}
fn account_ok(v: &[String]) -> Result<()> {
    if v[0].is_empty() || v[0].len() > 32 || !v[0].bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        bail!("The name can have letters, digits, dots, hyphens and underscores.");
    }
    if v[1].chars().count() < 10 {
        bail!("Use at least 10 characters for the password.");
    }
    if v[1] != v[2] {
        bail!("The two passwords are not the same.");
    }
    Ok(())
}
pub fn network_ok(v: &[String]) -> Result<()> {
    let Some((ip, p)) = v[0].split_once('/') else { bail!("Write the address with its prefix, such as 192.168.1.50/24.") };
    let (ip, p): (Ipv4Addr, u32) = (ip.parse().map_err(|_| anyhow::anyhow!("{ip} is not an address."))?, p.parse().ok().filter(|p| (8..=30).contains(p)).ok_or(anyhow::anyhow!("The prefix is 8 to 30, usually 24."))?);
    let mask = u32::MAX << (32 - p);
    let gate: Ipv4Addr = v[1].parse().map_err(|_| anyhow::anyhow!("The router needs an address, such as 192.168.1.1."))?;
    if u32::from(ip) & mask != u32::from(gate) & mask || ip == gate {
        bail!("The router has to be in the same network as the address, and not the same one.");
    }
    if u32::from(ip) & !mask == 0 || u32::from(ip) | mask == u32::MAX {
        bail!("{ip} is the first or last address of its network and cannot be used.");
    }
    for d in v[2].split([',', ' ']).filter(|d| !d.is_empty()) {
        d.parse::<std::net::IpAddr>().map_err(|_| anyhow::anyhow!("{d} is not an address."))?;
    }
    Ok(())
}
fn zones() -> Vec<String> {
    let t = std::fs::read_to_string("/usr/share/zoneinfo/zone1970.tab").unwrap_or_default();
    let mut v: Vec<String> = t.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').nth(2).map(str::to_owned)).collect();
    // Links that are not in the table, but are what people there look for.
    v.extend(["UTC", "Asia/Kolkata", "Asia/Dhaka", "Europe/Amsterdam", "Europe/Stockholm"].iter().filter(|z| std::path::Path::new("/usr/share/zoneinfo").join(z).exists()).map(|z| z.to_string()));
    v.sort();
    v.dedup();
    if v.is_empty() { vec!["UTC".into()] } else { v }
}
fn github(name: &str) -> Result<Vec<String>> {
    if name.is_empty() || name.len() > 39 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        bail!("That is not a GitHub name.");
    }
    let o = std::process::Command::new("curl").args(["-fsS", "--proto", "=https", "--max-time", "20", "--max-filesize", "100000", &format!("https://github.com/{name}.keys")]).output()?;
    if !o.status.success() {
        bail!("GitHub did not answer, or there is no such name.");
    }
    let keys: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.starts_with("ssh-") || l.starts_with("ecdsa-") || l.starts_with("sk-")).map(str::to_owned).collect();
    if keys.is_empty() { bail!("{name} has no public keys on GitHub.") } else { Ok(keys) }
}

/// True when the account was made, false when the person left or time ran out.
pub fn run(ui: &mut Ui, api: &mut Api, code: &str) -> Result<bool> {
    let mut p = Plan { host: common::hw::read("/etc/hostname").filter(|h| host_ok(h).is_ok()).unwrap_or_else(|| "nuvora".into()), zone: std::fs::read_link("/etc/localtime").ok().and_then(|l| Some(l.to_string_lossy().split_once("zoneinfo/")?.1.to_owned())).unwrap_or_else(|| "UTC".into()), ..Default::default() };
    let all = zones();
    let mut step = 0;
    // A PC has no pins for the small display, so that step is passed over in both directions.
    let (grub, mut back) = (common::hw::starts_with_grub(), false);
    loop {
        let r: std::result::Result<(), Left> = match step {
            0 => ui.pick("Welcome to NuvoraOS", "This sets up your server in a few steps. Nothing is changed until you confirm the summary. You can also do this in a browser.", &["Set it up here".into(), "Leave, and use the browser instead".into()], 0)?.and_then(|i| if i == 0 { Ok(()) } else { Err(Left::Back) }),
            1 => ui.form("Name of the server  1/6", "Other computers find it under this name with .local behind it.", vec![field("Name", &p.host, "such as nuvora")], |v| host_ok(&v[0]))?.map(|v| p.host = v[0].clone()),
            2 => ui.pick("Time zone  2/6", "Type a part of the name of a large city near you.", &all, all.iter().position(|z| *z == p.zone).unwrap_or(0))?.map(|i| p.zone = all[i].clone()),
            3 => network(ui, &mut p)?,
            4 => ui.form("Your account  4/6", "The owner may change everything. There is no other password in the system, so keep it safe.", vec![field("User name", &p.name, ""), secret("Password", "at least 10 characters"), secret("Password again", "")], account_ok)?.map(|v| (p.name, p.password) = (v[0].clone(), v[1].clone())),
            5 => ssh(ui, &mut p)?,
            6 if grub => if back { Err(Left::Back) } else { Ok(()) },
            6 => ui.pick("Small display  6/6", "An OLED with 128 by 64 points (SSD1306 or SH1106) can show the address and the load.\nWires: VCC pin 1 (3.3 V), SDA pin 3, SCL pin 5, GND pin 9.", &["No display, or later".into(), "Yes, one is connected".into()], p.panel as usize)?.map(|i| p.panel = i == 1),
            _ => {
                let net = if p.fixed { format!("{} by way of {}", p.address, p.gateway) } else { "automatic (DHCP)".into() };
                let text = format!("Name        {}\nTime zone   {}\nNetwork     {net}\nOwner       {}\nSSH keys    {}\nDisplay     {}", p.host, p.zone, p.name, p.keys.len(), if p.panel { "yes" } else { "no" });
                match ui.pick("Is this right?", &text, &["Yes, set it up".into(), "No, go back".into()], 0)? {
                    Ok(0) => {
                        let (q, mut a) = (p.clone(), api.clone());
                        let (done, a) = ui.wait("Setting up", move |say| (apply(&q, &mut a, code, say), a))?;
                        *api = a;
                        match done {
                            Ok(more) => {
                                let at = common::screen::addresses().first().map(|a| format!("http://{}/", a.1)).unwrap_or_else(|| "the address on the start screen".into());
                                let _ = ui.note("Your server is ready", &format!("Open {at} or http://{}.local/ in a browser and sign in as {}.\n{more}\nPress Enter for the menu.", p.host, p.name))?;
                                if common::hw::starts_with_grub() && common::hw::disk_id() == common::hw::IMAGE_ID
                                    && ui.pick("Where should it live?", "NuvoraOS runs from the USB stick now. On a drive of this machine it is much faster and has more room.", &["Install it on a drive".into(), "Stay on the stick for now".into()], 0)? == Ok(0)
                                {
                                    crate::install::run(ui, api, false)?;
                                }
                                return Ok(true);
                            }
                            Err(e) => {
                                let _ = ui.note("That did not work", &format!("{e:#}"))?;
                                // The account exists, so there is nothing left to do again here.
                                if api.signed_in() {
                                    return Ok(true);
                                }
                                step = 1;
                                continue;
                            }
                        }
                    }
                    Ok(_) => Err(Left::Back),
                    Err(e) => Err(e),
                }
            }
        };
        back = r.is_err();
        match r {
            Ok(()) => step += 1,
            Err(Left::Idle) => return Ok(false),
            Err(Left::Back) if step == 0 => return Ok(false),
            Err(Left::Back) => step -= 1,
        }
    }
}
fn network(ui: &mut Ui, p: &mut Plan) -> Answer<()> {
    loop {
        let how = match ui.pick("Network  3/6", "Automatic is right for nearly everybody. With a fixed address, choose one that your router does not give to others.", &["Automatic (DHCP)".into(), "Fixed address".into()], p.fixed as usize)? {
            Ok(i) => i,
            Err(e) => return Ok(Err(e)),
        };
        p.fixed = how == 1;
        if !p.fixed {
            return Ok(Ok(()));
        }
        match ui.form("Fixed address  3/6", "", vec![field("Address", &p.address, "such as 192.168.1.50/24"), field("Router", &p.gateway, "such as 192.168.1.1"), field("DNS servers", &p.dns, "empty: the router")], network_ok)? {
            Ok(v) => {
                (p.address, p.gateway, p.dns) = (v[0].clone(), v[1].clone(), v[2].clone());
                return Ok(Ok(()));
            }
            Err(Left::Back) => continue,
            Err(e) => return Ok(Err(e)),
        }
    }
}
fn ssh(ui: &mut Ui, p: &mut Plan) -> Answer<()> {
    loop {
        let text = format!("SSH is the command line over the network. It only accepts keys, never passwords. Chosen so far: {}.", p.keys.len());
        let r = match ui.pick("SSH keys  5/6", &text, &[if p.keys.is_empty() { "None, or later" } else { "Continue" }.into(), "Take my public keys from GitHub".into(), "Type or paste a public key".into()], 0)? {
            Ok(0) => return Ok(Ok(())),
            Ok(1) => match ui.form("Keys from GitHub", "Asks github.com for the public keys of this name. Nothing else is sent.", vec![field("GitHub name", "", "")], |_| Ok(()))? {
                Ok(v) => ui.wait("Asking GitHub", move |_| github(&v[0]))?,
                Err(Left::Back) => continue,
                Err(e) => return Ok(Err(e)),
            },
            Ok(_) => match ui.form("Public key", "One line that begins with ssh-ed25519, ssh-rsa or ecdsa. Pasting works over the serial cable.", vec![field("Key", "", "")], |v| if v[0].split(' ').count() >= 2 && (v[0].starts_with("ssh-") || v[0].starts_with("ecdsa-") || v[0].starts_with("sk-")) { Ok(()) } else { bail!("That is not a public key.") })? {
                Ok(v) => Ok(v),
                Err(Left::Back) => continue,
                Err(e) => return Ok(Err(e)),
            },
            Err(e) => return Ok(Err(e)),
        };
        match r {
            Ok(k) => for k in k { if !p.keys.contains(&k) { p.keys.push(k) } },
            Err(e) => drop(ui.note("SSH keys", &format!("{e:#}"))?),
        }
    }
}
/// Does everything in the plan. What fails after the account was made is reported, because it can be done again later.
fn apply(p: &Plan, api: &mut Api, code: &str, say: &dyn Fn(&str)) -> Result<String> {
    say("Making your account");
    api.post("setup", json!({ "code": code, "name": p.name, "password": p.password }))?;
    let mut more = String::new();
    let mut part = |what: &str, r: Result<Value>| match r {
        Ok(v) => v,
        Err(e) => {
            more += &format!("\n{what} could not be set: {e:#}. You can do that in the dashboard.\n");
            Value::Null
        }
    };
    say("Setting the name and the time zone");
    part("The name and time zone", api.post("settings", json!({ "hostname": p.host, "timezone": p.zone })));
    if !p.keys.is_empty() {
        say("Saving the SSH keys");
        let mut keys: Vec<String> = api.get("settings").ok().and_then(|s| serde_json::from_value(s["ssh_keys"].clone()).ok()).unwrap_or_default();
        keys.extend(p.keys.iter().filter(|k| !keys.contains(k)).cloned().collect::<Vec<_>>());
        part("The SSH keys", api.post("settings", json!({ "ssh_keys": keys })));
    }
    let mut restart = false;
    if p.panel {
        say("Switching the display on");
        restart = part("The display", api.put("panel", json!({ "on": true })))["restart"] == true;
    }
    if p.fixed {
        say("Changing the network");
        part("The network", network_change(api, &p.address, &p.gateway, &p.dns));
    }
    if restart {
        more += "\nThe small display starts working after the next restart.\n";
    }
    Ok(more)
}
/// The change is undone after 90 seconds unless it is confirmed. From here it can always be corrected, so it is.
pub fn network_change(api: &mut Api, address: &str, gateway: &str, dns: &str) -> Result<Value> {
    let dns: Vec<&str> = dns.split([',', ' ']).filter(|d| !d.is_empty()).collect();
    // Without a choice of its own, a fixed address asks the router, as most home networks do.
    let dns = if dns.is_empty() && !address.is_empty() { vec![gateway] } else { dns };
    api.put("network", json!({ "address": address, "gateway": gateway, "dns": dns }))?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    api.post("network/keep", json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn mistakes_are_noticed_before_anything_is_changed() {
        assert!(network_ok(&v(&["192.168.1.50/24", "192.168.1.1", ""])).is_ok());
        assert!(network_ok(&v(&["192.168.1.50/24", "192.168.1.1", "9.9.9.9, 1.1.1.1"])).is_ok());
        for bad in [["192.168.1.50", "192.168.1.1", ""], ["192.168.1.50/24", "192.168.2.1", ""], ["192.168.1.50/24", "192.168.1.50", ""], ["192.168.1.0/24", "192.168.1.1", ""], ["192.168.1.255/24", "192.168.1.1", ""], ["192.168.1.50/24", "192.168.1.1", "x"], ["1.2.3.4/0", "1.2.3.5", ""]] {
            assert!(network_ok(&v(&bad)).is_err(), "{bad:?}");
        }
        assert!(host_ok("nuvora-2").is_ok() && host_ok("-a").is_err() && host_ok("A").is_err() && host_ok("").is_err());
        assert!(account_ok(&v(&["me", "long enough", "long enough"])).is_ok());
        assert!(account_ok(&v(&["me", "long enough", "other"])).is_err() && account_ok(&v(&["me", "short", "short"])).is_err() && account_ok(&v(&["a b", "long enough", "long enough"])).is_err());
        assert!(github("a/../b").is_err() && github("").is_err());
    }
}
