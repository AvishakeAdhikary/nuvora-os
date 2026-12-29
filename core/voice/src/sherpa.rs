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
    stream: unsafe extern "C" fn(Ptr) -> Ptr,
    accept: unsafe extern "C" fn(Ptr, i32, *const f32, i32),
    decode: unsafe extern "C" fn(Ptr, Ptr),
    result: unsafe extern "C" fn(Ptr) -> *const *const c_char,
    drop_result: unsafe extern "C" fn(*const *const c_char),
    drop_stream: unsafe extern "C" fn(Ptr),
    destroy: unsafe extern "C" fn(Ptr),
    _lib: Lib,
}
// SAFETY: the recogniser is only used and freed through `rec`, by whoever holds its lock, and the library ties it to no
// thread. Everything else here is function pointers.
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
                stream: l.get("SherpaOnnxCreateOfflineStream")?,
                accept: l.get("SherpaOnnxAcceptWaveformOffline")?,
                decode: l.get("SherpaOnnxDecodeOfflineStream")?,
                result: l.get("SherpaOnnxGetOfflineStreamResult")?,
                drop_result: l.get("SherpaOnnxDestroyOfflineRecognizerResult")?,
                drop_stream: l.get("SherpaOnnxDestroyOfflineStream")?,
                destroy: l.get("SherpaOnnxDestroyOfflineRecognizer")?,
                _lib: l,
            })
        }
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
impl Drop for Ears {
    fn drop(&mut self) {
        let rec = self.rec.get_mut().unwrap_or_else(|e| e.into_inner());
        unsafe { (self.destroy)(*rec) };
    }
}
/// Speech recognition on the NPU without sherpa-onnx, for Hindi and Bengali.
pub struct IndicEars(pub Mutex<crate::npu::Letters>);
pub trait Hear: Send + Sync {
    fn listen(&self, rate: u32, pcm: &[f32]) -> Result<String>;
}
impl Hear for Ears {
    fn listen(&self, rate: u32, pcm: &[f32]) -> Result<String> {
        Ears::listen(self, rate, pcm)
    }
}
impl Hear for IndicEars {
    fn listen(&self, rate: u32, pcm: &[f32]) -> Result<String> {
        let pcm = resample(pcm, rate, 16000);
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let v = pieces(&pcm, 16000).into_iter().map(|p| m.listen(p)).collect::<Result<Vec<_>>>()?;
        Ok(v.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" "))
    }
}
/// Another sample rate, through a short windowed filter that keeps higher tones from folding back.
fn resample(pcm: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return pcm.to_vec();
    }
    let (step, cut) = (from as f64 / to as f64, (to as f64 / from as f64).min(1.0));
    let reach = 12.0 / cut;
    (0..(pcm.len() as f64 / step) as usize)
        .map(|i| {
            let at = i as f64 * step;
            let (a, b) = ((at - reach).ceil().max(0.0) as usize, ((at + reach).floor() as usize).min(pcm.len() - 1));
            (a..=b).map(|k| {
                let d = k as f64 - at;
                let x = std::f64::consts::PI * d * cut;
                pcm[k] as f64 * cut * if x.abs() < 1e-9 { 1.0 } else { x.sin() / x } * (0.5 + 0.5 * (std::f64::consts::PI * d / reach).cos())
            }).sum::<f64>() as f32
        })
        .collect()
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
type Each = unsafe extern "C" fn(*const f32, i32, *mut c_void) -> i32;
pub struct Mouth {
    tts: Ptr,
    rate: u32,
    generate: unsafe extern "C" fn(Ptr, *const c_char, i32, f32, Each, *mut c_void) -> *const Audio,
    free: unsafe extern "C" fn(*const Audio),
    destroy: unsafe extern "C" fn(Ptr),
    /// On the NPU: turns what the model gives into sound.
    throat: Option<Mutex<crate::npu::Throat>>,
    _lib: Lib,
}
// SAFETY: a voice has one owner at a time and may move to another thread between two sentences. It is not `Sync`, so two
// threads never use the same one. Several voices at once share only the pronunciation rules (espeak-ng), which the
// library protects with a lock of its own.
unsafe impl Send for Mouth {}
/// Where finished sound goes: samples per second and samples.
pub type Sink<'a> = &'a mut dyn FnMut(u32, &[f32]) -> Result<()>;
struct Call<'a> {
    mouth: &'a Mouth,
    out: Sink<'a>,
    failed: Option<anyhow::Error>,
}
/// Called for every finished sentence.
unsafe extern "C" fn each(p: *const f32, n: i32, call: *mut c_void) -> i32 {
    let c = unsafe { &mut *call.cast::<Call>() };
    if p.is_null() || n <= 0 {
        return 1;
    }
    let v = unsafe { std::slice::from_raw_parts(p, n as usize) };
    let (rate, out) = (c.mouth.rate, &mut c.out);
    let r = match &c.mouth.throat {
        Some(t) => t.lock().unwrap_or_else(|e| e.into_inner()).sound(v, &mut |pcm| out(rate, pcm)),
        None => out(rate, v),
    };
    match r {
        Ok(()) => 1,
        Err(e) => {
            c.failed = Some(e);
            0
        }
    }
}
impl Mouth {
    /// `npu` names the first half of a voice for the NPU and the folder of the second.
    pub fn open(lib: &str, dir: &Path, npu: Option<(&Path, &Path)>) -> Result<Mouth> {
        let l = Lib::open(&[lib])?;
        let model = match npu {
            Some((front, _)) => front.to_owned(),
            None => std::fs::read_dir(dir)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "onnx")).with_context(|| format!("no voice in {}", dir.display()))?,
        };
        let throat = npu.map(|(_, back)| crate::npu::Throat::open(lib, back)).transpose()?.map(Mutex::new);
        let bengali = dir.to_string_lossy().contains("bn_BD");
        let mut c = Config::new(448);
        c.path(0, &model)?;
        c.path(16, &dir.join("tokens.txt"))?;
        // Most voices come with the rules of espeak-ng. The Chinese one has a dictionary, and rules for dates and numbers.
        if dir.join("espeak-ng-data").exists() {
            c.path(24, &dir.join("espeak-ng-data"))?;
        } else {
            c.path(8, &dir.join("lexicon.txt"))?;
            let rules: Vec<String> = ["phone.fst", "date.fst", "number.fst"].iter().map(|f| dir.join(f)).filter(|f| f.exists()).map(|f| f.to_string_lossy().into_owned()).collect();
            c.text(416, &rules.join(","))?;
        }
        // How lively the voice is, as its makers recommend.
        c.put(32, if bengali { 0.5f32 } else { 0.667 });
        c.put(36, if bengali { 0.333f32 } else { 0.8 });
        c.put(40, 1.0f32);
        c.put(56, threads());
        c.text(64, "cpu")?;
        // One sentence at a time, so that the first is heard while the next is made.
        c.put(424, 1i32);
        // Shortens pauses. What the first half gives is no sound yet and has to stay as it is.
        c.put(440, if throat.is_some() { 1.0f32 } else { 0.2 });
        unsafe {
            let create: unsafe extern "C" fn(Ptr) -> Ptr = l.get("SherpaOnnxCreateOfflineTts")?;
            let rate: unsafe extern "C" fn(Ptr) -> i32 = l.get("SherpaOnnxOfflineTtsSampleRate")?;
            let tts = create(c.ptr());
            if tts.is_null() {
                bail!("the voice could not be loaded");
            }
            Ok(Mouth { tts, rate: rate(tts) as u32, generate: l.get("SherpaOnnxOfflineTtsGenerateWithCallbackWithArg")?, free: l.get("SherpaOnnxDestroyOfflineTtsGeneratedAudio")?, destroy: l.get("SherpaOnnxDestroyOfflineTts")?, throat, _lib: l })
        }
    }
    pub fn say(&self, text: &str, speaker: i32, speed: f32, out: Sink) -> Result<()> {
        let t = CString::new(text.replace('\0', " "))?;
        let mut call = Call { mouth: self, out, failed: None };
        unsafe {
            let a = (self.generate)(self.tts, t.as_ptr(), speaker, speed, each, (&raw mut call).cast());
            let n = if a.is_null() { 0 } else { (*a).n };
            if !a.is_null() {
                (self.free)(a);
            }
            if let Some(e) = call.failed {
                return Err(e);
            }
            if n <= 0 {
                bail!("nothing could be spoken");
            }
        }
        Ok(())
    }
}
impl Drop for Mouth {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.tts) };
    }
}

