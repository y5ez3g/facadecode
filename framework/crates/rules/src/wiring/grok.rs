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

use serde_json::{Value, json};

use super::config_files::{claude_json_servers, home, project_folders, read_config};
use super::project_entry::{EntryFormat, ProjectEntry};
use super::servers::{RUN_TOKEN, SERVER};
use super::{Server, Wiring};

/// The project file that holds the server the runs in a folder share.
pub(super) const PROJECT_ENTRY_FILE: &str = ".grok/config.toml";
/// Grok Build's switch for the servers it imports from `~/.claude.json`.
pub(super) const CLAUDE_IMPORT: &str = "GROK_CLAUDE_MCPS_ENABLED";
/// Grok Build's switch for the servers it imports from Cursor's `mcp.json`.
pub(super) const CURSOR_IMPORT: &str = "GROK_CURSOR_MCPS_ENABLED";

/// The `[mcp_servers.facade]` table the runs of `program` in a folder share.
pub(super) fn project_entry(program: &str) -> ProjectEntry {
    ProjectEntry::shared(PROJECT_ENTRY_FILE, EntryFormat::Toml, program, |server| {
        server
    })
}

/// LIFE-48: one native hook shared by the runs in the project. Its command holds no run identity;
/// the hook verifies the closest CLI process before resolving the current run's session file.
pub(super) fn session_entry(facade: &str) -> ProjectEntry {
    let command = crate::formats::facade_hook(
        "grok",
        facade,
        "session-start",
        &[
            crate::formats::HookArg::Word("--cli"),
            crate::formats::HookArg::Word("grok"),
        ],
        [],
    );
    ProjectEntry::session_hook(
        ".grok/hooks/facade.json",
        json!({ "hooks": { "SessionStart": [{ "hooks": [{
            "type": "command", "command": command,
        }] }] } }),
    )
}

/// Facade Framework's tools for a Grok Build run: the shared entry, where the project's file can
/// take it, the instructions in `--rules`, the run's credential in its environment for the
/// entry's launcher, and the switches that keep Grok Build from importing the person's own
/// `facade` server.
pub(super) fn tools(
    server: &Server<'_>,
    credential: Option<&str>,
    environment: &BTreeMap<String, String>,
) -> Result<Wiring, String> {
    let entry = project_entry(server.program).checked_in(server.cwd)?;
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

/// Whether `.claude.json` names a `facade` server for every folder or for `cwd`.
fn claude_names_facade(cwd: &Path, environment: &BTreeMap<String, String>) -> bool {
    !claude_json_servers(cwd, environment).is_empty()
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
    use serde_json::json;

    /// A run shares the project entry, whose table passes the run's credential and Facade home
    /// through, and carries the credential in Grok Build's environment; a `facade` table of the
    /// person's own in the project's file leaves the run without tools.
    #[test]
    fn a_run_shares_the_project_entry_unless_the_person_has_a_facade_table() {
        let folder = TestFolder::new("rules-grok-entry");
        let cwd = folder.join("project");
        let run = folder.join("run");
        std::fs::create_dir_all(cwd.join(".grok")).unwrap();
        let env = [("FACADE_HOME".to_string(), "/home/.facade".to_string())];
        let server = Server {
            program: "/opt/facade/bin/facade-mcp",
            env: &env,
            folder: &run,
            instructions: "Facade's instructions",
            cwd: &cwd,
            facade: "/opt/facade/bin/facade",
        };
        let environment = BTreeMap::new();
        let wiring = tools(&server, Some("run-token"), &environment).unwrap();
        let entry = wiring.project_entry.unwrap();
        assert_eq!(entry, project_entry(server.program));
        let added = entry
            .add(&cwd.join(PROJECT_ENTRY_FILE), None)
            .unwrap()
            .unwrap();
        let table: toml::Table = added.parse().unwrap();
        assert_eq!(
            table["mcp_servers"]["facade"]["env"]["FACADE_RUN_TOKEN"].as_str(),
            Some("${FACADE_RUN_TOKEN}")
        );
        assert_eq!(
            wiring.env,
            [(RUN_TOKEN.to_string(), "run-token".to_string())]
        );
        assert_eq!(wiring.args, ["--rules", "Facade's instructions"]);

        let theirs = "[mcp_servers.facade]\ncommand = \"their-server\"\n";
        std::fs::write(cwd.join(PROJECT_ENTRY_FILE), theirs).unwrap();
        let why = tools(&server, Some("run-token"), &environment)
            .map(|_| ())
            .unwrap_err();
        assert!(
            why.contains("does not match this Facade Framework installation"),
            "{why}"
        );
        assert_eq!(
            std::fs::read_to_string(cwd.join(PROJECT_ENTRY_FILE)).unwrap(),
            theirs
        );
    }

    /// Only a source that names a `facade` server has its import turned off.
    #[test]
    fn imports_that_name_facade_are_turned_off_for_the_run() {
        let folder = TestFolder::new("rules-grok-imports");
        let home_folder = folder.join("home");
        let cwd = folder.join("project");
        std::fs::create_dir_all(home_folder.join(".cursor")).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        // The person's home folder: HOME on macOS and Linux, USERPROFILE on Windows.
        let home_path = home_folder.to_string_lossy().into_owned();
        let environment = BTreeMap::from([
            ("HOME".to_string(), home_path.clone()),
            ("USERPROFILE".to_string(), home_path),
        ]);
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

        // Claude Code's configuration folder, where it names one, holds its .claude.json.
        let config_dir = folder.join("claude-config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(
            config_dir.join(".claude.json"),
            r#"{"mcpServers":{"facade":{"command":"facade-mcp"}}}"#,
        )
        .unwrap();
        std::fs::remove_file(home_folder.join(".claude.json")).unwrap();
        std::fs::remove_file(home_folder.join(".cursor/mcp.json")).unwrap();
        assert!(imports_off(&cwd, &environment).is_empty());
        let mut configured = environment.clone();
        configured.insert(
            "CLAUDE_CONFIG_DIR".into(),
            config_dir.to_string_lossy().into_owned(),
        );
        assert_eq!(
            imports_off(&cwd, &configured),
            BTreeMap::from([(CLAUDE_IMPORT.to_string(), "0".to_string())])
        );
    }
}
