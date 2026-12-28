//! Manages agents and their CLI runs. A [`Runtime`] manages one Facade home. Each agent has an
//! [`Agent`] handle and each run has its own stream of [`Events`]. The [`Ledger`] tracks messages
//! during delivery.
//!
//! `runs` prepares a run, has the keeper start it and holds it until it is let go. `agent` holds a
//! running CLI's terminal and screen, types into it and reads its state. This file joins them:
//! every launch, a start and a resume alike, goes through [`Runtime::launch`]. It follows each
//! installed run to its end: it reports the exit once, and lets go of the run once that exit is
//! saved and the last output read. `recovery` brings back the agents of the daemon before.
//!
//! A daemon starts by [`Runtime::connect`], [`Connected::open`], [`Recovery::recover`] and
//! [`KeeperReports::serve`]. Each step gives what the next one takes, and can be taken once. An
//! agent can start as soon as there is a [`Runtime`]: that no client asks for one before the
//! recovery is over is the daemon's part (ARCH-18).
//!
//! For both [`Started`] and [`Recovered`], the daemon saves the facts before installation. It then
//! installs the run, lists the agent and calls [`Installed::mark_listed`]. A [`RunId`]
//! distinguishes successive runs of the same agent. Calls for an ended run have no effect.
//!
//! [`Started`], [`PromptHold`] and [`Seat`] ask something of the keeper or of the agent as they are
//! dropped: that happens within the daemon's tokio runtime.
//!
//! The list of installed agents is a leaf lock. No lock is held while an agent, the keeper or the
//! ledger is called.

mod agent;
mod catalog;
mod events;
pub mod ledger;
mod recovery;
mod runs;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::api_v1::daemon::KeeperInfo;
use facade_base::api_v1::keeper::HeldAgent;
use facade_base::api_v1::{ApiVersion, Size};
use facade_base::install::HeldPrograms;
use facade_base::key_input::MAX_INPUT_BYTES;
use facade_base::model::agent::{AttachmentInfo, ManagedAgentState, Stopper};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::DeliveryFailure;
use facade_base::model::terminal::TerminalColors;
use facade_base::process::{ProcessExit, ProcessIdentity};
use facade_base::startup::DaemonProgress;
use facade_base::task::blocking_in_place;
use facade_base::terminal::PtyMaster;
use facade_base::test_points::{gate_for_test, mark_for_test};
use facade_kernel::interface::Cli;
use facade_kernel::interface::history::SavedSession;
use facade_screen::LastLines;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use agent::{
    ActorStart, AgentCommand, AgentHandle, FIRST_RUN, Input, InputRejection, Kept, MessageTyping,
    ScreenStart, Screens, StateStart, viewer_channel, viewer_channel_with_exit,
};
use events::Reporter;
use ledger::Ledger;
use runs::{
    ExitSink, FirstRead, Follower, FoundKeeper, PreparedRun, Reservation, RunEvent, RunExit, Runs,
    SessionReport,
};

pub use agent::{
    Incident, Inspection, MAX_START_TIME, Refusal, StartSlot, Status, Submission, ToolsConnection,
    Trouble, Typing, ViewerChange, ViewerReceiver, ViewerSnapshot,
};
pub use events::{EndCause, Event, Events, Receipt, RunEnd, RunId};
pub use recovery::{
    DaemonEnd, KeeperReports, KnownAgent, KnownAgents, Recovered, RecoveredFacts, RecoveredRun,
    Recovery, SavedRun,
};
pub use runs::{
    EnvironmentError, ProgramRequest, ResolvedProgram, RunCredential, RunIdentity, RunRequest,
};

/// How long a stop waits for the exit, the keeper's request and its hang-up grace included.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a resume or a removal waits until the ended run is over.
const RUN_OVER_TIMEOUT: Duration = Duration::from_secs(30);
/// How often [`Runtime::close`] looks again.
const CLOSE_RECHECK: Duration = Duration::from_millis(20);

fn log(level: &str, message: &str) {
    facade_base::log::write("daemon", level, message);
}

/// All that runs in one Facade home. A copy is the same runtime.
#[derive(Clone)]
pub struct Runtime(Arc<Home>);

struct Home {
    runs: Runs,
    screens: Screens,
    /// The account of the messages being delivered.
    ledger: Arc<dyn Ledger>,
    /// The installed agents, for a takeover.
    agents: Mutex<BTreeMap<String, AgentHandle>>,
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Runtime")
    }
}

/// The keeper found as a daemon starts.
#[derive(Clone, Debug)]
pub struct Keeper {
    /// The keeper's build ID.
    pub build: String,
    /// The agents whose runs it holds.
    pub agents: Vec<String>,
}

/// A Facade home whose keeper was looked for, before anything is taken back or started in it.
#[must_use]
pub struct Connected {
    runs: Runs,
    screens: Screens,
    keeper: Option<Keeper>,
    /// The runs the keeper holds.
    held: Vec<HeldAgent>,
    reports: mpsc::UnboundedReceiver<RunEvent>,
}

impl Connected {
    /// The Facade home `home`, with no keeper yet.
    fn new(home: &Path, programs: Arc<HeldPrograms>) -> Connected {
        let (runs, reports) = Runs::new(home, programs);
        Connected {
            runs,
            screens: Screens::new(home.join("framework").join("screens")),
            keeper: None,
            held: Vec::new(),
            reports,
        }
    }

    /// Returns the keeper found at daemon startup, if any.
    pub fn keeper(&self) -> Option<&Keeper> {
        self.keeper.as_ref()
    }

    /// The runtime, and what brings back the agents of the daemon before. `ledger` is the account
    /// of the messages for as long as this daemon runs.
    pub fn open(self, ledger: Arc<dyn Ledger>) -> (Runtime, Recovery) {
        let runtime = Runtime(Arc::new(Home {
            runs: self.runs,
            screens: self.screens,
            ledger,
            agents: Mutex::default(),
        }));
        let recovery = Recovery {
            runtime: runtime.clone(),
            held: self.held,
            reports: self.reports,
        };
        (runtime, recovery)
    }
}

