//! The actor task: it owns the terminal, the logged screen, the state, the status glyph, the
//! typist, the viewers and the start of each run, and passes what one of them learns to the others.
//! None of them calls another.
//!
//! The status is shared with the handles under a leaf lock. Only the actor changes it once it runs,
//! and only here are its changes reported: at once for a start, an exit and a CLI that waits for
//! the person or reports an error, otherwise batched.

use std::cell::OnceCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::reading::Reading;
use facade_base::api_v1::Size;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::Sender;
use facade_base::process::{self, ProcessExit, ProcessIdentity, ProcessState};
use facade_base::system::{SYSTEM, System};
use facade_base::task::blocking_in_place;
use facade_base::test_points::gate_for_test;
use facade_base::{
    model::agent::{ManagedAgentState, StateReason, Stopper, ToolsReason, ToolsState, WaitKind},
    model::terminal::{DEFAULT_TERMINAL_SIZE, InputState},
};
use facade_kernel::rules::catalog::Cli;
use facade_kernel::rules::reading;
use facade_kernel::rules::typing;
use facade_screen::{CursorRowWrites, InputEvent, ParsedOutput, StatusEvent, TerminalColors};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::card::{CardReader, Showed};
use super::frames::Frames;
use super::glyph::Glyph;
use super::person::{
    ComposerKey, ENTER_DRAWN_AFTER, ENTER_READ_AGAIN, HeldEnter, KeyOffset, PersonInput,
    PersonKeys, SinceEnter, Submitting, TypedLine,
};
use super::readiness::{Press, Readiness, StartView};
use super::screen::LoggedScreen;
use super::startup_diagnostic::StartupDiagnostic;
use super::state::{Kept, StateTracker, UnknownHold, Viewing, keep};
use super::terminal::{
    CheckedInput, DeliveryInput, MAX_READ_BYTES, Terminal, TerminalEvent, TerminalWait,
};
use super::typist::input_gate::InputGate;
use super::typist::{BoxWrites, DeliveryWrite, InputObservation, MessageTyping, Typing, Typist};
use super::viewers::{ViewKind, ViewerRequest, Viewers};
use super::{
    ActorStart, AgentCommand, FIRST_RUN, Input, InputRejection, Inspection, MAX_INPUT_BYTES,
    ScreenStart, Shared, StartSlot, Submission, ToolsConnections, Trouble,
};
use crate::runtime::RunId;
use crate::runtime::events::Reporter;

/// How long size, title and state changes wait to go out together.
const PUBLISH_DELAY: Duration = Duration::from_millis(200);
/// How often viewers behind are looked at for room, though the CLI writes nothing.
const CATCH_UP_INTERVAL: Duration = Duration::from_millis(50);
/// The most output read at once from a terminal nobody read: before removal, and after recovery.
const MAX_DRAIN_BYTES: usize = 4 * 1024 * 1024;
/// How long a run's last output may take to arrive once its exit is known.
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
/// The interval for coalescing output before reading the CLI's screen status.
const SCREEN_STATUS_DELAY: Duration = Duration::from_millis(200);
const ERASE_SAVED_LINES: &[u8] = b"\x1b[3J";
/// The batching delay, which a debug build lets a test set through `FACADE_TEST_PUBLISH_AFTER_MS`.
fn publish_delay() -> Duration {
    #[cfg(debug_assertions)]
    {
        static SET: std::sync::LazyLock<Option<Duration>> = std::sync::LazyLock::new(|| {
            std::env::var("FACADE_TEST_PUBLISH_AFTER_MS")
                .ok()
                .and_then(|ms| ms.parse().ok())
                .map(Duration::from_millis)
        });
        if let Some(set) = *SET {
            return set;
        }
    }
    PUBLISH_DELAY
}

fn log(level: &str, message: &str) {
    facade_base::log::write("daemon", level, message);
}

/// What the actor shares with the agent's handles.
pub(super) struct Links {
    pub(super) shared: Arc<Shared>,
    pub(super) room: Arc<Notify>,
    pub(super) exit: watch::Sender<Option<ProcessExit>>,
    pub(super) settled: watch::Sender<bool>,
    /// Marked at each output, for whoever follows the CLI's work, such as its session.
    pub(super) output: watch::Sender<()>,
    /// Where the installed run reports.
    pub(super) events: Reporter,
    /// The actor changes the generation and whether it accepts tool connections.
    pub(super) tools: Arc<watch::Sender<ToolsConnections>>,
    pub(super) tools_connections: watch::Receiver<ToolsConnections>,
}

/// Builds the actor from `start` and runs it on its own task.
pub(super) fn spawn(
    start: ActorStart,
    links: Links,
    commands: mpsc::Receiver<AgentCommand>,
    allow_auto_trust: bool,
) -> anyhow::Result<()> {
    let colors = start.colors;
    let recovered = !matches!(start.screen, ScreenStart::New(_));
    let mut actor = new_actor(start, links, recovered)?;
    // The status shows the state from the start.
    actor.record_state();
    tokio::spawn(async move {
        actor
            .run(commands, recovered, allow_auto_trust, colors)
            .await;
    });
    Ok(())
}

fn new_actor(start: ActorStart, links: Links, recovered: bool) -> anyhow::Result<Actor> {
    let ActorStart {
        id,
        status,
        master,
        screen,
        untouched_input,
        rule,
        captures,
        launch_command,
        deliveries,
        state,
        ..
    } = start;
    // The agent reads its CLI by what this build has under the rule's name.
    let cli = crate::runtime::catalog::cli_if_valid(rule.as_deref());
    if let ScreenStart::Recovered { log: Some(log), .. } = &screen {
        links.shared.record.lock().unwrap().status.title = log.recovered_title.clone();
    }
    let person = PersonKeys::default();
    let input_box = state.kept.input_box();
    let mut tracker = {
        let replayed = match &screen {
            ScreenStart::Recovered {
                screen,
                restart_size: None,
                ..
            } => Some(screen.as_ref()),
            _ => None,
        };
        StateTracker::new(
            cli,
            state.started,
            state.kept,
            status.exit.as_ref(),
            replayed,
        )
    };
    if recovered {
        tracker.recovered(Instant::now());
    }
    let mut input_gate = InputGate::default();
    input_gate.report(tracker.native_wait());
    let terminal = Terminal::new(master)?;
    Ok(Actor {
        readiness: Readiness::new(cli, &id),
        id,
        links,
        terminal,
        screen: None,
        screen_start: Some(screen),
        state: tracker,
        startup_diagnostic: StartupDiagnostic::default(),
        tools_config: state.tools_config,
        trust_note: state.trust_note,
        input_gate,
        glyph: Glyph::new(cli),
        narrow_selector: super::narrows_selector(rule.as_deref()),
        glyph_at: None,
        facts: state.file,
        kept: None,
        keeping: None,
        state_changed: false,
        state_at: None,
        unknown_hold: UnknownHold::default(),
        startup_at: None,
        start_process: state.process,
        start_slot: state.start_slot,
        screen_status_at: None,
        typist: Typist::new(
            cli,
            cli.and_then(|cli| typing::console(cli, SYSTEM == System::Windows)),
            deliveries,
        )
        .with_stored(input_box),
        viewers: Viewers::new(),
        ready_at: None,
        person,
        escape_may_edit: false,
        held_enter: None,
        typed_line: None,
        submitting: VecDeque::new(),
        held: VecDeque::new(),
        ordered_input: false,
        cli,
        captures,
        launch_command,
        undrawn: None,
        recovered,
        process: status.process,
        exit: status.exit,
        exit_sent: false,
        drain_deadline: None,
        run: FIRST_RUN,
        #[cfg(feature = "perf")]
        output_recorded: None,
        #[cfg(feature = "perf")]
        key_echo: (0, None),
        next_run: None,
        early_exit: None,
        pending_size: None,
        pending_restart: None,
        start_prompt_bytes: None,
        prompt_ready: None,
        quiet: false,
        quieting: None,
        settling: None,
        drawn_at: None,
        input_drawn_at: None,
        catch_up_at: None,
        publish_at: None,
        typist_at: None,
        pending_delivery: None,
        pending_tool_write: None,
        deferred_replies: Vec::new(),
        replies_dropped: false,
        untouched_input,
        before_input_box: untouched_input && !recovered,
        card: CardReader::default(),
        start_rows: untouched_input && !recovered,
    })
}

/// How far a measurement build followed the person's last key input.
#[cfg(feature = "perf")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyEcho {
    Queued,
    Written,
    Read,
    Shown,
}

struct HeldInput {
    came: Instant,
    input: Input,
    startup_menu_keys: bool,
}

struct Actor {
    id: String,
    links: Links,
    terminal: Terminal,
    /// The screen, from once the actor task began.
    screen: Option<LoggedScreen>,
    /// What the screen starts from, taken as the task begins.
    screen_start: Option<ScreenStart>,
    state: StateTracker,
    startup_diagnostic: StartupDiagnostic,
    /// The run's configured server file, kept until a connection deadline is reported.
    tools_config: Option<PathBuf>,
    trust_note: Option<PathBuf>,
    input_gate: InputGate,
    glyph: Glyph,
    /// Whether this CLI's screen counts columns as the CLI does (TERM-45).
    narrow_selector: bool,
    /// When the next working glyph frame is due.
    glyph_at: Option<Instant>,
    /// The file beside the screen that keeps the state's facts.
    facts: PathBuf,
    /// Hands changed facts to the task that keeps them; None while quiet or once removed.
    kept: Option<watch::Sender<Kept>>,
    keeping: Option<JoinHandle<()>>,
    /// Something the state rests on changed since the record last took it.
    state_changed: bool,
    /// When to read the state again though nothing changed.
    state_at: Option<Instant>,
    /// MSG-48: keeps a published Idle or Just finished while the reading is Unknown for a moment.
    unknown_hold: UnknownHold,
    /// Next sample or deadline while the CLI or its relay starts.
    startup_at: Option<Instant>,
    start_process: Option<ProcessIdentity>,
    start_slot: Option<StartSlot>,
    /// When to read the CLI's screen for its status.
    screen_status_at: Option<Instant>,
    typist: Typist,
    viewers: Viewers,
    readiness: Readiness,
    ready_at: Option<Instant>,
    person: PersonKeys,
    /// An undecided escape sequence in the input box's context.
    escape_may_edit: bool,
    held_enter: Option<HeldEnter>,
    /// The line a person last submitted with Enter, until a frame shows the CLI took it.
    typed_line: Option<TypedLine>,
    /// Issued Enters in input order, each waiting for its preceding output to be observed.
    submitting: VecDeque<Submitting>,
    /// External input in the order it came, with when: each goes on once nothing makes it wait.
    held: VecDeque<HeldInput>,
    /// Keep the held FIFO ordered through a sequence and the input it held back.
    ordered_input: bool,
    cli: Option<&'static Cli>,
    /// Whether the running CLI reports its session.
    captures: bool,
    launch_command: Option<String>,
    /// Why the screen may not show the CLI's input yet; cleared once the CLI writes.
    undrawn: Option<&'static str>,
    /// The run was running before this daemon took it over.
    recovered: bool,
    /// The process state viewers' snapshots carry.
    process: ProcessState,
    exit: Option<ProcessExit>,
    exit_sent: bool,
    /// When to tell viewers the exit though the run's output has not all been read.
    drain_deadline: Option<Instant>,
    run: u64,
    /// The last run whose first output a measurement build recorded.
    #[cfg(feature = "perf")]
    output_recorded: Option<u64>,
    /// A measurement build's count of the person's key inputs, and the last one's echo stage.
    #[cfg(feature = "perf")]
    key_echo: (u64, Option<KeyEcho>),
    /// The pending run and requested size. Its exit may arrive before its terminal.
    next_run: Option<(u64, Size)>,
    early_exit: Option<(ProcessExit, bool, Option<Stopper>)>,
    /// A size waiting for a full log's checkpoint writer; input waits until it is applied.
    pending_size: Option<SizeRequest>,
    /// The preparation reply waiting for a full log's checkpoint writer.
    pending_restart: Option<oneshot::Sender<()>>,
    /// Bytes reserved for the first prompt while later messages wait behind it.
    start_prompt_bytes: Option<usize>,
    prompt_ready: Option<oneshot::Sender<()>>,
    /// A newer Facade Framework takes over: no reading, no typing.
    quiet: bool,
    quieting: Option<oneshot::Sender<()>>,
    settling: Option<oneshot::Sender<()>>,
    /// When the CLI last sent output, for the startup wait.
    drawn_at: Option<Instant>,
    /// When CLI output last drew on the input cursor's row.
    input_drawn_at: Option<Instant>,
    catch_up_at: Option<Instant>,
    publish_at: Option<Instant>,
    typist_at: Option<Instant>,
    pending_delivery: Option<PendingDelivery>,
    pending_tool_write: Option<PendingToolWrite>,
    /// Replies waiting for a partial Attach escape to finish or expire.
    deferred_replies: Vec<u8>,
    /// Dropped terminal-query replies were logged.
    replies_dropped: bool,
    /// Whether any key could have changed the initial input.
    untouched_input: bool,
    /// The input box has yet to appear in a fresh run.
    before_input_box: bool,
    /// MSG-58, MSG-60, MSG-61. What the message box showed of the person's line, and the box
    /// learned where no message stored one.
    card: CardReader,
    /// A new session whose conversation has not begun: what its start pushed off the screen can go.
    start_rows: bool,
}

struct PendingDelivery {
    write: Vec<u8>,
    kind: DeliveryWrite,
    deadline: Instant,
    read_through: Option<u64>,
}

impl PendingDelivery {
    fn matches(&self, kind: DeliveryWrite) -> bool {
        std::mem::discriminant(&self.kind) == std::mem::discriminant(&kind)
    }

    fn terminal_input(&mut self) -> DeliveryInput<'_> {
        DeliveryInput {
            bytes: &self.write,
            read_through: &mut self.read_through,
            deadline: self.deadline,
            pastes: matches!(self.kind, DeliveryWrite::Paste | DeliveryWrite::Body),
        }
    }
}

struct PendingToolWrite {
    write: Vec<u8>,
    deadline: Instant,
    read_through: Option<u64>,
}

impl PendingToolWrite {
    fn terminal_input(&mut self) -> CheckedInput<'_> {
        CheckedInput::ToolStart {
            bytes: &self.write,
            deadline: self.deadline,
            read_through: &mut self.read_through,
        }
    }
}

