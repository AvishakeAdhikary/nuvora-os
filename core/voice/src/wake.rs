//! Wake words of the owner's choice. A small model listens for them all the time and tells the satellite to listen.
//! It knows sounds, not spelling. So the voices of this server say a new word, and the sounds they make are what it
//! listens for, whatever the language. The owner can add the sounds of their own voice. Recordings are not kept.
use crate::Places;
use crate::sherpa::{Reader, Spotter};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MOST: usize = 8;
/// Fewer sounds than this are heard everywhere.
const LEAST: usize = 5;
/// How often the voices check what was learned, at most.
const ROUNDS: usize = 4;
/// How many times the owner can say each word for it.
const OWN: usize = 12;

/// Returns the sound of every voice that fits the letters of a word.
type Say<'a> = &'a (dyn Fn(&str) -> Vec<(u32, Vec<f32>)> + Sync);

/// The words of the settings, separated by commas.
pub fn list(words: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for w in words.split([',', '،', '、', '，']).map(|w| w.split_whitespace().collect::<Vec<_>>().join(" ")) {
        if !w.is_empty() && !v.iter().any(|x| x.to_lowercase() == w.to_lowercase()) {
            v.push(w);
        }
    }
    v
}
/// What is known about each word: the sounds of the voices and of the owner.
pub struct Lessons {
    file: PathBuf,
    /// Pronunciations of English words.
    book: PathBuf,
    all: Mutex<Value>,
    /// Counts changes, so that the listener starts again with the new sounds.
    pub changes: AtomicU64,
}
/// All sounds of a list. Each time the owner said a word is a list of its own.
fn sounds(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().flat_map(|x| x.as_array().map_or(std::slice::from_ref(x), Vec::as_slice)).filter_map(Value::as_str)
}
impl Lessons {
    pub fn load(file: PathBuf, wake: &Path) -> Lessons {
        let all = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        Lessons { file, book: wake.join("en.phone"), all: Mutex::new(all), changes: AtomicU64::new(0) }
    }
    fn change(&self, word: &str, part: &str, f: impl FnOnce(&mut Vec<Value>)) -> Result<()> {
        self.note(word, part, f)?;
        self.changes.fetch_add(1, Ordering::Release);
        Ok(())
    }
    /// Remember something that the listener does not need to know.
    fn note(&self, word: &str, part: &str, f: impl FnOnce(&mut Vec<Value>)) -> Result<()> {
        let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        let v = &mut all[word.to_lowercase()][part];
        if !v.is_array() {
            *v = json!([]);
        }
        f(v.as_array_mut().unwrap());
        let new = self.file.with_extension("new");
        std::fs::write(&new, all.to_string())?;
        Ok(std::fs::rename(new, &self.file)?)
    }
    fn get(&self, word: &str) -> Value {
        self.all.lock().unwrap_or_else(|e| e.into_inner())[word.to_lowercase()].clone()
    }
    /// How often the owner has said each word for us.
    pub fn taught(&self, words: &str) -> Value {
        json!(list(words).iter().map(|w| json!({ "word": w, "own": self.get(w)["own"].as_array().map_or(0, Vec::len) })).collect::<Vec<_>>())
    }
    /// Let the voices say a word that is new.
    fn learn(&self, word: &str, reader: &Reader, say: Say) -> Result<()> {
        if self.get(word)["voices"].is_array() {
            return Ok(());
        }
        let mut set: BTreeSet<String> = spelled(word, &std::fs::read_to_string(&self.book).unwrap_or_default()).into_iter().collect();
        for (rate, pcm) in say(word) {
            // Slower and faster, as people speak.
            set.extend([0.86, 1.0, 1.16].map(|f| reader.sounds((rate as f64 * f) as u32, &pcm)));
        }
        set.retain(|s| s.split(' ').count() >= LEAST);
        if set.is_empty() {
            bail!("“{word}” is too short to be told apart from other speech. Use two words, or a longer one.");
        }
        self.change(word, "voices", |v| *v = set.into_iter().map(Value::from).collect())
    }
    fn practised(&self, word: &str) -> bool {
        self.get(word)["practised"].is_array()
    }
    /// The voices sound a little different each time, and an unlucky first time would stay for good. So they
    /// say the word again, and whatever is not recognised is learned as well. Takes a while, but only once.
    fn practise(&self, word: &str, reader: &Reader, places: &Places, say: Say) -> Result<()> {
        let known = self.get(word);
        let mut set: BTreeSet<String> = sounds(&known["voices"]).map(str::to_owned).collect();
        let had = set.len();
        for _ in 0..ROUNDS {
            let ears = places.spotter(&lines(set.iter(), "", 0))?;
            let mut missed = 0;
            for (rate, pcm) in say(word) {
                if ears.find(rate, &pcm)?.is_empty() {
                    missed += 1;
                    // Only as it was said. Slower and faster copies raised the number of false alarms.
                    set.extend(Some(reader.sounds(rate, &pcm)).filter(|s| s.split(' ').count() >= LEAST));
                }
            }
            if missed == 0 {
                break;
            }
        }
        if set.len() > had {
            self.change(word, "voices", |v| *v = set.into_iter().map(Value::from).collect())?;
        }
        self.note(word, "practised", |_| ())
    }
    /// One line for each way to say a word. The first number pushes the model towards the word, the second is how sure it has to be.
    fn keywords(&self, words: &[String], level: &str) -> String {
        let mut seen = BTreeSet::new();
        let mut out = String::new();
        for (n, w) in words.iter().enumerate() {
            let k = self.get(w);
            out += &lines(sounds(&k["own"]).chain(sounds(&k["voices"])).filter(|s| seen.insert(s.to_string())), level, n);
        }
        out
    }
    pub fn forget(&self, word: &str) -> Result<()> {
        self.change(word, "own", Vec::clear)
    }
}
/// What the model reads: sounds, how much it leans towards them, how sure it has to be, and which word it is.
fn lines<S: std::fmt::Display>(sounds: impl Iterator<Item = S>, level: &str, n: usize) -> String {
    let (push, sure) = match level {
        "strict" => (1.0, 0.35),
        "easy" => (2.0, 0.15),
        _ => (1.25, 0.3),
    };
    sounds.map(|s| format!("{s} :{push} #{sure} @{n}\n")).collect()
}
/// How the book says a phrase of English words is spoken. Empty when it does not know them all.
fn spelled(phrase: &str, book: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    for w in phrase.to_uppercase().split_whitespace() {
        let ways: Vec<&str> = book.lines().filter_map(|l| l.split_once(' ')).filter(|(k, _)| k.split('(').next() == Some(w)).map(|(_, p)| p.trim()).collect();
        all = all.iter().flat_map(|a| ways.iter().map(move |p| format!("{a} {p}").trim().to_owned())).take(6).collect();
    }
    all
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
/// Which source is the microphone. Without one, the default would be the sound of our own speaker.
fn microphone() -> Option<String> {
    let o = Command::new("pactl").args(["get-default-source"]).output().ok()?;
    let usual = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    if o.status.success() && !usual.is_empty() && !usual.ends_with(".monitor") {
        return Some(usual);
    }
    let o = Command::new("pactl").args(["list", "short", "sources"]).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split('\t').nth(1)).find(|n| !n.ends_with(".monitor")).map(str::to_owned)
}
/// What the settings say about wake words.
pub struct Wish {
    pub words: String,
    pub level: String,
}
/// Runs for as long as the service. `state` tells the dashboard what is going on.
pub fn run(places: Arc<Places>, wish: &Wish, state: Arc<Mutex<Value>>, say: Say) {
    let set = |k: &str, v: Value| state.lock().unwrap_or_else(|e| e.into_inner())[k] = v;
    let words = list(&wish.words);
    if words.len() > MOST {
        return set("error", json!(format!("Use at most {MOST} wake words.")));
    }
    let mut wrong = vec![];
    match Reader::open(&places.lib, &places.wake) {
        Ok(r) => {
            for w in &words {
                if let Err(e) = places.lessons.learn(w, &r, say) {
                    wrong.push(format!("{e:#}"));
                }
            }
        }
        Err(e) => wrong.push(format!("{e:#}")),
    }
    set("error", if wrong.is_empty() { Value::Null } else { json!(wrong.join(" ")) });
    std::thread::scope(|t| {
        t.spawn(|| {
            // It listens already, and gets better meanwhile.
            for w in words.iter().filter(|w| !places.lessons.practised(w) && places.lessons.get(w)["voices"].is_array()) {
                set("practising", json!(w));
                let r = Reader::open(&places.lib, &places.wake).and_then(|r| places.lessons.practise(w, &r, &places, say));
                if let Err(e) = r {
                    eprintln!("practising a wake word: {e:#}");
                }
            }
            set("practising", Value::Null);
        });
        listen(&places, &words, &wish.level, wrong.is_empty(), &set);
    });
}
/// Where the wake words are listened for now.
enum Post {
    Here(Spotter),
    There(crate::away::Guard),
}
/// This long after another machine failed, it is tried again.
const AGAIN: Duration = Duration::from_secs(120);
fn listen(places: &Places, words: &[String], level: &str, fine: bool, set: &dyn Fn(&str, Value)) {
    let mut failed: Option<Instant> = None;
    loop {
        let version = places.lessons.changes.load(Ordering::Acquire);
        let fresh = || places.lessons.changes.load(Ordering::Acquire) == version;
        let Some(mic) = microphone() else {
            set("listening", json!(false));
            std::thread::sleep(Duration::from_secs(5));
            continue;
        };
        let keywords = places.lessons.keywords(words, level);
        let place = places.away.place("engine_wake");
        let mut post = None;
        if let Some(p) = place.as_ref().filter(|_| failed.is_none_or(|t| t.elapsed() > AGAIN)) {
            match places.away.spot(&keywords) {
                Ok(g) => {
                    failed = None;
                    places.rest("engine_wake");
                    post = Some(Post::There(g));
                }
                Err(e) if p.fallback => {
                    eprintln!("own wake words: this machine takes over: {e:#}");
                    failed = Some(Instant::now());
                }
                Err(e) => {
                    eprintln!("own wake words: {e:#}");
                    set("listening", json!(false));
                    std::thread::sleep(Duration::from_secs(15));
                    continue;
                }
            }
        }
        // With no replacement wanted, a machine that failed is asked again at once.
        if place.as_ref().is_some_and(|p| !p.fallback) && post.is_none() {
            failed = None;
            continue;
        }
        let post = match post {
            Some(p) => p,
            None => match places.spotter(&keywords) {
                Ok(e) => Post::Here(e),
                Err(e) => {
                    eprintln!("own wake words: {e:#}");
                    if fine {
                        set("error", json!(format!("{e:#}")));
                    }
                    return;
                }
            },
        };
        println!("listening for {} own wake words{}", words.len(), if matches!(post, Post::There(_)) { " on another machine" } else { "" });
        set("listening", json!(true));
        let heard = |n: &str| {
            let accepted = tell(&places.satellite);
            if let Err(e) = &accepted {
                eprintln!("own wake words: {e:#}");
            }
            let word = n.parse().ok().and_then(|n: usize| words.get(n)).cloned();
            set("last", json!({ "word": word, "at": now(), "accepted": accepted.unwrap_or(false) }));
        };
        let away = matches!(post, Post::There(_));
        // Every ten seconds: did the owner move this job, or is it time to try the other machine again?
        let moved = || match places.away.place("engine_wake") {
            None => away,
            Some(p) if away => place.as_ref().is_none_or(|old| old.to != p.to),
            Some(p) => !p.fallback || failed.is_none_or(|t| t.elapsed() > AGAIN),
        };
        if let Err(e) = follow(post, &mic, &fresh, &moved, heard) {
            eprintln!("own wake words: {e:#}");
            failed = away.then(Instant::now);
        }
        set("listening", json!(false));
        if fresh() {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}
struct Mic(Child);
impl Mic {
    fn open(name: &str) -> Result<Mic> {
        Ok(Mic(Command::new("parec").args(["--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=100", "--client-name=Wake words", "-d", name]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().context("the microphone could not be opened")?))
    }
    /// The next tenth of a second; nothing when the microphone is gone.
    fn next(&mut self) -> Option<Vec<f32>> {
        let mut b = [0u8; 3200];
        self.0.stdout.as_mut()?.read_exact(&mut b).ok()?;
        Some(b.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).collect())
    }
}
impl Drop for Mic {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn follow(post: Post, name: &str, fresh: &dyn Fn() -> bool, moved: &dyn Fn() -> bool, heard: impl Fn(&str)) -> Result<()> {
    let mut mic = Mic::open(name)?;
    let mut n = 0u32;
    let mut go = || {
        n += 1;
        fresh() && !(n % 100 == 0 && moved())
    };
    match post {
        Post::Here(e) => {
            let s = e.stream()?;
            while let Some(pcm) = mic.next().filter(|_| go()) {
                if let Some(w) = s.feed(&pcm) {
                    heard(&w);
                }
            }
        }
        Post::There(mut g) => {
            while let Some(pcm) = mic.next().filter(|_| go()) {
                if let Some(w) = g.feed(&pcm)? {
                    heard(&w);
                }
            }
        }
    }
    Ok(())
}
/// Listen for another NuvoraOS. Its words come as sounds, the way `lines` writes them.
pub fn guest(places: &Places, words: &str, r: &mut impl std::io::BufRead, w: &mut impl std::io::Write) -> Result<()> {
    let known = std::fs::read_to_string(places.wake.join("tokens.txt")).context("the wake word model is not installed")?;
    if !understood(words, &known) {
        bail!("those are no wake words for this model");
    }
    let ears = places.spotter(words)?;
    let s = ears.stream()?;
    crate::wyoming::write(w, "nuvora-ready", json!({}), &[])?;
    while let Some(e) = crate::wyoming::read(r)? {
        if e.kind != "audio-chunk" {
            continue;
        }
        for c in common::wav::mono(&e.sound, 1).chunks(1600) {
            if let Some(n) = s.feed(c) {
                crate::wyoming::write(w, "nuvora-heard", json!({ "n": n }), &[])?;
            }
        }
    }
    Ok(())
}
/// The library ends the whole program at a sound it does not know, so look first.
fn understood(words: &str, tokens: &str) -> bool {
    let known: BTreeSet<&str> = tokens.lines().filter_map(|l| l.split_whitespace().next()).collect();
    let number = |s: Option<&str>, mark: char, most: f32| s.and_then(|s| s.strip_prefix(mark)).and_then(|s| s.parse::<f32>().ok()).is_some_and(|n| (0.0..=most).contains(&n));
    let line = |l: &str| {
        let p: Vec<&str> = l.split(' ').collect();
        let Some(n) = p.len().checked_sub(3).filter(|n| (1..=60).contains(n)) else { return false };
        p[..n].iter().all(|t| known.contains(t)) && number(Some(p[n]), ':', 10.0) && number(Some(p[n + 1]), '#', 1.0) && number(Some(p[n + 2]), '@', MOST as f32)
    };
    !words.is_empty() && words.len() < 1 << 17 && words.lines().count() <= 2000 && words.lines().all(line)
}
/// The owner says a word once, into the microphone of this server. Only its sounds are kept.
pub fn teach(places: &Places, word: &str) -> Result<Value> {
    let name = microphone().context("There is no microphone. Plug one in, or connect one on the Sound page.")?;
    let r = Reader::open(&places.lib, &places.wake)?;
    let mut mic = Mic::open(&name)?;
    let (mut pcm, start) = (vec![], Instant::now());
    while pcm.len() < 16000 * 35 / 10 && start.elapsed() < Duration::from_secs(8) {
        pcm.extend(mic.next().context("The microphone stopped.")?);
    }
    drop(mic);
    let s = r.sounds(16000, &pcm);
    let n = s.split_whitespace().count();
    if n < LEAST {
        bail!("Nothing clear was heard. Speak up right after you press the button.");
    }
    if n > 40 {
        bail!("That was more than the wake word. Say only the word.");
    }
    places.lessons.change(word, "own", |v| {
        // Also a little slower and faster.
        v.push(json!([s, r.sounds(14900, &pcm), r.sounds(17200, &pcm)]));
        let extra = v.len().saturating_sub(OWN);
        v.drain(..extra);
    })?;
    Ok(json!({ "sounds": n }))
}
/// Ask the satellite to listen, as a button on it would. It says no while it is muted or busy.
fn tell(address: &str) -> Result<bool> {
    let to = address.parse().context("bad satellite address")?;
    let s = std::net::TcpStream::connect_timeout(&to, Duration::from_secs(2)).context("the speaker part does not answer")?;
    s.set_read_timeout(Some(Duration::from_millis(1500)))?;
    let (mut ws, _) = tungstenite::client(format!("ws://{address}/v2"), s).map_err(|e| anyhow::anyhow!("{e}"))?;
    ws.send(json!({ "command": "listening_start" }).to_string().into())?;
    let mut started = false;
    // It first reports how things are, then what the command changed.
    while let Ok(m) = ws.read() {
        if let tungstenite::Message::Text(t) = m {
            let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
            if v["event"] == "state" && v["data"]["state"] != "idle" {
                started = true;
                break;
            }
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
    Ok(started)
}

/// The model hears a word in the recording that comes with it.
pub fn check(places: &Places) -> Result<()> {
    let ears = Spotter::open(&places.lib, &places.wake, Some(&places.npu.join("wake")), "L AY1 T AH1 P :1.5 #0.25 @x\n")?;
    let (rate, pcm) = common::wav::read_wav(&std::fs::read(places.wake.join("test_wavs/en_0.wav"))?)?;
    if ears.find(rate, &pcm)?.is_empty() {
        bail!("the model did not hear the word in its test recording");
    }
    Ok(())
}
/// For tests: every word in some recordings.
pub fn spot(places: &Places, words: &str, level: &str, say: Say, files: &[&String]) -> Result<()> {
    let (words, r) = (list(words), Reader::open(&places.lib, &places.wake)?);
    for w in &words {
        places.lessons.learn(w, &r, say)?;
        if !places.lessons.practised(w) {
            places.lessons.practise(w, &r, places, say)?;
        }
    }
    let ears = places.spotter(&places.lessons.keywords(&words, level))?;
    for f in files {
        let (rate, pcm) = common::wav::read_wav(&std::fs::read(f)?)?;
        let heard: Vec<_> = ears.find(rate, &pcm)?.iter().filter_map(|n| words.get(n.parse::<usize>().ok()?).cloned()).collect();
        // What the model takes a short recording for, to see why a word was missed.
        let sounds = (pcm.len() < rate as usize * 10).then(|| r.sounds(rate, &pcm));
        println!("{}", json!({ "file": f, "heard": heard, "sounds": sounds, "runs": places.status() }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOOK: &str = "HEY HH EY1\nA AH0\nA(1) EY1\nCOMPUTER K AH0 M P\n";
    #[test]
    fn the_book_gives_every_way_to_say_it() {
        assert_eq!(spelled("a Computer", BOOK), ["AH0 K AH0 M P", "EY1 K AH0 M P"]);
        assert!(spelled("Hey Nuvora", BOOK).is_empty());
        assert!(spelled("नमस्ते", BOOK).is_empty());
    }
    #[test]
    fn words_from_others_are_checked() {
        let t = "<blk> 0\nAH0 1\nK 2\nHH 3\n";
        assert!(understood("K AH0 :1.25 #0.3 @0\nHH AH0 :1 #0.35 @1\n", t));
        for w in ["", "K ZZ :1 #0.3 @0", "K AH0", "K :x #0.3 @0", "K :1 #9 @0", "K  AH0 :1 #0.3 @0", ":1 #0.3 @0"] {
            assert!(!understood(w, t), "{w}");
        }
    }
    #[test]
    fn words_of_the_settings() {
        assert_eq!(list(" Hey  Nuvora, hey nuvora ,नमस्ते घर,, 你好，"), ["Hey Nuvora", "नमस्ते घर", "你好"]);
        assert!(list(" , ").is_empty());
    }
    #[test]
    fn own_sounds_come_first_and_can_be_forgotten() {
        let f = std::env::temp_dir().join(format!("lessons-{}", std::process::id()));
        let l = Lessons::load(f.clone(), Path::new("/none"));
        l.change("Hey", "voices", |v| v.push(json!("A B C D E"))).unwrap();
        l.change("hey", "own", |v| v.push(json!(["F G H I J", "F G H I K"]))).unwrap();
        let l = Lessons::load(f.clone(), Path::new("/none"));
        assert_eq!(l.keywords(&["HEY".into()], ""), "F G H I J :1.25 #0.3 @0\nF G H I K :1.25 #0.3 @0\nA B C D E :1.25 #0.3 @0\n");
        assert_eq!(l.taught("hey")[0]["own"], 1);
        l.forget("hey").unwrap();
        assert_eq!(l.keywords(&["hey".into()], "strict"), "A B C D E :1 #0.35 @0\n");
        std::fs::remove_file(f).unwrap();
    }
}
