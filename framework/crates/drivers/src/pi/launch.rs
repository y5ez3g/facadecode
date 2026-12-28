//! What a run gives Pi: one extension with the server, beside a server that Pi's files may already
//! name, and one that reports the session. Pi takes its other options as they are given.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::program_name;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::launch::{
    FilePart, GivenTools, Launch, LaunchPlan, Run, RunServer, Setting,
};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Value, json};

use super::Driver;

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| Ok((server_name(run)?, relay)));
        if let Some((name, relay)) = tools {
            plan.tools = GivenTools::Injected {
                server: RunServer::Named(name.into()),
                config: None,
            };
            let file = run.folder.join(TOOLS_EXTENSION);
            plan.args.tools = vec!["-e".into(), file.to_string_lossy().into_owned()];
            let extension = (TOOLS_EXTENSION.into(), tools_extension(&relay, name));
            plan.files.push((FilePart::Tools, extension));
        }
        if let Some(file) = run.session_file {
            let extension = (REPORT_EXTENSION.into(), report_extension(file));
            let file = run.folder.join(REPORT_EXTENSION);
            plan.args.report = vec!["-e".into(), file.to_string_lossy().into_owned()];
            plan.files.push((FilePart::Report, extension));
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

/// The name the run's server is registered with, or why Pi cannot have it.
fn server_name(run: &Run) -> Result<&'static str, String> {
    if has_server(run)? {
        return Ok(MANAGED_SERVER);
    }
    match refusal(run) {
        Some(reason) => Err(reason),
        None => Ok(SERVER),
    }
}

/// The extension, in the run's folder, that gives Pi the tools.
const TOOLS_EXTENSION: &str = "facade-pi.mjs";

/// The text of a run extension that registers the server with tools available on demand and puts the
/// instructions in a section of Pi's system prompt.
fn tools_extension(relay: &Relay, name: &str) -> String {
    let mut instructions = relay.instructions.to_owned();
    if name != SERVER {
        instructions.push_str(&format!(
            "\n\nUse the `{name}` MCP server for Facade Framework tools in this run. Tool names start with `mcp__{name}__`."
        ));
    }
    format!(
        r#"// Facade Framework: this run's tools, registered for its session alone
export default function (pi) {{
	pi.registerMcpServer({name}, {entry});
	pi.on('before_agent_start', (event) => {{
		event.systemPromptOptions.sections.facade = {instructions};
	}});
}}
"#,
        name = json!(name),
        entry = server_entry(relay),
        instructions = json!(instructions),
    )
}

/// What the model reads of the server, for a CLI that lists its servers.
const DESCRIPTION: &str = "Facade Framework: start, stop and list agents, send and read messages, \
                           and read or type into agent terminals.";

/// A command whose tools load on demand.
fn server_entry(relay: &Relay) -> Value {
    json!({
        "command": relay.program,
        "args": [RUN_CREDENTIAL_ARG, relay.credential],
        "env": { "FACADE_HOME": relay.home },
        "exposure": "deferred",
        // The timeout in seconds exceeds the time limit for any Facade Framework tool call.
        "timeout": 3660,
        "description": DESCRIPTION,
    })
}

/// Pi refuses a second registration of `facade`. The old guest extension skips registration
/// in managed sessions, so it can coexist with the run's extension (START-32).
fn refusal(run: &Run) -> Option<String> {
    const GUEST_MARKER: &str = "// Facade Code: written by `facade integration add`; `facade integration \
                                remove` takes it out.";
    let (cwd, environment) = (run.cwd, run.env);
    let folders = std::iter::once(cwd.join(".pi"))
        .chain(agent_folder(environment))
        .map(|f| f.join("extensions"));
    let file = folders
        .flat_map(|folder| extension_files(&folder))
        .find(|file| {
            std::fs::read_to_string(file)
                .is_ok_and(|text| registers_facade(&text) && !text.starts_with(GUEST_MARKER))
        })?;
    Some(format!(
        "{} registers a {SERVER} server that does not belong to Facade Framework. {LEFT_AS_IT_IS}",
        file.display()
    ))
}

