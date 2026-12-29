//! Vendor libraries are opened at run time, so this tool builds and runs without them.
use anyhow::{Result, bail};
use std::ffi::{CStr, CString, c_void};

pub struct Lib(*mut c_void);
// SAFETY: this is a handle, never read through. `dlsym` may be called from several threads at once (POSIX, "MT-Safe" in
// glibc), it is never closed, so the functions found through it stay valid for as long as the program runs.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}
impl Lib {
    pub fn open(names: &[&str]) -> Result<Lib> {
        let mut last = String::new();
        for n in names {
            let c = CString::new(*n)?;
            let p = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !p.is_null() {
                return Ok(Lib(p));
            }
            last = unsafe { CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
        }
        bail!("{last}")
    }
    /// # Safety
    /// `T` must be the function pointer type of the C declaration.
    pub unsafe fn get<T: Copy>(&self, name: &str) -> Result<T> {
        assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
        let c = CString::new(name)?;
        let p = unsafe { libc::dlsym(self.0, c.as_ptr()) };
        if p.is_null() {
            bail!("the library has no {name}");
        }
        Ok(unsafe { std::mem::transmute_copy(&p) })
    }
}
