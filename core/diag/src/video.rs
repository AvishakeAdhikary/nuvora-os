//! Encodes generated frames with the hardware encoder, decodes them with the hardware decoder and
//! compares the picture with the original. Uses Rockchip's MPP test programs for the codec calls.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;

const W: usize = 1920;
const H: usize = 1080;
const FRAMES: usize = 60;

/// Moving gradients with fine detail, in NV12.
fn frame(n: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(W * H * 3 / 2);
    for y in 0..H {
        for x in 0..W {
            let g = ((x + n * 4) / 8 + y / 6) & 255;
            v.push((16 + g * 219 / 255) as u8 ^ if (x / 40 + y / 40 + n / 4) % 7 == 0 { 24 } else { 0 });
        }
    }
    for y in 0..H / 2 {
        for x in 0..W / 2 {
            v.push((64 + (x + n * 2) / 8 % 128) as u8);
            v.push((64 + (y + n) / 5 % 128) as u8);
        }
    }
    v
}
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let e = a.iter().zip(b).map(|(a, b)| (*a as f64 - *b as f64).powi(2)).sum::<f64>() / a.len().max(1) as f64;
    if e == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / e).log10() }
}
fn tool(name: &str, args: &[&str]) -> Result<(f64, f64)> {
    let cpu = || {
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &mut u) };
        let s = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        s(u.ru_utime) + s(u.ru_stime)
    };
    let (t, c) = (Instant::now(), cpu());
    let o = std::process::Command::new(name).args(args).output().with_context(|| format!("{name} is not installed"))?;
    if !o.status.success() {
        bail!("{name} failed: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
    }
    Ok((t.elapsed().as_secs_f64(), cpu() - c))
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn test() -> Result<Value> {
    if !Path::new("/dev/mpp_service").exists() {
        bail!("/dev/mpp_service is missing, so the video driver is not running");
    }
    // Memory-backed, so the card's speed does not affect the result.
    let d = Temp(PathBuf::from(format!("/dev/shm/nuvora-video-{}", std::process::id())));
    std::fs::create_dir(&d.0)?;
    let f = |n: &str| d.0.join(n).to_string_lossy().into_owned();
    let src: Vec<u8> = (0..FRAMES).flat_map(frame).collect();
    std::fs::write(f("in.yuv"), &src)?;
    let (w, h, n) = (W.to_string(), H.to_string(), FRAMES.to_string());
    let mut out = json!({});
    let mut bad = vec![];
    for (name, kind) in [("H.264", "7"), ("H.265", "16777220")] {
        let r = (|| -> Result<Value> {
            let ((et, ec), ei) = crate::proven(&["rkvenc"], || tool("mpi_enc_test", &["-i", &f("in.yuv"), "-o", &f("x.bin"), "-w", &w, "-h", &h, "-f", "0", "-t", kind, "-n", &n]))?;
            let size = std::fs::metadata(f("x.bin"))?.len();
            if size < 10_000 {
                bail!("the encoder wrote only {size} bytes");
            }
            let ((dt, dc), di) = crate::proven(&["rkvdec"], || tool("mpi_dec_test", &["-i", &f("x.bin"), "-o", &f("out.yuv"), "-t", kind, "-n", &n]))?;
            let got = std::fs::read(f("out.yuv"))?;
            // The decoder pads each frame to its own alignment, so work out the line length and height.
            let per = got.len() / FRAMES;
            let (stride, lines) = [(W, H), (W, 1088), (2048, H), (2048, 1088), (2304, H), (2304, 1088)].into_iter().find(|(s, l)| s * l * 3 / 2 == per).with_context(|| format!("unexpected decoded frame size {per}"))?;
            let q: f64 = [0, FRAMES / 2, FRAMES - 1].iter().map(|n| {
                let (a, b) = (&src[n * W * H * 3 / 2..], &got[n * stride * lines * 3 / 2..]);
                (0..H).map(|y| psnr(&a[y * W..(y + 1) * W], &b[y * stride..y * stride + W]).min(60.0)).sum::<f64>() / H as f64
            }).fold(f64::MAX, f64::min);
            if q < 28.0 {
                bail!("the decoded picture does not match the original ({q:.1} dB)");
            }
            let r1 = |x: f64| (x * 10.0).round() / 10.0;
            Ok(json!({ "encode_fps": r1(FRAMES as f64 / et), "decode_fps": r1(FRAMES as f64 / dt), "encode_cpu_percent": r1(ec * 100.0 / et), "decode_cpu_percent": r1(dc * 100.0 / dt),
                "encoder_interrupts": ei, "decoder_interrupts": di, "quality_db": r1(q), "note": "Speeds include reading and writing raw frames in memory." }))
        })();
        match r {
            Ok(v) => out[name] = v,
            Err(e) => bad.push(format!("{name}: {e:#}")),
        }
    }
    if !bad.is_empty() {
        bail!("{}", bad.join("; "));
    }
    out["resolution"] = json!("1920×1080");
    Ok(out)
}
#[cfg(test)]
mod tests {
    #[test]
    fn quality_measure() {
        assert_eq!(super::psnr(&[1, 2], &[1, 2]), 99.0);
        assert!((super::psnr(&[0; 10], &[10; 10]) - 28.13).abs() < 0.01);
        assert_eq!(super::frame(3).len(), 1920 * 1080 * 3 / 2);
    }
}
