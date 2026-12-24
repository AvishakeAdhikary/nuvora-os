//! Sound for the whole machine: outputs, microphones, Bluetooth speakers and groups of speakers that play together.
//! PipeWire does the work. This module starts it, remembers the owner's choices and restores them.
use crate::{Progress, apps, util};
use anyhow::{Context, Result, bail};
use common::proto::{AudioAction, installed};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SERVER: &str = "unix:/run/nuvora-audio/pulse/native";
const TARGET: &str = "nuvora-audio.target";
const FILE: &str = "audio.json";
/// Names of the outputs that play on several speakers.
const GROUP: &str = "group_";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    on: bool,
    #[serde(default)]
    groups: Vec<Group>,
    /// Paired speakers, by address. They are connected again whenever they are in reach.
    #[serde(default)]
    speakers: BTreeMap<String, Speaker>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Group {
    name: String,
    members: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Speaker {
    name: String,
    /// Disconnected on purpose, so do not connect it again.
    #[serde(default)]
    away: bool,
}

fn pactl<S: AsRef<str>>(args: &[S]) -> Result<String> {
    let mut a = vec!["--server", SERVER];
    a.extend(args.iter().map(AsRef::as_ref));
    util::run("timeout", &[vec!["15", "pactl"], a].concat())
}
fn list(kind: &str) -> Vec<Value> {
    pactl(&["--format=json", "list", kind]).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn up() -> bool {
    pactl(&["info"]).is_ok()
}
fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("{GROUP}{s}")
}

// ---- Bluetooth, through BlueZ on the system bus

/// `[{path, interfaces}]` for every adapter and device.
fn bluez() -> BTreeMap<String, Value> {
    let Ok(t) = util::run("busctl", &["--json=short", "--timeout=5", "call", "org.bluez", "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"]) else {
        return BTreeMap::new();
    };
    let v: Value = serde_json::from_str(&t).unwrap_or_default();
    serde_json::from_value(v["data"][0].clone()).unwrap_or_default()
}
fn prop<'a>(o: &'a Value, interface: &str, name: &str) -> &'a Value {
    &o[format!("org.bluez.{interface}")][name]["data"]
}
struct Device {
    path: String,
    adapter: String,
    mac: String,
    name: String,
    paired: bool,
    connected: bool,
    audio: bool,
    battery: Value,
    signal: Value,
}
fn devices(all: &BTreeMap<String, Value>) -> Vec<Device> {
    all.iter()
        .filter_map(|(path, o)| {
            let d = |n: &str| prop(o, "Device1", n);
            let uuids: Vec<&str> = d("UUIDs").as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let icon = d("Icon").as_str().unwrap_or("");
            Some(Device {
                mac: d("Address").as_str()?.to_owned(),
                adapter: d("Adapter").as_str()?.to_owned(),
                path: path.clone(),
                name: d("Alias").as_str().unwrap_or("").to_owned(),
                paired: d("Paired") == true,
                connected: d("Connected") == true,
                // Audio sink, or LE audio. Before pairing, some speakers only show their icon.
                audio: icon.starts_with("audio-") || uuids.iter().any(|u| u.starts_with("0000110b") || u.starts_with("0000184e")),
                battery: prop(o, "Battery1", "Percentage").clone(),
                signal: d("RSSI").clone(),
            })
        })
        .collect()
}
fn adapters(all: &BTreeMap<String, Value>) -> Vec<(String, String)> {
    all.iter().filter_map(|(p, o)| Some((p.clone(), prop(o, "Adapter1", "Address").as_str()?.to_owned()))).collect()
}
fn device_call(path: &str, method: &str) -> Result<()> {
    util::run("busctl", &["--timeout=40", "call", "org.bluez", path, "org.bluez.Device1", method])
        .map(drop)
        .map_err(|e| {
            let t = format!("{e:#}");
            let why = [
                ("page-timeout", "The speaker did not answer. Is it switched on and near?"),
                ("Host is down", "The speaker did not answer. Is it switched on and near?"),
                ("AuthenticationFailed", "The speaker refused. Put it in pairing mode and try again"),
                ("AuthenticationCanceled", "The speaker refused. Put it in pairing mode and try again"),
                ("ConnectionAttemptFailed", "The speaker did not answer. Put it in pairing mode and try again"),
                ("profile-unavailable", "The speaker is connected, but sound is not ready. Try again in a moment"),
            ];
            match why.iter().find(|(k, _)| t.contains(k)) {
                Some((_, w)) => anyhow::anyhow!("{w}"),
                None => e,
            }
        })
}
fn power(all: &BTreeMap<String, Value>) {
    for (path, _) in adapters(all) {
        let _ = util::run("busctl", &["--timeout=5", "set-property", "org.bluez", &path, "org.bluez.Adapter1", "Powered", "b", "true"]);
    }
}
/// Look for speakers with every adapter. BlueZ searches only while the program that asked stays connected.
fn scan(p: &mut Progress) -> Result<()> {
    let _ = util::run("rfkill", &["unblock", "bluetooth"]);
    let all = bluez();
    let list = adapters(&all);
    if list.is_empty() {
        bail!("No Bluetooth adapter was found. The ZERO 3E has no Bluetooth of its own, so it needs a USB adapter");
    }
    power(&all);
    let mut c = Command::new("bluetoothctl").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    if let Some(mut i) = c.stdin.take() {
        for (_, mac) in &list {
            let _ = writeln!(i, "select {mac}\nscan on");
            std::thread::sleep(Duration::from_millis(300));
        }
        for n in 0..15u8 {
            p.say("Looking for speakers. Put yours in pairing mode", Some(n * 6));
            std::thread::sleep(Duration::from_secs(1));
        }
        let _ = writeln!(i, "quit");
    }
    std::thread::sleep(Duration::from_millis(300));
    let _ = c.kill();
    let _ = c.wait();
    Ok(())
}
fn mac_ok(m: &str) -> bool {
    m.len() == 17 && m.split(':').count() == 6 && m.split(':').all(|x| x.len() == 2 && x.bytes().all(|b| b.is_ascii_hexdigit()))
}
/// One adapter carries two or three good-quality streams, so spread the speakers over the adapters.
fn pick(seen: &[Device], mac: &str) -> Option<String> {
    let load = |a: &str| seen.iter().filter(|d| d.adapter == a && d.paired && d.audio && d.mac != mac).count();
    seen.iter().filter(|d| d.mac == mac).min_by_key(|d| (!d.paired, load(&d.adapter), d.signal.as_i64().map_or(200, |s| -s))).map(|d| d.path.clone())
}
fn pair(mac: &str, p: &mut Progress) -> Result<()> {
    if !mac_ok(mac) {
        bail!("not a Bluetooth address");
    }
    let mut seen = devices(&bluez());
    if pick(&seen, mac).is_none() {
        scan(p)?;
        seen = devices(&bluez());
    }
    let path = pick(&seen, mac).context("The speaker was not found. Put it in pairing mode and try again")?;
    let d = seen.iter().find(|d| d.path == path).unwrap();
    p.say(format!("Pairing with {}", d.name), None);
    if !d.paired {
        device_call(&path, "Pair")?;
    }
    util::run("busctl", &["set-property", "org.bluez", &path, "org.bluez.Device1", "Trusted", "b", "true"])?;
    p.say(format!("Connecting {}", d.name), None);
    let mut r = device_call(&path, "Connect");
    if r.is_err() {
        std::thread::sleep(Duration::from_secs(2));
        r = device_call(&path, "Connect");
    }
    change(|s| {
        s.speakers.insert(mac.to_owned(), Speaker { name: d.name.clone(), away: false });
        Ok(())
    })?;
    r
}
fn paired(mac: &str) -> Result<Vec<Device>> {
    let v: Vec<Device> = devices(&bluez()).into_iter().filter(|d| d.mac == mac && d.paired).collect();
    if v.is_empty() {
        bail!("that speaker is not paired");
    }
    Ok(v)
}

