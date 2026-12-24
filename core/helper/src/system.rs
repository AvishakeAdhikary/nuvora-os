//! Host settings, power and readings that need root.
use crate::util;
use anyhow::{Result, bail};
use common::hw;
use common::proto::{Action, Tuning};
use serde_json::{Value, json};
use std::path::Path;

pub fn probe() -> Value {
    let npu = hw::read("/sys/kernel/debug/rknpu/load");
    // "NPU load:  12%"
    let load = npu.as_deref().and_then(|l| l.split(':').nth(1)?.trim().trim_end_matches(['%', ',']).parse::<u8>().ok());
    json!({
        "npu_load": load,
        "npu_driver": hw::read("/sys/kernel/debug/rknpu/version"),
        "rga_load": hw::read("/sys/kernel/debug/rkrga/load"),
        "video_sessions": hw::read("/proc/mpp_service/sessions-summary"),
        "reboot_needed": Path::new("/run/nuvora/reboot-needed").exists(),
    })
}

/// Units the owner may control besides apps. Anything else is refused.
const CONTROLLED: [&str; 9] = [
    "ssh.service", "nuvorad.service", "nftables.service", "systemd-timesyncd.service", "systemd-resolved.service",
    "systemd-networkd.service", "smbd.service", "nmbd.service", "nfs-server.service",
];
pub fn unit_action(unit: &str, action: Action) -> Result<()> {
    if !CONTROLLED.contains(&unit) {
        bail!("{unit} cannot be controlled from the dashboard");
    }
    let verb = match action {
        Action::Start => "start",
        Action::Restart => "restart",
        Action::Stop if matches!(unit, "ssh.service" | "smbd.service" | "nmbd.service" | "nfs-server.service") => "stop",
        Action::Stop => bail!("{unit} is needed by the system and cannot be stopped"),
    };
    util::run("systemctl", &["--no-block", verb, unit]).map(drop)
}

pub fn set_host(hostname: Option<String>, timezone: Option<String>) -> Result<()> {
    let base = common::state_dir().join("system");
    if let Some(h) = hostname {
        if h.is_empty() || h.len() > 63 || h.starts_with('-') || h.ends_with('-') || !h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            bail!("a host name can only use lower-case letters, digits and hyphens");
        }
        util::write(&base.join("hostname"), format!("{h}\n"), 0o644)?;
        util::write(Path::new("/etc/hostname"), format!("{h}\n"), 0o644)?;
        let hosts: String = std::fs::read_to_string("/etc/hosts")?
            .lines()
            .map(|l| if l.starts_with("127.0.1.1") { format!("127.0.1.1 {h}\n") } else { format!("{l}\n") })
            .collect();
        util::write(Path::new("/etc/hosts"), hosts, 0o644)?;
        util::run("hostname", &[&h])?;
        util::run("systemctl", &["restart", "systemd-resolved"])?;
    }
    if let Some(t) = timezone {
        let f = Path::new("/usr/share/zoneinfo").join(&t);
        if t.contains("..") || t.starts_with('/') || !f.is_file() {
            bail!("unknown time zone {t}");
        }
        util::write(&base.join("timezone"), format!("{t}\n"), 0o644)?;
        let tmp = Path::new("/etc/.localtime.new");
        let _ = std::fs::remove_file(tmp);
        std::os::unix::fs::symlink(f, tmp)?;
        std::fs::rename(tmp, "/etc/localtime")?;
    }
    Ok(())
}

pub fn ssh_keys(keys: Option<Vec<String>>) -> Result<Value> {
    let f = common::state_dir().join("ssh/authorized_keys/admin");
    if let Some(keys) = keys {
        let mut text = String::new();
        for k in keys.iter().map(|k| k.trim()).filter(|k| !k.is_empty()) {
            // The type has to come first, so a line cannot carry options such as command="…".
            let kind = k.split(' ').next().unwrap_or("");
            let known = ["ssh-ed25519", "ssh-rsa", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521", "sk-ssh-ed25519@openssh.com", "sk-ecdsa-sha2-nistp256@openssh.com"];
            if k.contains(['\n', '\r']) || !known.contains(&kind) || k.split(' ').count() < 2 {
                bail!("not an SSH public key: {}", k.chars().take(40).collect::<String>());
            }
            util::run_in("ssh-keygen", &["-l", "-f", "-"], Some(&format!("{k}\n")))?;
            text.push_str(k);
            text.push('\n');
        }
        util::write(&f, text, 0o644)?;
    }
    let text = std::fs::read_to_string(&f).unwrap_or_default();
    Ok(json!(text.lines().collect::<Vec<_>>()))
}

pub fn set_tuning(t: Tuning) -> Result<()> {
    check_tuning(&t)?;
    util::save("tuning.json", &t)?;
    apply_tuning()
}
fn check_tuning(t: &Tuning) -> Result<()> {
    if !t.governor.is_empty() && !hw::cpu().governors.contains(&t.governor) {
        bail!("this kernel has no {} governor", t.governor);
    }
    if !t.reboot_at.is_empty() {
        let ok = t.reboot_at.split_once(':').is_some_and(|(h, m)| {
            h.len() == 2 && m.len() == 2 && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
        });
        let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        if !ok || !(t.reboot_days.is_empty() || t.reboot_days.split(',').all(|d| days.contains(&d))) {
            bail!("give the restart time as HH:MM and days as Mon,Tue,…");
        }
    }
    Ok(())
}
pub fn apply_tuning() -> Result<()> {
    let t: Tuning = util::load("tuning.json");
    if !t.governor.is_empty() {
        for p in hw::list("/sys/devices/system/cpu/cpufreq") {
            let f = format!("/sys/devices/system/cpu/cpufreq/{p}/scaling_governor");
            if Path::new(&f).exists() {
                std::fs::write(f, &t.governor)?;
            }
        }
    }
    let journal = Path::new("/run/systemd/journald.conf.d/zz-nuvora-memory.conf");
    if t.log_in_memory != journal.exists() {
        if t.log_in_memory {
            util::write(journal, "[Journal]\nStorage=volatile\n", 0o644)?;
        } else {
            std::fs::remove_file(journal)?;
        }
        util::run("systemctl", &["restart", "systemd-journald"])?;
        if !t.log_in_memory {
            util::run("journalctl", &["--flush"])?;
        }
    }
    let (timer, service) = ("/run/systemd/system/nuvora-reboot.timer", "/run/systemd/system/nuvora-reboot.service");
    if t.reboot_at.is_empty() {
        if Path::new(timer).exists() {
            util::run("systemctl", &["stop", "nuvora-reboot.timer"])?;
            std::fs::remove_file(timer)?;
        }
    } else {
        check_tuning(&t)?;
        // Skipped during the first hour after a start, so a wrong clock cannot cause a restart loop.
        util::write(service.as_ref(), "[Unit]\nDescription=Scheduled restart\n[Service]\nType=oneshot\nExecCondition=/bin/sh -c 'read u _ </proc/uptime; [ $${u%%.*} -gt 3600 ]'\nExecStart=/usr/bin/systemctl --no-block reboot\n", 0o644)?;
        util::write(timer.as_ref(), format!("[Unit]\nDescription=Scheduled restart\n[Timer]\nOnCalendar={} {}:00\n", t.reboot_days, t.reboot_at), 0o644)?;
        util::run("systemctl", &["daemon-reload"])?;
        util::run("systemctl", &["restart", "nuvora-reboot.timer"])?;
    }
    Ok(())
}
