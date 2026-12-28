//! Performance records of measurement builds, as `facade_base::perf` writes them; the relay keeps
//! its own copy to stay without Base. Without the `perf` feature, [`perf_mark!`] compiles to
//! nothing and evaluates none of its arguments, and [`start`] and [`finish`] do nothing.
//!
//! With the feature, a relay whose Facade home has a `perf` folder when it starts writes its
//! records to `<home>/perf/relay-<pid>.jsonl`: every 500 ms from a thread of its own, and at
//! [`finish`]. It counts no allocations.

/// Records the moment `stage` of the request `key` (any `Display`; `""` for none).
#[cfg(feature = "perf")]
macro_rules! perf_mark {
    ($stage:expr, $key:expr) => {
        $crate::perf::mark($stage, &$key)
    };
}

/// Records the moment `stage` of the request `key` (any `Display`; `""` for none).
#[cfg(not(feature = "perf"))]
macro_rules! perf_mark {
    ($stage:expr, $key:expr) => {
        if false {
            let _ = (&$stage, &$key);
        }
    };
}

pub(crate) use perf_mark;

#[cfg(feature = "perf")]
pub(crate) use records::{finish, mark, start};

/// The agent whose CLI started this relay, `FACADE_AGENT`, as the key of its start's records; empty
/// for a guest. Read only where a mark is taken.
pub(crate) fn agent() -> String {
    std::env::var("FACADE_AGENT").unwrap_or_default()
}

/// Starts the records of this relay. Nothing without the `perf` feature.
#[cfg(not(feature = "perf"))]
pub(crate) fn start(_home: &std::path::Path) {}

/// Writes the records still in memory. Nothing without the `perf` feature.
#[cfg(not(feature = "perf"))]
pub(crate) fn finish() {}

#[cfg(feature = "perf")]
mod records {
    use std::fmt::{Display, Write as _};
    use std::fs::File;
    use std::io::Write as _;
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
    use std::time::Duration;

    #[cfg(all(unix, not(target_os = "macos")))]
    use crate::unix::monotonic_now;
    #[cfg(windows)]
    use crate::windows::monotonic_now;

    struct Sink {
        pid: u32,
        pending: Mutex<String>,
        file: Mutex<File>,
    }

    static SINK: OnceLock<Sink> = OnceLock::new();

    /// Nanoseconds on the clock of `facade_base::perf::now_ns`.
    fn now_ns() -> u64 {
        #[cfg(target_os = "macos")]
        {
            use nix::time::{ClockId, clock_gettime};
            let Ok(time) = clock_gettime(ClockId::from_raw(nix::libc::CLOCK_UPTIME_RAW)) else {
                return 0;
            };
            let seconds = u64::try_from(time.tv_sec()).unwrap_or(0);
            let nanos = u64::try_from(time.tv_nsec()).unwrap_or(0);
            seconds.saturating_mul(1_000_000_000).saturating_add(nanos)
        }
        #[cfg(not(target_os = "macos"))]
        monotonic_now()
    }

    /// Starts the records of this relay when `<home>/perf` exists.
    pub(crate) fn start(home: &Path) {
        let folder = home.join("perf");
        if !folder.is_dir() {
            return;
        }
        let pid = std::process::id();
        let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(format!("relay-{pid}.jsonl")))
        else {
            return;
        };
        let sink = Sink {
            pid,
            pending: Mutex::new(String::new()),
            file: Mutex::new(file),
        };
        if SINK.set(sink).is_err() {
            return;
        }
        mark("proc.start", &"");
        let _ = std::thread::Builder::new()
            .name("facade-perf".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(Duration::from_millis(500));
                    finish();
                }
            });
    }

    /// Writes the records still in memory.
    pub(crate) fn finish() {
        let Some(sink) = SINK.get() else {
            return;
        };
        let text = std::mem::take(&mut *lock(&sink.pending));
        if !text.is_empty() {
            let _ = lock(&sink.file).write_all(text.as_bytes());
        }
    }

    /// Records the moment `stage` of the request `key`.
    pub(crate) fn mark(stage: &'static str, key: &dyn Display) {
        let Some(sink) = SINK.get() else {
            return;
        };
        let ns = now_ns();
        let key = key.to_string();
        let thread = std::thread::current();
        let tid = thread.name().unwrap_or("unnamed");
        let mut pending = lock(&sink.pending);
        let _ = write!(
            pending,
            r#"{{"ns":{ns},"proc":"relay","pid":{},"tid":"#,
            sink.pid
        );
        quoted(&mut pending, tid);
        pending.push_str(r#","stage":"#);
        quoted(&mut pending, stage);
        pending.push_str(r#","key":"#);
        quoted(&mut pending, &key);
        pending.push_str(",\"n\":0}\n");
    }

    fn quoted(into: &mut String, text: &str) {
        match serde_json::to_string(text) {
            Ok(json) => into.push_str(&json),
            Err(_) => into.push_str("\"\""),
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