// ---- Outputs

fn change(f: impl FnOnce(&mut Saved) -> Result<()>) -> Result<()> {
    let mut s: Saved = util::load(FILE);
    f(&mut s)?;
    util::save(FILE, &s)
}
fn known(sinks: &[Value], name: &str) -> Result<()> {
    if !sinks.iter().any(|s| s["name"] == name) {
        bail!("that output is not connected now");
    }
    Ok(())
}
/// Create the outputs of all saved groups. Speakers join their group by themselves when they connect.
fn load_groups(s: &Saved) -> Result<()> {
    let have = list("sinks");
    for g in &s.groups {
        let id = slug(&g.name);
        if have.iter().any(|x| x["name"] == id.as_str()) {
            continue;
        }
        pactl(&[
            "load-module",
            "module-combine-sink",
            &format!("sink_name={id}"),
            &format!("sinks={}", g.members.join(",")),
            &format!("sink_properties=device.description=\"{}\"", g.name),
            // Speakers that answer sooner wait for the slowest one.
            "latency_compensate=true",
        ])?;
    }
    Ok(())
}
fn drop_group(id: &str) -> Result<()> {
    // The JSON form leaves out the number that is needed to unload a module.
    for l in pactl(&["list", "short", "modules"])?.lines() {
        let mut f = l.split('\t');
        if let (Some(index), Some("module-combine-sink"), Some(args)) = (f.next(), f.next(), f.next()) {
            if args.split_whitespace().any(|a| a == format!("sink_name={id}")) {
                pactl(&["unload-module", index])?;
            }
        }
    }
    Ok(())
}
/// Sound card and port of an output. Only real devices have them.
fn port(sinks: &[Value], name: &str) -> Result<(String, String)> {
    let s = sinks.iter().find(|s| s["name"] == name).context("that output is not connected now")?;
    let card = text(&s["properties"], "device.id");
    let card = list("cards")
        .into_iter()
        .find(|c| !card.is_empty() && c["properties"]["object.id"] == card)
        .context("this output has no delay setting of its own")?;
    Ok((text(&card, "name").to_owned(), text(s, "active_port").to_owned()))
}

