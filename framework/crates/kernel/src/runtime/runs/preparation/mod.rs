//! Prepares a run without touching its keeper or actor. Run files, what earlier versions
//! placed in projects and project entries each have one owner here; their locks never nest.

mod entry;
mod environment;
mod folder;
mod placed;
mod session;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use facade_base::programs::{Held, display_command};
use facade_base::service::blocking_in_place;
use facade_base::start::StartCommand;
use facade_base::system::{env_var, set_env_var};
use facade_kernel::catalog::Cli;
use facade_kernel::entries::Entry;
use facade_kernel::launch::{self, GivenTools, Run, redacted};
use facade_kernel::mcp::Relay;
use facade_kernel::project::{self, ProjectEntries, ProjectEntry, RecoveredProject, Withdrawal};
use facade_kernel::session::{self as cli_session, HookHost};

use super::{PreparedRun, RunKind, ToolsGiven, credential_digest};
use crate::catalog;
use crate::runtime::Launch;
use environment::clean_inherited;

pub(crate) use folder::RunFiles;
pub use folder::note_automatic_trust;
pub(crate) use session::{FirstRead, Follower, SessionReport};

/// Owns preparation's folders and the uses of project files. Its locks are leaves.
pub(crate) struct Preparation {
    /// The Facade home every run belongs to, as written.
    home: PathBuf,
    /// The daemon's own environment, copied as this was created.
    own: BTreeMap<String, String>,
    folders: PathBuf,
    held: Arc<Held>,
    placed: placed::Placed,
    entries: entry::Entries,
}

impl Preparation {
    /// Creates preparation for the runs of the Facade home `home`, with held programs, and copies
    /// this process's environment.
    pub(crate) fn new(home: PathBuf, held: Arc<Held>) -> Preparation {
        let framework = home.join("framework");
        Self {
            // Facade Framework 0.0.1 wrote its records in a folder of this name.
            placed: placed::Placed::new(framework.join("plugin-claims")),
            entries: entry::Entries::new(framework.join("project-entries")),
            folders: framework.join("runs"),
            own: environment::own(),
            home,
            held,
        }
    }

    /// The environment that a launch from inside a run, or from a shell there, starts with (START-57).
    /// Blocking.
    pub(crate) fn restore_launch_environment(
        &self,
        env: &mut BTreeMap<String, String>,
        source: Option<&Cli>,
    ) {
        environment::restore_launch_environment(env, source, &self.folders, &self.own);
    }