/// A size determined from the live viewers, or an exact size in a unit fixture.
enum SizeRequest {
    Shared,
    #[cfg(test)]
    Direct(Size),
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl Actor {
    fn screen(&self) -> &LoggedScreen {
        self.screen
            .as_ref()
            .expect("the screen exists while the actor runs")
    }

    fn screen_mut(&mut self) -> &mut LoggedScreen {
        self.screen
            .as_mut()
            .expect("the screen exists while the actor runs")
    }

    /// The run ended, or a resume began: the CLI's screen says nothing of the current run.
    fn ended(&self) -> bool {
        self.exit.is_some() || self.next_run.is_some()
    }

    fn publish(&self) {
        self.links.events.changed();
    }

    fn publish_soon(&mut self) {
        self.publish_at
            .get_or_insert_with(|| Instant::now() + publish_delay());
    }

    fn publish_now(&mut self) {
        self.publish_at = None;
        self.publish();
    }

    async fn run(
        &mut self,
        mut commands: mpsc::Receiver<AgentCommand>,
        recovered: bool,
        allow_auto_trust: bool,
        colors: TerminalColors,
    ) {
        Box::pin(self.begin(recovered, allow_auto_trust, colors)).await;
        // A recovered run's first viewer needs the glyph from its restored evidence.
        self.publish_state();
        loop {
            if !self.typist.pasting()
                && let Some(reply) = self.settling.take()
            {
                let _ = reply.send(());
            }
            let full = self.screen().is_full();
            let sync_at = self
                .screen()
                .screen()
                .synchronized_update_deadline()
                .map(Instant::from_std);
            let enter_at = self.enter_wake();
            let held_at = self.held_wake();
            let esc_at = self.person.pending_escape_deadline();
            let wait = if !self.terminal.is_closed() && !full && !self.quiet {
                TerminalWait::ReadAndWrite
            } else {
                TerminalWait::WriteOnly
            };
            let can_issue = self.delivery_can_issue();
            if !self.quiet
                && (self.typist.reads_input() || self.pending_tool_write.is_some())
                && let Some(at) = self.input_gate.recheck()
            {
                self.typist_at = Some(self.typist_at.map_or(at, |wake| wake.min(at)));
            }
            let can_write_tool = self.tool_write_can_issue();
            let waiting = self.screen().checkpoint_waiting();
            let writing = self.screen().checkpoint_running();
            let input = self
                .pending_tool_write
                .as_mut()
                .filter(|_| can_write_tool)
                .map(PendingToolWrite::terminal_input)
                .or_else(|| {
                    self.pending_delivery
                        .as_mut()
                        .filter(|_| can_issue)
                        .map(|delivery| CheckedInput::Delivery(delivery.terminal_input()))
                });
            let screen = self
                .screen
                .as_mut()
                .expect("the screen exists while the actor runs");
            let (admission, checkpoint) = screen.checkpoint_waits();
            tokio::select! {
                biased;
                command = commands.recv() => {
                    let Some(command) = command else { break };
                    if !self.take_command(command).await {
                        break;
                    }
                }
                _ = self.startup_diagnostic.finish(), if self.startup_diagnostic.checking() => {
                    self.state_changed = true;
                }
                // Continuous terminal output must not hold back a glyph frame.
                _ = sleep_until(self.glyph_at), if self.glyph_at.is_some() => self.advance_glyph(),
                _ = sleep_until(self.startup_at), if self.startup_at.is_some() => {
                    self.state_changed = true;
                }
                // TERM-48. An eligible checkpoint can proceed while the PTY stays readable.
                slot = admission, if waiting => self.screen_mut().admit_checkpoint(slot),
                event = self.terminal.ready_with_input(wait, input) => self.take_terminal(event),
                Ok(()) = self.links.tools_connections.changed() => {
                    self.state_changed = true;
                }
                _ = sleep_until(self.typist_at), if self.typist_at.is_some() => self.type_next(),
                // The start's steps read the screen, which a quiet agent reads no more.
                _ = sleep_until(self.ready_at), if self.ready_at.is_some() && !self.quiet => {
                    self.step_start();
                    self.type_next();
                }
                written = checkpoint, if writing => {
                    self.screen_mut().finish_checkpoint(written);
                    self.after_checkpoint();
                }
                _ = sleep_until(sync_at), if sync_at.is_some() && !full => self.end_sync(),
                _ = sleep_until(self.drain_deadline), if self.drain_deadline.is_some() => {
                    self.send_exit();
                }
                _ = sleep_until(self.publish_at), if self.publish_at.is_some() => self.publish_now(),
                _ = sleep_until(self.catch_up_at), if self.catch_up_at.is_some() => self.catch_up(),
                _ = sleep_until(self.screen_status_at), if self.screen_status_at.is_some() => {
                    self.read_screen_status();
                }
                _ = sleep_until(self.state_at), if self.state_at.is_some() => {
                    self.state_changed = true;
                }
                _ = sleep_until(enter_at), if enter_at.is_some() => self.follow_enter(),
                // What this turn ends with settles an Escape (MSG-39) and lets the held input go.
                _ = sleep_until(esc_at), if esc_at.is_some() => {}
                _ = sleep_until(held_at), if held_at.is_some() => {}
            }
            self.end_turn().await;
        }
    }

    /// What every turn of the loop ends with: the state into the record, the start prompt told the
    /// start settled, and an unneeded screen let go.
    async fn end_turn(&mut self) {
        self.release_held();
        if self.state_changed {
            self.publish_state();
        }
        if self.viewers.take_removed() {
            self.take_size(SizeRequest::Shared);
        }
        if self.viewers.is_watched()
            && let Some(interval) = self.glyph.frame_interval()
        {
            self.glyph_at
                .get_or_insert_with(|| Instant::now() + interval);
        } else {
            self.glyph_at = None;
        }
        if self.prompt_ready.is_some()
            && self.start_prompt_ready()
            && let Some(ready) = self.prompt_ready.take()
        {
            let _ = ready.send(());
        }
        if self.screen_unneeded() {
            self.screen_mut().let_go().await;
        }
        self.screen_mut().rest_frame();
    }

    /// Releases the first prompt after tools settle or while a live initializer awaits discovery.
    fn start_prompt_ready(&self) -> bool {
        if self.links.shared.record.lock().unwrap().status.tools_state != ToolsState::Connecting {
            return true;
        }
        let connections = *self.links.tools_connections.borrow();
        connections.run == self.run && connections.accepting && connections.initialized > 0
    }

    /// Sets the screen up, starts keeping the state's facts, and takes up a run that is under way.
    async fn begin(&mut self, recovered: bool, allow_auto_trust: bool, colors: TerminalColors) {
        let (cols, rows) = {
            let record = self.links.shared.record.lock().unwrap();
            (
                record.status.cols.unwrap_or(DEFAULT_TERMINAL_SIZE.0),
                record.status.rows.unwrap_or(DEFAULT_TERMINAL_SIZE.1),
            )
        };
        let folder = self.facts.parent().map(PathBuf::from).unwrap_or_default();
        let screen_start = self.screen_start.take().expect("the screen starts once");
        let (mut screen, restart_size) = match screen_start {
            ScreenStart::New(folder) => (
                LoggedScreen::create(folder, &self.id, cols, rows).await,
                None,
            ),
            ScreenStart::Recovered {
                screen,
                log,
                restart_size,
            } => (
                LoggedScreen::recovered(folder, &self.id, *screen, log),
                restart_size,
            ),
            ScreenStart::Released => (LoggedScreen::released(folder, &self.id), None),
        };
        screen.set_colors(colors);
        screen.set_narrow_selector(self.narrow_selector);
        self.screen = Some(screen);
        self.set_status_glyph(None);
        // The screen folder exists now; the facts are kept there.
        self.start_keeping();
        // MSG-43. A recovered run goes by the screen its log replays, also where the log is not
        // whole: what Facade Framework types next makes the CLI draw that part again.
        self.undrawn = (!recovered).then_some("the CLI has not produced any output yet");
        // A new run readies its tools and may answer its trust question.
        if !recovered && self.exit.is_none() {
            self.ready_at = self.readiness.begin(
                self.state.started(),
                self.state.tools_given(),
                allow_auto_trust,
            );
        }
        // An agent recovered without a terminal has no output left to drain.
        if self.exit.is_some() && !self.terminal.is_open() {
            self.exit_sent = true;
            self.links.settled.send_replace(true);
        }
        if self.exit.is_some() && self.terminal.is_open() {
            // It ended while no daemon read its terminal: its last output, then viewers are told.
            self.drain_deadline = Some(Instant::now() + OUTPUT_DRAIN_TIMEOUT);
        }
        if !recovered || !self.terminal.is_open() {
            return;
        }
        if let Some((cols, rows)) = restart_size {
            self.restart_screen(cols, rows);
        } else {
            let (cols, rows) = self.size();
            // The last logged size; this also undoes a redraw nudge a failed daemon left.
            self.terminal.set_size(cols, rows);
        }
        if self.process != ProcessState::Running {
            return;
        }
        if self.state.uses_native_reports() && self.state.answers_ask() {
            // MSG-48. Keep replayed paint and any frame already open on the earlier side of the
            // boundary: only the CLI's own redraw can show that a question was answered.
            self.screen_mut().mark_pending_frame_earlier();
        }
        let read = self.read_unread_output();
        if read == 0 && !self.screen().is_full() && !self.whole_frame() {
            // MSG-43. The previous daemon may have crashed after reading the end of the frame
            // but before logging it. The CLI will not resend those bytes, so close the frame here.
            self.feed_own(b"\x1b[?2026l");
        }
        // Its output may have changed the title since clients took their snapshots.
        self.publish();
        // The replayed composer may have crossed the restart without a complete live frame: the
        // CLI's own next frame shows its status.
        let needs_redraw = self.state.watches_question_composer()
            || (self.state.native_wait().is_none() && self.input_gate.blocks_delivery());
        if !needs_redraw {
            // MSG-43. The screen its log replays says now what the CLI shows of its status, after
            // a crash too: no redraw is asked for.
            facade_base::perf_mark!("c4.status.armed", self.id, 2);
            self.screen_status_at = Some(Instant::now());
        }
    }

    fn size(&self) -> (u16, u16) {
        let screen = self.screen().screen();
        (screen.cols(), screen.rows())
    }

    fn start_keeping(&mut self) {
        let (kept, changes) = watch::channel(self.state.kept());
        self.kept = Some(kept);
        self.keeping = Some(tokio::spawn(keep(self.facts.clone(), changes)));
    }

    /// Ends the task keeping the facts once it wrote the last of them.
    async fn stop_keeping(&mut self) {
        drop(self.kept.take());
        if let Some(keeping) = self.keeping.take() {
            let _ = keeping.await;
        }
    }

    /// Answers one command. False once the actor is done.
    async fn take_command(&mut self, command: AgentCommand) -> bool {
        match command {
            AgentCommand::WriteInput { input, run, reply } => {
                let _ = reply.send(self.take_input(input, run));
            }
            #[cfg(test)]
            AgentCommand::ResizeTerminal(cols, rows) => {
                self.take_size(SizeRequest::Direct(Size { cols, rows }));
            }
            #[cfg(test)]
            AgentCommand::AddViewer {
                viewer,
                tx,
                keep_scrollback,
                include_scrollback,
                reply,
            } => {
                self.add_viewer(ViewerRequest {
                    viewer,
                    kind: ViewKind::Test,
                    size: None,
                    tx,
                    keep_scrollback,
                    include_scrollback,
                    reply,
                })
                .await;
            }
            AgentCommand::AttachViewer {
                viewer,
                name,
                attachment,
                allow_ended,
                report_activity,
                size,
                tx,
                keep_scrollback,
                include_scrollback,
                reply,
            } => {
                self.add_viewer(ViewerRequest {
                    viewer,
                    kind: ViewKind::Attach {
                        name,
                        attachment,
                        allow_ended,
                        report_activity,
                    },
                    size,
                    tx,
                    keep_scrollback,
                    include_scrollback,
                    reply,
                })
                .await;
            }
            AgentCommand::ResizeViewer {
                viewer,
                size,
                colors,
                reply,
            } => {
                let _ = reply.send(self.resize_viewer(viewer, size, colors));
            }
            AgentCommand::RemoveViewer { viewer } => self.viewers.remove(viewer),
            AgentCommand::ReadScreen { lines, reply } => {
                if self.screen_mut().hold().await {
                    self.record_title();
                    let status = self.links.shared.record.lock().unwrap().status.clone();
                    let _ = reply.send((self.screen().screen().read(lines), status));
                }
            }
            AgentCommand::Inspect { reply } => {
                let title_unknown = (self.links.shared.record.lock().unwrap())
                    .status
                    .title
                    .is_none();
                if title_unknown && !self.screen().is_held() && self.screen_mut().hold().await {
                    self.record_title();
                }
                let status = self.links.shared.record.lock().unwrap().status.clone();
                let _ = reply.send(Inspection {
                    status,
                    input: self.read_screen_input().info,
                    colors: self.screen().colors(),
                    session_tracking: self.captures && !self.ended(),
                    viewers: if self.ended() {
                        Vec::new()
                    } else {
                        self.viewers.names()
                    },
                    attachments: if self.ended() {
                        Vec::new()
                    } else {
                        self.viewers.attachments()
                    },
                    launch_command: self.launch_command.clone(),
                });
            }
            AgentCommand::ProcessExited {
                run,
                exit,
                stopped,
                stopped_by,
            } => {
                gate_for_test("before-exit-reaches-agent");
                if self.next_run.is_some_and(|(number, _)| number == run) {
                    self.early_exit.get_or_insert((exit, stopped, stopped_by));
                } else if run == self.run && self.exit.is_none() {
                    self.end_run(exit, stopped, stopped_by);
                }
            }
            AgentCommand::RecordSession { session, reply } => {
                let changed = {
                    let mut record = self.links.shared.record.lock().unwrap();
                    std::mem::replace(&mut record.status.session, session.clone()) != session
                };
                if changed {
                    self.publish();
                }
                let _ = reply.send(());
            }
            AgentCommand::PrepareRestart {
                run,
                cols,
                rows,
                reply,
            } => self.prepare_restart(run, cols, rows, reply).await,
            AgentCommand::InstallRun {
                run,
                events,
                master,
                pid,
                birth,
                started,
                start_slot,
                captures,
                launch_command,
                tools,
                tools_config,
                colors,
                allow_auto_trust,
                trust_note,
                reply,
            } => {
                let Some((_, Size { cols, rows })) =
                    self.next_run.filter(|(number, _)| *number == run)
                else {
                    return true;
                };
                if let Err(err) = self.terminal.install(master) {
                    log(
                        "warn",
                        &format!("Could not read the resumed terminal of {}: {err}", self.id),
                    );
                    return true;
                }
                self.restart_screen(cols, rows);
                if let Some(colors) = colors {
                    self.screen_mut().set_colors(colors);
                }
                // Dropping old viewers at restart leaves the new run at its requested size.
                self.viewers.take_removed();
                self.catch_up_at = Some(Instant::now());
                self.next_run = None;
                (self.exit, self.exit_sent, self.drain_deadline) = (None, false, None);
                self.process = ProcessState::Running;
                self.links.events = events;
                self.captures = captures;
                self.launch_command = launch_command;
                self.undrawn = Some("the CLI has not produced any output since it resumed");
                self.recovered = false;
                self.input_drawn_at = None;
                self.links.settled.send_replace(false);
                let _ = self.links.exit.send(None);
                self.state.restarted(started, tools);
                self.start_process = birth.map(|birth| ProcessIdentity { pid, birth });
                self.start_slot = start_slot;
                self.startup_diagnostic = StartupDiagnostic::default();
                self.tools_config = tools_config;
                self.trust_note = trust_note;
                self.input_gate = InputGate::default();
                self.glyph.restart();
                self.glyph_at = None;
                self.set_status_glyph(None);
                self.untouched_input = false;
                self.before_input_box = false;
                self.start_rows = false;
                self.ready_at = self.readiness.begin(
                    self.state.started(),
                    self.state.tools_given(),
                    allow_auto_trust,
                );
                self.record_state();
                if self.early_exit.is_none() {
                    // Offer the new generation before the installed run becomes visible.
                    self.links.tools.send_modify(|tools| tools.accepting = true);
                }
                let status = {
                    let mut record = self.links.shared.record.lock().unwrap();
                    record.status.run = RunId(run);
                    record.status.pid = Some(pid);
                    record.status.process = ProcessState::Running;
                    record.status.exit = None;
                    record.status.clone()
                };
                self.publish_now();
                let _ = reply.send(status);
                if let Some((exit, stopped, stopped_by)) = self.early_exit.take() {
                    self.end_run(exit, stopped, stopped_by);
                }
            }
            AgentCommand::Remove { reply } => {
                self.drain_for_removal();
                self.send_exit();
                let exit = self.exit.clone();
                let screen = self
                    .screen
                    .as_mut()
                    .expect("the screen exists while the actor runs");
                self.viewers.finish(screen.screen(), exit.as_ref());
                screen.finish().await;
                // The last facts are written before the screen folder goes.
                self.stop_keeping().await;
                let _ = reply.send(());
                return false;
            }
            AgentCommand::Quiesce { reply } => {
                gate_for_test("agent-quiesce");
                (self.quiet, self.typist_at) = (true, None);
                self.screen_mut().stop_optional_checkpoints();
                self.pending_delivery = None;
                self.pending_tool_write = None;
                self.typist.hold_pastes();
                self.terminal.close_paste(&self.typist.paste_closer());
                // It reads no more, so the person's keys go as they come.
                self.let_enter_go();
                self.release_held();
                // No read is under way once it replies, and what the last reads brought went
                // through the screen log, so the next daemon reads on from there.
                self.terminal.stop_reading().await;
                // The last facts are written before the next daemon reads them.
                self.stop_keeping().await;
                self.quieting = Some(reply);
                self.confirm_input_drained();
            }
            AgentCommand::LetGoBeforeStop { reply } => {
                // START-46: Mark the stop before releasing the signal pipe.
                self.links
                    .tools
                    .send_modify(|tools| tools.stop(Instant::now()));
                self.terminal.let_go_before_stop();
                let _ = reply.send(());
            }
            AgentCommand::SettlePaste { reply } => {
                if self.typist.hold_pastes() {
                    self.pending_delivery = None;
                }
                self.settling = Some(reply);
            }
            // A run that ended takes no prompt: dropping `ready` says so.
            AgentCommand::AwaitPrompt { text, ready } => {
                if !self.ended() {
                    self.start_prompt_bytes =
                        Some(MessageTyping::bytes_for(&text, self.typist.typing()));
                    self.prompt_ready = Some(ready);
                }
            }
            AgentCommand::StartPrompt { run, prompt, reply } => {
                if run == self.run {
                    self.start_prompt_bytes = None;
                    self.prompt_ready = None;
                }
                let _ = reply.send(prompt.map_or(Ok(()), |prompt| self.take_prompt(prompt, run)));
                self.type_next();
                self.links.room.notify_waiters();
            }
        }
        true
    }

    /// Takes the start prompt of run `run` into the room held for it, or says why not.
    fn take_prompt(&mut self, prompt: MessageTyping, run: u64) -> Result<(), InputRejection> {
        if run != self.run || self.exit.is_some() || !self.terminal.is_open() {
            return Err(InputRejection::AgentExited);
        }
        let bytes = prompt.most_bytes(self.typist.typing());
        if bytes > MAX_INPUT_BYTES {
            return Err(InputRejection::TooLarge(bytes));
        }
        self.typist.deliver_first(prompt);
        Ok(())
    }

    /// Takes input for run `run`, or says why not.
    fn take_input(&mut self, input: Input, run: u64) -> Result<(), InputRejection> {
        if run != self.run
            || self.exit.is_some()
            || !self.terminal.is_open()
            || self.links.shared.record.lock().unwrap().refuses(run)
        {
            return Err(InputRejection::AgentExited);
        }
        let bytes = input.most_bytes(self.typist.typing());
        if bytes > MAX_INPUT_BYTES {
            return Err(InputRejection::TooLarge(bytes));
        }
        // Input sent after a resize must not reach the CLI before the new size.
        if self.pending_size.is_some() || bytes > self.room() {
            facade_base::test_points::mark_for_test("input-without-room");
            return Err(InputRejection::Backpressured(input));
        }
        match input {
            external @ (Input::Raw(_) | Input::Typed(_)) => {
                #[cfg(feature = "perf")]
                if matches!(external, Input::Raw(_)) {
                    self.key_echo.0 += 1;
                    self.key_echo.1 = Some(KeyEcho::Queued);
                    facade_base::perf_mark!("c3.daemon.key", self.id, self.key_echo.0);
                }
                let came = Instant::now();
                self.ordered_input |= external.is_sequence();
                let startup_menu_keys = self.untouched_input
                    && self.before_input_box
                    && !self.ordered_input
                    && self.held.is_empty()
                    && !self.waits(came, &external)
                    && !self.typist.types_calls()
                    && self.submitting.is_empty()
                    && match &external {
                        Input::Raw(keys) => super::person::menu_keys(keys),
                        Input::Typed(typing) => typing.menu_keys(),
                        _ => false,
                    }
                    && self.read_screen_input().info.state == InputState::Interaction;
                self.held.push_back(HeldInput {
                    came,
                    input: external,
                    startup_menu_keys,
                });
                self.release_held();
            }
            message => {
                self.give_typist(message);
                self.type_next();
            }
        }
        Ok(())
    }

    /// Hands a call or a message to the typist; keys are not its.
    fn give_typist(&mut self, input: Input) {
        match input {
            Input::Typed(typing) => self.typist.push(typing),
            Input::Message(message) => self.typist.deliver(message),
            Input::Raw(_) => {}
        }
    }

    /// The room left for input, after queued input and the first prompt's reservation.
    fn room(&self) -> usize {
        let enter = self.held_enter.is_some();
        let console = self.typist.typing();
        let held: usize = self
            .held
            .iter()
            .map(|held| held.input.most_bytes(console))
            .sum();
        let used = self.terminal.queued()
            + self.deferred_replies.len()
            + self.typist.held_bytes()
            + self
                .pending_tool_write
                .as_ref()
                .map_or(0, |write| write.write.len())
            + usize::from(enter)
            + held
            + self.start_prompt_bytes.unwrap_or(0);
        MAX_INPUT_BYTES.saturating_sub(used)
    }

    /// Queues the CLI's replies to terminal queries, dropping a batch that does not fit.
    fn queue_replies(&mut self, replies: Vec<u8>) {
        if replies.is_empty() || self.exit.is_some() || self.terminal.is_closed() {
            return;
        }
        if replies.len() <= self.room() {
            if self.person.pending_escape_deadline().is_some() {
                self.deferred_replies.extend(replies);
            } else {
                self.terminal.push_input(&replies);
            }
        } else if !self.replies_dropped {
            self.replies_dropped = true;
            log(
                "warn",
                "waiting input is full; terminal-query replies are being dropped",
            );
        }
    }

    fn release_replies(&mut self) {
        if !self.deferred_replies.is_empty() && self.person.pending_escape_deadline().is_none() {
            let replies = std::mem::take(&mut self.deferred_replies);
            self.terminal.push_input(&replies);
        }
    }

    fn can_resize(&self) -> bool {
        self.process == ProcessState::Running && self.terminal.is_open()
    }

    fn resize_viewer(
        &mut self,
        viewer: u64,
        size: Size,
        colors: Option<TerminalColors>,
    ) -> Result<(), ErrorBody> {
        if !self.can_resize() || !self.viewers.update_capacity(viewer, size) {
            return Err(ErrorBody::new(
                Reason::NotFound,
                "Reopen the terminal watch to resize it",
            ));
        }
        if let Some(colors) = colors {
            self.screen_mut().set_named_colors(colors);
        }
        self.take_size(SizeRequest::Shared);
        Ok(())
    }

    /// Applies a resize or leaves it for the checkpoint writer to make room.
    fn take_size(&mut self, request: SizeRequest) {
        if !self.can_resize() {
            return;
        }
        let size = match request {
            SizeRequest::Shared => self.viewers.shared_size(None),
            #[cfg(test)]
            SizeRequest::Direct(size) => Some(size),
        };
        let Some(Size { cols, rows }) = size else {
            if matches!(self.pending_size, Some(SizeRequest::Shared)) {
                self.pending_size = None;
                self.links.room.notify_waiters();
            }
            return;
        };
        if matches!(request, SizeRequest::Shared) && self.size() == (cols, rows) {
            if self.pending_size.take().is_some() {
                self.links.room.notify_waiters();
            }
            return;
        }
        if self.screen().is_full() {
            // The size waits for the checkpoint writer.
            self.pending_size = Some(request);
            return;
        }
        self.apply_requested_size(cols, rows);
    }

    fn apply_requested_size(&mut self, cols: u16, rows: u16) {
        if self.resize(cols, rows) {
            self.publish_soon();
        } else {
            self.viewers.redraw_all();
        }
        if self.viewers.is_behind() {
            self.catch_up_at = Some(Instant::now());
        }
    }

    /// Logs and applies a size to the screen, then to the terminal. Answers whether the status's
    /// size changed, which redraws viewers.
    fn resize(&mut self, cols: u16, rows: u16) -> bool {
        if (cols, rows) != self.size() {
            self.screen_mut().checkpoint_if_due();
            if self.pending_delivery.take().is_some() {
                self.typist_at = Some(Instant::now());
            }
        }
        self.screen_mut().resize(cols, rows);
        self.terminal.set_size(cols, rows);
        {
            let mut record = self.links.shared.record.lock().unwrap();
            let status = &mut record.status;
            if (status.cols, status.rows) == (Some(cols), Some(rows)) {
                return false;
            }
            (status.cols, status.rows) = (Some(cols), Some(rows));
        }
        self.viewers.redraw_all();
        true
    }

    /// The checkpoint writer finished: a size can be applied and restart preparation can reply.
    fn after_checkpoint(&mut self) {
        if self.screen().is_full() {
            return;
        }
        if let Some(request) = self.pending_size.take() {
            self.take_size(request);
            self.links.room.notify_waiters();
        }
        self.admit_viewers();
        if let Some(reply) = self.pending_restart.take() {
            let _ = reply.send(());
        }
        if self.typist.reads_input() {
            self.type_next();
        }
    }

    /// What the terminal did.
    fn take_terminal(&mut self, event: TerminalEvent) {
        match event {
            TerminalEvent::Read => self.take_output(),
            TerminalEvent::Closed { checking_delivery } => {
                self.deferred_replies = Vec::new();
                if checking_delivery && self.typist.pasting() {
                    self.type_next();
                    self.follow_submitted_enters(Instant::now());
                }
                self.confirm_input_drained();
                // The CLI's side closed: a known exit goes to viewers now.
                if self.drain_deadline.is_some() {
                    self.send_exit();
                }
            }
            TerminalEvent::ReadFailed(error) => self.terminal_read_failed(error),
            TerminalEvent::Wrote => {
                #[cfg(feature = "perf")]
                self.key_echo_reached(KeyEcho::Queued, KeyEcho::Written, "c3.terminal.written");
                self.wrote_input();
            }
            TerminalEvent::DeliveryIssued { offset, wrote } => {
                self.unknown_hold.facade_typed();
                let pending = self
                    .pending_delivery
                    .take()
                    .expect("the terminal issued its intent");
                if matches!(pending.kind, DeliveryWrite::Paste | DeliveryWrite::Body) {
                    self.escape_may_edit = false;
                    // MSG-58. A message's paste ends the person's line so far.
                    self.card.end_line();
                }
                if matches!(pending.kind, DeliveryWrite::Submit) {
                    self.input_drawn_at = None;
                    self.screen_mut().mark_pending_frame_earlier();
                }
                self.typist
                    .delivery_issued(pending.kind, offset, pending.write.len());
                if wrote {
                    self.wrote_input();
                }
            }
            TerminalEvent::ToolWriteIssued { offset, wrote } => {
                self.pending_tool_write
                    .take()
                    .expect("the terminal issued a startup stroke");
                self.typist.tool_write_issued(offset);
                // MSG-58. A start's own keys end the person's line so far.
                self.card.end_line();
                let frame = self.screen().frame();
                self.readiness.tool_write_issued(&frame);
                if wrote {
                    self.wrote_input();
                }
            }
            TerminalEvent::ToolWriteExpired => {
                self.step_start();
                self.type_next();
            }
            TerminalEvent::WriteFailed(err) => {
                self.stop_input(&format!(
                    "{}'s terminal stopped accepting input: {err}",
                    self.id
                ));
            }
        }
    }

    fn confirm_input_drained(&mut self) {
        // Replies awaiting classification can still follow a tail sent before handover ends.
        if self.terminal.queued() == 0
            && let Some(reply) = self.quieting.take()
        {
            let _ = reply.send(());
        }
    }

    fn terminal_read_failed(&mut self, error: std::io::Error) {
        if self.terminal.is_open() {
            self.terminal.detach();
        }
        self.stop_input(&format!(
            "{}'s terminal stopped returning output: {error}",
            self.id
        ));
        if self.drain_deadline.is_some() {
            self.send_exit();
        }
    }

    fn wrote_input(&mut self) {
        let written = self.terminal.input_through();
        if let Some(at) = self
            .typist
            .note_tool_write(written, self.terminal.written_at())
        {
            self.readiness.tool_write_arrived(at);
        }
        self.links.room.notify_waiters();
        if self.typist.busy() {
            self.type_next();
        }
        if self.readiness.readies_tools() {
            self.ready_at = Some(Instant::now());
        }
        self.confirm_input_drained();
    }

    /// The CLI wrote: into the log and the screen, then to everyone who follows it.
    /// Marks the person's last key input reaching `next` from `from`.
    #[cfg(feature = "perf")]
    fn key_echo_reached(&mut self, from: KeyEcho, next: KeyEcho, stage: &'static str) {
        if self.key_echo.1 == Some(from) {
            self.key_echo.1 = (next != KeyEcho::Shown).then_some(next);
            facade_base::perf_mark!(stage, self.id, self.key_echo.0);
        }
    }

    fn take_output(&mut self) {
        #[cfg(feature = "perf")]
        self.key_echo_reached(KeyEcho::Written, KeyEcho::Read, "c3.echo.read");
        #[cfg(feature = "perf")]
        if self.output_recorded != Some(self.run) {
            self.output_recorded = Some(self.run);
            facade_base::perf_mark!("c4.cli.output", self.id, self.run);
        }
        self.apply_output();
        self.follow_output();
    }

    /// MSG-33. The typist reads the frame a read of the CLI's output ended in, once a read: what
    /// the CLI drew and replaced within one read is no change.
    fn observe_input_view(&mut self, at: Instant) {
        let logged = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        let screen = logged.screen();
        if !self.typist.reads_input() {
            // The next message looks at the screen afresh.
            self.typist.forget_view();
            return;
        }
        if !screen.output_frame_complete() || screen.awaiting_sync_end() {
            return;
        }
        if self.input_gate.take_asked() {
            self.typist.question_showed();
        }
        let drawn = self.drawn_at.unwrap_or(at);
        self.typist.observe_view(logged.frame(), at, drawn);
    }

    fn apply_output(&mut self) {
        self.links.output.send_replace(());
        let received = Instant::now();
        self.drawn_at = Some(received);
        let output = self.terminal.output().to_vec();
        self.state.startup_wrote(received, output.len());
        let earlier = self.terminal.output_precedes_submission()
            || self.terminal.output_precedes_delivery_write()
            || self.terminal.output_precedes_draft_edit();
        // MSG-39. A key went to the question that was open in all that the CLI had written by then.
        if self.terminal.has_draft_edit() && self.asks() {
            self.terminal.question_open_at_read();
        }
        if self.terminal.read_starts_after_write()
            || self.terminal.read_starts_at_paste()
            || self.terminal.read_starts_at_draft_edit()
        {
            self.screen_mut().mark_pending_frame_earlier();
        }
        let (fed, drew_input) = self.feed_cli_output(&output);
        self.observe_input_view(received);
        let screen = self.screen().screen();
        if self.undrawn.is_some()
            && screen.output_frame_complete()
            && !screen.awaiting_sync_end()
            && !super::reading::visible(screen).trim().is_empty()
        {
            self.undrawn = None;
        }
        if !earlier && drew_input {
            self.input_drawn_at = Some(received);
        }
        #[cfg(feature = "perf")]
        if !fed.viewer_output.is_empty() && self.viewers.is_watched() {
            self.key_echo_reached(KeyEcho::Read, KeyEcho::Shown, "c3.view.sent");
        }
        self.viewers.show(&fed);
        self.take_parsed(fed);
        self.admit_viewers();
        self.wake_behind_viewers();
        self.screen_mut().checkpoint_if_due();
    }

    /// MSG-58. Record a submitted line only if the box clears before the deadline. A missing box, a
    /// question or an ambiguous Escape cannot confirm submission. After the deadline, keep the line
    /// for another Enter only while every frame still shows a draft. A delivery that may occupy the
    /// input cancels the pending line. Returns whether it recorded the line.
    fn follow_typed_line(
        line: &mut Option<TypedLine>,
        typist: &Typist,
        state: &mut StateTracker,
        escape_pending: bool,
        showed: Showed,
    ) -> bool {
        let Some(pending) = line else {
            return false;
        };
        if typist.occupies_input() {
            *line = None;
            return false;
        }
        if escape_pending {
            return false;
        }
        pending.drafted &= showed == Showed::Line;
        if Instant::now() >= pending.until {
            if !pending.drafted {
                *line = None;
            }
            return false;
        }
        if showed != Showed::Empty {
            return false;
        }
        // MSG-58. The first frame that shows the box empty after the Enter ends the line: the CLI
        // took what the box showed of it, if it showed any.
        let Some(text) = line.take().and_then(|taken| taken.draft) else {
            return false;
        };
        state.said(Submission {
            text,
            sender: Sender::person(),
        });
        true
    }

    /// MSG-58. Keys that go into the input after the person's Enter, a tool's or an Escape of the
    /// person's told from a longer key, end what frames can say of that Enter's line, whatever the
    /// keys are: the line is said only where a frame before them showed the box empty. The
    /// person's other keys end it one by one as they go on (`external_keys`).
    fn keys_follow_enter(&mut self, keys: &[ComposerKey]) {
        if !keys.is_empty() {
            self.typed_line = None;
        }
    }

    fn observes_submission(&self) -> bool {
        let before_edit = self
            .terminal
            .output_before_following_edit()
            .is_none_or(|before| self.terminal.output_position() <= before);
        self.submitting.front().is_some_and(|submission| {
            submission.cleared_at.is_none()
                && (before_edit || self.terminal.next_edit_is_provisional())
        })
    }

    fn submission_reached_edit(&self) -> bool {
        self.terminal
            .output_before_following_edit()
            .is_some_and(|before| self.terminal.output_position() >= before)
    }

    fn submission_cut_off(&self) -> bool {
        !self.terminal.next_edit_is_provisional() && self.submission_reached_edit()
    }

    fn submission_confirmed(terminal: &Terminal, submission: &Submitting) -> bool {
        submission.cleared_at.is_some_and(|frame| {
            terminal.submission_issued_before(submission.through, frame)
                && terminal
                    .output_before_following_edit()
                    .is_none_or(|before| frame <= before)
        })
    }

    fn submission_ready(&self, submission: &Submitting) -> bool {
        Self::submission_confirmed(&self.terminal, submission)
    }

    fn observe_submissions(
        submitting: &mut VecDeque<Submitting>,
        typist: &Typist,
        read: impl Fn() -> Reading,
        writes: CursorRowWrites,
        after_paste: bool,
        empty_at: Option<u64>,
        before_next: bool,
    ) {
        let reading = OnceCell::new();
        let frame = || reading.get_or_init(&read).clone();
        if let Some(first) = submitting.front_mut() {
            Self::observe_submission(
                first,
                typist,
                frame,
                after_paste && writes != CursorRowWrites::None,
                empty_at,
            );
        }
        if before_next && let Some(next) = submitting.get_mut(1) {
            Self::observe_submission(
                next,
                typist,
                frame,
                after_paste && writes == CursorRowWrites::Current,
                None,
            );
        }
    }

    /// The paste and its empty frame may already be waiting together when reads resume. Only a
    /// complete draft and the Enter's empty frame with no interaction between them count.
    fn observe_submission(
        submitting: &mut Submitting,
        typist: &Typist,
        read: impl FnOnce() -> Reading,
        after_paste: bool,
        empty_at: Option<u64>,
    ) {
        let Submitting {
            over_draft,
            cleared_at,
            ..
        } = submitting;
        if cleared_at.is_some() || !after_paste && !*over_draft {
            return;
        }
        let frame = read();
        if frame.info.state == InputState::Interaction {
            *over_draft = false;
        } else if after_paste && frame.info.state == InputState::Draft && typist.message_in_input()
        {
            *over_draft = true;
        } else if *over_draft && Submitting::is_taken(&frame) {
            *cleared_at = empty_at;
        }
    }

    fn follow_output(&mut self) {
        // A quiet agent starts and types nothing more: the next daemon does.
        if self.quiet {
            return;
        }
        if self.readiness.is_under_way()
            && (self.state.native_working() || self.typist.owns_draft())
        {
            self.readiness.stop_trust();
        }
        // The CLI drew: the start, a message waiting for the input and the person's Enter look
        // again.
        if self.readiness.is_under_way() {
            self.step_start();
            self.type_next();
        } else if self.typist.reads_input() {
            self.type_next();
        }
        self.follow_enter();
    }

    /// Applies reports and complete frames in the order the CLI emitted them.
    fn feed_cli_output(&mut self, output: &[u8]) -> (ParsedOutput, bool) {
        let (cli, ended) = (self.cli, self.ended());
        let after_paste = self.terminal.output_follows_paste();
        let position = self.terminal.output_position();
        let read_start = self.terminal.output_read_start();
        let after_enter = self.terminal.output_follows_first_submission();
        let before_next = self.terminal.output_between_submissions();
        let observes_submission = self.observes_submission();
        let state_changed = &mut self.state_changed;
        let escape_pending = self.person.lone_escape();
        let keys = &self.person.text;
        let (typed_line, quiet) = (&mut self.typed_line, self.quiet);
        let card = &mut self.card;
        let (state, gate, typist, submitting, terminal) = (
            &mut self.state,
            &mut self.input_gate,
            &mut self.typist,
            &mut self.submitting,
            &mut self.terminal,
        );
        let mut drew_input = None;
        let mut observe = |event: InputEvent<'_>, frames: &Frames| match event {
            InputEvent::Status {
                event,
                start,
                sync_open,
            } => {
                let report_start = start.and_then(|offset| read_start.checked_add_signed(offset));
                state.take_event(event.clone(), sync_open);
                if matches!(event, StatusEvent::Report(_))
                    && !report_start
                        .is_some_and(|start| terminal.output_follows_delivery_write_at(start))
                {
                    typist.before_enter(state.native_working());
                }
                let native_wait = state.native_wait();
                settle_answers(gate, terminal);
                gate.report(native_wait);
                if native_wait.is_some() {
                    let evidence = report_start.filter(|_| matches!(event, StatusEvent::Report(_)));
                    if let Some(start) = evidence {
                        observe_delivery_interaction(typist, terminal, start);
                    }
                    interrupt_submissions(typist, submitting, terminal, evidence);
                }
            }
            InputEvent::Frame(screen, terminal_writes) => {
                let whole = !screen.is_drawing() && !screen.awaiting_sync_end();
                let watch = gate.blocks_delivery()
                    || typist.reads_input()
                    || observes_submission
                    || before_next
                    || state.watches_question_composer();
                if watch {
                    let frame_closed = screen.synchronized_update_deadline().is_none();
                    let frame_follows_write = screen.frame_follows_input_boundary();
                    let complete = frame_closed && frame_follows_write;
                    let frame = frames.of(screen);
                    let reading = Reading::at(cli, ended, None, &frame, keys);
                    let redrawn = complete
                        && screen.output_frame_complete()
                        && (!state.watches_question_composer()
                            || state.answer_redrawn(screen, &frame));
                    let writes = terminal_writes;
                    let input_written = writes == CursorRowWrites::Current;
                    *drew_input.get_or_insert(false) |= input_written;
                    if frame_closed
                        && state.observe_question_composer(
                            redrawn
                                && matches!(
                                    reading.info.state,
                                    InputState::Usable | InputState::Draft
                                ),
                        )
                    {
                        *state_changed = true;
                    }
                    observe_gate_frame(
                        gate,
                        typist,
                        submitting,
                        terminal,
                        state.native_wait(),
                        &reading,
                        (writes, redrawn, frame_follows_write, whole),
                    );
                    if !gate.blocks_delivery() && (observes_submission || before_next) {
                        Self::observe_submissions(
                            submitting,
                            typist,
                            || reading.clone(),
                            writes,
                            after_paste,
                            (after_enter && writes == CursorRowWrites::Current).then_some(position),
                            before_next,
                        );
                    }
                }
                // MSG-60. The card reads the message box of each complete frame that no
                // synchronized update may still change, and says a line by the same frames. It
                // reads after the gate, which this frame can open.
                let mut showed = Showed::Nothing;
                if whole && card.reads(typist.stored.is_some(), typed_line.is_some()) {
                    let question = gate.blocked()
                        || state.native_wait().is_some()
                        || Reading::at(cli, ended, None, &frames.of(screen), keys)
                            .info
                            .state
                            == InputState::Interaction;
                    showed = card.frame(
                        typist.stored.as_ref(),
                        &frames.of(screen),
                        typed_line.as_mut(),
                        question,
                    );
                }
                if !quiet && typed_line.is_some() && whole {
                    let said =
                        Self::follow_typed_line(typed_line, typist, state, escape_pending, showed);

                    *state_changed |= said;
                }
            }
        };
        let fed = self
            .screen
            .as_mut()
            .expect("the screen exists while the actor runs")
            .feed_observing(output, &mut observe);
        // MSG-30. A native withdrawal can follow the last ordinary frame.
        if self.input_gate.needs_withdrawal_check() {
            self.input_gate
                .ordinary_screen(self.read_screen_input().info.state);
        }
        let drew_input = drew_input.unwrap_or(fed.cursor_row_cells_written);
        (fed, drew_input)
    }

