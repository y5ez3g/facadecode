//! Environment inherited by a new run, with Facade Framework's terminal and identity substituted. The run
//! keeps the name of the terminal it was started from (`TERM_PROGRAM`, `TERM_PROGRAM_VERSION`),
//! as a CLI draws for the terminal it is shown in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::system::{SYSTEM, System, env_var};
use facade_rules::Rule;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Travels with a run's environment so a Shell command inside the run can restore its inputs.
const LAUNCH_ENV: &str = "FACADE_LAUNCH_ENV";
/// Travels with a run whose CLI entry's `env` sets or removes variables, so a launch that reuses
/// the run's environment takes them back (SET-10, START-57): each name, with the fingerprint of
/// the value the entry set, or null where the entry removed the variable. It holds no value.
const ENTRY_ENV: &str = "FACADE_ENTRY_ENV";
const WIRING_INPUT: &str = "wiring-input.json";

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum LaunchValue {
    Setting(LaunchSetting),
    Wiring(WiringReference),
}

#[derive(Serialize, Deserialize)]
struct LaunchSetting {
    generated: String,
    previous: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct WiringReference {
    run: PathBuf,
    fingerprint: String,
}

#[derive(Serialize, Deserialize)]
struct WiringInput {
    name: String,
    fingerprint: String,
    previous: Option<String>,
}

const FACADE_VARIABLES: &[&str] = &[
    "FACADE_AGENT",
    "FACADE_CODE_SESSION_FILE",
    "FACADE_CODE_TITLE_COMMAND",
    "FACADE_RUN",
    "FACADE_RUN_TOKEN",
    "FACADE_PTYD",
    facade_base::start::LAUNCH_CONTEXT,
    "FACADE_ELECTRON_RUN_AS_NODE",
    "ELECTRON_RUN_AS_NODE",
    "TERM",
    "COLORTERM",
    "PWD",
    "STY",
    "TERMINAL_EMULATOR",
    "WT_SESSION",
    "TERM_SESSION_ID",
    "__CFBundleIdentifier",
];

fn keep(name: &str) -> bool {
    match name {
        "VSCODE_IPC_HOOK_CLI"
        | "VSCODE_PORTABLE"
        | "VSCODE_SHELL_LOGIN"
        | "VSCODE_ENV_REPLACE"
        | "VSCODE_ENV_APPEND"
        | "VSCODE_ENV_PREPEND" => true,
        "SNAP" => false,
        _ => {
            !FACADE_VARIABLES.contains(&name)
                && !facade_rules::is_session_variable(name)
                && ![
                    "ELECTRON_",
                    "VSCODE_",
                    "SNAP_",
                    "GDK_PIXBUF_",
                    "ITERM_",
                    "LC_TERMINAL",
                    "KITTY_",
                    "GHOSTTY_",
                    "WEZTERM_",
                    "ALACRITTY_",
                    "TMUX",
                ]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        }
    }
}

/// Drops an enclosing agent's identity and launch settings before starting another process.
pub(crate) fn clean_inherited(inherited: &mut BTreeMap<String, String>) {
    facade_rules::restore_config_environment(inherited);
    inherited.retain(|name, _| keep(name));
    remove(inherited, LAUNCH_ENV);
    remove(inherited, ENTRY_ENV);
}

pub(super) fn build(
    mut inherited: BTreeMap<String, String>,
    cwd: &str,
    home: &Path,
    id: &str,
) -> (BTreeMap<String, String>, Vec<String>) {
    let inherited_count = inherited.len();
    clean_inherited(&mut inherited);
    facade_base::programs::replace_logon_variables(&mut inherited);
    let mut notes = Vec::new();
    if inherited.len() < inherited_count {
        notes.push("Removed inherited terminal and agent variables for this run.".into());
    }
    for (name, value, description) in [
        (
            "TERM",
            "xterm-256color",
            "to xterm-256color for the virtual terminal",
        ),
        (
            "COLORTERM",
            "truecolor",
            "to truecolor for the virtual terminal",
        ),
        ("PWD", cwd, "to the run's working directory"),
        (
            "FACADE_HOME",
            &home.to_string_lossy(),
            "to connect to this Facade Framework installation",
        ),
        (
            "FACADE_AGENT",
            id,
            "to identify the agent to Facade Framework",
        ),
    ] {
        inherited.insert(name.to_owned(), value.to_owned());
        notes.push(format!("Set {name} {description}."));
    }
    (inherited, notes)
}

/// Records in `env`, a run's environment, the variables its CLI entry's `env` sets or removes:
/// `names`, as `given`, the environment the entry gave the CLI, has them (SET-10, START-57).
pub(super) fn entry_changes(
    env: &mut BTreeMap<String, String>,
    given: &BTreeMap<String, String>,
    names: &[String],
) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let changes: BTreeMap<&str, Option<String>> = names
        .iter()
        .map(|name| (name.as_str(), env_var(given, name).map(fingerprint)))
        .collect();
    let changes = serde_json::to_string(&changes).expect("names and fingerprints are JSON");
    env.insert(ENTRY_ENV.to_owned(), changes);
    Some(format!(
        "Set {ENTRY_ENV} so a child launch leaves out this CLI entry's env."
    ))
}

