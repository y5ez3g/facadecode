//! Gives the kernel's environment algorithms the CLIs' rules, the daemon's own environment and the
//! files of earlier runs.

use std::collections::BTreeMap;
use std::path::Path;

use facade_kernel::interface::environment::{self, restore_settings, take_back_entry};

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
    runs: &Path,
    own: &BTreeMap<String, String>,
) {
    // The daemon may have started inside a run. Undo that run's changes on a copy of the daemon's
    // environment before using the copy to restore values in `env` (SEC-22, START-41).
    let mut own = own.clone();
    // Undo the launch changes in reverse order. The launch applied the CLI entry's `env` first,
    // then the driver's changes, then the settings.
    for env in [&mut *env, &mut own] {
        restore_settings(env, catalog());
        for cli in catalog().clis() {
            cli.leave_run(env, runs);
        }
    }
    take_back_entry(env, own);
}

/// The environment a creator's CLI started with, `env` as read from its process, less the wiring
/// and launch settings its rule added and what its entry's `env` set or removed, so one CLI's
/// settings never reach another's (START-41, START-57). The caller read the running process by its
/// keeper-verified identity.
pub(super) fn creator_environment(
    mut env: BTreeMap<String, String>,
    runs: &Path,
    own: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    restore_launch_environment(&mut env, runs, own);
    env.retain(|name, _| !name.eq_ignore_ascii_case("FACADE_AGENT"));
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_base::system::{SYSTEM, System};
    use facade_kernel::interface::environment::{ENTRY_ENV, LAUNCH_ENV, RunVariables};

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

    /// The entry's value that the rule's own setting then replaced comes back first, and then goes
    /// as every value of the entry does (START-57).
    #[test]
    fn an_entry_value_the_rule_replaced_takes_the_daemon_s_value_on_a_child_launch() {
        let key = "DISABLE_AUTOUPDATER";
        let given = BTreeMap::from([(key.to_owned(), "0".to_owned())]);
        let (home, own) = (Path::new("/me/.facade"), BTreeMap::new());
        let (mut run, _) = build(given.clone(), "/work", home, "a3", &own);
        assert!(environment::entry_changes(&mut run, &given, &[key.to_owned()]).is_some());
        let added = RunVariables {
            settings: BTreeMap::from([(key.to_owned(), "1".to_owned())]),
            ..RunVariables::default()
        };
        assert!(environment::apply(&mut run, added).is_some());
        assert_eq!(run[key], "1");

        let mut child = run.clone();
        restore_settings(&mut child, catalog());
        assert_eq!(child[key], "0", "the rule's setting is undone first");
        take_back_entry(&mut child, own);
        assert!(!child.contains_key(key));
        assert!(!child.contains_key(LAUNCH_ENV) && !child.contains_key(ENTRY_ENV));
    }

    /// [`creator_environment`] where no run saved its input and the daemon has no variables.
    fn from_creator(read: BTreeMap<String, String>) -> BTreeMap<String, String> {
        creator_environment(read, Path::new("/nowhere"), &BTreeMap::new())
    }

    /// Checks that a verified run passes on its ordinary environment without its identity. Starting
    /// the next run also removes variables marked `per_run`.
    #[test]
    fn a_creator_s_environment_comes_without_what_its_rule_added() {
        let read: BTreeMap<String, String> = [
            ("FACADE_AGENT", "a1"),
            ("FAKECLI_SESSION_HOOK", "/opt/facade hook"),
            ("MINE", "kept"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let env = from_creator(read);
        assert!(!env.contains_key("FACADE_AGENT"));
        let (next, _) = build(
            env,
            "/work",
            Path::new("/me/.facade"),
            "a2",
            &BTreeMap::new(),
        );
        let set = ["TERM", "COLORTERM", "PWD", "FACADE_HOME", "FACADE_AGENT"];
        let mut names = next.keys().filter(|name| !set.contains(&name.as_str()));
        assert_eq!(
            (names.next().map(String::as_str), names.next()),
            (Some("MINE"), None)
        );
    }

    /// Checks that Copilot's driver removes the source run's private instructions path and keeps
    /// the person's paths and those of other agents. This applies whether an agent or a shell
    /// starts the child (START-57).
    #[test]
    fn a_copilot_child_keeps_only_the_person_s_instruction_directories() {
        let others = "/home/.facade/framework/runs/a2/1f/copilot-instructions,/project";
        let read = BTreeMap::from([
            ("FACADE_HOME".into(), "/home/.facade".into()),
            ("FACADE_AGENT".into(), "a1".into()),
            (
                "COPILOT_CUSTOM_INSTRUCTIONS_DIRS".into(),
                format!("/person,/home/.facade/framework/runs/a1/1f/copilot-instructions,{others}"),
            ),
        ]);
        let (runs, own) = (Path::new("/home/.facade/framework/runs"), BTreeMap::new());
        let inherited = creator_environment(read.clone(), runs, &own);
        let left = format!("/person,{others}");
        assert_eq!(inherited["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"], left);
        assert!(!inherited.contains_key("FACADE_AGENT"));

        let mut shell = read;
        restore_launch_environment(&mut shell, runs, &own);
        assert_eq!(shell["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"], left);
    }
}