/// What every refusal of a server of the person's own ends with.
const LEFT_AS_IT_IS: &str =
    "The configuration was left unchanged. Facade Framework tools are unavailable for this run";

fn agent_folder(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    env_var(environment, "PI_CODING_AGENT_DIR")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(home_folder_in(environment)?.join(".pi").join("agent")))
}

/// Pi's distinct managed namespace when the user's native configuration already names `facade`.
const MANAGED_SERVER: &str = "facade_managed";

/// Pi gives its native MCP files precedence over a server registered by an extension. Check only
/// the two files it can load for this run, leaving the project trust decision with Pi.
fn has_server(run: &Run) -> Result<bool, String> {
    let (cwd, environment) = (run.cwd, run.env);
    let project = cwd.join(".pi").join("mcp.json");
    let files = std::iter::once(project.clone()).chain(agent_folder(environment).map(|folder| {
        let folder = folder
            .strip_prefix("~")
            .ok()
            .and_then(|relative| Some(home_folder_in(environment)?.join(relative)))
            .unwrap_or(folder);
        cwd.join(folder).join("mcp.json")
    }));
    let mut configured = false;
    let mut alternate_source = None;
    for file in files {
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(format!("Could not read {}: {err}", file.display())),
        };
        let config: Value =
            serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| {
                format!(
                    "{} is not valid plain JSON, as required by Pi",
                    file.display()
                )
            })?;
        let servers = &config["mcpServers"];
        let defines_server =
            |entry: &Value| entry["command"].is_string() || entry["url"].is_string();
        // Pi normalizes hyphens to underscores when comparing namespaces.
        if alternate_source.is_none()
            && [MANAGED_SERVER, "facade-managed"]
                .into_iter()
                .any(|name| servers.get(name).is_some_and(defines_server))
        {
            alternate_source = Some(file.clone());
        }
        let Some(entry) = servers.get(SERVER) else {
            continue;
        };
        if file == project && !defines_server(entry) {
            // A project entry can adjust a user's server without defining one of its own.
            continue;
        }
        let program = entry["command"].as_str().map(Path::new);
        if program.is_none_or(|program| program_name(program) != "facade-mcp") {
            return Err(format!(
                "{} defines a {SERVER} server that does not belong to Facade Framework. {LEFT_AS_IT_IS}",
                file.display()
            ));
        }
        configured = true;
    }
    if configured && let Some(file) = alternate_source {
        return Err(format!(
            "{} already uses the {MANAGED_SERVER} namespace. {LEFT_AS_IT_IS}",
            file.display()
        ));
    }
    Ok(configured)
}

/// The extension files Pi loads from `folder`: each `.ts` or `.js` file in it, and in each folder
/// in it the files its `package.json` names under `pi.extensions`, or else its `index.ts` or
/// `index.js`.
fn extension_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if path.is_file() {
            let script = path
                .extension()
                .is_some_and(|extension| extension == "ts" || extension == "js");
            files.extend(script.then_some(path));
            continue;
        }
        let manifest = jsonc::read(&path.join("package.json"));
        let named = manifest
            .as_ref()
            .and_then(|manifest| manifest["pi"]["extensions"].as_array());
        let declared: Vec<PathBuf> = named
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(path.join(entry.as_str()?)))
            .filter(|file| file.exists())
            .collect();
        if declared.is_empty() {
            let index = ["index.ts", "index.js"].map(|name| path.join(name));
            files.extend(index.into_iter().find(|index| index.exists()));
        } else {
            files.extend(declared);
        }
    }
    files
}

