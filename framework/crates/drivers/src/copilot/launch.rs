//! A Copilot run gets its MCP override from a file of the run's that a late argument names and
//! its session report from a plugin of the run's. A child's environment loses an earlier run's
//! instructions folder.

use std::path::Path;

use facade_base::files::same_path;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{powershell_word, shell_word};
use facade_base::system::env_var;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::json;

use super::Driver;

/// The run's MCP override, which a late argument names.
const MCP_CONFIG: &str = "copilot-mcp.json";
/// The plugin that reports the run's session.
const PLUGIN: &str = "copilot-session";
const INSTRUCTIONS_DIR: &str = "copilot-instructions";
const INSTRUCTIONS_DIRS_ENV: &str = "COPILOT_CUSTOM_INSTRUCTIONS_DIRS";

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        leave_out_other_instructions(run, plan);
        if let Some(relay) = plan.give_tools(run, Ok) {
            add_tools(plan, run, &relay);
        }
        if let Some(file) = run.session_file {
            report(plan, run, file);
        }
        Ok(())
    }
}

/// Copilot's highest-priority MCP override names Facade Framework's server for the run, so it wins over a
/// `facade` server in any other source. Its tools stay loaded: when Copilot defers them behind tool search,
/// a later turn's search no longer lists the tools an earlier turn loaded, and the model says it has no
/// `send_message`. Copilot leaves a server's instructions out of its prompt unless an option includes
/// them (START-5).
fn add_tools(plan: &mut LaunchPlan, run: &Run, relay: &Relay) {
    let server = json!({
        "type": "local",
        "command": relay.program,
        "args": [RUN_CREDENTIAL_ARG, relay.credential],
        "env": { "FACADE_HOME": relay.home },
        "tools": ["*"],
        "deferTools": "never",
    });
    let config = json!({ "mcpServers": { SERVER: server } });
    plan.args.tools.extend([
        format!("--allow-tool={SERVER}"),
        "--allow-all-mcp-server-instructions".into(),
    ]);
    let file = run.folder.join(MCP_CONFIG);
    let late = format!("--additional-mcp-config=@{}", file.display());
    plan.args.late.push(late);
    plan.files
        .push((MCP_CONFIG.into(), format!("{config:#}\n")));
}

/// Leaves another run's private instructions folder out of the list this run inherits
/// (START-57): a folder a run added for itself is not the person's own.
fn leave_out_other_instructions(run: &Run, plan: &mut LaunchPlan) {
    let Some(dirs) = env_var(run.env, INSTRUCTIONS_DIRS_ENV) else {
        return;
    };
    let runs = run.folder.parent().and_then(|agent| agent.parent());
    let own = run.folder.join(INSTRUCTIONS_DIR);
    let kept: Vec<_> = dirs
        .split(',')
        .filter(|dir| {
            !(Path::new(dir) != own && runs.is_some_and(|runs| added_by_run(Path::new(dir), runs)))
        })
        .collect();
    if kept.join(",") != dirs {
        plan.env
            .settings
            .insert(INSTRUCTIONS_DIRS_ENV.into(), kept.join(","));
    }
}

/// Whether `path` identifies a folder added by a run. The path must have the form
/// `<runs>/<agent>/<run>/copilot-instructions`. No component below `runs` may be `..` or a
/// symbolic link.
fn added_by_run(path: &Path, runs: &Path) -> bool {
    let levels: Vec<&Path> = path.ancestors().take(4).collect();
    let [_, _, _, root] = levels[..] else {
        return false;
    };
    path.ends_with(INSTRUCTIONS_DIR)
        && same_path(root, runs)
        && (levels[..3].iter()).all(|level| level.file_name().is_some() && !level.is_symlink())
}

