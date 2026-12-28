//! What runs of an agent: one actor task that owns its terminal, screen, state, status glyph,
//! typist, viewers and the start of each run, and the handle the runtime reaches it through.
//!
//! The actor answers commands before it reads more output, and reads at most 64 KiB at a time.
//! Output goes into the screen log before the screen parses it. Each run of the CLI has a number:
//! input and exits name the run they are meant for, so nothing meant for an ended run reaches the
//! run that resumes the agent in the same terminal.
//!
//! The components the actor owns never modify one another. `actor.rs` passes information between
//! them.

mod actor;
mod card;
mod enter;
mod frames;
mod glyph;
mod person;
mod readiness;
mod reading;
mod screen;
mod startup_diagnostic;
mod startup_window;
mod state;
mod terminal;
mod typist;
mod viewers;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::api_v1::Size;
use facade_base::key_input::{MAX_INPUT_BYTES, PASTE_END, PASTE_START};
use facade_base::model::agent::AttachmentInfo;
use facade_base::model::error::ErrorBody;
use facade_base::model::message::Sender;
use facade_base::process::{ProcessExit, ProcessIdentity, ProcessState};
use facade_base::terminal::PtyMaster;
use facade_base::{
    model::agent::{
        ManagedAgentState, Said, StateDetail, Stopper, ToolsReason, ToolsState, WaitKind,
    },
    model::terminal::{InputInfo, TerminalColors},
};
use facade_screen::Screen;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::runtime::events::{Reporter, RunId};
use crate::runtime::ledger::Ledger;
use crate::runtime::runs::ToolsGiven;

pub(crate) use frames::release_view_storage;
use screen::{ScreenLog, narrows_selector};
pub(crate) use screen::{recover_screen, saved_size, screen_writes, stop_optional_checkpoints};
pub(crate) use state::{Kept, instant_of};
pub(crate) use typist::MessageTyping;
pub use typist::Typing;
use viewers::ViewerSender;
pub use viewers::{ViewerChange, ViewerReceiver, ViewerSnapshot};
pub(crate) use viewers::{viewer_channel, viewer_channel_with_exit};

/// Rows of scrollback each agent's screen keeps.
const SCROLLBACK_ROWS: usize = 10_000;
/// The room of an agent's command channel.
pub(crate) const MAX_QUEUED_COMMANDS: usize = 1024;
/// The number of an agent's first run.
pub(crate) const FIRST_RUN: u64 = 1;

/// A launch's place among those its machine starts at once (START-63). Dropping it gives the place
/// back, which the actor does once the CLI's startup settles.
pub struct StartSlot {
    _place: Box<dyn Send + Sync>,
}

impl StartSlot {
    /// The place that `guard` holds until it is dropped.
    pub fn new(guard: impl Send + Sync + 'static) -> StartSlot {
        StartSlot {
            _place: Box::new(guard),
        }
    }
}

/// The pause after an Escape, so that the CLI does not read it with the next key as Alt.
const ESCAPE_DELAY: Duration = Duration::from_millis(50);
/// The longest a CLI takes to draw what it read: what the input shows is waited for this long. On
/// 2026-11-24 the slowest of 59 messages to a CLI on a machine starting ten others took 2.5 seconds.
const SLOWEST_DRAW: Duration = Duration::from_millis(2500);
/// How long a run may start without evidence of startup progress (START-44, START-46).
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// Grace period measured from the first verified relay connection, subject to `MAX_START_TIME`
/// (START-44, START-46).
const RELAY_GRACE: Duration = Duration::from_secs(120);
/// Startup limit with evidence of progress. A relay that connects at the initial deadline still
/// gets the full grace period (START-44, START-46).
pub const MAX_START_TIME: Duration = START_TIMEOUT.saturating_add(RELAY_GRACE);

// The screen log sizes its largest record by what one feed takes; a read never brings more.
const _: () = assert!(terminal::MAX_READ_BYTES <= screen::MAX_FEED_BYTES);

/// What was said to an agent, and who said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    /// The submitted text.
    pub text: String,
    /// The person or agent who submitted the text.
    pub sender: Sender,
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
        console: Option<facade_kernel::interface::typing::ConsoleTyping>,
    ) -> usize {
        match self {
            Input::Raw(keys) => keys.len(),
            Input::Typed(typing) => typing.most_bytes(console),
            Input::Message(message) => message.most_bytes(console),
        }
    }
}

/// The status and the current terminal facts, taken at one moment.
#[derive(Clone, Debug)]
pub struct Inspection {
    /// The agent's status.
    pub status: Status,
    /// The state of the message input as shown on the CLI's screen.
    pub input: InputInfo,
    /// The colors the screen returns in response to terminal color queries.
    pub colors: TerminalColors,
    /// Whether the session the CLI reports is followed.
    pub session_tracking: bool,
    /// The names supplied by attached viewers. Empty after the run ends.
    pub viewers: Vec<String>,
    /// The attachment type and machine ID for each terminal attached through Shell or VS Code.
    /// Empty after the run ends.
    pub attachments: Vec<AttachmentInfo>,
    /// The launch command shown to the person, if known.
    pub launch_command: Option<String>,
}

