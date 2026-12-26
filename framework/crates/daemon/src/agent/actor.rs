//! The actor task: it owns the terminal, the logged screen, the state, the status glyph, the
//! typist, the viewers and the start of each run, and passes what one of them learns to the others.
//! None of them calls another.
//!
//! The record is shared with the handles under a leaf lock. Only the actor changes it once it runs,
//! and only here are changes published: at once for a start, an exit, a rename, a membership change
//! and a CLI that waits for the person or reports an error, otherwise batched.

use std::cell::OnceCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::reading::Reading;
use facade_base::api_v1::Size;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::DeliveryFailure;
use facade_base::process::{ProcessExit, ProcessIdentity, ProcessState};
use facade_base::system::{SYSTEM, System};
use facade_base::unix_process;
use facade_base::{
    model::agent::{
        AgentsUpdate, ManagedAgentState, StateReason, Stopper, ToolsReason, ToolsState, WaitKind,
    },
    model::terminal::{DEFAULT_TERMINAL_SIZE, InputState},
};
use facade_kernel::catalog::Cli;
use facade_kernel::reading;
use facade_kernel::typing;
use facade_screen::{CursorRowWrites, InputEvent, ParsedOutput, StatusEvent, TerminalColors};
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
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
    ScreenStart, Shared, Submission, ToolsConnections, WatchdogSink,
};
use crate::messages::{DeliveryHandle, PromptNotice, PromptWatch, Settled};
use crate::startup_slots::StartupSlot;
use crate::waits::Trouble;
use crate::{Sender, gate_for_test};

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
    pub(super) changes: broadcast::Sender<AgentsUpdate>,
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
    // The record shows the state from the start.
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
        info,
        master,
        screen,
        untouched_input,
        rule,
        captures,
        launch_command,
        deliveries,
        observed_loss,
        state,
        ..
    } = start;
    // The agent reads its CLI by what this build has under the rule's name.
    let cli = crate::catalog::cli(rule.as_deref());
    if let ScreenStart::Recovered { log: Some(log), .. } = &screen {
        links.shared.record.lock().unwrap().title = log.recovered_title.clone();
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
        StateTracker::new(cli, state.started, state.kept, info.exit.as_ref(), replayed)
    };
    if recovered {
        tracker.recovered(Instant::now());
    }
    let mut input_gate = InputGate::default();
    input_gate.report(tracker.native_wait());
    let terminal = Terminal::new(master)?;
    Ok(Actor {
        id: info.agent_id.clone(),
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
        observed_end: observed_loss,
        watchdog: None,
        trouble: None,
        watchdog_at: None,
        prompt_result: None,
        deliveries: deliveries.clone(),
        screen_status_at: None,
        typist: Typist::new(
            cli,
            cli.and_then(|cli| typing::console(cli, SYSTEM == System::Windows)),
            deliveries,
        )
        .with_stored(input_box),
        viewers: Viewers::new(),
        readiness: Readiness::new(cli, &info.agent_id),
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
        process: info.process,
        exit: info.exit.clone(),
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
    observed_end: bool,
    watchdog: Option<(Option<PromptWatch>, WatchdogSink)>,
    trouble: Option<Trouble>,
    watchdog_at: Option<Instant>,
    prompt_result: Option<watch::Receiver<Option<Settled>>>,
    deliveries: DeliveryHandle,
    /// When to read the state again though nothing changed.
    state_at: Option<Instant>,
    /// MSG-48: keeps a published Idle or Just finished while the reading is Unknown for a moment.
    unknown_hold: UnknownHold,
    /// Next sample or deadline while the CLI or its relay starts.
    startup_at: Option<Instant>,
    start_process: Option<ProcessIdentity>,
    start_slot: Option<StartupSlot>,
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

async fn wait_for_prompt(prompt: &mut Option<watch::Receiver<Option<Settled>>>) {
    if let Some(prompt) = prompt {
        let _ = prompt.wait_for(Option::is_some).await;
    } else {
        std::future::pending().await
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
        self.links
            .shared
            .record
            .lock()
            .unwrap()
            .publish(&self.links.changes);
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
                _ = sleep_until(self.watchdog_at), if self.watchdog.is_some() => self.report_trouble(),
                _ = wait_for_prompt(&mut self.prompt_result) => self.report_trouble(),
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
        if self.links.shared.record.lock().unwrap().info.tools_state != ToolsState::Connecting {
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
                record.info.cols.unwrap_or(DEFAULT_TERMINAL_SIZE.0),
                record.info.rows.unwrap_or(DEFAULT_TERMINAL_SIZE.1),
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
                    let info = self.links.shared.record.lock().unwrap().info.clone();
                    let _ = reply.send((self.screen().screen().read(lines), info));
                }
            }
            AgentCommand::Inspect { reply } => {
                let title_unknown = self.links.shared.record.lock().unwrap().title.is_none();
                if title_unknown && !self.screen().is_held() && self.screen_mut().hold().await {
                    self.record_title();
                }
                let (agent, title) = {
                    let record = self.links.shared.record.lock().unwrap();
                    (record.info.clone(), record.title.clone())
                };
                let _ = reply.send(Inspection {
                    agent,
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
                    title,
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
            AgentCommand::WatchCreator { prompt, report } => {
                self.watchdog = Some((prompt, report));
                // A wait shown before the watch began counts from now (START-43).
                self.state_changed = true;
            }
            AgentCommand::RecordSession(session) => {
                let changed = {
                    let mut record = self.links.shared.record.lock().unwrap();
                    std::mem::replace(&mut record.info.session, session.clone()) != session
                };
                if changed {
                    self.publish();
                }
            }
            AgentCommand::PrepareRestart {
                run,
                cols,
                rows,
                reply,
            } => self.prepare_restart(run, cols, rows, reply).await,
            AgentCommand::InstallRun {
                run,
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
                self.observed_end = false;
                if let Some((prompt, _)) = &mut self.watchdog {
                    *prompt = None;
                }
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
                    // Offer the new generation before the installed record becomes visible.
                    self.links.tools.send_modify(|tools| tools.accepting = true);
                }
                let record = {
                    let mut record = self.links.shared.record.lock().unwrap();
                    record.installed_run = run;
                    record.info.pid = Some(pid);
                    record.info.process = ProcessState::Running;
                    record.info.exit = None;
                    record.info.clone()
                };
                self.publish_now();
                let _ = reply.send(record);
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
            AgentCommand::Rename { name, reply } => {
                self.links.shared.record.lock().unwrap().info.name = name;
                self.publish();
                let _ = reply.send(self.links.shared.record.lock().unwrap().info.clone());
            }
            // A run that ended takes no prompt: dropping `ready` says so.
            AgentCommand::AwaitPrompt { text, ready } => {
                if !self.ended() {
                    self.start_prompt_bytes =
                        Some(MessageTyping::bytes_for(&text, self.typist.typing()));
                    self.prompt_ready = Some(ready);
                }
            }
            AgentCommand::StartPrompt { run, prompt } => {
                if run == self.run {
                    self.start_prompt_bytes = None;
                    self.prompt_ready = None;
                }
                if let Some(prompt) = prompt {
                    if run != self.run || self.exit.is_some() || !self.terminal.is_open() {
                        self.typist.fail_prompt(prompt, DeliveryFailure::Ended);
                    } else if prompt.most_bytes(self.typist.typing()) > MAX_INPUT_BYTES {
                        self.typist.fail_prompt(prompt, DeliveryFailure::Timeout);
                    } else {
                        // The prompt takes the room held by its reservation.
                        self.typist.deliver_first(prompt);
                    }
                }
                self.type_next();
                self.links.room.notify_waiters();
            }
        }
        true
    }

    /// Takes input for run `run`, or says why not.
    fn take_input(&mut self, input: Input, run: u64) -> Result<(), InputRejection> {
        if run != self.run
            || self.exit.is_some()
            || !self.terminal.is_open()
            || self.links.shared.record.lock().unwrap().stop_pending(run)
        {
            return Err(InputRejection::AgentExited);
        }
        let bytes = input.most_bytes(self.typist.typing());
        if bytes > MAX_INPUT_BYTES {
            return Err(InputRejection::TooLarge(bytes));
        }
        // Input sent after a resize must not reach the CLI before the new size.
        if self.pending_size.is_some() || bytes > self.room() {
            facade_base::service::mark_for_test("input-without-room");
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

    /// Logs and applies a size to the screen, then to the terminal. Answers whether the record's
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
            let info = &mut record.info;
            if (info.cols, info.rows) == (Some(cols), Some(rows)) {
                return false;
            }
            (info.cols, info.rows) = (Some(cols), Some(rows));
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
        let (name, working) = {
            let record = self.links.shared.record.lock().unwrap();
            (
                record.info.name.clone(),
                matches!(
                    record.info.state,
                    ManagedAgentState::Starting | ManagedAgentState::Working
                ),
            )
        };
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
                .admit(request, screen.screen(), exit, self.process, &name);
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
            if record.title.as_deref() == title {
                return;
            }
            record.title = title.map(str::to_owned);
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

    /// The current run ended: the record says so first, input stops, and viewers get the exit once
    /// the run's output is read, or now if the terminal closed.
    fn end_run(&mut self, exit: ProcessExit, stopped: bool, stopped_by: Option<Stopper>) {
        self.publish_at = None;
        self.links
            .tools
            .send_modify(|tools| tools.accepting = false);
        let creator = self.links.shared.record.lock().unwrap().info.creator_ref();
        let by_creator = creator.is_some_and(|creator| {
            stopped_by.as_ref().and_then(Stopper::agent_ref) == Some(creator)
        });
        self.observed_end = !stopped || !by_creator;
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
            let ((mut typing, _answer), deadline) = match press {
                Press::ToolCommand { text, deadline } => {
                    (Typing::text(text, false, Sender::person())?, Some(deadline))
                }
                Press::ToolKey { key, deadline } => (Typing::keys(&[key])?, Some(deadline)),
                Press::Keys(keys) => (Typing::keys(&keys)?, None),
            };
            if let Some(deadline) = deadline {
                typing.start_tools_by(deadline);
            }
            typing.answer = None;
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
            && let Err(error) = crate::blocking_in_place(|| crate::runs::note_automatic_trust(path))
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
                facade_base::service::mark_for_test("submission-untaken");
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

    /// Reads the state into the record and hands changed facts to the task that keeps them.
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
            unix_process::cpu_time(process?).ok().flatten()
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
        let prompt_waiting = self.start_prompt_waiting();
        let mut record = self.links.shared.record.lock().unwrap();
        let record = &mut *record;
        record.observed_end = self.observed_end && self.process == ProcessState::Ended;
        let info = &mut record.info;
        if self.process == ProcessState::Ended {
            info.process = self.process;
            info.exit.clone_from(&self.exit);
        }
        // MSG-48: what clients see stays Idle or Just finished while the reading is Unknown for
        // less than two seconds, as when a CLI clears its screen to exit. Everything above went by
        // the reading itself.
        if let Some((ends, state, detail)) = self.unknown_hold.stays(
            now,
            self.run,
            (info.state, &info.state_detail),
            (record.sent.0, &record.sent.1),
            reading.state,
        ) {
            (reading.state, reading.detail) = (state, detail);
            self.state_at = Some(self.state_at.map_or(ends, |at| at.min(ends)));
        }
        let same = info.state == reading.state
            && info.state_detail == reading.detail
            && info.said == said
            && info.tools_state == reading.tools
            && info.tools_reason == reading.tools_reason;
        if info.state != reading.state && reading.state == ManagedAgentState::Idle {
            if self.state.has_report_evidence() {
                facade_base::perf_mark!("c4.idle.report", self.id, self.run);
            } else {
                facade_base::perf_mark!("c4.idle.screen", self.id, self.run);
            }
        }
        if let Some(words) = super::state::entered_error(info.state, &reading) {
            log("warn", &format!("#{} {words}", self.id));
        }
        (info.state, info.state_detail, info.said) = (reading.state, reading.detail, said);
        (info.tools_state, info.tools_reason) = (reading.tools, reading.tools_reason);
        let trouble = Trouble::observe(info, prompt_waiting);
        let urgent = matches!(
            info.state,
            ManagedAgentState::WaitingForYou | ManagedAgentState::Error
        );
        if trouble != self.trouble {
            self.trouble = trouble;
            self.watchdog_at = trouble.map(|trouble| trouble.deadline(Instant::now()));
            self.prompt_result = None;
            record.incident += 1;
        }
        if self.process == ProcessState::Ended
            && let Some(stop) = &record.stop
            && stop.run == self.run
            && record.info.exit.is_some()
        {
            // DAPI-21: A queued stop keeps this run's final record through a subsequent resume.
            stop.record_exit(&record.info);
        }
        (!same).then_some(urgent)
    }

    /// Whether the start prompt the creator watches is still to be typed (START-43).
    fn start_prompt_waiting(&self) -> bool {
        self.watchdog
            .as_ref()
            .and_then(|(prompt, _)| prompt.as_ref())
            .is_some_and(|prompt| self.deliveries.prompt_still_to_type(prompt))
    }

    fn report_trouble(&mut self) {
        let (Some((prompt, report)), Some(trouble)) = (&self.watchdog, self.trouble) else {
            return;
        };
        if self.watchdog_at.take().is_none() && self.prompt_result.take().is_none() {
            return;
        }
        let (info, incident) = {
            let record = self.links.shared.record.lock().unwrap();
            (record.info.clone(), record.incident)
        };
        if let Some(prompt) = prompt
            && !trouble.keeps_prompt()
        {
            let reason = match trouble {
                Trouble::Waiting(_) => DeliveryFailure::InputInteraction,
                Trouble::Error => DeliveryFailure::Timeout,
            };
            match self
                .deliveries
                .prompt_notice(prompt, &info, incident, reason)
            {
                PromptNotice::Owned => return,
                PromptNotice::InFlight(settled) => {
                    self.prompt_result = Some(settled);
                    return;
                }
                PromptNotice::Report => {}
            }
        }
        report(info, trouble);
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
    use super::super::SLOWEST_DRAW;
    mod claude_exit;
    mod claude_queued_m373;
    mod codex_m307;
    mod codex_w264_a1;
    mod devin_m121;
    mod devin_moved_probe;
    mod dialog;
    mod drafts;
    mod kiro_windows_probe;
    mod m129;
    mod said_hint;
    mod typed_line;
    mod views;

    use std::path::Path;
    use std::time::SystemTime;

    use facade_base::model::message::{DeliveryStatus, TextWritten};
    use facade_base::terminal::{TestCli, test_terminal};
    use facade_kernel::input_box::{Shape, new_symbol};

    use super::*;
    use crate::agent::tests::{claude_trust_frame, plain_claude_frame, record};
    use crate::agent::{MessageTyping, StateStart, ToolsConnection, ToolsStage};
    use crate::messages::tests::{message, messages, post_new};
    use crate::messages::{Messages, Recipient, TakeUp, decide};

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
        let info = record(ProcessState::Running, None, cols, rows);
        let (tools, tools_connections) = watch::channel(ToolsConnections::new(FIRST_RUN, true));
        let links = Links {
            shared: Arc::new(Shared::new(info.clone())),
            room: Arc::new(Notify::new()),
            exit: watch::channel(None).0,
            settled: watch::channel(false).0,
            output: watch::channel(()).0,
            changes: broadcast::channel(16).0,
            tools: Arc::new(tools),
            tools_connections,
        };
        let start = ActorStart {
            info,
            master: Some(master),
            screen: ScreenStart::New(folder.to_owned()),
            untouched_input: false,
            colors: TerminalColors::default(),
            rule: Some(rule.into()),
            captures: false,
            launch_command: None,
            deliveries: messages.delivery_handle(),
            observed_loss: false,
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

    #[tokio::test(start_paused = true)]
    async fn start_42_a_live_initializer_releases_the_prompt_without_a_screen_state() {
        let home = facade_base::test_support::TestFolder::new("prompt-initializer");
        let (messages, _) = messages();
        let (mut actor, _cli) = test_actor(&home, &messages).await;
        actor
            .state
            .restarted(Instant::now(), crate::ToolsGiven::Injected);
        actor.record_state();
        assert!(!actor.start_prompt_ready());
        let mut connection = ToolsConnections::new(actor.run, true);
        connection.initialized = 1;
        actor.links.tools.send_replace(connection);
        assert!(actor.start_prompt_ready());
        connection.accepting = false;
        actor.links.tools.send_replace(connection);
        assert!(!actor.start_prompt_ready());
        connection.accepting = true;
        connection.run += 1;
        actor.links.tools.send_replace(connection);
        assert!(!actor.start_prompt_ready());
    }

    #[tokio::test(start_paused = true)]
    async fn startup_error_publishes_before_its_slow_diagnosis() {
        let home = facade_base::test_support::TestFolder::new("actor-slow-startup-diagnosis");
        let (messages, _) = messages();
        let (mut actor, _cli) = test_actor(&home, &messages).await;
        let started = Instant::now();
        actor.state.restarted(started, crate::ToolsGiven::Injected);
        let (release, diagnostic) = oneshot::channel::<String>();
        actor.startup_diagnostic =
            StartupDiagnostic::Checking(tokio::spawn(async move { diagnostic.await.ok() }));
        actor.record_state();
        assert!(!actor.start_prompt_ready());
        assert_eq!(actor.state_at, Some(started + super::super::START_TIMEOUT));
        let mut changes = actor.links.changes.subscribe();

        tokio::time::advance(super::super::START_TIMEOUT).await;
        actor.publish_state();
        let AgentsUpdate::Updated { agent } = changes
            .try_recv()
            .expect("the startup error is sent at the deadline")
        else {
            panic!("expected the agent update");
        };
        assert_eq!(agent.state, ManagedAgentState::Error);
        assert_eq!(agent.tools_reason, Some(ToolsReason::NotConnected));
        let detail = agent.state_detail.unwrap();
        assert_eq!(
            (detail.reason, detail.text),
            (Some(StateReason::NotReady), None),
            "a CLI that has not finished starting is not ready (START-44)"
        );
        assert!(actor.start_prompt_ready());

        let hint = "The account reached its inotify instance limit";
        release.send(hint.to_owned()).unwrap();
        actor.startup_diagnostic.finish().await;
        actor.publish_state();
        let AgentsUpdate::Updated { agent } = changes
            .try_recv()
            .expect("the completed diagnosis updates the startup error")
        else {
            panic!("expected the agent update");
        };
        assert_eq!(agent.state, ManagedAgentState::Error);
        assert_eq!(
            agent.state_detail.unwrap().text,
            Some(format!(
                "its CLI's activity could not be determined within 30 seconds of startup. {hint}"
            ))
        );
    }

    // Muse 1.4.25 on Windows, 120 columns by 30 rows. The composer and its cursor are
    // from the recording. The clock and the CLI's responses to the new keys are controlled.
    const MUSE_WINDOWS_DRAFT: &str = "📨 Message m35 from command line · no reply address: answer in your terminal\n\
         perf-busy-25-11\ncount from 1 to 300, one number per line, no tools";

    fn muse_windows_output() -> Vec<&'static [u8]> {
        recorded_output(include_bytes!(
            "../../../drivers/tests/cases/muse/agent/muse-1.4.25-win32-delivery.log"
        ))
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

    async fn replay_muse_output(actor: &mut Actor, cli: &mut TestCli, frames: &[&[u8]]) {
        for &frame in frames {
            if frame.len() < 1000 {
                read_output(actor, cli, frame).await;
            } else {
                // A full recorded redraw can fill the Darwin PTY before the actor reads.
                let mut writer = cli.try_clone().unwrap();
                let bytes = frame.to_owned();
                let writing = tokio::task::spawn_blocking(move || writer.write_output(&bytes));
                read_buffered_frames(actor, frame.len()).await;
                writing.await.unwrap().unwrap();
            }
        }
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

    async fn paste_into(actor: &mut Actor, cli: &mut TestCli, text: &str, first: &str) {
        until_offered(actor).await;
        let header = actor
            .pending_delivery
            .as_ref()
            .expect("first character")
            .write
            .clone();
        issue_delivery(actor).await;
        expect_cli_input(cli, &header);
        read_output(actor, cli, first.as_bytes()).await;
        until_offered(actor).await;
        let body = actor
            .pending_delivery
            .as_ref()
            .expect("response to the signal");
        assert!(matches!(body.kind, DeliveryWrite::Body));
        let tail = &text[text.chars().next().unwrap().len_utf8()..];
        let pad = if text.ends_with('\n') { "" } else { " " };
        let expected = format!("\x1b[200~{}{pad}\x1b[201~", tail.replace('\n', "\r"));
        assert_eq!(body.write, expected.as_bytes());
        issue_delivery(actor).await;
        expect_cli_input(cli, expected.as_bytes());
    }

    async fn muse_windows_first_enter(
        home: &Path,
        messages: &Messages,
        frames: &[&[u8]],
        deadline: Instant,
        text: &str,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "muse", 120, 30).await;
        let program = crate::catalog::cli(Some("muse"));
        // Use Muse's Windows console settings on every host playing the recorded output.
        let console = facade_kernel::typing::ConsoleTyping {
            per_char: Duration::from_millis(1),
            records_above_bmp: true,
            line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
            burst_end_key: None,
            key_records: false,
        };
        actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
        // The earlier startup records negotiate terminal modes. Begin with the empty composer.
        replay_muse_output(&mut actor, &mut cli, &frames[6..24]).await;
        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            crate::messages::number(&kept),
            deadline,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        until_offered(&mut actor).await;
        let paste = actor.pending_delivery.as_ref().unwrap();
        assert!(matches!(paste.kind, DeliveryWrite::Paste));
        let bytes = paste.write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &bytes);
        replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
        replay_muse_output(&mut actor, &mut cli, &frames[24..123]).await;
        actor.type_next();
        tokio::time::advance(Duration::from_millis(900)).await;
        actor.type_next();
        let enter = actor.pending_delivery.as_ref().expect("the first Enter");
        assert!(matches!(enter.kind, DeliveryWrite::Submit));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        (actor, cli, settled)
    }

    // Codex 0.174.0 on Windows, 120 columns by 30 rows, typed with no wait before Enter: Codex
    // took Enter as a line break. The working directory in the recording is renamed.
    const CODEX_WINDOWS_DRAFT: &str = "📨 Message m1 from command line\n\
         FW272 smoke: call your exec tool once with exactly this code: \
         text(ALL_TOOLS.map(t => t.name).join('\\n')) Then reply with exactly DONE.";

    /// Types the recorded Codex draft into the recorded empty input and issues its first Enter.
    async fn codex_windows_first_enter(
        home: &Path,
        messages: &Messages,
        frames: &[&[u8]],
        deadline: Instant,
        text: &str,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "codex", 120, 30).await;
        let program = crate::catalog::cli(Some("codex"));
        // Codex's Windows console settings, on every host playing the recorded output, without the
        // key that ends a paste burst, as recorded.
        let console = facade_kernel::typing::ConsoleTyping {
            per_char: Duration::from_millis(3),
            records_above_bmp: true,
            line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
            burst_end_key: None,
            key_records: false,
        };
        actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
        replay_muse_output(&mut actor, &mut cli, &frames[..107]).await;
        // Codex asked for the terminal's device attributes as it started; the answer went first.
        expect_cli_input(&mut cli, b"\x1b[?6c");
        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            crate::messages::number(&kept),
            deadline,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        until_offered(&mut actor).await;
        let paste = actor.pending_delivery.as_ref().unwrap();
        assert!(matches!(paste.kind, DeliveryWrite::Paste));
        let bytes = paste.write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &bytes);
        replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
        replay_muse_output(&mut actor, &mut cli, &frames[107..113]).await;
        for _ in 0..400 {
            actor.type_next();
            if actor.pending_delivery.is_some() {
                break;
            }
            tokio::time::advance(Duration::from_millis(5)).await;
        }
        let enter = actor.pending_delivery.as_ref().expect("the first Enter");
        assert!(matches!(enter.kind, DeliveryWrite::Submit));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        (actor, cli, settled)
    }

    /// MSG-35, MSG-36, MSG-37, MSG-54. Windows Codex 0.174.0 shifted the whole message up
    /// one row and inserted a blank line. Do not retry or report success on that screen.
    #[tokio::test(start_paused = true)]
    async fn codex_on_windows_line_break_is_never_recorded_as_delivered() {
        let (keep_clock, blocked) = hold_clock();
        let home = facade_base::test_support::TestFolder::new("actor-codex-line-break");
        let (messages, _) = messages();
        let frames = recorded_output(include_bytes!(
            "../../../drivers/tests/cases/codex/agent/codex-0.174.0-win32-line-break.log"
        ));
        assert_eq!(frames.len(), 116);
        let deadline = Instant::now() + Duration::from_secs(30);
        let (mut actor, mut cli, settled) =
            codex_windows_first_enter(&home, &messages, &frames, deadline, CODEX_WINDOWS_DRAFT)
                .await;
        replay_muse_output(&mut actor, &mut cli, &frames[113..]).await;
        // The text moved up a row and still shows: the box is not empty (MSG-35).
        tokio::time::advance(Duration::from_secs(6)).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none() && settled.borrow().is_none());
        let mut wrote = Vec::new();
        tokio::time::advance(deadline - Instant::now()).await;
        for _ in 0..50 {
            actor.type_next();
            if let Some(write) = actor.pending_delivery.as_ref() {
                let bytes = write.write.clone();
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, &bytes);
                wrote.extend(bytes);
            }
            if settled.borrow().is_some() {
                break;
            }
            tokio::time::advance(Duration::from_millis(100)).await;
        }
        // The reading does not show the draft as the message's own, so the typist leaves it.
        assert!(wrote.is_empty(), "{wrote:?}");
        assert!(
            matches!(
                settled.borrow().as_ref(),
                Some(Settled::Kept(message))
                    if message.delivery.status == DeliveryStatus::Failure
                        && message.delivery.reason
                            == Some(DeliveryFailure::SubmissionUnconfirmed)
            ),
            "{:?}",
            settled.borrow()
        );
        drop(keep_clock);
        blocked.await.unwrap();
    }

    /// MSG-36, MSG-37. Leave the draft alone and release the next delivery after Enter.
    #[tokio::test(start_paused = true)]
    async fn muse_leaves_both_added_blank_rows_after_an_intervening_edit() {
        // The PTY uses the real clock. Hold Tokio's clock until the test advances it.
        let (keep_clock, blocked) = hold_clock();
        let home = facade_base::test_support::TestFolder::new("actor-muse-blank-row");
        let (messages, _) = messages();
        let frames = muse_windows_output();
        assert_eq!(frames.len(), 299);
        let deadline = Instant::now() + Duration::from_secs(30);
        let (mut actor, mut cli, first) =
            muse_windows_first_enter(&home, &messages, &frames, deadline, MUSE_WINDOWS_DRAFT).await;
        // No fresh output after Enter yet, so the deadline is the only wake.
        assert_eq!(actor.typist_at, Some(deadline));

        let redraw = std::str::from_utf8(frames[123]).unwrap();
        let after = redraw.replace("\x1b[8;3H", "\x1b[8;4H");
        let two_blank_rows = redraw
            .replace("\x1b[10;1H", "\x1b[11;1H")
            .replace("\x1b[9;1H", "\x1b[9;1H  \x1b[10;1H");
        let text_on_row = redraw.replace("\x1b[9;1H", "x\x1b[9;1H");
        for other in [&after, &two_blank_rows, &text_on_row] {
            replay_muse_output(&mut actor, &mut cli, &[other.as_bytes()]).await;
            assert!(actor.pending_delivery.is_none());
        }
        replay_muse_output(&mut actor, &mut cli, &frames[123..153]).await;
        tokio::time::advance(Duration::from_millis(1199)).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        tokio::time::advance(Duration::from_millis(1)).await;
        actor.type_next();
        assert!(
            actor.pending_delivery.is_none(),
            "Enter must not be repeated"
        );

        // A further redraw adds a second blank row and puts the caret at its start.
        let second_break = two_blank_rows.replace("\x1b[8;3H", "\x1b[9;3H");
        replay_muse_output(&mut actor, &mut cli, &[second_break.as_bytes()]).await;
        tokio::time::advance(Duration::from_millis(1200)).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        assert!(first.borrow().is_none());

        tokio::time::advance(deadline - Instant::now()).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none(), "no Backspace goes");
        assert!(matches!(
            first.borrow().as_ref(),
            Some(Settled::Kept(message))
                if message.delivery.status == DeliveryStatus::Failure
                    && message.delivery.enter_written == Some(true)
        ));

        let next = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(5),
        );
        until_offered(&mut actor).await;
        assert!(actor.pending_delivery.is_some() && next.borrow().is_none());
        // The person empties the composer.
        let empty = "\x1b[5;1H\x1b[J❯ \x1b[6;1H─\x1b[119b\x1b[5;3H";
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        issue_delivery(&mut actor).await;
        send_body(&mut actor, &mut cli, "\x1b[5;3Ha").await;
        expect_cli_input(&mut cli, BODY);
        read_output(&mut actor, &mut cli, b"\x1b[5;3Ha message \x1b[5;13H").await;
        // The second message also waits out its Windows transfer estimate.
        let remaining = actor.typist_at.expect("the body is settling") - Instant::now();
        assert!(remaining >= Duration::from_millis(200));
        tokio::time::advance(remaining).await;
        actor.type_next();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        read_output(&mut actor, &mut cli, b"\x1b[5;3H          \x1b[5;3H").await;
        tokio::time::advance(Duration::from_millis(200)).await;
        actor.type_next();
        assert!(was_delivered(&next));
        drop(keep_clock);
        blocked.await.unwrap();
    }

    /// MSG-33: on their recorded Windows screens, Muse Code and Codex get a message that ends in
    /// line breaks and other whitespace as the same keys as the message without them, the space
    /// after its last visible character included. The first Enter goes over the drawn draft, and
    /// Muse Code's emptied composer delivers the message.
    #[tokio::test(start_paused = true)]
    async fn msg_33_a_message_that_ends_in_line_breaks_is_submitted_on_windows() {
        let (keep_clock, blocked) = hold_clock();
        let muse = muse_windows_output();
        let codex = recorded_output(include_bytes!(
            "../../../drivers/tests/cases/codex/agent/codex-0.174.0-win32-line-break.log"
        ));
        for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
            let home = facade_base::test_support::TestFolder::new("actor-muse-final-line-break");
            let (posts, _) = messages();
            let deadline = Instant::now() + Duration::from_secs(30);
            let text = format!("{MUSE_WINDOWS_DRAFT}{ending}");
            let (mut actor, mut cli, settled) =
                muse_windows_first_enter(&home, &posts, &muse, deadline, &text).await;
            replay_muse_output(&mut actor, &mut cli, &muse[123..125]).await;
            let empty = "\x1b[5;1H\x1b[J❯ \x1b[6;1H─\x1b[119b\x1b[5;3H";
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            tokio::time::advance(Duration::from_millis(1782)).await;
            actor.type_next();
            assert!(actor.pending_delivery.is_none(), "{ending:?}");
            assert!(was_delivered(&settled), "{ending:?}");

            let home = facade_base::test_support::TestFolder::new("actor-codex-final-line-break");
            let (posts, _) = messages();
            let deadline = Instant::now() + Duration::from_secs(30);
            let text = format!("{CODEX_WINDOWS_DRAFT}{ending}");
            codex_windows_first_enter(&home, &posts, &codex, deadline, &text).await;
        }
        drop(keep_clock);
        blocked.await.unwrap();
    }

    /// Types `text` into `cli`'s recorded Windows console screens 60 columns wide: `frames` up to
    /// `begins` come before the message and the rest as it is typed. Enter goes.
    async fn enter_goes_after_a_full_last_row(
        cli_name: &str,
        line_break: facade_base::terminal::KeyRecord,
        frames: &[&[u8]],
        begins: usize,
        text: String,
    ) {
        let home = facade_base::test_support::TestFolder::new("actor-full-row");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, cli_name, 60, 40).await;
        actor.typist = Typist::new(
            Some(crate::catalog::cli(Some(cli_name)).unwrap()),
            Some(facade_kernel::typing::ConsoleTyping {
                per_char: Duration::from_millis(3),
                records_above_bmp: true,
                line_break: Some(line_break),
                burst_end_key: None,
                key_records: false,
            }),
            messages.delivery_handle(),
        );
        for bytes in &frames[..begins] {
            replay_terminal_output(&mut actor, bytes);
        }
        let _ = read_queued_input(&mut actor, &mut cli).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, _settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.clone(),
            crate::messages::number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.clone(),
                sender: Sender::person(),
            },
        ));
        until_offered(&mut actor).await;
        let paste = actor.pending_delivery.as_ref().unwrap();
        assert!(matches!(paste.kind, DeliveryWrite::Paste));
        let bytes = paste.write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &bytes);
        replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
        replay_muse_output(&mut actor, &mut cli, &frames[begins..]).await;
        for _ in 0..400 {
            actor.type_next();
            if actor.pending_delivery.is_some() {
                break;
            }
            tokio::time::advance(Duration::from_millis(5)).await;
        }
        let enter = actor.pending_delivery.as_ref().expect("the first Enter");
        assert!(matches!(enter.kind, DeliveryWrite::Submit), "{text:?}");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
    }

    /// MSG-33, MSG-34. On a Windows console in a terminal 60 columns wide, as recorded, a message's
    /// last row and the space after it can fill the input's width: Codex 0.174.0 and Grok Build
    /// then draw the caret on the blank row under it, with no terminal wrap or line feed. Enter
    /// goes, also for a message that ended in a line break, which is typed without it. Grok's
    /// second message fills the row by itself, and Grok leaves its space out.
    #[tokio::test(start_paused = true)]
    async fn msg_34_a_message_that_fills_its_last_row_is_submitted_on_windows() {
        let (keep_clock, blocked) = hold_clock();
        let codex = recorded_output(include_bytes!(
            "../../../drivers/tests/cases/codex/agent/codex-0.174.0-win32-full-row.log"
        ));
        assert_eq!(codex.len(), 432);
        for ending in ["", "\n"] {
            let text = format!(
                "📨 Message m38 from command line\n\
                 width 60 try 1 : reply with one word in the terminal: ok{ending}"
            );
            let shift_enter = facade_base::terminal::KeyRecord::SHIFT_ENTER;
            enter_goes_after_a_full_last_row("codex", shift_enter, &codex, 419, text).await;
        }
        let grok = recorded_output(include_bytes!(
            "../../../drivers/tests/cases/grok/agent/grok-win32-full-row.log"
        ));
        assert_eq!(grok.len(), 104);
        for (frames, begins, number, letters) in [(&grok[..76], 74, 7, 40), (&grok[..], 103, 8, 41)]
        {
            for ending in ["", "\n"] {
                let text = format!(
                    "📨 Message m{number} from command line\nReply OK {}{ending}",
                    "a".repeat(letters)
                );
                let alt_enter = facade_base::terminal::KeyRecord::ALT_ENTER;
                enter_goes_after_a_full_last_row("grok", alt_enter, frames, begins, text).await;
            }
        }
        drop(keep_clock);
        blocked.await.unwrap();
    }

    /// MSG-36. A completed submission gets only one Enter.
    #[tokio::test(start_paused = true)]
    async fn muse_receives_a_single_enter_when_the_composer_empties() {
        let (keep_clock, blocked) = hold_clock();
        let home = facade_base::test_support::TestFolder::new("actor-muse-empty-after-enter");
        let (messages, _) = messages();
        let frames = muse_windows_output();
        let deadline = Instant::now() + Duration::from_secs(30);
        let (mut actor, mut cli, settled) =
            muse_windows_first_enter(&home, &messages, &frames, deadline, MUSE_WINDOWS_DRAFT).await;
        replay_muse_output(&mut actor, &mut cli, &frames[123..125]).await;
        let empty = "\x1b[5;1H\x1b[J❯ \x1b[6;1H─\x1b[119b\x1b[5;3H";
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        tokio::time::advance(Duration::from_millis(1782)).await;
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        tokio::time::advance(Duration::from_millis(200)).await;
        actor.type_next();
        assert!(was_delivered(&settled));
        drop(keep_clock);
        blocked.await.unwrap();
    }

    async fn starting_grok(folder: &Path, messages: &Messages) -> (Actor, TestCli) {
        let (mut actor, cli) = test_actor_sized(folder, messages, "grok", 120, 40).await;
        actor
            .state
            .restarted(Instant::now(), crate::ToolsGiven::Injected);
        actor.untouched_input = true;
        actor.before_input_box = true;
        actor.state_changed = true;
        (actor, cli)
    }

    fn grok_startup_frame(status: &str) -> String {
        synchronized(&format!(
            "\x1b[33;1H\x1b[2K{status}\x1b[35;1H  ╭{}╮\x1b[36;1H  │ ❯ \
             \x1b[36;118H│\x1b[37;1H  ╰{} Grok 4.7 ─╯\x1b[36;7H",
            "─".repeat(114),
            "─".repeat(103),
        ))
    }

    #[tokio::test]
    async fn startup_reads_the_usable_screen_when_verified_tools_arrive() {
        let home = facade_base::test_support::TestFolder::new("grok-ready-screen");
        let (messages, _) = messages();
        let (mut actor, mut cli) = starting_grok(&home, &messages).await;
        let frame = grok_startup_frame("");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        actor.end_turn().await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert_eq!(
            actor.links.shared.record.lock().unwrap().info.state,
            ManagedAgentState::Starting,
        );
        assert!(actor.screen_status_at.is_some());

        actor.links.tools.send_modify(|connections| {
            connections.verified = true;
            connections.listed = 1;
        });
        // START-42, START-46: the tools watch wakes the actor before the screen timer.
        actor.links.tools_connections.changed().await.unwrap();
        actor.state_changed = true;
        actor.end_turn().await;
        assert_eq!(
            actor.links.shared.record.lock().unwrap().info.state,
            ManagedAgentState::Idle,
        );
        assert!(actor.screen_status_at.is_none());
    }

    async fn actor_with_listed_tools(folder: &Path) -> (Actor, TestCli, ToolsConnection) {
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(folder, &messages).await;
        actor
            .state
            .restarted(Instant::now(), crate::ToolsGiven::Injected);
        read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        actor
            .links
            .tools
            .send_modify(|tools| tools.connect(ToolsStage::Listed));
        let relay = ToolsConnection {
            tools: actor.links.tools.clone(),
            run: actor.run,
            stage: ToolsStage::Listed,
        };
        actor.publish_state();
        assert_eq!(
            actor.links.shared.record.lock().unwrap().info.tools_state,
            ToolsState::Available
        );
        (actor, cli, relay)
    }

    /// START-46: The relay can close before the keeper reports the exit from a stop.
    #[tokio::test]
    async fn start_46_a_stopping_run_keeps_its_tools_until_ended() {
        use facade_base::model::agent::HowEnded;

        let home = facade_base::test_support::TestFolder::new("stopping-run-tools");
        let (mut actor, _cli, relay) = actor_with_listed_tools(&home).await;
        let before = actor.links.shared.record.lock().unwrap().info.state;
        assert_ne!(before, ManagedAgentState::Error);
        let mut changes = actor.links.changes.subscribe();
        let (reply, released) = oneshot::channel();
        assert!(
            actor
                .take_command(AgentCommand::LetGoBeforeStop { reply })
                .await
        );
        released.await.unwrap();

        drop(relay);
        actor.publish_state();
        {
            let record = actor.links.shared.record.lock().unwrap();
            assert_eq!(record.info.state, before);
            assert_eq!(record.info.tools_state, ToolsState::Available);
            assert_eq!(record.info.tools_reason, None);
        }
        assert!(matches!(
            changes.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));

        assert!(
            actor
                .take_command(AgentCommand::ProcessExited {
                    run: actor.run,
                    exit: ProcessExit {
                        code: Some(0),
                        signal: None,
                        reason: None,
                        at: "2026-11-10T00:00:00.000Z".into(),
                    },
                    stopped: true,
                    stopped_by: None,
                })
                .await
        );
        let AgentsUpdate::Updated { agent } =
            changes.try_recv().expect("the stopped agent is published")
        else {
            panic!("expected the agent update");
        };
        assert_eq!(agent.state, ManagedAgentState::Ended);
        assert_eq!(
            agent.state_detail.and_then(|detail| detail.how),
            Some(HowEnded::Stopped)
        );
        assert_eq!(agent.tools_reason, Some(ToolsReason::Ended));
    }

    /// START-46: Losing a verified relay while the CLI runs keeps the agent as it was for two
    /// seconds, long enough for a CLI that exits by itself to end, then reports Error.
    #[tokio::test(start_paused = true)]
    async fn start_46_a_disconnect_without_a_stop_reports_error_after_two_seconds() {
        // The clock moves only when the test advances it.
        let (keep_clock, blocked) = hold_clock();
        let home = facade_base::test_support::TestFolder::new("live-run-tools-lost");
        let (mut actor, _cli, relay) = actor_with_listed_tools(&home).await;
        let before = actor.links.shared.record.lock().unwrap().info.state;
        let mut changes = actor.links.changes.subscribe();
        let closed = Instant::now();
        drop(relay);
        actor.publish_state();
        {
            let record = actor.links.shared.record.lock().unwrap();
            assert_eq!(
                (record.info.state, record.info.tools_state),
                (before, ToolsState::Available)
            );
        }
        assert_eq!(actor.state_at, Some(closed + super::super::STATE_HOLD));
        assert!(matches!(
            changes.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));

        tokio::time::advance(super::super::STATE_HOLD).await;
        actor.publish_state();
        let AgentsUpdate::Updated { agent } = changes.try_recv().expect("the error is published")
        else {
            panic!("expected the agent update");
        };
        assert_eq!(agent.state, ManagedAgentState::Error);
        assert_eq!(agent.tools_state, ToolsState::Unavailable);
        assert_eq!(agent.tools_reason, Some(ToolsReason::Disconnected));
        drop(keep_clock);
        blocked.await.unwrap();
    }

    #[tokio::test]
    async fn startup_leaves_the_screen_timer_armed_until_grok_input_is_usable() {
        let home = facade_base::test_support::TestFolder::new("grok-preparing-screen");
        let (messages, _) = messages();
        let (mut actor, mut cli) = starting_grok(&home, &messages).await;
        actor.links.tools.send_modify(|connections| {
            connections.verified = true;
            connections.listed = 1;
        });
        let frame = grok_startup_frame("   ⠋ Starting session… 0.1s");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        actor.end_turn().await;
        // START-44: a visible composer with the startup indicator is still preparing.
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert_eq!(
            actor.links.shared.record.lock().unwrap().info.state,
            ManagedAgentState::Starting,
        );
        assert!(actor.screen_status_at.is_some());

        let frame = grok_startup_frame("");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        actor.end_turn().await;
        assert_eq!(
            actor.links.shared.record.lock().unwrap().info.state,
            ManagedAgentState::Idle,
        );
        assert!(actor.screen_status_at.is_none());
    }

    /// Grok Build 2.0.6 at 120x40, as recorded: its rounded box with a side at each end of the
    /// prompt row and the terminal's own cursor where the input ends. A submission settles once a
    /// complete frame shows the box empty again, not on the working row drawn over the draft.
    async fn grok_after_enter(
        home: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, String) {
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(home, &messages, "grok", 120, 40).await;
        let rule = "─".repeat(114);
        let lower = format!("  ╰{} Grok 4.7 ─╯", "─".repeat(103));
        let row = |text: &str| {
            format!(
                "\x1b[36;1H\x1b[2K  │ ❯ {text}\x1b[36;118H│\x1b[36;{}H",
                7 + text.len()
            )
        };
        let empty = format!(
            "\x1b[35;1H  ╭{rule}╮{}\x1b[37;1H{lower}\x1b[39;1H  Shift+Tab:mode  │  \
             Ctrl+x:shortcuts{}",
            row(""),
            row("")
        );
        read_output(&mut actor, &mut cli, synchronized(&empty).as_bytes()).await;
        let read = actor.read_screen_input();
        assert_eq!(read.info.state, InputState::Usable, "{read:?}");
        assert_eq!(actor.screen().screen().cursor(), (6, 35));

        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        actor.type_next();
        issue_delivery(&mut actor).await;
        send_body(&mut actor, &mut cli, &synchronized(&row("a"))).await;
        expect_cli_input(&mut cli, BODY);
        let draft = synchronized(&row("a message"));
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;

        tokio::time::pause();
        tokio::time::advance(Duration::from_millis(201)).await;
        tokio::time::resume();
        actor.type_next();
        assert!(matches!(
            actor.pending_delivery.as_ref().map(|offer| offer.kind),
            Some(DeliveryWrite::Submit)
        ));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");

        let working = "\x1b[33;1H   ⠋ Waiting for response… 0.0s\x1b[33;111H0.0s [stop]\x1b[36;16H";
        read_output(&mut actor, &mut cli, synchronized(working).as_bytes()).await;
        assert!(
            settled.borrow().is_none(),
            "the box still shows the message"
        );

        (actor, cli, settled, row(""))
    }

    #[tokio::test]
    async fn grok_delivery_confirms_the_empty_box_after_a_complete_frame() {
        let home = facade_base::test_support::TestFolder::new("grok-box-input-receipt");
        let (mut actor, mut cli, settled, empty) = grok_after_enter(&home).await;
        let first = format!("\x1b[?2026h{empty}");
        read_output(&mut actor, &mut cli, first.as_bytes()).await;
        assert!(
            settled.borrow().is_none(),
            "the empty box's frame is still open"
        );
        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        advance_delivery(&mut actor, 200).await;
        assert!(
            was_delivered(&settled),
            "the completed frame shows the box empty"
        );
    }

    #[tokio::test]
    async fn opencode_shell_mode_holds_delivery_until_chat_returns() {
        let home = facade_base::test_support::TestFolder::new("opencode-shell-interaction");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "opencode").await;
        let frame = |text, footer, column| {
            synchronized(&format!(
                "\x1b[?2004h\x1b[2J\x1b[16;1H┃\r\n┃  {text}\r\n┃\r\n┃  {footer}\r\n╹▀▀▀▀▀▀\x1b[17;{column}H"
            ))
        };
        let shell = frame("Run a command… \"example\"", "Shell", 4);
        read_output(&mut actor, &mut cli, shell.as_bytes()).await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        let written = actor.terminal.written();
        let draft = frame("Draft only", "Shell", 14);
        for shell in [shell, draft] {
            read_output(&mut actor, &mut cli, shell.as_bytes()).await;
            actor.read_screen_status();
            assert_eq!(
                actor.state.read(Instant::now(), Viewing::Unwatched).state,
                ManagedAgentState::WaitingForYou
            );
            actor.type_next();
            assert!(actor.pending_delivery.is_none());
            assert_eq!(actor.terminal.queued(), 0);
            assert_eq!(actor.terminal.written(), written);
            assert!(settled.borrow().is_none());
        }

        let chat = frame("Ask anything… \"example\"", "Build · OpenCode", 4);
        read_output(&mut actor, &mut cli, chat.as_bytes()).await;
        actor.read_screen_status();
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        actor.type_next();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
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
        queue_test_delivery(&mut actor, crate::messages::number(&kept), timeout);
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

    async fn actor_with_cli(folder: &Path, deliveries: DeliveryHandle) -> (Actor, TestCli) {
        let (master, cli) = test_terminal(80, 24).unwrap();
        let info = record(ProcessState::Running, None, 80, 24);
        let (tools, tools_connections) = watch::channel(ToolsConnections::new(FIRST_RUN, true));
        let links = Links {
            shared: Arc::new(Shared::new(info.clone())),
            room: Arc::new(Notify::new()),
            exit: watch::channel(None).0,
            settled: watch::channel(false).0,
            output: watch::channel(()).0,
            changes: broadcast::channel(16).0,
            tools: Arc::new(tools),
            tools_connections,
        };
        let start = ActorStart {
            info,
            master: Some(master),
            screen: ScreenStart::New(folder.to_owned()),
            untouched_input: false,
            colors: TerminalColors::default(),
            rule: Some("claude".into()),
            captures: false,
            launch_command: None,
            deliveries,
            observed_loss: false,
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
            master,
            pid: 4242,
            birth: None,
            started: Instant::now(),
            start_slot: None,
            captures: false,
            launch_command: None,
            tools: crate::ToolsGiven::NotInjected,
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
            crate::messages::number(&kept),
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

    #[tokio::test]
    async fn copilot_submits_from_an_empty_editor_while_working() {
        let home = facade_base::test_support::TestFolder::new("actor-copilot-working-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "copilot").await;
        actor.links.shared.record.lock().unwrap().info.state = ManagedAgentState::Working;

        let border = "─".repeat(80);
        let frame = |draft: &str| {
            synchronized(&format!(
                "\x1b[?25h\x1b[2J\x1b[21;1H{border}\x1b[22;1H❯ {draft}\x1b[23;1H{border}\x1b[24;1H ○ Working · 161 B ctrl+c interrupt\x1b[22;{}H",
                3 + draft.len(),
            ))
        };
        read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(15),
        );
        let person = frame("my draft");
        write_person_bytes(&mut actor, &mut cli, b"my draft").await;
        read_output(&mut actor, &mut cli, person.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");

        let menu = synchronized(
            "\x1b[2J\x1b[?25l\x1b[20;1H│ Do you trust the files in this folder? │\r\n│ ❯ 1. Yes │\r\nEnter to select · Esc to cancel",
        );
        read_output(&mut actor, &mut cli, menu.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");

        let empty = frame("");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        // MSG-29. A question does not clear the person's text: the keys still hold it.
        assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
        actor.type_next();
        assert!(actor.pending_delivery.is_none());
        write_person_bytes(&mut actor, &mut cli, &[0x7f; 8]).await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        after_quiet(&mut actor).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        issue_delivery(&mut actor).await;
        send_body(&mut actor, &mut cli, &frame("a")).await;
        expect_cli_input(&mut cli, BODY);
        read_output(&mut actor, &mut cli, frame("a message ").as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        assert!(
            settled.borrow().is_none(),
            "a terminal write is not a receipt"
        );

        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        actor.type_next();
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
    }

    #[tokio::test]
    async fn devin_confirms_an_enter_while_the_working_hint_is_visible() {
        let home = facade_base::test_support::TestFolder::new("actor-devin-working-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
        actor.links.shared.record.lock().unwrap().info.state = ManagedAgentState::Working;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(15),
        );
        let border = "─".repeat(80);
        let frame = |input: &str, cursor: usize| {
            synchronized(&format!(
                "\x1b[?25h\x1b[?2004h\x1b[2J\x1b[20;1H  Thinking (esc twice to interrupt)\x1b[21;1H{border}\x1b[22;1H❭ {input}\x1b[23;1H{border}\x1b[22;{cursor}H",
            ))
        };
        read_output(&mut actor, &mut cli, frame("", 3).as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        actor.type_next();
        issue_delivery(&mut actor).await;
        send_body(&mut actor, &mut cli, &frame("a", 4)).await;
        expect_cli_input(&mut cli, BODY);

        read_output(&mut actor, &mut cli, frame("a message ", 13).as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        assert!(settled.borrow().is_none());
        let hint = frame("\x1b[38;2;107;107;107mGuide Devin while it works\x1b[0m", 3);
        read_output(&mut actor, &mut cli, hint.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        actor.type_next();
        advance_delivery(&mut actor, 200).await;
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
    }

    #[tokio::test]
    async fn msg_30_wrapped_controls_hold_even_the_first_byte() {
        for (rule, label, width) in [
            ("pi", "pi-1.4.0-24cols/question-empty", 24),
            ("copilot", "copilot-1.0.121-macos-40/folder-trust", 40),
        ] {
            let data =
                std::fs::read(format!("../drivers/tests/cases/{rule}/input/{rule}.json")).unwrap();
            let cases: Vec<serde_json::Value> = serde_json::from_slice(&data).unwrap();
            let case = cases.iter().find(|c| c["label"] == label).unwrap();
            let rows = case["rows"].as_array().unwrap();
            let mut frame = String::from("\x1b[?25l");
            for (i, row) in rows.iter().enumerate() {
                frame.push_str(&format!(
                    "\x1b[{};1H{}",
                    i + 1,
                    row["cells"].as_str().unwrap()
                ));
            }
            let home = facade_base::test_support::TestFolder::new("wrapped-controls");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                test_actor_sized(&home, &messages, rule, width, rows.len() as u16).await;
            read_output(&mut actor, &mut cli, synchronized(&frame).as_bytes()).await;
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction,
                "{label}"
            );
            let _result = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(15),
            );
            advance_delivery(&mut actor, 3200).await;
            assert_eq!(pending_delivery_bytes(&actor), 0, "{label}");
            assert_eq!(actor.terminal.written(), 0, "{label}");
        }
    }

    /// MSG-29, MSG-39. An Enter that answers a menu does not submit the person's draft. A message
    /// that comes after it probes once, as no box was stored, is taken back beside the draft and
    /// waits.
    #[tokio::test]
    async fn msg_39_answering_a_menu_leaves_a_persons_draft_to_them() {
        for source in [DraftInput::Raw, DraftInput::Typed] {
            let home = facade_base::test_support::TestFolder::new("answer-over-draft");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"abc").await;
            let frame = plain_claude_frame("abc", "");
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
            advance_delivery(&mut actor, 500).await;
            match source {
                DraftInput::Raw => person_enter(&mut actor, &mut cli).await,
                DraftInput::Typed => {
                    write_composer_keys(&mut actor, &mut cli, source, &["Enter"], b"\r").await
                }
            }
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            let _result = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(15),
            );
            after_quiet(&mut actor).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, HEADER);
            draw_input(&mut actor, "abca");
            advance_delivery(&mut actor, 200).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\x7f");
            draw_input(&mut actor, "abc");
            advance_delivery(&mut actor, 5200).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
            assert_eq!(pending_delivery_bytes(&actor), 0);
        }
    }

    #[tokio::test]
    async fn msg_33_two_ignored_enters_wait_for_a_redraw_or_the_slowest_draw() {
        let home = facade_base::test_support::TestFolder::new("double-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        write_person_bytes(&mut actor, &mut cli, b"mine").await;
        person_enter(&mut actor, &mut cli).await;
        advance_delivery(&mut actor, 200).await;
        person_enter(&mut actor, &mut cli).await;
        let _result = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(60),
        );
        advance_delivery(&mut actor, 2400).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        advance_delivery(&mut actor, 200).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
    }

    #[tokio::test]
    async fn msg_33_a_swallowed_enter_cannot_expose_a_folded_command_to_delivery() {
        let home = facade_base::test_support::TestFolder::new("command-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        let paste = format!("\x1b[200~!echo {}\x1b[201~", "test ".repeat(250));
        write_person_bytes(&mut actor, &mut cli, paste.as_bytes()).await;
        person_enter(&mut actor, &mut cli).await;
        draw_input(&mut actor, "[fold]");
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = queue_a_message(&mut actor, &messages, deadline);
        // MSG-33. Two seconds after Enter the symbol checks the line, finds the fold and is taken
        // back.
        after_quiet(&mut actor).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
        draw_input(&mut actor, "[fold]a");
        // Where the symbol landed counts once its rows were still for 200 ms (MSG-33).
        until_offered(&mut actor).await;
        assert_eq!(pending_delivery_bytes(&actor), 1);
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\x7f");
        draw_input(&mut actor, "[fold]");
        actor.type_next();
        // MSG-29. The fold holds the message: the symbol is not written again.
        type_after(&mut actor, Duration::from_secs(30)).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        reach_receipt_deadline(&mut actor, deadline).await;
        assert_eq!(actor.terminal.queued(), 0);
        let receipt = result.borrow();
        let Some(Settled::Withdrawn(msg)) = receipt.as_ref() else {
            panic!("expected an input_draft receipt")
        };
        assert_eq!(msg.delivery.reason, Some(DeliveryFailure::InputDraft));
        assert_eq!(msg.delivery.text_written, TextWritten::None);
    }

    #[tokio::test]
    async fn msg_33_a_persons_enter_needs_a_later_input_frame_or_the_slowest_draw() {
        for source in [DraftInput::Raw, DraftInput::Typed] {
            for redraw in [true, false] {
                let home = facade_base::test_support::TestFolder::new("post-enter");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                draw_input(&mut actor, "");
                write_person_bytes(&mut actor, &mut cli, b"mine").await;
                match source {
                    DraftInput::Raw => person_enter(&mut actor, &mut cli).await,
                    DraftInput::Typed => {
                        write_composer_keys(&mut actor, &mut cli, source, &["Enter"], b"\r").await
                    }
                }
                let _result = queue_a_message(
                    &mut actor,
                    &messages,
                    Instant::now() + Duration::from_secs(60),
                );
                advance_delivery(&mut actor, 2400).await;
                assert_eq!(
                    pending_delivery_bytes(&actor),
                    0,
                    "the input has not been drawn"
                );
                if redraw {
                    read_output(
                        &mut actor,
                        &mut cli,
                        plain_claude_frame("mine", "").as_bytes(),
                    )
                    .await;
                }
                advance_delivery(&mut actor, 200).await;
                advance_delivery(&mut actor, 1).await;
                assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
            }
        }
    }

    #[tokio::test]
    async fn msg_30_late_idle_releases_the_first_key_after_an_ordinary_frame() {
        for keys in [&b"k"[..], b"\x1b[200~run it again, please\x1b[201~"] {
            let home = facade_base::test_support::TestFolder::new("late-idle");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            draw_input(&mut actor, "");
            read_output(&mut actor, &mut cli, PERMISSION).await;
            read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"1").await;
            draw_input(&mut actor, "");
            assert!(actor.answering(actor.complete_input_state()));
            advance_delivery(&mut actor, 60).await;
            read_output(&mut actor, &mut cli, IDLE.as_bytes()).await;
            assert!(!actor.answering(actor.complete_input_state()));
            advance_delivery(&mut actor, 900).await;
            write_person_bytes(&mut actor, &mut cli, keys).await;
            assert!(actor.person.text.has_text());
        }
    }

    #[tokio::test]
    async fn msg_33_after_a_dialog_answer_or_empty_enter_the_symbol_checks_the_line() {
        for menu in [true, false] {
            let home = facade_base::test_support::TestFolder::new("answer-guard");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            draw_input(&mut actor, "");
            if menu {
                read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
                write_person_bytes(&mut actor, &mut cli, b"1").await;
            } else {
                person_enter(&mut actor, &mut cli).await;
            }
            draw_input(&mut actor, "mine");
            let deadline = Instant::now() + Duration::from_secs(60);
            let receipt = queue_a_message(&mut actor, &messages, deadline);
            after_quiet(&mut actor).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, HEADER);
            draw_input(&mut actor, "minea");
            advance_delivery(&mut actor, 200).await;
            assert_eq!(pending_delivery_bytes(&actor), 1);
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\x7f");
            draw_input(&mut actor, "mine");
            advance_delivery(&mut actor, 200).await;
            assert!(receipt.borrow().is_none());
            // MSG-29. The text the symbol found holds the message to its deadline.
            type_after(&mut actor, Duration::from_secs(30)).await;
            assert_eq!(pending_delivery_bytes(&actor), 0);
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_eq!(actor.terminal.queued(), 0);
            assert!(matches!(
                receipt.borrow().as_ref(),
                Some(Settled::Withdrawn(message))
                    if message.delivery.reason == Some(DeliveryFailure::InputDraft)
            ));
        }
    }

    #[tokio::test]
    async fn msg_29_every_menu_answer_is_the_persons_last_key_but_a_report_is_not() {
        for source in [DraftInput::Raw, DraftInput::Typed] {
            for native in [false, true] {
                let home = facade_base::test_support::TestFolder::new("answer-keys");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                draw_input(&mut actor, "");
                write_person_bytes(&mut actor, &mut cli, b"mine").await;
                read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
                if native {
                    read_output(&mut actor, &mut cli, BLOCKED).await;
                    assert!(actor.state.native_wait().is_some());
                }
                let end = |actor: &Actor| actor.person.last_key().unwrap();
                let before = end(&actor);
                advance_delivery(&mut actor, 500).await;
                write_person_bytes(&mut actor, &mut cli, b"\x1b[I").await;
                assert_eq!(end(&actor), before);
                for (key, bytes) in [
                    ("Up", &b"\x1b[A"[..]),
                    ("Down", b"\x1b[B"),
                    ("Left", b"\x1b[D"),
                    ("Right", b"\x1b[C"),
                    ("Tab", b"\t"),
                    ("1", b"1"),
                    ("Enter", b"\r"),
                    ("Esc", b"\x1b"),
                ] {
                    let before = end(&actor);
                    advance_delivery(&mut actor, 500).await;
                    if matches!(source, DraftInput::Raw) && key == "Enter" {
                        person_enter(&mut actor, &mut cli).await;
                    } else {
                        write_composer_keys(&mut actor, &mut cli, source, &[key], bytes).await;
                    }
                    advance_delivery(&mut actor, 400).await;
                    assert!(
                        end(&actor) >= before + Duration::from_millis(450),
                        "{key}, native={native}"
                    );
                    assert_eq!(actor.person.text.line(), Some("mine"));
                }
            }
        }
    }

    #[tokio::test]
    async fn msg_39_a_fold_left_after_escape_takes_the_symbol_back() {
        for prefix in ["!echo ", "/ask ", "$ ", "/model", "words "] {
            for empty in [false, true] {
                let home = facade_base::test_support::TestFolder::new("command-fold");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                draw_input(&mut actor, "");
                if prefix == "/model" {
                    write_person_bytes(&mut actor, &mut cli, prefix.as_bytes()).await;
                } else {
                    let paste = format!("\x1b[200~{prefix}{}\x1b[201~", "test ".repeat(250));
                    write_person_bytes(&mut actor, &mut cli, paste.as_bytes()).await;
                }
                let key = match (prefix, empty) {
                    ("/model", _) => b"\x15",
                    (_, true) => b"\x7f",
                    (_, false) => b"\x1b",
                };
                write_person_bytes(&mut actor, &mut cli, key).await;
                if prefix == "/model" && !empty {
                    write_person_bytes(&mut actor, &mut cli, b"a different line").await;
                }
                advance_delivery(&mut actor, 400).await;
                let old = if empty {
                    ""
                } else if prefix == "/model" {
                    "a different line"
                } else {
                    "[fold 1250]"
                };
                draw_input(&mut actor, old);
                let deadline = Instant::now() + Duration::from_secs(60);
                let result = queue_a_message(&mut actor, &messages, deadline);
                let case = format!("{prefix}, empty={empty}");
                let input_draft = |result: &watch::Receiver<Option<Settled>>| {
                    matches!(
                        result.borrow().as_ref(),
                        Some(Settled::Withdrawn(message))
                            if message.delivery.reason == Some(DeliveryFailure::InputDraft)
                                && message.delivery.text_written == TextWritten::None
                    )
                };
                // MSG-33. With no box stored, the symbol probes the line once the screen is quiet,
                // and any text beside it takes it back.
                after_quiet(&mut actor).await;
                assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{case}");
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, HEADER);
                draw_input(&mut actor, &format!("{old}a"));
                // Where the symbol landed counts once its rows were still for 200 ms (MSG-33).
                until_offered(&mut actor).await;
                if empty {
                    assert_eq!(pending_delivery_bytes(&actor), BODY.len(), "{case}");
                    continue;
                }
                assert_eq!(pending_delivery_bytes(&actor), 1, "{case}");
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, b"\x7f");
                draw_input(&mut actor, old);
                // The symbol is taken back once its row was still for 200 ms (MSG-33).
                advance_delivery(&mut actor, 250).await;
                assert!(result.borrow().is_none(), "{case}: the message waits");
                reach_receipt_deadline(&mut actor, deadline).await;
                assert!(input_draft(&result), "{case}");
            }
        }
    }

    #[tokio::test]
    async fn msg_33_a_consumed_enter_retracts_and_holds_the_message_to_its_deadline() {
        for old in ["fix", "/model", "ask @src"] {
            let home = facade_base::test_support::TestFolder::new("consumed-enter");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            draw_input(&mut actor, "");
            write_person_bytes(&mut actor, &mut cli, old.as_bytes()).await;
            draw_input(&mut actor, old);
            person_enter(&mut actor, &mut cli).await;
            draw_input(&mut actor, old);
            let deadline = Instant::now() + Duration::from_secs(60);
            let result = queue_a_message(&mut actor, &messages, deadline);
            // MSG-33. No box was stored: the symbol checks the line once the person's last key
            // is old and the input still.
            after_quiet(&mut actor).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, HEADER);
            let seen = plain_claude_frame(&format!("{old}a"), "");
            read_output(&mut actor, &mut cli, seen.as_bytes()).await;
            advance_delivery(&mut actor, 200).await;
            assert_eq!(pending_delivery_bytes(&actor), 1);
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\x7f");
            read_output(&mut actor, &mut cli, plain_claude_frame(old, "").as_bytes()).await;
            advance_delivery(&mut actor, 200).await;
            assert!(result.borrow().is_none());
            // MSG-29. The text it found holds the message, which never joins it.
            let written = actor.terminal.written();
            type_after(&mut actor, Duration::from_secs(30)).await;
            assert_eq!(pending_delivery_bytes(&actor), 0, "{old}");
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_eq!(actor.terminal.written(), written, "{old}");
            assert_eq!(actor.terminal.queued(), 0, "{old}");
            assert!(
                matches!(
                    result.borrow().as_ref(),
                    Some(Settled::Withdrawn(message))
                        if message.delivery.reason == Some(DeliveryFailure::InputDraft)
                ),
                "{old}"
            );
        }
    }

    #[tokio::test]
    async fn msg_39_a_dismissed_command_menu_lets_the_symbol_check_the_line() {
        for dismiss in [b"\x1b", b"\x15", b"\x03"] {
            let home = facade_base::test_support::TestFolder::new("command-exit");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            draw_input(&mut actor, "");
            write_person_bytes(&mut actor, &mut cli, b"/").await;
            read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, dismiss).await;
            advance_delivery(&mut actor, 400).await;
            read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            let _result = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(50),
            );
            // MSG-33. The keys do not tell whether the command is gone. The symbol checks the
            // line once the person's last key is old and the input still.
            after_quiet(&mut actor).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{dismiss:?}");
        }
    }

    #[tokio::test]
    async fn msg_29_a_persons_wrapped_words_hold_the_first_message_byte() {
        for paste in [false, true] {
            let home = facade_base::test_support::TestFolder::new("wrapped-human");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            store_box(&mut actor);
            let empty = plain_claude_frame("", "");
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            let text = "word ".repeat(22) + "done";
            let bytes = if paste {
                format!("\x1b[200~{text}\x1b[201~")
            } else {
                text.clone()
            };
            write_person_bytes(&mut actor, &mut cli, bytes.as_bytes()).await;
            let frame = plain_claude_frame(&text, "") + "\x1b[3;37H";
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            let rows = shown(&actor);
            assert!(
                rows.lines()
                    .skip(1)
                    .take(2)
                    .collect::<String>()
                    .ends_with(&text)
            );
            let _result = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(15),
            );
            for ms in [2600, 2600] {
                advance_delivery(&mut actor, ms).await;
                assert_eq!(pending_delivery_bytes(&actor), 0, "paste={paste}");
            }
            assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
            write_person_bytes(&mut actor, &mut cli, b"\x15").await;
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            advance_delivery(&mut actor, 2600).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
        }
    }

    #[tokio::test]
    async fn msg_54_no_screen_and_an_open_update_report_an_unknown_input() {
        for frame in ["\x1b[>4;2m", "\x1b[?2026hpartial"] {
            let home = facade_base::test_support::TestFolder::new("input-unknown");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            actor.undrawn = Some("the CLI has not produced any output");
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            let deadline = Instant::now() + Duration::from_secs(1);
            let settled = queue_a_message(&mut actor, &messages, deadline);
            reach_receipt_deadline(&mut actor, deadline).await;
            assert!(
                matches!(
                    settled.borrow().as_ref(),
                    Some(Settled::Withdrawn(message))
                        if message.delivery.reason == Some(DeliveryFailure::InputUnknown)
                ),
                "{:?}",
                settled.borrow()
            );
        }
    }

    #[tokio::test]
    async fn start_13_focus_reports_do_not_cancel_authorized_trust() {
        let recording: serde_json::Value = serde_json::from_str(include_str!(
            "../../../drivers/tests/cases/copilot/dialogs/copilot-1.0.125-trust-129x16.json"
        ))
        .unwrap();
        let full = recording["output"].as_str().unwrap().as_bytes();
        let mut results = vec![];
        for report in [b"".as_slice(), b"\x1b[I", b"x"] {
            let home = facade_base::test_support::TestFolder::new("scope-trust");
            let (msgs, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &msgs, "copilot", 129, 16).await;
            actor.ready_at =
                actor
                    .readiness
                    .begin(Instant::now(), crate::ToolsGiven::Injected, true);
            let event = actor.terminal.replay_read(full);
            actor.take_terminal(event);
            read_queued_input(&mut actor, &mut cli).await;
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
            if !report.is_empty() {
                actor
                    .take_input(Input::Raw(report.to_vec()), actor.run)
                    .unwrap();
                let got = read_queued_input(&mut actor, &mut cli).await;
                assert_eq!(got, report);
            }
            tokio::time::pause();
            tokio::time::advance(Duration::from_millis(1050)).await;
            tokio::time::resume();
            actor.step_start();
            actor.type_next();
            let out = read_queued_input(&mut actor, &mut cli).await;
            results.push(out);
        }
        assert_eq!(results, vec![vec![13u8], vec![13u8], vec![]]);
    }

    #[tokio::test]
    async fn start_13_terminal_setup_and_half_frames_have_unknown_input() {
        let home = facade_base::test_support::TestFolder::new("startup-setup");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        actor.undrawn = Some("the CLI has not produced any output");
        for partial in [b"\x1b[>4;2m".as_slice(), b"\x1b[?2026hstill drawing"] {
            read_output(&mut actor, &mut cli, partial).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Unknown);
        }
        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        read_output(&mut actor, &mut cli, b"\x1b[?2026h").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Unknown);
    }

    #[tokio::test]
    async fn copilot_restores_the_composer_cursor_after_closing_its_first_frame() {
        let home = facade_base::test_support::TestFolder::new("actor-copilot-restored-cursor");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "copilot").await;
        actor.untouched_input = true;
        actor.before_input_box = true;
        let _settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(15),
        );
        let trust = synchronized(
            "\x1b[?25l\x1b[20;1H│ Do you trust the files in this folder? │\r\n│ ❯ 1. Yes │\r\nEnter to select · Esc to cancel",
        );
        read_output(&mut actor, &mut cli, trust.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        assert!(actor.input_gate.blocks_delivery());

        let border = "─".repeat(80);
        let composer = synchronized(&format!(
            "\x1b[2J\x1b[21;1H{border}\x1b[22;1H❯ \x1b[23;1H{border}\x1b[24;1H Interactive · Allow All"
        ));
        read_output(&mut actor, &mut cli, composer.as_bytes()).await;
        assert!(
            !actor.input_gate.blocks_delivery(),
            "MSG-30: the question is gone"
        );
        read_output(&mut actor, &mut cli, b"\x1b[22;3H\x1b[?25").await;
        assert!(
            !actor.delivery_can_issue(),
            "MSG-39: the reveal is incomplete"
        );
        read_output(&mut actor, &mut cli, b"h").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert!(!actor.input_gate.blocks_delivery());
    }

    #[tokio::test]
    async fn copilot_confirms_delivery_when_the_cursor_stays_hidden_after_enter() {
        let home =
            facade_base::test_support::TestFolder::new("actor-copilot-hidden-cursor-receipt");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "copilot").await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(15),
        );
        let border = "─".repeat(80);
        let composer = format!(
            "\x1b[?25l\x1b[?2004h\x1b[21;1H{border}\x1b[22;1H❯ \
            \x1b[23;1H{border}\x1b[24;1H Interactive · Allow All\x1b[22;3H"
        );
        read_output(&mut actor, &mut cli, composer.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        actor.type_next();
        issue_delivery(&mut actor).await;
        send_body(&mut actor, &mut cli, "\x1b[22;3Ha\x1b[22;3H").await;
        expect_cli_input(&mut cli, BODY);

        read_output(&mut actor, &mut cli, b"a message \x1b[22;3H").await;
        write_automatic_submission(&mut actor, &mut cli).await;
        let empty = synchronized("\x1b[22;3H\x1b[K\x1b[24;1H\x1b[K ● Working ctrl+c interrupt");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        // MSG-35. With the cursor hidden, a box without text reads empty, wherever the cursor is.
        actor.type_next();
        assert!(was_delivered(&settled));
        advance_delivery(&mut actor, 200).await;
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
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

    #[tokio::test]
    async fn codex_submits_once_while_working() {
        let home = facade_base::test_support::TestFolder::new("actor-codex-working-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "codex").await;
        let frame = |draft: &str| {
            synchronized(&format!(
                "\x1b[2J\x1b[18;1H• Working (esc to interrupt)\x1b[21;1H› {}\x1b[23;1H  GPT-6 · /work\x1b[21;{}H",
                if draft.is_empty() { "Run tests" } else { draft },
                3 + draft.len(),
            ))
        };
        read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
        actor.links.shared.record.lock().unwrap().info.state = ManagedAgentState::Working;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(15),
        );

        actor.type_next();
        issue_delivery(&mut actor).await;
        // On Windows a press of the right arrow, two console key records, follows the text to end
        // Codex's paste burst (MSG-33).
        send_body(&mut actor, &mut cli, &frame("a")).await;
        let mut paste = BODY.to_vec();
        let codex = crate::catalog::cli(Some("codex")).unwrap();
        if let Some(key) = typing::console(codex, SYSTEM == System::Windows)
            .and_then(|console| console.burst_end_key)
        {
            key.write_press(&mut paste);
        }
        expect_cli_input(&mut cli, &paste);
        read_output(&mut actor, &mut cli, frame("a message ").as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        assert!(
            settled.borrow().is_none(),
            "a terminal write is not a receipt"
        );

        let unread = synchronized("\x1b[2J\x1b[18;1H• Working (esc to interrupt)");
        read_output(&mut actor, &mut cli, unread.as_bytes()).await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(3)).await;
        actor.type_next();
        tokio::time::resume();
        assert!(
            settled.borrow().is_none(),
            "unread output cannot confirm delivery"
        );
        assert!(
            actor.pending_delivery.is_none(),
            "unread output cannot authorize a retry"
        );
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");

        read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
        actor.type_next();
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
    }

    const CODEX_WINDOWS_M47: &[u8] = include_bytes!(
        "../../../drivers/tests/cases/codex/input/codex-0.171.0-win32-m47-paste.log"
    );
    const CODEX_WINDOWS_M40: &[u8] = include_bytes!(
        "../../../drivers/tests/cases/codex/input/codex-0.171.0-win32-m40-paste.log"
    );
    const CODEX_WINDOWS_M47_TEXT: &str = "📨 Message m47 from command line · no reply address: answer in your terminal\nperf-busy-25-16\ncount from 1 to 300, one number per line, no tools";
    const CODEX_WINDOWS_M40_TEXT: &str = "📨 Message m40 from command line · no reply address: answer in your terminal\nperf-busy-25-4\ncount from 1 to 300, one number per line, no tools";
    const CODEX_WINDOWS_COMPOSER: &str = "\x1b[25;1H\x1b[2K\x1b[26;1H\x1b[2K\x1b[27;1H\x1b[2K› \x1b[2mAsk Codex to do anything\x1b[0m\x1b[29;3HGPT-6-Luna low · ~\x1b[30;95H⚠ 2 warnings · f2 to view\x1b[27;3H";

    async fn codex_console_paste(
        home: &Path,
        text: &str,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let delivery_time = Duration::from_secs(30);
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(home, &messages, "codex", 120, 30).await;
        let program = crate::catalog::cli(Some("codex"));
        let console = &typing::rule(program.unwrap()).windows;
        actor.typist = Typist::new(
            program,
            Some(facade_kernel::typing::ConsoleTyping {
                per_char: Duration::from_millis(console.per_char_ms),
                records_above_bmp: console.records_above_bmp,
                line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
                burst_end_key: None,
                key_records: false,
            }),
            messages.delivery_handle(),
        );
        read_output(
            &mut actor,
            &mut cli,
            synchronized(CODEX_WINDOWS_COMPOSER).as_bytes(),
        )
        .await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let (kept, settled) = post_new(&messages, message(0, "a1"));
        let typing = MessageTyping::new(
            text.into(),
            crate::messages::number(&kept),
            Instant::now() + delivery_time,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        );
        actor.typist.deliver(typing);
        until_offered(&mut actor).await;
        let paste = actor.pending_delivery.as_ref().unwrap().write.clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &paste);
        // These journals predate split writes. Supply the first character alone before
        // replaying the recorded output for the rest of the paste.
        let head = text.chars().next().unwrap();
        let first = synchronized(&format!("\x1b7\x1b[27;3H\x1b[K{head}\x1b8"));
        read_output(&mut actor, &mut cli, first.as_bytes()).await;
        until_offered(&mut actor).await;
        let body = actor
            .pending_delivery
            .as_ref()
            .expect("after header")
            .write
            .clone();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &body);
        (actor, cli, settled)
    }

    fn replay_terminal_output(actor: &mut Actor, bytes: &[u8]) {
        let read = actor.terminal.replay_read(bytes);
        actor.take_terminal(read);
    }

    async fn replay_codex_console_paste(actor: &mut Actor, cli: &mut TestCli, log: &[u8]) {
        let mut rest = log.strip_prefix(b"facade screen log\n").unwrap();
        let mut timeouts = 0;
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let head = std::str::from_utf8(&rest[..end]).unwrap();
            rest = &rest[end + 1..];
            if head == "sync_end" {
                actor.end_sync();
                timeouts += 1;
                continue;
            }
            let length = head.strip_prefix("output ").unwrap().parse().unwrap();
            let (bytes, after) = rest.split_at(length);
            rest = after.strip_prefix(b"\n").unwrap();
            for chunk in bytes.chunks(512) {
                read_output(actor, cli, chunk).await;
            }
        }
        assert!(rest.is_empty());
        assert_eq!(timeouts, 6);
        assert!(actor.screen().screen().output_frame_complete());
    }

    /// MSG-34. The Windows L25 captures for m40 and m47 close six stalled updates before the literal echo.
    #[tokio::test]
    async fn msg_34_codex_console_submits_each_complete_literal_draft_after_sync_timeouts() {
        for (log, text) in [
            (CODEX_WINDOWS_M47, CODEX_WINDOWS_M47_TEXT),
            (CODEX_WINDOWS_M40, CODEX_WINDOWS_M40_TEXT),
        ] {
            let home = facade_base::test_support::TestFolder::new("actor-codex-console-literal");
            let (mut actor, mut cli, settled) = codex_console_paste(&home, text).await;
            let pasted = actor.terminal.input_through();
            replay_codex_console_paste(&mut actor, &mut cli, log).await;
            assert!(settled.borrow().is_none());
            actor.type_next();
            advance_delivery(&mut actor, 2000).await;
            write_automatic_submission(&mut actor, &mut cli).await;
            let empty = synchronized(CODEX_WINDOWS_COMPOSER);
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            actor.type_next();
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&settled));
            assert_eq!(actor.terminal.input_through(), pasted + 1);
            assert!(actor.pending_delivery.is_none());
        }
    }

    fn shown(actor: &Actor) -> String {
        crate::agent::reading::visible(actor.screen().screen())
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

    /// MSG-33, MSG-34. The menu changes the watched rows for only 50 ms. After it closes, the
    /// typist waits for the box to be still for 200 ms before pressing Enter.
    #[tokio::test]
    async fn msg_34_enter_waits_200_ms_after_a_menu_that_showed_briefly() {
        let home = facade_base::test_support::TestFolder::new("actor-brief-menu");
        let (mut actor, _cli, _settled) = draft_after_its_hold(&home).await;
        tokio::time::pause();
        let menu = actor
            .terminal
            .replay_read(claude_trust_frame(false).as_bytes());
        actor.take_terminal(menu);
        assert!(actor.asks(), "the menu shows");
        tokio::time::advance(Duration::from_millis(50)).await;
        draw_input(&mut actor, "a message");
        assert!(!actor.asks(), "the menu closed");
        for (ms, enter) in [(0, 0), (199, 0), (1, 1)] {
            tokio::time::advance(Duration::from_millis(ms)).await;
            actor.type_next();
            assert_eq!(pending_delivery_bytes(&actor), enter, "{ms} ms later");
        }
    }

    /// MSG-36. Enter waits for a frame that shows the paste.
    #[tokio::test]
    async fn msg_36_codex_console_enters_only_after_a_frame_shows_the_paste() {
        let home = facade_base::test_support::TestFolder::new("actor-codex-unshown-paste");
        let (mut actor, mut cli, settled) =
            codex_console_paste(&home, CODEX_WINDOWS_M47_TEXT).await;
        let pending = actor.terminal.input_through();
        advance_delivery(&mut actor, 1200).await;
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.input_through(), pending);
        assert!(settled.borrow().is_none());
        replay_codex_console_paste(&mut actor, &mut cli, CODEX_WINDOWS_M47).await;
        write_automatic_submission(&mut actor, &mut cli).await;
    }
    #[tokio::test]
    async fn an_automatic_enter_needs_an_empty_frame_after_its_write() {
        let empty = synchronized(&plain_claude_frame("", ""));
        let (open, close) = empty.split_at(empty.len() - "\x1b[?2026l".len());
        let old_then_new = format!("{close}{empty}");
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let empty_then_draft = format!("{empty}{draft}");
        let empty_then_open = format!("{empty}{}", &draft[..draft.len() - close.len()]);
        let empty_then_start = format!("{empty}\x1b[?2026h");
        for (case, before_enter, after_enter, after_edit, delivered) in [
            (
                "working before the write",
                "\x1b]7501;state=working\x07",
                "",
                None,
                false,
            ),
            (
                "working after the write",
                "",
                "\x1b]7501;state=working\x07",
                None,
                true,
            ),
            (
                "old empty then title",
                empty.as_str(),
                "\x1b]2;new\x07",
                None,
                false,
            ),
            (
                "old empty then cursor movement",
                empty.as_str(),
                "\x1b[4;1H",
                None,
                false,
            ),
            (
                "old empty then unrelated output",
                empty.as_str(),
                "\x1b[1;1Helsewhere",
                None,
                false,
            ),
            ("new frame", "", empty.as_str(), None, true),
            (
                "empty then the same draft",
                "",
                empty_then_draft.as_str(),
                None,
                false,
            ),
            (
                "empty then an unfinished redraw",
                "",
                empty_then_open.as_str(),
                None,
                false,
            ),
            (
                "empty then an unfinished redraw crosses an edit",
                "",
                empty_then_open.as_str(),
                Some(close),
                false,
            ),
            (
                "empty then a synchronized update start",
                "",
                empty_then_start.as_str(),
                None,
                false,
            ),
            ("buffered frame", empty.as_str(), "", None, false),
            ("old frame ends", open, close, None, false),
            (
                "old frame then new",
                open,
                old_then_new.as_str(),
                None,
                true,
            ),
            ("first empty after edit", "", "", Some(empty.as_str()), true),
        ] {
            let home = facade_base::test_support::TestFolder::new("automatic-enter-empty-order");
            let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
            let paste = b"\x1b[200~ message \x1b[201~";
            let mut received = [0; 64];
            let mut n = 0;
            while n < paste.len() {
                let count = cli.read_input(&mut received[n..]).unwrap();
                assert!(count > 0);
                n += count;
            }
            assert_eq!(&received[..n], paste);
            actor.take_terminal(TerminalEvent::Wrote);
            read_output(&mut actor, &mut cli, draft.as_bytes()).await;

            tokio::time::pause();
            if actor.pending_delivery.is_none() {
                let wake = actor.typist_at.expect("wait for the draft to settle");
                tokio::time::advance(wake.saturating_duration_since(Instant::now())).await;
                actor.type_next();
            }
            assert_eq!(
                pending_delivery_bytes(&actor),
                1,
                "the automatic Enter is an unissued intent"
            );
            assert!(settled.borrow().is_none());
            tokio::time::resume();

            // The sampled write prefix has already been read. These bytes arrive before issue.
            actor.pending_delivery.as_mut().unwrap().read_through =
                Some(actor.terminal.output_position());
            cli.write_output(before_enter.as_bytes()).unwrap();
            actor
                .terminal
                .wait_for_queued_output(before_enter.len())
                .await;
            if !before_enter.is_empty() {
                let bytes = actor.terminal.written();
                read_buffered_frames(&mut actor, before_enter.len()).await;
                assert_eq!(actor.terminal.written(), bytes, "{case}");
                if !actor.delivery_can_issue() {
                    read_output(&mut actor, &mut cli, after_enter.as_bytes()).await;
                    advance_delivery(&mut actor, 201).await;
                    assert_eq!(actor.terminal.written(), bytes, "{case}");
                    assert!(!was_delivered(&settled), "{case}");
                    continue;
                }
            }
            write_input(&mut actor).await;
            assert_eq!(cli.read_input(&mut received[..1]).unwrap(), 1);
            assert_eq!(received[0], b'\r');
            cli.write_output(after_enter.as_bytes()).unwrap();
            if let Some(after_edit) = after_edit {
                actor
                    .terminal
                    .wait_for_queued_output(after_enter.len())
                    .await;
                actor.take_keys(Instant::now(), vec![3], false);
                write_input(&mut actor).await;
                assert_eq!(cli.read_input(&mut received[..1]).unwrap(), 1);
                assert_eq!(received[0], 3);
                cli.write_output(after_edit.as_bytes()).unwrap();
            }
            let len = after_enter.len() + after_edit.unwrap_or_default().len();
            actor.terminal.wait_for_queued_output(len).await;
            let end = actor.terminal.output_position() + len as u64;
            actor.take_terminal(TerminalEvent::Wrote);
            read_to(&mut actor, end).await;
            advance_delivery(&mut actor, 201).await;
            assert_eq!(was_delivered(&settled), delivered, "{case}");
            if case.starts_with("empty then") && after_edit.is_none() {
                assert!(
                    settled.borrow().is_none(),
                    "a redraw leaves the receipt pending"
                );
            }
        }
    }

    async fn after_written_automatic_enter(
        home: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, Instant) {
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(home).await;
        let deadline = actor.typist.draft_deadline().unwrap();
        expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
        actor.take_terminal(TerminalEvent::Wrote);
        let draft = synchronized(&plain_claude_frame("a message", ""));
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        write_automatic_enter(&mut actor, &mut cli).await;
        (actor, cli, settled, deadline)
    }

    #[tokio::test]
    async fn msg_35_a_display_timeout_cannot_confirm_an_open_update() {
        for finish in ["draft", "empty", "never", "working"] {
            let home = facade_base::test_support::TestFolder::new("actor-slow-update");
            let (mut actor, mut cli, settled, deadline) =
                after_written_automatic_enter(&home).await;
            tokio::time::pause();
            let open = format!("\x1b[?2026h{}", plain_claude_frame("", ""));
            read_output(&mut actor, &mut cli, open.as_bytes()).await;
            tokio::time::advance(Duration::from_millis(150)).await;
            actor.end_sync();
            actor.type_next();
            tokio::time::advance(Duration::from_millis(700)).await;
            actor.type_next();
            assert!(settled.borrow().is_none(), "{finish}");
            if finish == "working" {
                read_output(&mut actor, &mut cli, b"\x1b]7501;state=working\x07").await;
                actor.type_next();
                // A report of work that is new after Enter confirms it, in an open update too.
                assert!(was_delivered(&settled));
                read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
            } else if finish == "never" {
                tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
            } else {
                if finish == "draft" {
                    let draft = plain_claude_frame("a message", "");
                    read_output(&mut actor, &mut cli, draft.as_bytes()).await;
                }
                read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
                actor.type_next();
                // The complete frame confirms at once where it shows the box empty.
                assert_eq!(was_delivered(&settled), finish == "empty");
                tokio::time::advance(Duration::from_millis(201)).await;
            }
            actor.type_next();
            assert_eq!(
                was_delivered(&settled),
                matches!(finish, "working" | "empty"),
                "{finish}"
            );
            if finish == "never" {
                assert_unconfirmed_paste(&settled, true);
            } else {
                assert_eq!(settled.borrow().is_some(), finish != "draft");
            }
            tokio::time::resume();
        }
    }

    #[tokio::test]
    async fn an_empty_frame_is_confirmed_only_when_the_ready_update_is_complete() {
        let empty = synchronized(&plain_claude_frame("", ""));
        let empty_then_open = format!("{empty}\x1b[?2026h");
        for on_time in [true, false] {
            let home = facade_base::test_support::TestFolder::new("actor-stable-frame-deadline");
            let (mut actor, mut cli, settled, deadline) =
                after_written_automatic_enter(&home).await;
            tokio::time::pause();
            let before = deadline - Duration::from_millis(300);
            tokio::time::advance(before.saturating_duration_since(Instant::now())).await;
            read_output(&mut actor, &mut cli, empty_then_open.as_bytes()).await;
            assert!(Instant::now() < deadline);
            assert!(!actor.screen().screen().output_frame_complete());
            assert!(settled.borrow().is_none());

            let close_at = if on_time {
                deadline - Duration::from_millis(225)
            } else {
                deadline - Duration::from_millis(5)
            };
            tokio::time::advance(close_at.saturating_duration_since(Instant::now())).await;
            read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
            assert!(actor.screen().screen().output_frame_complete());
            // MSG-35. The complete frame shows the box empty: that confirms the message at once.
            actor.type_next();
            assert!(was_delivered(&settled), "on time: {on_time}");
            assert_eq!(actor.terminal.queued(), 0);
            tokio::time::resume();
        }
    }

    #[tokio::test]
    async fn an_unacknowledged_enter_reports_unknown_even_after_a_brief_clear() {
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let empty = synchronized(&plain_claude_frame("", ""));
        for (case, later, complete) in [
            ("partial title", b"\x1b]2;later title".as_slice(), false),
            ("later draft", draft.as_bytes(), true),
        ] {
            let home = facade_base::test_support::TestFolder::new("actor-confirmed-frame-late-ack");
            let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
            let deadline = actor.typist.draft_deadline().unwrap();
            expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
            actor.take_terminal(TerminalEvent::Wrote);
            read_output(&mut actor, &mut cli, draft.as_bytes()).await;
            issue_automatic_enter(&mut actor, &mut cli).await;
            actor.terminal.withhold_last_write_acknowledgement();

            tokio::time::pause();
            let on_time = deadline - Duration::from_millis(20);
            tokio::time::advance(on_time.saturating_duration_since(Instant::now())).await;
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            assert!(Instant::now() <= deadline);
            assert!(settled.borrow().is_none());

            read_output(&mut actor, &mut cli, later).await;
            assert_eq!(actor.screen().screen().output_frame_complete(), complete);
            assert!(settled.borrow().is_none());
            tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
            actor.type_next();
            let receipt = settled.borrow();
            let Some(Settled::Kept(message)) = receipt.as_ref() else {
                panic!("{case}: {receipt:?}");
            };
            assert_eq!(
                message.delivery.reason,
                Some(DeliveryFailure::SubmissionUnconfirmed)
            );
            assert_eq!(message.delivery.text_written, TextWritten::Full);
            assert_eq!(message.delivery.enter_written, None);
            assert_eq!(actor.terminal.queued(), 0);
            tokio::time::resume();
        }
    }

    #[tokio::test]
    async fn a_scrolled_empty_composer_confirms_the_head_and_releases_the_next_paste() {
        let folder = facade_base::test_support::TestFolder::new("actor-scrolled-empty-receipt");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = pending_paste_in(&folder, &messages).await;
        issue_message(&mut actor, &mut cli).await;
        let border = "─".repeat(80);
        let draft =
            format!("\x1b[2J\x1b[22;1H{border}\r\n❯\u{a0}a message \r\n{border}\x1b[23;13H");
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        write_automatic_enter(&mut actor, &mut cli).await;
        let _next = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );

        // ConPTY draws the empty prompt and scrolls it up in the same output frame.
        let empty = "\x1b[23;1H\x1b[2K❯\u{a0}\x1b[24;1H\n\x1b[22;3H";
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        advance_delivery(&mut actor, 200).await;
        assert!(
            was_delivered(&settled),
            "the new empty prompt survived the scroll"
        );
        // The next message goes once the box was still for 200 ms (MSG-33).
        until_offered(&mut actor).await;
        assert!(matches!(
            actor.pending_delivery.as_ref().map(|offer| offer.kind),
            Some(DeliveryWrite::Paste)
        ));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
    }

    async fn write_automatic_enter(actor: &mut Actor, cli: &mut TestCli) {
        issue_automatic_enter(actor, cli).await;
        actor.take_terminal(TerminalEvent::Wrote);
    }

    async fn issue_automatic_enter(actor: &mut Actor, cli: &mut TestCli) {
        if actor.pending_delivery.is_none() {
            tokio::time::pause();
            let wake = actor.typist_at.expect("wait for the draft to settle");
            tokio::time::advance(wake.saturating_duration_since(Instant::now())).await;
            actor.type_next();
            tokio::time::resume();
        }
        assert_eq!(pending_delivery_bytes(actor), 1);
        write_input(actor).await;
        expect_cli_input(cli, b"\r");
    }

    fn assert_interaction_warning(settled: &watch::Receiver<Option<Settled>>, enter_written: bool) {
        let result = settled.borrow();
        let Some(Settled::Kept(message)) = result.as_ref() else {
            panic!("expected a retained delivery with an interaction warning, got {result:?}");
        };
        assert_eq!(message.delivery.status, DeliveryStatus::Failure);
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::InteractionAfterWrite)
        );
        assert_eq!(message.delivery.text_written, TextWritten::Full);
        assert_eq!(message.delivery.enter_written, Some(enter_written));
    }

    /// MSG-30, MSG-35. A menu that takes the input after the paste holds Enter. Still open at the
    /// deadline, it leaves the message unconfirmed, fully written without Enter.
    #[tokio::test]
    async fn msg_30_an_unanswered_menu_after_the_paste_leaves_it_unconfirmed() {
        let home = facade_base::test_support::TestFolder::new("actor-menu-after-paste");
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
        let written = actor.terminal.written();
        read_output(&mut actor, &mut cli, MENU.as_bytes()).await;
        actor.type_next();
        assert!(settled.borrow().is_none());
        advance_delivery(&mut actor, 31_000).await;
        assert_unconfirmed_paste(&settled, false);
        assert_eq!(actor.terminal.written(), written);
    }

    async fn after_written_submission(
        home: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, Instant) {
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(home).await;
        let deadline = actor.typist.draft_deadline().unwrap();
        expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
        draw_input(&mut actor, "a message");
        write_automatic_submission(&mut actor, &mut cli).await;
        (actor, cli, settled, deadline)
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
            + crate::messages::RESPONSE_GRACE;
        tokio::time::pause();
        tokio::time::advance(until.saturating_duration_since(Instant::now())).await;
        actor.type_next();
        tokio::time::resume();
    }

    #[tokio::test]
    async fn h2_a_native_question_warns_with_an_unreadable_screen_before_proof() {
        let empty = synchronized(&plain_claude_frame("", ""));
        let unknown = synchronized("\x1b[2J\x1b[H\x1b[?25l");
        for empty_first in [true, false] {
            let home =
                facade_base::test_support::TestFolder::new("actor-question-with-unknown-frame");
            let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
            let before = if empty_first { empty.as_str() } else { "" };
            let question = std::str::from_utf8(BLOCKED).unwrap();
            let output = format!("{before}{question}{unknown}{IDLE}");
            cli.write_output(output.as_bytes()).unwrap();
            read_buffered_frames(&mut actor, output.len()).await;
            assert!(
                actor.state.native_wait().is_none(),
                "the report was withdrawn"
            );
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_interaction_warning(&settled, true);
        }
    }

    #[tokio::test]
    async fn h2_a_native_question_started_before_the_paste_is_older_evidence() {
        let home = facade_base::test_support::TestFolder::new("actor-question-starts-before-paste");
        let (mut actor, mut cli, settled) = pending_paste(&home).await;
        // MSG-30. A report can start after the first check and suspend the header itself.
        actor.pending_delivery.as_mut().unwrap().read_through =
            Some(actor.terminal.output_position());
        let (report, last) = BLOCKED.split_at(BLOCKED.len() - 1);
        cli.write_output(report).unwrap();
        actor.terminal.wait_for_queued_output(report.len()).await;
        let end = actor.terminal.output_position() + report.len() as u64;
        let written = actor.terminal.written();
        read_to(&mut actor, end).await;
        assert!(actor.screen().screen().has_unfinished_unit());
        assert!(!actor.delivery_can_issue());
        read_output(&mut actor, &mut cli, last).await;
        assert_eq!(actor.state.native_wait(), Some(WaitKind::Question));
        assert_eq!(actor.terminal.written(), written);
        assert!(settled.borrow().is_none());
        read_output(
            &mut actor,
            &mut cli,
            format!("{IDLE}{}", plain_claude_frame("", "")).as_bytes(),
        )
        .await;
        advance_delivery(&mut actor, 201).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
    }

    #[tokio::test]
    async fn h2_a_split_menu_opener_keeps_the_preceding_erased_composer() {
        let erase = "\x1b[2;3H\x1b[K";
        check_empty_before_a_split_menu(erase, &[(erase.len() + "\x1b[?2026".len(), true)]).await;
    }

    async fn check_empty_before_a_split_menu(empty: &str, splits: &[(usize, bool)]) {
        let output = format!("{empty}{}", synchronized(MENU));
        for (through, unfinished) in
            std::iter::once((output.len(), false)).chain(splits.iter().copied())
        {
            let home = facade_base::test_support::TestFolder::new("actor-empty-before-split-menu");
            let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
            let (prefix, tail) = output.as_bytes().split_at(through);
            read_output(&mut actor, &mut cli, prefix).await;
            if !tail.is_empty() {
                assert_eq!(actor.screen().screen().has_unfinished_unit(), unfinished);
                assert!(settled.borrow().is_none());
                read_output(&mut actor, &mut cli, tail).await;
            }
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
            if settled.borrow().is_none() {
                reach_receipt_deadline(&mut actor, deadline).await;
            }
            assert_interaction_warning(&settled, true);
        }
    }

    #[tokio::test]
    async fn h2_an_immediately_restored_draft_invalidates_the_empty_frame_before_a_menu() {
        let empty = synchronized(&plain_claude_frame("", ""));
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let menu = synchronized(MENU);
        let question = format!("{}{IDLE}", std::str::from_utf8(BLOCKED).unwrap());
        for between in ["", question.as_str()] {
            let home =
                facade_base::test_support::TestFolder::new("actor-transient-empty-before-menu");
            let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
            let output = format!("{empty}{between}{draft}{menu}");
            read_output(&mut actor, &mut cli, output.as_bytes()).await;
            assert_eq!(actor.terminal.output(), output.as_bytes());
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_interaction_warning(&settled, true);
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn h2_closed_peer_output_is_drained_before_settling_the_empty_frame() {
        let empty = synchronized(&plain_claude_frame("", ""));
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let menu = synchronized(MENU);
        for has_tail in [false, true] {
            let home = facade_base::test_support::TestFolder::new("actor-ready-output-closed-pipe");
            let (mut actor, mut cli, settled, deadline) = after_written_submission(&home).await;
            let output = if has_tail {
                format!("{empty}{draft}{menu}")
            } else {
                empty.clone()
            };
            cli.write_output(output.as_bytes()).unwrap();
            let mut cut = Some(actor.terminal.output_position() + empty.len() as u64);
            let first_frame = DeliveryInput {
                bytes: &[],
                read_through: &mut cut,
                deadline,
                pastes: false,
            };
            let read = tokio::time::timeout(
                Duration::from_secs(5),
                actor
                    .terminal
                    .ready_with_delivery(TerminalWait::ReadAndWrite, Some(first_frame)),
            )
            .await
            .unwrap();
            assert!(matches!(read, TerminalEvent::Read));
            assert_eq!(actor.terminal.output(), empty.as_bytes());
            drop(cli);

            actor.take_terminal(read);
            tokio::time::timeout(Duration::from_secs(5), async {
                while actor.terminal.is_open() {
                    let event = actor.terminal.ready(TerminalWait::ReadAndWrite).await;
                    actor.take_terminal(event);
                }
            })
            .await
            .expect("the closed peer's output reaches EOF");
            if has_tail {
                assert_eq!(
                    actor.read_screen_input().info.state,
                    InputState::Interaction
                );
                reach_receipt_deadline(&mut actor, deadline).await;
                assert_interaction_warning(&settled, true);
            } else {
                assert!(
                    was_delivered(&settled),
                    "EOF followed an intact empty composer"
                );
            }
        }
    }

    #[tokio::test]
    async fn h2_a_terminal_read_failure_does_not_confirm_a_provisional_empty_frame() {
        let home = facade_base::test_support::TestFolder::new("actor-read-failure-before-receipt");
        let (mut actor, mut cli, settled, _) = after_written_submission(&home).await;
        let empty = synchronized(&plain_claude_frame("", ""));
        cli.write_output(empty.as_bytes()).unwrap();
        assert!(matches!(
            actor.terminal.ready(TerminalWait::ReadAndWrite).await,
            TerminalEvent::Read
        ));
        actor.apply_output();
        assert!(
            settled.borrow().is_none(),
            "the empty frame is only a candidate"
        );

        actor.take_terminal(TerminalEvent::ReadFailed(
            std::io::ErrorKind::PermissionDenied.into(),
        ));
        let result = settled.borrow();
        let Some(Settled::Kept(message)) = result.as_ref() else {
            panic!("the written delivery has a receipt: {result:?}");
        };
        assert_eq!(message.delivery.status, DeliveryStatus::Failure);
        assert_eq!(message.delivery.reason, Some(DeliveryFailure::Ended));
        assert_eq!(message.delivery.text_written, TextWritten::Full);
        assert_eq!(message.delivery.enter_written, Some(true));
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

    #[tokio::test]
    async fn msg_35_a_persons_enter_does_not_supply_an_automatic_receipt() {
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let empty = synchronized(&plain_claude_frame("", ""));
        let open = empty.strip_suffix("\x1b[?2026l").unwrap();
        for (before, after) in [
            ("", empty.as_str()),
            (&draft, &empty),
            ("", &format!("{draft}{empty}")),
            (&empty, ""),
            (&empty, "\x1b]2;title\x07"),
            (&empty, "\x1b[1;1H"),
            (&empty, "\x1b[1;1Helsewhere"),
            (open, "\x1b[?2026l"),
            (open, &format!("\x1b[?2026l{empty}")),
            ("", &format!("{empty}{draft}")),
            ("", &format!("{empty}{open}")),
            ("", &format!("{empty}\x1b[?2026h")),
        ] {
            let home = facade_base::test_support::TestFolder::new("actor-person-enter-order");
            let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
            let deadline = actor.typist.draft_deadline().unwrap();
            let written = actor.terminal.written();
            let end = actor.terminal.output_position() + before.len() as u64;
            if !before.is_empty() {
                cli.write_output(before.as_bytes()).unwrap();
                actor.terminal.wait_for_queued_output(before.len()).await;
            }
            person_enter(&mut actor, &mut cli).await;
            read_to(&mut actor, end).await;
            if !after.is_empty() {
                read_output(&mut actor, &mut cli, after.as_bytes()).await;
            }
            advance_delivery(&mut actor, 201).await;
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_unconfirmed_paste(&settled, false);
            assert_eq!(actor.terminal.written(), written + 1);
            assert_eq!(actor.terminal.queued(), 0);
            assert!(actor.pending_delivery.is_none());
        }
    }

    #[tokio::test]
    async fn msg_35_peer_eof_cannot_turn_a_manual_enter_into_delivery() {
        for queued in [true, false] {
            let home = facade_base::test_support::TestFolder::new("actor-manual-before-eof");
            let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
            let empty = synchronized(&plain_claude_frame("", ""));
            person_enter(&mut actor, &mut cli).await;
            cli.write_output(empty.as_bytes()).unwrap();
            if queued {
                actor.terminal.wait_for_queued_output(empty.len()).await;
            } else {
                read_buffered_frames(&mut actor, empty.len()).await;
            }
            drop(cli);
            tokio::time::timeout(Duration::from_secs(5), async {
                while actor.terminal.is_open() {
                    let event = actor.terminal.ready(TerminalWait::ReadAndWrite).await;
                    actor.take_terminal(event);
                }
            })
            .await
            .expect("read through peer EOF");
            assert_unconfirmed_paste(&settled, false);
        }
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

    #[tokio::test]
    async fn a_terminal_read_failure_does_not_confirm_a_pending_empty_frame() {
        use facade_base::model::message::{DeliveryFailure, TextWritten};

        let home = facade_base::test_support::TestFolder::new("actor-read-failure-before-receipt");
        let (mut actor, mut cli, settled, _) = after_written_automatic_enter(&home).await;
        let empty = synchronized(&plain_claude_frame("", ""));
        cli.write_output(empty.as_bytes()).unwrap();
        let event = tokio::time::timeout(
            Duration::from_secs(5),
            actor.terminal.ready(TerminalWait::ReadAndWrite),
        )
        .await
        .expect("read the candidate empty input");
        assert!(matches!(event, TerminalEvent::Read));
        actor.apply_output();
        assert!(settled.borrow().is_none());

        actor.take_terminal(TerminalEvent::ReadFailed(
            std::io::ErrorKind::PermissionDenied.into(),
        ));
        let result = settled.borrow();
        let Some(Settled::Kept(message)) = result.as_ref() else {
            panic!("the written delivery has a receipt: {result:?}");
        };
        assert_eq!(message.delivery.status, DeliveryStatus::Failure);
        assert_eq!(message.delivery.reason, Some(DeliveryFailure::Ended));
        assert_eq!(message.delivery.text_written, TextWritten::Full);
        assert_eq!(message.delivery.enter_written, Some(true));
    }

    const BLOCKED: &[u8] = b"\x1b]7501;state=blocked:kind=question\x07";
    const PERMISSION: &[u8] = b"\x1b]7501;state=blocked:kind=permission\x07";
    const IDLE: &str = "\x1b]7501;state=idle\x07";
    const MENU: &str = "\x1b[2J\x1b[H\x1b[?25l Accessing workspace:\r\n\r\n /work/probe\r\n\r\n \
                        Quick safety check: Is this a project you created or one you trust?\r\n\r\n \
                        ❯ No, exit\r\n   Yes, I trust this folder\r\n\r\n Enter to confirm · Esc to cancel";

    #[tokio::test]
    async fn muse_wait_ignores_paint_elsewhere_on_the_cursor_row() {
        let home = facade_base::test_support::TestFolder::new("actor-muse-old-box-row-write");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_with_cli(&home, messages.delivery_handle()).await;
        let program = crate::catalog::cli(Some("muse"));
        actor.cli = program;
        actor.state = StateTracker::new(program, Instant::now(), Kept::default(), None, None);
        actor.typist = Typist::new(program, None, messages.delivery_handle());
        let composer = plain_claude_frame("", "");
        read_output(&mut actor, &mut cli, composer.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        read_output(&mut actor, &mut cli, BLOCKED).await;
        let _settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        actor.type_next();
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());

        // The old complete box and its caret are unchanged. Only one distant cell is printed.
        read_output(&mut actor, &mut cli, b"\x1b[2;78H \x1b[2;3H").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        if actor.pending_delivery.is_some() {
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, HEADER);
            panic!(
                "PTY received the paste after a single distant blank, while the real question report was live"
            );
        }
        assert!(actor.input_gate.blocks_delivery());

        // Repeating just the prompt still leaves the frame's two borders from before the report.
        read_output(&mut actor, &mut cli, "\x1b[2;1H❯ ".as_bytes()).await;
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());

        read_output(&mut actor, &mut cli, composer.as_bytes()).await;
        assert_eq!(actor.state.native_wait(), None);
        assert!(!actor.input_gate.blocks_delivery());
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
    }

    #[tokio::test]
    async fn muse_wait_stays_settled_through_clean_handover() {
        let before = facade_base::test_support::TestFolder::new("actor-muse-before-handover");
        let after = facade_base::test_support::TestFolder::new("actor-muse-after-handover");
        let (messages, _) = messages();
        let program = crate::catalog::cli(Some("muse"));
        let composer = plain_claude_frame("", "");
        let (mut old, mut cli) = actor_with_cli(&before, messages.delivery_handle()).await;
        old.cli = program;
        old.state = StateTracker::new(program, Instant::now(), Kept::default(), None, None);
        read_output(&mut old, &mut cli, BLOCKED).await;
        read_output(&mut old, &mut cli, composer.as_bytes()).await;
        assert_eq!(old.state.native_wait(), None);
        assert!(!old.input_gate.blocks_delivery());
        let bytes = serde_json::to_vec(&old.state.kept()).unwrap();
        let kept = serde_json::from_slice(&bytes).unwrap();

        let (mut new, mut cli) = actor_with_cli(&after, messages.delivery_handle()).await;
        let mut screen = facade_screen::Screen::new(80, 24, 0);
        screen.feed(composer.as_bytes());
        new.cli = program;
        new.state = StateTracker::new(program, Instant::now(), kept, None, Some(&screen));
        new.typist = Typist::new(program, None, messages.delivery_handle());
        new.input_gate.report(new.state.native_wait());
        new.recovered = true;
        new.screen_start = Some(ScreenStart::Recovered {
            screen: Box::new(screen),
            log: None,
            restart_size: None,
        });
        new.begin(true, false, TerminalColors::default()).await;
        new.read_screen_status();
        assert_eq!(new.read_screen_input().info.state, InputState::Usable);

        let _settled = queue_a_message(
            &mut new,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        new.type_next();
        assert_eq!(
            new.state.native_wait(),
            None,
            "the completed report stays done"
        );
        // MSG-43. The replayed screen counts: the symbol goes without a resize or fresh paint.
        assert_eq!(cli.size(), (80, 24));
        assert!(!new.input_gate.blocks_delivery());
        advance_delivery(&mut new, 201).await;
        assert!(new.pending_delivery.is_some());

        // Another actual report is a fresh wait, even when it has the same kind.
        read_output(&mut new, &mut cli, BLOCKED).await;
        assert_eq!(new.state.native_wait(), Some(WaitKind::Question));
        assert!(new.input_gate.blocks_delivery() && new.pending_delivery.is_none());
    }

    #[tokio::test]
    async fn muse_wait_ignores_a_title_change_after_handover() {
        let composer = plain_claude_frame("", "");
        muse_active_question_survives_replay(
            "title-change",
            &[composer.as_bytes(), BLOCKED],
            b"\x1b]2;new title\x07",
        )
        .await;
    }

    #[tokio::test]
    async fn muse_wait_ignores_an_open_pre_report_frame_after_handover() {
        let composer = plain_claude_frame("", "");
        muse_active_question_survives_replay(
            "pre-report-sync",
            &[b"\x1b[?2026h", composer.as_bytes(), BLOCKED],
            b"\x1b[?2026l",
        )
        .await;
    }

    #[tokio::test]
    async fn muse_wait_requests_a_redraw_after_a_post_report_frame_crosses_handover() {
        let composer = plain_claude_frame("", "");
        muse_active_question_survives_replay(
            "post-report-sync",
            &[BLOCKED, b"\x1b[?2026h", composer.as_bytes()],
            b"\x1b[?2026l",
        )
        .await;
    }

    async fn muse_active_question_survives_replay(
        case: &str,
        recorded_output: &[&[u8]],
        live_output: &[u8],
    ) {
        let before =
            facade_base::test_support::TestFolder::new(&format!("actor-muse-replay-{case}-old"));
        let after =
            facade_base::test_support::TestFolder::new(&format!("actor-muse-replay-{case}-new"));
        let (messages, _) = messages();
        let program = crate::catalog::cli(Some("muse"));
        let composer = plain_claude_frame("", "");
        let (mut old, mut cli) = actor_with_cli(&before, messages.delivery_handle()).await;
        old.cli = program;
        old.state = StateTracker::new(program, Instant::now(), Kept::default(), None, None);
        for bytes in recorded_output {
            read_output(&mut old, &mut cli, bytes).await;
        }
        let open_sync = old.screen().screen().is_drawing();
        assert_eq!(old.state.native_wait(), Some(WaitKind::Question));
        let kept = serde_json::from_slice(&serde_json::to_vec(&old.state.kept()).unwrap()).unwrap();
        old.screen_mut().finish().await;
        let replayed = super::super::screen::recover_after_clean_end(
            &before,
            &old.id,
            Some((80, 24)),
            &|| {},
            false,
        );
        assert!(replayed.log.is_some());
        assert_eq!(replayed.screen.is_drawing(), open_sync);
        drop(old);
        drop(cli);

        let (mut new, mut cli) = actor_with_cli(&after, messages.delivery_handle()).await;
        new.cli = program;
        new.state = StateTracker::new(program, Instant::now(), kept, None, Some(&replayed.screen));
        new.typist = Typist::new(program, None, messages.delivery_handle());
        new.input_gate.report(new.state.native_wait());
        new.recovered = true;
        new.screen_start = Some(ScreenStart::Recovered {
            screen: Box::new(replayed.screen),
            log: replayed.log,
            restart_size: None,
        });
        new.begin(true, false, TerminalColors::default()).await;
        // MSG-30. The question the run reported before the restart still holds the message.
        assert_eq!(new.state.native_wait(), Some(WaitKind::Question));
        let _settled = queue_a_message(
            &mut new,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        new.type_next();
        assert!(new.pending_delivery.is_none() && new.input_gate.blocks_delivery());

        read_output(&mut new, &mut cli, live_output).await;
        assert_eq!(cli.size(), (80, 24));
        if new.pending_delivery.is_some() {
            issue_delivery(&mut new).await;
            expect_cli_input(&mut cli, HEADER);
            panic!("the CLI received a paste using only the replayed composer");
        }
        assert_eq!(new.state.native_wait(), Some(WaitKind::Question));
        assert!(new.input_gate.blocks_delivery());

        read_output(&mut new, &mut cli, composer.as_bytes()).await;
        assert_eq!(new.state.native_wait(), None);
        assert!(!new.input_gate.blocks_delivery());
        advance_delivery(&mut new, 201).await;
        issue_delivery(&mut new).await;
        expect_cli_input(&mut cli, HEADER);
    }

    #[tokio::test]
    async fn an_answer_that_asks_a_question_releases_delivery_after_a_fresh_composer() {
        let home = facade_base::test_support::TestFolder::new("actor-answered-question-delivery");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_with_cli(&home, messages.delivery_handle()).await;
        let program = crate::catalog::cli(Some("muse"));
        actor.cli = program;
        actor.state = StateTracker::new(program, Instant::now(), Kept::default(), None, None);
        actor.typist = Typist::new(program, None, messages.delivery_handle());

        let border = "─".repeat(80);
        let composer = format!("\x1b[2J\x1b[H{border}\r\n❯ \r\n{border}\x1b[2;3H");
        read_output(&mut actor, &mut cli, composer.as_bytes()).await;
        actor.read_screen_status();
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        // MSG-48. Repainting only the two dividers does not answer a native question.
        read_output(&mut actor, &mut cli, BLOCKED).await;
        let edges = format!("\x1b[1;1H{border}\x1b[3;1H{border}");
        read_output(&mut actor, &mut cli, edges.as_bytes()).await;
        assert_eq!(actor.state.native_wait(), Some(WaitKind::Question));

        // Neither a still visible old composer nor an earlier synchronized drawing answers this.
        read_output(&mut actor, &mut cli, BLOCKED).await;
        let _settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        actor.type_next();
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());
        let report = std::str::from_utf8(BLOCKED).unwrap();
        let earlier = synchronized(&format!("{composer}{report}"));
        read_output(&mut actor, &mut cli, earlier.as_bytes()).await;
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());

        let menu = "\x1b[2J\x1b[HWhich one?\r\n⟩ 1  Yes\r\n  2  No";
        read_output(&mut actor, &mut cli, menu.as_bytes()).await;
        assert_eq!(actor.state.native_wait(), Some(WaitKind::Question));
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());
        read_output(
            &mut actor,
            &mut cli,
            "\r\nUse Up/Down or 1/2, then Enter. Esc quits.".as_bytes(),
        )
        .await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());

        // A permission report waits even with a newly drawn ordinary composer.
        read_output(&mut actor, &mut cli, PERMISSION).await;
        let complete = synchronized(&composer);
        read_output(&mut actor, &mut cli, complete.as_bytes()).await;
        assert_eq!(actor.state.native_wait(), Some(WaitKind::Permission));
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());

        read_output(&mut actor, &mut cli, BLOCKED).await;
        let open = format!("\x1b[?2026h{composer}");
        read_output(&mut actor, &mut cli, open.as_bytes()).await;
        assert!(actor.input_gate.blocks_delivery() && actor.pending_delivery.is_none());
        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        actor.read_screen_status();
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert!(
            !actor.input_gate.blocks_delivery(),
            "Muse has finished and redrawn its composer"
        );
        assert_eq!(actor.state.native_wait(), None);
        // The first character goes once the input was still for 200 ms (MSG-33).
        until_offered(&mut actor).await;
        assert!(actor.pending_delivery.is_some());
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"a");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ready_blocked_output_revokes_a_paste_while_the_composer_still_looks_empty() {
        let home = facade_base::test_support::TestFolder::new("actor-paste-native-wait");
        let (mut actor, mut cli, settled) = pending_paste(&home).await;
        assert!(actor.pending_delivery.is_some());
        cli.write_output(BLOCKED).unwrap();
        actor.terminal.wait_for_queued_output(BLOCKED.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert!(actor.input_gate.blocked());
        assert_eq!(actor.terminal.written(), 0);
        assert!(actor.pending_delivery.is_none() && settled.borrow().is_none());

        let preceding = format!("{}{IDLE}", plain_claude_frame("", ""));
        read_output(&mut actor, &mut cli, preceding.as_bytes()).await;
        assert!(!actor.answering(actor.complete_input_state()));
        assert!(
            actor.input_gate.blocks_delivery(),
            "the frame preceded the withdrawal"
        );
        assert_eq!(actor.state.native_wait(), None);
        assert!(actor.pending_delivery.is_none());

        read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        assert!(!actor.input_gate.blocked());
        issue_delivery(&mut actor).await;
        assert!(actor.terminal.written() > 0 && settled.borrow().is_none());
    }

    #[tokio::test]
    async fn msg_30_a_last_report_can_free_an_already_drawn_screen() {
        let (keep_clock, blocked) = hold_clock();
        for menu in [false, true] {
            let home = facade_base::test_support::TestFolder::new("actor-last-native-withdrawal");
            let (mut actor, mut cli, settled) = pending_paste(&home).await;
            read_output(&mut actor, &mut cli, BLOCKED).await;
            let frame = if menu {
                claude_trust_frame(false)
            } else {
                plain_claude_frame("", "")
            };
            let output = format!("{frame}{IDLE}");
            read_output(&mut actor, &mut cli, output.as_bytes()).await;
            assert!(actor.pending_delivery.is_none());
            advance_delivery(&mut actor, 199).await;
            assert!(actor.pending_delivery.is_none());
            advance_delivery(&mut actor, 1).await;
            assert_eq!(actor.pending_delivery.is_some(), !menu);
            assert!(settled.borrow().is_none());
        }
        drop(keep_clock);
        blocked.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_submission_intent_waits_for_reading_and_can_be_revoked_before_issue() {
        let home = facade_base::test_support::TestFolder::new("actor-enter-native-wait");
        let (mut actor, mut cli, settled) = pending_paste(&home).await;
        issue_message(&mut actor, &mut cli).await;
        draw_input(&mut actor, "a message");
        actor.type_next();
        tokio::time::sleep(Duration::from_millis(200)).await;
        actor.type_next();
        let written = actor.terminal.written();
        let pending = actor.pending_delivery.as_mut().unwrap();
        assert!(matches!(pending.kind, DeliveryWrite::Submit));

        let without_reads = actor
            .terminal
            .ready_with_delivery(TerminalWait::WriteOnly, Some(pending.terminal_input()));
        assert!(
            tokio::time::timeout(Duration::from_millis(20), without_reads)
                .await
                .is_err()
        );
        assert_eq!(actor.terminal.written(), written);

        cli.write_output(BLOCKED).unwrap();
        actor.terminal.wait_for_queued_output(BLOCKED.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        assert_eq!(actor.terminal.written(), written);
        assert!(actor.pending_delivery.is_none());
        assert!(settled.borrow().is_none());

        let restored = format!("{IDLE}{}", plain_claude_frame("a message", ""));
        read_output(&mut actor, &mut cli, restored.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        assert_eq!(actor.terminal.written(), written + 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn continuous_complete_composer_output_leaves_a_write_turn() {
        let home = facade_base::test_support::TestFolder::new("actor-gate-output-prefix");
        let (mut actor, mut cli, _) = pending_paste(&home).await;
        let frame = plain_claude_frame("", "");
        cli.write_output(frame.as_bytes()).unwrap();
        actor.terminal.wait_for_queued_output(frame.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        assert!(
            actor
                .pending_delivery
                .as_ref()
                .unwrap()
                .read_through
                .is_some()
        );
        let read = actor.terminal.output_position();
        cli.write_output(frame.as_bytes()).unwrap();
        actor.terminal.wait_for_queued_output(frame.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::DeliveryIssued { .. }));
        assert_eq!(actor.terminal.output_position(), read);
        expect_cli_input(&mut cli, HEADER);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_already_ready_menu_after_a_split_update_stops_submission() {
        let home = facade_base::test_support::TestFolder::new("actor-split-then-ready-menu");
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        expect_cli_input(&mut cli, b"\x1b[200~ message \x1b[201~");
        let draft = plain_claude_frame("a message", "");
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        actor.type_next();
        assert!(actor.delivery_can_issue());
        let written = actor.terminal.written();
        let open = format!("\x1b[?2026h{draft}");
        cli.write_output(open.as_bytes()).unwrap();
        actor.terminal.wait_for_queued_output(open.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        assert!(!actor.delivery_can_issue());
        assert_eq!(actor.terminal.written(), written);

        read_output(&mut actor, &mut cli, b"\x1b[?2026l").await;
        assert!(actor.delivery_can_issue());

        let menu = synchronized(MENU);
        cli.write_output(menu.as_bytes()).unwrap();
        actor.terminal.wait_for_queued_output(menu.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        if matches!(event, TerminalEvent::DeliveryIssued { .. }) {
            actor.take_terminal(event);
            expect_cli_input(&mut cli, b"\r");
            panic!(
                "an actual Enter reached the PTY with a complete recognized menu already readable"
            );
        }
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        assert!(!actor.delivery_can_issue());
        assert_eq!(actor.terminal.written(), written);
        assert!(settled.borrow().is_none());
        advance_delivery(&mut actor, 31_000).await;
        assert_unconfirmed_paste(&settled, false);
    }

    // MSG-30, MSG-35. A person's answer, a restored draft, even a later
    // submission cannot turn a reported question into automatic success.
    #[tokio::test]
    async fn msg_30_a_paste_lost_after_a_manual_answer_expires_without_enter() {
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let empty = synchronized(&plain_claude_frame("", ""));
        let question = claude_trust_frame(false).replacen("\x1b[2J\x1b[H", "\x1b7\x1b[5;1H", 1);
        let overlay = synchronized(&format!("{question}\x1b8"));
        let mut screen = facade_screen::Screen::new(80, 24, 0);
        screen.feed(draft.as_bytes());
        assert!(!screen.feed(overlay.as_bytes()).cursor_row_cells_written);
        for wait in [PERMISSION, BLOCKED, overlay.as_bytes(), MENU.as_bytes()] {
            for keys in [
                &b"\r"[..],
                b"\r\r",
                b"\r\x02\r",
                b"\r\x7f",
                b"\r\x15",
                b"\rx\r",
                b"\x1bx",
                b"1",
                b"\r\x03",
            ] {
                let home = facade_base::test_support::TestFolder::new("actor-wait-over-manual");
                let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
                expect_cli_input(&mut cli, BODY);
                read_output(&mut actor, &mut cli, draft.as_bytes()).await;
                let written = actor.terminal.written();
                read_output(&mut actor, &mut cli, wait).await;
                assert!(settled.borrow().is_none());
                assert!(!actor.paste_holds_keys());
                for &key in keys {
                    if key == b'\r' {
                        person_enter(&mut actor, &mut cli).await;
                    } else {
                        write_person_bytes(&mut actor, &mut cli, &[key]).await;
                    }
                }
                let after = format!("{IDLE}{draft}{empty}");
                read_output(&mut actor, &mut cli, after.as_bytes()).await;
                advance_delivery(&mut actor, 250).await;
                assert!(settled.borrow().is_none());
                assert!(actor.pending_delivery.is_none());
                advance_delivery(&mut actor, 31_000).await;
                assert_unconfirmed_paste(&settled, false);
                assert_eq!(actor.terminal.written(), written + keys.len() as u64);
            }
        }
    }

    #[tokio::test]
    async fn msg_30_a_buffered_menu_cannot_be_submitted_by_a_pending_automatic_write() {
        for menu in [
            synchronized(MENU),
            String::from_utf8(PERMISSION.to_vec()).unwrap(),
        ] {
            let home = facade_base::test_support::TestFolder::new("actor-ready-menu-or-report");
            let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
            expect_cli_input(&mut cli, BODY);
            draw_input(&mut actor, "a message");
            advance_delivery(&mut actor, 201).await;
            assert_eq!(pending_delivery_bytes(&actor), 1);
            let written = actor.terminal.written();
            let output = format!("{menu}{IDLE}{}", synchronized(&plain_claude_frame("", "")));
            cli.write_output(output.as_bytes()).unwrap();
            actor.terminal.wait_for_queued_output(output.len()).await;
            let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(event, TerminalEvent::Read));
            actor.take_terminal(event);
            advance_delivery(&mut actor, 201).await;
            assert!(settled.borrow().is_none());
            assert!(actor.pending_delivery.is_none());
            advance_delivery(&mut actor, 31_000).await;
            assert_unconfirmed_paste(&settled, false);
            assert_eq!(actor.terminal.written(), written);
            assert_eq!(actor.terminal.queued(), 0);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn clean_handover_keeps_an_unissued_first_paste_waiting_for_a_fresh_attempt() {
        // An open synchronized update delays the first character but leaves the reservation in
        // place. If a question appears, the typist returns the message to the queue before the
        // handover (MSG-33).
        hand_over_before_the_first_character(b"\x1b[?2026h", Some(1)).await;
        hand_over_before_the_first_character(BLOCKED, None).await;
    }

    async fn hand_over_before_the_first_character(output: &[u8], paste: Option<u64>) {
        let home = facade_base::test_support::TestFolder::new("actor-handover-unissued-paste");
        let (original, store) = messages();
        let (mut actor, mut cli, original_receipt) = pending_paste_in(&home, &original).await;
        assert!(actor.pending_delivery.is_some());
        read_output(&mut actor, &mut cli, output).await;
        assert_eq!(actor.terminal.written(), 0);
        let reserved = original.pending().unwrap().pop().unwrap();
        assert_eq!(reserved.paste, paste, "the stored reservation");

        let (reply, quiet) = oneshot::channel();
        assert!(actor.take_command(AgentCommand::Quiesce { reply }).await);
        quiet.await.unwrap();
        assert!(original_receipt.borrow().is_none());
        drop(actor);
        drop(original);

        let recovered = Messages::new(store.message_table(), store.test_machine_id());
        let pending = recovered.pending().unwrap().pop().unwrap();
        assert_eq!(
            pending.message.delivery.deadline,
            reserved.message.delivery.deadline
        );
        let TakeUp::Type(time_left) = decide(
            &pending.message,
            pending.paste,
            Recipient::Running,
            SystemTime::now(),
        ) else {
            panic!("the next daemon queues the message under the original deadline");
        };
        let receipt = recovered.take_up(pending.message, false, false, None);
        let next_home = facade_base::test_support::TestFolder::new("actor-resume-unissued-paste");
        let (mut next, mut next_cli) = test_actor(&next_home, &recovered).await;
        read_output(&mut next, &mut next_cli, BLOCKED).await;
        queue_test_delivery(&mut next, 1, time_left);
        assert!(next.pending_delivery.is_none());
        let ready = format!("{IDLE}{}", plain_claude_frame("", ""));
        read_output(&mut next, &mut next_cli, ready.as_bytes()).await;
        issue_message(&mut next, &mut next_cli).await;
        assert_eq!(next.terminal.written(), (HEADER.len() + BODY.len()) as u64);
        let draft = plain_claude_frame("a message", "");
        read_output(&mut next, &mut next_cli, draft.as_bytes()).await;
        write_automatic_submission(&mut next, &mut next_cli).await;
        let empty = plain_claude_frame("", "");
        read_output(&mut next, &mut next_cli, empty.as_bytes()).await;
        advance_delivery(&mut next, 200).await;
        assert!(matches!(
            receipt.borrow().as_ref(),
            Some(Settled::Kept(message)) if message.delivery.status == DeliveryStatus::Success
        ));
        assert_eq!(
            next.terminal.written(),
            (HEADER.len() + BODY.len() + 1) as u64
        );
        assert!(recovered.pending().unwrap().is_empty());
    }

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

    fn omp_recorded_probe_frames() -> [&'static [u8]; 3] {
        let mut frames = include_bytes!("../../../drivers/tests/cases/omp/agent/omp-load.log")
            .split(|&byte| byte == b'\n');
        [
            frames.next().unwrap(),
            frames.next().unwrap(),
            frames.next().unwrap(),
        ]
    }

    #[tokio::test]
    async fn msg_33_omp_load_never_authorizes_an_automatic_space_or_backspace() {
        let home = facade_base::test_support::TestFolder::new("omp-no-probe");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "omp").await;
        for frame in omp_recorded_probe_frames()
            .into_iter()
            .chain([include_bytes!(
                "../../../drivers/tests/cases/omp/agent/omp-soak-prediction.log"
            )
            .as_slice()])
        {
            read_output(&mut actor, &mut cli, frame).await;
            actor.type_next();
            assert!(actor.pending_delivery.is_none());
            assert_eq!(actor.terminal.queued(), 0);
        }
    }

    /// MSG-37. On Windows Oh My Pi's message goes in as key-down records. Its paste takes more than
    /// one write, and the message expires after a write that stopped inside a record: the closing
    /// marker, as key-down records too, goes next, right after the cut record, which is not
    /// finished, and the paste closes once.
    #[tokio::test]
    async fn msg_37_an_omp_message_expiring_inside_a_record_closes_its_paste_with_key_records() {
        use facade_base::terminal::key_down_records as records;
        let home = facade_base::test_support::TestFolder::new("actor-omp-expires-in-record");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "omp").await;
        let program = crate::catalog::cli(Some("omp"));
        actor
            .typist
            .set_typing(typing::key_records(program.unwrap(), true));
        draw_input(&mut actor, "");
        let content = format!(
            "{}🙂{}🙂{}",
            "x".repeat(58),
            "x".repeat(174),
            "y".repeat(100)
        );
        let text = format!("📨{content}");
        let (kept, _settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.clone(),
            crate::messages::number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text,
                sender: Sender::person(),
            },
        ));
        actor.type_next();
        issue_delivery(&mut actor).await;
        let symbol = records("\x1b[200~📨\x1b[201~");
        assert_eq!(actor.terminal.written(), symbol.len() as u64);
        expect_cli_input(&mut cli, &symbol);
        draw_input(&mut actor, "📨");
        actor.type_next();
        issue_delivery(&mut actor).await;
        let paste = records(&format!("\x1b[200~{content} \x1b[201~"));
        let open = records("\x1b[200~").len();
        let n = (actor.terminal.written() - symbol.len() as u64) as usize;
        assert!(n > open && n < paste.len(), "{n}");
        expect_cli_input(&mut cli, &paste[..n]);
        assert!(actor.terminal.has_tail());
        advance_delivery(&mut actor, 61_000).await;
        assert!(actor.typist.draft_deadline().is_none());
        actor.delivery_can_issue();
        let rest = records("\x1b[201~");
        assert_eq!(actor.terminal.queued(), rest.len());
        let event = tokio::time::timeout(
            Duration::from_secs(4),
            next_input_or_output(&mut actor, TerminalWait::ReadAndWrite),
        )
        .await
        .expect("the rest of the paste is written");
        assert!(matches!(event, TerminalEvent::Wrote));
        actor.take_terminal(event);
        expect_cli_input(&mut cli, &rest);
    }

    #[tokio::test]
    async fn msg_33_a_question_or_an_open_update_revokes_the_unwritten_first_character() {
        for bytes in [BLOCKED, b"\x1b[?2026h".as_slice()] {
            let home = facade_base::test_support::TestFolder::new("actor-redraw-before-paste");
            let (mut actor, mut cli, settled) = pending_paste(&home).await;
            assert!(actor.pending_delivery.is_some());
            read_output(&mut actor, &mut cli, bytes).await;
            actor.type_next();
            assert!(!actor.delivery_can_issue());
            assert_eq!(actor.terminal.input_through(), 0);
            assert!(settled.borrow().is_none());
        }
    }

    /// MSG-29, MSG-33, MSG-54. A draft or menu appears after the typist offers the first character
    /// but before the terminal accepts it. The typist writes nothing and reports the draft or menu
    /// at the deadline.
    #[tokio::test]
    async fn msg_33_a_draft_or_a_menu_drawn_first_keeps_the_first_character_out() {
        for (frame, reason) in [
            (plain_claude_frame("draft", ""), DeliveryFailure::InputDraft),
            (claude_trust_frame(false), DeliveryFailure::InputInteraction),
        ] {
            let home = facade_base::test_support::TestFolder::new("actor-draft-before-symbol");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            store_box(&mut actor);
            let deadline = Instant::now() + Duration::from_secs(20);
            let settled = queue_a_message(&mut actor, &messages, deadline);
            until_offered(&mut actor).await;
            assert!(actor.pending_delivery.is_some());
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            assert!(!actor.delivery_can_issue(), "{reason:?}");
            advance_delivery(&mut actor, 500).await;
            until_offered(&mut actor).await;
            assert!(!actor.delivery_can_issue(), "{reason:?}");
            reach_receipt_deadline(&mut actor, deadline).await;
            assert_eq!(actor.terminal.input_through(), 0, "{reason:?}");
            let settled = settled.borrow();
            assert!(
                matches!(
                    settled.as_ref(),
                    Some(Settled::Withdrawn(message)) if message.delivery.reason == Some(reason)
                ),
                "{reason:?}: {settled:?}"
            );
        }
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

    async fn actor_readying_tools(folder: &Path, deliveries: DeliveryHandle) -> (Actor, TestCli) {
        let (mut actor, mut cli) = actor_with_cli(folder, deliveries.clone()).await;
        let program = crate::catalog::cli(Some("agy"));
        actor.cli = program;
        actor.typist = Typist::new(program, None, deliveries);
        actor.readiness = Readiness::new(program, &actor.id);
        actor
            .readiness
            .begin(actor.state.started(), crate::ToolsGiven::Injected, false);
        read_output(&mut actor, &mut cli, agy_composer("", 0).as_bytes()).await;
        (actor, cli)
    }

    fn agy_composer(text: &str, caret: usize) -> String {
        let border = "─".repeat(80);
        format!(
            "\x1b[2J\x1b[HAntigravity CLI 1.4.12\r\n\r\n{border}\r\n> {text}\r\n{border}\r\n? for shortcuts\x1b[4;{}H",
            3 + caret
        )
    }

    async fn write_startup_input(actor: &mut Actor, cli: &mut TestCli, expected: &[u8]) {
        let event = next_input_or_output(actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::ToolWriteIssued { wrote, .. } = event else {
            panic!("the terminal issued the startup stroke");
        };
        actor.take_terminal(event);
        if !wrote {
            write_input(actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
        }
        expect_cli_input(cli, expected);
    }

    async fn echo_startup_command(actor: &mut Actor, cli: &mut TestCli) {
        write_startup_input(actor, cli, b"/mcp").await;
        read_output(actor, cli, agy_composer("/mcp", 4).as_bytes()).await;
        assert!(
            actor.pending_tool_write.is_none(),
            "the first echo is not stable"
        );
        tokio::time::pause();
        for _ in 0..3 {
            let wake = actor
                .typist_at
                .into_iter()
                .chain(actor.ready_at)
                .min()
                .expect("next start check");
            tokio::time::advance(wake.saturating_duration_since(Instant::now())).await;
            actor.type_next();
            actor.step_start();
            actor.type_next();
            if actor.pending_tool_write.is_some() {
                break;
            }
        }
        tokio::time::resume();
        assert!(actor.pending_tool_write.is_some(), "Enter is pending");
    }

    #[tokio::test]
    async fn a_slow_trust_answer_readies_tools_on_the_first_composer() {
        use crate::agent::START_TIMEOUT;

        let home = facade_base::test_support::TestFolder::new("actor-slow-startup-trust");
        let (messages, _) = messages();
        let deliveries = messages.delivery_handle();
        let (mut actor, _cli) = actor_with_cli(&home, deliveries.clone()).await;
        let program = crate::catalog::cli(Some("agy"));
        let started = Instant::now();
        actor.cli = program;
        actor.state = StateTracker::new(
            program,
            started,
            Kept::new_run(crate::ToolsGiven::Injected),
            None,
            None,
        );
        actor.typist = Typist::new(program, None, deliveries);
        actor.readiness = Readiness::new(program, &actor.id);
        actor.ready_at = actor
            .readiness
            .begin(started, crate::ToolsGiven::Injected, false);
        actor.feed_own(
            "\x1b[2J\x1b[HDo you trust the contents of this project?\r\n\r\n\
             > Yes, I trust this folder\r\n  No, exit\r\n\r\n  ↑/↓ Navigate · enter Confirm"
                .as_bytes(),
        );
        actor.read_screen_status();
        assert_eq!(actor.state.start_bound(), None);

        tokio::time::pause();
        tokio::time::advance(START_TIMEOUT * 2).await;
        actor.feed_own(agy_composer("", 0).as_bytes());
        // A complete composer can reach readiness before the status reader settles the wait.
        actor.step_start();
        assert!(actor.readiness.waiting_for_input());
        assert!(actor.pending_tool_write.is_none());

        actor.read_screen_status();
        assert_eq!(actor.ready_at, Some(Instant::now()));
        assert_eq!(
            actor.state.start_bound(),
            Some(Instant::now() + START_TIMEOUT)
        );
        actor.step_start();
        actor.type_next();
        assert!(actor.pending_tool_write.is_some());
    }

    #[tokio::test]
    async fn a_buffered_question_withdraws_pending_startup_strokes() {
        question_with_pending_startup(false).await;
    }

    #[tokio::test]
    async fn an_applied_question_withdraws_pending_startup_strokes() {
        question_with_pending_startup(true).await;
    }

    async fn question_with_pending_startup(already_read: bool) {
        for strokes_written in [1, 0, 2] {
            let home = facade_base::test_support::TestFolder::new("actor-startup-question");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                actor_readying_tools(&home, messages.delivery_handle()).await;
            if strokes_written >= 1 {
                echo_startup_command(&mut actor, &mut cli).await;
            }
            if strokes_written == 2 {
                write_startup_input(&mut actor, &mut cli, b"\r").await;
                actor.feed_own(
                    "\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes(),
                );
                actor.step_start();
                actor.type_next();
            }
            assert!(actor.pending_tool_write.is_some());
            let report = b"\x1b]7501;state=blocked:kind=question\x07";
            if already_read {
                read_output(&mut actor, &mut cli, report).await;
            } else {
                cli.write_output(report).unwrap();
                actor.terminal.wait_for_queued_output(report.len()).await;
                assert!(actor.terminal.queued_output_bytes().unwrap() >= report.len());
            }

            if actor.pending_tool_write.is_some() {
                let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
                if let TerminalEvent::ToolWriteIssued { wrote, .. } = event {
                    actor.take_terminal(event);
                    if !wrote {
                        write_input(&mut actor).await;
                        actor.take_terminal(TerminalEvent::Wrote);
                    }
                    let sent: &[u8] = match strokes_written {
                        0 => b"/mcp",
                        1 => b"\r",
                        _ => b"\x1b",
                    };
                    expect_cli_input(&mut cli, sent);
                    panic!(
                        "the PTY took {sent:?} over Question, report already read={already_read}"
                    );
                }
                assert!(matches!(event, TerminalEvent::Read));
                actor.take_terminal(event);
            }
            assert_eq!(actor.state.native_wait(), Some(WaitKind::Question));
            assert!(actor.pending_tool_write.is_none());
            actor
                .take_input(Input::Raw(b"x".to_vec()), actor.run)
                .unwrap();
            assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"x");
        }
    }

    #[tokio::test]
    async fn a_buffered_title_allows_the_rechecked_startup_enter() {
        let home = facade_base::test_support::TestFolder::new("actor-startup-title");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        echo_startup_command(&mut actor, &mut cli).await;
        let title = b"\x1b]0;new title\x07";
        cli.write_output(title).unwrap();
        actor.terminal.wait_for_queued_output(title.len()).await;
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        write_startup_input(&mut actor, &mut cli, b"\r").await;
    }

    #[tokio::test]
    async fn unissued_startup_keys_expire_before_the_pty_can_take_them() {
        for keys_already_written in [1, 0, 2] {
            let home = facade_base::test_support::TestFolder::new("actor-startup-unissued-key");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                actor_readying_tools(&home, messages.delivery_handle()).await;
            if keys_already_written >= 1 {
                echo_startup_command(&mut actor, &mut cli).await;
            }
            if keys_already_written == 2 {
                write_startup_input(&mut actor, &mut cli, b"\r").await;
                actor.feed_own(
                    "\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes(),
                );
                actor.step_start();
                actor.type_next();
            }
            assert!(
                actor.typist.types_calls(),
                "the next startup write is pending"
            );
            actor
                .take_input(Input::Raw(b"x".to_vec()), actor.run)
                .unwrap();

            let deadline = actor.state.start_bound().unwrap();
            tokio::time::pause();
            tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
            let expired = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(expired, TerminalEvent::ToolWriteExpired));
            actor.take_terminal(expired);
            actor.release_held();
            tokio::time::resume();

            assert_eq!(
                read_queued_input(&mut actor, &mut cli).await,
                b"x",
                "only the person's key goes after the bound, prior startup writes={keys_already_written}"
            );
        }
    }

    #[tokio::test]
    async fn an_enter_still_waiting_for_the_paste_interval_expires_with_startup() {
        let home = facade_base::test_support::TestFolder::new("actor-startup-enter-between-keys");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        let deadline = actor.state.start_bound().unwrap();
        let before_deadline = deadline - Duration::from_millis(20);
        tokio::time::pause();
        tokio::time::advance(before_deadline.saturating_duration_since(Instant::now())).await;
        // Keep the virtual clock from automatically advancing while the real PTY writes.
        let (keep_clock, blocked) = hold_clock();
        write_startup_input(&mut actor, &mut cli, b"/mcp").await;
        drop(keep_clock);
        blocked.await.unwrap();
        actor.feed_own(agy_composer("/mcp", 4).as_bytes());
        actor.step_start();
        actor.type_next();
        assert!(actor.readiness.holds_delivery());
        assert!(!actor.typist.types_calls(), "the echo has not settled yet");
        assert!(actor.pending_tool_write.is_none());
        actor
            .take_input(Input::Raw(b"x".to_vec()), actor.run)
            .unwrap();

        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        actor.step_start();
        actor.type_next();
        actor.release_held();
        tokio::time::advance(Duration::from_secs(1)).await;
        actor.type_next();
        assert!(actor.pending_tool_write.is_none(), "Enter was withdrawn");
        tokio::time::resume();

        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"x");
    }

    #[tokio::test]
    async fn a_shift_enter_does_not_clear_a_hidden_kitty_draft() {
        let home = facade_base::test_support::TestFolder::new("actor-kitty-line-break");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "an earlier draft");
        write_person_bytes(&mut actor, &mut cli, b"\x03").await;
        write_person_bytes(&mut actor, &mut cli, b"x").await;
        write_person_bytes(&mut actor, &mut cli, b"\x1b[13;2u").await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        let before = actor.terminal.written();
        let from_the_clear = plain_claude_frame("", "");
        read_output(&mut actor, &mut cli, from_the_clear.as_bytes()).await;
        if actor.delivery_can_issue() {
            assert!(matches!(
                actor.pending_delivery.as_ref().map(|write| write.kind),
                Some(DeliveryWrite::Paste)
            ));
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, HEADER);
        }
        assert_eq!(
            actor.terminal.written(),
            before,
            "Shift+Enter adds a line to the person's draft"
        );
        assert!(actor.pending_delivery.is_none());
        assert!(settled.borrow().is_none());
        assert_eq!(actor.terminal.queued(), 0);
    }

    #[tokio::test]
    async fn ordinary_enter_after_a_shown_draft_allows_the_next_paste() {
        let home = facade_base::test_support::TestFolder::new("actor-ordinary-enter-after-draft");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        write_person_bytes(&mut actor, &mut cli, b"x").await;
        let shown = plain_claude_frame("x", "");
        read_output(&mut actor, &mut cli, shown.as_bytes()).await;

        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        actor
            .take_input(Input::Raw(b"\r".to_vec()), actor.run)
            .unwrap();
        actor.let_enter_go();
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, b"\r");
        deliver_once_after_the_person(&mut actor, &mut cli, &settled).await;
    }

    async fn uncertain_clear_waits_through_an_empty_frame(keys: &[u8]) {
        let home = facade_base::test_support::TestFolder::new("actor-clear-key-encoding");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        write_person_bytes(&mut actor, &mut cli, b"x").await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(60),
        );
        let stale = plain_claude_frame("", "");
        cli.write_output(stale.as_bytes()).unwrap();
        actor.terminal.wait_for_queued_output(stale.len()).await;
        write_person_bytes(&mut actor, &mut cli, keys).await;
        read_buffered_frames(&mut actor, stale.len()).await;
        assert!(
            actor.pending_delivery.is_none(),
            "a redraw does not shorten an uncertain edit"
        );
        deliver_once_after_the_person(&mut actor, &mut cli, &settled).await;
    }

    #[tokio::test]
    async fn kitty_ctrl_c_waits_for_inactivity() {
        uncertain_clear_waits_through_an_empty_frame(b"\x1b[99;5u").await;
    }

    #[tokio::test]
    async fn a_ctrl_c_byte_waits_for_inactivity() {
        uncertain_clear_waits_through_an_empty_frame(b"\x03").await;
    }

    async fn pi_shift_tab_holds_for_inactivity(source: DraftInput) {
        let home = facade_base::test_support::TestFolder::new("actor-pi-shift-tab");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "pi").await;
        let border = "─".repeat(80);
        let empty = format!(
            "\x1b[?25h\x1b[?2004h\x1b[1;1H\x1b[K{border}\x1b[3;1H\x1b[K{border}\x1b[2;1H\x1b[K\x1b[7m \x1b[27m\x1b[D"
        );
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Usable,
            "Pi fixture is empty"
        );
        write_composer_keys(&mut actor, &mut cli, source, &["Shift+Tab"], b"\x1b[Z").await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(60),
        );
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        after_quiet(&mut actor).await;
        assert!(
            actor.delivery_can_issue(),
            "Pi's ordinary mode key leaves the complete composer empty"
        );
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
        assert!(settled.borrow().is_none());
    }

    #[tokio::test]
    async fn pi_attach_shift_tab_waits_even_on_an_empty_frame() {
        pi_shift_tab_holds_for_inactivity(DraftInput::Raw).await;
    }

    #[tokio::test]
    async fn pi_structured_shift_tab_waits_even_on_an_empty_frame() {
        pi_shift_tab_holds_for_inactivity(DraftInput::Typed).await;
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
                    crate::messages::number(&kept),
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

    #[tokio::test]
    async fn a_usable_box_times_out_when_the_pty_accepts_an_edit_the_cli_never_reads() {
        let home = facade_base::test_support::TestFolder::new("actor-unread-person-key");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let empty = plain_claude_frame("", "");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

        let before = actor.terminal.written();
        actor.take_keys(Instant::now(), b"x".to_vec(), false);
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        assert_eq!(actor.terminal.written(), before + 1);
        assert_eq!(actor.terminal.queued(), 0);

        // MSG-29. The person's key holds the message, and no box was stored to read.
        let deadline = Instant::now() + Duration::from_secs(2);
        let settled = receive_delivery(&mut actor, &messages, deadline, "a message");
        reach_receipt_deadline(&mut actor, deadline).await;
        let receipt = settled.borrow();
        let Some(Settled::Withdrawn(message)) = receipt.as_ref() else {
            panic!("a paste that never starts is withdrawn");
        };
        assert_eq!(message.delivery.reason, Some(DeliveryFailure::InputUnknown));
        assert_eq!(message.delivery.text_written, TextWritten::None);
        assert_eq!(message.delivery.enter_written, Some(false));
        assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.written(), before + 1);
        assert_eq!(actor.terminal.queued(), 0);
        expect_cli_input(&mut cli, b"x");
    }

    #[tokio::test]
    async fn an_untouched_paste_submits_with_whitespace_left_by_the_person() {
        let home = facade_base::test_support::TestFolder::new("actor-whitespace-before-paste");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let empty = plain_claude_frame("", "");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        write_person_bytes(&mut actor, &mut cli, b"x  ").await;
        let deadline = Instant::now() + Duration::from_secs(20);
        let settled = receive_delivery(&mut actor, &messages, deadline, "a message");
        let human = plain_claude_frame("x  ", "");
        read_output(&mut actor, &mut cli, human.as_bytes()).await;
        assert!(actor.pending_delivery.is_none());
        // MSG-39. Ctrl+U can leave text after the caret: the symbol checks the line.
        write_person_bytes(&mut actor, &mut cli, b"\x15").await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        after_quiet(&mut actor).await;
        issue_message(&mut actor, &mut cli).await;

        let frame = plain_claude_frame("  a message ", "");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        assert!(shown(&actor).contains("  a message"));
        let before = actor.terminal.written();
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
        assert_eq!(actor.terminal.written(), before + 1);
    }

    #[tokio::test]
    async fn the_actor_releases_an_expired_escape_reply_without_other_activity() {
        let home =
            facade_base::test_support::TestFolder::new("actor-idle-query-after-expired-escape");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_unstarted(&home, &messages, "claude", 80, 24);
        let room = Arc::clone(&actor.links.room);
        let (send, commands) = mpsc::channel(4);
        let actor = tokio::spawn(async move {
            actor
                .run(commands, false, false, TerminalColors::default())
                .await;
            actor
        });
        let prefix_written = room.notified();
        tokio::pin!(prefix_written);
        prefix_written.as_mut().enable();
        let (reply, accepted) = oneshot::channel();
        let sent_at = Instant::now();
        send.send(AgentCommand::WriteInput {
            input: Input::Raw(b"\x1b[".to_vec()),
            run: FIRST_RUN,
            reply,
        })
        .await
        .unwrap();
        accepted.await.unwrap().unwrap();
        tokio::time::timeout(Duration::from_secs(5), prefix_written)
            .await
            .unwrap();
        expect_cli_input(&mut cli, b"\x1b[");

        let response_written = room.notified();
        tokio::pin!(response_written);
        response_written.as_mut().enable();
        cli.write_output(b"\x1b[6n").unwrap();
        tokio::time::timeout(Duration::from_secs(10), response_written)
            .await
            .unwrap();
        expect_cli_input(&mut cli, b"\x1b[1;1R");
        assert!(sent_at.elapsed() >= super::super::SLOWEST_DRAW);
        eprintln!(
            "idle reply after {:?}: ESC[, ESC[1;1R; 8 bytes",
            sent_at.elapsed()
        );

        let (reply, quiet) = oneshot::channel();
        send.send(AgentCommand::Quiesce { reply }).await.unwrap();
        quiet.await.unwrap();
        drop(send);
        let actor = actor.await.unwrap();
        assert!(actor.deferred_replies.is_empty());
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.written(), 8);
    }

    async fn pending_reply_at_quiesce(
        home: &Path,
        messages: &Messages,
    ) -> (Actor, TestCli, Instant) {
        let (mut actor, mut cli) = test_actor(home, messages).await;
        write_person_bytes(&mut actor, &mut cli, b"\x1b[").await;
        let due = actor.person.partial_until(Instant::now()).unwrap();
        read_output(&mut actor, &mut cli, b"\x1b[6n").await;
        assert_eq!(actor.terminal.written(), 2);
        assert_eq!(actor.terminal.queued(), 0);
        assert_eq!(actor.deferred_replies, b"\x1b[1;1R");
        assert_eq!(actor.person.pending_escape_deadline(), Some(due));
        (actor, cli, due)
    }

    async fn begin_quiet_command(
        actor: &mut Actor,
        send: &mpsc::Sender<AgentCommand>,
        commands: &mut mpsc::Receiver<AgentCommand>,
    ) -> (oneshot::Receiver<()>, Instant) {
        let (reply, received) = oneshot::channel();
        let deadline = Instant::now() + facade_base::api_v1::daemon::QUIET_TIME;
        send.send(AgentCommand::Quiesce { reply }).await.unwrap();
        assert!(actor.take_command(commands.recv().await.unwrap()).await);
        (received, deadline)
    }

    #[tokio::test]
    async fn quiesce_after_terminal_eof_drops_the_reply_waiting_on_an_escape() {
        let home = facade_base::test_support::TestFolder::new("actor-quiet-closed-escape");
        let (messages, _) = messages();
        let (mut actor, cli, due) = pending_reply_at_quiesce(&home, &messages).await;
        let (send, mut commands) = mpsc::channel(2);

        drop(cli);
        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Closed { .. }));
        actor.take_terminal(event);
        assert!(actor.terminal.is_closed());
        assert!(actor.exit.is_none());

        let before = Instant::now();
        let (mut quiet, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
        let pending = actor.deferred_replies.len();
        let queued = actor.terminal.queued();
        let received = tokio::time::timeout_at(deadline, &mut quiet).await;
        actor.finish_escape(due);
        let after_quiet = quiet.try_recv();
        eprintln!(
            "closed before ProcessExited, quiet={received:?} after {:?}, deferred={pending}, queued={queued}, after_expiry_queued={}, after_expiry_quiet={after_quiet:?}, written={}",
            before.elapsed(),
            actor.terminal.queued(),
            actor.terminal.written()
        );
        assert_eq!(actor.terminal.queued(), 0, "no reply is queued after EOF");
        actor.queue_replies(b"\x1b[1;1R".to_vec());
        assert_eq!(actor.terminal.queued(), 0);
        assert!(actor.deferred_replies.is_empty());
        assert!(
            matches!(received, Ok(Ok(()))),
            "closed PTY quiesces within its budget"
        );
        assert_eq!(actor.terminal.written(), 2);
        assert!(actor.exit.is_none());
    }

    #[tokio::test]
    async fn quiesce_of_an_open_terminal_does_not_wait_for_an_unclassified_escape() {
        let home = facade_base::test_support::TestFolder::new("actor-quiet-pending-escape");
        let (messages, _) = messages();
        let (mut actor, _cli, due) = pending_reply_at_quiesce(&home, &messages).await;
        let (send, mut commands) = mpsc::channel(2);
        let before = Instant::now();
        let (quiet, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
        assert!(deadline < due);
        let received = tokio::time::timeout_at(deadline, quiet).await;
        eprintln!(
            "open and no tail: quiet={received:?} after {:?}, deadline_remaining={:?}, deferred={}, written={}",
            before.elapsed(),
            due.saturating_duration_since(Instant::now()),
            actor.deferred_replies.len(),
            actor.terminal.written()
        );
        assert!(actor.terminal.is_open());
        assert_eq!(actor.terminal.written(), 2);
        assert_eq!(actor.terminal.queued(), 0);
        assert!(
            matches!(received, Ok(Ok(()))),
            "nothing issued waits for the escape tail"
        );
    }

    #[tokio::test]
    async fn quiet_actor_writes_a_timely_escape_tail_before_its_reply() {
        let home = facade_base::test_support::TestFolder::new("actor-quiet-resolved-escape");
        let (messages, _) = messages();
        let (mut actor, mut cli, due) = pending_reply_at_quiesce(&home, &messages).await;
        let (send, mut commands) = mpsc::channel(2);
        let before = Instant::now();
        let (mut first, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
        assert!(deadline < due);
        assert_eq!(first.try_recv(), Ok(()));
        let (reply, accepted) = oneshot::channel();
        send.send(AgentCommand::WriteInput {
            input: Input::Raw(b"I".to_vec()),
            run: FIRST_RUN,
            reply,
        })
        .await
        .unwrap();
        assert!(actor.take_command(commands.recv().await.unwrap()).await);
        accepted.await.unwrap().unwrap();
        assert!(actor.quiet);
        assert!(actor.deferred_replies.is_empty());
        assert_eq!(actor.terminal.written(), 2);
        assert_eq!(actor.terminal.queued(), 7);

        let (mut quiet, deadline) = begin_quiet_command(&mut actor, &send, &mut commands).await;
        assert_eq!(quiet.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, b"I\x1b[1;1R");
        let received = tokio::time::timeout_at(deadline, quiet).await;
        eprintln!(
            "open with a tail: quiet={received:?} after {:?}, written={}, queued={}",
            before.elapsed(),
            actor.terminal.written(),
            actor.terminal.queued()
        );
        assert!(matches!(received, Ok(Ok(()))));
        assert_eq!(actor.terminal.written(), 9);
        assert_eq!(actor.terminal.queued(), 0);
    }

    #[tokio::test]
    async fn an_ordinary_message_is_entered_once() {
        let home = facade_base::test_support::TestFolder::new("actor-unguarded-paste");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let empty = plain_claude_frame("", "");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        let settled = receive_delivery(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
            "a message",
        );
        let before = actor.terminal.written();
        after_quiet(&mut actor).await;
        issue_message(&mut actor, &mut cli).await;
        let pure = plain_claude_frame("a message ", "");
        read_output(&mut actor, &mut cli, pure.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));
        assert_eq!(
            actor.terminal.written() - before,
            (HEADER.len() + BODY.len()) as u64 + 1
        );
    }

    const DELAYED_DRAFT: &str = "my own draft";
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

    /// Advances to `at` in steps of `step` milliseconds and checks that nothing was offered. The
    /// clock stands still from each step's check to its assertion, so that time the machine takes
    /// between them never carries a step past `at`.
    async fn nothing_before(actor: &mut Actor, at: Instant, step: u64) {
        let step = Duration::from_millis(step);
        loop {
            tokio::time::pause();
            if Instant::now() + step > at {
                tokio::time::resume();
                return;
            }
            actor.type_next();
            tokio::time::advance(step).await;
            actor.type_next();
            let offered = pending_delivery_bytes(actor);
            tokio::time::resume();
            assert_eq!(offered, 0, "a byte before the check was due");
        }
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

    /// MSG-39. After the wait for a slow CLI, the person's keys can edit an already written paste.
    /// That draft stays in the box without an automatic submission or erase.
    #[tokio::test]
    async fn a_person_edit_after_the_paste_hold_leaves_the_draft_for_them() {
        let home = facade_base::test_support::TestFolder::new("actor-edits-a-begun-paste");
        let (messages, _) = messages();
        let (mut actor, mut cli, first) = pending_paste_in(&home, &messages).await;
        issue_message(&mut actor, &mut cli).await;
        let hold = actor.typist.paste_hold_until().unwrap();
        let deadline = actor.typist.draft_deadline().unwrap();
        actor
            .take_input(Input::Raw(DELAYED_DRAFT.as_bytes().to_vec()), actor.run)
            .unwrap();
        assert_eq!(actor.terminal.queued(), 0);
        tokio::time::pause();
        tokio::time::advance(hold.saturating_duration_since(Instant::now())).await;
        tokio::time::resume();
        actor.release_held();
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, DELAYED_DRAFT.as_bytes());

        let contents = format!("a message {DELAYED_DRAFT}");
        let edited = plain_claude_frame(&contents, "");
        read_output(&mut actor, &mut cli, edited.as_bytes()).await;
        assert!(shown(&actor).contains(&contents));
        assert_eq!(actor.person.text.line(), Some(DELAYED_DRAFT));
        tokio::time::pause();
        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        tokio::time::resume();
        actor.type_next();
        assert!(first.borrow().is_some());
        assert!(!was_delivered(&first));
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.queued(), 0);
        assert!(shown(&actor).contains(&contents));
        assert_eq!(actor.person.text.line(), Some(DELAYED_DRAFT));

        let second = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(60),
        );
        write_person_bytes(&mut actor, &mut cli, b"\x03").await;
        deliver_once_after_the_person(&mut actor, &mut cli, &second).await;
    }

    /// MSG-29, MSG-39. A synchronized update can stay open long enough for the actor to release the
    /// person's keys before the terminal accepts the first character of the message. The keys reach
    /// the box first. The typist leaves the draft alone and delivers the message exactly once after
    /// the person clears the draft.
    #[tokio::test]
    async fn msg_29_keys_that_reach_the_box_before_the_first_character_hold_the_message() {
        let home = facade_base::test_support::TestFolder::new("actor-keys-before-symbol");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        store_box(&mut actor);
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(60),
        );
        until_offered(&mut actor).await;
        assert!(actor.pending_delivery.is_some());
        read_output(&mut actor, &mut cli, b"\x1b[?2026h").await;
        assert!(!actor.delivery_can_issue());
        let hold = actor.typist.paste_hold_until().unwrap();
        actor
            .take_input(Input::Raw(DELAYED_DRAFT.as_bytes().to_vec()), actor.run)
            .unwrap();
        assert_eq!(actor.terminal.queued(), 0, "the keys wait for the message");
        tokio::time::pause();
        tokio::time::advance(hold.saturating_duration_since(Instant::now())).await;
        tokio::time::resume();
        actor.release_held();
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, DELAYED_DRAFT.as_bytes());
        let drawn = format!("{}\x1b[?2026l", plain_claude_frame(DELAYED_DRAFT, ""));
        read_output(&mut actor, &mut cli, drawn.as_bytes()).await;
        assert!(shown(&actor).contains(DELAYED_DRAFT));
        advance_delivery(&mut actor, 5_000).await;
        until_offered(&mut actor).await;
        assert!(!actor.delivery_can_issue(), "the draft holds the message");
        assert_eq!(actor.terminal.written(), DELAYED_DRAFT.len() as u64);
        assert!(settled.borrow().is_none());

        write_person_bytes(&mut actor, &mut cli, b"\x03").await;
        deliver_once_after_the_person(&mut actor, &mut cli, &settled).await;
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
                let (typing, answer) = Typing::keys(&names).unwrap();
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

    async fn the_earlier_draft_cannot_confirm_the_next_one(source: DraftInput, same_write: bool) {
        let home = facade_base::test_support::TestFolder::new("actor-two-unshown-edits");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        write_composer_keys(&mut actor, &mut cli, source, &["x"], b"x").await;
        if same_write {
            write_composer_keys(&mut actor, &mut cli, source, &["Ctrl+U", "y"], b"\x15y").await;
        } else {
            write_composer_keys(&mut actor, &mut cli, source, &["Ctrl+U"], b"\x15").await;
            write_composer_keys(&mut actor, &mut cli, source, &["y"], b"y").await;
        }
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(60),
        );

        let before = actor.terminal.written();
        for earlier in ["", "x", ""] {
            let frame = plain_claude_frame(earlier, "");
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            if actor.delivery_can_issue() {
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, HEADER);
            }
            assert_eq!(
                actor.terminal.written(),
                before,
                "the second draft has not drawn"
            );
            assert!(
                actor.pending_delivery.is_none(),
                "the second draft has not drawn"
            );
            assert_eq!(actor.terminal.queued(), 0);
            assert!(settled.borrow().is_none());
        }
        let final_draft = plain_claude_frame("y", "");
        read_output(&mut actor, &mut cli, final_draft.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
        assert!(actor.pending_delivery.is_none());
        assert_eq!(actor.terminal.queued(), 0);
        assert_eq!(actor.terminal.written(), before);
        write_composer_keys(&mut actor, &mut cli, source, &["Ctrl+C"], b"\x03").await;
        deliver_once_after_the_person(&mut actor, &mut cli, &settled).await;
    }

    #[tokio::test]
    async fn earlier_raw_frames_do_not_confirm_the_next_draft() {
        for same_write in [false, true] {
            the_earlier_draft_cannot_confirm_the_next_one(DraftInput::Raw, same_write).await;
        }
    }

    #[tokio::test]
    async fn earlier_typed_frames_do_not_confirm_the_next_draft() {
        for same_write in [false, true] {
            the_earlier_draft_cannot_confirm_the_next_one(DraftInput::Typed, same_write).await;
        }
    }

    #[tokio::test]
    async fn an_expired_start_leaves_the_unsent_draft_for_the_person() {
        for (draft, caret) in [("/mcp words", 10), ("/mcp", 2), ("/mcp", 4)] {
            let home = facade_base::test_support::TestFolder::new("actor-startup-unproved-erase");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                actor_readying_tools(&home, messages.delivery_handle()).await;
            write_startup_input(&mut actor, &mut cli, b"/mcp").await;
            actor
                .take_input(Input::Raw(b"x".to_vec()), actor.run)
                .unwrap();

            let deadline = actor.state.start_bound().unwrap();
            tokio::time::pause();
            tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
            actor.feed_own(agy_composer(draft, caret).as_bytes());
            actor.step_start();
            actor.type_next();
            actor.release_held();
            tokio::time::resume();

            assert_eq!(
                read_queued_input(&mut actor, &mut cli).await,
                b"x",
                "no erase is authorized at caret {caret} in {draft:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_startup_panel_releases_keys_after_escape_reaches_the_pty_and_its_pause() {
        close_panel_and_release_keys(false, false).await;
    }

    #[tokio::test]
    async fn a_terminal_status_reply_does_not_complete_a_pending_startup_escape() {
        close_panel_and_release_keys(true, false).await;
    }

    #[tokio::test]
    async fn a_late_escape_receipt_does_not_restart_the_elapsed_key_gap() {
        close_panel_and_release_keys(true, true).await;
    }

    #[tokio::test]
    async fn a_redraw_cannot_replace_the_late_escape_receipt_before_readiness_observes_it() {
        use crate::agent::ESCAPE_DELAY;

        let home = facade_base::test_support::TestFolder::new("actor-close-then-probe");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        echo_startup_command(&mut actor, &mut cli).await;
        write_startup_input(&mut actor, &mut cli, b"\r").await;
        actor.feed_own("\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes());
        actor.step_start();
        actor.type_next();
        assert!(actor.pending_tool_write.is_some());

        let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::ToolWriteIssued { offset, wrote } = event else {
            panic!("the system took the close key");
        };
        actor.take_terminal(TerminalEvent::ToolWriteIssued {
            offset,
            wrote: false,
        });
        if !wrote {
            write_input(&mut actor).await;
        }
        let reached = actor.terminal.written_at().unwrap();
        expect_cli_input(&mut cli, b"\x1b");

        // The CLI redraws its prompt before the actor receives the close key's write event.
        let prompt = agy_composer("\x1b[31mpossible hint\x1b[0m", 0);
        read_output(&mut actor, &mut cli, prompt.as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        assert!(
            actor.typist.types_calls(),
            "the close still awaits its write event"
        );
        assert!(actor.pending_delivery.is_none());

        tokio::time::pause();
        let after_gap = reached + ESCAPE_DELAY + Duration::from_millis(1);
        tokio::time::advance(after_gap.saturating_duration_since(Instant::now())).await;
        let before = actor.state.kept();
        actor.take_terminal(TerminalEvent::Wrote);
        assert!(actor.pending_delivery.is_none());
        actor.step_start();
        assert!(
            !actor.readiness.readies_tools(),
            "an elapsed Escape gap finishes startup"
        );
        assert_eq!(
            actor.state.kept(),
            before,
            "a successful Escape must not turn into a tool-readiness failure"
        );
    }

    async fn close_panel_and_release_keys(with_query: bool, delay_receipt: bool) {
        use crate::agent::ESCAPE_DELAY;

        let home = facade_base::test_support::TestFolder::new("actor-startup-panel-drain");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_readying_tools(&home, messages.delivery_handle()).await;
        echo_startup_command(&mut actor, &mut cli).await;
        write_startup_input(&mut actor, &mut cli, b"\r").await;

        let deadline = actor.state.start_bound().unwrap();
        actor.feed_own("\x1b[2J\x1b[HMCP Servers\r\n\r\n> ✓ facade_facade\r\nesc Exit".as_bytes());
        actor.step_start();
        actor.type_next();
        assert!(actor.pending_tool_write.is_some(), "Escape is pending");
        actor
            .take_input(Input::Raw(b"x".to_vec()), actor.run)
            .unwrap();

        if with_query {
            let query = b"\x1b[5n";
            cli.write_output(query).unwrap();
            actor.terminal.wait_for_queued_output(query.len()).await;
            let read = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(read, TerminalEvent::Read));
            actor.take_terminal(read);
            let reply = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert!(matches!(reply, TerminalEvent::Wrote));
            expect_cli_input(&mut cli, b"\x1b[0n");
            actor.take_terminal(reply);
            assert!(actor.pending_tool_write.is_some());
            assert!(
                actor.typist.types_calls(),
                "the status reply cannot complete the pending Escape"
            );
        }

        // Give Escape to the PTY before the bound and delay the actor's write receipt.
        let issued = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
        let TerminalEvent::ToolWriteIssued { offset, wrote } = issued else {
            panic!("the terminal took the close key before the deadline");
        };
        actor.take_terminal(TerminalEvent::ToolWriteIssued {
            offset,
            wrote: false,
        });
        if !wrote {
            write_input(&mut actor).await;
        }
        let reached = actor.terminal.written_at().unwrap();
        let interval_end = reached + ESCAPE_DELAY;
        tokio::time::pause();
        expect_cli_input(&mut cli, b"\x1b");
        if delay_receipt {
            let after_deadline = deadline + ESCAPE_DELAY * 2;
            tokio::time::advance(after_deadline.saturating_duration_since(Instant::now())).await;
            assert!(Instant::now() >= interval_end);
        }
        actor.step_start();
        actor.release_held();
        assert_eq!(actor.terminal.queued(), 0, "x still waits for the receipt");
        actor.take_terminal(TerminalEvent::Wrote);
        if !delay_receipt && Instant::now() < interval_end {
            let halfway = reached + ESCAPE_DELAY / 2;
            tokio::time::advance(halfway.saturating_duration_since(Instant::now())).await;
            actor.step_start();
            actor.release_held();
            assert_eq!(
                actor.terminal.queued(),
                0,
                "the write's interval is still running"
            );
            tokio::time::advance(interval_end.saturating_duration_since(Instant::now())).await;
        }
        actor.step_start();
        actor.release_held();
        assert_eq!(
            actor.terminal.queued(),
            1,
            "the Escape's interval has elapsed"
        );
        tokio::time::resume();
        write_input(&mut actor).await;
        expect_cli_input(&mut cli, b"x");
    }

    #[tokio::test]
    async fn split_focus_keeps_startup_watching_until_a_persons_key_arrives() {
        let folder = facade_base::test_support::TestFolder::new("actor-startup-passive-focus");
        let (messages, _) = messages();
        let (mut actor, _cli) = actor_with_cli(&folder, messages.delivery_handle()).await;
        let program = crate::catalog::cli(Some("agy"));
        actor.cli = program;
        actor.readiness = Readiness::new(program, &actor.id);
        actor.ready_at = actor
            .readiness
            .begin(Instant::now(), crate::ToolsGiven::Injected, false);
        assert!(actor.readiness.waiting_for_input());

        for fragment in [b"\x1b[".as_slice(), b"I"] {
            actor
                .take_input(Input::Raw(fragment.to_vec()), actor.run)
                .unwrap();
            assert!(actor.readiness.waiting_for_input());
        }
        assert!(actor.pending_delivery.is_none());
        actor
            .take_input(Input::Raw(b"x".to_vec()), actor.run)
            .unwrap();
        assert!(!actor.readiness.waiting_for_input());
        assert!(actor.held.is_empty());
        assert_eq!(actor.terminal.queued(), 4);
    }

    #[tokio::test]
    async fn quiesce_cancels_a_waiting_screen_checkpoint() {
        let home = facade_base::test_support::TestFolder::new("quiesce-checkpoint");
        let (messages, _) = messages();
        let (mut actor, _cli) = test_actor(&home, &messages).await;
        let occupied = actor.screen_mut().queue_checkpoint_for_test();
        assert!(actor.screen().checkpoint_waiting());

        let (reply, quiet) = oneshot::channel();
        assert!(actor.take_command(AgentCommand::Quiesce { reply }).await);
        quiet.await.unwrap();
        drop(occupied);
        assert!(
            !actor.screen().checkpoint_waiting(),
            "TERM-48: quiesce drops its ticket"
        );

        actor.screen_mut().checkpoint_if_due();
        assert!(!actor.screen().checkpoint_waiting());
        assert!(
            !actor.screen().checkpoint_running(),
            "TERM-48: a quiet screen stays out of the queue"
        );
    }

    #[tokio::test]
    async fn a_complete_empty_box_takes_the_next_paste_after_the_input_bound() {
        let home = facade_base::test_support::TestFolder::new("actor-expired-escape-and-empty");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_with_cli(&home, messages.delivery_handle()).await;
        draw_input(&mut actor, "");
        write_person_bytes(&mut actor, &mut cli, b"the person\x27s text").await;
        draw_input(&mut actor, "the person's text");
        write_raw_escape(&mut actor, &mut cli).await;
        actor.person.goes_on(Instant::now());
        write_person_bytes(&mut actor, &mut cli, b"[").await;
        let deadline = Instant::now() + Duration::from_secs(20);
        let settled = queue_a_message(&mut actor, &messages, deadline);
        actor.type_next();
        assert_eq!(pending_delivery_bytes(&actor), 0);

        tokio::time::pause();
        let now = Instant::now();
        let classify_by = actor.person.partial_until(now).unwrap();
        tokio::time::advance(classify_by - now).await;
        actor.type_next();
        assert_eq!(
            pending_delivery_bytes(&actor),
            0,
            "the screen still shows a draft"
        );
        tokio::time::resume();
        read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        // MSG-33. Escape leaves an uncertain line: the symbol checks it on a quiet screen.
        after_quiet(&mut actor).await;

        let expected = HEADER;
        assert_eq!(
            pending_delivery_bytes(&actor),
            expected.len(),
            "the expired prefix cannot hold the next paste"
        );
        write_input(&mut actor).await;
        let mut input = [0; 32];
        let mut read = 0;
        while read < expected.len() {
            let n = cli.read_input(&mut input[read..]).unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(&input[..read], expected);
        assert!(settled.borrow().is_none());
    }

    #[tokio::test]
    async fn a_standalone_escape_invalidates_automatic_cleanup_without_an_enter() {
        let home = facade_base::test_support::TestFolder::new("actor-escape-disowns-draft");
        let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
        let deadline = actor
            .typist
            .draft_deadline()
            .expect("the paste has a deadline");
        write_raw_escape(&mut actor, &mut cli).await;
        // The CLI leaves the draft visible and the person sends no more input.
        tokio::time::pause();
        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        actor.type_next();
        assert_eq!(
            actor.terminal.queued(),
            0,
            "an Escape that reached the CLI must invalidate automatic cleanup"
        );
        let result = settled.borrow();
        let Some(Settled::Kept(message)) = result.as_ref() else {
            panic!("the deadline settles delivery: {result:?}");
        };
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
    }

    async fn escape_around_a_menu(
        home: &Path,
        menu_first: bool,
    ) -> (Actor, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli, settled) = draft_after_its_hold(home).await;
        let menu = synchronized(&claude_trust_frame(false));
        if menu_first {
            read_output(&mut actor, &mut cli, menu.as_bytes()).await;
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
        }
        write_raw_escape(&mut actor, &mut cli).await;
        assert!(actor.person.lone_escape());
        // A complete repaint after the key's write provides the menu-side evidence.
        read_output(&mut actor, &mut cli, menu.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );

        // The CLI shows a menu when the Escape is classified, then redraws the same draft.
        tokio::time::pause();
        let now = Instant::now();
        if let Some(until) = actor.person.partial_until(now) {
            tokio::time::advance(until - now).await;
        }
        actor.type_next();
        assert!(!actor.person.lone_escape());
        if menu_first {
            assert!(settled.borrow().is_none(), "Escape answered the menu");
        } else {
            // MSG-39. The Escape edited the draft: the message stops, unconfirmed.
            assert_unconfirmed_paste(&settled, false);
        }
        let draft = format!("\x1b[?25h{}", plain_claude_frame("a message", ""));
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        assert!(shown(&actor).contains("a message"));
        actor.type_next();
        (actor, settled)
    }

    #[tokio::test]
    async fn a_menu_redrawn_after_escape_cannot_hide_a_composer_edit() {
        let home = facade_base::test_support::TestFolder::new("actor-escape-before-menu");
        let (actor, settled) = escape_around_a_menu(&home, false).await;
        assert!(
            !actor.typist.owns_draft(),
            "the earlier Escape touched the draft"
        );
        let result = settled.borrow();
        let Some(Settled::Kept(message)) = result.as_ref() else {
            panic!("the deadline settles delivery: {result:?}");
        };
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
    }

    #[tokio::test]
    async fn an_escape_into_a_visible_menu_keeps_the_paste_under_care() {
        let home = facade_base::test_support::TestFolder::new("actor-menu-before-escape");
        let (actor, _) = escape_around_a_menu(&home, true).await;
        assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
        assert!(actor.typist.occupies_input(), "the menu took the Escape");
    }

    /// The keys of a key call for `name`.
    fn key_call(name: &str) -> Input {
        Input::Typed(Typing::keys(&[name.into()]).unwrap().0)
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

    /// The paste goes in and the CLI shows it as `shown`: it gets its Enter.
    async fn submit_over(
        actor: &mut Actor,
        cli: &mut TestCli,
        settled: &watch::Receiver<Option<Settled>>,
        shown: &str,
    ) {
        issue_message(actor, cli).await;
        read_output(actor, cli, plain_claude_frame(shown, "").as_bytes()).await;
        write_automatic_submission(actor, cli).await;
        read_output(actor, cli, plain_claude_frame("", "").as_bytes()).await;
        advance_delivery(actor, 200).await;
        assert!(was_delivered(settled), "{shown}");
    }

    /// When a message comes, against the keys whose text shows late.
    #[derive(Clone, Copy, Debug)]
    enum Arrival {
        DuringTheEdit,
        AfterTheEdit,
    }

    /// Keys that can bring earlier text back: the person's bytes, and a key call's name.
    const RECALL_KEYS: [(&[u8], &str); 5] = [
        (b"\x1b[A", "Up"),
        (b"\x1b[B", "Down"),
        (b"\t", "Tab"),
        (b"\x0e", "Ctrl+N"),
        (b"\x10", "Ctrl+P"),
    ];

    fn recall_key(person: bool, (bytes, name): (&'static [u8], &str)) -> (Input, &'static [u8]) {
        let keys = if person {
            Input::Raw(bytes.to_vec())
        } else {
            key_call(name)
        };
        (keys, bytes)
    }

    #[tokio::test]
    async fn text_a_recall_key_brings_back_late_is_never_submitted() {
        // MSG-33. The earlier text shows only after the message's symbol went in: the symbol lands
        // beside it and is taken back, and the text gets no Enter, whether the message came during
        // the edit or just after it stopped.
        for key in RECALL_KEYS {
            for (person, arrival) in [
                (true, Arrival::DuringTheEdit),
                (true, Arrival::AfterTheEdit),
                (false, Arrival::DuringTheEdit),
                (false, Arrival::AfterTheEdit),
            ] {
                let case = format!("{} person={person} {arrival:?}", key.1);
                let home = facade_base::test_support::TestFolder::new("actor-recall-late");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                draw_input(&mut actor, "");
                press(&mut actor, &mut cli, recall_key(person, key), None).await;
                let deadline = Instant::now() + Duration::from_secs(60);
                let during = matches!(arrival, Arrival::DuringTheEdit)
                    .then(|| receive_delivery(&mut actor, &messages, deadline, "a message"));
                // MSG-29. The symbol goes once the person's key is 2.5 seconds old.
                type_after(&mut actor, Duration::from_millis(2_500)).await;
                let settled = during.unwrap_or_else(|| {
                    receive_delivery(&mut actor, &messages, deadline, "a message")
                });
                until_offered(&mut actor).await;
                assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{case}");
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, HEADER);
                let shown = "an earlier prompt";
                let with_symbol = format!("{shown}a");
                read_output(
                    &mut actor,
                    &mut cli,
                    plain_claude_frame(&with_symbol, "").as_bytes(),
                )
                .await;
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, b"\x7f");
                read_output(
                    &mut actor,
                    &mut cli,
                    plain_claude_frame(shown, "").as_bytes(),
                )
                .await;
                let written = actor.terminal.written();
                reach_receipt_deadline(&mut actor, deadline).await;
                assert!(actor.pending_delivery.is_none(), "{case}: no Enter");
                assert_eq!(actor.terminal.written(), written, "{case}");
                assert_eq!(actor.terminal.queued(), 0, "{case}");
                assert!(
                    crate::agent::reading::visible(actor.screen().screen()).contains(shown),
                    "{case}"
                );
                // The row does not show what it showed before the symbol: the symbol may still be
                // there for all the screen tells, a partial write.
                let receipt = settled.borrow();
                let Some(Settled::Kept(message)) = receipt.as_ref() else {
                    panic!("{case}: {receipt:?}");
                };
                assert_eq!(
                    message.delivery.reason,
                    Some(DeliveryFailure::InputDraft),
                    "{case}"
                );
                assert_eq!(
                    message.delivery.text_written,
                    TextWritten::Partial,
                    "{case}"
                );
                assert_eq!(message.delivery.enter_written, Some(false), "{case}");
            }
        }
    }

    async fn draft_after_split_focus(
        home: &Path,
        menu_between: bool,
        tail: &[u8],
    ) -> (Actor, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli, settled) = draft_after_its_hold(home).await;
        let deadline = actor
            .typist
            .draft_deadline()
            .expect("the paste has a deadline");
        write_raw_escape(&mut actor, &mut cli).await;
        if menu_between {
            actor.person.goes_on(Instant::now());
            let menu = synchronized(&claude_trust_frame(false));
            read_output(&mut actor, &mut cli, menu.as_bytes()).await;
            assert_eq!(
                actor.read_screen_input().info.state,
                InputState::Interaction
            );
        }
        assert!(actor.person.lone_escape());
        // The terminal completes the report within the Escape interval.
        actor.person.goes_on(Instant::now());
        actor
            .take_input(Input::Raw(tail.to_vec()), actor.run)
            .unwrap();
        write_input(&mut actor).await;
        let mut bytes = vec![0; tail.len()];
        let mut read = 0;
        while read < bytes.len() {
            let n = cli.read_input(&mut bytes[read..]).unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(bytes, tail);
        assert!(!actor.person.lone_escape());

        tokio::time::pause();
        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        if menu_between {
            let draft = format!("\x1b[?25h{}", plain_claude_frame("a message", ""));
            read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        }
        assert!(shown(&actor).contains("a message"));
        actor.type_next();
        (actor, settled)
    }

    #[tokio::test]
    async fn a_fragmented_focus_report_keeps_an_expired_own_draft_under_care() {
        let home = facade_base::test_support::TestFolder::new("actor-focus-and-expired-draft");
        let (actor, _) = draft_after_split_focus(&home, false, b"[I").await;
        assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
        assert!(
            actor.typist.occupies_input(),
            "the paste is still the typist's"
        );
    }

    #[tokio::test]
    async fn a_split_focus_report_with_a_menu_between_its_bytes_keeps_the_paste() {
        let home = facade_base::test_support::TestFolder::new("actor-focus-across-menu");
        let (actor, _) = draft_after_split_focus(&home, true, b"[I").await;
        assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
        assert!(
            actor.typist.occupies_input(),
            "the paste is still the typist's"
        );
    }

    #[tokio::test]
    async fn a_personal_edit_after_a_split_focus_report_disowns_the_paste() {
        let home = facade_base::test_support::TestFolder::new("actor-edit-after-split-focus");
        let (actor, settled) = draft_after_split_focus(&home, false, b"[Ix").await;
        assert_eq!(actor.terminal.queued(), 0);
        // What the failed paste left stays in the input until the person's Enter takes it over.
        assert!(!actor.typist.owns_draft());
        let result = settled.borrow();
        let Some(Settled::Kept(message)) = result.as_ref() else {
            panic!("the deadline settles delivery: {result:?}");
        };
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
    }

    #[tokio::test]
    async fn an_unclassified_escape_at_the_deadline_keeps_the_paste_under_care() {
        let home = facade_base::test_support::TestFolder::new("actor-focus-pending-at-deadline");
        let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
        let deadline = actor
            .typist
            .draft_deadline()
            .expect("the paste has a deadline");
        tokio::time::pause();
        let just_before = deadline - Duration::from_secs(1);
        tokio::time::advance(just_before.saturating_duration_since(Instant::now())).await;
        tokio::time::resume();
        write_raw_escape(&mut actor, &mut cli).await;
        actor.person.goes_on(Instant::now());
        write_person_bytes(&mut actor, &mut cli, b"[").await;
        assert!(actor.person.partial_until(deadline).is_some());

        tokio::time::pause();
        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        actor.type_next();
        assert_eq!(actor.terminal.queued(), 0);
        assert!(matches!(
            settled.borrow().as_ref(),
            Some(Settled::Kept(message))
                if message.delivery.reason == Some(DeliveryFailure::SubmissionUnconfirmed)
        ));

        tokio::time::resume();
        actor.take_input(Input::Raw(vec![b'I']), actor.run).unwrap();
        write_input(&mut actor).await;
        let mut tail = [0];
        assert_eq!(cli.read_input(&mut tail).unwrap(), 1);
        assert_eq!(tail, [b'I']);
        actor.type_next();
        assert_eq!(pending_delivery_bytes(&actor), 0, "nothing is erased");
        assert!(
            actor.typist.occupies_input(),
            "the paste is still the typist's"
        );
    }

    #[tokio::test]
    async fn an_expired_escape_sequence_disowns_the_old_paste() {
        let home = facade_base::test_support::TestFolder::new("actor-expired-escape-and-draft");
        let (mut actor, mut cli, settled) = draft_after_its_hold(&home).await;
        let deadline = actor.typist.draft_deadline().unwrap();
        write_person_bytes(&mut actor, &mut cli, b"\x1b[").await;

        tokio::time::pause();
        let now = Instant::now();
        let classify_by = actor.person.partial_until(now).unwrap();
        assert!(classify_by < deadline);
        tokio::time::advance(deadline - now).await;
        actor.type_next();
        assert_eq!(actor.terminal.queued(), 0);
        assert!(matches!(
            settled.borrow().as_ref(),
            Some(Settled::Kept(message))
                if message.delivery.reason == Some(DeliveryFailure::SubmissionUnconfirmed)
        ));

        tokio::time::resume();
        write_person_bytes(&mut actor, &mut cli, b"I").await;
        assert_eq!(
            actor.terminal.queued(),
            0,
            "a late tail does not restore ownership"
        );
    }
}
