//! A Grok Build run gets Facade Framework's MCP server from the project entry the runs in a folder
//! share, its instructions in `--rules` and its credential in its environment. A new run uses the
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
use facade_kernel::interface::hooks::HookHost;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Run, Setting};
use facade_kernel::interface::mcp::{RUN_TOKEN, SERVER};
use facade_kernel::interface::tools::check_entry;
use serde_json::Value;

use super::Driver;
use super::tools::{project_entry, session_entry};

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
        if !run.yolo {
            plan.args.tools.extend(APPROVALS.map(String::from));
        }
        let tools = plan.give_tools(run, |relay| {
            Ok((
                relay,
                check_entry(project_entry(relay.program, relay.home), run.cwd)?,
            ))
        });
        if let Some((relay, entry)) = tools {
            plan.args
                .tools
                .extend(["--rules".into(), relay.instructions.into()]);
            // The shared entry's launcher takes the credential from Grok Build's environment.
            plan.env
                .own
                .insert(RUN_TOKEN.into(), relay.credential.into());
            // Grok Build would import the person's own `facade` server beside the run's.
            let off = imports_off(run.profile(), run.cwd, run.env);
            for (switch, value) in &off {
                // The person may already have disabled the import.
                if env_var(run.env, switch) != Some(value.as_str()) {
                    plan.warn(skipped_import(switch));
                }
            }
            plan.env.settings = off;
            plan.entries.tools = Some(entry);
        }
        if run.session_file.is_some() {
            let host = HookHost {
                facade: run.facade,
                home: Some(run.home),
            };
            plan.entries.session = Some(session_entry(run.profile(), host));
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
    use facade_kernel::interface::launch::GivenTools;
    use facade_kernel::interface::mcp::Relay;
    use serde_json::json;

    use super::super::tools::PROJECT_ENTRY_FILE;
    use super::*;
    use crate::test_support::{
        LaunchPolicy, PERSON, YOLO_FOLDER, built_in as rule, entry, home_environment,
        hooks_name_the_registered_cli, refused, report, resume, start, test_server,
    };

    /// A run shares the project entry, whose table passes the run's credential and Facade home
    /// through, and carries the credential in Grok Build's environment; a `facade` table of the
    /// person's own in the project's file leaves the run without tools.
    #[test]
    fn a_run_shares_the_project_entry_unless_the_person_has_a_facade_table() {
        let folder = TestFolder::new("rules-grok-entry");
        let cwd = folder.join("project");
        let run = folder.join("run");
        std::fs::create_dir_all(cwd.join(".grok")).unwrap();
        let relay = Relay {
            program: "/opt/facade/bin/facade-mcp",
            credential: "run-token",
            agent: "a1",
            home: "/home/.facade",
            instructions: "Facade's instructions",
        };
        let run = Run {
            cli: crate::catalog().get("grok").unwrap().unwrap(),
            program: &["grok".into()],
            words: &[],
            resume: None,
            unattended: false,
            yolo: false,
            cwd: &cwd,
            folder: &run,
            env: &BTreeMap::new(),
            facade: "/opt/facade/bin/facade",
            home: "/home/.facade",
            session_file: None,
            relay: Some(relay),
        };
        let prepared = || {
            let mut plan = LaunchPlan::default();
            Driver {}.prepare(&run, &mut plan).unwrap();
            plan
        };
        let wired = prepared();
        let entry = wired.entries.tools.unwrap();
        assert_eq!(entry, project_entry(relay.program, relay.home));
        let added = entry
            .add(&cwd.join(PROJECT_ENTRY_FILE), None)
            .unwrap()
            .unwrap();
        let table: toml::Table = added.parse().unwrap();
        assert_eq!(
            table["mcp_servers"]["facade"]["env"]["FACADE_RUN_TOKEN"].as_str(),
            Some("${FACADE_RUN_TOKEN}")
        );
        assert_eq!(
            wired.env.own,
            BTreeMap::from([(RUN_TOKEN.to_string(), "run-token".to_string())])
        );
        assert_eq!(
            wired.args.tools,
            [&APPROVALS[..], &["--rules", "Facade's instructions"]].concat()
        );

        let theirs = "[mcp_servers.facade]\ncommand = \"their-server\"\n";
        std::fs::write(cwd.join(PROJECT_ENTRY_FILE), theirs).unwrap();
        let GivenTools::NotGiven(why) = prepared().tools else {
            panic!("the run has tools beside the person's table");
        };
        assert!(
            why.contains("does not match this Facade Framework installation"),
            "{why}"
        );
        assert_eq!(
            std::fs::read_to_string(cwd.join(PROJECT_ENTRY_FILE)).unwrap(),
            theirs
        );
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

    /// START-11, START-61. With YOLO off, the driver sets Grok Build's default approval mode and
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

    /// With YOLO on, Grok Build approves every tool; only an unattended start trusts the folder for
    /// the person, who answers Grok Build's trust question in an attended one.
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
            assert_eq!(
                launch.command.iter().any(|arg| arg == "--trust"),
                unattended
            );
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

    #[test]
    fn the_hooks_name_the_cli_as_it_is_registered() {
        hooks_name_the_registered_cli("grok", "hook session-start --cli copied");
    }
}