    /// Examines one finite prefix before the typist acts on an active delivery. An outstanding
    /// OS read or screen checkpoint resumes through the actor's ordinary read loop.
    fn read_ready_delivery_output(&mut self) -> std::io::Result<bool> {
        self.terminal.sample_ready_delivery_output()?;
        while self.terminal.delivery_output_pending() && !self.screen().is_full() {
            if self.terminal.try_read_now(MAX_READ_BYTES)?.is_none() {
                break;
            }
            self.apply_output();
        }
        Ok(!self.terminal.delivery_output_pending())
    }

    /// The replies and status the screen found in output.
    fn take_parsed(&mut self, fed: ParsedOutput) {
        if fed.title_change.is_some() {
            self.record_title();
        }
        self.queue_replies(fed.query_replies);
        self.state_changed |= !fed.status.is_empty();
        let reads_screen = self.state.reads_screen();
        if reads_screen || self.cli.is_some() {
            self.screen_status_at.get_or_insert_with(|| {
                facade_base::perf_mark!("c4.status.armed", self.id);
                Instant::now() + SCREEN_STATUS_DELAY
            });
            // The tools watch requests this same state read when the tools arrive later.
            self.state_changed |=
                self.before_input_box && self.state.can_read_initial_screen(Instant::now());
        }
    }

    /// Output the actor writes itself, such as a restart's reset: logged, parsed and shown.
    fn feed_own(&mut self, bytes: &[u8]) {
        let fed = self.screen_mut().feed(bytes);
        if fed.title_change.is_some() {
            self.record_title();
        }
        self.viewers.show(&fed);
        self.screen_mut().checkpoint_if_due();
    }

    async fn add_viewer(&mut self, request: ViewerRequest) {
        // A screen that cannot be read back gives no snapshot: the watch fails.
        if self.screen_mut().hold().await {
            self.record_title();
            self.viewers.request(request);
            self.admit_viewers();
            self.state.seen();
            self.state_changed = true;
        }
    }

    fn admit_viewers(&mut self) {
        if self
            .screen()
            .screen()
            .synchronized_update_deadline()
            .is_some()
        {
            return;
        }
        let draining = self.exit.is_some() && !self.exit_sent;
        let waiting = self.viewers.take_waiting();
        if waiting.is_empty() {
            return;
        }
        let working = matches!(
            self.links.shared.record.lock().unwrap().status.state,
            ManagedAgentState::Starting | ManagedAgentState::Working
        );
        self.viewers.set_working(working);
        for request in waiting {
            if request.is_closed() {
                continue;
            }
            if (draining && request.kind.waits_for_exit())
                || (self.process == ProcessState::Running && self.pending_size.is_some())
            {
                self.viewers.request(request);
                continue;
            }
            if self.can_resize()
                && let Some(size) = self.viewers.shared_size(request.size)
                && self.size() != (size.cols, size.rows)
            {
                if self.screen().is_full() {
                    self.viewers.request(request);
                    continue;
                }
                self.apply_requested_size(size.cols, size.rows);
            }
            let screen = self
                .screen
                .as_ref()
                .expect("the screen exists while the actor runs");
            let exit = self.exit.as_ref().filter(|_| self.exit_sent);
            self.viewers
                .admit(request, screen.screen(), exit, self.process);
        }
    }

