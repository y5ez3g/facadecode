//! What Facade Framework asks of the operating system: processes, terminals, the services' sockets, locks and
//! start, the installed programs, private files, the person's console and open-file limits. Every
//! branch by system in this crate is here: each module's public items are the same on every system
//! unless their documentation says otherwise, and the code of each system sits beside them.

pub mod clipboard;
pub mod console;
pub mod files;
pub(crate) mod install;
pub(crate) mod limits;
pub mod log;
pub mod paths;
pub mod perf;
pub mod process;
pub(crate) mod programs;
#[cfg(target_os = "macos")]
pub(crate) mod responsibility;
pub(crate) mod service;
pub mod sockets;
pub mod ssh;
pub mod startup;
pub mod system;
pub mod task;
pub mod terminal;
pub mod terminal_lines;
pub mod test_points;

#[cfg(windows)]
mod io_thread;
mod random;
#[cfg(windows)]
mod windows_token;

/// Whether the person reaches this computer over SSH, and so sits at another one.
pub(crate) fn over_ssh() -> bool {
    ["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}
