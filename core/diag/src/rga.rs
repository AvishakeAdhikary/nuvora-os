//! Copies and converts pictures with the RGA2 2D engine using DMA buffers, without CPU copies.
//! RGA2 can only address the first 4 GB of memory, which matters on boards with 8 GB.
use crate::lib_::Lib;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::ffi::{CStr, c_char};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Instant;

const W: usize = 1920;
const H: usize = 1080;
const RGBA: i32 = 0;
const NV12: i32 = 0xa << 8;

#[repr(C)]
#[derive(Clone, Copy)]
struct Buffer {
    vir: *mut u8,
    phy: *mut u8,
    fd: i32,
    width: i32,
    height: i32,
    wstride: i32,
    hstride: i32,
    format: i32,
    color_space: i32,
    alpha: i32,
    rd_mode: i32,
    color: i32,
    key: [i32; 2],
    nn: [i32; 6],
    rop: i32,
    handle: i32,
}
#[repr(C)]
struct Param {
    width: u32,
    height: u32,
    format: u32,
}
struct Rga {
    import: unsafe extern "C" fn(i32, *mut Param) -> i32,
    release: unsafe extern "C" fn(i32) -> i32,
    wrap: unsafe extern "C" fn(i32, i32, i32, i32, i32, i32) -> Buffer,
    copy: unsafe extern "C" fn(Buffer, Buffer, i32) -> i32,
    convert: unsafe extern "C" fn(Buffer, Buffer, i32, i32, i32, i32) -> i32,
    error: unsafe extern "C" fn(i32) -> *const c_char,
    _lib: Lib,
}
impl Rga {
    fn open() -> Result<Rga> {
        let lib = Lib::open(&["librga.so.2", "librga.so"])?;
        unsafe {
            Ok(Rga { import: lib.get("importbuffer_fd")?, release: lib.get("releasebuffer_handle")?, wrap: lib.get("wrapbuffer_handle_t")?, copy: lib.get("imcopy_t")?, convert: lib.get("imcvtcolor_t")?, error: lib.get("imStrError_t")?, _lib: lib })
        }
    }
    /// Copy, or convert when the formats differ.
    fn run(&self, a: &Dma, fa: i32, b: &Dma, fb: i32) -> Result<()> {
        unsafe {
            let imp = |d: &Dma, f: i32| (self.import)(d.fd.as_raw_fd(), &mut Param { width: W as u32, height: H as u32, format: f as u32 });
            let (ha, hb) = (imp(a, fa), imp(b, fb));
            let r = if ha <= 0 || hb <= 0 {
                Err(anyhow::anyhow!("the driver refused the buffer"))
            } else {
                let w = |h, f| (self.wrap)(h, W as i32, H as i32, W as i32, H as i32, f);
                let s = if fa == fb { (self.copy)(w(ha, fa), w(hb, fb), 1) } else { (self.convert)(w(ha, fa), w(hb, fb), fa, fb, 0, 1) };
                if s == 1 { Ok(()) } else { Err(anyhow::anyhow!("{}", CStr::from_ptr((self.error)(s)).to_string_lossy().trim())) }
            };
            for h in [ha, hb] {
                if h > 0 {
                    (self.release)(h);
                }
            }
            r
        }
    }
}
/// A buffer from the kernel's DMA heap, mapped for the CPU.
struct Dma {
    fd: OwnedFd,
    map: *mut u8,
    len: usize,
}
impl Dma {
    fn new(heap: &str, len: usize) -> Result<Dma> {
        #[repr(C)]
        struct Alloc {
            len: u64,
            fd: u32,
            fd_flags: u32,
            heap_flags: u64,
        }
        let h = std::fs::OpenOptions::new().read(true).write(true).open(format!("/dev/dma_heap/{heap}")).with_context(|| format!("no DMA heap called {heap}"))?;
        let mut a = Alloc { len: len as u64, fd: 0, fd_flags: (libc::O_RDWR | libc::O_CLOEXEC) as u32, heap_flags: 0 };
        // DMA_HEAP_IOCTL_ALLOC
        if unsafe { libc::ioctl(h.as_raw_fd(), 0xc018_4800, &mut a) } < 0 {
            bail!("{heap}: {}", std::io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(a.fd as i32) };
        let map = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if map == libc::MAP_FAILED {
            bail!("{heap}: {}", std::io::Error::last_os_error());
        }
        Ok(Dma { fd, map: map.cast(), len })
    }
    /// Let the CPU at the buffer, keeping its caches in step with the device.
    fn with<T>(&self, f: impl FnOnce(&mut [u8]) -> T) -> T {
        // DMA_BUF_IOCTL_SYNC with read+write, start (0) and end (4)
        let sync = |flag: u64| unsafe { libc::ioctl(self.fd.as_raw_fd(), 0x4008_6200, &flag) };
        sync(3);
        let r = f(unsafe { std::slice::from_raw_parts_mut(self.map, self.len) });
        sync(3 | 4);
        r
    }
}
impl Drop for Dma {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.map.cast(), self.len) };
    }
}

