//! What a run of Kiro adds: the arguments that select the project's shared `facade` agent, where the
//! person chose no other, and the run's credential. Kiro V3 selects an agent by name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::files::{ReadError, SharedFiles};
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::system::{env_var, home_folder_in};
use facade_kernel::interface::Env;
use facade_kernel::interface::arguments::ArgsGrammar;
use facade_kernel::interface::history::Folder;
use facade_kernel::interface::launch::{Launch, LaunchPlan, Project, Run};
use serde_json::Value;

use super::tools::{AGENT, PROJECT_FILE, add, take_out};
use super::{Driver, RUN_FOLDER, config_dir, metadata_in};

impl Launch for Driver {
    /// START-36. Selects the project's shared `facade` agent when the run can use it. This also
    /// applies when the starting folder is the person's home folder. The agent file also defines
    /// the session hook.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        plan.shared_files = SharedFiles::in_project(run.cwd, &[PROJECT_FILE]);
        let tools = plan.give_tools(run, |relay| {
            let saved = || saved_profile(run.cwd, run.env, run.resume?);
            takes_shared_agent(
                run.profile().arguments(),
                run.words,
                run.cwd,
                run.env,
                run.resume,
                &saved,
            )?;
            Ok(relay)
        });
        if let Some(relay) = tools {
            plan.args.tools = vec!["--agent".into(), AGENT.into()];
            plan.share_tools(&relay);
            // The shared hook tells the run by its folder, as the entry names none.
            let folder = run.folder.to_string_lossy().into_owned();
            plan.env.own.insert(RUN_FOLDER.into(), folder);
        }
        // Without the shared agent there is no hook, but Kiro also names its session in the
        // terminal.
        plan.captures = true;
        Ok(())
    }

    fn on_start(
        &self,
        project: &Project<'_>,
        shared_tools: Option<bool>,
        files: &mut SharedFiles,
    ) -> Result<Vec<String>, String> {
        let Some(shared_tools) = shared_tools else {
            files.add(project.folder.join(PROJECT_FILE));
            return Ok(Vec::new());
        };
        if shared_tools {
            add(project)?;
        }
        Ok(Vec::new())
    }

    fn on_end(&self, project: &Project<'_>, unused: &[PathBuf]) -> Result<(), String> {
        if unused.contains(&project.folder.join(PROJECT_FILE)) {
            take_out(project)?;
        }
        Ok(())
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
    let chosen = |option: &str| !grammar.found(words, option).is_empty();
    if ["--agent", "--profile", "--mode"].into_iter().any(chosen) {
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
        Ok(text) => jsonc::parse(&text)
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

fn profile(root: &Path, scope: &Folder<'_>) -> Result<Option<String>, ReadError> {
    for (_, meta) in metadata_in(root, scope)? {
        if let Some(mode) = meta.agent_mode {
            return Ok(Some(mode));
        }
    }
    Ok(None)
}

/// Looks up the profile associated with a saved Kiro session in this folder.
fn saved_profile(folder: &Path, environment: &Env, id: &str) -> Option<String> {
    let home = home_folder_in(environment).map(|home| folder.join(home));
    let root = config_dir(home.as_deref(), environment)?;
    profile(&root, &Folder::new(folder, Some(id)))
        .ok()
        .flatten()
}

/// A session saved with today's or an earlier Facade agent name can use the shared entry.
fn managed_profile(name: &str) -> bool {
    name == AGENT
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
    use facade_kernel::interface::launch::GivenTools;
    use facade_kernel::interface::mcp::{RUN_TOKEN, Relay};

    use super::*;
    use crate::test_support::{
        launch_in, reports_its_session, resumes_the_recorded_session, scratch,
    };

    /// START-36, SEC-43. Two runs select the same Kiro agent. Its file identifies neither run. Each
    /// run's environment supplies its own credential and run folder.
    #[test]
    fn runs_select_the_shared_agent_and_carry_their_own_credentials() {
        let project = TestFolder::new("rules-kiro-entry");
        let cli = crate::catalog().get("kiro-cli").unwrap().unwrap();
        let (facade, home) = ("/opt/facade", "/home/.facade");
        let prepared = |agent, folder, credential| {
            let run = Run {
                cli,
                program: &["kiro-cli".into()],
                words: &[],
                resume: None,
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
            assert_eq!(plan.tools, GivenTools::Shared);
            assert_eq!(plan.args.tools, ["--agent", AGENT]);
            let own = [(RUN_TOKEN, token), (RUN_FOLDER, folder)];
            assert_eq!(
                plan.env.own,
                own.map(|(name, value)| (name.into(), value.into())).into()
            );
            assert!(plan.captures && plan.files.is_empty());
        }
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
        assert!(managed_profile(AGENT));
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
            let mut pairs = launch.command.windows(2);
            pairs.any(|words| words == ["--agent", "facade"])
        });
    }

    /// START-16. With an agent of the person's own there is no hook, but Kiro names its session in
    /// the terminal.
    #[test]
    fn start_16_a_run_with_the_person_s_own_agent_reports_its_session() {
        let root = scratch("kiro-own-agent");
        let home = root.join("home");
        let environment = [("HOME", home.to_str().unwrap())];
        let launch = launch_in(&root, "kiro-cli", &["--agent", "mine"], &environment);
        assert!(!launch.tools.given(), "{:?}", launch.tools);
        assert!(launch.captures);
        assert_eq!(launch.warnings, [""; 0]);
    }

    /// START-64: a resume leaves out of the saved words the session they chose, as an earlier
    /// version saved them, and names the recorded session once, with the rule's resume arguments.
    #[test]
    fn a_resume_leaves_out_the_session_the_saved_words_chose() {
        resumes_the_recorded_session("kiro-cli", &["--resume"], "--resume-id", &[]);
    }
}
