//! The start screen on HDMI: the logo draws itself while the system starts. It writes to the framebuffer, so it
//! needs no graphics stack, and gives the screen back to the text console when it ends, however it ends.
//! The shapes are read from the logo file. scripts/logo.mjs only uses M, L, H, V, C and Z.
use anyhow::{Context, Result, bail};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const LOGO: &str = include_str!("../../../branding/logo-dark.svg");
const GROUND: [f32; 3] = [10.0, 7.0, 7.0];
type P = (f32, f32);
struct Shape {
    lines: Vec<Vec<P>>,
    /// 0 for a filled shape.
    stroke: f32,
    color: [f32; 3],
}
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[at..].split('"').next()
}
fn color(s: &str) -> Option<[f32; 3]> {
    let v = u32::from_str_radix(s.strip_prefix('#')?, 16).ok()?;
    Some([(v >> 16) as f32, (v >> 8 & 255) as f32, (v & 255) as f32])
}
fn path(d: &str) -> Vec<Vec<P>> {
    let (mut out, mut at, mut cmd): (Vec<Vec<P>>, P, char) = (vec![], (0.0, 0.0), 'M');
    let mut rest = d;
    loop {
        rest = rest.trim_start_matches([' ', ',']);
        let Some(c) = rest.chars().next() else { return out };
        if c.is_ascii_alphabetic() {
            cmd = c;
            rest = &rest[1..];
            if c == 'Z' {
                if let Some(l) = out.last_mut() {
                    l.push(l[0]);
                }
            }
            continue;
        }
        let mut num = || {
            rest = rest.trim_start_matches([' ', ',']);
            let n = rest.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *i == 0 && *c == '-')).map_or(rest.len(), |(i, _)| i).max(1);
            let v = rest[..n].parse::<f32>().unwrap_or(0.0);
            rest = &rest[n..];
            v
        };
        match cmd {
            'M' => {
                at = (num(), num());
                out.push(vec![at]);
                continue;
            }
            'L' => at = (num(), num()),
            'H' => at.0 = num(),
            'V' => at.1 = num(),
            _ => {
                let (a, b, c, e) = (at, (num(), num()), (num(), num()), (num(), num()));
                for i in 1..12 {
                    let (t, u) = (i as f32 / 12.0, 1.0 - i as f32 / 12.0);
                    let mix = |a: f32, b: f32, c: f32, e: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * e;
                    if let Some(l) = out.last_mut() {
                        l.push((mix(a.0, b.0, c.0, e.0), mix(a.1, b.1, c.1, e.1)));
                    }
                }
                at = e;
            }
        }
        if let Some(l) = out.last_mut() {
            l.push(at);
        }
    }
}
fn shapes() -> Vec<Shape> {
    LOGO.split("<path").skip(1).filter_map(|t| {
        let t = t.split('>').next()?;
        Some(match attr(t, "stroke-width") {
            Some(w) => Shape { lines: path(attr(t, "d")?), stroke: w.parse().ok()?, color: color(attr(t, "stroke")?)? },
            None => Shape { lines: path(attr(t, "d")?), stroke: 0.0, color: color(attr(t, "fill")?)? },
        })
    }).collect()
}
/// The first part of a line, for drawing it bit by bit.
fn part(l: &[P], share: f32) -> Vec<P> {
    let len = |a: P, b: P| (b.0 - a.0).hypot(b.1 - a.1);
    let mut left = l.windows(2).map(|w| len(w[0], w[1])).sum::<f32>() * share.clamp(0.0, 1.0);
    let mut out = vec![l[0]];
    for w in l.windows(2) {
        let n = len(w[0], w[1]);
        if left < n {
            let k = left / n;
            out.push((w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k));
            break;
        }
        left -= n;
        out.push(w[1]);
    }
    out
}

