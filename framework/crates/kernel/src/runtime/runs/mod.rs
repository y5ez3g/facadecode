//! The runs: each CLI run Facade Framework starts, from its start or resume until it ends and is let
//! go.
//!
//! Two parts do the work, and this file joins them:
//!
//! - the keeper link talks to the keeper, which parents the CLIs; it keeps every run's terminal
//!   and its first exit until that exit is saved;
//! - the preparation composes a run's command line and environment, writes its run folder and
//!   project entry, and reads the session the CLI reports.
//!
//! What the keeper reports comes through the channel that [`Runs::new`] gives; a run's exit then
//! goes to the [`ExitSink`] it was started with.
//!
//! Locks: the run registry's before the pending starts' (both in the keeper link). Every other lock
//! here is a leaf, and this file never holds one while it calls either part.

mod keeper_link;
mod preparation;

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use facade_base::api_v1::{
    ApiVersion, Size,
    daemon::KeeperInfo,
    keeper::{HeldAgent, StartArgs},
};
use facade_base::model::agent::Stopper;
use facade_base::model::error::ErrorBody;
use facade_base::process::{ProcessExit, ProcessIdentity};
use facade_base::programs::Held;
use facade_base::service::blocking_in_place;
use facade_base::start::StartCommand;
use facade_base::terminal::PtyMaster;
use facade_kernel::catalog::Cli;
use facade_kernel::entries::Entry;
use facade_kernel::project::{ProjectEntry, Withdrawal};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::runtime::events::Reporter;
use crate::runtime::{Launch, RunId};
use keeper_link::{KeeperLink, RecordedExit};
use preparation::Preparation;

pub(crate) use keeper_link::{KeeperOnly, Reservation};
pub(crate) use preparation::{FirstRead, Follower, RunFiles, SessionReport, note_automatic_trust};

/// Where a run's exit goes, and where the run reports, both made before it starts.
#[derive(Clone)]
pub(crate) struct RunLinks {
    pub(crate) exit: ExitSink,
    pub(crate) events: Reporter,
}

/// Takes a run's first exit. Called with no lock held.
pub(crate) type ExitSink = Arc<dyn Fn(RunExit) + Send + Sync>;

/// A run's exit as its agent's actor takes it.
#[derive(Clone)]
pub(crate) struct RunExit {
    /// The agent's number for the run that ended.
    pub(crate) run: u64,
    pub(crate) exit: ProcessExit,
    /// A stop ended the run.
    pub(crate) stopped: bool,
    /// Who asked for the stop, where known (LIFE-15).
    pub(crate) stopped_by: Option<Stopper>,
}

/// A keeper acknowledgment tied to the exact run that it was asked to stop.
pub(crate) struct StopAccepted {
    pub(crate) id: String,
    pub(crate) run: u64,
    pub(crate) caller: Option<Stopper>,
    /// An older Keeper acknowledges its stop on the link only. Save that positive evidence.
    pub(crate) save_creator_stop: Option<ProcessIdentity>,
}

/// What the keeper reports.
pub(crate) enum RunEvent {
    /// Ordered with the keeper's exit frames on the same connection.
    StopAccepted(StopAccepted),
    /// The keeper reported a run's exit.
    Exited { id: String, exit: ProcessExit },
}

/// A run ready for the keeper.
pub(crate) struct PreparedRun {
    /// The keeper's command line, including arguments private to this run.
    launch: StartCommand<String>,
    /// The running platform's display command with injected credentials removed.
    pub(crate) launch_command: Option<String>,
    pub(crate) env: BTreeMap<String, String>,
    /// The CLI reports its session to its run folder.
    pub(crate) captures: bool,
    pub(crate) tools: ToolsGiven,
    /// Where the CLI reads an existing server it uses for the run.
    pub(crate) tools_config: Option<PathBuf>,
    /// The run's folder and what goes in it.
    pub(crate) files: RunFiles,
    /// The `facade` server the runs in the run's folder share in a project MCP file.
    pub(crate) project_entry: Option<ProjectEntry>,
    /// What the run loses where that entry cannot be added.
    pub(crate) withdrawal: Withdrawal,
    pub(crate) session_entry: Option<ProjectEntry>,
    /// Whether the run is the agent's first or a resume.
    pub(crate) kind: RunKind,
    credential_digest: Option<[u8; 32]>,
}

