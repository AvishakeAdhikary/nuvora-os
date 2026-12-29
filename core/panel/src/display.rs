//! SSD1306 and SH1106 displays with 128 by 64 points over I2C.
use anyhow::{Context, Result, bail};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;

pub const W: usize = 128;
pub const H: usize = 64;
/// One bit per point: 8 bands of 128 bytes, the lowest bit on top. This is the display's own order.
pub type Frame = [u8; W * H / 8];

/// The transport, so that a test can stand in for the display.
pub trait Bus {
    fn send(&mut self, bytes: &[u8]) -> Result<()>;
    /// The status byte, when the display can be read.
    fn status(&mut self) -> Option<u8>;
}
pub struct I2c(File);
impl I2c {
    /// The bus behind pins 3 and 5 and nothing else: other buses carry the power chip and the HDMI screen.
    pub fn open(controller: &str, address: u8) -> Result<I2c> {
        let n = bus(controller).context("the I2C bus on pins 3 and 5 is not switched on")?;
        let f = OpenOptions::new().read(true).write(true).open(format!("/dev/i2c-{n}")).with_context(|| format!("cannot open /dev/i2c-{n}"))?;
        const I2C_SLAVE: libc::c_ulong = 0x0703;
        if unsafe { libc::ioctl(f.as_raw_fd(), I2C_SLAVE as _, address as libc::c_long) } != 0 {
            bail!("address {address:#x} is used by another driver");
        }
        Ok(I2c(f))
    }
}
/// Number of the bus whose controller has this name in the device tree, such as `fe5c0000`.
pub fn bus(controller: &str) -> Option<u32> {
    common::hw::list("/sys/bus/i2c/devices").into_iter().filter_map(|d| d.strip_prefix("i2c-")?.parse().ok()).find(|n: &u32| {
        std::fs::canonicalize(format!("/sys/bus/i2c/devices/i2c-{n}/of_node")).is_ok_and(|p| p.file_name().is_some_and(|f| f.to_string_lossy() == format!("i2c@{controller}")))
    })
}
impl Bus for I2c {
    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        Ok(self.0.write_all(bytes)?)
    }
    fn status(&mut self) -> Option<u8> {
        let mut b = [0];
        self.0.read_exact(&mut b).ok()?;
        Some(b[0])
    }
}

