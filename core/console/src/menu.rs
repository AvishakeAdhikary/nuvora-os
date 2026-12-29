//! What a signed-in person can do here: enough to get a server back that cannot be reached over the network.
use crate::api::Api;
use crate::setup::{network_change, network_ok};
use crate::ui::{Ui, field, secret};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::time::Duration;

pub fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub fn sign_in(ui: &mut Ui, api: &mut Api) -> Result<bool> {
    let mut name = String::new();
    loop {
        let Ok(v) = ui.form("Sign in", "With the account of the dashboard.", vec![field("User name", &name, ""), secret("Password", "")], |_| Ok(()))? else { return Ok(false) };
        name = v[0].clone();
        let mut a = api.clone();
        let (r, a) = ui.wait("Signing in", move |_| (a.sign_in(&v[0], &v[1]), a))?;
        *api = a;
        match r {
            Ok(None) => return Ok(true),
            Ok(Some(id)) => {
                let Ok(v) = ui.form("Your code", "From your authenticator app, or a backup code.", vec![field("Code", "", "")], |_| Ok(()))? else { return Ok(false) };
                let mut a = api.clone();
                let (r, a) = ui.wait("Signing in", move |_| (a.sign_in_code(&id, &v[0]), a))?;
                *api = a;
                match r {
                    Ok(()) => return Ok(true),
                    Err(e) => drop(ui.note("That did not work", &format!("{e:#}"))?),
                }
            }
            Err(e) => drop(ui.note("That did not work", &format!("{e:#}"))?),
        }
    }
}
/// Ask the server while something moves on the screen.
pub fn call(ui: &mut Ui, api: &mut Api, title: &str, f: impl FnOnce(&mut Api) -> Result<Value> + Send) -> Result<Option<Value>> {
    let mut a = api.clone();
    let (r, a) = ui.wait(title, move |_| (f(&mut a), a))?;
    *api = a;
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            let _ = ui.note(title, &format!("{e:#}"))?;
            Ok(None)
        }
    }
}
/// Follow a long job until it ends. Its result, or what went wrong.
pub fn job(ui: &mut Ui, api: &mut Api, title: &str, start: impl FnOnce(&mut Api) -> Result<Value> + Send) -> Result<std::result::Result<Value, String>> {
    let mut a = api.clone();
    let r = ui.wait(title, move |say| -> Result<Value> {
        let id = start(&mut a)?["job"].clone();
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let jobs = a.get("jobs")?;
            let j = jobs.as_array().into_iter().flatten().find(|j| j["id"] == id).context("the job is not known any more")?;
            say(&format!("{} {}", s(&j["message"]), j["percent"].as_u64().map_or(String::new(), |p| format!("{p}%"))));
            match s(&j["state"]) {
                "running" => {}
                "done" => return Ok(j["result"].clone()),
                _ => anyhow::bail!("{}", s(&j["message"])),
            }
        }
    })?;
    Ok(r.map_err(|e| format!("{e:#}")))
}
const ITEMS: [&str; 10] = ["Network", "Apps", "Services", "Updates", "Small display", "Command line", "Problems and readings", "Restart", "Switch off", "Sign out"];
/// Takes the place of the small display, which only the boards with pins have.
const INSTALL: &str = "Install on a drive";
pub fn run(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let mut at = 0;
    // The small display needs the pins of a board. Its place is free on a PC.
    let grub = common::hw::starts_with_grub();
    let items: Vec<String> = ITEMS.map(|i| if grub && i == "Small display" { INSTALL } else { i }.to_owned()).to_vec();
    while api.signed_in() {
        match ui.pick("Menu", "", &items, at)? {
            Err(_) | Ok(9) => break,
            Ok(i) => {
                at = i;
                match i {
                    0 => network(ui, api)?,
                    1 => apps(ui, api)?,
                    2 => services(ui, api)?,
                    3 => updates(ui, api)?,
                    4 if grub => crate::install::run(ui, api, true)?,
                    4 => panel(ui, api)?,
                    5 => shell(ui, api)?,
                    6 => problems(ui, api)?,
                    7 => if ui.sure("Restart", "All apps stop and start again.", "Restart now")? { drop(call(ui, api, "Restarting", |a| a.post("power/reboot", json!({})))?) },
                    _ => if ui.sure("Switch off", "To start again, the power has to be taken away and given back.", "Switch off now")? { drop(call(ui, api, "Switching off", |a| a.post("power/poweroff", json!({})))?) },
                }
            }
        }
    }
    let mut a = api.clone();
    *api = ui.wait("Signing out", move |_| { a.sign_out(); a })?;
    Ok(())
}
fn network(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let Some(n) = call(ui, api, "Network", |a| a.get("network"))? else { return Ok(()) };
    let list: String = common::screen::addresses().iter().map(|(i, a)| format!("{i}: {a}\n")).collect();
    let saved = s(&n["saved"]["address"]);
    let text = format!("{}Now {}.", if list.is_empty() { "No address. Is the cable plugged in?\n".into() } else { list }, if saved.is_empty() { "automatic" } else { "with a fixed address" });
    match ui.pick("Network", &text, &["Automatic (DHCP)".into(), "Fixed address".into()], !saved.is_empty() as usize)? {
        Ok(0) => drop(call(ui, api, "Changing the network", |a| network_change(a, "", "", ""))?),
        Ok(_) => {
            let dns: Vec<&str> = n["saved"]["dns"].as_array().into_iter().flatten().map(s).collect();
            let f = vec![field("Address", saved, "such as 192.168.1.50/24"), field("Router", s(&n["saved"]["gateway"]), "such as 192.168.1.1"), field("DNS servers", &dns.join(", "), "empty: the router")];
            if let Ok(v) = ui.form("Fixed address", "", f, network_ok)? {
                call(ui, api, "Changing the network", move |a| network_change(a, &v[0], &v[1], &v[2]))?;
            }
        }
        Err(_) => {}
    }
    Ok(())
}
fn apps(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let mut at = 0;
    loop {
        let Some(v) = call(ui, api, "Apps", |a| a.get("apps"))? else { return Ok(()) };
        let list: Vec<&Value> = v.as_array().into_iter().flatten().filter(|a| a["installed"].is_object()).collect();
        if list.is_empty() {
            return ui.note("Apps", "No app is installed. Install apps in the dashboard.").map(drop);
        }
        let names: Vec<String> = list.iter().map(|a| format!("{:<28}{}", s(&a["name"]), s(&a["state"]))).collect();
        let Ok(i) = ui.pick("Apps", "", &names, at)? else { return Ok(()) };
        at = i;
        let id = s(&list[i]["id"]).to_owned();
        let Ok(what) = ui.pick(s(&list[i]["name"]), &format!("State: {}", s(&list[i]["state"])), &["Restart".into(), "Turn off".into(), "Turn on".into(), "Last messages".into()], 0)? else { continue };
        if what == 3 {
            if let Some(l) = call(ui, api, "Messages", move |a| a.get(&format!("logs?app={id}&lines=60")))? {
                let t: Vec<&str> = l.as_array().into_iter().flatten().map(|l| s(&l["text"])).collect();
                let _ = ui.note("Last messages", &t.join("\n"))?;
            }
        } else {
            let verb = ["restart", "disable", "enable"][what];
            call(ui, api, "Working", move |a| a.post(&format!("apps/{id}/{verb}"), json!({})))?;
        }
    }
}
fn services(ui: &mut Ui, api: &mut Api) -> Result<()> {
    const KNOWN: [(&str, &str); 4] = [("nuvorad.service", "Dashboard"), ("ssh.service", "SSH"), ("systemd-networkd.service", "Network"), ("systemd-resolved.service", "Name lookups")];
    let Some(v) = call(ui, api, "Services", |a| a.get("services"))? else { return Ok(()) };
    let state = |u: &str| v.as_array().into_iter().flatten().find(|x| x["unit"] == u).map_or("off".into(), |x| s(&x["state"]).to_owned());
    let names: Vec<String> = KNOWN.iter().map(|(u, n)| format!("{n:<20}{}", state(u))).collect();
    let failed: Vec<&str> = v.as_array().into_iter().flatten().filter(|x| x["state"] == "failed").map(|x| s(&x["unit"])).collect();
    let text = if failed.is_empty() { "Nothing has failed. Enter restarts a service.".into() } else { format!("Failed: {}", failed.join(", ")) };
    if let Ok(i) = ui.pick("Services", &text, &names, 0)? {
        let unit = KNOWN[i].0;
        call(ui, api, "Restarting", move |a| a.post(&format!("services/{unit}/restart"), json!({})))?;
        // The dashboard needs a moment before it answers again.
        ui.wait("Restarting", |_| std::thread::sleep(Duration::from_secs(3)))?;
    }
    Ok(())
}
fn updates(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let Some(v) = call(ui, api, "Updates", |a| a.get("updates"))? else { return Ok(()) };
    match ui.pick("Updates", &format!("This is NuvoraOS {}.", s(&v["version"])), &["Look for a new version".into(), "Go back to the previous version".into()], 0)? {
        Ok(0) => {
            let Some(n) = call(ui, api, "Asking GitHub", |a| a.post("updates/check", json!({})))? else { return Ok(()) };
            if n["newer"] != true {
                return ui.note("Updates", "You have the newest version.").map(drop);
            }
            if ui.sure("Updates", &format!("Version {} is ready. If it does not start, the old one comes back by itself.", s(&n["version"])), "Download and install")? {
                let r = job(ui, api, "Installing the update", |a| a.post("updates/install", json!({})))?;
                let _ = ui.note("Installing the update", &r.map_or_else(|e| e, |_| "Done. The new version starts at the next restart.".into()))?;
            }
        }
        Ok(_) if v["other_available"] != true => drop(ui.note("Updates", "There is no other version on this card.")?),
        Ok(_) => {
            if ui.sure("Go back", "The previous version starts at the next restart. Apps and data stay.", "Go back and restart")? && call(ui, api, "Going back", |a| a.post("updates/rollback", json!({})))?.is_some() {
                call(ui, api, "Restarting", |a| a.post("power/reboot", json!({})))?;
            }
        }
        Err(_) => {}
    }
    Ok(())
}
fn panel(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let Some(v) = call(ui, api, "Small display", |a| a.get("panel"))? else { return Ok(()) };
    let mut p = v["saved"].clone();
    let on = p["on"] == true;
    let text = format!("Wires: VCC pin 1 (3.3 V), SDA pin 3, SCL pin 5, GND pin 9.\nIt is {}. {}", if on { "on" } else { "off" }, s(&v["error"]));
    if let Ok(i) = ui.pick("Small display", &text, &["On".into(), "Off".into()], !on as usize)? {
        p["on"] = json!(i == 0);
        if call(ui, api, "Small display", move |a| a.put("panel", p))?.is_some_and(|r| r["restart"] == true) && i == 0 {
            let _ = ui.note("Small display", "It starts working after the next restart.")?;
        }
    }
    Ok(())
}
fn problems(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let Some(a) = call(ui, api, "Problems", |a| a.get("alerts"))? else { return Ok(()) };
    let m = common::hw::memory();
    let mut t: String = a.as_array().into_iter().flatten().map(|a| format!("- {}\n", s(&a["title"]))).collect();
    if t.is_empty() {
        t = "No problems.\n".into();
    }
    t += &format!("\nMemory: {} of {} MB free\n", m.available >> 20, m.total >> 20);
    for (n, d) in [("Data", common::apps_dir()), ("System", "/".into())] {
        if let Some(x) = common::hw::space(&d) {
            t += &format!("{n}: {} of {} MB free\n", x.available >> 20, x.total >> 20);
        }
    }
    for x in common::hw::temperatures() {
        t += &format!("{}: {:.0} C\n", x.name, x.celsius);
    }
    ui.note("Problems and readings", &t).map(drop)
}
/// The same terminal as in the dashboard, with the same rules: it has to be switched on, and asks for the password again.
fn shell(ui: &mut Ui, api: &mut Api) -> Result<()> {
    let Some(v) = call(ui, api, "Command line", |a| a.get("terminal"))? else { return Ok(()) };
    if v["enabled"] != true {
        return ui.note("Command line", "It is switched off. Switch it on in the dashboard under Terminal.").map(drop);
    }
    let Ok(p) = ui.form("Command line", "Type exit to come back here.", vec![secret("Your password again", "")], |_| Ok(()))? else { return Ok(()) };
    let Some(t) = call(ui, api, "Command line", move |a| { a.post("confirm", json!({ "password": p[0] }))?; a.post("terminal", json!({})) })? else { return Ok(()) };
    let size = ui.term.size()?;
    let r = connect(api, s(&t["ticket"]), size.width, size.height);
    ui.stop();
    let r = r.and_then(|mut ws| { ratatui::crossterm::terminal::enable_raw_mode()?; pump(&mut ws) });
    *ui = Ui::start()?;
    if let Err(e) = r {
        let _ = ui.note("Command line", &format!("{e:#}"))?;
    }
    Ok(())
}
type Socket = tungstenite::WebSocket<std::net::TcpStream>;
fn connect(api: &Api, ticket: &str, cols: u16, rows: u16) -> Result<Socket> {
    use tungstenite::client::IntoClientRequest;
    let mut q = format!("ws://{}/api/terminal/socket?ticket={ticket}&cols={cols}&rows={rows}", crate::api::address()).into_client_request()?;
    q.headers_mut().insert("cookie", format!("nuvora={}", api.cookie()).parse()?);
    let s = std::net::TcpStream::connect(crate::api::address())?;
    let (ws, _) = tungstenite::client(q, s).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(ws)
}
fn pump(ws: &mut Socket) -> Result<()> {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use tungstenite::Message;
    let mut out = std::io::stdout();
    let fd = ws.get_ref().as_raw_fd();
    let mut idle = std::time::Instant::now();
    loop {
        let mut p = [libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd, events: libc::POLLIN, revents: 0 }];
        unsafe { libc::poll(p.as_mut_ptr(), 2, 1000) };
        if p[0].revents != 0 {
            let mut b = [0u8; 1024];
            let n = std::io::stdin().read(&mut b)?;
            if n == 0 {
                return Ok(());
            }
            idle = std::time::Instant::now();
            ws.send(Message::Binary(b[..n].to_vec().into()))?;
        }
        if p[1].revents != 0 {
            match ws.read() {
                Ok(Message::Binary(b)) => {
                    out.write_all(&b)?;
                    out.flush()?;
                }
                Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => return Ok(()),
                Ok(_) => {}
                Err(e) => return Err(e.into()),
            }
        }
        // Somebody walked away from an open shell.
        if idle.elapsed() > crate::ui::IDLE * 3 || crate::ui::END.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
    }
}
