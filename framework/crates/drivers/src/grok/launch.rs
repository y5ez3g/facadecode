//! A Grok Build run gets Facade Framework's MCP server from the project entry the runs in a folder
//! share and its credential in its environment. A new run uses the
//! session named in its launch arguments or a new session whose ID Facade Framework chooses. Runs
//! in the same folder share a hook that reports subsequent session changes (LIFE-48).
//!
//! Grok Build imports servers from Claude Code's `.claude.json` and Cursor's `mcp.json`. Where
//! those name a `facade` server, the run turns that import off, so that the person's entry does not
//! start a second server beside the run's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::Profile;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Project, Run, Setting};
use facade_kernel::interface::mcp::SERVER;
use serde_json::Value;

use super::Driver;
use super::tools::{add_hook, add_server, take_out};

/// Grok Build's approval options with YOLO off. Grok Build asks for approval as usual except for
/// Facade Framework's own tools.
const APPROVALS: [&str; 4] = [
    "--permission-mode",
    "default",
    "--allow",
    "MCPTool(facade__*)",
];

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        if run.yolo {
            turn_sandbox_off(run, plan);
            if run.unattended {
                plan.env.settings.insert(FOLDER_TRUST.into(), "0".into());
            }
        } else {
            plan.args.tools.extend(APPROVALS.map(String::from));
        }
        if let Some(relay) = plan.give_tools(run, Ok) {
            plan.share_tools(&relay);
            // Grok Build would import the person's own `facade` server beside the run's.
            let off = imports_off(run.profile(), run.cwd, run.env);
            for (switch, value) in &off {
                // The person may already have disabled the import.
                if env_var(run.env, switch) != Some(value.as_str()) {
                    plan.warn(skipped_import(switch));
                }
            }
            plan.env.settings.extend(off);
        }
        if run.session_file.is_some() {
            // The project's shared hook reports the session.
            plan.captures = true;
            // The kernel does not pick a session ID if the launch arguments already select a
            // session.
            if run.resume.is_none() && plan.session.is_none() {
                match named_session(run) {
                    Some(id) => plan.session = Some(id),
                    None => plan.pick_session(run),
                }
            }
        }
        if run.unattended {
            plan.args.late = vec!["--no-auto-update".into()];
        }
        Ok(())
    }

    /// Adds the shared session hook even when the run has no Facade Framework tools (LIFE-48).
    fn on_start(&self, project: &Project<'_>, shared_tools: bool) -> Result<Vec<String>, String> {
        if shared_tools {
            add_server(project)?;
        }
        let untracked = add_hook(project).err().map(|why| {
            format!("Facade Framework will not track CLI session changes for this run: {why}")
        });
        Ok(untracked.into_iter().collect())
    }

    fn on_end(&self, project: &Project<'_>, other_runs: usize) -> Result<(), String> {
        if other_runs > 0 {
            return Ok(());
        }
        take_out(project)
    }

    fn setting(&self, option: &str, value: Option<&str>) -> Option<Setting> {
        let names_none = value.and_then(uuid).is_none();
        (OPENS_SESSION.contains(&option) && names_none).then(|| {
            Setting::Refused(format!(
                "Grok Build does not report which session {option} opens, so Facade Framework would \
                 not be able to resume this agent later.\n  Tip: Use '--resume <session ID>' to name \
                 the session, or run 'facade resume' to choose a saved session."
            ))
        })
    }
}

/// The variable that turns Grok Build's folder trust check off for one run. With `--trust`, Grok
/// Build would save the folder as trusted for later sessions too.
const FOLDER_TRUST: &str = "GROK_FOLDER_TRUST";

/// The variable that names the profile of Grok Build's sandbox.
const SANDBOX: &str = "GROK_SANDBOX";

/// Turns Grok Build's sandbox off for a new session. Grok Build saves the profile with the session
/// and refuses to resume the session with another one, so a resume keeps the saved profile. The
/// empty option takes precedence over a profile that the environment names.
fn turn_sandbox_off(run: &Run, plan: &mut LaunchPlan) {
    let given = |names: &[&str]| {
        let mut options = run.profile().arguments().options(run.words);
        options.any(|option| names.contains(&option.name.as_str()))
    };
    if run.resume.is_none() && !given(&["--resume", "-r"]) {
        plan.env.settings.insert(SANDBOX.into(), "off".into());
    } else if env_var(run.env, SANDBOX).is_some_and(|profile| !profile.is_empty())
        && !given(&["--sandbox"])
    {
        plan.args.tools.push("--sandbox=".into());
    }
}

