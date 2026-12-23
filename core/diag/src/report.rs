//! Text for bug reports. Addresses, names and secrets are removed.
use common::hw;
use std::fmt::Write;
use std::process::Command;

fn out(p: &str, a: &[&str]) -> String {
    Command::new(p).args(a).env("LC_ALL", "C").output().map(|o| String::from_utf8_lossy(&o.stdout).trim_end().to_owned()).unwrap_or_else(|_| "not available".into())
}
/// Hide anything that identifies a person, network or account.
pub fn redact(text: &str) -> String {
    let host = hw::read("/etc/hostname").unwrap_or_default();
    text.lines()
        .map(|l| {
            let low = l.to_lowercase();
            if ["password", "passwd", "secret", "token", "api_key", "apikey", "authorization", "cookie", "private key", "setup code"].iter().any(|w| low.contains(w)) {
                return "[line removed: may contain a secret]".to_owned();
            }
            l.split(' ').map(|w| word(w, &host)).collect::<Vec<_>>().join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn word(w: &str, host: &str) -> String {
    let core = w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':');
    let addr = core.split(['/', '%']).next().unwrap_or("");
    let v4 = addr.rsplit_once(':').filter(|(a, _)| a.contains('.')).map(|(a, _)| a).unwrap_or(addr);
    let public = |ip: std::net::IpAddr| !(ip.is_loopback() || ip.is_unspecified());
    if core.is_empty() {
        return w.to_owned();
    }
    if v4.parse().is_ok_and(public) || (addr.contains("::") || addr.matches(':').count() == 7) && addr.parse().is_ok_and(public) {
        return w.replace(core, "[address]");
    }
    if core.len() == 17 && core.split(':').count() == 6 {
        return w.replace(core, "[mac]");
    }
    if core.contains('@') && core.contains('.') {
        return w.replace(core, "[email]");
    }
    if host.len() > 2 && host != "nuvora" && w.contains(host) {
        return w.replace(host, "[host]");
    }
    w.to_owned()
}
pub fn text() -> String {
    let mut o = String::new();
    let mut add = |t: &str, b: String| {
        let _ = writeln!(o, "== {t}\n{}\n", redact(&b));
    };
    let rel = |k: &str| common::release(k).unwrap_or_else(|| "unknown".into());
    add("System", format!("NuvoraOS {} ({})\nBoard {}\nKernel {}\nSlot {}\nUp {:.0} s", rel("NUVORA_VERSION"), rel("NUVORA_COMMIT"), hw::board().unwrap_or("unknown".into()), hw::kernel().unwrap_or_default(), hw::slot().unwrap_or("none".into()), hw::uptime().unwrap_or(0.0)));
    add("Processor and memory", format!("{:?}\n{:?}", hw::cpu(), hw::memory()));
    add("Temperatures", hw::temperatures().iter().map(|t| format!("{} {:.1}", t.name, t.celsius)).collect::<Vec<_>>().join("\n"));
    add("Accelerators", format!("GPU {:?}\nNPU {:?}\nVideo {:?}", hw::gpu(), hw::npu(), hw::video_blocks()));
    add("Hardware tests", std::fs::read_to_string(super::RESULTS).unwrap_or_else(|_| "not run since the last start".into()));
    add("Storage", format!("{}\n\n{}", out("lsblk", &["-o", "NAME,SIZE,TYPE,FSTYPE,MOUNTPOINTS"]), out("df", &["-h", "-x", "tmpfs", "-x", "devtmpfs"])));
    add("Network", out("ip", &["-br", "address"]));
    add("Failed services", out("systemctl", &["--failed", "--no-legend", "--plain"]));
    add("Apps", out("systemctl", &["list-units", "nuvora-*", "--all", "--no-legend", "--plain", "--no-pager"]));
    add("Kernel warnings", out("journalctl", &["-k", "-b", "-p", "warning", "-n", "80", "-o", "cat", "--no-pager"]));
    add("Service errors", out("journalctl", &["-b", "-p", "err", "-n", "80", "-o", "short-monotonic", "--no-hostname", "--no-pager"]));
    o
}
#[cfg(test)]
mod tests {
    use super::redact;
    #[test]
    fn removes_what_identifies_people() {
        let r = redact("eth0 UP 192.168.1.20/24 fe80::1/64 aa:bb:cc:dd:ee:ff\nmail me@example.com from 8.8.8.8:53\nDB_PASSWORD=abc\nlistening on 127.0.0.1 at 12:30:15");
        for s in ["192.168", "fe80", "aa:bb", "me@", "8.8.8.8", "abc"] {
            assert!(!r.contains(s), "{s} in {r}");
        }
        assert!(r.contains("127.0.0.1") && r.contains("12:30:15"));
    }
}
