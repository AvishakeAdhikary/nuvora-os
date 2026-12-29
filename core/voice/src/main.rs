//! Speech recognition, speech output and wake words for Home Assistant, over the Wyoming protocol.
//! Each of these jobs runs on the NPU or on the processor, as the owner chose. The NPU gets a job only
//! after it has given the right answer to a test.
mod away;
mod npu;
mod sherpa;
mod wake;
mod wyoming;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use sherpa::{Ears, Hear, IndicEars, Kind, Mouth, Spotter};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Voice {
    pub name: String,
    /// Such as `en_US`.
    pub language: String,
    pub dir: PathBuf,
    /// Some files hold several speakers.
    pub speaker: i32,
}
/// The clearest speakers of the Bengali file, a lower and a higher voice. Speech recognition understood them best.
const BENGALI: [(&str, i32); 2] = [("bangla_1", 6), ("bangla_2", 12)];
/// Folders named like `vits-piper-en_US-kristin-medium-int8`, and one with Bengali speakers.
fn voices(dir: &Path) -> Vec<Voice> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let Some((language, name)) = n.strip_prefix("vits-piper-").and_then(|n| n.split_once('-')) else { continue };
        if language == "bn_BD" {
            v.extend(BENGALI.map(|(name, speaker)| Voice { name: name.into(), language: language.into(), dir: e.path(), speaker }));
        } else {
            v.push(Voice { language: language.into(), name: name.split('-').next().unwrap_or(name).into(), dir: e.path(), speaker: 0 });
        }
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}
/// The languages with a model of their own, below `dir`.
pub fn own_model(dir: &Path, language: &str) -> Option<String> {
    let l = language.split(['-', '_']).next().unwrap_or("");
    let f = dir.join(l).join("model.int8.onnx");
    (matches!(l, "hi" | "bn") && f.exists()).then(|| f.to_string_lossy().into_owned())
}

