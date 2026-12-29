//! Prepares a run without calling the keeper or the actor. Separate modules manage run files and
//! shared project entries.

mod environment;
mod folder;
mod program;
mod projects;
mod session;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use facade_base::install::HeldPrograms;
use facade_base::model::agent::LaunchCommand;
use facade_base::model::error::ErrorBody;
use facade_base::program_resume::{ProgramResume, TOKEN_VARIABLE};
use facade_base::programs::display_command;
use facade_base::system::set_env_var;
use facade_kernel::interface::Cli;
use facade_kernel::interface::launch::{self, GivenTools, Run, redacted};
use facade_kernel::interface::mcp::Relay;
use facade_kernel::interface::session::{RESUME_TOKEN, SESSION_LOCK};

use super::{PreparedRun, ToolsGiven, credential_digest};
use crate::runtime::catalog;
use crate::runtime::runs::RunRequest;

pub(super) use folder::RunFiles;
pub use program::{ProgramRequest, ResolvedProgram};
pub(in crate::runtime) use session::{FirstRead, Follower, ResumeReports, SessionReport};

/// Owns preparation's folders and the uses of project files.
pub(super) struct Preparation {
    /// The Facade home every run belongs to, as written.
    home: PathBuf,
    /// The daemon's own environment, copied as this was created.
    own: BTreeMap<String, String>,
    folders: PathBuf,
    held: Arc<HeldPrograms>,
    projects: projects::Projects,
}

impl Preparation {
    /// Creates preparation for the runs of the Facade home `home`, with held programs, and copies
    /// this process's environment.
    pub(super) fn new(home: PathBuf, held: Arc<HeldPrograms>) -> Preparation {
        let framework = home.join("framework");
        Self {
            projects: projects::Projects::new(home.clone(), held.clone()),
            folders: framework.join("runs"),
            own: environment::own(),
            home,
            held,
        }
    }

    /// The environment that a launch from inside a run, or from a shell there, starts with (START-57).
    /// Blocking.
    pub(super) fn restore_environment(&self, env: &mut BTreeMap<String, String>) {
        environment::restore_launch_environment(env, &self.own);
    }

    /// The environment that a launch by an agent starts with, `read` from the process of its CLI
    /// (SEC-29, START-57). Blocking.
    pub(super) fn creator_environment(
        &self,
        read: BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        environment::creator_environment(read, &self.own)
    }