/// A part of the screen, in the middle.
struct Canvas {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
}
impl Canvas {
    fn blend(&mut self, x: usize, y: usize, c: [f32; 3], a: f32) {
        let p = &mut self.px[y * self.w + x];
        for i in 0..3 {
            p[i] += (c[i] - p[i]) * a;
        }
    }
    fn area(&self, pts: impl Iterator<Item = P>, pad: f32) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (mut a, mut b) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for p in pts {
            a = (a.0.min(p.0), a.1.min(p.1));
            b = (b.0.max(p.0), b.1.max(p.1));
        }
        let c = |v: f32, max: usize| (v.max(0.0) as usize).min(max);
        (c(a.0 - pad, self.w)..c(b.0 + pad + 1.0, self.w), c(a.1 - pad, self.h)..c(b.1 + pad + 1.0, self.h))
    }
    fn stroke(&mut self, lines: &[Vec<P>], width: f32, c: [f32; 3], alpha: f32) {
        // Line by line, so that each only visits the pixels around it. The strongest coverage wins, so joints stay smooth.
        let (xs, ys) = self.area(lines.iter().flatten().copied(), width);
        let (w, half) = (xs.len(), width / 2.0);
        let mut cover = vec![0f32; w * ys.len()];
        for s in lines.iter().flat_map(|l| l.windows(2)) {
            let (a, b) = (s[0], s[1]);
            let d = (b.0 - a.0, b.1 - a.1);
            let n = (d.0 * d.0 + d.1 * d.1).max(1e-6);
            let (sx, sy) = self.area([a, b].into_iter(), half + 1.0);
            for y in sy {
                for x in sx.clone() {
                    let p = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                    let t = ((p.0 * d.0 + p.1 * d.1) / n).clamp(0.0, 1.0);
                    let v = (half + 0.5 - (p.0 - d.0 * t).hypot(p.1 - d.1 * t)).clamp(0.0, 1.0);
                    let o = &mut cover[(y - ys.start) * w + x - xs.start];
                    *o = o.max(v);
                }
            }
        }
        for (i, v) in cover.iter().enumerate().filter(|(_, v)| **v > 0.0) {
            self.blend(xs.start + i % w, ys.start + i / w, c, v * alpha);
        }
    }
    fn fill(&mut self, l: &[P], c: [f32; 3], alpha: f32) {
        let (xs, ys) = self.area(l.iter().copied(), 1.0);
        for y in ys {
            for x in xs.clone() {
                let mut hit = 0;
                for s in 0..16 {
                    let p = (x as f32 + (s % 4) as f32 / 4.0 + 0.125, y as f32 + (s / 4) as f32 / 4.0 + 0.125);
                    let inside = l.windows(2).filter(|w| (w[0].1 > p.1) != (w[1].1 > p.1) && p.0 < (w[1].0 - w[0].0) * (p.1 - w[0].1) / (w[1].1 - w[0].1) + w[0].0).count() % 2 == 1;
                    hit += inside as u32;
                }
                if hit > 0 {
                    self.blend(x, y, c, hit as f32 / 16.0 * alpha);
                }
            }
        }
    }
}
/// The picture `t` seconds after the start, for a screen of this size. `gone` fades it out, 0 to 1.
fn frame(shapes: &[Shape], width: usize, height: usize, t: f32, gone: f32) -> Canvas {
    let short = width.min(height) as f32;
    // The mark is 64 units, the letters 250. The mark sits above them.
    let (big, small) = (short * 0.2 / 64.0, short * 0.42 / 250.0);
    let (w, h) = ((short * 0.6) as usize, (short * 0.42) as usize);
    let mut c = Canvas { x: (width - w) / 2, y: (height - h) / 2, w, h, px: vec![GROUND; w * h] };
    let mid = w as f32 / 2.0;
    let place = |p: &P| (mid + (p.0 - 37.0) * big, h as f32 * 0.09 + p.1 * big);
    let ease = |v: f32| { let v = v.clamp(0.0, 1.0); v * v * (3.0 - 2.0 * v) };
    let show = 1.0 - gone;
    let letters = shapes[2..].iter().flat_map(|s| s.lines.iter().flatten()).fold((f32::MAX, f32::MIN), |m, p| (m.0.min(p.0), m.1.max(p.0)));
    let word = |p: &P| (mid + (p.0 - (letters.0 + letters.1) / 2.0) * small, h as f32 * 0.70 + p.1 * small);
    // One stroke, then the star with a ring, then the name.
    if t > 0.05 {
        let l: Vec<Vec<P>> = shapes[0].lines.iter().map(|l| part(l, ease((t - 0.05) / 0.9)).iter().map(place).collect()).collect();
        c.stroke(&l, shapes[0].stroke * big, shapes[0].color, show);
    }
    let s = (t - 0.8) / 0.45;
    if s > 0.0 {
        // A little too large at first, then calm. Later it breathes, which shows that the system is alive.
        let pop = if s < 1.0 { let u = s - 1.0; 1.0 + u * u * (2.7 * u + 1.7) } else { 1.0 };
        let breath = if t > 1.8 { 0.5 - 0.5 * ((t - 1.8) * 2.8).cos() } else { 0.0 };
        let (k, turn) = (pop * (1.0 - 0.16 * breath), (1.0 - ease(s)) * -2.0);
        let (sin, cos) = turn.sin_cos();
        let star: Vec<P> = shapes[1].lines[0].iter().map(|p| { let (x, y) = ((p.0 - 50.0) * k, (p.1 - 12.0) * k); place(&(50.0 + x * cos - y * sin, 12.0 + x * sin + y * cos)) }).collect();
        c.fill(&star, shapes[1].color, show * (1.0 - 0.25 * breath));
        let r = (t - 0.95) / 0.7;
        if (0.0..1.0).contains(&r) {
            let ring: Vec<P> = (0..=48).map(|i| { let a = i as f32 / 48.0 * std::f32::consts::TAU; let q = 4.0 + 17.0 * r; place(&(50.0 + a.cos() * q, 12.0 + a.sin() * q)) }).collect();
            c.stroke(&[ring], 1.2 * big, shapes[1].color, show * (1.0 - r) * 0.8);
        }
    }
    let a = ease((t - 1.2) / 0.6) * show;
    if a > 0.0 {
        for s in &shapes[2..] {
            let l: Vec<Vec<P>> = s.lines.iter().map(|l| l.iter().map(word).collect()).collect();
            c.stroke(&l, s.stroke * small, s.color, a);
        }
    }
    c
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Bits {
    offset: u32,
    length: u32,
    right: u32,
}
/// `struct fb_var_screeninfo`, 160 bytes.
#[repr(C)]
#[derive(Default)]
struct Mode {
    xres: u32,
    yres: u32,
    virt: [u32; 2],
    xoffset: u32,
    yoffset: u32,
    bpp: u32,
    gray: u32,
    red: Bits,
    green: Bits,
    blue: Bits,
    transp: Bits,
    rest: [u32; 20],
}
/// `struct fb_fix_screeninfo` as far as the length of a line, with room for the rest.
#[repr(C)]
struct Fixed {
    id: [u8; 16],
    start: libc::c_ulong,
    len: u32,
    kind: [u32; 3],
    steps: [u16; 3],
    line: u32,
    rest: [u64; 8],
}
struct Screen {
    file: File,
    mode: Mode,
    line: usize,
}
impl Screen {
    fn open(path: &str) -> Result<Screen> {
        let file = OpenOptions::new().read(true).write(true).open(path).with_context(|| format!("no screen at {path}"))?;
        let (mut mode, mut fixed): (Mode, Fixed) = (Mode::default(), unsafe { std::mem::zeroed() });
        let r = unsafe { (libc::ioctl(file.as_raw_fd(), 0x4600, &mut mode), libc::ioctl(file.as_raw_fd(), 0x4602, &mut fixed)) };
        if r != (0, 0) || !matches!(mode.bpp, 16 | 32) || mode.xres.min(mode.yres) < 200 {
            bail!("this screen cannot be used");
        }
        Ok(Screen { file, mode, line: fixed.line as usize })
    }
    fn show(&self, c: &Canvas) -> Result<()> {
        let bytes = self.mode.bpp as usize / 8;
        let mut row = vec![0u8; c.w * bytes];
        for y in 0..c.h {
            for (p, o) in c.px[y * c.w..][..c.w].iter().zip(row.chunks_exact_mut(bytes)) {
                let v = [(p[0], self.mode.red), (p[1], self.mode.green), (p[2], self.mode.blue)].into_iter().fold(0u32, |v, (x, b)| v | ((x.clamp(0.0, 255.0) as u32) >> (8 - b.length.min(8))) << b.offset);
                o.copy_from_slice(&v.to_le_bytes()[..bytes]);
            }
            self.file.write_all_at(&row, ((c.y + y + self.mode.yoffset as usize) * self.line + (c.x + self.mode.xoffset as usize) * bytes) as u64)?;
        }
        Ok(())
    }
    fn clear(&self) -> Result<()> {
        let (w, h) = (self.mode.xres as usize, self.mode.yres as usize);
        for y in (0..h).step_by(64) {
            let r = 64.min(h - y);
            self.show(&Canvas { x: 0, y, w, h: r, px: vec![GROUND; w * r] })?;
        }
        Ok(())
    }
}
/// Text or graphics on the first console. In graphics mode the kernel does not draw letters over the picture.
pub fn console(graphics: bool) -> Result<()> {
    let f = OpenOptions::new().read(true).write(true).open("/dev/tty1")?;
    if unsafe { libc::ioctl(f.as_raw_fd(), 0x4B3A, graphics as libc::c_int) } != 0 {
        bail!("the console refused: {}", std::io::Error::last_os_error());
    }
    Ok(())
}
static END: AtomicBool = AtomicBool::new(false);
extern "C" fn end(_: libc::c_int) {
    END.store(true, Ordering::Relaxed);
}
/// Until somebody ends it, but never for more than two minutes: then the text on the console matters more.
pub fn run() -> Result<()> {
    unsafe {
        libc::signal(libc::SIGTERM, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGINT, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    let screen = Screen::open("/dev/fb0")?;
    console(true)?;
    let r = play(&screen);
    console(false)?;
    r
}
fn play(screen: &Screen) -> Result<()> {
    screen.clear()?;
    let (shapes, start) = (shapes(), Instant::now());
    let mut over: Option<Instant> = None;
    loop {
        let t = start.elapsed().as_secs_f32();
        // Even on a fast start the logo is finished before it leaves.
        if over.is_none() && (END.load(Ordering::Relaxed) && t > 2.0 || t > 120.0) {
            over = Some(Instant::now());
        }
        let gone = over.map_or(0.0, |o| o.elapsed().as_secs_f32() / 0.3);
        if gone >= 1.0 {
            return screen.clear();
        }
        let began = Instant::now();
        screen.show(&frame(&shapes, screen.mode.xres as usize, screen.mode.yres as usize, t, gone))?;
        // 30 pictures a second at first. The breathing star needs only 12, which leaves the processor to the start.
        let pace = Duration::from_millis(if t < 2.0 || gone > 0.0 { 33 } else { 83 });
        std::thread::sleep(pace.saturating_sub(began.elapsed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_logo_file_has_the_expected_shapes() {
        let s = shapes();
        assert_eq!(s.len(), 4, "the stroke, the star, the name and OS");
        assert!(s[0].stroke > 0.0 && s[1].stroke == 0.0 && s[2].stroke > 0.0);
        assert_eq!(s[0].lines[0], [(14.0, 53.0), (14.0, 13.0), (50.0, 53.0), (50.0, 32.0)]);
        assert_eq!((size_of::<Mode>(), std::mem::offset_of!(Fixed, line)), (160, 48));
    }
    #[test]
    fn the_picture_grows_and_fades() {
        let s = shapes();
        for (w, h) in [(1920, 1080), (800, 480), (480, 1920), (3840, 2160)] {
            let lit = |t, g| frame(&s, w, h, t, g).px.iter().filter(|p| p[0] > 60.0).count();
            assert_eq!(lit(0.0, 0.0), 0);
            assert!(lit(0.5, 0.0) < lit(0.9, 0.0) && lit(0.9, 0.0) < lit(1.75, 0.0));
            assert_eq!(lit(3.0, 1.0), 0);
        }
        // Pictures to look at: SPLASH=folder cargo test
        if let Ok(dir) = std::env::var("SPLASH") {
            for (i, t) in [0.3, 0.6, 1.0, 1.25, 1.5, 3.0].into_iter().enumerate() {
                let c = frame(&s, 1280, 720, t, 0.0);
                let mut img = image::RgbImage::from_pixel(1280, 720, image::Rgb([10, 7, 7]));
                for (i, p) in c.px.iter().enumerate() {
                    img.put_pixel((c.x + i % c.w) as u32, (c.y + i / c.w) as u32, image::Rgb(p.map(|v| v as u8)));
                }
                img.save(format!("{dir}/{i}.png")).unwrap();
            }
        }
    }
}
