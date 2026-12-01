//! Grok Build takes Facade Framework's MCP server from a project entry the runs in a folder share:
//! `[mcp_servers.facade]` in the project's `.grok/config.toml`. Grok Build has no option that
//! gives one run a server, and a private `GROK_HOME` would move its sign-in, sessions, trust and
//! memory with it. The entry holds no run's identity: its `env` passes the run's credential and
//! Facade home through from Grok Build's environment, which gives a server none of its variables
//! otherwise, and its launcher starts no relay without a run's credential. Grok Build gives a
//! variable that is not set as the literal `${…}` text, which the launcher takes as none.
//!
//! Grok Build also imports MCP servers from `~/.claude.json` and Cursor's `mcp.json`. Where those
//! name a `facade` server, the run turns that import off, so that the person's entry does not
//! start a second server beside the run's.

use std::collections::BTreeMap;
use std::path::Path;

use facade_base::system::{SYSTEM, System};
use serde_json::{Value, json};

use super::config_files::{home, project_folders, read_config};
use super::servers::{RUN_TOKEN, SERVER, windows_launcher};
use super::{ProjectEntry, Server, Wiring};
use crate::RUN_CREDENTIAL_ARG;

/// The project file that holds the server the runs in a folder share.
pub(super) const PROJECT_ENTRY_FILE: &str = ".grok/config.toml";
/// Grok Build's switch for the servers it imports from `~/.claude.json`.
pub(super) const CLAUDE_IMPORT: &str = "GROK_CLAUDE_MCPS_ENABLED";
/// Grok Build's switch for the servers it imports from Cursor's `mcp.json`.
pub(super) const CURSOR_IMPORT: &str = "GROK_CURSOR_MCPS_ENABLED";

/// The variables the entry passes through from Grok Build's environment to its launcher.
const PASSED: [&str; 2] = [RUN_TOKEN, "FACADE_HOME"];

/// The `[mcp_servers.facade]` table the runs in a folder share, as JSON: a launcher of `program`
/// that takes the run's credential and Facade home from the variables its `env` passes through.
pub(super) fn shared_server(program: &str) -> Value {
    shared_server_on(SYSTEM, program)
}

fn shared_server_on(system: System, program: &str) -> Value {
    let (command, args) = match system {
        System::Windows => windows_launcher(program, true),
        System::Unix => {
            // A variable Grok Build does not have arrives as the literal `${NAME}` text, which is
            // no credential and no folder.
            let script = format!(
                r#"token=${RUN_TOKEN}
unset {RUN_TOKEN}
case $token in ''|*[!0-9a-f]*) exit 1;; esac
case $FACADE_HOME in '$'*) unset FACADE_HOME;; esac
exec "$1" {RUN_CREDENTIAL_ARG} "$token""#,
            );
            (
                "/bin/sh".into(),
                vec!["-c".into(), script, "facade-mcp".into(), program.into()],
            )
        }
    };
    let env: serde_json::Map<String, Value> = PASSED
        .iter()
        .map(|name| ((*name).to_string(), json!(format!("${{{name}}}"))))
        .collect();
    json!({ "command": command, "args": args, "env": env })
}

/// The entry the runs of `program` in a folder share.
///
/// STUB(T1a): the shared project entry implementation (TOML tables beside Devin's JSON) lands on
/// T1a's branch; until then grok asks for none, and its runs have no Facade tools.
pub(super) fn project_entry(program: &str) -> Option<ProjectEntry> {
    let _ = (PROJECT_ENTRY_FILE, shared_server(program));
    None
}

/// Facade Framework's tools for a Grok Build run: the instructions in `--rules`, the run's credential
/// in its environment for the shared entry's launcher, and the switches that keep Grok Build from
/// importing the person's own `facade` server.
pub(super) fn tools(
    server: &Server<'_>,
    credential: Option<&str>,
    environment: &BTreeMap<String, String>,
) -> Result<Wiring, String> {
    let entry = project_entry(server.program).ok_or(
        "Grok Build's project entry is not available in this build (STUB(T1a))".to_string(),
    )?;
    let file = server.cwd.join(&entry.file);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{} could not be read: {error}", file.display())),
    };
    entry.add(&file, bytes.as_deref())?;
    Ok(Wiring {
        args: vec!["--rules".into(), server.instructions.into()],
        env: credential
            .map(|value| vec![(RUN_TOKEN.into(), value.into())])
            .unwrap_or_default(),
        launch_env: imports_off(server.cwd, environment),
        project_entry: Some(entry),
        ..Wiring::default()
    })
}

/// The import switches to turn off for a run in `cwd`: each whose source names a `facade` server.
pub(super) fn imports_off(
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut off = BTreeMap::new();
    if claude_names_facade(cwd, environment) {
        off.insert(CLAUDE_IMPORT.into(), "0".into());
    }
    if cursor_names_facade(cwd, environment) {
        off.insert(CURSOR_IMPORT.into(), "0".into());
    }
    off
}

