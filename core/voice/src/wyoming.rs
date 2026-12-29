//! The Wyoming protocol: one JSON line per event, followed by optional JSON data and raw sound.
use crate::sherpa::{Hear, Mouth, Sink};
use crate::{Places, Voice};
use common::wav::{bytes, mono};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const LIMIT: usize = 4 << 20;
/// Two minutes at 16 kHz. Longer recordings are cut off.
const LONGEST: usize = 120 * 16000;

pub struct Event {
    pub kind: String,
    pub data: Value,
    pub sound: Vec<u8>,
}
pub fn read(r: &mut impl BufRead) -> Result<Option<Event>> {
    let mut line = String::new();
    if r.take(LIMIT as u64).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut h: Value = serde_json::from_str(&line)?;
    let mut part = |k: &str| -> Result<Vec<u8>> {
        let n = h[k].as_u64().unwrap_or(0) as usize;
        if n > LIMIT {
            bail!("a message is too large");
        }
        let mut b = vec![0; n];
        r.read_exact(&mut b)?;
        Ok(b)
    };
    let (more, sound) = (part("data_length")?, part("payload_length")?);
    let mut data = h["data"].take();
    if !more.is_empty() {
        let v: Value = serde_json::from_slice(&more)?;
        match (data.as_object_mut(), v) {
            (Some(a), Value::Object(b)) => a.extend(b),
            (_, v) => data = v,
        }
    }
    Ok(Some(Event { kind: h["type"].as_str().unwrap_or("").into(), data, sound }))
}
pub fn write(w: &mut impl Write, kind: &str, data: Value, sound: &[u8]) -> Result<()> {
    let d = data.to_string();
    let mut b = json!({ "type": kind, "version": "1.8.0", "data_length": d.len(), "payload_length": sound.len() }).to_string().into_bytes();
    b.push(b'\n');
    b.extend(d.as_bytes());
    b.extend(sound);
    Ok(w.write_all(&b)?)
}