/// Options that open a session. A managed run requires a session ID with each of these options.
const OPENS_SESSION: [&str; 7] = [
    "--resume",
    "-r",
    "--continue",
    "-c",
    "--fork-session",
    "--session-id",
    "-s",
];

/// Returns the last session ID specified in the launch arguments, in canonical form.
fn named_session(run: &Run) -> Option<String> {
    let options = run.profile().arguments().options(run.words);
    options
        .filter(|option| option.stands_alone() && OPENS_SESSION.contains(&option.name.as_str()))
        .filter_map(|option| uuid(&option.value?))
        .last()
}

/// Grok Build's switch for the servers it imports from Claude Code's `.claude.json`.
const CLAUDE_IMPORT: &str = "GROK_CLAUDE_MCPS_ENABLED";

/// Grok Build's switch for the servers it imports from Cursor's `mcp.json`.
const CURSOR_IMPORT: &str = "GROK_CURSOR_MCPS_ENABLED";

/// The import switches to turn off for a run in `cwd`: each whose source names a `facade` server.
/// The value that turns one off is the `conditional` of its variable in `profile`.
fn imports_off(
    profile: &Profile,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let sources = [
        (CLAUDE_IMPORT, claude_names_facade(cwd, environment)),
        (CURSOR_IMPORT, cursor_names_facade(cwd, environment)),
    ];
    let variables = &profile.variables().variables;
    (variables.iter())
        .filter(|variable| sources.contains(&(variable.name.as_str(), true)))
        .filter_map(|variable| Some((variable.name.clone(), variable.conditional.clone()?)))
        .collect()
}

/// Returns a warning about the import that `switch` disables for this run.
fn skipped_import(switch: &str) -> String {
    let source = match switch {
        CLAUDE_IMPORT => "Claude Code's .claude.json",
        _ => "Cursor's mcp.json",
    };
    format!(
        "Grok Build skipped all MCP server imports from {source} because the file also defines a \
         facade server. Any other MCP servers in that file are unavailable for this run."
    )
}

fn names_facade(servers: &Value) -> bool {
    servers.get(SERVER).is_some()
}

/// Whether `.claude.json`, in `$CLAUDE_CONFIG_DIR` or the home folder, names a `facade` server for
/// every folder or for `cwd`. The file keys a project by its folder, which may be the canonical
/// path, and on Windows with forward slashes.
fn claude_names_facade(cwd: &Path, environment: &BTreeMap<String, String>) -> bool {
    let folder = env_var(environment, "CLAUDE_CONFIG_DIR")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_folder_in(environment));
    let Some(config) = folder.and_then(|folder| jsonc::read(&folder.join(".claude.json"))) else {
        return false;
    };
    let canonical = std::fs::canonicalize(cwd).ok();
    names_facade(&config["mcpServers"])
        || std::iter::once(cwd.to_path_buf())
            .chain(canonical)
            .any(|folder| {
                let folder = folder.to_string_lossy();
                [folder.to_string(), folder.replace('\\', "/")]
                    .iter()
                    .any(|key| names_facade(&config["projects"][key]["mcpServers"]))
            })
}

