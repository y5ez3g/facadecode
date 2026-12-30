//! What a run gives Pi: one extension with the server and one that reports the session. Pi takes its
//! other options as they are given.

use std::path::Path;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run, Setting};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Value, json};

use super::Driver;

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        if let Some(relay) = plan.give_tools(run, Ok) {
            let file = run.folder.join(TOOLS_EXTENSION);
            plan.args.tools = vec!["-e".into(), file.to_string_lossy().into_owned()];
            let extension = (TOOLS_EXTENSION.into(), tools_extension(&relay));
            plan.files.push(extension);
        }
        if let Some(file) = run.session_file {
            let extension = (REPORT_EXTENSION.into(), report_extension(file));
            let file = run.folder.join(REPORT_EXTENSION);
            plan.args.report = vec!["-e".into(), file.to_string_lossy().into_owned()];
            plan.files.push(extension);
            plan.captures = true;
        }
        Ok(())
    }

    fn setting(&self, option: &str, _value: Option<&str>) -> Option<Setting> {
        matches!(option, "--no-extensions" | "-ne").then(|| {
            Setting::Refused(format!(
                "{option} is for a standalone launch. A managed Pi run requires its built-in MCP \
                 extension. Run pi directly with this option."
            ))
        })
    }
}

/// The extension, in the run's folder, that gives Pi the tools.
const TOOLS_EXTENSION: &str = "facade-pi.mjs";

/// The text of a run extension that registers the server with tools available on demand.
fn tools_extension(relay: &Relay) -> String {
    format!(
        r#"// Facade Framework: this run's tools, registered for its session alone
export default function (pi) {{
	pi.registerMcpServer({name}, {entry});
}}
"#,
        name = json!(SERVER),
        entry = server_entry(relay),
    )
}

/// A command whose tools load on demand.
fn server_entry(relay: &Relay) -> Value {
    json!({
        "command": relay.program,
        "args": [RUN_CREDENTIAL_ARG, relay.credential],
        "env": { "FACADE_HOME": relay.home },
        "exposure": "deferred",
        // The timeout in seconds exceeds the time limit for any Facade Framework tool call.
        "timeout": 3660,
    })
}

/// The extension, in the run's folder, that reports the session.
const REPORT_EXTENSION: &str = "facade-session.mjs";