#[cfg(any(test, feature = "test-support"))]
impl PreparedRun {
    /// A run that a test starts on a terminal of its own.
    pub(crate) fn of_test(kind: RunKind, tools: ToolsGiven) -> PreparedRun {
        PreparedRun {
            launch: StartCommand::from_words(Vec::new(), String::new()),
            launch_command: None,
            env: BTreeMap::new(),
            captures: false,
            tools,
            tools_config: None,
            files: RunFiles::default(),
            project_entry: None,
            withdrawal: Withdrawal::default(),
            session_entry: None,
            kind,
            credential_digest: None,
        }
    }
}

/// How a run's CLI was given Facade Framework's tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolsGiven {
    /// Not given: the CLI has no rule, or its rule gives none.
    #[default]
    NotInjected,
    /// Given: the CLI starts Facade Framework's MCP server.
    Injected,
    /// Its rule gives them, but Facade Framework could not; the log says why.
    NotGiven,
}

/// Whether a run is the agent's first run or a resume of it. A start that continues a session is
/// still the agent's first run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunKind {
    Start,
    Resume,
}

/// A run the keeper started.
pub(crate) struct StartedRun {
    pub(crate) process: ProcessIdentity,
    /// The terminal's master side; the runs keep a copy.
    pub(crate) master: PtyMaster,
    pub(crate) credential_digest: Option<[u8; 32]>,
}

/// The verifier saved with a run, tied to the process it was saved for.
#[derive(Clone, PartialEq, Eq)]
pub struct RunCredential {
    pub digest: [u8; 32],
    pub process: ProcessIdentity,
}

impl fmt::Debug for RunCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunCredential")
            .field("process", &self.process)
            .finish_non_exhaustive()
    }
}

/// Why what runs keeps the daemon from exiting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Busy {
    /// Runs are being handed to a keeper that was started for them.
    HandingOver,
    /// The run of this agent ended, and this build cannot read the agent's record.
    UnreadableRecord(String),
    /// A CLI is running.
    Running,
    /// A run ended, and its exit is being saved or its last output read.
    Ending,
    /// The keeper is being started, or a start is under way.
    Starting,
}

impl fmt::Display for Busy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Busy::HandingOver => f.write_str("runs are being handed to the keeper"),
            Busy::UnreadableRecord(id) => write!(
                f,
                "this build cannot read the record of {id}, so its exit cannot be saved; its run \
                 is kept"
            ),
            Busy::Running => f.write_str("an agent is running"),
            Busy::Ending => {
                f.write_str("an exit is being saved or its terminal output is draining")
            }
            Busy::Starting => f.write_str("the keeper is being started or a start is waiting"),
        }
    }
}

/// Why the environment of an agent's CLI cannot be given to another agent.
#[derive(Debug)]
pub enum EnvironmentError {
    NotRunning,
    /// The system will not say what the CLI started with.
    Unreadable(std::io::Error),
}

impl fmt::Display for EnvironmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvironmentError::NotRunning => f.write_str("its CLI is not running"),
            EnvironmentError::Unreadable(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for EnvironmentError {}

/// The installed run identified by a relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunIdentity {
    pub agent_id: String,
    pub process: ProcessIdentity,
    pub run: RunId,
}

/// The keeper found at daemon startup.
pub(crate) enum FoundKeeper {
    Absent,
    /// A keeper accepted this daemon: its build and the runs it holds.
    Connected {
        build: String,
        held: Vec<HeldAgent>,
    },
}

/// The runs and the keeper behind them.
pub(crate) struct Runs {
    link: Arc<KeeperLink>,
    preparation: Preparation,
}

impl Runs {
    /// The runs of the Facade home `home`, and what the keeper reports of them, for
    /// [`Runs::confirm_stop`] and [`Runs::record_exit`].
    pub(crate) fn new(home: &Path, held: Arc<Held>) -> (Runs, mpsc::UnboundedReceiver<RunEvent>) {
        let (events, reports) = mpsc::unbounded_channel();
        let runs = Runs {
            link: KeeperLink::new(home.to_path_buf(), events),
            preparation: Preparation::new(home.to_path_buf(), held),
        };
        (runs, reports)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) async fn connect_test_keeper(
        &self,
    ) -> tokio::io::BufReader<facade_base::sockets::ServerSocket> {
        self.link.connect_test_keeper().await
    }

