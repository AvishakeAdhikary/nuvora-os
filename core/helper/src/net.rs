//! Addresses, firewall and port forwards.
use crate::util;
use anyhow::{Context, Result, bail};
use common::proto::{Firewall, Network};
use std::fmt::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Mutex;

fn cidr(s: &str) -> Result<(IpAddr, u8)> {
    let (a, p) = s.split_once('/').unwrap_or((s, ""));
    let ip: IpAddr = a.parse().with_context(|| format!("{s} is not an address"))?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let p = if p.is_empty() { max } else { p.parse().ok().filter(|p| *p <= max).with_context(|| format!("{s}: bad prefix"))? };
    Ok((ip, p))
}
fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64)
}

/// The nftables commands for saved rules and the ports of enabled apps.
pub fn ruleset(f: &Firewall, tcp: &[u16], udp: &[u16], gated: &[u16], caddy: bool, own: &[(u16, String, u16)]) -> Result<String> {
    let mut o = String::from(
        "flush chain inet nuvora owner\nflush set inet nuvora app_tcp\nflush set inet nuvora app_udp\n\
         flush chain inet nuvora_nat prerouting\nflush chain inet nuvora_nat postrouting\n",
    );
    for (name, ports) in [("app_tcp", tcp), ("app_udp", udp)] {
        if !ports.is_empty() {
            let list: Vec<String> = ports.iter().map(u16::to_string).collect();
            let _ = writeln!(o, "add element inet nuvora {name} {{ {} }}", list.join(", "));
        }
    }
    for r in &f.rules {
        let verdict = match r.action.as_str() {
            "allow" => "accept",
            "deny" => "drop",
            a => bail!("unknown firewall action {a}"),
        };
        let mut from = String::new();
        if !r.source.is_empty() {
            let (ip, p) = cidr(&r.source)?;
            from = format!("{} saddr {ip}/{p} ", if ip.is_ipv4() { "ip" } else { "ip6" });
        }
        let protos: &[&str] = match r.proto.as_str() {
            "tcp" => &["tcp"],
            "udp" => &["udp"],
            "" => &["tcp", "udp"],
            p => bail!("unknown protocol {p}"),
        };
        match r.port {
            Some(p) => {
                for proto in protos {
                    // The port that was asked for. Ports of the dashboard and of apps behind it are redirected.
                    let _ = writeln!(o, "add rule inet nuvora owner {from}meta l4proto {proto} ct original proto-dst {p} {verdict}");
                }
            }
            None if from.is_empty() => bail!("a rule needs an address or a port"),
            None if r.proto.is_empty() => {
                let _ = writeln!(o, "add rule inet nuvora owner {from}{verdict}");
            }
            None => {
                let _ = writeln!(o, "add rule inet nuvora owner {from}meta l4proto {} {verdict}", r.proto);
            }
        }
    }
    for w in &f.forwards {
        let to: Ipv4Addr = w.to.parse().with_context(|| format!("{} is not an IPv4 address", w.to))?;
        if !private(to) {
            bail!("port forwards can only go to a private address, not {to}");
        }
        if !matches!(w.proto.as_str(), "tcp" | "udp") || w.port == 0 || w.to_port == 0 {
            bail!("a port forward needs tcp or udp and two ports");
        }
        if matches!(w.port, 22 | 80 | 8443 | 8444) {
            bail!("port {} is used by this server", w.port);
        }
        // The board's kernel has no nft_fib_inet, so `fib daddr type local` cannot be used. The server routes
        // nothing else (the forward chain drops it), so packets sent to its network card are for itself.
        // Container bridges are the one exception, and their traffic is left alone.
        let _ = writeln!(o, "add rule inet nuvora_nat prerouting iifname != {{ \"docker0\", \"hassio\" }} iifname != \"nvo*\" meta nfproto ipv4 meta pkttype host {} dport {} dnat ip to {to}:{}", w.proto, w.port, w.to_port);
        let _ = writeln!(o, "add rule inet nuvora_nat postrouting ip daddr {to} {} dport {} ct status dnat masquerade", w.proto, w.to_port);
    }
    // The owner's own containers: their network ends here, so the world sees this machine's address.
    o.push_str("add rule inet nuvora_nat postrouting ip saddr 10.213.0.0/16 oifname != \"nvo*\" masquerade\n");
    for (port, to, inner) in own {
        let _ = writeln!(o, "add rule inet nuvora_nat prerouting iifname != \"nvo*\" meta nfproto ipv4 meta pkttype host udp dport {port} dnat ip to {to}:{inner}");
    }
    if !gated.is_empty() {
        // The dashboard asks who it is and passes the page on. Without it, these ports stay closed.
        let list: Vec<String> = gated.iter().map(u16::to_string).collect();
        let _ = writeln!(o, "add rule inet nuvora_nat prerouting iifname != {{ \"docker0\", \"hassio\" }} iifname != \"nvo*\" meta pkttype host tcp dport {{ {} }} redirect to :8444", list.join(", "));
    }
    // The dashboard's port for HTTPS. Caddy takes 443 itself and passes the dashboard on.
    if !caddy {
        o.push_str("add rule inet nuvora_nat prerouting iifname != { \"docker0\", \"hassio\" } iifname != \"nvo*\" meta pkttype host tcp dport 443 redirect to :8443\n");
    }
    Ok(o)
}

