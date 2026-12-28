//! Configures the MCP server and session hook that Grok Build runs share in a project. Neither
//! entry names a run, so the hook checks its process ancestry to identify the run.

use std::path::{Path, PathBuf};

use facade_base::model::error::ErrorBody;
use facade_base::process::{ProcessIdentity, executable, own_identity, parent_identity};
use facade_base::programs::{encoded_powershell, powershell_word, program_name, shell_word};
use facade_base::system::{SYSTEM, System};
use facade_kernel::interface::Profile;
use facade_kernel::interface::hooks::{Hook, HookHost, HookOutcome, session_start};
use facade_kernel::interface::mcp::{RUN_TOKEN, SERVER};
use facade_kernel::interface::session::SessionChange;
use facade_kernel::interface::tools::{
    NativeRelay, ProjectEntries, ProjectEntry, RecoveredProject, RelayOwner, Tools, shared_entry,
};
use serde_json::json;

use super::Driver;

impl Tools for Driver {
    /// Accepts a session report from the shared project hook only if the hook's nearest Grok Build
    /// ancestor is the run's recorded CLI process (LIFE-48).
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        let outcome = session_start(hook);
        if outcome.session == SessionChange::Ignore || !runs_in(hook.run_process) {
            return HookOutcome::default();
        }
        outcome
    }

    /// Treats a relay without a run credential as part of this run only if Grok Build started it
    /// directly.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(match relay.helpers {
            [] => RelayOwner::Run,
            _ => RelayOwner::Other,
        })
    }

    fn recover(
        &self,
        profile: &Profile,
        _: Option<&Path>,
        program: &str,
        host: HookHost<'_>,
    ) -> RecoveredProject {
        RecoveredProject {
            entries: ProjectEntries {
                tools: host.home.map(|home| project_entry(program, home)),
                session: Some(session_entry(profile, host)),
            },
            uses_legacy_project: false,
        }
    }
}

/// The project file that holds the server the runs in a folder share.
pub(super) const PROJECT_ENTRY_FILE: &str = ".grok/config.toml";

/// Where the project file holds the server the runs in a folder share.
const TABLE: &[&str] = &["mcp_servers", SERVER];

/// The `[mcp_servers.facade]` table the runs of `program` in a folder share. Grok Build gives a
/// project server only the variables its table lists, so the table passes the run's credential as a
/// reference to Grok Build's own, `${NAME}`, beside the Facade home. Earlier versions passed the
/// home as a reference too.
pub(super) fn project_entry(program: &str, home: &str) -> ProjectEntry {
    shared_entry(program, home, |mut server, home| {
        server["env"] = json!({
            RUN_TOKEN: format!("${{{RUN_TOKEN}}}"),
            "FACADE_HOME": home.unwrap_or("${FACADE_HOME}"),
        });
        ProjectEntry::toml(PROJECT_ENTRY_FILE, TABLE, server)
    })
}

/// LIFE-48: one native hook shared by the runs in the project. Its command holds no run identity;
/// the hook verifies the closest CLI process before resolving the current run's session file.
pub(super) fn session_entry(profile: &Profile, host: HookHost<'_>) -> ProjectEntry {
    let entry = |host| {
        let command = session_hook(&profile.catalog.cli, host);
        ProjectEntry::session_hook(
            ".grok/hooks/facade.json",
            json!({ "hooks": { "SessionStart": [{ "hooks": [{
                "type": "command", "command": command,
            }] }] } }),
        )
    };
    entry(host).or_earlier([entry(HookHost { home: None, ..host })])
}

/// Builds the command that reports a session. Commands from earlier versions omit the Facade home.
fn session_hook(cli: &str, HookHost { facade, home }: HookHost<'_>) -> String {
    match SYSTEM {
        System::Unix => {
            let home = home.map(|home| format!(" --home {}", shell_word(home)));
            let (facade, home) = (shell_word(facade), home.unwrap_or_default());
            format!("{facade} hook session-start --cli {cli}{home}")
        }
        System::Windows => {
            let home = home.map(|home| format!(" '--home' {}", powershell_word(home)));
            let (facade, home) = (powershell_word(facade), home.unwrap_or_default());
            encoded_powershell(&format!(
                "& {facade} 'hook' 'session-start' '--cli' '{cli}'{home}; exit $LASTEXITCODE"
            ))
        }
    }
}

/// Whether the hook's nearest Grok Build ancestor matches the PID and birth identity returned by
/// `run_process`. An inherited `FACADE_AGENT` identifies only a candidate run.
fn runs_in(run_process: &dyn Fn() -> Option<ProcessIdentity>) -> bool {
    let Some(run) = run_process() else {
        return false;
    };
    let Some(image) = executable(&run).ok().flatten() else {
        return false;
    };
    let Ok(mut child) = own_identity() else {
        return false;
    };
    let parents = std::iter::from_fn(|| {
        let parent = parent_identity(&child).ok().flatten()?;
        let image = executable(&parent).ok().flatten();
        child = parent.clone();
        Some((parent, image))
    });
    closest_is_run(&run, &image, parents)
}

