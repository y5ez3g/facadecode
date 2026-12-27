//! An agent: one actor task that owns its terminal, screen, state, status glyph, typist, viewers
//! and the start of each run, and the handle the rest of the daemon reaches it through.
//!
//! The actor answers commands before it reads more output, and reads at most 64 KiB at a time.
//! Output goes into the screen log before the screen parses it. Each run of the CLI has a number:
//! input and exits name the run they are meant for, so nothing meant for an ended run reaches the
//! run that resumes the agent in the same terminal.
//!
//! The parts the actor owns never call one another; `actor.rs` passes what one learns to the next.

mod actor;
mod card;
mod frames;
mod glyph;
pub(crate) mod ledger;
mod person;
mod readiness;
mod reading;
mod screen;
mod startup_diagnostic;
mod startup_window;
mod state;
mod terminal;
#[cfg(test)]
mod tests;
mod typist;
mod viewers;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use facade_base::api_v1::{Size, daemon::AttachmentInfo};
use facade_base::key_input::{PASTE_END, PASTE_START};
use facade_base::model::error::ErrorBody;
use facade_base::model::message::Sender;
use facade_base::process::{ProcessExit, ProcessIdentity, ProcessState};
use facade_base::terminal::PtyMaster;
use facade_base::{
    model::agent::{
        AgentLabel, AgentsUpdate, HowEnded, ManagedAgent, ManagedAgentState, StateDetail, Stopper,
        WaitKind,
    },
    model::terminal::InputInfo,
};
use facade_screen::{Screen, TerminalColors};
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::runs::ToolsGiven;
use ledger::Ledger;

pub(crate) use facade_base::key_input::MAX_INPUT_BYTES;
pub(crate) use frames::release_view_storage;
pub(crate) use screen::{
    ScreenLog, narrows_selector, recover, recover_after_clean_end, saved_size, screen_writes,
    stop_optional_checkpoints,
};
pub(crate) use state::{Kept, instant_of, read_kept, state_file};
pub(crate) use typist::{MessageTyping, Typing, TypingAnswer};
pub(crate) use viewers::{
    ViewerChange, ViewerSender, ViewerSnapshot, viewer_channel, viewer_channel_with_exit,
};

/// Rows of scrollback each agent's screen keeps.
pub(crate) const SCROLLBACK_ROWS: usize = 10_000;
/// The room of an agent's command channel.
pub(crate) const MAX_QUEUED_COMMANDS: usize = 1024;
/// The number of an agent's first run.
pub(crate) const FIRST_RUN: u64 = 1;

/// The place a launch holds among those its machine starts at once, given back when it is dropped:
/// the actor drops it once the CLI's startup settles (START-63).
pub(crate) type StartSlot = Box<dyn Send>;

/// The pause after an Escape, so that the CLI does not read it with the next key as Alt.
const ESCAPE_DELAY: Duration = Duration::from_millis(50);
/// The longest a CLI takes to draw what it read: what the input shows is waited for this long. On
/// 2026-11-24 the slowest of 59 messages to a CLI on a machine starting ten others took 2.5 seconds.
const SLOWEST_DRAW: Duration = Duration::from_millis(2500);
/// How long a run may start without evidence of startup progress (START-44, START-46).
pub(crate) const START_TIMEOUT: Duration = Duration::from_secs(30);
/// Grace period measured from the first verified relay connection, subject to `MAX_START_TIME`
/// (START-44, START-46).
const RELAY_GRACE: Duration = Duration::from_secs(120);
/// Startup limit with evidence of progress. A relay that connects at the initial deadline still
/// gets the full grace period (START-44, START-46).
pub(crate) const MAX_START_TIME: Duration = START_TIMEOUT.saturating_add(RELAY_GRACE);

// The screen log sizes its largest record by what one feed takes; a read never brings more.
const _: () = assert!(terminal::MAX_READ_BYTES <= screen::MAX_FEED_BYTES);

/// What was said to an agent, and who said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Submission {
    pub(crate) text: String,
    pub(crate) sender: Sender,
}

/// Input for an agent's terminal.
#[derive(Debug)]
pub(crate) enum Input {
    /// Keys from an attached terminal, written as they come.
    Raw(Vec<u8>),
    /// Program input with a receipt once it reaches the terminal.
    Typed(Typing),
    /// A message for the typist to deliver into the CLI's input.
    Message(MessageTyping),
}

impl Input {
    fn is_sequence(&self) -> bool {
        matches!(self, Self::Typed(typing) if typing.is_sequence())
    }

