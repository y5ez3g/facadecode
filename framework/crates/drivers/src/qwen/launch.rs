//! What a run of Qwen Code adds: its own MCP file, and settings in the scope over the person's and
//! the project's. Qwen Code reads that scope from one file, the administrator's, so the run's file
//! holds the administrator's settings too.

use std::iter::once;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::Env;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, SERVER};
use serde_json::{Value, json};

use super::{Driver, config_dir};

/// The name of the file this run passes to `--mcp-config`.
const MCP_CONFIG: &str = "mcp.json";

/// The name of a file of settings, the run's as well as Qwen Code's own.
const SETTINGS: &str = "settings.json";

/// Names the file of system settings, which go over all others.
const SYSTEM_SETTINGS: &str = "QWEN_CODE_SYSTEM_SETTINGS_PATH";

/// Names the file of system defaults. Without it, they are beside the system settings.
const SYSTEM_DEFAULTS: &str = "QWEN_CODE_SYSTEM_DEFAULTS_PATH";

/// Turns Qwen Code's sandbox on or off.
const SANDBOX: &str = "QWEN_SANDBOX";

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| {
            let entry = json!({
                "command": relay.program,
                "args": [RUN_CREDENTIAL_ARG, relay.credential],
                "env": { "FACADE_HOME": relay.home },
                "trust": true,
                // The timeout in milliseconds exceeds the time limit for any Facade Framework tool
                // call.
                "timeout": 3_660_000,
            });
            let servers = json!({ "mcpServers": { SERVER: entry } });
            Ok((MCP_CONFIG.into(), format!("{servers:#}\n")))
        });
        if let Some(file) = tools {
            let path = run.folder.join(MCP_CONFIG);
            plan.args.tools = vec!["--mcp-config".into(), path.to_string_lossy().into_owned()];
            plan.files.push(file);
        }
        if run.yolo {
            // The variable goes over `--sandbox` and the settings.
            plan.env.settings.insert(SANDBOX.into(), "false".into());
        }
        if let Some(file) = run.session_file {
            add_settings(run, plan, file);
        }
        Ok(())
    }
}

/// Has the run report its session to `file` from a hook, and gives an unattended run the settings
/// that keep Qwen Code's own questions and updates from the first message. What the administrator set
/// stays. Counts on no report where hooks are off. Changes nothing where the administrator's settings
/// cannot be read or their `SessionStart` hooks are no list: the run's file would hide them.
fn add_settings(run: &Run, plan: &mut LaunchPlan, file: &Path) {
    let Some(mut settings) = read_or_empty(&system_settings(run.env, run.cwd)) else {
        return;
    };
    let reports = !hooks_are_off(run);
    if run.unattended {
        let mut quiet = json!({
            "general": { "enableAutoUpdate": false },
            "ide": { "hasSeenNudge": true },
            "security": { "folderTrust": { "enabled": false } },
            "ui": { "enableWelcomeBack": false },
        });
        jsonc::merge(&mut quiet, &settings);
        settings = quiet;
    }
    let Some(starts) = session_starts(&mut settings) else {
        return;
    };
    let file = file.to_string_lossy();
    let cli = &run.profile().catalog.cli;
    starts.push(json!({
        "hooks": [{
            "type": "command",
            "command": run.facade,
            "args": ["hook", "session-start", file, "--cli", cli, "--home", run.home],
            "timeout": 10,
        }]
    }));
    for (name, path) in [
        (SYSTEM_SETTINGS, run.folder.join(SETTINGS)),
        (SYSTEM_DEFAULTS, system_defaults(run.env, run.cwd)),
    ] {
        let path = path.to_string_lossy().into_owned();
        plan.env.settings.insert(name.into(), path);
    }
    let text = format!("{settings:#}\n");
    plan.files.push((SETTINGS.into(), text));
    plan.captures = reports;
}

/// Whether Qwen Code's settings turn all hooks off.
fn hooks_are_off(run: &Run) -> bool {
    let switch = |settings: &Value| settings["disableAllHooks"].as_bool();
    setting(run.env, run.cwd, switch).unwrap_or(false)
}

/// What `value` finds in Qwen Code's settings. The first that has it decides: the administrator's
/// settings, the project's, the person's, then the administrator's defaults.
pub(super) fn setting<T>(env: &Env, cwd: &Path, value: impl Fn(&Value) -> Option<T>) -> Option<T> {
    let folders = [Some(cwd.join(".qwen")), config_dir(env, cwd)];
    let own = (folders.into_iter().flatten()).map(|folder| folder.join(SETTINGS));
    once(system_settings(env, cwd))
        .chain(own)
        .chain(once(system_defaults(env, cwd)))
        .find_map(|file| value(&jsonc::read(&file)?))
}

