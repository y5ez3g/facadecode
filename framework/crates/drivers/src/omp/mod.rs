//! Oh My Pi.

mod launch;
mod session;

use std::path::Path;

use facade_base::files::read_small;
use facade_base::jsonc;
use facade_base::programs::program_name;
use facade_base::system::same_variable;
use facade_kernel::interface::Program;
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, SERVER};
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

impl Tools for Driver {}

impl Reading for Driver {}

// Project `facade` servers whose relays join as Guests.

/// Returns a warning if Oh My Pi would start a project relay that joins as a Guest in the run's
/// Facade home (`home`). A project's `facade` server uses that home unless it specifies
/// `FACADE_HOME`. `tools` is true if the run has Facade Framework's tools, which the warning then
/// recommends.
fn guest_warning(cwd: &Path, home: &str, tools: bool) -> Option<String> {
    let files = [
        ".omp/mcp.json",
        ".omp/.mcp.json",
        ".cursor/mcp.json",
        "mcp.json",
        ".mcp.json",
    ];
    let (file, server) = files.into_iter().find_map(|name| {
        let file = cwd.join(name);
        let config = project_config(&file)?;
        Some((file, config["mcpServers"].get(SERVER)?.clone()))
    })?;
    let named = server_variable(&server, "FACADE_HOME");
    let joins = starts_relay(&server)
        && !has_credential(&server)
        && named.is_none_or(|named| Path::new(named) == Path::new(home));
    joins.then(|| {
        let recommended = match tools {
            true => {
                format!(" Use {TOOL_PREFIX}send_message to send messages as this managed agent.")
            }
            false => String::new(),
        };
        format!(
            "{} defines a facade server. When Oh My Pi starts that server, its relay joins as a \
             guest.{recommended}",
            file.display()
        )
    })
}

/// Reads a project's MCP configuration for [`guest_warning`]. Returns `None` unless `file` is a
/// regular file of at most 1 MiB, so a named pipe or a huge file cannot hold up the launch.
fn project_config(file: &Path) -> Option<Value> {
    let bytes = read_small(file, 1024 * 1024).ok()??;
    jsonc::parse(std::str::from_utf8(&bytes).ok()?).ok()
}

/// Whether `server` passes a run credential: the argument and its value. The daemon refuses a relay
/// whose credential matches no run, so that relay never joins as a Guest (SEC-19).
fn has_credential(server: &Value) -> bool {
    let args = server["args"].as_array();
    args.is_some_and(|args| args.windows(2).any(|pair| pair[0] == RUN_CREDENTIAL_ARG))
}

/// Whether Oh My Pi imports a Facade Framework relay from `.codex/config.toml` in `cwd`. If `cwd`
/// is the person's home folder, this is the person's own Codex configuration.
fn imports_relay(cwd: &Path) -> bool {
    let config = std::fs::read_to_string(cwd.join(".codex/config.toml")).ok();
    let config: Option<toml::Table> = config.and_then(|text| text.parse().ok());
    let server = config
        .and_then(|config| serde_json::to_value(config.get("mcp_servers")?.get(SERVER)?).ok());
    server.is_some_and(|server| starts_relay(&server))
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
    use std::collections::BTreeMap;

    use facade_base::system::{SYSTEM, System};
    use facade_kernel::interface::launch::GivenTools;
    use facade_kernel::interface::tools::RelayOwner;
    use serde_json::json;

    use super::guest_warning;
    use crate::test_support::{
        ID, PERSON, SessionReport, built_in, launch_in, reach, relay_owner, report, scratch, start,
        wait_on, write,
    };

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

    /// START-19. The launch notes warn when Oh My Pi also starts a relay from a project file. The
    /// relay joins as a Guest, so the warning names the tool for sending messages as the managed
    /// agent, if the run has that tool. The daemon refuses a relay with an outdated run credential,
    /// so there is no warning about it.
    #[test]
    fn start_19_a_run_warns_of_a_project_server_that_joins_as_a_guest() {
        let project = scratch("omp-guest-warning");
        let file = project.join(".omp/mcp.json");
        let servers = |program: &str, args: &[&str]| {
            json!({ "mcpServers": { "facade": { "command": program, "args": args } } }).to_string()
        };
        let joins = format!(
            "{} defines a facade server. When Oh My Pi starts that server, its relay joins as a \
             guest.",
            file.display()
        );
        let recommended = "Use mcp__facade_managed_facade_send_message to send messages as this \
                           managed agent.";
        // The daemon finds no credential in the argument without its value.
        for args in [&["--run-credential"][..], &[]] {
            write(file.clone(), &servers("/opt/facade-mcp", args));
            let launch = launch_in(&project, "omp", &[], &[]);
            assert_eq!(launch.tools, GivenTools::Injected);
            assert_eq!(
                launch.warnings,
                [format!("{joins} {recommended}")],
                "{args:?}"
            );
        }

        let report = SessionReport {
            cwd: &project,
            ..report()
        };
        let no_tools = start(
            built_in("omp"),
            &[],
            Some(&report),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert_eq!(no_tools.tools, GivenTools::NotInjected);
        assert_eq!(no_tools.warnings, [joins]);

        let outdated = "0".repeat(64);
        for server in [
            servers("their-server", &[]),
            servers("/opt/facade-mcp", &["--run-credential", &outdated]),
        ] {
            write(file.clone(), &server);
            let launch = launch_in(&project, "omp", &[], &[]);
            assert_eq!(launch.warnings, [""; 0], "{server}");
        }
    }

    /// Opening a named pipe that no program writes to would wait forever.
    #[cfg(unix)]
    #[test]
    fn a_project_file_that_is_a_named_pipe_does_not_hold_up_a_launch() {
        let project = scratch("omp-guest-pipe");
        let pipe = project.join("mcp.json");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let (done, launched) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(launch_in(&project, "omp", &[], &[]).warnings));
        let warnings = launched.recv_timeout(std::time::Duration::from_secs(30));
        assert_eq!(warnings, Ok(Vec::new()));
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
            guest_warning(&project, &run_home.to_string_lossy(), true).is_some()
        };
        assert!(joins("FACADE_HOME", "run-home"));
        assert!(!joins("FACADE_HOME", "other-home"));
        assert!(joins("Facade_Home", "run-home"));
        assert_eq!(joins("Facade_Home", "other-home"), SYSTEM == System::Unix);
    }
}