    /// Run `number` of agent `id` on a test's terminal, as though the keeper had just started it.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn start_on(
        &self,
        id: &str,
        number: u64,
        master: PtyMaster,
        links: RunLinks,
    ) -> StartedRun {
        self.link.start_on(id, number, master, links)
    }

    /// Finds the keeper that started this daemon, waiting up to 10 seconds for it to accept.
    pub async fn find_keeper_at_startup(
        &self,
        startup: &facade_base::startup::DaemonProgress,
    ) -> anyhow::Result<FoundKeeper> {
        self.link.find_at_startup(startup).await
    }

    /// Keeps the keeper link for the daemon's life, in a task of its own: hands the startup
    /// keeper every terminal it lacks first.
    pub fn serve_keeper(&self) {
        self.link.serve();
    }

    /// Counts a start from now until its run is registered or it fails; the keeper link counts as
    /// busy meanwhile.
    pub fn reserve_start(&self) -> Reservation {
        self.link.reserve_start()
    }

    /// Takes out of `env` what a run of any CLI added for itself (START-57). Blocking.
    pub fn restore_environment(&self, env: &mut BTreeMap<String, String>) {
        self.preparation.restore_environment(env);
    }

    /// The environment that a launch by agent `id`, whose CLI is `cli`, starts with (START-41,
    /// START-57). Blocking.
    pub fn environment_for_child(
        &self,
        id: &str,
        cli: Option<&Cli>,
    ) -> Result<BTreeMap<String, String>, EnvironmentError> {
        let read = self.environment_of(id);
        let read = read.map_err(EnvironmentError::Unreadable)?;
        let read = read.ok_or(EnvironmentError::NotRunning)?;
        Ok(self.preparation.creator_environment(read, cli))
    }

    /// Checks that `program`, which `entry` starts, is a version its rule supports.
    pub async fn check_version(
        &self,
        entry: &Entry,
        program: &str,
        folder: &str,
        env: &BTreeMap<String, String>,
        args: &[String],
        budget: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let preparation = &self.preparation;
        preparation
            .check_version(entry, program, folder, env, args, budget)
            .await
    }

    /// Composes the command line and environment of a run of agent `id`, with its private relay.
    pub(crate) async fn prepare(
        &self,
        id: &str,
        launch: &Launch<'_>,
        kind: RunKind,
    ) -> Result<PreparedRun, ErrorBody> {
        self.preparation.prepare(id, launch, kind).await
    }

    /// For a resume: removes the agent's earlier run folders, then creates this run's. Blocking.
    pub fn replace_folders(&self, id: &str, prepared: &PreparedRun) -> Result<(), ErrorBody> {
        self.preparation.replace_folders(id, prepared)
    }

    /// Has the keeper start run `number` of agent `id` and registers it before returning. An exit
    /// reported meanwhile goes to `links`. A start that fails takes its run folder with it.
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        &self,
        reservation: Reservation,
        id: &str,
        number: u64,
        prepared: &mut PreparedRun,
        cols: u16,
        rows: u16,
        links: RunLinks,
    ) -> Result<StartedRun, ErrorBody> {
        facade_base::perf_mark!("c4.run.ready", id, number);
        if let Some(entry) = &prepared.project_entry {
            // On a resume, the previous run's release has already taken the entry out where no
            // other run used it; this run's hold puts it back.
            let cwd = Path::new(&prepared.launch.folder);
            if !blocking_in_place(|| self.preparation.hold_entry(id, cwd, entry)) {
                prepared.tools = ToolsGiven::NotGiven;
                prepared.credential_digest = None;
                // SEC-42: an entry we refused must not receive a run credential.
                // START-36: the file may have changed after composition. Without the entry, a CLI
                // that takes its profile from it starts without selecting the profile or reporting
                // its session.
                let (args, env) = (&mut prepared.launch.args, &mut prepared.env);
                if prepared.withdrawal.apply(args, env) {
                    prepared.captures = false;
                    prepared.launch_command =
                        preparation::shown_command(&prepared.launch, &prepared.env, None);
                }
            }
        }
        if let Some(entry) = &prepared.session_entry {
            // LIFE-48: a hook conflict never removes the independent MCP entry or launch ID.
            let cwd = Path::new(&prepared.launch.folder);
            blocking_in_place(|| self.preparation.hold_entry(id, cwd, entry));
        }
        let (command, cwd) = prepared.launch.clone().into_words();
        let args = StartArgs {
            agent_id: id.to_string(),
            command,
            env: prepared.env.clone(),
            cwd,
            size: Size {
                cols: cols.max(2),
                rows: rows.max(1),
            },
        };
        facade_base::perf_mark!("c4.keeper.asked", id, number);
        let launched = self
            .link
            .send_start(
                reservation,
                id,
                number,
                args,
                links,
                prepared.kind,
                prepared.credential_digest,
            )
            .await;
        if launched.is_err() {
            self.preparation.release_project_files(id);
        } else {
            facade_base::perf_mark!("c4.keeper.started", id, number);
        }
        match &launched {
            Ok(_) => {}
            Err(_) if prepared.kind == RunKind::Start => self.preparation.remove_folders(id),
            Err(_) => self.preparation.retire_run_files(id),
        }
        launched
    }

    /// Run `number` of agent `id` is saved, installed and listed: its credential counts now.
    pub fn installed(&self, id: &str, number: u64) {
        self.link.installed(id, number);
    }

    /// Whether an installed run that ended is still held, its exit being saved or its last output
    /// read.
    pub fn holds_ended(&self) -> bool {
        self.link.holds_ended()
    }

    /// Verifies a relay credential, waiting for its run to be installed if it is starting.
    pub async fn verify_credential(
        &self,
        credential: &str,
    ) -> Result<Option<RunIdentity>, ErrorBody> {
        self.link.verify_credential(credential).await
    }

    /// Asks the keeper to stop agent `id`'s run, waiting up to 10 seconds for a ready keeper.
    /// Returns whether it was still running.
    pub async fn stop(
        &self,
        id: &str,
        run: u64,
        caller: Option<Stopper>,
        by_creator: bool,
    ) -> Result<bool, ErrorBody> {
        self.link.stop(id, run, caller, by_creator).await
    }

    /// Whether the keeper could still be stopping this generation, including after a lost reply.
    pub fn stop_in_progress(&self, id: &str, run: u64) -> bool {
        self.link.stop_in_progress(id, run)
    }

    pub fn confirm_stop(&self, stop: StopAccepted) {
        self.link.confirm_stop(stop);
    }

    pub fn creator_stopped(&self, id: &str, recovered: Option<&ProcessIdentity>) -> bool {
        self.link.creator_stopped(id, recovered)
    }

    /// Records a run's first exit and hands it to the run's [`ExitSink`] once no lock is held.
    pub fn record_exit(&self, id: &str, exit: ProcessExit) {
        match self.link.record_exit(id, exit) {
            RecordedExit::Unknown => facade_base::log::write(
                "daemon",
                "warn",
                &format!("an exit was reported for unknown agent {id}"),
            ),
            RecordedExit::Dropped => self.preparation.release_project_files(id),
            RecordedExit::Repeated | RecordedExit::Kept => {}
        }
    }

    /// Waits until agent `id`'s ended run is let go of. Returns false where it is not by `deadline`.
    pub async fn ended_run_released(&self, id: &str, deadline: tokio::time::Instant) -> bool {
        let released = self.link.ended_run_released(id, deadline).await;
        if released {
            self.preparation.release_project_files(id);
        }
        released
    }

    /// Lets go of agent `id`'s run once its exit is saved and its output drained, and of the
    /// files in its project where it was the last run to use them. Reports whether it released a run.
    pub fn release(&self, id: &str) -> bool {
        // Retire the exited run's workspace profile before the keeper path releases a resume.
        blocking_in_place(|| self.preparation.retire_run_files(id));
        if !self.link.release(id) {
            return false;
        }
        self.preparation.release_project_files(id);
        true
    }

    /// Stops a run whose agent could not be listed or saved; it goes with its exit.
    pub fn abandon(&self, id: &str) {
        self.link.abandon(id);
    }

    /// Agent `id` was removed: its run is let go of now if it ended, else when it ends.
    pub fn remove(&self, id: &str) {
        if self.link.remove(id) {
            self.preparation.release_project_files(id);
        }
    }

    /// Reads agent `id`'s session file once: the session it reports, or None where it reports none.
    pub async fn read_session(&self, id: &str) -> Option<Option<String>> {
        self.preparation.read_session(id).await
    }

    /// Notes recorded in the current run's private folder.
    pub async fn launch_notes(&self, id: &str) -> Vec<String> {
        self.preparation.launch_notes(id).await
    }

    /// Finds the current run's session report path. Blocking.
    pub fn session_report_path(&self, id: &str) -> Option<PathBuf> {
        self.preparation.session_report_path(id)
    }

    /// Whether the CLI reported a session whose saved file is not there yet.
    pub async fn has_unsaved_session(&self, id: &str) -> bool {
        self.preparation.has_unsaved_session(id).await
    }

    /// Whether agent `id`'s CLI reports its session to its run folder.
    pub fn captures(&self, id: &str) -> bool {
        self.preparation.captures(id)
    }

    /// Deletes agent `id`'s run folders.
    pub fn remove_folders(&self, id: &str) {
        self.preparation.remove_folders(id);
    }

    /// The environment agent `id`'s running CLI started with. `Ok(None)` where it is not running;
    /// an error where the system will not say. Blocking.
    pub fn environment_of(&self, id: &str) -> std::io::Result<Option<BTreeMap<String, String>>> {
        match self.link.running_process(id) {
            Some(process) => facade_base::unix_process::environment(&process),
            None => Ok(None),
        }
    }

    /// Why the runs keep the daemon from exiting, if they do.
    pub fn busy(&self) -> Option<Busy> {
        self.link.busy()
    }

    /// The keeper's process ID and build.
    pub fn keeper_info(&self) -> Option<KeeperInfo> {
        self.link.keeper_info()
    }

    /// The selected API version of the last keeper to reconcile with this daemon.
    pub fn keeper_api_version(&self) -> Option<ApiVersion> {
        self.link.keeper_api_version()
    }

    /// Recovery: takes back from the startup keeper the terminal of a run it holds.
    pub async fn take_back(&self, held: &HeldAgent) -> Result<PtyMaster, ErrorBody> {
        self.link.take_back(held).await
    }

    /// Recovery: registers a run taken back for a readable agent record, under run `number`, with
    /// `exit` where the record has one.
    #[allow(clippy::too_many_arguments)]
    pub fn register_recovered(
        &self,
        held: &HeldAgent,
        master: &PtyMaster,
        exit: Option<ProcessExit>,
        number: u64,
        rule: Option<&str>,
        cwd: &Path,
        links: RunLinks,
        stopped_by: Option<Stopper>,
    ) -> std::io::Result<()> {
        let running = exit.is_none();
        self.link
            .register_recovered(held, master, exit, number, links, stopped_by)?;
        if running {
            self.preparation
                .recover_project_files(&held.agent_id, rule, cwd);
        }
        Ok(())
    }

    /// Restores the saved verifier only for the active run recovered from this keeper entry.
    pub fn restore_credential(
        &self,
        held: &HeldAgent,
        number: u64,
        credential: RunCredential,
    ) -> bool {
        self.link.restore_credential(held, number, credential)
    }

    /// Recovery: a run only the keeper holds is held as it is where its record cannot be read, and
    /// stopped where it has none.
    pub async fn take_keeper_only(
        &self,
        held: HeldAgent,
        record: KeeperOnly,
    ) -> Result<(), ErrorBody> {
        self.link.take_keeper_only(held, record).await
    }

    /// Recovery: deletes the run folders of agents not in `kept`. Blocking.
    pub fn delete_folders_without_records(&self, kept: &HashSet<String>) {
        self.preparation.delete_folders_without_records(kept);
    }

    /// After recovery: retires what an earlier version placed, and puts back the project entry
    /// file, in each folder no run uses any more.
    pub fn release_unused_project_files(&self) {
        self.preparation.release_unused_project_files();
    }

    pub fn project_restore_warnings(&self) -> Vec<String> {
        self.preparation.project_restore_warnings()
    }
}

fn credential_digest(credential: &str) -> [u8; 32] {
    Sha256::digest(credential.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runs of the Facade home `home`, with no keeper.
    fn runs(home: &Path) -> Runs {
        let source = home.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("facade"), "facade").unwrap();
        let held = Arc::new(Held::open(&source.join("facade"), "test").unwrap());
        Runs::new(home, held).0
    }

    #[test]
    fn a_cli_that_does_not_run_gives_no_environment() {
        let home = facade_base::test_support::TestFolder::new("runs-environment");
        let why = runs(&home).environment_for_child("a1", None).unwrap_err();
        assert_eq!(why.to_string(), "its CLI is not running");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn verifying_a_relay_credential_uses_the_daemon_runtime() {
        let home = facade_base::test_support::TestFolder::new("runs-verify-credential");
        let result = runs(&home)
            .verify_credential("unknown-test-credential")
            .await
            .unwrap();
        assert!(result.is_none());
    }
}