/// Says whether input was taken.
type InputReply = oneshot::Sender<Result<(), InputRejection>>;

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
        reply: oneshot::Sender<(facade_screen::LastLines, Status)>,
    },
    /// Reads the status, the input and whether the session is followed.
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
    /// The session the CLI reported, already saved. Replies once the status shows it.
    RecordSession {
        session: Option<String>,
        reply: oneshot::Sender<()>,
    },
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
    /// The run reports to `events` from then on. Replies with the status once that shows it
    /// running. A run that ended meanwhile then ends at once.
    InstallRun {
        run: u64,
        events: Reporter,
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
        reply: oneshot::Sender<Status>,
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
    /// The answer comes at once: whether the run took it.
    StartPrompt {
        run: u64,
        prompt: Option<MessageTyping>,
        reply: InputReply,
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
}

/// What an actor starts from.
pub(crate) struct ActorStart {
    /// The agent's ID, which names it in the log and in its screen's files.
    pub id: String,
    pub status: Status,
    /// The terminal; None for an agent whose terminal closed.
    pub master: Option<PtyMaster>,
    pub screen: ScreenStart,
    /// A new session whose input cannot contain a draft from an earlier session.
    pub untouched_input: bool,
    /// The colors its screen replies to color queries with, from the first output on.
    pub colors: TerminalColors,
    /// The name of the CLI rule the agent was started by.
    pub rule: Option<String>,
    /// Whether the running CLI reports its session.
    pub captures: bool,
    /// Whether Facade Framework may answer the CLI's workspace trust prompt for this run.
    /// Otherwise, the person must answer it.
    pub allow_auto_trust: bool,
    pub launch_command: Option<String>,
    /// Where the typist settles the messages it delivers.
    pub deliveries: Arc<dyn Ledger>,
    pub state: StateStart,
}

/// What an agent's state starts from.
pub(crate) struct StateStart {
    /// The run's launch notes, for a note once the CLI took an answer to its startup trust question.
    pub trust_note: Option<PathBuf>,
    /// A configuration file that names a Facade server, for connection diagnostics.
    pub tools_config: Option<PathBuf>,
    /// The folder containing the agent's screen files and saved state.
    pub folder: PathBuf,
    /// What an earlier daemon kept there.
    pub kept: Kept,
    /// The keeper reported that it had begun stopping this recovered run.
    pub keeper_stopping: bool,
    /// When the run's process started.
    pub started: Instant,
    /// The launch's process identity for CPU samples.
    pub process: Option<ProcessIdentity>,
    pub start_slot: Option<StartSlot>,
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

/// Starts the agent's actor at run [`FIRST_RUN`]. The actor reports events through `events`. The
/// caller creates `rx` and `tx` before starting or recovering the CLI so the channel can queue an
/// exit notification until the actor starts.
pub(crate) fn spawn(
    start: ActorStart,
    rx: mpsc::Receiver<AgentCommand>,
    tx: mpsc::Sender<AgentCommand>,
    events: Reporter,
) -> anyhow::Result<AgentHandle> {
    let shared = Arc::new(Shared::new(start.status.clone()));
    let room = Arc::new(Notify::new());
    let (exit_tx, exit) = watch::channel(start.status.exit.clone());
    let (settled_tx, settled) = watch::channel(false);
    let (output_tx, output) = watch::channel(());
    // Followed from before the agent can be found, so no connection of its tools is missed.
    let running = start.status.process == ProcessState::Running && start.status.exit.is_none();
    let mut connections = ToolsConnections::new(FIRST_RUN, running);
    // START-46: Carry the keeper's confirmed stop into the recovered run's relay reading.
    connections.stopping = running && start.state.keeper_stopping;
    let (tools_tx, tools_rx) = watch::channel(connections);
    let tools = Arc::new(tools_tx);
    let handle = AgentHandle {
        id: start.id.clone(),
        commands: tx,
        shared: shared.clone(),
        room: room.clone(),
        exit,
        settled,
        output,
        tools: tools.clone(),
    };
    let links = actor::Links {
        shared,
        room,
        exit: exit_tx,
        settled: settled_tx,
        output: output_tx,
        events,
        tools,
        tools_connections: tools_rx,
    };
    actor::spawn(start, links, rx)?;
    Ok(handle)
}

/// What runs of an agent, at one moment. The rest of the agent's record is its lister's.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// The run this is about: the last one installed.
    pub run: RunId,
    /// Whether the run's process is still running or has ended.
    pub process: ProcessState,
    /// The process ID for this run, if known.
    pub pid: Option<u32>,
    /// The process's exit details, if available.
    pub exit: Option<ProcessExit>,
    /// The terminal's width in columns, if known.
    pub cols: Option<u16>,
    /// The terminal's height in rows, if known.
    pub rows: Option<u16>,
    /// The CLI's session, once it is saved.
    pub session: Option<String>,
    /// The agent's current state.
    pub state: ManagedAgentState,
    /// Additional details about the agent's state, if available.
    pub state_detail: Option<StateDetail>,
    /// The latest submission through the agent's terminal, if any.
    pub said: Option<Said>,
    /// The availability of Facade Framework's tools to the CLI.
    pub tools_state: ToolsState,
    /// Why the CLI cannot use the tools, if known.
    pub tools_reason: Option<ToolsReason>,
    /// The full title the CLI gave its terminal.
    pub title: Option<String>,
    /// The agent's current wait or error, if any, and a count of changes to that status.
    pub incident: Incident,
}

impl Status {
    /// The status of a first run in `state`, which nothing else is known of yet.
    pub(crate) fn new(state: ManagedAgentState) -> Status {
        Status {
            run: RunId(FIRST_RUN),
            process: ProcessState::Running,
            pid: None,
            exit: None,
            cols: None,
            rows: None,
            session: None,
            state,
            state_detail: None,
            said: None,
            tools_state: ToolsState::NotInjected,
            tools_reason: None,
            title: None,
            incident: Incident::default(),
        }
    }
}

/// What the actor and its handles share about the agent and its runs.
struct Shared {
    /// A leaf lock: held only for a copy or a field update, which never waits.
    record: Mutex<Record>,
    /// The run that newly admitted input is for, advanced before its terminal is installed.
    run: AtomicU64,
}

struct Record {
    status: Status,
    /// The runs that take no more input, one entry for each [`Refusal`].
    refused: Vec<u64>,
    /// MSG-48: the state and detail that clients last saw.
    sent: (ManagedAgentState, Option<StateDetail>),
}

impl Record {
    fn refuses(&self, run: u64) -> bool {
        self.refused.contains(&run)
    }
}

/// What a run needs someone for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It waits for the person: `Unknown` where nothing says for what.
    Waiting(WaitKind),
    /// The agent is in the Error state.
    Error,
}