/// Writes down the sounds of a recording. That is how a wake word is learned.
pub struct Reader {
    rec: Ptr,
    open: unsafe extern "C" fn(Ptr) -> Ptr,
    accept: unsafe extern "C" fn(Ptr, i32, *const f32, i32),
    ready: unsafe extern "C" fn(Ptr, Ptr) -> i32,
    decode: unsafe extern "C" fn(Ptr, Ptr),
    result: unsafe extern "C" fn(Ptr, Ptr) -> *const Heard,
    drop_result: unsafe extern "C" fn(*const Heard),
    drop_stream: unsafe extern "C" fn(Ptr),
    destroy: unsafe extern "C" fn(Ptr),
    _lib: Lib,
}
#[repr(C)]
struct Heard {
    text: *const c_char,
    tokens: *const c_char,
    list: *const *const c_char,
    times: *const f32,
    count: i32,
    json: *const c_char,
}
impl Reader {
    pub fn open(lib: &str, dir: &Path) -> Result<Reader> {
        let l = Lib::open(&[lib])?;
        let mut c = Config::new(272);
        streaming(&mut c, dir, None)?;
        c.text(144, "greedy_search")?;
        unsafe {
            let create: unsafe extern "C" fn(Ptr) -> Ptr = l.get("SherpaOnnxCreateOnlineRecognizer")?;
            let rec = create(c.ptr());
            if rec.is_null() {
                bail!("the wake word model could not be loaded");
            }
            Ok(Reader {
                rec,
                open: l.get("SherpaOnnxCreateOnlineStream")?,
                accept: l.get("SherpaOnnxOnlineStreamAcceptWaveform")?,
                ready: l.get("SherpaOnnxIsOnlineStreamReady")?,
                decode: l.get("SherpaOnnxDecodeOnlineStream")?,
                result: l.get("SherpaOnnxGetOnlineStreamResult")?,
                drop_result: l.get("SherpaOnnxDestroyOnlineRecognizerResult")?,
                drop_stream: l.get("SherpaOnnxDestroyOnlineStream")?,
                destroy: l.get("SherpaOnnxDestroyOnlineRecognizer")?,
                _lib: l,
            })
        }
    }
    /// The sounds, separated by spaces. A higher `rate` than the real one makes the speaker faster.
    pub fn sounds(&self, rate: u32, pcm: &[f32]) -> String {
        let pcm = with_silence(resample(pcm, rate, 16000));
        unsafe {
            let s = (self.open)(self.rec);
            (self.accept)(s, 16000, pcm.as_ptr(), pcm.len() as i32);
            while (self.ready)(self.rec, s) != 0 {
                (self.decode)(self.rec, s);
            }
            let r = (self.result)(self.rec, s);
            let mut v = vec![];
            if !r.is_null() {
                for i in 0..(*r).count.max(0) as usize {
                    v.push(CStr::from_ptr(*(*r).list.add(i)).to_string_lossy().trim().to_owned());
                }
                (self.drop_result)(r);
            }
            (self.drop_stream)(s);
            v.retain(|t| !t.is_empty());
            v.join(" ")
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.rec) };
    }
}
/// The models look a little ahead, so a word at the very end needs some silence after it.
fn with_silence(mut pcm: Vec<f32>) -> Vec<f32> {
    pcm.splice(0..0, vec![0.0; 8000]);
    pcm.extend(vec![0.0; 16000]);
    pcm
}

