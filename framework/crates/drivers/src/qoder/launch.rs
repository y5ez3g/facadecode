//! What a run of Qoder adds: its own MCP file and settings, leaving the person's user and project
//! files in place. The settings hold the hooks that report the run's session.

use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::program_name;
use facade_kernel::interface::Profile;
use facade_kernel::interface::arguments::{Found, without_spans};
use facade_kernel::interface::launch::{FilePart, GivenTools, Launch, LaunchPlan, Run, RunServer};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, SERVER};
use serde_json::{Value, json};

use super::{Driver, config_dir};

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let mut settings = flag_settings(run.profile(), run.words, run.cwd);
        let tools = plan.give_tools(run, |relay| {
            let config = project_server(run, settings.as_ref())?;
            (settings.as_mut())
                .and_then(|settings| event_hooks(settings, "SessionStart"))
                .ok_or("Qoder's --settings contains invalid SessionStart hooks")?;
            let entry = json!({
                "type": "stdio",
                "command": relay.program,
                "args": [RUN_CREDENTIAL_ARG, relay.credential],
                "env": { "FACADE_HOME": relay.home },
                "trust": true,
                // The timeout in milliseconds exceeds the time limit for any Facade Framework tool
                // call.
                "timeout": 3_660_000,
            });
            let servers = json!({ "mcpServers": { SERVER: entry } });
            Ok(((MCP_CONFIG.into(), format!("{servers:#}\n")), config))
        });
        if let Some((file, config)) = tools {
            let path = run.folder.join(MCP_CONFIG);
            plan.args.tools = vec!["--mcp-config".into(), path.to_string_lossy().into_owned()];
            plan.files.push((FilePart::Tools, file));
            plan.tools = GivenTools::Injected {
                server: RunServer::Default,
                config,
            };
        }
        if let Some(file) = run.session_file
            && let Some(mut settings) = settings
        {
            if run.yolo && run.unattended {
                let trusted = json!([run.cwd.to_string_lossy()]);
                let trust = json!({ "permissions": { "trustDirectories": trusted } });
                jsonc::merge(&mut settings, &trust);
            }
            add_hooks(run, plan, file, settings);
        }
        Ok(())
    }
}

/// The name of the file this run passes to `--mcp-config`.
const MCP_CONFIG: &str = "mcp.json";

/// Returns the values of all options in `found`, or `None` if any option lacks a value.
fn values(found: &[Found]) -> Option<Vec<&str>> {
    found.iter().map(|option| option.value.as_deref()).collect()
}

/// The settings that the person's `--settings` gives, or None where they cannot be read.
fn flag_settings(profile: &Profile, words: &[String], cwd: &Path) -> Option<Value> {
    match values(&profile.arguments().found(words, "--settings"))?.as_slice() {
        [] => Some(json!({})),
        [value] if value.starts_with('{') => serde_json::from_str(value).ok(),
        [file] => jsonc::read(&cwd.join(file)),
        _ => None,
    }
}

/// The hooks of `event` in `settings`, added where there are none. None where they are not a list.
fn event_hooks<'a>(settings: &'a mut Value, event: &str) -> Option<&'a mut Vec<Value>> {
    settings
        .as_object_mut()?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()?
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
}

/// The project's MCP file, where it alone defines Facade Framework's server. The native project
/// approval names this entry. Keep its path for the connection deadline. `flag` is what the
/// person's `--settings` gives, None where it cannot be read. The error is the first reason why the
/// run cannot have the tools, from the person's settings files, then from their `--settings`.
fn project_server(run: &Run, flag: Option<&Value>) -> Result<Option<PathBuf>, String> {
    let cwd = run.cwd;
    // Check each folder from `cwd` up to and including the repository root. Outside a repository,
    // check only `cwd`.
    let repository = cwd
        .ancestors()
        .position(|folder| folder.join(".git").exists());
    let folders = cwd.ancestors().take(repository.unwrap_or(0) + 1);
    let files = config_dir(run.profile(), cwd, run.env, run.words)
        .map(|root| root.join("settings.json"))
        .into_iter()
        .chain(folders.flat_map(|folder| {
            [
                ".qoder/settings.json",
                ".mcp.json",
                ".qoder/settings.local.json",
            ]
            .map(|name| folder.join(name))
        }));
    let project_mcp = cwd.join(".mcp.json");
    let mut configured_files = 0;
    let mut project_entry = None;
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let Ok(settings) = jsonc::parse(&text) else {
            continue;
        };
        let Some(server) = settings["mcpServers"].get(SERVER) else {
            continue;
        };
        check_server(&file.display().to_string(), server)?;
        configured_files += 1;
        // Qoder ignores a project file with a trailing comma, so such a file supplies no server.
        if file == project_mcp
            && server["command"].is_string()
            && server.get("type").is_none_or(|kind| kind == "stdio")
            && jsonc::parse_strict(&text).is_ok()
        {
            project_entry = Some(file);
        }
    }
    let flag = flag.ok_or("Facade Framework could not read Qoder's --settings")?;
    let flag_server = flag["mcpServers"].get(SERVER);
    if let Some(server) = flag_server {
        check_server("its --settings", server)?;
    }
    Ok(project_entry.filter(|_| configured_files == 1 && flag_server.is_none()))
}