    fn catch_up(&mut self) {
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        let behind = self.viewers.catch_up(screen.screen(), self.exit.as_ref());
        self.catch_up_at = behind.then(|| Instant::now() + CATCH_UP_INTERVAL);
    }

    fn wake_behind_viewers(&mut self) {
        if self.viewers.is_behind() {
            self.catch_up_at.get_or_insert_with(Instant::now);
        }
    }

    fn set_status_glyph(&mut self, glyph: Option<String>) {
        let viewer_output = self.screen_mut().set_status_glyph(glyph);
        self.viewers.show(&ParsedOutput {
            viewer_output,
            ..ParsedOutput::default()
        });
        self.wake_behind_viewers();
    }

    fn advance_glyph(&mut self) {
        self.glyph_at = None;
        let glyph = self.glyph.advance();
        self.set_status_glyph(glyph);
    }

    /// The CLI did not end its synchronized update in time: the log ends it at the same point.
    fn end_sync(&mut self) {
        self.screen_mut().checkpoint_if_due();
        let frame_follows_write = self.screen().screen().frame_follows_input_boundary();
        let awaiting_submission = self.typist.awaiting_submission_confirmation();
        let for_submission = awaiting_submission
            && self.terminal.output_follows_delivery_write()
            && self
                .terminal
                .delivery_frame_precedes_edit(self.terminal.output_position());
        let fed = self.screen_mut().end_synchronized_update(for_submission);
        self.observe_input_view(Instant::now());
        let logged = self.screen.as_ref().expect("attached");
        let screen = logged.screen();
        let frame_complete = !screen.has_unfinished_unit();
        let reading = self.read_screen_input();
        let menu_redrawn = frame_follows_write && frame_complete;
        let whole = frame_complete && !screen.is_drawing() && !screen.awaiting_sync_end();
        let terminal_writes = if fed.cursor_row_cells_written {
            CursorRowWrites::Current
        } else {
            CursorRowWrites::None
        };
        let drew_input =
            frame_follows_write && frame_complete && terminal_writes == CursorRowWrites::Current;
        let writes = if drew_input
            && !self.terminal.output_precedes_submission()
            && !self.terminal.output_precedes_delivery_write()
            && !self.terminal.output_precedes_draft_edit()
        {
            self.input_drawn_at = Some(Instant::now());
            CursorRowWrites::Current
        } else {
            CursorRowWrites::None
        };
        if frame_complete
            && (self.input_gate.blocks_delivery()
                || self.typist.reads_input()
                || self.state.watches_question_composer())
        {
            // A timed-out update closes the frame already open at the question report.
            self.state.observe_question_composer(false);
            observe_gate_frame(
                &mut self.input_gate,
                &mut self.typist,
                &mut self.submitting,
                &mut self.terminal,
                self.state.native_wait(),
                &reading,
                (writes, menu_redrawn, frame_follows_write, whole),
            );
        }
        let before_next = self.terminal.output_between_submissions();
        if !self.input_gate.blocks_delivery() && (self.observes_submission() || before_next) {
            Self::observe_submissions(
                &mut self.submitting,
                &self.typist,
                || reading.clone(),
                writes,
                self.terminal.output_follows_paste(),
                (drew_input && self.terminal.output_follows_first_submission())
                    .then(|| self.terminal.output_position()),
                before_next,
            );
        }
        // MSG-60. The card reads the message box of each complete frame that no synchronized
        // update may still change, and says a line by the same frames.
        let mut showed = Showed::Nothing;
        if whole
            && self
                .card
                .reads(self.typist.stored.is_some(), self.typed_line.is_some())
        {
            let question = self.answering(Some(reading.info.state));
            showed = self.card.frame(
                self.typist.stored.as_ref(),
                &logged.frame(),
                self.typed_line.as_mut(),
                question,
            );
        }
        if whole && !self.quiet {
            self.state_changed |= Self::follow_typed_line(
                &mut self.typed_line,
                &self.typist,
                &mut self.state,
                self.person.lone_escape(),
                showed,
            );
        }
        if fed.title_change.is_some() {
            self.record_title();
        }
        self.viewers.show(&fed);
        self.queue_replies(fed.query_replies);
        self.admit_viewers();
        self.catch_up_at = Some(Instant::now());
        self.screen_mut().checkpoint_if_due();
        if drew_input || self.pending_delivery.is_some() || self.typist.pasting() {
            self.follow_output();
        }
    }

    fn record_title(&mut self) {
        let title = self.screen().title();
        {
            let mut record = self.links.shared.record.lock().unwrap();
            if record.status.title.as_deref() == title {
                return;
            }
            record.status.title = title.map(str::to_owned);
        }
        self.publish_soon();
    }

    /// Reads what a recovered CLI wrote while no daemon read it, before its screen is read. No
    /// viewer is attached yet. Returns the number of bytes read.
    fn read_unread_output(&mut self) -> usize {
        let mut read = 0;
        while read < MAX_DRAIN_BYTES && !self.screen().is_full() {
            let Some(n) = self.terminal.read_now() else {
                break;
            };
            read += n;
            let output = self.terminal.output().to_vec();
            let (fed, _) = self.feed_cli_output(&output);
            self.take_parsed(fed);
            self.screen_mut().checkpoint_if_due();
        }
        read
    }

    /// Reads the last output into the screen before removal, and ends an open synchronized update.
    fn drain_for_removal(&mut self) {
        let mut read = 0;
        while read < MAX_DRAIN_BYTES {
            let Some(n) = self.terminal.read_now() else {
                break;
            };
            read += n;
            let output = self.terminal.output().to_vec();
            let fed = self.screen_mut().feed(&output);
            self.viewers.show(&fed);
        }
        if self
            .screen()
            .screen()
            .synchronized_update_deadline()
            .is_some()
        {
            self.screen_mut().end_synchronized_update(false);
        }
    }

    /// The current run ended: the status says so first, input stops, and viewers get the exit once
    /// the run's output is read, or now if the terminal closed.
    fn end_run(&mut self, exit: ProcessExit, stopped: bool, stopped_by: Option<Stopper>) {
        self.publish_at = None;
        self.links
            .tools
            .send_modify(|tools| tools.accepting = false);
        self.state.ended(&exit, stopped, stopped_by);
        self.process = ProcessState::Ended;
        self.exit = Some(exit.clone());
        self.record_state();
        self.publish();
        self.viewers.note_exit(Instant::now());
        self.stop_input(&format!("{} ended", self.id));
        self.readiness.end();
        self.ready_at = None;
        (self.start_prompt_bytes, self.prompt_ready) = (None, None);
        self.links.room.notify_waiters();
        let _ = self.links.exit.send(Some(exit));
        if self.terminal.is_closed() {
            self.send_exit();
        } else {
            self.drain_deadline = Some(Instant::now() + OUTPUT_DRAIN_TIMEOUT);
        }
    }

    /// Tells viewers the exit, once.
    fn send_exit(&mut self) {
        let Some(exit) = self.exit.clone() else {
            return;
        };
        if self.exit_sent {
            return;
        }
        (self.exit_sent, self.drain_deadline) = (true, None);
        self.links.settled.send_replace(true);
        self.viewers.send_exit(&exit);
        self.admit_viewers();
    }

    /// Reserves the next run and waits for room to log its eventual screen reset.
    async fn prepare_restart(
        &mut self,
        run: u64,
        cols: u16,
        rows: u16,
        reply: oneshot::Sender<()>,
    ) {
        // The new run's output goes on in the screen and its log.
        self.screen_mut().hold_with_log().await;
        self.record_title();
        // Input bound to the ended run is refused from now on, also for senders waiting for room.
        self.run = run;
        self.links
            .tools
            .send_replace(ToolsConnections::new(run, false));
        self.links.shared.run.store(run, Ordering::SeqCst);
        self.stop_input(&format!("{} is resuming", self.id));
        self.pending_size = None;
        self.links.room.notify_waiters();
        self.next_run = Some((run, Size { cols, rows }));
        self.early_exit = None;
        self.readiness.end();
        self.ready_at = None;
        self.terminal.detach();
        if self.screen().is_full() {
            self.pending_restart = Some(reply);
        } else {
            let _ = reply.send(());
        }
    }

    /// Viewers get the ended run's end. The actor records the cleared screen, fresh terminal modes
    /// and new size in the screen log. The box of the ended run goes with its screen (MSG-35,
    /// MSG-61).
    fn restart_screen(&mut self, cols: u16, rows: u16) {
        let exit = self.exit.clone();
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        self.viewers.finish_run(screen.screen(), exit.as_ref());
        let leave = self.screen().screen().leave_for_restart();
        self.feed_own(&leave);
        let reset = self.screen().screen().reset_for_restart();
        self.feed_own(&reset);
        self.resize(cols, rows);
        self.typist.stored = None;
        self.card = CardReader::default();
    }

    /// Whether the screen can leave memory: the run ended and its terminal closed, viewers were
    /// told, none watches, no resume is under way and no checkpoint is being written.
    fn screen_unneeded(&self) -> bool {
        let screen = self.screen();
        screen.is_held()
            && self.terminal.is_closed()
            && self.exit.is_some()
            && self.exit_sent
            && self.next_run.is_none()
            && self.pending_restart.is_none()
            && !self.viewers.is_watched()
            && !screen.checkpoint_running()
            && !screen.checkpoint_waiting()
    }

    fn read_screen_input(&self) -> Reading {
        let screen = self.screen().screen();
        let pending =
            if screen.synchronized_update_deadline().is_some() || screen.awaiting_sync_end() {
                Some("the CLI is performing a synchronized screen update")
            } else if !screen.output_frame_complete() {
                Some("waiting for a complete screen")
            } else {
                self.undrawn
            };
        Reading::at(
            self.cli,
            self.ended(),
            pending,
            &self.screen().frame(),
            &self.person.text,
        )
    }

    /// Logs a warning for each message the typist settled as failed, with what the input shows
    /// now and where the screen log has it (MSG-54).
    fn log_failed_deliveries(&mut self) {
        let failures = self.typist.take_failures();
        if failures.is_empty() {
            return;
        }
        // The room they kept is free (TERM-17).
        self.links.room.notify_waiters();
        let evidence = self.read_screen_input().info.evidence;
        let cli = self.typist.cli().unwrap_or_default();
        let screen = self.screen().log_place();
        for failure in failures {
            log("warn", &failure.line(&self.id, &evidence, cli, screen));
        }
    }

    /// Lets the typist take its next step and queues what it writes.
    fn type_next(&mut self) {
        let scheduled = self.typist_at.take();
        // A quiet agent types nothing: the next daemon types what is left.
        if self.quiet {
            self.pending_delivery = None;
            return;
        }
        let may_settle = self.terminal.delivery_output_pending() || self.typist.pasting();
        if may_settle {
            match self.read_ready_delivery_output() {
                Ok(true) => {}
                Ok(false) => {
                    self.typist_at = scheduled.filter(|at| *at > Instant::now());
                    return;
                }
                Err(error) => {
                    self.terminal_read_failed(error);
                    return;
                }
            }
        }
        self.terminal.finish_delivery_output();
        let now = Instant::now();
        self.finish_escape(now);
        let previous = self.pending_delivery.take();
        let ready = self.terminal_ready();
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        let written = self.terminal.input_through();
        let queued = written + self.terminal.queued() as u64;
        let modes = typing::Modes {
            bracketed_paste: screen.screen().bracketed_paste(),
            application_cursor_keys: screen.screen().application_cursor_keys(),
        };
        // MSG-33. A message begins reading the input with the frame the last read ended in.
        if ready && self.typist.reads_input() && !self.typist.has_view() {
            let drawn = self.drawn_at.unwrap_or(now);
            self.typist.observe_view(screen.frame(), now, drawn);
        }
        self.typist.native_working = self.state.native_working();
        let pasting = self.typist.pasting();
        let reading = self.read_screen_input();
        let partial_until = self.person.partial_until(now);
        let classifying = self.escape_may_edit;
        let native_wait = self.state.native_wait();
        if ready && self.typist.reads_input() && reading.info.state == InputState::Interaction {
            self.input_gate.frame(InputState::Interaction, native_wait);
        }
        let writes = self.box_writes(now, ready, &reading);
        let person_key = self.person.last_key();
        let box_decides = self.terminal.draft_is_in_doubt();
        let observe = || InputObservation {
            current: reading.clone(),
            native_wait,
            person_key,
            box_decides,
        };
        let step = self
            .typist
            .step(now, written, queued, modes, writes, &observe);
        if !step.write.is_empty() && step.delivery.is_none() {
            self.unknown_hold.facade_typed();
        }
        self.log_failed_deliveries();
        if let Some(deadline) = step.tool_start_deadline {
            self.pending_tool_write = Some(PendingToolWrite {
                write: step.write,
                deadline,
                read_through: None,
            });
        } else if let Some(kind) = step.delivery {
            let previous = previous.filter(|previous| previous.matches(kind));
            let mut deadline = self.typist.delivery_deadline();
            let read_through = previous.and_then(|previous| {
                deadline = deadline.min(previous.deadline);
                previous.read_through
            });
            self.pending_delivery = Some(PendingDelivery {
                kind,
                write: step.write,
                deadline,
                read_through,
            });
        } else {
            // MSG-58. A tool's text ends the person's line so far: it is none of theirs.
            if !step.write.is_empty() {
                self.card.end_line();
            }
            self.keys_follow_enter(&step.composer);
            self.write_external_input(&step.write, step.composer, KeysFrom::Other);
            if !self.typist.occupies_input() {
                self.terminal.stop_observing_delivery();
            }
        }
        // An Escape is told from a longer key by a wake of its own.
        let shown_by = partial_until.filter(|_| self.typist.reads_input() || classifying);
        self.typist_at = step
            .wake
            .into_iter()
            .chain(shown_by)
            .chain(self.pending_delivery.iter().map(|pending| pending.deadline))
            .min();
        if !self.take_typed() && pasting && !self.typist.pasting() {
            self.untouched_input = false;
        }
    }

    fn box_writes(&self, now: Instant, ready: bool, reading: &Reading) -> BoxWrites {
        let pasting = self.typist.pasting();
        let held = self
            .held
            .front()
            .is_some_and(|h| matches!(h.input, Input::Raw(_)))
            && (!pasting
                || self
                    .typist
                    .paste_hold_until()
                    .is_none_or(|until| until <= now));
        self.input_gate.writes(
            ready && !self.screen().is_full(),
            self.starting(),
            self.escape_may_edit
                || held
                || self.person_first(now)
                || (!pasting && self.terminal.queued() != 0)
                || (pasting && !self.submitting.is_empty())
                || (self.typist.message_in_input() && self.terminal.draft_is_edited()),
            self.answering(Some(reading.info.state)),
        )
    }

    /// MSG-28. The CLI is starting, shows that it still prepares its start, or its start still holds
    /// the input: no message goes in yet.
    /// MSG-43. A recovered run whose state is not known yet is not starting.
    fn starting(&self) -> bool {
        self.readiness.holds_delivery()
            || self.start_prompt_bytes.is_some()
            || (!self.recovered && self.state.cli_starting(Instant::now()))
            || (self.cli).is_some_and(|cli| reading::still_starting(cli, &self.screen().frame()))
    }

    /// Whether the screen shows a complete frame drawn by the CLI, outside an update, with no
    /// bracketed paste suspended, and no native question just withdrawn (MSG-30, MSG-33).
    fn terminal_ready(&mut self) -> bool {
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs")
            .screen();
        let complete = self.undrawn.is_none()
            && screen.output_frame_complete()
            && !screen.awaiting_sync_end()
            && !screen.paste_suspended();
        let accepts = self.input_gate.accepts_input(Instant::now());
        settle_answers(&self.input_gate, &mut self.terminal);
        accepts && complete
    }

    /// Offers the intent only while the actor's most recent observation still permits it.
    fn delivery_can_issue(&mut self) -> bool {
        let tail = self.terminal.has_tail();
        if !tail && self.pending_delivery.is_none() {
            return false;
        }
        let now = Instant::now();
        let ready =
            !self.quiet && !self.terminal.delivery_output_pending() && self.terminal_ready();
        let reading = self.read_screen_input();
        let allowed = self.box_writes(now, ready, &reading) == BoxWrites::Allowed;
        if tail {
            let deadline = self.typist.draft_deadline();
            let closing = deadline.is_none()
                && ready
                && (!self.delivery_blocked() || self.terminal.has_keys());
            self.terminal.permit_tail(
                allowed && self.typist.text_goes_on() || closing,
                deadline,
                &self.typist.paste_closer(),
            );
        }
        allowed && self.pending_delivery.is_some()
    }

    fn tool_write_can_issue(&mut self) -> bool {
        if self.pending_tool_write.is_none() || self.quiet || self.state.native_wait().is_some() {
            return false;
        }
        if !self.terminal_ready() {
            return false;
        }
        let reading = self.read_screen_input();
        self.readiness.tool_write_matches(
            &self.screen().frame(),
            reading.info.state,
            !self.input_gate.blocks_delivery() && !self.state.works(),
        )
    }

    /// What the typist submitted is said to the agent, and an Enter it typed asks the CLI to do
    /// something, unless the start holds the other input and types its own keys alone.
    fn take_typed(&mut self) -> bool {
        let submission = self.typist.take_submitted();
        let submitted = submission.is_some();
        if let Some(submission) = submission {
            // What Facade submitted comes after a line of the person's that no frame showed taken.
            self.typed_line = None;
            // MSG-33. A delivered message went into an empty box.
            self.person.text = Default::default();
            self.state.said(submission);
            self.state_changed = true;
        }
        if self.typist.take_entered() && !self.start_holds_input() {
            self.enters();
        }
        submitted
    }

    fn person_first(&self, now: Instant) -> bool {
        self.held_enter.is_some() || self.person.is_writing(now)
    }

    /// Whether the run's start holds keys and calls now. The input is read only while it might.
    fn start_holds_input(&self) -> bool {
        self.readiness.readies_tools()
            && self
                .readiness
                .holds_input(if self.state.native_wait().is_some() {
                    InputState::Interaction
                } else {
                    self.read_screen_input().info.state
                })
    }

