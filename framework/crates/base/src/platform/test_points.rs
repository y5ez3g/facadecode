//! Lets scenario tests pause the program, record when it reaches a given point, simulate a failure
//! or change a time limit. These controls require debug assertions.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::paths::framework_folder;
use super::task::blocking_in_place;

/// `framework/<name>`, where there is a home.
fn test_file(name: &str) -> Option<PathBuf> {
    Some(framework_folder().ok()?.join(name))
}

/// Makes the file `framework/<marker>`, and returns `framework/` where this call made it first.
fn first_to_reach(marker: &str) -> Option<PathBuf> {
    let path = test_file(marker)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    path.parent().map(Path::to_path_buf)
}

/// In a debug build, stops this process the first time it reaches `point` in this
/// home, where `FACADE_TEST_PAUSE_AT` names that point. A scenario test stops a service at an exact
/// step this way; the file `framework/paused-at-<point>` shows it got there.
pub fn pause_for_test(point: &str) {
    let wanted = || std::env::var_os("FACADE_TEST_PAUSE_AT").is_some_and(|at| at == point);
    if cfg!(debug_assertions) && wanted() && first_to_reach(&format!("paused-at-{point}")).is_some()
    {
        stop_self();
    }
}

/// In a debug build where `FACADE_TEST_GATES` is set, marks that this process reached `point`, by
/// the file `framework/reached-<point>`, and goes on.
pub fn mark_for_test(point: &str) {
    if !cfg!(debug_assertions) || std::env::var_os("FACADE_TEST_GATES").is_none() {
        return;
    }
    if let Some(marker) = test_file(&format!("reached-{point}")) {
        let _ = File::create(marker);
    }
}

/// In a debug build where `FACADE_TEST_GATES` lists `point`, holds the calling thread the first
/// time it reaches it, marked by `framework/reached-<point>`, until the test makes
/// `framework/release-<point>`. Blocks as [`blocking_in_place`] does.
pub fn gate_for_test(point: &str) {
    let listed = || {
        let gates = std::env::var("FACADE_TEST_GATES");
        gates.is_ok_and(|gates| gates.split(',').any(|gate| gate == point))
    };
    if !cfg!(debug_assertions) || !listed() {
        return;
    }
    blocking_in_place(|| {
        let Some(framework) = first_to_reach(&format!("reached-{point}")) else {
            return;
        };
        let release = framework.join(format!("release-{point}"));
        while !release.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

/// Whether a test asked for a fault or a hold by making the file `framework/<name>`.
#[cfg(debug_assertions)]
pub fn failing_for_test(name: &str) -> bool {
    test_file(name).is_some_and(|file| file.exists())
}

/// Reads a test time limit from the environment variable specified by `name` and converts
/// milliseconds to a `Duration`. Returns `None` if the value is missing or invalid. With debug
/// assertions disabled, returns `None` without reading the variable.
pub fn time_for_test(name: &str) -> Option<Duration> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let ms = std::env::var(name).ok()?.parse().ok()?;
    Some(Duration::from_millis(ms))
}

/// Stops this process, as a debugger or SIGSTOP would, until a test lets it go on.
#[cfg(unix)]
fn stop_self() {
    let _ = nix::sys::signal::raise(nix::sys::signal::Signal::SIGSTOP);
}

/// Suspends this process, as SIGSTOP does on Unix, until a test lets it go on.
#[cfg(windows)]
fn stop_self() {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtSuspendProcess(process: HANDLE) -> i32;
    }
    // SAFETY: suspends every thread of this process, this one too, until it is resumed.
    unsafe { NtSuspendProcess(GetCurrentProcess()) };
}