    /// The most bytes this input writes into the terminal, as the `console` takes them where the
    /// CLI reads console input records.
    pub(crate) fn most_bytes(
        &self,
        console: Option<facade_kernel::typing::ConsoleTyping>,
    ) -> usize {
        match self {
            Input::Raw(keys) => keys.len(),
            Input::Typed(typing) => typing.most_bytes(console),
            Input::Message(message) => message.most_bytes(console),
        }
    }
}

/// The agent record and current terminal facts, taken at one moment.
pub(crate) struct Inspection {
    pub(crate) agent: ManagedAgent,
    pub(crate) input: InputInfo,
    pub(crate) colors: TerminalColors,
    pub(crate) session_tracking: bool,
    pub(crate) viewers: Vec<String>,
    pub(crate) attachments: Vec<AttachmentInfo>,
    pub(crate) title: Option<String>,
    pub(crate) launch_command: Option<String>,
}

/// Says whether input was taken.
pub(crate) type InputReply = oneshot::Sender<Result<(), InputRejection>>;

/// Why input was not taken.
#[derive(Debug)]
pub(crate) enum InputRejection {
    /// The run the input was for ended.
    AgentExited,
    /// The waiting input is full, or a resize waits to take effect: the input comes back, to send
    /// again once [`AgentHandle::input_room_changed`] fires.
    Backpressured(Input),
    /// The input takes more of the terminal than all the room there is, these many bytes: it never
    /// fits.
    TooLarge(usize),
}

/// What the actor is asked to do.
pub(crate) enum AgentCommand {
    /// Takes input for run `run`, at most [`MAX_INPUT_BYTES`]. Input for any other run is refused
    /// as ended.
    WriteInput {
        input: Input,
        run: u64,
        reply: InputReply,
    },
    /// Applies an exact size to a unit fixture's terminal and screen.
    #[cfg(test)]
    ResizeTerminal(u16, u16),
    /// Adds a viewer: its snapshot goes through `reply` before any change.
    #[cfg(test)]
    AddViewer {
        viewer: u64,
        tx: ViewerSender,
        keep_scrollback: bool,
        include_scrollback: bool,
        reply: oneshot::Sender<ViewerSnapshot>,
    },
    /// Attaches to a running terminal and keeps the viewer's name for this watch.
    AttachViewer {
        viewer: u64,
        name: Option<String>,
        attachment: Option<AttachmentInfo>,
        allow_ended: bool,
        report_activity: bool,
        size: Option<Size>,
        tx: ViewerSender,
        keep_scrollback: bool,
        include_scrollback: bool,
        reply: oneshot::Sender<ViewerSnapshot>,
    },
    /// Reports a live shared viewer's capacity and any authorized colors.
    ResizeViewer {
        viewer: u64,
        size: Size,
        colors: Option<TerminalColors>,
        reply: oneshot::Sender<Result<(), ErrorBody>>,
    },
    RemoveViewer {
        viewer: u64,
    },
    ReadScreen {
        lines: usize,
        reply: oneshot::Sender<(facade_screen::Reading, ManagedAgent)>,
    },
    /// Reads the record, the input and whether the session is followed.
    Inspect {
        reply: oneshot::Sender<Inspection>,
    },
    /// Run `run` ended, `stopped` where a stop ended it, asked for by `stopped_by` where known. An
    /// earlier run's exit is ignored; the exit of a run still being installed waits until it is.
    ProcessExited {
        run: u64,
        exit: ProcessExit,
        stopped: bool,
        stopped_by: Option<Stopper>,
    },
    /// The session the CLI reported, already committed; the record shows it from now on.
    RecordSession(Option<String>),
    /// Reserves run `run` and its size. Refuses input for earlier runs and lets go of the old
    /// terminal. Keeps the ended screen and replies when the log has room for the reset.
    PrepareRestart {
        run: u64,
        cols: u16,
        rows: u16,
        reply: oneshot::Sender<()>,
    },
    /// Installs run `run`'s terminal once its process and cleared exit are committed. Finishes the
    /// old viewer frame, logs the screen reset and applies the new size before reading any output.
    /// Replies with the running record. A run that ended meanwhile then ends at once.
    InstallRun {
        run: u64,
        master: PtyMaster,
        pid: u32,
        birth: Option<String>,
        started: Instant,
        start_slot: Option<StartSlot>,
        captures: bool,
        launch_command: Option<String>,
        tools: ToolsGiven,
        tools_config: Option<PathBuf>,
        /// None leaves the screen's colors in use. Some replaces all of them, an omitted entry included.
        colors: Option<TerminalColors>,
        allow_auto_trust: bool,
        trust_note: Option<PathBuf>,
        reply: oneshot::Sender<ManagedAgent>,
    },
    /// Tells viewers the agent is removed, waits for a checkpoint being written, replies and ends
    /// the actor. The screen folder may go after the reply.
    Remove {
        reply: oneshot::Sender<()>,
    },
    /// Holds the messages of a run's start behind its prompt until [`AgentCommand::StartPrompt`]
    /// and reserves room for the prompt's rendered text.
    /// The ready signal follows settled tools or a live initializer of this run (START-42).
    AwaitPrompt {
        text: String,
        ready: oneshot::Sender<()>,
    },
    /// The start prompt of run `run`, typed before every waiting message, or None where none comes.
    StartPrompt {
        run: u64,
        prompt: Option<MessageTyping>,
    },
    /// A newer Facade Framework takes over: stop typing and reading the terminal, write the state's last
    /// facts and stop requesting optional checkpoints. Reply once no read is under way, what the
    /// last reads brought went through the screen log, and the queued input is written.
    Quiesce {
        reply: oneshot::Sender<()>,
    },
    /// The run is about to be stopped: the terminal lets go of its copy of what keeps it open, then
    /// replies. Reading, writing and the record go on until the run's exit.
    LetGoBeforeStop {
        reply: oneshot::Sender<()>,
    },
    /// A newer Facade Framework takes over: begin no paste, and reply once a begun paste is settled.
    SettlePaste {
        reply: oneshot::Sender<()>,
    },
    /// Renames the agent, publishes the record, and replies with it.
    Rename {
        name: String,
        reply: oneshot::Sender<ManagedAgent>,
    },
}