    /// One step of the run's start; the keys it asks for go to the typist.
    fn step_start(&mut self) {
        let now = Instant::now();
        if self.startup_at.is_some_and(|sample| now >= sample) {
            // Expiry of an old bound cannot stop the tools step before startup progress is read.
            self.publish_state();
        }
        let revoked = self
            .pending_tool_write
            .take_if(|write| now >= write.deadline)
            .is_some();
        self.typist
            .withdraw_tool_writes(revoked, |deadline| now >= deadline);
        let reading = self.read_screen_input();
        let native_wait = self.state.native_wait().is_some();
        let screen = self
            .screen
            .as_ref()
            .expect("the screen exists while the actor runs");
        let (screen, frame) = (screen.screen(), screen.frame());
        let asking = native_wait
            || (screen.output_frame_complete()
                && reading.info.state == InputState::Interaction
                && !self.readiness.in_tool_panel(&frame));
        if asking && self.readiness.interrupt_tools_for_question() {
            let revoked = self.pending_tool_write.take().is_some();
            self.typist.withdraw_tool_writes(revoked, |_| true);
            self.state.tools_not_started();
            self.state_changed = true;
        }
        let input = if native_wait {
            InputState::Interaction
        } else if self.readiness.waiting_for_input()
            && reading.info.state != InputState::Interaction
            && (self.person_first(now) || self.input_gate.blocks_delivery())
        {
            InputState::Unknown
        } else {
            reading.info.state
        };
        let view = StartView {
            screen,
            frame: &frame,
            input,
            works: self.state.works(),
            start_bound: if native_wait {
                None
            } else {
                self.state.start_bound()
            },
            drawn_at: self.drawn_at,
            typing: self.typist.types_calls(),
        };
        let typist = &mut self.typist;
        let mut press = |press: Press| {
            let (typing, deadline) = match press {
                Press::ToolCommand { text, deadline } => {
                    let typing = Typing::text(text, false, Sender::person());
                    (typing, Some(deadline))
                }
                Press::ToolKey { key, deadline } => (Typing::keys(&[key]), Some(deadline)),
                Press::Keys(keys) => (Typing::keys(&keys), None),
            };
            let mut typing = typing.map_err(|error| error.message)?;
            if let Some(deadline) = deadline {
                typing.start_tools_by(deadline);
            }
            typist.push(typing);
            Ok(())
        };
        let step = self.readiness.step(now, &view, &mut press);
        self.ready_at = step.wake;
        if step.answered {
            self.drop_start_rows();
        }
        if step.trust_confirmed
            && let Some(path) = &self.trust_note
            && let Err(error) =
                blocking_in_place(|| crate::runtime::runs::note_automatic_trust(path))
        {
            log(
                "warn",
                &format!(
                    "#{}: could not record the automatic trust answer: {error}",
                    self.id
                ),
            );
        }
        if step.tools_not_started {
            self.state.tools_not_started();
            self.state_changed = true;
        }
    }

    /// Lets external input go on in the order it came, up to what has to wait.
    fn release_held(&mut self) {
        // MSG-39. An Escape whose wait is over is no part of the keys that came after it.
        self.finish_escape(Instant::now());
        while let Some(held) = self.held.front()
            && !self.waits(held.came, &held.input)
        {
            if !self.delivery_blocked()
                && matches!(&held.input, Input::Raw(keys) if self.person.edits(keys))
            {
                self.typist.take_over();
            }
            let HeldInput {
                came,
                input,
                startup_menu_keys,
            } = self.held.pop_front().expect("held input");
            match input {
                Input::Raw(keys) => self.take_keys(came, keys, startup_menu_keys),
                typed => {
                    self.untouched_input &= startup_menu_keys;
                    self.yield_start_input_to_person();
                    self.give_typist(typed);
                    self.type_next();
                }
            }
            // A message that waited for it looks at the input again.
            if self.typist.reads_input() {
                self.typist_at = Some(Instant::now());
            }
        }
        self.ordered_input &= self.typist.sequence_pending() || !self.held.is_empty();
    }

    /// Whether `next`, the first held input, which came at `came`, waits behind an ordered
    /// sequence, the person's Enter, the run's start keys, or a message that goes into
    /// the input.
    fn waits(&self, came: Instant, next: &Input) -> bool {
        // A quiet agent holds nothing back, as the next daemon has none of it.
        if self.quiet {
            return false;
        }
        if self.typist.sequence_pending()
            || (self.ordered_input && self.typist.types_calls())
            || self.held_enter.is_some()
            || (self.start_holds_input()
                && !(self.readiness.waiting_for_input() && matches!(next, Input::Raw(_))))
        {
            return true;
        }
        match next {
            Input::Raw(keys) => {
                self.person.edits(keys)
                    && (self.person.due(came) > Instant::now() || self.paste_holds_keys())
            }
            // Let the first prompt arrive unless the native CLI is asking for input.
            sequence => {
                sequence.is_sequence()
                    && self.start_prompt_bytes.is_some()
                    && !self.delivery_blocked()
            }
        }
    }

    /// Whether the person's keys would mix into a message: its paste is in the input and the CLI has
    /// not taken it, for as long as a slow CLI takes. A menu or question of the CLI's own takes them
    /// at once.
    fn paste_holds_keys(&self) -> bool {
        let until = self.typist.paste_hold_until();
        until.is_some_and(|until| Instant::now() < until) && !self.delivery_blocked()
    }

    fn delivery_blocked(&self) -> bool {
        self.input_gate.blocked() || self.read_screen_input().info.state == InputState::Interaction
    }

    /// When the first held input may go though nothing else happens.
    fn held_wake(&self) -> Option<Instant> {
        let came = self.held.front()?.came;
        let now = Instant::now();
        [Some(self.person.due(came)), self.typist.paste_hold_until()]
            .into_iter()
            .flatten()
            .filter(|at| *at > now)
            .min()
    }

    fn yield_start_input_to_person(&mut self) {
        if self.readiness.waiting_for_input() {
            let input = if self.state.native_wait().is_some() {
                InputState::Interaction
            } else {
                self.read_screen_input().info.state
            };
            if self.readiness.yield_to_input(input) {
                self.state.tools_not_started();
                self.state_changed = true;
            }
        }
    }

    /// Drops queued input and fails the typist's calls: `why` typing stopped.
    fn stop_input(&mut self, why: &str) {
        self.pending_delivery = None;
        self.pending_tool_write = None;
        self.terminal.clear();
        self.deferred_replies = Vec::new();
        self.ordered_input = false;
        self.person = PersonKeys::default();
        self.escape_may_edit = false;
        self.held_enter = None;
        self.typed_line = None;
        // MSG-58. The person's line so far ends with their input, as with the run.
        self.card.end_line();
        self.submitting.clear();
        // Held calls fail with the others; held keys go with the queued ones.
        for held in std::mem::take(&mut self.held) {
            self.give_typist(held.input);
        }
        self.typist.fail_all(self.terminal.input_through(), why);
        self.log_failed_deliveries();
        self.typist_at = None;
        if self.readiness.readies_tools() {
            self.ready_at = Some(Instant::now());
        }
        self.take_typed();
        self.confirm_input_drained();
    }

    /// The person's keys. An Enter that may submit the input waits, with the keys after it, until
    /// the input can be read; a CLI without a rule has no input to read.
    fn take_keys(&mut self, came: Instant, mut keys: Vec<u8>, startup_menu_keys: bool) {
        let PersonInput {
            edits,
            first_edit,
            last_draft_edit,
            several_draft_edits,
            partial_start,
            enter,
            composer,
        } = self.person.read(&keys);
        let has_key = first_edit.is_some() || enter.is_some();
        if has_key {
            self.readiness.stop_trust();
            self.unknown_hold.person_typed(self.run);
        }
        if has_key && (!startup_menu_keys || first_edit == Some(KeyOffset::Carried)) {
            self.untouched_input = false;
        }
        let edits_input = edits && has_key;
        if edits_input {
            self.yield_start_input_to_person();
        }
        if edits {
            self.person.goes_on(came);
        }
        // The prefix keeps its original input context through classification and later frames.
        if first_edit == Some(KeyOffset::Carried) && self.escape_may_edit {
            self.note_input_edited();
        }
        if partial_start != Some(KeyOffset::Carried) {
            self.escape_may_edit = false;
        }
        let starts_escape =
            matches!(partial_start, Some(KeyOffset::Packet(_))) && !self.person.is_pasting();
        if edits_input || starts_escape {
            self.observe_person_keys(edits_input, starts_escape);
        }

        if self.typist.occupies_input() {
            self.observe_draft_edits(last_draft_edit, several_draft_edits, partial_start);
        }
        self.observe_edit_order(first_edit, partial_start);

        let mut hold_enter = false;
        if let Some(enter) = enter {
            self.enters();
            let after = keys.split_off(enter.at + 1);
            if !after.is_empty() {
                self.held.push_front(HeldInput {
                    came,
                    input: Input::Raw(after),
                    startup_menu_keys: false,
                });
            }
            if self.cli.is_some() {
                keys.pop();
                hold_enter = true;
            }
        }
        self.write_external_input(&keys, composer, KeysFrom::Person);
        // The tail must be in the terminal queue before a reply can follow it.
        self.release_replies();
        if hold_enter {
            self.held_enter = Some(HeldEnter::new(came, self.queued_through()));
            if self.quiet {
                self.let_enter_go();
            } else {
                // What came before it may show already.
                self.follow_enter();
            }
        }
    }

    fn observe_edit_order(&mut self, first_edit: Option<KeyOffset>, partial: Option<KeyOffset>) {
        if self.submitting.is_empty() && !self.terminal.observes_delivery_write() {
            return;
        }
        let first = self.queued_through() + 1;
        match (first_edit, partial) {
            (Some(KeyOffset::Carried), _) => self.terminal.confirm_following_edit(),
            (Some(KeyOffset::Packet(at)), _) => {
                self.terminal.forget_provisional_edit();
                self.terminal
                    .observe_following_edit(first + at as u64, false);
            }
            (None, Some(KeyOffset::Carried)) => {}
            (None, Some(KeyOffset::Packet(at))) => {
                self.terminal.forget_provisional_edit();
                self.terminal
                    .observe_following_edit(first + at as u64, true);
            }
            (None, None) => self.terminal.forget_provisional_edit(),
        }
    }

    /// Records possible draft edits until output can establish where the keys went.
    fn observe_draft_edits(
        &mut self,
        last: Option<KeyOffset>,
        several: bool,
        partial: Option<KeyOffset>,
    ) {
        let first = self.queued_through() + 1;
        if partial != Some(KeyOffset::Carried) {
            // A key whose rest goes now counts once, from its last byte.
            self.terminal
                .classify_draft_edit(last == Some(KeyOffset::Carried));
        }
        if let Some(KeyOffset::Packet(at)) = last {
            self.terminal.watch_draft_edit(first + at as u64, several);
        }
        if let Some(KeyOffset::Packet(at)) = partial {
            self.terminal.watch_partial_draft_edit(first + at as u64);
        }
    }

    fn observe_person_keys(&mut self, edits_input: bool, starts_escape: bool) {
        let state = self.read_screen_input().info.state;
        if !self.answering(Some(state)) {
            // MSG-39. An Escape is told from a longer key after it was sent, with its page open.
            self.escape_may_edit |= starts_escape;
            if edits_input {
                self.note_input_edited();
            }
        }
    }

    fn note_input_edited(&mut self) {
        self.untouched_input = false;
        self.typist.input_edited();
    }

    /// Resolves the provisional submission boundary when the escape wait ends.
    fn finish_escape(&mut self, now: Instant) {
        if let Some(key) = self.person.finish_escape(now) {
            let lone_escape = key == ComposerKey::Escape;
            self.readiness.stop_trust();
            self.unknown_hold.person_typed(self.run);
            self.untouched_input = false;
            self.yield_start_input_to_person();
            self.keys_follow_enter(std::slice::from_ref(&key));
            self.terminal.confirm_following_edit();
            self.terminal.classify_draft_edit(true);
            if std::mem::take(&mut self.escape_may_edit) {
                self.note_input_edited();
                self.external_keys([key], KeysFrom::Person);
            } else if self.person.text.blocked() {
                self.external_keys([key], KeysFrom::Person);
            } else if lone_escape {
                self.person.key_goes_on();
            }
            let reading = self.read_screen_input();
            if reading.info.state == InputState::Interaction {
                // A fresh menu may have been complete before this Escape's classification.
                if lone_escape && let Some(start) = self.input_gate.menu_redraw() {
                    self.terminal.question_took_draft_edits(start);
                }
            }
            self.release_replies();
        }
    }

    fn complete_input_state(&self) -> Option<InputState> {
        self.screen()
            .screen()
            .output_frame_complete()
            .then(|| self.read_screen_input().info.state)
    }

    /// Whether the CLI reports a question or shows one in a whole frame.
    fn asks(&self) -> bool {
        self.state.native_wait().is_some()
            || self.whole_frame() && self.read_screen_input().info.state == InputState::Interaction
    }

    // MSG-30. The question still owns Enter until the ordinary screen returns.
    fn answering(&self, state: Option<InputState>) -> bool {
        self.input_gate.blocked()
            || self.state.native_wait().is_some()
            || state == Some(InputState::Interaction)
    }

    // MSG-29, MSG-30, MSG-39. Only external input edits this line. A question
    // owns its answer even while the application redraws the ordinary screen.
    fn external_keys(&mut self, keys: impl IntoIterator<Item = ComposerKey>, from: KeysFrom) {
        let mut keys = keys.into_iter().peekable();
        if keys.peek().is_none() {
            return;
        }
        // MSG-58. Whether a frame drew the person's keys so far, before these go on.
        let drawn = from == KeysFrom::Person && self.keys_drawn();
        self.person.key_goes_on();
        let state = self.complete_input_state();
        if self.answering(state) {
            keys.for_each(|key| {
                if from == KeysFrom::Person {
                    // MSG-58. A key that answers a question ends the line of the Enter before it.
                    self.typed_line = None;
                    if key == ComposerKey::Enter {
                        self.card.answered();
                    }
                }
                self.person.text.answer(key)
            });
        } else {
            let mut alone = true;
            keys.for_each(|key| {
                if key == ComposerKey::Enter {
                    // MSG-58. Treat every Enter encoding as a submission attempt. With no
                    // intervening key, Enter retries the same draft. `follow_held_enter` handles a
                    // buffered plain Enter.
                    if from == KeysFrom::Person {
                        let late = !(alone && drawn && self.whole_frame());
                        let ours = self.typist.occupies_input();
                        self.card_entered(ours, late);
                    }
                } else if from == KeysFrom::Person {
                    // MSG-58. Any other key of the person's ends the line of the Enter before it,
                    // also one that came with the Enter, in the order the keys go on.
                    self.typed_line = None;
                    if !self.card.started() {
                        // MSG-61. The frame on the screen as the line's first key goes on is the
                        // one before it, unless the CLI is drawing one.
                        let screen = self.screen().screen();
                        let whole = !screen.is_drawing() && !screen.awaiting_sync_end();
                        let learns = self.card.learns() && self.typist.stored.is_none();
                        let before = (whole && learns).then(|| self.screen().frame());
                        self.card.start(before);
                    }
                }
                alone = false;
                self.person.text.follow(key)
            });
        }
    }

    fn write_external_input(
        &mut self,
        bytes: &[u8],
        keys: impl IntoIterator<Item = ComposerKey>,
        from: KeysFrom,
    ) {
        if !bytes.is_empty() && self.cli.is_some() {
            self.external_keys(keys, from);
        }
        self.terminal.push_input(bytes);
    }

    /// MSG-58. Whether a frame drew the input after the person's last key went on, with none of
    /// their keys still waiting to be written.
    fn keys_drawn(&self) -> bool {
        self.terminal.queued() == 0
            && self
                .input_drawn_at
                .is_some_and(|drawn| self.person.last_key().is_none_or(|key| drawn >= key))
    }

    /// Whether the frame on the screen is complete and no synchronized update may still change it.
    fn whole_frame(&self) -> bool {
        let screen = self.screen().screen();
        screen.output_frame_complete() && !screen.is_drawing() && !screen.awaiting_sync_end()
    }

    /// MSG-58. Track the person's line until the box clears. If the last keystroke has yet to appear
    /// (`late`), use what the CLI draws after Enter. Ignore Enter on a message we pasted (`ours`) so
    /// the card does not attribute it to the person (MSG-39).
    fn card_entered(&mut self, ours: bool, late: bool) {
        let (keyed, card) = self.card.enter();
        if ours {
            self.typed_line = None;
            return;
        }
        let starts = keyed && (card.is_some() || late);
        if starts || self.typed_line.is_some() {
            let since = if late {
                SinceEnter::Drawing
            } else {
                SinceEnter::Shown
            };
            // With no intervening key, another Enter retries the same draft. An edit starts a new
            // line.
            self.typed_line = Some(match self.typed_line.take().filter(TypedLine::goes_on) {
                Some(earlier) if !keyed => earlier.entered_again(since),
                _ => TypedLine::new(card.filter(|_| !late), since),
            });
        }
    }

    /// Through which byte the input is queued.
    fn queued_through(&self) -> u64 {
        self.terminal.input_through() + self.terminal.queued() as u64
    }

    /// An Enter, typed or the person's, asks the CLI to do something. One that answers a question
    /// of the CLI's own, which the screen still shows, may let the start's rows go.
    fn enters(&mut self) {
        if self.read_screen_input().info.state == InputState::Interaction {
            self.drop_start_rows();
        }
        self.state.asked();
        self.state_changed = true;
    }

    /// The person or Facade Framework answers a question of the CLI's own before a new session's
    /// conversation begins: the rows the question pushed off the top of the screen go, as the CLI
    /// cannot erase them when it redraws. More than a screenful can be a conversation that the CLI
    /// goes on with.
    fn drop_start_rows(&mut self) {
        let screen = self.screen().screen();
        if self.start_rows
            && self.state.said_line().is_none()
            && (1..=usize::from(screen.rows())).contains(&screen.scrollback_rows())
        {
            self.feed_own(ERASE_SAVED_LINES);
        }
    }

    /// A held Enter goes now: an agent that reads its terminal no more cannot see the input drawn.
    fn let_enter_go(&mut self) {
        if let Some(held) = self.held_enter.as_mut() {
            held.release_now();
            self.follow_enter();
        }
    }

    /// When the CLI last drew the input, if it has the bytes through `sent_through` and drew after.
    fn drawn_since(&self, sent_through: u64) -> Option<Instant> {
        let written_at = self.terminal.written_at();
        self.input_drawn_at.filter(|drawn| {
            self.terminal.input_through() >= sent_through
                && written_at.is_none_or(|at| *drawn >= at)
        })
    }

    /// When to follow a held Enter or retire the oldest submission without new output.
    fn enter_wake(&self) -> Option<Instant> {
        let now = Instant::now();
        let held = self.held_enter.as_ref().map(|enter| {
            let quiet = self
                .drawn_since(enter.sent_through)
                .map(|drawn| (drawn + ENTER_DRAWN_AFTER).max(now + ENTER_READ_AGAIN));
            quiet.map_or(enter.release_at, |at| at.min(enter.release_at))
        });
        let submitted = self
            .submitting
            .front()
            .filter(|_| !self.terminal.delivery_output_pending())
            .map(|submission| {
                if self.submission_cut_off() {
                    now
                } else {
                    submission.until
                }
            });
        held.into_iter().chain(submitted).min()
    }

    fn follow_enter(&mut self) {
        let now = Instant::now();
        self.finish_escape(now);
        let finished = self.follow_submitted_enters(now);
        let released = self.follow_held_enter(now);
        if (finished || (released && self.submitting.is_empty())) && self.typist.reads_input() {
            self.typist_at = Some(now);
        }
    }

    /// Retires Enter evidence in the order its output became readable.
    fn follow_submitted_enters(&mut self, now: Instant) -> bool {
        if self.terminal.delivery_output_pending() {
            return false;
        }
        let count = self.submitting.len();
        while let Some(submission) = self.submitting.front() {
            // Give the typist the chance to settle using this Enter and the ready output before
            // removing it. That output may contain a redraw that withdraws confirmation.
            if Self::submission_confirmed(&self.terminal, submission) && self.typist.pasting() {
                self.type_next();
                if self.terminal.delivery_output_pending() {
                    break;
                }
            }
            let Some(submission) = self.submitting.front() else {
                break;
            };
            let confirmed = self.submission_ready(submission);
            if !confirmed && now < submission.until && !self.submission_cut_off() {
                break;
            }
            let submission = self.submitting.pop_front().expect("the oldest Enter");
            self.terminal
                .finish_observing_submission(submission.through);
            if !confirmed || !submission.over_draft || self.typed_line.is_some() {
                facade_base::test_points::mark_for_test("submission-untaken");
            }
        }
        self.submitting.len() != count
    }

