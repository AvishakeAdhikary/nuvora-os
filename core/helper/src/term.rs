//! A login shell for the `admin` user behind the dashboard terminal.
//! Input frames: kind (0 data, 1 resize), length (u16, big endian), payload. Output is raw bytes.
use anyhow::{Result, bail};
use std::io::{Read, Write};
use std::os::fd::FromRawFd;

pub fn run(mut input: impl Read, mut output: impl Write + Send + 'static, cols: u16, rows: u16) -> Result<()> {
    let size = |c, r| libc::winsize { ws_col: c, ws_row: r, ws_xpixel: 0, ws_ypixel: 0 };
    let mut fd = -1;
    let ws = size(cols.clamp(20, 500), rows.clamp(5, 200));
    let argv = [c"runuser", c"-l", c"admin"].map(|s| s.as_ptr());
    let argv = [argv[0], argv[1], argv[2], std::ptr::null()];
    let env = [c"TERM=xterm-256color".as_ptr(), c"PATH=/usr/sbin:/usr/bin:/sbin:/bin".as_ptr(), std::ptr::null()];
    // Only async-signal-safe calls happen in the child before exec.
    let pid = unsafe { libc::forkpty(&mut fd, std::ptr::null_mut(), std::ptr::null(), &ws) };
    if pid < 0 {
        bail!(std::io::Error::last_os_error());
    }
    if pid == 0 {
        unsafe {
            libc::execve(c"/usr/sbin/runuser".as_ptr(), argv.as_ptr(), env.as_ptr());
            libc::_exit(127);
        }
    }
    let mut pty = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut from = pty.try_clone()?;
    let reader = std::thread::spawn(move || {
        let mut b = [0u8; 8192];
        while let Ok(n) = from.read(&mut b) {
            if n == 0 || output.write_all(&b[..n]).is_err() {
                break;
            }
        }
        drop(output);
        unsafe { libc::kill(pid, libc::SIGHUP) };
    });
    let mut head = [0u8; 3];
    while input.read_exact(&mut head).is_ok() {
        let mut b = vec![0u8; u16::from_be_bytes([head[1], head[2]]) as usize];
        if input.read_exact(&mut b).is_err() {
            break;
        }
        match (head[0], b.as_slice()) {
            (0, d) => {
                if pty.write_all(d).is_err() {
                    break;
                }
            }
            (1, [a, b, c, d]) => unsafe {
                let ws = size(u16::from_be_bytes([*a, *b]), u16::from_be_bytes([*c, *d]));
                libc::ioctl(fd, libc::TIOCSWINSZ, &ws);
            },
            _ => break,
        }
    }
    unsafe {
        libc::kill(pid, libc::SIGHUP);
        libc::waitpid(pid, std::ptr::null_mut(), 0);
    }
    drop(pty);
    let _ = reader.join();
    Ok(())
}