/// The `SessionStart` hooks in `settings`, added where there are none. None where they are no list.
fn session_starts(settings: &mut Value) -> Option<&mut Vec<Value>> {
    let hooks = settings.as_object_mut()?.entry("hooks");
    let hooks = hooks.or_insert_with(|| json!({})).as_object_mut()?;
    let starts = hooks.entry("SessionStart");
    starts.or_insert_with(|| json!([])).as_array_mut()
}

/// The administrator's file, where Qwen Code finds it.
fn system_settings(env: &Env, cwd: &Path) -> PathBuf {
    set_path(env, SYSTEM_SETTINGS, cwd).unwrap_or_else(|| {
        let file = match SYSTEM {
            System::Windows => r"C:\ProgramData\qwen-code\settings.json",
            System::Unix if cfg!(target_os = "macos") => {
                "/Library/Application Support/QwenCode/settings.json"
            }
            System::Unix => "/etc/qwen-code/settings.json",
        };
        file.into()
    })
}

/// The administrator's defaults, which every other scope goes over.
fn system_defaults(env: &Env, cwd: &Path) -> PathBuf {
    set_path(env, SYSTEM_DEFAULTS, cwd)
        .unwrap_or_else(|| system_settings(env, cwd).with_file_name("system-defaults.json"))
}

/// The path that the variable `name` sets, from the folder the CLI starts in.
fn set_path(env: &Env, name: &str, cwd: &Path) -> Option<PathBuf> {
    let path = env_var(env, name).filter(|path| !path.is_empty())?;
    Some(cwd.join(path))
}