/// Adds the plugin whose session-start hook reports the session to `file`.
fn report(plan: &mut LaunchPlan, run: &Run, file: &Path) {
    let plugin = run.folder.join(PLUGIN);
    let manifest = json!({ "name": "facade-code-session", "version": "1.0.0" });
    let file = file.to_string_lossy();
    let cli = &run.profile().catalog.cli;
    let bash = format!(
        "exec {} hook session-start {} --cli {cli} --home {}",
        shell_word(run.facade),
        shell_word(&file),
        shell_word(run.home),
    );
    let powershell = format!(
        "& {} 'hook' 'session-start' {} '--cli' {} '--home' {}; exit $LASTEXITCODE",
        powershell_word(run.facade),
        powershell_word(&file),
        powershell_word(cli),
        powershell_word(run.home),
    );
    let hooks = json!({
        "version": 1,
        "hooks": {
            "SessionStart": [{
                "type": "command",
                "bash": bash,
                "powershell": powershell,
                "timeoutSec": 10
            }]
        }
    });
    plan.args
        .tools
        .push(format!("--plugin-dir={}", plugin.display()));
    for (name, value) in [
        (".plugin/plugin.json", manifest),
        ("hooks/hooks.json", hooks),
    ] {
        let file = (format!("{PLUGIN}/{name}"), format!("{value:#}\n"));
        plan.files.push(file);
    }
    plan.captures = true;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use facade_kernel::interface::launch::GivenTools;
    use serde_json::Value;

    use crate::test_support::{
        LaunchPolicy, SESSION, YOLO_FOLDER, adds_to_environment, built_in, file_of, given_tools,
        in_run, json_of, launch, launch_in, refused, report, reports_its_session, scratch,
        second_values_refused, start, write, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("copilot");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. Both the Bash and PowerShell commands in the plugin's `SessionStart` hook specify
    /// the run's session file.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("copilot", |launch| {
            let folder = format!("--plugin-dir={}", in_run("copilot-session"));
            let hooks =
                json_of(file_of(launch, "copilot-session/hooks/hooks.json").unwrap_or("null"));
            let hook = &hooks["hooks"]["SessionStart"][0];
            let names =
                |shell: &str| (hook[shell].as_str()).is_some_and(|text| text.contains(SESSION));
            launch.command.contains(&folder) && names("bash") && names("powershell")
        });
    }

    /// A selected plugin that is neither installed nor in a local directory marketplace is not on the
    /// machine: a Copilot run in a folder whose Claude settings select one is given the tools.
    #[test]
    fn copilot_is_given_the_tools_beside_a_selected_plugin_that_is_not_on_the_machine() {
        let root = scratch("copilotremoteplugin");
        let (home, cwd) = (root.join("home"), root.join("project"));
        write(
            cwd.join(".claude/settings.json"),
            r#"{
            "enabledPlugins": { "codex@openai-codex": true },
            "extraKnownMarketplaces": {
                "openai-codex": { "source": { "source": "github", "repo": "openai/codex-plugin-cc" } }
            }
        }"#,
        );
        let launch = launch_in(&cwd, "copilot", &[], &[("HOME", home.to_str().unwrap())]);
        assert_eq!(launch.tools, GivenTools::Injected, "{:?}", launch.tools);
    }

    /// Copilot 1.0.116 defers MCP tools behind tool search once a run has more than 30 tools, and a later
    /// turn's search no longer lists the tools an earlier turn loaded. Facade's tools stay loaded.
    #[test]
    fn copilot_keeps_facade_tools_out_of_tool_search() {
        let root = scratch("copilot-defer");
        let (home, cwd) = (root.join("home"), root.join("project"));
        std::fs::create_dir_all(&cwd).unwrap();
        let launch = launch_in(&cwd, "copilot", &[], &[("HOME", home.to_str().unwrap())]);
        let (_, text) = launch
            .files
            .iter()
            .find(|(file, _)| file == "copilot-mcp.json")
            .unwrap();
        let config = serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(config["mcpServers"]["facade"]["deferTools"], "never");
        assert_eq!(launch.tools, GivenTools::Injected);
    }

    /// START-5, START-34: the server gives the run its instructions. No launch adds an
    /// instructions folder or file beside the person's instructions.
    #[test]
    fn copilot_adds_no_run_instructions_beside_the_person_s_instructions() {
        let launch = launch(
            "copilot",
            &["--allow-all-mcp-server-instructions"],
            &[("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", "/person,/project")],
        );
        assert!(
            launch
                .files
                .iter()
                .all(|(name, text)| !name.contains("copilot-instructions")
                    && !text.contains("You are Facade agent")),
            "no run instructions: {:?}",
            launch.files
        );
        assert!(
            !launch
                .env
                .own
                .contains_key("COPILOT_CUSTOM_INSTRUCTIONS_DIRS"),
            "no instructions folder added: {:?}",
            launch.env.own
        );
    }

    /// START-57. A run leaves another run's copilot-instructions folder out of the list it
    /// inherits, and keeps the person's own folders and its own run's.
    #[test]
    fn a_run_leaves_out_another_run_s_instructions_folder() {
        let runs = "/home/.facade/framework/runs";
        let dirs =
            format!("mine,{runs}/a2/1f/copilot-instructions,{runs}/a3/1f/copilot-instructions");
        let some = launch(
            "copilot",
            &[],
            &[("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", &dirs)],
        );
        assert_eq!(
            some.env.settings.get("COPILOT_CUSTOM_INSTRUCTIONS_DIRS"),
            Some(&format!("mine,{runs}/a3/1f/copilot-instructions")),
            "{:?}",
            some.env.settings
        );
        let leave_all = format!("{runs}/a2/1f/copilot-instructions");
        let none = launch(
            "copilot",
            &[],
            &[("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", &leave_all)],
        );
        assert_eq!(
            none.env.settings.get("COPILOT_CUSTOM_INSTRUCTIONS_DIRS"),
            Some(&String::new())
        );
    }

    /// SET-11: each option Copilot's help writes with `[<tools>...]` takes every argument up to the
    /// next option, as Copilot reads it, so an entry written as the help shows is no problem. A
    /// value after `=` is the option's only one, and an option the help gives one value, as
    /// `--add-dir`, takes one.
    #[test]
    fn copilot_s_list_options_take_every_value_up_to_the_next_option() {
        let lists = [
            "--allow-tool",
            "--allow-url",
            "--available-tools",
            "--deny-tool",
            "--deny-url",
            "--excluded-tools",
            "--secret-env-vars",
        ];
        assert_eq!(second_values_refused("copilot", &lists), [""; 0]);
        assert_eq!(
            refused(
                "copilot",
                &["--excluded-tools=web_fetch", "session_history"]
            ),
            ["1:positional"]
        );
        assert_eq!(
            refused("copilot", &["--add-dir", "/a", "/b"]),
            ["2:positional"]
        );
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays. This launch adds nothing; the cleanup still takes an earlier run's instructions
    /// folder out of a child's environment.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(!adds_to_environment("copilot", &[("PATH", "/bin")]));
        let person = [("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", "/person,/project")];
        assert!(!adds_to_environment("copilot", &person));
    }

    /// The last argument supplies the run's MCP configuration. Copilot can use Facade Framework's
    /// tools without approval and puts the server's instructions in its prompt.
    #[test]
    fn copilot_takes_the_run_s_server_from_its_last_argument() {
        let launch = launch("copilot", &["--model", "m"], &[]);
        let config = format!("--additional-mcp-config=@{}", in_run("copilot-mcp.json"));
        assert_eq!(launch.command.last(), Some(&config));
        let has = |option: &str| launch.command.iter().any(|arg| arg == option);
        assert!(has("--allow-tool=facade"), "{:?}", launch.command);
        assert!(has("--allow-all-mcp-server-instructions"));
    }

    /// SEC-2. With YOLO on, Copilot approves every tool and runs without its sandbox.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        yolo_adds("copilot", &["--allow-all", "--no-sandbox"], None);
    }

    /// SEC-3, START-34. An unattended launch with YOLO on sets COPILOT_ALLOW_ALL=true, so Copilot
    /// does not ask whether to trust the workspace folder.
    #[test]
    fn unattended_yolo_sets_copilot_allow_all() {
        let launch = start(
            built_in("copilot"),
            &[],
            Some(&report()),
            None,
            &BTreeMap::new(),
            LaunchPolicy {
                unattended: true,
                yolo: Some(Path::new(YOLO_FOLDER)),
            },
        );
        assert_eq!(
            launch
                .env
                .settings
                .get("COPILOT_ALLOW_ALL")
                .map(String::as_str),
            Some("true")
        );
    }

    /// A `facade` server the person disabled, by option or in settings, withholds no tools and
    /// earns no launch note: the run's own server stays named `facade`, and the person's file
    /// stays as it is.
    #[test]
    fn a_disabled_facade_server_of_the_person_s_own_withholds_no_tools() {
        let root = scratch("copilot-disabled-facade");
        let (home, cwd) = (root.join("home"), root.join("project"));
        std::fs::create_dir_all(&cwd).unwrap();
        let env = [("HOME", home.to_str().unwrap())];
        let settings = home.join(".copilot").join("settings.json");
        let text = r#"{ "disabledMcpServers": ["facade"] }"#;
        write(settings.clone(), text);
        let started = launch_in(&cwd, "copilot", &[], &env);
        assert_eq!(started.tools, GivenTools::Injected);
        assert!(started.warnings.is_empty(), "{:?}", started.warnings);
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);
        let disabled = launch_in(&cwd, "copilot", &["--disable-mcp-server", "facade"], &env);
        assert_eq!(disabled.tools, GivenTools::Injected);
        assert!(disabled.warnings.is_empty(), "{:?}", disabled.warnings);
    }
}