/// Start the sound service and wait for it.
pub fn ensure() -> Result<()> {
    if util::uid("nuvora-audio").is_none() {
        bail!("this system has no sound service");
    }
    change(|s| {
        s.on = true;
        Ok(())
    })?;
    // Plugging in a Bluetooth adapter later starts BlueZ through this link.
    let wants = std::path::Path::new(apps::UNITS).join("bluetooth.target.wants");
    std::fs::create_dir_all(&wants)?;
    let _ = std::os::unix::fs::symlink("/lib/systemd/system/bluetooth.service", wants.join("bluetooth.service"));
    util::run("systemctl", &["daemon-reload"])?;
    util::run("systemctl", &["start", TARGET])?;
    let end = Instant::now() + Duration::from_secs(20);
    while !up() {
        if Instant::now() > end {
            bail!("the sound service did not start");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let s: Saved = util::load(FILE);
    let all = bluez();
    power(&all);
    load_groups(&s)
}
/// Apps that play or listen. Sound cannot be turned off while they run.
fn users() -> Vec<String> {
    ["homeassistant", "voice"].into_iter().filter(|id| installed(id).is_some_and(|i| i.enabled)).map(str::to_owned).collect()
}

pub fn act(a: AudioAction, p: &mut Progress) -> Result<Value> {
    use AudioAction::*;
    if let Power { on } = a {
        if on {
            ensure()?;
        } else {
            if let Some(id) = users().first() {
                bail!("{} uses the sound service. Turn that app off first", apps::get(id)?.0.name);
            }
            change(|s| {
                s.on = false;
                Ok(())
            })?;
            let _ = std::fs::remove_dir_all(std::path::Path::new(apps::UNITS).join("bluetooth.target.wants"));
            util::run("systemctl", &["stop", TARGET, "nuvora-audio.service", "bluetooth.service"])?;
        }
        return Ok(Value::Null);
    }
    if !up() {
        bail!("Sound is off. Turn it on first");
    }
    let sinks = list("sinks");
    match a {
        Power { .. } => {}
        Scan => scan(p)?,
        Pair { mac } => pair(&mac, p)?,
        Connect { mac } => {
            let d = paired(&mac)?;
            change(|s| {
                s.speakers.insert(mac, Speaker { name: d[0].name.clone(), away: false });
                Ok(())
            })?;
            device_call(&d[0].path, "Connect")?;
        }
        Disconnect { mac } => {
            for d in paired(&mac)? {
                device_call(&d.path, "Disconnect")?;
            }
            change(|s| {
                if let Some(x) = s.speakers.get_mut(&mac) {
                    x.away = true;
                }
                Ok(())
            })?;
        }
        Forget { mac } => {
            for d in paired(&mac)? {
                util::run("busctl", &["call", "org.bluez", &d.adapter, "org.bluez.Adapter1", "RemoveDevice", "o", &d.path])?;
            }
            change(|s| {
                s.speakers.remove(&mac);
                Ok(())
            })?;
        }
        Volume { name, percent, muted } => {
            let sources = list("sources");
            let kind = if sinks.iter().any(|s| s["name"] == name.as_str()) { "sink" } else { "source" };
            if kind == "source" {
                known(&sources, &name)?;
            }
            pactl(&[&format!("set-{kind}-volume"), &name, &format!("{}%", percent.min(100))])?;
            pactl(&[format!("set-{kind}-mute").as_str(), &name, if muted { "1" } else { "0" }])?;
            // The new level shows up in the state a moment later.
            std::thread::sleep(Duration::from_millis(200));
        }
        Default { name } => {
            if known(&sinks, &name).is_ok() {
                pactl(&["set-default-sink", &name])?;
            } else {
                known(&list("sources"), &name)?;
                pactl(&["set-default-source", &name])?;
            }
        }
        Group { name, members } => {
            let name = name.trim().to_owned();
            if name.is_empty() || name.len() > 40 || !name.chars().all(|c| c.is_alphanumeric() || " -_".contains(c)) {
                bail!("Use letters, digits, spaces and dashes for the name");
            }
            if members.len() < 2 {
                bail!("A group needs at least two speakers");
            }
            let mut saved: Saved = util::load(FILE);
            let id = slug(&name);
            let old = saved.groups.iter().find(|g| slug(&g.name) == id).cloned();
            for m in &members {
                // A member that is switched off right now may stay in the group.
                let kept = old.as_ref().is_some_and(|g| g.members.contains(m));
                if m.starts_with(GROUP) || m.contains([',', ' ', '"', '\'']) || (known(&sinks, m).is_err() && !kept) {
                    bail!("{m} cannot be part of a group");
                }
            }
            drop_group(&id)?;
            saved.groups.retain(|g| slug(&g.name) != id);
            saved.groups.push(self::Group { name, members });
            load_groups(&saved)?;
            util::save(FILE, &saved)?;
        }
        Ungroup { name } => {
            if !name.starts_with(GROUP) {
                bail!("that is not a group");
            }
            drop_group(&name)?;
            change(|s| {
                s.groups.retain(|g| slug(&g.name) != name);
                Ok(())
            })?;
        }
        Delay { name, ms } => {
            if !(-500..=1000).contains(&ms) {
                bail!("The delay goes from -500 to 1000 ms");
            }
            let (card, port) = port(&sinks, &name)?;
            pactl(&["set-port-latency-offset", &card, &port, &(ms * 1000).to_string()])?;
        }
        Test { name, seconds } => {
            known(&sinks, &name)?;
            play(&name, seconds.clamp(1, 60))?;
        }
    }
    Ok(Value::Null)
}
/// Short beats, twice a second. Speakers that are out of step are easy to hear with these.
fn beats(seconds: u8) -> Vec<u8> {
    let rate = 48000u32;
    (0..rate * seconds as u32)
        .flat_map(|n| {
            let t = (n % (rate / 2)) as f32 / rate as f32;
            let tone = if n % rate < rate / 2 { 880.0 } else { 660.0 };
            let v = if t < 0.06 { (t * tone * std::f32::consts::TAU).sin() * (1.0 - t / 0.06) * 0.5 } else { 0.0 };
            let s = ((v * 32767.0) as i16).to_le_bytes();
            [s[0], s[1], s[0], s[1]]
        })
        .collect()
}
fn play(sink: &str, seconds: u8) -> Result<()> {
    let mut c = Command::new("timeout")
        .args([&format!("{}", seconds as u32 + 20), "pacat", "--server", SERVER, "--playback", "--device", sink, "--format=s16le", "--rate=48000", "--channels=2", "--client-name=NuvoraOS", "--stream-name=Test"])
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let _ = c.stdin.take().context("no input")?.write_all(&beats(seconds));
    if !c.wait()?.success() {
        bail!("the test sound could not be played");
    }
    Ok(())
}

/// Monitors are copies of what an output plays, not microphones.
fn is_monitor(s: &Value) -> bool {
    text(s, "name").ends_with(".monitor") || s["properties"]["device.class"] == "monitor"
}
fn microphones(sources: &[Value]) -> Vec<String> {
    sources.iter().filter(|s| !is_monitor(s)).map(|s| text(s, "name").to_owned()).collect()
}
/// Everything the dashboard shows about sound.
pub fn status() -> Result<Value> {
    let saved: Saved = util::load(FILE);
    let all = bluez();
    let devs = devices(&all);
    let speakers: Vec<Value> = devs
        .iter()
        .filter(|d| d.audio || d.paired)
        .map(|d| json!({ "mac": d.mac, "name": d.name, "paired": d.paired, "connected": d.connected, "battery": d.battery, "signal": d.signal, "adapter": d.adapter.rsplit('/').next() }))
        .collect();
    let radios: Vec<Value> = adapters(&all).iter().map(|(p, m)| json!({ "id": p.rsplit('/').next(), "address": m, "speakers": devs.iter().filter(|d| &d.adapter == p && d.connected).count() })).collect();
    let on = up();
    let (sinks, sources, cards) = if on { (list("sinks"), list("sources"), list("cards")) } else { Default::default() };
    let info: Value = if on { pactl(&["--format=json", "info"]).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() } else { Value::Null };
    let device = |s: &Value| {
        let volume = s["volume"].as_object().and_then(|v| v.values().filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').trim().parse::<u32>().ok()).max());
        json!({ "name": s["name"], "label": s["description"], "volume": volume, "muted": s["mute"], "state": text(s, "state").to_lowercase() })
    };
    let outputs: Vec<Value> = sinks
        .iter()
        .map(|s| {
            let mut v = device(s);
            let name = text(s, "name");
            v["default"] = json!(info["default_sink_name"] == name);
            v["bluetooth"] = json!(name.starts_with("bluez_"));
            if let Some(g) = saved.groups.iter().find(|g| slug(&g.name) == name) {
                v["label"] = json!(g.name);
                v["members"] = json!(g.members);
            }
            let card = &s["properties"]["device.id"];
            if let Some(c) = cards.iter().find(|c| card.is_string() && c["properties"]["object.id"] == *card) {
                let off = text(&c["ports"][text(s, "active_port")], "latency_offset").split_whitespace().next().and_then(|n| n.parse::<i64>().ok());
                v["delay_ms"] = json!(off.unwrap_or(0) / 1000);
            }
            v
        })
        .collect();
    let inputs: Vec<Value> = sources
        .iter()
        .filter(|s| !is_monitor(s))
        .map(|s| {
            let mut v = device(s);
            v["default"] = json!(info["default_source_name"] == s["name"]);
            v
        })
        .collect();
    Ok(json!({ "on": on, "wanted": saved.on, "users": users(), "adapters": radios, "speakers": speakers, "outputs": outputs, "inputs": inputs }))
}

/// Restores sound after a start of the machine, then keeps groups and speakers in place.
pub fn watch() {
    if util::load::<Saved>(FILE).on {
        if let Err(e) = ensure() {
            eprintln!("sound: {e:#}");
        }
    }
    let mut round = 0u32;
    // Starts empty: a USB microphone often appears after the Voice app has started and found none.
    let mut mics: Vec<String> = vec![];
    loop {
        std::thread::sleep(Duration::from_secs(15));
        let s: Saved = util::load(FILE);
        if !s.on || !up() {
            continue;
        }
        let _ = load_groups(&s);
        // The speaker part of the Voice app looks for a microphone only when it starts.
        let now = microphones(&list("sources"));
        if mics != now && installed("voice").is_some_and(|i| i.enabled) {
            println!("microphones changed: {}", now.join(", "));
            let _ = util::run("systemctl", &["restart", "nuvora-app-voice-satellite.service"]);
            if !now.is_empty() {
                crate::home::link_new_microphone();
            }
        }
        mics = now;
        // Calling a speaker that is switched off takes radio time, so do it seldom and never while something plays.
        round += 1;
        if round % 4 == 0 && !s.speakers.is_empty() && !list("sinks").iter().any(|x| text(x, "state") == "RUNNING") {
            for d in devices(&bluez()) {
                if d.paired && !d.connected && s.speakers.get(&d.mac).is_some_and(|x| !x.away) {
                    let _ = device_call(&d.path, "Connect");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(adapter: &str, mac: &str, paired: bool, signal: i64) -> Device {
        Device { path: format!("{adapter}/{mac}"), adapter: adapter.into(), mac: mac.into(), name: "x".into(), paired, connected: paired, audio: true, battery: Value::Null, signal: json!(signal) }
    }
    #[test]
    fn speakers_spread_over_the_adapters() {
        let mut v = vec![dev("hci0", "A", true, -40), dev("hci0", "B", false, -40), dev("hci1", "B", false, -60)];
        assert_eq!(pick(&v, "B").unwrap(), "hci1/B");
        v[1].paired = true;
        assert_eq!(pick(&v, "B").unwrap(), "hci0/B", "a speaker stays where it is paired");
        assert!(pick(&v, "C").is_none());
    }
    #[test]
    fn names_and_addresses_are_checked() {
        assert!(mac_ok("AA:BB:CC:00:11:22"));
        assert!(!mac_ok("AA:BB:CC:00:11:2;") && !mac_ok("/org/bluez"));
        assert_eq!(slug("Living Room"), "group_living_room");
        assert_eq!(beats(1).len(), 48000 * 4);
    }
}
