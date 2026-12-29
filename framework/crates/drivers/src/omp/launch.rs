//! What a run gives Oh My Pi: a plugin with the server, an extension that reports the session, and a
//! settings overlay after the person's own.

use std::path::Path;

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run, Setting};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Map, Value, json};

use super::Driver;

const PLUGIN: &str = "omp-facade";
const PLUGIN_NAME: &str = "facade-managed";

/// What Oh My Pi puts before the names of the run's tools.
const TOOL_PREFIX: &str = "mcp__facade_managed_facade_";

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use facade_kernel::interface::launch::{CommandLine, GivenTools};
    use serde_json::Value;

    use super::*;
    use crate::test_support::{
        LaunchPolicy, PERSON, YOLO_FOLDER, argument_problems, built_in, check_arguments, file_of,
        given_file, given_tools, in_run, json_of, launch_in, refused, report, reports_its_session,
        resume, scratch, start, test_server, words, write, writes_session,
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

    /// SEC-2. On both start and resume, Oh My Pi's approval mode is `yolo` with YOLO on. With YOLO
    /// off, no option sets it.
    #[test]
    fn sec_2_the_approval_mode_follows_yolo() {
        let on = LaunchPolicy {
            yolo: Some(Path::new(YOLO_FOLDER)),
            ..PERSON
        };
        for (policy, mode) in [(on, &["yolo"][..]), (PERSON, &[])] {
            for launch in start_and_resume(&[], policy) {
                let command = &launch.command;
                let modes = command
                    .windows(2)
                    .filter(|pair| pair[0] == "--approval-mode");
                assert_eq!(
                    modes.map(|pair| pair[1].as_str()).collect::<Vec<_>>(),
                    mode,
                    "{command:?}"
                );
            }
        }
    }

    /// A `facade` server of the person's own, imported from `.codex/config.toml` or in a project
    /// file, withholds no tools and earns no launch note or disabled extension. The person's
    /// files stay as they are.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let home = scratch("omp-own-server");
        let codex = home.join(".codex/config.toml");
        let codex_text = "[mcp_servers.facade]\ncommand = \"mine\"\n";
        write(codex.clone(), codex_text);
        let project_file = home.join(".omp/mcp.json");
        let project_text = r#"{"mcpServers":{"facade":{"command":"mine"}}}"#;
        write(project_file.clone(), project_text);
        let launched = launch_in(&home, "omp", &[], &[("HOME", home.to_str().unwrap())]);
        assert_eq!(launched.tools, GivenTools::Injected);
        assert!(launched.warnings.is_empty(), "{:?}", launched.warnings);
        assert_eq!(overlay_of(&launched).get("disabledExtensions"), None);
        assert_eq!(std::fs::read_to_string(&codex).unwrap(), codex_text);
        assert_eq!(
            std::fs::read_to_string(&project_file).unwrap(),
            project_text
        );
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
