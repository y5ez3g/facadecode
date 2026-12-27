//! What runs the CLIs. The daemon reaches all of it through this module: a [`Runtime`] for its
//! Facade home, an [`Agent`] for each agent, the [`Events`] each run reports, and the
//! [`Ledger`] of the messages being delivered, which the daemon keeps.
//!
//! `runs` prepares a run, has the keeper start it and holds it until it is let go. `agent` holds a
//! running CLI's terminal and screen, types into it and reads its state. This file joins them, and
//! follows each installed run to its end: it reports the exit once, and lets go of the run once
//! that exit is saved and the last output read.
//!
//! Nothing here writes a store. What has to be saved comes as an event with a [`Receipt`], or as
//! the facts of a run that is not installed yet: [`Started`] and [`Recovered`] are saved first, then
//! installed, then listed ([`Agent::listed`]). A [`RunId`] tells one run of an agent from the
//! next, and a call for a run that is over changes nothing.
//!
//! The list of installed agents is a leaf lock. No lock is held while an agent, the keeper or the
//! ledger is called.

mod agent;
mod events;
pub mod ledger;
mod runs;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use facade_base::api_v1::daemon::{AttachmentInfo, KeeperInfo};
use facade_base::api_v1::keeper::HeldAgent;
use facade_base::api_v1::{ApiVersion, Size};
use facade_base::model::agent::{ManagedAgentState, Stopper};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::{DeliveryFailure, Sender};
use facade_base::process::{EndReason, ProcessExit, ProcessIdentity, ProcessState};
use facade_base::programs::Held;
use facade_base::service::{blocking_in_place, gate_for_test, mark_for_test};
use facade_base::startup::DaemonProgress;
use facade_base::terminal::PtyMaster;
use facade_kernel::catalog::Cli;
use facade_kernel::entries::Entry;
use facade_kernel::history::SavedSession;
use facade_kernel::launch::LaunchOrigin;
use facade_kernel::session;
use facade_screen::{Reading, TerminalColors};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use agent::{
    ActorStart, AgentCommand, AgentHandle, FIRST_RUN, InputRejection, Kept, MessageTyping,
    ScreenStart, Screens, StateStart, Submission, viewer_channel, viewer_channel_with_exit,
};
use events::Reporter;
use ledger::Ledger;
use runs::{
    ExitSink, FirstRead, Follower, FoundKeeper, KeeperOnly, PreparedRun, RunEvent, RunExit,
    RunKind, RunLinks, Runs, SessionReport,
};

pub use agent::{
    Incident, Input, Inspection, MAX_INPUT_BYTES, MAX_START_TIME, Refusal, StartSlot, Status,
    ToolsConnection, ToolsStage, Trouble, Typing, TypingAnswer, ViewerChange, ViewerReceiver,
    ViewerSnapshot,
};
pub use events::{Event, Events, Receipt, RunEnd};
pub use runs::{RunCredential, RunIdentity, StartReservation};

/// How many agents come back at once: bounds the keeper's requests and the memory that replaying
/// their screens takes.
const MAX_RECOVERIES_IN_FLIGHT: usize = 16;
/// How long a stop waits for the exit, the keeper's request and its hang-up grace included.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a resume or a removal waits until the ended run is over.
const RUN_OVER_TIMEOUT: Duration = Duration::from_secs(30);
/// How often [`Runtime::close`] looks again.
const CLOSE_RECHECK: Duration = Duration::from_millis(20);

fn log(level: &str, message: &str) {
    facade_base::log::write("daemon", level, message);
}

/// The error of an agent whose actor stopped.
pub fn agent_stopped(id: &str) -> ErrorBody {
    ErrorBody::new(
        Reason::Unavailable,
        format!("Agent {id} is unavailable: its internal actor stopped"),
    )
}

/// One run of an agent, while one daemon runs. It tells only whether two are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RunId(u64);

/// All that runs in one Facade home. A copy is the same runtime.
#[derive(Clone)]
pub struct Runtime(Arc<Home>);

struct Home {
    runs: Runs,
    screens: Screens,
    /// The account of the messages being delivered, from the recovery on.
    ledger: OnceLock<Arc<dyn Ledger>>,
    /// The runs the keeper held as it was found, until the recovery takes them back.
    held: Mutex<Vec<HeldAgent>>,
    /// What the keeper reports, until [`Runtime::serve`] follows it.
    reports: Mutex<Option<mpsc::UnboundedReceiver<RunEvent>>>,
    /// The installed agents, for a takeover.
    agents: Mutex<BTreeMap<String, AgentHandle>>,
}

/// The keeper found as a daemon starts.
pub struct Keeper {
    pub build: String,
    /// The agents whose runs it holds.
    pub agents: Vec<String>,
}

/// What a run is to be: the CLI's rule and settings, where it starts, and who starts it.
pub struct Launch<'a> {
    pub id: &'a str,
    /// The built-in CLI; without one the command runs as it is.
    pub built_in: Option<&'static Cli>,
    /// The entry's words after the program.
    pub words: &'a [String],
    /// The entry's own program, run in place of its rule's.
    pub program: Option<&'a str>,
    /// The program a start without a rule runs where the entry names none.
    pub plain_program: &'a str,
    /// The environment the settings give the CLI; Facade Framework's variables go on top.
    pub inherited: BTreeMap<String, String>,
    /// The variables its CLI entry's `env` sets or removes in `inherited` (SET-10).
    pub entry_variables: Vec<String>,
    pub cwd: &'a str,
    /// Who requested the run.
    pub origin: LaunchOrigin,
    /// Whether it starts without a person present.
    pub unattended: bool,
    /// Whether YOLO is on for it.
    pub yolo: bool,
    /// The session the command line continues: a resume's, or a start's that continues one. None
    /// for a start of a new session.
    pub session: Option<&'a str>,
    /// Launch notes the daemon adds for this run, such as why its YOLO is off (SEC-9).
    pub notes: Vec<String>,
    /// What Facade Framework tells the CLI's model about itself.
    pub instructions: String,
    pub cols: u16,
    pub rows: u16,
    /// The colors its screen answers color queries with. None leaves a resumed screen's in use.
    pub colors: Option<TerminalColors>,
    /// Its place among the launches this machine starts at once, given back once it started
    /// (START-63).
    pub slot: StartSlot,
}

