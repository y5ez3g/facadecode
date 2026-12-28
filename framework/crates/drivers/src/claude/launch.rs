//! What a run adds to Claude Code's options: Facade Framework's server in an MCP file of the run's,
//! its tools allowed, and settings that hold the session hook.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::programs::{program_name, shell_word};
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::arguments::{ArgsGrammar, Found, without_spans};
use facade_kernel::interface::launch::{FilePart, Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, Relay, SERVER};
use serde_json::{Value, json};

use super::Driver;

impl Launch for Driver {
    /// Claude Code: a `--mcp-config` file of the run's, which adds the server to the person's own and
    /// goes after their files, as the last file wins for the same server name; its tools allowed
    /// without asking; and run settings that turn off a project's own `facade` server, which would
    /// otherwise ask about itself at the start. Claude Code reports its session from a hook in those
    /// settings.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| {
            refusal(run).map_or_else(|| Ok(server_file(&relay)), Err)
        });
        let mut settings = None;
        if let Some(file) = tools {
            let path = run.folder.join(MCP_CONFIG);
            plan.args.tools = vec![
                "--mcp-config".into(),
                path.to_string_lossy().into_owned(),
                "--allowedTools".into(),
                "mcp__facade".into(),
            ];
            plan.args.last_wins = Some("--mcp-config");
            plan.files.push((FilePart::Tools, file));
            settings = Some(json!({ "disabledMcpjsonServers": [SERVER] }));
        }
        if run.yolo {
            let settings = settings.get_or_insert_with(|| json!({}));
            settings["sandbox"] = json!({ "enabled": false });
            if run.unattended {
                settings["skipDangerousModePermissionPrompt"] = json!(true);
            }
        }
        let grammar = run.profile().arguments();
        if let Some(file) = run.session_file
            && let hook = session_hook(run, file)
            && let Some((args, words)) = hooks(grammar, &plan.args.words, &hook, settings.as_ref())
        {
            plan.args.report = args;
            plan.args.words = words;
            plan.captures = true;
        }
        Ok(())
    }
}

/// The name of the file this run passes to `--mcp-config`.
const MCP_CONFIG: &str = "mcp.json";

/// Returns the name and contents of the file that configures the run's MCP server.
fn server_file(relay: &Relay) -> (String, String) {
    let server = json!({
        "type": "stdio",
        "command": relay.program,
        "args": [RUN_CREDENTIAL_ARG, relay.credential],
        "env": { "FACADE_HOME": relay.home },
    });
    let config = json!({ "mcpServers": { SERVER: server } });
    (MCP_CONFIG.into(), format!("{config:#}\n"))
}

/// Builds the command that reports the session to `file`. Claude Code runs hooks in a POSIX shell
/// even on Windows.
fn session_hook(run: &Run, file: &Path) -> String {
    let [facade, file, home] = [run.facade, &file.to_string_lossy(), run.home].map(shell_word);
    let cli = &run.profile().catalog.cli;
    format!("{facade} hook session-start {file} --cli {cli} --home {home}")
}

/// Claude Code takes one `--settings` JSON value, whose hooks run beside those of the person's
/// settings files. A `--settings` of the person's own, given as a JSON object, gets Facade Framework's hook
/// added to its `SessionStart` groups, and `extra`, what the tools and YOLO add, merged in.
fn hooks(
    grammar: &ArgsGrammar,
    words: &[String],
    hook: &str,
    extra: Option<&Value>,
) -> Option<(Vec<String>, Vec<String>)> {
    // Read as Claude Code reads them: never another option's value, as the text of
    // `--append-system-prompt --settings=…`.
    let found = grammar.found(words, "--settings");
    let mut settings = match values(&found)?.as_slice() {
        [] => json!({}),
        [value] => serde_json::from_str::<Value>(value)
            .ok()
            .filter(Value::is_object)?,
        _ => return None,
    };
    let hooks = settings
        .as_object_mut()?
        .entry("hooks")
        .or_insert_with(|| json!({}));
    let groups = hooks
        .as_object_mut()?
        .entry("SessionStart")
        .or_insert_with(|| json!([]));
    let ours = json!({ "hooks": [{ "type": "command", "command": hook }] });
    groups.as_array_mut()?.push(ours);
    if let Some(extra) = extra {
        jsonc::merge(&mut settings, extra);
    }
    let taken = found.iter().map(|option| (option.index, option.span));
    Some((
        vec!["--settings".into(), settings.to_string()],
        without_spans(words, taken),
    ))
}

