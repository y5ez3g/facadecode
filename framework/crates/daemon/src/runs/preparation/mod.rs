//! Prepares a run without touching its keeper or actor. Run files, project plugins Facade Framework
//! 0.0.1 placed and session followers each have one owner here; their locks never nest.

mod entry;
mod environment;
mod folder;
mod plugin;
mod projection;
mod session;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use facade_base::model::error::{ErrorBody, Reason};
use facade_base::programs::{Held, display_command};
use facade_base::start::StartCommand;
use facade_base::system::env_var;
use facade_rules::{CommandLine, ManagedServer, RUN_CREDENTIAL_ARG, Rule};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{PreparedRun, RunEvent, RunKind, RunRequest, credential_digest};
use crate::ToolsGiven;

pub(crate) use environment::{clean_inherited, restore_launch_environment};
pub(crate) use folder::{RunFiles, note_automatic_trust};
pub(crate) use session::FirstRead;

/// Owns preparation's folders, plugin references and session followers. Its locks are leaves.
pub(crate) struct Preparation {
    folders: PathBuf,
    held: Arc<Held>,
    plugins: Arc<plugin::Plugins>,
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
            plugins: plugin::Plugins::new(folders.with_file_name("plugin-claims")),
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
        let Some(rule) = request.rule else {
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
                kind: request.kind,
                credential_digest: None,
            });
        };
        let mut files = RunFiles::new(&self.folders, request.id);
        let facade = self.held.facade_launcher();
        let session_file = folder::session_file(files.path());
        let report = facade_rules::SessionReport {
            facade: &facade.to_string_lossy(),
            file: &session_file,
            cwd: Path::new(request.cwd),
        };
        let captures =
            request.session.is_some() || rule.session.capture != facade_rules::Capture::None;
        let report = captures.then_some(&report);
        let credential_args = [RUN_CREDENTIAL_ARG.to_owned(), run_credential()];
        let [_, credential] = &credential_args;
        let mcp = self.held.facade_mcp();
        let server_env = [
            ("FACADE_AGENT".to_owned(), request.id.to_owned()),
            (
                "FACADE_HOME".to_owned(),
                home.to_string_lossy().into_owned(),
            ),
        ];
        let server = facade_rules::Server {
            program: &mcp.to_string_lossy(),
            env: &server_env,
            folder: files.path(),
            instructions: &managed_instructions,
            cwd: Path::new(request.cwd),
            facade: &facade.to_string_lossy(),
        };
        let managed_server = ManagedServer {
            server,
            args: &credential_args,
        };
        let compose = |give_tools: bool| {
            let server = give_tools.then_some(&managed_server);
            match request.session {
                Some(session) => facade_rules::resume_managed_launch_command(
                    rule,
                    session,
                    request.words,
                    report,
                    server,
                    &env,
                    request.policy,
                ),
                None => Some(facade_rules::start_managed_launch_command(
                    rule,
                    request.words,
                    report,
                    server,
                    &env,
                    request.policy,
                )),
            }
        };
        let mut command_line =
            with_tools(&mcp, compose(true), || compose(false)).ok_or_else(|| {
                ErrorBody::new(
                    Reason::Unavailable,
                    format!("{} sessions cannot be resumed", rule.cli),
                )
            })?;
        let muse_effort = command_line.muse_effort;
        if matches!(
            muse_effort,
            facade_rules::MuseEffort::MissingModel
                | facade_rules::MuseEffort::MissingSavedEffort
                | facade_rules::MuseEffort::Unavailable
        ) {
            return Err(muse_effort_error(muse_effort, request.policy.origin));
        }
        if !command_line.plugin.is_empty() {
            facade_rules::isolate_agy_plugin(
                rule,
                &mut command_line,
                Path::new(request.cwd),
                files.path(),
            );
        }
        let credential_digest = (command_line.uses_run_credential
            && command_line.tools == facade_rules::Tools::Injected)
            .then(|| credential_digest(credential));
        let CommandLine {
            command,
            env: mut added,
            mut launch_env,
            captures,
            new_session,
            files: mut contents,
            project_entry,
            tools,
            tools_config,
            launch_notes,
            launch_warnings,
            ..
        } = command_line;
        notes.extend(launch_notes);
        if facade_base::system::SYSTEM == facade_base::system::System::Windows && rule.cli == "grok"
        {
            crate::grok_editor::configure(
                &env,
                files.path(),
                &mut added,
                &mut launch_env,
                &mut contents,
            );
        }
        notes.extend(environment::apply(
            &mut env,
            added,
            launch_env,
            files.path(),
            &mut contents,
        ));
        if let facade_rules::Tools::NotGiven(why) = &tools {
            let why = redacted(why, credential);
            notes.push(format!(
                "Could not give this run Facade's tools because {why}."
            ));
        }
        let mut launch = StartCommand::from_words(command, request.cwd.to_owned());
        if let Some(program) = request.program {
            launch.program = program.to_owned();
        }
        let launch = started_directly(Some(rule), launch, &env).await;
        #[cfg(windows)]
        if rule.cli == "muse" {
            check_muse_launch(&launch, &env, muse_effort, request.policy.origin)?;
        }
        // A chosen saved session belongs to this run until the CLI reports a change, as does the
        // new session Facade picked for a CLI whose session is captured at launch.
        let session = match request.session {
            Some(session) => Some(Some(session)),
            None => captures.then_some(new_session.as_deref()),
        };
        if session.is_some() {
            notes.push(format!("Wrote {} in the run's private folder to track the native conversation. Facade removes it when the agent resumes or is removed.", facade_rules::SESSION_FILE));
        }
        notes.push(format!("Wrote {} in the run's private folder for status. Facade removes it when the agent resumes or is removed.", folder::LAUNCH_NOTES));
        contents.push((
            folder::LAUNCH_NOTES.into(),
            serde_json::to_string(&notes).expect("launch notes are strings"),
        ));
        files.fill(session, contents);
        if request.kind == RunKind::Start {
            let created = files.clone();
            file_work(move || created.create()).await?;
        }
        let launch_command = shown_command(&launch, &env, Some(credential));
        for note in &launch_warnings {
            facade_base::log::write("daemon", "warn", &format!("#{}: {note}", request.id));
        }
        let tools = match tools {
            facade_rules::Tools::Injected => ToolsGiven::Injected,
            facade_rules::Tools::NotInjected => ToolsGiven::NotInjected,
            facade_rules::Tools::NotGiven(why) => {
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "#{}'s CLI was not given Facade's tools: {}",
                        request.id,
                        redacted(&why, credential)
                    ),
                );
                ToolsGiven::NotGiven
            }
        };
        Ok(PreparedRun {
            launch,
            launch_command,
            env,
            captures,
            tools,
            tools_config,
            files,
            project_entry,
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

    /// Restores a running agent's hold on the workspace plugin Facade Framework 0.0.1 placed for
    /// it, after daemon recovery: a run without a private plugin uses one. A run whose CLI shares
    /// a project entry keeps using the one its folder holds.
    pub(crate) fn recover_plugin(&self, id: &str, rule: Option<&str>, cwd: &Path) {
        if rule.is_some_and(facade_rules::uses_folder_plugin)
            && !folder::find(&self.folders, id)
                .is_some_and(|run| run.join(facade_rules::AGY_PLUGIN_ROOT).is_dir())
        {
            self.plugins.used(id, cwd);
        }
        // START-39: an older Kiro run still holds its private projection, not the shared entry.
        if rule == Some("kiro-cli")
            && folder::find(&self.folders, id).is_some_and(|run| projection::has_record(&run))
        {
            return;
        }
        let program = self.held.facade_mcp();
        let facade = self.held.facade_launcher();
        if let Some(entry) = rule.and_then(|rule| {
            facade_rules::project_entry(rule, &program.to_string_lossy(), &facade.to_string_lossy())
        }) {
            self.entries.recovered(id, cwd, &entry);
        }
    }

    /// Has run `id` in `cwd` use its project entry, adding it where it is missing. Rules checked
    /// the file as they composed the launch; where it changed since, or cannot be written, the run
    /// has no Facade tools, which its launch notes and the daemon log say. Returns whether the
    /// run has the entry. Blocking.
    pub(crate) fn hold_entry(
        &self,
        id: &str,
        cwd: &Path,
        entry: &facade_rules::ProjectEntry,
    ) -> bool {
        let Err(why) = self.entries.hold(id, cwd, entry) else {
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

    /// Drops a run's plugin and project entry references, and removes an unused plugin or entry
    /// where it remains ours. Blocking file work holds only the plugin or entry lock.
    pub(crate) fn plugin_released(&self, id: &str) {
        self.plugins.released(id);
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

    /// Cleans plugins, and puts back project entry files, that no recovered run uses. Blocking,
    /// with the plugin or entry lock held during changes.
    pub(crate) fn let_go_of_unused_plugins(&self) {
        self.plugins.unused();
        self.entries.unused();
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
    pub(crate) fn recovered_grok_editor(&self, id: &str) -> Option<crate::grok_editor::Editor> {
        let run = facade_rules::run_folder(&self.folders, id)?;
        let editor = crate::grok_editor::Editor::for_run(&run)?;
        editor.recover();
        Some(editor)
    }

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
                && facade_rules::read_session_file(&file) == facade_rules::SessionFile::NoSession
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

pub(super) fn shown_command(
    launch: &StartCommand<String>,
    env: &BTreeMap<String, String>,
    credential: Option<&str>,
) -> Option<String> {
    let mut shown = display_command(
        &launch.program,
        &launch.args,
        env,
        Path::new(&launch.folder),
    )?;
    if let Some(credential) = credential {
        shown = shown.replace(credential, "<redacted>");
    }
    Some(shown)
}

/// `why`, a reason the run was not given its tools, on one line and without the run's credential,
/// for its launch notes and the daemon log.
fn redacted(why: &str, credential: &str) -> String {
    why.replace(credential, "<redacted>")
        .replace(['\r', '\n'], " ")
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

fn with_tools(
    program: &Path,
    composed: Option<CommandLine>,
    without_tools: impl FnOnce() -> Option<CommandLine>,
) -> Option<CommandLine> {
    let mut command_line = composed?;
    if command_line.tools == facade_rules::Tools::Injected && !program.is_file() {
        // START-36: Kiro can select the managed profile only when we can supply its entry.
        if command_line
            .project_entry
            .as_ref()
            .is_some_and(|entry| entry.format() == facade_rules::EntryFormat::Whole)
        {
            command_line = without_tools()?;
        }
        command_line.tools_config = None;
        command_line.project_entry = None;
        command_line.tools = facade_rules::Tools::NotGiven(format!(
            "there is no facade-mcp at {}",
            program.display()
        ));
    }
    Some(command_line)
}

/// START-21, START-30, SEC-23: a Muse batch wrapper cannot carry its per-run JSON. Refuse before
/// writing launch notes or sending the command to the keeper. The refusal needs no argument text.
#[cfg(windows)]
fn check_muse_launch(
    launch: &StartCommand<String>,
    env: &BTreeMap<String, String>,
    effort: facade_rules::MuseEffort,
    origin: facade_rules::LaunchOrigin,
) -> Result<(), ErrorBody> {
    use facade_base::programs::{is_batch_command, quoted_command};

    let cwd = Path::new(&launch.folder);
    if quoted_command(&launch.program, &launch.args, env, cwd).is_err() {
        if is_batch_command(&launch.program, env, cwd) {
            return Err(ErrorBody::new(
                Reason::Unsupported,
                "Muse's Windows batch wrapper runs through cmd.exe, which cannot pass Facade's per-run settings. Reinstall Muse with its installer or put muse-bin-<version>.exe on PATH.",
            ));
        }
        if effort == facade_rules::MuseEffort::Applied {
            return Err(muse_effort_error(
                facade_rules::MuseEffort::Unavailable,
                origin,
            ));
        }
    }
    Ok(())
}

async fn file_work<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ErrorBody> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ErrorBody::internal)?
        .map_err(ErrorBody::internal)
}

fn muse_effort_error(
    why: facade_rules::MuseEffort,
    origin: facade_rules::LaunchOrigin,
) -> ErrorBody {
    let (model, example, effort) = match origin {
        facade_rules::LaunchOrigin::Agent => ("model", "muse-ember-1.0", "effort"),
        facade_rules::LaunchOrigin::Person => ("--model", "--model muse-ember-1.0", "--effort"),
    };
    match why {
        facade_rules::MuseEffort::MissingModel => ErrorBody::invalid_argument(format!(
            "Muse sets effort per model, and Facade could not find which model this run uses. Pass {model} (for example {example}), or leave {effort} out to use Muse's own setting."
        )),
        facade_rules::MuseEffort::MissingSavedEffort => ErrorBody::new(
            Reason::Unsupported,
            format!(
                "Muse needs a saved effort in its settings to keep a per-run override. Set one once in Muse (for example, muse --effort low), or leave {effort} out to use Muse's own setting."
            ),
        ),
        _ => ErrorBody::new(
            Reason::Unsupported,
            format!(
                "This launch cannot set Muse's effort for one run. Leave {effort} out to use Muse's own setting."
            ),
        ),
    }
}

/// Starts a wrapper's program directly where possible, such as npm's shim of a Node script
/// (`facade_rules::direct_command`), found on the run's `PATH` from the launch folder.
async fn started_directly(
    rule: Option<&'static Rule>,
    mut launch: StartCommand<String>,
    env: &BTreeMap<String, String>,
) -> StartCommand<String> {
    let program = launch.program.clone();
    let env = env.clone();
    let cwd = PathBuf::from(&launch.folder);
    let direct = tokio::task::spawn_blocking(move || {
        let path = env_var(&env, "PATH");
        let file = facade_base::programs::on_path(&program, path, &cwd)?;
        let direct = facade_rules::direct_command(rule, &file, &env, &cwd);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A reason the run has no tools goes into its launch notes and the daemon log on one line,
    /// without the run's credential.
    #[test]
    fn a_reason_without_tools_never_shows_the_run_s_credential() {
        let credential = new_credential();
        let why = format!("the relay refused --run-credential {credential}\nin the project file");
        let shown = redacted(&why, &credential);
        assert!(!shown.contains(&credential), "{shown}");
        assert_eq!(
            shown,
            "the relay refused --run-credential <redacted> in the project file"
        );
    }

    /// SEC-42, START-39: a person's own Kiro agent stays in place and the refusal is recorded.
    #[test]
    fn a_person_s_kiro_agent_file_is_refused_with_a_launch_note() {
        let home = crate::test_folder::TestFolder::new("preparation-kiro-entry");
        let source = home.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), "facade").unwrap();
        let held = Arc::new(Held::open(&source.join("facade"), "test").unwrap());
        let runs = home.join("framework/runs");
        let preparation = Preparation::new(runs.clone(), held, mpsc::unbounded_channel().0);
        let run = runs.join("a1/run");
        std::fs::create_dir_all(&run).unwrap();
        let cwd = home.join("project");
        let entry = facade_rules::project_entry("kiro-cli", "facade-mcp", "facade").unwrap();
        let file = cwd.join(&entry.file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let theirs = "{ \"name\": \"facade\", \"prompt\": \"Check the build\" }\n";
        std::fs::write(&file, theirs).unwrap();
        assert!(!preparation.hold_entry("a1", &cwd, &entry));
        let notes = folder::launch_notes(&run).join("\n");
        assert!(
            notes.contains("Could not give this run Facade's tools"),
            "{notes}"
        );
        assert!(
            notes.contains("facade.json is the person's own Kiro agent file"),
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
            let home = crate::test_folder::TestFolder::new("preparation-muse-refusal");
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
        let rule = facade_rules::find("muse").unwrap().unwrap();
        let request = RunRequest {
            id: "a1",
            rule: Some(rule),
            words: &[],
            program: Some(wrapper.to_str().unwrap()),
            plain_program: "muse",
            inherited: BTreeMap::from([("PATH".into(), cwd.into())]),
            cwd,
            policy: facade_rules::LaunchPolicy {
                origin: facade_rules::LaunchOrigin::Person,
                unattended: true,
                yolo: None,
            },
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
        assert_eq!(error.data.reason, Reason::Unsupported);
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
        let home = crate::test_folder::TestFolder::new("preparation-linked-entry");
        let source = home.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), "facade").unwrap();
        let held = Arc::new(Held::open(&source.join("facade"), "test").unwrap());
        let runs = home.join("framework").join("runs");
        let preparation = Preparation::new(runs.clone(), held, mpsc::unbounded_channel().0);
        let run = runs.join("a1").join("run");
        std::fs::create_dir_all(&run).unwrap();
        let cwd = home.join("project");
        let entry = facade_rules::project_entry("devin", "facade-mcp", "facade").unwrap();
        let file = cwd.join(&entry.file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(home.join("their-config.json"), &file).unwrap();
        assert!(!preparation.hold_entry("a1", &cwd, &entry));
        let notes = folder::launch_notes(&run);
        assert!(
            notes.iter().any(|note| note
                .starts_with("Could not give this run Facade's tools because ")
                && note.contains("is a symbolic link")),
            "{notes:?}"
        );
        assert!(std::fs::symlink_metadata(&file).unwrap().is_symlink());
    }
}
