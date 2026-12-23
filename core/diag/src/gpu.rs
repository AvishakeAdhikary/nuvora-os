//! Draws and computes on the GPU through OpenGL ES without a display, and checks the results.
use crate::lib_::Lib;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_char, c_void};
use std::time::Instant;

type P = *mut c_void;
const VERTEX: &str = "#version 310 es\nvoid main(){vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));gl_Position=vec4(p*2.0-1.0,0,1);}";
const PIXEL: &str = "#version 310 es\nprecision highp float;out vec4 c;uniform float k;void main(){vec2 u=gl_FragCoord.xy/1024.0;float s=0.0;for(int i=0;i<32;i++)s+=sin(u.x*float(i)+k)*cos(u.y*float(i));c=vec4(u.x,u.y,s*0.0+0.25,1);}";
const COMPUTE: &str = "#version 310 es\nlayout(local_size_x=64)in;layout(std430,binding=0)buffer B{uint v[];};void main(){uint i=gl_GlobalInvocationID.x;uint x=v[i];for(int n=0;n<64;n++)x=x*1664525u+1013904223u;v[i]=x;}";
/// Values in the compute test: 64 per group, 4096 groups.
const N: usize = 64 * 4096;

struct Gl {
    egl: Lib,
}
impl Gl {
    unsafe fn f<T: Copy>(&self, name: &str) -> Result<T> {
        type Get = unsafe extern "C" fn(*const c_char) -> P;
        unsafe {
            let get: Get = self.egl.get("eglGetProcAddress")?;
            let p = get(CString::new(name)?.as_ptr());
            if p.is_null() {
                bail!("the driver has no {name}");
            }
            Ok(std::mem::transmute_copy(&p))
        }
    }
    fn program(&self, shaders: &[(u32, &str)]) -> Result<u32> {
        unsafe {
            let create: unsafe extern "C" fn(u32) -> u32 = self.f("glCreateShader")?;
            let source: unsafe extern "C" fn(u32, i32, *const *const c_char, *const i32) = self.f("glShaderSource")?;
            let compile: unsafe extern "C" fn(u32) = self.f("glCompileShader")?;
            let attach: unsafe extern "C" fn(u32, u32) = self.f("glAttachShader")?;
            let link: unsafe extern "C" fn(u32) = self.f("glLinkProgram")?;
            let get: unsafe extern "C" fn(u32, u32, *mut i32) = self.f("glGetProgramiv")?;
            let p = self.f::<unsafe extern "C" fn() -> u32>("glCreateProgram")?();
            for (kind, text) in shaders {
                let s = create(*kind);
                let c = CString::new(*text)?;
                source(s, 1, &c.as_ptr(), std::ptr::null());
                compile(s);
                attach(p, s);
            }
            link(p);
            let mut ok = 0;
            get(p, 0x8B82, &mut ok);
            if ok == 0 {
                bail!("the driver could not build a shader");
            }
            self.f::<unsafe extern "C" fn(u32)>("glUseProgram")?(p);
            Ok(p)
        }
    }
}
fn expected(mut x: u32) -> u32 {
    for _ in 0..64 {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
    }
    x
}

