//! A Copilot run gets its MCP override from a file of the run's that a late argument names, its
//! instructions from a folder of the run's, and its session report from a plugin of the run's. A
//! child's environment loses the instructions folder.
//!
//! The person's options and Copilot's settings can turn off a server named `facade`, the name of
//! the run's server; the run's launch notes then say so.

use std::ffi::OsStr;
use std::path::Path;

use facade_base::files::same_path;
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{powershell_word, shell_word};
use facade_base::system::{env_var, remove_env_var, set_env_var};
use facade_kernel::interface::Env;
use facade_kernel::interface::launch::{FilePart, Launch, LaunchPlan, NoteAt, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use facade_kernel::interface::session::SESSION_FILE;
use serde::Deserialize;
use serde_json::json;

use super::{Driver, config_dir};

/// The run's MCP override, which a late argument names.
const MCP_CONFIG: &str = "copilot-mcp.json";
/// The plugin that reports the run's session.
const PLUGIN: &str = "copilot-session";
const INSTRUCTIONS_DIR: &str = "copilot-instructions";
const INSTRUCTIONS_DIRS_ENV: &str = "COPILOT_CUSTOM_INSTRUCTIONS_DIRS";

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        if let Some(relay) = plan.give_tools(run, Ok) {
            add_tools(plan, run, &relay);
        }
        if let Some(file) = run.session_file {
            report(plan, run, file);
        }
        Ok(())
    }

    fn leave_run(&self, env: &mut Env, runs: &Path) {
        drop_instructions(env, runs);
    }
}

/// Copilot's highest-priority MCP override names Facade Framework's server for the run, so it wins over a
/// `facade` server in any other source. Its tools stay loaded: when Copilot defers them behind tool search,
/// a later turn's search no longer lists the tools an earlier turn loaded, and the model says it has no
/// `send_message`. START-5, START-34: Copilot reads the managed instructions from the run's
/// private custom instructions directory.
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
    let folder = run.folder.join(INSTRUCTIONS_DIR);
    let dirs = match env_var(run.env, INSTRUCTIONS_DIRS_ENV) {
        Some(dirs) => format!("{dirs},{}", folder.display()),
        None => folder.to_string_lossy().into_owned(),
    };
    plan.args.tools.push(format!("--allow-tool={SERVER}"));
    let file = run.folder.join(MCP_CONFIG);
    let late = format!("--additional-mcp-config=@{}", file.display());
    plan.args.late.push(late);
    plan.env.own.insert(INSTRUCTIONS_DIRS_ENV.into(), dirs);
    let config = (MCP_CONFIG.into(), format!("{config:#}\n"));
    let instructions = (
        format!("{INSTRUCTIONS_DIR}/.github/instructions/facade.instructions.md"),
        relay.instructions.to_owned(),
    );
    plan.files.push((FilePart::Tools, config));
    plan.files.push((FilePart::Tools, instructions));
    if let Some(notice) = notice(run) {
        plan.note(NoteAt::Warning, notice);
    }
}

/// Removes the run's private instructions folder from the list of paths the child inherits
/// (START-57).
fn drop_instructions(env: &mut Env, runs: &Path) {
    let Some(dirs) = env_var(env, INSTRUCTIONS_DIRS_ENV) else {
        return;
    };
    let agent = env_var(env, "FACADE_AGENT");
    let kept: Vec<_> = dirs
        .split(',')
        .filter(|dir| !added_by_run(Path::new(dir), runs, agent))
        .collect();
    let value = (!kept.is_empty()).then(|| kept.join(","));
    if value.as_deref() == Some(dirs) {
        return;
    }
    match value {
        Some(value) => set_env_var(env, INSTRUCTIONS_DIRS_ENV, value),
        None => remove_env_var(env, INSTRUCTIONS_DIRS_ENV),
    }
}

