//! The owner's own containers: reading a `docker run` command or a Compose file, and the pages to edit an app.
//! What is imported only fills a form. Nothing runs before the owner has looked at it and saved it.
use crate::{App, R, S, helper, not_found};
use anyhow::{Context, Result, bail};
use axum::extract::{Path, State};
use axum::{Json, Router, routing::*};
use common::manifest::{App as Manifest, Map, Method, OWN};
use common::proto::{Own, OwnFolder, OwnPart, Request, installed};
use saphyr_parser::{Event, Parser};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

const MOST: usize = 64 * 1024;

/// Lower-case letters, digits and hyphens.
fn slug(s: &str, most: usize) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c.to_ascii_lowercase());
        } else if !o.is_empty() && !o.ends_with('-') {
            o.push('-');
        }
    }
    o.truncate(most);
    o.trim_end_matches('-').to_owned()
}
fn short(image: &str) -> &str {
    let n = image.split('@').next().unwrap_or(image);
    let n = n.rsplit('/').next().unwrap_or(n);
    n.split(':').next().unwrap_or(n)
}

/// Words as a shell splits them. Nothing is replaced or run.
pub fn words(s: &str) -> Result<Vec<String>> {
    let (mut out, mut cur, mut has, mut quote) = (vec![], String::new(), false, None);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => cur.push(c),
            (Some(_), '\\') => match it.next() {
                Some('\n') => {}
                Some(n) if "\"\\$`".contains(n) => cur.push(n),
                Some(n) => cur.extend(['\\', n]),
                None => {}
            },
            (Some(_), _) => cur.push(c),
            (None, '\'' | '"') => (quote, has) = (Some(c), true),
            (None, '\\') => match it.next() {
                Some('\n') => {}
                Some('\r') => drop(it.next_if_eq(&'\n')),
                Some(n) => {
                    cur.push(n);
                    has = true;
                }
                None => {}
            },
            (None, c) if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                has = false;
            }
            (None, _) => cur.push(c),
        }
    }
    if quote.is_some() {
        bail!("A quotation mark is not closed.");
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// What could not be taken over, once each.
#[derive(Default)]
struct Notes(Vec<String>);
impl Notes {
    fn add(&mut self, s: impl Into<String>) {
        let s: String = s.into();
        if !self.0.contains(&s) && self.0.len() < 60 {
            self.0.push(s.chars().take(300).collect());
        }
    }
    fn skipped(&mut self, what: &str) {
        self.add(format!("{what} was left out: it does not apply here"));
    }
    fn unsafe_one(&mut self, what: &str) {
        self.add(format!("{what} was left out: containers get no rights on this machine"));
    }
}

/// `8080:80`, `127.0.0.1:8080:80/udp`, `9000-9002:9000-9002`, `80`
fn port(raw: &str, to: &mut Vec<Map>, n: &mut Notes) {
    let (nums, kind) = raw.split_once('/').unwrap_or((raw, "tcp"));
    let udp = match kind {
        "tcp" => false,
        "udp" => true,
        _ => return n.skipped(&format!("Port {raw}")),
    };
    // An IPv6 address in front has colons of its own.
    let nums = nums.rsplit_once("]:").map_or(nums, |(_, r)| r);
    let parts: Vec<&str> = nums.split(':').collect();
    let (host, inner) = match parts[..] {
        [a] => (a, a),
        [.., h, i] => (h, i),
        [] => return,
    };
    let range = |s: &str| -> Option<(u16, u16)> {
        let (a, b) = s.split_once('-').unwrap_or((s, s));
        let r = (a.parse().ok()?, b.parse().ok()?);
        (r.0 > 0 && r.0 <= r.1 && r.1 - r.0 < 32).then_some(r)
    };
    let (Some(i), h) = (range(inner), range(host)) else { return n.add(format!("Port {raw} was left out: it is not a number")) };
    let h = h.filter(|h| h.1 - h.0 == i.1 - i.0).unwrap_or(i);
    if parts.len() > 2 {
        n.add(format!("Port {} is open to your whole network, not only to {}", h.0, parts[..parts.len() - 2].join(":")));
    }
    for k in 0..=i.1 - i.0 {
        let (mut host, inner) = (h.0 + k, i.0 + k);
        if host < 1024 {
            let new = if host < 1000 { host + 8000 } else { host + 7000 };
            n.add(format!("Port {host} is reserved for this system, so {new} was chosen"));
            host = new;
        }
        if !to.iter().any(|m| m.host == host && m.udp == udp) {
            to.push(Map { host, to: inner, udp });
        }
    }
}
fn folder(raw: &str, p: &mut OwnPart, names: &mut Vec<String>, n: &mut Notes) {
    let mut parts = raw.split(':');
    let (a, b, options) = (parts.next().unwrap_or(""), parts.next(), parts.next().unwrap_or(""));
    let (from, path) = b.map_or(("", a), |b| (a, b));
    mount(from, path, options.split(',').any(|o| o == "ro"), p, names, n);
}
fn mount(from: &str, path: &str, ro: bool, p: &mut OwnPart, names: &mut Vec<String>, n: &mut Notes) {
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    if from.contains("docker.sock") || path.contains("docker.sock") {
        return n.add(format!("{from} was left out: there is no Docker here, and access to it would mean control over everything"));
    }
    if ["/etc/localtime", "/etc/timezone"].contains(&path) {
        return n.add("The time zone is set by this system");
    }
    if !path.starts_with('/') || ["/dev", "/proc", "/sys", "/etc", "/usr", "/lib"].iter().any(|s| path == *s) || ["/dev/", "/proc/", "/sys/"].iter().any(|s| path.starts_with(s)) {
        return n.unsafe_one(&format!("The folder {path}"));
    }
    let outside = from.starts_with(['/', '.', '~', '$']);
    if outside {
        n.add(format!("{from} is not used. The app gets a folder of its own for {path}, or choose the media library"));
        if path.rsplit('/').next().is_some_and(|f| f.contains('.') && !f.starts_with('.')) {
            n.add(format!("{path} looks like a file. Only folders can be connected"));
            return;
        }
    }
    if ro {
        n.add(format!("{path} can also be written to"));
    }
    if p.folders.iter().any(|f| f.path == path) {
        return;
    }
    // A named volume is shared by all containers that name it. A folder of the other machine too.
    let same = outside.then(|| format!("{}\n", from.trim_end_matches('/')));
    let base = if from.is_empty() || outside { format!("{}-{}", p.name, slug(path.rsplit('/').next().unwrap_or("data"), 20)) } else { slug(from, 36) };
    let known = same.as_ref().and_then(|s| names.iter().find_map(|x| x.strip_prefix(s.as_str())).map(str::to_owned));
    let name = known.unwrap_or_else(|| {
        let base = if base.is_empty() || base == "new" { "data".to_owned() } else { base };
        let taken = |x: &str| names.iter().any(|o| o == x || o.ends_with(&format!("\n{x}")));
        if !from.is_empty() && !outside { base } else { (1..).map(|i| if i == 1 { base.clone() } else { format!("{base}-{i}") }).find(|x| !taken(x)).unwrap_or_default() }
    });
    names.push(match same {
        Some(s) => s + &name,
        None => name.clone(),
    });
    p.folders.push(OwnFolder { name, path: path.into(), media: false });
}
fn variable(raw: &str, p: &mut OwnPart, n: &mut Notes) {
    match raw.split_once('=') {
        Some((k, v)) => drop(p.env.insert(k.trim().into(), v.into())),
        None => {
            n.add(format!("{raw} has no value yet. Fill it in below"));
            p.env.insert(raw.trim().into(), String::new());
        }
    }
}
/// `512m`, `1.5g`, `1073741824`
fn memory(s: &str) -> Option<u32> {
    let s = s.trim().to_ascii_lowercase();
    let s = s.trim_end_matches("ib").trim_end_matches('b');
    let (n, f) = match s.chars().last()? {
        'k' => (&s[..s.len() - 1], 1024.0),
        'm' => (&s[..s.len() - 1], 1_048_576.0),
        'g' => (&s[..s.len() - 1], 1_073_741_824.0),
        _ => (s, 1.0),
    };
    let mb = n.parse::<f64>().ok()? * f / 1_048_576.0;
    (mb >= 1.0 && mb < 4e6).then_some(mb as u32)
}

const FLAGS: &[&str] = &["-d", "--detach", "-i", "--interactive", "-t", "--tty", "--rm", "--init", "--no-healthcheck", "--read-only", "--oom-kill-disable", "--quiet", "-q"];
/// Options that would give a container rights on this machine.
const RIGHTS: &[&str] = &["--privileged", "--cap-add", "--device", "--device-cgroup-rule", "--gpus", "--pid", "--ipc", "--uts", "--userns", "--cgroupns", "--security-opt", "--volumes-from", "--runtime", "--sysctl", "--group-add"];

fn run(text: &str, n: &mut Notes) -> Result<Own> {
    let all = words(text)?;
    let mut it = all.into_iter().peekable();
    let mut seen = false;
    // `sudo docker run`, `docker container run`, `podman create`
    while let Some(w) = it.next_if(|w| !seen && (["sudo", "docker", "podman", "container", "run", "create"].contains(&w.as_str()))) {
        seen = w == "run" || w == "create";
    }
    if !seen {
        bail!("The command has to start with docker run.");
    }
    let (mut o, mut p, mut names, mut image) = (Own::default(), OwnPart { name: "app".into(), ..Default::default() }, vec![], None);
    while let Some(w) = it.next() {
        if !w.starts_with('-') || w == "-" {
            image = Some(w);
            break;
        }
        let (flag, mut value) = match w.split_once('=') {
            Some((f, v)) if w.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
            // `-p80:80`, `-itd` and `-dp 80:80`
            _ if !w.starts_with("--") && w.len() > 2 => {
                let mut rest = w[1..].trim_start_matches(['d', 'i', 't', 'q']).chars();
                let Some(f) = rest.next() else { continue };
                let v = rest.as_str().trim_start_matches('=');
                (format!("-{f}"), (!v.is_empty()).then(|| v.to_owned()))
            }
            _ => (w.clone(), None),
        };
        if FLAGS.contains(&flag.as_str()) {
            continue;
        }
        if flag == "--privileged" {
            if value.as_deref() != Some("false") {
                n.unsafe_one("--privileged");
            }
            continue;
        }
        if ["-P", "--publish-all"].contains(&flag.as_str()) {
            n.add("Every port has to be listed: add those that you need");
            continue;
        }
        if value.is_none() {
            value = it.next();
        }
        let v = value.with_context(|| format!("{flag} needs a value."))?;
        match flag.as_str() {
            "--name" => o.name = v,
            "-p" | "--publish" => port(&v, &mut o.ports, n),
            "-e" | "--env" => variable(&v, &mut p, n),
            "-v" | "--volume" => folder(&v, &mut p, &mut names, n),
            "--mount" => {
                let kv: BTreeMap<&str, &str> = v.split(',').map(|x| x.split_once('=').unwrap_or((x, "true"))).collect();
                let get = |a: &[&str]| a.iter().find_map(|k| kv.get(k)).copied().unwrap_or("");
                match get(&["type"]) {
                    "tmpfs" => n.skipped("--mount type=tmpfs"),
                    _ => mount(get(&["source", "src"]), get(&["target", "destination", "dst"]), kv.contains_key("readonly") || kv.contains_key("ro"), &mut p, &mut names, n),
                }
            }
            "-w" | "--workdir" => p.workdir = v,
            "-u" | "--user" => p.user = v,
            "--entrypoint" => p.command = vec![v],
            "-m" | "--memory" => p.memory_mb = memory(&v).unwrap_or(0),
            "--network" | "--net" => {
                if v == "host" {
                    n.add("The app gets a network of its own. List every port that it needs");
                }
            }
            "--restart" | "--pull" | "--platform" | "-h" | "--hostname" | "-l" | "--label" | "--log-driver" | "--log-opt" | "--health-cmd" | "--health-interval" | "--health-retries" | "--health-timeout" | "--health-start-period" | "--shm-size" | "--stop-timeout" | "--memory-swap" | "--memory-reservation" | "--network-alias" | "--expose" => {}
            f if RIGHTS.contains(&f) => n.unsafe_one(&format!("{f} {v}")),
            f => n.skipped(&format!("{f} {v}")),
        }
    }
    p.image = image.context("The command names no image.")?;
    p.args = it.collect();
    let s = slug(short(&p.image), 32);
    if !s.is_empty() {
        p.name = s;
    }
    if o.name.is_empty() {
        o.name = title(short(&p.image));
    }
    o.parts.push(p);
    Ok(o)
}
fn title(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Text(String),
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}
impl Node {
    fn get(&self, k: &str) -> Option<&Node> {
        match self {
            Node::Map(m) => m.iter().rev().find(|(x, _)| x == k).map(|x| &x.1),
            _ => None,
        }
    }
    fn text(&self) -> &str {
        match self {
            Node::Text(s) => s,
            _ => "",
        }
    }
    fn map(&self) -> &[(String, Node)] {
        match self {
            Node::Map(m) => m,
            _ => &[],
        }
    }
    fn list(&self) -> &[Node] {
        match self {
            Node::List(l) => l,
            _ => &[],
        }
    }
    fn weight(&self) -> usize {
        match self {
            Node::Text(s) => 1 + s.len() / 16,
            Node::List(l) => 1 + l.iter().map(Node::weight).sum::<usize>(),
            Node::Map(m) => 1 + m.iter().map(|(k, v)| 1 + k.len() / 16 + v.weight()).sum::<usize>(),
        }
    }
}
/// A YAML file with limits on depth and size, because a few lines that refer to each other can grow without end.
fn yaml(text: &str) -> Result<Node> {
    enum Open {
        List(usize, Vec<Node>),
        Map(usize, Vec<(String, Node)>, Option<String>),
    }
    let (mut open, mut marks, mut weight, mut done): (Vec<Open>, BTreeMap<usize, Node>, usize, Option<Node>) = (vec![], BTreeMap::new(), 0, None);
    for e in Parser::new_from_str(text) {
        let (e, _) = e.map_err(|e| anyhow::anyhow!("This is not a Compose file: {e}"))?;
        let node = match e {
            Event::Scalar(s, _, mark, _) => {
                let n = Node::Text(s.into_owned());
                if mark > 0 {
                    marks.insert(mark, n.clone());
                }
                n
            }
            Event::Alias(m) => marks.get(&m).cloned().context("This file refers to something that is not there.")?,
            Event::SequenceStart(m, ..) => {
                open.push(Open::List(m, vec![]));
                if open.len() > 40 {
                    bail!("This file is nested too deeply.");
                }
                continue;
            }
            Event::MappingStart(m, ..) => {
                open.push(Open::Map(m, vec![], None));
                if open.len() > 40 {
                    bail!("This file is nested too deeply.");
                }
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let (m, n) = match open.pop().context("This is not a Compose file.")? {
                    Open::List(m, l) => (m, Node::List(l)),
                    Open::Map(m, l, _) => (m, Node::Map(l)),
                };
                if m > 0 {
                    marks.insert(m, n.clone());
                }
                n
            }
            _ => continue,
        };
        weight += node.weight();
        if weight > 100_000 {
            bail!("This file is too large.");
        }
        match open.last_mut() {
            None => {
                done = Some(node);
                break;
            }
            Some(Open::List(_, l)) => l.push(node),
            Some(Open::Map(_, l, key)) => match key.take() {
                None => *key = Some(node.text().to_owned()),
                // `<<: *common` brings in the entries of another map. Those written here count more.
                Some(k) if k == "<<" => {
                    let more: Vec<_> = if let Node::List(l) = &node { l.iter().rev().flat_map(|x| x.map().to_vec()).collect() } else { node.map().to_vec() };
                    l.splice(0..0, more);
                }
                Some(k) => l.push((k, node)),
            },
        }
    }
    done.context("This file is empty.")
}
/// `${NAME:-default}` as Compose fills it in, without the values of another machine.
fn filled(s: &str, n: &mut Notes) -> String {
    let (mut o, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('$') {
        o.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix('$') {
            o.push('$');
            rest = r;
        } else if let Some((inside, after)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
            let end = inside.find([':', '-', '?', '+']).unwrap_or(inside.len());
            let (name, how) = inside.split_at(end);
            match how.strip_prefix(":-").or_else(|| how.strip_prefix('-')) {
                Some(d) => o.push_str(d),
                None => n.add(format!("{name} has no value yet. Fill it in below")),
            }
            rest = after;
        } else {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
            if end == 0 {
                o.push('$');
            } else {
                n.add(format!("{} has no value yet. Fill it in below", &rest[..end]));
            }
            rest = &rest[end..];
        }
    }
    o + rest
}
fn argv(v: &Node, n: &mut Notes) -> Result<Vec<String>> {
    match v {
        Node::List(l) => Ok(l.iter().map(|x| filled(x.text(), n)).collect()),
        v => words(&filled(v.text(), n)),
    }
}
/// The order of containers that wait for each other, as far as this can be satisfied.
fn compose(text: &str, n: &mut Notes) -> Result<Own> {
    let doc = yaml(text)?;
    let services = doc.get("services").map(Node::map).filter(|s| !s.is_empty()).context("There is no list of services in this file.")?;
    if services.len() > 12 {
        bail!("An app has 1 to 12 containers.");
    }
    let mut o = Own { name: doc.get("name").map(|x| filled(x.text(), n)).unwrap_or_default(), ..Default::default() };
    let mut names = vec![];
    // Containers find each other by these names, so they stay as they are where possible.
    let known: BTreeMap<&str, String> = services.iter().map(|(k, _)| (k.as_str(), slug(k, 32))).collect();
    for (key, s) in services {
        let mut p = OwnPart { name: known[key.as_str()].clone(), ..Default::default() };
        if p.name != *key {
            n.add(format!("{key} is called {} here. Other containers have to use this name", p.name));
        }
        p.image = s.get("image").map(|x| filled(x.text(), n)).unwrap_or_default();
        if p.image.is_empty() {
            bail!("{key} has no image. Images cannot be built here; use Deployments for your own code.");
        }
        for (k, v) in s.map() {
            match k.as_str() {
                "image" | "container_name" | "restart" | "hostname" | "labels" | "healthcheck" | "logging" | "expose" | "networks" | "profiles" | "pull_policy" | "platform" | "init" | "stop_grace_period" | "tty" | "stdin_open" | "shm_size" | "annotations" => {}
                "ports" => {
                    for x in v.list() {
                        if let Node::Map(_) = x {
                            let f = |k: &str| x.get(k).map(|v| filled(v.text(), n)).unwrap_or_default();
                            let (mut f, mut parts) = (f, vec![]);
                            let (host, to, kind) = (f("published"), f("target"), f("protocol"));
                            if !host.is_empty() {
                                parts.push(host);
                            }
                            parts.push(to);
                            port(&format!("{}/{}", parts.join(":"), if kind.is_empty() { "tcp" } else { &kind }), &mut o.ports, n);
                        } else {
                            port(&filled(x.text(), n), &mut o.ports, n);
                        }
                    }
                }
                "environment" => {
                    for x in v.list() {
                        variable(&filled(x.text(), n), &mut p, n);
                    }
                    for (k, x) in v.map() {
                        p.env.insert(k.clone(), filled(x.text(), n));
                    }
                }
                "volumes" => {
                    for x in v.list() {
                        if let Node::Map(_) = x {
                            let get = |k: &str| x.get(k).map(Node::text).unwrap_or("");
                            if get("type") == "tmpfs" {
                                n.skipped("tmpfs");
                            } else {
                                let (from, to) = (filled(get("source"), n), filled(get("target"), n));
                                mount(&from, &to, get("read_only") == "true", &mut p, &mut names, n);
                            }
                        } else {
                            folder(&filled(x.text(), n), &mut p, &mut names, n);
                        }
                    }
                }
                "command" => p.args = argv(v, n)?,
                "entrypoint" => p.command = argv(v, n)?,
                "working_dir" => p.workdir = filled(v.text(), n),
                "user" => p.user = filled(v.text(), n),
                "mem_limit" => p.memory_mb = memory(&filled(v.text(), n)).unwrap_or(0),
                "deploy" => p.memory_mb = v.get("resources").and_then(|r| r.get("limits")?.get("memory")).and_then(|m| memory(m.text())).unwrap_or(p.memory_mb),
                "depends_on" | "links" => {
                    let all: Vec<&str> = v.list().iter().map(|x| x.text().split(':').next().unwrap_or("")).chain(v.map().iter().map(|(k, _)| k.as_str())).collect();
                    for a in all {
                        if let Some(a) = known.get(a).filter(|a| **a != p.name && !p.after.contains(a)) {
                            p.after.push(a.clone());
                        }
                    }
                }
                "network_mode" => {
                    if v.text() == "host" {
                        n.add("The app gets a network of its own. List every port that it needs");
                    }
                }
                "build" => n.add(format!("{key}: the finished image is used, nothing is built")),
                "env_file" => n.add(format!("{key}: add the variables of its env_file below")),
                "privileged" | "cap_add" | "devices" | "device_cgroup_rules" | "pid" | "ipc" | "uts" | "userns_mode" | "security_opt" | "volumes_from" | "runtime" | "gpus" | "sysctls" | "group_add" | "cgroup" => {
                    if v.text() != "false" {
                        n.unsafe_one(&format!("{key}: {k}"));
                    }
                }
                "cap_drop" | "read_only" => {}
                _ => n.skipped(&format!("{key}: {k}")),
            }
        }
        o.parts.push(p);
    }
    if o.parts.len() > 1 {
        n.add("The containers share one network. Two of them cannot listen on the same port inside");
    }
    if o.name.is_empty() {
        o.name = title(&o.parts[0].name);
    }
    Ok(o)
}
pub fn import(text: &str) -> Result<(Own, Vec<String>)> {
    if text.len() > MOST {
        bail!("This text is too long.");
    }
    let mut n = Notes::default();
    let text = text.trim_start_matches('\u{feff}').trim();
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("");
    let mut o = if first.is_empty() {
        bail!("Paste a docker run command or a Compose file.")
    } else if ["docker ", "podman ", "sudo "].iter().any(|p| first.starts_with(p)) {
        run(&text[text.find(first).unwrap_or(0)..], &mut n)?
    } else {
        compose(text, &mut n)?
    };
    // The page is most likely behind the first port.
    o.port = o.ports.iter().find(|m| !m.udp).map_or(0, |m| m.host);
    Ok((o, n.0))
}

#[derive(Deserialize)]
struct Text {
    text: String,
}
async fn read(Json(b): Json<Text>) -> R {
    let (app, notes) = import(&b.text)?;
    Ok(Json(json!({ "app": app, "notes": notes })))
}
/// An app as the form shows it. Values that are secret stay here.
fn shown(m: &Manifest) -> Value {
    let values = installed(&m.id).map(|i| i.settings).unwrap_or_default();
    let mut hidden = vec![];
    let parts: Vec<OwnPart> = m.service.iter().map(|s| {
        let env = s.env.keys().map(|k| {
            let key = format!("{}.{k}", s.name);
            let secret = m.setting.iter().any(|x| x.secret && x.key == key);
            if secret && values.get(&key).is_some_and(|v| !v.is_empty()) {
                hidden.push(key.clone());
            }
            (k.clone(), if secret { String::new() } else { values.get(&key).cloned().unwrap_or_default() })
        }).collect();
        OwnPart {
            name: s.name.clone(), image: m.image.iter().find(|i| i.name == s.image).map(|i| i.reference.clone()).unwrap_or_default(), command: s.command.clone(), args: s.args.clone(),
            workdir: s.workdir.clone(), user: s.user.clone(), memory_mb: s.memory_mb, env, after: s.after.clone(),
            folders: s.binds.iter().map(|[from, to]| match from.strip_prefix("@media") {
                Some(r) => OwnFolder { name: r.trim_start_matches('/').into(), path: to.clone(), media: true },
                None => OwnFolder { name: from.clone(), path: to.clone(), media: false },
            }).collect(),
        }
    }).collect();
    json!({ "app": Own { id: m.id.clone(), name: m.name.clone(), summary: m.summary.clone(), port: m.port.unwrap_or(0), ports: m.map.clone(), parts, ..Default::default() }, "hidden": hidden })
}
fn own(id: &str) -> Result<Manifest> {
    let m = Manifest::load(id)?;
    if m.method != Method::Container {
        bail!("{} is not one of your own apps.", m.name);
    }
    Ok(m)
}
async fn one(Path(id): Path<String>) -> R {
    Ok(Json(shown(&own(&id).map_err(|_| not_found("That app"))?)))
}
async fn save(State(app): S, Json(mut b): Json<Own>) -> R {
    let new = b.id.is_empty();
    if new {
        let s = match slug(&b.name, 30) {
            // A name without Latin letters. The image has one.
            s if s.is_empty() => b.parts.first().map(|p| slug(short(&p.image), 30)).unwrap_or_default(),
            s => s,
        };
        if s.is_empty() {
            return Err(anyhow::anyhow!("Give the app a name.").into());
        }
        b.id = format!("{OWN}{s}");
        if Manifest::load(&b.id).is_ok() {
            return Err(anyhow::anyhow!("There is already an app of yours with this name.").into());
        }
    } else {
        own(&b.id)?;
    }
    let id = b.id.clone();
    if app.jobs.busy(&id) {
        return Err(anyhow::anyhow!("{} is already being changed.", b.name).into());
    }
    let title = format!("{} {}", if new { "Install" } else { "Change" }, b.name);
    Ok(Json(json!({ "id": id, "job": app.helper_job(&title, &id, Request::OwnSet { app: b, new }) })))
}
async fn check(Path(id): Path<String>) -> R {
    own(&id)?;
    Ok(Json(helper(Request::OwnCheck { id }).await?))
}
/// Once a day. One after another, because registries limit how often they are asked.
pub async fn check_all() {
    for m in tokio::task::spawn_blocking(Manifest::load_own).await.unwrap_or_default() {
        if installed(&m.id).is_some()
            && let Err(e) = helper(Request::OwnCheck { id: m.id.clone() }).await
        {
            eprintln!("{}: {e:#}", m.id);
        }
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/own", put(save)).route("/own/import", post(read)).route("/own/{id}", get(one)).route("/own/{id}/check", post(check))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_docker_command() {
        let (o, notes) = import("sudo docker run -d --name=my-app \\\n  -p 8096:80 -p 53:53/udp -e 'A=b c' -e TOKEN -v /srv/config:/config -v data:/data:ro --privileged \\\n --device /dev/dri -m 1.5g --restart unless-stopped -itv /var/run/docker.sock:/var/run/docker.sock ghcr.io/me/app:2 serve --port \"80 81\"").unwrap();
        let p = &o.parts[0];
        assert_eq!((o.name.as_str(), o.port, p.image.as_str(), p.name.as_str(), p.memory_mb), ("my-app", 8096, "ghcr.io/me/app:2", "app", 1536));
        assert_eq!(o.ports, [Map { host: 8096, to: 80, udp: false }, Map { host: 8053, to: 53, udp: true }]);
        assert_eq!((p.env["A"].as_str(), p.args.as_slice()), ("b c", &["serve".to_owned(), "--port".into(), "80 81".into()][..]));
        let f: Vec<_> = p.folders.iter().map(|f| (f.name.as_str(), f.path.as_str())).collect();
        assert_eq!(f, [("app-config", "/config"), ("data", "/data")]);
        for w in ["--privileged", "/dev/dri", "docker.sock", "TOKEN", "/srv/config", "8053"] {
            assert!(notes.iter().any(|n| n.contains(w)), "{w}: {notes:?}");
        }
    }
    #[test]
    fn nonsense_is_refused() {
        for t in ["", "docker ps", "docker run", "docker run -p", "docker run 'x", "a: b", "services:", "services: {}", "services:\n  a:\n    build: .", "[[[[", "docker run --name x", "- a\n- b"] {
            assert!(import(t).is_err(), "{t:?} was accepted");
        }
        // The names of a bomb: each line is ten times the one before.
        let bomb = (1..12).fold("a0: &a0 [x,x,x,x,x,x,x,x,x,x]\n".to_owned(), |s, i| s + &format!("a{i}: &a{i} [{}]\n", vec![format!("*a{}", i - 1); 10].join(",")));
        assert!(yaml(&bomb).unwrap_err().to_string().contains("too large"));
        assert!(yaml(&"[".repeat(60_000)).is_err());
    }
    #[test]
    fn a_compose_file() {
        let (o, notes) = import(r#"
# a comment
name: notes
x-common: &common
  restart: always
  environment: &env
    TZ: ${TZ:-Europe/Berlin}
services:
  web:
    <<: *common
    image: "me/notes:${VERSION-3}"
    ports: ["80:3000", "127.0.0.1:9000:9000", {target: 53, published: 5300, protocol: udp}]
    depends_on: {data_base: {condition: service_healthy}}
    environment:
      <<: *env
      DB_PASSWORD: ${DB_PASSWORD}
      PRICE: 5$$
    volumes: ["./files:/files", "uploads:/up", {type: volume, source: uploads, target: /again}]
    command: start --name "a b"
    deploy: {resources: {limits: {memory: 300M}}}
  data_base:
    image: postgres:17
    environment: [POSTGRES_PASSWORD, "A=1"]
    volumes: ["db:/var/lib/postgresql/data", "./files:/look"]
    cap_add: [SYS_ADMIN]
volumes: {db: {}, uploads: {}}
"#).unwrap();
        let (w, d) = (&o.parts[0], &o.parts[1]);
        assert_eq!((o.name.as_str(), w.image.as_str(), w.memory_mb, w.after.as_slice()), ("notes", "me/notes:3", 300, &["data-base".to_owned()][..]));
        assert_eq!(o.ports.iter().map(|m| (m.host, m.to, m.udp)).collect::<Vec<_>>(), [(8080, 3000, false), (9000, 9000, false), (5300, 53, true)]);
        assert_eq!((w.env["TZ"].as_str(), w.env["PRICE"].as_str(), w.env["DB_PASSWORD"].as_str()), ("Europe/Berlin", "5$", ""));
        assert_eq!(w.args, ["start", "--name", "a b"]);
        let f = |p: &OwnPart| p.folders.iter().map(|f| format!("{}:{}", f.name, f.path)).collect::<Vec<_>>();
        assert_eq!((f(w), f(d)), (vec!["web-files:/files".into(), "uploads:/up".into(), "uploads:/again".into()], vec!["db:/var/lib/postgresql/data".into(), "web-files:/look".to_owned()]));
        for x in ["cap_add", "DB_PASSWORD", "POSTGRES_PASSWORD", "data_base is called data-base", "8080", "127.0.0.1"] {
            assert!(notes.iter().any(|n| n.contains(x)), "{x}: {notes:?}");
        }
    }
    #[test]
    fn names() {
        assert_eq!((slug("My App (2)", 30).as_str(), slug("我的", 30).as_str(), short("a:5000/b/c:1@sha256:0")), ("my-app-2", "", "c"));
        assert_eq!((memory("512m"), memory("2GiB"), memory("1073741824"), memory("x")), (Some(512), Some(2048), Some(1024), None));
    }
}
