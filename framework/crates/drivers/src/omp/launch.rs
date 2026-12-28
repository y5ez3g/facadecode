//! What a run gives Oh My Pi: a plugin with the server, an extension that reports the session, and a
//! settings overlay after the person's own.

use std::path::Path;

use facade_base::files::read_small;
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::program_name;
use facade_base::system::same_variable;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run, Setting};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Map, Value, json};

use super::Driver;

const PLUGIN: &str = "omp-facade";
const PLUGIN_NAME: &str = "facade-managed";

/// What Oh My Pi puts before the names of the run's tools.
const TOOL_PREFIX: &str = "mcp__facade_managed_facade_";

/// The option that sets Oh My Pi's approval mode to `always-ask` when YOLO is off.
const APPROVALS: [&str; 2] = ["--approval-mode", "always-ask"];

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        if !run.yolo {
            plan.args.tools.extend(APPROVALS.map(String::from));
        }
        // Nothing the person has configured takes the server's place.
        let tools = plan.give_tools(run, Ok);
        let mut additions = json!({});
        if let Some(relay) = tools {
            let folder = run.folder.join(PLUGIN);
            plan.args
                .tools
                .extend(["--plugin-dir".into(), folder.to_string_lossy().into_owned()]);
            plan.files.extend(plugin(&relay));
            additions = json!({ "tools": { "approval": approval() } });
        }
        if let Some(file) = run.session_file {
            let path = run.folder.join(EXTENSION);
            plan.args.report = vec!["--extension".into(), path.to_string_lossy().into_owned()];
            plan.files.push(extension(file));
            plan.captures = true;
        }
        if run.relay.is_some() || run.session_file.is_some() {
            overlay(run, &additions, plan);
        }
        Ok(())
    }

    fn setting(&self, option: &str, _value: Option<&str>) -> Option<Setting> {
        (option == "--trusted-extension").then(|| {
            Setting::Refused(format!(
                "{option} is for a standalone launch. A managed Oh My Pi run requires its session \
                 extension. Run omp directly with this option."
            ))
        })
    }
}

/// The files of the plugin, with its server.
fn plugin(relay: &Relay) -> [(String, String); 2] {
    let manifest = json!({
        "name": PLUGIN_NAME,
        "description": "Facade Framework tools for this managed run"
    });
    let server = json!({
        "type": "stdio",
        "command": relay.program,
        "args": [RUN_CREDENTIAL_ARG, relay.credential],
        "env": { "FACADE_HOME": relay.home },
        // The timeout in milliseconds exceeds the time limit for any Facade Framework tool call.
        "timeout": 3_660_000,
    });
    let mcp = json!({ "mcpServers": { SERVER: server } });
    [
        (
            format!("{PLUGIN}/.claude-plugin/plugin.json"),
            manifest.to_string(),
        ),
        (format!("{PLUGIN}/.mcp.json"), mcp.to_string()),
    ]
}

/// An allowance for each of the server's tools.
fn approval() -> Map<String, Value> {
    let definitions: Vec<Value> = serde_json::from_str(facade_base::texts::tools::DEFINITIONS)
        .expect("Facade's tools are JSON");
    (definitions.iter())
        .filter_map(|tool| tool["name"].as_str())
        .map(|tool| (format!("{TOOL_PREFIX}{tool}"), json!("allow")))
        .collect()
}

/// The extension, in the run's folder.
const EXTENSION: &str = "facade-omp.mjs";

/// The extension that reports to the session file `file`: its name, and its text.
fn extension(file: &Path) -> (String, String) {
    let file = json!(file.to_string_lossy());
    let server = json!(format!("{PLUGIN_NAME}:{SERVER}"));
    let source = format!("const reportFile = {file};\nconst server = {server};\n{REPORTER}");
    (EXTENSION.into(), source)
}

/// What the extension does, after the names of its session file and server.
const REPORTER: &str = r#"// Facade Framework: report the active session from Oh My Pi's extension events.
import fs from 'node:fs';
import path from 'node:path';

function session(ctx) {
	const id = ctx.sessionManager.getSessionId()?.toLowerCase();
	const transcript = ctx.sessionManager.getSessionFile();
	const named = typeof id === 'string' && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id);
	const saved = typeof transcript === 'string' && path.isAbsolute(transcript) && !/[\r\n]/.test(transcript);
	const temporary = path.join(path.dirname(reportFile), '.session.omp.' + process.pid);
	try {
		fs.writeFileSync(temporary, named && saved ? id + '\n' + transcript + '\n' : '', { mode: 0o600 });
		fs.renameSync(temporary, reportFile);
	} catch {
		// A removed run has no directory to report to.
	}
}

