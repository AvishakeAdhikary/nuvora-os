//! Restart a Raspberry Pi and let its firmware use the other start partition once. Runs in the initramfs.
fn main() {
    // `reboot` of BusyBox cannot pass this text on. "0" keeps the partition, "tryboot" asks for the trial.
    let how = c"0 tryboot";
    unsafe {
        libc::sync();
        libc::syscall(libc::SYS_reboot, libc::LINUX_REBOOT_MAGIC1, libc::LINUX_REBOOT_MAGIC2, libc::LINUX_REBOOT_CMD_RESTART2, how.as_ptr());
    }
    eprintln!("nuvora-tryboot: {}", std::io::Error::last_os_error());
    std::process::exit(1);
}