pub fn apply_firewall() -> Result<()> {
    // Read and apply in one step, so that two installs at once cannot load an older list last.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (mut tcp, mut udp, mut gated) = (vec![], vec![], vec![]);
    let all = crate::apps::all_installed();
    let (own, direct) = (all.iter().any(|(a, i)| a.method == common::manifest::Method::Container && i.enabled), crate::own::udp(&all));
    for (app, i) in all.into_iter().filter(|(_, i)| i.enabled) {
        let behind = !matches!(i.gate.as_deref().unwrap_or(&app.gate), "" | "off");
        if behind { &mut gated } else { &mut tcp }.extend(app.port.filter(|_| !app.local));
        tcp.extend(app.tcp);
        udp.extend(app.udp);
    }
    for d in crate::deploy::load() {
        tcp.push(d.port);
    }
    tcp.extend(crate::sites::ports());
    for v in [&mut tcp, &mut udp, &mut gated] {
        v.sort();
        v.dedup();
    }
    let caddy = common::proto::installed("caddy").is_some_and(|i| i.enabled) && crate::apps::runs("caddy");
    let f: Firewall = util::load("firewall.json");
    util::run_in("nft", &["-f", "-"], Some(&ruleset(&f, &tcp, &udp, &gated, caddy, &direct)?))?;
    // Home Assistant's containers reach the network through this machine.
    let containers = common::proto::installed("homeassistant").is_some_and(|i| i.enabled);
    let fwd = if f.forwards.is_empty() && !containers && !own { "0" } else { "1" };
    std::fs::write("/proc/sys/net/ipv4/ip_forward", fwd).or_else(|e| if fwd == "0" { Ok(()) } else { Err(e) })?;
    Ok(())
}
pub fn set_firewall(f: Firewall) -> Result<()> {
    let old: Firewall = util::load("firewall.json");
    util::save("firewall.json", &f)?;
    if let Err(e) = apply_firewall() {
        util::save("firewall.json", &old)?;
        apply_firewall()?;
        return Err(e);
    }
    Ok(())
}

pub fn network_file(n: &Network) -> Result<String> {
    let mut o = String::from("[Match]\nType=ether\n\n[Network]\nMulticastDNS=yes\nLinkLocalAddressing=yes\n");
    if n.address.is_empty() {
        o.push_str("DHCP=yes\n");
    } else {
        let (ip, p) = cidr(&n.address)?;
        if !n.address.contains('/') {
            bail!("write the address with its prefix, such as 192.168.1.50/24");
        }
        let _ = writeln!(o, "Address={ip}/{p}");
        if !n.gateway.is_empty() {
            let _ = writeln!(o, "Gateway={}", n.gateway.parse::<IpAddr>().context("bad gateway")?);
        }
    }
    for d in &n.dns {
        let _ = writeln!(o, "DNS={}", d.parse::<IpAddr>().with_context(|| format!("{d} is not an address"))?);
    }
    if n.address.is_empty() {
        o.push_str("\n[DHCPv4]\nClientIdentifier=mac\n");
        if !n.dns.is_empty() {
            o.push_str("UseDNS=no\n");
        }
    }
    Ok(o)
}
const LIVE: &str = "/run/systemd/network/10-nuvora.network";
/// Counts changes. Held while one is kept or undone, so that only one of the two happens.
static CHANGE: Mutex<u64> = Mutex::new(0);
fn change() -> std::sync::MutexGuard<'static, u64> {
    CHANGE.lock().unwrap_or_else(|e| e.into_inner())
}

