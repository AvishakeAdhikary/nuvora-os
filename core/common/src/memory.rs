//! Limits for memory. The helper enforces them and the dashboard shows the same numbers.
use crate::hw;
use std::path::Path;

pub const SMALLEST_MB: u32 = 128;
/// All real memory of this machine, as the kernel sees it.
pub fn total_mb() -> u32 {
    (hw::memory().total >> 20) as u32
}
/// All cores together, where 100 is one core.
pub fn cpu_percent() -> u32 {
    std::thread::available_parallelism().map_or(1, |n| n.get()) as u32 * 100
}
/// Largest memory limit for one service, including what may lie in disk memory.
pub fn swap_mb() -> u32 {
    (hw::memory().swap_total >> 20) as u32
}
/// Largest file for disk memory in this folder. `have` is the size of the file that is there already.
pub fn file_limit(folder: &Path, card: bool, have: u64) -> u32 {
    // Before the first use, the folder of NuvoraOS does not exist on the drive.
    let at = if folder.exists() { folder } else { folder.parent().unwrap_or(folder) };
    limit(hw::space(at).map_or(0, |s| s.available) + have, hw::memory().total, card && !hw::starts_with_grub())
}
fn limit(free: u64, memory: u64, card: bool) -> u32 {
    // Room for the rest stays free. The memory card is slow and wears out, so it gives a quarter and never more than 4 GB.
    let room = if card { (free / 4).min(4 << 30) } else { free.saturating_sub(1 << 30) };
    (room.min(memory * 8) >> 20) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_memory_leaves_room() {
        let gb = 1u64 << 30;
        assert_eq!(limit(8 * gb, 8 * gb, true), 2048);
        assert_eq!(limit(100 * gb, 8 * gb, true), 4096, "never more on a card");
        assert_eq!(limit(500 * gb, 8 * gb, false), 64 * 1024, "eight times the memory");
        assert_eq!(limit(gb / 2, 8 * gb, false), 0);
        assert!(total_mb() > 0 && cpu_percent() >= 100);
    }
}