    /// MSG-60. Reads the message box of the frame on the screen, if it is complete and no
    /// synchronized update may still change it.
    fn card_follow_frame(&mut self, question: bool) {
        let logged = self.screen.as_ref().expect("attached");
        let screen = logged.screen();
        if screen.is_drawing()
            || screen.awaiting_sync_end()
            || !self
                .card
                .reads(self.typist.stored.is_some(), self.typed_line.is_some())
        {
            return;
        }
        self.card.frame(
            self.typist.stored.as_ref(),
            &logged.frame(),
            self.typed_line.as_mut(),
            question,
        );
    }

    /// Lets Enter go when the preceding input was drawn, or when its hold expires.
    fn follow_held_enter(&mut self, now: Instant) -> bool {
        let Some(held) = self.held_enter.take() else {
            return false;
        };
        let drawn = self.drawn_since(held.sent_through);
        // MSG-58. The CLI drew the input after the person's last key: a report of their terminal
        // since is no key.
        let drew_keys = self.terminal.input_through() >= held.sent_through
            && self
                .input_drawn_at
                .is_some_and(|drawn| self.person.last_key().is_none_or(|key| drawn >= key));
        let screen = self.screen().screen();
        let whole = !screen.is_drawing() && !screen.awaiting_sync_end();
        let complete = screen.output_frame_complete();
        let quiet = drawn.is_some_and(|drawn| now >= drawn + ENTER_DRAWN_AFTER);
        let waiting = self.input_gate.blocked();
        if !waiting && !(whole && quiet) && now < held.release_at {
            self.held_enter = Some(held);
            return false;
        }
        let state = whole.then(|| self.read_screen_input().info.state);
        let menu = self.answering(state);
        if whole {
            self.card_follow_frame(menu);
        }
        // MSG-39. The keys spell the draft the Enter goes over.
        let exact = self.person.text.line().is_some();
        let over_draft = drawn.is_some() && state == Some(InputState::Draft) && exact;
        // MSG-58. Whether the Enter submits a message of ours still in the input.
        let ours = self.typist.occupies_input();
        if !menu {
            // MSG-39. A person's Enter can submit or edit the text. It cannot
            // serve as the automatic write whose receipt proves delivery.
            self.typist.input_edited();
            self.typist.take_over();
        }
        self.person.goes_on(held.came);
        self.write_external_input(b"\r", [ComposerKey::Enter], KeysFrom::HeldEnter);
        let through = self.queued_through();
        if menu {
            self.card.answered();
        }
        if menu && self.typist.message_in_input() {
            // MSG-35, MSG-39. An answer tells nothing of the message, which keeps its own Enter.
            self.terminal.watch_draft_edit(through, false);
            return true;
        }
        self.terminal.observe_following_edit(through, false);
        if !menu {
            // MSG-58. Without a complete frame drawn after the person's last key, the frame the
            // CLI draws next, before it reads the Enter, can show keys this one does not: the box
            // shows the line after it.
            self.card_entered(ours, !drew_keys || !complete || !whole);
        }
        if !menu && (over_draft || self.typist.pasting()) {
            self.terminal.observe_output_after(through);
            self.submitting
                .push_back(Submitting::sent(over_draft, through));
        }
        true
    }

    /// Reads the first usable startup frame once the input and the tools are ready (START-42).
    fn read_initial_screen_status(&mut self) {
        if self.before_input_box
            && self.screen_status_at.is_some()
            && !self.quiet
            && !self.ended()
            && self.state.can_read_initial_screen(Instant::now())
            && !self.readiness.is_under_way()
            && !self.input_gate.blocks_delivery()
            && self.screen().screen().output_frame_complete()
            && self.read_screen_input().info.state == InputState::Usable
        {
            self.read_screen_status();
            // START-44. An ordinary screen can accept keys before it tells us
            // the session has started. Keep the startup status check armed.
            if self.state.can_read_initial_screen(Instant::now()) {
                self.screen_status_at = Some(Instant::now() + SCREEN_STATUS_DELAY);
                self.before_input_box = true;
            }
        }
    }

    /// Reads the CLI's status from its screen, once no frame is being drawn. An ended run's
    /// screen says nothing.
    fn read_screen_status(&mut self) {
        self.screen_status_at = None;
        if self.ended() {
            return;
        }
        if self
            .screen()
            .screen()
            .synchronized_update_deadline()
            .is_some()
        {
            // A frame is still open: the read waits again.
            facade_base::perf_mark!("c4.status.armed", self.id, 1);
            self.screen_status_at = Some(Instant::now() + SCREEN_STATUS_DELAY);
            return;
        }
        facade_base::perf_mark!("c4.status.read", self.id);
        let frame = self.screen().frame();
        self.state.observe(&frame);
        let input = self.read_screen_input();
        let wait = (input.info.state == InputState::Interaction
            && !self.readiness.in_tool_panel(&frame))
        .then_some(input.wait_kind.unwrap_or(WaitKind::Unknown));
        let now = Instant::now();
        let prior_bound = self.state.start_bound();
        self.state.asks(wait, now);
        if self.readiness.waiting_for_input() && self.state.start_bound() != prior_bound {
            self.ready_at = Some(now);
        }
        let input_shown = matches!(input.info.state, InputState::Usable | InputState::Draft);
        self.before_input_box &= !input_shown;
        self.state_changed = true;
    }

    /// Reads the state into the status and hands changed facts to the task that keeps them.
    /// `Some(true)` where the change goes out at once: the CLI waits for the person or reports an
    /// error.
    fn record_state(&mut self) -> Option<bool> {
        let prior_bound = self.state.start_bound();
        let connections = *self.links.tools_connections.borrow_and_update();
        if connections.run == self.run {
            for line in self.state.tools_connections(connections) {
                log("info", &format!("#{}: {line}", self.id));
            }
        }
        let now = Instant::now();
        let process = self.start_process.as_ref();
        self.startup_at = self.state.advance_startup(now, process.is_some(), || {
            process::cpu_time(process?).ok().flatten()
        });
        if self.readiness.waiting_for_input() && self.state.start_bound() != prior_bound {
            self.ready_at = Some(now);
        }
        if connections.run == self.run && connections.accepting {
            self.read_initial_screen_status();
        }
        self.state_changed = false;
        let viewing = if self.viewers.is_watched() {
            Viewing::Watched
        } else {
            Viewing::Unwatched
        };
        let mut reading = self.state.read(now, viewing);
        if self.start_slot.is_some() && self.state.startup_settled(&reading) {
            self.start_slot = None;
        }
        if self.state.missed_native_start(now, &reading) {
            // START-44: publish the timeout while the diagnostic runs.
            self.startup_diagnostic.start();
            if let Some(hint) = self.startup_diagnostic.hint()
                && let Some(detail) = reading.detail.as_mut()
            {
                let reason = detail
                    .text
                    .as_deref()
                    .unwrap_or_else(|| StateReason::NotReady.words());
                detail.text = Some(format!("{reason}. {hint}"));
            }
        }
        if reading.tools_reason == Some(ToolsReason::NotConnected)
            && let Some(file) = self.tools_config.take()
        {
            log(
                "warn",
                &format!(
                    "#{}: {} names a facade server. Its connection to this managed run was not verified before the startup deadline",
                    self.id,
                    file.display(),
                ),
            );
        }
        self.start_rows &= !matches!(
            reading.state,
            ManagedAgentState::Working | ManagedAgentState::JustDone
        );
        self.viewers.set_working(matches!(
            reading.state,
            ManagedAgentState::Starting | ManagedAgentState::Working
        ));
        if self.screen.is_some()
            && let Some(glyph) = self
                .glyph
                .update(&reading.state, self.state.has_report_evidence())
        {
            self.set_status_glyph(glyph);
        }
        self.state_at = reading.wake;
        if let Some(kept) = self.kept.as_ref() {
            let mut facts = self.state.kept();
            facts.keep_input_box(self.typist.stored.as_ref());
            kept.send_if_modified(|kept| {
                let changed = *kept != facts;
                *kept = facts;
                changed
            });
        }
        let said = self.state.said_line().cloned();
        let mut record = self.links.shared.record.lock().unwrap();
        let record = &mut *record;
        let status = &mut record.status;
        if self.process == ProcessState::Ended {
            status.process = self.process;
            status.exit.clone_from(&self.exit);
        }
        // MSG-48: what clients see stays Idle or Just finished while the reading is Unknown for
        // less than two seconds, as when a CLI clears its screen to exit. Everything above went by
        // the reading itself.
        if let Some((ends, state, detail)) = self.unknown_hold.stays(
            now,
            self.run,
            (status.state, &status.state_detail),
            (record.sent.0, &record.sent.1),
            reading.state,
        ) {
            (reading.state, reading.detail) = (state, detail);
            self.state_at = Some(self.state_at.map_or(ends, |at| at.min(ends)));
        }
        let same = status.state == reading.state
            && status.state_detail == reading.detail
            && status.said == said
            && status.tools_state == reading.tools
            && status.tools_reason == reading.tools_reason;
        if status.state != reading.state && reading.state == ManagedAgentState::Idle {
            if self.state.has_report_evidence() {
                facade_base::perf_mark!("c4.idle.report", self.id, self.run);
            } else {
                facade_base::perf_mark!("c4.idle.screen", self.id, self.run);
            }
        }
        if let Some(words) = super::state::entered_error(status.state, &reading) {
            log("warn", &format!("#{} {words}", self.id));
        }
        (status.state, status.state_detail, status.said) = (reading.state, reading.detail, said);
        (status.tools_state, status.tools_reason) = (reading.tools, reading.tools_reason);
        let trouble = Trouble::of(status);
        if trouble != status.incident.trouble {
            status.incident.trouble = trouble;
            status.incident.number += 1;
        }
        let urgent = matches!(
            status.state,
            ManagedAgentState::WaitingForYou | ManagedAgentState::Error
        );
        (!same).then_some(urgent)
    }

    fn publish_state(&mut self) {
        match self.record_state() {
            Some(true) => self.publish_now(),
            Some(false) => self.publish_soon(),
            None => {}
        }
    }
}

/// MSG-39. Once no question is open, tells whether the person's keys answered the last one. Runs
/// before another can open and before an automatic write.
fn settle_answers(gate: &InputGate, terminal: &mut Terminal) {
    if gate.closed() {
        terminal.settle_draft_edits();
    }
}

fn interrupt_submissions(
    typist: &mut Typist,
    submitting: &mut VecDeque<Submitting>,
    terminal: &mut Terminal,
    evidence: Option<u64>,
) {
    if terminal.has_unsent_text(&typist.paste_closer()) {
        typist.stop_text();
    }
    if let Some(start) = evidence {
        terminal.question_took_draft_edits(start);
    }
    for submission in submitting
        .iter_mut()
        .filter(|submission| submission.cleared_at.is_none())
    {
        submission.over_draft = false;
    }
}

fn observe_gate_frame(
    gate: &mut InputGate,
    typist: &mut Typist,
    submitting: &mut VecDeque<Submitting>,
    terminal: &mut Terminal,
    native_wait: Option<WaitKind>,
    reading: &Reading,
    (writes, redrawn, frame_follows_write, whole): (CursorRowWrites, bool, bool, bool),
) {
    settle_answers(gate, terminal);
    let input_was_written = writes == CursorRowWrites::Current;
    let state = reading.info.state;
    let read_start = terminal.output_read_start();
    if state == InputState::Interaction {
        if frame_follows_write {
            observe_delivery_interaction(typist, terminal, read_start);
        }
        gate.frame(state, native_wait);
        if whole {
            terminal.question_open_at_read();
        }
        if redrawn {
            gate.note_menu_redraw(read_start);
        }
        interrupt_submissions(typist, submitting, terminal, redrawn.then_some(read_start));
        return;
    }
    if input_was_written {
        gate.frame(state, native_wait);
    } else if whole && native_wait.is_none() {
        gate.ordinary_screen(state);
    }
}

fn observe_delivery_interaction(typist: &mut Typist, terminal: &Terminal, start: u64) {
    typist.saw_delivery_interaction(
        terminal.output_follows_paste_at(start),
        terminal.output_follows_delivery_write_at(start),
    );
}

/// Whose keys go into the input, as the card tells the person's lines (MSG-58).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeysFrom {
    /// The person's: a key other than an Enter starts a line, and an Enter ends it.
    Person,
    /// The person's plain Enter that `follow_held_enter` let go, which ends the line itself.
    HeldEnter,
    /// A write of Facade's own, for a tool or a start: it starts no line.
    Other,
}

#[cfg(test)]
mod tests {
    mod dialogs;
    mod drafts;
    mod escape;
    mod receipt;
    mod runs;
    mod said;
    mod startup;
    mod typing;

    use std::io;
    use std::path::Path;
    use std::sync::mpsc as std_mpsc;
    use std::time::SystemTime;

    use facade_base::model::message::{DeliveryFailure, DeliveryStatus, TextWritten};
    use facade_base::terminal::{PtyMaster, TestCli, test_terminal};
    use facade_kernel::rules::input_box::{Shape, new_symbol};
    use facade_screen::Screen;

    use super::*;
    use crate::runtime::agent::screen::ScreenLog;
    use crate::runtime::agent::state::Kept;
    use crate::runtime::agent::typist::{MessageTyping, TypingAnswer};
    use crate::runtime::agent::viewers::{ViewerSnapshot, viewer_channel};
    use crate::runtime::agent::{
        AgentHandle, MAX_QUEUED_COMMANDS, SCROLLBACK_ROWS, SLOWEST_DRAW, START_TIMEOUT, StateStart,
        Status, ToolsConnection, ToolsStage, screen as screen_log, spawn_with_trust, viewers,
    };
    use crate::runtime::events::Events;
    use crate::runtime::ledger::Ledger;
    use crate::runtime::ledger::tests::{
        Messages, RESPONSE_GRACE, Settled, message, messages, number, post_new,
    };
    use crate::runtime::runs::ToolsGiven;