/// Installs generated variables and records the launch settings this run actually changed.
pub(super) fn apply(
    env: &mut BTreeMap<String, String>,
    added: Vec<(String, String)>,
    launch_env: BTreeMap<String, String>,
    run: &Path,
    contents: &mut Vec<(String, String)>,
) -> Option<String> {
    let mut changed = BTreeMap::new();
    for (name, generated) in added {
        if facade_rules::is_wiring_env_value(&name, &generated) {
            let fingerprint = fingerprint(&generated);
            let input = WiringInput {
                name: name.clone(),
                fingerprint: fingerprint.clone(),
                previous: env_var(env, &name).map(str::to_owned),
            };
            contents.push((
                WIRING_INPUT.into(),
                serde_json::to_string(&input).expect("the original configuration is text"),
            ));
            let reference = WiringReference {
                run: run.to_owned(),
                fingerprint,
            };
            changed.insert(name.clone(), LaunchValue::Wiring(reference));
        }
        set(env, name, generated);
    }
    for (name, generated) in launch_env {
        let previous = env_var(env, &name);
        if previous != Some(&generated) {
            let value = LaunchSetting {
                generated: generated.clone(),
                previous: previous.map(str::to_owned),
            };
            set(env, name.clone(), generated);
            changed.insert(name, LaunchValue::Setting(value));
        }
    }
    if changed.is_empty() {
        return None;
    }
    let changes = serde_json::to_string(&changed).expect("launch environment values are JSON");
    env.insert(LAUNCH_ENV.to_owned(), changes);
    Some(format!(
        "Set {LAUNCH_ENV} so a child launch can restore its inherited settings."
    ))
}

/// Restores inputs before the destination applies its entry and removes the source's wiring.
/// What the source's entry set or removed takes this daemon's own value (START-57). A later
/// change from the invoking shell, including unsetting a variable, takes precedence.
pub(crate) fn restore_launch_environment(
    env: &mut BTreeMap<String, String>,
    source: Option<&Rule>,
) {
    let runs = facade_base::paths::framework_dir()
        .ok()
        .map(|dir| dir.join("runs"));
    restore_from(env, source, runs.as_deref());
    take_back_entry(env, |name| std::env::var(name).ok());
}

/// Gives a variable that the source run's entry set or removed, as [`ENTRY_ENV`] lists, its `own`
/// value, or none, where the variable still is as the entry left it (SET-10, START-57). The entry
/// applied before the rule's settings and wiring, so this runs after those are restored.
fn take_back_entry(env: &mut BTreeMap<String, String>, own: impl Fn(&str) -> Option<String>) {
    let changes = env_var(env, ENTRY_ENV)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, Option<String>>>(text).ok())
        .unwrap_or_default();
    remove(env, ENTRY_ENV);
    for (name, set) in changes {
        if env_var(env, &name).map(fingerprint) != set {
            continue;
        }
        remove(env, &name);
        if let Some(value) = own(&name) {
            env.insert(name, value);
        }
    }
}

