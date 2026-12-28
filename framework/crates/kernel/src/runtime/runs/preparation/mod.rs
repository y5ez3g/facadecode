//! Prepares a run without touching its keeper or actor. Run files, what earlier versions
//! placed in projects and project entries each have one owner here; their locks never nest.

mod entry;
mod environment;
mod folder;
mod placed;
mod program;
mod session;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use facade_base::install::HeldPrograms;
use facade_base::model::agent::LaunchCommand;
use facade_base::model::error::ErrorBody;
use facade_base::programs::display_command;
use facade_kernel::interface::Cli;
use facade_kernel::interface::hooks::HookHost;
use facade_kernel::interface::launch::{self, GivenTools, Run, redacted};
use facade_kernel::interface::mcp::Relay;
use facade_kernel::interface::tools::{
    self, ProjectEntries, ProjectEntry, RecoveredProject, Withdrawal,
};

use super::{PreparedRun, ToolsGiven, credential_digest};
use crate::runtime::catalog;
use crate::runtime::runs::RunRequest;

pub(super) use folder::RunFiles;
pub use program::{ProgramRequest, ResolvedProgram};
pub(crate) use session::{FirstRead, Follower, SessionReport};

/// Owns preparation's folders and the uses of project files. Its locks are leaves.
pub(crate) struct Preparation {
    /// The Facade home every run belongs to, as written.
    home: PathBuf,
    /// The daemon's own environment, copied as this was created.
    own: BTreeMap<String, String>,
    folders: PathBuf,
    held: Arc<HeldPrograms>,
    placed: placed::Placed,
    entries: entry::Entries,
}

