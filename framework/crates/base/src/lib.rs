//! What Facade Framework's programs share.
//!
//! - Daemon and keeper messages, framing and the blocking daemon client ([`api_v1`]).
//! - Agent, machine, message, terminal and error data ([`model`]).
//! - What differs between operating systems: which one this is, watching processes, terminals,
//!   the services' sockets and start, installing programs, private files and the person's
//!   console ([`system`], [`unix_process`], [`terminal`], [`terminal_lines`], [`sockets`],
//!   [`service`], [`programs`], [`files`], [`console`], [`paths`]).
//! - The settings file ([`settings`]), and the texts a model reads ([`instructions`], [`tools`]).
//! - Here: which build this is, the Facade home, timestamps and the log line, and the records
//!   of measurement builds ([`perf`]).

mod build;
mod line;
mod platform;
mod protocol;
mod texts;
mod whitespace;

pub mod key_input;
pub mod log;
pub mod model;
pub mod paths;
pub mod perf;
pub mod process;
pub mod settings;
pub mod start;
pub mod stop_receipt;
pub mod time;

pub use build::{
    TEST_BUILD_SUFFIX, VERSION, build_id, build_time, build_version, compare_builds,
    is_framework_build, legacy_handover_build, needs_own_home, take_test_build, takes_over,
    this_program, version, version_of,
};
pub use platform::modules::*;
pub use protocol::{address, api_v1, base64, jsonrpc, operations};
pub use texts::{instructions, outside_desktop_warning, outside_desktop_warning_for_agents, tools};

/// Eight random bytes from the operating system, for keys and names nobody may guess. Panics if
/// the system cannot give them, which a supported system never fails to, as the standard library
/// does for its own keys.
pub fn random_u64() -> u64 {
    platform::random_u64()
}

#[cfg(test)]
#[test]
fn two_random_numbers_differ() {
    assert_ne!(random_u64(), random_u64());
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