/// The run request, terminal size and colors, and startup slot for a launch.
pub struct LaunchRequest<'a> {
    /// The request describing what to run.
    pub run: RunRequest<'a>,
    /// The size of the run's terminal.
    pub size: Size,
    /// The colors its screen answers color queries with. None leaves a resumed screen's in use.
    pub colors: Option<TerminalColors>,
    /// Its place among the launches this machine starts at once, given back once it started
    /// (START-63).
    pub slot: StartSlot,
}

impl Runtime {
    /// Finds the keeper of the Facade home `home`, within `startup`'s time.
    ///
    /// All that the runtime starts from then on belongs to `home`, whatever this process's
    /// `FACADE_HOME` is, and a copy of this process's environment as it is now stands for the
    /// daemon's own. `home` is taken as written, as the names of its sockets are.
    pub async fn connect(
        home: &Path,
        programs: Arc<HeldPrograms>,
        startup: &DaemonProgress,
    ) -> anyhow::Result<Connected> {
        let mut connected = Connected::new(home, programs);
        match connected.runs.find_keeper_at_startup(startup).await? {
            FoundKeeper::Absent => {}
            FoundKeeper::Connected { build, held } => {
                let agents = held.iter().map(|run| run.agent_id.clone()).collect();
                connected.keeper = Some(Keeper { build, agents });
                connected.held = held;
            }
        }
        Ok(connected)
    }

    /// Takes out of `env` what a run of any CLI added for itself, before a launch uses it. What
    /// that run's CLI entry set or removed gets the daemon's own value (START-57). A later change
    /// from the invoking shell, including unsetting a variable, stays. Blocking.
    pub fn restore_environment(&self, env: &mut BTreeMap<String, String>) {
        self.0.runs.restore_environment(env);
    }

    /// Resolves `request` to a [`ResolvedProgram`] for use in a [`RunRequest`].
    /// [`ProgramRequest::command`] supplies `command`. Rejects arguments that managed runs cannot
    /// use and CLI versions that the driver does not support (START-68). The CLI may still start if
    /// the version check times out. The limit is two seconds, or `left` if it is shorter.
    pub fn resolve(
        &self,
        request: ProgramRequest<'_>,
        command: Vec<String>,
        left: Option<Duration>,
    ) -> Result<ResolvedProgram, ErrorBody> {
        blocking_in_place(|| self.0.runs.resolve(request, command, left))
    }

    /// Counts a start from now until its run is started or it fails: the runtime is busy meanwhile.
    pub fn reserve_start(&self) -> StartReservation {
        StartReservation {
            runtime: self.clone(),
            reserved: self.0.runs.reserve_start(),
        }
    }

    /// The one way a run starts, an agent's first and a resume alike: compose it, wait for a ready
    /// keeper, write its files, and have the keeper start it. A launch that fails before it writes
    /// leaves everything as it was. From then on, what it wrote is taken back here, whatever
    /// failed.
    async fn launch(
        &self,
        reserved: Reservation,
        id: &str,
        launch: LaunchRequest<'_>,
        of: RunOf,
    ) -> Result<Started, ErrorBody> {
        let runs = &self.0.runs;
        let size = launch.size;
        let first = matches!(of, RunOf::New { .. });
        let mut prepared = blocking_in_place(|| runs.prepare(id, &launch.run))?;
        reserved.wait_for_keeper().await?;
        let start = async move {
            blocking_in_place(|| runs.write_files(id, &mut prepared))?;
            let (number, commands) = match &of {
                RunOf::New { commands, .. } => (FIRST_RUN, commands.clone()),
                RunOf::Resumed(agent) => (agent.next_run(size).await?, agent.handle.mailbox()),
            };
            let (reporter, events) = Reporter::new(RunId(number));
            let (sink, exit) = exit_sink(commands);
            let started = runs
                .start(reserved, id, number, &prepared, size, sink)
                .await?;
            Ok(Started {
                runtime: self.clone(),
                facts: StartedFacts {
                    process: started.process,
                    credential_digest: started.credential_digest,
                    launch_command: prepared.launch_command.clone(),
                },
                run: Some(NewRun {
                    number,
                    of,
                    rule: launch.run.program.cli().map(|cli| cli.name().to_owned()),
                    session: launch.run.session.map(str::to_owned),
                    size,
                    colors: launch.colors,
                    slot: launch.slot,
                    allow_auto_trust: launch.run.yolo && launch.run.unattended,
                    master: started.master,
                    prepared,
                    reporter,
                    events,
                    exit,
                }),
                id: id.to_owned(),
            })
        };
        start.await.inspect_err(|_: &ErrorBody| {
            blocking_in_place(|| runs.take_back_files(id, first));
        })
    }

    /// Whose run a relay's `credential` is of, waiting for the run to be listed if it is starting.
    /// None where nothing knows the credential.
    pub async fn verify_credential(
        &self,
        credential: &str,
    ) -> Result<Option<RunIdentity>, ErrorBody> {
        self.0.runs.verify_credential(credential).await
    }

    /// Waits up to 10 seconds in total for runs already starting. Stops waiting for a run when its
    /// agent is listed, its start fails or is canceled, or the run ends. Later starts do not extend
    /// the wait.
    pub async fn starts_settled(&self) {
        self.0.runs.starts_settled().await;
    }

    /// Whether a registered run, a pending start, keeper startup or a handover to the keeper
    /// prevents an idle exit.
    pub fn busy(&self) -> bool {
        self.0.runs.busy()
    }

    /// Returns the ID of an agent whose run has ended but whose record this build cannot read. The
    /// daemon cannot save the exit, so the run stays registered.
    pub fn unreadable_record(&self) -> Option<String> {
        self.0.runs.unreadable_record()
    }

    /// Whether a screen is being written to its files.
    pub fn writing_screens(&self) -> bool {
        agent::screen_writes() > 0
    }

    /// The process ID and build of the keeper connected last, also while it is away.
    pub fn keeper(&self) -> Option<KeeperInfo> {
        self.0.runs.keeper_info()
    }

    /// The API version selected with the last keeper that told this daemon which runs it holds.
    pub fn keeper_api_version(&self) -> Option<ApiVersion> {
        self.0.runs.keeper_api_version()
    }