/// An agent as the daemon's records know it, for [`Runtime::recover`].
pub struct Recorded {
    pub id: String,
    /// The name of the CLI rule it was started by.
    pub rule: Option<String>,
    pub cwd: String,
    pub pid: u32,
    /// When that process started, where the record has it.
    pub birth: Option<String>,
    pub exit: Option<ProcessExit>,
    pub session: Option<String>,
    pub created_at: String,
    pub creator: Option<Stopper>,
    /// Whether the record says that its creator stopped the run.
    pub creator_stopped: bool,
}

impl Runtime {
    /// The runtime of the Facade home `home`, with no keeper yet.
    fn new(home: &Path, programs: Arc<Held>) -> Runtime {
        let (runs, reports) = Runs::new(home, programs);
        Runtime(Arc::new(Home {
            runs,
            screens: Screens::new(home.join("framework").join("screens")),
            ledger: OnceLock::new(),
            held: Mutex::default(),
            reports: Mutex::new(Some(reports)),
            agents: Mutex::default(),
        }))
    }

    /// Finds the keeper of the Facade home `home`, within `startup`'s time. The runs it holds wait
    /// for [`Runtime::recover`].
    ///
    /// All that the runtime starts from then on belongs to `home`, whatever this process's
    /// `FACADE_HOME` is, and a copy of this process's environment as it is now stands for the
    /// daemon's own. `home` is taken as written, as the names of its sockets are.
    pub async fn connect(
        home: &Path,
        programs: Arc<Held>,
        startup: &DaemonProgress,
    ) -> anyhow::Result<(Runtime, Option<Keeper>)> {
        let runtime = Self::new(home, programs);
        let keeper = match runtime.0.runs.find_keeper_at_startup(startup).await? {
            FoundKeeper::Absent => None,
            FoundKeeper::Connected { build, held } => {
                let agents = held.iter().map(|run| run.agent_id.clone()).collect();
                *runtime.0.held.lock().unwrap() = held;
                Some(Keeper { build, agents })
            }
        };
        Ok((runtime, keeper))
    }

    /// Brings back the agents in `records` and takes every run the keeper holds: one whose record
    /// is `unreadable` is held as it is, one without a record is stopped. Deletes the screen and
    /// run folders of agents that have no record. `clean` says that the daemon before handed over
    /// in full, `ledger` is the account of the messages for as long as this daemon runs, and
    /// `steps` counts how far the recovery has come. Fails where a terminal cannot be taken back.
    pub async fn recover(
        &self,
        records: Vec<Recorded>,
        unreadable: &HashSet<String>,
        ledger: Arc<dyn Ledger>,
        clean: bool,
        steps: &Arc<AtomicU64>,
    ) -> anyhow::Result<Vec<Recovered>> {
        let _ = self.0.ledger.set(ledger);
        let mut held: HashMap<String, HeldAgent> =
            std::mem::take(&mut *self.0.held.lock().unwrap())
                .into_iter()
                .map(|run| (run.agent_id.clone(), run))
                .collect();
        let mut recorded = unreadable.clone();
        recorded.extend(records.iter().map(|record| record.id.clone()));
        let slots = Arc::new(Semaphore::new(MAX_RECOVERIES_IN_FLIGHT));
        let mut recoveries = JoinSet::new();
        for record in records {
            let run = held.remove(&record.id);
            let (runtime, slots, steps) = (self.clone(), slots.clone(), steps.clone());
            recoveries.spawn(async move {
                let _slot = slots.acquire_owned().await?;
                let recovered = runtime.recover_agent(record, run, clean, &steps).await;
                steps.fetch_add(1, Ordering::Relaxed);
                recovered
            });
        }
        for (id, run) in held {
            let record = if unreadable.contains(&id) {
                KeeperOnly::Unreadable
            } else {
                KeeperOnly::NoRecord
            };
            self.0
                .runs
                .take_keeper_only(run, record)
                .await
                .map_err(|error| {
                    anyhow::anyhow!("could not take back a run from the keeper: {error}")
                })?;
            steps.fetch_add(1, Ordering::Relaxed);
        }
        blocking_in_place(|| {
            self.0.screens.delete_without_records(&recorded);
            self.0.runs.delete_folders_without_records(&recorded);
        });
        let mut recovered = Vec::new();
        while let Some(agent) = recoveries.join_next().await {
            recovered.push(agent??);
        }
        Ok(recovered)
    }

    /// Every recovered agent is saved and installed. Puts back the project files whose runs ended
    /// while no daemon ran, then follows the keeper for as long as this daemon runs.
    pub fn serve(&self) {
        self.0.runs.release_unused_project_files();
        self.0.runs.serve_keeper();
        let reports = self.0.reports.lock().unwrap().take();
        let mut reports = reports.expect("the keeper is followed once");
        let runtime = self.clone();
        tokio::spawn(async move {
            while let Some(report) = reports.recv().await {
                match report {
                    RunEvent::StopAccepted(stop) => runtime.0.runs.confirm_stop(stop),
                    RunEvent::Exited { id, exit } => runtime.0.runs.record_exit(&id, exit),
                }
            }
        });
    }

    /// Takes out of `env` what a run of the CLI `source`, or of any CLI, added for itself, before a
    /// launch uses it. What that run's CLI entry set or removed gets the daemon's own value
    /// (START-57). A later change from the invoking shell, including unsetting a variable, stays.
    /// Blocking.
    pub fn restore_launch_environment(
        &self,
        env: &mut BTreeMap<String, String>,
        source: Option<&Cli>,
    ) {
        self.0.runs.restore_launch_environment(env, source);
    }

