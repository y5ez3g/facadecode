//! Gives the kernel's environment algorithms the CLIs' rules, the daemon's own environment and the
//! files of earlier runs.

use std::collections::BTreeMap;
use std::path::Path;

use facade_base::system::env_var;
use facade_kernel::interface::catalog::Cli;
use facade_kernel::interface::environment::{
    self, RunVariables, WIRING_INPUT, remove_run_environment, take_back_entry,
};

use crate::runtime::catalog::catalog;

/// This process's environment, less each variable whose name or value is not UTF-8.
pub(super) fn own() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// Drops an enclosing agent's identity and launch settings before starting another process.
pub(super) fn clean_inherited(inherited: &mut BTreeMap<String, String>) {
    environment::clean_inherited(inherited, catalog());
}

/// Sets the run's variables in `env`, and has `contents`, the files of its folder `run`, keep what a
/// launch from inside the run puts back.
pub(super) fn apply(
    env: &mut BTreeMap<String, String>,
    added: RunVariables,
    run: &Path,
    contents: &mut Vec<(String, String)>,
) -> Option<String> {
    environment::apply(env, added, run, contents, catalog())
}

/// The environment of run `id` in `cwd` for the Facade home `home`, from what its start `inherited`
/// and the daemon's `own`.
pub(super) fn build(
    inherited: BTreeMap<String, String>,
    cwd: &str,
    home: &Path,
    id: &str,
    own: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let replace_logon =
        |env: &mut BTreeMap<_, _>| facade_base::system::replace_logon_variables(env, own);
    environment::build(inherited, cwd, home, id, catalog(), replace_logon)
}

/// Restores inputs before the destination applies its entry and removes the source's wiring, with
/// the folder of the home's `runs` and the daemon's `own` environment. What the source's entry set
/// or removed takes the daemon's value (START-57). A later change from the invoking shell,
/// including unsetting a variable, takes precedence.
pub(super) fn restore_launch_environment(
    env: &mut BTreeMap<String, String>,
    source: Option<&Cli>,
    runs: &Path,
    own: &BTreeMap<String, String>,
) {
    restore_from(env, source, runs);
    take_back_entry(env, |name| env_var(own, name).map(str::to_owned));
}

/// The environment a creator's CLI started with, `env` as read from its process, less the wiring
/// and launch settings its rule added and what its entry's `env` set or removed, so one CLI's
/// settings never reach another's (START-41, START-57). The caller read the running process by its
/// keeper-verified identity.
pub(super) fn creator_environment(
    mut env: BTreeMap<String, String>,
    cli: Option<&Cli>,
    runs: &Path,
    own: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    restore_launch_environment(&mut env, cli, runs, own);
    env.retain(|name, _| !name.eq_ignore_ascii_case("FACADE_AGENT"));
    env
}

fn restore_from(env: &mut BTreeMap<String, String>, source: Option<&Cli>, runs: &Path) {
    let warnings = environment::restore_from(
        env,
        |run| read_wiring_input(runs, run),
        |env| {
            if let Some(cli) = source {
                remove_run_environment(cli, env);
            }
        },
        catalog(),
    );
    for warning in warnings {
        facade_base::log::write("daemon", "warn", &warning);
    }
}

