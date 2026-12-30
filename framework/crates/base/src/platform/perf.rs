//! Performance records of measurement builds.
//!
//! [`now_ns`] is in every build. The rest works only with the `perf` feature: without it,
//! [`perf_mark!`](crate::perf_mark) and [`perf_count!`](crate::perf_count) compile to nothing and
//! evaluate none of their arguments, and [`start`] and [`finish`] do nothing.
//!
//! With the feature, a process that calls [`start`] while `<FACADE_HOME>/perf` exists writes its
//! records to `<FACADE_HOME>/perf/<proc>-<pid>.jsonl`, one JSON object per line:
//!
//! - a mark: `{"ns":123,"proc":"daemon","pid":42,"tid":"main","stage":"c1.typist.enter","key":"m7","n":0}`
//! - a count: `{"ns":123,"proc":"daemon","pid":42,"counter":"spawn.ssh","n":1}`
//!
//! Records collect in memory. A thread of their own writes them every 500 ms, opening the file for
//! each write, and [`finish`] writes the rest; on Unix an exit through `exit` writes them as well.
//! A write ends with the process's allocation totals so far, `alloc.count` and `alloc.bytes`, when
//! the program counts them with [`CountingAlloc`] and they changed. A service calls [`start`] only
//! after it has closed what it inherited, as it starts no thread before that.

/// Nanoseconds on this machine's monotonic clock, the same for every process on it: Linux
/// `CLOCK_MONOTONIC`, macOS `CLOCK_UPTIME_RAW`, Windows `QueryPerformanceCounter`.
#[cfg(unix)]
pub fn now_ns() -> u64 {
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

/// Nanoseconds on this machine's monotonic clock, the same for every process on it: Linux
/// `CLOCK_MONOTONIC`, macOS `CLOCK_UPTIME_RAW`, Windows `QueryPerformanceCounter`.
#[cfg(windows)]
pub fn now_ns() -> u64 {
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

/// Records the moment `stage` of the request `key` (any `Display`; `""` for none), with an
/// optional number `n`. Nothing at all without the `perf` feature.
#[cfg(feature = "perf")]
#[macro_export]
macro_rules! perf_mark {
    ($stage:expr, $key:expr) => {
        $crate::perf::mark($stage, &$key, 0)
    };
    ($stage:expr, $key:expr, $n:expr) => {
        $crate::perf::mark($stage, &$key, ($n) as u64)
    };
}

/// Records the moment `stage` of the request `key` (any `Display`; `""` for none), with an
/// optional number `n`. Nothing at all without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[macro_export]
macro_rules! perf_mark {
    ($stage:expr, $key:expr $(, $n:expr)?) => {
        if false {
            let _ = (&$stage, &$key $(, &$n)?);
        }
    };
}

/// Records `stage` of the request `key` at `ns`, a time [`perf_now!`](crate::perf_now) took
/// before the key was known. Nothing at all without the `perf` feature.
#[cfg(feature = "perf")]
#[macro_export]
macro_rules! perf_mark_at {
    ($ns:expr, $stage:expr, $key:expr) => {
        $crate::perf::mark_at($ns, $stage, &$key, 0)
    };
}

/// Records `stage` of the request `key` at `ns`, a time [`perf_now!`](crate::perf_now) took
/// before the key was known. Nothing at all without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[macro_export]
macro_rules! perf_mark_at {
    ($ns:expr, $stage:expr, $key:expr) => {
        if false {
            let _ = (&$ns, &$stage, &$key);
        }
    };
}

/// [`now_ns`] in a measurement build, for a later [`perf_mark_at!`](crate::perf_mark_at); 0
/// without the `perf` feature, which reads no clock.
#[cfg(feature = "perf")]
#[macro_export]
macro_rules! perf_now {
    () => {
        $crate::perf::now_ns()
    };
}

/// [`now_ns`] in a measurement build, for a later [`perf_mark_at!`](crate::perf_mark_at); 0
/// without the `perf` feature, which reads no clock.
#[cfg(not(feature = "perf"))]
#[macro_export]
macro_rules! perf_now {
    () => {
        0u64
    };
}

/// Counts the thread it runs in: `thread.start` now and `thread.stop` when the enclosing block
/// ends. Nothing at all without the `perf` feature.
#[cfg(feature = "perf")]
#[macro_export]
macro_rules! perf_thread {
    () => {
        let _perf_thread = $crate::perf::ThreadCount::start();
    };
}

/// Counts the thread it runs in: `thread.start` now and `thread.stop` when the enclosing block
/// ends. Nothing at all without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[macro_export]
macro_rules! perf_thread {
    () => {};
}

/// The key of a message's records, `m<number>` as its ID is written.
pub struct MessageKey(pub u64);

impl std::fmt::Display for MessageKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "m{}", self.0)
    }
}