    /// The project files that could not be put back.
    pub fn project_restore_warnings(&self) -> Vec<String> {
        self.0.runs.project_restore_warnings()
    }

    fn installed(&self) -> Vec<AgentHandle> {
        self.0.agents.lock().unwrap().values().cloned().collect()
    }

    /// A newer Facade Framework takes over: no agent begins another paste from now on. Gives the
    /// pastes that had begun.
    pub async fn pause_pastes(&self) -> BegunPastes {
        let mut begun = Vec::new();
        for agent in self.installed() {
            let (reply, settled) = oneshot::channel();
            if agent.send(AgentCommand::SettlePaste { reply }).await {
                begun.push(settled);
            }
        }
        BegunPastes(begun)
    }

    /// A newer Facade Framework takes over: every agent stops reading its terminal, so that the
    /// next daemon reads on. Returns whether each did by `deadline`, or had ended.
    pub async fn quiesce(&self, deadline: Instant) -> bool {
        let mut all_quiet = true;
        for agent in self.installed() {
            let (reply, quiet) = oneshot::channel();
            let quieted = agent.send(AgentCommand::Quiesce { reply }).await
                && matches!(tokio::time::timeout_at(deadline, quiet).await, Ok(Ok(())));
            all_quiet &= quieted || agent.exit().borrow().is_some();
        }
        all_quiet
    }

    /// Before the daemon ends: waits until no screen is being written and every run the keeper
    /// reported as ended is let go. From then on no agent of this process writes its screen where
    /// that could be left out, whichever runtime the agent belongs to.
    pub async fn close(&self) {
        agent::stop_optional_checkpoints();
        while self.writing_screens() || self.0.runs.holds_ended() {
            tokio::time::sleep(CLOSE_RECHECK).await;
        }
    }
}

/// The pastes that had begun as [`Runtime::pause_pastes`] was called.
#[must_use = "how a begun paste ended is known only once it has settled"]
pub struct BegunPastes(Vec<oneshot::Receiver<()>>);

impl BegunPastes {
    /// Waits until each of them is settled, or until `deadline`.
    pub async fn wait_settled(self, deadline: Instant) {
        for settled in self.0 {
            let _ = tokio::time::timeout_at(deadline, settled).await;
        }
    }
}

/// A place among the starts the runtime counts. Dropping it gives the place up.
#[must_use = "the runtime is busy until this starts a run or is dropped"]
pub struct StartReservation {
    runtime: Runtime,
    reserved: Reservation,
}

impl StartReservation {
    /// Has the keeper start the first run of agent `id`, waiting up to 10 seconds for a ready
    /// keeper.
    pub async fn start(self, id: &str, launch: LaunchRequest<'_>) -> Result<Started, ErrorBody> {
        let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
        let of = RunOf::New { commands, mailbox };
        self.runtime.launch(self.reserved, id, launch, of).await
    }
}

/// Where a run started now reports its exit: to its actor at once, whether or not that exists yet,
/// and to whoever follows the run.
fn exit_sink(commands: mpsc::Sender<AgentCommand>) -> (ExitSink, watch::Receiver<Option<RunExit>>) {
    let (known, exit) = watch::channel(None);
    let sink: ExitSink = Arc::new(move |ended: RunExit| {
        let (commands, command) = (
            commands.clone(),
            AgentCommand::ProcessExited {
                run: ended.run,
                exit: ended.exit.clone(),
                stopped: ended.stopped,
                stopped_by: ended.stopped_by.clone(),
            },
        );
        tokio::spawn(async move {
            let _ = commands.send(command).await;
        });
        known.send_replace(Some(ended));
    });
    (sink, exit)
}

/// When `process` started, or now where the system will not say.
fn started_at(process: &ProcessIdentity) -> Instant {
    facade_base::process::started_at(process)
        .ok()
        .flatten()
        .map_or_else(Instant::now, agent::instant_of)
}

/// A run that the keeper started and nobody can find yet. It is saved, then installed. Dropping it
/// undoes it: the keeper stops the run, and an agent's first run takes its folders with it.
#[must_use = "dropping it stops the run"]
pub struct Started {
    runtime: Runtime,
    id: String,
    facts: StartedFacts,
    /// None once it is installed.
    run: Option<NewRun>,
}

/// What a daemon saves of a started run.
pub struct StartedFacts {
    /// The process ID and start time for this run.
    pub process: ProcessIdentity,
    /// The digest of the credential its relays give, where they give one.
    pub credential_digest: Option<[u8; 32]>,
    /// The command as people see it.
    pub launch_command: Option<String>,
}

struct NewRun {
    number: u64,
    of: RunOf,
    rule: Option<String>,
    session: Option<String>,
    size: Size,
    colors: Option<TerminalColors>,
    slot: StartSlot,
    allow_auto_trust: bool,
    master: PtyMaster,
    prepared: PreparedRun,
    reporter: Reporter,
    events: Events,
    exit: watch::Receiver<Option<RunExit>>,
}

/// Whose run it is. A start that continues a session is its agent's first run too.
enum RunOf {
    /// An agent's first run: its actor's mailbox, made before the run so that an early exit waits
    /// there.
    New {
        commands: mpsc::Sender<AgentCommand>,
        mailbox: mpsc::Receiver<AgentCommand>,
    },
    Resumed(Agent),
}

impl Started {
    /// Returns the facts that the daemon saves about the run.
    pub fn facts(&self) -> &StartedFacts {
        &self.facts
    }

    /// Installs the run, which is saved now. Where it cannot, the run is undone. Not to be given up
    /// midway: a resumed run would then stay with the keeper, neither installed nor undone.
    pub async fn install(mut self) -> Result<Installed, ErrorBody> {
        let run = self.run.take().expect("a run is installed once");
        let first = matches!(run.of, RunOf::New { .. });
        let installed = self.install_run(run).await;
        if installed.is_err() {
            self.undo(first);
        }
        installed
    }