    /// The environment that a launch by an agent starts with: the one `read` from the process of
    /// its `cli`, without what its own launch added (START-41, START-57), or why there is none.
    /// Blocking.
    pub fn creator_environment(
        &self,
        read: Option<BTreeMap<String, String>>,
        cli: Option<&Cli>,
    ) -> Result<BTreeMap<String, String>, &'static str> {
        self.0.runs.creator_environment(read, cli)
    }

    /// Checks that `program`, which `entry` starts in `folder` with `env` and `args`, is a version
    /// its rule supports, before any run is created. One that does not say within two seconds, or
    /// `budget` where that is less, may start.
    pub async fn check_version(
        &self,
        entry: &Entry,
        program: &str,
        folder: &str,
        env: &BTreeMap<String, String>,
        args: &[String],
        budget: Option<Duration>,
    ) -> Result<(), ErrorBody> {
        let runs = &self.0.runs;
        runs.check_version(entry, program, folder, env, args, budget)
            .await
    }

    /// Counts a start from now until its run is started or it fails: the runtime is busy meanwhile.
    pub fn reserve(&self) -> StartReservation {
        self.0.runs.reserve_start()
    }

    /// Has the keeper start an agent's first run, waiting up to 10 seconds for a ready keeper.
    pub async fn start(
        &self,
        reservation: StartReservation,
        launch: Launch<'_>,
    ) -> Result<Started, ErrorBody> {
        reservation.wait_for_keeper().await?;
        let prepared = self.0.runs.prepare(&launch, RunKind::Start).await?;
        let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
        self.launch(
            reservation,
            FIRST_RUN,
            prepared,
            launch,
            RunOf::New { commands, mailbox },
        )
        .await
    }

    async fn launch(
        &self,
        reservation: StartReservation,
        number: u64,
        mut prepared: PreparedRun,
        launch: Launch<'_>,
        of: RunOf,
    ) -> Result<Started, ErrorBody> {
        let id = launch.id.to_owned();
        let (reporter, events) = Reporter::new();
        let commands = match &of {
            RunOf::New { commands, .. } => commands.clone(),
            RunOf::Resumed(agent) => agent.handle.mailbox(),
        };
        let (links, exit) = run_links(&reporter, commands);
        let started = self
            .0
            .runs
            .start(
                reservation,
                &id,
                number,
                &mut prepared,
                launch.cols,
                launch.rows,
                links,
            )
            .await?;
        Ok(Started {
            runtime: self.clone(),
            facts: StartedFacts {
                process: started.process,
                credential: started.credential_digest,
                launch_command: prepared.launch_command.clone(),
            },
            run: Some(NewRun {
                number,
                of,
                rule: launch.built_in.map(|cli| cli.name().to_owned()),
                session: launch.session.map(str::to_owned),
                size: Size {
                    cols: launch.cols,
                    rows: launch.rows,
                },
                colors: launch.colors,
                slot: launch.slot,
                allow_auto_trust: launch.yolo && launch.unattended,
                master: started.master,
                prepared,
                reporter,
                events,
                exit,
            }),
            id,
        })
    }

    /// Whose run a relay's `credential` is of, waiting for the run to be listed if it is starting.
    /// None where nothing knows the credential.
    pub async fn verify(&self, credential: &str) -> Result<Option<RunIdentity>, ErrorBody> {
        self.0.runs.verify_credential(credential).await
    }

    /// Why what runs keeps the daemon from exiting, if it does.
    pub fn busy(&self) -> Option<String> {
        self.0.runs.busy()
    }

    /// How many screens are being written to their files.
    pub fn screen_writes(&self) -> usize {
        agent::screen_writes()
    }

    /// The keeper's process ID and build.
    pub fn keeper(&self) -> Option<KeeperInfo> {
        self.0.runs.keeper_info()
    }

    /// The selected API version of the last keeper to reconcile with this daemon.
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

    /// A newer Facade Framework takes over: no agent begins another paste from now on. Each
    /// receiver resolves once the paste its agent had begun is settled.
    pub async fn hold_pastes(&self) -> Vec<oneshot::Receiver<()>> {
        let mut begun = Vec::new();
        for agent in self.installed() {
            let (reply, settled) = oneshot::channel();
            if agent.send(AgentCommand::SettlePaste { reply }).await {
                begun.push(settled);
            }
        }
        begun
    }

    /// A newer Facade Framework takes over: every agent stops reading its terminal, so that the
    /// next daemon reads on. Returns whether each did by `deadline`, or had ended.
    pub async fn quiet(&self, deadline: Instant) -> bool {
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
    /// reported as ended is let go. No screen is written from then on that could be left out.
    pub async fn close(&self) {
        agent::stop_optional_checkpoints();
        while self.screen_writes() > 0 || self.0.runs.holds_ended() {
            tokio::time::sleep(CLOSE_RECHECK).await;
        }
    }

    fn ledger(&self) -> Arc<dyn Ledger> {
        let ledger = self.0.ledger.get();
        ledger.expect("agents recover before any starts").clone()
    }
}

/// For tests without a keeper: runs on terminals of the test's own, and what the keeper would say.
#[cfg(any(test, feature = "test-support"))]
impl Runtime {
    /// A runtime of the Facade home `home` that is connected to no keeper.
    pub fn unconnected(home: &Path, programs: Arc<Held>) -> Runtime {
        Self::new(home, programs)
    }

    /// Connects a keeper whose end the test holds.
    pub async fn connect_test_keeper(
        &self,
    ) -> tokio::io::BufReader<facade_base::sockets::ServerSocket> {
        self.0.runs.connect_test_keeper().await
    }

