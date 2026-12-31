//! How much memory Maximus uses, as the system counts it.

use std::time::{Duration, Instant};

use crate::gpu::Gpu;

/// How often to look again. More often, the number could not be read.
const EVERY: Duration = Duration::from_millis(500);

/// What was used when it was last looked at, in bytes. What isn't known is `None`.
#[derive(Default)]
pub struct MemoryUse {
    program: Option<u64>,
    /// On the graphics card. It is a part of the other where both share their memory.
    graphics: Option<u64>,
    looked: Option<Instant>,
}

impl MemoryUse {
    /// Looks again if it is time to.
    pub fn follow(&mut self, gpu: &Gpu) {
        if self.looked.is_none_or(|looked| looked.elapsed() >= EVERY) {
            *self = Self {
                program: used(),
                graphics: gpu.allocated_memory(),
                looked: Some(Instant::now()),
            };
        }
    }

    pub fn text(&self) -> Option<String> {
        match (self.program.map(size), self.graphics.map(size)) {
            (Some(program), Some(graphics)) => {
                Some(format!("Memory {program}  GPU memory {graphics}"))
            }
            (Some(program), None) => Some(format!("Memory {program}")),
            (None, Some(graphics)) => Some(format!("GPU memory {graphics}")),
            (None, None) => None,
        }
    }
}

/// In units of 1024, as Activity Monitor and the Task Manager have it.
fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / f64::from(1 << 20);
    if megabytes < 1000.0 {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.1} GB", megabytes / 1024.0)
    }
}

/// The number that Activity Monitor shows. It has what the graphics card uses too.
#[cfg(target_os = "macos")]
fn used() -> Option<u64> {
    let mut found = std::mem::MaybeUninit::<libc::rusage_info_v0>::zeroed();
    // SAFETY: the system fills in the version of the struct that it is told.
    let result = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V0,
            found.as_mut_ptr().cast(),
        )
    };
    // SAFETY: zeros are valid too.
    (result == 0).then(|| unsafe { found.assume_init() }.ri_phys_footprint)
}

/// What is in memory now, without what the system moved to the disk. It can be a little more than in
/// the Task Manager, which leaves out what programs share.
#[cfg(windows)]
fn used() -> Option<u64> {
    use std::ffi::c_void;

    /// `PROCESS_MEMORY_COUNTERS`
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        page_faults: u32,
        most_in_memory: usize,
        in_memory: usize,
        others: [usize; 6],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(process: *mut c_void, found: *mut Counters, size: u32) -> i32;
    }

    let size = size_of::<Counters>() as u32;
    let mut found = Counters {
        size,
        ..Counters::default()
    };
    // SAFETY: the struct is as the system has it, and as large as it says.
    let works = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut found, size) };
    (works != 0).then_some(found.in_memory as u64)
}

/// What is in memory now, without what the system moved to the disk.
#[cfg(target_os = "linux")]
fn used() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes * 1024)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn used() -> Option<u64> {
    None
}

/// How much memory the computer has, in bytes.
#[cfg(target_os = "macos")]
pub fn of_this_computer() -> Option<u64> {
    // SAFETY: only asks for two numbers.
    let [pages, size] =
        [libc::_SC_PHYS_PAGES, libc::_SC_PAGESIZE].map(|name| unsafe { libc::sysconf(name) });
    let [pages, size] = [pages, size].map(|number| u64::try_from(number).ok());
    Some(pages? * size?).filter(|&bytes| bytes > 0)
}

/// How much memory the computer has, in bytes.
#[cfg(windows)]
pub fn of_this_computer() -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetPhysicallyInstalledSystemMemory(kilobytes: *mut u64) -> i32;
    }

    let mut kilobytes = 0;
    // SAFETY: the number is as the system has it.
    let works = unsafe { GetPhysicallyInstalledSystemMemory(&raw mut kilobytes) };
    (works != 0 && kilobytes > 0).then_some(kilobytes * 1024)
}

/// How much memory the computer has, in bytes.
#[cfg(target_os = "linux")]
pub fn of_this_computer() -> Option<u64> {
    let all = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = all
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes * 1024)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub fn of_this_computer() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_memory_is_noticed() {
        const MORE: usize = 256 << 20;
        // Other tests run at the same time, and free memory too.
        let grows = (0..20).any(|_| {
            let before = used().expect("the system tells");
            // Only what is written to counts.
            let filled = std::hint::black_box(vec![1_u8; MORE]);
            let after = used().unwrap();
            drop(filled);
            assert!(after < 1 << 40, "{after}");
            after > before + MORE as u64 / 2
        });
        assert!(grows);
    }

    #[test]
    fn the_computer_has_memory() {
        let bytes = of_this_computer().expect("the system tells");
        assert!((1 << 29..1 << 45).contains(&bytes), "{bytes}");
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!(size(850 << 20), "850 MB");
        assert_eq!(size(12_700 << 20), "12.4 GB");
        let memory = MemoryUse {
            program: Some(3 << 30),
            graphics: Some(500 << 20),
            looked: None,
        };
        let text = memory.text().unwrap();
        assert_eq!(text, "Memory 3.0 GB  GPU memory 500 MB");
        assert_eq!(MemoryUse::default().text(), None);
    }
}