    async fn install_run(&self, mut run: NewRun) -> Result<Installed, ErrorBody> {
        let (runtime, id) = (&self.runtime, &self.id);
        let process = self.facts.process.clone();
        let started = started_at(&process);
        let launch_command = run.prepared.launch_command.take();
        let tools_config = run.prepared.tools_config.take();
        let trust_note = run.prepared.launch_notes_file();
        let (agent, follows, status) = match run.of {
            RunOf::New { commands, mailbox } => {
                let screen = runtime.0.screens.folder(id);
                let status = Status {
                    pid: Some(process.pid),
                    cols: Some(run.size.cols),
                    rows: Some(run.size.rows),
                    session: run.session.clone(),
                    ..Status::new(ManagedAgentState::Starting)
                };
                let cli = catalog::cli_if_valid(run.rule.as_deref());
                let start = ActorStart {
                    id: id.clone(),
                    status: status.clone(),
                    master: Some(run.master),
                    screen: ScreenStart::New(screen.clone()),
                    untouched_input: run.session.is_none(),
                    colors: run.colors.unwrap_or_default(),
                    rule: run.rule,
                    captures: run.prepared.captures,
                    allow_auto_trust: run.allow_auto_trust,
                    launch_command,
                    deliveries: runtime.0.ledger.clone(),
                    state: StateStart {
                        trust_note,
                        tools_config,
                        folder: screen,
                        kept: Kept::new_run(run.prepared.tools),
                        keeper_stopping: false,
                        started,
                        process: Some(process),
                        start_slot: Some(run.slot),
                    },
                };
                let handle = agent::spawn(start, mailbox, commands, run.reporter.clone()).map_err(
                    |err| {
                        ErrorBody::internal(format!("Could not read agent {id}'s terminal: {err}"))
                    },
                )?;
                let agent = runtime.agent(handle, cli);
                (agent, runtime.0.runs.captures(id), status)
            }
            RunOf::Resumed(agent) => {
                let (reply, installed) = oneshot::channel();
                let install = AgentCommand::InstallRun {
                    run: run.number,
                    events: run.reporter.clone(),
                    master: run.master,
                    pid: process.pid,
                    started,
                    birth: Some(process.birth),
                    start_slot: Some(run.slot),
                    captures: run.prepared.captures,
                    launch_command,
                    tools: run.prepared.tools,
                    tools_config,
                    colors: run.colors,
                    allow_auto_trust: run.allow_auto_trust,
                    trust_note,
                    reply,
                };
                agent.handle.send(install).await;
                let status = installed
                    .await
                    .map_err(|_| ErrorBody::agent_unavailable(id))?;
                (agent, run.prepared.captures, status)
            }
        };
        let session = follows.then_some((run.session, FirstRead::Now));
        agent.follow(run.number, Left::Run(run.exit), run.reporter, session);
        Ok(Installed {
            agent,
            status,
            events: run.events,
        })
    }

    fn undo(&self, first: bool) {
        if first {
            self.runtime.0.runs.remove_folders(&self.id);
        }
        self.runtime.0.runs.abandon(&self.id);
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(run) = self.run.take() {
            self.undo(matches!(run.of, RunOf::New { .. }));
        }
    }
}

/// An installed run that nobody can find yet: its relays wait, and nobody takes what it reports,
/// until [`Installed::mark_listed`].
#[derive(Debug)]
#[must_use = "its relays wait, and its exit is not saved, until it is marked as listed"]
pub struct Installed {
    agent: Agent,
    status: Status,
    events: Events,
}

impl Installed {
    /// Returns the installed agent.
    pub fn agent(&self) -> &Agent {
        &self.agent
    }

    /// The status as the run was installed.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Holds the first place for the agent's start prompt, with room for `text` as it is typed:
    /// messages that come meanwhile wait behind it.
    pub async fn hold_for_prompt(&self, text: String) -> PromptHold {
        let handle = &self.agent.handle;
        let (ready, started) = oneshot::channel();
        let hold = AgentCommand::AwaitPrompt {
            text: text.clone(),
            ready,
        };
        handle.send(hold).await;
        PromptHold {
            handle: handle.clone(),
            run: handle.run(),
            ready: started,
            text: Some(text),
        }
    }

    /// Everyone can find the agent now: the run's relays are let in. Gives what the run reports,
    /// from its start on.
    pub fn mark_listed(self) -> Events {
        let (runs, RunId(run)) = (&self.agent.runtime.0.runs, self.events.run());
        runs.installed(self.agent.id(), run);
        self.events
    }
}

impl Runtime {
    /// Keeps `handle`, of an agent whose CLI is `cli`, among the installed agents.
    fn agent(&self, handle: AgentHandle, cli: Option<&'static Cli>) -> Agent {
        let mut agents = self.0.agents.lock().unwrap();
        agents.insert(handle.id().to_owned(), handle.clone());
        Agent {
            runtime: self.clone(),
            handle,
            cli,
            over: Arc::new(Mutex::new(watch::channel(true).1)),
        }
    }
}

/// What is left of an installed run.
enum Left {
    /// All of it: the keeper reports its exit here.
    Run(watch::Receiver<Option<RunExit>>),
    /// It ended, and this is to be saved.
    Exit(RunEnd),
    /// Its exit is saved, and its last output is still to be read.
    Output,
}

/// An installed agent. A copy is the same agent.
#[derive(Clone)]
pub struct Agent {
    runtime: Runtime,
    handle: AgentHandle,
    /// The CLI whose rule it was started by.
    cli: Option<&'static Cli>,
    /// Turns true once nothing is left of the installed run.
    over: Arc<Mutex<watch::Receiver<bool>>>,
}

impl fmt::Debug for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Agent").field(&self.id()).finish()
    }
}

/// How input waits where the terminal has no room for it now, or a resize waits to take effect.
#[derive(Debug)]
pub enum InputWait {
    /// It does not: it is refused.
    Refuse,
    /// It waits until the run ends.
    Wait,
    /// It waits until the run ends, or until this turns true.
    UntilCancelled(watch::Receiver<bool>),
}

