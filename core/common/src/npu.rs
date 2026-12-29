//! Rockchip's NPU through `librknnrt.so`. Structure layouts follow rknn_api.h from the 2.3.0 runtime.
use crate::dl::Lib;
use anyhow::{Context, Result, bail};
use std::ffi::{CString, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Attr {
    index: u32,
    n_dims: u32,
    pub dims: [u32; 16],
    name: [u8; 256],
    pub n_elems: u32,
    size: u32,
    fmt: i32,
    kind: i32,
    qnt: i32,
    fl: i8,
    zp: i32,
    scale: f32,
    w_stride: u32,
    size_with_stride: u32,
    pass_through: u8,
    h_stride: u32,
}
#[repr(C)]
struct Input {
    index: u32,
    buf: *mut c_void,
    size: u32,
    pass_through: u8,
    kind: i32,
    fmt: i32,
}
#[repr(C)]
struct Output {
    want_float: u8,
    is_prealloc: u8,
    index: u32,
    buf: *mut c_void,
    size: u32,
}
type Ctx = u64;
type InitFn = unsafe extern "C" fn(*mut Ctx, *mut c_void, u32, u32, *mut c_void) -> i32;
type QueryFn = unsafe extern "C" fn(Ctx, i32, *mut c_void, u32) -> i32;
type InputsFn = unsafe extern "C" fn(Ctx, u32, *mut Input) -> i32;
type RunFn = unsafe extern "C" fn(Ctx, *mut c_void) -> i32;
type OutputsFn = unsafe extern "C" fn(Ctx, u32, *mut Output, *mut c_void) -> i32;
type ReleaseFn = unsafe extern "C" fn(Ctx, u32, *mut Output) -> i32;
type DestroyFn = unsafe extern "C" fn(Ctx) -> i32;

/// One input of a model.
pub enum In<'a> {
    /// A picture as height, width, channels.
    Bytes(&'a [u8]),
    /// Four dimensions as height, width, channels.
    Picture(&'a [f32]),
    /// Fewer dimensions, in the order of the model.
    Plain(&'a [f32]),
}
pub struct Net {
    ctx: Ctx,
    set: InputsFn,
    run: RunFn,
    get: OutputsFn,
    release: ReleaseFn,
    destroy: DestroyFn,
    pub inputs: Vec<Attr>,
    pub outputs: Vec<Attr>,
    /// Of the runtime and of the driver.
    pub versions: (String, String),
    _lib: Lib,
}
// SAFETY: the runtime ties a context to no thread, but allows only one call at a time for it. `infer` takes `&mut self`
// and the type is not `Sync`, so the compiler sees to that.
unsafe impl Send for Net {}
fn check(what: &str, code: i32) -> Result<()> {
    if code < 0 { bail!("{what} failed with code {code}") } else { Ok(()) }
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).into_owned()
}

/// The driver is bound to the NPU, so trying it makes sense.
pub fn present() -> bool {
    crate::dir("NUVORA_NPU", "/sys/bus/platform/devices/fde40000.npu/driver").exists()
}

impl Net {
    /// `runtime` is the path of `librknnrt.so`, `model` that of a `.rknn` file.
    pub fn open(runtime: &str, model: &str) -> Result<Net> {
        if !std::path::Path::new(model).is_file() {
            bail!("{model} is missing");
        }
        let lib = Lib::open(&[runtime]).context("cannot load the NPU runtime")?;
        // With size 0 the runtime reads the file itself, so large models are not in memory twice.
        let path = CString::new(model)?;
        unsafe {
            let init: InitFn = lib.get("rknn_init")?;
            let query: QueryFn = lib.get("rknn_query")?;
            let mut ctx = 0;
            if init(&mut ctx, path.as_ptr().cast_mut().cast(), 0, 0, std::ptr::null_mut()) < 0 {
                let mut data = std::fs::read(model)?;
                check("loading the model on the NPU", init(&mut ctx, data.as_mut_ptr().cast(), data.len() as u32, 0, std::ptr::null_mut()))?;
            }
            let mut n = Net {
                ctx,
                set: lib.get("rknn_inputs_set")?,
                run: lib.get("rknn_run")?,
                get: lib.get("rknn_outputs_get")?,
                release: lib.get("rknn_outputs_release")?,
                destroy: lib.get("rknn_destroy")?,
                inputs: vec![],
                outputs: vec![],
                versions: Default::default(),
                _lib: lib,
            };
            let mut v = [0u8; 512];
            check("reading the driver version", query(ctx, 5, v.as_mut_ptr().cast(), 512))?;
            n.versions = (text(&v[..256]), text(&v[256..]));
            let mut io = [0u32; 2];
            check("reading the model", query(ctx, 0, io.as_mut_ptr().cast(), 8))?;
            for (what, count) in [(1, io[0]), (2, io[1])] {
                for i in 0..count {
                    let mut a: Attr = std::mem::zeroed();
                    a.index = i;
                    check("reading the model's shape", query(ctx, what, (&raw mut a).cast(), size_of::<Attr>() as u32))?;
                    if what == 1 { &mut n.inputs } else { &mut n.outputs }.push(a);
                }
            }
            Ok(n)
        }
    }
    /// The outputs as floats, in the order of the model.
    pub fn infer(&mut self, data: &[In]) -> Result<Vec<Vec<f32>>> {
        if data.len() != self.inputs.len() {
            bail!("the model has {} inputs, not {}", self.inputs.len(), data.len());
        }
        let mut i = vec![];
        for (n, d) in data.iter().enumerate() {
            // Type 3 is unsigned 8-bit and 0 is float; format 1 is height, width, channels and 3 is undefined.
            let (buf, len, unit, kind, fmt) = match d {
                In::Bytes(b) => (b.as_ptr().cast_mut().cast::<c_void>(), b.len(), 1, 3, 1),
                In::Picture(f) => (f.as_ptr().cast_mut().cast(), f.len(), 4, 0, 1),
                In::Plain(f) => (f.as_ptr().cast_mut().cast(), f.len(), 4, 0, 3),
            };
            if len != self.inputs[n].n_elems as usize {
                bail!("input {n} has {} values, not {len}", self.inputs[n].n_elems);
            }
            i.push(Input { index: n as u32, buf, size: (len * unit) as u32, pass_through: 0, kind, fmt });
        }
        let mut o: Vec<Output> = (0..self.outputs.len() as u32).map(|index| Output { want_float: 1, is_prealloc: 0, index, buf: std::ptr::null_mut(), size: 0 }).collect();
        unsafe {
            check("sending the input", (self.set)(self.ctx, i.len() as u32, i.as_mut_ptr()))?;
            check("running the model", (self.run)(self.ctx, std::ptr::null_mut()))?;
            check("reading the result", (self.get)(self.ctx, o.len() as u32, o.as_mut_ptr(), std::ptr::null_mut()))?;
            let v = o.iter().zip(&self.outputs).map(|(o, a)| std::slice::from_raw_parts(o.buf.cast::<f32>(), (o.size as usize / 4).min(a.n_elems as usize)).to_vec()).collect();
            (self.release)(self.ctx, o.len() as u32, o.as_mut_ptr());
            Ok(v)
        }
    }
}
impl Drop for Net {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.ctx) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structures_match_the_c_header() {
        assert_eq!((size_of::<Attr>(), size_of::<Input>(), size_of::<Output>()), (376, 32, 24));
        assert_eq!((std::mem::offset_of!(Attr, name), std::mem::offset_of!(Attr, n_elems), std::mem::offset_of!(Attr, scale), std::mem::offset_of!(Attr, h_stride)), (72, 328, 356, 372));
    }
}