/// Listens for a few words in endless sound.
pub struct Spotter {
    kws: Ptr,
    open: unsafe extern "C" fn(Ptr) -> Ptr,
    accept: unsafe extern "C" fn(Ptr, i32, *const f32, i32),
    ready: unsafe extern "C" fn(Ptr, Ptr) -> i32,
    decode: unsafe extern "C" fn(Ptr, Ptr),
    result: unsafe extern "C" fn(Ptr, Ptr) -> *const *const c_char,
    drop_result: unsafe extern "C" fn(*const *const c_char),
    reset: unsafe extern "C" fn(Ptr, Ptr),
    drop_stream: unsafe extern "C" fn(Ptr),
    destroy: unsafe extern "C" fn(Ptr),
    _lib: Lib,
}
// SAFETY: as for `Mouth`. Not `Sync`: its streams borrow it and stay on one thread, because the NPU's runtime allows only
// one call at a time for each model.
unsafe impl Send for Spotter {}
pub struct Stream<'a> {
    ears: &'a Spotter,
    s: Ptr,
}
/// The files of the wake word model, for a configuration that starts like all streaming models.
fn streaming(c: &mut Config, cpu: &Path, npu: Option<&Path>) -> Result<()> {
    c.put(0, 16000i32);
    c.put(4, 80i32);
    for (at, part) in [(8, "encoder"), (16, "decoder"), (24, "joiner")] {
        c.path(at, &match npu {
            Some(d) => d.join(format!("{part}.rknn")),
            None => cpu.join(format!("{part}-epoch-13-avg-2-chunk-16-left-64{}.onnx", if part == "decoder" { "" } else { ".int8" })),
        })?;
    }
    c.path(56, &cpu.join("tokens.txt"))?;
    c.put(64, 1i32);
    c.text(72, if npu.is_some() { "rknn" } else { "cpu" })
}
impl Spotter {
    /// `words` as made by `wake::Lessons`. `npu` is the folder of the converted model.
    pub fn open(lib: &str, cpu: &Path, npu: Option<&Path>, words: &str) -> Result<Spotter> {
        if words.is_empty() {
            bail!("no wake words are given");
        }
        let l = Lib::open(&[lib])?;
        let list = std::env::temp_dir().join(format!("words-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::write(&list, words)?;
        let mut c = Config::new(184);
        streaming(&mut c, cpu, npu)?;
        c.put(144, 4i32);
        c.put(148, 1i32);
        c.put(152, 1.5f32);
        c.put(156, 0.25f32);
        c.path(160, &list)?;
        unsafe {
            let create: unsafe extern "C" fn(Ptr) -> Ptr = l.get("SherpaOnnxCreateKeywordSpotter")?;
            let kws = create(c.ptr());
            let _ = std::fs::remove_file(&list);
            if kws.is_null() {
                bail!("the wake word model could not be loaded");
            }
            Ok(Spotter {
                kws,
                open: l.get("SherpaOnnxCreateKeywordStream")?,
                accept: l.get("SherpaOnnxOnlineStreamAcceptWaveform")?,
                ready: l.get("SherpaOnnxIsKeywordStreamReady")?,
                decode: l.get("SherpaOnnxDecodeKeywordStream")?,
                result: l.get("SherpaOnnxGetKeywordResult")?,
                drop_result: l.get("SherpaOnnxDestroyKeywordResult")?,
                reset: l.get("SherpaOnnxResetKeywordStream")?,
                drop_stream: l.get("SherpaOnnxDestroyOnlineStream")?,
                destroy: l.get("SherpaOnnxDestroyKeywordSpotter")?,
                _lib: l,
            })
        }
    }
    pub fn stream(&self) -> Result<Stream<'_>> {
        let s = unsafe { (self.open)(self.kws) };
        if s.is_null() { bail!("the wake words could not be used") } else { Ok(Stream { ears: self, s }) }
    }
    /// All words in a recording.
    pub fn find(&self, rate: u32, pcm: &[f32]) -> Result<Vec<String>> {
        let pcm = with_silence(resample(pcm, rate, 16000));
        let s = self.stream()?;
        Ok(pcm.chunks(1600).filter_map(|c| s.feed(c)).collect())
    }
}
impl Stream<'_> {
    /// The next bit of sound at 16 kHz. Returns a word when one was just heard.
    pub fn feed(&self, pcm: &[f32]) -> Option<String> {
        let e = self.ears;
        let mut heard = None;
        unsafe {
            (e.accept)(self.s, 16000, pcm.as_ptr(), pcm.len() as i32);
            while (e.ready)(e.kws, self.s) != 0 {
                (e.decode)(e.kws, self.s);
                let r = (e.result)(e.kws, self.s);
                if r.is_null() {
                    continue;
                }
                let w = if (*r).is_null() { String::new() } else { CStr::from_ptr(*r).to_string_lossy().into_owned() };
                (e.drop_result)(r);
                if !w.is_empty() {
                    (e.reset)(e.kws, self.s);
                    heard = Some(w);
                }
            }
        }
        heard
    }
}
impl Drop for Stream<'_> {
    fn drop(&mut self) {
        unsafe { (self.ears.drop_stream)(self.s) };
    }
}
impl Drop for Spotter {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.kws) };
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
    #[test]
    fn another_sample_rate_keeps_the_tone() {
        let tone = |rate: f32, n: usize| (0..n).map(|i| (i as f32 / rate * 440.0 * std::f32::consts::TAU).sin()).collect::<Vec<_>>();
        let v = resample(&tone(22050.0, 22050), 22050, 16000);
        assert_eq!(v.len(), 16000);
        assert!(v[1000..15000].iter().zip(&tone(16000.0, 16000)[1000..15000]).all(|(a, b)| (a - b).abs() < 0.02));
    }
}