/// What an actor starts from.
pub(crate) struct ActorStart {
    pub(crate) info: ManagedAgent,
    /// The terminal; None for an agent whose terminal closed.
    pub(crate) master: Option<PtyMaster>,
    pub(crate) screen: ScreenStart,
    /// A new session whose input cannot contain a draft from an earlier session.
    pub(crate) untouched_input: bool,
    /// The colors its screen replies to color queries with, from the first output on.
    pub(crate) colors: TerminalColors,
    /// The name of the CLI rule the agent was started by.
    pub(crate) rule: Option<String>,
    /// Whether the running CLI reports its session.
    pub(crate) captures: bool,
    pub(crate) launch_command: Option<String>,
    /// Where the typist settles the messages it delivers.
    pub(crate) deliveries: Arc<dyn Ledger>,
    /// Recovery just observed the loss of the terminal for this run.
    pub(crate) observed_loss: bool,
    pub(crate) state: StateStart,
}

/// What an agent's state starts from.
pub(crate) struct StateStart {
    /// The marker for a confirmed startup trust answer in this run's private folder.
    pub(crate) trust_note: Option<PathBuf>,
    /// A configuration file that names a Facade server, for connection diagnostics.
    pub(crate) tools_config: Option<PathBuf>,
    /// The file beside the screen that keeps the state's facts.
    pub(crate) file: PathBuf,
    /// What an earlier daemon kept there.
    pub(crate) kept: Kept,
    /// The keeper reported that it had begun stopping this recovered run.
    pub(crate) keeper_stopping: bool,
    /// When the run's process started.
    pub(crate) started: Instant,
    /// The launch's process identity for CPU samples.
    pub(crate) process: Option<ProcessIdentity>,
    pub(crate) start_slot: Option<StartSlot>,
}

/// What an agent's screen starts from.
pub(crate) enum ScreenStart {
    /// An empty screen in this folder: its first checkpoint and log are written before any output
    /// is read.
    New(PathBuf),
    /// A recovered screen and its log, unless its files could not be read.
    Recovered {
        screen: Box<Screen>,
        log: Option<ScreenLog>,
        /// The size of an adopted resume, whose replayed screen is cleared before reading output.
        restart_size: Option<(u16, u16)>,
    },
    /// An ended agent with no terminal: the screen stays in its files until something needs it.
    Released,
}

/// Starts the actor of an agent at run [`FIRST_RUN`]. `rx` and `tx` are made before the CLI starts
/// or is recovered, so that an exit sent meanwhile waits for the actor. Trust stays with the person.
pub(crate) fn spawn(
    start: ActorStart,
    rx: mpsc::Receiver<AgentCommand>,
    tx: mpsc::Sender<AgentCommand>,
    changes: broadcast::Sender<AgentsUpdate>,
) -> anyhow::Result<AgentHandle> {
    spawn_with_trust(start, rx, tx, changes, false)
}

