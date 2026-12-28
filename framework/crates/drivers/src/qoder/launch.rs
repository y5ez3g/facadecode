//! What a run of Qoder adds: its own MCP file and settings, leaving the person's user and project
//! files in place. The settings hold the hooks that report the run's session.

use std::path::Path;

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::program_name;
use facade_kernel::interface::Profile;
use facade_kernel::interface::arguments::{Found, without_spans};
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, SERVER};
use serde_json::{Value, json};

use super::{Driver, config_dir};

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let mut settings = flag_settings(run.profile(), run.words, run.cwd);
        let tools = plan.give_tools(run, |relay| {
            check_servers(run, settings.as_ref())?;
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
            Ok((MCP_CONFIG.into(), format!("{servers:#}\n")))
        });
        if let Some(file) = tools {
            let path = run.folder.join(MCP_CONFIG);
            plan.args.tools = vec!["--mcp-config".into(), path.to_string_lossy().into_owned()];
            plan.files.push(file);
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

/// Rejects the first `facade` server that does not belong to Facade Framework. Checks the person's
/// settings file first, then the project files, then the `--settings` value in `flag`. If `flag` is
/// `None`, reports that the driver could not read `--settings`.
fn check_servers(run: &Run, flag: Option<&Value>) -> Result<(), String> {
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
    for file in files {
        if let Some(settings) = jsonc::read(&file)
            && let Some(server) = settings["mcpServers"].get(SERVER)
        {
            check_server(&file.display().to_string(), server)?;
        }
    }
    let flag = flag.ok_or("Facade Framework could not read Qoder's --settings")?;
    match flag["mcpServers"].get(SERVER) {
        Some(server) => check_server("its --settings", server),
        None => Ok(()),
    }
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
    plan.files.push(file);
    plan.captures = true;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use facade_kernel::interface::launch::GivenTools;
    use serde_json::{Value, json};

    use crate::test_support::{
        LaunchPolicy, PERSON, SESSION, YOLO_FOLDER, after, built_in as rule, given_file,
        given_tools, hooks_name_the_registered_cli, in_run, json_of, launch_in,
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

    /// The run gets its own server even if the person's settings or a project file already defines
    /// a `facade` server for Facade Framework. If another program uses that name, the run starts
    /// without the tools and the reason identifies the file.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_tools_only_where_it_conflicts() {
        let root = scratch("qoder-own-server");
        let (home, cwd) = (root.join("home"), root.join("project"));
        let environment = ["HOME", "USERPROFILE"].map(|name| (name, home.to_str().unwrap()));
        let start = || launch_in(&cwd, "qoder", &[], &environment);
        let servers = |program: &str| {
            json!({ "mcpServers": { "facade": { "command": program } } }).to_string()
        };
        // Build each path as the driver does so the reason matches exactly. Join the folder and
        // file name separately for the user's settings. For project files, join the relative path
        // in one call so Windows keeps the forward slash in paths like `.qoder/settings.json`.
        for file in [
            home.join(".qoder").join("settings.json"),
            cwd.join(".qoder/settings.json"),
            cwd.join(".mcp.json"),
            cwd.join(".qoder/settings.local.json"),
        ] {
            let relay = servers("/elsewhere/facade-mcp");
            write(file.clone(), &format!("// mine\n{relay}"));
            let launch = start();
            assert_eq!(launch.tools, GivenTools::Injected, "{}", file.display());
            assert_eq!(after(&launch, "--mcp-config"), in_run("mcp.json"));
            assert!(launch.captures);

            write(file.clone(), &servers("their-server"));
            let why = format!(
                "{} defines a facade server that does not belong to Facade Framework",
                file.display()
            );
            assert_eq!(start().tools, GivenTools::NotGiven(why));
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_dir_all(&root).unwrap();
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
                let policy = LaunchPolicy { unattended, yolo };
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
