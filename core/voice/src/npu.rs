//! The parts of speech that sherpa-onnx cannot give to the NPU. The models were converted by `scripts/npu`.
//! Every model comes with a check: an input, and what the original model makes of it.
use anyhow::{Context, Result, bail};
use common::npu::{In, Net};
use std::path::{Path, PathBuf};

pub fn runtime(lib: &str) -> String {
    Path::new(lib).with_file_name("librknnrt.so").to_string_lossy().into_owned()
}
fn open(lib: &str, model: &Path) -> Result<Net> {
    Net::open(&runtime(lib), &model.to_string_lossy())
}
fn floats(p: &Path) -> Result<Vec<f32>> {
    let b = std::fs::read(p).with_context(|| format!("{} is missing", p.display()))?;
    Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect())
}

const FRAMES: usize = 120;
/// Frames at each end of a piece that are only there to be heard by their neighbours.
const EDGE: usize = 16;
/// Values of a frame.
const WIDTH: usize = 192;
/// Samples of a frame.
const HOP: usize = 256;
const TILES: usize = 10;
/// Samples at both ends of a tile that belong to the tiles beside it.
const SEAM: usize = 64;

/// The second half of a voice: makes sound of what the first half, on the processor, made of the text.
pub struct Throat(Net);
impl Throat {
    pub fn open(lib: &str, dir: &Path) -> Result<Throat> {
        let n = open(lib, &dir.join("back.rknn"))?;
        if n.inputs.len() != 1 || n.outputs.len() != 1 || n.inputs[0].n_elems as usize != FRAMES * WIDTH || n.outputs[0].n_elems as usize != TILES * (((FRAMES * HOP) / TILES) + 2 * SEAM) {
            bail!("the voice has an unexpected shape");
        }
        Ok(Throat(n))
    }
    pub fn check(lib: &str, dir: &Path) -> Result<()> {
        let (x, want) = (floats(&dir.join("check.in"))?, floats(&dir.join("check.out"))?);
        let got = Throat::open(lib, dir)?.0.infer(&[In::Picture(&x)])?.swap_remove(0);
        let db = loudness(&want) - loudness(&got.iter().zip(&want).map(|(a, b)| a - b).collect::<Vec<_>>());
        if got.len() != want.len() || !(db > 15.0) {
            bail!("the NPU's sound differs too much from the original ({db:.0} dB)");
        }
        Ok(())
    }
    /// `latent` holds the frames one after another. Each finished piece of sound goes to `out`.
    pub fn sound(&mut self, latent: &[f32], out: &mut dyn FnMut(&[f32]) -> Result<()>) -> Result<()> {
        let n = latent.len() / WIDTH;
        for at in (0..n).step_by(FRAMES - 2 * EDGE) {
            let mut x = vec![0f32; FRAMES * WIDTH];
            for f in 0..FRAMES {
                if let Some(from) = (at + f).checked_sub(EDGE).filter(|f| *f < n) {
                    x[f * WIDTH..][..WIDTH].copy_from_slice(&latent[from * WIDTH..][..WIDTH]);
                }
            }
            let y = self.0.infer(&[In::Picture(&x)])?.swap_remove(0);
            let whole: Vec<f32> = y.chunks_exact(y.len() / TILES).flat_map(|t| &t[SEAM..t.len() - SEAM]).copied().collect();
            let use_ = &whole[EDGE * HOP..whole.len() - EDGE * HOP];
            out(&use_[..use_.len().min((n - at) * HOP)])?;
        }
        Ok(())
    }
}
fn loudness(v: &[f32]) -> f32 {
    10.0 * (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32 + 1e-12).log10()
}

const BANDS: usize = 80;
const LONGEST: usize = 1000;
const STEPS: usize = LONGEST / 4;
/// Speech to letters for Hindi or Bengali.
pub struct Letters {
    net: Net,
    tokens: Vec<String>,
}
impl Letters {
    pub fn open(lib: &str, dir: &Path) -> Result<Letters> {
        let net = open(lib, &dir.join("model.rknn"))?;
        let tokens: Vec<String> = std::fs::read_to_string(dir.join("tokens.txt"))?.lines().filter_map(|l| Some(l.rsplit_once(' ')?.0.to_owned())).collect();
        let sizes: Vec<_> = net.inputs.iter().chain(&net.outputs).map(|a| a.n_elems as usize).collect();
        if sizes != [BANDS * LONGEST, STEPS, tokens.len() * STEPS] {
            bail!("the speech model has an unexpected shape");
        }
        Ok(Letters { net, tokens })
    }
    pub fn check(lib: &str, dir: &Path) -> Result<()> {
        let (x, want) = (floats(&dir.join("check.in"))?, std::fs::read_to_string(dir.join("check.txt"))?);
        let got = Letters::open(lib, dir)?.read(&x[..BANDS * LONGEST], &x[BANDS * LONGEST..])?;
        let (a, b): (Vec<_>, Vec<_>) = (got.split_whitespace().collect(), want.split_whitespace().collect());
        let same = b.iter().filter(|w| a.contains(w)).count();
        if same * 10 < b.len() * 9 {
            bail!("the NPU understood only {same} of {} words of the test recording", b.len());
        }
        Ok(())
    }
    fn read(&mut self, x: &[f32], keep: &[f32]) -> Result<String> {
        let p = self.net.infer(&[In::Plain(x), In::Plain(keep)])?.swap_remove(0);
        let (mut last, mut s) = (usize::MAX, String::new());
        for t in 0..STEPS {
            let best = (0..self.tokens.len()).max_by(|a, b| p[a * STEPS + t].total_cmp(&p[b * STEPS + t])).unwrap_or(0);
            // The last token stands for "nothing new".
            if best != last && best != self.tokens.len() - 1 {
                s.push_str(&self.tokens[best]);
            }
            last = best;
        }
        Ok(s.replace('▁', " ").trim().to_owned())
    }
    /// At most 10 seconds at 16 kHz.
    pub fn listen(&mut self, pcm: &[f32]) -> Result<String> {
        let f = features(pcm);
        let n = (f.len() / BANDS).min(LONGEST);
        if n < 10 {
            return Ok(String::new());
        }
        let mut x = vec![0f32; BANDS * LONGEST];
        for t in 0..n {
            for b in 0..BANDS {
                x[b * LONGEST + t] = f[t * BANDS + b];
            }
        }
        let keep: Vec<f32> = (0..STEPS).map(|s| if s < n.div_ceil(4) { 1.0 } else { 0.0 }).collect();
        self.read(&x, &keep)
    }
}