pub struct Speech {
    places: Arc<Places>,
    /// For the language of the settings. Not loaded while another machine does this work.
    ears: Mutex<Option<(String, Arc<dyn Hear>)>>,
    /// For one more language, when somebody speaks it.
    other: Mutex<Option<(String, Arc<dyn Hear>)>>,
    /// Which model the language of the settings needs.
    main: String,
    language: String,
    voices: Vec<Voice>,
    /// The voice for requests that do not name one.
    usual: String,
    speed: f32,
    loaded: Mutex<Option<(String, Mouth)>>,
    /// The owner's wake words and what became of them.
    own: Arc<Mutex<Value>>,
    pub wish: crate::wake::Wish,
}
const RECOGNISED: [&str; 5] = ["en", "zh", "ja", "ko", "yue"];
impl Speech {
    pub fn new(places: Arc<Places>, language: &str, voices: Vec<Voice>, usual: String, speed: f32, own: Arc<Mutex<Value>>, wish: crate::wake::Wish) -> Result<Speech> {
        let main = key(&places, language);
        let ears = Mutex::new(match places.away.place(job(&main)) {
            Some(_) => None,
            None => Some((main.clone(), places.ears(&main, language)?.into())),
        });
        Ok(Speech { places, ears, main, other: Mutex::new(None), language: language.to_owned(), voices, usual, speed, loaded: Mutex::new(None), own, wish })
    }
    /// `here`: another machine asks, so the work must not travel on.
    fn hear(&self, rate: u32, pcm: &[f32], language: &str, here: bool) -> Result<String> {
        let language = if language.is_empty() { &self.language } else { language };
        let key = key(&self.places, language);
        let job = job(&key);
        if let Some(p) = self.places.away.place(job).filter(|_| !here) {
            match self.places.away.hear(job, rate, pcm, language) {
                Ok(t) => {
                    // The memory is worth more than a quick start of the replacement.
                    self.slot(&key).lock().unwrap_or_else(|e| e.into_inner()).take_if(|(k, _)| *k == key);
                    self.places.rest(job);
                    return Ok(t);
                }
                Err(e) if p.fallback => eprintln!("{job}: this machine takes over: {e:#}"),
                Err(e) => return Err(e),
            }
        }
        let t = Instant::now();
        let ears = {
            let mut o = self.slot(&key).lock().unwrap_or_else(|e| e.into_inner());
            if o.as_ref().is_none_or(|(k, _)| *k != key) {
                // Drop the old one first: each needs a few hundred MB.
                *o = None;
                *o = Some((key.clone(), self.places.ears(&key, if key == self.main { &self.language } else { "auto" })?.into()));
            }
            o.as_ref().unwrap().1.clone()
        };
        let text = ears.listen(rate, pcm)?;
        self.took(job, pcm.len(), rate, t);
        Ok(text)
    }
    fn slot(&self, key: &str) -> &Mutex<Option<(String, Arc<dyn Hear>)>> {
        if key == self.main { &self.ears } else { &self.other }
    }
    /// How fast the last piece of work was.
    fn took(&self, job: &'static str, samples: usize, rate: u32, t: Instant) {
        let round = |x: f64| (x * 100.0).round() / 100.0;
        self.places.note(job, "last", json!({ "sound_s": round(samples as f64 / rate.max(1) as f64), "took_s": round(t.elapsed().as_secs_f64()) }));
    }
    fn info(&self) -> Value {
        let by = |n: &str, u: &str| json!({ "name": n, "url": u });
        let languages = |l: &str| json!([l.replace('_', "-"), l.split('_').next()]);
        let recognised: Vec<&str> = RECOGNISED.into_iter().chain(["hi", "bn"].into_iter().filter(|l| !key(&self.places, l).is_empty())).collect();
        json!({
            "asr": [{ "name": "NuvoraOS", "description": "Speech recognition", "installed": true, "version": "1", "attribution": by("NuvoraOS", "https://github.com/k2-fsa/sherpa-onnx"),
                "models": [{ "name": "nuvora", "description": "SenseVoice Small and IndicConformer", "installed": true, "version": "2", "attribution": by("FunAudioLLM and AI4Bharat", "https://github.com/FunAudioLLM/SenseVoice"), "languages": recognised }] }],
            "tts": [{ "name": "NuvoraOS", "description": "Speech output", "installed": true, "version": "1", "attribution": by("NuvoraOS", "https://github.com/k2-fsa/sherpa-onnx"),
                "voices": self.voices.iter().map(|v| json!({ "name": v.name, "description": v.name, "installed": true, "version": "1", "attribution": by("Piper", "https://github.com/OHF-Voice/piper1-gpl"), "languages": languages(&v.language) })).collect::<Vec<_>>() }],
        })
    }
    /// Home Assistant often names neither a voice nor a language. Then the letters of the text decide, then the settings.
    fn pick(&self, text: &str, want: &Value) -> &Voice {
        let named = |n: &str| self.voices.iter().find(|v| v.name == n);
        let asked = want["language"].as_str().filter(|l| !l.is_empty()).or(script(text)).unwrap_or(&self.language);
        let lang = if asked == "auto" { String::new() } else { asked.replace('-', "_") };
        let fits = |v: &&Voice| !lang.is_empty() && (v.language == lang || v.language.split('_').next() == lang.split('_').next());
        let usual = named(&self.usual);
        named(want["name"].as_str().unwrap_or(""))
            .or(usual.filter(|v| lang.is_empty() || fits(v)))
            .or(self.voices.iter().find(fits))
            .or(usual)
            .unwrap_or(&self.voices[0])
    }
    fn say(&self, text: &str, want: &Value, speed: Option<f64>, here: bool, out: Sink) -> Result<()> {
        let v = self.pick(text, want);
        let speed = speed.map(|s| s as f32).filter(|s| (0.25..=4.0).contains(s)).unwrap_or(self.speed);
        if let Some(p) = self.places.away.place("engine_voice").filter(|_| !here) {
            let mut begun = false;
            let voice = json!({ "name": v.name, "language": script(text).map(str::to_owned).unwrap_or_else(|| v.language.replace('_', "-")) });
            let r = self.places.away.say(text, &voice, speed, &mut |rate, pcm| {
                begun = true;
                out(rate, pcm)
            });
            match r {
                Ok(()) => {
                    *self.loaded.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    self.places.rest("engine_voice");
                    return Ok(());
                }
                // Half a sentence twice would be worse than half a sentence.
                Err(e) if p.fallback && !begun => eprintln!("engine_voice: this machine takes over: {e:#}"),
                Err(e) => return Err(e),
            }
        }
        self.with(v, text, speed, out)
    }
    fn with(&self, v: &Voice, text: &str, speed: f32, out: Sink) -> Result<()> {
        let t = Instant::now();
        let mut l = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if l.as_ref().is_none_or(|(n, _)| *n != v.name) {
            // One voice at a time: each needs about 100 MB.
            *l = None;
            *l = Some((v.name.clone(), self.places.mouth(v)?));
        }
        let (mut n, mut rate) = (0, 0);
        l.as_ref().unwrap().1.say(text, v.speaker, speed, &mut |r, p| {
            (n, rate) = (n + p.len(), r);
            out(r, p)
        })?;
        self.took("engine_voice", n, rate, t);
        Ok(())
    }
    /// A text as every voice that can read it says it.
    pub fn recorded(&self, text: &str) -> Vec<(u32, Vec<f32>)> {
        crate::suited(&self.voices, text).filter_map(|v| {
            // Not through `loaded`: the usual voice stays ready for answers.
            Some(crate::record(&self.places.mouth(v).ok()?, v, text))
        }).flatten().collect()
    }
}
/// The language whose model understands `language`; empty for the general one.
fn key(places: &Places, language: &str) -> String {
    crate::own_model(&places.indic, language).map(|_| language.split(['-', '_']).next().unwrap_or("").to_owned()).unwrap_or_default()
}