fn put_network(text: Option<&str>) -> Result<()> {
    match text {
        Some(t) => util::write(LIVE.as_ref(), t, 0o644)?,
        None => drop(std::fs::remove_file(LIVE)),
    }
    util::run("networkctl", &["reload"]).map(drop)
}
fn saved() -> std::path::PathBuf {
    common::state_dir().join("system/network")
}
/// Apply now, and go back on our own unless the owner confirms the page still works.
pub fn set_network(n: Network) -> Result<()> {
    let text = network_file(&n)?;
    let mut count = change();
    put_network(Some(&text))?;
    util::write(&saved().with_extension("pending"), &text, 0o644)?;
    *count += 1;
    let ticket = *count;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(90));
        let n = change();
        if *n == ticket {
            eprintln!("network change was not confirmed; restoring the previous settings");
            let old = std::fs::read_to_string(saved()).ok();
            let _ = std::fs::remove_file(saved().with_extension("pending"));
            if let Err(e) = put_network(old.as_deref()) {
                eprintln!("could not restore the network: {e:#}");
            }
        }
    });
    Ok(())
}
pub fn keep() -> Result<serde_json::Value> {
    let mut count = change();
    let p = saved().with_extension("pending");
    if !p.exists() {
        bail!("there is no network change to keep; it may have been undone already");
    }
    std::fs::rename(p, saved())?;
    *count += 1;
    Ok(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::proto::{FirewallRule, Forward};
    #[test]
    fn firewall_rules() {
        let f = Firewall {
            rules: vec![
                FirewallRule { action: "deny".into(), source: "192.168.1.66".into(), ..Default::default() },
                FirewallRule { action: "allow".into(), port: Some(443), proto: "tcp".into(), ..Default::default() },
            ],
            forwards: vec![Forward { proto: "tcp".into(), port: 8022, to: "192.168.1.9".into(), to_port: 22, ..Default::default() }],
        };
        let r = ruleset(&f, &[8096], &[], &[3000], false, &[(5000, "10.213.0.2".into(), 53)]).unwrap();
        assert!(r.contains("owner ip saddr 192.168.1.66/32 drop"));
        assert!(r.contains("owner meta l4proto tcp ct original proto-dst 443 accept"));
        assert!(r.contains("dport 8022 dnat ip to 192.168.1.9:22"));
        assert!(r.contains("app_tcp { 8096 }"));
        assert!(r.contains("tcp dport { 3000 } redirect to :8444"));
        assert!(!r.contains("fib "), "missing from the board's kernel");
    }
    #[test]
    fn firewall_rejects_injection_and_public_targets() {
        let bad = |s: &str| Firewall { rules: vec![FirewallRule { action: "allow".into(), source: s.into(), ..Default::default() }], ..Default::default() };
        assert!(ruleset(&bad("1.2.3.4 accept; flush ruleset"), &[], &[], &[], false, &[]).is_err());
        assert!(ruleset(&bad(""), &[], &[], &[], false, &[]).is_err());
        let f = Firewall { forwards: vec![Forward { proto: "tcp".into(), port: 1, to: "8.8.8.8".into(), to_port: 1, ..Default::default() }], ..Default::default() };
        assert!(ruleset(&f, &[], &[], &[], true, &[]).is_err());
    }
    #[test]
    fn network_settings() {
        let n = Network { address: "192.168.1.5/24".into(), gateway: "192.168.1.1".into(), dns: vec!["1.1.1.1".into()] };
        assert!(network_file(&n).unwrap().contains("Address=192.168.1.5/24\nGateway=192.168.1.1\nDNS=1.1.1.1\n"));
        assert!(network_file(&Network { address: "192.168.1.5".into(), ..Default::default() }).is_err());
        assert!(network_file(&Network { dns: vec!["1.1.1.1\nAddress=6.6.6.6/8".into()], ..Default::default() }).is_err());
    }
}