/// A message to type into a CLI.
#[derive(Clone, Debug)]
pub struct PendingMessage {
    /// The ledger's number of it.
    pub number: u64,
    /// The text as it is typed.
    pub text: String,
    /// What the agent's status says it was told, and by whom.
    pub said: Submission,
    /// When its delivery fails, unless its paste has begun by then.
    pub due: Instant,
    /// Whether this message is a recovered agent's pending start prompt. The typist enters it
    /// before any other queued message. For a new agent, [`Installed::hold_for_prompt`] reserves
    /// the first place in the queue.
    pub start_prompt: bool,
}

/// Who asked for a stop, for the run's state and the keeper's receipt (LIFE-15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopBy {
    /// The agent's creator. The keeper notes this, so that a later daemon knows it too.
    Creator(Stopper),
    /// Someone other than the agent's creator.
    Other(Stopper),
}

/// How a stop found its run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// The process's exit details.
    pub exit: ProcessExit,
    /// The run had ended before the keeper was asked.
    pub already_ended: bool,
}

/// What a viewer wants to see.
#[derive(Clone, Debug)]
pub struct View {
    /// The daemon's number for this viewer.
    pub viewer: u64,
    /// The name others see it by.
    pub name: Option<String>,
    /// The attachment type and machine ID for a terminal attached through Shell or VS Code.
    pub attachment: Option<AttachmentInfo>,
    /// Whether it also watches an ended run's screen.
    pub allow_ended: bool,
    /// Whether it is told as the agent starts and stops working.
    pub report_activity: bool,
    /// The size of the viewer's terminal, if any.
    pub size: Option<Size>,
    /// Whether redraws preserve the viewer's own scrollback.
    pub keep_scrollback: bool,
    /// Whether the first redraw includes the agent's scrollback.
    pub include_scrollback: bool,
    /// Whether it learns the moment the run ends, before the last output.
    pub exit_notice: bool,
}

/// One viewer of an agent's screen.
pub struct Viewer {
    /// The viewer's initial snapshot of the agent's screen and process state.
    pub snapshot: ViewerSnapshot,
    /// What changes from then on.
    pub changes: ViewerReceiver,
    /// When the run ended, where the view asked for it.
    pub exit: Option<oneshot::Receiver<Instant>>,
    /// The handle for resizing the view. Dropping it ends the view.
    pub seat: Seat,
}

/// A viewer's place before the screen. Dropping it leaves.
#[must_use = "the viewer leaves as this is dropped"]
pub struct Seat {
    handle: AgentHandle,
    viewer: u64,
    left: AtomicBool,
}

/// Why a viewer's size was not taken.
#[derive(Debug)]
pub enum ResizeError {
    /// Nobody shows the screen any more.
    Gone,
    /// The reason the agent refused the requested size.
    Refused(ErrorBody),
}

impl Seat {
    /// Takes the size of the viewer's terminal, and its colors where it may set them.
    pub async fn resize(
        &self,
        size: Size,
        colors: Option<TerminalColors>,
    ) -> Result<(), ResizeError> {
        let (reply, resized) = oneshot::channel();
        let resize = AgentCommand::ResizeViewer {
            viewer: self.viewer,
            size,
            colors,
            reply,
        };
        self.handle.send(resize).await;
        let answer = resized.await.map_err(|_| ResizeError::Gone)?;
        answer.map_err(ResizeError::Refused)
    }

    /// Leaves, before anything that is asked of the agent after this.
    pub async fn leave(&self) {
        if !self.left.swap(true, Ordering::SeqCst) {
            let viewer = self.viewer;
            self.handle
                .send(AgentCommand::RemoveViewer { viewer })
                .await;
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        if !self.left.swap(true, Ordering::SeqCst) {
            let (handle, viewer) = (self.handle.clone(), self.viewer);
            tokio::spawn(async move { handle.send(AgentCommand::RemoveViewer { viewer }).await });
        }
    }
}

/// The first place among what an agent is told, held for its start prompt. Dropping it gives the
/// place up.
#[must_use = "the prompt's place is given up as this is dropped"]
pub struct PromptHold {
    handle: AgentHandle,
    run: u64,
    ready: oneshot::Receiver<()>,
    /// The prompt as it is typed. None once it is with the typist.
    text: Option<String>,
}

impl PromptHold {
    /// Waits until the CLI's tools are connected or will not be. Returns false where the run ends
    /// first.
    pub async fn wait_ready(&mut self) -> bool {
        let mut exit = self.handle.exit();
        tokio::select! {
            biased;
            _ = exit.wait_for(Option::is_some) => false,
            ready = &mut self.ready => ready.is_ok(),
        }
    }

    /// Gives the prompt, `number` in the ledger, to the typist, which settles it there. `said` is
    /// what the agent's status says it was told, and `due` is when the delivery fails, unless the
    /// paste has begun by then. Says why the prompt was not taken.
    pub async fn enqueue(
        mut self,
        number: u64,
        said: Submission,
        due: Instant,
    ) -> Result<(), DeliveryFailure> {
        let text = self.text.take().expect("a held prompt has its text");
        let (reply, taken) = oneshot::channel();
        let command = AgentCommand::StartPrompt {
            run: self.run,
            prompt: Some(MessageTyping::start_prompt(text, number, due, said)),
            reply,
        };
        self.handle.send(command).await;
        match tokio::time::timeout_at(due, taken).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(InputRejection::TooLarge(_)))) | Err(_) => Err(DeliveryFailure::Timeout),
            Ok(Ok(Err(_)) | Err(_)) => Err(DeliveryFailure::Ended),
        }
    }
}

impl Drop for PromptHold {
    fn drop(&mut self) {
        if self.text.is_some() {
            let (handle, run) = (self.handle.clone(), self.run);
            let command = AgentCommand::StartPrompt {
                run,
                prompt: None,
                reply: oneshot::channel().0,
            };
            tokio::spawn(async move { handle.send(command).await });
        }
    }
}

impl Agent {
    /// Returns the agent's ID.
    pub fn id(&self) -> &str {
        self.handle.id()
    }

    /// The run that input goes to now. A resume takes input for its run before the status shows
    /// that run.
    pub fn input_run(&self) -> RunId {
        RunId(self.handle.run())
    }

    /// Returns the agent's current status.
    pub fn status(&self) -> Status {
        self.handle.status()
    }