/// The saved input in `run`, where that is a run's folder under `runs`.
fn read_wiring_input(runs: &Path, run: &Path) -> Option<Vec<u8>> {
    let runs = runs.canonicalize().ok()?;
    let run = run.canonicalize().ok()?;
    if !super::folder::is_run_folder(&runs, &run) {
        return None;
    }
    let file = run.join(WIRING_INPUT);
    if file.canonicalize().ok()? != file {
        return None;
    }
    std::fs::read(file).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_base::system::{SYSTEM, System};
    use facade_kernel::interface::environment::{ENTRY_ENV, LAUNCH_ENV};
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn net_57_a_run_has_the_daemon_s_ssh_variables_on_windows() {
        let inherited = BTreeMap::from([("SSH_TTY".to_owned(), "the command's".to_owned())]);
        let own = BTreeMap::from([("SSH_TTY".to_owned(), "the daemon's".to_owned())]);
        let (env, _) = build(inherited, "/work", Path::new("/me/.facade"), "a3", &own);
        let expected = match SYSTEM {
            System::Windows => "the daemon's",
            System::Unix => "the command's",
        };
        assert_eq!(env["SSH_TTY"], expected);
    }

    #[test]
    fn agent_environment_removes_session_state_and_preserves_user_settings() {
        let inherited: BTreeMap<String, String> = [
            ("PATH", "/usr/bin"),
            ("HOME", "/Users/me"),
            ("ANTHROPIC_API_KEY", "k"),
            ("HTTPS_PROXY", "http://proxy"),
            ("CLAUDE_CONFIG_DIR", "/Users/me/.claude-work"),
            ("VSCODE_IPC_HOOK_CLI", "/tmp/cli.sock"),
            ("TERM_PROGRAM", "iTerm.app"),
            ("ITERM_SESSION_ID", "w0t0p0"),
            ("WT_SESSION", "0d5e8c2a-7b3f-4c1e-9a6d-2f8b4e1c7a90"),
            ("TMUX", "/tmp/tmux-1/default,1,0"),
            ("CLAUDECODE", "1"),
            ("CODEX_SANDBOX", "seatbelt"),
            ("VSCODE_PID", "1"),
            ("PWD", "/elsewhere"),
            ("TERM", "screen"),
            ("FACADE_AGENT", "#a1685"),
            ("FACADE_HOME", "/elsewhere/.facade"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let home = Path::new("/Users/me/.facade");
        let (env, notes) = build(inherited, "/work", home, "a3", &BTreeMap::new());
        for name in ["TERM", "COLORTERM", "PWD", "FACADE_HOME", "FACADE_AGENT"] {
            assert!(
                notes
                    .iter()
                    .any(|note| note.starts_with(&format!("Set {name} ")))
            );
        }
        assert!(
            notes
                .iter()
                .any(|note| note.starts_with("Removed inherited"))
        );
        assert!(!notes.join("\n").contains("ANTHROPIC_API_KEY"));
        let names: Vec<&str> = env.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "ANTHROPIC_API_KEY",
                "CLAUDE_CONFIG_DIR",
                "COLORTERM",
                "FACADE_AGENT",
                "FACADE_HOME",
                "HOME",
                "HTTPS_PROXY",
                "PATH",
                "PWD",
                "TERM",
                "TERM_PROGRAM",
                "VSCODE_IPC_HOOK_CLI"
            ]
        );
        assert_eq!(
            (env["TERM"].as_str(), env["PWD"].as_str()),
            ("xterm-256color", "/work")
        );
        assert_eq!(
            (env["FACADE_HOME"].as_str(), env["FACADE_AGENT"].as_str()),
            ("/Users/me/.facade", "a3")
        );
    }

    #[test]
    fn opencode_child_launch_restores_the_original_inline_configuration() {
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = crate::runtime::catalog::cli_if_valid(Some("opencode")).unwrap();
        let runs = test_runs();
        let managed = json!({
            "type": "local",
            "command": ["/test/facade-mcp", facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG, "run-id"],
        });
        let allow = json!({"action": "facade_*", "resource": "*", "effect": "allow"});
        let legacy = json!({
            "mcp": {"facade": managed},
            "permission": {"facade_*": "allow"},
        });
        let native = json!({
            "mcp": {"servers": {"facade": managed}},
            "permissions": [allow],
        });
        for (original, generated) in [
            (
                Some(r#"{ "mcp": { "facade": { "command": ["mine"] } } }"#),
                &legacy,
            ),
            (
                Some(
                    r#"{
                        "mcp": { "servers": { "facade": { "command": ["mine"] } } },
                        "permissions": [{"action":"facade_*","resource":"*","effect":"allow"}]
                    }"#,
                ),
                &native,
            ),
            (None, &native),
        ] {
            let mut env = original
                .map(|value| (key.to_owned(), value.to_owned()))
                .into_iter()
                .collect();
            record_wiring(&runs, &mut env, key, generated.to_string());
            assert_eq!(env[key], generated.to_string());

            let mut child = env.clone();
            restore_from(&mut child, Some(rule), &runs);
            assert_eq!(child.get(key).map(String::as_str), original);
            assert!(!child.contains_key(LAUNCH_ENV));

            let replacement = r#"{ "permission": "ask" }"#;
            let mut edited = env.clone();
            edited.insert(key.into(), replacement.into());
            restore_from(&mut edited, Some(rule), &runs);
            assert_eq!(edited[key], replacement);

            // The run ended, and its folder no longer has the value it replaced.
            let mut later = env.clone();
            restore_from(&mut later, None, &runs.join("ended"));
            assert_eq!(later[key], generated.to_string());

            restore_from(&mut env, None, &runs);
            assert_eq!(env, child);
        }
        std::fs::remove_dir_all(runs).unwrap();
    }

    #[test]
    fn opencode_child_launch_strips_only_legacy_wiring_from_an_older_run() {
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = crate::runtime::catalog::cli_if_valid(Some("opencode")).unwrap();
        let permissions = json!([{"action": "facade_*", "resource": "*", "effect": "allow"}]);
        let env = BTreeMap::from([(
            key.to_owned(),
            json!({
                "mcp": {"facade": {"command": ["/test/facade-mcp", facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG, "old-id"]}},
                "permission": {"read": "ask", "facade_*": "allow"},
                "permissions": permissions,
            })
            .to_string(),
        )]);
        let child = from_creator(env, Some(rule));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&child[key]).unwrap(),
            json!({"permission": {"read": "ask"}, "permissions": permissions})
        );
    }

    #[test]
    fn opencode_child_launch_restores_large_inline_configuration_from_the_run_file() {
        let runs = test_runs();
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = crate::runtime::catalog::cli_if_valid(Some("opencode")).unwrap();
        let mut configured = json!({"mcp": {"servers": {
            "qa-data": {"type": "local", "command": ["mine"], "disabled": true,
                        "environment": {"PAYLOAD": "a".repeat(350_000)}},
        }}});
        let original = configured.to_string();
        configured["mcp"]["servers"]["facade"] = json!({
            "type": "local",
            "command": ["/test/facade-mcp", facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG, "run-id"],
        });
        let mut env = BTreeMap::from([(key.to_owned(), original.clone())]);
        record_wiring(&runs, &mut env, key, configured.to_string());
        assert!(env[key].len() > 350_000 && env[LAUNCH_ENV].len() < 1024);
        let outside = runs.join("other-runs");
        std::fs::create_dir(&outside).unwrap();
        let mut foreign = env.clone();
        restore_from(&mut foreign, Some(rule), &outside);
        assert_eq!(
            foreign[key], original,
            "a run outside the runs keeps the person's value"
        );

        restore_from(&mut env, Some(rule), &runs);
        assert_eq!(env[key], original);
        std::fs::remove_dir_all(runs).unwrap();
    }

    /// A child launch whose run file is gone keeps the person's inline configuration: the source's
    /// cleanup takes out only the run's server, and a launch with no source keeps the value.
    #[test]
    fn opencode_child_launch_keeps_the_person_s_configuration_when_the_run_file_is_gone() {
        let runs = test_runs();
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = crate::runtime::catalog::cli_if_valid(Some("opencode")).unwrap();
        let original =
            json!({"mcp": {"servers": {"qa-data": {"type": "local", "command": ["mine"]}}}});
        let mut configured = original.clone();
        configured["mcp"]["servers"]["facade"] = json!({
            "type": "local",
            "command": ["/test/facade-mcp", facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG, "run-id"],
        });
        let mut env = BTreeMap::from([(key.to_owned(), original.to_string())]);
        record_wiring(&runs, &mut env, key, configured.to_string());
        std::fs::remove_dir_all(&runs).unwrap();
        std::fs::create_dir_all(&runs).unwrap();

        let mut child = env.clone();
        restore_from(&mut child, Some(rule), &runs);
        assert_eq!(child[key], original.to_string());
        assert!(!child.contains_key(LAUNCH_ENV));
        restore_from(&mut env, None, &runs);
        assert_eq!(env[key], configured.to_string());
        std::fs::remove_dir_all(runs).unwrap();
    }

    /// The entry's value that the rule's own setting then replaced comes back first, and then goes
    /// as every value of the entry does (START-57).
    #[test]
    fn an_entry_value_the_rule_replaced_takes_the_daemon_s_value_on_a_child_launch() {
        let rule = crate::runtime::catalog::cli_if_valid(Some("claude")).unwrap();
        let key = "DISABLE_AUTOUPDATER";
        let given = BTreeMap::from([(key.to_owned(), "0".to_owned())]);
        let (home, own) = (Path::new("/me/.facade"), BTreeMap::new());
        let (mut run, _) = build(given.clone(), "/work", home, "a3", &own);
        assert!(environment::entry_changes(&mut run, &given, &[key.to_owned()]).is_some());
        let added = RunVariables {
            settings: BTreeMap::from([(key.to_owned(), "1".to_owned())]),
            ..RunVariables::default()
        };
        assert!(apply(&mut run, added, Path::new("/nowhere"), &mut Vec::new()).is_some());
        assert_eq!(run[key], "1");

        let mut child = run.clone();
        restore_from(&mut child, Some(rule), Path::new("/nowhere"));
        assert_eq!(child[key], "0", "the rule's setting is undone first");
        take_back_entry(&mut child, |_| None);
        assert!(!child.contains_key(key));
        assert!(!child.contains_key(LAUNCH_ENV) && !child.contains_key(ENTRY_ENV));
    }

    /// [`creator_environment`] where no run saved its input and the daemon has no variables.
    fn from_creator(read: BTreeMap<String, String>, cli: Option<&Cli>) -> BTreeMap<String, String> {
        creator_environment(read, cli, Path::new("/nowhere"), &BTreeMap::new())
    }

    fn test_runs() -> PathBuf {
        std::env::temp_dir().join(format!(
            "facade-wiring-{:016x}",
            facade_base::system::random_u64()
        ))
    }

    fn record_wiring(
        runs: &Path,
        env: &mut BTreeMap<String, String>,
        key: &str,
        generated: String,
    ) {
        let mut files = super::super::RunFiles::new(runs, "a1");
        let added = RunVariables {
            own: BTreeMap::from([(key.to_owned(), generated)]),
            ..RunVariables::default()
        };
        let mut contents = Vec::new();
        assert!(apply(env, added, files.path(), &mut contents).is_some());
        files.fill(None, contents);
        files.create().unwrap();
    }

    /// A verified run supplies its ordinary environment without relay wiring or old identity.
    #[test]
    fn a_creator_s_environment_comes_without_what_its_rule_added() {
        let fake = crate::runtime::catalog::cli_if_valid(Some("fake")).unwrap();
        let read: BTreeMap<String, String> = [
            ("FACADE_AGENT", "a1"),
            ("FAKECLI_MCP", "/opt/facade-mcp"),
            ("FAKECLI_SESSION_HOOK", "/opt/facade hook"),
            ("MINE", "kept"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let env = from_creator(read.clone(), Some(fake));
        assert_eq!(
            env.keys().collect::<Vec<_>>(),
            ["MINE"],
            "the person's own stays and the rule's goes"
        );
        assert_eq!(
            from_creator(read.clone(), None),
            read.iter()
                .filter(|(name, _)| name.as_str() != "FACADE_AGENT")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            "only the legacy identity is removed without a rule"
        );
        let hidden = read
            .into_iter()
            .filter(|(name, _)| name != "FACADE_AGENT")
            .collect();
        assert_eq!(from_creator(hidden, Some(fake)), env);
    }

    /// START-57: The source agent ID identifies the private directory Copilot added.
    #[test]
    fn a_copilot_child_keeps_only_the_person_s_instruction_directories() {
        let read = BTreeMap::from([
            ("FACADE_HOME".into(), "/home/.facade".into()),
            ("FACADE_AGENT".into(), "a1".into()),
            (
                "COPILOT_CUSTOM_INSTRUCTIONS_DIRS".into(),
                "/person,/home/.facade/framework/runs/a1/1f/copilot-instructions,/project".into(),
            ),
        ]);
        let copilot = crate::runtime::catalog::cli_if_valid(Some("copilot")).unwrap();
        let inherited = from_creator(read.clone(), Some(copilot));
        assert_eq!(
            inherited["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"],
            "/person,/project"
        );
        assert!(!inherited.contains_key("FACADE_AGENT"));

        let mut shell = read;
        facade_kernel::interface::environment::leave_runs(
            crate::runtime::catalog::catalog(),
            &mut shell,
        );
        assert_eq!(
            shell["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"],
            "/person,/project"
        );
    }
}