/// Which job recognises speech with this model.
fn job(key: &str) -> &'static str {
    if key.is_empty() { "engine" } else { "engine_indic" }
}

/// The language that a text's letters give away.
pub fn script(text: &str) -> Option<&'static str> {
    text.chars().find_map(|c| match c {
        '\u{0900}'..='\u{097f}' => Some("hi"),
        '\u{0980}'..='\u{09ff}' => Some("bn"),
        '\u{4e00}'..='\u{9fff}' => Some("zh"),
        _ => None,
    })
}

pub fn serve(addr: &str, s: Arc<Speech>) -> Result<()> {
    let l = TcpListener::bind(addr)?;
    // Load the usual voice now, so that the first answer is not slow.
    if s.places.away.place("engine_voice").is_none() {
        s.say("Ready.", &Value::Null, None, true, &mut |_, _| Ok(()))?;
    }
    for c in l.incoming().flatten() {
        let s = s.clone();
        std::thread::spawn(move || {
            if let Err(e) = talk(c, &s) {
                eprintln!("connection ended: {e:#}");
            }
        });
    }
    Ok(())
}
fn talk(c: TcpStream, s: &Speech) -> Result<()> {
    c.set_nodelay(true)?;
    let mut out = c.try_clone()?;
    let mut r = BufReader::new(c);
    let (mut heard, mut rate, mut language) = (vec![], 16000u32, String::new());
    let mut here = false;
    while let Some(e) = read(&mut r)? {
        match e.kind.as_str() {
            "describe" => write(&mut out, "info", s.info(), &[])?,
            "ping" => write(&mut out, "pong", json!({ "text": e.data["text"] }), &[])?,
            "transcribe" => {
                language = e.data["language"].as_str().unwrap_or("").to_owned();
                here = e.data["here"] == true;
                heard.clear();
            }
            "audio-start" => heard.clear(),
            "audio-chunk" => {
                rate = e.data["rate"].as_u64().unwrap_or(16000).clamp(8000, 192_000) as u32;
                if e.data["width"].as_u64().unwrap_or(2) != 2 {
                    bail!("only 16-bit sound is supported");
                }
                if heard.len() < LONGEST {
                    heard.extend(mono(&e.sound, e.data["channels"].as_u64().unwrap_or(1) as usize));
                }
            }
            "audio-stop" => {
                let t = std::time::Instant::now();
                let text = s.hear(rate, &heard, &language, here)?;
                // What was said stays out of the log.
                println!("recognised {:.1} s of speech in {:.2} s", heard.len() as f64 / rate as f64, t.elapsed().as_secs_f64());
                heard.clear();
                write(&mut out, "transcript", json!({ "text": text }), &[])?;
            }
            "synthesize" => {
                let text = e.data["text"].as_str().unwrap_or("").trim().to_owned();
                let form = |rate: u32| json!({ "rate": rate, "width": 2, "channels": 1 });
                let mut begun = false;
                if !text.is_empty() {
                    s.say(&text, &e.data["voice"], e.data["speed"].as_f64(), e.data["here"] == true, &mut |rate, pcm| {
                        if !begun {
                            write(&mut out, "audio-start", form(rate), &[])?;
                            begun = true;
                        }
                        pcm.chunks(4096).try_for_each(|c| write(&mut out, "audio-chunk", form(rate), &bytes(c)))
                    })?;
                }
                if !begun {
                    write(&mut out, "audio-start", form(22050), &[])?;
                }
                write(&mut out, "audio-stop", json!({}), &[])?;
            }
            // Requests of our own, from the dashboard.
            "nuvora-status" => {
                let mut w = s.own.lock().unwrap_or_else(|e| e.into_inner()).clone();
                w["words"] = s.places.lessons.taught(&s.wish.words);
                write(&mut out, "nuvora-status", json!({ "jobs": s.places.status(), "wake": w }), &[])?;
            }
            // Another NuvoraOS leaves its wake words to this one. Lasts until it hangs up.
            "nuvora-spot" => {
                if let Err(e) = crate::wake::guest(&s.places, e.data["words"].as_str().unwrap_or(""), &mut r, &mut out) {
                    write(&mut out, "error", json!({ "text": format!("{e:#}") }), &[])?;
                }
                return Ok(());
            }
            "nuvora-teach" | "nuvora-forget" => {
                let word = e.data["word"].as_str().unwrap_or("");
                let r = if !crate::wake::list(&s.wish.words).iter().any(|w| w == word) {
                    Err(anyhow::anyhow!("Save this wake word first."))
                } else if e.kind == "nuvora-teach" {
                    crate::wake::teach(&s.places, word)
                } else {
                    s.places.lessons.forget(word).map(|()| json!({}))
                };
                write(&mut out, &e.kind, r.unwrap_or_else(|e| json!({ "error": format!("{e:#}") })), &[])?;
            }
            _ => {}
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn events_survive_a_round_trip() {
        let mut b = vec![];
        write(&mut b, "audio-chunk", json!({ "rate": 16000 }), &[1, 2, 3]).unwrap();
        write(&mut b, "audio-stop", json!({}), &[]).unwrap();
        let mut r = b.as_slice();
        let e = read(&mut r).unwrap().unwrap();
        assert_eq!((e.kind.as_str(), &e.data["rate"], e.sound.as_slice()), ("audio-chunk", &json!(16000), &[1u8, 2, 3][..]));
        assert_eq!(read(&mut r).unwrap().unwrap().kind, "audio-stop");
        assert!(read(&mut r).unwrap().is_none());
    }
    #[test]
    fn letters_give_the_language_away() {
        assert_eq!(script("शाम 9:35 बजे"), Some("hi"));
        assert_eq!(script("12:05 বাজে"), Some("bn"));
        assert_eq!(script("It is 9:35"), None);
    }
    #[test]
    fn oversized_messages_are_refused() {
        assert!(read(&mut &b"{\"type\":\"x\",\"payload_length\":99999999999}\n"[..]).is_err());
    }
}