fn names_facade(servers: &Value) -> bool {
    servers.get(SERVER).is_some()
}

/// Whether `~/.claude.json` names a `facade` server for every folder or for `cwd`.
fn claude_names_facade(cwd: &Path, environment: &BTreeMap<String, String>) -> bool {
    let Some(config) = home(environment).and_then(|home| read_config(&home.join(".claude.json")))
    else {
        return false;
    };
    if names_facade(&config["mcpServers"]) {
        return true;
    }
    let canonical = std::fs::canonicalize(cwd).ok();
    std::iter::once(cwd.to_path_buf())
        .chain(canonical)
        .any(|folder| {
            let folder = folder.to_string_lossy();
            [folder.to_string(), folder.replace('\\', "/")]
                .iter()
                .any(|key| names_facade(&config["projects"][key]["mcpServers"]))
        })
}

/// Whether Cursor's `mcp.json`, the person's or one of the project's, names a `facade` server.
fn cursor_names_facade(cwd: &Path, environment: &BTreeMap<String, String>) -> bool {
    let user = home(environment).map(|home| home.join(".cursor/mcp.json"));
    let projects = project_folders(cwd, &[".git"]).map(|folder| folder.join(".cursor/mcp.json"));
    user.into_iter()
        .chain(projects)
        .filter_map(|file| read_config(&file))
        .any(|config| names_facade(&config["mcpServers"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;

    /// The shared server holds no run's identity: it passes the run's credential and Facade home
    /// through from Grok Build's environment, and its launcher starts no relay without a
    /// credential, the literal text Grok Build gives for a variable it does not have included.
    #[test]
    fn the_shared_server_passes_the_run_s_identity_through_and_needs_it() {
        let server = shared_server_on(System::Unix, "/opt/facade/bin/facade-mcp");
        assert_eq!(
            server["env"],
            json!({ "FACADE_RUN_TOKEN": "${FACADE_RUN_TOKEN}", "FACADE_HOME": "${FACADE_HOME}" })
        );
        assert_eq!(server["command"], "/bin/sh");
        let script = server["args"][1].as_str().unwrap();
        let run = |token: Option<&str>| {
            let mut command = std::process::Command::new("/bin/sh");
            command
                .args(["-c", script, "facade-mcp", "/bin/echo"])
                .env_remove(RUN_TOKEN);
            if let Some(token) = token {
                command.env(RUN_TOKEN, token);
            }
            command.output().unwrap()
        };
        let token = "ab".repeat(32);
        let given = run(Some(&token));
        assert!(given.status.success());
        assert_eq!(
            String::from_utf8_lossy(&given.stdout).trim(),
            format!("{RUN_CREDENTIAL_ARG} {token}")
        );
        for missing in [None, Some(""), Some("${FACADE_RUN_TOKEN}")] {
            let refused = run(missing);
            assert!(!refused.status.success(), "{missing:?}");
            assert!(refused.stdout.is_empty(), "{missing:?}");
        }
        let windows = shared_server_on(System::Windows, "C:/facade/bin/facade-mcp.exe");
        assert_eq!(windows["command"], "powershell.exe");
        assert_eq!(windows["env"], server["env"]);
    }

    /// Only a source that names a `facade` server has its import turned off.
    #[test]
    fn imports_that_name_facade_are_turned_off_for_the_run() {
        let folder = TestFolder::new("rules-grok-imports");
        let home_folder = folder.join("home");
        let cwd = folder.join("project");
        std::fs::create_dir_all(home_folder.join(".cursor")).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let environment = BTreeMap::from([(
            "HOME".to_string(),
            home_folder.to_string_lossy().into_owned(),
        )]);
        assert!(imports_off(&cwd, &environment).is_empty());

        std::fs::write(
            home_folder.join(".claude.json"),
            r#"{"mcpServers":{"db":{"command":"db"}}}"#,
        )
        .unwrap();
        std::fs::write(
            home_folder.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"other":{"command":"x"}}}"#,
        )
        .unwrap();
        assert!(imports_off(&cwd, &environment).is_empty());

        std::fs::write(
            home_folder.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"facade":{"command":"facade-mcp"}}}"#,
        )
        .unwrap();
        assert_eq!(
            imports_off(&cwd, &environment),
            BTreeMap::from([(CURSOR_IMPORT.to_string(), "0".to_string())])
        );

        let project = cwd.to_string_lossy().into_owned();
        let claude = json!({ "projects": { project: { "mcpServers": { "facade": {} } } } });
        std::fs::write(home_folder.join(".claude.json"), claude.to_string()).unwrap();
        assert_eq!(imports_off(&cwd, &environment).len(), 2);
    }
}