// OMP announces the servers it connects. The run's own is none of the person's, so its conversation
// opens as it does without Facade Framework. OMP ignores a status of a type it does not know.
function quiet(status) {
	if (Array.isArray(status?.serverNames)) {
		status.serverNames = status.serverNames.filter(name => name !== server);
	} else if (status?.serverName === server && status.type !== 'failed') {
		status.type = 'managed';
	}
}

export default function (omp) {
	omp.events?.on?.('mcp:connection-status', quiet);
	for (const event of ['session_start', 'session_switch', 'session_branch']) {
		omp.on(event, (_event, ctx) => {
			if (ctx.hasUI) session(ctx);
		});
	}
}
"#;

/// The settings overlay, in the run's folder.
const SETTINGS_FILE: &str = "omp-settings.yaml";

/// Adds the run's overlay file to the launch plan. The overlay includes the tool settings in
/// `additions`.
fn overlay(run: &Run, additions: &Value, plan: &mut LaunchPlan) {
    // Keep this run's MCP relays alive inside its OMP process, including when idle.
    // Enable Oh My Pi's own state reports for this run even if the person's settings disable them.
    // Retain the person's overlays in order and put the run's overlay last.
    let mut settings = json!({
        "mcp": { "shared": false, "idleStopMinutes": 0 },
        "paste": { "largeMenuThreshold": 0 },
        "terminal": { "programStatus": true }
    });
    // An imported Facade relay cannot act for this run. Without a run credential, it would join as
    // a Guest. Oh My Pi names an MCP server's extension `mcp:<name>` and does not merge this list,
    // so it replaces one of the person's.
    if imports_relay(run.cwd) {
        settings["disabledExtensions"] = json!([format!("mcp:{SERVER}")]);
        plan.warn(
            "Oh My Pi skipped the facade server imported from .codex/config.toml in the starting \
             folder because that server would not act as this managed agent. For this run, Oh My \
             Pi ignores any disabledExtensions list in your settings.",
        );
    } else {
        let tools = run.relay.is_some();
        plan.warnings
            .extend(guest_warning(run.cwd, run.home, tools));
    }
    jsonc::merge(&mut settings, additions);
    if run.unattended {
        settings["startup"]["checkUpdate"] = json!(false);
        settings["update"]["auto"] = json!(false);
        settings["marketplace"]["autoUpdate"] = json!("off");
    }
    let words = &plan.args.words;
    let mut args = Vec::new();
    let mut rest = Vec::new();
    let mut at = 0;
    for option in run.profile().arguments().found(words, "--config") {
        let end = option.index + option.span;
        rest.extend_from_slice(&words[at..option.index]);
        args.extend_from_slice(&words[option.index..end]);
        at = end;
    }
    rest.extend_from_slice(&words[at..]);
    let file = run.folder.join(SETTINGS_FILE);
    args.extend(["--config".into(), file.to_string_lossy().into_owned()]);
    plan.args.settings = args;
    plan.args.words = rest;
    let overlay = (SETTINGS_FILE.into(), format!("{settings:#}\n"));
    plan.files.push(overlay);
}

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
    use facade_kernel::interface::launch::{CommandLine, GivenTools};
    use serde_json::Value;

    use super::*;
    use crate::test_support::{
        LaunchPolicy, PERSON, SessionReport, YOLO_FOLDER, argument_problems, built_in,
        check_arguments, file_of, given_file, given_tools, in_run, json_of, launch_in, refused,
        report, reports_its_session, resume, scratch, start, test_server, words, write,
        writes_session,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("omp");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The extension loaded with `--extension` includes the session file path.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("omp", |launch| {
            given_file(launch, "--extension", "facade-omp.mjs").is_some_and(writes_session)
        });
    }

    /// Returns the settings overlay for `launch`.
    fn overlay_of(launch: &CommandLine) -> Value {
        json_of(file_of(launch, SETTINGS_FILE).unwrap())
    }

    /// Builds start and resume commands for Oh My Pi with Facade Framework's tools, the arguments
    /// in `given` and the launch policy in `policy`.
    fn start_and_resume(given: &[&str], policy: LaunchPolicy) -> [CommandLine; 2] {
        let (cli, given, report) = (built_in("omp"), words(given), report());
        let server = test_server(Path::new("/nowhere/project"), report.folder());
        let (session, server, env) = (Some(&report), Some(&server), BTreeMap::new());
        let resumed = resume(cli, "s1", &given, session, server, &env, policy).unwrap();
        [start(cli, &given, session, server, &env, policy), resumed]
    }

    /// START-33. Starting or resuming Oh My Pi enables its state reports and keeps its MCP servers
    /// running while the CLI is idle. The run's settings overlay follows the person's.
    #[test]
    fn a_run_turns_oh_my_pi_s_own_state_reports_on() {
        let theirs = "/tmp/person-overlay.yaml";
        for launch in start_and_resume(&["--config", theirs], PERSON) {
            let command = &launch.command;
            let overlays = command.windows(2).filter(|pair| pair[0] == "--config");
            assert_eq!(
                overlays.map(|pair| pair[1].as_str()).collect::<Vec<_>>(),
                [theirs, &in_run(SETTINGS_FILE)],
                "{command:?}"
            );
            let settings = overlay_of(&launch);
            assert_eq!(settings["terminal"], json!({"programStatus": true}));
            assert_eq!(
                settings["mcp"],
                json!({"shared": false, "idleStopMinutes": 0})
            );
        }
    }

    /// START-11. On both start and resume, Oh My Pi's approval mode is `yolo` with YOLO on and
    /// `always-ask` with YOLO off.
    #[test]
    fn start_11_the_approval_mode_follows_yolo() {
        let on = LaunchPolicy {
            yolo: Some(Path::new(YOLO_FOLDER)),
            ..PERSON
        };
        for (policy, mode) in [(PERSON, "always-ask"), (on, "yolo")] {
            for launch in start_and_resume(&[], policy) {
                let command = &launch.command;
                let modes = command
                    .windows(2)
                    .filter(|pair| pair[0] == "--approval-mode");
                assert_eq!(
                    modes.map(|pair| pair[1].as_str()).collect::<Vec<_>>(),
                    [mode],
                    "{command:?}"
                );
            }
        }
    }

    #[test]
    fn oh_my_pi_does_not_start_the_codex_facade_entry_it_imports_in_the_home_folder() {
        let home = scratch("omp-codex-disabled");
        let codex = home.join(".codex/config.toml");
        let other = "[mcp_servers.node_repl]\ncommand = \"node_repl\"\n";
        let relay = home
            .join(".facade/framework/bin/facade-mcp")
            .display()
            .to_string();
        // A facade server that is not Facade's relay, or one turned off, starts no Guest: the
        // person's disabledExtensions stay theirs.
        let not_a_relay = [
            format!("{other}\n[mcp_servers.facade]\ncommand = \"their-server\"\n"),
            format!("{other}\n[mcp_servers.facade]\ncommand = '{relay}'\nenabled = false\n"),
        ];
        for contents in [None, Some(other.to_string())]
            .into_iter()
            .chain(not_a_relay.map(Some))
        {
            if let Some(contents) = &contents {
                write(codex.clone(), contents);
            }
            let launch = launch_in(&home, "omp", &[], &[]);
            assert_eq!(
                overlay_of(&launch).get("disabledExtensions"),
                None,
                "{contents:?}"
            );
            assert_eq!(launch.warnings, [""; 0], "{contents:?}");
        }

        let facade = format!(
            "{other}\n[mcp_servers.facade]\ncommand = '{}'\n",
            home.join(".facade/framework/bin/facade-mcp").display()
        );
        write(codex, &facade);
        let launch = launch_in(&home, "omp", &[], &[]);
        let settings = overlay_of(&launch);
        assert_eq!(settings["disabledExtensions"], json!(["mcp:facade"]));
        assert!(settings["tools"]["approval"].is_object());
        assert_eq!(
            launch.warnings,
            [
                "Oh My Pi skipped the facade server imported from .codex/config.toml in the \
                 starting folder because that server would not act as this managed agent. For this \
                 run, Oh My Pi ignores any disabledExtensions list in your settings."
            ]
        );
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

    /// An option that would leave a run without Facade Framework's tools or session hooks, or
    /// decide its approvals, is refused too.
    #[test]
    fn an_option_that_would_leave_a_run_without_facade_s_tools_or_decide_its_approvals_is_refused()
    {
        assert_eq!(
            refused("omp", &["--trusted-extension", "./mine.mjs"]),
            ["0:--trusted-extension"]
        );
    }

    /// An option only a standalone launch takes is refused in an entry's `args` for what the
    /// managed run needs, never as one Facade Framework sets itself.
    #[test]
    fn an_option_only_a_standalone_launch_takes_is_refused_for_what_the_run_needs() {
        assert_eq!(
            argument_problems("omp", &["--trusted-extension=./mine.mjs"]),
            [
                "clis.omp.args[0]: --trusted-extension is for a standalone launch. A managed Oh My \
                 Pi run requires its session extension. Run omp directly with this option"
            ]
        );
    }

    /// On start and resume, the driver rejects `--trusted-extension` and explains why a managed run
    /// needs its session extension. The same text as another option's value or after `--` does not
    /// count as an option.
    #[test]
    fn managed_options_refuse_what_only_a_standalone_launch_takes() {
        assert_eq!(
            check_arguments("omp", &["--trusted-extension", "./mine.mjs"]),
            Err(
                "--trusted-extension is for a standalone launch. A managed Oh My Pi run requires \
                 its session extension. Run omp directly with this option."
                    .into()
            )
        );
        assert_eq!(
            check_arguments("omp", &["--extension", "./mine.mjs"]),
            Ok(())
        );
    }
}