fn restore_from(env: &mut BTreeMap<String, String>, source: Option<&Rule>, runs: Option<&Path>) {
    let mut changed = env_var(env, LAUNCH_ENV)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, LaunchValue>>(text).ok())
        .unwrap_or_default();
    remove(env, LAUNCH_ENV);
    // Hold tracked wiring aside so a legacy cleanup cannot strip the restored user's entry.
    let wiring: Vec<_> = changed
        .extract_if(.., |_, value| matches!(value, LaunchValue::Wiring(_)))
        .filter_map(|(name, value)| {
            let LaunchValue::Wiring(reference) = value else {
                return None;
            };
            restore_wiring(env, runs, name, reference)
        })
        .collect();
    if let Some(rule) = source {
        rule.remove_wiring_environment(env);
    }
    for (name, value) in changed {
        let LaunchValue::Setting(value) = value else {
            continue;
        };
        if env_var(env, &name) == Some(&value.generated)
            && facade_rules::is_launch_env_value(&name, &value.generated)
        {
            remove(env, &name);
            if let Some(previous) = value.previous {
                env.insert(name, previous);
            }
        }
    }
    for (name, value) in wiring {
        set(env, name, value);
    }
}

fn restore_wiring(
    env: &mut BTreeMap<String, String>,
    runs: Option<&Path>,
    name: String,
    reference: WiringReference,
) -> Option<(String, String)> {
    let inherited = env_var(env, &name);
    let from_run = inherited.is_some_and(|value| {
        facade_rules::is_wiring_env_value(&name, value)
            && fingerprint(value) == reference.fingerprint
    });
    let saved = runs
        .and_then(|runs| read_wiring_input(runs, &reference))
        .filter(|input| input.name == name);
    // Without the saved value, the inherited one stays, as for an older run that saved none: the
    // source's legacy cleanup takes out only what the run added, and the person's settings stay.
    let Some(saved) = saved else {
        facade_base::log::write(
            "daemon",
            "warn",
            &format!(
                "could not read the original {name} saved in {}; kept the inherited value",
                reference.run.display()
            ),
        );
        return None;
    };
    let original = if from_run {
        saved.previous
    } else {
        inherited.map(str::to_owned)
    };
    remove(env, &name);
    original.map(|value| (name, value))
}

fn read_wiring_input(runs: &Path, reference: &WiringReference) -> Option<WiringInput> {
    let runs = runs.canonicalize().ok()?;
    let run = reference.run.canonicalize().ok()?;
    if !super::folder::is_run_folder(&runs, &run) {
        return None;
    }
    let file = run.join(WIRING_INPUT);
    if file.canonicalize().ok()? != file {
        return None;
    }
    let input: WiringInput = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    (input.fingerprint == reference.fingerprint).then_some(input)
}

