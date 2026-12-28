//! What Facade Framework asks of the operating system: processes, terminals, the services' sockets, locks and
//! start, the installed programs, private files, the person's console and open-file limits. Every
//! branch by system in this crate is here: each module's public items are the same on every system
//! unless their documentation says otherwise, and the code of each system sits beside them.

pub mod clipboard;
pub mod console;
pub mod files;
pub(crate) mod install;
pub mod jsonc;
pub mod jsonl;
pub mod log;
pub mod paths;
pub mod perf;
pub mod process;
pub mod programs;
pub(crate) mod service;
pub mod sockets;
pub mod ssh;
pub(crate) mod start;
pub mod system;
pub mod task;
pub mod terminal;
pub mod terminal_lines;
pub mod test_points;

#[cfg(windows)]
mod io_thread;
#[cfg(windows)]
mod windows_token;
