//! Prepares a run without touching its keeper or actor. Run files, what earlier versions
//! placed in projects, project entries and session followers each have one owner here; their locks
//! never nest.

mod entry;
mod environment;
mod folder;
mod placed;
mod session;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use facade_base::programs::{Held, display_command};
use facade_base::service::blocking_in_place;
use facade_base::start::StartCommand;
use facade_base::system::env_var;
use facade_kernel::catalog::Cli;
use facade_kernel::entries::Entry;
use facade_kernel::launch::{self, GivenTools, Run, redacted};
use facade_kernel::mcp::Relay;
use facade_kernel::project::{self, ProjectEntries, ProjectEntry, Withdrawal};
use facade_kernel::session as cli_session;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{PreparedRun, RunEvent, RunKind, RunRequest, ToolsGiven, credential_digest};
use crate::catalog;
use environment::clean_inherited;

pub(crate) use environment::{creator_environment, restore_launch_environment};
pub(crate) use folder::{RunFiles, note_automatic_trust};
pub(crate) use session::FirstRead;

/// Owns preparation's folders, the uses of project files and the session followers. Its locks are leaves.
pub(crate) struct Preparation {
    folders: PathBuf,
    held: Arc<Held>,
    placed: placed::Placed,
    entries: entry::Entries,
    sessions: session::Sessions,
}

impl Preparation {
    /// Creates preparation for `folders`, with held programs and the daemon's event channel.
    pub(crate) fn new(
        folders: PathBuf,
        held: Arc<Held>,
        events: mpsc::UnboundedSender<RunEvent>,
    ) -> Preparation {
        Self {
            // Facade Framework 0.0.1 wrote its records in a folder of this name.
            placed: placed::Placed::new(folders.with_file_name("plugin-claims")),
            entries: entry::Entries::new(folders.with_file_name("project-entries")),
            folders,
            held,
            sessions: session::Sessions::new(events),
        }
    }

    /// Composes tools, command line and environment and writes a start's private files. Failure
    /// removes a start's folders.
    pub(crate) async fn prepare(
        &self,
        request: RunRequest<'_>,
        managed_instructions: String,
    ) -> Result<PreparedRun, ErrorBody> {
        self.sessions.starting(request.id);
        let start = request.kind == RunKind::Start;
        let id = request.id.to_owned();
        let prepared = self
            .compose(request, managed_instructions, new_credential)
            .await;
        if start && prepared.is_err() {
            self.remove_folders(&id);
        }
        prepared
    }

