//! Object detection with YOLOv8 on the RK3566 NPU through `librknnrt.so`.
//! Structure layouts follow rknn_api.h from the 2.3.0 runtime.
use common::dl::Lib;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::ffi::c_void;
use std::time::Instant;

pub const MODEL: &str = "/usr/share/rknn_model_zoo/examples/yolov8/model/yolov8.rknn";
pub const SIZE: usize = 640;
/// Interrupt names of the NPU driver.
const IRQ: [&str; 2] = ["fde40000.npu", "rknpu"];

#[repr(C)]
#[derive(Clone, Copy)]
struct Attr {
    index: u32,
    n_dims: u32,
    dims: [u32; 16],
    name: [u8; 256],
    n_elems: u32,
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

pub struct Npu {
    ctx: Ctx,
    inputs: InputsFn,
    run: RunFn,
    outputs: OutputsFn,
    release: ReleaseFn,
    destroy: DestroyFn,
    out: Vec<Attr>,
    pub versions: (String, String),
    _lib: Lib,
}
unsafe impl Send for Npu {}
fn check(what: &str, code: i32) -> Result<()> {
    if code < 0 { bail!("{what} failed with code {code}") } else { Ok(()) }
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).into_owned()
}
impl Npu {
    pub fn open(model: &str) -> Result<Npu> {
        let lib = common::hw::npu_runtime().context("the NPU runtime comes with the apps Object detection and Voice assistant: install one of them first")?;
        let lib = Lib::open(&[&lib]).context("cannot load the NPU runtime")?;
        let mut data = std::fs::read(model).with_context(|| format!("cannot read {model}"))?;
        unsafe {
            let init: InitFn = lib.get("rknn_init")?;
            let query: QueryFn = lib.get("rknn_query")?;
            let mut ctx = 0;
            check("loading the model on the NPU", init(&mut ctx, data.as_mut_ptr().cast(), data.len() as u32, 0, std::ptr::null_mut()))?;
            let mut n = Npu {
                ctx,
                inputs: lib.get("rknn_inputs_set")?,
                run: lib.get("rknn_run")?,
                outputs: lib.get("rknn_outputs_get")?,
                release: lib.get("rknn_outputs_release")?,
                destroy: lib.get("rknn_destroy")?,
                out: vec![],
                versions: Default::default(),
                _lib: lib,
            };
            let mut v = [0u8; 512];
            check("reading the driver version", query(ctx, 5, v.as_mut_ptr().cast(), 512))?;
            n.versions = (text(&v[..256]), text(&v[256..]));
            let mut io = [0u32; 2];
            check("reading the model", query(ctx, 0, io.as_mut_ptr().cast(), 8))?;
            for i in 0..io[1] {
                let mut a: Attr = std::mem::zeroed();
                a.index = i;
                check("reading the model outputs", query(ctx, 2, (&raw mut a).cast(), size_of::<Attr>() as u32))?;
                n.out.push(a);
            }
            if n.out.len() != 9 {
                bail!("the model has {} outputs instead of 9", n.out.len());
            }
            Ok(n)
        }
    }
    /// Run one 640×640 RGB picture. Returns the outputs as floats and the milliseconds taken.
    pub fn infer(&mut self, rgb: &[u8]) -> Result<(Vec<Vec<f32>>, f64)> {
        if rgb.len() != SIZE * SIZE * 3 {
            bail!("wrong picture size");
        }
        let t = Instant::now();
        // Type 3 is unsigned 8-bit; format 1 is height, width, channels.
        let mut i = Input { index: 0, buf: rgb.as_ptr().cast_mut().cast(), size: rgb.len() as u32, pass_through: 0, kind: 3, fmt: 1 };
        let mut o: Vec<Output> = (0..self.out.len() as u32).map(|index| Output { want_float: 1, is_prealloc: 0, index, buf: std::ptr::null_mut(), size: 0 }).collect();
        unsafe {
            check("sending the picture", (self.inputs)(self.ctx, 1, &mut i))?;
            check("running the model", (self.run)(self.ctx, std::ptr::null_mut()))?;
            check("reading the result", (self.outputs)(self.ctx, o.len() as u32, o.as_mut_ptr(), std::ptr::null_mut()))?;
            let v = o.iter().zip(&self.out).map(|(o, a)| std::slice::from_raw_parts(o.buf.cast::<f32>(), (o.size as usize / 4).min(a.n_elems as usize)).to_vec()).collect();
            (self.release)(self.ctx, o.len() as u32, o.as_mut_ptr());
            Ok((v, t.elapsed().as_secs_f64() * 1000.0))
        }
    }
    pub fn detect(&mut self, img: &image::RgbImage) -> Result<(Vec<Found>, f64)> {
        find(img, |rgb| {
            let (out, ms) = self.infer(rgb)?;
            Ok((out, self.out.iter().map(|a| (a.dims[2] as usize, a.dims[3] as usize)).collect(), ms))
        })
    }
}
/// What a network returns: nine outputs, the height and width of each, and the milliseconds taken.
type Answer = (Vec<Vec<f32>>, Vec<(usize, usize)>, f64);
/// Objects in a picture, in its own pixels, whatever engine runs the network.
pub fn find(img: &image::RgbImage, run: impl FnOnce(&[u8]) -> Result<Answer>) -> Result<(Vec<Found>, f64)> {
    let (rgb, scale, dx, dy) = letterbox(img);
    let (out, grids, ms) = run(&rgb)?;
    let mut f = decode(&out, &grids, 0.35)?;
    let (w, h) = (img.width() as f32, img.height() as f32);
    for b in &mut f {
        b.bounds = [((b.bounds[0] - dx) / scale).clamp(0.0, w), ((b.bounds[1] - dy) / scale).clamp(0.0, h), ((b.bounds[2] - dx) / scale).clamp(0.0, w), ((b.bounds[3] - dy) / scale).clamp(0.0, h)];
    }
    Ok((f, ms))
}
impl Drop for Npu {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.ctx) };
    }
}