pub fn test() -> Result<Value> {
    if !std::path::Path::new("/dev/rga").exists() {
        bail!("/dev/rga is missing, so the 2D driver is not running");
    }
    let rga = Rga::open()?;
    let size = W * H * 4;
    let fill = |seed: usize| move |b: &mut [u8]| b.chunks_exact_mut(4).enumerate().for_each(|(i, p)| p.copy_from_slice(&[(i + seed) as u8, (i >> 8) as u8, (i >> 16) as u8, 255]));
    let mut heaps = json!({});
    let mut worked = None;
    for heap in ["system-dma32", "system-uncached-dma32", "system"] {
        // Holding many buffers at once makes the normal heap reach above 4 GB on an 8 GB board.
        let rounds = 24;
        let r = (|| -> Result<Value> {
            let dst = Dma::new(heap, size)?;
            let (mut held, mut fine, mut why) = (vec![], 0, String::new());
            for i in 0..rounds {
                let src = Dma::new(heap, size)?;
                src.with(fill(i));
                dst.with(|b| b.fill(0));
                match rga.run(&src, RGBA, &dst, RGBA) {
                    Ok(()) if src.with(|a| dst.with(|b| a == b)) => fine += 1,
                    Ok(()) => why = "the copy differs from the original".into(),
                    Err(e) => why = e.to_string(),
                }
                held.push(src);
            }
            if fine == rounds {
                worked.get_or_insert(heap);
            }
            Ok(json!({ "correct": fine, "of": rounds, "problem": if why.is_empty() { Value::Null } else { json!(why) } }))
        })();
        heaps[heap] = r.unwrap_or_else(|e| json!({ "problem": format!("{e:#}") }));
    }
    let Some(heap) = worked else { bail!("no kind of buffer was copied correctly: {heaps}") };
    let (a, b, y) = (Dma::new(heap, size)?, Dma::new(heap, size)?, Dma::new(heap, W * H * 3 / 2)?);
    a.with(fill(0));
    let ((copy, conv), irqs) = crate::proven(&["rga"], || {
        let time = |f: &dyn Fn() -> Result<()>| -> Result<f64> {
            let t = Instant::now();
            for _ in 0..50 {
                f()?;
            }
            Ok(50.0 / t.elapsed().as_secs_f64())
        };
        Ok((time(&|| rga.run(&a, RGBA, &b, RGBA))?, time(&|| rga.run(&a, RGBA, &y, NV12))?))
    })?;
    let t = Instant::now();
    a.with(|a| b.with(|b| (0..10).for_each(|_| b.copy_from_slice(std::hint::black_box(a)))));
    let cpu = 10.0 / t.elapsed().as_secs_f64();
    Ok(json!({ "heaps": heaps, "best_heap": heap, "copy_1080p_per_second": copy.round(), "rgba_to_nv12_1080p_per_second": conv.round(), "cpu_copy_1080p_per_second": cpu.round(), "interrupts": irqs }))
}
#[cfg(test)]
mod tests {
    #[test]
    fn structures_match_the_c_header() {
        assert_eq!((size_of::<super::Buffer>(), size_of::<super::Param>()), (96, 12));
    }
}