pub fn test() -> Result<Value> {
    let egl = Lib::open(&["libEGL.so.1"])?;
    let _gles = Lib::open(&["libGLESv2.so.2"])?;
    let g = Gl { egl };
    unsafe {
        // EGL_PLATFORM_SURFACELESS_MESA: no screen or window system needed.
        let dpy = g.f::<unsafe extern "C" fn(u32, P, *const i32) -> P>("eglGetPlatformDisplayEXT")?(0x31DD, std::ptr::null_mut(), std::ptr::null());
        let init: unsafe extern "C" fn(P, *mut i32, *mut i32) -> u32 = g.egl.get("eglInitialize")?;
        let (mut a, mut b) = (0, 0);
        if dpy.is_null() || init(dpy, &mut a, &mut b) == 0 {
            bail!("EGL could not start");
        }
        g.egl.get::<unsafe extern "C" fn(u32) -> u32>("eglBindAPI")?(0x30A0);
        let choose: unsafe extern "C" fn(P, *const i32, *mut P, i32, *mut i32) -> u32 = g.egl.get("eglChooseConfig")?;
        // EGL_SURFACE_TYPE 0, EGL_RENDERABLE_TYPE = OpenGL ES 3
        let (mut cfg, mut n) = (std::ptr::null_mut(), 0);
        choose(dpy, [0x3033, 0, 0x3040, 0x40, 0x3038].as_ptr(), &mut cfg, 1, &mut n);
        let ctx = g.egl.get::<unsafe extern "C" fn(P, P, P, *const i32) -> P>("eglCreateContext")?(dpy, cfg, std::ptr::null_mut(), [0x3098, 3, 0x30FB, 1, 0x3038].as_ptr());
        if ctx.is_null() || g.egl.get::<unsafe extern "C" fn(P, P, P, P) -> u32>("eglMakeCurrent")?(dpy, std::ptr::null_mut(), std::ptr::null_mut(), ctx) == 0 {
            bail!("the GPU driver does not offer OpenGL ES 3.1");
        }
        let get: unsafe extern "C" fn(u32) -> *const c_char = g.f("glGetString")?;
        let name = |k| {
            let p = get(k);
            if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        };
        let (renderer, version) = (name(0x1F01), name(0x1F02));
        if ["llvmpipe", "softpipe", "swrast"].iter().any(|s| renderer.to_lowercase().contains(s)) {
            bail!("OpenGL runs on the CPU ({renderer}), not on the GPU");
        }
        let finish: unsafe extern "C" fn() = g.f("glFinish")?;
        let error: unsafe extern "C" fn() -> u32 = g.f("glGetError")?;
        let ((frames, points), irqs) = crate::proven(&["panfrost", "mali", "gpu"], || {
            // Draw a full-screen pattern into a 1024×1024 texture and check its corners.
            let (mut t, mut fb) = (0u32, 0u32);
            g.f::<unsafe extern "C" fn(i32, *mut u32)>("glGenTextures")?(1, &mut t);
            g.f::<unsafe extern "C" fn(u32, u32)>("glBindTexture")?(0x0DE1, t);
            g.f::<unsafe extern "C" fn(u32, i32, u32, i32, i32)>("glTexStorage2D")?(0x0DE1, 1, 0x8058, 1024, 1024);
            g.f::<unsafe extern "C" fn(i32, *mut u32)>("glGenFramebuffers")?(1, &mut fb);
            g.f::<unsafe extern "C" fn(u32, u32)>("glBindFramebuffer")?(0x8D40, fb);
            g.f::<unsafe extern "C" fn(u32, u32, u32, u32, i32)>("glFramebufferTexture2D")?(0x8D40, 0x8CE0, 0x0DE1, t, 0);
            g.f::<unsafe extern "C" fn(i32, i32, i32, i32)>("glViewport")?(0, 0, 1024, 1024);
            let mut va = 0;
            g.f::<unsafe extern "C" fn(i32, *mut u32)>("glGenVertexArrays")?(1, &mut va);
            g.f::<unsafe extern "C" fn(u32)>("glBindVertexArray")?(va);
            let p = g.program(&[(0x8B31, VERTEX), (0x8B30, PIXEL)])?;
            let k = g.f::<unsafe extern "C" fn(u32, *const c_char) -> i32>("glGetUniformLocation")?(p, c"k".as_ptr());
            let set: unsafe extern "C" fn(i32, f32) = g.f("glUniform1f")?;
            let draw: unsafe extern "C" fn(u32, i32, i32) = g.f("glDrawArrays")?;
            let t0 = Instant::now();
            for i in 0..60 {
                set(k, i as f32);
                draw(4, 0, 3);
                finish();
            }
            let frames = 60.0 / t0.elapsed().as_secs_f64();
            let mut px = [0u8; 4];
            let read: unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut u8) = g.f("glReadPixels")?;
            for (x, y) in [(0, 0), (1023, 0), (0, 1023), (512, 256)] {
                read(x, y, 1, 1, 0x1908, 0x1401, px.as_mut_ptr());
                let want = |v: i32| (v as f32 + 0.5) / 1024.0 * 255.0;
                if (px[0] as f32 - want(x)).abs() > 2.0 || (px[1] as f32 - want(y)).abs() > 2.0 || (px[2] as i32 - 64).abs() > 2 {
                    bail!("the GPU drew a wrong colour at {x},{y}: {px:?}");
                }
            }
            // Run 64 steps of integer arithmetic on each value and compare with the CPU.
            g.program(&[(0x91B9, COMPUTE)])?;
            let data: Vec<u32> = (0..N as u32).collect();
            let mut b = 0;
            g.f::<unsafe extern "C" fn(i32, *mut u32)>("glGenBuffers")?(1, &mut b);
            g.f::<unsafe extern "C" fn(u32, u32, u32)>("glBindBufferBase")?(0x90D2, 0, b);
            g.f::<unsafe extern "C" fn(u32, isize, *const u32, u32)>("glBufferData")?(0x90D2, (N * 4) as isize, data.as_ptr(), 0x88E9);
            let t0 = Instant::now();
            g.f::<unsafe extern "C" fn(u32, u32, u32)>("glDispatchCompute")?((N / 64) as u32, 1, 1);
            g.f::<unsafe extern "C" fn(u32)>("glMemoryBarrier")?(0x2200);
            let m = g.f::<unsafe extern "C" fn(u32, isize, isize, u32) -> *const u32>("glMapBufferRange")?(0x90D2, 0, (N * 4) as isize, 1);
            if m.is_null() || error() != 0 {
                bail!("the compute result could not be read");
            }
            let points = N as f64 / t0.elapsed().as_secs_f64() / 1e6;
            let got = std::slice::from_raw_parts(m, N);
            if let Some(i) = (0..N).find(|i| got[*i] != expected(*i as u32)) {
                bail!("the compute shader gave a wrong value at {i}");
            }
            Ok((frames, points))
        })
        .context("GPU work failed")?;
        Ok(json!({ "renderer": renderer, "version": version, "graphics": "correct", "compute": "correct", "frames_1024_per_second": frames.round(), "compute_million_values_per_second": (points * 10.0).round() / 10.0, "interrupts": irqs }))
    }
}
