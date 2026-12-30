//! A Grok Build run gets Facade Framework's MCP server from the project entry the runs in a folder
//! share and its credential in its environment. A new run uses the
//! session named in its launch arguments or a new session whose ID Facade Framework chooses. Runs
//! in the same folder share a hook that reports subsequent session changes (LIFE-48).
//!

use std::path::PathBuf;

use facade_base::files::SharedFiles;
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Project, Run, Setting};

use super::Driver;
use super::tools::{HOOK_FILE, PROJECT_FILE, add_hook, add_server, take_out};

/// The option that allows Facade Framework's own tools with YOLO off. Grok Build asks for approval
/// of everything else as the person set it up.
const APPROVALS: [&str; 2] = ["--allow", "MCPTool(facade__*)"];

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        plan.shared_files = SharedFiles::in_project(run.cwd, &[PROJECT_FILE, HOOK_FILE]);
        plan.env
            .settings
            .insert(PROMPT_SUGGESTIONS.into(), "0".into());
        if run.yolo {
            turn_sandbox_off(run, plan);
        } else {
            plan.args.tools.extend(APPROVALS.map(String::from));
        }
        if let Some(relay) = plan.give_tools(run, Ok) {
            plan.share_tools(&relay);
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
    fn on_start(
        &self,
        project: &Project<'_>,
        shared_tools: Option<bool>,
        files: &mut SharedFiles,
    ) -> Result<Vec<String>, String> {
        let Some(shared_tools) = shared_tools else {
            files.add(project.folder.join(PROJECT_FILE));
            files.add(project.folder.join(HOOK_FILE));
            return Ok(Vec::new());
        };
        if shared_tools {
            add_server(project)?;
        }
        let untracked = add_hook(project).err().map(|why| {
            format!("Facade Framework will not track CLI session changes for this run: {why}")
        });
        Ok(untracked.into_iter().collect())
    }

    fn on_end(&self, project: &Project<'_>, unused: &[PathBuf]) -> Result<(), String> {
        take_out(project, unused)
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

/// The variable that turns Grok Build's prompt suggestions off for one run.
const PROMPT_SUGGESTIONS: &str = "GROK_PROMPT_SUGGESTIONS";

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
        LaunchPolicy, PERSON, RUN_TOKEN, YOLO_FOLDER, built_in as rule, entry, launch, launch_in,
        refused, report, resume, start, test_server, words, write,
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

    /// A `facade` server of the person's own, in Claude Code's or Cursor's configuration,
    /// withholds no tools and earns no launch note or import switch. The person's files stay
    /// as they are.
    #[test]
    fn a_facade_server_of_the_person_s_own_withholds_no_tools() {
        let folder = TestFolder::new("rules-grok-own-server");
        let home_folder = folder.join("home");
        let cwd = folder.join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let env = [("HOME", home_folder.to_str().unwrap())];
        let project = cwd.to_string_lossy().into_owned();
        let claude = json!({
            "mcpServers": {"facade": {"command": "mine"}},
            "projects": {project: {"mcpServers": {"facade": {"command": "mine"}}}}
        })
        .to_string();
        let cursor = r#"{"mcpServers":{"facade":{"command":"mine"}}}"#;
        write(home_folder.join(".claude.json"), &claude);
        write(cwd.join(".cursor/mcp.json"), cursor);
        let started = launch_in(&cwd, "grok", &[], &env);
        assert_eq!(started.tools, GivenTools::Shared);
        assert!(started.warnings.is_empty(), "{:?}", started.warnings);
        assert!(
            !started
                .env
                .settings
                .contains_key("GROK_CLAUDE_MCPS_ENABLED")
        );
        assert!(
            !started
                .env
                .settings
                .contains_key("GROK_CURSOR_MCPS_ENABLED")
        );
        assert_eq!(
            std::fs::read_to_string(home_folder.join(".claude.json")).unwrap(),
            claude
        );
        assert_eq!(
            std::fs::read_to_string(cwd.join(".cursor/mcp.json")).unwrap(),
            cursor
        );
    }

    /// SEC-2, START-61. With YOLO off, the driver allows Facade Framework's tools on both start and
    /// resume, even when the run has none of them, and sets no approval mode.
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
                assert!(!command.iter().any(|word| word == "--permission-mode"));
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
            let check = launch.env.settings.get("GROK_FOLDER_TRUST");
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
                    unattended && yolo.is_some()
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