/// Returns the values of all options in `found`, or `None` if any option lacks a value.
fn values(found: &[Found]) -> Option<Vec<&str>> {
    found.iter().map(|option| option.value.as_deref()).collect()
}

// The person's own `facade` servers in Claude Code's configuration.

/// Why the run cannot have the tools: a server of the same name that is not Facade's.
fn refusal(run: &Run) -> Option<String> {
    let found = servers(run.cwd, run.env);
    let (place, _) = found.into_iter().find(|(_, entry)| !runs_relay(entry))?;
    Some(format!(
        "{place} defines a {SERVER} server that does not belong to Facade Framework. The \
         configuration was left unchanged. Facade Framework tools are unavailable for this run"
    ))
}

/// Whether the server `entry` runs Facade Framework's relay. The command can be a string or a list
/// whose first item names the program.
fn runs_relay(entry: &Value) -> bool {
    let command = &entry["command"];
    let program = command.as_str().or_else(|| command[0].as_str());
    program.is_some_and(|program| program_name(Path::new(program)) == "facade-mcp")
}

/// The `facade` servers Claude Code reads: the user's and the run folder's own in `.claude.json`,
/// and the project's in each `.mcp.json`.
fn servers(cwd: &Path, environment: &BTreeMap<String, String>) -> Vec<(String, Value)> {
    let mut found = user_servers(cwd, environment);
    // Check each folder from `cwd` up to and including the repository root. Outside a repository,
    // check only `cwd`.
    let repository = cwd
        .ancestors()
        .position(|folder| folder.join(".git").exists());
    for folder in cwd.ancestors().take(repository.unwrap_or(0) + 1) {
        let file = folder.join(".mcp.json");
        found.extend(jsonc::read(&file).and_then(|config| facade_in(&file, &config["mcpServers"])));
    }
    found
}

/// The `facade` servers of `.claude.json` in `$CLAUDE_CONFIG_DIR` or the home folder: the user's,
/// and the one of the project in `cwd`, each with the file's path.
fn user_servers(cwd: &Path, environment: &BTreeMap<String, String>) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    let folder = env_var(environment, "CLAUDE_CONFIG_DIR")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_folder_in(environment));
    let Some(file) = folder.map(|folder| folder.join(".claude.json")) else {
        return found;
    };
    let Some(config) = jsonc::read(&file) else {
        return found;
    };
    found.extend(facade_in(&file, &config["mcpServers"]));
    // Claude Code keys a project by its folder, which may be the canonical path, and on Windows
    // with forward slashes.
    let canonical = std::fs::canonicalize(cwd).ok();
    let mut keys: Vec<String> = Vec::new();
    for folder in std::iter::once(cwd.to_path_buf()).chain(canonical) {
        let folder = folder.to_string_lossy();
        for key in [folder.to_string(), folder.replace('\\', "/")] {
            if !keys.contains(&key) {
                found.extend(facade_in(&file, &config["projects"][&key]["mcpServers"]));
                keys.push(key);
            }
        }
    }
    found
}