/// Whether Cursor's `mcp.json`, the person's or one of the project's, names a `facade` server.
fn cursor_names_facade(cwd: &Path, environment: &BTreeMap<String, String>) -> bool {
    let user = home_folder_in(environment);
    // Check each folder from `cwd` up to and including the repository root. Outside a repository,
    // check only `cwd`.
    let repository = cwd
        .ancestors()
        .position(|folder| folder.join(".git").exists());
    let projects = cwd.ancestors().take(repository.unwrap_or(0) + 1);
    user.iter()
        .map(PathBuf::as_path)
        .chain(projects)
        .filter_map(|folder| jsonc::read(&folder.join(".cursor/mcp.json")))
        .any(|config| names_facade(&config["mcpServers"]))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use facade_base::model::error::Reason;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::launch::{CommandLine, GivenTools};
    use serde_json::json;

    use super::*;
    use crate::test_support::{
        LaunchPolicy, PERSON, RUN_TOKEN, YOLO_FOLDER, built_in as rule, entry, home_environment,
        launch, refused, report, resume, start, test_server, words,
    };

    /// SEC-21, START-39. The shared server entry identifies no individual run. Grok Build passes
    /// each run's credential through its environment. The server gives the run its instructions:
    /// the launch holds no `--rules`.
    #[test]
    fn a_run_carries_its_credential_and_no_rules() {
        let launch = launch("grok", &[], &[]);
        assert_eq!(launch.tools, GivenTools::Shared);
        assert_eq!(launch.env.own["FACADE_RUN_TOKEN"], RUN_TOKEN);
        assert!(
            !launch.command.iter().any(|arg| arg == "--rules"),
            "{:?}",
            launch.command
        );
        assert!(launch.captures && launch.files.is_empty());
    }

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = crate::test_support::given_tools("grok");
        assert!(tools.given(), "{tools:?}");
    }

    /// Only a source that names a `facade` server has its import turned off.
    #[test]
    fn imports_that_name_facade_are_turned_off_for_the_run() {
        let grok = crate::catalog().get("grok").unwrap().unwrap();
        let imports_off = |cwd: &Path, environment: &BTreeMap<_, _>| {
            imports_off(grok.profile(), cwd, environment)
        };
        let folder = TestFolder::new("rules-grok-imports");
        let home_folder = folder.join("home");
        let cwd = folder.join("project");
        std::fs::create_dir_all(home_folder.join(".cursor")).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        // The person's home folder: HOME on macOS and Linux, USERPROFILE on Windows.
        let home_path = home_folder.to_string_lossy().into_owned();
        let environment = BTreeMap::from([
            ("HOME".to_string(), home_path.clone()),
            ("USERPROFILE".to_string(), home_path),
        ]);
        assert!(imports_off(&cwd, &environment).is_empty());

        std::fs::write(
            home_folder.join(".claude.json"),
            r#"{"mcpServers":{"db":{"command":"db"}}}"#,
        )
        .unwrap();
        std::fs::write(
            home_folder.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"other":{"command":"x"}}}"#,
        )
        .unwrap();
        assert!(imports_off(&cwd, &environment).is_empty());

        std::fs::write(
            home_folder.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"facade":{"command":"facade-mcp"}}}"#,
        )
        .unwrap();
        assert_eq!(
            imports_off(&cwd, &environment),
            BTreeMap::from([(CURSOR_IMPORT.to_string(), "0".to_string())])
        );

        let project = cwd.to_string_lossy().into_owned();
        let claude = json!({ "projects": { project: { "mcpServers": { "facade": {} } } } });
        std::fs::write(home_folder.join(".claude.json"), claude.to_string()).unwrap();
        assert_eq!(imports_off(&cwd, &environment).len(), 2);

        // Claude Code's configuration folder, where it names one, holds its .claude.json.
        let config_dir = folder.join("claude-config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(
            config_dir.join(".claude.json"),
            r#"{"mcpServers":{"facade":{"command":"facade-mcp"}}}"#,
        )
        .unwrap();
        std::fs::remove_file(home_folder.join(".claude.json")).unwrap();
        std::fs::remove_file(home_folder.join(".cursor/mcp.json")).unwrap();
        assert!(imports_off(&cwd, &environment).is_empty());
        let mut configured = environment.clone();
        configured.insert(
            "CLAUDE_CONFIG_DIR".into(),
            config_dir.to_string_lossy().into_owned(),
        );
        assert_eq!(
            imports_off(&cwd, &configured),
            BTreeMap::from([(CLAUDE_IMPORT.to_string(), "0".to_string())])
        );
    }

    /// SEC-2, START-61. With YOLO off, the driver sets Grok Build's default approval mode and
    /// allows Facade Framework's tools on both start and resume. It passes these options even when
    /// the run has no Facade Framework tools.
    #[test]
    fn grok_keeps_its_normal_approvals_with_yolo_off() {
        let server = test_server(Path::new("/nowhere/project"), Path::new("/tmp/runs/a3/run"));
        let id = "0199c0de-0000-7000-8000-000000000001";
        let environment = BTreeMap::new();
        for server in [None, Some(&server)] {
            let started = start(rule("grok"), &[], None, server, &environment, PERSON);
            let resumed = resume(rule("grok"), id, &[], None, server, &environment, PERSON);
            for launch in [started, resumed.unwrap()] {
                let command = &launch.command;
                let given = command.windows(APPROVALS.len());
                assert_eq!(
                    given.filter(|words| *words == APPROVALS).count(),
                    1,
                    "{command:?}"
                );
                assert!(!command.iter().any(|word| word == "--always-approve"));
            }
        }
    }

    /// SEC-2, SEC-3. With YOLO on, Grok Build approves every tool. Only an unattended start turns the
    /// folder trust check off, for that run alone. In an attended one, the person answers Grok
    /// Build's trust question.
    #[test]
    fn grok_yolo_approves_every_tool_and_trusts_only_unattended() {
        let folder = Path::new(YOLO_FOLDER);
        for unattended in [false, true] {
            let launch = start(
                rule("grok"),
                &[],
                None,
                None,
                &BTreeMap::new(),
                LaunchPolicy {
                    unattended,
                    yolo: Some(folder),
                },
            );
            assert!(launch.command.iter().any(|arg| arg == "--always-approve"));
            assert!(!launch.command.iter().any(|arg| arg == "--permission-mode"));
            assert!(!launch.command.iter().any(|arg| arg == "--trust"));
            let check = launch.env.settings.get(FOLDER_TRUST);
            assert_eq!(check.map(String::as_str), unattended.then_some("0"));
        }
    }

    /// SEC-2, START-61. With YOLO on, a new session runs without Grok Build's sandbox, whatever the
    /// environment names. Grok Build refuses to resume a session with a profile other than the saved
    /// one, so a resume only hides the environment's, unless the person's words name one. With YOLO
    /// off, a launch leaves the sandbox alone.
    #[test]
    fn sec_2_yolo_turns_the_sandbox_off_for_a_new_session_only() {
        let id = "86da4482-2bae-4a45-b193-a5664c19826a";
        let on = LaunchPolicy {
            yolo: Some(Path::new(YOLO_FOLDER)),
            ..PERSON
        };
        let unset = BTreeMap::new();
        let set = BTreeMap::from([(SANDBOX.to_string(), "workspace".to_string())]);
        // The run's value of the variable, and the sandbox options in its command.
        let given = |launch: CommandLine| {
            let options = launch.command.into_iter();
            let options = options.filter(|word| word.starts_with("--sandbox"));
            let value = launch.env.settings.get(SANDBOX).cloned();
            (value, options.collect::<Vec<_>>())
        };
        let started = |line: &[&str], environment, policy| {
            let line = words(line);
            given(start(rule("grok"), &line, None, None, environment, policy))
        };
        let resumed = |line: &[&str], environment, policy| {
            let line = words(line);
            let launch = resume(rule("grok"), id, &line, None, None, environment, policy);
            given(launch.unwrap())
        };
        let alone = (None, vec![]);
        let off = (Some("off".to_string()), vec![]);
        let hidden = (None, words(&["--sandbox="]));
        let own = (None, words(&["--sandbox=strict"]));

        for environment in [&unset, &set] {
            assert_eq!(started(&[], environment, on), off);
            assert_eq!(started(&["-s", id], environment, on), off);
            assert_eq!(resumed(&["--sandbox=strict"], environment, on), own);
            assert_eq!(started(&[], environment, PERSON), alone);
            assert_eq!(resumed(&[], environment, PERSON), alone);
        }
        for (environment, kept) in [(&unset, &alone), (&set, &hidden)] {
            assert_eq!(resumed(&[], environment, on), *kept);
            assert_eq!(started(&["--resume", id], environment, on), *kept);
        }
    }

    /// LIFE-48: Grok Build reports no session, so a start chooses one only by naming its ID. Going
    /// on with the most recent, a fork, a bare `--resume` and a session's title are refused before
    /// the CLI runs, naming the option as written; an ID starts, and other rules refuse none. The ID
    /// is a UUID, Grok Build's only form: another CLI's ID, given to any option that names the session
    /// and also where that option comes again, is refused the same way.
    #[test]
    fn grok_refuses_a_start_whose_session_it_cannot_tell() {
        let grok = entry("grok", r#"{"grok": {}}"#);
        let id = "86da4482-2bae-4a45-b193-a5664c19826a";
        let kiro = format!("sess_{id}");
        for (words, option) in [
            (&["-c"][..], "-c"),
            (&["--continue", "--restore-code"], "--continue"),
            (&["--resume"], "--resume"),
            (&["-r", "--restore-code"], "-r"),
            (&["--resume", "My session"], "--resume"),
            (&["--resume", id, "--fork-session"], "--fork-session"),
            (&["--resume", "quiet-harbor"], "--resume"),
            (&["--resume", kiro.as_str()], "--resume"),
            (&["-s", "ses_7aB"], "-s"),
            (&["--session-id", "quiet-harbor"], "--session-id"),
            (&["-s", id, "-s", "quiet-harbor"], "-s"),
        ] {
            let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
            let refusal = grok.launch_options(None, None, &words).unwrap_err();
            assert_eq!(refusal.data.reason, Reason::InvalidArgument, "{words:?}");
            assert_eq!(
                refusal.message,
                format!(
                    "Grok Build does not report which session {option} opens, so Facade Framework \
                     would not be able to resume this agent later.\n  Tip: Use '--resume <session \
                     ID>' to name the session, or run 'facade resume' to choose a saved session."
                )
            );
        }
        let equals = format!("--resume={id}");
        let upper = id.to_ascii_uppercase();
        for words in [
            vec!["--resume", id],
            vec![equals.as_str()],
            vec!["-r", id, "--restore-code"],
            vec!["-s", id],
            vec!["--resume", upper.as_str()],
            vec!["-s", id, "--session-id", upper.as_str()],
        ] {
            let words: Vec<String> = words.into_iter().map(String::from).collect();
            assert!(grok.launch_options(None, None, &words).is_ok(), "{words:?}");
        }
        let claude = entry("claude", r#"{"claude": {}}"#);
        assert!(
            claude
                .launch_options(None, None, &["--continue".into()])
                .is_ok()
        );
    }

    /// Each option in a run of short ones is checked, up to one that takes the rest as its value.
    #[test]
    fn runs_of_short_options_are_read_as_their_cli_reads_them() {
        assert_eq!(refused("grok", &["-mgrok-4"]), ["0:-m"]);
        assert_eq!(refused("grok", &["-s", "x"]), ["0:-s"]);
    }

    /// START-19. The launch notes warn about each import the run disables. They omit imports the
    /// person already disabled.
    #[test]
    fn start_19_a_run_warns_of_the_imports_it_turns_off() {
        let folder = TestFolder::new("rules-grok-import-warnings");
        let (home, cwd) = (folder.join("home"), folder.join("project"));
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let servers = r#"{"mcpServers":{"facade":{"command":"facade-mcp"}}}"#;
        for file in [".claude.json", ".cursor/mcp.json"] {
            std::fs::write(home.join(file), servers).unwrap();
        }
        let warnings = |more: &[(&str, &str)]| {
            let environment = home_environment(&home, more);
            let server = test_server(&cwd, &folder);
            let grok = rule("grok");
            start(grok, &[], None, Some(&server), &environment, PERSON).warnings
        };
        let claude = "Grok Build skipped all MCP server imports from Claude Code's .claude.json \
                      because the file also defines a facade server. Any other MCP servers in that \
                      file are unavailable for this run.";
        let cursor = claude.replace("Claude Code's .claude.json", "Cursor's mcp.json");
        assert_eq!(warnings(&[]), [claude, &cursor]);
        assert_eq!(warnings(&[(CLAUDE_IMPORT, "0")]), [cursor.as_str()]);
        assert_eq!(warnings(&[(CURSOR_IMPORT, "1")]), [claude, &cursor]);
    }

    #[test]
    fn a_resume_uses_the_run_s_update_settings() {
        let session = "019a2b3c-4d5e-4f60-8172-839405a6b7c8";
        for unattended in [false, true] {
            for yolo in [None, Some(Path::new(YOLO_FOLDER))] {
                let policy = LaunchPolicy { unattended, yolo };
                let grok = resume(
                    rule("grok"),
                    session,
                    &[],
                    Some(&report()),
                    None,
                    &BTreeMap::new(),
                    policy,
                )
                .unwrap();
                assert!(
                    grok.command
                        .windows(2)
                        .any(|pair| pair == ["--resume", session])
                );
                assert_eq!(
                    grok.command.iter().any(|arg| arg == "--no-auto-update"),
                    unattended
                );
                assert!(!grok.command.iter().any(|arg| arg == "-s"));
                assert_eq!(grok.new_session, None);
                assert_eq!(
                    grok.env
                        .settings
                        .get("GROK_PROMPT_SUGGESTIONS")
                        .map(String::as_str),
                    Some("0")
                );
            }
        }
    }
}
