//! Reads the monotonic clock on macOS and Linux and counts unread bytes on standard input after a reconnect.

#![allow(
    unsafe_code,
    reason = "The relay calls `ioctl` to count unread bytes on standard input"
)]

use std::fs::File;
use std::io::{self, Seek};
use std::os::fd::AsRawFd;

use nix::time::{ClockId, clock_gettime};
use nix::{errno::Errno, libc};

/// Counts unread bytes once. The relay is the only reader of the CLI's stdin stream.
pub(crate) fn ready_input_bytes(input: &mut File) -> io::Result<usize> {
    let metadata = input.metadata()?;
    if metadata.is_file() {
        let remaining = metadata.len().saturating_sub(input.stream_position()?);
        return Ok(usize::try_from(remaining).unwrap_or(usize::MAX));
    }

    let mut bytes: libc::c_int = 0;
    loop {
        // SAFETY: input is open, and FIONREAD writes a single int at the supplied pointer.
        if unsafe { libc::ioctl(input.as_raw_fd(), libc::FIONREAD, &raw mut bytes) } == 0 {
            return Ok(usize::try_from(bytes).unwrap_or_default());
        }
        if Errno::last() != Errno::EINTR {
            // Descriptors without FIONREAD support are read by the normal poll loop.
            return Ok(0);
        }
    }
}

/// The local daemon's monotonic clock, in nanoseconds on the same clock.
pub(crate) fn monotonic_now() -> u64 {
    let Ok(now) = clock_gettime(ClockId::CLOCK_MONOTONIC) else {
        return 0;
    };
    let seconds = u64::try_from(now.tv_sec()).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec()).unwrap_or(0);
    seconds.saturating_mul(1_000_000_000).saturating_add(nanos)
}
