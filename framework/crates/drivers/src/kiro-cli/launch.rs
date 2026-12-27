//! What a run of Kiro adds: the arguments that select the project's shared `facade` agent, where the
//! person chose no other, and the run's credential. Kiro V3 selects an agent by name.

use std::collections::BTreeMap;
use std::path::Path;

use facade_base::model::error::ErrorBody;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::rules::arguments::ArgsGrammar;
use facade_kernel::rules::config::parse_jsonc;
use facade_kernel::rules::environment::RUN_FOLDER;
use facade_kernel::rules::launch::{Launch, LaunchPlan, Run};
use facade_kernel::rules::mcp::RUN_TOKEN;
use facade_kernel::rules::project::check_entry;
use serde_json::Value;

use super::{Driver, PROFILE, config_dir, project_entry, retire, saved_profile};

impl Launch for Driver {
    /// START-36: Kiro reads the entry in its project, including when the starting folder is home.
    /// The arguments that select its agent are those that go again where the entry is withdrawn.
    /// The agent also holds the hook that reports the session.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let tools = plan.give_tools(run, |relay| {
            let saved = || saved_profile(run.profile(), run.cwd, run.env, run.resume?);
            takes_shared_agent(
                run.profile().arguments(),
                run.words,
                run.cwd,
                run.env,
                run.resume,
                &saved,
            )?;
            let entry = project_entry(run.profile(), relay.program, run.facade, run.home);
            Ok((relay, check_entry(entry, run.cwd)?))
        });
        if let Some((relay, entry)) = tools {
            plan.args
                .tools
                .clone_from(&run.profile().project.entry_args);
            plan.env
                .own
                .insert(RUN_TOKEN.into(), relay.credential.into());
            // The shared hook tells the run by its folder, as the entry names none.
            let folder = run.folder.to_string_lossy().into_owned();
            plan.env.own.insert(RUN_FOLDER.into(), folder);
            plan.entries.tools = Some(entry);
            plan.captures = true;
        }
        Ok(())
    }

    fn end_run(&self, run: &Path) -> Result<(), String> {
        retire(run).map_err(|error| {
            format!(
                "could not retire the workspace file of {}: {error}",
                run.display()
            )
        })
    }
}

/// Whether the run can take the project's shared agent, or why not. The native profile governs the
/// conversation. Preserve a profile selected by the person or recorded by Kiro rather than
/// replacing it just to insert the relay. A resume has the profile Kiro saved with the session,
/// which `saved` reads from its history, only where the person chose none.
fn takes_shared_agent(
    grammar: &ArgsGrammar,
    words: &[String],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
    resume: Option<&str>,
    saved: &dyn Fn() -> Option<String>,
) -> Result<(), String> {
    if grammar.holds(
        words,
        &["--agent".into(), "--profile".into(), "--mode".into()],
        None,
    ) {
        return Err(
            "Kiro is using the agent profile or mode selected in its launch options".into(),
        );
    }
    if resume.is_some() {
        // START-60: Kiro can resume an old Facade session under the shared agent name.
        return saved()
            .filter(|name| managed_profile(name))
            .map(|_| ())
            .ok_or_else(|| "Kiro is resuming with its saved agent profile".into());
    }
    if env_var(environment, "KIRO_MODE").is_some_and(|mode| !mode.is_empty()) {
        return Err("Kiro is using the agent profile selected by KIRO_MODE".into());
    }
    let home = home_folder_in(environment).map(|home| cwd.join(home));
    let workspace = cwd.join(".kiro/settings/cli.json");
    let user = config_dir(home.as_deref(), environment).map(|root| root.join("settings/cli.json"));
    for file in std::iter::once(workspace).chain(user) {
        if let Some(agent) = configured_agent(&file)? {
            if agent.as_str().is_some_and(|name| !name.is_empty()) {
                return Err("Kiro is using its configured default agent profile".into());
            }
            // An explicit empty setting overrides the less specific setting.
            break;
        }
    }
    Ok(())
}

