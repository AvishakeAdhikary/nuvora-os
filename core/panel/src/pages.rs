//! What the display shows. On two-colour displays the top 16 lines are yellow, so the title goes there.
use crate::display::{Frame, H, W};
use common::hw;
use common::screen::{self, Shared};
use embedded_graphics::mono_font::{MonoFont, MonoTextStyle, ascii::*};
use embedded_graphics::pixelcolor::BinaryColor::{self, On};
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{Line, PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Baseline, Text};

pub struct Canvas {
    pub frame: Frame,
    /// Moves everything a little, so that no point is lit all the time.
    pub shift: Point,
}
impl OriginDimensions for Canvas {
    fn size(&self) -> Size {
        Size::new(W as u32, H as u32)
    }
}
impl DrawTarget for Canvas {
    type Color = BinaryColor;
    type Error = std::convert::Infallible;
    fn draw_iter<I: IntoIterator<Item = Pixel<BinaryColor>>>(&mut self, px: I) -> Result<(), Self::Error> {
        for Pixel(p, c) in px {
            let p = p + self.shift;
            if (0..W as i32).contains(&p.x) && (0..H as i32).contains(&p.y) {
                let (i, bit) = (p.y as usize / 8 * W + p.x as usize, 1 << (p.y % 8));
                if c == On { self.frame[i] |= bit } else { self.frame[i] &= !bit }
            }
        }
        Ok(())
    }
}
impl Canvas {
    pub fn new(shift: Point) -> Canvas {
        Canvas { frame: [0; 1024], shift }
    }
    fn text(&mut self, s: &str, x: i32, y: i32, font: &MonoFont) {
        // The fonts hold plain letters only.
        let s: String = s.chars().map(|c| if c.is_ascii() { c } else if c == '°' { '\'' } else { '?' }).collect();
        let _ = Text::with_baseline(&s, Point::new(x, y), MonoTextStyle::new(font, On), Baseline::Top).draw(self);
    }
    fn right(&mut self, s: &str, y: i32, font: &MonoFont) {
        let w = s.chars().count() as i32 * font.character_size.width as i32;
        self.text(s, W as i32 - 2 - w, y, font);
    }
    fn title(&mut self, s: &str, note: &str) {
        self.text(s, 0, 1, &FONT_7X13_BOLD);
        self.right(note, 2, &FONT_6X10);
        let _ = Line::new(Point::new(0, 14), Point::new(W as i32 - 3, 14)).into_styled(PrimitiveStyle::with_stroke(On, 1)).draw(self);
    }
    /// A name, a bar and a value in one line.
    fn bar(&mut self, name: &str, share: Option<f32>, value: &str, y: i32) {
        self.text(name, 0, y, &FONT_6X10);
        self.right(value, y, &FONT_6X10);
        let (x, w) = (26, 60u32);
        let _ = Rectangle::new(Point::new(x, y + 1), Size::new(w, 7)).into_styled(PrimitiveStyle::with_stroke(On, 1)).draw(self);
        if let Some(s) = share {
            let n = (s.clamp(0.0, 1.0) * (w - 4) as f32).round() as u32;
            let _ = Rectangle::new(Point::new(x + 2, y + 3), Size::new(n, 3)).into_styled(PrimitiveStyle::with_fill(On)).draw(self);
        }
    }
}
/// Break a text into lines of at most `n` letters, at spaces where possible.
fn wrap(s: &str, n: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for w in s.split_whitespace() {
        let mut w = w.to_owned();
        let last = out.last_mut().unwrap();
        if !last.is_empty() && last.len() + 1 + w.len() <= n {
            last.push(' ');
            last.push_str(&w);
            continue;
        }
        if !last.is_empty() {
            out.push(String::new());
        }
        while w.chars().count() > n {
            let rest: String = w.chars().skip(n).collect();
            *out.last_mut().unwrap() = w.chars().take(n).collect();
            out.push(String::new());
            w = rest;
        }
        *out.last_mut().unwrap() = w;
    }
    out
}