/// Starts the actor with the daemon's explicit decision for this run's native trust prompt.
pub(crate) fn spawn_with_trust(
    start: ActorStart,
    rx: mpsc::Receiver<AgentCommand>,
    tx: mpsc::Sender<AgentCommand>,
    changes: broadcast::Sender<AgentsUpdate>,
    allow_auto_trust: bool,
) -> anyhow::Result<AgentHandle> {
    let shared = Arc::new(Shared::new(start.info.clone()));
    let room = Arc::new(Notify::new());
    let (exit_tx, exit) = watch::channel(start.info.exit.clone());
    let (settled_tx, settled) = watch::channel(false);
    let (output_tx, output) = watch::channel(());
    let (incident_tx, incident) = watch::channel(Incident::default());
    // Followed from before the agent can be found, so no connection of its tools is missed.
    let running = start.info.process == ProcessState::Running && start.info.exit.is_none();
    let mut connections = ToolsConnections::new(FIRST_RUN, running);
    // START-46: Carry the keeper's confirmed stop into the recovered run's relay reading.
    connections.stopping = running && start.state.keeper_stopping;
    let (tools_tx, tools_rx) = watch::channel(connections);
    let tools = Arc::new(tools_tx);
    let handle = AgentHandle {
        id: start.info.agent_id.clone(),
        commands: tx,
        shared: shared.clone(),
        room: room.clone(),
        exit,
        settled,
        output,
        incident,
        rule: start.rule.clone(),
        start_prompt: None,
        run_change: Arc::new(tokio::sync::Mutex::new(())),
        tools: tools.clone(),
    };
    let links = actor::Links {
        shared,
        room,
        exit: exit_tx,
        settled: settled_tx,
        output: output_tx,
        changes,
        incident: incident_tx,
        tools,
        tools_connections: tools_rx,
    };
    actor::spawn(start, links, rx, allow_auto_trust)?;
    Ok(handle)
}

/// What the actor and its handles share about the agent and its runs.
struct Shared {
    /// A leaf lock: held only for a copy, a field update or a publication, which never waits.
    record: Mutex<Record>,
    /// The run that newly admitted input is for, advanced before its terminal is installed.
    run: AtomicU64,
}

struct Record {
    info: ManagedAgent,
    installed_run: u64,
    stop: Option<Arc<StopTicket>>,
    title: Option<String>,
    observed_end: bool,
    /// MSG-48: the state and detail the `agents` topic last carried.
    sent: (ManagedAgentState, Option<StateDetail>),
}

impl Record {
    fn stop_pending(&self, run: u64) -> bool {
        self.info.process == ProcessState::Running
            && self.installed_run == run
            && self
                .stop
                .as_ref()
                .is_some_and(|stop| stop.run == run && stop.pending())
    }

    /// DAPI-13: the record the `agents` topic gives, and `agent.inspect` gives the Shell and MCP: a
    /// run whose stop was accepted shows as ended by that stop until it settles.
    fn published(&self) -> ManagedAgent {
        let mut info = self.info.clone();
        if self.stop_pending(self.installed_run) {
            let stopper = self.stop.as_ref().and_then(|stop| stop.stopper.clone());
            ended_by_stop(&mut info, stopper);
        }
        info
    }

    /// DAPI-19: sent while the record's lock is held, so that publications follow the stop's state.
    fn publish(&mut self, changes: &broadcast::Sender<AgentsUpdate>) {
        let agent = self.published();
        self.sent = (agent.state, agent.state_detail.clone());
        let _ = changes.send(AgentsUpdate::Updated {
            agent: Box::new(agent),
        });
    }
}

/// What a run needs someone for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It waits for the person: `Unknown` where nothing says for what.
    Waiting(WaitKind),
    Error,
}

impl Trouble {
    fn of(info: &ManagedAgent) -> Option<Self> {
        if info.process != ProcessState::Running {
            return None;
        }
        match info.state {
            ManagedAgentState::WaitingForYou => {
                let kind = info.state_detail.as_ref().and_then(|detail| detail.kind);
                let known = kind.filter(|kind| kind.waiting_for().is_some());
                Some(Self::Waiting(known.unwrap_or(WaitKind::Unknown)))
            }
            ManagedAgentState::Error => Some(Self::Error),
            _ => None,
        }
    }
}

/// An agent's trouble, and how often it has changed: the number tells one trouble from the next of
/// its kind, even where nobody saw the agent do well between them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Incident {
    pub(crate) number: u64,
    pub(crate) trouble: Option<Trouble>,
}

