//! Hardware state from /proc and /sys. A value that cannot be read is `None`, never a guess.
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    std::env::var_os("NUVORA_SYSROOT").map(PathBuf::from).unwrap_or_else(|| "/".into())
}
pub fn read(path: &str) -> Option<String> {
    let s = fs::read(root().join(path.trim_start_matches('/'))).ok()?;
    Some(String::from_utf8_lossy(&s).trim_matches(['\0', '\n', ' ']).to_owned())
}
pub fn num<T: std::str::FromStr>(path: &str) -> Option<T> {
    read(path)?.parse().ok()
}
pub fn list(path: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(root().join(path.trim_start_matches('/')))
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuTimes {
    pub busy: u64,
    pub total: u64,
}
/// First entry is the total, then one per core.
pub fn cpu_times() -> Vec<CpuTimes> {
    parse_stat(&read("/proc/stat").unwrap_or_default())
}
fn parse_stat(text: &str) -> Vec<CpuTimes> {
    text.lines()
        .take_while(|l| l.starts_with("cpu"))
        .map(|l| {
            let v: Vec<u64> = l.split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
            let total = v.iter().sum();
            let idle = v.get(3).unwrap_or(&0) + v.get(4).unwrap_or(&0);
            CpuTimes { busy: total - idle, total }
        })
        .collect()
}
/// Percent busy between two samples.
pub fn cpu_percent(a: &[CpuTimes], b: &[CpuTimes]) -> Vec<f32> {
    a.iter()
        .zip(b)
        .map(|(a, b)| {
            let t = b.total.saturating_sub(a.total);
            if t == 0 { 0.0 } else { b.busy.saturating_sub(a.busy) as f32 * 100.0 / t as f32 }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Cpu {
    pub model: Option<String>,
    pub cores: usize,
    pub mhz: Vec<Option<u32>>,
    pub min_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub governor: Option<String>,
    pub governors: Vec<String>,
    /// The speeds the processor can run at, in MHz.
    pub speeds: Vec<u32>,
    pub load: Option<[f32; 3]>,
}
pub fn cpu() -> Cpu {
    let base = "/sys/devices/system/cpu";
    let cores: Vec<String> = list(base)
        .into_iter()
        .filter(|c| c.strip_prefix("cpu").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .collect();
    let khz = |p: String| num::<u32>(&p).map(|k| k / 1000);
    let f = format!("{base}/cpu0/cpufreq");
    let info = read("/proc/cpuinfo").unwrap_or_default();
    let field = |k: &str| info.lines().find(|l| l.starts_with(k)).and_then(|l| Some(l.split_once(':')?.1.trim().to_owned()));
    let model = match field("CPU part").as_deref() {
        Some("0xd05") => Some("Cortex-A55".into()),
        Some(p) => Some(format!("ARM part {p}")),
        None => field("model name"),
    };
    let load = read("/proc/loadavg").and_then(|l| {
        let v: Vec<f32> = l.split(' ').take(3).filter_map(|x| x.parse().ok()).collect();
        v.try_into().ok()
    });
    Cpu {
        model,
        mhz: cores.iter().map(|c| khz(format!("{base}/{c}/cpufreq/scaling_cur_freq"))).collect(),
        cores: cores.len(),
        min_mhz: khz(format!("{f}/scaling_min_freq")),
        max_mhz: khz(format!("{f}/scaling_max_freq")),
        governor: read(&format!("{f}/scaling_governor")),
        speeds: words(&format!("{f}/scaling_available_frequencies")).iter().filter_map(|k| Some(k.parse::<u32>().ok()? / 1000)).collect(),
        governors: read(&format!("{f}/scaling_available_governors"))
            .map(|s| s.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
        load,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Zram {
    pub disk: u64,
    pub stored: u64,
    pub compressed: u64,
    pub algorithm: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub free: u64,
    pub cached: u64,
    pub buffers: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    pub cma_total: u64,
    pub cma_free: u64,
    pub zram: Option<Zram>,
    /// Share of the last 10 seconds in which some task waited for memory.
    pub pressure: Option<f32>,
}
pub fn memory() -> Memory {
    let text = read("/proc/meminfo").unwrap_or_default();
    let g = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let zram = read("/sys/block/zram0/mm_stat").and_then(|s| {
        let v: Vec<u64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        Some(Zram {
            disk: num("/sys/block/zram0/disksize")?,
            stored: *v.first()?,
            compressed: *v.get(1)?,
            algorithm: read("/sys/block/zram0/comp_algorithm")
                .and_then(|a| Some(a.split_once('[')?.1.split_once(']')?.0.to_owned())),
        })
    });
    Memory {
        total: g("MemTotal"),
        available: g("MemAvailable"),
        free: g("MemFree"),
        cached: g("Cached") + g("SReclaimable"),
        buffers: g("Buffers"),
        swap_total: g("SwapTotal"),
        swap_free: g("SwapFree"),
        cma_total: g("CmaTotal"),
        cma_free: g("CmaFree"),
        zram,
        pressure: pressure("memory"),
    }
}
pub fn pressure(what: &str) -> Option<f32> {
    read(&format!("/proc/pressure/{what}"))?.split_whitespace().find_map(|w| w.strip_prefix("avg10=")?.parse().ok())
}

#[derive(Debug, Clone, Serialize)]
pub struct Temperature {
    pub name: String,
    pub celsius: f32,
    /// Trip points from the device tree: (type, °C).
    pub trips: Vec<(String, f32)>,
}
pub fn temperatures() -> Vec<Temperature> {
    let base = "/sys/class/thermal";
    list(base)
        .into_iter()
        .filter(|z| z.starts_with("thermal_zone"))
        .filter_map(|z| {
            let z = format!("{base}/{z}");
            let milli = |p: String| num::<i32>(&p).map(|m| m as f32 / 1000.0);
            Some(Temperature {
                name: read(&format!("{z}/type"))?.trim_end_matches("-thermal").to_owned(),
                celsius: milli(format!("{z}/temp"))?,
                trips: (0..8)
                    .map_while(|i| {
                        Some((read(&format!("{z}/trip_point_{i}_type"))?, milli(format!("{z}/trip_point_{i}_temp"))?))
                    })
                    .collect(),
            })
        })
        .collect()
}
/// Cooling devices that are slowing something down right now.
pub fn throttling() -> Vec<String> {
    let base = "/sys/class/thermal";
    list(base)
        .into_iter()
        .filter(|c| c.starts_with("cooling_device"))
        .filter(|c| num::<u32>(&format!("{base}/{c}/cur_state")).is_some_and(|s| s > 0))
        .filter_map(|c| read(&format!("{base}/{c}/type")))
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Engine {
    /// The device node or driver this entry was read from.
    pub driver: Option<String>,
    pub present: bool,
    pub mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub load: Option<u8>,
    pub governor: Option<String>,
    pub governors: Vec<String>,
    pub speeds: Vec<u32>,
}
/// The words in a file, such as a list of governors.
pub fn words(path: &str) -> Vec<String> {
    read(path).map(|s| s.split_whitespace().map(str::to_owned).collect()).unwrap_or_default()
}
pub fn devfreq(marker: &str) -> Option<String> {
    list("/sys/class/devfreq").into_iter().find(|d| d.contains(marker)).map(|d| format!("/sys/class/devfreq/{d}"))
}
fn engine(marker: &str, platform: &[&str]) -> Engine {
    let df = devfreq(marker);
    let hz = |f: &str| df.as_ref().and_then(|d| num::<u64>(&format!("{d}/{f}"))).map(|h| (h / 1_000_000) as u32);
    // The first number is the address, which differs from chip to chip.
    let node = format!("/sys/bus/platform/devices/{}", list("/sys/bus/platform/devices").into_iter().find(|d| platform.iter().any(|p| d.ends_with(p))).unwrap_or_default());
    let driver = fs::read_link(root().join(node.trim_start_matches('/')).join("driver"))
        .ok()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
    Engine {
        present: driver.is_some(),
        driver,
        mhz: hz("cur_freq"),
        max_mhz: hz("max_freq"),
        // Rockchip's devfreq reports "load@frequency", for example "12@200000000Hz".
        load: df.as_ref().and_then(|d| read(&format!("{d}/load"))).and_then(|l| l.split('@').next()?.parse().ok()),
        governor: df.as_ref().and_then(|d| read(&format!("{d}/governor"))),
        governors: df.as_ref().map(|d| words(&format!("{d}/available_governors"))).unwrap_or_default(),
        speeds: df.as_ref().map(|d| words(&format!("{d}/available_frequencies")).iter().filter_map(|h| Some((h.parse::<u64>().ok()? / 1_000_000) as u32)).collect()).unwrap_or_default(),
    }
}
pub fn gpu() -> Engine {
    engine("gpu", &[".gpu", ".v3d"])
}
pub fn npu() -> Engine {
    engine("npu", &[".npu"])
}
/// Rockchip's NPU library. It is not part of the image: the apps that use the NPU bring it along.
pub fn npu_runtime() -> Option<String> {
    for (app, inside) in [("npu-vision", "librknnrt.so"), ("voice", "sherpa/lib/librknnrt.so")] {
        let versions = fs::read_dir(crate::apps_dir().join(app).join("releases")).into_iter().flatten().flatten();
        if let Some(f) = versions.map(|v| v.path().join(inside)).filter(|f| f.is_file()).max() {
            return Some(f.to_string_lossy().into_owned());
        }
    }
    None
}
/// Rockchip video blocks and whether a driver is bound to each.
pub fn video_blocks() -> Vec<(String, bool)> {
    let known = [
        ("fdf80200.rkvdec", "Video decoder (RKVDEC2)"),
        ("fdf40000.rkvenc", "Video encoder (RKVENC2)"),
        ("fdea0400.vdpu", "Video decoder (VDPU)"),
        ("fdee0000.vepu", "JPEG and VP8 encoder (VEPU2)"),
        ("fded0000.jpegd", "JPEG decoder"),
        ("fdeb0000.rk_rga", "2D graphics (RGA2)"),
        ("fdef0000.iep", "Deinterlacer (IEP2)"),
    ];
    known
        .iter()
        .map(|(n, label)| {
            (label.to_string(), root().join("sys/bus/platform/devices").join(n).join("driver").exists())
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Interface {
    pub name: String,
    pub mac: Option<String>,
    pub up: bool,
    pub speed_mbps: Option<i32>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_errors: u64,
    pub tx_errors: u64,
    pub wireless: bool,
}
pub fn interfaces() -> Vec<Interface> {
    list("/sys/class/net")
        .into_iter()
        .filter(|n| n != "lo")
        .map(|n| {
            let b = format!("/sys/class/net/{n}");
            let stat = |s: &str| num(&format!("{b}/statistics/{s}")).unwrap_or(0);
            Interface {
                mac: read(&format!("{b}/address")),
                up: read(&format!("{b}/carrier")).as_deref() == Some("1"),
                speed_mbps: num(&format!("{b}/speed")).filter(|s| *s > 0),
                rx_bytes: stat("rx_bytes"),
                tx_bytes: stat("tx_bytes"),
                rx_errors: stat("rx_errors"),
                tx_errors: stat("tx_errors"),
                wireless: root().join(format!("sys/class/net/{n}/wireless")).exists(),
                name: n,
            }
        })
        .collect()
}

/// (name, bytes read, bytes written, ms busy) for each whole disk.
pub fn disk_io() -> Vec<(String, u64, u64, u64)> {
    list("/sys/block")
        .into_iter()
        .filter(|d| !d.starts_with("loop") && !d.starts_with("ram") && !d.starts_with("zram") && !d.contains("boot"))
        .filter_map(|d| {
            let s = read(&format!("/sys/block/{d}/stat"))?;
            let v: Vec<u64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            Some((d, v.get(2)? * 512, v.get(6)? * 512, *v.get(9)?))
        })
        .collect()
}

/// One partition. Places and sizes in bytes.
#[derive(Debug, Clone, Serialize)]
pub struct Part {
    pub name: String,
    pub number: u32,
    pub start: u64,
    pub size: u64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Layout {
    pub disk: String,
    pub size: u64,
    /// In the order they lie on the drive.
    pub parts: Vec<Part>,
}
/// Where the partitions of a drive lie, as the kernel sees them.
pub fn layout(disk: &str) -> Option<Layout> {
    let base = format!("/sys/class/block/{disk}");
    // The kernel counts in blocks of 512 bytes, whatever the drive uses.
    let mut parts: Vec<Part> = list(&base).into_iter().filter(|n| n.starts_with(disk)).filter_map(|name| {
        let g = |f: &str| num::<u64>(&format!("{base}/{name}/{f}"));
        Some(Part { number: g("partition")? as u32, start: g("start")? * 512, size: g("size")? * 512, name })
    }).collect();
    parts.sort_by_key(|p| p.start);
    Some(Layout { disk: disk.into(), size: num::<u64>(&format!("{base}/size"))? * 512, parts })
}
const MIB: u64 = 1 << 20;
impl Layout {
    /// The partition table takes the first and, with its copy, the last megabyte.
    fn end(&self) -> u64 {
        self.size.saturating_sub(MIB) / MIB * MIB
    }
    /// Start and size of the largest free area, in whole megabytes.
    pub fn largest_gap(&self) -> Option<(u64, u64)> {
        let mut at = MIB;
        let mut best = (0, 0);
        for (start, end) in self.parts.iter().map(|p| (p.start, p.start + p.size)).chain([(self.end(), 0)]) {
            let size = start.saturating_sub(at) / MIB * MIB;
            if size > best.1 {
                best = (at, size);
            }
            at = at.max(end.div_ceil(MIB) * MIB);
        }
        (best.1 >= 16 * MIB).then_some(best)
    }
    /// Free bytes directly behind a partition.
    pub fn room_behind(&self, p: &Part) -> u64 {
        let end = p.start + p.size;
        let next = self.parts.iter().map(|x| x.start).filter(|s| *s >= end).min().unwrap_or(self.end());
        next.saturating_sub(end) / MIB * MIB
    }
}
/// What the card still has behind the data partition. Normally nothing, because the partition grows at every start.
pub fn card_unused() -> Option<u64> {
    let dev = fs::canonicalize(own_path("d")).ok()?;
    let name = dev.file_name()?.to_str()?.to_owned();
    let disk = fs::canonicalize(format!("/sys/class/block/{name}")).ok()?.parent()?.file_name()?.to_str()?.to_owned();
    let l = layout(&disk)?;
    let p = l.parts.iter().find(|p| p.name == name)?;
    Some(l.room_behind(p))
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Swap {
    pub size: u64,
    pub used: u64,
}
/// Disk memory that is in use now, not counting compressed memory.
pub fn disk_memory() -> Option<Swap> {
    let dm = list("/sys/class/block").into_iter().find(|d| d.starts_with("dm-") && read(&format!("/sys/class/block/{d}/dm/name")).as_deref() == Some("nuvora-memory"))?;
    read("/proc/swaps")?.lines().find_map(|l| {
        let v: Vec<&str> = l.split_whitespace().collect();
        (v.first()?.rsplit('/').next()? == dm).then_some(())?;
        Some(Swap { size: v.get(2)?.parse::<u64>().ok()? * 1024, used: v.get(3)?.parse::<u64>().ok()? * 1024 })
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct Space {
    pub total: u64,
    pub available: u64,
    pub files_total: u64,
    pub files_free: u64,
}
pub fn space(path: &Path) -> Option<Space> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let f = s.f_frsize as u64;
    Some(Space {
        total: s.f_blocks as u64 * f,
        available: s.f_bavail as u64 * f,
        files_total: s.f_files as u64,
        files_free: s.f_ffree as u64,
    })
}

pub fn uptime() -> Option<f64> {
    read("/proc/uptime")?.split(' ').next()?.parse().ok()
}
pub fn board() -> Option<String> {
    read("/proc/device-tree/model").or_else(|| read("/sys/class/dmi/id/product_name"))
}
pub fn kernel() -> Option<String> {
    read("/proc/sys/kernel/osrelease")
}
/// The number in the partition ids of everything that was written from an image.
pub const IMAGE_ID: &str = "8000";
/// A drive that was installed has a number of its own instead, which the loader passes on.
pub fn disk_id() -> String {
    id_from(&read("/proc/cmdline").unwrap_or_default())
}
fn id_from(line: &str) -> String {
    line.split_whitespace().find_map(|w| w.strip_prefix("nuvora.disk=")).filter(|i| i.len() == 4 && i.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or(IMAGE_ID).to_lowercase()
}
/// Id of a partition: `e` loader, `1` config, `2` boot, `a` and `b` system, `d` data.
pub fn own_id(disk: &str, part: &str) -> String {
    format!("4e55564f-5241-4f53-{disk}-{part:0>12}")
}
pub fn own_path(part: &str) -> std::path::PathBuf {
    format!("/dev/disk/by-partuuid/{}", own_id(&disk_id(), part)).into()
}
/// Machines with UEFI start with GRUB, from any kind of drive. The others start from a card.
pub fn starts_with_grub() -> bool {
    crate::release("NUVORA_START").as_deref() == Some("grub")
}
/// Whether a partition is one of ours on the drive this system started from. Another NuvoraOS card
/// in a USB reader has the same ids but is an ordinary drive, so its files can be rescued.
pub fn own_partition(name: &str, partuuid: Option<&str>) -> bool {
    ours(name, partuuid, &disk_id(), starts_with_grub())
}
fn ours(name: &str, partuuid: Option<&str>, id: &str, any_drive: bool) -> bool {
    (any_drive || name.starts_with("mmcblk")) && partuuid.is_some_and(|u| u.to_lowercase().starts_with(&own_id(id, "0")[..24]))
}
/// Running slot from the kernel command line.
pub fn slot() -> Option<String> {
    read("/proc/cmdline")?.split_whitespace().find_map(|w| w.strip_prefix("nuvora.slot=")).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drives_are_told_apart_by_their_number() {
        assert_eq!(id_from("root=x nuvora.slot=a"), "8000");
        assert_eq!(id_from("nuvora.disk=1aF2 quiet"), "1af2");
        assert_eq!(id_from("nuvora.disk=../x"), "8000");
        assert_eq!(own_id("1af2", "d"), "4e55564f-5241-4f53-1af2-00000000000d");
        let (image, installed) = (own_id("8000", "a"), own_id("1af2", "a"));
        assert!(ours("mmcblk1p4", Some(&image), "8000", false) && !ours("sda4", Some(&image), "8000", false));
        assert!(ours("nvme0n1p4", Some(&installed.to_uppercase()), "1af2", true));
        assert!(!ours("sdb4", Some(&image), "1af2", true), "the stick it was installed from is an ordinary drive");
        assert!(!ours("sda1", None, "8000", true));
    }
    #[test]
    fn cpu_percent_from_two_samples() {
        let a = parse_stat("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 100 0 100 800 0 0 0 0 0 0\nintr 1");
        let b = parse_stat("cpu  150 0 150 900 0 0 0 0 0 0\ncpu0 150 0 150 900 0 0 0 0 0 0\nintr 1");
        assert_eq!(cpu_percent(&a, &b), vec![50.0, 50.0]);
        assert_eq!(cpu_percent(&a, &a), vec![0.0, 0.0]);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]
    fn free_areas_of_a_drive() {
        let g = 1u64 << 30;
        let p = |n: u32, start: u64, size: u64| Part { name: format!("sda{n}"), number: n, start, size };
        let l = |parts| Layout { disk: "sda".into(), size: 100 * g, parts };
        assert_eq!(l(vec![]).largest_gap(), Some((MIB, 100 * g - 2 * MIB)));
        let two = l(vec![p(1, MIB, 10 * g), p(2, 50 * g, 20 * g)]);
        assert_eq!(two.largest_gap(), Some((10 * g + MIB, 40 * g - MIB)));
        assert_eq!(two.room_behind(&two.parts[0]), 40 * g - MIB);
        assert_eq!(two.room_behind(&two.parts[1]), 30 * g - MIB);
        assert_eq!(l(vec![p(1, MIB, 100 * g - 2 * MIB)]).largest_gap(), None);
        // A start that is not on a whole megabyte must not lead into the partition before it.
        assert_eq!(l(vec![p(1, 512 * 63, g)]).largest_gap().unwrap().0, g + MIB);
    }
}