    /// The first run of agent `id`, whose CLI the rule named `rule` starts, on terminal `master`.
    /// `tools` says whether the CLI was given Facade Framework's tools.
    pub fn start_on(&self, id: &str, rule: &str, tools: bool, master: PtyMaster) -> Started {
        let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
        let of = RunOf::New { commands, mailbox };
        self.started_on(id, FIRST_RUN, Some(rule.to_owned()), tools, master, of)
    }

    fn started_on(
        &self,
        id: &str,
        number: u64,
        rule: Option<String>,
        tools: bool,
        master: PtyMaster,
        of: RunOf,
    ) -> Started {
        let (reporter, events) = Reporter::new();
        let (kind, commands) = match &of {
            RunOf::New { commands, .. } => (RunKind::Start, commands.clone()),
            RunOf::Resumed(agent) => (RunKind::Resume, agent.handle.mailbox()),
        };
        let (links, exit) = run_links(&reporter, commands);
        let started = self.0.runs.start_on(id, number, master, links);
        let tools = if tools {
            runs::ToolsGiven::Injected
        } else {
            runs::ToolsGiven::NotInjected
        };
        Started {
            runtime: self.clone(),
            id: id.to_owned(),
            facts: StartedFacts {
                process: started.process,
                credential: None,
                launch_command: None,
            },
            run: Some(NewRun {
                number,
                of,
                rule,
                session: None,
                size: Size { cols: 80, rows: 24 },
                colors: None,
                slot: Box::new(()),
                allow_auto_trust: false,
                master: started.master,
                prepared: PreparedRun::of_test(kind, tools),
                reporter,
                events,
                exit,
            }),
        }
    }