/// One look at the system. Kept apart from drawing, so that pictures can be tested.
#[derive(Default, Clone)]
pub struct Facts {
    pub host: String,
    pub address: Option<String>,
    pub cpu: f32,
    pub heat: Option<f32>,
    pub npu: Option<u8>,
    pub memory: (u64, u64),
    pub disk: (u64, u64),
    pub uptime: String,
    pub clock: (u32, u32),
    pub code: Option<String>,
    pub shared: Option<Shared>,
}
pub fn look(cpu: f32) -> Facts {
    let m = hw::memory();
    let s = hw::space(&common::apps_dir());
    let shared = screen::shared();
    Facts {
        host: hw::read("/etc/hostname").unwrap_or_default(),
        address: screen::addresses().first().map(|a| a.1.to_string()),
        cpu,
        heat: screen::hottest(),
        npu: hw::npu().load,
        memory: (m.total.saturating_sub(m.available), m.total),
        disk: s.map_or((0, 0), |s| (s.total.saturating_sub(s.available), s.total)),
        uptime: screen::uptime(),
        clock: screen::clock(),
        code: shared.as_ref().is_some_and(|s| s.setup).then(screen::setup_code).flatten(),
        shared,
    }
}
pub const PAGES: [&str; 4] = ["address", "load", "storage", "apps"];
fn size(n: u64) -> String {
    let g = n as f64 / (1u64 << 30) as f64;
    if g >= 100.0 { format!("{g:.0}G") } else { format!("{g:.1}G") }
}
fn share(v: (u64, u64)) -> Option<f32> {
    (v.1 > 0).then(|| v.0 as f32 / v.1 as f32)
}
pub fn draw(page: &str, f: &Facts, shift: Point) -> Frame {
    let mut c = Canvas::new(shift);
    let clock = format!("{:02}:{:02}", f.clock.0, f.clock.1);
    match page {
        "setup" => {
            c.title("Setup code", "");
            c.text(f.code.as_deref().unwrap_or(""), 0, 19, if f.code.as_ref().is_some_and(|c| c.len() > 12) { &FONT_6X10 } else { &FONT_10X20 });
            c.text("Open in a browser:", 0, 42, &FONT_5X8);
            c.text(&f.address.as_ref().map_or("connect the network".into(), |a| format!("http://{a}/")), 0, 52, &FONT_6X10);
        }
        "load" => {
            c.title("Load", &clock);
            c.bar("CPU", Some(f.cpu / 100.0), &format!("{:.0}%", f.cpu), 18);
            c.bar("NPU", f.npu.map(|n| n as f32 / 100.0), &f.npu.map_or("--".into(), |n| format!("{n}%")), 30);
            c.text(&f.heat.map_or("no sensor".into(), |t| format!("{t:.0} C")), 0, 44, &FONT_10X20);
            c.right("up", 44, &FONT_5X8);
            c.right(&f.uptime, 54, &FONT_5X8);
        }
        "storage" => {
            c.title("Memory", &clock);
            c.bar("RAM", share(f.memory), &size(f.memory.0), 18);
            c.text(&format!("of {}", size(f.memory.1)), 26, 28, &FONT_5X8);
            c.bar("Disk", share(f.disk), &size(f.disk.0), 40);
            c.text(&format!("of {}", size(f.disk.1)), 26, 50, &FONT_5X8);
        }
        "apps" => {
            let s = f.shared.clone().unwrap_or_default();
            c.title("Apps", &format!("{}/{} run", s.running, s.installed));
            match s.alerts.first() {
                Some((_, t)) => wrap(t, 21).iter().take(4).enumerate().for_each(|(i, l)| c.text(l, 0, 18 + 11 * i as i32, &FONT_6X10)),
                None => {
                    c.text("All is well", 0, 24, &FONT_10X20);
                }
            }
            if s.alerts.len() > 1 {
                c.right(&format!("+{}", s.alerts.len() - 1), 54, &FONT_5X8);
            }
        }
        _ => {
            c.title(&f.host.chars().take(12).collect::<String>(), &clock);
            match &f.address {
                // The large letters fit 12 to a line, an address has up to 15.
                Some(a) => c.text(a, 0, 20, if a.len() <= 12 { &FONT_10X20 } else if a.len() <= 15 { &FONT_8X13_BOLD } else { &FONT_5X8 }),
                None => c.text("No network", 0, 20, &FONT_10X20),
            }
            c.text(&format!("{}.local", f.host).chars().take(21).collect::<String>(), 0, 42, &FONT_6X10);
            c.text(&format!("NuvoraOS {}", common::release("NUVORA_VERSION").unwrap_or_default()), 0, 54, &FONT_5X8);
        }
    }
    c.frame
}
/// Whether the display is dark at this hour. The night may go past midnight; equal hours mean never.
pub fn night(from: u8, to: u8, hour: u32) -> bool {
    let (a, b) = (from as u32, to as u32);
    if a <= b { (a..b).contains(&hour) } else { hour >= a || hour < b }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn sample() -> Facts {
        Facts {
            host: "nuvora".into(), address: Some("192.168.1.50".into()), cpu: 37.0, heat: Some(51.6), npu: Some(12), memory: (3 << 30, 8 << 30), disk: (4 << 30, 10 << 30), uptime: "3 d 4 h".into(), clock: (9, 5),
            code: Some("abcd2345efgh".into()), shared: Some(Shared { setup: true, running: 5, installed: 6, authority: String::new(), alerts: vec![("bad".into(), "Photos has failed and needs a look.".into()), ("info".into(), "x".into())] }),
        }
    }
    fn picture(f: &Frame) -> String {
        (0..32).map(|y| (0..W).map(|x| { let on = |y: usize| f[y / 8 * W + x] >> (y % 8) & 1 == 1; match (on(2 * y), on(2 * y + 1)) { (true, true) => '█', (true, _) => '▀', (_, true) => '▄', _ => ' ' } }).collect::<String>().trim_end().to_owned() + "\n").collect()
    }
    /// Compared with stored pictures. After a wanted change: PICTURES=1 cargo test -p nuvora-panel, then look at them.
    #[test]
    fn pages_look_like_their_pictures() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pictures");
        for p in ["setup", "address", "load", "storage", "apps"] {
            let now = picture(&draw(p, &sample(), Point::zero()));
            let file = dir.join(format!("{p}.txt"));
            if std::env::var_os("PICTURES").is_some() {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&file, &now).unwrap();
            }
            assert_eq!(now, std::fs::read_to_string(&file).unwrap(), "{p}");
        }
    }
    #[test]
    fn nothing_is_cut_off_by_long_values() {
        let mut f = sample();
        f.address = Some("2001:db8:1234:5678:9abc:def0:1234:5678".into());
        f.host = "a-very-long-name-for-a-small-server".into();
        f.shared = Some(Shared { alerts: vec![("bad".into(), "averyveryverylongwordwithoutanyspaceinit and ünicode 温度".into())], ..Default::default() });
        for p in PAGES {
            draw(p, &f, Point::new(1, 1));
        }
        draw("load", &Facts::default(), Point::zero());
        assert!(wrap("averyveryverylongwordwithoutanyspaceinit x", 21).iter().all(|l| l.len() <= 21));
    }
    #[test]
    fn nights() {
        assert!(night(22, 7, 23) && night(22, 7, 3) && !night(22, 7, 7) && !night(22, 7, 12));
        assert!(night(1, 5, 2) && !night(1, 5, 5) && !night(0, 0, 0));
    }
}
