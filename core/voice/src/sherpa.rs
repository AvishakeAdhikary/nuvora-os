//! The parts of sherpa-onnx's C interface that are needed here, version 1.13.8.
//! Its configuration structures hold settings for dozens of models. Only a few fields are set, so they are
//! written by their offsets, which a C program printed from the header of that version (64-bit Linux).
use anyhow::{Context, Result, bail};
use common::dl::Lib;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::sync::Mutex;

type Ptr = *const c_void;

/// A zeroed C structure whose strings live as long as it does.
struct Config {
    bytes: Vec<u64>,
    text: Vec<CString>,
}
impl Config {
    fn new(size: usize) -> Config {
        Config { bytes: vec![0; size.div_ceil(8)], text: vec![] }
    }
    fn put<T>(&mut self, at: usize, v: T) {
        assert!(at + size_of::<T>() <= self.bytes.len() * 8 && at % align_of::<T>() == 0);
        unsafe { self.bytes.as_mut_ptr().cast::<u8>().add(at).cast::<T>().write(v) };
    }
    fn text(&mut self, at: usize, s: &str) -> Result<()> {
        let c = CString::new(s)?;
        self.put(at, c.as_ptr());
        self.text.push(c);
        Ok(())
    }
    fn path(&mut self, at: usize, p: &Path) -> Result<()> {
        // The library ends the process when a file is missing.
        if !p.exists() {
            bail!("{} is missing", p.display());
        }
        self.text(at, &p.to_string_lossy())
    }
    fn ptr(&self) -> Ptr {
        self.bytes.as_ptr().cast()
    }
}
fn threads() -> i32 {
    std::thread::available_parallelism().map(|n| n.get().min(4) as i32).unwrap_or(2)
}

/// Which model a file holds. The library wants it in different fields.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// English, Chinese, Japanese, Korean and Cantonese.
    SenseVoice,
    /// IndicConformer, one language in each file.
    NemoCtc,
}
pub struct Ears {
    rec: Mutex<Ptr>,
    npu: bool,
    stream: unsafe extern "C" fn(Ptr) -> Ptr,
    accept: unsafe extern "C" fn(Ptr, i32, *const f32, i32),
    decode: unsafe extern "C" fn(Ptr, Ptr),
    result: unsafe extern "C" fn(Ptr) -> *const *const c_char,
    drop_result: unsafe extern "C" fn(*const *const c_char),
    drop_stream: unsafe extern "C" fn(Ptr),
    _lib: Lib,
}
unsafe impl Send for Ears {}
unsafe impl Sync for Ears {}
/// The NPU model takes 10 seconds at once.
const PIECE: f32 = 9.8;

impl Ears {
    pub fn open(lib: &str, model: &str, kind: Kind, npu: bool, language: &str) -> Result<Ears> {
        let l = Lib::open(&[lib])?;
        let model = Path::new(model);
        let mut c = Config::new(608);
        c.put(0, 16000i32);
        c.put(4, 80i32);
        c.path(104, &model.parent().context("bad model path")?.join("tokens.txt"))?;
        c.put(112, if npu { 1 } else { threads() });
        c.text(120, if npu { "rknn" } else { "cpu" })?;
        if kind == Kind::NemoCtc {
            c.path(40, model)?;
        } else {
            c.path(160, model)?;
            c.text(168, language)?;
            c.put(176, 1i32);
        }
        c.text(528, "greedy_search")?;
        unsafe {
            let create: unsafe extern "C" fn(Ptr) -> Ptr = l.get("SherpaOnnxCreateOfflineRecognizer")?;
            let rec = create(c.ptr());
            if rec.is_null() {
                bail!("the speech model could not be loaded");
            }
            Ok(Ears {
                rec: Mutex::new(rec),
                npu,
                stream: l.get("SherpaOnnxCreateOfflineStream")?,
                accept: l.get("SherpaOnnxAcceptWaveformOffline")?,
                decode: l.get("SherpaOnnxDecodeOfflineStream")?,
                result: l.get("SherpaOnnxGetOfflineStreamResult")?,
                drop_result: l.get("SherpaOnnxDestroyOfflineRecognizerResult")?,
                drop_stream: l.get("SherpaOnnxDestroyOfflineStream")?,
                _lib: l,
            })
        }
    }
    pub fn engine(&self) -> &'static str {
        if self.npu { "npu" } else { "cpu" }
    }
    pub fn listen(&self, rate: u32, pcm: &[f32]) -> Result<String> {
        let rec = self.rec.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<String> = vec![];
        for p in pieces(pcm, rate) {
            let text = unsafe {
                let s = (self.stream)(*rec);
                (self.accept)(s, rate as i32, p.as_ptr(), p.len() as i32);
                (self.decode)(*rec, s);
                let r = (self.result)(s);
                // The text is the first field of the result.
                let t = if r.is_null() || (*r).is_null() { None } else { Some(CStr::from_ptr(*r).to_string_lossy().trim().to_owned()) };
                if !r.is_null() {
                    (self.drop_result)(r);
                }
                (self.drop_stream)(s);
                t
            };
            out.extend(text.filter(|t| !t.is_empty()));
        }
        Ok(out.join(" "))
    }
}
/// Cut long recordings at their quietest moment near the limit.
fn pieces(mut pcm: &[f32], rate: u32) -> Vec<&[f32]> {
    let (max, step) = ((PIECE * rate as f32) as usize, rate as usize / 20);
    let mut v = vec![];
    while pcm.len() > max && step > 0 {
        let from = max - 3 * rate as usize;
        let loud = |i: usize| pcm[i..i + step].iter().map(|x| x * x).sum::<f32>();
        let cut = (from..max - step).step_by(step).min_by(|a, b| loud(*a).total_cmp(&loud(*b))).unwrap_or(max) + step / 2;
        v.push(&pcm[..cut]);
        pcm = &pcm[cut..];
    }
    if !pcm.is_empty() {
        v.push(pcm);
    }
    v
}