/// What everyone who waits for a stop is told.
pub(crate) type StopAnswer = Result<StoppedRun, ErrorBody>;

#[derive(Clone, Debug)]
pub(crate) struct StoppedRun {
    pub(crate) exit: ProcessExit,
    // A caller removing the agent needs the exit even if the address cannot be projected.
    pub(crate) label: Result<AgentLabel, ErrorBody>,
}

/// An accepted stop of one run, shared by everyone who waits for it (LIFE-12).
pub(crate) struct StopTicket {
    pub(crate) run: u64,
    /// LIFE-15: who asked for the stop, for the run's state.
    pub(crate) stopper: Option<Stopper>,
    // The actor can record a queued run's exit and then install a different run.
    ended: OnceLock<ManagedAgent>,
    reply: watch::Sender<Option<StopAnswer>>,
}

impl StopTicket {
    fn new(run: u64, stopper: Option<Stopper>) -> Self {
        Self {
            run,
            stopper,
            ended: OnceLock::new(),
            reply: watch::channel(None).0,
        }
    }

    fn record_exit(&self, record: &ManagedAgent) {
        self.ended.get_or_init(|| record.clone());
    }

    /// The record of its run as it ended by itself, before the stop was carried out.
    pub(crate) fn ended(&self) -> Option<&ManagedAgent> {
        self.ended.get()
    }

    pub(crate) fn pending(&self) -> bool {
        self.reply.borrow().is_none()
    }

    pub(crate) fn answer(&self) -> Option<StopAnswer> {
        self.reply.borrow().clone()
    }

    pub(crate) fn settle(&self, answer: StopAnswer) {
        self.reply.send_replace(Some(answer));
    }

    pub(crate) async fn wait(&self) -> StopAnswer {
        let mut reply = self.reply.subscribe();
        reply
            .wait_for(Option::is_some)
            .await
            .expect("the stop ticket holds its sender")
            .as_ref()
            .expect("the stop has settled")
            .clone()
    }
}

/// DAPI-13: shows `info` as ended by an accepted stop, asked for by `stopper` (LIFE-15). Its exit
/// follows when the CLI has exited.
fn ended_by_stop(info: &mut ManagedAgent, stopper: Option<Stopper>) {
    info.process = ProcessState::Ended;
    info.state = ManagedAgentState::Ended;
    info.state_detail = Some(StateDetail {
        how: Some(HowEnded::Stopped),
        stopped_by: stopper,
        ..Default::default()
    });
}

impl Shared {
    fn new(info: ManagedAgent) -> Self {
        let sent = (info.state, info.state_detail.clone());
        Self {
            record: Mutex::new(Record {
                info,
                installed_run: FIRST_RUN,
                stop: None,
                title: None,
                observed_end: false,
                sent,
            }),
            run: AtomicU64::new(FIRST_RUN),
        }
    }
}

/// The way to an agent's actor. A guest's handle has no actor behind it.
#[derive(Clone)]
pub(crate) struct AgentHandle {
    id: String,
    commands: mpsc::Sender<AgentCommand>,
    shared: Arc<Shared>,
    room: Arc<Notify>,
    exit: watch::Receiver<Option<ProcessExit>>,
    settled: watch::Receiver<bool>,
    output: watch::Receiver<()>,
    incident: watch::Receiver<Incident>,
    rule: Option<String>,
    start_prompt: Option<u64>,
    run_change: Arc<tokio::sync::Mutex<()>>,
    tools: Arc<watch::Sender<ToolsConnections>>,
}

impl AgentHandle {
    /// The handle of guest `info`, a session the person started in a terminal that is not
    /// Facade Framework's. No actor answers it: whatever is sent finds the channel closed.
    pub(crate) fn guest(info: ManagedAgent) -> AgentHandle {
        let (commands, _) = mpsc::channel(1);
        AgentHandle {
            id: info.agent_id.clone(),
            commands,
            shared: Arc::new(Shared::new(info)),
            room: Arc::new(Notify::new()),
            exit: watch::channel(None).1,
            settled: watch::channel(false).1,
            output: watch::channel(()).1,
            incident: watch::channel(Incident::default()).1,
            rule: None,
            start_prompt: None,
            run_change: Arc::new(tokio::sync::Mutex::new(())),
            tools: Arc::new(watch::channel(ToolsConnections::new(FIRST_RUN, false)).0),
        }
    }