/// Whether an extension's `text` registers a server named `facade`: `registerMcpServer(` with that
/// name, quoted, as its first argument.
fn registers_facade(text: &str) -> bool {
    text.match_indices("registerMcpServer(").any(|(at, call)| {
        let argument = text[at + call.len()..].trim_start();
        ['"', '\'', '`'].iter().any(|quote| {
            argument
                .strip_prefix(*quote)
                .and_then(|rest| rest.strip_prefix(SERVER))
                .is_some_and(|rest| rest.starts_with(*quote))
        })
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

    use super::*;
    use crate::test_support::{
        OwnServer, PERSON, RUN_TOKEN, Server, adds_to_environment, after, argument_problems,
        built_in, built_in as rule, check_arguments, choice_args, chosen, describes, given_file,
        given_tools, in_run, launch, launch_in, notes_native_effect, refused, report,
        reports_its_session, resume, scratch, server_named, start, test_server, words, write,
        writes_session, yolo_adds,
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
    fn pi_gets_an_extension_of_the_run_that_registers_the_server_and_its_instructions() {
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
        let mut entry: Value = serde_json::from_str(entry).unwrap();
        assert!(
            entry
                .as_object_mut()
                .unwrap()
                .remove("description")
                .is_some_and(|description| description.is_string())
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
            text.contains(
                r#"event.systemPromptOptions.sections.facade = "You are Facade agent #a3.";"#
            ),
            "{text}"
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
        assert_eq!(
            launch_in(&cwd, "pi", &[], &[("HOME", home.to_str().unwrap())]).tools,
            server_named("facade")
        );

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
        assert_eq!(managed.tools, server_named(MANAGED_SERVER));
        assert!(managed.uses_run_credential);
        assert_eq!(after(&managed, "-e"), in_run("facade-pi.mjs"));
        let extension = &managed
            .files
            .iter()
            .find(|(name, _)| name == "facade-pi.mjs")
            .unwrap()
            .1;
        assert!(extension.contains(r#"pi.registerMcpServer("facade_managed", "#));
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
    /// `--name=value` as a flag it does not know: no choice.
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(chosen("pi", &["--thinking", "off"]), (false, true));
        assert_eq!(chosen("pi", &["--model", "openrouter/m"]), (true, false));
        assert_eq!(chosen("pi", &["--thinking=high"]), (false, false));
        assert_eq!(chosen("pi", &["--model=x"]), (false, false));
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
    fn start_and_resume_describe_the_native_effects_of_launch_overrides() {
        let effect = "Pi may still check configured extension packages for updates";
        notes_native_effect("pi", effect, |unattended, _| unattended);
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "pi",
            "-e",
            Some("facade-pi.mjs"),
            &[
                "Added -e.",
                "session_start",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, server_named("facade"));
        }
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

    /// An extension that Pi loads, in its agent folder or the project's, and that registers
    /// `facade`, leaves the run without Facade Framework's tools, and says why.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_tools_only_where_it_conflicts() {
        let own = OwnServer::new("pi");
        own.write_home(
            ".pi/agent/extensions/mine.ts",
            "export default function (pi) {\n\tpi.registerMcpServer( 'facade', { command: \
             'mine' });\n}\n",
        );
        own.refused(&[], "extensions/mine.ts");
        std::fs::remove_file(own.home.join(".pi/agent/extensions/mine.ts")).unwrap();
        write(
            own.cwd.join(".pi/extensions/tools/package.json"),
            r#"{ "pi": { "extensions": ["main.js"] } }"#,
        );
        write(
            own.cwd.join(".pi/extensions/tools/main.js"),
            "pi.registerMcpServer(`facade`, {});\n",
        );
        own.refused(&[], "extensions/tools/main.js");
        std::fs::remove_dir_all(own.cwd.join(".pi")).unwrap();
        own.write_home(
            ".pi/agent/extensions/other.js",
            "pi.registerMcpServer(\"facade-notes\", {});\n",
        );
        own.given(&[]);
    }

    #[test]
    fn a_hook_gives_the_run_its_instructions() {
        assert!(built_in("pi").instructs_by_hook());
    }
}
