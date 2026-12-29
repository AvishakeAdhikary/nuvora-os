//! Shows the state of the server on a small OLED. Runs without rights, apart from the one I2C bus it uses.
mod display;
mod pages;

use anyhow::{Context, Result};
use common::hw;
use common::proto::Panel;
use display::{Display, I2c};
use embedded_graphics::prelude::Point;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static END: AtomicBool = AtomicBool::new(false);
extern "C" fn end(_: libc::c_int) {
    END.store(true, Ordering::Relaxed);
}
fn settings() -> Panel {
    let f = common::run_dir().join("panel.json");
    std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn connect(s: &Panel) -> Result<Display<I2c>> {
    let controller = std::env::var("NUVORA_PANEL_BUS").context("no bus is set for this board")?;
    let mut why = None;
    // 0x3c on nearly all of them, 0x3d after moving a solder bridge.
    for a in [0x3c, 0x3d] {
        match I2c::open(&controller, a).and_then(|b| Display::start(b, &s.chip, s.flip)) {
            Ok(d) => return Ok(d),
            Err(e) => why = why.or(Some(e)),
        }
    }
    Err(why.unwrap()).context("no display answers; check its four wires")
}
/// The same picture for the dashboard, or the reason why there is none.
fn publish(dir: &Path, frame: Option<&display::Frame>, error: &str) {
    let hex: String = frame.map(|f| f.iter().map(|b| format!("{b:02x}")).collect()).unwrap_or_default();
    let tmp = dir.join(".frame");
    let v = serde_json::json!({ "frame": hex, "error": error });
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join("frame.json"));
    }
}
fn main() -> Result<()> {
    unsafe {
        libc::signal(libc::SIGTERM, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGINT, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    let dir = std::env::var_os("RUNTIME_DIRECTORY").map(PathBuf::from).unwrap_or_else(|| "/run/nuvora-panel".into());
    let started = Instant::now();
    let (mut display, mut said, mut tried) = (None, String::new(), None::<Instant>);
    let (mut times, mut cpu) = (hw::cpu_times(), 0.0);
    while !END.load(Ordering::Relaxed) {
        let s = settings();
        if display.is_none() && tried.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            tried = Some(Instant::now());
            match connect(&s) {
                Ok(d) => display = Some(d),
                Err(e) => {
                    let e = format!("{e:#}");
                    if e != said {
                        eprintln!("{e}");
                        said = e;
                    }
                }
            }
        }
        let secs = started.elapsed().as_secs();
        if secs % 2 == 0 {
            let now = hw::cpu_times();
            cpu = hw::cpu_percent(&times, &now).first().copied().unwrap_or(cpu);
            times = now;
        }
        let f = pages::look(cpu);
        let chosen: Vec<&str> = pages::PAGES.into_iter().filter(|p| s.pages.is_empty() || s.pages.iter().any(|x| x == p)).collect();
        let page = if f.code.is_some() { "setup" } else { chosen.get((secs / s.seconds.clamp(2, 120) as u64) as usize % chosen.len().max(1)).copied().unwrap_or("address") };
        let shift = Point::new((secs / 60 % 3) as i32, (secs / 180 % 2) as i32);
        let dark = f.code.is_none() && pages::night(s.night_from, s.night_to, f.clock.0);
        let frame = if dark { [0; 1024] } else { pages::draw(page, &f, shift) };
        if let Some(d) = &mut display {
            let r = d.brightness(s.brightness).and_then(|()| if dark { d.light(false) } else { d.show(&frame).and_then(|()| d.light(true)) });
            if let Err(e) = r {
                said = format!("the display stopped answering: {e:#}");
                eprintln!("{said}");
                display = None;
            } else {
                said.clear();
            }
        }
        publish(&dir, Some(&frame), &said);
        std::thread::sleep(Duration::from_millis(1000));
    }
    if let Some(d) = &mut display {
        d.light(false)?;
    }
    publish(&dir, None, "");
    Ok(())
}