    /// Records used by tests that project agent state without starting actors or CLIs.
    #[cfg(test)]
    pub(crate) fn for_record(info: ManagedAgent, rule: String) -> Self {
        Self {
            rule: Some(rule),
            ..Self::guest(info)
        }
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// A copy of the agent's record.
    pub(crate) fn info(&self) -> ManagedAgent {
        self.shared.record.lock().unwrap().info.clone()
    }

    /// The record as the `agents` topic gives it (DAPI-13).
    pub(crate) fn published(&self) -> ManagedAgent {
        self.shared.record.lock().unwrap().published()
    }

    /// Tells the `agents` topic the record as it gives it now (DAPI-13, DAPI-19).
    pub(crate) fn publish(&self, changes: &broadcast::Sender<AgentsUpdate>) {
        self.shared.record.lock().unwrap().publish(changes);
    }

    /// The record with the number of the incident it shows.
    pub(crate) fn prompt_result_facts(&self) -> (ManagedAgent, u64) {
        let record = self.shared.record.lock().unwrap();
        (record.info.clone(), self.incident.borrow().number)
    }

    /// What the agent's runs need someone for, as it changes. It ends with the agent.
    pub(crate) fn incidents(&self) -> watch::Receiver<Incident> {
        self.incident.clone()
    }

    pub(crate) fn with_start_prompt(mut self, prompt: Option<u64>) -> Self {
        self.start_prompt = prompt;
        self
    }

    /// The prompt the installed run could still owe, if it was the original start.
    pub(crate) fn start_prompt(&self) -> Option<u64> {
        self.start_prompt.filter(|_| self.run() == FIRST_RUN)
    }

    pub(crate) fn observed_exit(&self) -> Option<ManagedAgent> {
        let record = self.shared.record.lock().unwrap();
        record.observed_end.then(|| record.info.clone())
    }

    /// The full title supplied by the terminal, for the caller to project.
    pub(crate) fn title(&self) -> Option<String> {
        self.shared.record.lock().unwrap().title.clone()
    }

    /// The installed run number and record as they stand under the same lock.
    pub(crate) fn installed_record(&self) -> (u64, ManagedAgent) {
        let record = self.shared.record.lock().unwrap();
        (record.installed_run, record.info.clone())
    }

    /// LIFE-10, LIFE-12: Accept at most one queued stop for the installed, live run, asked for by
    /// `stopper` where known (LIFE-15). A new stop is published at once (DAPI-19).
    pub(crate) fn accept_stop(
        &self,
        stopper: Option<Stopper>,
        changes: &broadcast::Sender<AgentsUpdate>,
    ) -> Option<(Arc<StopTicket>, ManagedAgent, bool)> {
        let mut record = self.shared.record.lock().unwrap();
        if record.info.process != ProcessState::Running || record.info.exit.is_some() {
            return None;
        }
        if let Some(stop) = &record.stop
            && stop.run == record.installed_run
        {
            return Some((stop.clone(), record.info.clone(), false));
        }
        let stop = Arc::new(StopTicket::new(record.installed_run, stopper));
        record.stop = Some(stop.clone());
        record.publish(changes);
        let info = record.info.clone();
        drop(record);
        self.room.notify_waiters();
        Some((stop, info, true))
    }

    /// LIFE-12: Clears the settled stop. A run that it did not end shows as running again.
    pub(crate) fn finish_stop(
        &self,
        stop: &Arc<StopTicket>,
        changes: &broadcast::Sender<AgentsUpdate>,
    ) {
        let mut record = self.shared.record.lock().unwrap();
        if record
            .stop
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, stop))
        {
            record.stop = None;
            if record.info.process == ProcessState::Running {
                record.publish(changes);
            }
        }
    }

    pub(crate) fn stop_pending(&self, run: u64) -> bool {
        self.shared.record.lock().unwrap().stop_pending(run)
    }

    /// The accepted stop of run `run` while it has not settled.
    pub(crate) fn pending_stop(&self, run: u64) -> Option<Arc<StopTicket>> {
        let record = self.shared.record.lock().unwrap();
        record
            .stop_pending(run)
            .then(|| record.stop.clone())
            .flatten()
    }

    pub(crate) fn stop_projection(&self) -> (ManagedAgent, bool) {
        let record = self.shared.record.lock().unwrap();
        (
            record.info.clone(),
            record.stop_pending(record.installed_run),
        )
    }

    pub(crate) fn is_guest(&self) -> bool {
        self.shared.record.lock().unwrap().info.guest
    }

    /// The name of the CLI rule the agent was started by.
    pub(crate) fn rule(&self) -> Option<&str> {
        self.rule.as_deref()
    }

    /// The run that input sent now is for.
    pub(crate) fn run(&self) -> u64 {
        self.shared.run.load(Ordering::SeqCst)
    }

    /// The run's exit, once it is known.
    pub(crate) fn exit(&self) -> watch::Receiver<Option<ProcessExit>> {
        self.exit.clone()
    }

    /// Becomes true once viewers were told the exit, after the run's last output.
    pub(crate) fn settled(&self) -> watch::Receiver<bool> {
        self.settled.clone()
    }

    /// Marked changed each time the agent's terminal gives output: its CLI works.
    pub(crate) fn output_seen(&self) -> watch::Receiver<()> {
        self.output.clone()
    }

    /// Fires when input reached the terminal, a size input waited for was applied, or the run
    /// ended: a sender refused for room may try again.
    pub(crate) fn input_room_changed(&self) -> Arc<Notify> {
        self.room.clone()
    }

    /// Waits for the lock that serializes adoption, stop, removal and resume.
    pub(crate) async fn lock_run_change(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.run_change.clone().lock_owned().await
    }

    /// Whether no actor takes commands any more.
    pub(crate) fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }

    /// The actor's command channel, for whoever reports a run's exit to it.
    pub(crate) fn mailbox(&self) -> mpsc::Sender<AgentCommand> {
        self.commands.clone()
    }

    /// START-46: A refused stop restores the actual relay reading of this run.
    pub(crate) fn clear_tools_stop(&self, run: u64) {
        self.tools.send_if_modified(|tools| {
            if tools.run != run || !tools.accepting || !tools.stopping {
                return false;
            }
            tools.clear_stop();
            true
        });
    }

    /// Counts one verified connection to the installed run until the guard is dropped.
    pub(crate) fn hold_tools_connection(
        &self,
        run: u64,
        stage: ToolsStage,
    ) -> Option<ToolsConnection> {
        self.tools
            .send_if_modified(|connections| {
                if connections.run != run || !connections.accepting {
                    return false;
                }
                connections.connect(stage);
                true
            })
            .then(|| ToolsConnection {
                tools: self.tools.clone(),
                run,
                stage,
            })
    }

    #[cfg(test)]
    pub(crate) fn tools_connected(&self) -> ToolsConnection {
        self.hold_tools_connection(self.run(), ToolsStage::Listed)
            .expect("the test's run accepts tool connections")
    }

    /// START-46: whether the tools keep the last relay's reading until the run ends, as during a
    /// stop.
    #[cfg(test)]
    pub(crate) fn holds_tools_to_the_end(&self) -> bool {
        let held = self.tools.borrow().held;
        held.is_some_and(|held| held.until.is_none())
    }

    /// Records when the live run's first relay connected, which a verified relay learns once it
    /// is bound to the run; later relays of the same run keep the first time.
    pub(crate) fn note_relay_connected(&self, run: u64, at: Instant) {
        self.tools.send_if_modified(|connections| {
            if connections.run != run
                || !connections.accepting
                || connections.connected_at.is_some()
            {
                return false;
            }
            connections.connected_at = Some(at);
            true
        });
    }

    /// Sends `command` to the actor, waiting for room. False where no actor takes it.
    pub(crate) async fn send(&self, command: AgentCommand) -> bool {
        self.commands.send(command).await.is_ok()
    }

    /// Records the committed YOLO setting for a resumed run.
    pub(crate) fn set_yolo(&self, yolo: bool) {
        self.shared.record.lock().unwrap().info.yolo = yolo;
    }

    /// Applies a guest's committed name. A guest has no actor to take the rename command.
    pub(crate) fn rename_guest(&self, name: String) -> ManagedAgent {
        let mut record = self.shared.record.lock().unwrap();
        record.info.name = name;
        record.info.clone()
    }

    /// A guest ended.
    pub(crate) fn mark_ended(&self) {
        self.shared.record.lock().unwrap().info.process = ProcessState::Ended;
    }
}