    /// The status, noted as shown to people now: what they saw last decides how long a state is
    /// held (MSG-48).
    pub fn mark_status_shown(&self) -> Status {
        self.handle.mark_status_shown()
    }

    /// Whether what runs the agent stopped by itself, while its CLI may run on. What is asked of
    /// the agent then fails with [`ErrorBody::agent_unavailable`].
    pub fn is_unavailable(&self) -> bool {
        self.handle.is_closed()
    }

    /// The next run's number. The run has it before the keeper starts it, so that an early exit
    /// reaches the actor.
    async fn next_run(&self, size: Size) -> Result<u64, ErrorBody> {
        let run = self.handle.run() + 1;
        let (reply, ready) = oneshot::channel();
        let restart = AgentCommand::PrepareRestart {
            run,
            cols: size.cols,
            rows: size.rows,
            reply,
        };
        if !self.handle.send(restart).await || ready.await.is_err() {
            return Err(ErrorBody::agent_unavailable(self.id()));
        }
        Ok(run)
    }

    /// Stops run `run`: only the keeper signals a CLI. Waits up to 30 seconds for its exit. A run
    /// that ended before is left as it was.
    pub async fn stop(&self, run: RunId, by: StopBy) -> Result<Stopped, ErrorBody> {
        let (id, RunId(run)) = (self.id(), run);
        let runs = &self.runtime.0.runs;
        let mut exit = self.handle.exit();
        if let Some(exit) = exit.borrow().clone() {
            return Ok(Stopped {
                exit,
                already_ended: true,
            });
        }
        if self.handle.is_closed() {
            return Err(ErrorBody::internal(format!(
                "Agent {id} cannot be stopped: its internal actor stopped; no stop request was sent"
            )));
        }
        // The console hangs up only once every copy of its signal pipe is closed: the actor's
        // first, then the keeper link's, then the keeper's.
        let (reply, let_go) = oneshot::channel();
        let release = AgentCommand::LetGoBeforeStop { reply };
        if !self.handle.send(release).await || let_go.await.is_err() {
            return Err(ErrorBody::agent_unavailable(id));
        }
        let (by, by_creator) = match by {
            StopBy::Creator(stopper) => (stopper, true),
            StopBy::Other(stopper) => (stopper, false),
        };
        let deadline = Instant::now() + STOP_TIMEOUT;
        let running = match runs.stop(id, run, by, by_creator).await {
            Ok(running) => running,
            // LIFE-12, START-46: A lost reply can still be followed by the original run's exit.
            Err(_) if runs.stop_in_progress(id, run) => true,
            Err(error) => {
                self.handle.clear_tools_stop(run);
                return Err(error);
            }
        };
        match tokio::time::timeout_at(deadline, exit.wait_for(Option::is_some)).await {
            Ok(Ok(exit)) => Ok(Stopped {
                exit: exit.clone().expect("a recorded exit"),
                already_ended: !running,
            }),
            Ok(Err(_)) => Err(ErrorBody::agent_unavailable(id)),
            Err(_) => Err(ErrorBody::new(
                Reason::Unavailable,
                format!(
                    "Agent {id} did not exit within the {}-second stop wait",
                    STOP_TIMEOUT.as_secs()
                ),
            )),
        }
    }

    /// LIFE-10: from now on run `run` takes no input, also from senders that wait for room, until
    /// this is dropped. None where it is not the installed run or has ended.
    #[must_use = "the run takes input again once this is dropped"]
    pub fn refuse_input(&self, run: RunId) -> Option<Refusal> {
        self.handle.refuse_input(run.0)
    }

    /// Waits until run `run` has ended or another takes its place, or what runs the agent stopped by
    /// itself.
    pub async fn wait_for_exit(&self, run: RunId) {
        let mut exit = self.handle.exit();
        let _ = exit
            .wait_for(|exit| exit.is_some() || self.input_run() != run)
            .await;
    }