/// Loudness in 80 bands every 10 ms, as NVIDIA's NeMo computes it: one frame after another.
fn features(pcm: &[f32]) -> Vec<f32> {
    use std::f64::consts::PI;
    const N: usize = 512;
    let mut x = vec![0f64; N / 2];
    x.extend(pcm.iter().enumerate().map(|(i, s)| *s as f64 - if i > 0 { 0.97 * pcm[i - 1] as f64 } else { 0.0 }));
    x.resize(pcm.len() + N, 0.0);
    let window: Vec<f64> = (0..N).map(|i| if (56..456).contains(&i) { 0.5 - 0.5 * (2.0 * PI * (i - 56) as f64 / 399.0).cos() } else { 0.0 }).collect();
    let hz = |m: f64| if m < 15.0 { m * 200.0 / 3.0 } else { 1000.0 * ((m - 15.0) * 6.4f64.ln() / 27.0).exp() };
    let top = 15.0 + 8f64.ln() / (6.4f64.ln() / 27.0);
    let p: Vec<f64> = (0..BANDS + 2).map(|i| hz(top * i as f64 / (BANDS + 1) as f64)).collect();
    let bank: Vec<Vec<f64>> = p.windows(3).map(|w| (0..=N / 2).map(|k| {
        let f = k as f64 * 16000.0 / N as f64;
        ((f - w[0]) / (w[1] - w[0])).min((w[2] - f) / (w[2] - w[1])).max(0.0) * 2.0 / (w[2] - w[0])
    }).collect()).collect();
    let n = pcm.len() / 160;
    let mut v = vec![0f64; n * BANDS];
    for t in 0..n {
        let mut re: Vec<f64> = (0..N).map(|i| x[t * 160 + i] * window[i]).collect();
        let mut im = vec![0f64; N];
        fft(&mut re, &mut im);
        for (b, w) in bank.iter().enumerate() {
            v[t * BANDS + b] = (w.iter().enumerate().map(|(k, w)| w * (re[k] * re[k] + im[k] * im[k])).sum::<f64>() + 2f64.powi(-24)).ln();
        }
    }
    for b in 0..BANDS {
        let mean = (0..n).map(|t| v[t * BANDS + b]).sum::<f64>() / n.max(1) as f64;
        let var = (0..n).map(|t| (v[t * BANDS + b] - mean).powi(2)).sum::<f64>() / n.saturating_sub(1).max(1) as f64;
        (0..n).for_each(|t| v[t * BANDS + b] = (v[t * BANDS + b] - mean) / (var.sqrt() + 1e-5));
    }
    v.into_iter().map(|x| x as f32).collect()
}
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        for k in 0..len / 2 {
            let (s, c) = (-2.0 * std::f64::consts::PI * k as f64 / len as f64).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + len / 2;
                let (r, i) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - r, im[a] - i);
                (re[a], im[a]) = (re[a] + r, im[a] + i);
            }
        }
        len *= 2;
    }
}

/// Where the converted parts of a voice are. Voices of one file share the first half.
pub fn voice_dir(npu: &Path, name: &str) -> (PathBuf, PathBuf) {
    let d = npu.join("voices").join(name);
    let front = if d.join("front.int8.onnx").exists() { d.clone() } else { npu.join("voices").join(name.split('_').next().unwrap_or(name).to_owned() + "_1") };
    (front.join("front.int8.onnx"), d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spectrum_of_a_tone() {
        let mut re: Vec<f64> = (0..512).map(|i| (2.0 * std::f64::consts::PI * 40.0 * i as f64 / 512.0).cos()).collect();
        let mut im = vec![0.0; 512];
        fft(&mut re, &mut im);
        assert!((re[40] - 256.0).abs() < 1e-6 && re[41].abs() < 1e-6 && im[40].abs() < 1e-6);
    }
    #[test]
    fn every_band_is_normalised() {
        let f = features(&(0..16000).map(|i| ((i * i) as f32 * 0.0001).sin() * 0.3).collect::<Vec<_>>());
        assert_eq!(f.len(), 100 * BANDS);
        let m: f32 = (0..100).map(|t| f[t * BANDS + 7]).sum::<f32>() / 100.0;
        assert!(m.abs() < 1e-3, "{m}");
    }
}
