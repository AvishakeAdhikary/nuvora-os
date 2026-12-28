//! The Wyoming protocol: one JSON line per event, followed by optional JSON data and raw sound.
use crate::Voice;
use crate::sherpa::{Ears, Kind, Mouth};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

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

/// Where the speech models are.
pub struct Models {
    pub lib: String,
    pub general: String,
    pub npu: bool,
    /// Holds a folder for each language that needs a model of its own.
    pub indic: std::path::PathBuf,
}
impl Models {
    /// The language whose model understands `language`; empty for the general one.
    fn key(&self, language: &str) -> String {
        crate::own_model(&self.indic, language).map(|_| language.split(['-', '_']).next().unwrap_or("").to_owned()).unwrap_or_default()
    }
    fn open(&self, key: &str, language: &str) -> Result<Ears> {
        let e = match crate::own_model(&self.indic, key) {
            Some(m) => Ears::open(&self.lib, &m, Kind::NemoCtc, false, "")?,
            None => Ears::open(&self.lib, &self.general, Kind::SenseVoice, self.npu, language)?,
        };
        println!("Speech recognition{} runs on the {}", if key.is_empty() { String::new() } else { format!(" for {key}") }, if e.engine() == "npu" { "NPU" } else { "processor" });
        Ok(e)
    }
}
pub struct Speech {
    models: Models,
    /// For the language of the settings, always loaded.
    ears: (String, Ears),
    /// For one more language, when somebody speaks it.
    other: Mutex<Option<(String, Ears)>>,
    language: String,
    voices: Vec<Voice>,
    /// The voice for requests that do not name one.
    usual: String,
    loaded: Mutex<Option<(String, Mouth)>>,
}
const RECOGNISED: [&str; 5] = ["en", "zh", "ja", "ko", "yue"];
impl Speech {
    pub fn new(models: Models, language: &str, voices: Vec<Voice>, usual: String) -> Result<Speech> {
        let key = models.key(language);
        let ears = (key.clone(), models.open(&key, language)?);
        Ok(Speech { models, ears, other: Mutex::new(None), language: language.to_owned(), voices, usual, loaded: Mutex::new(None) })
    }
    fn hear(&self, rate: u32, pcm: &[f32], language: &str) -> Result<String> {
        let key = self.models.key(if language.is_empty() { &self.language } else { language });
        if key == self.ears.0 {
            return self.ears.1.listen(rate, pcm);
        }
        let mut o = self.other.lock().unwrap_or_else(|e| e.into_inner());
        if o.as_ref().is_none_or(|(k, _)| *k != key) {
            // Drop the old one first: each needs a few hundred MB.
            *o = None;
            *o = Some((key.clone(), self.models.open(&key, "auto")?));
        }
        o.as_ref().unwrap().1.listen(rate, pcm)
    }
    fn info(&self) -> Value {
        let by = |n: &str, u: &str| json!({ "name": n, "url": u });
        let languages = |l: &str| json!([l.replace('_', "-"), l.split('_').next()]);
        let recognised: Vec<&str> = RECOGNISED.into_iter().chain(["hi", "bn"].into_iter().filter(|l| !self.models.key(l).is_empty())).collect();
        json!({
            "asr": [{ "name": "NuvoraOS", "description": format!("Speech recognition on the {}", self.ears.1.engine().to_uppercase()), "installed": true, "version": "1", "attribution": by("NuvoraOS", "https://github.com/k2-fsa/sherpa-onnx"),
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
    fn say(&self, text: &str, want: &Value) -> Result<(u32, Vec<f32>)> {
        let v = self.pick(text, want);
        let mut l = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if l.as_ref().is_none_or(|(n, _)| *n != v.name) {
            // One voice at a time: each needs about 100 MB.
            *l = None;
            *l = Some((v.name.clone(), Mouth::open(&self.models.lib, &v.dir)?));
        }
        l.as_ref().unwrap().1.say(text, v.speaker, 1.0)
    }
}

/// The language that a text's letters give away.
fn script(text: &str) -> Option<&'static str> {
    text.chars().find_map(|c| match c {
        '\u{0900}'..='\u{097f}' => Some("hi"),
        '\u{0980}'..='\u{09ff}' => Some("bn"),
        '\u{4e00}'..='\u{9fff}' => Some("zh"),
        _ => None,
    })
}

pub fn serve(addr: &str, s: Speech) -> Result<()> {
    let l = TcpListener::bind(addr)?;
    let s = Arc::new(s);
    // Load the usual voice now, so that the first answer is not slow.
    s.say("Ready.", &Value::Null)?;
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
    while let Some(e) = read(&mut r)? {
        match e.kind.as_str() {
            "describe" => write(&mut out, "info", s.info(), &[])?,
            "ping" => write(&mut out, "pong", json!({ "text": e.data["text"] }), &[])?,
            "transcribe" => {
                language = e.data["language"].as_str().unwrap_or("").to_owned();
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
                let text = s.hear(rate, &heard, &language)?;
                // What was said stays out of the log.
                println!("recognised {:.1} s of speech in {:.2} s", heard.len() as f64 / rate as f64, t.elapsed().as_secs_f64());
                heard.clear();
                write(&mut out, "transcript", json!({ "text": text }), &[])?;
            }
            "synthesize" => {
                let text = e.data["text"].as_str().unwrap_or("").trim().to_owned();
                let (rate, pcm) = if text.is_empty() { (22050, vec![]) } else { s.say(&text, &e.data["voice"])? };
                let form = json!({ "rate": rate, "width": 2, "channels": 1 });
                write(&mut out, "audio-start", form.clone(), &[])?;
                for c in pcm.chunks(4096) {
                    write(&mut out, "audio-chunk", form.clone(), &bytes(c))?;
                }
                write(&mut out, "audio-stop", json!({}), &[])?;
            }
            _ => {}
        }
    }
    Ok(())
}
fn mono(b: &[u8], channels: usize) -> Vec<f32> {
    let v: Vec<f32> = b.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).collect();
    if channels < 2 { v } else { v.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect() }
}
fn bytes(pcm: &[f32]) -> Vec<u8> {
    pcm.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect()
}
pub fn wav(rate: u32, pcm: &[f32]) -> Vec<u8> {
    let d = bytes(pcm);
    let mut o = b"RIFF".to_vec();
    o.extend((36 + d.len() as u32).to_le_bytes());
    o.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    o.extend(rate.to_le_bytes());
    o.extend((rate * 2).to_le_bytes());
    o.extend(b"\x02\0\x10\0data");
    o.extend((d.len() as u32).to_le_bytes());
    o.extend(d);
    o
}
pub fn read_wav(b: &[u8]) -> Result<(u32, Vec<f32>)> {
    if b.len() < 44 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        bail!("that is not a WAV file");
    }
    let int = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let (mut at, mut rate, mut channels) = (12, 0, 1);
    while at + 8 <= b.len() {
        let (n, body) = (int(at + 4) as usize, at + 8);
        match &b[at..at + 4] {
            b"fmt " if n >= 16 && body + 16 <= b.len() => (rate, channels) = (int(body + 4), b[body + 2] as usize),
            b"data" => return Ok((rate, mono(&b[body..(body + n).min(b.len())], channels))),
            _ => {}
        }
        at = body + n + n % 2;
    }
    bail!("the WAV file holds no sound")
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
    #[test]
    fn wav_files() {
        let (r, v) = read_wav(&wav(16000, &[0.0, 0.5, -0.5])).unwrap();
        assert_eq!((r, v.len()), (16000, 3));
        assert!((v[1] - 0.5).abs() < 0.001);
        assert!(read_wav(b"nope").is_err());
    }
}