/// The `facade` server among `servers` of the configuration in `file`, if it names one.
fn facade_in(file: &Path, servers: &Value) -> Option<(String, Value)> {
    Some((file.display().to_string(), servers.get(SERVER)?.clone()))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use facade_kernel::interface::launch::{CommandLine, LaunchOrigin};
    use facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG;
    use serde_json::{Value, json};

    use crate::test_support::{
        FACADE_MCP, ID, LaunchPolicy, MINE, OwnServer, PERSON, RUN_TOKEN, YOLO_FOLDER,
        adds_to_environment, after, built_in as rule, check_arguments, choice_args, chosen,
        describes, facade_server, given_tools, hook, in_run, json_of, launch,
        passed_settings as settings, refused, report, reports_its_session, resume,
        resumes_the_recorded_session, servers, start, starts_with_report, words, write, yolo_adds,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("claude");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The `--settings` argument includes a `SessionStart` hook for session reporting.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("claude", |launch| {
            let settings = json_of(after(launch, "--settings"));
            starts_with_report(&settings["hooks"], "claude")
        });
    }

    #[test]
    fn claude_gets_a_server_file_of_the_run_its_tools_allowed_and_no_project_facade_server() {
        let launch = launch("claude", &["--model", "opus"], &[]);
        assert_eq!(launch.tools, facade_server());
        assert_eq!(after(&launch, "--mcp-config"), in_run("mcp.json"));
        assert_eq!(after(&launch, "--allowedTools"), "mcp__facade");
        assert!(!launch.command.iter().any(|word| word == "--plugin-dir"));
        assert_eq!(
            launch.command[launch.command.len() - 2..],
            words(&["--model", "opus"]),
            "the person's words come last"
        );
        let (name, text) = &launch.files[0];
        assert_eq!(name, "mcp.json");
        let config: Value = serde_json::from_str(text).unwrap();
        assert_eq!(
            config["mcpServers"]["facade"],
            json!({
                "type": "stdio", "command": "/opt/facade-mcp", "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
                "env": { "FACADE_HOME": "/home/.facade" },
            })
        );
        let settings: Value = serde_json::from_str(after(&launch, "--settings")).unwrap();
        assert_eq!(settings["disabledMcpjsonServers"], json!(["facade"]));
        assert!(
            launch
                .notes
                .iter()
                .any(|note| note.contains("a same-name entry in the project or a parent folder"))
        );
        let own = launch_with_settings(r#"{"disabledMcpjsonServers":["mine"],"model":"opus"}"#);
        assert_eq!(
            (own["disabledMcpjsonServers"].clone(), own["model"].clone()),
            (json!(["mine", "facade"]), json!("opus")),
            "the person's list keeps its own"
        );
    }

    /// Claude Code's `--mcp-config` and `--allowedTools` take every value up to the next option:
    /// the person's words never come right after them, so a prompt stays the prompt and never
    /// becomes an allowed tool.
    #[test]
    fn claude_s_options_that_take_many_values_never_take_the_person_s_words() {
        let values = |launch: &CommandLine, option: &str| -> Vec<String> {
            let at = launch
                .command
                .iter()
                .position(|word| word == option)
                .unwrap_or_else(|| panic!("no {option} in {:?}", launch.command));
            launch.command[at + 1..]
                .iter()
                .take_while(|word| !word.starts_with('-'))
                .cloned()
                .collect()
        };
        let started = launch("claude", &["fix the bug"], &[]);
        assert_eq!(
            values(&started, "--allowedTools"),
            ["mcp__facade"],
            "{:?}",
            started.command
        );
        assert_eq!(values(&started, "--mcp-config").len(), 1);
        assert_eq!(started.command.last().unwrap(), "fix the bug");
        // Without the hook's options after them, as where the person's own settings cannot be read,
        // they go after the person's words, before a `--` of theirs.
        let unread = launch(
            "claude",
            &["--settings", "{not json", "fix the bug", "--", "-a prompt"],
            &[],
        );
        assert_eq!(
            values(&unread, "--allowedTools"),
            ["mcp__facade"],
            "{:?}",
            unread.command
        );
        let at = |word: &str| unread.command.iter().position(|each| each == word).unwrap();
        assert!(
            at("fix the bug") < at("--mcp-config") && at("--allowedTools") < at("--"),
            "{:?}",
            unread.command
        );
        assert_eq!(unread.command.last().unwrap(), "-a prompt");

        let separate = launch(
            "claude",
            &[
                "--mcp-config=first.json",
                "--mcp-config",
                "second.json",
                "third.json",
                "--",
                "-a prompt",
            ],
            &[],
        );
        assert!(
            separate.command.ends_with(&words(&[
                "--mcp-config=first.json",
                "--mcp-config",
                "second.json",
                "third.json",
                "--mcp-config",
                &in_run("mcp.json"),
                "--",
                "-a prompt",
            ])),
            "{:?}",
            separate.command
        );
        assert_eq!(values(&separate, "--allowedTools"), ["mcp__facade"]);
    }

    #[test]
    fn claude_gets_a_session_start_hook_beside_the_person_s_own_settings() {
        let launch = start(
            rule("claude"),
            &words(&["--model", "opus"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        let session = launch.new_session.as_deref().unwrap();
        assert_eq!(
            launch.command[..4],
            words(&["claude", "--session-id", session, "--settings"])
        );
        assert_eq!(launch.command[5..], words(&["--model", "opus"]));
        assert_eq!(
            settings(&launch),
            json!({
                "hooks": {
                    "SessionStart": [{ "hooks": [{ "type": "command", "command": hook("claude") }] }],
                },
            })
        );
        assert!(launch.captures && launch.env.own.is_empty());
        // The person's own settings keep their hooks and other keys; Facade Framework's group comes last.
        let own = r#"{"model":"opus","hooks":{"SessionStart":[{"matcher":"startup","hooks":[{"type":"command","command":"mine"}]}],"Stop":[]}}"#;
        for given in [
            words(&["--settings", own, "go"]),
            words(&[&format!("--settings={own}"), "go"]),
        ] {
            let launch = start(
                rule("claude"),
                &given,
                Some(&report()),
                None,
                &BTreeMap::new(),
                PERSON,
            );
            let merged = settings(&launch);
            assert_eq!(merged["model"], "opus");
            assert_eq!(merged["hooks"]["Stop"], json!([]));
            let groups = merged["hooks"]["SessionStart"].as_array().unwrap();
            assert_eq!(
                groups[0]["hooks"][0]["command"], "mine",
                "the person's group stays first"
            );
            assert_eq!(groups[1]["hooks"][0]["command"], hook("claude"));
            assert_eq!(
                launch
                    .command
                    .iter()
                    .filter(|word| word.contains("--settings"))
                    .count(),
                1,
                "one --settings goes to Claude"
            );
            assert_eq!(launch.command.last().unwrap(), "go");
        }
    }

    #[test]
    fn claude_settings_facade_cannot_read_start_unchanged_without_a_hook() {
        for given in [
            words(&["--settings", "/Users/me/work.json"]),
            words(&["--settings", "{\"hooks\": []}"]),
            words(&["--settings", "{}", "--settings", "{}"]),
            words(&["--settings"]),
        ] {
            let launch = start(
                rule("claude"),
                &given,
                Some(&report()),
                None,
                &BTreeMap::new(),
                PERSON,
            );
            // LIFE-48: the run knows its session from the launch, and no hook follows a change.
            assert!(launch.captures, "{given:?}");
            let kept = "could not add CLI session reporting";
            assert!(launch.notes.iter().any(|note| note.contains(kept)));
            let session = launch.new_session.as_deref().unwrap();
            assert_eq!(launch.command[1..3], words(&["--session-id", session]));
            assert_eq!(
                launch.command[3..],
                given[..],
                "the person's words stay as they were"
            );
        }
        let after_options = words(&["--", "--settings", "{}"]);
        let launch = start(
            rule("claude"),
            &after_options,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert!(
            launch.captures && launch.command.ends_with(&after_options),
            "words after -- are not options"
        );
    }

    fn launch_with_settings(own: &str) -> Value {
        serde_json::from_str(after(
            &launch("claude", &["--settings", own], &[]),
            "--settings",
        ))
        .unwrap()
    }

    /// An option Facade Framework sets or decides is refused in every spelling the CLI takes:
    /// alone with its value, after `=`, a short one with its value attached, an alias.
    #[test]
    fn an_option_facade_sets_or_decides_is_refused_in_every_spelling_its_cli_takes() {
        assert_eq!(
            refused(
                "claude",
                &[
                    "--permission-mode",
                    "plan",
                    "--model",
                    "x",
                    "--effort",
                    "max",
                    "-p"
                ]
            ),
            ["0:--permission-mode", "2:--model", "4:--effort", "6:-p"]
        );
        assert_eq!(
            refused(
                "claude",
                &[
                    "--resume",
                    "abc",
                    "-rabc",
                    "--continue",
                    "--worktree",
                    "w",
                    "-ww"
                ]
            ),
            ["0:--resume", "2:-r", "3:--continue", "4:--worktree", "6:-w"]
        );
    }

    /// An option that would leave a run without Facade Framework's tools or session hooks, or
    /// decide its approvals, is refused too.
    #[test]
    fn an_option_that_would_leave_a_run_without_facade_s_tools_or_decide_its_approvals_is_refused()
    {
        assert_eq!(
            refused("claude", &["--bare", "--safe-mode", "--restricted"]),
            ["0:--bare", "1:--safe-mode", "2:--restricted"]
        );
    }

    /// Each option in a run of short ones is checked, up to one that takes the rest as its value.
    #[test]
    fn runs_of_short_options_are_read_as_their_cli_reads_them() {
        assert_eq!(refused("claude", &["-cp"]), ["0:-c"]);
        assert_eq!(refused("claude", &["-np", "task"]), ["1:positional"]);
    }

    /// An argument that is no option's value is a task, a file or a folder to the CLI, refused -
    /// the end of the options, Facade Framework's to place, and every one after it too; an option
    /// Facade Framework does not know takes the next argument as its value, and a list option
    /// every one up to the next option.
    ///
    /// An empty string is an argument too: an option's value, else no option's.
    #[test]
    fn an_argument_that_is_no_option_s_value_is_refused() {
        assert_eq!(
            refused(
                "claude",
                &["--add-dir", "/a", "/b", "--verbose", "--", "task"]
            ),
            ["4:--", "5:positional"]
        );
        assert!(refused("claude", &["--some-new-flag", "--other", "value"]).is_empty());
        assert!(refused("claude", &["--append-system-prompt", ""]).is_empty());
        assert_eq!(refused("claude", &["", "--verbose"]), ["0:positional"]);
    }

    /// The CLI takes a model and an effort in its own spelling (SET-12).
    #[test]
    fn a_model_and_an_effort_go_in_the_cli_s_own_spelling() {
        assert_eq!(
            choice_args("claude", Some("opus"), Some("max")),
            ["--model", "opus", "--effort", "max"]
        );
        assert!(choice_args("claude", None, None).is_empty());
    }

    /// A start's own words choose a model or an effort in any spelling the CLI reads, but never
    /// inside another option's value or after the end of the options (SET-12).
    #[test]
    fn a_start_s_own_words_choose_a_model_or_an_effort_in_the_cli_s_spelling() {
        assert_eq!(
            chosen("claude", &["--model", "opus", "--effort", "max"]),
            (true, true)
        );
        assert_eq!(
            chosen("claude", &["--append-system-prompt", "--model=x"]),
            (false, false)
        );
        assert_eq!(
            chosen("claude", &["--verbose", "--", "--model", "x"]),
            (false, false)
        );
    }

    /// A rule without a `standalone` list refuses no option of another CLI's.
    #[test]
    fn managed_options_refuse_nothing_without_a_standalone_list() {
        assert_eq!(
            check_arguments("claude", &["--no-extensions", "--trusted-extension", "x"]),
            Ok(())
        );
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays. This launch adds nothing.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(!adds_to_environment("claude", &[("PATH", "/bin")]));
    }

    /// A person's start or resume with YOLO adds the rule's work arguments and settings.
    #[test]
    fn person_yolo_adds_the_work_arguments_and_settings() {
        let settings = json!({ "sandbox": { "enabled": false } });
        yolo_adds(
            "claude",
            &["--dangerously-skip-permissions"],
            Some(settings),
        );
    }

    /// START-64: a resume leaves out of the saved words the session they chose, as an earlier
    /// version saved them, and names the recorded session once, with the rule's resume arguments.
    #[test]
    fn a_resume_leaves_out_the_session_the_saved_words_chose() {
        resumes_the_recorded_session(
            "claude",
            &["--resume", ID, "--fork-session"],
            "--resume",
            &[],
        );
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "claude",
            "--mcp-config",
            Some("mcp.json"),
            &[
                "Added --mcp-config.",
                "SessionStart",
                "Configured the facade MCP server",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
        }
    }

    #[test]
    fn a_resume_names_the_session_first_and_keeps_no_words_of_the_earlier_start() {
        let session = "86da4482-2bae-4a45-b193-a5664c19826a";
        let launch = resume(
            rule("claude"),
            session,
            &[],
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert_eq!(
            &launch.command[..3],
            words(&["claude", "--resume", session]).as_slice()
        );
        assert_eq!(
            settings(&launch)["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            hook("claude")
        );
    }

    /// YOLO's run settings join the person's own: a `--settings` of theirs keeps its sandbox's
    /// other settings, its own turned off.
    #[test]
    fn yolo_s_run_settings_join_the_person_s_own() {
        let folder = Path::new(YOLO_FOLDER);
        let theirs = words(&[
            "--settings",
            r#"{"sandbox": {"enabled": true, "excludedCommands": ["git"]}, "model": "opus"}"#,
        ]);
        let claude = start(
            rule("claude"),
            &theirs,
            Some(&report()),
            None,
            &BTreeMap::new(),
            LaunchPolicy {
                origin: LaunchOrigin::Agent,
                unattended: true,
                yolo: Some(folder),
            },
        );
        let given = settings(&claude);
        assert_eq!(
            (&given["sandbox"], &given["model"]),
            (
                &json!({ "enabled": false, "excludedCommands": ["git"] }),
                &json!("opus")
            ),
            "{given}"
        );
        assert_eq!(given["skipDangerousModePermissionPrompt"], true);
    }

    /// The merge reads the person's words as Claude Code reads them (SET-11): a `--settings` that
    /// is another option's value is that option's, and stays.
    #[test]
    fn the_merges_read_the_person_s_words_as_their_cli_reads_them() {
        let claude = launch(
            "claude",
            &["--append-system-prompt", r#"--settings={"a":1}"#],
            &[],
        );
        assert!(settings(&claude).get("a").is_none(), "{:?}", claude.command);
        assert_eq!(
            claude.command[claude.command.len() - 2..],
            ["--append-system-prompt", r#"--settings={"a":1}"#],
            "the prompt's text stays its own"
        );
    }

    /// A conflicting `facade` server of the person's own, in any configuration the CLI reads,
    /// leaves the run without Facade Framework's tools, says why, and stays as it is. One that
    /// runs `facade-mcp` is Facade Framework's own.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_tools_only_where_it_conflicts() {
        let own = OwnServer::new("claude");
        // Its global configuration, the user's servers and the folder's own, and each project file it
        // reads.
        let claude = own.home.join(".claude.json");
        for text in [
            servers("mcpServers", MINE),
            // Claude Code keys its projects with forward slashes on Windows.
            format!(
                "{{ \"projects\": {{ {}: {} }} }}",
                json!(own.cwd.display().to_string().replace('\\', "/")),
                servers("mcpServers", MINE)
            ),
        ] {
            write(claude.clone(), &text);
            own.refused(&[], &claude.display().to_string());
            assert_eq!(
                std::fs::read_to_string(&claude).unwrap(),
                text,
                "Facade Framework changes nothing"
            );
        }
        write(claude, &servers("mcpServers", FACADE_MCP));
        own.given(&[]);
        let elsewhere = own.root.join("claude-config");
        write(elsewhere.join(".claude.json"), &servers("mcpServers", MINE));
        own.refused(
            &[("CLAUDE_CONFIG_DIR", elsewhere.to_str().unwrap())],
            "claude-config/.claude.json",
        );
        write(
            own.repository.join(".mcp.json"),
            &servers("mcpServers", MINE),
        );
        own.refused(&[], "repository/.mcp.json");
    }
}