fn configured_agent(file: &Path) -> Result<Option<Value>, String> {
    let unreadable = || format!("Could not read Kiro's CLI settings at {}", file.display());
    match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => parse_jsonc(&text)
            .map(|mut config| {
                config
                    .as_object_mut()
                    .and_then(|settings| settings.remove("chat.defaultAgent"))
            })
            .map_err(|_| unreadable()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(unreadable()),
    }
}

/// A session saved with today's or an earlier Facade agent name can use the shared entry.
fn managed_profile(name: &str) -> bool {
    name == PROFILE
        || name.strip_prefix("facade-").is_some_and(|hash| {
            hash.len() == 16
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        })
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use facade_kernel::rules::launch::LaunchOrigin;
    use facade_kernel::rules::mcp::Relay;
    use serde_json::Value;

    use super::super::PROJECT_ENTRY_FILE;
    use super::*;
    use crate::test_support::{
        describes, facade_server, noted_values, notes_native_effect, reporting,
        reports_its_session, resumes_the_recorded_session,
    };

    /// START-36, START-39, SEC-42, SEC-43: two runs share the entry and carry separate credentials.
    #[test]
    fn runs_share_an_agent_file_without_run_identity() {
        let project = TestFolder::new("rules-kiro-entry");
        let cli = crate::catalog().get("kiro-cli").unwrap().unwrap();
        let (facade, home) = ("/opt/facade/bin/facade", "/home/.facade");
        let prepared = |agent, folder, credential| {
            let run = Run {
                cli,
                words: &[],
                resume: None,
                origin: LaunchOrigin::Person,
                unattended: false,
                yolo: false,
                cwd: &project,
                folder: Path::new(folder),
                env: &BTreeMap::new(),
                facade,
                home,
                session_file: None,
                relay: Some(Relay {
                    program: "/opt/facade/bin/facade-mcp",
                    credential,
                    agent,
                    home,
                    instructions: "private relay instructions",
                }),
            };
            let mut plan = LaunchPlan::default();
            Driver {}.prepare(&run, &mut plan).unwrap();
            plan
        };
        let first = prepared("a81", "/runs/a81/first", "first-run-token");
        let second = prepared("a82", "/runs/a82/second", "second-run-token");
        for (plan, token, folder) in [
            (&first, "first-run-token", "/runs/a81/first"),
            (&second, "second-run-token", "/runs/a82/second"),
        ] {
            assert_eq!(plan.args.tools, ["--agent", PROFILE]);
            let mut env = plan.env.own.clone();
            let own = [(RUN_TOKEN, token), (RUN_FOLDER, folder)];
            assert_eq!(
                env,
                own.map(|(name, value)| (name.into(), value.into())).into()
            );
            assert!(plan.captures && plan.files.is_empty());
            facade_kernel::rules::environment::remove_run_environment(cli, &mut env);
            assert!(env.is_empty(), "{env:?}");
        }
        let entry = first.entries.tools.unwrap();
        assert_eq!(second.entries.tools, Some(entry.clone()));
        assert_eq!(entry.file, Path::new(PROJECT_ENTRY_FILE));
        let file = project.join(&entry.file);
        let text = entry.add(&file, None).unwrap().unwrap();
        let agent: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(agent["name"], "facade");
        assert!(agent.get("prompt").is_none());
        assert!(agent["mcpServers"]["facade"].is_object());
        for private in [
            "first-run-token",
            "second-run-token",
            "/runs/",
            "a81",
            "a82",
        ] {
            assert!(!text.contains(private), "{private}");
        }
        let hook = agent["hooks"][0]["action"]["command"].as_str().unwrap();
        let words = if cfg!(windows) {
            facade_kernel::rules::session::encoded_powershell_words(hook)
        } else {
            facade_kernel::rules::session::shell_words(hook)
        };
        let event = ["hook", "session-start", "--cli", "kiro-cli", "--home"];
        assert_eq!(words.unwrap(), [&[facade][..], &event, &[home]].concat());
    }

    /// START-60: a resume reads the saved profile only where the person chose none.
    #[test]
    fn a_resume_reads_the_saved_profile_only_without_the_person_s_choice() {
        let grammar = &crate::catalog()
            .get("kiro-cli")
            .unwrap()
            .unwrap()
            .profile()
            .arguments();
        let cwd = Path::new("/nowhere/project");
        let read = std::cell::Cell::new(0);
        let history = || {
            read.set(read.get() + 1);
            Some("facade-0123456789abcdef".into())
        };
        for choice in ["--agent", "--profile", "--mode"] {
            let words = [choice.to_string(), "mine".into()];
            let why = takes_shared_agent(
                grammar,
                &words,
                cwd,
                &BTreeMap::new(),
                Some("session"),
                &history,
            )
            .unwrap_err();
            assert!(why.contains("selected in its launch options"), "{why}");
        }
        assert_eq!(read.get(), 0, "an explicit choice reads no history");
        let shared = takes_shared_agent(
            grammar,
            &[],
            cwd,
            &BTreeMap::new(),
            Some("session"),
            &history,
        );
        assert_eq!(shared, Ok(()));
        assert_eq!(read.get(), 1);
        assert!(managed_profile(PROFILE));
        assert!(!managed_profile("facade-0123456789abcdeF"));
        assert!(!managed_profile("facade-review"));
    }

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = crate::test_support::given_tools("kiro-cli");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. The launch selects the project's shared `facade` agent, whose `SessionStart` hook
    /// reports the run's session.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("kiro-cli", |launch| {
            // The runs in a project share the agent, so its hook finds the session file by the
            // run's folder in FACADE_RUN.
            let hook = launch
                .entries
                .tools
                .as_ref()
                .map(|entry| &entry.value()["hooks"][0]);
            launch
                .command
                .windows(2)
                .any(|words| words == ["--agent", "facade"])
                && hook.is_some_and(|hook| {
                    hook["trigger"] == "SessionStart"
                        && hook["action"]["command"]
                            == reporting("kiro-cli", "session-start", &[], &[])
                })
        });
    }

    /// SEC-23: the notes show the fixed values and the configuration keys that the rule names,
    /// and the subcommand that starts or resumes the CLI.
    #[test]
    fn launch_notes_show_the_values_and_keys_the_rule_names() {
        assert_eq!(
            noted_values("kiro-cli", true, true),
            ["Selected the chat subcommand."]
        );
    }

    #[test]
    fn start_and_resume_describe_the_native_effects_of_launch_overrides() {
        let effect = "migrate existing V2 agent profiles";
        notes_native_effect("kiro-cli", effect, |_, _| true);
    }

    /// START-64: a resume leaves out of the saved words the session they chose, as an earlier
    /// version saved them, and names the recorded session once, with the rule's resume arguments.
    #[test]
    fn a_resume_leaves_out_the_session_the_saved_words_chose() {
        resumes_the_recorded_session("kiro-cli", &["--resume"], "--resume-id", &[]);
    }

    /// The launch notes say what gives the run the tools and reports its session.
    #[test]
    fn the_notes_describe_the_launch() {
        for launch in describes(
            "kiro-cli",
            "--agent",
            None,
            &[
                "Added --agent.",
                "SessionStart",
                "Configured the facade MCP server",
                "Added the shared facade agent profile",
            ],
        ) {
            assert_eq!(launch.tools, facade_server());
            let entry = launch.entries.tools.as_ref().unwrap();
            let content = entry.add(&entry.file, None).unwrap().unwrap();
            let profile: Value = serde_json::from_str(&content).unwrap();
            assert_eq!(profile["name"], "facade");
            assert!(profile["mcpServers"]["facade"].is_object());
            assert!(profile["hooks"].to_string().contains("SessionStart"));
        }
    }
}
