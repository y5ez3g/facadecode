//! Shared helpers for rendering output at a fixed time and trimming padding from the last column.

use std::time::{Duration, SystemTime};

/// The one current time of a rendering: 2026-11-17 23:22:01 UTC.
pub fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_794_957_721)
}

/// Seconds before the rendering, in protocol time.
pub fn before(seconds: u64) -> String {
    facade_base::time::iso_time(now() - Duration::from_secs(seconds))
}

/// Remove the last column's padding from each line.
pub fn trimmed(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}