fn fingerprint(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

fn set(env: &mut BTreeMap<String, String>, name: String, value: String) {
    remove(env, &name);
    env.insert(name, value);
}

fn remove(env: &mut BTreeMap<String, String>, name: &str) {
    if SYSTEM == System::Windows {
        env.retain(|key, _| !key.eq_ignore_ascii_case(name));
    } else {
        env.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn net_57_a_run_has_the_daemon_s_ssh_variables_on_windows() {
        let inherited = BTreeMap::from([("SSH_TTY".to_owned(), "the command's".to_owned())]);
        let (env, _) = build(inherited, "/work", Path::new("/Users/me/.facade"), "a3");
        let expected = match SYSTEM {
            System::Windows => std::env::var("SSH_TTY").ok(),
            System::Unix => Some("the command's".to_owned()),
        };
        assert_eq!(env.get("SSH_TTY"), expected.as_ref());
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
        let (env, notes) = build(inherited, "/work", Path::new("/Users/me/.facade"), "a3");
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
        let rule = facade_rules::find("opencode").unwrap().unwrap();
        let runs = test_runs();
        let managed = json!({
            "type": "local",
            "command": ["/test/facade-mcp", facade_rules::RUN_CREDENTIAL_ARG, "run-id"],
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
            restore_from(&mut child, Some(rule), Some(&runs));
            assert_eq!(child.get(key).map(String::as_str), original);
            assert!(!child.contains_key(LAUNCH_ENV));

            let replacement = r#"{ "permission": "ask" }"#;
            let mut edited = env.clone();
            edited.insert(key.into(), replacement.into());
            restore_from(&mut edited, Some(rule), Some(&runs));
            assert_eq!(edited[key], replacement);

            restore_from(&mut env, None, Some(&runs));
            assert_eq!(env, child);
        }
        std::fs::remove_dir_all(runs).unwrap();
    }

    #[test]
    fn opencode_child_launch_strips_only_legacy_wiring_from_an_older_run() {
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = facade_rules::find("opencode").unwrap().unwrap();
        let permissions = json!([{"action": "facade_*", "resource": "*", "effect": "allow"}]);
        let env = BTreeMap::from([(
            key.to_owned(),
            json!({
                "mcp": {"facade": {"command": ["/test/facade-mcp", facade_rules::RUN_CREDENTIAL_ARG, "old-id"]}},
                "permission": {"read": "ask", "facade_*": "allow"},
                "permissions": permissions,
            })
            .to_string(),
        )]);
        let child = crate::command_line::creator_environment(Some(env), Some(rule)).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&child[key]).unwrap(),
            json!({"permission": {"read": "ask"}, "permissions": permissions})
        );
    }

    #[test]
    fn opencode_child_launch_restores_large_inline_configuration_from_the_run_file() {
        let runs = test_runs();
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = facade_rules::find("opencode").unwrap().unwrap();
        let mut configured = json!({"mcp": {"servers": {
            "qa-data": {"type": "local", "command": ["mine"], "disabled": true,
                        "environment": {"PAYLOAD": "a".repeat(350_000)}},
        }}});
        let original = configured.to_string();
        configured["mcp"]["servers"]["facade"] = json!({
            "type": "local",
            "command": ["/test/facade-mcp", facade_rules::RUN_CREDENTIAL_ARG, "run-id"],
        });
        let mut env = BTreeMap::from([(key.to_owned(), original.clone())]);
        record_wiring(&runs, &mut env, key, configured.to_string());
        assert!(env[key].len() > 350_000 && env[LAUNCH_ENV].len() < 1024);
        let outside = runs.join("other-runs");
        std::fs::create_dir(&outside).unwrap();
        let mut foreign = env.clone();
        restore_from(&mut foreign, Some(rule), Some(&outside));
        assert_eq!(
            foreign[key], original,
            "a run outside the runs keeps the person's value"
        );

        restore_from(&mut env, Some(rule), Some(&runs));
        assert_eq!(env[key], original);
        std::fs::remove_dir_all(runs).unwrap();
    }

    /// A child launch whose run file is gone keeps the person's inline configuration: the source's
    /// cleanup takes out only the run's server, and a launch with no source keeps the value.
    #[test]
    fn opencode_child_launch_keeps_the_person_s_configuration_when_the_run_file_is_gone() {
        let runs = test_runs();
        let key = "OPENCODE_CONFIG_CONTENT";
        let rule = facade_rules::find("opencode").unwrap().unwrap();
        let original =
            json!({"mcp": {"servers": {"qa-data": {"type": "local", "command": ["mine"]}}}});
        let mut configured = original.clone();
        configured["mcp"]["servers"]["facade"] = json!({
            "type": "local",
            "command": ["/test/facade-mcp", facade_rules::RUN_CREDENTIAL_ARG, "run-id"],
        });
        let mut env = BTreeMap::from([(key.to_owned(), original.to_string())]);
        record_wiring(&runs, &mut env, key, configured.to_string());
        std::fs::remove_dir_all(&runs).unwrap();
        std::fs::create_dir_all(&runs).unwrap();

        let mut child = env.clone();
        restore_from(&mut child, Some(rule), Some(&runs));
        assert_eq!(child[key], original.to_string());
        assert!(!child.contains_key(LAUNCH_ENV));
        restore_from(&mut env, None, Some(&runs));
        assert_eq!(env[key], configured.to_string());
        std::fs::remove_dir_all(runs).unwrap();
    }

    /// A launch from inside a run gives each variable the run's entry set or removed the daemon's
    /// own value, or none where the daemon has none. A value the run's shell changed since stays,
    /// and what the entry did not touch is inherited (SET-10, START-57).
    #[test]
    fn what_a_run_s_entry_set_or_removed_takes_the_daemon_s_value_on_a_child_launch() {
        // The entry set CODEX_HOME, PATH and PROVIDER_KEY and removed KEPT; SHARED came with the
        // start.
        let given: BTreeMap<String, String> = [
            ("CODEX_HOME", "/test/codex"),
            ("PATH", "/entry/bin"),
            ("PROVIDER_KEY", "sk-entry"),
            ("SHARED", "person"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let names = ["CODEX_HOME", "PATH", "PROVIDER_KEY", "KEPT"].map(String::from);
        let (mut run, mut notes) = build(given.clone(), "/work", Path::new("/me/.facade"), "a3");
        notes.extend(entry_changes(&mut run, &given, &names));
        let note = "Set FACADE_ENTRY_ENV so a child launch leaves out this CLI entry's env.";
        assert!(notes.iter().any(|written| written == note), "{notes:?}");
        assert!(!run[ENTRY_ENV].contains("sk-entry") && !run[ENTRY_ENV].contains("/test/codex"));
        let daemon = |name: &str| match name {
            "PATH" => Some("/daemon/bin".to_owned()),
            "KEPT" => Some("daemon".to_owned()),
            _ => None,
        };

        let mut child = run.clone();
        take_back_entry(&mut child, daemon);
        assert_eq!(child["PATH"], "/daemon/bin");
        assert_eq!(child["KEPT"], "daemon");
        assert_eq!(child["SHARED"], "person");
        for gone in ["CODEX_HOME", "PROVIDER_KEY", ENTRY_ENV] {
            assert!(!child.contains_key(gone), "{gone}");
        }

        // Since the run started, its shell changed CODEX_HOME, set KEPT and unset PROVIDER_KEY.
        let mut shell = run.clone();
        shell.insert("CODEX_HOME".into(), "/shell/codex".into());
        shell.insert("KEPT".into(), "shell".into());
        shell.remove("PROVIDER_KEY");
        take_back_entry(&mut shell, |_| Some("daemon".to_owned()));
        assert_eq!(shell["CODEX_HOME"], "/shell/codex");
        assert_eq!(shell["KEPT"], "shell");
        assert_eq!(shell["PATH"], "daemon");
        assert!(!shell.contains_key("PROVIDER_KEY"));

        let (next, _) = build(run, "/work", Path::new("/me/.facade"), "a4");
        assert!(
            !next.contains_key(ENTRY_ENV),
            "a new run never inherits the record"
        );
    }

    /// The entry's value that the rule's own setting then replaced comes back first, and then goes
    /// as every value of the entry does (START-57).
    #[test]
    fn an_entry_value_the_rule_replaced_takes_the_daemon_s_value_on_a_child_launch() {
        let rule = facade_rules::find("claude").unwrap().unwrap();
        let key = "DISABLE_AUTOUPDATER";
        let given = BTreeMap::from([(key.to_owned(), "0".to_owned())]);
        let (mut run, _) = build(given.clone(), "/work", Path::new("/me/.facade"), "a3");
        assert!(entry_changes(&mut run, &given, &[key.to_owned()]).is_some());
        let generated = BTreeMap::from([(key.to_owned(), "1".to_owned())]);
        let run_folder = Path::new("/nowhere");
        assert!(apply(&mut run, Vec::new(), generated, run_folder, &mut Vec::new()).is_some());
        assert_eq!(run[key], "1");

        let mut child = run.clone();
        restore_from(&mut child, Some(rule), None);
        assert_eq!(child[key], "0", "the rule's setting is undone first");
        take_back_entry(&mut child, |_| None);
        assert!(!child.contains_key(key));
        assert!(!child.contains_key(LAUNCH_ENV) && !child.contains_key(ENTRY_ENV));
    }

    fn test_runs() -> PathBuf {
        std::env::temp_dir().join(format!("facade-wiring-{:016x}", facade_base::random_u64()))
    }

    fn record_wiring(
        runs: &Path,
        env: &mut BTreeMap<String, String>,
        key: &str,
        generated: String,
    ) {
        let mut files = super::super::RunFiles::new(runs, "a1");
        let mut contents = Vec::new();
        assert!(
            apply(
                env,
                vec![(key.into(), generated)],
                BTreeMap::new(),
                files.path(),
                &mut contents,
            )
            .is_some()
        );
        files.fill(None, contents);
        files.create().unwrap();
    }
}