/// What the agent's CLI has completed with the Facade Framework server.
#[derive(Clone, Copy)]
pub(crate) enum ToolsStage {
    Initialized,
    Listed,
    /// Live presence inferred from a reconnect or verified call.
    AssumedListed,
}

/// How long to keep Working after work stops, or a published Idle or Just finished when the state
/// becomes Unknown (MSG-48). The same interval covers a temporary loss of the last verified relay
/// while the run is active (START-46).
const STATE_HOLD: Duration = Duration::from_secs(2);

/// START-46: the stage of the last verified relay to disconnect, which the run keeps for a while.
#[derive(Clone, Copy)]
struct Held {
    stage: ToolsStage,
    /// Two seconds after the disconnect. None during a stop: it then lasts until the run ends.
    until: Option<Instant>,
}

#[derive(Clone, Copy)]
struct ToolsConnections {
    run: u64,
    /// Only a live, installed run accepts new leases.
    accepting: bool,
    initialized: usize,
    listed: usize,
    /// Keeps proof of a connection even if it closed before the actor read the watch.
    verified: bool,
    /// A stop of this run began.
    stopping: bool,
    held: Option<Held>,
    /// When this run's first Facade Framework relay connected to the daemon.
    connected_at: Option<Instant>,
    /// When this run's tools were first listed: verified and usable.
    listed_at: Option<Instant>,
}

