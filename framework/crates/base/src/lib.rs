//! Shared data types, protocols and operating system services for Facade Framework.
//!
//! Each public item has one path. The crate exports the measurement macros at its root.
//!
//! - Protocols — [`api_v1`], [`address`] and [`base64`]
//! - Shared data — [`model`], [`settings`], [`texts`], [`key_input`] and [`stop_receipt`]
//! - Facade Framework — [`build`], [`paths`], [`install`], [`launch`], [`service`], [`startup`]
//!   and [`log`]
//! - Operating system — [`system`], [`process`], [`programs`], [`files`], [`time`], [`task`],
//!   [`sockets`], [`terminal`], [`terminal_lines`] and [`ssh`]
//! - The person's terminal — [`console`] and [`clipboard`]
//! - Testing and measurement — [`test_points`], [`perf`] and `test_support` (when enabled)

#![warn(unreachable_pub)]

mod line;
mod platform;
mod protocol;
mod space;

pub mod build;
pub mod key_input;
pub mod launch;
pub mod model;
pub mod settings;
pub mod stop_receipt;
pub mod texts;
pub mod time;

pub use platform::{
    clipboard, console, files, log, paths, perf, process, sockets, ssh, startup, system, task,
    terminal, terminal_lines, test_points,
};
pub use protocol::{address, api_v1, base64};

/// Installs and selects Facade Framework's programs in the Facade home, with one folder per build.
pub mod install {
    pub use crate::platform::install::{
        UpgradeDownloadFailure, latest_stable, legacy_package_failure, release_build,
        upgrade_command,
    };
    #[cfg(windows)]
    pub use crate::platform::programs::conpty_folder;
    pub use crate::platform::programs::{
        HeldPrograms, LegacyStatus, LegacyUpgrade, check_this_build, install_this_build,
        is_copied_relay, launcher, point_launchers_at, refuse_over_release, run_in_selected_home,
        select_for_takeover, select_if_idle, selected_build, stage_for_takeover,
    };

    /// Keeps the pre-rename launcher paths working after a successful install or upgrade.
    pub fn repair_legacy_launchers() -> anyhow::Result<Option<LegacyUpgrade>> {
        crate::platform::programs::repair_legacy_launchers(
            crate::api_v1::daemon_client::core_active_agents,
        )
    }
}

/// Locates executables and builds commands.
pub mod programs {
    pub use crate::platform::programs::{
        command, direct_command, display_command, has_native_executable_header, on_path,
        program_name, program_of, runnable,
    };
    #[cfg(windows)]
    pub use crate::platform::programs::{is_batch_command, quoted_command};
}

/// Manages locks, startup and shutdown for the keeper and the daemon in a Facade home.
pub mod service {
    #[cfg(windows)]
    pub use crate::platform::programs::clean_end_left_newer_build;
    pub use crate::platform::programs::{
        KeeperStart, mark_clean_end, outside_desktop, start_daemon, start_keeper,
        start_keeper_for_daemon, take_clean_end,
    };
    pub use crate::platform::service::{
        Candidate, Locked, Report, RestartBackoff, Service, ServiceProcess, StartupChannel,
        StartupReport, active_installation_home, alternate_daemon_socket, authenticate_client,
        authenticate_server, close_inherited, create_private_home, installed_facade_home,
        live_holder, lock_home, take_startup_lease, termination_requested,
    };
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