pub struct Display<B: Bus> {
    bus: B,
    /// The SH1106 has memory for 132 columns and shows the middle ones.
    shift: u8,
    shown: Option<Frame>,
    level: Option<u8>,
    lit: bool,
}
impl<B: Bus> Display<B> {
    /// `chip` is `ssd1306`, `sh1106`, or anything else to find out.
    pub fn start(mut bus: B, chip: &str, flip: bool) -> Result<Display<B>> {
        let wide = match chip {
            "sh1106" => true,
            "ssd1306" => false,
            // The lower half of the status byte differs between the two chips.
            _ => bus.status().is_some_and(|s| s & 0x0f == 0x08),
        };
        let (map, scan) = if flip { (0xa0, 0xc0) } else { (0xa1, 0xc8) };
        let set = [
            0xae, // off while it is set up
            0xd5, 0x80, 0xa8, 0x3f, 0xd3, 0x00, 0x40, // clock, 64 lines, no shift
            0x8d, 0x14, // charge pump of the SSD1306
            0xad, 0x8b, // and of the SH1106
            0x20, 0x02, // page by page: the only way both chips know
            map, scan, 0xda, 0x12, 0xd9, 0xf1, 0xdb, 0x40, 0xa4, 0xa6,
        ];
        // The SSD1306 would take the SH1106's pump command for something else.
        let set: Vec<u8> = if wide { set.iter().copied().filter(|b| !matches!(b, 0x8d | 0x14)).collect() } else { set.iter().copied().filter(|b| !matches!(b, 0xad | 0x8b)).collect() };
        bus.send(&[&[0], &set[..]].concat())?;
        let mut d = Display { bus, shift: if wide { 2 } else { 0 }, shown: None, level: None, lit: false };
        d.show(&[0; W * H / 8])?;
        Ok(d)
    }
    /// Sends only the bands that changed: the bus carries about ten full pictures a second.
    pub fn show(&mut self, f: &Frame) -> Result<()> {
        for (i, band) in f.chunks(W).enumerate() {
            if self.shown.as_ref().is_some_and(|s| s[i * W..][..W] == *band) {
                continue;
            }
            self.bus.send(&[0, 0xb0 | i as u8, self.shift & 15, 0x10 | self.shift >> 4])?;
            for part in band.chunks(32) {
                self.bus.send(&[&[0x40], part].concat())?;
            }
        }
        self.shown = Some(*f);
        if !self.lit {
            self.light(true)?;
        }
        Ok(())
    }
    pub fn brightness(&mut self, percent: u8) -> Result<()> {
        let v = (percent.min(100) as u32 * 255 / 100) as u8;
        if self.level != Some(v) {
            self.bus.send(&[0, 0x81, v])?;
            self.level = Some(v);
        }
        Ok(())
    }
    pub fn light(&mut self, on: bool) -> Result<()> {
        if self.lit != on {
            self.bus.send(&[0, if on { 0xaf } else { 0xae }])?;
            self.lit = on;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Behaves like the chips: takes commands and data, and keeps a picture.
    struct Fake {
        columns: usize,
        id: u8,
        memory: Vec<u8>,
        band: usize,
        column: usize,
        on: bool,
        contrast: u8,
        sent: usize,
    }
    impl Fake {
        fn new(columns: usize, id: u8) -> Fake {
            Fake { columns, id, memory: vec![0xff; columns * 8], band: 0, column: 0, on: false, contrast: 0, sent: 0 }
        }
        fn seen(&self) -> Vec<u8> {
            let skip = (self.columns - W) / 2;
            (0..8).flat_map(|b| self.memory[b * self.columns + skip..][..W].to_vec()).collect()
        }
    }
    impl Bus for &mut Fake {
        fn send(&mut self, b: &[u8]) -> Result<()> {
            self.sent += b.len();
            assert!(b.len() <= 33, "some boards send at most 32 bytes at once");
            if b[0] == 0x40 {
                for d in &b[1..] {
                    let at = self.band * self.columns + self.column;
                    self.memory[at] = *d;
                    self.column += 1;
                }
                return Ok(());
            }
            let mut i = b[1..].iter();
            while let Some(c) = i.next() {
                match c {
                    0x00..=0x0f => self.column = self.column & 0xf0 | *c as usize,
                    0x10..=0x1f => self.column = self.column & 0x0f | (*c as usize & 15) << 4,
                    0xb0..=0xb7 => self.band = (c & 7) as usize,
                    0x81 => self.contrast = *i.next().unwrap(),
                    0xae | 0xaf => self.on = c & 1 == 1,
                    0xd5 | 0xa8 | 0xd3 | 0x20 | 0xda | 0xd9 | 0xdb => drop(i.next()),
                    0x8d => assert!(self.columns == 128 && i.next().is_some()),
                    0xad => assert!(self.columns == 132 && i.next().is_some()),
                    0x40 | 0xa0 | 0xa1 | 0xa4 | 0xa6 | 0xc0 | 0xc8 => {}
                    c => panic!("unknown command {c:#x}"),
                }
            }
            Ok(())
        }
        fn status(&mut self) -> Option<u8> {
            Some(self.id)
        }
    }
    #[test]
    fn both_chips_show_the_same_picture() {
        let mut f: Frame = [0; 1024];
        f.iter_mut().enumerate().for_each(|(i, b)| *b = (i * 7) as u8);
        for (columns, id) in [(128, 0x43), (132, 0x48)] {
            let mut fake = Fake::new(columns, id);
            let mut d = Display::start(&mut fake, "auto", false).unwrap();
            d.show(&f).unwrap();
            d.brightness(50).unwrap();
            assert_eq!(fake.seen(), f);
            assert!(fake.on);
            assert_eq!(fake.contrast, 127);
        }
    }
    #[test]
    fn unchanged_bands_are_not_sent_again() {
        let mut fake = Fake::new(128, 0x43);
        let mut d = Display::start(&mut fake, "ssd1306", false).unwrap();
        let mut f: Frame = [1; 1024];
        d.show(&f).unwrap();
        let before = d.bus.sent;
        d.show(&f).unwrap();
        assert_eq!(d.bus.sent, before);
        f[300] = 9;
        d.show(&f).unwrap();
        assert!(d.bus.sent - before < 150, "one band of eight");
        d.light(false).unwrap();
        assert!(!fake.on);
    }
}