#[derive(Debug, Clone)]
pub struct Found {
    pub label: &'static str,
    pub score: f32,
    /// Left, top, right, bottom in pixels.
    pub bounds: [f32; 4],
}
impl Found {
    pub fn json(&self) -> Value {
        json!({ "label": self.label, "score": (self.score * 1000.0).round() / 1000.0, "box": self.bounds.map(|x| x.round()) })
    }
}
fn letterbox(img: &image::RgbImage) -> (Vec<u8>, f32, f32, f32) {
    let s = (SIZE as f32 / img.width() as f32).min(SIZE as f32 / img.height() as f32);
    let (w, h) = (((img.width() as f32 * s) as u32).max(1), ((img.height() as f32 * s) as u32).max(1));
    let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    let (dx, dy) = ((SIZE as u32 - w) / 2, (SIZE as u32 - h) / 2);
    let mut c = image::RgbImage::from_pixel(SIZE as u32, SIZE as u32, image::Rgb([114; 3]));
    image::imageops::replace(&mut c, &small, dx as i64, dy as i64);
    (c.into_raw(), s, dx as f32, dy as f32)
}
/// Three scales, each with box distances (64 channels), class scores (80) and a score sum (1).
fn decode(out: &[Vec<f32>], grids: &[(usize, usize)], min: f32) -> Result<Vec<Found>> {
    let mut all = vec![];
    for s in 0..3 {
        let (h, w) = grids[s * 3];
        let (boxes, classes) = (&out[s * 3], &out[s * 3 + 1]);
        let n = h * w;
        if n == 0 || boxes.len() < 64 * n || classes.len() < 80 * n {
            bail!("the model output has an unexpected shape");
        }
        let stride = SIZE as f32 / h as f32;
        for i in 0..n {
            let (class, score) = (0..80).map(|c| (c, classes[c * n + i])).fold((0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
            if !(score > min) {
                continue;
            }
            // Each side is a distribution over 16 distances. Its mean is the distance.
            let side = |k: usize| {
                let v: Vec<f32> = (0..16).map(|b| boxes[(k * 16 + b) * n + i]).collect();
                let top = v.iter().copied().fold(f32::MIN, f32::max);
                let e: Vec<f32> = v.iter().map(|x| (x - top).exp()).collect();
                e.iter().enumerate().map(|(b, x)| b as f32 * x).sum::<f32>() / e.iter().sum::<f32>()
            };
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            all.push(Found { label: LABELS[class], score, bounds: [(x - side(0)) * stride, (y - side(1)) * stride, (x + side(2)) * stride, (y + side(3)) * stride] });
        }
    }
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Found> = vec![];
    for f in all {
        if keep.len() < 100 && keep.iter().all(|k| k.label != f.label || overlap(&k.bounds, &f.bounds) < 0.45) {
            keep.push(f);
        }
    }
    Ok(keep)
}
fn overlap(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let i = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: &[f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    i / (area(a) + area(b) - i).max(1e-6)
}

/// The driver is bound to the NPU, so trying it makes sense.
pub fn present() -> bool {
    std::path::Path::new("/sys/bus/platform/devices/fde40000.npu/driver").exists()
}
pub fn test(picture: Option<&str>) -> Result<Value> {
    if !present() {
        bail!("no driver is bound to the NPU; check that the rk3568-npu-enable overlay is applied");
    }
    let mut n = Npu::open(MODEL)?;
    let img = match picture {
        Some(p) => image::open(p).with_context(|| format!("cannot read {p}"))?.to_rgb8(),
        // Without a picture this still measures speed and repeatability, but not recognition.
        None => image::RgbImage::from_fn(640, 480, |x, y| image::Rgb([(x / 3) as u8, (y / 2) as u8, ((x ^ y) & 255) as u8])),
    };
    let (rgb, ..) = letterbox(&img);
    let ((times, same), irqs) = crate::proven(&IRQ, || {
        let first = n.infer(&rgb)?.0;
        let mut times = vec![];
        let mut same = true;
        for _ in 0..30 {
            let (o, ms) = n.infer(&rgb)?;
            same &= o == first;
            times.push(ms);
        }
        times.sort_by(f64::total_cmp);
        Ok((times, same))
    })?;
    if !same {
        bail!("the NPU gave different answers for the same picture");
    }
    let found = n.detect(&img)?.0;
    if picture.is_some() && found.is_empty() {
        bail!("nothing was recognised in the picture");
    }
    let ms = times[times.len() / 2];
    Ok(json!({ "model": "YOLOv8n 640×640, INT8", "runtime": n.versions.0, "driver": n.versions.1, "median_ms": (ms * 10.0).round() / 10.0, "per_second": (10000.0 / ms).round() / 10.0,
        "slowest_ms": (times[times.len() - 1] * 10.0).round() / 10.0, "interrupts": irqs, "recognition_checked": picture.is_some(), "found": found.iter().map(Found::json).collect::<Vec<_>>() }))
}

const LABELS: [&str; 80] = [
    "person", "bicycle", "car", "motorcycle", "airplane", "bus", "train", "truck", "boat", "traffic light", "fire hydrant", "stop sign", "parking meter", "bench", "bird", "cat",
    "dog", "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe", "backpack", "umbrella", "handbag", "tie", "suitcase", "frisbee", "skis", "snowboard", "sports ball",
    "kite", "baseball bat", "baseball glove", "skateboard", "surfboard", "tennis racket", "bottle", "wine glass", "cup", "fork", "knife", "spoon", "bowl", "banana", "apple",
    "sandwich", "orange", "broccoli", "carrot", "hot dog", "pizza", "donut", "cake", "chair", "couch", "potted plant", "bed", "dining table", "toilet", "tv", "laptop", "mouse",
    "remote", "keyboard", "cell phone", "microwave", "oven", "toaster", "sink", "refrigerator", "book", "clock", "vase", "scissors", "teddy bear", "hair drier", "toothbrush",
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structures_match_the_c_header() {
        // Sizes and offsets printed by a C program built with the vendor headers.
        assert_eq!((size_of::<Attr>(), size_of::<Input>(), size_of::<Output>()), (376, 32, 24));
    }
    #[test]
    fn decodes_one_box_and_drops_its_duplicate() {
        let grids = [(80, 80), (80, 80), (80, 80), (40, 40), (40, 40), (40, 40), (20, 20), (20, 20), (20, 20)];
        let mut out: Vec<Vec<f32>> = grids.iter().enumerate().map(|(i, (h, w))| vec![0.0; h * w * [64, 80, 1][i % 3]]).collect();
        // A dog two cells wide on each side, seen by two neighbouring cells of the coarse grid.
        for (cell, score) in [(10 * 20 + 10, 0.9), (10 * 20 + 11, 0.6)] {
            out[7][16 * 400 + cell] = score;
            for side in 0..4 {
                out[6][(side * 16 + 2) * 400 + cell] = 50.0;
            }
        }
        let f = decode(&out, &grids, 0.35).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].label, "dog");
        let want = [(10.5 - 2.0) * 32.0, (10.5 - 2.0) * 32.0, (10.5 + 2.0) * 32.0, (10.5 + 2.0) * 32.0];
        assert!(f[0].bounds.iter().zip(want).all(|(a, b): (&f32, f32)| (a - b).abs() < 0.1), "{:?}", f[0].bounds);
    }
    #[test]
    fn letterbox_keeps_the_shape() {
        let (v, s, dx, dy) = letterbox(&image::RgbImage::from_pixel(1280, 720, image::Rgb([9; 3])));
        assert_eq!((v.len(), s, dx, dy), (640 * 640 * 3, 0.5, 0.0, 140.0));
        assert_eq!((v[0], v[(320 * 640 + 320) * 3]), (114, 9));
    }
}
