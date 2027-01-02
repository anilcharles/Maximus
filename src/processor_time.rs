//! How long the processor worked for the main thread, which makes the frames. The clock of the system for
//! that stands still while the thread waits, no matter what for: the screen, the graphics card or a file.

use std::time::Duration;

/// Since the thread that asks was started.
#[cfg(unix)]
pub fn of_this_thread() -> Option<Duration> {
    let mut found = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the system fills in the struct.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut found) };
    let seconds = u64::try_from(found.tv_sec).ok()?;
    let rest = u32::try_from(found.tv_nsec).ok()?;
    (result == 0).then(|| Duration::new(seconds, rest))
}

/// Since the thread that asks was started. Windows counts in steps of about 16 milliseconds, so only
/// the sum of many frames tells something.
#[cfg(windows)]
pub fn of_this_thread() -> Option<Duration> {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetThreadTimes(
            thread: *mut c_void,
            created: *mut u64,
            ended: *mut u64,
            in_system: *mut u64,
            in_program: *mut u64,
        ) -> i32;
    }

    let [mut created, mut ended, mut in_system, mut in_program] = [0; 4];
    // SAFETY: each number is as large as the two halves that the system writes, the lower one first.
    let works = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &raw mut created,
            &raw mut ended,
            &raw mut in_system,
            &raw mut in_program,
        )
    };
    // It counts in units of 100 nanoseconds.
    (works != 0).then(|| Duration::from_nanos((in_system + in_program) * 100))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread::sleep, time::Instant};

    #[test]
    fn only_work_counts_and_not_waiting() {
        let time = || of_this_thread().expect("the system tells");
        let start = time();
        sleep(Duration::from_millis(300));
        let waited = time() - start;
        assert!(waited < Duration::from_millis(100), "{waited:?}");
        // Other tests can keep the processor busy, so this waits for the work and not for the time.
        let (start, began) = (time(), Instant::now());
        while time() - start < Duration::from_millis(100) {
            assert!(began.elapsed() < Duration::from_secs(60), "it never counts");
            std::hint::black_box((0..1000).sum::<u64>());
        }
        assert!(began.elapsed() >= Duration::from_millis(80));
    }
}