    /// A message is ready to paste, and the test controls the terminal afterward.
    async fn pending_paste(folder: &Path) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (messages, _) = messages();
        pending_paste_in(folder, &messages).await
    }

    async fn test_actor(folder: &Path, messages: &Messages) -> (Actor, TestCli) {
        test_actor_for(folder, messages, "claude").await
    }

    async fn test_actor_for(folder: &Path, messages: &Messages, rule: &str) -> (Actor, TestCli) {
        test_actor_sized(folder, messages, rule, 80, 24).await
    }

    async fn test_actor_sized(
        folder: &Path,
        messages: &Messages,
        rule: &str,
        cols: u16,
        rows: u16,
    ) -> (Actor, TestCli) {
        let (mut actor, cli) = test_actor_unstarted(folder, messages, rule, cols, rows);
        actor.screen = Some(LoggedScreen::create(folder.to_owned(), "a1", cols, rows).await);
        (actor, cli)
    }

    fn test_actor_unstarted(
        folder: &Path,
        messages: &Messages,
        rule: &str,
        cols: u16,
        rows: u16,
    ) -> (Actor, TestCli) {
        let (master, cli) = test_terminal(cols, rows).unwrap();
        let status = record(ProcessState::Running, None, cols, rows);
        let (tools, tools_connections) = watch::channel(ToolsConnections::new(FIRST_RUN, true));
        let links = Links {
            shared: Arc::new(Shared::new(status.clone())),
            room: Arc::new(Notify::new()),
            exit: watch::channel(None).0,
            settled: watch::channel(false).0,
            output: watch::channel(()).0,
            events: Reporter::new(RunId(FIRST_RUN)).0,
            tools: Arc::new(tools),
            tools_connections,
        };
        let start = ActorStart {
            id: "a1".into(),
            status,
            master: Some(master),
            screen: ScreenStart::New(folder.to_owned()),
            untouched_input: false,
            colors: TerminalColors::default(),
            rule: Some(rule.into()),
            captures: false,
            launch_command: None,
            deliveries: messages.delivery_handle(),
            state: StateStart {
                trust_note: None,
                tools_config: None,
                file: super::super::state::state_file(folder),
                kept: super::super::state::read_kept(&super::super::state::state_file(folder)),
                keeper_stopping: false,
                started: Instant::now(),
                process: None,
                start_slot: None,
            },
        };
        let mut actor = new_actor(start, links, false).unwrap();
        // MSG-28. The CLI a test drives is running and has shown a state.
        actor.state.shown_for_test();
        (actor, cli)
    }

    /// What the actor reports from now on.
    fn reports(actor: &mut Actor) -> Events {
        let (reporter, events) = Reporter::new(RunId(actor.run));
        actor.links.events = reporter;
        events
    }

    /// The status as clients see it, where the actor reported a change since the last call.
    fn published(actor: &Actor, events: &mut Events) -> Option<Status> {
        events.next_now().map(|_| actor.links.shared.show())
    }

    /// The output records of a screen log, in order.
    fn recorded_output(log: &'static [u8]) -> Vec<&'static [u8]> {
        let mut rest = log.strip_prefix(b"facade screen log\n").unwrap();
        std::iter::from_fn(|| {
            let end = rest.iter().position(|&byte| byte == b'\n')?;
            let size = std::str::from_utf8(&rest[..end])
                .unwrap()
                .strip_prefix("output ")
                .unwrap()
                .parse()
                .unwrap();
            let (output, remaining) = rest[end + 1..].split_at(size);
            rest = remaining.strip_prefix(b"\n").unwrap();
            Some(output)
        })
        .collect()
    }

    // MSG-33. Journals made before split pastes lack the intermediate echo. Add
    // just that frame at the recorded insertion point and replay the rest unchanged.
    async fn replay_header(actor: &mut Actor, cli: &mut TestCli, first: char) {
        let (col, row) = actor.screen().screen().cursor();
        let frame = synchronized(&format!("\x1b[K{first}\x1b[{};{}H", row + 1, col + 1));
        replay_terminal_output(actor, frame.as_bytes());
        until_offered(actor).await;
        let intent = actor
            .pending_delivery
            .as_ref()
            .unwrap_or_else(|| panic!("missing body at {col}/{row}: {:?}", shown(actor)));
        assert!(matches!(intent.kind, DeliveryWrite::Body));
        let bytes = intent.write.clone();
        issue_delivery(actor).await;
        expect_cli_input(cli, &bytes);
    }

    async fn pending_paste_in(
        folder: &Path,
        messages: &Messages,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, cli) = test_actor(folder, messages).await;
        draw_input(&mut actor, "");
        let timeout = Duration::from_secs(20);
        let mut pending = message(0, "a1");
        pending.text = "a message".into();
        pending.delivery.deadline = Some(facade_base::time::iso_time(SystemTime::now() + timeout));
        let (kept, settled) = post_new(messages, pending);
        queue_test_delivery(&mut actor, number(&kept), timeout);
        until_offered(&mut actor).await;
        (actor, cli, settled)
    }

    fn queue_test_delivery(actor: &mut Actor, number: u64, time_left: Duration) {
        let text = "a message";
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number,
            Instant::now() + time_left,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        actor.type_next();
    }

    async fn actor_with_cli(folder: &Path, deliveries: Arc<dyn Ledger>) -> (Actor, TestCli) {
        let (master, cli) = test_terminal(80, 24).unwrap();
        let status = record(ProcessState::Running, None, 80, 24);
        let (tools, tools_connections) = watch::channel(ToolsConnections::new(FIRST_RUN, true));
        let links = Links {
            shared: Arc::new(Shared::new(status.clone())),
            room: Arc::new(Notify::new()),
            exit: watch::channel(None).0,
            settled: watch::channel(false).0,
            output: watch::channel(()).0,
            events: Reporter::new(RunId(FIRST_RUN)).0,
            tools: Arc::new(tools),
            tools_connections,
        };
        let start = ActorStart {
            id: "a1".into(),
            status,
            master: Some(master),
            screen: ScreenStart::New(folder.to_owned()),
            untouched_input: false,
            colors: TerminalColors::default(),
            rule: Some("claude".into()),
            captures: false,
            launch_command: None,
            deliveries,
            state: StateStart {
                trust_note: None,
                tools_config: None,
                file: super::super::state::state_file(folder),
                kept: Kept::default(),
                keeper_stopping: false,
                started: Instant::now(),
                process: None,
                start_slot: None,
            },
        };
        let mut actor = new_actor(start, links, false).unwrap();
        actor.state.shown_for_test();
        actor.screen = Some(LoggedScreen::create(folder.to_owned(), "a1", 80, 24).await);
        (actor, cli)
    }

    /// Writes both parts of the paste. The caller supplies its echo and any later input.
    async fn waiting_for_the_paste_frame(
        folder: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (messages, _) = messages();
        waiting_for_the_paste_frame_in(folder, &messages).await
    }

    async fn waiting_for_the_paste_frame_in(
        folder: &Path,
        messages: &Messages,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli, settled) = pending_paste_in(folder, messages).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");
        draw_input(&mut actor, "a");
        actor.type_next();
        issue_delivery(&mut actor).await;
        (actor, cli, settled)
    }

    /// Ends the actor's run and begins the next one, in a terminal of its own.
    async fn next_run(actor: &mut Actor) -> TestCli {
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        };
        let run = actor.run;
        let ended = AgentCommand::ProcessExited {
            run,
            exit,
            stopped: false,
            stopped_by: None,
        };
        assert!(actor.take_command(ended).await);
        let (reply, prepared) = oneshot::channel();
        let prepare = AgentCommand::PrepareRestart {
            run: run + 1,
            cols: 80,
            rows: 24,
            reply,
        };
        assert!(actor.take_command(prepare).await);
        prepared.await.unwrap();
        let (master, cli) = test_terminal(80, 24).unwrap();
        let (reply, installed) = oneshot::channel();
        let install = AgentCommand::InstallRun {
            run: run + 1,
            events: Reporter::new(RunId(run + 1)).0,
            master,
            pid: 4242,
            birth: None,
            started: Instant::now(),
            start_slot: None,
            captures: false,
            launch_command: None,
            tools: crate::runtime::runs::ToolsGiven::NotInjected,
            tools_config: None,
            colors: None,
            allow_auto_trust: false,
            trust_note: None,
            reply,
        };
        assert!(actor.take_command(install).await);
        installed.await.unwrap();
        actor.state.shown_for_test();
        cli
    }

    fn queue_a_message(
        actor: &mut Actor,
        messages: &Messages,
        deadline: Instant,
    ) -> watch::Receiver<Option<Settled>> {
        let text = "a message";
        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            deadline,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        settled
    }

    /// Stores the box the plain Claude frame shows, as a delivered message does (MSG-41).
    fn store_box(actor: &mut Actor) {
        draw_input(actor, "");
        let before = actor.screen().frame();
        draw_input(actor, "a");
        let now = actor.screen().frame();
        let (row, cell) = new_symbol(&before, &now, "a").expect("the symbol shows");
        actor.typist.stored = Some(Shape::learn(&now, row, cell));
        draw_input(actor, "");
    }

    fn draw_input(actor: &mut Actor, draft: &str) {
        let event = actor
            .terminal
            .replay_read(plain_claude_frame(draft, "").as_bytes());
        actor.take_terminal(event);
        actor.input_drawn_at = Some(Instant::now());
    }

    async fn next_input_or_output(actor: &mut Actor, wait: TerminalWait) -> TerminalEvent {
        let can_issue = actor.delivery_can_issue();
        let can_write_tool = actor.tool_write_can_issue();
        let pending = actor
            .pending_tool_write
            .as_mut()
            .filter(|_| can_write_tool)
            .map(PendingToolWrite::terminal_input)
            .or_else(|| {
                actor
                    .pending_delivery
                    .as_mut()
                    .filter(|_| can_issue)
                    .map(|delivery| CheckedInput::Delivery(delivery.terminal_input()))
            });
        tokio::time::timeout(
            Duration::from_secs(5),
            actor.terminal.ready_with_input(wait, pending),
        )
        .await
        .expect("terminal I/O")
    }

    /// Runs the typist's timer until it offers a write, as the actor's loop does: a message waits
    /// out the person's last key and a still input first (MSG-29, MSG-33).
    async fn until_offered(actor: &mut Actor) {
        let limit = Instant::now() + Duration::from_secs(5);
        actor.type_next();
        for _ in 0..20 {
            if actor.pending_delivery.is_some() || actor.pending_tool_write.is_some() {
                return;
            }
            let Some(at) = actor.typist_at.filter(|at| *at <= limit) else {
                return;
            };
            let wake = at.max(Instant::now() + Duration::from_millis(1));
            if clock_is_paused() {
                tokio::time::advance(wake - Instant::now()).await;
            } else {
                tokio::time::sleep_until(wake).await;
            }
            actor.type_next();
        }
    }

    /// An unpaused clock advances while the thread sleeps.
    fn clock_is_paused() -> bool {
        let before = Instant::now();
        std::thread::sleep(Duration::from_micros(1));
        Instant::now() == before
    }

    /// Pauses Tokio's clock and keeps it from advancing automatically while the PTY runs in real
    /// time. Dropping the sender releases the clock. The test fails if it holds the clock for a minute.
    fn hold_clock() -> (std::sync::mpsc::Sender<()>, tokio::task::JoinHandle<()>) {
        if !clock_is_paused() {
            tokio::time::pause();
        }
        let (keep_clock, clock) = std::sync::mpsc::channel();
        let blocked = tokio::task::spawn_blocking(move || {
            assert_eq!(
                clock.recv_timeout(Duration::from_secs(60)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
                "the test held the clock for a minute"
            );
        });
        (keep_clock, blocked)
    }

    async fn issue_delivery(actor: &mut Actor) {
        until_offered(actor).await;
        let event = next_input_or_output(actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::DeliveryIssued { wrote, .. } = event else {
            panic!("the terminal issued the proposed delivery write");
        };
        actor.take_terminal(event);
        if !wrote {
            write_input(actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
        }
    }

    async fn write_input(actor: &mut Actor) {
        // Like the completion event for a pending PTY write, callers decide when to settle.
        if actor.pending_delivery.is_some() && actor.terminal.queued() == 0 {
            let event = next_input_or_output(actor, TerminalWait::ReadAndWrite).await;
            let TerminalEvent::DeliveryIssued { offset, wrote } = event else {
                panic!("the delivery intent was issued");
            };
            actor.take_terminal(TerminalEvent::DeliveryIssued {
                offset,
                wrote: false,
            });
            if wrote {
                return;
            }
        }
        let event = tokio::time::timeout(
            Duration::from_secs(5),
            actor.terminal.ready(TerminalWait::WriteOnly),
        )
        .await
        .expect("the terminal takes the queued input");
        assert!(matches!(event, TerminalEvent::Wrote));
    }

    async fn read_output(actor: &mut Actor, cli: &mut TestCli, bytes: &[u8]) {
        // A macOS PTY can fill after 1 KiB while this task is also its only reader.
        for part in bytes.chunks(1024) {
            cli.write_output(part).unwrap();
            read_buffered_frames(actor, part.len()).await;
        }
    }

    fn synchronized(frame: &str) -> String {
        format!("\x1b[?2026h{frame}\x1b[?2026l")
    }

    async fn read_buffered_frames(actor: &mut Actor, left: usize) {
        read_to(actor, actor.terminal.output_position() + left as u64).await;
    }
    async fn read_to(actor: &mut Actor, end: u64) {
        while actor.terminal.output_position() < end {
            let event = tokio::time::timeout(
                Duration::from_secs(5),
                actor.terminal.ready(TerminalWait::ReadAndWrite),
            )
            .await
            .expect("buffered output can be read again");
            assert!(matches!(event, TerminalEvent::Read | TerminalEvent::Wrote));
            actor.take_terminal(event);
        }
    }

    fn pending_delivery_bytes(actor: &Actor) -> usize {
        actor
            .pending_delivery
            .as_ref()
            .map_or(0, |intent| intent.write.len())
    }

    fn was_delivered(settled: &watch::Receiver<Option<Settled>>) -> bool {
        matches!(
            settled.borrow().as_ref(),
            Some(Settled::Kept(message)) if message.delivery.status == DeliveryStatus::Success
        )
    }

    fn replay_terminal_output(actor: &mut Actor, bytes: &[u8]) {
        let read = actor.terminal.replay_read(bytes);
        actor.take_terminal(read);
    }

    fn shown(actor: &Actor) -> String {
        crate::runtime::agent::reading::visible(actor.screen().screen())
    }
    async fn advance_delivery(actor: &mut Actor, ms: u64) {
        let time = Duration::from_millis(ms);
        actor.type_next();
        if clock_is_paused() {
            tokio::time::advance(time).await;
        } else if tokio::runtime::Handle::current().runtime_flavor()
            == tokio::runtime::RuntimeFlavor::CurrentThread
        {
            tokio::time::pause();
            tokio::time::advance(time).await;
            tokio::time::resume();
        } else {
            tokio::time::sleep(time).await;
        }
        actor.type_next();
    }

    async fn write_automatic_submission(actor: &mut Actor, cli: &mut TestCli) {
        actor.type_next();
        advance_delivery(actor, 200).await;
        issue_delivery(actor).await;
        expect_cli_input(cli, b"\r");
    }

    async fn reach_receipt_deadline(actor: &mut Actor, deadline: Instant) {
        let until = if actor.typist.pasting() {
            actor.typist.delivery_deadline()
        } else {
            deadline
        }
        .max(deadline)
            + RESPONSE_GRACE;
        tokio::time::pause();
        tokio::time::advance(until.saturating_duration_since(Instant::now())).await;
        actor.type_next();
        tokio::time::resume();
    }

    // MSG-35, MSG-39. The person's Enter is never the automatic write. Exercise
    // the order at the terminal boundary rather than constructing a submission.
    async fn person_enter(actor: &mut Actor, cli: &mut TestCli) {
        actor.take_keys(Instant::now(), vec![b'\r'], false);
        actor.let_enter_go();
        write_input(actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(cli, b"\r");
    }

    async fn write_person_bytes(actor: &mut Actor, cli: &mut TestCli, bytes: &[u8]) {
        actor.take_keys(Instant::now(), bytes.to_vec(), false);
        write_input(actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        // A macOS PTY holds about 1 KiB. Read what it took before writing the rest.
        let mut input = vec![0; bytes.len()];
        let mut read = cli.read_input(&mut input).unwrap();
        while read < input.len() {
            if actor.terminal.queued() > 0 {
                write_input(actor).await;
                actor.take_terminal(TerminalEvent::Wrote);
            }
            let n = cli.read_input(&mut input[read..]).unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(input, bytes);
    }

    fn expect_cli_input(cli: &mut TestCli, bytes: &[u8]) {
        // Read on a clone, so that input that never comes fails the test instead of hanging it.
        let mut reader = cli.try_clone().unwrap();
        let wanted = bytes.len();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut input = vec![0; wanted];
            let mut read = 0;
            while read < wanted {
                match reader.read_input(&mut input[read..]) {
                    Ok(n) if n > 0 => read += n,
                    _ => break,
                }
            }
            input.truncate(read);
            let _ = tx.send(input);
        });
        let input = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the CLI reads the expected input");
        assert_eq!(input, bytes);
    }

    const BLOCKED: &[u8] = b"\x1b]7501;state=blocked:kind=question\x07";

    const IDLE: &str = "\x1b]7501;state=idle\x07";
    const MENU: &str = "\x1b[2J\x1b[H\x1b[?25l Accessing workspace:\r\n\r\n /work/probe\r\n\r\n \
                        Quick safety check: Is this a project you created or one you trust?\r\n\r\n \
                        ❯ No, exit\r\n   Yes, I trust this folder\r\n\r\n Enter to confirm · Esc to cancel";

    async fn draft_after_its_hold(
        home: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(home).await;
        actor.take_terminal(TerminalEvent::Wrote);
        let mut paste = [0; b"\x1b[200~ message \x1b[201~".len()];
        let mut read = 0;
        while read < paste.len() {
            let n = cli.read_input(&mut paste[read..]).unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(paste, *b"\x1b[200~ message \x1b[201~");
        draw_input(&mut actor, "a message");

        let hold = actor
            .typist
            .paste_hold_until()
            .expect("the paste holds keys");
        tokio::time::pause();
        tokio::time::advance(hold.saturating_duration_since(Instant::now())).await;
        tokio::time::resume();
        (actor, cli, settled)
    }

    async fn write_raw_escape(actor: &mut Actor, cli: &mut TestCli) {
        actor.take_input(Input::Raw(vec![0x1b]), actor.run).unwrap();
        write_input(actor).await;
        let mut key = [0];
        assert_eq!(cli.read_input(&mut key).unwrap(), 1);
        assert_eq!(key, [0x1b]);
        assert!(actor.held_enter.is_none() && actor.submitting.is_empty());
    }

    async fn read_queued_input(actor: &mut Actor, cli: &mut TestCli) -> Vec<u8> {
        let mut keys = Vec::with_capacity(actor.terminal.queued());
        while actor.terminal.queued() > 0 {
            let before = actor.terminal.written();
            let event = tokio::time::timeout(
                Duration::from_secs(5),
                actor.terminal.ready(TerminalWait::WriteOnly),
            )
            .await
            .expect("the terminal processes the queued input");
            assert!(matches!(event, TerminalEvent::Wrote));
            let end = keys.len() + (actor.terminal.written() - before) as usize;
            let mut read = keys.len();
            keys.resize(end, 0);
            while read < end {
                let n = cli.read_input(&mut keys[read..]).unwrap();
                assert!(n > 0);
                read += n;
            }
            actor.take_terminal(event);
        }
        keys
    }

    fn receive_delivery(
        actor: &mut Actor,
        messages: &Messages,
        deadline: Instant,
        text: &str,
    ) -> watch::Receiver<Option<Settled>> {
        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor
            .take_input(
                Input::Message(MessageTyping::new(
                    text.into(),
                    number(&kept),
                    deadline,
                    Submission {
                        text: text.into(),
                        sender: Sender::person(),
                    },
                )),
                actor.run,
            )
            .unwrap();
        settled
    }

    fn assert_unconfirmed_paste(settled: &watch::Receiver<Option<Settled>>, enter_written: bool) {
        let receipt = settled.borrow();
        let Some(Settled::Kept(message)) = receipt.as_ref() else {
            panic!("an actually written paste keeps its receipt");
        };
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
        assert_eq!(
            message.delivery.text_written,
            facade_base::model::message::TextWritten::Full
        );
        assert_eq!(message.delivery.enter_written, Some(enter_written));
    }

    const HEADER: &[u8] = b"\x1b[200~a\x1b[201~";
    const BODY: &[u8] = b"\x1b[200~ message \x1b[201~";
    async fn send_body(actor: &mut Actor, cli: &mut TestCli, frame: &str) {
        let head: &[u8] = if actor.screen().screen().bracketed_paste() {
            HEADER
        } else {
            b"a"
        };
        expect_cli_input(cli, head);
        read_output(actor, cli, frame.as_bytes()).await;
        // MSG-33. The symbol's row stands still for 200 ms first.
        until_offered(actor).await;
        let offer = actor
            .pending_delivery
            .as_ref()
            .expect("the signal appeared");
        assert!(matches!(offer.kind, DeliveryWrite::Body));
        issue_delivery(actor).await;
    }
    async fn issue_message(actor: &mut Actor, cli: &mut TestCli) {
        issue_delivery(actor).await;
        send_body(actor, cli, &plain_claude_frame("a", "")).await;
        expect_cli_input(cli, BODY);
    }

    #[derive(Clone, Copy)]
    enum DraftInput {
        Raw,
        Typed,
    }

    /// When the next message may begin, once the typist watches the input: the person's last
    /// key is 2.5 seconds old (MSG-29) and the input was still for 200 ms (MSG-33).
    fn typing_at(actor: &mut Actor) -> Instant {
        actor.type_next();
        let key = actor.person.last_key().map(|key| key + SLOWEST_DRAW);
        let quiet = actor
            .typist
            .quiet_at()
            .expect("the typist watches the input");
        key.into_iter().chain([quiet]).max().unwrap()
    }

    /// Waits out the person's last key (MSG-29) and the input's stillness (MSG-33).
    async fn after_quiet(actor: &mut Actor) {
        let end = typing_at(actor);
        type_after(actor, end.saturating_duration_since(Instant::now())).await;
    }

    async fn deliver_once_after_the_person(
        actor: &mut Actor,
        cli: &mut TestCli,
        settled: &watch::Receiver<Option<Settled>>,
    ) {
        let empty = plain_claude_frame("", "");
        read_output(actor, cli, empty.as_bytes()).await;
        after_quiet(actor).await;
        // Following an issued Attach Enter can schedule the typist after the read turn.
        if actor.typist_at.is_some_and(|at| at <= Instant::now()) {
            actor.type_next();
        }
        assert!(
            matches!(
                actor.pending_delivery.as_ref().map(|write| write.kind),
                Some(DeliveryWrite::Paste)
            ),
            "empty composer must admit the waiting message: state={:?}, held Enter={}, tracked Enters={}, gate={}, output={}, sent={}, typist wake={:?}",
            actor.read_screen_input().info.state,
            actor.held_enter.is_some(),
            actor.submitting.len(),
            actor.input_gate.blocks_delivery(),
            actor.terminal.output_position(),
            actor.terminal.input_through(),
            actor
                .typist_at
                .map(|at| at.saturating_duration_since(Instant::now())),
        );
        let before = actor.terminal.written();
        issue_message(actor, cli).await;
        let input = plain_claude_frame("a message ", "");
        read_output(actor, cli, input.as_bytes()).await;
        write_automatic_submission(actor, cli).await;
        read_output(actor, cli, empty.as_bytes()).await;
        advance_delivery(actor, 200).await;
        assert!(was_delivered(settled));
        actor.type_next();
        assert_eq!(
            actor.terminal.written() - before,
            (HEADER.len() + BODY.len()) as u64 + 1
        );
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.queued(), 0);
    }

    async fn write_composer_keys(
        actor: &mut Actor,
        cli: &mut TestCli,
        source: DraftInput,
        names: &[&str],
        bytes: &[u8],
    ) {
        let (input, mut answer) = match source {
            DraftInput::Raw => (Input::Raw(bytes.to_vec()), None),
            DraftInput::Typed => {
                let names: Vec<_> = names.iter().map(|name| (*name).to_string()).collect();
                let (typing, answer) = Typing::keys(&names).unwrap().with_answer();
                (Input::Typed(typing), Some(answer))
            }
        };
        actor.take_input(input, actor.run).unwrap();
        write_input(actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(cli, bytes);
        if let Some(answer) = &mut answer {
            assert!(matches!(answer.try_recv(), Ok(Ok(()))));
        }
    }

    /// `keys` reach the CLI, which then draws `after`, if anything.
    async fn press(
        actor: &mut Actor,
        cli: &mut TestCli,
        (keys, sent): (Input, &[u8]),
        after: Option<&str>,
    ) {
        actor.take_input(keys, actor.run).unwrap();
        write_input(actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(cli, sent);
        if let Some(after) = after {
            read_output(actor, cli, after.as_bytes()).await;
        }
    }

    async fn type_after(actor: &mut Actor, wait: Duration) {
        tokio::time::pause();
        tokio::time::advance(wait).await;
        actor.type_next();
        tokio::time::resume();
    }

    /// A folder for one test's store and screens.
    fn home(test: &str) -> facade_base::test_support::TestFolder {
        facade_base::test_support::TestFolder::new(&format!("actor-{test}"))
    }

    /// The CLI's side of a test terminal: what it writes goes out at once, and what reaches it is
    /// read on a thread of its own, so that a test waits for it for a time. The thread reads only
    /// as many bytes as the test asked for, so the rest stays in the terminal, as with a CLI that
    /// reads no more.
    struct Cli {
        side: TestCli,
        wants: std_mpsc::Sender<usize>,
        input: std_mpsc::Receiver<Vec<u8>>,
        /// Bytes asked of the thread and not yet brought.
        asked: usize,
        kept: Vec<u8>,
    }

    impl Cli {
        fn new(side: TestCli) -> Cli {
            let mut reader = side.try_clone().unwrap();
            let (wants, asks) = std_mpsc::channel::<usize>();
            let (tx, input) = std_mpsc::channel();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                for mut left in asks {
                    while left > 0 {
                        let Ok(n @ 1..) = reader.read_input(&mut buffer[..left.min(4096)]) else {
                            return;
                        };
                        left -= n;
                        if tx.send(buffer[..n].to_vec()).is_err() {
                            return;
                        }
                    }
                }
            });
            Cli {
                side,
                wants,
                input,
                asked: 0,
                kept: Vec::new(),
            }
        }

        /// Writes all of `bytes` as the CLI's output.
        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.side.write_output(bytes)
        }

        /// What reached the CLI within `time`, at most `count` bytes.
        fn reads_within(&mut self, count: usize, time: Duration) -> Vec<u8> {
            let until = std::time::Instant::now() + time;
            let more = count.saturating_sub(self.kept.len() + self.asked);
            if more > 0 && self.wants.send(more).is_ok() {
                self.asked += more;
            }
            while self.kept.len() < count {
                let left = until.saturating_duration_since(std::time::Instant::now());
                match self.input.recv_timeout(left) {
                    Ok(bytes) => {
                        self.asked -= bytes.len();
                        self.kept.extend(bytes);
                    }
                    Err(_) => break,
                }
            }
            let taken = count.min(self.kept.len());
            self.kept.drain(..taken).collect()
        }

        /// Exactly `buf.len()` bytes that reached the CLI, waiting at most five seconds for them.
        fn read_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
            let read = self.reads_within(buf.len(), Duration::from_secs(5));
            if read.len() < buf.len() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf.copy_from_slice(&read);
            Ok(())
        }

        /// The terminal size the CLI sees.
        fn size(&self) -> (u16, u16) {
            self.side.size()
        }
    }

    /// An agent's actor on a test terminal whose CLI side the test plays.
    struct Harness {
        handle: AgentHandle,
        cli: Cli,
        dir: PathBuf,
        /// The messages the actor delivers from.
        messages: Arc<Messages>,
    }

    /// The status of an agent whose CLI, process 1, has shown no state yet.
    fn record(process: ProcessState, exit: Option<ProcessExit>, cols: u16, rows: u16) -> Status {
        Status {
            process,
            pid: Some(1),
            exit,
            cols: Some(cols),
            rows: Some(rows),
            ..Status::new(ManagedAgentState::Unknown)
        }
    }

    impl Harness {
        /// Starts an actor; `screen` builds its screen from the agent folder.
        fn start(
            home: &Path,
            status: Status,
            screen: impl FnOnce(PathBuf) -> ScreenStart,
        ) -> Harness {
            Harness::start_after_output(home, status, b"", screen)
        }

        /// Starts an actor for a CLI that wrote `output` while no daemon read its terminal.
        fn start_after_output(
            home: &Path,
            status: Status,
            output: &[u8],
            screen: impl FnOnce(PathBuf) -> ScreenStart,
        ) -> Harness {
            Harness::start_by_rule(home, status, output, None, screen)
        }

        /// Starts an actor for an agent started by CLI rule `rule`, whose CLI wrote `output` while
        /// no daemon read its terminal.
        fn start_by_rule(
            home: &Path,
            status: Status,
            output: &[u8],
            rule: Option<&str>,
            screen: impl FnOnce(PathBuf) -> ScreenStart,
        ) -> Harness {
            Harness::start_kept(
                home,
                status,
                output,
                rule,
                (Kept::default(), Instant::now()),
                false,
                screen,
            )
        }

        /// Starts an actor with kept run facts, its start time and an explicit trust decision.
        fn start_kept(
            home: &Path,
            status: Status,
            output: &[u8],
            rule: Option<&str>,
            (kept, started): (Kept, Instant),
            allow_auto_trust: bool,
            screen: impl FnOnce(PathBuf) -> ScreenStart,
        ) -> Harness {
            let (master, mut cli) = raw_terminal(status.cols.unwrap(), status.rows.unwrap());
            cli.write_all(output).unwrap();
            let dir = home.join("screens").join("a1");
            let (tx, rx) = mpsc::channel(MAX_QUEUED_COMMANDS);
            let state = StateStart {
                trust_note: None,
                tools_config: None,
                file: crate::runtime::agent::state::state_file(&dir),
                kept,
                keeper_stopping: false,
                started,
                process: None,
                start_slot: None,
            };
            let messages = messages().0;
            let screen = screen(dir.clone());
            let untouched_input = matches!(screen, ScreenStart::New(_));
            let start = ActorStart {
                colors: TerminalColors::default(),
                id: "a1".into(),
                status,
                master: Some(master),
                screen,
                untouched_input,
                rule: rule.map(str::to_string),
                captures: false,
                launch_command: None,
                deliveries: messages.delivery_handle(),
                state,
            };
            let handle = spawn_with_trust(
                start,
                rx,
                tx,
                Reporter::new(RunId(FIRST_RUN)).0,
                allow_auto_trust,
            )
            .unwrap();
            Harness {
                handle,
                cli,
                dir,
                messages,
            }
        }

        async fn text(&self) -> Vec<String> {
            self.answered_text().await.expect("the actor responds")
        }

        /// The screen's text, or None if the actor does not respond.
        async fn answered_text(&self) -> Option<Vec<String>> {
            let (reply, read) = oneshot::channel();
            self.handle
                .mailbox()
                .send(AgentCommand::ReadScreen { lines: 100, reply })
                .await
                .ok()?;
            Some(
                facade_base::model::terminal::plain(&read.await.ok()?.0.text)
                    .lines()
                    .map(str::to_string)
                    .collect(),
            )
        }

        async fn shows(&self, wanted: &str, within: Duration) -> bool {
            let until = Instant::now() + within;
            while Instant::now() < until {
                if self.text().await.iter().any(|line| line.contains(wanted)) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            false
        }

        async fn type_bytes(&self, bytes: &[u8]) -> Result<(), InputRejection> {
            let (reply, taken) = oneshot::channel();
            let run = self.handle.run();
            self.handle
                .mailbox()
                .send(AgentCommand::WriteInput {
                    input: Input::Raw(bytes.to_vec()),
                    run,
                    reply,
                })
                .await
                .unwrap();
            taken.await.unwrap()
        }

        /// Hands the typist a call. Returns its answer once accepted, or the refusal.
        async fn type_call(&self, typing: Typing) -> Result<TypingAnswer, InputRejection> {
            let (typing, answer) = typing.with_answer();
            let (reply, taken) = oneshot::channel();
            let run = self.handle.run();
            self.handle
                .mailbox()
                .send(AgentCommand::WriteInput {
                    input: Input::Typed(typing),
                    run,
                    reply,
                })
                .await
                .unwrap();
            taken.await.unwrap().map(|()| answer)
        }

        /// Reads up to `count` bytes that reached the CLI, waiting at most five seconds for them.
        fn cli_reads(&mut self, count: usize) -> Vec<u8> {
            self.cli_reads_within(count, Duration::from_secs(5))
        }

        /// What the CLI reads within `time`, at most `count` bytes.
        fn cli_reads_within(&mut self, count: usize, time: Duration) -> Vec<u8> {
            self.cli.reads_within(count, time)
        }

        /// Writes CLI output that turns on terminal modes, then waits until the actor parsed it.
        async fn cli_sets_modes(&mut self, modes: &[u8]) {
            self.cli.write_all(modes).unwrap();
            self.cli.write_all(b"MODES SET").unwrap();
            assert!(self.shows("MODES SET", Duration::from_secs(5)).await);
        }

        /// The terminal size the CLI sees.
        fn cli_size(&self) -> (u16, u16) {
            self.cli.size()
        }

        /// Recovers a copy of the agent folder. Call only while the actor cannot append records and
        /// the checkpoint writer is paused.
        fn recovered_from_copy(&self) -> (Vec<String>, (u16, u16)) {
            let copy = self.dir.with_file_name("copy");
            let _ = std::fs::remove_dir_all(&copy);
            std::fs::create_dir_all(&copy).unwrap();
            for entry in std::fs::read_dir(&self.dir).unwrap() {
                let entry = entry.unwrap();
                std::fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
            }
            recovered(&copy)
        }

        /// Stops the actor and waits for its checkpoint writer. Returns the agent folder after all
        /// writes to it have ended.
        async fn stop(self) -> PathBuf {
            let (reply, removed) = oneshot::channel();
            self.handle
                .mailbox()
                .send(AgentCommand::Remove { reply })
                .await
                .unwrap();
            removed.await.unwrap();
            self.dir
        }
    }

    /// A typing call's answer, failing the test if none comes within five seconds.
    async fn answered(answer: TypingAnswer) -> Result<(), ErrorBody> {
        tokio::time::timeout(Duration::from_secs(5), answer)
            .await
            .expect("the call is answered")
            .expect("the typist answers")
    }

    /// The screen and size recovered from `dir`.
    fn recovered(dir: &Path) -> (Vec<String>, (u16, u16)) {
        let recovered = screen_log::recover(dir, "a1", None, &|| {}, false);
        (
            recovered.screen.text(100),
            (recovered.screen.cols(), recovered.screen.rows()),
        )
    }

    /// A test terminal whose CLI side the test plays, as a resumed run's terminal.
    fn raw_terminal(cols: u16, rows: u16) -> (PtyMaster, Cli) {
        let (master, cli) = test_terminal(cols, rows).unwrap();
        (master, Cli::new(cli))
    }

    fn exit_with(code: i32) -> ProcessExit {
        ProcessExit {
            code: Some(code),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        }
    }

    impl Harness {
        async fn send(&self, command: AgentCommand) {
            self.handle.mailbox().send(command).await.unwrap();
        }

        /// Ends run `run` and waits until viewers were told.
        async fn end_run(&self, run: u64, code: i32) {
            self.send(AgentCommand::ProcessExited {
                run,
                exit: exit_with(code),
                stopped: false,
                stopped_by: None,
            })
            .await;
            let mut settled = self.handle.settled();
            tokio::time::timeout(Duration::from_secs(5), settled.wait_for(|settled| *settled))
                .await
                .unwrap()
                .unwrap();
        }

        async fn prepare_restart(&self, run: u64, cols: u16, rows: u16) {
            let (reply, prepared) = oneshot::channel();
            self.send(AgentCommand::PrepareRestart {
                run,
                cols,
                rows,
                reply,
            })
            .await;
            prepared.await.unwrap();
        }

        async fn install(&self, run: u64, master: PtyMaster) -> Status {
            self.install_given(run, master, ToolsGiven::NotInjected)
                .await
        }

        /// Installs run `run` on `master`, its CLI given Facade Framework's tools as `tools` says.
        async fn install_given(&self, run: u64, master: PtyMaster, tools: ToolsGiven) -> Status {
            let (reply, installed) = oneshot::channel();
            self.send(AgentCommand::InstallRun {
                run,
                events: Reporter::new(RunId(run)).0,
                master,
                pid: 4242,
                birth: None,
                started: Instant::now(),
                start_slot: None,
                captures: false,
                launch_command: None,
                tools,
                tools_config: None,
                colors: Default::default(),
                allow_auto_trust: false,
                trust_note: None,
                reply,
            })
            .await;
            installed.await.unwrap();
            self.handle.status()
        }

        async fn type_for(&self, run: u64, bytes: &[u8]) -> Result<(), InputRejection> {
            let (reply, taken) = oneshot::channel();
            self.send(AgentCommand::WriteInput {
                input: Input::Raw(bytes.to_vec()),
                run,
                reply,
            })
            .await;
            taken.await.unwrap()
        }

        async fn round_trip(&self) {
            self.inspect().await;
        }

        async fn inspect(&self) -> Inspection {
            let (reply, answered) = oneshot::channel();
            self.send(AgentCommand::Inspect { reply }).await;
            answered.await.unwrap()
        }

        async fn watch_screen(&self, viewer: u64) -> (ViewerSnapshot, viewers::ViewerReceiver) {
            let (tx, changes) = viewer_channel();
            let (reply, snapshot) = oneshot::channel();
            self.send(AgentCommand::AddViewer {
                viewer,
                tx,
                keep_scrollback: false,
                include_scrollback: false,
                reply,
            })
            .await;
            (snapshot.await.unwrap(), changes)
        }
    }

    /// A Claude Code run with Facade Framework's tools and YOLO on, whose CLI has drawn nothing yet.
    fn claude(home: &Path, allow_auto_trust: bool) -> Harness {
        let kept = Kept::new_run(ToolsGiven::Injected);
        Harness::start_kept(
            home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("claude"),
            (kept, Instant::now()),
            allow_auto_trust,
            ScreenStart::New,
        )
    }

    /// What a CLI writes once it has started: each reports its state over OSC 7501.
    const IDLE_REPORT: &[u8] = b"\x1b]7501;state=idle\x07";

    /// Claude Code once started: it has reported its state and has no tools to wait for, so a
    /// message no longer waits for its start (MSG-28).
    fn started_claude(home: &Path) -> Harness {
        Harness::start_kept(
            home,
            record(ProcessState::Running, None, 80, 24),
            IDLE_REPORT,
            Some("claude"),
            (Kept::new_run(ToolsGiven::NotInjected), Instant::now()),
            false,
            ScreenStart::New,
        )
    }

    impl Harness {
        /// Draws Claude Code 2.1.322's question about trusting the launch's folder, behind a hidden
        /// cursor, its selection on the answer that trusts or on the one that refuses, which it
        /// shows first.
        fn claude_trust(&mut self, trusting: bool) {
            self.cli
                .write_all(claude_trust_frame(trusting).as_bytes())
                .unwrap();
        }

        /// Asks the trust question as Claude Code 2.1.322 does as it starts: it draws the question,
        /// its selection on the answer that refuses, asks the terminal what it supports, and draws
        /// the question again 150 ms later, its selection reset, losing the keys that came before.
        /// Returns what the CLI read before then, with all of the terminal's reply to its question,
        /// and when it drew the question again. The reply, which ends in `c`, comes before any key,
        /// as the actor answers the question as it reads it; a loaded machine can take longer than
        /// 150 ms over it.
        fn claude_trust_at_start(&mut self) -> (Vec<u8>, std::time::Instant) {
            self.claude_trust(false);
            self.cli.write_all(b"\x1b[c").unwrap();
            let mut before = self.cli_reads_within(64, Duration::from_millis(150));
            self.claude_trust(false);
            let drawn = std::time::Instant::now();
            while !before.contains(&b'c') {
                let more = self.cli_reads(1);
                assert!(
                    !more.is_empty(),
                    "the terminal replies to the CLI's question: {before:?}"
                );
                before.extend(more);
            }
            (before, drawn)
        }

        /// Draws Claude Code 2.1.322's question in Bypass Permissions mode, which another of its
        /// menus shows the same way.
        fn claude_bypass(&mut self) {
            let question = "  WARNING: Claude Code running in Bypass Permissions mode\r\n\
                            \r\n  ❯ No, exit\r\n    Yes, I accept\r\n\r\n  Enter to confirm \
                            · Esc to cancel";
            self.cli
                .write_all(format!("\x1b[2J\x1b[H\x1b[?25l{question}").as_bytes())
                .unwrap();
        }

        /// Draws Claude Code's empty input frame, with the cursor in it.
        fn claude_input(&mut self) {
            let rule = "─".repeat(80);
            self.cli
                .write_all(
                    format!("\x1b[2J\x1b[H\x1b[?25h{rule}\r\n❯\u{a0}\r\n{rule}\x1b[2;3H")
                        .as_bytes(),
                )
                .unwrap();
        }
    }

    const CLAUDE_PLAIN_HINT: &str = r#"Try "refactor <filepath>""#;

    /// Claude Code's workspace trust question, with the cursor hidden.
    fn claude_trust_frame(trusting: bool) -> String {
        let (refuse, trust) = if trusting {
            ("  ", "❯ ")
        } else {
            ("❯ ", "  ")
        };
        format!(
            "\x1b[2J\x1b[H\x1b[?25l Accessing workspace:\r\n\r\n /work/probe\r\n\r\n Quick safety \
             check: Is this a project you created or one you trust? (Like your own\r\n code, a \
             well-known open source project, or work from your team).\r\n\r\n Claude Code'll \
             be able to read, edit, and execute files here.\r\n\r\n \
             {refuse}No, exit\r\n {trust}Yes, I trust this folder\r\n\r\n Enter to confirm · \
             Esc to cancel"
        )
    }

    /// A complete frame of Claude Code's plain input with the cursor between before and after.
    fn plain_claude_frame(before: &str, after: &str) -> String {
        // Repeat the border glyph with CSI REP so two frames fit in a Darwin PTY without a read.
        let border = "─\x1b[79b";
        let column = 3 + before.chars().count();
        format!(
            "\x1b[?2004h\x1b[2J\x1b[H{border}\r\n❯\u{a0}{before}{after}\r\n{border}\x1b[2;{column}H"
        )
    }

    impl Harness {
        /// Draws Claude Code's plain input with the cursor between before and after.
        fn plain_claude_input(&mut self, before: &str, after: &str) {
            let frame = plain_claude_frame(before, after);
            self.cli.write_all(frame.as_bytes()).unwrap();
        }

        async fn queue_message(
            &self,
            text: &str,
            deadline: Duration,
        ) -> watch::Receiver<Option<Settled>> {
            let (kept, settled) = post_new(&self.messages, message(0, "a1"));
            let message = MessageTyping::new(
                text.into(),
                number(&kept),
                Instant::now() + deadline,
                Submission {
                    text: text.into(),
                    sender: Sender::person(),
                },
            );
            let (reply, taken) = oneshot::channel();
            self.send(AgentCommand::WriteInput {
                input: Input::Message(message),
                run: FIRST_RUN,
                reply,
            })
            .await;
            taken.await.unwrap().unwrap();
            settled
        }
    }

    async fn message_settled(mut outcome: watch::Receiver<Option<Settled>>) -> Settled {
        let settled =
            tokio::time::timeout(Duration::from_secs(6), outcome.wait_for(Option::is_some))
                .await
                .expect("the message is settled")
                .unwrap();
        settled.as_ref().unwrap().clone()
    }

    impl Harness {
        /// Queues a message of `text` and reads its paste off the terminal.
        async fn message_pasted(&mut self, text: &str) -> watch::Receiver<Option<Settled>> {
            let message = self.queue_message(text, Duration::from_secs(20)).await;
            self.cli_reads_paste(text);
            message
        }

        fn cli_reads_header(&mut self, text: &str) {
            let first = text.chars().next().unwrap();
            let expected = format!("\x1b[200~{first}\x1b[201~");
            assert_eq!(self.cli_reads(expected.len()), expected.as_bytes());
        }
        fn cli_reads_body(&mut self, text: &str) {
            let (first, rest) = text.split_at(text.chars().next().unwrap().len_utf8());
            self.plain_claude_input(first, "");
            let expected = format!("\x1b[200~{rest} \x1b[201~");
            assert_eq!(self.cli_reads(expected.len()), expected.as_bytes());
        }
        fn cli_reads_paste(&mut self, text: &str) {
            self.cli_reads_header(text);
            self.cli_reads_body(text);
        }

        fn nothing_reaches_the_cli(&mut self, time: Duration, why: &str) {
            let read = self.cli_reads_within(1, time);
            assert!(read.is_empty(), "{why}: {read:?}");
        }
    }

    async fn assert_delivered(outcome: watch::Receiver<Option<Settled>>) {
        let settled = message_settled(outcome).await;
        let Settled::Kept(message) = settled else {
            panic!("the message is delivered: {settled:?}");
        };
        assert_eq!(
            message.delivery.status,
            facade_base::model::message::DeliveryStatus::Success,
            "{message:?}"
        );
    }
}