#[repr(C)]
struct Audio {
    samples: *const f32,
    n: i32,
    rate: i32,
}
pub struct Mouth {
    tts: Ptr,
    generate: unsafe extern "C" fn(Ptr, *const c_char, i32, f32) -> *const Audio,
    free: unsafe extern "C" fn(*const Audio),
    destroy: unsafe extern "C" fn(Ptr),
    _lib: Lib,
}
unsafe impl Send for Mouth {}
impl Mouth {
    pub fn open(lib: &str, dir: &Path) -> Result<Mouth> {
        let l = Lib::open(&[lib])?;
        let model = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "onnx")).with_context(|| format!("no voice in {}", dir.display()))?;
        let mut c = Config::new(448);
        c.path(0, &model)?;
        c.path(16, &dir.join("tokens.txt"))?;
        c.path(24, &dir.join("espeak-ng-data"))?;
        c.put(32, 0.667f32);
        c.put(36, 0.8f32);
        c.put(40, 1.0f32);
        c.put(56, threads());
        c.text(64, "cpu")?;
        c.put(424, 1i32);
        c.put(440, 0.2f32);
        unsafe {
            let create: unsafe extern "C" fn(Ptr) -> Ptr = l.get("SherpaOnnxCreateOfflineTts")?;
            let tts = create(c.ptr());
            if tts.is_null() {
                bail!("the voice could not be loaded");
            }
            Ok(Mouth { tts, generate: l.get("SherpaOnnxOfflineTtsGenerate")?, free: l.get("SherpaOnnxDestroyOfflineTtsGeneratedAudio")?, destroy: l.get("SherpaOnnxDestroyOfflineTts")?, _lib: l })
        }
    }
    pub fn say(&self, text: &str, speaker: i32, speed: f32) -> Result<(u32, Vec<f32>)> {
        let t = CString::new(text.replace('\0', " "))?;
        unsafe {
            let a = (self.generate)(self.tts, t.as_ptr(), speaker, speed);
            if a.is_null() || (*a).n <= 0 {
                bail!("nothing could be spoken");
            }
            let v = std::slice::from_raw_parts((*a).samples, (*a).n as usize).to_vec();
            let rate = (*a).rate as u32;
            (self.free)(a);
            Ok((rate, v))
        }
    }
}
impl Drop for Mouth {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.tts) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_recordings_are_cut_where_it_is_quiet() {
        let mut v = vec![0.5f32; 16000 * 15];
        v[8 * 16000..8 * 16000 + 1600].fill(0.0);
        let p = pieces(&v, 16000);
        assert_eq!(p.len(), 2);
        assert!((8 * 16000..8 * 16000 + 1600).contains(&p[0].len()), "{}", p[0].len());
        assert_eq!(p.iter().map(|p| p.len()).sum::<usize>(), v.len());
        assert_eq!(pieces(&v[..16000], 16000).len(), 1);
    }
}