    /// Waits up to 30 seconds until nothing is left of the ended run: its exit is saved, its last
    /// output read, and its session read a last time, which the status then shows.
    pub async fn wait_drained(&self) -> Result<DrainedRun<'_>, ErrorBody> {
        let deadline = Instant::now() + RUN_OVER_TIMEOUT;
        let mut over = self.over.lock().unwrap().clone();
        if !*over.borrow() {
            mark_for_test("waiting-for-previous-run");
        }
        let followed = tokio::time::timeout_at(deadline, over.wait_for(|over| *over))
            .await
            .is_ok();
        let runs = &self.runtime.0.runs;
        if followed && runs.ended_run_released(self.id(), deadline).await {
            return Ok(DrainedRun { agent: self });
        }
        Err(ErrorBody::new(
            Reason::Unavailable,
            format!(
                "{}'s ended run is still being saved; retry after it is saved",
                self.id()
            ),
        ))
    }

    /// Gives a message to the typist of the agent's current run, which settles it in the ledger,
    /// waiting for room until the message is due. Says why it was not taken: the run ended, or it
    /// was due.
    pub async fn enqueue(&self, message: PendingMessage) -> Result<(), DeliveryFailure> {
        let PendingMessage {
            number,
            text,
            said,
            due,
            start_prompt,
        } = message;
        let message = if start_prompt {
            MessageTyping::start_prompt(text, number, due, said)
        } else {
            MessageTyping::new(text, number, due, said)
        };
        let run = self.handle.run();
        let given = self.give(run, Input::Message(message), InputWait::Wait);
        match tokio::time::timeout_at(due, given).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_ended)) => Err(DeliveryFailure::Ended),
            Err(_late) => Err(DeliveryFailure::Timeout),
        }
    }

    /// Types `typing` into the agent's current run and returns once all of it reached the terminal.
    /// Fails where the run does not take it, and where typing stopped, with how far it had come.
    /// Input that waits for a run that ended never reaches the next one.
    pub async fn type_in(&self, typing: Typing, wait: InputWait) -> Result<(), ErrorBody> {
        let (typing, typed) = typing.with_answer();
        self.give(self.handle.run(), Input::Typed(typing), wait)
            .await?;
        typed
            .await
            .map_err(|_| ErrorBody::agent_unavailable(self.id()))?
    }

    /// Writes the keys of an attached terminal to the agent's current run as they are, and returns
    /// once the run took them, before they reach the terminal.
    pub async fn write_raw(&self, keys: Vec<u8>, wait: InputWait) -> Result<(), ErrorBody> {
        self.give(self.handle.run(), Input::Raw(keys), wait).await
    }

    /// Gives `input` to run `run` and returns once the run took it.
    async fn give(&self, run: u64, mut input: Input, mut wait: InputWait) -> Result<(), ErrorBody> {
        let id = self.id();
        let room_changed = self.handle.input_room_changed();
        loop {
            // Listening before the input goes, so that no change of room is missed.
            let room = room_changed.notified();
            tokio::pin!(room);
            room.as_mut().enable();
            let (reply, taken) = oneshot::channel();
            let write = AgentCommand::WriteInput { input, run, reply };
            if !self.handle.send(write).await {
                return Err(ErrorBody::agent_unavailable(id));
            }
            let taken = taken.await;
            match taken.map_err(|_| ErrorBody::agent_unavailable(id))? {
                Ok(()) => return Ok(()),
                Err(InputRejection::AgentExited) => {
                    let message = format!("Agent {id} stopped. Nothing was typed.");
                    return Err(ErrorBody::new(Reason::Ended, message));
                }
                Err(InputRejection::Backpressured(back)) => input = back,
                Err(InputRejection::TooLarge(bytes)) => {
                    return Err(ErrorBody::new(
                        Reason::CapacityExceeded,
                        format!(
                            "Input is limited to 1 MiB per call; in agent {id}'s terminal this \
                             input uses {bytes} bytes"
                        ),
                    ));
                }
            }
            match &mut wait {
                InputWait::Refuse => {
                    return Err(ErrorBody::new(
                        Reason::CapacityExceeded,
                        format!(
                            "Agent {id} cannot accept input: its {} KiB input queue is full, or \
                             a resize is pending",
                            MAX_INPUT_BYTES / 1024
                        ),
                    ));
                }
                InputWait::Wait => room.await,
                InputWait::UntilCancelled(cancelled) => {
                    tokio::select! {
                        () = room => {}
                        () = turns_true(cancelled) => {
                            return Err(ErrorBody::new(Reason::Unavailable, "The connection closed"));
                        }
                    }
                }
            }
            gate_for_test("before-input-retry");
        }
    }

    /// The last `lines` lines of the screen, with the status as they were read.
    pub async fn read_screen(&self, lines: usize) -> Result<(LastLines, Status), ErrorBody> {
        let (reply, read) = oneshot::channel();
        self.handle
            .send(AgentCommand::ReadScreen { lines, reply })
            .await;
        read.await
            .map_err(|_| ErrorBody::agent_unavailable(self.id()))
    }

    /// The status and what the terminal shows of the agent's input, taken at one moment.
    pub async fn inspect(&self) -> Result<Inspection, ErrorBody> {
        let (reply, inspected) = oneshot::channel();
        self.handle.send(AgentCommand::Inspect { reply }).await;
        inspected
            .await
            .map_err(|_| ErrorBody::agent_unavailable(self.id()))
    }

    /// Shows the screen to a viewer, which leaves again where this is given up.
    pub async fn attach(&self, view: View) -> Result<Viewer, ErrorBody> {
        let (tx, changes, exit) = if view.exit_notice {
            let (tx, changes, exit) = viewer_channel_with_exit();
            (tx, changes, Some(exit))
        } else {
            let (tx, changes) = viewer_channel();
            (tx, changes, None)
        };
        let seat = Seat {
            handle: self.handle.clone(),
            viewer: view.viewer,
            left: AtomicBool::new(false),
        };
        let (reply, drawn) = oneshot::channel();
        let attach = AgentCommand::AttachViewer {
            viewer: view.viewer,
            name: view.name,
            attachment: view.attachment,
            allow_ended: view.allow_ended,
            report_activity: view.report_activity,
            size: view.size,
            tx,
            keep_scrollback: view.keep_scrollback,
            include_scrollback: view.include_scrollback,
            reply,
        };
        self.handle.send(attach).await;
        let snapshot = drawn
            .await
            .map_err(|_| ErrorBody::agent_unavailable(self.id()))?;
        Ok(Viewer {
            snapshot,
            changes,
            exit,
            seat,
        })
    }

    /// Notes when the first relay of run `run` reached the daemon, once it is known whose it is.
    pub fn note_relay_connected(&self, run: RunId, at: Instant) {
        self.handle.note_relay_connected(run.0, at);
    }

    /// Counts a verified relay connection toward tool readiness for `run` until the returned guard
    /// is dropped. Returns `None` if `run` is no longer active.
    #[must_use = "the connection counts until this is dropped"]
    pub fn hold_tools_connection(&self, run: RunId) -> Option<ToolsConnection> {
        self.handle.hold_tools_connection(run.0)
    }

    /// The environment the running CLI started with, as it is: what its own launch added is still in
    /// it. None where it is not running; an error where the system will not say. Blocking.
    pub fn environment(&self) -> std::io::Result<Option<BTreeMap<String, String>>> {
        self.runtime.0.runs.environment_of(self.id())
    }

    /// The environment that a launch by the agent starts with: the one its running CLI started with,
    /// without what its own launch added (START-41, START-57). Blocking.
    pub fn environment_for_child(&self) -> Result<BTreeMap<String, String>, EnvironmentError> {
        self.runtime.0.runs.environment_for_child(self.id())
    }

    /// Finds the CLI's saved `session` as a run in `folder` with these `arguments` would. None also
    /// where the agent's CLI has no rule. Blocking.
    pub fn saved_session(
        &self,
        session: &str,
        folder: &Path,
        environment: &BTreeMap<String, String>,
        arguments: &[String],
    ) -> Result<Option<SavedSession>, ErrorBody> {
        let Some(cli) = self.cli else {
            return Ok(None);
        };
        let report = self.runtime.0.runs.session_report_path(self.id());
        cli.saved_session(folder, environment, arguments, session, report.as_deref())
    }

    /// What was noted as the current run was launched.
    pub async fn launch_notes(&self) -> Vec<String> {
        self.runtime.0.runs.launch_notes(self.id()).await
    }

    /// Follows run `run`, of which `left` is left, until nothing is. `session` is the one its record
    /// holds, where the CLI reports its session, and when that report is read first.
    fn follow(
        &self,
        run: u64,
        left: Left,
        events: Reporter,
        session: Option<(Option<String>, FirstRead)>,
    ) {
        let (over, watch) = watch::channel(false);
        *self.over.lock().unwrap() = watch;
        let follower = session.and_then(|(saved, first)| {
            let file = self.runtime.0.runs.session_report_path(self.id())?;
            Some(follow_session(&self.handle, file, saved, first, &events))
        });
        let (runtime, handle) = (self.runtime.clone(), self.handle.clone());
        tokio::spawn(async move {
            if follow_run(&runtime, &handle, run, left, &events, follower).await {
                // Its last session was read from these files, and a resume, which waits for `over`,
                // is about to replace them.
                let runs = &runtime.0.runs;
                blocking_in_place(|| runs.retire_files(handle.id()));
                over.send_replace(true);
                events.send(Event::Drained);
            }
        });
    }
}

