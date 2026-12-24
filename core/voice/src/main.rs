//! Speech recognition and speech output for Home Assistant, over the Wyoming protocol.
//! Recognition runs on the NPU when the board has a working one, and on the processor otherwise.
mod sherpa;
mod wyoming;

use anyhow::{Context, Result, bail};
use sherpa::{Ears, Mouth};
use std::path::{Path, PathBuf};

pub struct Voice {
    pub name: String,
    /// Such as `en_US`.
    pub language: String,
    pub dir: PathBuf,
}
/// Folders named like `vits-piper-en_US-kristin-medium-int8`.
fn voices(dir: &Path) -> Vec<Voice> {
    let mut v: Vec<Voice> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let mut p = n.strip_prefix("vits-piper-")?.splitn(3, '-');
            Some(Voice { language: p.next()?.into(), name: p.next()?.into(), dir: e.path() })
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}
fn npu_present() -> bool {
    Path::new("/sys/bus/platform/devices/fde40000.npu/driver").exists()
}
/// Load the model and run it once. The library ends the whole process when the NPU refuses a model,
/// so this happens in a child process.
fn probe(lib: &str, model: &str) -> Result<()> {
    let e = Ears::open(lib, model, true, "auto")?;
    e.listen(16000, &vec![0.0; 16000])?;
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).cloned();
    let need = |n: &str| arg(n).with_context(|| format!("{n} is missing"));
    let lib = need("--lib")?;
    match a.first().map(String::as_str) {
        Some("probe") => probe(&lib, &need("--npu-model")?),
        // Used by the tests and for trying things out by hand.
        Some("say") => {
            let v = voices(Path::new(&need("--voices")?));
            let name = arg("--voice").unwrap_or_default();
            let v = v.iter().find(|v| v.name == name).or(v.first()).context("no voices")?;
            let (rate, pcm) = Mouth::open(&lib, &v.dir)?.say(&need("--text")?, 1.0)?;
            std::fs::write(need("--out")?, wyoming::wav(rate, &pcm))?;
            Ok(())
        }
        Some("hear") => {
            let npu = arg("--npu-model");
            let e = Ears::open(&lib, &npu.clone().or(arg("--cpu-model")).context("a model is missing")?, npu.is_some(), "auto")?;
            let (rate, pcm) = wyoming::read_wav(&std::fs::read(need("--in")?)?)?;
            let t = std::time::Instant::now();
            let text = e.listen(rate, &pcm)?;
            println!("{}", serde_json::json!({ "text": text, "audio_s": pcm.len() as f64 / rate as f64, "took_s": t.elapsed().as_secs_f64(), "engine": e.engine() }));
            Ok(())
        }
        Some("serve") => {
            let engine = arg("--engine").unwrap_or_else(|| "auto".into());
            let lang = arg("--language").unwrap_or_else(|| "auto".into());
            let npu_model = need("--npu-model")?;
            let npu = match engine.as_str() {
                "cpu" => false,
                _ if npu_present() && Path::new(&npu_model).exists() => {
                    let ok = std::process::Command::new(std::env::current_exe()?).args(["probe", "--lib", &lib, "--npu-model", &npu_model]).status()?.success();
                    if !ok {
                        eprintln!("the NPU could not run the speech model");
                    }
                    ok
                }
                _ => false,
            };
            if engine == "npu" && !npu {
                bail!("the NPU is not available, and the settings allow nothing else");
            }
            let ears = Ears::open(&lib, &if npu { npu_model } else { need("--cpu-model")? }, npu, &lang)?;
            let voices = voices(Path::new(&need("--voices")?));
            if voices.is_empty() {
                bail!("no voices are installed");
            }
            println!("Speech recognition runs on the {}", if npu { "NPU" } else { "processor" });
            wyoming::serve(&arg("--listen").unwrap_or_else(|| "127.0.0.1:10300".into()), wyoming::Speech::new(ears, voices, arg("--voice").unwrap_or_default(), lib))
        }
        _ => bail!("use serve, say, hear or probe"),
    }
}