/// Whether the nearest Grok Build process in `parents` is `run`. The search starts at the hook's
/// parent. It recognizes the executable at `managed_image` under any name and any executable named
/// `grok`. It stops if it cannot determine an ancestor's executable.
fn closest_is_run(
    run: &ProcessIdentity,
    managed_image: &Path,
    parents: impl IntoIterator<Item = (ProcessIdentity, Option<PathBuf>)>,
) -> bool {
    for (process, image) in parents {
        let Some(image) = image else { return false };
        if image == managed_image || program_name(&image) == "grok" {
            return process == *run;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::config::toml_string;

    use super::*;
    use crate::test_support::owns_only_direct_relays;

    /// Checks that a relay without a run credential belongs to the run only if Grok Build started it
    /// directly (SEC-25).
    #[test]
    fn only_a_relay_that_it_started_directly_is_the_run_s() {
        owns_only_direct_relays("grok");
    }

    /// SEC-42, START-67: the table names the home. A table that an earlier version left in a
    /// project, with a reference to the variable, is this home's too and comes out byte for byte.
    #[test]
    fn start_67_the_project_table_names_the_home_and_knows_what_earlier_versions_wrote() {
        let entry = project_entry("/opt/facade/bin/facade-mcp", "/home/.facade");
        let file = Path::new(PROJECT_ENTRY_FILE);
        let written = std::iter::once((entry.clone(), "/home/.facade"));
        for (entry, home) in written.chain(entry.earlier().map(|one| (one, "${FACADE_HOME}"))) {
            let value = entry.value();
            let args: Vec<String> = value["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| toml_string(arg.as_str().unwrap()))
                .collect();
            let before = format!(
                "[mcp_servers.facade]\ncommand = {}\nargs = [{}]\nenv = {{ FACADE_RUN_TOKEN = \
                 \"${{FACADE_RUN_TOKEN}}\", FACADE_HOME = \"{home}\" }}\n",
                toml_string(value["command"].as_str().unwrap()),
                args.join(", "),
            );
            assert_eq!(entry.add(file, None), Ok(Some(before.clone())));
            let theirs = "model = \"m\"\n";
            let left = format!("{theirs}\n{before}");
            assert_eq!(
                entry.take_out(left.as_bytes()),
                Some((theirs.to_owned(), false))
            );
        }
    }

    /// LIFE-48: the nearest CLI, not an inherited agent hint, owns the hook event.
    #[test]
    fn shared_session_hook_requires_the_nearest_cli_and_its_birth() {
        let managed = ProcessIdentity {
            pid: 20,
            birth: "old".into(),
        };
        let image = Path::new("/tools/grok");
        let parent = |pid, birth: &str, executable: Option<&str>| {
            (
                ProcessIdentity {
                    pid,
                    birth: birth.into(),
                },
                executable.map(PathBuf::from),
            )
        };
        assert!(closest_is_run(
            &managed,
            image,
            [
                parent(21, "shell", Some("/bin/sh")),
                parent(20, "old", Some("/tools/grok")),
            ]
        ));
        // A nested CLI from another installation still terminates the search.
        assert!(!closest_is_run(
            &managed,
            image,
            [
                parent(30, "nested", Some("/other/grok")),
                parent(20, "old", Some("/tools/grok")),
            ]
        ));
        assert!(!closest_is_run(
            &managed,
            image,
            [parent(20, "reused", Some("/tools/grok"))]
        ));
        assert!(!closest_is_run(
            &managed,
            image,
            [
                parent(21, "unreadable", None),
                parent(20, "old", Some("/tools/grok")),
            ]
        ));
        assert!(!closest_is_run(&managed, image, []));
        // A configured executable is also a CLI root, including nested copies.
        let custom = Path::new("/tools/facade-fakecli");
        assert!(!closest_is_run(
            &managed,
            custom,
            [
                parent(30, "nested", Some("/tools/facade-fakecli")),
                parent(20, "old", Some("/tools/facade-fakecli")),
            ]
        ));
    }

    /// Checks that the hook records no session if it cannot read the run's process identity
    /// (LIFE-48).
    #[test]
    fn a_hook_without_the_run_s_process_reports_no_session() {
        let id = crate::test_support::ID;
        let input = json!({ "hook_event_name": "SessionStart", "session_id": id }).to_string();
        let outcome = crate::test_support::on_hook("grok", "session-start", &input, &[]);
        assert_eq!(outcome, HookOutcome::default());
    }
}
