//! Speech work on another machine. The dashboard service knows where and holds the keys; this program only hands it
//! the sound and gets back text, speech or the number of a wake word.
use crate::sherpa::Sink;
use crate::wyoming::{Event, read, write};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::BufReader;
use std::net::TcpStream;
use std::time::Duration;

pub struct Away(Option<std::net::SocketAddr>);
/// The job runs elsewhere. `fallback`: this machine takes over when that fails.
pub struct Place {
    pub fallback: bool,
    pub to: String,
}
impl Away {
    /// Without an address everything runs here.
    pub fn new(address: Option<String>) -> Away {
        Away(address.and_then(|a| a.parse().ok()))
    }
    fn open(&self, seconds: u64) -> Result<(BufReader<TcpStream>, TcpStream)> {
        let c = TcpStream::connect_timeout(&self.0.context("no address")?, Duration::from_secs(2))?;
        c.set_nodelay(true)?;
        c.set_read_timeout(Some(Duration::from_secs(seconds)))?;
        c.set_write_timeout(Some(Duration::from_secs(20)))?;
        Ok((BufReader::new(c.try_clone()?), c))
    }
    pub fn place(&self, job: &str) -> Option<Place> {
        self.0?;
        let ask = || -> Result<Event> {
            // At boot the dashboard may still be starting; its socket is open before that.
            let (mut r, mut w) = self.open(20)?;
            write(&mut w, "nuvora-where", json!({ "job": job }), &[])?;
            read(&mut r)?.context("no answer")
        };
        match ask() {
            Ok(e) => (e.data["away"] == true).then(|| Place { fallback: e.data["fallback"] == true, to: e.data["to"].as_str().unwrap_or("").to_owned() }),
            Err(e) => {
                eprintln!("{job}: runs here, because the dashboard service does not answer: {e:#}");
                None
            }
        }
    }
    pub fn hear(&self, job: &str, rate: u32, pcm: &[f32], language: &str) -> Result<String> {
        let (mut r, mut w) = self.open(70)?;
        let form = json!({ "rate": rate, "width": 2, "channels": 1 });
        write(&mut w, "transcribe", json!({ "job": job, "language": language }), &[])?;
        for c in pcm.chunks(16_000) {
            write(&mut w, "audio-chunk", form.clone(), &common::wav::bytes(c))?;
        }
        write(&mut w, "audio-stop", json!({}), &[])?;
        let e = good(read(&mut r)?)?;
        Ok(e.data["text"].as_str().unwrap_or("").to_owned())
    }
    pub fn say(&self, text: &str, voice: &Value, speed: f32, out: Sink) -> Result<()> {
        let (mut r, mut w) = self.open(70)?;
        write(&mut w, "synthesize", json!({ "text": text, "voice": voice, "speed": speed }), &[])?;
        loop {
            let e = good(read(&mut r)?)?;
            match e.kind.as_str() {
                "audio-chunk" => out(e.data["rate"].as_u64().unwrap_or(22050) as u32, &common::wav::mono(&e.sound, 1))?,
                "audio-stop" => return Ok(()),
                _ => {}
            }
        }
    }
    /// Give it sound and get the numbers of the wake words in it.
    pub fn spot(&self, words: &str) -> Result<Guard> {
        let (r, mut w) = self.open(60)?;
        write(&mut w, "nuvora-spot", json!({ "words": words }), &[])?;
        let (tx, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut r = r;
            loop {
                let e = read(&mut r).and_then(good);
                let end = e.is_err();
                if tx.send(e).is_err() || end {
                    return;
                }
            }
        });
        let first = heard.recv().context("no answer")??;
        if first.kind != "nuvora-ready" {
            bail!("it did not get ready");
        }
        w.set_read_timeout(None)?;
        Ok(Guard { w, heard })
    }
}
fn good(e: Option<Event>) -> Result<Event> {
    let e = e.context("the connection ended")?;
    if e.kind == "error" { bail!("{}", e.data["text"].as_str().unwrap_or("it did not work")) } else { Ok(e) }
}
/// Another machine that listens for wake words.
pub struct Guard {
    w: TcpStream,
    heard: std::sync::mpsc::Receiver<Result<Event>>,
}
impl Guard {
    pub fn feed(&mut self, pcm: &[f32]) -> Result<Option<String>> {
        write(&mut self.w, "audio-chunk", json!({ "rate": 16000, "width": 2, "channels": 1 }), &common::wav::bytes(pcm))?;
        match self.heard.try_recv() {
            Ok(e) => Ok(e?.data["n"].as_str().map(str::to_owned)),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(_) => bail!("the connection ended"),
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        // Ends the reading thread as well.
        let _ = self.w.shutdown(std::net::Shutdown::Both);
    }
}