impl Trouble {
    fn of(status: &Status) -> Option<Self> {
        if status.process != ProcessState::Running {
            return None;
        }
        match status.state {
            ManagedAgentState::WaitingForYou => {
                let kind = status.state_detail.as_ref().and_then(|detail| detail.kind);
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Incident {
    /// The number of times `trouble` has changed, including changes to or from `None`.
    pub number: u64,
    /// The current wait or error, if any.
    pub trouble: Option<Trouble>,
}

impl Shared {
    fn new(status: Status) -> Self {
        let sent = (status.state, status.state_detail.clone());
        let run = AtomicU64::new(status.run.0);
        Self {
            record: Mutex::new(Record {
                status,
                refused: Vec::new(),
                sent,
            }),
            run,
        }
    }

    /// The status as clients are about to see it, which the actor keeps for MSG-48. A run that
    /// takes no more input shows as ended to them.
    fn show(&self) -> Status {
        let mut record = self.record.lock().unwrap();
        record.sent = if record.refuses(record.status.run.0) {
            (ManagedAgentState::Ended, None)
        } else {
            (record.status.state, record.status.state_detail.clone())
        };
        record.status.clone()
    }
}

/// Keeps a run from taking input. Dropping it lets the run take input again.
#[must_use = "the run takes input again once this is dropped"]
pub struct Refusal {
    shared: Arc<Shared>,
    run: u64,
}

impl Drop for Refusal {
    fn drop(&mut self) {
        let mut record = self.shared.record.lock().unwrap();
        if let Some(at) = record.refused.iter().position(|run| *run == self.run) {
            record.refused.swap_remove(at);
        }
    }
}

/// The way to an agent's actor.
#[derive(Clone)]
pub(crate) struct AgentHandle {
    id: String,
    commands: mpsc::Sender<AgentCommand>,
    shared: Arc<Shared>,
    room: Arc<Notify>,
    exit: watch::Receiver<Option<ProcessExit>>,
    settled: watch::Receiver<bool>,
    output: watch::Receiver<()>,
    tools: Arc<watch::Sender<ToolsConnections>>,
}

impl AgentHandle {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// A copy of the agent's status.
    pub(crate) fn status(&self) -> Status {
        self.shared.record.lock().unwrap().status.clone()
    }

    /// The status, noted as shown to clients now (MSG-48).
    pub(crate) fn mark_status_shown(&self) -> Status {
        self.shared.show()
    }

    /// LIFE-10: from now on run `run` takes no input, also from senders that wait for room. None
    /// where it is not the installed run or has ended.
    pub(crate) fn refuse_input(&self, run: u64) -> Option<Refusal> {
        {
            let mut record = self.shared.record.lock().unwrap();
            let status = &record.status;
            if status.run.0 != run
                || status.process != ProcessState::Running
                || status.exit.is_some()
            {
                return None;
            }
            record.refused.push(run);
        }
        self.room.notify_waiters();
        Some(Refusal {
            shared: self.shared.clone(),
            run,
        })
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
    #[cfg(any(test, feature = "test-support"))]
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
}

/// What the agent's CLI has completed with the Facade Framework server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolsStage {
    /// The CLI has initialized the connection.
    Initialized,
    /// The CLI has listed the tools.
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
#[must_use = "the connection counts until this is dropped"]
pub struct ToolsConnection {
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
