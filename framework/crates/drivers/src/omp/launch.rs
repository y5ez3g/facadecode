//! What a run gives Oh My Pi: a plugin with the server, an extension that reports the session, and a
//! settings overlay after the person's own.

use std::path::Path;

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_kernel::interface::launch::{
    FilePart, GivenTools, Launch, LaunchPlan, NoteAt, Run, RunServer, Setting,
};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Map, Value, json};

use super::{Driver, TOOL_PREFIX, imported_relay};

const PLUGIN: &str = "omp-facade";
const PLUGIN_NAME: &str = "facade-managed";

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
            plan.tools = GivenTools::Injected {
                server: RunServer::Named(format!("{PLUGIN_NAME}:{SERVER}")),
                config: None,
            };
            let folder = run.folder.join(PLUGIN);
            plan.args
                .tools
                .extend(["--plugin-dir".into(), folder.to_string_lossy().into_owned()]);
            for file in plugin(&relay) {
                plan.files.push((FilePart::Tools, file));
            }
            additions = json!({ "tools": { "approval": approval() } });
        }
        if let Some(file) = run.session_file {
            let path = run.folder.join(EXTENSION);
            plan.args.report = vec!["--extension".into(), path.to_string_lossy().into_owned()];
            plan.files.push((FilePart::Report, extension(file)));
            if plan.tools.given() {
                plan.note(NoteAt::Report, REPORT_NOTE);
            }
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

/// What the launch notes say of the extension, for a run that has the server.
const REPORT_NOTE: &str =
    "Added an MCP connection hook to suppress notices for the managed server.";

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
    // An imported Facade relay has no run credential and would join as a Guest. Oh My Pi names
    // an MCP server's extension `mcp:<name>` and does not merge this list, so it replaces one of
    // the person's.
    let mut notes: Vec<String> = vec![
        "Set mcp.shared to false so MCP servers run inside this Oh My Pi process.".into(),
        "Set mcp.idleStopMinutes to 0 for this Oh My Pi run. All MCP servers in this process stay running while idle, including configured and imported servers.".into(),
        "Set paste.largeMenuThreshold to 0 so long pastes go directly into the Oh My Pi editor as attachments.".into(),
        "Set terminal.programStatus to true so Facade Framework can read the state Oh My Pi reports to the terminal.".into(),
    ];
    if imported_relay(run.cwd).is_some() {
        settings["disabledExtensions"] = json!([format!("mcp:{SERVER}")]);
        notes.push(
            concat!(
                "Set disabledExtensions to mcp:facade to prevent Oh My Pi from starting the facade ",
                "server imported from .codex/config.toml in the starting folder. That server would ",
                "join as a guest. For this run, this list replaces any disabledExtensions list in ",
                "your Oh My Pi settings."
            )
            .into(),
        );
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
    plan.files.push((FilePart::Settings, overlay));
    for note in notes {
        plan.note(NoteAt::Settings, note);
    }
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::launch::CommandLine;

    use std::collections::BTreeMap;

    use serde_json::Value;

    use super::*;
    use crate::test_support::{
        PERSON, RUN_TOKEN, argument_problems, built_in, check_arguments, describes, given_file,
        given_tools, launch, launch_in, noted_values, notes_native_effect, refused, report,
        reports_its_session, resume, scratch, server_named, test_server, write, writes_session,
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

    #[test]
    fn resume_describes_its_own_options_without_disclosing_the_session_or_returning_removed_settings()
     {
        let launch = launch("omp", &["--config", "/tmp/person-private-overlay"], &[]);
        let notes = launch.notes.join("\n");
        assert_eq!(notes.matches("Added --config.").count(), 1);
        assert!(!notes.contains("person-private-overlay"));
        assert!(
            launch
                .command
                .contains(&"/tmp/person-private-overlay".to_owned())
        );

        let rule = built_in("omp");
        let server = test_server(Path::new("/nowhere/project"), Path::new("/tmp/runs/a3/run"));
        let resumed = resume(
            rule,
            "private-native-session",
            &[],
            Some(&report()),
            Some(&server),
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert!(
            resumed
                .command
                .contains(&"private-native-session".to_owned())
        );
        let notes = resumed.notes.join("\n");
        assert!(notes.contains("Added --session."));
        assert!(notes.contains("Added --extension."));
        assert!(notes.contains("Added --config."));
        assert!(!notes.contains("private-native-session"));
        assert!(!notes.contains(RUN_TOKEN));

        for run in [&launch, &resumed] {
            let (_, overlay) = run
                .files
                .iter()
                .find(|(name, _)| name == "omp-settings.yaml")
                .unwrap();
            let settings: Value = serde_json::from_str(overlay).unwrap();
            assert_eq!(
                settings["mcp"],
                json!({"shared": false, "idleStopMinutes": 0})
            );
            let idle_note = run
                .notes
                .iter()
                .find(|note| note.starts_with("Set mcp.idleStopMinutes to 0"))
                .unwrap();
            assert!(idle_note.contains("for this Oh My Pi run"));
            assert!(idle_note.contains("All MCP servers in this process stay running while idle"));
            assert!(idle_note.contains("including configured and imported servers"));
        }
    }

    /// START-33. Both starts and resumes must enable Oh My Pi's state reports and include the
    /// corresponding launch note.
    #[test]
    fn a_run_turns_oh_my_pi_s_own_state_reports_on() {
        let note = "Set terminal.programStatus to true so Facade Framework can read the state Oh My \
                    Pi reports to the terminal.";
        for launch in describes("omp", "--config", Some("omp-settings.yaml"), &[note]) {
            let (_, overlay) = (launch.files.iter())
                .find(|(name, _)| name == "omp-settings.yaml")
                .unwrap();
            let settings: Value = serde_json::from_str(overlay).unwrap();
            assert_eq!(settings["terminal"], json!({"programStatus": true}));
        }
    }

    #[test]
    fn oh_my_pi_does_not_start_the_codex_facade_entry_it_imports_in_the_home_folder() {
        let home = scratch("omp-codex-disabled");
        let overlay = |launch: &CommandLine| -> Value {
            let (_, text) = launch
                .files
                .iter()
                .find(|(name, _)| name == "omp-settings.yaml")
                .unwrap();
            serde_json::from_str(text).unwrap()
        };
        let note = "Set disabledExtensions to mcp:facade";
        let codex = home.join(".codex/config.toml");
        let other = "[mcp_servers.node_repl]\ncommand = \"node_repl\"\n";
        let relay = home
            .join(".facade/core/bin/facade-mcp")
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
                overlay(&launch).get("disabledExtensions"),
                None,
                "{contents:?}"
            );
            assert!(!launch.notes.join("\n").contains(note));
        }

        let facade = format!(
            "{other}\n[mcp_servers.facade]\ncommand = '{}'\n",
            home.join(".facade/core/bin/facade-mcp").display()
        );
        write(codex, &facade);
        let launch = launch_in(&home, "omp", &[], &[]);
        let settings = overlay(&launch);
        assert_eq!(settings["disabledExtensions"], json!(["mcp:facade"]));
        assert!(settings["tools"]["approval"].is_object());
        let notes = launch.notes.join("\n");
        assert!(notes.contains(note), "{notes}");
        assert!(
            notes.contains("For this run, this list replaces any disabledExtensions list in your Oh My Pi settings."),
            "{notes}"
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

    /// START-11, SEC-23. On both start and resume, the launch notes show Oh My Pi's approval mode
    /// as `yolo` with YOLO on and `always-ask` with YOLO off.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        for resumed in [false, true] {
            assert_eq!(
                noted_values("omp", false, resumed),
                ["Set --approval-mode to always-ask."]
            );
            assert_eq!(
                noted_values("omp", true, resumed),
                ["Set --approval-mode to yolo."]
            );
        }
    }

    #[test]
    fn start_and_resume_describe_the_native_effects_of_launch_overrides() {
        let effect = "marketplace plugin updates for this run";
        notes_native_effect("omp", effect, |unattended, _| unattended);
    }

    /// The launch notes say what gives the run the tools and reports its session. Oh My Pi names
    /// a plugin's server after the plugin.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "omp",
            "--config",
            Some("omp-settings.yaml"),
            &["Added --config.", "session_switch"],
        ) {
            let manifest = (launch.files.iter())
                .find(|(name, _)| name.ends_with("/.claude-plugin/plugin.json"))
                .unwrap();
            let manifest: Value = serde_json::from_str(&manifest.1).unwrap();
            let server = format!("{}:facade", manifest["name"].as_str().unwrap());
            let note = format!("Configured the {server} MCP server");
            assert!(launch.notes.iter().any(|said| said.contains(&note)));
            assert_eq!(launch.tools, server_named(&server));
        }
    }
}