/// Adds `n` to `counter`, as one record. Nothing at all without the `perf` feature.
#[cfg(feature = "perf")]
#[macro_export]
macro_rules! perf_count {
    ($counter:expr, $n:expr) => {
        $crate::perf::count($counter, ($n) as u64)
    };
}

/// Adds `n` to `counter`, as one record. Nothing at all without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[macro_export]
macro_rules! perf_count {
    ($counter:expr, $n:expr) => {
        if false {
            let _ = (&$counter, &$n);
        }
    };
}

#[cfg(feature = "perf")]
pub use records::{
    CountingAlloc, ThreadCount, count, finish, mark, mark_at, start, thread_started, thread_stopped,
};

/// Starts the records of this process, named `proc` (`shell`, `daemon`, `keeper`, `serve`,
/// `relay` or `hook`). Nothing without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[inline(always)]
pub fn start(_proc: &'static str) {}

/// Writes the records still in memory. Nothing without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[inline(always)]
pub fn finish() {}

/// Counts a thread that starts, for tokio's `on_thread_start`. Nothing without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[inline(always)]
pub fn thread_started() {}

/// Counts a thread that stops, for tokio's `on_thread_stop`. Nothing without the `perf` feature.
#[cfg(not(feature = "perf"))]
#[inline(always)]
pub fn thread_stopped() {}

#[cfg(feature = "perf")]
mod records {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::fmt::{Display, Write as _};
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use std::time::Duration;

    const FLUSH_EVERY: Duration = Duration::from_millis(500);

    struct Sink {
        proc: &'static str,
        pid: u32,
        pending: Mutex<String>,
        /// The records' file, opened for each write.
        file: Mutex<PathBuf>,
    }

    static SINK: OnceLock<Sink> = OnceLock::new();
    static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
    static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
    /// The allocation count last written, so that an idle process writes no new totals.
    static ALLOC_WRITTEN: AtomicU64 = AtomicU64::new(u64::MAX);

    /// Starts the records of this process, named `proc`, when `<FACADE_HOME>/perf` exists. Later
    /// calls do nothing.
    pub fn start(proc: &'static str) {
        let Ok(home) = crate::platform::paths::facade_home() else {
            return;
        };
        let folder = home.join("perf");
        if !folder.is_dir() || SINK.get().is_some() {
            return;
        }
        let pid = std::process::id();
        let file = folder.join(format!("{proc}-{pid}.jsonl"));
        let sink = Sink {
            proc,
            pid,
            pending: Mutex::new(String::with_capacity(64 * 1024)),
            file: Mutex::new(file),
        };
        if SINK.set(sink).is_err() {
            return;
        }
        mark("proc.start", &"", 0);
        let _ = std::thread::Builder::new()
            .name("facade-perf".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(FLUSH_EVERY);
                    finish();
                }
            });
        #[cfg(unix)]
        {
            extern "C" fn at_exit() {
                finish();
            }
            // SAFETY: registers a function without arguments that does not unwind.
            unsafe { libc::atexit(at_exit) };
        }
    }

    /// Writes the records still in memory, then the allocation totals.
    pub fn finish() {
        let Some(sink) = SINK.get() else {
            return;
        };
        let mut text = std::mem::take(&mut *lock(&sink.pending));
        let ns = super::now_ns();
        let (count, bytes) = (
            ALLOC_COUNT.load(Ordering::Relaxed),
            ALLOC_BYTES.load(Ordering::Relaxed),
        );
        if ALLOC_WRITTEN.swap(count, Ordering::Relaxed) != count {
            for (counter, n) in [("alloc.count", count), ("alloc.bytes", bytes)] {
                let _ = writeln!(
                    text,
                    r#"{{"ns":{ns},"proc":"{}","pid":{},"counter":"{counter}","n":{n}}}"#,
                    sink.proc, sink.pid
                );
            }
        }
        if text.is_empty() {
            return;
        }
        let path = lock(&sink.file);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&*path)
        {
            let _ = file.write_all(text.as_bytes());
        }
    }

    /// Records the moment `stage` of the request `key`.
    pub fn mark(stage: &'static str, key: &dyn Display, n: u64) {
        mark_at(super::now_ns(), stage, key, n);
    }

    /// Records `stage` of the request `key` at `ns`.
    pub fn mark_at(ns: u64, stage: &'static str, key: &dyn Display, n: u64) {
        let Some(sink) = SINK.get() else {
            return;
        };
        let key = key.to_string();
        let thread = std::thread::current();
        let tid = thread.name().unwrap_or("unnamed");
        let mut pending = lock(&sink.pending);
        let _ = write!(
            pending,
            r#"{{"ns":{ns},"proc":"{}","pid":{},"tid":"#,
            sink.proc, sink.pid
        );
        quoted(&mut pending, tid);
        pending.push_str(r#","stage":"#);
        quoted(&mut pending, stage);
        pending.push_str(r#","key":"#);
        quoted(&mut pending, &key);
        let _ = writeln!(pending, r#","n":{n}}}"#);
    }

    /// Adds `n` to `counter`, as one record.
    pub fn count(counter: &'static str, n: u64) {
        let Some(sink) = SINK.get() else {
            return;
        };
        let ns = super::now_ns();
        let mut pending = lock(&sink.pending);
        let _ = write!(
            pending,
            r#"{{"ns":{ns},"proc":"{}","pid":{},"counter":"#,
            sink.proc, sink.pid
        );
        quoted(&mut pending, counter);
        let _ = writeln!(pending, r#","n":{n}}}"#);
    }

    /// Counts a thread that starts.
    pub fn thread_started() {
        count("thread.start", 1);
    }

    /// Counts a thread that stops.
    pub fn thread_stopped() {
        count("thread.stop", 1);
    }

    /// A thread's count: `thread.start` when made, `thread.stop` when dropped.
    pub struct ThreadCount(());

    impl ThreadCount {
        /// Counts one thread start. Dropping the returned value counts one thread exit.
        pub fn start() -> ThreadCount {
            thread_started();
            ThreadCount(())
        }
    }

    impl Drop for ThreadCount {
        fn drop(&mut self) {
            thread_stopped();
        }
    }

    fn quoted(into: &mut String, text: &str) {
        match serde_json::to_string(text) {
            Ok(json) => into.push_str(&json),
            Err(_) => into.push_str("\"\""),
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The system allocator, counting each allocation and its bytes. A measurement build's
    /// program installs it with `#[global_allocator]`.
    pub struct CountingAlloc;

    // SAFETY: every call passes to the system allocator unchanged.
    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
            // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
            // SAFETY: the caller's layout, as `GlobalAlloc::alloc_zeroed` requires.
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: `ptr` came from this allocator with `layout`.
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
            // SAFETY: `ptr` came from this allocator with `layout`; the caller checked `new_size`.
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }
}