impl ToolsConnections {
    fn new(run: u64, accepting: bool) -> Self {
        Self {
            run,
            accepting,
            initialized: 0,
            listed: 0,
            verified: false,
            stopping: false,
            held: None,
            connected_at: None,
            listed_at: None,
        }
    }

    fn connect(&mut self, stage: ToolsStage) {
        *self.count(stage) += 1;
        self.verified = true;
        // A reconnect ends a two-second hold, not a stop's.
        if self.held.is_some_and(|held| held.until.is_some()) {
            self.held = None;
        }
        if matches!(stage, ToolsStage::Listed | ToolsStage::AssumedListed) {
            self.listed_at.get_or_insert_with(Instant::now);
        }
    }

    fn disconnect(&mut self, stage: ToolsStage, now: Instant) {
        *self.count(stage) -= 1;
        if !self.accepting || self.listed != 0 || self.initialized != 0 {
            return;
        }
        let until = (!self.stopping).then_some(now + STATE_HOLD);
        self.held.get_or_insert(Held { stage, until });
    }

    /// A stop that begins while a hold lasts keeps it until the run ends.
    fn stop(&mut self, now: Instant) {
        self.stopping = true;
        if let Some(held) = &mut self.held
            && held.until.is_some_and(|until| now < until)
        {
            held.until = None;
        }
    }

    /// A refused stop gives back the actual reading.
    fn clear_stop(&mut self) {
        self.stopping = false;
        if self.held.is_some_and(|held| held.until.is_none()) {
            self.held = None;
        }
    }

    fn count(&mut self, stage: ToolsStage) -> &mut usize {
        match stage {
            ToolsStage::Initialized => &mut self.initialized,
            ToolsStage::Listed | ToolsStage::AssumedListed => &mut self.listed,
        }
    }
}

/// One open connection at a verified stage of an agent's run.
pub(crate) struct ToolsConnection {
    tools: Arc<watch::Sender<ToolsConnections>>,
    run: u64,
    stage: ToolsStage,
}

impl Drop for ToolsConnection {
    fn drop(&mut self) {
        self.tools.send_if_modified(|connections| {
            if connections.run != self.run {
                return false;
            }
            connections.disconnect(self.stage, Instant::now());
            true
        });
    }
}

/// `framework/screens/`: one folder per agent, made and deleted here.
pub(crate) struct Screens {
    folder: PathBuf,
}

impl Screens {
    pub(crate) fn new(folder: PathBuf) -> Screens {
        Screens { folder }
    }

    /// The folder of agent `id`'s screen.
    pub(crate) fn folder(&self, id: &str) -> PathBuf {
        self.folder.join(id)
    }

    /// Deletes agent `id`'s screen folder; one already gone is fine. Blocks.
    pub(crate) fn remove(&self, id: &str) -> std::io::Result<()> {
        match std::fs::remove_dir_all(self.folder(id)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }

    /// Deletes the screen folders of agents not in `kept`, as recovery finds them. Blocks.
    pub(crate) fn delete_without_records(&self, kept: &HashSet<String>) {
        let entries = match std::fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => return warn_screens(&self.folder.display().to_string(), &err),
        };
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if kept.contains(&id) {
                continue;
            }
            facade_base::log::write(
                "daemon",
                "info",
                &format!("deleting the screen folder of {id}: it has no agent record"),
            );
            if let Err(err) = std::fs::remove_dir_all(entry.path()) {
                warn_screens(&id, &err);
            }
        }
    }
}

fn warn_screens(what: &str, err: &std::io::Error) {
    facade_base::log::write(
        "daemon",
        "warn",
        &format!("could not clean up the screen folders at {what}: {err}"),
    );
}