    async fn compose(
        &self,
        request: RunRequest<'_>,
        managed_instructions: String,
        run_credential: impl FnOnce() -> String,
    ) -> Result<PreparedRun, ErrorBody> {
        let home = facade_base::paths::facade_home().map_err(ErrorBody::internal)?;
        let (mut env, built) =
            environment::build(request.inherited.clone(), request.cwd, &home, request.id);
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
                kind: request.kind,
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
            session_file: captures.then_some(&*session_file),
            relay: Some(Relay {
                program: &mcp.to_string_lossy(),
                credential: &credential,
                agent: request.id,
                home: &home.to_string_lossy(),
                instructions: &managed_instructions,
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
        // new session Facade picked for a CLI whose session is captured at launch.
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
        if request.kind == RunKind::Start {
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
            kind: request.kind,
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
        let program = self.held.facade_mcp();
        let facade = self.held.facade_launcher();
        let recovered = project::recover(
            cli,
            run.as_deref(),
            &program.to_string_lossy(),
            &facade.to_string_lossy(),
        );
        if recovered.uses_legacy_project {
            self.placed.used(id, cli, cwd);
        }
        let ProjectEntries { tools, session } = recovered.entries;
        for entry in tools.into_iter().chain(session) {
            self.entries.recovered(id, cwd, &entry);
        }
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

    /// Retires what an earlier version placed, and puts back project entry files, where no
    /// recovered run uses them. Blocking, with the lock of either held during its changes.
    pub(crate) fn release_unused_project_files(&self) {
        self.placed.unused(catalog::catalog());
        self.entries.unused();
    }

    pub(super) fn project_restore_warnings(&self) -> Vec<String> {
        self.entries.warnings()
    }

    /// Starts a session follower for this run. Takes only the follower lock; commits go by event.
    pub(crate) fn follow_session(
        &self,
        id: &str,
        run: u64,
        committed: Option<String>,
        output: tokio::sync::watch::Receiver<()>,
        first: FirstRead,
    ) {
        if let Some(folder) = folder::find(&self.folders, id) {
            self.sessions.follow(
                id,
                run,
                folder::session_file(&folder),
                committed,
                output,
                first,
            );
        }
    }

    /// Wakes the follower for its final read, or keeps the exit for a follower installed later.
    pub(crate) fn run_ended(&self, id: &str) {
        self.sessions.ended(id);
    }

    /// Waits for the follower through `deadline`, restoring it on timeout. No lock across await.
    pub(crate) async fn session_followed(&self, id: &str, deadline: Instant) -> bool {
        self.sessions.followed(id, deadline).await
    }

    /// Waits for and removes the follower before deleting an agent. No lock across await.
    pub(crate) async fn end_session_following(&self, id: &str) {
        self.sessions.end_following(id).await;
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
pub(crate) async fn check_version(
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
    command
        .args(args)
        .current_dir(folder)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let limit = Duration::from_secs(2);
    facade_base::perf_count!("spawn.version", 1);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return Ok(()),
    };
    let read = async {
        const MAX_VERSION_BYTES: u64 = 4096;
        let mut output = Vec::new();
        let mut stdout = child.stdout.take()?.take(MAX_VERSION_BYTES + 1);
        stdout.read_to_end(&mut output).await.ok()?;
        if output.len() as u64 > MAX_VERSION_BYTES || !child.wait().await.ok()?.success() {
            return None;
        }
        String::from_utf8(output).ok()
    };
    if let Ok(Some(output)) =
        tokio::time::timeout(budget.map_or(limit, |budget| budget.min(limit)), read).await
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
        project::recover(known(cli), None, "facade-mcp", "facade").entries
    }

    fn known(cli: &str) -> &'static Cli {
        catalog::cli(Some(cli)).unwrap()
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
            let source = home.join("source");
            std::fs::create_dir_all(&source).unwrap();
            std::fs::write(source.join("facade"), "facade").unwrap();
            let held = Arc::new(Held::open(&source.join("facade"), "test").unwrap());
            let runs = home.join("framework/runs");
            let preparation = Preparation::new(runs.clone(), held, mpsc::unbounded_channel().0);
            let run = runs.join("a1/run");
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
        let source = home.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), "facade").unwrap();
        let held = Arc::new(Held::open(&source.join("facade"), "test").unwrap());
        let runs = home.join("framework/runs");
        let preparation = Preparation::new(runs.clone(), held, mpsc::unbounded_channel().0);
        let run = runs.join("a1/run");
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
                .args(["runs::preparation::tests::muse_batch_refusal_keeps_the_run_credential_out_of_diagnostics", "--exact", "--nocapture"])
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

        let bin = home.join("framework/bin");
        std::fs::create_dir_all(bin.join("test")).unwrap();
        for program in facade_base::programs::PROGRAMS {
            std::fs::write(bin.join(program), "program").unwrap();
            std::fs::write(bin.join("test").join(program), "program").unwrap();
        }
        let held = Arc::new(Held::open(&bin.join("test/facade.exe"), "test").unwrap());
        let runs = home.join("framework/runs");
        let preparation = Preparation::new(runs.clone(), held, mpsc::unbounded_channel().0);
        let project = home.join("project");
        std::fs::create_dir(&project).unwrap();
        let wrapper = project.join("muse.cmd");
        std::fs::write(&wrapper, "@exit /b 1\r\n").unwrap();
        let cwd = project.to_str().unwrap();
        let muse = catalog::cli(Some("muse")).unwrap();
        let request = RunRequest {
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
            kind: RunKind::Start,
            notes: Vec::new(),
        };
        let Err(error) = preparation
            .compose(request, String::new(), || CREDENTIAL.into())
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
            folder::find(&runs, "a1").is_none(),
            "no launch notes were written"
        );
    }

    /// A run whose project entry file is a symbolic link starts without Facade's tools, and its
    /// launch notes say why.
    #[cfg(unix)]
    #[test]
    fn a_linked_entry_file_gives_the_run_no_tools_and_a_launch_note() {
        let home = facade_base::test_support::TestFolder::new("preparation-linked-entry");
        let source = home.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), "facade").unwrap();
        let held = Arc::new(Held::open(&source.join("facade"), "test").unwrap());
        let runs = home.join("framework").join("runs");
        let preparation = Preparation::new(runs.clone(), held, mpsc::unbounded_channel().0);
        let run = runs.join("a1").join("run");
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