/// An agent whose last run is over, with nothing of the run left. Only from here is it resumed or
/// removed.
#[must_use]
pub struct DrainedRun<'a> {
    agent: &'a Agent,
}

impl DrainedRun<'_> {
    /// Has the keeper start a run that resumes the agent. `launch` names the session that the
    /// agent's record holds now that the last run is over (LIFE-25). `last_command` is the command
    /// line of that run, as the record has it. It tells whether the run began the session with an
    /// ID that Facade Framework picked; one that its CLI never saved is not there to continue, and
    /// a new one begins (LIFE-24). The ended screen stays until the new run is installed.
    pub async fn resume(
        self,
        mut launch: LaunchRequest<'_>,
        last_command: Option<&str>,
    ) -> Result<Started, ErrorBody> {
        let (id, runtime) = (self.agent.id(), &self.agent.runtime);
        let runs = &runtime.0.runs;
        let reserved = runs.reserve_start();
        launch.run.session =
            blocking_in_place(|| runs.session_to_resume(id, &launch.run, last_command))?;
        let of = RunOf::Resumed(self.agent.clone());
        runtime.launch(reserved, id, launch, of).await
    }

    /// Removes the agent: its viewers are told, and its screen and run folders go.
    pub async fn remove(self) {
        let agent = self.agent;
        let (id, home) = (agent.id(), &agent.runtime.0);
        home.agents.lock().unwrap().remove(id);
        let (reply, removed) = oneshot::channel();
        if agent.handle.send(AgentCommand::Remove { reply }).await {
            let _ = removed.await;
        }
        home.runs.remove(id);
        if let Err(err) = blocking_in_place(|| home.screens.remove(id)) {
            log(
                "warn",
                &format!("could not delete the screen folder of removed agent {id}: {err}"),
            );
        }
        home.runs.remove_folders(id);
    }
}

/// Waits until `cancelled` turns true: for ever where nobody turns it.
async fn turns_true(cancelled: &mut watch::Receiver<bool>) {
    if cancelled.wait_for(|cancelled| *cancelled).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Follows a run to its end. Returns true once nothing is left of it, and false where its exit was
/// not saved: the run stays held.
async fn follow_run(
    runtime: &Runtime,
    handle: &AgentHandle,
    run: u64,
    left: Left,
    events: &Reporter,
    follower: Option<Follower>,
) -> bool {
    let (id, runs) = (handle.id(), &runtime.0.runs);
    let end = match left {
        Left::Run(mut reported) => {
            let ended = match reported.wait_for(Option::is_some).await {
                Ok(ended) => ended.clone().expect("the exit is there"),
                Err(_) => return false,
            };
            debug_assert_eq!(ended.run, run, "each run has its own report");
            if let Some(follower) = &follower {
                follower.run_ended();
            }
            // The actor settles what it was typing and shows the end first. One that stopped by
            // itself does not, and the exit counts all the same.
            let _ = handle.exit().wait_for(Option::is_some).await;
            let cause = if runs.creator_stopped(id, None) {
                EndCause::StoppedByCreator
            } else if ended.stopped {
                EndCause::Stopped(ended.stopped_by)
            } else {
                EndCause::Exited
            };
            Some(RunEnd {
                exit: ended.exit,
                cause,
            })
        }
        Left::Exit(end) => Some(end),
        Left::Output => None,
    };
    if let Some(end) = end {
        let (receipt, signed) = Receipt::new();
        events.send(Event::Exited { end, receipt });
        if signed.await.is_err() {
            return false;
        }
    }
    let _ = handle.settled().wait_for(|settled| *settled).await;
    if runs.release(id) && !runs.busy() {
        agent::release_view_storage();
    }
    if let Some(follower) = follower {
        follower.finished().await;
    }
    true
}

/// Follows the session that `handle`'s run reports in `file`. `saved` is the one its record holds.
fn follow_session(
    handle: &AgentHandle,
    file: PathBuf,
    saved: Option<String>,
    first: FirstRead,
    events: &Reporter,
) -> Follower {
    let (events, commands) = (events.clone(), handle.mailbox());
    let report = move |report: SessionReport| {
        let (events, commands) = (events.clone(), commands.clone());
        async move {
            let session = match report {
                SessionReport::New(session) => session,
                SessionReport::Confirmed => {
                    events.send(Event::SessionConfirmed);
                    return true;
                }
            };
            let (receipt, signed) = Receipt::new();
            events.send(Event::SessionChanged {
                session: session.clone(),
                receipt,
            });
            if signed.await.is_err() {
                return false;
            }
            // LIFE-25: a run is over only once its last session shows, as a resume reads it there.
            let (reply, shown) = oneshot::channel();
            let record = AgentCommand::RecordSession { session, reply };
            if commands.send(record).await.is_ok() {
                let _ = shown.await;
            }
            true
        }
    };
    let output = handle.output_seen();
    Follower::start(handle.id().to_owned(), file, saved, output, first, report)
}
