//! The actor task: it owns the terminal, the logged screen, the state, the status glyph, the
//! typist, the viewers and the start of each run, and passes what one of them learns to the others.
//! None of them calls another.
//!
//! The status is shared with the handles under a leaf lock. Only the actor changes it once it runs,
//! and only here are its changes reported: at once for a start, an exit and a CLI that waits for
//! the person or reports an error, otherwise batched.

mod delivery;
mod end;
mod enter;
mod keys;
mod output;
mod report;
mod start;
mod viewers;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use facade_base::api_v1::Size;
use facade_base::process::{ProcessExit, ProcessIdentity, ProcessState};
use facade_base::system::{SYSTEM, System};
use facade_base::test_points::gate_for_test;
use facade_base::{
    model::agent::Stopper,
    model::terminal::{DEFAULT_TERMINAL_SIZE, TerminalColors},
};
use facade_kernel::interface::{Cli, typing};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::card::CardReader;
use super::enter::{SentEnters, TypedLine};
use super::glyph::Glyph;
use super::person::{HeldEnter, PersonKeys};
use super::readiness::Readiness;
use super::screen::LoggedScreen;
use super::startup_diagnostic::StartupDiagnostic;
use super::state::{Kept, StateTracker, UnknownHold, keep, state_file};
use super::terminal::{CheckedInput, Terminal, TerminalWait};
use super::typist::input_gate::InputGate;
use super::typist::{MessageTyping, Typist};
use super::viewers::{ViewKind, ViewerRequest, Viewers};
use super::{
    ActorStart, AgentCommand, FIRST_RUN, Inspection, ScreenStart, Shared, StartSlot,
    ToolsConnections,
};
use crate::runtime::events::Reporter;
use crate::runtime::events::RunId;

use delivery::{PendingDelivery, PendingToolWrite};
use keys::HeldInput;
#[cfg(feature = "perf")]
use keys::KeyEcho;
use viewers::SizeRequest;

/// How long size, title and state changes wait to go out together.
const PUBLISH_DELAY: Duration = Duration::from_millis(200);

/// The most output read at once from a terminal nobody read: before removal, and after recovery.
const MAX_DRAIN_BYTES: usize = 4 * 1024 * 1024;
/// How long a run's last output may take to arrive once its exit is known.
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
/// The interval for coalescing output before reading the CLI's screen status.
const SCREEN_STATUS_DELAY: Duration = Duration::from_millis(200);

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

/// How the actor's first run begins.
enum Begins {
    /// A new run. Facade Framework may answer the CLI's trust prompt only if `allow_auto_trust` is
    /// `true`.
    New { allow_auto_trust: bool },
    /// A recovered run, which may still be in progress or may have ended. Facade Framework never
    /// answers its trust prompt.
    Recovered,
}

