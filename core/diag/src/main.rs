//! Hardware tests. Each accelerator test does real work on the hardware, checks the output, and
//! requires the hardware's own interrupt counter to have moved. A pass is never inferred from a
//! driver or library being present.
mod cpu;
mod gpu;
mod npu;
mod report;
mod rga;
mod serve;
mod splash;
mod video;

use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::time::Instant;

const RESULTS: &str = "/run/nuvora-diag/results.json";

/// Sum of the interrupt counts whose line contains one of `names`.
pub fn interrupts(names: &[&str]) -> u64 {
    std::fs::read_to_string("/proc/interrupts")
        .unwrap_or_default()
        .lines()
        .filter(|l| names.iter().any(|n| l.contains(n)))
        .map(|l| l.split_whitespace().skip(1).map_while(|x| x.parse::<u64>().ok()).sum::<u64>())
        .sum()
}
/// Run `work` and fail unless the named hardware raised interrupts meanwhile.
pub fn proven<T>(names: &[&str], work: impl FnOnce() -> Result<T>) -> Result<(T, u64)> {
    let before = interrupts(names);
    let r = work()?;
    let n = interrupts(names) - before;
    if n == 0 {
        bail!("the work finished, but {} raised no interrupts, so it did not run on the hardware", names.join("/"));
    }
    Ok((r, n))
}

fn cpu() -> Result<Value> {
    let c = common::hw::cpu();
    let info = std::fs::read_to_string("/proc/cpuinfo")?;
    let features: Vec<&str> = info.lines().find(|l| l.starts_with("Features") || l.starts_with("flags")).and_then(|l| Some(l.split_once(':')?.1.split_whitespace().collect())).unwrap_or_default();
    // Integer work that the compiler cannot remove.
    fn spin(ms: u128) -> u64 {
        let (t, mut n, mut x) = (Instant::now(), 0u64, 1u64);
        while t.elapsed().as_millis() < ms {
            for _ in 0..10_000 {
                x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) ^ (x >> 7));
            }
            n += 10_000;
        }
        n
    }
    let one = spin(1000) as f64 / 1e6;
    let all: f64 = std::thread::scope(|s| (0..c.cores.max(1)).map(|_| s.spawn(|| spin(1000))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap_or(0) as f64 / 1e6).sum());
    let src = vec![1u8; 64 << 20];
    let mut dst = vec![0u8; 64 << 20];
    let t = Instant::now();
    for _ in 0..4 {
        dst.copy_from_slice(std::hint::black_box(&src));
        std::hint::black_box(&dst);
    }
    let copy = 256.0 / t.elapsed().as_secs_f64();
    let crypto: Vec<&str> = ["aes", "sha2", "crc32"].into_iter().filter(|f| features.contains(f)).collect();
    Ok(json!({ "model": c.model, "cores": c.cores, "governor": c.governor, "max_mhz": c.max_mhz,
        "crypto": crypto,
        "million_steps_per_second": { "one_core": one.round(), "all_cores": all.round() }, "memory_copy_mb_s": copy.round() }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let what = args.first().map(String::as_str).unwrap_or("");
    let one = |name: &str| -> Result<Value> {
        match name {
            "cpu" => cpu(),
            "gpu" => gpu::test(),
            "npu" => npu::test(arg("--image").as_deref()),
            "video" => video::test(),
            "zerocopy" => rga::test(),
            _ => bail!("unknown test {name}"),
        }
    };
    match what {
        "report" => print!("{}", report::text()),
        "serve" => {
            if let Err(e) = serve::run(arg("--port").and_then(|p| p.parse().ok()).unwrap_or(8990), arg("--cpu-model").as_deref(), arg("--engine").as_deref().unwrap_or("auto")) {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
        "splash" => {
            let r = if args.iter().any(|a| a == "--text") { splash::console(false) } else { splash::run() };
            if let Err(e) = r {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
        "cpu" | "gpu" | "npu" | "video" | "zerocopy" | "all" => {
            let list: &[&str] = if what == "all" { &["cpu", "gpu", "npu", "video", "zerocopy"] } else { &[what] };
            let mut saved: Value = std::fs::read(RESULTS).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
            let mut failed = false;
            for name in list {
                let t = Instant::now();
                // Each test runs in its own process, so a crash in a vendor library is a failed test.
                let r = if what == "all" { child(name) } else { one(name).map_err(|e| format!("{e:#}")) };
                failed |= r.is_err();
                let v = match r {
                    Ok(v) if v.get("ok").is_some() => v,
                    Ok(v) => json!({ "ok": true, "seconds": (t.elapsed().as_secs_f32() * 10.0).round() / 10.0, "detail": v }),
                    Err(e) => json!({ "ok": false, "error": e }),
                };
                if what == "all" { eprintln!("{} {name}", if v["ok"] == true { "PASS" } else { "FAIL" }) }
                saved[*name] = v;
            }
            let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            if what == "all" {
                saved["time"] = json!(time);
                saved["kernel"] = json!(common::hw::kernel());
                let _ = std::fs::create_dir_all("/run/nuvora-diag").and_then(|_| std::fs::write(RESULTS, saved.to_string()));
                println!("{}", serde_json::to_string_pretty(&saved).unwrap_or_default());
            } else {
                println!("{}", serde_json::to_string_pretty(&saved[what]).unwrap_or_default());
            }
            std::process::exit(failed as i32);
        }
        _ => {
            eprintln!("usage: nuvora-diag all|cpu|gpu|npu [--image FILE]|video|zerocopy|report|serve [--port N] [--cpu-model FILE]");
            std::process::exit(2);
        }
    }
}
fn child(name: &str) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let o = std::process::Command::new(exe).arg(name).output().map_err(|e| e.to_string())?;
    serde_json::from_slice(&o.stdout).map_err(|_| format!("the test stopped ({}): {}", o.status, String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("")))
}