    /// Which session the resume `request` of agent `id` continues, of the one that the agent's
    /// record holds (LIFE-24). Blocking.
    pub(super) fn session_to_resume<'a>(
        &self,
        id: &str,
        request: &RunRequest<'a>,
    ) -> Result<Option<&'a str>, ErrorBody> {
        let report = self.session_report_path(id);
        session::to_resume(request, report.as_deref())
    }

    /// Composes a run of agent `id`: its tools, command line, environment and files. Writes
    /// nothing. Blocking.
    pub(super) fn prepare(
        &self,
        id: &str,
        request: &RunRequest<'_>,
    ) -> Result<PreparedRun, ErrorBody> {
        self.compose(id, request, new_credential, None)
    }

    /// Builds the launch plan for [`Preparation::prepare`]. If the driver could not add the shared
    /// project entry that gives the run its tools, `refused` says why.
    fn compose(
        &self,
        id: &str,
        request: &RunRequest<'_>,
        run_credential: impl FnOnce() -> String,
        refused: Option<&str>,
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
                shares_tools: false,
                shared_files: Default::default(),
                warnings: Vec::new(),
                files: RunFiles::default(),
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
            unattended: request.unattended && request.yolo,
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
            }),
        };
        let composed = match refused {
            Some(why) => launch::plan_without_tools(&run, why.to_owned())?,
            None => launch::plan(&run, || mcp.is_file())?,
        };
        facade_kernel::interface::environment::apply(&mut env, composed.env);
        let token = new_credential();
        set_env_var(&mut env, TOKEN_VARIABLE, token.clone());
        let mut contents = composed.files;
        let reader = serde_json::to_string(&ProgramResume::new(token))
            .expect("a token and sender are serializable");
        contents.push((RESUME_TOKEN.into(), reader));
        contents.push((SESSION_LOCK.into(), String::new()));
        let launch = LaunchCommand::from_words(composed.command, found.folder.clone());
        // A chosen saved session belongs to this run until the CLI reports a change, as does the
        // new session Facade picked for a CLI that takes one.
        let session = match request.session {
            Some(session) => Some(Some(session)),
            None => (composed.captures).then_some(composed.new_session.as_deref()),
        };
        let mut notes = [request.notes.as_slice(), &composed.warnings].concat();
        let shares_tools = composed.tools == GivenTools::Shared;
        let tools = match composed.tools {
            GivenTools::Injected | GivenTools::Shared => ToolsGiven::Injected,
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
        files.fill(session, contents, notes);
        let launch_command = shown_command(&launch, &env, Some(&credential));
        let credential_digest =
            (tools == ToolsGiven::Injected).then(|| credential_digest(&credential));
        Ok(PreparedRun {
            launch,
            launch_command,
            env,
            captures: composed.captures,
            tools,
            shares_tools,
            shared_files: composed.shared_files,
            warnings: composed.warnings,
            files,
            credential_digest,
        })
    }

    /// Notifies the driver that agent `id` is about to start a new run in this project. If the
    /// driver cannot add the shared entry that provides the tools, rebuilds `prepared` without the
    /// tools. Adds the driver's warnings to the launch notes and logs all warnings for the final
    /// plan once. Project file updates are blocking operations and hold only this CLI's lock.
    pub(super) fn share_project_files(
        &self,
        id: &str,
        request: &RunRequest<'_>,
        prepared: &mut PreparedRun,
    ) -> Result<(), ErrorBody> {
        let program = &request.program;
        let Some(cli) = program.cli() else {
            return Ok(());
        };
        let start = |run: &mut PreparedRun| {
            let folder = Path::new(&program.folder);
            self.projects.started(
                id,
                cli,
                folder,
                run.shares_tools,
                std::mem::take(&mut run.shared_files),
            )
        };
        let mut started = start(prepared);
        if let (true, Err(why)) = (prepared.shares_tools, &started) {
            *prepared = self.compose(id, request, new_credential, Some(why))?;
            started = start(prepared);
        }
        let added = started.unwrap_or_else(|why| vec![why]);
        prepared.files.notes.extend_from_slice(&added);
        prepared.warnings.extend(added);
        for warning in &prepared.warnings {
            facade_base::log::write("daemon", "warn", &format!("#{id}: {warning}"));
        }
        Ok(())
    }

    /// Retires the folders of the agent's earlier runs, which a new agent has none of, before it
    /// writes this run's. Blocking; takes no lock.
    pub(super) fn replace_folders(
        &self,
        id: &str,
        prepared: &PreparedRun,
    ) -> Result<(), ErrorBody> {
        folder::remove(&self.folders, id).map_err(ErrorBody::internal)?;
        prepared.files.create().map_err(ErrorBody::internal)
    }

    /// Registers agent `id`'s recovered run of the CLI named by `rule` as a user of the project
    /// files in `cwd`.
    pub(super) fn recover_project_files(&self, id: &str, rule: Option<&str>, cwd: &Path) {
        if let Some(cli) = catalog::cli_if_valid(rule) {
            self.projects.recovered(id, cli, cwd);
        }
    }

    /// Releases the claim on the project files for agent `id` and tells the driver that the run has
    /// ended. This call blocks and holds the CLI's lock while the driver updates the files.
    pub(super) fn release_project_files(&self, id: &str) {
        self.projects.released(id);
    }

    /// Deletes all files except the session file and launch notes after a run ends or a resume
    /// fails to start (START-56). Blocks without taking a lock.
    pub(super) fn retire_run_files(&self, id: &str) {
        if let Some(run) = folder::find(&self.folders, id) {
            folder::retire(&run);
        }
    }

    /// Removes an agent's private folders, logging a failure. Blocking; takes no lock.
    pub(super) fn remove_folders(&self, id: &str) {
        if let Err(error) = folder::remove(&self.folders, id) {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("could not delete the run folders of {id}: {error}"),
            );
        }
    }

    /// Deletes unrecorded run folders after recovery. Blocking file work.
    pub(super) fn delete_folders_without_records(&self, kept: &HashSet<String>) {
        if let Err(error) = folder::discard_unrecorded(&self.folders, kept) {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("could not delete run folders without records: {error:#}"),
            );
        }
    }

    /// Removes the shared entries that no recovered run uses. Each item in `known` identifies a CLI
    /// and a project folder. This call blocks and holds the CLI's lock while the driver updates the
    /// files.
    pub(super) fn release_unused_project_files(&self, known: Vec<(&'static Cli, PathBuf)>) {
        self.projects.unused(known);
    }

    /// Returns the current run's session report path even if the report is absent.
    pub(super) fn session_report_path(&self, id: &str) -> Option<PathBuf> {
        let folder = folder::find(&self.folders, id)?;
        Some(folder::session_file(&folder))
    }

    /// Reads the session that agent `id`'s run of `cli` reports in its output. A run that an
    /// earlier version started has no token, so none of its output counts. Blocking.
    pub(super) fn resume_reports(&self, id: &str, cli: &'static Cli) -> Option<ResumeReports> {
        let folder = folder::find(&self.folders, id)?;
        Some(ResumeReports::new(cli, folder))
    }

    /// Reads the current run's session file once. Returns the reported session ID or `None` if the
    /// report indicates that there is no saved session. Returns `recorded` if the file is missing
    /// or unreadable and logs a warning if it is unreadable.
    pub(super) async fn current_session(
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
    pub(super) async fn launch_notes(&self, id: &str) -> Vec<String> {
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
    pub(super) fn captures(&self, id: &str) -> bool {
        folder::find(&self.folders, id).is_some_and(|at| folder::session_file(&at).exists())
    }
}

/// The command of `launch` as people see it, its program found in `env`.
fn shown_command(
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

    /// Preparation for the Facade home `home`, whose programs are in place.
    pub(super) fn preparation(home: &Path) -> Preparation {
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
            request.resolve(command).unwrap()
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
        }
    }

    /// Builds a request to launch `cli` in `project`, with `home` as the person's home folder.
    fn launch_in(cli: &str, home: &Path, project: &Path) -> RunRequest<'static> {
        program(home, cli);
        let named = home.to_str().unwrap();
        let env = [("PATH", named), ("HOME", named), ("USERPROFILE", named)];
        request(resolved("{}", cli, project, &env))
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
        let credential = &given.env["FACADE_RUN_TOKEN"];
        assert_eq!(given.credential_digest, Some(credential_digest(credential)));

        let without = prepared("kiro-cli", &["--agent", "mine"]);
        assert_eq!(without.tools, ToolsGiven::NotGiven);
        assert_eq!(without.credential_digest, None);
    }

    /// Checks that an agent started from a shell inside an OpenCode run never inherits that run's
    /// credential and gets the person's configuration back, whether the server entry is in `mcp` or
    /// `mcp.servers` (SEC-22, START-57). Nothing is read from the run's folder: `runs` can be a
    /// symbolic link, and the folder can be gone.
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
        for theirs in [
            r#"{ "theme": "mine", "mcp": { "facade": { "command": ["mine"] } } }"#,
            r#"{ "theme": "mine", "mcp": { "servers": { "facade": { "command": ["mine"] } } } }"#,
        ] {
            let found = resolved("{}", "opencode", &home, &[("PATH", named), (key, theirs)]);
            let run = preparation.prepare("a1", &request(found)).unwrap();
            preparation.replace_folders("a1", &run).unwrap();
            assert_ne!(run.env[key], theirs);
            let credential = run.env["FACADE_RUN_TOKEN"].as_str();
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
            assert_eq!(child()[key], theirs);
        }
    }

    /// Checks what a child launch inherits when the daemon started inside a run (SEC-22, SEC-29,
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
            ("copilot", "COPILOT_AUTO_UPDATE", "mine", "entry"),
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
                let request = RunRequest {
                    unattended: true,
                    yolo: true,
                    ..request(found)
                };
                let run = preparation.prepare(id, &request).unwrap();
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
                request.resolve(command).map(|found| found.words)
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
        resume.session = (preparation.session_to_resume("a1", &resume)).unwrap();
        let second = preparation.prepare("a1", &resume).unwrap();
        assert_eq!(second.launch.args, ["--resume", session.as_str()]);
    }

    /// A rule-only CLI whose resume option names the session.
    pub(super) fn report_catalog() -> &'static Catalog {
        let more = serde_json::json!({ "session": {
            "resume": ["--resume", "${session_id}"],
            "options": ["--resume"],
        } });
        Box::leak(Box::new(crate::test_support::catalog(&[("plain", more)])))
    }

    /// START-16. The session that a signed report resumes becomes the run's session, once the
    /// session file names another. Each run has its own token, whatever the caller's terminal gave.
    #[test]
    fn start_16_a_signed_report_in_the_output_names_the_run_s_session() {
        const SESSION: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let plain = report_catalog();
        let home = facade_base::test_support::TestFolder::new("preparation-resume-report");
        let preparation = preparation(&home);
        program(&home, "plain");
        let env = [("PATH", home.to_str().unwrap()), (TOKEN_VARIABLE, "theirs")];
        let start = || {
            let found = resolved_in(plain, "{}", "plain", &home, &env);
            let run = preparation.prepare("a1", &request(found)).unwrap();
            preparation.replace_folders("a1", &run).unwrap();
            run.env[TOKEN_VARIABLE].clone()
        };
        let (earlier, token) = (start(), start());
        let cli = plain.get("plain").unwrap().unwrap();
        let mut reports = preparation.resume_reports("a1", cli).unwrap();
        let file = preparation.session_report_path("a1").unwrap();
        std::fs::write(&file, "").unwrap();
        let mut after = |token: &str, command: &[&str]| {
            reports.take(&facade_base::test_support::resume_report(token, command));
            std::fs::read_to_string(&file).unwrap()
        };
        let command = ["plain", "--resume", SESSION];
        for token in ["", "theirs", &earlier] {
            assert_eq!(after(token, &command), "");
        }
        assert_eq!(after(&token, &["plain", "--continue"]), "");
        assert_eq!(after(&token, &command), format!("{SESSION}\n"));
        // A hook adds where the CLI keeps the session. Neither the same session nor an empty new
        // conversation takes that away.
        let from_a_hook = format!("{SESSION}\n/kept/here\n");
        std::fs::write(&file, &from_a_hook).unwrap();
        for command in [&command[..], &[]] {
            assert_eq!(after(&token, command), from_a_hook, "{command:?}");
        }
    }

    /// START-16. A replacement daemon inherits the first sender and last valid time even
    /// when a report did not select a session. A new run starts without either restriction.
    #[test]
    fn start_16_takeover_keeps_the_sender_and_time_of_the_live_run() {
        use std::time::{SystemTime, UNIX_EPOCH};

        use facade_base::test_support::resume_report_at;

        const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let home = facade_base::test_support::TestFolder::new("session-takeover");
        let preparation = preparation(&home);
        let plain = report_catalog();
        let cli = plain.get("plain").unwrap().unwrap();
        program(&home, "plain");
        let env = [("PATH", home.to_str().unwrap())];
        let start = || {
            let found = resolved_in(plain, "{}", "plain", &home, &env);
            let run = preparation.prepare("a1", &request(found)).unwrap();
            preparation.replace_folders("a1", &run).unwrap();
            // The rule-only test driver installs no hook to create the session file.
            std::fs::write(preparation.session_report_path("a1").unwrap(), "").unwrap();
            run.env[TOKEN_VARIABLE].clone()
        };
        let takeover = || preparation.resume_reports("a1", cli).unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let command = ["plain", "--resume", ID];
        let token = start();
        let file = preparation.session_report_path("a1").unwrap();
        takeover().take(&resume_report_at(&token, 7, now - 1, &[]));
        takeover().take(&resume_report_at(&token, 8, now, &command));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        takeover().take(&resume_report_at(&token, 7, now, &["plain", "--continue"]));
        takeover().take(&resume_report_at(&token, 7, now - 1, &command));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        takeover().take(&resume_report_at(&token, 7, now, &command));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{ID}\n"));

        let token = start();
        let file = preparation.session_report_path("a1").unwrap();
        let report = resume_report_at(&token, 8, now - 1, &command);
        takeover().take(&report);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{ID}\n"));

        // A token alone cannot say whether a sender has already been bound.
        let state = file.with_file_name(RESUME_TOKEN);
        std::fs::write(&file, "").unwrap();
        std::fs::write(&state, serde_json::json!({ "token": token }).to_string()).unwrap();
        takeover().take(&report);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        std::fs::remove_file(state).unwrap();
        takeover().take(&report);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    }

    /// START-39. If the driver cannot add the project entries needed for tools, the kernel rebuilds
    /// the launch without tools and records the reason. The driver still adds the other shared
    /// entries.
    #[test]
    fn a_project_that_refuses_the_entries_gives_a_run_without_the_tools() {
        let home = facade_base::test_support::TestFolder::new("preparation-refused");
        let preparation = preparation(&home);
        let project = home.join("project");
        std::fs::create_dir_all(project.join(".grok")).unwrap();
        let request = launch_in("grok", &home, &project);
        let mut run = preparation.prepare("a1", &request).unwrap();
        assert!(run.shares_tools && run.credential_digest.is_some());
        assert_eq!(run.tools, ToolsGiven::Injected);

        let config = project.join(".grok/config.toml");
        let hook = project.join(".grok/hooks/facade.json");
        let theirs = "[mcp_servers.facade]\ncommand = \"mine\"\n";
        std::fs::write(&config, theirs).unwrap();
        preparation
            .share_project_files("a1", &request, &mut run)
            .unwrap();
        assert!(!run.shares_tools && run.credential_digest.is_none());
        assert_eq!(run.tools, ToolsGiven::NotGiven);
        assert!(!run.env.contains_key("FACADE_RUN_TOKEN"));
        let refused = |note: &&String| {
            note.starts_with("Could not configure Facade Framework tools for this run: ")
                && note.contains("defines a facade server")
        };
        assert_eq!(run.files.notes.iter().filter(refused).count(), 1);
        assert!(hook.is_file());
        preparation.release_project_files("a1");
        assert!(!hook.exists());
        assert_eq!(std::fs::read_to_string(config).unwrap(), theirs);
    }

    /// START-39. If the kernel rebuilds the launch plan, only the final plan's warnings go into the
    /// launch notes and the daemon log.
    #[test]
    fn a_rebuilt_plan_brings_its_own_warnings() {
        let home = facade_base::test_support::TestFolder::new("preparation-rebuilt");
        let preparation = preparation(&home);
        let project = home.join("project");
        // Grok Build tries to install its session hook even after the tools were refused.
        let hooks = project.join(".grok/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let config = project.join(".grok/config.toml");
        let theirs = "[mcp_servers.facade]\ncommand = \"mine\"\n";
        std::fs::write(&config, theirs).unwrap();
        std::fs::write(hooks.join("facade.json"), "{}").unwrap();
        let request = launch_in("grok", &home, &project);
        let mut run = preparation.prepare("a1", &request).unwrap();
        assert!(run.shares_tools);
        assert!(run.warnings.is_empty());
        preparation
            .share_project_files("a1", &request, &mut run)
            .unwrap();
        assert_eq!(run.tools, ToolsGiven::NotGiven);
        let [warning] = &*run.warnings else {
            panic!("{:?}", run.warnings)
        };
        assert!(
            warning
                .starts_with("Facade Framework will not track CLI session changes for this run: ")
        );
        assert_eq!(run.files.notes.len(), run.warnings.len() + 1);
        assert_eq!(run.files.notes.last(), Some(warning));
        assert_eq!(std::fs::read_to_string(config).unwrap(), theirs);
    }

    /// START-19. If the driver cannot add Grok Build's shared session hook, its warning appears last
    /// in the launch notes. The run keeps its tools.
    #[test]
    fn a_warning_as_a_run_starts_joins_its_launch_notes() {
        let home = facade_base::test_support::TestFolder::new("preparation-warned");
        let preparation = preparation(&home);
        let project = home.join("project");
        let hooks = project.join(".grok/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(hooks.join("facade.json"), "{}").unwrap();
        let mut request = launch_in("grok", &home, &project);
        request.notes = vec!["YOLO is off.".into()];
        let mut run = preparation.prepare("a1", &request).unwrap();
        preparation
            .share_project_files("a1", &request, &mut run)
            .unwrap();
        preparation.replace_folders("a1", &run).unwrap();
        assert!(run.shares_tools && run.credential_digest.is_some());
        let notes = folder::launch_notes(run.files.path());
        let [first, .., last] = &*notes else {
            panic!("{notes:?}")
        };
        assert_eq!(first, "YOLO is off.");
        let untracked = "Facade Framework will not track CLI session changes for this run: ";
        assert!(last.starts_with(untracked), "{notes:?}");
    }

    /// START-39. At startup, the daemon removes a CLI's shared entries from each known
    /// project where no run of that CLI remains.
    #[test]
    fn start_39_a_starting_daemon_takes_out_what_each_cli_shared() {
        let home = facade_base::test_support::TestFolder::new("preparation-unused");
        let before = preparation(&home);
        let mut known = Vec::new();
        for cli in catalog::catalog().clis() {
            let folder = home.join(cli.name());
            std::fs::create_dir(&folder).unwrap();
            let folder = facade_base::files::real_path(&folder).unwrap();
            let mut files = Default::default();
            before
                .projects
                .update(cli, &folder, |project| {
                    cli.on_start(project, None, &mut files)
                })
                .unwrap();
            before
                .projects
                .started("a1", cli, &folder, true, files)
                .unwrap();
            known.push((*cli, folder));
        }
        let shared =
            |(_, folder): &&(&Cli, PathBuf)| std::fs::read_dir(folder).unwrap().next().is_some();
        assert!(known.iter().any(|known| shared(&known)));
        let next = Preparation::new(home.to_path_buf(), before.held.clone());
        next.release_unused_project_files(known.clone());
        assert_eq!(known.iter().filter(shared).count(), 0);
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
        let Err(error) = preparation.compose("a1", &request, || CREDENTIAL.into(), None) else {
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
}