/// Refuses `server`, which `place` defines under Facade Framework's name, where it is not Facade
/// Framework's.
fn check_server(place: &str, server: &Value) -> Result<(), String> {
    let command = &server["command"];
    let program = command.as_str().or_else(|| command[0].as_str());
    if program.is_some_and(|program| program_name(Path::new(program)) == "facade-mcp") {
        return Ok(());
    }
    Err(format!(
        "{place} defines a {SERVER} server that does not belong to Facade Framework"
    ))
}

/// The file, in the run's folder, of Qoder's `--settings`.
const RUN_FILE: &str = "settings.json";

/// Has the run report its session to `file` from a hook added to `settings`, which hold the person's
/// `--settings` and take its place. Qoder blocks the hook in a folder the person has not trusted
/// yet, so a session it chose itself before that is not reported (START-37). Changes nothing where their `SessionStart` hooks are no list.
fn add_hooks(run: &Run, plan: &mut LaunchPlan, file: &Path, mut settings: Value) {
    let (profile, file) = (run.profile(), file.to_string_lossy());
    if run.unattended {
        jsonc::merge(
            &mut settings,
            &json!({"general": {"enableAutoUpdate": false}}),
        );
    }
    let Some(starts) = event_hooks(&mut settings, "SessionStart") else {
        return;
    };
    starts.push(json!({
        "hooks": [{
            "type": "command",
            "command": run.facade,
            "args": ["hook", "session-start", file, "--cli", profile.catalog.cli, "--home", run.home],
            "timeout": 10
        }]
    }));
    let given = profile.arguments().found(&plan.args.words, "--settings");
    let given = given.iter().map(|option| (option.index, option.span));
    plan.args.words = without_spans(&plan.args.words, given);
    let path = run.folder.join(RUN_FILE);
    plan.args.report = vec!["--settings".into(), path.to_string_lossy().into_owned()];
    let file = (RUN_FILE.into(), format!("{settings:#}\n"));
    plan.files.push((FilePart::Report, file));
    plan.captures = true;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use serde_json::{Value, json};

    use crate::test_support::{
        LaunchPolicy, PERSON, SESSION, YOLO_FOLDER, after, built_in as rule, describes,
        facade_server, facade_server_beside, given_file, given_tools,
        hooks_name_the_registered_cli, in_run, json_of, launch_in, noted_values,
        passed_settings as settings, refused, report, reports_its_session, resume, scratch,
        second_values_refused, start, words, write,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("qoder");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The file passed with `--settings` configures a `SessionStart` hook that passes the
    /// run's session file to `facade hook session-start`.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("qoder", |launch| {
            given_file(launch, "--settings", "settings.json").is_some_and(|text| {
                let hook = &json_of(text)["hooks"]["SessionStart"][0]["hooks"][0];
                hook["command"] == "/opt/facade"
                    && hook["args"]
                        == json!([
                            "hook",
                            "session-start",
                            SESSION,
                            "--cli",
                            "qoder",
                            "--home",
                            "/home/.facade"
                        ])
            })
        });
    }

    /// SET-11: Qoder's help gives `--add-dir`, `--allowed-mcp-server-names`, `--allowed-tools`,
    /// `--attachment` and `--disallowed-tools` one value each, so the argument after it is Qoder's
    /// query, refused; `--tools <tools...>` takes every argument up to the next option.
    #[test]
    fn qoder_s_options_take_as_many_values_as_its_help_gives_them() {
        let single = [
            "--add-dir",
            "--allowed-mcp-server-names",
            "--allowed-tools",
            "--attachment",
            "--disallowed-tools",
        ];
        assert_eq!(
            second_values_refused("qoder", &single),
            single.map(|option| format!("{option} 2:positional"))
        );
        assert!(refused("qoder", &["--tools", "a", "b", "--add-dir", "c"]).is_empty());
    }

    #[test]
    fn start_37_qoder_reports_the_session_from_its_start_hook_alone() {
        let own = json!({"hooks": {
            "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "mine" }] }]
        }})
        .to_string();
        let words = words(&["--settings", &own]);
        let session = "86da4482-2bae-4a45-b193-a5664c19826a";
        let run = report();
        let start = start(
            rule("qoder"),
            &words,
            Some(&run),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        let resume = resume(
            rule("qoder"),
            session,
            &words,
            Some(&run),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert_eq!(resume.command[..3], ["qoder", "--resume", session]);
        for launch in [start, resume] {
            assert!(launch.captures);
            let hooks = &settings(&launch)["hooks"];
            let file = run.file.to_str().unwrap();
            let start = &hooks["SessionStart"][0]["hooks"][0];
            assert_eq!(start["command"], run.facade);
            assert_eq!(
                start["args"],
                json!([
                    "hook",
                    "session-start",
                    file,
                    "--cli",
                    "qoder",
                    "--home",
                    "/home/.facade"
                ])
            );
            assert_eq!(hooks["SessionStart"].as_array().unwrap().len(), 1);
            assert_eq!(
                hooks["UserPromptSubmit"],
                json!([{ "hooks": [{ "type": "command", "command": "mine" }] }]),
                "a prompt runs the person's own hooks alone"
            );
        }
    }

    #[test]
    fn qoder_keeps_the_project_mcp_path_for_an_unverified_connection() {
        let root = scratch("qoder-project-mcp");
        let (home, cwd) = (root.join("home"), root.join("project"));
        let entry = r#"{"mcpServers":{"facade":{"command":"/elsewhere/facade-mcp"}}}"#;
        let start = || launch_in(&cwd, "qoder", &[], &[("HOME", home.to_str().unwrap())]);
        write(cwd.join(".cursor/mcp.json"), entry);
        assert_eq!(start().tools, facade_server());

        let file = cwd.join(".mcp.json");
        write(file.clone(), entry);
        let launch = start();
        assert_eq!(launch.tools, facade_server_beside(&file));
        assert!(launch.uses_run_credential && launch.captures);
        assert_eq!(after(&launch, "--mcp-config"), in_run("mcp.json"));

        write(file.clone(), &format!("// project MCP\n{entry}"));
        assert_eq!(start().tools, facade_server_beside(&file));

        write(
            file.clone(),
            &format!("{},}}", entry.strip_suffix('}').unwrap()),
        );
        assert_eq!(
            start().tools,
            facade_server(),
            "Qoder ignores the trailing comma"
        );

        write(file, entry);
        write(cwd.join(".qoder/settings.local.json"), entry);
        assert_eq!(
            start().tools,
            facade_server(),
            "multiple settings name the server"
        );
    }

    /// SEC-23: the notes show the fixed values and the configuration keys that the rule names,
    /// and the subcommand that starts or resumes the CLI.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        assert_eq!(
            noted_values("qoder", true, false),
            ["Set --permission-mode to bypass_permissions."]
        );
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "qoder",
            "--settings",
            Some("settings.json"),
            &[
                "Added --settings.",
                "Added a SessionStart hook to track the CLI session.",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    #[test]
    fn a_resume_uses_the_run_s_update_settings() {
        let session = "019a2b3c-4d5e-4f60-8172-839405a6b7c8";
        let qoder_options = words(&[
            "--settings",
            r#"{"general":{"enableAutoUpdate":true,"preferredEditor":"vim"}}"#,
        ]);
        for unattended in [false, true] {
            for yolo in [None, Some(Path::new(YOLO_FOLDER))] {
                let policy = LaunchPolicy {
                    unattended,
                    yolo,
                    ..PERSON
                };
                let qoder = resume(
                    rule("qoder"),
                    session,
                    &qoder_options,
                    Some(&report()),
                    None,
                    &BTreeMap::new(),
                    policy,
                )
                .unwrap();
                assert!(
                    qoder
                        .command
                        .windows(2)
                        .any(|pair| pair == ["--resume", session])
                );
                let (_, settings) = qoder
                    .files
                    .iter()
                    .find(|(name, _)| name == "settings.json")
                    .unwrap();
                let settings: Value = serde_json::from_str(settings).unwrap();
                assert_eq!(settings["general"]["enableAutoUpdate"], !unattended);
                assert_eq!(settings["general"]["preferredEditor"], "vim");
            }
        }
    }

    #[test]
    fn the_hooks_name_the_cli_as_it_is_registered() {
        hooks_name_the_registered_cli("qoder", "\"copied\"");
    }
}
