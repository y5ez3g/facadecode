//! Devin.
//!
//! The runs in a folder share one MCP server in the project's personal MCP file ([`ProjectEntry`]).
//! Devin is started as its program is found, and its own reports are taken as they are.

mod launch;
mod session;

use std::path::{Path, PathBuf};

use facade_base::model::error::ErrorBody;
use facade_base::process::executable;
use facade_base::system::{SYSTEM, System, env_var, home_folder_in};
use facade_kernel::interface::hooks::HookHost;
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::{
    NativeRelay, ProjectEntries, ProjectEntry, RecoveredProject, RelayOwner, Tools, shared_entry,
};
use facade_kernel::interface::{Env, Profile, Program};
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {
    /// On Windows, the variable that names the folder that the configuration folder is in.
    windows_config_home: String,
}

impl Program for Driver {}

impl Reading for Driver {}

impl Tools for Driver {
    /// Checks that Devin's MCP host started the relay. The host is a second process running the
    /// same executable as the CLI.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        let image = |process| executable(process).ok().flatten();
        Ok(match relay.helpers {
            [host] if image(host).is_some_and(|host| image(relay.cli) == Some(host)) => {
                RelayOwner::Run
            }
            _ => RelayOwner::Other,
        })
    }

    fn recover(
        &self,
        _: &Profile,
        _: Option<&Path>,
        program: &str,
        host: HookHost<'_>,
    ) -> RecoveredProject {
        RecoveredProject {
            entries: ProjectEntries {
                tools: host.home.map(|home| project_entry(program, home)),
                session: None,
            },
            uses_legacy_project: false,
        }
    }
}

impl Driver {
    /// The variable that names the folder that Devin's configuration folder is in.
    fn config_home_variable(&self) -> &str {
        match SYSTEM {
            System::Unix => "XDG_CONFIG_HOME",
            System::Windows => &self.windows_config_home,
        }
    }

    /// Devin's configuration folder in `environment`, where it keeps the person's configuration.
    fn config_dir(&self, environment: &Env) -> Option<PathBuf> {
        let named = env_var(environment, self.config_home_variable()).map(PathBuf::from);
        let (named, default) = match SYSTEM {
            System::Unix => (named.filter(|folder| folder.is_absolute()), ".config"),
            System::Windows => (
                named.filter(|folder| !folder.as_os_str().is_empty()),
                r"AppData\Roaming",
            ),
        };
        let root = named.or_else(|| Some(home_folder_in(environment)?.join(default)))?;
        Some(root.join("devin"))
    }
}

/// The project's personal MCP file, which holds the server a folder's runs share.
const PROJECT_ENTRY_FILE: &str = ".devin/mcp_config.local.json";

/// The entry the Devin runs of `program` and `home` in a folder share. Devin passes its environment, with
/// the run's credential, to the servers it starts in-process.
fn project_entry(program: &str, home: &str) -> ProjectEntry {
    shared_entry(program, home, |server, _| {
        ProjectEntry::json(PROJECT_ENTRY_FILE, server)
    })
}

/// The object at `key` in `value`, added where it is missing; `place` names `value` in an error.
fn object_at<'a>(
    value: &'a mut Value,
    key: &str,
    place: &str,
) -> Result<&'a mut Map<String, Value>, String> {
    value
        .as_object_mut()
        .ok_or_else(|| format!("{place} is not an object"))?
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("{place} has a {key} value that is not an object"))
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_kernel::interface::tools::RelayOwner;

    use crate::test_support::{
        built_in, own_process, read_state, relay_owner, waits_without_its_composer, written,
    };

    /// Checks that the relay belongs to the run only if a second process running the Devin
    /// executable started it (SEC-25).
    #[test]
    fn a_relay_is_the_run_s_only_below_devin_s_own_host() {
        let own = own_process();
        for (helpers, owner) in [
            (&[own.clone()][..], RelayOwner::Run),
            (&[], RelayOwner::Other),
            (&[own.clone(), own.clone()], RelayOwner::Other),
        ] {
            assert_eq!(
                relay_owner("devin", helpers, None, None),
                owner,
                "{helpers:?}"
            );
        }
    }

    /// MSG-48. Devin 3000.15.14 also uses its input prompt in the transcript.
    #[test]
    fn msg_48_devin_history_alone_does_not_mean_idle() {
        let cli = built_in("devin");
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        screen.feed("❭ 📨 Message m10 from command line\r\n  hello\r\n".as_bytes());
        assert_eq!(read_state(cli, &screen.view().into()), None);
    }

    /// MSG-48. Devin 3000.15.14 and 3000.18.13 add a count to the line that shows while they work.
    #[test]
    fn msg_48_devin_works_with_or_without_a_count_after_its_hint() {
        let border = "─".repeat(120);
        for (end, state) in [
            ("", "working"),
            (" · (2c)", "working"),
            (" · (3769c)", "working"),
            (" · as the manual says", "idle"),
        ] {
            let mut screen = facade_screen::Screen::new(120, 30, 0);
            let line = format!("⡆⠀ Thinking · 0s (esc twice to interrupt){end}");
            let input = format!("{border}\r\n❭ Guide Devin while it works\r\n{border}");
            screen.feed(format!("{line}\r\n{input}").as_bytes());
            let read = read_state(built_in("devin"), &screen.view().into());
            assert_eq!(written(read), state, "{line}");
        }
    }

    #[test]
    fn msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait() {
        let border = "─".repeat(60);
        waits_without_its_composer("devin", " Log in to Devin", WaitKind::Auth, &border);
    }
}
