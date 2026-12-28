//! Shared data types, protocols and operating system services for Facade Framework.
//!
//! Each public item has one path. The crate exports the measurement macros at its root.
//!
//! - Protocols — [`api_v1`], [`address`], [`base64`], [`key_input`], [`launch`] and
//!   [`stop_receipt`]
//! - Shared data — [`model`], [`settings`] and [`texts`]
//! - Facade Framework — [`build`], [`paths`], [`install`], [`service`], [`startup`] and [`log`]
//! - Operating system — [`system`], [`process`], [`programs`], [`files`], [`time`], [`task`],
//!   [`sockets`], [`terminal`], [`terminal_lines`] and [`ssh`]
//! - File formats — [`jsonc`] and [`jsonl`]
//! - The person's terminal — [`console`] and [`clipboard`]
//! - Testing and measurement — [`test_points`], [`perf`] and `test_support` (when enabled)

#![warn(missing_docs, unreachable_pub)]

mod bootstrap;
mod platform;
#[allow(
    missing_docs,
    reason = "Adding doc comments here would change the published protocol files"
)]
mod protocol;

#[allow(
    missing_docs,
    reason = "Adding doc comments here would change the published protocol files"
)]
pub mod model;
pub mod settings;
pub mod texts;

pub use bootstrap::service::startup;
pub use bootstrap::ssh;
pub use platform::{
    build, clipboard, console, files, jsonc, jsonl, log, paths, perf, process, programs, sockets,
    system, task, terminal, terminal_lines, test_points,
};
pub use protocol::{address, api_v1, base64, key_input, launch, stop_receipt};

/// Installs and selects Facade Framework's programs in the Facade home, with one folder per build.
pub mod install {
    #[cfg(windows)]
    pub use crate::bootstrap::install::conpty_folder;
    pub use crate::bootstrap::install::{
        HeldPrograms, LegacyStatus, LegacyUpgrade, check_this_build, install_this_build, launcher,
        point_launchers_at, refuse_over_release, run_in_selected_home, select_for_takeover,
        select_if_idle, selected_build, stage_for_takeover,
    };
    pub use crate::bootstrap::installer::{
        UpgradeDownloadFailure, latest_stable, legacy_package_failure, release_build,
        upgrade_command,
    };

    /// Keeps the pre-rename launcher paths working after a successful install or upgrade.
    pub fn repair_legacy_launchers() -> anyhow::Result<Option<LegacyUpgrade>> {
        crate::bootstrap::install::repair_legacy_launchers(
            crate::api_v1::daemon_client::core_active_agents,
        )
    }
}

/// Manages locks, startup and shutdown for the keeper and the daemon in a Facade home.
pub mod service {
    pub use crate::bootstrap::service::{
        Candidate, Locked, Report, Service, ServiceProcess, StartupChannel, StartupReport,
        active_installation_home, alternate_daemon_socket, authenticate_client,
        authenticate_server, close_inherited, create_private_home, installed_facade_home,
        live_holder, lock_home, take_startup_lease, termination_requested,
    };
    #[cfg(windows)]
    pub use crate::bootstrap::start::clean_end_left_newer_build;
    pub use crate::bootstrap::start::{
        KeeperStart, mark_clean_end, outside_desktop, start_daemon, start_keeper,
        start_keeper_for_daemon, take_clean_end,
    };
}

/// Formats and parses timestamps.
pub mod time {
    pub use crate::model::time::{iso_now, iso_time, parse_iso_time};
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
