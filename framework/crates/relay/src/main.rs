//! `facade-mcp`, the relay between a CLI's MCP client and the Facade Framework daemon's MCP server.
//!
//! The CLI starts it and speaks MCP over its standard input and output, one JSON-RPC message per
//! line. The relay passes each line on to the daemon of the selected Facade home,
//! and each line the daemon writes back to its standard output. Where no daemon listens, it runs
//! `facade daemon --detach` from its own folder and connects when Facade Framework is up. It reads only
//! three things of what it passes on: its own hello, the daemon's `closing`, and each line's
//! `id`, by which it keeps the requests that have no response yet, for the next daemon when this
//! one ends or a newer one takes over. Its arguments go into the hello and nothing else.

mod daemon;
mod jsonrpc;
mod lines;
mod perf;
mod relay;
mod socket;
mod startup;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::process::ExitCode;

use crate::daemon::RelayHelloParams;

/// Runs the relay and returns its exit code.
///
/// - 0: its input ended, or could not be read any more, and every request had its response; or
///   its input ended while no daemon was connected.
/// - 1: no Facade home can be found, its standard input cannot be opened, or its
///   standard output cannot be written.
fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    #[cfg(windows)]
    let Some(args) = windows::launch_arguments(args) else {
        return ExitCode::FAILURE;
    };
    let destination = match socket::daemon_socket() {
        Ok(socket) => socket,
        Err(why) => {
            relay::log(
                "error",
                &format!("{why}; set FACADE_HOME in this CLI's MCP settings"),
            );
            return ExitCode::FAILURE;
        }
    };
    let hello = RelayHelloParams {
        args,
        env: std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect(),
        cwd: std::env::current_dir()
            .ok()
            .and_then(|cwd| cwd.into_os_string().into_string().ok()),
        reconnect: false,
    };
    perf::start(&destination.home);
    let code = relay::run(destination, hello);
    perf::finish();
    code
}