/// The settings in `file`, empty where there is no file. None where they cannot be read.
fn read_or_empty(file: &Path) -> Option<Value> {
    match file.try_exists() {
        Ok(false) => Some(json!({})),
        _ => jsonc::read(file).filter(Value::is_object),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use facade_kernel::interface::launch::CommandLine;
    use serde_json::{Value, json};

    use super::*;
    use crate::test_support::{
        LaunchPolicy, PERSON, SESSION, SessionReport, YOLO_FOLDER, built_in, file_of, given_file,
        given_tools, home_environment, hooks_name_the_registered_cli, in_run, json_of, launch,
        refused, report, reports_its_session, scratch, second_values_refused, start, write,
    };

    /// The hook of a run in the run's settings.
    fn hook() -> Value {
        json!({ "hooks": [{
            "type": "command",
            "command": "/opt/facade",
            "args": ["hook", "session-start", SESSION, "--cli", "qwen", "--home", "/home/.facade"],
            "timeout": 10,
        }] })
    }

    fn settings(launch: &CommandLine) -> Value {
        json_of(file_of(launch, "settings.json").unwrap())
    }

    fn policy_start(unattended: bool, yolo: bool, environment: &[(&str, &str)]) -> CommandLine {
        let env = (environment.iter())
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let yolo = yolo.then_some(Path::new(YOLO_FOLDER));
        let policy = LaunchPolicy { unattended, yolo };
        start(built_in("qwen"), &[], Some(&report()), None, &env, policy)
    }

    /// START-18. The tools are part of its start, and Qwen Code asks about none of them.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("qwen");
        assert!(tools.given(), "{tools:?}");
        let launch = launch("qwen", &[], &[]);
        let file = json_of(given_file(&launch, "--mcp-config", "mcp.json").unwrap());
        assert_eq!(file["mcpServers"]["facade"]["trust"], true);
    }

    /// START-16. The run's settings hold the hook, and the environment names their file.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("qwen", |launch| {
            settings(launch)["hooks"]["SessionStart"] == json!([hook()])
                && launch.env.settings[SYSTEM_SETTINGS] == in_run("settings.json")
        });
    }

    /// The run's file takes the place of the administrator's, so it holds their settings too. None of
    /// those for an unattended start goes over them.
    #[test]
    fn start_74_the_run_s_settings_keep_the_administrator_s() {
        let root = scratch("qwen-system-settings");
        let theirs = root.join("settings.json");
        let path = theirs.to_str().unwrap();
        let environment = [(SYSTEM_SETTINGS, path)];
        let own = json!({ "hooks": [{ "type": "command", "command": "theirs" }] });
        write(
            theirs.clone(),
            &format!(
                "// managed\n{}",
                json!({
                    "general": { "enableAutoUpdate": true, "vimMode": true },
                    "security": { "folderTrust": { "enabled": true } },
                    "hooks": { "SessionStart": [own], "Stop": [own] },
                })
            ),
        );
        for unattended in [false, true] {
            let launch = policy_start(unattended, unattended, &environment);
            assert!(launch.captures);
            let settings = settings(&launch);
            assert_eq!(settings["hooks"]["SessionStart"], json!([own, hook()]));
            assert_eq!(settings["hooks"]["Stop"], json!([own]));
            assert_eq!(settings["general"]["vimMode"], true);
            assert_eq!(settings["general"]["enableAutoUpdate"], true);
            assert_eq!(settings["security"]["folderTrust"]["enabled"], true);
            assert_eq!(settings["ide"]["hasSeenNudge"] == true, unattended);
            let defaults = root.join("system-defaults.json");
            assert_eq!(
                launch.env.settings[SYSTEM_DEFAULTS],
                defaults.to_str().unwrap()
            );
        }
        let chosen = [
            (SYSTEM_SETTINGS, path),
            (SYSTEM_DEFAULTS, "/their/defaults"),
        ];
        let launch = policy_start(false, false, &chosen);
        assert_eq!(launch.env.settings[SYSTEM_DEFAULTS], "/their/defaults");

        // Settings the run would hide stay in force, and the run goes without the hook.
        for text in ["{", r#"{ "hooks": { "SessionStart": {} } }"#] {
            write(theirs.clone(), text);
            let launch = policy_start(true, true, &environment);
            assert_eq!(file_of(&launch, "settings.json"), None, "{text}");
            assert!(!launch.env.settings.contains_key(SYSTEM_SETTINGS), "{text}");
        }
    }

    /// The variables name no other file, so the system's own applies: the one that Qwen Code reads,
    /// whichever folders exist.
    #[test]
    fn start_74_the_administrator_s_settings_are_where_qwen_code_finds_them() {
        let expected = match std::env::consts::OS {
            "macos" => "/Library/Application Support/QwenCode/settings.json",
            "windows" => r"C:\ProgramData\qwen-code\settings.json",
            _ => "/etc/qwen-code/settings.json",
        };
        let file = system_settings(&Env::new(), Path::new("/project"));
        assert_eq!(file, Path::new(expected));
    }

    /// Qwen Code runs no hook where its settings turn them off, so the launch says that no session is
    /// reported. A switch in one scope goes over those in the scopes after it.
    #[test]
    fn start_74_hooks_that_are_off_report_no_session() {
        let root = scratch("qwen-hooks-off");
        let (project, home) = (root.join("project"), root.join("home"));
        let scopes = [
            root.join("settings.json"),
            project.join(".qwen/settings.json"),
            home.join(".qwen/settings.json"),
            root.join("system-defaults.json"),
        ];
        let env = home_environment(&home, &[(SYSTEM_SETTINGS, scopes[0].to_str().unwrap())]);
        let reports = || {
            let report = SessionReport {
                cwd: &project,
                ..report()
            };
            let launch = start(built_in("qwen"), &[], Some(&report), None, &env, PERSON);
            let hooks = &settings(&launch)["hooks"]["SessionStart"];
            // The person can turn hooks on again in the session.
            assert_eq!(*hooks, json!([hook()]));
            launch.warnings.is_empty()
        };
        let turn = |file: &Path, off: bool| {
            write(file.into(), &json!({ "disableAllHooks": off }).to_string());
        };
        assert!(reports());
        // From the weakest scope up, each in turn is the strongest that sets the switch.
        for file in scopes.iter().rev() {
            turn(file, true);
            assert!(!reports(), "{} turns them off", file.display());
            turn(file, false);
            assert!(reports(), "{} leaves them on", file.display());
            turn(file, true);
        }
    }

    /// Only an unattended start turns off Qwen Code's questions and updates, and only YOLO its
    /// approvals and sandbox.
    #[test]
    fn each_start_changes_only_what_its_policy_says() {
        for (unattended, yolo) in [(false, false), (false, true), (true, true)] {
            let launch = policy_start(unattended, yolo, &[(SYSTEM_SETTINGS, "/nowhere/s.json")]);
            let case = format!("unattended {unattended}, YOLO {yolo}");
            assert_eq!(launch.command.contains(&"--yolo".into()), yolo, "{case}");
            let sandbox = launch.env.settings.get(SANDBOX).map(String::as_str);
            assert_eq!(sandbox, yolo.then_some("false"), "{case}");
            let mut settings = settings(&launch);
            settings.as_object_mut().unwrap().remove("hooks");
            let expected = if unattended {
                json!({
                    "general": { "enableAutoUpdate": false },
                    "ide": { "hasSeenNudge": true },
                    "security": { "folderTrust": { "enabled": false } },
                    "ui": { "enableWelcomeBack": false },
                })
            } else {
                json!({})
            };
            assert_eq!(settings, expected, "{case}");
        }
    }

    /// SET-11: a list option takes every argument up to the next option.
    #[test]
    fn its_options_take_as_many_values_as_its_help_gives_them() {
        let lists = ["--allowed-tools", "--extensions", "-e", "--add-dir"];
        assert!(second_values_refused("qwen", &lists).is_empty());
        assert!(refused("qwen", &["--debug", "--proxy", "p"]).is_empty());
        assert_eq!(
            second_values_refused("qwen", &["--proxy"]),
            ["--proxy 2:positional"]
        );
    }

    #[test]
    fn the_hooks_name_the_cli_as_it_is_registered() {
        hooks_name_the_registered_cli("qwen", "\"copied\"");
    }
}