impl Preparation {
    /// Creates preparation for the runs of the Facade home `home`, with held programs, and copies
    /// this process's environment.
    pub(crate) fn new(home: PathBuf, held: Arc<HeldPrograms>) -> Preparation {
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
    pub(crate) fn restore_environment(&self, env: &mut BTreeMap<String, String>) {
        environment::restore_launch_environment(env, &self.folders, &self.own);
    }

    /// The environment that a launch by an agent starts with, `read` from the process of its CLI
    /// (START-41, START-57). Blocking.
    pub(crate) fn creator_environment(
        &self,
        read: BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        environment::creator_environment(read, &self.folders, &self.own)
    }

    /// Resolves `request` through [`ProgramRequest::resolve`]. This call blocks.
    pub(crate) fn resolve(
        &self,
        request: ProgramRequest<'_>,
        command: Vec<String>,
        left: Option<Duration>,
    ) -> Result<ResolvedProgram, ErrorBody> {
        request.resolve(command, &self.home, left)
    }

    /// Which session the resume `request` of agent `id` continues, of the one that the agent's
    /// record holds (LIFE-24, START-51). `last_command` started the agent's last run. Blocking.
    pub(crate) fn session_to_resume<'a>(
        &self,
        id: &str,
        request: &RunRequest<'a>,
        last_command: Option<&str>,
    ) -> Result<Option<&'a str>, ErrorBody> {
        let report = self.session_report_path(id);
        session::to_resume(request, last_command, report.as_deref())
    }

    /// Composes a run of agent `id`: its tools, command line, environment and files. Writes
    /// nothing. Blocking.
    pub(crate) fn prepare(
        &self,
        id: &str,
        request: &RunRequest<'_>,
    ) -> Result<PreparedRun, ErrorBody> {
        self.compose(id, request, new_credential)
    }

    fn compose(
        &self,
        id: &str,
        request: &RunRequest<'_>,
        run_credential: impl FnOnce() -> String,
    ) -> Result<PreparedRun, ErrorBody> {
        let home = &self.home;
        let found = &request.program;
        let inherited = found.env.clone();
        let mut env = environment::build(inherited, &found.folder, home, id, &self.own);
        let changed: Vec<_> = (found.entry.env.iter())
            .map(|(name, _)| name.clone())
            .collect();
        facade_kernel::interface::environment::entry_changes(&mut env, &found.env, &changed);
        let Some(cli) = found.cli() else {
            let launch = found.started_with(found.words.clone());
            return Ok(PreparedRun {
                launch_command: shown_command(&launch, &env, None),
                launch,
                env,
                captures: false,
                tools: ToolsGiven::NotInjected,
                files: RunFiles::default(),
                project_entry: None,
                withdrawal: Withdrawal::default(),
                session_entry: None,
                credential_digest: None,
            });
        };
        let mut files = RunFiles::new(&self.folders, id);
        let facade = self.held.facade_launcher();
        let session_file = folder::session_file(files.path());
        let captures = request.session.is_some() || cli.profile().session.resume.is_some();
        let credential = run_credential();
        let mcp = self.held.facade_mcp();
        let run = Run {
            cli,
            program: &found.command,
            words: &found.words,
            resume: request.session,
            unattended: request.unattended,
            yolo: request.yolo,
            cwd: Path::new(&found.folder),
            folder: files.path(),
            env: &env,
            facade: &facade.to_string_lossy(),
            home: &home.to_string_lossy(),
            session_file: captures.then_some(&*session_file),
            relay: Some(Relay {
                program: &mcp.to_string_lossy(),
                credential: &credential,
                agent: id,
                home: &home.to_string_lossy(),
                instructions: &request.instructions,
            }),
        };
        let composed = launch::plan(&run, || mcp.is_file())?;
        facade_kernel::interface::environment::apply(&mut env, composed.env);
        let launch = LaunchCommand::from_words(composed.command, found.folder.clone());
        // A chosen saved session belongs to this run until the CLI reports a change, as does the
        // new session Facade picked for a CLI that takes one.
        let session = match request.session {
            Some(session) => Some(Some(session)),
            None => (composed.captures).then_some(composed.new_session.as_deref()),
        };
        for warning in &composed.warnings {
            facade_base::log::write("daemon", "warn", &format!("#{id}: {warning}"));
        }
        let mut notes = [request.notes.as_slice(), &composed.warnings].concat();
        let tools = match composed.tools {
            GivenTools::Injected => ToolsGiven::Injected,
            GivenTools::NotInjected => ToolsGiven::NotInjected,
            GivenTools::NotGiven(why) => {
                let why = redacted(&why, &credential);
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!("#{id}'s CLI was not given Facade's tools: {why}"),
                );
                notes.push(folder::without_tools(&why));
                ToolsGiven::NotGiven
            }
        };
        let mut contents = composed.files;
        contents.push((
            folder::LAUNCH_NOTES.into(),
            serde_json::to_string(&notes).expect("launch notes are strings"),
        ));
        files.fill(session, contents);
        let launch_command = shown_command(&launch, &env, Some(&credential));
        let credential_digest =
            (tools == ToolsGiven::Injected).then(|| credential_digest(&credential));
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
            files,
            project_entry,
            withdrawal,
            session_entry: composed.entries.session,
            credential_digest,
        })
    }

    /// Retires the folders of the agent's earlier runs, which a new agent has none of, before it
    /// writes this run's. Blocking; takes no lock.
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
        let Some(cli) = catalog::cli_if_valid(rule) else {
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
        tools::recover(cli, run, &program.to_string_lossy(), host)
    }

    /// Has run `id` in `cwd` use its project entry, adding it where it is missing. A refusal goes
    /// to the launch notes and daemon log: an MCP entry leaves the run without tools, while a
    /// session hook leaves it without session-change tracking. Returns whether it has the entry.
    /// Blocking.
    pub(crate) fn hold_entry(&self, id: &str, cwd: &Path, entry: &ProjectEntry) -> bool {
        let Err(why) = self.entries.hold(id, cwd, entry) else {
            return true;
        };
        facade_base::log::write("daemon", "warn", &format!("#{id}: {why}"));
        let note = if entry.is_session_hook() {
            format!("Facade Framework will not track CLI session changes for this run: {why}")
        } else {
            folder::without_tools(&why)
        };
        if let Some(run) = folder::find(&self.folders, id)
            && let Err(error) = folder::add_note(&run.join(folder::LAUNCH_NOTES), note)
        {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("#{id}: could not add a launch note: {error}"),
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

    /// Deletes the files of the agent's ended run, or of its resume that did not start, but for its
    /// session and launch notes (START-56), and what an earlier version placed in the project for
    /// that run alone (START-55). Blocking; takes no lock.
    pub(crate) fn retire_run_files(&self, id: &str) {
        if let Some(run) = folder::find(&self.folders, id) {
            folder::retire(&run);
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

    /// Reads the current run's session file once. Returns the reported session ID or `None` if the
    /// report indicates that there is no saved session. Returns `recorded` if the file is missing
    /// or unreadable and logs a warning if it is unreadable.
    pub(crate) async fn current_session(
        &self,
        id: &str,
        recorded: Option<String>,
    ) -> Option<String> {
        let Some(folder) = folder::find(&self.folders, id) else {
            return recorded;
        };
        session::read(id, folder::session_file(&folder), &mut false)
            .await
            .unwrap_or(recorded)
    }

    /// Returns the launch notes from the current run's private folder.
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
    launch: &LaunchCommand,
    env: &BTreeMap<String, String>,
    credential: Option<&str>,
) -> Option<String> {
    let folder = Path::new(&launch.folder);
    let command = display_command(&launch.program, &launch.args, env, folder)?;
    Some(facade_kernel::interface::launch::shown_command(
        command, credential,
    ))
}

fn new_credential() -> String {
    use facade_base::system::random_u64;

    format!(
        "{:016x}{:016x}{:016x}{:016x}",
        random_u64(),
        random_u64(),
        random_u64(),
        random_u64()
    )
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::Catalog;
    use facade_kernel::interface::hooks::save_session;
    use facade_kernel::interface::session::{self as cli_session, Reported, SessionChange};

    use super::*;

    /// The entries that the runs of `cli` in one project share.
    fn entries(cli: &str) -> ProjectEntries {
        let host = HookHost {
            facade: "facade",
            home: Some("/home/.facade"),
        };
        tools::recover(known(cli), None, "facade-mcp", host).entries
    }

    fn known(cli: &str) -> &'static Cli {
        catalog::cli_if_valid(Some(cli)).unwrap()
    }

    /// Preparation for the Facade home `home`, whose programs are in place.
    fn preparation(home: &Path) -> Preparation {
        let bin = home.join("framework/bin");
        let build = bin.join("test");
        std::fs::create_dir_all(&build).unwrap();
        for program in facade_base::test_support::PROGRAMS {
            std::fs::write(bin.join(program), "program").unwrap();
            std::fs::write(build.join(program), "program").unwrap();
        }
        let facade = build.join(facade_base::test_support::PROGRAMS[0]);
        let held = facade_base::test_support::hold_programs(&facade, "test").unwrap();
        Preparation::new(home.to_path_buf(), Arc::new(held))
    }

    /// A program that a `PATH` with `folder` finds as `name`.
    fn program(folder: &Path, name: &str) {
        let file = folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&file, "program").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// What a launch in `folder` runs of the entry `name` in `clis`, with `env`.
    fn resolved(clis: &str, name: &str, folder: &Path, env: &[(&str, &str)]) -> ResolvedProgram {
        resolved_in(catalog::catalog(), clis, name, folder, env)
    }

    /// Like `resolved`, but looks up the CLI in the supplied `catalog`.
    fn resolved_in(
        catalog: &'static Catalog,
        clis: &str,
        name: &str,
        folder: &Path,
        env: &[(&str, &str)],
    ) -> ResolvedProgram {
        resolving(catalog, clis, name, folder, env, |request| {
            let command = request.command().unwrap();
            request.resolve(command, folder, None).unwrap()
        })
    }

    /// Calls `resolve` with a request to launch the `clis` entry named `name` in `folder` with the
    /// environment `env`.
    fn resolving<T>(
        catalog: &'static Catalog,
        clis: &str,
        name: &str,
        folder: &Path,
        env: &[(&str, &str)],
        resolve: impl FnOnce(ProgramRequest<'_>) -> T,
    ) -> T {
        let settings = format!(r#"{{"clis":{clis}}}"#);
        let settings = facade_base::settings::parse(&settings, "facade.json").unwrap();
        let entries = facade_kernel::interface::entries::read(catalog, &settings);
        let env = env.iter().map(|(name, value)| (*name, *value));
        resolve(ProgramRequest {
            entry: entries.iter().find(|entry| entry.name == name).unwrap(),
            options: Default::default(),
            env: &env
                .map(|(name, value)| (name.into(), value.into()))
                .collect(),
            from_login_shell: false,
            folder: folder.to_str().unwrap(),
        })
    }

    /// Builds a request to launch `found` on behalf of a person.
    fn request(found: ResolvedProgram) -> RunRequest<'static> {
        RunRequest {
            program: found,
            unattended: false,
            yolo: false,
            session: None,
            notes: Vec::new(),
            instructions: String::new(),
        }
    }

    /// START-57, START-67: a run belongs to the home its preparation was given, whatever this
    /// process's own is. Its `FACADE_HOME`, its tools and its hook name that home. A launch from
    /// inside the run finds there what the run replaced, and gets the daemon's own values as they
    /// were copied.
    #[test]
    fn a_run_and_a_launch_from_inside_it_use_the_given_home() {
        let home = facade_base::test_support::TestFolder::new("preparation-given-home");
        assert_ne!(facade_base::paths::facade_home().unwrap(), *home);
        let mut preparation = preparation(&home);
        preparation.own = BTreeMap::from([("QA_PROFILE".into(), "the daemon's".into())]);
        let key = "OPENCODE_CONFIG_CONTENT";
        let theirs = r#"{ "mcp": { "facade": { "command": ["mine"] } } }"#;
        program(&home, "opencode");
        let named = home.to_str().unwrap();
        let clis = r#"{"opencode":{"env":{"QA_PROFILE":"the entry's"}}}"#;
        let found = resolved(clis, "opencode", &home, &[("PATH", named), (key, theirs)]);
        assert_eq!(found.env["QA_PROFILE"], "the entry's");
        let run = preparation.prepare("a1", &request(found)).unwrap();
        assert_eq!(run.env["FACADE_HOME"], named);
        let config: serde_json::Value = serde_json::from_str(&run.env[key]).unwrap();
        let tools = &config["mcp"]["facade"]["environment"];
        assert_eq!(tools["FACADE_HOME"], named);
        preparation.replace_folders("a1", &run).unwrap();
        let child = preparation.creator_environment(run.env);
        assert_eq!(child[key], theirs);
        assert_eq!(child["QA_PROFILE"], "the daemon's");

        program(&home, "claude");
        let env = [("PATH", named), ("CLAUDE_CONFIG_DIR", named)];
        let found = resolved("{}", "claude", &home, &env);
        let run = preparation.prepare("a1", &request(found)).unwrap();
        let args = run.launch.args.iter();
        let settings = args.skip_while(|arg| *arg != "--settings").nth(1);
        let settings: serde_json::Value = serde_json::from_str(settings.unwrap()).unwrap();
        let hook = &settings["hooks"]["SessionStart"][0]["hooks"][0]["command"];
        let home = facade_base::programs::shell_word(named);
        assert!(
            (hook.as_str().unwrap()).ends_with(&format!(" --home {home}")),
            "{hook}"
        );
    }

    /// Checks that a child launch undoes the driver's changes before undoing the CLI entry's `env`
    /// changes (START-57). The launch applied `env` first. Undoing the entry's changes first would
    /// pass the entry's OpenCode configuration to the next CLI.
    #[test]
    fn a_launch_from_inside_a_run_gets_no_inline_configuration_of_the_entry_s() {
        let home = facade_base::test_support::TestFolder::new("preparation-entry-configuration");
        let preparation = preparation(&home);
        let key = "OPENCODE_CONFIG_CONTENT";
        program(&home, "opencode");
        let named = home.to_str().unwrap();
        let clis = r#"{"opencode":{"env":{"OPENCODE_CONFIG_CONTENT":"{\"theme\":\"mine\"}"}}}"#;
        let found = resolved(clis, "opencode", &home, &[("PATH", named)]);
        assert_eq!(found.env[key], r#"{"theme":"mine"}"#);
        let run = preparation.prepare("a1", &request(found)).unwrap();
        assert!(run.env[key].contains("facade") && run.env[key].contains("mine"));
        preparation.replace_folders("a1", &run).unwrap();

        let mut shell = run.env.clone();
        preparation.restore_environment(&mut shell);
        assert_eq!(shell.get(key), None);
        let child = preparation.creator_environment(run.env);
        assert_eq!(child.get(key), None);
    }

    /// SEC-18. The daemon keeps a digest of the credential the run's relay presents. A run without
    /// tools has no digest.
    #[test]
    fn sec_18_only_a_run_with_tools_has_the_digest_of_its_credential() {
        let home = facade_base::test_support::TestFolder::new("preparation-credential-digest");
        let preparation = preparation(&home);
        let prepared = |cli: &str, words: &[&str]| {
            program(&home, cli);
            let mut found = resolved("{}", cli, &home, &[("PATH", home.to_str().unwrap())]);
            found.words = words.iter().map(|word| word.to_string()).collect();
            preparation.prepare("a1", &request(found)).unwrap()
        };
        let given = prepared("opencode", &[]);
        let config: serde_json::Value =
            serde_json::from_str(&given.env["OPENCODE_CONFIG_CONTENT"]).unwrap();
        let credential = config["mcp"]["facade"]["command"][2].as_str().unwrap();
        assert_eq!(given.credential_digest, Some(credential_digest(credential)));

        let without = prepared("kiro-cli", &["--agent", "mine"]);
        assert_eq!(without.tools, ToolsGiven::NotGiven);
        assert_eq!(without.credential_digest, None);
    }

    /// Checks that an agent started from a shell inside an OpenCode run never inherits that run's
    /// credential, whether the server entry is in `mcp` or `mcp.servers` (SEC-22, START-57). The
    /// driver restores the original configuration even when `runs` is a symbolic link. Without the
    /// saved copy, it keeps the person's theme but cannot restore the server the run replaced.
    #[cfg(unix)]
    #[test]
    fn sec_22_a_launch_from_a_shell_never_gets_the_run_s_credential() {
        let home = facade_base::test_support::TestFolder::new("preparation-shell-credential");
        let preparation = preparation(&home);
        let key = "OPENCODE_CONFIG_CONTENT";
        program(&home, "opencode");
        let named = home.to_str().unwrap();
        let (runs, elsewhere) = (home.join("framework/runs"), home.join("elsewhere"));
        std::fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &runs).unwrap();
        for (theirs, place) in [
            (
                r#"{ "theme": "mine", "mcp": { "facade": { "command": ["mine"] } } }"#,
                "/mcp/facade/command/2",
            ),
            (
                r#"{ "theme": "mine", "mcp": { "servers": { "facade": { "command": ["mine"] } } } }"#,
                "/mcp/servers/facade/command/2",
            ),
        ] {
            let found = resolved("{}", "opencode", &home, &[("PATH", named), (key, theirs)]);
            let run = preparation.prepare("a1", &request(found)).unwrap();
            preparation.replace_folders("a1", &run).unwrap();
            let config: serde_json::Value = serde_json::from_str(&run.env[key]).unwrap();
            let credential = config.pointer(place).unwrap().as_str().unwrap();
            assert_eq!(credential.len(), 64);
            let child = || {
                let mut shell = run.env.clone();
                preparation.restore_environment(&mut shell);
                let child = environment::build(shell, named, &home, "a2", &preparation.own);
                assert!(!child.values().any(|value| value.contains(credential)));
                child
            };
            assert_eq!(child()[key], theirs);
            std::fs::remove_dir_all(elsewhere.join("a1")).unwrap();
            assert_eq!(child()[key], r#"{"theme":"mine"}"#);
        }
    }

    /// Checks what a child launch inherits when the daemon started inside a run (SEC-22, START-41,
    /// START-57). If only the driver changed a variable, the child gets the person's original
    /// value. If the run's CLI entry set the variable, the child leaves it unset. The child uses
    /// the daemon's own `PATH` when available. If the daemon's `PATH` came from a CLI entry, the
    /// child keeps the `PATH` it inherited from the run that launched it.
    #[test]
    fn sec_22_a_daemon_started_inside_a_run_passes_on_none_of_its_changes() {
        let home = facade_base::test_support::TestFolder::new("preparation-daemon-inside");
        let mut preparation = preparation(&home);
        for (cli, key, theirs, entry_s) in [
            (
                "opencode",
                "OPENCODE_CONFIG_CONTENT",
                r#"{"theme":"mine"}"#,
                r#"{"theme":"entry"}"#,
            ),
            (
                "copilot",
                "COPILOT_CUSTOM_INSTRUCTIONS_DIRS",
                "/mine",
                "/entry",
            ),
        ] {
            let folders = ["own", "first", "second"].map(|name| home.join(name));
            for folder in &folders {
                std::fs::create_dir_all(folder).unwrap();
                program(folder, cli);
            }
            let [own, first, second] = folders.each_ref().map(|folder| folder.to_str().unwrap());
            let started = |id: &str, clis: serde_json::Value| {
                let env = [("PATH", own), (key, theirs)];
                let found = resolved(&clis.to_string(), cli, &home, &env);
                let run = preparation.prepare(id, &request(found)).unwrap();
                preparation.replace_folders(id, &run).unwrap();
                run.env
            };
            let entry =
                |path: &str| serde_json::json!({ cli: { "env": { key: entry_s, "PATH": path } } });
            let plain = started("a1", serde_json::json!({}));
            let with_entry = started("a2", entry(first));
            let source = started("a3", entry(second));
            for (daemon, expected, path) in [(plain, Some(theirs), own), (with_entry, None, second)]
            {
                assert!(![theirs, entry_s].contains(&daemon[key].as_str()));
                preparation.own = daemon;
                let mut shell = source.clone();
                preparation.restore_environment(&mut shell);
                let agent = preparation.creator_environment(source.clone());
                for child in [shell, agent] {
                    assert_eq!(child.get(key).map(String::as_str), expected);
                    assert_eq!(child["PATH"], path);
                }
            }
        }
    }

    /// START-64. On resume, the kernel omits the original session choice before checking the saved
    /// arguments. An earlier version may have saved a Grok Build session title, even though a new
    /// start requires an ID to select that session. The kernel still rejects options that a managed
    /// run cannot use.
    #[test]
    fn a_resume_is_not_refused_for_the_session_its_saved_words_chose() {
        let home = facade_base::test_support::TestFolder::new("preparation-saved-words");
        let env = [("PATH", home.to_str().unwrap())];
        let resolve = |cli: &str, saved: &[&str]| {
            program(&home, cli);
            resolving(catalog::catalog(), "{}", cli, &home, &env, |mut request| {
                request.options.args = saved.iter().map(|word| word.to_string()).collect();
                let command = request.command()?;
                request
                    .resolve(command, &home, None)
                    .map(|found| found.words)
            })
        };
        let saved = ["--resume", "my-title", "--model", "grok-4"];
        assert_eq!(resolve("grok", &saved).unwrap(), saved);
        let refused = resolve("pi", &["--no-extensions"]).unwrap_err().message;
        assert!(
            refused.starts_with("--no-extensions is for a standalone launch."),
            "{refused}"
        );
    }

    /// Composing a run writes nothing, so a launch that is refused or finds no keeper leaves no
    /// files, and a resume's leaves those of the run before. Written, the new files take their place.
    #[test]
    fn a_run_s_files_are_written_apart_and_replace_the_earlier_run_s() {
        let home = facade_base::test_support::TestFolder::new("preparation-writes-apart");
        let preparation = preparation(&home);
        program(&home, "claude");
        let named = home.to_str().unwrap();
        let compose = || {
            let env = [("PATH", named), ("CLAUDE_CONFIG_DIR", named)];
            let found = resolved("{}", "claude", &home, &env);
            preparation.prepare("a1", &request(found)).unwrap()
        };
        let runs = home.join("framework/runs");
        let first = compose();
        assert!(!runs.exists());
        preparation.replace_folders("a1", &first).unwrap();
        let folder = folder::find(&runs, "a1").expect("the run has its folder");
        let second = compose();
        assert_eq!(folder::find(&runs, "a1"), Some(folder.clone()));
        preparation.replace_folders("a1", &second).unwrap();
        assert!(folder::find(&runs, "a1").is_some_and(|found| found != folder));
    }

    /// START-16. A recovered agent keeps its recorded session ID if the run folder or report is
    /// missing or the report is invalid. An empty report clears the ID. A valid report supplies the
    /// current ID.
    #[tokio::test]
    async fn start_16_a_recovered_agent_keeps_its_session_without_a_report() {
        const SAVED: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
        const OTHER: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
        let home = facade_base::test_support::TestFolder::new("preparation-current-session");
        let preparation = preparation(&home);
        let current = || preparation.current_session("a1", Some(SAVED.into()));
        assert_eq!(current().await.as_deref(), Some(SAVED), "no run folder");
        let run = home.join("framework/runs/a1/run");
        std::fs::create_dir_all(&run).unwrap();
        assert_eq!(current().await.as_deref(), Some(SAVED), "no report");
        let (saved, other) = (format!("{SAVED}\n"), format!("{OTHER}\n"));
        for (report, session) in [
            ("not a session", Some(SAVED)),
            (saved.as_str(), Some(SAVED)),
            (other.as_str(), Some(OTHER)),
            ("", None),
        ] {
            std::fs::write(folder::session_file(&run), report).unwrap();
            assert_eq!(current().await.as_deref(), session, "{report:?}");
        }
    }

    /// For a CLI defined by a rule file alone, the resume command must pass back the session ID
    /// that Facade Framework chose and recorded at launch. This requirement applies once the CLI has
    /// saved the session.
    #[test]
    fn a_cli_defined_by_a_rule_file_alone_gets_its_recorded_session_back() {
        let more = serde_json::json!({ "session": {
            "new": ["--session", "${session_id}"],
            "resume": ["--resume", "${session_id}"],
        } });
        let plain = Box::leak(Box::new(crate::test_support::catalog(&[("plain", more)])));
        let home = facade_base::test_support::TestFolder::new("preparation-rule-file-alone");
        let preparation = preparation(&home);
        program(&home, "plain");
        let path = [("PATH", home.to_str().unwrap())];
        let launch = || request(resolved_in(plain, "{}", "plain", &home, &path));
        let first = preparation.prepare("a1", &launch()).unwrap();
        preparation.replace_folders("a1", &first).unwrap();
        let report = preparation.session_report_path("a1").unwrap();
        let recorded = cli_session::read_session_file(plain, &report);
        let cli_session::SessionFile::Session(session) = recorded else {
            panic!("the first run records its session: {recorded:?}");
        };
        assert_eq!(first.launch.args, ["--session", session.as_str()]);

        let transcript = home.join("transcript");
        std::fs::write(&transcript, "").unwrap();
        let saved = SessionChange::Set(Reported {
            id: session.clone(),
            saved_in: Some(transcript),
        });
        let cli = plain.get("plain").unwrap().unwrap();
        save_session(cli, report.parent().unwrap(), &saved).unwrap();
        let mut resume = launch();
        resume.session = Some(&session);
        let last_command = first.launch_command.as_deref();
        resume.session = (preparation.session_to_resume("a1", &resume, last_command)).unwrap();
        let second = preparation.prepare("a1", &resume).unwrap();
        assert_eq!(second.launch.args, ["--resume", session.as_str()]);
    }

    /// START-68. The version check uses the supplied Facade home even if the launch inherits a
    /// different `FACADE_HOME`. The runtime refuses the launch if the program reports an
    /// unsupported version.
    #[cfg(unix)]
    #[test]
    fn a_version_check_runs_in_the_given_home() {
        let home = facade_base::test_support::TestFolder::new("version-given-home");
        let preparation = preparation(&home);
        let program = home.join("opencode");
        let script = "#!/bin/sh\nprintf %s \"$FACADE_HOME\" > told\necho 1.19.6\n";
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
        let folder = home.to_str().unwrap();
        let env = [("PATH", folder), ("FACADE_HOME", "/elsewhere/.facade")];
        let mut refused = None;
        // A busy machine may not have run it within the check's two seconds.
        for _ in 0..5 {
            let resolve = |request: ProgramRequest<'_>| {
                let command = request.command().unwrap();
                preparation.resolve(request, command, None).err()
            };
            refused = resolving(catalog::catalog(), "{}", "opencode", &home, &env, resolve);
            if refused.is_some() {
                break;
            }
        }
        let told = std::fs::read_to_string(home.join("told")).unwrap_or_default();
        assert_eq!(told, folder);
        let refused = refused.expect("the launch is refused").message;
        assert!(
            refused.starts_with("OpenCode 1.19.6 is not supported."),
            "{refused}"
        );
    }

    /// START-19, LIFE-48. If the daemon cannot add a session hook, the warning covers only the loss
    /// of session tracking. The MCP entry stays in place after a conflict or an I/O error, or if
    /// the hook file or its parent folder is a symbolic link. Adding the hook successfully produces
    /// no warning.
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
            let expected: Vec<_> = (why.iter())
                .map(|why| {
                    format!(
                        "Facade Framework will not track CLI session changes for this run: {why}"
                    )
                })
                .collect();
            assert_eq!(folder::launch_notes(&run), expected, "{case}");
            assert_eq!(std::fs::read(cwd.join(&mcp.file)).unwrap(), mcp_bytes);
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
        std::fs::write(run.join(folder::LAUNCH_NOTES), "[]").unwrap();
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
        use facade_kernel::interface::tools::EntryFormat;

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
    #[test]
    fn muse_batch_refusal_keeps_the_run_credential_out_of_diagnostics() {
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
        let request = RunRequest {
            unattended: true,
            ..request(resolved("{}", "muse", &project, &[("PATH", cwd)]))
        };
        let Err(error) = preparation.compose("a1", &request, || CREDENTIAL.into()) else {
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
    #[test]
    fn a_version_check_that_takes_too_long_leaves_no_process_running() {
        use std::os::unix::fs::PermissionsExt;
        let folder = facade_base::test_support::TestFolder::new("version-limit");
        let program = folder.join("opencode");
        std::fs::write(&program, "#!/bin/sh\nsleep 60 &\necho $! > child\nwait\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let preparation = preparation(&folder);
        let path = format!("{}:/usr/bin:/bin", folder.display());
        let mut child = None;
        // A busy machine may not have started the child by a short limit.
        for limit in [200, 500, 1000, 2000, 2000, 2000].map(Duration::from_millis) {
            let env = [("PATH", path.as_str())];
            let resolve = |request: ProgramRequest<'_>| {
                let command = request.command().unwrap();
                preparation.resolve(request, command, Some(limit)).err()
            };
            let refused = resolving(catalog::catalog(), "{}", "opencode", &folder, &env, resolve);
            assert!(refused.is_none(), "{refused:?}");
            child = std::fs::read_to_string(folder.join("child"))
                .ok()
                .and_then(|pid| pid.trim().parse::<u32>().ok());
            if child.is_some() {
                break;
            }
        }
        let child = child.expect("the version command started its child");
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while facade_base::process::snapshot(child)
            .unwrap()
            .is_some_and(|found| found.exited != Some(true))
        {
            assert!(std::time::Instant::now() < until, "the child runs on");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// On Windows, a timeout stops only the version command itself. The launch continues without
    /// waiting for a child process that still has the command's stdout pipe open (START-68).
    #[cfg(windows)]
    #[test]
    fn a_version_check_that_takes_too_long_does_not_wait_for_its_child() {
        use facade_base::process::{Observed, ProcessIdentity, ProcessObservation, birth};
        use facade_base::programs::{encoded_powershell, powershell_word};
        let folder = facade_base::test_support::TestFolder::new("version-output");
        let file = folder.join("child");
        let named = powershell_word(file.to_str().unwrap());
        // The child waits up to 30 seconds for the test to delete its PID file.
        let script = encoded_powershell(&format!(
            "[IO.File]::WriteAllText({named}, $PID)
             for ($i = 0; $i -lt 300 -and [IO.File]::Exists({named}); $i++) {{
                 [Threading.Thread]::Sleep(100)
             }}"
        ));
        std::fs::write(folder.join("opencode.cmd"), format!("@{script}\r\n")).unwrap();
        let preparation = preparation(&folder);
        let root = std::env::var("SystemRoot").unwrap();
        let path = format!(
            r"{};{root}\System32\WindowsPowerShell\v1.0",
            folder.display()
        );
        let env = [("PATH", path.as_str()), ("SystemRoot", root.as_str())];
        let mut child = None;
        // On a busy machine, the version check can time out before the child writes its PID.
        for _ in 0..5 {
            let started = std::time::Instant::now();
            let resolve = |request: ProgramRequest<'_>| {
                let command = request.command().unwrap();
                preparation.resolve(request, command, None).err()
            };
            let refused = resolving(catalog::catalog(), "{}", "opencode", &folder, &env, resolve);
            assert!(refused.is_none(), "{refused:?}");
            let took = started.elapsed();
            assert!(took < Duration::from_secs(15), "{took:?}");
            child = std::fs::read_to_string(&file)
                .ok()
                .and_then(|pid| pid.parse::<u32>().ok());
            if child.is_some() {
                break;
            }
        }
        let pid = child.expect("the version command started its child");
        let birth = birth(pid).unwrap().expect("the child runs on");
        let Observed::Watching(child) =
            ProcessObservation::open(&ProcessIdentity { pid, birth }).unwrap()
        else {
            panic!("the child ended before the test let it");
        };
        std::fs::remove_file(&file).unwrap();
        assert!(child.wait(Duration::from_secs(10)).unwrap());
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
        std::fs::write(run.join(folder::LAUNCH_NOTES), "[]").unwrap();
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
