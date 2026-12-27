//! The clock of performance records: monotonic and system-wide, so records of different
//! processes on one machine line up. Linux reads `CLOCK_MONOTONIC`, macOS `CLOCK_UPTIME_RAW` (the
//! clock of Rust's `Instant` there), Windows `QueryPerformanceCounter`.

/// Nanoseconds on this machine's monotonic clock.
#[cfg(unix)]
pub(crate) fn now_ns() -> u64 {
    #[cfg(target_os = "macos")]
    const CLOCK: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
    #[cfg(not(target_os = "macos"))]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
    // SAFETY: an all-zero timespec is valid.
    let mut now: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: clock_gettime writes one timespec, for a clock every supported system has.
    unsafe { libc::clock_gettime(CLOCK, &mut now) };
    (now.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(now.tv_nsec as u64)
}

/// Nanoseconds on this machine's monotonic clock.
#[cfg(windows)]
pub(crate) fn now_ns() -> u64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut count, mut frequency) = (0i64, 0i64);
    // SAFETY: both calls write one i64 through the pointer they take.
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut frequency);
    }
    let count = u128::try_from(count).unwrap_or(0);
    let frequency = u128::try_from(frequency).unwrap_or(1).max(1);
    u64::try_from(count * 1_000_000_000 / frequency).unwrap_or(u64::MAX)
}