    /// The environment that a launch by an agent starts with, `read` from the process of its `cli`
    /// (START-41, START-57). Blocking.
    pub(crate) fn creator_environment(
        &self,
        read: Option<BTreeMap<String, String>>,
        cli: Option<&Cli>,
    ) -> Result<BTreeMap<String, String>, &'static str> {
        environment::creator_environment(read, cli, &self.folders, &self.own)
    }

    /// Checks `program`'s version as [`check_version`] does, its process in this Facade home.
    pub(crate) async fn check_version(
        &self,
        entry: &Entry,
        program: &str,
        folder: &str,
        env: &BTreeMap<String, String>,
        args: &[String],
        budget: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let mut env = env.clone();
        let home = self.home.to_string_lossy().into_owned();
        set_env_var(&mut env, "FACADE_HOME", home);
        check_version(entry, program, folder, &env, args, budget).await
    }

    /// Composes tools, command line and environment and writes a start's private files. Failure
    /// removes a start's folders.
    pub(crate) async fn prepare(
        &self,
        request: &Launch<'_>,
        kind: RunKind,
    ) -> Result<PreparedRun, ErrorBody> {
        let prepared = self.compose(request, kind, new_credential).await;
        if kind == RunKind::Start && prepared.is_err() {
            self.remove_folders(request.id);
        }
        prepared
    }

    async fn compose(
        &self,
        request: &Launch<'_>,
        kind: RunKind,
        run_credential: impl FnOnce() -> String,
    ) -> Result<PreparedRun, ErrorBody> {
        let home = &self.home;
        let inherited = request.inherited.clone();
        let (mut env, built) =
            environment::build(inherited, request.cwd, home, request.id, &self.own);
        let mut notes = request.notes.clone();
        notes.extend(built);
        notes.extend(facade_kernel::environment::entry_changes(
            &mut env,
            &request.inherited,
            &request.entry_variables,
        ));
        let Some(cli) = request.built_in else {
            let launch = StartCommand {
                program: request.program.unwrap_or(request.plain_program).to_owned(),
                args: request.words.to_vec(),
                folder: request.cwd.to_owned(),
            };
            let launch = started_directly(None, launch, &env).await;
            return Ok(PreparedRun {
                launch_command: shown_command(&launch, &env, None),
                launch,
                env,
                captures: false,
                tools: ToolsGiven::NotInjected,
                tools_config: None,
                files: RunFiles::default(),
                project_entry: None,
                withdrawal: Withdrawal::default(),
                session_entry: None,
                kind,
                credential_digest: None,
            });
        };
        let mut files = RunFiles::new(&self.folders, request.id);
        let facade = self.held.facade_launcher();
        let session_file = folder::session_file(files.path());
        let captures = request.session.is_some() || cli_session::captures_on_start(cli);
        let credential = run_credential();
        let mcp = self.held.facade_mcp();
        let run = Run {
            cli,
            words: request.words,
            resume: request.session,
            origin: request.origin,
            unattended: request.unattended,
            yolo: request.yolo,
            cwd: Path::new(request.cwd),
            folder: files.path(),
            env: &env,
            facade: &facade.to_string_lossy(),
            home: &home.to_string_lossy(),
            session_file: captures.then_some(&*session_file),
            relay: Some(Relay {
                program: &mcp.to_string_lossy(),
                credential: &credential,
                agent: request.id,
                home: &home.to_string_lossy(),
                instructions: &request.instructions,
            }),
        };
        let composed = launch::plan(&run, || mcp.is_file())?;
        notes.extend_from_slice(&composed.notes);
        let mut contents = composed.files;
        notes.extend(environment::apply(
            &mut env,
            composed.env,
            files.path(),
            &mut contents,
        ));
        if let GivenTools::NotGiven(why) = &composed.tools {
            let why = redacted(why, &credential);
            notes.push(format!(
                "Could not configure Facade Framework tools for this run: {why}."
            ));
        }
        let mut launch = StartCommand::from_words(composed.command, request.cwd.to_owned());
        if let Some(program) = request.program {
            launch.program = program.to_owned();
        }
        let launch = started_directly(Some(cli), launch, &env).await;
        launch::check(cli, &launch, &env, composed.scoped_effort, request.origin)?;
        // A chosen saved session belongs to this run until the CLI reports a change, as does the
        // new session Facade picked for a CLI that takes one.
        let session = match request.session {
            Some(session) => Some(Some(session)),
            None => (composed.captures).then_some(composed.new_session.as_deref()),
        };
        if session.is_some() {
            notes.push(format!("Wrote {} in this run's private folder to track the CLI session. Facade Framework removes it when the agent resumes or is removed.", cli_session::SESSION_FILE));
        }
        notes.push(format!("Wrote {} in this run's private folder to record the launch notes. Facade Framework removes it when the agent resumes or is removed.", folder::LAUNCH_NOTES));
        contents.push((
            folder::LAUNCH_NOTES.into(),
            serde_json::to_string(&notes).expect("launch notes are strings"),
        ));
        files.fill(session, contents);
        if kind == RunKind::Start {
            let created = files.clone();
            file_work(move || created.create()).await?;
        }
        let launch_command = shown_command(&launch, &env, Some(&credential));
        for note in &composed.warnings {
            facade_base::log::write("daemon", "warn", &format!("#{}: {note}", request.id));
        }
        let mut tools_config = None;
        let tools = match composed.tools {
            GivenTools::Injected { config, .. } => {
                tools_config = config;
                ToolsGiven::Injected
            }
            GivenTools::NotInjected => ToolsGiven::NotInjected,
            GivenTools::NotGiven(why) => {
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "#{}'s CLI was not given Facade's tools: {}",
                        request.id,
                        redacted(&why, &credential)
                    ),
                );
                ToolsGiven::NotGiven
            }
        };
        let credential_digest =
            (composed.uses_run_credential).then(|| credential_digest(&credential));
        let project_entry = composed.entries.tools;
        let withdrawal = (project_entry.as_ref())
            .map(Withdrawal::of)
            .unwrap_or_default();
        Ok(PreparedRun {
            launch,
            launch_command,
            env,
            captures: composed.captures,
            tools,
            tools_config,
            files,
            project_entry,
            withdrawal,
            session_entry: composed.entries.session,
            kind,
            credential_digest,
        })
    }

    /// Retires earlier run folders before writing a resume's files. Blocking; takes no lock.
    pub(crate) fn replace_folders(
        &self,
        id: &str,
        prepared: &PreparedRun,
    ) -> Result<(), ErrorBody> {
        folder::remove(&self.folders, id).map_err(ErrorBody::internal)?;
        prepared.files.create().map_err(ErrorBody::internal)
    }

    /// Restores a running agent's use of what an earlier version placed in its project, after
    /// daemon recovery: the CLI's driver tells by the run's folder. A run whose CLI shares a
    /// project entry keeps using the one its folder holds.
    pub(crate) fn recover_project_files(&self, id: &str, rule: Option<&str>, cwd: &Path) {
        let Some(cli) = catalog::cli(rule) else {
            return;
        };
        let run = folder::find(&self.folders, id);
        let recovered = self.recovered(cli, run.as_deref());
        if recovered.uses_legacy_project {
            self.placed.used(id, cli, cwd);
        }
        let ProjectEntries { tools, session } = recovered.entries;
        for entry in tools.into_iter().chain(session) {
            self.entries.recovered(id, cwd, &entry);
        }
    }

    /// Returns the project entries a recovered run of `cli` uses and whether it relies on files an
    /// earlier version placed in the project. `run` is the run folder, or `None` if none is
    /// available. The entries name the preparation's Facade home.
    fn recovered(&self, cli: &Cli, run: Option<&Path>) -> RecoveredProject {
        let program = self.held.facade_mcp();
        let facade = self.held.facade_launcher();
        let host = HookHost {
            facade: &facade.to_string_lossy(),
            home: Some(&self.home.to_string_lossy()),
        };
        project::recover(cli, run, &program.to_string_lossy(), host)
    }

    /// Has run `id` in `cwd` use its project entry, adding it where it is missing. A refusal goes
    /// to the launch notes and daemon log: an MCP entry leaves the run without tools, while a
    /// session hook leaves it without session-change tracking. Returns whether it has the entry.
    /// Blocking.
    pub(crate) fn hold_entry(&self, id: &str, cwd: &Path, entry: &ProjectEntry) -> bool {
        let result = self.entries.hold(id, cwd, entry);
        if entry.is_session_hook() {
            if let Err(why) = &result {
                facade_base::log::write("daemon", "warn", &format!("#{id}: {why}"));
            }
            if let Some(run) = folder::find(&self.folders, id)
                && let Err(error) = folder::note_session_entry(&run, &result)
            {
                facade_base::log::write("daemon", "warn", &format!("#{id}: {error}"));
            }
            return result.is_ok();
        }
        let Err(why) = result else {
            return true;
        };
        facade_base::log::write("daemon", "warn", &format!("#{id}: {why}"));
        if let Some(run) = folder::find(&self.folders, id)
            && let Err(error) = folder::note_entry_refused(&run, &why)
        {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("#{id}: could not note the refused entry: {error}"),
            );
        }
        false
    }

    /// Ends a run's use of what an earlier version placed and of the project entry, and removes
    /// either where no run uses it and it remains ours. Blocking file work holds only the lock of
    /// the one it changes.
    pub(crate) fn release_project_files(&self, id: &str) {
        self.placed.released(id);
        self.entries.released(id);
    }

    /// Retires files the CLI needed while running, while keeping its session report.
    pub(crate) fn retire_run_files(&self, id: &str) {
        if let Some(run) = folder::find(&self.folders, id) {
            folder::retire_run_files(&run);
        }
    }

    /// Removes an agent's private folders, logging a failure. Blocking; takes no lock.
    pub(crate) fn remove_folders(&self, id: &str) {
        if let Err(error) = folder::remove(&self.folders, id) {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("could not delete the run folders of {id}: {error}"),
            );
        }
    }

    /// Deletes unrecorded run folders after recovery. Blocking file work.
    pub(crate) fn delete_folders_without_records(&self, kept: &HashSet<String>) {
        if let Err(error) = folder::discard_unrecorded(&self.folders, kept) {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("could not delete run folders without records: {error:#}"),
            );
        }
    }

    /// Cleans up project files, including those left by earlier versions, when no recovered run
    /// uses them. This call blocks and holds the corresponding lock while updating each group of
    /// files.
    pub(crate) fn release_unused_project_files(&self) {
        let catalog = catalog::catalog();
        self.placed.unused(catalog);
        self.entries.unused(|| {
            let shared = (catalog.clis().iter()).map(|cli| self.recovered(cli, None).entries);
            shared
                .flat_map(|ProjectEntries { tools, session }| tools.into_iter().chain(session))
                .collect()
        });
    }

    pub(super) fn project_restore_warnings(&self) -> Vec<String> {
        self.entries.warnings()
    }

    /// Returns the current run's session report path even if the report is absent.
    pub(super) fn session_report_path(&self, id: &str) -> Option<PathBuf> {
        let folder = folder::find(&self.folders, id)?;
        Some(folder::session_file(&folder))
    }

    /// Reads the current run's reported session once, logging an unreadable file once per read.
    pub(crate) async fn read_session(&self, id: &str) -> Option<Option<String>> {
        let folder = folder::find(&self.folders, id)?;
        session::read(id, folder::session_file(&folder), &mut false).await
    }

    /// A nonempty, valid report reads as no session only until the CLI saves its session.
    pub(crate) async fn has_unsaved_session(&self, id: &str) -> bool {
        let Some(folder) = folder::find(&self.folders, id) else {
            return false;
        };
        let file = folder::session_file(&folder);
        tokio::task::spawn_blocking(move || {
            std::fs::metadata(&file).is_ok_and(|metadata| metadata.len() > 0)
                && cli_session::read_session_file(crate::catalog::catalog(), &file)
                    == cli_session::SessionFile::NoSession
        })
        .await
        .unwrap_or(false)
    }

    /// Configuration notes recorded in the current run's private folder.
    pub(crate) async fn launch_notes(&self, id: &str) -> Vec<String> {
        let (runs, id) = (self.folders.clone(), id.to_owned());
        tokio::task::spawn_blocking(move || {
            let run = folder::find(&runs, &id)?;
            Some(folder::launch_notes(&run))
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    /// Whether exactly one run folder holds a session report file. Blocking; takes no lock.
    pub(crate) fn captures(&self, id: &str) -> bool {
        folder::find(&self.folders, id).is_some_and(|at| folder::session_file(&at).exists())
    }
}

/// The command of `launch` as people see it, its program found in `env`.
pub(super) fn shown_command(
    launch: &StartCommand<String>,
    env: &BTreeMap<String, String>,
    credential: Option<&str>,
) -> Option<String> {
    let folder = Path::new(&launch.folder);
    let command = display_command(&launch.program, &launch.args, env, folder)?;
    Some(facade_kernel::launch::shown_command(command, credential))
}

fn new_credential() -> String {
    use facade_base::random_u64;

    format!(
        "{:016x}{:016x}{:016x}{:016x}",
        random_u64(),
        random_u64(),
        random_u64(),
        random_u64()
    )
}

async fn file_work<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ErrorBody> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ErrorBody::internal)?
        .map_err(ErrorBody::internal)
}

