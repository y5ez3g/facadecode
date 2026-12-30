//! What Facade Framework asks of the operating system: processes, terminals, sockets, private files,
//! the person's console and open-file limits. Each module's public items are the same on every
//! system unless their documentation says otherwise. The code for each system sits beside them.

pub mod build;
pub mod clipboard;
pub mod console;
pub mod files;
pub mod jsonc;
pub mod jsonl;
pub mod log;
pub mod mcp_config;
pub mod paths;
pub mod perf;
pub mod process;
pub mod programs;
pub mod sockets;
pub mod system;
pub mod task;
pub mod terminal;
pub mod terminal_lines;
pub mod test_points;

#[cfg(windows)]
mod io_thread;
#[cfg(windows)]
pub(crate) mod windows_token;