    /// The keeper reports that the run of agent `id` ended with `exit`.
    pub fn report_exit(&self, id: &str, exit: ProcessExit) {
        self.0.runs.record_exit(id, exit);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Agent {
    /// The run that resumes the agent, once the ended one is over, on terminal `master`.
    pub async fn resume_on(&self, tools: bool, master: PtyMaster) -> Result<Started, ErrorBody> {
        self.run_over().await?;
        let number = self.next_run(80, 24).await?;
        let of = RunOf::Resumed(self.clone());
        Ok((self.runtime).started_on(self.id(), number, None, tools, master, of))
    }

    /// What runs the agent stops by itself, while the CLI runs on.
    pub async fn lose_actor(&self) {
        let (reply, gone) = oneshot::channel();
        self.handle.send(AgentCommand::Remove { reply }).await;
        let _ = gone.await;
    }

    /// START-46: whether the tools keep the last relay's reading until the run ends, as during a
    /// stop.
    pub fn holds_tools_to_the_end(&self) -> bool {
        self.handle.holds_tools_to_the_end()
    }
}

/// Where a run started now reports: its exit goes to its actor at once, whether or not that exists
/// yet, and to whoever follows the run.
fn run_links(
    events: &Reporter,
    commands: mpsc::Sender<AgentCommand>,
) -> (RunLinks, watch::Receiver<Option<RunExit>>) {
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
    let links = RunLinks {
        exit: sink,
        events: events.clone(),
    };
    (links, exit)
}

/// When `process` started, or now where the system will not say.
fn started_at(process: &ProcessIdentity) -> Instant {
    facade_base::unix_process::started_at(process)
        .ok()
        .flatten()
        .map_or_else(Instant::now, agent::instant_of)
}

/// A run that the keeper started and nobody can find yet. It is saved, then installed. Dropping it
/// undoes it: the keeper stops the run, and an agent's first run takes its folders with it.
pub struct Started {
    runtime: Runtime,
    id: String,
    facts: StartedFacts,
    /// None once it is installed.
    run: Option<NewRun>,
}

/// What a daemon saves of a started run.
pub struct StartedFacts {
    pub process: ProcessIdentity,
    /// The digest of the credential its relays give, where they give one.
    pub credential: Option<[u8; 32]>,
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
    pub fn facts(&self) -> &StartedFacts {
        &self.facts
    }

    /// Installs the run, which is saved now. Its relays wait until [`Agent::listed`]. Returns the
    /// agent, what the run reports, and the status it begins with.
    pub async fn install(mut self) -> Result<(Agent, Events, Status), ErrorBody> {
        let run = self.run.take().expect("a run is installed once");
        let first = matches!(run.of, RunOf::New { .. });
        let installed = self.install_run(run).await;
        if installed.is_err() {
            self.undo(first);
        }
        installed
    }

    async fn install_run(&self, mut run: NewRun) -> Result<(Agent, Events, Status), ErrorBody> {
        let (runtime, id) = (&self.runtime, &self.id);
        let process = self.facts.process.clone();
        let started = started_at(&process);
        let launch_command = run.prepared.launch_command.take();
        let tools_config = run.prepared.tools_config.take();
        let trust_note = run.prepared.files.trust_note();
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
                let start = ActorStart {
                    id: id.clone(),
                    status: status.clone(),
                    master: Some(run.master),
                    screen: ScreenStart::New(screen.clone()),
                    untouched_input: run.session.is_none(),
                    colors: run.colors.unwrap_or_default(),
                    rule: run.rule,
                    captures: run.prepared.captures,
                    launch_command,
                    deliveries: runtime.ledger(),
                    state: StateStart {
                        trust_note,
                        tools_config,
                        file: agent::state_file(&screen),
                        kept: Kept::new_run(run.prepared.tools),
                        keeper_stopping: false,
                        started,
                        process: Some(process),
                        start_slot: Some(run.slot),
                    },
                };
                let handle = agent::spawn_with_trust(
                    start,
                    mailbox,
                    commands,
                    run.reporter.clone(),
                    run.allow_auto_trust,
                )
                .map_err(|err| {
                    ErrorBody::internal(format!("Could not read agent {id}'s terminal: {err}"))
                })?;
                (runtime.agent(handle), runtime.0.runs.captures(id), status)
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
                let status = installed.await.map_err(|_| agent_stopped(id))?;
                (agent, run.prepared.captures, status)
            }
        };
        let session = follows.then_some((run.session, FirstRead::Now));
        agent.follow(run.number, Left::Run(run.exit), run.reporter, session);
        Ok((agent, run.events, status))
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

/// An agent back from the daemon before, which nobody can find yet. It is saved, then installed.
pub struct Recovered {
    runtime: Runtime,
    facts: RecoveredFacts,
    captures: bool,
    /// The run, where the keeper holds it.
    held: Option<HeldAgent>,
    left: Option<Left>,
    start: ActorStart,
    commands: mpsc::Sender<AgentCommand>,
    mailbox: mpsc::Receiver<AgentCommand>,
    reporter: Reporter,
    events: Events,
}

/// What a daemon learns of an agent it recovers.
pub struct RecoveredFacts {
    /// The process of its run, or None where it ended.
    pub running: Option<ProcessIdentity>,
    /// The daemon before started this run as a resume and ended before it saved it.
    pub unsaved_resume: bool,
    /// The session its CLI reports, where that is not the recorded one any more.
    pub session: Option<Option<String>>,
    /// Whether the run is still starting, which takes a [`StartSlot`].
    pub starting: bool,
    /// Its exit was saved before, and its last output is still to be read: [`Event::Drained`]
    /// follows.
    pub draining: bool,
}

/// What the daemon's records add to an agent as it is installed again.
#[derive(Default)]
pub struct Saved {
    /// The session they hold now.
    pub session: Option<String>,
    /// The command of its run as people see it.
    pub launch_command: Option<String>,
    /// What its relays are known by.
    pub credential: Option<RunCredential>,
    pub slot: Option<StartSlot>,
}

impl Runtime {
    /// Takes an agent back as its record and the keeper have it: its terminal, screen and state,
    /// and the session its CLI reported while no daemon ran. A saved exit wins over a held run,
    /// even one the keeper reports running, unless that run is another process.
    async fn recover_agent(
        &self,
        record: Recorded,
        held: Option<HeldAgent>,
        clean: bool,
        steps: &Arc<AtomicU64>,
    ) -> anyhow::Result<Recovered> {
        let (id, runs) = (record.id, &self.0.runs);
        let process = held.as_ref().map(|run| ProcessIdentity {
            pid: run.pid,
            birth: run.birth.clone(),
        });
        let unsaved_resume = record.exit.is_some()
            && process
                .as_ref()
                .is_some_and(|process| process.pid != record.pid);
        let saved_exit = record.exit.filter(|_| !unsaved_resume);
        // LIFE-15: where the creator stopped the run, that is known.
        let recorded_process = if unsaved_resume {
            process.clone()
        } else {
            record.birth.map(|birth| ProcessIdentity {
                pid: record.pid,
                birth,
            })
        };
        let stopped_by = record.creator.filter(|_| {
            saved_exit.is_none()
                && ((record.creator_stopped && !unsaved_resume)
                    || recorded_process
                        .as_ref()
                        .is_some_and(|process| runs.creator_stopped(&id, Some(process))))
        });
        let master = match &held {
            Some(run) => Some(runs.take_back(run).await.map_err(|error| {
                anyhow::anyhow!("could not take back the terminal of {id} from the keeper: {error}")
            })?),
            None => None,
        };
        let terminal = master.as_ref().and_then(PtyMaster::size);
        let folder = self.0.screens.folder(&id);
        let narrow = agent::narrows_selector(record.rule.as_deref());
        let (screen, size) = if held.is_some() {
            replay_screen(
                &id,
                folder.clone(),
                terminal,
                unsaved_resume,
                clean,
                narrow,
                steps,
            )
            .await?
        } else {
            // It stays in its files until something reads, shows or resumes it.
            let folder = folder.clone();
            let size = tokio::task::spawn_blocking(move || agent::saved_size(&folder)).await?;
            (ScreenStart::Released, size)
        };
        let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
        let (reporter, events) = Reporter::new();
        let (links, reported) = run_links(&reporter, commands.clone());
        if let (Some(run), Some(master)) = (&held, &master) {
            runs.register_recovered(
                run,
                master,
                saved_exit.clone(),
                FIRST_RUN,
                record.rule.as_deref(),
                Path::new(&record.cwd),
                links,
                stopped_by.clone(),
            )?;
        }
        let (exit, left) = match (saved_exit, held.is_some()) {
            (Some(exit), true) => (Some(exit), Some(Left::Output)),
            (Some(exit), false) => (Some(exit), None),
            (None, true) => (None, Some(Left::Run(reported))),
            (None, false) => {
                log(
                    "warn",
                    &format!(
                        "no keeper or daemon held {id}'s terminal, so it closed; listing it as \
                         ended"
                    ),
                );
                let exit = ProcessExit {
                    code: None,
                    signal: None,
                    reason: Some(EndReason::TerminalClosed),
                    at: facade_base::time::iso_now(),
                };
                let end = RunEnd {
                    exit: exit.clone(),
                    stopped: stopped_by.is_some(),
                    stopped_by: stopped_by.clone(),
                    creator_receipt: false,
                };
                (Some(exit), Some(Left::Exit(end)))
            }
        };
        let running = exit.is_none();
        let captures = running && runs.captures(&id);
        let session = if captures {
            let reported = runs.read_session(&id).await;
            reported.filter(|session| *session != record.session)
        } else {
            None
        };
        let file = agent::state_file(&folder);
        let mut kept = tokio::task::spawn_blocking({
            let file = file.clone();
            move || agent::read_kept(&file)
        })
        .await?;
        // A run with a stop pending ends by that stop; who asked for it is known only for its
        // creator (LIFE-15).
        let keeper_stopping = held.as_ref().is_some_and(|run| run.stopping);
        kept.stopped |= keeper_stopping;
        if stopped_by.is_some() {
            (kept.stopped, kept.stopped_by) = (true, stopped_by);
        }
        let started = process
            .as_ref()
            .and_then(|process| {
                facade_base::unix_process::started_at(process)
                    .ok()
                    .flatten()
                    .or_else(|| facade_base::time::parse_iso_time(&record.created_at))
            })
            .map_or_else(Instant::now, agent::instant_of);
        let facts = RecoveredFacts {
            running: process.clone().filter(|_| running),
            unsaved_resume,
            session,
            starting: running
                && kept.awaiting_startup()
                && started.elapsed() < agent::MAX_START_TIME,
            draining: matches!(left, Some(Left::Output)),
        };
        Ok(Recovered {
            runtime: self.clone(),
            facts,
            captures,
            left,
            start: ActorStart {
                status: Status {
                    pid: Some(process.as_ref().map_or(record.pid, |process| process.pid)),
                    process: if running {
                        ProcessState::Running
                    } else {
                        ProcessState::Ended
                    },
                    exit,
                    cols: Some(size.0),
                    rows: Some(size.1),
                    session: record.session,
                    // The actor reads the state from the facts kept beside the screen, and the
                    // screen.
                    ..Status::new(ManagedAgentState::Unknown)
                },
                id,
                master,
                screen,
                untouched_input: false,
                colors: TerminalColors::default(),
                rule: record.rule,
                captures,
                launch_command: None,
                deliveries: self.ledger(),
                state: StateStart {
                    trust_note: None,
                    tools_config: None,
                    file,
                    kept,
                    keeper_stopping,
                    started,
                    process,
                    start_slot: None,
                },
            },
            held,
            commands,
            mailbox,
            reporter,
            events,
        })
    }

    /// Keeps `handle` among the installed agents.
    fn agent(&self, handle: AgentHandle) -> Agent {
        let mut agents = self.0.agents.lock().unwrap();
        agents.insert(handle.id().to_owned(), handle.clone());
        Agent {
            runtime: self.clone(),
            handle,
            over: Arc::new(Mutex::new(watch::channel(true).1)),
        }
    }
}

/// Replays the screen of held run `id` from its log. That of a resume nobody saved also has the
/// size to take once the screen of the run before is cleared.
async fn replay_screen(
    id: &str,
    folder: PathBuf,
    terminal: Option<(u16, u16)>,
    unsaved_resume: bool,
    clean: bool,
    narrow: bool,
    steps: &Arc<AtomicU64>,
) -> anyhow::Result<(ScreenStart, (u16, u16))> {
    let (name, steps) = (id.to_owned(), steps.clone());
    let recovered = tokio::task::spawn_blocking(move || {
        let step = || {
            steps.fetch_add(1, Ordering::Relaxed);
        };
        // After a clean handover the log is whole, and output goes on in it.
        if clean {
            agent::recover_after_clean_end(&folder, &name, terminal, &step, narrow)
        } else {
            agent::recover(&folder, &name, terminal, &step, narrow)
        }
    })
    .await?;
    mark_for_test(&format!("screen-replayed-{id}"));
    let replayed = (recovered.screen.cols(), recovered.screen.rows());
    let restart_size = unsaved_resume.then_some(terminal.unwrap_or(replayed));
    let screen = ScreenStart::Recovered {
        screen: Box::new(recovered.screen),
        log: recovered.log,
        restart_size,
    };
    Ok((screen, restart_size.unwrap_or(replayed)))
}

impl Recovered {
    pub fn id(&self) -> &str {
        &self.start.id
    }

    pub fn facts(&self) -> &RecoveredFacts {
        &self.facts
    }

    /// Installs the agent, with what the daemon's records add now that they are up to date.
    pub fn install(self, saved: Saved) -> anyhow::Result<(Agent, Events)> {
        let mut start = self.start;
        if let (Some(held), Some(credential)) = (&self.held, saved.credential) {
            (self.runtime.0.runs).restore_credential(held, FIRST_RUN, credential);
        }
        start.status.session = saved.session.clone();
        start.launch_command = saved.launch_command;
        start.state.start_slot = saved.slot;
        let handle = agent::spawn(start, self.mailbox, self.commands, self.reporter.clone())?;
        let agent = self.runtime.agent(handle);
        if let Some(left) = self.left {
            // Its session file was read just now: the next read follows output.
            let session = (self.captures).then_some((saved.session, FirstRead::AfterOutput));
            agent.follow(FIRST_RUN, left, self.reporter, session);
        }
        Ok((agent, self.events))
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
    /// Turns true once nothing is left of the installed run.
    over: Arc<Mutex<watch::Receiver<bool>>>,
}

/// How input waits where the terminal has no room for it now, or a resize waits to take effect.
pub enum InputWait {
    /// It does not: it is refused.
    Refuse,
    /// It waits until the run ends, or until this turns true, where there is one.
    Until(Option<watch::Receiver<bool>>),
}

/// A message to type into a CLI.
pub struct Letter {
    /// The ledger's number of it.
    pub number: u64,
    /// The text as it is typed.
    pub text: String,
    /// What the agent's status says it was told, and by whom.
    pub said: String,
    pub sender: Sender,
    /// When its delivery fails, unless its paste has begun by then.
    pub due: Instant,
    /// Whether it is the agent's start prompt, which goes before every other.
    pub first: bool,
}

impl Letter {
    fn typing(self) -> MessageTyping {
        let submission = Submission {
            text: self.said,
            sender: self.sender,
        };
        if self.first {
            MessageTyping::start_prompt(self.text, self.number, self.due, submission)
        } else {
            MessageTyping::new(self.text, self.number, self.due, submission)
        }
    }
}

/// How a stop found its run ended.
pub struct Stopped {
    pub exit: ProcessExit,
    /// The run had ended before the keeper was asked.
    pub already_ended: bool,
}

/// What a viewer wants to see.
pub struct View {
    /// The daemon's number for this viewer.
    pub viewer: u64,
    /// The name others see it by.
    pub name: Option<String>,
    pub attachment: Option<AttachmentInfo>,
    /// Whether it also watches an ended run's screen.
    pub allow_ended: bool,
    /// Whether it is told as the agent starts and stops working.
    pub report_activity: bool,
    pub size: Option<Size>,
    pub keep_scrollback: bool,
    pub include_scrollback: bool,
    /// Whether it learns the moment the run ends, before the last output.
    pub exit_notice: bool,
}

/// One viewer of an agent's screen.
pub struct Viewer {
    pub snapshot: ViewerSnapshot,
    /// What changes from then on.
    pub changes: ViewerReceiver,
    /// When the run ended, where the view asked for it.
    pub exit: Option<oneshot::Receiver<Instant>>,
    pub seat: Seat,
}

/// A viewer's place before the screen. Dropping it leaves.
pub struct Seat {
    handle: AgentHandle,
    viewer: u64,
    left: AtomicBool,
}

impl Seat {
    /// Takes the size of the viewer's terminal, and its colors where it may set them. None where
    /// nobody shows the screen any more.
    pub async fn resize(
        &self,
        size: Size,
        colors: Option<TerminalColors>,
    ) -> Option<Result<(), ErrorBody>> {
        let (reply, resized) = oneshot::channel();
        let resize = AgentCommand::ResizeViewer {
            viewer: self.viewer,
            size,
            colors,
            reply,
        };
        self.handle.send(resize).await;
        resized.await.ok()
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
pub struct PromptHold {
    handle: AgentHandle,
    run: u64,
    ready: oneshot::Receiver<()>,
    held: bool,
}

impl PromptHold {
    /// Waits until the CLI's tools are connected or will not be. Returns false where the run ends
    /// first.
    pub async fn ready(&mut self) -> bool {
        let mut exit = self.handle.exit();
        tokio::select! {
            biased;
            _ = exit.wait_for(Option::is_some) => false,
            ready = &mut self.ready => ready.is_ok(),
        }
    }

    /// Gives the prompt to the typist, which settles it. Says why it was not taken.
    pub async fn deliver(mut self, prompt: Letter) -> Result<(), DeliveryFailure> {
        self.held = false;
        let due = prompt.due;
        let (reply, taken) = oneshot::channel();
        let command = AgentCommand::StartPrompt {
            run: self.run,
            prompt: Some(prompt.typing()),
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
        if self.held {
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
    pub fn id(&self) -> &str {
        self.handle.id()
    }

    /// The run that input goes to now. A resume takes input for its run before the status shows
    /// that run.
    pub fn run(&self) -> RunId {
        RunId(self.handle.run())
    }

    /// Everyone can find the agent now: the installed run's relays are let in.
    pub fn listed(&self) {
        self.runtime.0.runs.installed(self.id(), self.handle.run());
    }

    pub fn status(&self) -> Status {
        self.handle.status()
    }

    /// The status, to be shown to people now (MSG-48).
    pub fn show_status(&self) -> Status {
        self.handle.show_status()
    }

    /// Whether what runs the agent stopped by itself.
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Has the keeper start a run that resumes the agent, once the ended run is over. The ended
    /// screen stays until the new run is installed.
    pub async fn resume(&self, launch: Launch<'_>) -> Result<Started, ErrorBody> {
        let (id, runs) = (self.id(), &self.runtime.0.runs);
        let prepared = runs.prepare(&launch, RunKind::Resume).await?;
        self.run_over().await?;
        let reservation = runs.reserve_start();
        reservation.wait_for_keeper().await?;
        // Hooks and servers of earlier runs must not reach the new run's files.
        blocking_in_place(|| runs.replace_folders(id, &prepared))?;
        let number = self.next_run(launch.cols, launch.rows).await?;
        self.runtime
            .launch(
                reservation,
                number,
                prepared,
                launch,
                RunOf::Resumed(self.clone()),
            )
            .await
    }

    /// The next run's number. The run has it before the keeper starts it, so that an early exit
    /// reaches the actor.
    async fn next_run(&self, cols: u16, rows: u16) -> Result<u64, ErrorBody> {
        let run = self.handle.run() + 1;
        let (reply, ready) = oneshot::channel();
        let restart = AgentCommand::PrepareRestart {
            run,
            cols,
            rows,
            reply,
        };
        if !self.handle.send(restart).await || ready.await.is_err() {
            return Err(agent_stopped(self.id()));
        }
        Ok(run)
    }

    /// Stops run `run`: only the keeper signals a CLI. Waits up to 30 seconds for its exit. A run
    /// that ended before is left as it was. `by` asked for it (LIFE-15), and `by_creator` says that
    /// this is the agent's creator, for the keeper's receipt.
    pub async fn stop(
        &self,
        run: RunId,
        by: Option<Stopper>,
        by_creator: bool,
    ) -> Result<Stopped, ErrorBody> {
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
            return Err(agent_stopped(id));
        }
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
            Ok(Err(_)) => Err(agent_stopped(id)),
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
    pub fn refuse_input(&self, run: RunId) -> Option<Refusal> {
        self.handle.refuse_input(run.0)
    }

    /// Waits until run `run` has ended or another takes its place, or what runs the agent stopped by
    /// itself.
    pub async fn run_ended(&self, run: RunId) {
        let mut exit = self.handle.exit();
        let _ = exit
            .wait_for(|exit| exit.is_some() || self.run() != run)
            .await;
    }

    /// Waits up to 30 seconds until nothing is left of the ended run: its exit is saved, its
    /// session read a last time and its last output read.
    pub async fn run_over(&self) -> Result<(), ErrorBody> {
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
            return Ok(());
        }
        Err(ErrorBody::new(
            Reason::Unavailable,
            format!(
                "{}'s ended run is still being saved; retry after it is saved",
                self.id()
            ),
        ))
    }

    /// Removes what is left of the agent once its run is over: its viewers are told, and its screen
    /// and run folders go.
    pub async fn remove(&self) {
        let (id, home) = (self.id(), &self.runtime.0);
        home.agents.lock().unwrap().remove(id);
        let (reply, removed) = oneshot::channel();
        if self.handle.send(AgentCommand::Remove { reply }).await {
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

    /// Holds the first place for the agent's start prompt, with room for `text` as it is typed:
    /// messages that come meanwhile wait behind it.
    pub async fn hold_for_prompt(&self, text: String) -> PromptHold {
        let (ready, started) = oneshot::channel();
        self.handle
            .send(AgentCommand::AwaitPrompt { text, ready })
            .await;
        PromptHold {
            handle: self.handle.clone(),
            run: self.handle.run(),
            ready: started,
            held: true,
        }
    }

    /// Gives a message to the typist of run `run`, which settles it in the ledger, waiting for room
    /// until the message is due. Says why it was not taken: the run ended, or it was due.
    pub async fn deliver(&self, run: RunId, letter: Letter) -> Result<(), DeliveryFailure> {
        let due = letter.due;
        let given = self.give(
            run.0,
            Input::Message(letter.typing()),
            InputWait::Until(None),
        );
        match tokio::time::timeout_at(due, given).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_ended)) => Err(DeliveryFailure::Ended),
            Err(_late) => Err(DeliveryFailure::Timeout),
        }
    }

    /// Gives input to the agent's current run and returns once the run took it. Input that waits
    /// for a run that ended never reaches the next one.
    pub async fn input(&self, input: Input, wait: InputWait) -> Result<(), ErrorBody> {
        self.give(self.handle.run(), input, wait).await
    }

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
                return Err(agent_stopped(id));
            }
            match taken.await.map_err(|_| agent_stopped(id))? {
                Ok(()) => return Ok(()),
                Err(InputRejection::AgentExited) => {
                    return Err(ErrorBody::new(Reason::Ended, format!("{id} ended")));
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
                InputWait::Until(None) => room.await,
                InputWait::Until(Some(cancelled)) => {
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
    pub async fn read_screen(&self, lines: usize) -> Result<(Reading, Status), ErrorBody> {
        let (reply, read) = oneshot::channel();
        self.handle
            .send(AgentCommand::ReadScreen { lines, reply })
            .await;
        read.await.map_err(|_| agent_stopped(self.id()))
    }

    /// The status and what the terminal shows of the agent's input, taken at one moment.
    pub async fn inspect(&self) -> Result<Inspection, ErrorBody> {
        let (reply, inspected) = oneshot::channel();
        self.handle.send(AgentCommand::Inspect { reply }).await;
        inspected.await.map_err(|_| agent_stopped(self.id()))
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
        let snapshot = drawn.await.map_err(|_| agent_stopped(self.id()))?;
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

    /// Counts a verified connection of run `run`'s tools until it is dropped. None where the run is
    /// not running.
    pub fn tools_connected(&self, run: RunId, stage: ToolsStage) -> Option<ToolsConnection> {
        self.handle.hold_tools_connection(run.0, stage)
    }

    /// The environment the running CLI started with. None where it is not running; an error where
    /// the system will not say. Blocking.
    pub fn environment(&self) -> std::io::Result<Option<BTreeMap<String, String>>> {
        self.runtime.0.runs.environment_of(self.id())
    }

    /// Finds the CLI's saved `session` as a run in `folder` with these `arguments` would. Blocking.
    pub fn saved_session(
        &self,
        cli: &Cli,
        session: &str,
        folder: &Path,
        environment: &BTreeMap<String, String>,
        arguments: &[String],
    ) -> Result<Option<SavedSession>, ErrorBody> {
        let report = self.runtime.0.runs.session_report_path(self.id());
        session::find(
            cli,
            folder,
            environment,
            arguments,
            session,
            report.as_deref(),
        )
    }

    /// Whether a hook of the run said where `cli` keeps `session`. Blocking.
    pub fn names_session_file(&self, cli: &Cli, session: Option<&str>) -> bool {
        let report = self.runtime.0.runs.session_report_path(self.id());
        (report.zip(session)).is_some_and(|(report, session)| {
            session::reported_path(cli, &report, session).is_some()
        })
    }

    /// Whether the CLI reported a session that it has not saved yet.
    pub async fn has_unsaved_session(&self) -> bool {
        self.runtime.0.runs.has_unsaved_session(self.id()).await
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
                over.send_replace(true);
                events.send(Event::Drained);
            }
        });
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
            Some(RunEnd {
                exit: ended.exit,
                stopped: ended.stopped,
                stopped_by: ended.stopped_by,
                creator_receipt: runs.creator_stopped(id, None),
            })
        }
        Left::Exit(end) => Some(end),
        Left::Output => None,
    };
    if let Some(end) = end {
        let (saved, signed) = Receipt::new();
        events.send(Event::Exited { end, saved });
        if signed.await.is_err() {
            return false;
        }
    }
    let _ = handle.settled().wait_for(|settled| *settled).await;
    if runs.release(id) && runs.busy().is_none() {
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
                SessionReport::Confirmed(session) => {
                    let saved = None;
                    events.send(Event::Session { session, saved });
                    return true;
                }
            };
            let (saved, signed) = Receipt::new();
            events.send(Event::Session {
                session: session.clone(),
                saved: Some(saved),
            });
            if signed.await.is_err() {
                return false;
            }
            let _ = commands.send(AgentCommand::RecordSession(session)).await;
            true
        }
    };
    let output = handle.output_seen();
    Follower::start(handle.id().to_owned(), file, saved, output, first, report)
}