/// The jobs, by the names of their settings.
pub const JOBS: [&str; 4] = ["engine", "engine_indic", "engine_voice", "engine_wake"];
/// Where the models are, which device each job may use, and which one it does use.
pub struct Places {
    lib: String,
    general_npu: String,
    general_cpu: String,
    /// Holds a folder for each language that needs a model of its own.
    pub indic: PathBuf,
    /// Models converted for the NPU: `voices`, `indic` and `wake`.
    npu: PathBuf,
    /// The wake word model for the processor.
    wake: PathBuf,
    lessons: wake::Lessons,
    /// Address of the satellite's control interface.
    pub satellite: String,
    pub away: away::Away,
    want: BTreeMap<&'static str, String>,
    tried: Mutex<BTreeMap<String, Option<String>>>,
    runs: Mutex<BTreeMap<&'static str, Value>>,
}
impl Places {
    fn new(arg: &dyn Fn(&str) -> Option<String>) -> Result<Places> {
        let get = |n: &str| arg(n).unwrap_or_default();
        Ok(Places {
            lib: arg("--lib").context("--lib is missing")?,
            general_npu: get("--npu-model"),
            general_cpu: get("--cpu-model"),
            indic: get("--indic").into(),
            npu: get("--npu").into(),
            lessons: wake::Lessons::load(Path::new(&arg("--data").unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned())).join("wake.json"), Path::new(&get("--wake"))),
            wake: get("--wake").into(),
            satellite: arg("--satellite").unwrap_or_else(|| "127.0.0.1:6055".into()),
            away: away::Away::new(arg("--away")),
            want: JOBS.into_iter().map(|j| (j, arg(&format!("--{}", j.replace('_', "-"))).unwrap_or_else(|| "auto".into()))).collect(),
            tried: Default::default(),
            runs: Default::default(),
        })
    }
    /// Whether the NPU does this job. The library ends the whole process when the NPU refuses a model, so a child process tries first.
    fn on_npu(&self, job: &'static str, what: &str, needs: &Path) -> bool {
        let want = &self.want[job];
        let mut why = None;
        if want != "cpu" {
            why = if !common::npu::present() {
                Some("This machine has no NPU that is ready for use.".to_owned())
            } else if !needs.exists() {
                Some("The model for the NPU is not installed.".to_owned())
            } else {
                self.tried.lock().unwrap_or_else(|e| e.into_inner()).entry(format!("{job} {what}")).or_insert_with(|| self.attempt(job, what).err().map(|e| format!("{e:#}"))).clone()
            };
        }
        let on = want != "cpu" && why.is_none();
        if let Some(w) = &why {
            eprintln!("{job}: not on the NPU: {w}");
        }
        self.runs.lock().unwrap_or_else(|e| e.into_inner()).insert(job, json!({ "want": want, "on": if on { "npu" } else { "cpu" }, "why": why }));
        on
    }
    fn attempt(&self, job: &str, what: &str) -> Result<()> {
        let mut c = std::process::Command::new(std::env::current_exe()?)
            .args(["probe", "--job", job, "--what", what, "--lib", &self.lib, "--npu-model", &self.general_npu])
            .arg("--npu").arg(&self.npu)
            .arg("--wake").arg(&self.wake)
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let end = Instant::now() + Duration::from_secs(120);
        let status = loop {
            if let Some(s) = c.try_wait()? {
                break s;
            }
            if Instant::now() > end {
                let _ = c.kill();
                let _ = c.wait();
                bail!("The NPU did not finish the test.");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        if !status.success() {
            let mut t = String::new();
            let _ = std::io::Read::read_to_string(&mut c.stderr.take().context("no output")?, &mut t);
            bail!("The NPU failed the test: {}", t.lines().last().unwrap_or("it stopped without a message").trim_start_matches("Error: "));
        }
        Ok(())
    }
    /// Run a model on the NPU and compare the answer with that of the original.
    fn probe(&self, job: &str, what: &str) -> Result<()> {
        match job {
            "engine" => {
                let dir = Path::new(&self.general_npu).parent().context("bad path")?;
                let e = Ears::open(&self.lib, &self.general_npu, Kind::SenseVoice, true, "auto")?;
                let f = dir.join("test_wavs/en.wav");
                let (rate, pcm) = common::wav::read_wav(&std::fs::read(&f).with_context(|| format!("{} is missing", f.display()))?)?;
                if e.listen(rate, &pcm)?.split_whitespace().count() < 4 {
                    bail!("the model did not understand its test recording");
                }
                Ok(())
            }
            "engine_indic" => npu::Letters::check(&self.lib, &self.npu.join("indic").join(what)),
            "engine_voice" => npu::Throat::check(&self.lib, &self.npu.join("voices").join(what)),
            "engine_wake" => wake::check(self),
            _ => bail!("no such job"),
        }
    }
    /// `language` is empty for the general model.
    fn ears(&self, own: &str, language: &str) -> Result<Box<dyn Hear>> {
        if let Some(m) = own_model(&self.indic, own) {
            let dir = self.npu.join("indic").join(own);
            if self.on_npu("engine_indic", own, &dir.join("model.rknn")) {
                return Ok(Box::new(IndicEars(Mutex::new(npu::Letters::open(&self.lib, &dir)?))));
            }
            return Ok(Box::new(Ears::open(&self.lib, &m, Kind::NemoCtc, false, "")?));
        }
        let npu = self.on_npu("engine", "", Path::new(&self.general_npu));
        Ok(Box::new(Ears::open(&self.lib, if npu { &self.general_npu } else { &self.general_cpu }, Kind::SenseVoice, npu, language)?))
    }
    fn mouth(&self, v: &Voice) -> Result<Mouth> {
        let (front, back) = npu::voice_dir(&self.npu, &v.name);
        let npu = self.on_npu("engine_voice", &v.name, &back.join("back.rknn")) && front.exists();
        Mouth::open(&self.lib, &v.dir, npu.then_some((front.as_path(), back.as_path())))
    }
    fn spotter(&self, words: &str) -> Result<Spotter> {
        let dir = self.npu.join("wake");
        let npu = self.on_npu("engine_wake", "", &dir.join("encoder.rknn"));
        Spotter::open(&self.lib, &self.wake, npu.then_some(dir.as_path()), words)
    }
    /// What runs where, for the dashboard. Jobs that nobody has needed yet are left out.
    pub fn status(&self) -> Value {
        json!(*self.runs.lock().unwrap_or_else(|e| e.into_inner()))
    }
    /// The job is done elsewhere, and its model here is gone.
    pub fn rest(&self, job: &str) {
        if self.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(job).is_some() {
            // What a model leaves behind stays with this program otherwise, and nobody else can use it.
            // SAFETY: takes no pointers and may be called at any time.
            unsafe { libc::malloc_trim(0) };
        }
    }
    pub fn note(&self, job: &'static str, k: &str, v: Value) {
        if let Some(r) = self.runs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(job) {
            r[k] = v;
        }
    }
}

/// The voices that can read the letters of `text`.
fn suited<'a>(voices: &'a [Voice], text: &str) -> impl Iterator<Item = &'a Voice> {
    let script = wyoming::script(text);
    voices.iter().filter(move |v| match script {
        Some(l) => v.language.starts_with(l),
        // Hindi voices add the accent of India.
        None => v.language.starts_with("en") || v.language.starts_with("hi"),
    })
}
/// A voice says a text several times, in different tones, because the end of a word changes with them.
/// It sounds a little different each time, as with people.
fn record(m: &Mouth, v: &Voice, text: &str) -> Vec<(u32, Vec<f32>)> {
    ["", ".", "!", "?"].iter().filter_map(|tone| {
        let (mut rate, mut pcm) = (0, vec![]);
        m.say(&format!("{text}{tone}"), v.speaker, 1.0, &mut |r, p| {
            rate = r;
            pcm.extend_from_slice(p);
            Ok(())
        }).ok()?;
        Some((rate, pcm))
    }).collect()
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).cloned();
    let need = |n: &str| arg(n).with_context(|| format!("{n} is missing"));
    let places = Places::new(&arg)?;
    match a.first().map(String::as_str) {
        Some("probe") => places.probe(&need("--job")?, &arg("--what").unwrap_or_default()),
        // The next three are used by the tests and for trying things out by hand.
        Some("say") => {
            let v = voices(Path::new(&need("--voices")?));
            let name = arg("--voice").unwrap_or_default();
            let v = v.iter().find(|v| v.name == name).or(v.first()).context("no voices")?;
            let (mut rate, mut pcm) = (0, vec![]);
            places.mouth(v)?.say(&need("--text")?, v.speaker, 1.0, &mut |r, p| {
                rate = r;
                pcm.extend_from_slice(p);
                Ok(())
            })?;
            std::fs::write(need("--out")?, common::wav::wav(rate, &pcm))?;
            println!("{}", json!({ "runs": places.status(), "audio_s": pcm.len() as f64 / rate as f64 }));
            Ok(())
        }
        Some("hear") => {
            let own = arg("--language").filter(|l| own_model(&places.indic, l).is_some()).unwrap_or_default();
            let e = places.ears(&own, "auto")?;
            let (rate, pcm) = common::wav::read_wav(&std::fs::read(need("--in")?)?)?;
            let t = Instant::now();
            let text = e.listen(rate, &pcm)?;
            println!("{}", json!({ "text": text, "audio_s": pcm.len() as f64 / rate as f64, "took_s": t.elapsed().as_secs_f64(), "runs": places.status() }));
            Ok(())
        }
        Some("spot") => {
            let voices = voices(Path::new(&need("--voices")?));
            let say = |w: &str| suited(&voices, w).filter_map(|v| Some(record(&places.mouth(v).ok()?, v, w))).flatten().collect();
            wake::spot(&places, &need("--words")?, &arg("--level").unwrap_or_default(), &say, &a.iter().filter(|f| f.ends_with(".wav")).collect::<Vec<_>>())
        }
        Some("serve") => {
            let voices = voices(Path::new(&need("--voices")?));
            if voices.is_empty() {
                bail!("no voices are installed");
            }
            let listen = arg("--listen").unwrap_or_else(|| "127.0.0.1:10300".into());
            let speed = arg("--speed").and_then(|s| s.parse().ok()).filter(|s: &f32| (0.5..=2.0).contains(s)).unwrap_or(1.0);
            let places = Arc::new(Places { away: away::Away::new(Some(arg("--away").unwrap_or_else(|| "127.0.0.1:10302".into()))), ..places });
            let wish = wake::Wish { words: arg("--wake-words").unwrap_or_default(), level: arg("--wake-level").unwrap_or_default() };
            let own = Arc::new(Mutex::new(json!({})));
            let s = Arc::new(wyoming::Speech::new(places.clone(), &arg("--language").unwrap_or_else(|| "auto".into()), voices, arg("--voice").unwrap_or_default(), speed, own.clone(), wish)?);
            if !wake::list(&s.wish.words).is_empty() {
                let s = s.clone();
                std::thread::spawn(move || wake::run(places, &s.wish, own, &|w| s.recorded(w)));
            }
            wyoming::serve(&listen, s)
        }
        _ => bail!("use serve, say, hear, spot or probe"),
    }
}