/// Builds the actor from `start` and runs it on its own task.
pub(super) fn spawn(
    start: ActorStart,
    links: Links,
    commands: mpsc::Receiver<AgentCommand>,
) -> anyhow::Result<()> {
    let colors = start.colors;
    let begins = match start.screen {
        ScreenStart::New(_) => Begins::New {
            allow_auto_trust: start.allow_auto_trust,
        },
        ScreenStart::Recovered { .. } | ScreenStart::Released => Begins::Recovered,
    };
    let recovered = matches!(begins, Begins::Recovered);
    let mut actor = new_actor(start, links, recovered)?;
    // The status shows the state from the start.
    actor.record_state();
    tokio::spawn(async move {
        actor.run(commands, begins, colors).await;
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
        folder: state.folder,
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
        sent_enters: SentEnters::default(),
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
    /// The folder containing the agent's screen files and saved state.
    folder: PathBuf,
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
    sent_enters: SentEnters,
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
        begins: Begins,
        colors: TerminalColors,
    ) {
        Box::pin(self.begin(begins, colors)).await;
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

    /// Sets the screen up, starts keeping the state's facts, and takes up a run that is under way.
    async fn begin(&mut self, begins: Begins, colors: TerminalColors) {
        let recovered = matches!(begins, Begins::Recovered);
        let (cols, rows) = {
            let record = self.links.shared.record.lock().unwrap();
            (
                record.status.cols.unwrap_or(DEFAULT_TERMINAL_SIZE.0),
                record.status.rows.unwrap_or(DEFAULT_TERMINAL_SIZE.1),
            )
        };
        let folder = self.folder.clone();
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
        if let Begins::New { allow_auto_trust } = begins
            && self.exit.is_none()
        {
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
            self.screen_mut().mark_input_boundary();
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
        self.keeping = Some(tokio::spawn(keep(state_file(&self.folder), changes)));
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
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;
    use std::sync::mpsc as std_mpsc;
    use std::time::SystemTime;

    use facade_base::model::agent::ManagedAgentState;
    use facade_base::model::error::ErrorBody;
    use facade_base::model::message::{DeliveryFailure, DeliveryStatus, Sender};
    use facade_base::terminal::{PtyMaster, TestCli, test_terminal};
    use facade_kernel::interface::input_box::{Shape, new_symbol};

    use super::*;
    use crate::runtime::agent::state::Kept;
    use crate::runtime::agent::terminal::TerminalEvent;
    use crate::runtime::agent::typist::{DeliveryWrite, MessageTyping, Typing, TypingAnswer};
    use crate::runtime::agent::viewers::{self, ViewerSnapshot, viewer_channel};
    use crate::runtime::agent::{
        AgentHandle, Input, InputRejection, MAX_QUEUED_COMMANDS, SLOWEST_DRAW, StateStart, Status,
        Submission, screen as screen_log, spawn,
    };
    use crate::runtime::events::Events;
    use crate::runtime::ledger::Ledger;
    use crate::runtime::runs::ToolsGiven;
    use crate::runtime::test_support::ledger::{
        Messages, RESPONSE_GRACE, Settled, message, messages, number, post_new,
    };

    /// A message is ready to paste, and the test controls the terminal afterward.
    pub(super) async fn pending_paste(
        folder: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (messages, _) = messages();
        pending_paste_in(folder, &messages).await
    }

    pub(super) async fn test_actor(folder: &Path, messages: &Messages) -> (Actor, TestCli) {
        test_actor_for(folder, messages, "claude").await
    }

    pub(super) async fn test_actor_for(
        folder: &Path,
        messages: &Messages,
        rule: &str,
    ) -> (Actor, TestCli) {
        test_actor_sized(folder, messages, rule, 80, 24).await
    }

    pub(super) async fn test_actor_sized(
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

    pub(super) fn test_actor_unstarted(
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
            allow_auto_trust: false,
            launch_command: None,
            deliveries: messages.delivery_handle(),
            state: StateStart {
                trust_note: None,
                tools_config: None,
                folder: folder.to_owned(),
                kept: Kept::read(folder),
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
    pub(super) fn reports(actor: &mut Actor) -> Events {
        let (reporter, events) = Reporter::new(RunId(actor.run));
        actor.links.events = reporter;
        events
    }

    /// The status as clients see it, where the actor reported a change since the last call.
    pub(super) fn published(actor: &Actor, events: &mut Events) -> Option<Status> {
        events.next_now().map(|_| actor.links.shared.show())
    }

    /// The output records of a screen log, in order.
    pub(super) fn recorded_output(log: &'static [u8]) -> Vec<&'static [u8]> {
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

    pub(super) async fn pending_paste_in(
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

    pub(super) fn queue_test_delivery(actor: &mut Actor, number: u64, time_left: Duration) {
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

    pub(super) async fn actor_with_cli(
        folder: &Path,
        deliveries: Arc<dyn Ledger>,
    ) -> (Actor, TestCli) {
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
            allow_auto_trust: false,
            launch_command: None,
            deliveries,
            state: StateStart {
                trust_note: None,
                tools_config: None,
                folder: folder.to_owned(),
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
    pub(super) async fn waiting_for_the_paste_frame(
        folder: &Path,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (messages, _) = messages();
        waiting_for_the_paste_frame_in(folder, &messages).await
    }

    pub(super) async fn waiting_for_the_paste_frame_in(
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
    pub(super) async fn next_run(actor: &mut Actor) -> TestCli {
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

    pub(super) fn queue_a_message(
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
    pub(super) fn store_box(actor: &mut Actor) {
        draw_input(actor, "");
        let before = actor.screen().frame();
        draw_input(actor, "a");
        let now = actor.screen().frame();
        let (row, cell) = new_symbol(&before, &now, "a").expect("the symbol shows");
        actor.typist.stored = Some(Shape::learn(&now, row, cell));
        draw_input(actor, "");
    }

    pub(super) fn draw_input(actor: &mut Actor, draft: &str) {
        let event = actor
            .terminal
            .replay_read(plain_claude_frame(draft, "").as_bytes());
        actor.take_terminal(event);
        actor.input_drawn_at = Some(Instant::now());
    }

    pub(super) async fn next_input_or_output(
        actor: &mut Actor,
        wait: TerminalWait,
    ) -> TerminalEvent {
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
    pub(super) async fn until_offered(actor: &mut Actor) {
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
    pub(super) fn hold_clock() -> (std::sync::mpsc::Sender<()>, tokio::task::JoinHandle<()>) {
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

    pub(super) async fn issue_delivery(actor: &mut Actor) {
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

    pub(super) async fn write_input(actor: &mut Actor) {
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

    pub(super) async fn read_output(actor: &mut Actor, cli: &mut TestCli, bytes: &[u8]) {
        // A macOS PTY can fill after 1 KiB while this task is also its only reader.
        for part in bytes.chunks(1024) {
            cli.write_output(part).unwrap();
            read_buffered_frames(actor, part.len()).await;
        }
    }

    pub(super) fn synchronized(frame: &str) -> String {
        format!("\x1b[?2026h{frame}\x1b[?2026l")
    }

    pub(super) async fn read_buffered_frames(actor: &mut Actor, left: usize) {
        read_to(actor, actor.terminal.output_position() + left as u64).await;
    }
    pub(super) async fn read_to(actor: &mut Actor, end: u64) {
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

    pub(super) fn pending_delivery_bytes(actor: &Actor) -> usize {
        actor
            .pending_delivery
            .as_ref()
            .map_or(0, |intent| intent.write.len())
    }

    pub(super) fn was_delivered(settled: &watch::Receiver<Option<Settled>>) -> bool {
        matches!(
            settled.borrow().as_ref(),
            Some(Settled::Kept(message)) if message.delivery.status == DeliveryStatus::Success
        )
    }

    pub(super) fn shown(actor: &Actor) -> String {
        crate::runtime::agent::reading::visible(actor.screen().screen())
    }
    pub(super) async fn advance_delivery(actor: &mut Actor, ms: u64) {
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

    pub(super) async fn write_automatic_submission(actor: &mut Actor, cli: &mut TestCli) {
        actor.type_next();
        advance_delivery(actor, 200).await;
        issue_delivery(actor).await;
        expect_cli_input(cli, b"\r");
    }

    pub(super) async fn reach_receipt_deadline(actor: &mut Actor, deadline: Instant) {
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
    pub(super) async fn person_enter(actor: &mut Actor, cli: &mut TestCli) {
        actor.take_keys(Instant::now(), vec![b'\r'], false);
        actor.let_enter_go();
        write_input(actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(cli, b"\r");
    }

    pub(super) async fn write_person_bytes(actor: &mut Actor, cli: &mut TestCli, bytes: &[u8]) {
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

    pub(super) fn expect_cli_input(cli: &mut TestCli, bytes: &[u8]) {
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

    pub(super) const BLOCKED: &[u8] = b"\x1b]7501;state=blocked:kind=question\x07";

    pub(super) const IDLE: &str = "\x1b]7501;state=idle\x07";
    pub(super) const MENU: &str = "\x1b[2J\x1b[H\x1b[?25l Accessing workspace:\r\n\r\n /work/probe\r\n\r\n \
                        Quick safety check: Is this a project you created or one you trust?\r\n\r\n \
                        ❯ No, exit\r\n   Yes, I trust this folder\r\n\r\n Enter to confirm · Esc to cancel";

    pub(super) async fn draft_after_its_hold(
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

    pub(super) async fn write_raw_escape(actor: &mut Actor, cli: &mut TestCli) {
        actor.take_input(Input::Raw(vec![0x1b]), actor.run).unwrap();
        write_input(actor).await;
        let mut key = [0];
        assert_eq!(cli.read_input(&mut key).unwrap(), 1);
        assert_eq!(key, [0x1b]);
        assert!(actor.held_enter.is_none() && actor.sent_enters.is_empty());
    }

    pub(super) async fn read_queued_input(actor: &mut Actor, cli: &mut TestCli) -> Vec<u8> {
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

    pub(super) fn receive_delivery(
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

    pub(super) fn assert_unconfirmed_paste(
        settled: &watch::Receiver<Option<Settled>>,
        enter_written: bool,
    ) {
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

    pub(super) const HEADER: &[u8] = b"\x1b[200~a\x1b[201~";
    pub(super) const BODY: &[u8] = b"\x1b[200~ message \x1b[201~";
    pub(super) async fn send_body(actor: &mut Actor, cli: &mut TestCli, frame: &str) {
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
    pub(super) async fn issue_message(actor: &mut Actor, cli: &mut TestCli) {
        issue_delivery(actor).await;
        send_body(actor, cli, &plain_claude_frame("a", "")).await;
        expect_cli_input(cli, BODY);
    }

    #[derive(Clone, Copy)]
    pub(super) enum DraftInput {
        Raw,
        Typed,
    }

    /// When the next message may begin, once the typist watches the input: the person's last
    /// key is 2.5 seconds old (MSG-29) and the input was still for 200 ms (MSG-33).
    pub(super) fn typing_at(actor: &mut Actor) -> Instant {
        actor.type_next();
        let key = actor.person.last_key().map(|key| key + SLOWEST_DRAW);
        let quiet = actor
            .typist
            .quiet_at()
            .expect("the typist watches the input");
        key.into_iter().chain([quiet]).max().unwrap()
    }

    /// Waits out the person's last key (MSG-29) and the input's stillness (MSG-33).
    pub(super) async fn after_quiet(actor: &mut Actor) {
        let end = typing_at(actor);
        type_after(actor, end.saturating_duration_since(Instant::now())).await;
    }

    pub(super) async fn deliver_once_after_the_person(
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
            actor.sent_enters.len(),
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

    pub(super) async fn write_composer_keys(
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
    pub(super) async fn press(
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

    pub(super) async fn type_after(actor: &mut Actor, wait: Duration) {
        tokio::time::pause();
        tokio::time::advance(wait).await;
        actor.type_next();
        tokio::time::resume();
    }

    /// A folder for one test's store and screens.
    pub(super) fn home(test: &str) -> facade_base::test_support::TestFolder {
        facade_base::test_support::TestFolder::new(&format!("actor-{test}"))
    }

    /// The CLI's side of a test terminal: what it writes goes out at once, and what reaches it is
    /// read on a thread of its own, so that a test waits for it for a time. The thread reads only
    /// as many bytes as the test asked for, so the rest stays in the terminal, as with a CLI that
    /// reads no more.
    pub(super) struct Cli {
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
        pub(super) fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.side.write_output(bytes)
        }

        /// What reached the CLI within `time`, at most `count` bytes.
        pub(super) fn reads_within(&mut self, count: usize, time: Duration) -> Vec<u8> {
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
        pub(super) fn read_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
            let read = self.reads_within(buf.len(), Duration::from_secs(5));
            if read.len() < buf.len() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf.copy_from_slice(&read);
            Ok(())
        }

        /// The terminal size the CLI sees.
        pub(super) fn size(&self) -> (u16, u16) {
            self.side.size()
        }
    }

    /// An agent's actor on a test terminal whose CLI side the test plays.
    pub(super) struct Harness {
        pub(super) handle: AgentHandle,
        pub(super) cli: Cli,
        pub(super) dir: PathBuf,
        /// The messages the actor delivers from.
        pub(super) messages: Arc<Messages>,
    }

    /// The status of an agent whose CLI, process 1, has shown no state yet.
    pub(super) fn record(
        process: ProcessState,
        exit: Option<ProcessExit>,
        cols: u16,
        rows: u16,
    ) -> Status {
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
        pub(super) fn start(
            home: &Path,
            status: Status,
            screen: impl FnOnce(PathBuf) -> ScreenStart,
        ) -> Harness {
            Harness::start_after_output(home, status, b"", screen)
        }

        /// Starts an actor for a CLI that wrote `output` while no daemon read its terminal.
        pub(super) fn start_after_output(
            home: &Path,
            status: Status,
            output: &[u8],
            screen: impl FnOnce(PathBuf) -> ScreenStart,
        ) -> Harness {
            Harness::start_by_rule(home, status, output, None, screen)
        }

        /// Starts an actor for an agent started by CLI rule `rule`, whose CLI wrote `output` while
        /// no daemon read its terminal.
        pub(super) fn start_by_rule(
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
        pub(super) fn start_kept(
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
                folder: dir.clone(),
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
                allow_auto_trust,
                launch_command: None,
                deliveries: messages.delivery_handle(),
                state,
            };
            let handle = spawn(start, rx, tx, Reporter::new(RunId(FIRST_RUN)).0).unwrap();
            Harness {
                handle,
                cli,
                dir,
                messages,
            }
        }

        pub(super) async fn text(&self) -> Vec<String> {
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

        pub(super) async fn shows(&self, wanted: &str, within: Duration) -> bool {
            let until = Instant::now() + within;
            while Instant::now() < until {
                if self.text().await.iter().any(|line| line.contains(wanted)) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            false
        }

        pub(super) async fn type_bytes(&self, bytes: &[u8]) -> Result<(), InputRejection> {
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
        pub(super) async fn type_call(
            &self,
            typing: Typing,
        ) -> Result<TypingAnswer, InputRejection> {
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
        pub(super) fn cli_reads(&mut self, count: usize) -> Vec<u8> {
            self.cli_reads_within(count, Duration::from_secs(5))
        }

        /// What the CLI reads within `time`, at most `count` bytes.
        pub(super) fn cli_reads_within(&mut self, count: usize, time: Duration) -> Vec<u8> {
            self.cli.reads_within(count, time)
        }

        /// Writes CLI output that turns on terminal modes, then waits until the actor parsed it.
        pub(super) async fn cli_sets_modes(&mut self, modes: &[u8]) {
            self.cli.write_all(modes).unwrap();
            self.cli.write_all(b"MODES SET").unwrap();
            assert!(self.shows("MODES SET", Duration::from_secs(5)).await);
        }

        /// The terminal size the CLI sees.
        pub(super) fn cli_size(&self) -> (u16, u16) {
            self.cli.size()
        }

        /// Recovers a copy of the agent folder. Call only while the actor cannot append records and
        /// the checkpoint writer is paused.
        pub(super) fn recovered_from_copy(&self) -> (Vec<String>, (u16, u16)) {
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
        pub(super) async fn stop(self) -> PathBuf {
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
    pub(super) async fn answered(answer: TypingAnswer) -> Result<(), ErrorBody> {
        tokio::time::timeout(Duration::from_secs(5), answer)
            .await
            .expect("the call is answered")
            .expect("the typist answers")
    }

    /// The screen and size recovered from `dir`.
    pub(super) fn recovered(dir: &Path) -> (Vec<String>, (u16, u16)) {
        let recovered = screen_log::recover_screen(dir, "a1", None, None, false, &|| {});
        (
            recovered.screen.text(100),
            (recovered.screen.cols(), recovered.screen.rows()),
        )
    }

    /// A test terminal whose CLI side the test plays, as a resumed run's terminal.
    pub(super) fn raw_terminal(cols: u16, rows: u16) -> (PtyMaster, Cli) {
        let (master, cli) = test_terminal(cols, rows).unwrap();
        (master, Cli::new(cli))
    }

    pub(super) fn exit_with(code: i32) -> ProcessExit {
        ProcessExit {
            code: Some(code),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        }
    }

    impl Harness {
        pub(super) async fn send(&self, command: AgentCommand) {
            self.handle.mailbox().send(command).await.unwrap();
        }

        /// Ends run `run` and waits until viewers were told.
        pub(super) async fn end_run(&self, run: u64, code: i32) {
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

        pub(super) async fn prepare_restart(&self, run: u64, cols: u16, rows: u16) {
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

        pub(super) async fn install(&self, run: u64, master: PtyMaster) -> Status {
            self.install_given(run, master, ToolsGiven::NotInjected)
                .await
        }

        /// Installs run `run` on `master`, its CLI given Facade Framework's tools as `tools` says.
        pub(super) async fn install_given(
            &self,
            run: u64,
            master: PtyMaster,
            tools: ToolsGiven,
        ) -> Status {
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

        pub(super) async fn type_for(&self, run: u64, bytes: &[u8]) -> Result<(), InputRejection> {
            let (reply, taken) = oneshot::channel();
            self.send(AgentCommand::WriteInput {
                input: Input::Raw(bytes.to_vec()),
                run,
                reply,
            })
            .await;
            taken.await.unwrap()
        }

        pub(super) async fn round_trip(&self) {
            self.inspect().await;
        }

        pub(super) async fn inspect(&self) -> Inspection {
            let (reply, answered) = oneshot::channel();
            self.send(AgentCommand::Inspect { reply }).await;
            answered.await.unwrap()
        }

        pub(super) async fn watch_screen(
            &self,
            viewer: u64,
        ) -> (ViewerSnapshot, viewers::ViewerReceiver) {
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
    pub(super) fn claude(home: &Path, allow_auto_trust: bool) -> Harness {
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
    pub(super) const IDLE_REPORT: &[u8] = b"\x1b]7501;state=idle\x07";

    /// Claude Code once started: it has reported its state and has no tools to wait for, so a
    /// message no longer waits for its start (MSG-28).
    pub(super) fn started_claude(home: &Path) -> Harness {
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
        pub(super) fn claude_trust(&mut self, trusting: bool) {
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
        pub(super) fn claude_trust_at_start(&mut self) -> (Vec<u8>, std::time::Instant) {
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
        pub(super) fn claude_bypass(&mut self) {
            let question = "  WARNING: Claude Code running in Bypass Permissions mode\r\n\
                            \r\n  ❯ No, exit\r\n    Yes, I accept\r\n\r\n  Enter to confirm \
                            · Esc to cancel";
            self.cli
                .write_all(format!("\x1b[2J\x1b[H\x1b[?25l{question}").as_bytes())
                .unwrap();
        }

        /// Draws Claude Code's empty input frame, with the cursor in it.
        pub(super) fn claude_input(&mut self) {
            let rule = "─".repeat(80);
            self.cli
                .write_all(
                    format!("\x1b[2J\x1b[H\x1b[?25h{rule}\r\n❯\u{a0}\r\n{rule}\x1b[2;3H")
                        .as_bytes(),
                )
                .unwrap();
        }
    }

    pub(super) const CLAUDE_PLAIN_HINT: &str = r#"Try "refactor <filepath>""#;

    /// Claude Code's workspace trust question, with the cursor hidden.
    pub(super) fn claude_trust_frame(trusting: bool) -> String {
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
    pub(super) fn plain_claude_frame(before: &str, after: &str) -> String {
        // Repeat the border glyph with CSI REP so two frames fit in a Darwin PTY without a read.
        let border = "─\x1b[79b";
        let column = 3 + before.chars().count();
        format!(
            "\x1b[?2004h\x1b[2J\x1b[H{border}\r\n❯\u{a0}{before}{after}\r\n{border}\x1b[2;{column}H"
        )
    }

    impl Harness {
        /// Draws Claude Code's plain input with the cursor between before and after.
        pub(super) fn plain_claude_input(&mut self, before: &str, after: &str) {
            let frame = plain_claude_frame(before, after);
            self.cli.write_all(frame.as_bytes()).unwrap();
        }

        pub(super) async fn queue_message(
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

    pub(super) async fn message_settled(mut outcome: watch::Receiver<Option<Settled>>) -> Settled {
        let settled =
            tokio::time::timeout(Duration::from_secs(6), outcome.wait_for(Option::is_some))
                .await
                .expect("the message is settled")
                .unwrap();
        settled.as_ref().unwrap().clone()
    }

    impl Harness {
        /// Queues a message of `text` and reads its paste off the terminal.
        pub(super) async fn message_pasted(
            &mut self,
            text: &str,
        ) -> watch::Receiver<Option<Settled>> {
            let message = self.queue_message(text, Duration::from_secs(20)).await;
            self.cli_reads_paste(text);
            message
        }

        pub(super) fn cli_reads_header(&mut self, text: &str) {
            let first = text.chars().next().unwrap();
            let expected = format!("\x1b[200~{first}\x1b[201~");
            assert_eq!(self.cli_reads(expected.len()), expected.as_bytes());
        }
        pub(super) fn cli_reads_body(&mut self, text: &str) {
            let (first, rest) = text.split_at(text.chars().next().unwrap().len_utf8());
            self.plain_claude_input(first, "");
            let expected = format!("\x1b[200~{rest} \x1b[201~");
            assert_eq!(self.cli_reads(expected.len()), expected.as_bytes());
        }
        pub(super) fn cli_reads_paste(&mut self, text: &str) {
            self.cli_reads_header(text);
            self.cli_reads_body(text);
        }

        pub(super) fn nothing_reaches_the_cli(&mut self, time: Duration, why: &str) {
            let read = self.cli_reads_within(1, time);
            assert!(read.is_empty(), "{why}: {read:?}");
        }
    }

    pub(super) async fn assert_delivered(outcome: watch::Receiver<Option<Settled>>) {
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