/// Whether `path` identifies a folder added by a run. The path must have the form
/// `<runs>/<agent>/<run>/copilot-instructions`. If `FACADE_AGENT` is set, `<agent>` must match it.
/// Otherwise, the run folder must contain a session file. No component below `runs` may be `..` or
/// a symbolic link.
fn added_by_run(path: &Path, runs: &Path, agent: Option<&str>) -> bool {
    let levels: Vec<&Path> = path.ancestors().take(4).collect();
    let [_, run, owner, root] = levels[..] else {
        return false;
    };
    let is_source = match agent {
        Some(agent) => owner.file_name() == Some(OsStr::new(agent)),
        None => run.join(SESSION_FILE).is_file(),
    };
    is_source
        && path.ends_with(INSTRUCTIONS_DIR)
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
        plan.files.push((FilePart::Report, file));
    }
    plan.captures = true;
}

/// The launch note where the person's options or Copilot's settings turn off a server named
/// `facade`.
fn notice(run: &Run) -> Option<&'static str> {
    let (grammar, words) = (run.profile().arguments(), run.words);
    let names_facade = |option| {
        grammar
            .found(words, option)
            .iter()
            .any(|found| found.value.as_deref() == Some(SERVER))
    };
    if names_facade("--disable-mcp-server") {
        return Some("GitHub Copilot CLI's facade MCP server is disabled by --disable-mcp-server.");
    }
    if names_facade("--enable-mcp-server") {
        return None;
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct McpSettings {
        disabled_mcp_servers: Vec<String>,
        #[serde(default)]
        enabled_mcp_servers: Vec<String>,
    }
    let path = config_dir(grammar, run.cwd, run.env, words)?.join("settings.json");
    let settings: McpSettings = serde_json::from_value(jsonc::read(&path)?).ok()?;
    let lists_facade = |servers: &[String]| servers.iter().any(|name| name == SERVER);
    (lists_facade(&settings.disabled_mcp_servers) && !lists_facade(&settings.enabled_mcp_servers))
        .then_some("GitHub Copilot CLI's facade MCP server is disabled in its settings.json.")
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use crate::test_support::{
        SESSION, adds_to_environment, built_in, describes, facade_server, file_of, given_tools,
        in_run, json_of, launch, launch_in, refused, reports_its_session, scratch,
        second_values_refused, write,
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
        assert_eq!(launch.tools, facade_server(), "{:?}", launch.tools);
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
        assert_eq!(launch.tools, facade_server());
    }

    /// START-5, START-34: Copilot reads the managed text from a run-private custom instruction file.
    #[test]
    fn copilot_adds_run_instructions_beside_the_person_s_instructions() {
        let launch = launch(
            "copilot",
            &["--allow-all-mcp-server-instructions"],
            &[("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", "/person,/project")],
        );
        let filename = "copilot-instructions/.github/instructions/facade.instructions.md";
        assert_eq!(
            launch.files.iter().find(|(name, _)| name == filename),
            Some(&(filename.into(), "You are Facade agent #a3.".into()))
        );
        assert!(launch.entries.tools.is_none());
        assert_eq!(
            launch.env.own["COPILOT_CUSTOM_INSTRUCTIONS_DIRS"],
            format!("/person,/project,{}", in_run("copilot-instructions")),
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
    /// stays.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(adds_to_environment("copilot", &[("PATH", "/bin")]));
        let person = [("COPILOT_CUSTOM_INSTRUCTIONS_DIRS", "/person,/project")];
        assert!(adds_to_environment("copilot", &person));
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "copilot",
            "--additional-mcp-config",
            Some("copilot-mcp.json"),
            &[
                "Added --additional-mcp-config.",
                "SessionStart",
                "Configured the facade MCP server",
                "Set COPILOT_CUSTOM_INSTRUCTIONS_DIRS to load Facade Framework instructions for managed agents from this run's private folder.",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
            let option = "--allow-all-mcp-server-instructions";
            assert!(!launch.command.iter().any(|arg| arg == option));
        }
    }

    #[test]
    fn a_hook_gives_the_run_its_instructions() {
        assert!(built_in("copilot").instructs_by_hook());
    }
}