/// Starts a wrapper's program directly where possible, such as npm's shim of a Node script
/// (`facade_kernel::catalog::direct_command`), found on the run's `PATH` from the launch folder.
async fn started_directly(
    cli: Option<&'static Cli>,
    mut launch: StartCommand<String>,
    env: &BTreeMap<String, String>,
) -> StartCommand<String> {
    let program = launch.program.clone();
    let env = env.clone();
    let cwd = PathBuf::from(&launch.folder);
    let direct = tokio::task::spawn_blocking(move || {
        let path = env_var(&env, "PATH");
        let file = facade_base::programs::on_path(&program, path, &cwd)?;
        let direct = facade_kernel::catalog::direct_command(cli, &file, &env, &cwd);
        (direct != [file.to_string_lossy()]).then_some(direct)
    })
    .await
    .ok()
    .flatten();
    if let Some(direct) = direct {
        let mut words = direct.into_iter();
        launch.program = words.next().expect("a direct command has a program");
        launch.args.splice(..0, words);
    }
    launch
}

/// Checks that `program`, which `entry` starts in `folder` with `env` and `args`, is a version its
/// rule supports, before any run is created. One that does not say within two seconds, or `budget`
/// where that is less, may start.
async fn check_version(
    entry: &Entry,
    program: &str,
    folder: &str,
    env: &BTreeMap<String, String>,
    args: &[String],
    budget: Option<Duration>,
) -> Result<(), ErrorBody> {
    let words = blocking_in_place(|| {
        entry.launch_version_probe(Path::new(program), Path::new(folder), env, args)
    })?;
    let Some(words) = words else {
        return Ok(());
    };
    let Some((runner, args)) = words.split_first() else {
        return Ok(());
    };
    let mut env = env.clone();
    clean_inherited(&mut env);
    let mut command = tokio::process::Command::from(facade_base::programs::command(runner));
    command.args(args).current_dir(folder).env_clear().envs(env);
    const LIMIT: Duration = Duration::from_secs(2);
    const MAX_VERSION_BYTES: u64 = 4096;
    let limit = budget.map_or(LIMIT, |budget| budget.min(LIMIT));
    facade_base::perf_count!("spawn.version", 1);
    let answer = facade_base::programs::output_within(command, limit, MAX_VERSION_BYTES).await;
    if let Ok(Some((status, output))) = answer
        && status.success()
        && let Ok(output) = String::from_utf8(output)
    {
        entry.check_launch_version(&output)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entries that the runs of `cli` in one project share.
    fn entries(cli: &str) -> ProjectEntries {
        let host = HookHost {
            facade: "facade",
            home: Some("/home/.facade"),
        };
        project::recover(known(cli), None, "facade-mcp", host).entries
    }

    fn known(cli: &str) -> &'static Cli {
        catalog::cli(Some(cli)).unwrap()
    }

    /// Preparation for the Facade home `home`, whose programs are in place.
    fn preparation(home: &Path) -> Preparation {
        let bin = home.join("framework/bin");
        let build = bin.join("test");
        std::fs::create_dir_all(&build).unwrap();
        for program in facade_base::programs::PROGRAMS {
            std::fs::write(bin.join(program), "program").unwrap();
            std::fs::write(build.join(program), "program").unwrap();
        }
        let facade = build.join(facade_base::programs::PROGRAMS[0]);
        let held = Held::open(&facade, "test").unwrap();
        Preparation::new(home.to_path_buf(), Arc::new(held))
    }

    /// START-57, START-67: a run belongs to the home its preparation was given, whatever this
    /// process's own is. Its `FACADE_HOME`, its tools and its hook name that home. A launch from
    /// inside the run finds there what the run replaced, and gets the daemon's own values as they
    /// were copied.
    #[tokio::test]
    async fn a_run_and_a_launch_from_inside_it_use_the_given_home() {
        let home = facade_base::test_support::TestFolder::new("preparation-given-home");
        assert_ne!(facade_base::paths::facade_home().unwrap(), *home);
        let mut preparation = preparation(&home);
        preparation.own = BTreeMap::from([("QA_PROFILE".into(), "the daemon's".into())]);
        let key = "OPENCODE_CONFIG_CONTENT";
        let theirs = r#"{ "mcp": { "facade": { "command": ["mine"] } } }"#;
        let inherited = [(key, theirs), ("QA_PROFILE", "the entry's")];
        let named = home.to_str().unwrap();
        let opencode = known("opencode");
        let request = Launch {
            id: "a1",
            built_in: Some(opencode),
            words: &[],
            program: None,
            plain_program: "opencode",
            inherited: inherited
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .into(),
            entry_variables: vec!["QA_PROFILE".into()],
            cwd: named,
            origin: launch::LaunchOrigin::Person,
            unattended: false,
            yolo: false,
            session: None,
            notes: Vec::new(),
            instructions: String::new(),
            cols: 80,
            rows: 24,
            colors: None,
            slot: Box::new(()),
        };
        let run = preparation.prepare(&request, RunKind::Start).await.unwrap();
        assert_eq!(run.env["FACADE_HOME"], named);
        let config: serde_json::Value = serde_json::from_str(&run.env[key]).unwrap();
        let tools = &config["mcp"]["facade"]["environment"];
        assert_eq!(tools["FACADE_HOME"], named);
        let child = preparation
            .creator_environment(Some(run.env), Some(opencode))
            .unwrap();
        assert_eq!(child[key], theirs);
        assert_eq!(child["QA_PROFILE"], "the daemon's");

        let request = Launch {
            built_in: Some(known("claude")),
            plain_program: "claude",
            inherited: BTreeMap::from([("CLAUDE_CONFIG_DIR".into(), named.into())]),
            entry_variables: Vec::new(),
            ..request
        };
        let run = preparation.prepare(&request, RunKind::Start).await.unwrap();
        let args = run.launch.args.iter();
        let settings = args.skip_while(|arg| *arg != "--settings").nth(1);
        let settings: serde_json::Value = serde_json::from_str(settings.unwrap()).unwrap();
        let hook = &settings["hooks"]["SessionStart"][0]["hooks"][0]["command"];
        let hook = facade_kernel::session::shell_words(hook.as_str().unwrap()).unwrap();
        assert_eq!(hook[hook.len() - 2..], ["--home", named]);
    }

    /// The process that tells a CLI's version runs in the given home, not in the one the launch
    /// inherited.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_version_check_runs_in_the_given_home() {
        let home = facade_base::test_support::TestFolder::new("version-given-home");
        let preparation = preparation(&home);
        let program = home.join("opencode");
        let script = "#!/bin/sh\nprintf %s \"$FACADE_HOME\" > told\n";
        // Another process writes it. A child that another test starts could keep a descriptor of
        // this process open for writing, and then the program would not run.
        let written = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "printf %s \"$0\" > \"$1\" && chmod 700 \"$1\"",
                script,
            ])
            .arg(&program)
            .status();
        assert!(written.unwrap().success());
        let settings = facade_base::settings::parse("{}", "facade.json").unwrap();
        let entries = facade_kernel::entries::read(catalog::catalog(), &settings);
        let entry = entries.iter().find(|entry| entry.name == "opencode");
        let (program, folder) = (program.to_str().unwrap(), home.to_str().unwrap());
        let inherited = [
            ("PATH", "/usr/bin:/bin"),
            ("FACADE_HOME", "/elsewhere/.facade"),
        ];
        let inherited = inherited.map(|(name, value)| (name.to_owned(), value.to_owned()));
        let told = || std::fs::read_to_string(home.join("told")).unwrap_or_default();
        // A busy machine may not have run it within the check's two seconds.
        for _ in 0..5 {
            let checked = preparation
                .check_version(
                    entry.unwrap(),
                    program,
                    folder,
                    &inherited.clone().into(),
                    &[],
                    None,
                )
                .await;
            assert!(checked.is_ok(), "{checked:?}");
            if !told().is_empty() {
                break;
            }
        }
        assert_eq!(told(), folder);
    }

    /// START-19, LIFE-48: the actual hook outcome says only what happened to session tracking.
    /// MCP remains held on conflict, I/O failure or a linked hook file or parent.
    #[test]
    fn session_hook_notes_describe_the_outcome_without_disabling_mcp() {
        #[cfg(not(unix))]
        let cases = ["success", "conflict", "io"];
        #[cfg(unix)]
        let cases = ["success", "conflict", "io", "linked-file", "linked-parent"];
        for case in cases {
            let home = facade_base::test_support::TestFolder::new(&format!("hook-note-{case}"));
            let preparation = preparation(&home);
            let run = home.join("framework/runs/a1/run");
            std::fs::create_dir_all(&run).unwrap();
            std::fs::write(run.join(folder::LAUNCH_NOTES), "[]").unwrap();
            let cwd = home.join("project");
            std::fs::create_dir(&cwd).unwrap();
            let cwd = facade_base::files::real_path(&cwd).unwrap();
            let entries = entries("grok");
            let (mcp, hook) = (entries.tools.unwrap(), entries.session.unwrap());
            assert!(preparation.hold_entry("a1", &cwd, &mcp));
            let mcp_bytes = std::fs::read(cwd.join(&mcp.file)).unwrap();
            let file = cwd.join(&hook.file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let why = match case {
                "success" => None,
                "conflict" => {
                    std::fs::write(&file, "{\"note\":\"mine\"}").unwrap();
                    Some(format!(
                        "The existing file at {} does not match the required session hook configuration. The file was left unchanged.",
                        file.display()
                    ))
                }
                "io" => {
                    std::fs::create_dir(&file).unwrap();
                    let error = std::fs::read(&file).unwrap_err();
                    Some(format!("Could not read {}: {error}", file.display()))
                }
                #[cfg(unix)]
                "linked-file" | "linked-parent" => {
                    let link = if case == "linked-file" {
                        file.as_path()
                    } else {
                        let parent = file.parent().unwrap();
                        std::fs::remove_dir(parent).unwrap();
                        parent
                    };
                    std::os::unix::fs::symlink(home.join("their-hook"), link).unwrap();
                    Some(format!(
                        "The path {} contains a symbolic link. The link was left unchanged.",
                        link.display()
                    ))
                }
                _ => unreachable!(),
            };
            assert_eq!(preparation.hold_entry("a1", &cwd, &hook), why.is_none());
            let expected = why.map_or_else(
                || "Added a SessionStart hook to track the CLI session.".to_string(),
                |why| {
                    format!(
                        "Facade Framework will not track CLI session changes for this run: {why}"
                    )
                },
            );
            assert_eq!(folder::launch_notes(&run), [expected], "{case}");
            assert_eq!(std::fs::read(cwd.join(&mcp.file)).unwrap(), mcp_bytes);
            assert!(!run.join("entry-refused").exists());
            match case {
                "success" => assert!(hook.is_in(&std::fs::read(file).unwrap())),
                "conflict" => assert_eq!(
                    std::fs::read_to_string(file).unwrap(),
                    "{\"note\":\"mine\"}"
                ),
                "io" => assert!(file.is_dir()),
                #[cfg(unix)]
                "linked-file" => assert!(std::fs::symlink_metadata(file).unwrap().is_symlink()),
                #[cfg(unix)]
                "linked-parent" => assert!(
                    std::fs::symlink_metadata(file.parent().unwrap())
                        .unwrap()
                        .is_symlink()
                ),
                _ => unreachable!(),
            }
        }
    }

    /// SEC-42, START-39: a person's own Kiro agent stays in place and the refusal is recorded.
    #[test]
    fn a_person_s_kiro_agent_file_is_refused_with_a_launch_note() {
        let home = facade_base::test_support::TestFolder::new("preparation-kiro-entry");
        let preparation = preparation(&home);
        let run = home.join("framework/runs/a1/run");
        std::fs::create_dir_all(&run).unwrap();
        let cwd = home.join("project");
        let entry = entries("kiro-cli").tools.unwrap();
        let file = cwd.join(&entry.file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let theirs = "{ \"name\": \"facade\", \"prompt\": \"Check the build\" }\n";
        std::fs::write(&file, theirs).unwrap();
        assert!(!preparation.hold_entry("a1", &cwd, &entry));
        let notes = folder::launch_notes(&run).join("\n");
        assert!(
            notes.contains("Could not configure Facade Framework tools for this run"),
            "{notes}"
        );
        assert!(
            notes.contains("facade.json is an existing Kiro agent profile that does not match this Facade Framework installation"),
            "{notes}"
        );
        assert_eq!(std::fs::read_to_string(file).unwrap(), theirs);
    }

    /// START-39, STORE-16. At startup, the daemon uses each CLI's driver to identify and take out
    /// Facade's entry from changed project files while preserving the person's settings.
    #[test]
    fn store_16_a_starting_daemon_takes_every_cli_s_entry_out_of_a_changed_file() {
        use facade_kernel::project::EntryFormat;

        let home = facade_base::test_support::TestFolder::new("preparation-unused-entries");
        let before = preparation(&home);
        let mut merged = Vec::new();
        for cli in catalog::catalog().clis() {
            let Some(entry) = before.recovered(cli, None).entries.tools else {
                continue;
            };
            let cwd = home.join(cli.name());
            std::fs::create_dir(&cwd).unwrap();
            assert!(before.hold_entry("a1", &cwd, &entry), "{}", cli.name());
            let file = cwd.join(&entry.file);
            let text = std::fs::read_to_string(&file).unwrap();
            let saved = match entry.format() {
                EntryFormat::Json => text.replacen('{', "{ \"mine\": 1,", 1),
                EntryFormat::Toml => format!("{text}\n[mine]\nkey = 1\n"),
                EntryFormat::Whole => continue,
            };
            std::fs::write(&file, saved).unwrap();
            merged.push((entry, file));
        }
        assert!(!merged.is_empty());
        Preparation::new(home.to_path_buf(), before.held.clone()).release_unused_project_files();
        for (entry, file) in merged {
            let left = std::fs::read_to_string(&file).unwrap();
            assert!(!entry.is_in(left.as_bytes()), "{}: {left}", file.display());
            assert!(left.contains("mine"), "{}: {left}", file.display());
        }
    }

    /// START-21, SEC-23: the known credential is in Muse's actual `-c` argument. The Windows
    /// refusal carries none of it in the caller error, launch notes, or the daemon's stderr.
    #[cfg(windows)]
    #[tokio::test]
    async fn muse_batch_refusal_keeps_the_run_credential_out_of_diagnostics() {
        const CREDENTIAL: &str = "abcdef0112345678abcdef0112345678abcdef0112345678abcdef0112345678";
        const CHILD_HOME: &str = "FACADE_TEST_MUSE_REFUSAL_HOME";
        let Some(home) = std::env::var_os(CHILD_HOME).map(PathBuf::from) else {
            let home = facade_base::test_support::TestFolder::new("preparation-muse-refusal");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["runtime::runs::preparation::tests::muse_batch_refusal_keeps_the_run_credential_out_of_diagnostics", "--exact", "--nocapture"])
                .env(CHILD_HOME, home.as_os_str())
                .env("FACADE_HOME", home.as_os_str())
                .env_remove("FACADE_AGENT")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{stderr}"
            );
            assert!(!stdout.contains(CREDENTIAL) && !stderr.contains(CREDENTIAL));
            return;
        };

        let preparation = preparation(&home);
        let project = home.join("project");
        std::fs::create_dir(&project).unwrap();
        let wrapper = project.join("muse.cmd");
        std::fs::write(&wrapper, "@exit /b 1\r\n").unwrap();
        let cwd = project.to_str().unwrap();
        let muse = catalog::cli(Some("muse")).unwrap();
        let request = Launch {
            id: "a1",
            built_in: Some(muse),
            words: &[],
            program: Some(wrapper.to_str().unwrap()),
            plain_program: "muse",
            inherited: BTreeMap::from([("PATH".into(), cwd.into())]),
            entry_variables: Vec::new(),
            cwd,
            origin: launch::LaunchOrigin::Person,
            unattended: true,
            yolo: false,
            session: None,
            notes: Vec::new(),
            instructions: String::new(),
            cols: 80,
            rows: 24,
            colors: None,
            slot: Box::new(()),
        };
        let Err(error) = preparation
            .compose(&request, RunKind::Start, || CREDENTIAL.into())
            .await
        else {
            panic!("the daemon prepared a start for the batch wrapper");
        };
        let unsupported = facade_base::model::error::Reason::Unsupported;
        assert_eq!(error.data.reason, unsupported);
        assert!(
            error.message.contains("cmd.exe") && error.message.contains("muse-bin-<version>.exe")
        );
        assert!(!error.message.contains(CREDENTIAL));
        assert!(
            folder::find(&home.join("framework/runs"), "a1").is_none(),
            "no launch notes were written"
        );
    }

    /// A version command that takes too long ends with the processes it started, and the start goes
    /// on without its answer.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_version_check_that_takes_too_long_leaves_no_process_running() {
        use std::os::unix::fs::PermissionsExt;
        let folder = facade_base::test_support::TestFolder::new("version-limit");
        let program = folder.join("opencode");
        std::fs::write(&program, "#!/bin/sh\nsleep 60 &\necho $! > child\nwait\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let settings = facade_base::settings::parse("{}", "facade.json").unwrap();
        let entry = facade_kernel::entries::read(catalog::catalog(), &settings)
            .into_iter()
            .find(|entry| entry.name == "opencode")
            .unwrap();
        let env = BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]);
        let (program, path) = (program.to_str().unwrap(), folder.to_str().unwrap());
        let mut child = None;
        // A busy machine may not have started the child by a short limit.
        for limit in [200, 500, 1000, 2000, 2000, 2000].map(Duration::from_millis) {
            let checked = check_version(&entry, program, path, &env, &[], Some(limit)).await;
            assert!(checked.is_ok(), "{checked:?}");
            child = std::fs::read_to_string(folder.join("child"))
                .ok()
                .and_then(|pid| pid.trim().parse::<u32>().ok());
            if child.is_some() {
                break;
            }
        }
        let child = child.expect("the version command started its child");
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while facade_base::unix_process::snapshot(child)
            .unwrap()
            .is_some_and(|found| found.exited != Some(true))
        {
            assert!(std::time::Instant::now() < until, "the child runs on");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// A run whose project entry file is a symbolic link starts without Facade's tools, and its
    /// launch notes say why.
    #[cfg(unix)]
    #[test]
    fn a_linked_entry_file_gives_the_run_no_tools_and_a_launch_note() {
        let home = facade_base::test_support::TestFolder::new("preparation-linked-entry");
        let preparation = preparation(&home);
        let run = home.join("framework/runs/a1/run");
        std::fs::create_dir_all(&run).unwrap();
        let cwd = home.join("project");
        let entry = entries("devin").tools.unwrap();
        let file = cwd.join(&entry.file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(home.join("their-config.json"), &file).unwrap();
        assert!(!preparation.hold_entry("a1", &cwd, &entry));
        let notes = folder::launch_notes(&run);
        assert!(
            notes.iter().any(|note| note
                .starts_with("Could not configure Facade Framework tools for this run: ")
                && note.contains("is a symbolic link")),
            "{notes:?}"
        );
        assert!(std::fs::symlink_metadata(&file).unwrap().is_symlink());
    }
}
