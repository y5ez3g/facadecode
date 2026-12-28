//! Oh My Pi.

mod launch;
mod session;

use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::programs::program_name;
use facade_base::system::same_variable;
use facade_kernel::interface::Program;
use facade_kernel::interface::mcp::SERVER;
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::Tools;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

/// What Oh My Pi puts before the names of the run's tools.
const TOOL_PREFIX: &str = "mcp__facade_managed_facade_";

impl Program for Driver {}

// The person's own `facade` servers in the project, which Oh My Pi starts beside the run's and
// whose relays join as Guests.
impl Tools for Driver {
    /// The diagnostic for Oh My Pi's separate project server that joins as a Guest. Oh My Pi also
    /// reads `.codex/config.toml` of the folder it starts in (see [`codex_server`]). A server without
    /// `FACADE_HOME` uses the run's home.
    fn guest_warning(&self, cwd: &Path, home: &Path) -> Option<String> {
        let json = [
            ".omp/mcp.json",
            ".omp/.mcp.json",
            ".cursor/mcp.json",
            "mcp.json",
            ".mcp.json",
        ]
        .into_iter()
        .find_map(|name| {
            let file = cwd.join(name);
            let config = jsonc::read(&file)?;
            Some((file, config["mcpServers"].get(SERVER)?.clone()))
        });
        let (file, server) = json.or_else(|| codex_server(cwd))?;
        (starts_relay(&server)
            && server_variable(&server, "FACADE_HOME")
                .is_none_or(|value| Path::new(value) == home))
        .then(|| {
            format!(
                "{} defines a facade server. In Oh My Pi, this project relay runs as a guest. Use {TOOL_PREFIX}send_message to send messages as this managed agent",
                file.display()
            )
        })
    }
}

impl Reading for Driver {}

/// The `facade` server of `.codex/config.toml` in `cwd`, which Oh My Pi imports as the project's
/// when it starts there: the person's own Codex configuration where `cwd` is the home folder.
fn codex_server(cwd: &Path) -> Option<(PathBuf, Value)> {
    let file = cwd.join(".codex/config.toml");
    let config: toml::Table = std::fs::read_to_string(&file).ok()?.parse().ok()?;
    let server = serde_json::to_value(config.get("mcp_servers")?.get(SERVER)?).ok()?;
    Some((file, server))
}

/// The file that has Oh My Pi import a relay of Facade's from Codex's configuration in `cwd`.
fn imported_relay(cwd: &Path) -> Option<PathBuf> {
    let (file, server) = codex_server(cwd)?;
    starts_relay(&server).then_some(file)
}

/// The value that `server`'s own environment gives the variable `name`, as the system compares names.
fn server_variable<'a>(server: &'a Value, name: &str) -> Option<&'a str> {
    let mut set = server["env"].as_object()?.iter();
    let (_, value) = set.find(|(each, _)| same_variable(each, name))?;
    value.as_str()
}

/// Whether Oh My Pi starts `server`, an entry it imports, as a relay of Facade's.
fn starts_relay(server: &Value) -> bool {
    let program = server["command"].as_str().map(Path::new);
    let relay = program.is_some_and(|program| program_name(program) == "facade-mcp");
    server["enabled"] != false && relay
}

#[cfg(test)]
mod tests {
    use facade_base::system::{SYSTEM, System};
    use facade_kernel::interface::tools::RelayOwner;
    use serde_json::json;

    use crate::test_support::{ID, built_in, reach, relay_owner, scratch, wait_on, write};

    /// Checks that a relay without a run credential never belongs to the run, even if Oh My Pi
    /// starts it directly (SEC-25).
    #[test]
    fn a_relay_without_a_credential_is_not_the_run_s() {
        let owner = relay_owner("omp", &[], Some(ID), None);
        assert_eq!(owner, RelayOwner::Other);
    }

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        let row = "│ ⏎ models · ↑/↓ providers · type to search · ⌥←/⌥→ kind · ⎋ close │";
        assert_eq!(reach("omp", row), 20);
    }

    /// MSG-59. Dialogs that no recording holds, in the words an earlier version of the rules had
    /// for them.
    #[test]
    fn msg_59_dialogs_that_no_recording_holds() {
        for keys in [
            "↑/↓ select · ⏎ confirm · ⎋ skip · ⌃C exit setup",
            "↑/↓ select · ⏎ confirm · ⎋ skip · Ctrl+C exit setup",
            "Up/Down select · Enter confirm · Esc skip · Ctrl+C exit setup",
            "↑/↓ select · \u{F0311} confirm · \u{F12B7} skip · \u{F0634} C exit setup",
        ] {
            let rows = ["Welcome", "", "❯ One", "  Two", "", keys];
            assert!(wait_on("omp", 80, &rows).is_some(), "{keys}");
        }
    }

    #[test]
    fn oh_my_pi_names_the_codex_facade_entry_it_reads_in_the_home_folder() {
        let home = scratch("omp-codex-guest");
        let run_home = home.join(".facade-test");
        let codex = home.join(".codex/config.toml");
        let entry = |extra: &str| {
            format!(
                "[mcp_servers.node_repl]\ncommand = \"node_repl\"\n\n[mcp_servers.facade]\ncommand = '{}'\n{extra}",
                home.join(".facade/core/bin/facade-mcp").display()
            )
        };
        write(codex.clone(), &entry("enabled = true\n"));
        let why = built_in("omp")
            .guest_warning(&home, &run_home)
            .expect("a Codex facade entry without FACADE_HOME uses the run's home");
        assert!(
            why.starts_with(&format!("{} defines a facade server.", codex.display())),
            "{why}"
        );
        assert!(
            why.contains("mcp__facade_managed_facade_send_message"),
            "{why}"
        );

        let same = format!(
            "[mcp_servers.facade.env]\nFACADE_HOME = '{}'\n",
            run_home.display()
        );
        write(codex.clone(), &entry(&same));
        assert!(built_in("omp").guest_warning(&home, &run_home).is_some());

        for other in [
            "enabled = false\n".to_string(),
            format!(
                "[mcp_servers.facade.env]\nFACADE_HOME = '{}'\n",
                home.join(".facade").display()
            ),
        ] {
            write(codex.clone(), &entry(&other));
            assert_eq!(
                built_in("omp").guest_warning(&home, &run_home),
                None,
                "{other}"
            );
        }
        assert_eq!(built_in("codex").guest_warning(&home, &run_home), None);
    }

    /// On Windows `Facade_Home` is the server's `FACADE_HOME`, so a server of another home is no
    /// Guest of this one. On Unix it is another variable, and the server uses the run's home.
    #[test]
    fn a_project_server_s_home_is_read_by_the_system_s_rule_for_names() {
        let project = scratch("omp-guest-home");
        let run_home = project.join("run-home");
        let joins = |name: &str, home: &str| {
            let server = json!({ "command": "facade-mcp", "env": { name: project.join(home) } });
            let config = json!({ "mcpServers": { "facade": server } });
            write(project.join(".omp/mcp.json"), &config.to_string());
            built_in("omp").guest_warning(&project, &run_home).is_some()
        };
        assert!(joins("FACADE_HOME", "run-home"));
        assert!(!joins("FACADE_HOME", "other-home"));
        assert!(joins("Facade_Home", "run-home"));
        assert_eq!(joins("Facade_Home", "other-home"), SYSTEM == System::Unix);
    }
}