/// Pi's extension that reports its session: on each `session_start` - its start, a new session, a
/// resume, a fork - the session's ID and the file Pi saves it in, which it writes once the session
/// has a message. A session it cannot name is no session.
fn report_extension(file: &Path) -> String {
    format!(
        r#"// Facade Framework: reports this run's Pi session to Facade Framework
import fs from 'node:fs';
import path from 'node:path';
const file = {file};
// Replaces the run's session file whole, by a rename.
function write(text) {{
	try {{
		const temporary = path.join(path.dirname(file), `.session.pi.${{process.pid}}`);
		fs.writeFileSync(temporary, text, {{ mode: 0o600 }});
		fs.renameSync(temporary, file);
	}} catch {{}}
}}
export default function (pi) {{
	pi.on('session_start', (_event, ctx) => {{
		const id = ctx.sessionManager.getSessionId();
		const saved = ctx.sessionManager.getSessionFile();
		const named = typeof id === 'string' && /^[0-9a-f]{{8}}(-[0-9a-f]{{4}}){{3}}-[0-9a-f]{{12}}$/.test(id);
		const kept = typeof saved === 'string' && path.isAbsolute(saved) && !/[\r\n]/.test(saved);
		write(named && kept ? `${{id}}\n${{saved}}\n` : '');
	}});
}}
"#,
        file = json!(file.to_string_lossy())
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use facade_kernel::interface::launch::{CommandLine, GivenTools};

    use super::*;
    use crate::test_support::{
        OwnServer, PERSON, RUN_TOKEN, Server, adds_to_environment, after, argument_problems,
        built_in, built_in as rule, check_arguments, choice_args, chosen, given_file, given_tools,
        in_run, launch, launch_in, refused, report, reports_its_session, resume, scratch, start,
        test_server, words, write, writes_session, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("pi");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The extension loaded with `-e` includes the session file path.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("pi", |launch| {
            given_file(launch, "-e", "facade-session.mjs").is_some_and(writes_session)
        });
    }

    /// Pi's extension writes the session Pi starts and the file Pi saves it in, and no session
    /// where it cannot name both.
    #[test]
    fn the_extension_writes_each_session_pi_starts() {
        let folder = facade_base::test_support::TestFolder::new("rules-piextension");
        let (session, module) = (folder.join("session"), folder.join("facade-session.mjs"));
        std::fs::write(&module, report_extension(&session)).unwrap();
        let script = format!(
            r#"import fs from 'node:fs';
			const extension = (await import({module})).default;
			let start;
			extension({{ on: (event, handler) => {{ if (event === 'session_start') start = handler; }} }});
			const read = () => fs.readFileSync({file}, 'utf8');
			const started = (id, file) => start({{}}, {{ sessionManager: {{ getSessionId: () => id, getSessionFile: () => file }} }});
			started('0197a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b', '/pi/sessions/one.jsonl');
			if (read() !== '0197a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b\n/pi/sessions/one.jsonl\n') throw new Error(read());
			started('0197a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b', undefined);
			if (read() !== '') throw new Error('a session Pi does not save is none: ' + read());
			started('not an id', '/pi/sessions/two.jsonl');
			if (read() !== '') throw new Error(read());
			if (fs.readdirSync({folder}).length !== 2) throw new Error('a temporary file is left');"#,
            module = json!(format!("file://{}", module.display())),
            file = json!(session),
            folder = json!(folder.as_ref() as &Path),
        );
        if crate::test_support::run_with_node(&script) {
            assert_eq!(std::fs::read_to_string(&session).unwrap(), "", "no session");
        }
    }

    #[test]
    fn pi_reports_its_session_through_an_extension_of_the_run() {
        let launch = start(
            rule("pi"),
            &words(&["--model", "m"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert_eq!(
            launch.command,
            words(&["pi", "-e", &in_run("facade-session.mjs"), "--model", "m"])
        );
        let (name, text) = &launch.files[0];
        assert_eq!(name, "facade-session.mjs");
        assert!(
            text.contains(r#"const file = "/home/.facade/framework/runs/a3/1f/session";"#)
                && text.contains("pi.on('session_start'"),
            "{text}"
        );
    }

    #[test]
    fn pi_gets_an_extension_of_the_run_that_registers_the_server() {
        let launch = launch("pi", &[], &[]);
        assert_eq!(after(&launch, "-e"), in_run("facade-pi.mjs"));
        let (name, text) = &launch.files[0];
        assert_eq!(name, "facade-pi.mjs");
        let entry = text
            .lines()
            .find_map(|line| {
                line.trim()
                    .strip_prefix(r#"pi.registerMcpServer("facade", "#)?
                    .strip_suffix(");")
            })
            .unwrap();
        let entry: Value = serde_json::from_str(entry).unwrap();
        assert!(
            entry.get("description").is_none(),
            "no server description: {entry}"
        );
        assert_eq!(
            entry,
            json!({
                "command": "/opt/facade-mcp",
                "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
                "env": { "FACADE_HOME": "/home/.facade" },
                "exposure": "deferred",
                "timeout": 3660,
            })
        );
        assert!(
            !text.contains("before_agent_start") && !text.contains("You are Facade agent"),
            "no instructions section: {text}"
        );
    }

    /// START-32. The old guest extension registers its server only in sessions the person starts.
    #[test]
    fn a_pi_run_beside_the_guest_extension_is_given_the_tools() {
        let root = scratch("piguest");
        let (home, cwd) = (root.join("home"), root.join("app"));
        std::fs::create_dir_all(&cwd).unwrap();
        // The marker and registration line from the old guest extension.
        let extension = r#"// Facade Code: written by `facade integration add`; `facade integration remove` takes it out.
pi.registerMcpServer("facade", { ...SERVER, env: { ...SERVER.env, PI_SESSION_ID: session } });
"#;
        write(home.join(".pi/agent/extensions/facade.js"), extension);
        let extension_of = |launch: &CommandLine| {
            assert_eq!(launch.tools, GivenTools::Injected);
            given_file(launch, "-e", "facade-pi.mjs")
                .unwrap()
                .to_owned()
        };
        let beside = launch_in(&cwd, "pi", &[], &[("HOME", home.to_str().unwrap())]);
        assert!(extension_of(&beside).contains(r#"pi.registerMcpServer("facade", "#));

        let agent_dir = home.join(".pi/agent");
        let mcp_file = agent_dir.join("mcp.json");
        let guest_config = r#"{"mcpServers":{"facade":{"command":"/opt/facade-mcp","args":[]}}}"#;
        write(mcp_file.clone(), guest_config);
        let environment = BTreeMap::from([(
            "PI_CODING_AGENT_DIR".into(),
            agent_dir.to_str().unwrap().to_owned(),
        )]);
        let report = report();
        let credential = "1".repeat(64);
        let relay_args = words(&[RUN_CREDENTIAL_ARG, &credential]);
        let managed = start(
            built_in("pi"),
            &[],
            Some(&report),
            Some(&Server {
                credential: &credential,
                ..test_server(&cwd, report.folder())
            }),
            &environment,
            PERSON,
        );
        let extension = extension_of(&managed);
        assert!(extension.contains(r#"pi.registerMcpServer("facade", "#));
        assert!(extension.contains(&format!("\"args\":{}", json!(relay_args))));
        assert_eq!(std::fs::read_to_string(mcp_file).unwrap(), guest_config);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An option Facade Framework sets or decides is refused in every spelling the CLI takes:
    /// alone with its value, after `=`, a short one with its value attached, an alias.
    #[test]
    fn an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes() {
        assert_eq!(
            refused("pi", &["--approve", "-na", "--session", "s"]),
            ["0:--approve", "1:-na", "2:--session"]
        );
    }

    /// An option that would leave a run without Facade Framework's tools or session hooks, or
    /// decide its approvals, is refused too.
    #[test]
    fn an_option_that_would_leave_a_run_without_facade_s_tools_or_decide_its_approvals_is_refused()
    {
        assert_eq!(
            refused(
                "pi",
                &["--no-mcp", "--no-tools", "-nt", "--no-extensions", "-ne"]
            ),
            [
                "0:--no-mcp",
                "1:--no-tools",
                "2:-nt",
                "3:--no-extensions",
                "4:-ne"
            ]
        );
    }

    /// An option only a standalone launch takes is refused in an entry's `args` for what the
    /// managed run needs, never as one Facade Framework sets itself.
    #[test]
    fn an_option_only_a_standalone_launch_takes_is_refused_for_what_the_run_needs() {
        assert_eq!(
            argument_problems("pi", &["--model", "m", "--no-extensions"]),
            [
                "clis.pi.args[0] is --model, which Facade Framework manages. Remove this argument",
                "clis.pi.args[2]: --no-extensions is for a standalone launch. A managed Pi run \
                 requires its built-in MCP extension. Run pi directly with this option"
            ]
        );
    }

    /// The CLI takes a model and an effort in its own spelling (SET-12).
    #[test]
    fn a_model_and_an_effort_go_in_the_cli_s_own_spelling() {
        assert_eq!(
            choice_args("pi", Some("openrouter/m"), Some("off")),
            ["--model", "openrouter/m", "--thinking", "off"]
        );
    }

    /// A start's own words choose a model or an effort in any spelling the CLI reads, but never
    /// inside another option's value or after the end of the options (SET-12). Pi reads
    /// `--name=value` as a flag it does not know, but Facade Framework still takes it for a choice.
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(chosen("pi", &["--thinking", "off"]), (false, true));
        assert_eq!(chosen("pi", &["--model", "openrouter/m"]), (true, false));
        assert_eq!(chosen("pi", &["--thinking=high"]), (false, true));
        assert_eq!(chosen("pi", &["--model=x"]), (true, false));
    }

    /// On start and resume, the driver rejects `--no-extensions` and `-ne` and explains why a
    /// managed run needs its built-in MCP extension. The same text as another option's value or
    /// after `--` does not count as an option.
    #[test]
    fn managed_options_refuse_what_only_a_standalone_launch_takes() {
        let pi = "is for a standalone launch. A managed Pi run requires its built-in MCP extension. \
                  Run pi directly with this option.";
        assert_eq!(
            check_arguments("pi", &["--no-extensions"]),
            Err(format!("--no-extensions {pi}"))
        );
        assert_eq!(
            check_arguments("pi", &["--model", "m", "-ne", "--thinking", "high"]),
            Err(format!("-ne {pi}"))
        );
        assert_eq!(
            check_arguments("pi", &["--model", "m", "--thinking", "high"]),
            Ok(())
        );
        assert_eq!(
            check_arguments("pi", &["--append-system-prompt", "--no-extensions"]),
            Ok(())
        );
        assert_eq!(check_arguments("pi", &["--", "--no-extensions"]), Ok(()));
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays. This launch adds nothing.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(!adds_to_environment("pi", &[("PATH", "/bin")]));
    }

    /// A person's start or resume with YOLO adds the rule's work arguments and settings, of which
    /// Pi has none.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        yolo_adds("pi", &[], None);
    }

    #[test]
    fn a_resume_names_the_session_first_and_keeps_no_words_of_the_earlier_start() {
        let session = "86da4482-2bae-4a45-b193-a5664c19826a";
        let launch = resume(
            rule("pi"),
            session,
            &[],
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert_eq!(
            launch.command,
            words(&[
                "pi",
                "--session",
                session,
                "-e",
                &in_run("facade-session.mjs")
            ])
        );
    }

    /// A `facade` server of the person's own, in Pi's MCP files or an extension Pi loads,
    /// withholds no tools and earns no launch note. The person's files stay as they are.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let own = OwnServer::new("pi");
        let env = [("HOME", own.home.to_str().unwrap())];
        let entry = r#"{"mcpServers":{"facade":{"command":"mine"}}}"#;
        let agent_file = own.home.join(".pi/agent/mcp.json");
        let project_file = own.cwd.join(".pi/mcp.json");
        write(agent_file.clone(), entry);
        write(project_file.clone(), entry);
        let extension = own.home.join(".pi/agent/extensions/mine.ts");
        let text = "export default function (pi) {\n\tpi.registerMcpServer( 'facade', { command: \
                    'mine' });\n}\n";
        write(extension.clone(), text);
        let started = launch_in(&own.cwd, "pi", &[], &env);
        assert_eq!(started.tools, GivenTools::Injected);
        assert!(started.warnings.is_empty(), "{:?}", started.warnings);
        assert_eq!(std::fs::read_to_string(&agent_file).unwrap(), entry);
        assert_eq!(std::fs::read_to_string(&project_file).unwrap(), entry);
        assert_eq!(std::fs::read_to_string(&extension).unwrap(), text);
    }
}
