//! Combines run facts and CLI evidence into the state shown to clients, and saves the facts
//! that cannot be reconstructed from a screen after daemon recovery.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use facade_base::process::ProcessExit;
use facade_base::{
    model::agent::error_words,
    model::agent::{
        HowEnded, ManagedAgentState, Said, StateDetail, StateReason, Stopper, ToolsReason,
        ToolsState, WaitKind,
    },
    model::terminal::{display_line, display_name},
};
use facade_kernel::interface::catalog::Cli;
use facade_kernel::interface::input_box::Shape;
use facade_kernel::interface::reading::{
    self, BaseState, Frame, FrameReading, ScreenState, StateSource as Source, wait_kind,
};
use facade_screen::{ReportedState, Screen, StatusEvent, StatusReport};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, time::Instant};

use super::startup_window::{StartupOutput, StartupWindow};
use super::{STATE_HOLD, Submission, ToolsConnections, ToolsStage};
use crate::runtime::runs::ToolsGiven;

const SAID_CHARS: usize = 1024;
const WORDS_CHARS: usize = 2048;

/// Facts saved alongside a screen; the JSON names are part of recovery's file format.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reported: Option<EvidenceState>,
    #[serde(default)]
    reports: bool,
    #[serde(default)]
    shown: bool,
    #[serde(default)]
    just_done: bool,
    #[serde(default)]
    counts_turns: bool,
    /// Whether a stop ended the run.
    #[serde(default)]
    pub stopped: bool,
    /// Who asked for that stop, where known (LIFE-15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<Stopper>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    said: Option<Said>,
    #[serde(default)]
    tools: ToolsGiven,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    tools_not_started: bool,
    /// The CLI listed this run's tools. A CLI that defers its catalog lists them once per session,
    /// so a live initializer of this run then counts as listed, as after daemon replacement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    tools_listed: bool,
    /// MSG-41. The box of the last message delivered, for a replacement daemon (MSG-33). A
    /// damaged one counts as none.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    input_box: serde_json::Value,
}

impl Kept {
    /// MSG-41. The box a replaced daemon stored, if it reads as one.
    pub(crate) fn input_box(&self) -> Option<Shape> {
        Shape::deserialize(&self.input_box).ok()
    }

    /// MSG-41. Keeps the box for a replacement daemon.
    pub(crate) fn keep_input_box(&mut self, shape: Option<&Shape>) {
        self.input_box = shape.map_or(serde_json::Value::Null, |shape| serde_json::json!(shape));
    }

    /// Initial facts for a run, before its CLI has drawn or reported anything.
    pub fn new_run(tools: ToolsGiven) -> Kept {
        Self {
            tools,
            ..Default::default()
        }
    }

    pub fn awaiting_startup(&self) -> bool {
        !self.shown
            || (self.tools == ToolsGiven::Injected && !self.tools_listed && !self.tools_not_started)
    }
}

/// Whether a terminal shows the agent now.
pub(crate) enum Viewing {
    /// At least one terminal shows it.
    Watched,
    /// No terminal shows it.
    Unwatched,
}

/// State and tool availability, with the next deadline that can change them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StateReading {
    /// The single winning state.
    pub(crate) state: ManagedAgentState,
    /// Evidence or reason accompanying that state.
    pub(crate) detail: Option<StateDetail>,
    /// Whether the CLI can use Facade Framework's tools.
    pub(crate) tools: ToolsState,
    /// Why tools are unavailable.
    pub(crate) tools_reason: Option<ToolsReason>,
    /// When the actor must read again without new output.
    pub(crate) wake: Option<Instant>,
}

/// MSG-48: the published state of a CLI that clears its screen to exit, or stops drawing a state
/// for a moment, stays Idle or Just finished for up to two seconds. Only what the actor publishes
/// changes; it decides everything else from the reading.
#[derive(Debug, Default)]
pub(crate) struct UnknownHold {
    /// When the reading fell from the published Idle or Just finished to Unknown.
    since: Option<Instant>,
    /// The run whose last input came from a person's keys in an attached terminal.
    person_keys: Option<u64>,
}

/// A state and its detail as the record publishes them.
pub(crate) type Published<'a> = (ManagedAgentState, &'a Option<StateDetail>);

impl UnknownHold {
    /// A person's keys from an attached terminal reached the CLI of run `run`.
    pub(crate) fn person_typed(&mut self, run: u64) {
        self.person_keys = Some(run);
    }

    /// Facade typed into the CLI.
    pub(crate) fn facade_typed(&mut self) {
        self.person_keys = None;
    }

    /// The state and detail that stay published in place of `reading` in run `run`, and when they
    /// stop staying; `None` publishes `reading`. The state compared is the one `recorded`. After a
    /// person's keys in this run, until Facade types, the one last `sent` to clients counts too,
    /// so that a state recorded since and not yet sent, such as Working reported for an exit
    /// command, does not end the hold.
    pub(crate) fn stays(
        &mut self,
        now: Instant,
        run: u64,
        recorded: Published,
        sent: Published,
        reading: ManagedAgentState,
    ) -> Option<(Instant, ManagedAgentState, Option<StateDetail>)> {
        let (state, detail) = if !holds_over(recorded.0) && self.person_keys == Some(run) {
            sent
        } else {
            recorded
        };
        let ends = self.until(now, state, reading)?;
        Some((ends, state, detail.clone()))
    }

    /// When the published state stays in place of `reading`, the time it stops staying; `None`
    /// publishes `reading`.
    pub(crate) fn until(
        &mut self,
        now: Instant,
        published: ManagedAgentState,
        reading: ManagedAgentState,
    ) -> Option<Instant> {
        if reading != ManagedAgentState::Unknown || !holds_over(published) {
            self.since = None;
            return None;
        }
        let ends = *self.since.get_or_insert(now) + STATE_HOLD;
        (now < ends).then_some(ends)
    }
}

/// MSG-48: whether a published `state` stays in place of an Unknown reading.
fn holds_over(state: ManagedAgentState) -> bool {
    matches!(state, ManagedAgentState::Idle | ManagedAgentState::JustDone)
}

/// Evidence, run lifecycle, turn progress and tool connection for one agent.
pub(crate) struct StateTracker {
    cli: Option<&'static Cli>,
    evidence: Evidence,
    progress: TurnProgress,
    question: Question,
    /// The update already open at the question report cannot settle it.
    question_frame_open_at_report: bool,
    connection: Connection,
    /// START-46: When the kept stage of the last relay to disconnect stops counting.
    tools_hold_ends: Option<Instant>,
    started: Instant,
    native_startup: StartupWindow,
    tools_startup: StartupWindow,
    startup_output: StartupOutput,
    /// The daemon logged when this run's first relay connected, and when its tools were listed.
    logged_connect: bool,
    logged_listed: bool,
    end: Option<Option<HowEnded>>,
    saved: Kept,
}

impl StateTracker {
    /// Reads the current state without publishing it; blockers and errors take priority at once.
    pub(crate) fn read(&mut self, now: Instant, viewing: Viewing) -> StateReading {
        let (tools, tools_reason) = self.tool_reading(now);
        let mut reading = StateReading {
            state: ManagedAgentState::Ended,
            detail: None,
            tools,
            tools_reason,
            wake: None,
        };
        if let Some(how) = self.end {
            reading.detail = how.map(|how| StateDetail {
                how: Some(how),
                stopped_by: self.saved.stopped_by.clone(),
                ..Default::default()
            });
            return reading;
        }

        let current = self.evidence.current();
        let turn = Turn::from(current);
        let held_until = self.progress.advance(turn, now, viewing, &mut self.saved);
        let start_deadline = self.native_startup.deadline();
        let tools_pending = self.tools_hold_start(tools);
        let starting = now < start_deadline && (!self.evidence.shown || tools_pending);
        let tools_deadline = match self.connection {
            Connection::Pending if tools_pending && !self.question.pauses_start => {
                Some(self.tools_startup.deadline())
            }
            _ => None,
        };
        reading.wake = [
            held_until,
            (starting && !self.question.pauses_start).then_some(start_deadline),
            tools_deadline,
            self.tools_hold_ends.filter(|ends| now < *ends),
        ]
        .into_iter()
        .flatten()
        .min();
        // START-44, START-46: a CLI starts its servers as it finishes starting, so tools that miss
        // their deadline before the CLI shows a state its rule recognizes leave it not ready.
        let unstarted = self.cli.is_some()
            && !self.evidence.shown
            && tools_reason == Some(ToolsReason::NotConnected);

        let result = if let Some((state, detail)) = urgent(current) {
            (state, detail)
        } else if let Some(kind) = self.question.kind {
            (
                ManagedAgentState::WaitingForYou,
                Some(StateDetail {
                    kind: Some(kind),
                    ..Default::default()
                }),
            )
        } else if tools == ToolsState::Unavailable && !unstarted {
            (
                ManagedAgentState::Error,
                Some(StateDetail {
                    reason: Some(StateReason::ToolsUnavailable),
                    text: (tools_reason == Some(ToolsReason::NotConnected))
                        .then(|| self.tools_startup.tools_timeout_words()),
                    ..Default::default()
                }),
            )
        } else if self.saved.just_done && turn != Turn::Working {
            (ManagedAgentState::JustDone, None)
        } else if held_until.is_some() || turn == Turn::Working {
            (ManagedAgentState::Working, None)
        } else if starting {
            (ManagedAgentState::Starting, None)
        } else if matches!(current, Some(EvidenceState::Idle | EvidenceState::Done)) {
            (ManagedAgentState::Idle, None)
        } else if self.cli.is_some() && !self.evidence.shown {
            (
                ManagedAgentState::Error,
                Some(StateDetail {
                    reason: Some(StateReason::NotReady),
                    text: self.native_startup.native_timeout_words(),
                    ..Default::default()
                }),
            )
        } else {
            let reason = match current {
                None => StateReason::NotShown,
                Some(EvidenceState::Asked) => StateReason::Asked,
                Some(EvidenceState::Unrecognized) => StateReason::Unrecognized,
                Some(_) => StateReason::TakenBack,
            };
            reasoned(ManagedAgentState::Unknown, reason)
        };
        (reading.state, reading.detail) = result;
        reading
    }

    /// Reconstructs a run from saved facts and, if available, its recovered screen and exit.
    pub(crate) fn new(
        cli: Option<&'static Cli>,
        started: Instant,
        kept: Kept,
        exit: Option<&ProcessExit>,
        screen: Option<&Screen>,
    ) -> StateTracker {
        let evidence = Evidence::new(cli, &kept);
        let mut value = Self {
            evidence,
            saved: kept,
            cli,
            progress: TurnProgress::default(),
            question: Question::default(),
            question_frame_open_at_report: false,
            connection: Connection::Pending,
            tools_hold_ends: None,
            started,
            native_startup: StartupWindow::new(started),
            tools_startup: StartupWindow::new(started),
            startup_output: StartupOutput::default(),
            logged_connect: false,
            logged_listed: false,
            end: None,
        };
        // A frame that a synchronized update still holds open says nothing yet.
        if let Some(screen) = screen
            && value.reads_screen()
            && screen.synchronized_update_deadline().is_none()
        {
            value.observe(&screen.view().into());
        }
        value.progress.previous = Turn::from(value.evidence.current());
        if let Some(exit) = exit {
            let stopped_by = value.saved.stopped_by.clone();
            value.ended(exit, value.saved.stopped, stopped_by);
        }
        value
    }

    /// Begins another run while retaining the last line submitted to this agent.
    pub(crate) fn restarted(&mut self, started: Instant, tools: ToolsGiven) {
        let mut facts = Kept::new_run(tools);
        facts.said = self.saved.said.take();
        *self = Self::new(self.cli, started, facts, None, None);
    }

    /// Records an exit, whether a stop ended it and who asked for that stop.
    pub(crate) fn ended(&mut self, exit: &ProcessExit, stopped: bool, stopped_by: Option<Stopper>) {
        self.saved.stopped = stopped;
        self.saved.stopped_by = stopped_by.filter(|_| stopped);
        let how = if stopped {
            Some(HowEnded::Stopped)
        } else if exit.code == Some(0) {
            Some(HowEnded::Normal)
        } else if exit.code.is_some() || exit.signal.is_some() {
            Some(HowEnded::Crashed)
        } else {
            None
        };
        self.end = Some(how);
    }

    /// Captures the recoverable facts, excluding screen readings and corrections.
    pub(crate) fn kept(&self) -> Kept {
        let mut facts = self.saved.clone();
        facts.reported = matches!(self.evidence.source, Source::Reports)
            .then(|| self.evidence.base.clone())
            .flatten();
        facts.reports = matches!(self.evidence.source, Source::Reports);
        facts.shown = self.evidence.shown;
        facts
    }

    /// Accepts a state event at its place in CLI output.
    pub(super) fn take_event(&mut self, event: StatusEvent, sync_open: bool) {
        if matches!(&event, StatusEvent::Report(_) | StatusEvent::Reset) {
            self.question_frame_open_at_report = sync_open;
        }
        // MSG-48. A CLI that Facade Framework started has no shell to go back to, so the mark is part
        // of what it draws, as Devin does with each message in its conversation. A custom program can
        // be a shell.
        if event == StatusEvent::ShellPrompt && self.cli.is_some() {
            return;
        }
        self.evidence.event(event);
    }

    #[cfg(test)]
    fn take(&mut self, events: Vec<StatusEvent>) {
        for event in events {
            self.take_event(event, false);
        }
    }

    /// Whether the selected evidence calls for a screen reading now.
    pub(crate) fn reads_screen(&self) -> bool {
        self.evidence.reads_screen()
    }

    /// START-44, START-45, START-46: the first screen reading can settle startup now.
    pub(super) fn can_read_initial_screen(&self, now: Instant) -> bool {
        if self.evidence.shown
            || !self.reads_screen()
            || self.question.kind.is_some()
            || now >= self.native_startup.deadline()
        {
            return false;
        }
        let (tools, _) = self.tool_reading(now);
        tools != ToolsState::Unavailable && !self.tools_hold_start(tools)
    }

    /// Whether the current evidence comes from a report that is still in effect.
    pub(crate) fn has_report_evidence(&self) -> bool {
        matches!(self.evidence.source, Source::Reports)
            && self.evidence.correction.is_none()
            && self
                .evidence
                .base
                .as_ref()
                .is_some_and(EvidenceState::active)
    }

    /// The CLI's own current report that it is waiting for a person.
    pub(super) fn native_wait(&self) -> Option<WaitKind> {
        if self.uses_native_reports()
            && let Some(EvidenceState::Blocked { kind, .. }) = self.evidence.current()
        {
            return Some(kind.unwrap_or(WaitKind::Unknown));
        }
        None
    }

    pub(super) fn native_working(&self) -> bool {
        self.uses_native_reports() && matches!(self.evidence.base, Some(EvidenceState::Working))
    }

    pub(super) fn uses_native_reports(&self) -> bool {
        self.end.is_none() && matches!(self.evidence.source, Source::Reports)
    }

    /// Reads a completed frame as the CLI draws it.
    pub(crate) fn observe(&mut self, frame: &Frame) {
        if let Some(cli) = self.cli
            && self.reads_screen()
        {
            self.evidence.observe(reading::read_frame(cli, frame));
        }
    }

    /// Whether the latest evidence shows work in progress.
    pub(crate) fn works(&self) -> bool {
        matches!(self.evidence.current(), Some(EvidenceState::Working))
    }

    /// Clears the completion that a person has now seen.
    pub(crate) fn seen(&mut self) {
        self.saved.just_done = false;
    }

    /// Records submitted text and enables turn completion tracking, including for empty text.
    pub(crate) fn said(&mut self, submission: Submission) {
        let text = display_line(&submission.text, SAID_CHARS);
        if !text.is_empty() {
            self.saved.said = Some(Said {
                at: facade_base::time::iso_now(),
                text,
                from: submission.sender.from,
                from_name: submission.sender.from_name.as_deref().map(display_name),
            });
        }
        self.saved.counts_turns = true;
    }

    /// Counts Enter as requesting work unless it answers the CLI's own question.
    pub(crate) fn asked(&mut self) {
        self.saved.counts_turns |= self.question.kind.is_none();
    }

    /// The last visible submitted line and its sender.
    pub(crate) fn said_line(&self) -> Option<&Said> {
        self.saved.said.as_ref()
    }

    /// Updates the wait from the input reader or native evidence. Only a question
    /// observed within startup can suspend its deadlines.
    pub(crate) fn asks(&mut self, input_wait: Option<WaitKind>, now: Instant) {
        let kind = match self.evidence.current() {
            Some(EvidenceState::Blocked { kind, .. }) => Some(kind.unwrap_or(WaitKind::Unknown)),
            _ => input_wait,
        };
        if kind.is_none() && std::mem::take(&mut self.question.pauses_start) {
            self.native_startup = StartupWindow::new(now);
            self.tools_startup = StartupWindow::new(now);
            self.startup_output = StartupOutput::default();
        }
        if kind.is_some() && self.question.kind.is_none() {
            self.question.pauses_start = self.end.is_none()
                && (!self.evidence.shown || self.tool_reading(now).0 == ToolsState::Connecting)
                && now
                    < self
                        .native_startup
                        .deadline()
                        .max(self.tools_startup.deadline());
        }
        self.question.kind = kind;
    }

    /// The CLI reports answers that ask the person something as native questions.
    pub(super) fn answers_ask(&self) -> bool {
        self.cli.is_some_and(reading::answers_ask)
    }

    /// Whether complete input frames can settle the current native question.
    pub(super) fn watches_question_composer(&self) -> bool {
        self.answers_ask() && self.native_wait() == Some(WaitKind::Question)
    }

    /// MSG-48. A question that reports no answer needs a new transcript frame.
    /// Printing a distant cell or just restoring the caret cannot end the wait.
    pub(super) fn answer_redrawn(&self, screen: &Screen, frame: &Frame) -> bool {
        self.cli
            .and_then(|cli| reading::answer_rows(cli, frame))
            .is_some_and(|rows| {
                rows.into_iter().all(|row| {
                    screen.frame_row_writes(row) == facade_screen::CursorRowWrites::Current
                })
            })
    }

    /// Takes a complete frame in output order. A redrawn composer can settle the report as done,
    /// which is kept with the run's other status evidence.
    pub(super) fn observe_question_composer(&mut self, redrawn: bool) -> bool {
        if self.watches_question_composer()
            && !std::mem::take(&mut self.question_frame_open_at_report)
            && redrawn
        {
            self.evidence.replace(EvidenceState::Done);
            return true;
        }
        false
    }

    /// Startup deadline, suspended until the CLI's current question is answered.
    pub(crate) fn start_bound(&self) -> Option<Instant> {
        (!self.question.pauses_start).then(|| self.native_startup.deadline())
    }

    /// MSG-28. Whether the CLI is starting: within its start window it has shown or reported no
    /// state. Whether Facade Framework's tools have connected does not count.
    pub(super) fn cli_starting(&self, now: Instant) -> bool {
        !self.evidence.shown && self.start_bound().is_none_or(|deadline| now < deadline)
    }

    /// Tests: the CLI has shown a state, as a running CLI a test drives has.
    #[cfg(test)]
    pub(super) fn shown_for_test(&mut self) {
        self.evidence.shown = true;
    }

    /// START-44, START-46: retains new terminal output only while startup can use it.
    pub(super) fn startup_wrote(&mut self, at: Instant, bytes: usize) {
        let (native, tools) = self.startup_windows();
        if native || tools {
            self.startup_output.wrote(at, bytes);
        }
    }

    /// Takes the due CPU samples and advances startup before its readiness is read.
    pub(super) fn advance_startup(
        &mut self,
        now: Instant,
        can_sample_cpu: bool,
        mut cpu: impl FnMut() -> Option<Duration>,
    ) -> Option<Instant> {
        let (native, tools) = self.startup_windows();
        let mut value = None;
        let mut sample = || *value.get_or_insert_with(&mut cpu);
        [
            native.then(|| {
                self.native_startup
                    .advance(now, &self.startup_output, can_sample_cpu, &mut sample)
            }),
            tools.then(|| {
                self.tools_startup
                    .advance(now, &self.startup_output, can_sample_cpu, &mut sample)
            }),
        ]
        .into_iter()
        .flatten()
        .flatten()
        .min()
    }

    fn startup_windows(&self) -> (bool, bool) {
        if self.end.is_some() || self.question.pauses_start {
            return (false, false);
        }
        let tools = self.tools_startup.pending()
            && self.saved.tools == ToolsGiven::Injected
            && !self.saved.tools_not_started
            && matches!(self.connection, Connection::Pending);
        let native =
            self.native_startup.pending() && self.cli.is_some() && (!self.evidence.shown || tools);
        (native, tools)
    }

    /// START-44, START-46: an expired startup with no native readiness evidence.
    pub(super) fn missed_native_start(&self, now: Instant, reading: &StateReading) -> bool {
        !self.evidence.shown
            && self.start_bound().is_some_and(|deadline| now >= deadline)
            && match reading.detail.as_ref().and_then(|detail| detail.reason) {
                Some(StateReason::NotReady) => true,
                Some(StateReason::ToolsUnavailable) => {
                    reading.tools_reason == Some(ToolsReason::NotConnected)
                }
                _ => false,
            }
    }

    /// Restarts the tool connection allowance after daemon recovery.
    pub(crate) fn recovered(&mut self, now: Instant) {
        self.tools_startup = StartupWindow::new(now);
    }

    /// The current run's process start time.
    pub(crate) fn started(&self) -> Instant {
        self.started
    }

    /// How this run received Facade Framework's tools.
    pub(crate) fn tools_given(&self) -> ToolsGiven {
        self.saved.tools
    }

    /// Records that readiness could not start the CLI's tool server.
    pub(crate) fn tools_not_started(&mut self) {
        self.saved.tools_not_started = true;
    }

    /// Reads the live stages and the retained proof of a verified connection for this run. Returns
    /// the daemon log's words, once per run, for when its first relay connected and when its tools
    /// were listed, each in seconds since its CLI started (START-46).
    pub(super) fn tools_connections(&mut self, connections: ToolsConnections) -> Vec<String> {
        let since = |at: Instant| at.saturating_duration_since(self.started).as_secs_f64();
        let mut lines = Vec::new();
        if let Some(at) = connections.connected_at
            && !std::mem::replace(&mut self.logged_connect, true)
        {
            self.native_startup.relay_connected(at);
            self.tools_startup.relay_connected(at);
            lines.push(format!(
                "its Facade server connected {:.1} seconds after its CLI started",
                since(at)
            ));
        }
        if let Some(at) = connections.listed_at
            && !std::mem::replace(&mut self.logged_listed, true)
        {
            lines.push(format!(
                "its Facade tools were listed, ready to use, {:.1} seconds after its CLI started",
                since(at)
            ));
        }
        // START-46: Keep the last relay's stage after it disconnects, for 2 seconds or, during a
        // stop, until the run ends.
        let (initialized, listed) = match connections.held.map(|held| held.stage) {
            Some(ToolsStage::Initialized) => (1, 0),
            Some(ToolsStage::Listed | ToolsStage::AssumedListed) => (0, 1),
            None => (connections.initialized, connections.listed),
        };
        self.tools_hold_ends = connections.held.and_then(|held| held.until);
        self.saved.tools_listed |= listed > 0;
        self.connection = if listed > 0 || (initialized > 0 && self.saved.tools_listed) {
            Connection::Listed
        } else if initialized > 0 {
            Connection::Initialized
        } else if connections.verified {
            Connection::Lost
        } else {
            Connection::Pending
        };
        lines
    }

    #[cfg(test)]
    fn tools_connection(&mut self, open: bool) {
        self.tools_connections(ToolsConnections {
            listed: usize::from(open),
            verified: open || !matches!(self.connection, Connection::Pending),
            ..ToolsConnections::new(super::FIRST_RUN, true)
        });
    }

    fn tool_reading(&self, now: Instant) -> (ToolsState, Option<ToolsReason>) {
        if self.saved.tools == ToolsGiven::NotInjected {
            return (ToolsState::NotInjected, None);
        }
        let unavailable = if self.end.is_some() {
            Some(ToolsReason::Ended)
        } else if self.saved.tools == ToolsGiven::NotGiven {
            Some(ToolsReason::NotGiven)
        } else {
            // START-46: Once the hold ends, the last relay is lost.
            let connection = match self.tools_hold_ends {
                Some(ends) if now >= ends => Connection::Lost,
                _ => self.connection,
            };
            match connection {
                Connection::Listed => return (ToolsState::Available, None),
                Connection::Initialized => return (ToolsState::Connecting, None),
                Connection::Lost => Some(ToolsReason::Disconnected),
                Connection::Pending if self.question.pauses_start => None,
                Connection::Pending if self.saved.tools_not_started => {
                    Some(ToolsReason::NotStarted)
                }
                Connection::Pending if now >= self.tools_startup.deadline() => {
                    Some(ToolsReason::NotConnected)
                }
                Connection::Pending => None,
            }
        };
        match unavailable {
            None => (ToolsState::Connecting, None),
            reason => (ToolsState::Unavailable, reason),
        }
    }

    fn tools_hold_start(&self, tools: ToolsState) -> bool {
        tools == ToolsState::Connecting && !matches!(self.connection, Connection::Initialized)
    }

    /// START-63: a person can answer a known startup question without holding up other starts.
    pub(super) fn startup_settled(&self, reading: &StateReading) -> bool {
        match reading.state {
            ManagedAgentState::Starting => false,
            ManagedAgentState::Idle | ManagedAgentState::Working | ManagedAgentState::JustDone => {
                !self.tools_hold_start(reading.tools)
            }
            _ => true,
        }
    }
}

/// START-44, START-46: the daemon log's words for a run that has just entered Error, saying why.
pub(crate) fn entered_error(before: ManagedAgentState, reading: &StateReading) -> Option<String> {
    (before != ManagedAgentState::Error && reading.state == ManagedAgentState::Error).then(|| {
        format!(
            "{}. Its CLI keeps running",
            error_words(reading.detail.as_ref(), reading.tools_reason)
        )
    })
}

fn reasoned(
    state: ManagedAgentState,
    reason: StateReason,
) -> (ManagedAgentState, Option<StateDetail>) {
    (
        state,
        Some(StateDetail {
            reason: Some(reason),
            ..Default::default()
        }),
    )
}

fn urgent(evidence: Option<&EvidenceState>) -> Option<(ManagedAgentState, Option<StateDetail>)> {
    match evidence? {
        EvidenceState::Blocked { kind, text } => Some((
            ManagedAgentState::WaitingForYou,
            Some(StateDetail {
                text: text.clone(),
                kind: Some(kind.unwrap_or(WaitKind::Unknown)),
                ..Default::default()
            }),
        )),
        EvidenceState::Error { text } => Some((
            ManagedAgentState::Error,
            text.as_ref().map(|words| StateDetail {
                text: Some(words.clone()),
                ..Default::default()
            }),
        )),
        _ => None,
    }
}

#[derive(Default)]
struct Question {
    kind: Option<WaitKind>,
    pauses_start: bool,
}

#[derive(Clone, Copy)]
enum Connection {
    Pending,
    Initialized,
    Listed,
    Lost,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Turn {
    Working,
    Blocked,
    Idle,
    Done,
    Error,
    #[default]
    Unknown,
}
impl From<Option<&EvidenceState>> for Turn {
    fn from(value: Option<&EvidenceState>) -> Self {
        match value {
            Some(EvidenceState::Working) => Self::Working,
            Some(EvidenceState::Blocked { .. }) => Self::Blocked,
            Some(EvidenceState::Idle) => Self::Idle,
            Some(EvidenceState::Done) => Self::Done,
            Some(EvidenceState::Error { .. }) => Self::Error,
            _ => Self::Unknown,
        }
    }
}

#[derive(Default)]
struct TurnProgress {
    previous: Turn,
    rest_since: Option<Instant>,
}
impl TurnProgress {
    fn advance(
        &mut self,
        next: Turn,
        now: Instant,
        viewing: Viewing,
        facts: &mut Kept,
    ) -> Option<Instant> {
        let rests = matches!(next, Turn::Idle | Turn::Done | Turn::Blocked | Turn::Error);
        if self.previous == Turn::Working && rests {
            let deadline = *self.rest_since.get_or_insert(now) + STATE_HOLD;
            if now < deadline {
                return Some(deadline);
            }
        }
        self.rest_since = None;
        let completes = matches!(next, Turn::Idle | Turn::Done)
            && (matches!(self.previous, Turn::Working | Turn::Blocked) || next == Turn::Done);
        if next != self.previous
            && completes
            && facts.counts_turns
            && matches!(viewing, Viewing::Unwatched)
        {
            facts.just_done = true;
        }
        self.previous = next;
        None
    }
}

// These variant and field names are also used in the saved state JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum EvidenceState {
    Idle,
    Working,
    Done,
    Blocked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<WaitKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Asked,
    TakenBack,
    Unrecognized,
}
impl EvidenceState {
    fn active(&self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Working | Self::Done | Self::Blocked { .. } | Self::Error { .. }
        )
    }

    /// The state without its words or kind.
    fn kind(&self) -> BaseState {
        match self {
            Self::Idle => BaseState::Idle,
            Self::Working => BaseState::Working,
            Self::Done => BaseState::Done,
            Self::Blocked { .. } => BaseState::Blocked,
            Self::Error { .. } => BaseState::Error,
            Self::Asked => BaseState::Asked,
            Self::TakenBack => BaseState::TakenBack,
            Self::Unrecognized => BaseState::Unrecognized,
        }
    }
}

impl From<ScreenState> for EvidenceState {
    fn from(state: ScreenState) -> Self {
        match state {
            ScreenState::Idle => Self::Idle,
            ScreenState::Working => Self::Working,
            ScreenState::Blocked(kind) => Self::Blocked {
                kind: Some(wait_kind(kind)),
                text: None,
            },
            ScreenState::Error(words) => Self::Error { text: Some(words) },
        }
    }
}

struct Evidence {
    cli: Option<&'static Cli>,
    source: Source,
    base: Option<EvidenceState>,
    /// What the screen shows over the reported `base`, which stays as it is, so that the screen can
    /// be read again and take this back.
    correction: Option<EvidenceState>,
    shown: bool,
}
impl Evidence {
    fn new(cli: Option<&'static Cli>, facts: &Kept) -> Self {
        Self {
            cli,
            source: if facts.reports {
                Source::Reports
            } else {
                Source::Unreported
            },
            base: facts.reported.clone(),
            correction: None,
            shown: facts.shown,
        }
    }

    fn current(&self) -> Option<&EvidenceState> {
        self.correction.as_ref().or(self.base.as_ref())
    }

    fn replace(&mut self, next: EvidenceState) {
        self.shown |= next.active();
        if self.base.as_ref() != Some(&next) {
            self.correction = None;
            self.base = Some(next);
        }
    }

    fn revoke(&mut self) {
        if self.base.as_ref().is_some_and(EvidenceState::active) {
            let next = match self.source {
                Source::Screen => EvidenceState::Unrecognized,
                _ => EvidenceState::TakenBack,
            };
            self.replace(next);
        }
    }

    fn reads_screen(&self) -> bool {
        let base = self.base.as_ref().map(EvidenceState::kind);
        self.cli
            .is_some_and(|cli| reading::reads_frame(cli, self.source, base))
    }

    fn observe(&mut self, reading: FrameReading) {
        if !self.reads_screen() {
            return;
        }
        match reading {
            FrameReading::Correct(state) => self.correction = state.map(EvidenceState::from),
            FrameReading::Replace(state) => {
                let next = match state {
                    Some(state) => state.into(),
                    None if self.base.is_some() => EvidenceState::Unrecognized,
                    None => return,
                };
                self.source = Source::Screen;
                self.replace(next);
            }
        }
    }

    fn event(&mut self, event: StatusEvent) {
        match event {
            StatusEvent::Report(mut report) => {
                self.source = Source::Reports;
                // A report without a state withdraws the one before, and is revoked below.
                if let (Some(cli), Some(state)) = (self.cli, report.state) {
                    let words = report.text.as_deref();
                    report.state = Some(reading::rewrite_report(cli, state, words));
                }
                match reported(report) {
                    Some(next) => self.replace(next),
                    None => self.revoke(),
                }
            }
            StatusEvent::Asked => {
                let needs_report = self.base.is_none() || matches!(self.source, Source::Screen);
                self.source = Source::Reports;
                if needs_report {
                    self.replace(EvidenceState::Asked);
                }
            }
            StatusEvent::ShellPrompt
                if !matches!(
                    self.base,
                    Some(EvidenceState::Working | EvidenceState::Blocked { .. })
                ) => {}
            StatusEvent::ShellPrompt | StatusEvent::Reset => self.revoke(),
        }
    }
}

fn reported(report: StatusReport) -> Option<EvidenceState> {
    let words = || {
        report
            .text
            .as_deref()
            .map(|words| display_line(words, WORDS_CHARS))
            .filter(|line| !line.is_empty())
    };
    match report.state? {
        ReportedState::Idle => Some(EvidenceState::Idle),
        ReportedState::Working => Some(EvidenceState::Working),
        ReportedState::Done => Some(EvidenceState::Done),
        ReportedState::Error => Some(EvidenceState::Error { text: words() }),
        ReportedState::Blocked => Some(EvidenceState::Blocked {
            text: words(),
            kind: report.kind.map(wait_kind),
        }),
    }
}

/// Returns the facts file within an agent's screen folder.
pub(super) fn state_file(folder: &Path) -> PathBuf {
    folder.join("state")
}

impl Kept {
    /// Reads the agent's saved state from its screen folder. Returns the defaults if the file is
    /// missing or unreadable. Logs a warning only if the file is unreadable.
    pub fn read(folder: &Path) -> Kept {
        let file = state_file(folder);
        let loaded = std::fs::read(&file)
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other));
        match loaded {
            Ok(facts) => facts,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    facade_base::log::write(
                        "daemon",
                        "warn",
                        &format!(
                            "{} cannot be read, so the agent's state starts anew: {error}",
                            file.display()
                        ),
                    );
                }
                Kept::default()
            }
        }
    }
}

fn write_facts(path: &Path, facts: &Kept) -> io::Result<()> {
    let bytes = serde_json::to_vec(facts).expect("the state facts serialize");
    let temporary = path.with_extension("tmp");
    facade_base::files::create_private_file(&temporary)?.write_all(&bytes)?;
    std::fs::rename(temporary, path)
}

/// Writes initial facts and subsequent changes serially, until the watch channel closes.
/// Blocking file work runs on the blocking pool; consecutive write failures are logged once.
pub(crate) async fn keep(file: PathBuf, mut changes: watch::Receiver<Kept>) {
    changes.mark_changed();
    let mut failing = false;
    while changes.changed().await.is_ok() {
        let facts = changes.borrow_and_update().clone();
        let destination = file.clone();
        let result = tokio::task::spawn_blocking(move || write_facts(&destination, &facts)).await;
        if let Ok(outcome) = result {
            match outcome {
                Ok(()) => failing = false,
                Err(error) => {
                    if !failing {
                        facade_base::log::write(
                            "daemon",
                            "warn",
                            &format!(
                                "could not keep the state in {}: {error}; a later change tries again",
                                file.display()
                            ),
                        );
                    }
                    failing = true;
                }
            }
        }
    }
}

/// Converts wall time to an instant, clamping future and unrepresentable times to now.
pub fn instant_of(at: SystemTime) -> Instant {
    let current = Instant::now();
    let age = SystemTime::now()
        .duration_since(at)
        .unwrap_or(Duration::ZERO);
    current.checked_sub(age).unwrap_or(current)
}

#[cfg(test)]
mod tests {
    use crate::runtime::agent::{FIRST_RUN, START_TIMEOUT, STATE_HOLD, ToolsStage};
    use facade_base::model::message::{HUMAN, Sender};
    use facade_screen::{BlockKind, Screen};

    /// Grok Build: its MCP client replaces its first connection as it opens the session,
    /// and its sign-in screen offers to continue signed out, which these tests use.
    fn grok() -> &'static Cli {
        crate::runtime::catalog::cli_if_valid(Some("grok")).unwrap()
    }

    use super::*;

    fn report(body: &str) -> StatusEvent {
        let mut screen = Screen::new(20, 2, 0);
        let mut events = screen
            .feed(format!("\x1b]7501;{body}\x07").as_bytes())
            .status;
        assert_eq!(events.len(), 1, "{body} is one event");
        events.remove(0)
    }

    /// A run of `cli` that has finished startup. A working report now counts as a turn.
    fn tracker(cli: Option<&str>, started: Instant) -> StateTracker {
        let kept = Kept {
            counts_turns: true,
            ..Kept::default()
        };
        StateTracker::new(
            cli.map(|name| crate::runtime::catalog::cli_if_valid(Some(name)).unwrap()),
            started,
            kept,
            None,
            None,
        )
    }

    fn state(tracker: &mut StateTracker, now: Instant) -> (ManagedAgentState, Option<StateDetail>) {
        let reading = tracker.read(now, Viewing::Unwatched);
        (reading.state, reading.detail)
    }

    fn detail(
        kind: Option<WaitKind>,
        text: Option<&str>,
        how: Option<HowEnded>,
        reason: Option<StateReason>,
    ) -> Option<StateDetail> {
        Some(StateDetail {
            kind,
            text: text.map(Into::into),
            how,
            reason,
            stopped_by: None,
        })
    }

    /// MSG-48: once Idle or Just finished is published, an Unknown reading, as when a CLI clears
    /// its screen to exit, is published as the earlier state for two seconds, then as Unknown. A
    /// reading of any other state ends the hold; the next Unknown reading holds from its own start.
    #[test]
    fn msg_48_idle_or_just_done_outlasts_an_unknown_reading_by_two_seconds() {
        use ManagedAgentState::{Idle, JustDone, Unknown};
        let now = Instant::now();
        for shown in [Idle, JustDone] {
            let mut hold = UnknownHold::default();
            let ends = now + STATE_HOLD;
            assert_eq!(hold.until(now, shown, Unknown), Some(ends), "{shown:?}");
            let almost = ends - Duration::from_millis(100);
            assert_eq!(hold.until(almost, shown, Unknown), Some(ends), "{shown:?}");
            assert_eq!(
                hold.until(ends, shown, Unknown),
                None,
                "{shown:?}: two seconds"
            );
            assert_eq!(
                hold.until(ends, Unknown, Unknown),
                None,
                "{shown:?}: published"
            );

            let later = ends + Duration::from_secs(5);
            assert_eq!(
                hold.until(later, Unknown, shown),
                None,
                "{shown:?}: reads again"
            );
            assert_eq!(
                hold.until(later, shown, Unknown),
                Some(later + STATE_HOLD),
                "{shown:?}"
            );
            let read = later + Duration::from_secs(1);
            assert_eq!(
                hold.until(read, shown, shown),
                None,
                "{shown:?}: reads again"
            );
            let again = read + Duration::from_millis(500);
            assert_eq!(
                hold.until(again, shown, Unknown),
                Some(again + STATE_HOLD),
                "{shown:?}: a new hold"
            );
        }
    }

    /// MSG-48: after a person's keys in a run, until Facade types or a new run starts, the state
    /// last sent to clients counts too: an Unknown reading after a Working recorded and not yet
    /// sent stays the Idle or Just finished last sent. A recorded Idle or Just finished stays as
    /// before, and a Working last sent does not stay.
    #[test]
    fn msg_48_after_a_persons_keys_the_state_last_sent_counts_too() {
        use ManagedAgentState::{Idle, JustDone, Unknown, Working};
        let now = Instant::now();
        let ends = now + STATE_HOLD;
        let none = None;
        let shown = Some(StateDetail {
            text: Some("sent".into()),
            ..Default::default()
        });
        let mut wrong = Vec::new();
        for sent in [Idle, JustDone] {
            let mut hold = UnknownHold::default();
            let mut check =
                |hold: &mut UnknownHold,
                 run: u64,
                 recorded: Published,
                 expected: Option<(Instant, ManagedAgentState, Option<StateDetail>)>,
                 case: &str| {
                    let got = hold.stays(now, run, recorded, (sent, &shown), Unknown);
                    if got != expected {
                        wrong.push(format!("{sent:?}, {case}: {got:?}"));
                    }
                };
            check(&mut hold, 1, (Working, &none), None, "no keys");
            hold.person_typed(1);
            let kept = Some((ends, sent, shown.clone()));
            check(&mut hold, 1, (Working, &none), kept, "keys");
            check(
                &mut hold,
                1,
                (Idle, &none),
                Some((ends, Idle, None)),
                "Idle recorded",
            );
            check(&mut hold, 2, (Working, &none), None, "a new run");
            hold.person_typed(1);
            hold.facade_typed();
            check(&mut hold, 1, (Working, &none), None, "Facade typed");
        }
        let mut hold = UnknownHold::default();
        hold.person_typed(1);
        let working = hold.stays(now, 1, (Working, &none), (Working, &shown), Unknown);
        if working.is_some() {
            wrong.push(format!("Working sent: {working:?}"));
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// MSG-48: an Unknown reading after any state but Idle or Just finished, as while a CLI
    /// starts or waits for the person, is published at once, and the hold never stands in for a
    /// reading other than Unknown.
    #[test]
    fn msg_48_an_unknown_reading_after_any_other_state_is_published_at_once() {
        use ManagedAgentState::*;
        let now = Instant::now();
        let mut hold = UnknownHold::default();
        for shown in [Starting, Working, WaitingForYou, Error, Unknown, Ended] {
            assert_eq!(hold.until(now, shown, Unknown), None, "{shown:?}");
        }
        for shown in [Idle, JustDone] {
            for reading in [
                Starting,
                Working,
                JustDone,
                Idle,
                WaitingForYou,
                Error,
                Ended,
            ] {
                assert_eq!(
                    hold.until(now, shown, reading),
                    None,
                    "{shown:?}, {reading:?}"
                );
            }
        }
    }

    /// MSG-48, START-44: a starting CLI publishes each reading as it is. Until its screen shows a
    /// state its rule recognizes, an unrecognized screen reads Starting and then the not-ready
    /// Error, never Unknown, so nothing is held; only a later Unknown is.
    #[test]
    fn msg_48_a_starting_cli_publishes_each_reading_as_it_is() {
        use ManagedAgentState::{Error, Idle, Starting, Unknown};
        let now = Instant::now();
        let mut muse = tracker(Some("muse"), now);
        let mut hold = UnknownHold::default();
        let mut published = Starting;
        let mut publish = |tracker: &mut StateTracker, at: Instant| {
            let reading = tracker.read(at, Viewing::Unwatched).state;
            if hold.until(at, published, reading).is_none() {
                published = reading;
            }
            (published, reading)
        };
        muse.evidence.observe(FrameReading::Replace(None));
        assert_eq!(publish(&mut muse, now), (Starting, Starting));
        let late = now + START_TIMEOUT;
        assert_eq!(publish(&mut muse, late), (Error, Error), "not ready");
        muse.evidence
            .observe(FrameReading::Replace(Some(ScreenState::Idle)));
        assert_eq!(publish(&mut muse, late), (Idle, Idle));
        muse.evidence.observe(FrameReading::Replace(None));
        assert_eq!(
            publish(&mut muse, late),
            (Idle, Unknown),
            "held once Idle showed"
        );
        let past = late + STATE_HOLD;
        assert_eq!(publish(&mut muse, past), (Unknown, Unknown));
    }

    #[test]
    fn native_wait_follows_the_runs_own_report() {
        let now = Instant::now();
        let mut agent = tracker(None, now);
        agent.asks(Some(WaitKind::Unknown), now);
        assert_eq!(state(&mut agent, now).0, ManagedAgentState::WaitingForYou);
        assert_eq!(agent.native_wait(), None);

        agent.take(vec![report("state=blocked")]);
        assert_eq!(agent.native_wait(), Some(WaitKind::Unknown));
        agent.take(vec![report("state=blocked:kind=auth")]);
        let mut recovered = StateTracker::new(None, now, agent.kept(), None, None);
        assert_eq!(recovered.native_wait(), Some(WaitKind::Auth));
        recovered.restarted(now, ToolsGiven::NotInjected);
        assert_eq!(recovered.native_wait(), None);

        agent.take(vec![report("state=idle")]);
        assert_eq!(agent.native_wait(), None);
    }

    #[test]
    fn background_words_make_a_working_report_read_as_idle() {
        let now = Instant::now();
        let mut agent = tracker(Some("claude"), now);
        assert!(!agent.has_report_evidence());
        agent.take(vec![StatusEvent::Asked]);
        assert!(!agent.has_report_evidence());

        // "2 tasks still running" and "Finishing a turn", respectively.
        agent.take(vec![report(
            "state=working:msg=MiB0YXNrcyBzdGlsbCBydW5uaW5n",
        )]);
        assert_eq!(state(&mut agent, now), (ManagedAgentState::Idle, None));
        assert!(agent.has_report_evidence());
        assert!(!agent.reads_screen());
        agent.take(vec![report("state=working:msg=RmluaXNoaW5nIGEgdHVybg==")]);
        assert_eq!(state(&mut agent, now), (ManagedAgentState::Working, None));

        // Without a state it withdraws the one before, whatever its words are.
        agent.take(vec![report("state=clear:msg=MiB0YXNrcyBzdGlsbCBydW5uaW5n")]);
        assert!(!agent.has_report_evidence());
        assert_ne!(state(&mut agent, now).0, ManagedAgentState::Working);
    }

    #[test]
    fn each_state_comes_before_the_ones_after_it() {
        let now = Instant::now();
        let mut agent = tracker(None, now);
        let not_given = (ToolsState::NotInjected, None);
        assert_eq!(
            agent.read(now, Viewing::Unwatched),
            StateReading {
                state: ManagedAgentState::Starting,
                detail: None,
                tools: not_given.0,
                tools_reason: not_given.1,
                wake: Some(now + START_TIMEOUT)
            }
        );
        agent.take(vec![report("state=working")]);
        assert_eq!(state(&mut agent, now), (ManagedAgentState::Working, None));
        agent.take(vec![report("state=idle")]);
        assert_eq!(state(&mut agent, now), (ManagedAgentState::Working, None));
        let later = now + STATE_HOLD;
        assert_eq!(
            state(&mut agent, later),
            (ManagedAgentState::JustDone, None),
            "a turn ended while no terminal showed the agent"
        );
        // "Allow edits?" and "No credit" in base64.
        agent.take(vec![report(
            "state=blocked:kind=permission:msg=QWxsb3cgZWRpdHM/",
        )]);
        assert_eq!(
            state(&mut agent, later),
            (
                ManagedAgentState::WaitingForYou,
                detail(Some(WaitKind::Permission), Some("Allow edits?"), None, None)
            )
        );
        agent.take(vec![report("state=blocked")]);
        assert_eq!(
            state(&mut agent, later),
            (
                ManagedAgentState::WaitingForYou,
                detail(Some(WaitKind::Unknown), None, None, None)
            ),
            "a blocker without a kind"
        );
        agent.take(vec![report("state=error:msg=Tm8gY3JlZGl0")]);
        assert_eq!(
            state(&mut agent, later),
            (
                ManagedAgentState::Error,
                detail(None, Some("No credit"), None, None)
            )
        );
        agent.take(vec![report("state=working")]);
        assert_eq!(
            state(&mut agent, later),
            (ManagedAgentState::Working, None),
            "current work is visible with an unseen completion"
        );
        assert!(agent.kept().just_done, "the completion stays unseen");
        let mut recovered = StateTracker::new(None, now, agent.kept(), None, None);
        assert_eq!(state(&mut recovered, later).0, ManagedAgentState::Working);
        assert!(recovered.kept().just_done);
        agent.seen();
        assert_eq!(state(&mut agent, later), (ManagedAgentState::Working, None));
        agent.take(vec![report("state=done")]);
        assert_eq!(state(&mut agent, later), (ManagedAgentState::Working, None));
        assert_eq!(
            state(&mut agent, later + STATE_HOLD),
            (ManagedAgentState::JustDone, None)
        );
        agent.seen();
        assert_eq!(
            state(&mut agent, later + STATE_HOLD),
            (ManagedAgentState::Idle, None)
        );
        agent.ended(
            &ProcessExit {
                code: Some(0),
                signal: None,
                reason: None,
                at: "t".into(),
            },
            false,
            None,
        );
        assert_eq!(
            state(&mut agent, later),
            (
                ManagedAgentState::Ended,
                detail(None, None, Some(HowEnded::Normal), None)
            )
        );
    }

    #[test]
    fn work_that_stops_shows_after_the_hold_and_a_blocker_at_once() {
        let now = Instant::now();
        let mut agent = tracker(None, now);
        agent.take(vec![report("state=working")]);
        state(&mut agent, now);
        agent.take(vec![report("state=idle")]);
        assert_eq!(
            agent.read(now, Viewing::Watched),
            StateReading {
                state: ManagedAgentState::Working,
                detail: None,
                tools: ToolsState::NotInjected,
                tools_reason: None,
                wake: Some(now + STATE_HOLD)
            }
        );
        agent.take(vec![report("state=working")]);
        assert_eq!(
            state(&mut agent, now + STATE_HOLD),
            (ManagedAgentState::Working, None),
            "work that goes on never stopped"
        );
        agent.take(vec![report("state=idle")]);
        let stop = now + STATE_HOLD * 2;
        assert_eq!(state(&mut agent, stop), (ManagedAgentState::Working, None));
        assert_eq!(
            agent.read(stop + STATE_HOLD, Viewing::Watched).state,
            ManagedAgentState::Idle,
            "the turn ended while a terminal showed the agent"
        );
        agent.take(vec![
            report("state=working"),
            report("state=blocked:kind=question"),
        ]);
        assert_eq!(
            state(&mut agent, stop + STATE_HOLD).0,
            ManagedAgentState::WaitingForYou
        );
        let later = stop + STATE_HOLD * 2;
        agent.take(vec![report("state=working")]);
        state(&mut agent, later);
        agent.take(vec![report("state=error")]);
        assert_eq!(
            state(&mut agent, later).0,
            ManagedAgentState::Error,
            "an error shows at once"
        );
        assert_eq!(
            state(&mut agent, later + STATE_HOLD).0,
            ManagedAgentState::Error
        );
        agent.take(vec![report("state=idle")]);
        assert_eq!(
            state(&mut agent, later + STATE_HOLD).0,
            ManagedAgentState::Idle,
            "a turn that ended in an error is not just done"
        );
    }

    /// MSG-48. Devin 3000.18.13 marks a message that it draws while it works as a shell prompt, as it
    /// does every message. A shell that runs as a custom program marks the end of the CLI in it.
    #[test]
    fn msg_48_a_shell_prompt_mark_ends_only_a_custom_programs_work() {
        let now = Instant::now();
        for (cli, after_mark) in [
            (Some("devin"), None),
            (Some("claude"), None),
            (None, Some(ManagedAgentState::Unknown)),
        ] {
            for (reported, shown) in [
                ("state=working", ManagedAgentState::Working),
                (
                    "state=blocked:kind=question",
                    ManagedAgentState::WaitingForYou,
                ),
            ] {
                let mut agent = tracker(cli, now);
                agent.take(vec![report(reported)]);
                assert_eq!(state(&mut agent, now).0, shown, "{cli:?} {reported}");
                let mark = Screen::new(80, 5, 0).feed(b"\x1b]133;A;k=i\x07").status;
                assert_eq!(mark, [StatusEvent::ShellPrompt]);
                agent.take(mark);
                assert_eq!(
                    state(&mut agent, now).0,
                    after_mark.unwrap_or(shown),
                    "{cli:?} {reported}, then the mark"
                );
            }
        }
        for taking_back in [report("state=clear"), StatusEvent::Reset] {
            let mut devin = tracker(Some("devin"), now);
            devin.take(vec![report("state=working"), taking_back]);
            assert_eq!(state(&mut devin, now).0, ManagedAgentState::Unknown);
        }
    }

    #[test]
    fn unknown_says_why_nothing_shows_what_the_cli_does() {
        let now = Instant::now();
        let reason = |agent: &mut StateTracker| {
            state(agent, now + START_TIMEOUT)
                .1
                .and_then(|detail| detail.reason)
        };
        let mut agent = tracker(None, now);
        assert_eq!(reason(&mut agent), Some(StateReason::NotShown));
        agent.take(vec![StatusEvent::Asked]);
        assert_eq!(
            state(&mut agent, now).0,
            ManagedAgentState::Starting,
            "a CLI that asked to report is starting until it reports"
        );
        assert_eq!(reason(&mut agent), Some(StateReason::Asked));
        for taking_back in [
            report("state=clear"),
            StatusEvent::Reset,
            StatusEvent::ShellPrompt,
        ] {
            agent.take(vec![report("state=working"), taking_back]);
            assert_eq!(
                state(&mut agent, now).0,
                ManagedAgentState::Unknown,
                "work taken back is never idle, and never starting again"
            );
            assert_eq!(reason(&mut agent), Some(StateReason::TakenBack));
        }
        agent.take(vec![report("state=idle"), StatusEvent::ShellPrompt]);
        assert_eq!(
            state(&mut agent, now + START_TIMEOUT).0,
            ManagedAgentState::Idle,
            "a new shell prompt ends only work or a wait"
        );
        agent.take(vec![StatusEvent::Asked]);
        assert_eq!(
            state(&mut agent, now + START_TIMEOUT).0,
            ManagedAgentState::Idle,
            "asking again keeps what the CLI reported"
        );
        let mut muse = tracker(Some("muse"), now);
        muse.evidence.observe(FrameReading::Replace(None));
        assert_eq!(
            state(&mut muse, now).0,
            ManagedAgentState::Starting,
            "an unrecognized screen at the start says nothing"
        );
        muse.evidence
            .observe(FrameReading::Replace(Some(ScreenState::Idle)));
        muse.evidence.observe(FrameReading::Replace(None));
        assert_eq!(reason(&mut muse), Some(StateReason::Unrecognized));
    }

    /// Devin lists its tools once per session, so its relay's reconnect to a replacement daemon
    /// is a live initializer of the run.
    fn devin_after_replacement(kept: Kept, started: Instant) -> StateTracker {
        let mut devin = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("devin")),
            started,
            kept,
            None,
            None,
        );
        devin
            .evidence
            .observe(FrameReading::Replace(Some(ScreenState::Idle)));
        devin.recovered(started + START_TIMEOUT * 10);
        devin.tools_connections(ToolsConnections {
            initialized: 1,
            verified: true,
            ..ToolsConnections::new(crate::runtime::agent::FIRST_RUN, true)
        });
        devin
    }

    #[test]
    fn a_deferred_catalog_listed_before_daemon_replacement_is_available_after_the_reconnect() {
        let started = Instant::now();
        let mut before = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("devin")),
            started,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        before
            .evidence
            .observe(FrameReading::Replace(Some(ScreenState::Idle)));
        before.tools_connection(true);
        assert_eq!(
            before.read(started, Viewing::Unwatched).tools,
            ToolsState::Available
        );

        // The facts travel through the run's state file to the replacement daemon.
        let file = serde_json::to_vec(&before.kept()).unwrap();
        let mut after = devin_after_replacement(serde_json::from_slice(&file).unwrap(), started);
        let later = started + START_TIMEOUT * 12;
        let reading = after.read(later, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools, reading.tools_reason),
            (ManagedAgentState::Idle, ToolsState::Available, None)
        );
    }

    #[test]
    fn a_deferred_catalog_never_listed_keeps_waiting_after_daemon_replacement() {
        let started = Instant::now();
        // A state file written before this fact existed has no `tools_listed`.
        let file = serde_json::to_vec(&Kept::new_run(ToolsGiven::Injected)).unwrap();
        assert!(!String::from_utf8_lossy(&file).contains("tools_listed"));
        let mut after = devin_after_replacement(serde_json::from_slice(&file).unwrap(), started);
        let later = started + START_TIMEOUT * 12;
        let reading = after.read(later, Viewing::Unwatched);
        assert_eq!(
            (reading.tools, reading.tools_reason),
            (ToolsState::Connecting, None)
        );
    }

    /// START-46: Each disconnect of the last relay keeps the tools' reading for two seconds, and a
    /// relay that connects within them ends the hold, as when Grok Build replaces its connection.
    #[test]
    fn start_46_a_last_relay_disconnect_keeps_the_reading_for_two_seconds() {
        let started = Instant::now();
        let mut agent = StateTracker::new(
            Some(grok()),
            started,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        agent
            .evidence
            .observe(FrameReading::Replace(Some(ScreenState::Working)));
        let mut connections = ToolsConnections::new(FIRST_RUN, true);
        let closed = started + START_TIMEOUT * 2;
        connections.connect(ToolsStage::Listed);
        connections.disconnect(ToolsStage::Listed, closed);
        // A watch can deliver the list and disconnect together when the actor is busy.
        agent.tools_connections(connections);
        let reading = agent.read(closed, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools, reading.wake),
            (
                ManagedAgentState::Working,
                ToolsState::Available,
                Some(closed + STATE_HOLD),
            )
        );

        let replaced = closed + Duration::from_millis(100);
        connections.connect(ToolsStage::Listed);
        agent.tools_connections(connections);
        let reading = agent.read(replaced, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools, reading.wake),
            (ManagedAgentState::Working, ToolsState::Available, None)
        );

        connections.disconnect(ToolsStage::Listed, replaced);
        agent.tools_connections(connections);
        let ends = replaced + STATE_HOLD;
        let reading = agent.read(ends - Duration::from_millis(1), Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools, reading.wake),
            (
                ManagedAgentState::Working,
                ToolsState::Available,
                Some(ends)
            )
        );
        let reading = agent.read(ends, Viewing::Unwatched);
        assert_eq!(
            (
                reading.state,
                reading.tools,
                reading.tools_reason,
                reading.wake
            ),
            (
                ManagedAgentState::Error,
                ToolsState::Unavailable,
                Some(ToolsReason::Disconnected),
                None
            )
        );
    }

    #[test]
    fn a_tool_connection_lost_during_startup_reports_an_error_when_the_hold_ends() {
        let started = Instant::now();
        let mut agent = StateTracker::new(
            Some(grok()),
            started,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        agent
            .evidence
            .observe(FrameReading::Replace(Some(ScreenState::Idle)));
        let mut connections = ToolsConnections::new(FIRST_RUN, true);
        connections.connect(ToolsStage::Listed);
        let closed = started + Duration::from_secs(4);
        connections.disconnect(ToolsStage::Listed, closed);
        agent.tools_connections(connections);
        let reading = agent.read(closed + STATE_HOLD, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools, reading.tools_reason),
            (
                ManagedAgentState::Error,
                ToolsState::Unavailable,
                Some(ToolsReason::Disconnected),
            )
        );
    }

    /// START-46: a88, an OpenCode run among 50 CLIs started at once on six cores, showed its input
    /// and reported Idle, and its tools had not connected 30 seconds after its start. The daemon log
    /// says once why it is in Error, and once each when its relay connected and its tools were listed.
    #[test]
    fn a_ready_cli_whose_tools_miss_the_start_bound_logs_why_it_is_in_error() {
        let started = Instant::now();
        let mut a88 = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("opencode")),
            started,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        a88.take(vec![StatusEvent::Asked, report("state=idle:app=opencode")]);
        let before = a88.read(started, Viewing::Unwatched);
        assert_eq!(before.state, ManagedAgentState::Starting);
        assert_eq!(entered_error(ManagedAgentState::Starting, &before), None);

        let bound = started + START_TIMEOUT;
        let reading = a88.read(bound, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools_reason),
            (ManagedAgentState::Error, Some(ToolsReason::NotConnected))
        );
        assert_eq!(
            entered_error(before.state, &reading).as_deref(),
            Some(
                "is in Error: its Facade Framework tools did not connect within 30 seconds of \
                 startup. Its CLI keeps running"
            )
        );
        assert_eq!(
            entered_error(ManagedAgentState::Error, &reading),
            None,
            "only entering Error is logged"
        );

        let connected = ToolsConnections {
            verified: true,
            connected_at: Some(started + Duration::from_millis(34_250)),
            ..ToolsConnections::new(crate::runtime::agent::FIRST_RUN, true)
        };
        assert_eq!(
            a88.tools_connections(connected),
            ["its Facade server connected 34.2 seconds after its CLI started"]
        );
        let listed = ToolsConnections {
            listed: 1,
            listed_at: Some(started + Duration::from_millis(36_000)),
            ..connected
        };
        assert_eq!(
            a88.tools_connections(listed),
            ["its Facade tools were listed, ready to use, 36.0 seconds after its CLI started"]
        );
        assert!(
            a88.tools_connections(listed).is_empty(),
            "a reconnect is not logged again"
        );
        assert_eq!(
            a88.read(bound, Viewing::Unwatched).state,
            ManagedAgentState::Idle,
            "it leaves Error once its tools are there"
        );
    }

    /// START-44, START-46: a4, a Codex 0.172.0 run among 100 CLIs started at once on six cores,
    /// still showed its loading screen when its startup and its tools' deadline passed together,
    /// and reported that it was ready 46 seconds after its start. Its Error says that its CLI had
    /// not finished starting, and its tools read as unavailable until its relay lists them.
    #[test]
    fn start_46_tools_that_miss_the_bound_of_a_cli_still_starting_leave_it_not_ready() {
        let start = Instant::now();
        let mut a4 = tracker(Some("codex"), start);
        a4.restarted(start, ToolsGiven::Injected);
        let before = a4.read(start, Viewing::Unwatched);
        assert_eq!(before.state, ManagedAgentState::Starting);

        let reading = a4.read(start + START_TIMEOUT, Viewing::Unwatched);
        assert_eq!(
            (
                reading.state,
                reading.detail.as_ref().and_then(|detail| detail.reason),
                reading.tools,
                reading.tools_reason,
            ),
            (
                ManagedAgentState::Error,
                Some(StateReason::NotReady),
                ToolsState::Unavailable,
                Some(ToolsReason::NotConnected),
            )
        );
        assert_eq!(
            entered_error(before.state, &reading).as_deref(),
            Some(
                "is in Error: its CLI's activity could not be determined within 30 seconds of \
                 startup. Its CLI keeps running"
            )
        );

        let ready = start + Duration::from_millis(46_400);
        a4.take(vec![report("state=idle")]);
        a4.tools_connection(true);
        assert_eq!(state(&mut a4, ready).0, ManagedAgentState::Idle);
    }

    /// START-44: one CPU interval and one interval of output buy time, then silence expires.
    #[test]
    fn startup_progress_buys_five_seconds_and_stops_when_progress_stops() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut agent = tracker(Some("codex"), start);
        assert_eq!(agent.advance_startup(start, true, || None), Some(at(25)));
        agent.advance_startup(at(25), true, || Some(Duration::from_millis(200)));
        assert_eq!(
            agent.advance_startup(at(30), true, || Some(Duration::from_millis(300))),
            Some(at(35))
        );
        assert_eq!(state(&mut agent, at(30)).0, ManagedAgentState::Starting);
        agent.startup_wrote(at(32), 46);
        agent.startup_wrote(at(34), 18);
        assert_eq!(
            agent.advance_startup(at(35), true, || Some(Duration::from_millis(301))),
            Some(at(40))
        );
        assert_eq!(agent.advance_startup(at(40), true, || None), None);
        let reading = agent.read(at(40), Viewing::Unwatched);
        assert_eq!(reading.state, ManagedAgentState::Error);
        assert_eq!(
            entered_error(ManagedAgentState::Starting, &reading).as_deref(),
            Some(
                "is in Error: its CLI last showed startup progress 34 seconds after it started. Its CLI keeps running"
            )
        );
        agent.startup_wrote(at(41), 1_024);
        assert_eq!(agent.advance_startup(at(41), false, || None), None);
        assert_eq!(state(&mut agent, at(41)).0, ManagedAgentState::Error);
    }

    /// MSG-28. A CLI is starting for delivery until it shows or reports a state, at most until its
    /// start window ends, whether or not the tools it was given have connected.
    #[test]
    fn msg_28_a_cli_is_starting_until_it_shows_a_state_whatever_its_tools() {
        let start = Instant::now();
        let mut agent = tracker(Some("codex"), start);
        agent.restarted(start, ToolsGiven::Injected);
        let soon = start + Duration::from_secs(1);
        assert!(agent.cli_starting(soon));
        agent.take(vec![report("state=idle")]);
        assert_eq!(
            agent.read(soon, Viewing::Unwatched).tools,
            ToolsState::Connecting
        );
        assert_eq!(state(&mut agent, soon).0, ManagedAgentState::Starting);
        assert!(!agent.cli_starting(soon));
        // A CLI that shows nothing is starting only until its start window ends.
        let mut silent = tracker(Some("codex"), start);
        silent.restarted(start, ToolsGiven::Injected);
        assert!(silent.cli_starting(start + START_TIMEOUT - Duration::from_millis(1)));
        assert!(!silent.cli_starting(start + START_TIMEOUT));
    }

    /// START-44, START-46: the verified relay can justify a silent Codex resume.
    #[test]
    fn a_verified_relay_buys_time_for_a_silent_codex_resume() {
        let start = Instant::now();
        let mut agent = tracker(Some("codex"), start);
        agent.restarted(start, ToolsGiven::Injected);
        let connections = ToolsConnections {
            connected_at: Some(start + Duration::from_millis(26_600)),
            ..ToolsConnections::new(crate::runtime::agent::FIRST_RUN, true)
        };
        agent.tools_connections(connections);
        let ready = start + Duration::from_secs(125);
        assert_eq!(
            agent.advance_startup(start + START_TIMEOUT, false, || None),
            Some(start + Duration::from_millis(146_600))
        );
        assert_eq!(state(&mut agent, ready).0, ManagedAgentState::Starting);
        assert_eq!(
            agent.read(ready, Viewing::Unwatched).tools,
            ToolsState::Connecting
        );
        agent.tools_connection(true);
        agent.take(vec![report("state=idle")]);
        assert_eq!(state(&mut agent, ready).0, ManagedAgentState::Idle);
        assert_eq!(agent.advance_startup(ready, true, || panic!()), None);
    }

    /// START-46: a held disconnect wakes when its hold ends, then only native startup can wake.
    #[test]
    fn a_held_relay_disconnect_keeps_only_the_extended_native_wake() {
        let start = Instant::now();
        let mut agent = StateTracker::new(
            Some(grok()),
            start,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        let first_bound = start + START_TIMEOUT;
        let closed = first_bound - Duration::from_secs(3);
        let mut connections = ToolsConnections::new(FIRST_RUN, true);
        connections.connect(ToolsStage::Listed);
        connections.disconnect(ToolsStage::Listed, closed);
        agent.tools_connections(connections);
        let reading = agent.read(closed, Viewing::Unwatched);
        assert_eq!(
            (reading.tools, reading.wake),
            (ToolsState::Available, Some(closed + STATE_HOLD))
        );

        agent.startup_wrote(closed, 64);
        let extended = first_bound + Duration::from_secs(5);
        assert_eq!(
            agent.advance_startup(first_bound, false, || None),
            Some(extended)
        );
        let reading = agent.read(first_bound, Viewing::Unwatched);
        assert_eq!(reading.state, ManagedAgentState::Error);
        assert_eq!(reading.tools_reason, Some(ToolsReason::Disconnected));
        assert_eq!(reading.wake, Some(extended));
    }

    /// START-44 and START-46: sustained activity reaches the cap. Tool expiry reports its bound
    /// once and keeps the same explanation on later reads.
    #[test]
    fn startup_progress_cannot_extend_past_the_cap() {
        let start = Instant::now();
        let mut native = tracker(Some("codex"), start);
        let mut tools = tracker(Some("codex"), start);
        tools.restarted(start, ToolsGiven::Injected);
        tools.take(vec![report("state=idle")]);
        for seconds in (30..=150).step_by(5) {
            let now = start + Duration::from_secs(seconds);
            for agent in [&mut native, &mut tools] {
                agent.startup_wrote(now - Duration::from_secs(1), 64);
                agent.advance_startup(now, false, || None);
                if seconds < 150 {
                    assert_eq!(state(agent, now).0, ManagedAgentState::Starting);
                }
            }
        }
        let cap = start + Duration::from_secs(150);
        assert_eq!(
            native
                .read(cap, Viewing::Unwatched)
                .detail
                .unwrap()
                .text
                .as_deref(),
            Some("its CLI did not finish starting within 150 seconds")
        );
        for now in [cap, cap + Duration::from_secs(20)] {
            let reading = tools.read(now, Viewing::Unwatched);
            assert_eq!(reading.tools_reason, Some(ToolsReason::NotConnected));
            assert_eq!(
                reading.detail.unwrap().text.as_deref(),
                Some("its Facade Framework tools did not connect within 150 seconds of startup")
            );
        }
    }

    /// START-46: A relay that had initialized keeps that reading even if a later relay lists tools.
    #[test]
    fn start_46_a_stopping_run_keeps_an_initialized_relay_reading() {
        let now = Instant::now();
        let mut agent = tracker(Some("codex"), now);
        agent.restarted(now, ToolsGiven::Injected);
        agent.take(vec![report("state=idle")]);
        let mut connections = ToolsConnections::new(FIRST_RUN, true);
        connections.connect(ToolsStage::Initialized);
        agent.tools_connections(connections);
        assert_eq!(
            agent.read(now, Viewing::Unwatched).tools,
            ToolsState::Connecting
        );

        connections.stopping = true;
        connections.disconnect(ToolsStage::Initialized, now);
        agent.tools_connections(connections);
        assert_eq!(
            agent.read(now, Viewing::Unwatched).tools,
            ToolsState::Connecting
        );

        connections.connect(ToolsStage::Listed);
        agent.tools_connections(connections);
        assert_eq!(
            agent.read(now, Viewing::Unwatched).tools,
            ToolsState::Connecting
        );
    }

    /// START-46: A stop that begins within the two seconds keeps the reading until the run ends, and
    /// a refused one gives back the actual reading. A stop that begins after them changes nothing.
    #[test]
    fn start_46_a_stop_within_the_hold_keeps_the_reading_until_the_run_ends() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut agent = tracker(Some("codex"), now);
        agent.restarted(now, ToolsGiven::Injected);
        agent.take(vec![report("state=idle")]);
        let disconnected = || {
            let mut connections = ToolsConnections::new(FIRST_RUN, true);
            connections.connect(ToolsStage::Listed);
            connections.disconnect(ToolsStage::Listed, now);
            connections
        };

        let mut connections = disconnected();
        connections.stop(now + Duration::from_secs(1));
        agent.tools_connections(connections);
        let reading = agent.read(later, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools),
            (ManagedAgentState::Idle, ToolsState::Available)
        );
        connections.clear_stop();
        agent.tools_connections(connections);
        let reading = agent.read(later, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools_reason),
            (ManagedAgentState::Error, Some(ToolsReason::Disconnected))
        );

        let mut connections = disconnected();
        connections.stop(now + STATE_HOLD);
        agent.tools_connections(connections);
        let reading = agent.read(later, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools_reason),
            (ManagedAgentState::Error, Some(ToolsReason::Disconnected))
        );
    }

    /// A run given Facade Framework's tools starts until its CLI shows what it does and its server connects.
    /// Tools that do not connect within the start's bound, that its rule gives but Facade Framework could
    /// not, or whose server's connection closes make it an error, though a CLI waiting for the
    /// person shows that first. A run not given them is as before.
    #[test]
    fn tools_given_to_a_run_must_connect_and_stay_connected() {
        let now = Instant::now();
        let given = |tools| {
            StateTracker::new(
                crate::runtime::catalog::cli_if_valid(Some("fake")),
                now,
                Kept::new_run(tools),
                None,
                None,
            )
        };
        let tools = |agent: &mut StateTracker, at| {
            let reading = agent.read(at, Viewing::Unwatched);
            (reading.state, reading.tools, reading.tools_reason)
        };
        let unusable = Some(StateDetail {
            reason: Some(StateReason::ToolsUnavailable),
            ..StateDetail::default()
        });

        let mut agent = given(ToolsGiven::Injected);
        agent.take(vec![report("state=idle")]);
        assert_eq!(
            tools(&mut agent, now),
            (ManagedAgentState::Starting, ToolsState::Connecting, None),
            "shown, but its tools not there yet"
        );
        assert_eq!(
            agent.read(now, Viewing::Unwatched).wake,
            Some(now + START_TIMEOUT),
            "it looks again at the bound"
        );
        agent.tools_connection(true);
        assert_eq!(
            tools(&mut agent, now),
            (ManagedAgentState::Idle, ToolsState::Available, None)
        );
        agent.tools_connection(false);
        assert_eq!(
            tools(&mut agent, now),
            (
                ManagedAgentState::Error,
                ToolsState::Unavailable,
                Some(ToolsReason::Disconnected)
            )
        );
        assert_eq!(
            state(&mut agent, now),
            (ManagedAgentState::Error, unusable.clone())
        );
        agent.take(vec![report("state=blocked:kind=question")]);
        assert_eq!(
            state(&mut agent, now).0,
            ManagedAgentState::WaitingForYou,
            "a question goes first"
        );
        agent.take(vec![report("state=idle")]);
        agent.tools_connection(true);
        assert_eq!(
            tools(&mut agent, now),
            (ManagedAgentState::Idle, ToolsState::Available, None),
            "a server that connects again"
        );

        let mut silent = given(ToolsGiven::Injected);
        silent.take(vec![report("state=idle")]);
        assert_eq!(
            tools(&mut silent, now + START_TIMEOUT),
            (
                ManagedAgentState::Error,
                ToolsState::Unavailable,
                Some(ToolsReason::NotConnected)
            )
        );
        let mut not_given = given(ToolsGiven::NotGiven);
        not_given.take(vec![report("state=idle")]);
        assert_eq!(
            tools(&mut not_given, now),
            (
                ManagedAgentState::Error,
                ToolsState::Unavailable,
                Some(ToolsReason::NotGiven)
            )
        );
        let mut plain = given(ToolsGiven::NotInjected);
        plain.take(vec![report("state=idle")]);
        assert_eq!(
            tools(&mut plain, now),
            (ManagedAgentState::Idle, ToolsState::NotInjected, None)
        );

        // A daemon that recovers the run waits the start's bound from its recovery for the server
        // to connect to it.
        let later = now + START_TIMEOUT * 10;
        let mut recovered = given(ToolsGiven::Injected);
        recovered.take(vec![report("state=idle")]);
        recovered.recovered(later);
        assert_eq!(tools(&mut recovered, later).1, ToolsState::Connecting);
        assert_eq!(
            tools(&mut recovered, later + START_TIMEOUT).2,
            Some(ToolsReason::NotConnected)
        );
        recovered.ended(
            &ProcessExit {
                code: Some(0),
                signal: None,
                reason: None,
                at: "t".into(),
            },
            false,
            None,
        );
        assert_eq!(
            tools(&mut recovered, later),
            (
                ManagedAgentState::Ended,
                ToolsState::Unavailable,
                Some(ToolsReason::Ended)
            )
        );
        let mut restarted = given(ToolsGiven::NotGiven);
        restarted.restarted(later, ToolsGiven::Injected);
        assert_eq!(
            tools(&mut restarted, later).1,
            ToolsState::Connecting,
            "a resumed run is given its tools anew"
        );
    }

    #[test]
    fn start_diagnosis_requires_expiry_and_missing_native_readiness() {
        let started = Instant::now();
        let deadline = started + START_TIMEOUT;
        for tools in [ToolsGiven::NotInjected, ToolsGiven::Injected] {
            let mut agent =
                StateTracker::new(Some(grok()), started, Kept::new_run(tools), None, None);
            let reading = agent.read(started, Viewing::Unwatched);
            assert!(!agent.missed_native_start(started, &reading));

            let reading = agent.read(deadline, Viewing::Unwatched);
            assert!(agent.missed_native_start(deadline, &reading));

            agent
                .evidence
                .observe(FrameReading::Replace(Some(ScreenState::Idle)));
            let reading = agent.read(deadline, Viewing::Unwatched);
            assert!(!agent.missed_native_start(deadline, &reading));
        }
    }

    #[test]
    fn a_cli_started_by_its_rule_that_shows_nothing_within_its_start_s_bound_is_an_error() {
        let now = Instant::now();
        let late = now + START_TIMEOUT;
        let not_started = Some(StateDetail {
            reason: Some(StateReason::NotReady),
            ..StateDetail::default()
        });
        let mut fake = tracker(Some("fake"), now);
        assert_eq!(state(&mut fake, now).0, ManagedAgentState::Starting);
        assert_eq!(
            state(&mut fake, late),
            (ManagedAgentState::Error, not_started.clone())
        );
        let mut asked = tracker(Some("fake"), now);
        asked.take(vec![StatusEvent::Asked]);
        assert_eq!(
            state(&mut asked, late),
            (ManagedAgentState::Error, not_started.clone()),
            "a CLI that asked and never reported"
        );
        let mut muse = tracker(Some("muse"), now);
        muse.evidence.observe(FrameReading::Replace(None));
        assert_eq!(
            state(&mut muse, late),
            (ManagedAgentState::Error, not_started),
            "Muse's screen unrecognized since its start"
        );
        assert_eq!(
            state(&mut tracker(None, now), late).0,
            ManagedAgentState::Unknown,
            "a program without a rule"
        );
        fake.take(vec![report("state=working"), report("state=clear")]);
        assert_eq!(
            state(&mut fake, late).0,
            ManagedAgentState::Unknown,
            "activity unknown later in a run is no error"
        );
    }

    #[test]
    fn muse_s_screen_stands_in_for_reports_until_it_sends_one() {
        let now = Instant::now();
        let mut muse = tracker(Some("muse"), now);
        assert!(muse.reads_screen());
        muse.evidence
            .observe(FrameReading::Replace(Some(ScreenState::Blocked(
                BlockKind::Auth,
            ))));
        assert!(!muse.has_report_evidence());
        assert_eq!(
            state(&mut muse, now),
            (
                ManagedAgentState::WaitingForYou,
                detail(Some(WaitKind::Auth), None, None, None)
            )
        );
        muse.take(vec![StatusEvent::Asked]);
        assert!(!muse.reads_screen());
        assert_eq!(
            state(&mut muse, now).0,
            ManagedAgentState::Unknown,
            "once it asks, it reports"
        );
        muse.evidence
            .observe(FrameReading::Replace(Some(ScreenState::Working)));
        assert_eq!(
            state(&mut muse, now).0,
            ManagedAgentState::Unknown,
            "its screen no longer counts"
        );
    }

    /// MSG-48, MSG-49: Muse Code 1.4.25 on Windows at 120 by 30, recorded in a stress run, counted
    /// from 1 to 300 in an answer taller than its screen and sent no reports. The turn is Working
    /// and then done, never left Unknown.
    #[test]
    fn muse_s_turn_with_an_answer_taller_than_the_screen_ends_done() {
        let log = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../drivers/tests/cases/muse/state/muse-1.4.25-win32-long-answer.log"
        ))
        .unwrap();
        let mut rest = log.strip_prefix(b"facade screen log\n".as_slice()).unwrap();
        let now = Instant::now();
        let mut muse = tracker(Some("muse"), now);
        let mut screen = Screen::new(120, 30, 0);
        let mut worked = false;
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let length = std::str::from_utf8(&rest[..end]).unwrap();
            let length = length.strip_prefix("output ").unwrap().parse().unwrap();
            let (bytes, after) = rest[end + 1..].split_at(length);
            screen.feed(bytes);
            rest = &after[1..];
            muse.observe(&screen.view().into());
            worked |= state(&mut muse, now).0 == ManagedAgentState::Working;
        }
        assert!(worked);
        let later = now + STATE_HOLD;
        assert_eq!(state(&mut muse, later).0, ManagedAgentState::JustDone);
        muse.seen();
        assert_eq!(state(&mut muse, later).0, ManagedAgentState::Idle);
    }

    /// MSG-48, MSG-49: after its answer, Muse Code 1.4.25 on Windows hangs `└ Hooks running ·
    /// Stop · 0s` under its working line while its hooks run. Made from the rows it drew, not
    /// recorded: the turn stays Working over that row and then ends done.
    #[test]
    fn muse_s_turn_ends_done_after_its_working_line_shows_a_hook_running() {
        let border = "─".repeat(120);
        let screen = |transcript: &str| {
            let mut screen = Screen::new(120, 30, 0);
            screen.feed(
                format!(
                    "\r\n  Muse Code 1.4.25\r\n\r\n{transcript}\r\n\r\n{border}\r\n❯ \r\n{border}\
                     \r\n  muse-ember-1.0 · none · C:\\scratch\\work · Launch overrides"
                )
                .as_bytes(),
            );
            screen
        };
        let answer = "\x1b[1m◆\x1b[22m 1591";
        let working = format!("{answer}\r\n\r\n◈ Working (6s · esc to interrupt)");
        let now = Instant::now();
        let later = now + STATE_HOLD;
        let mut muse = tracker(Some("muse"), now);
        let mut states = Vec::new();
        muse.observe(&screen(&working).view().into());
        states.push(state(&mut muse, now).0);
        let hook = format!("{working}\r\n└ Hooks running · Stop · 0s");
        muse.observe(&screen(&hook).view().into());
        states.push(state(&mut muse, now).0);
        muse.observe(&screen(answer).view().into());
        states.push(state(&mut muse, now).0);
        states.push(state(&mut muse, later).0);
        use ManagedAgentState::{JustDone, Working};
        assert_eq!(states, [Working, Working, Working, JustDone]);
    }

    /// Muse Code reports an answer that asks the person something as a question. Its turn has ended
    /// and its input is there, so nothing waits for the person.
    #[test]
    fn a_question_that_ends_muse_s_answer_is_a_finished_turn() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let question = || vec![report("state=blocked:kind=question")];
        let mut muse = tracker(Some("muse"), now);
        muse.take(vec![StatusEvent::Asked, report("state=working")]);
        assert_eq!(state(&mut muse, now).0, ManagedAgentState::Working);
        muse.take(question());
        assert_eq!(
            state(&mut muse, now).0,
            ManagedAgentState::WaitingForYou,
            "its input is not there"
        );
        assert!(muse.observe_question_composer(true));
        assert_eq!(muse.native_wait(), None);
        state(&mut muse, now);
        assert_eq!(state(&mut muse, later).0, ManagedAgentState::JustDone);

        muse.take(question());
        assert_eq!(muse.native_wait(), Some(WaitKind::Question));
        assert!(!muse.observe_question_composer(false));
        assert_eq!(muse.native_wait(), Some(WaitKind::Question));

        muse.take(vec![report("state=blocked:kind=permission")]);
        assert!(!muse.observe_question_composer(true));
        assert_eq!(
            state(&mut muse, later).0,
            ManagedAgentState::WaitingForYou,
            "an approval waits wherever it shows"
        );

        let mut claude = tracker(Some("claude"), now);
        claude.take([vec![StatusEvent::Asked], question()].concat());
        assert!(!claude.observe_question_composer(true));
        assert_eq!(
            state(&mut claude, now).0,
            ManagedAgentState::WaitingForYou,
            "another CLI's question waits"
        );
    }

    /// A menu or question on the CLI's screen in place of its input waits for the person, ahead of
    /// the bound on its tools, which does not run while it waits: the bounds on its start and its
    /// tools run again from the answer.
    #[test]
    fn a_question_on_the_screen_waits_for_the_person_and_holds_the_bounds() {
        let now = Instant::now();
        let mut agent = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("fake")),
            now,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        agent.asks(Some(WaitKind::Unknown), now);
        let late = now + START_TIMEOUT + Duration::from_secs(5);
        let reading = agent.read(late, Viewing::Unwatched);
        let waits = Some(StateDetail {
            kind: Some(WaitKind::Unknown),
            ..StateDetail::default()
        });
        assert_eq!(
            (reading.state, reading.detail, reading.tools, reading.wake),
            (
                ManagedAgentState::WaitingForYou,
                waits,
                ToolsState::Connecting,
                None
            )
        );
        agent.asks(None, late);
        let reading = agent.read(late, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools, reading.wake),
            (
                ManagedAgentState::Starting,
                ToolsState::Connecting,
                Some(late + START_TIMEOUT)
            )
        );
        let reading = agent.read(late + START_TIMEOUT, Viewing::Unwatched);
        assert_eq!(
            (reading.state, reading.tools),
            (ManagedAgentState::Error, ToolsState::Unavailable),
            "the tools' bound ran from the answer"
        );
        agent.take(vec![report("state=blocked:kind=permission")]);
        agent.asks(Some(WaitKind::Auth), late + START_TIMEOUT);
        let reading = agent.read(late + START_TIMEOUT, Viewing::Unwatched);
        assert_eq!(
            reading.detail.and_then(|detail| detail.kind),
            Some(WaitKind::Permission),
            "what the CLI reports goes first"
        );
    }

    #[test]
    fn a_sign_in_interaction_explains_an_idle_cli_s_wait() {
        let now = Instant::now();
        let mut agent = tracker(Some("fake"), now);
        agent.take(vec![report("state=idle")]);
        agent.asks(Some(WaitKind::Auth), now);
        assert_eq!(
            state(&mut agent, now),
            (
                ManagedAgentState::WaitingForYou,
                detail(Some(WaitKind::Auth), None, None, None)
            )
        );

        agent.take(vec![report("state=error")]);
        assert_eq!(state(&mut agent, now), (ManagedAgentState::Error, None));

        agent.take(vec![report("state=idle")]);
        agent.asks(Some(WaitKind::Unknown), now);
        assert_eq!(
            state(&mut agent, now),
            (
                ManagedAgentState::WaitingForYou,
                detail(Some(WaitKind::Unknown), None, None, None)
            )
        );
        agent.asks(None, now);
        assert_eq!(state(&mut agent, now), (ManagedAgentState::Idle, None));
    }

    #[test]
    fn a_sign_in_from_the_screen_state_reader_holds_the_tool_deadline() {
        let now = Instant::now();
        let mut agent = StateTracker::new(
            Some(grok()),
            now,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(
            "    Select ↑/↓ | Continue Enter | Continue signed out Esc | Quit Ctrl+q".as_bytes(),
        );
        agent.observe(&screen.view().into());
        agent.asks(None, now);

        let later = now + START_TIMEOUT * 2;
        let reading = agent.read(later, Viewing::Unwatched);
        assert_eq!(reading.state, ManagedAgentState::WaitingForYou);
        assert_eq!(reading.tools, ToolsState::Connecting);
        assert_eq!(agent.start_bound(), None);

        screen.feed(b"\x1b[2J\x1b[H");
        agent.observe(&screen.view().into());
        agent.asks(None, later);
        assert_eq!(agent.start_bound(), Some(later + START_TIMEOUT));
        let reading = agent.read(later + START_TIMEOUT, Viewing::Unwatched);
        assert_eq!(reading.state, ManagedAgentState::Error);
        assert_eq!(reading.tools_reason, Some(ToolsReason::NotConnected));
    }

    #[test]
    fn a_startup_confirmation_restarts_the_bound_after_the_person_answers() {
        let now = Instant::now();
        let mut agent = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("qoder")),
            now,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(b" Waiting for user confirmation...");
        agent.observe(&screen.view().into());
        agent.asks(None, now);

        let answered = now + START_TIMEOUT * 2;
        let reading = agent.read(answered, Viewing::Unwatched);
        assert_eq!(reading.state, ManagedAgentState::WaitingForYou);
        assert_eq!(reading.tools, ToolsState::Connecting);
        assert_eq!(reading.wake, None);
        assert_eq!(agent.start_bound(), None);

        screen.feed(b"\x1b[2J\x1b[H");
        agent.observe(&screen.view().into());
        agent.asks(None, answered);
        assert_eq!(agent.start_bound(), Some(answered + START_TIMEOUT));
        assert_eq!(
            agent.read(answered, Viewing::Unwatched).tools,
            ToolsState::Connecting
        );
        assert_eq!(
            agent
                .read(answered + START_TIMEOUT, Viewing::Unwatched)
                .tools_reason,
            Some(ToolsReason::NotConnected)
        );
    }

    #[test]
    fn a_screen_permission_does_not_reopen_an_expired_tool_deadline() {
        let now = Instant::now();
        let mut agent = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("qoder")),
            now,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        let deadline = now + START_TIMEOUT;
        assert_eq!(
            agent.read(deadline, Viewing::Unwatched).tools_reason,
            Some(ToolsReason::NotConnected)
        );

        let mut screen = Screen::new(80, 24, 0);
        screen.feed(b" Waiting for user confirmation...");
        agent.observe(&screen.view().into());
        agent.asks(None, deadline);
        let reading = agent.read(deadline, Viewing::Unwatched);
        assert_eq!(reading.state, ManagedAgentState::WaitingForYou);
        assert_eq!(
            reading.detail.and_then(|detail| detail.kind),
            Some(WaitKind::Permission)
        );
        assert_eq!(reading.tools_reason, Some(ToolsReason::NotConnected));
        assert_eq!(agent.start_bound(), Some(deadline));
    }

    /// A run whose start could not ready its tools has them not started, but nothing is decided
    /// about them while its CLI asks the person something: they read connecting until the question
    /// is answered.
    #[test]
    fn tools_a_start_could_not_ready_read_connecting_while_the_cli_asks() {
        let now = Instant::now();
        let mut agent = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("agy")),
            now,
            Kept::new_run(ToolsGiven::Injected),
            None,
            None,
        );
        agent.tools_not_started();
        agent.asks(Some(WaitKind::Unknown), now);
        let reading = agent.read(now, Viewing::Unwatched);
        assert_eq!(
            (reading.tools, reading.tools_reason),
            (ToolsState::Connecting, None),
            "while the CLI asks"
        );
        agent.asks(None, now);
        let reading = agent.read(now, Viewing::Unwatched);
        assert_eq!(
            (reading.tools, reading.tools_reason),
            (ToolsState::Unavailable, Some(ToolsReason::NotStarted)),
            "once answered"
        );
    }

    /// Working a CLI shows before it is asked to do anything is no turn: its start-up, also after
    /// it first rested, as Codex 0.167.0 works on after its first idle when it starts slowly. An
    /// Enter typed into it that does not answer a question it shows makes its working a turn from
    /// then on, also for a daemon that keeps the run anew.
    #[test]
    fn working_is_a_turn_only_once_the_cli_was_asked_to_do_something() {
        let now = Instant::now();
        let start = || {
            StateTracker::new(
                crate::runtime::catalog::cli_if_valid(Some("fake")),
                now,
                Kept::new_run(ToolsGiven::NotInjected),
                None,
                None,
            )
        };
        let turn = |tracker: &mut StateTracker, at: Instant| {
            tracker.take(vec![report("state=working")]);
            state(tracker, at);
            tracker.take(vec![report("state=idle")]);
            state(tracker, at);
            state(tracker, at + STATE_HOLD).0
        };
        let mut unasked = start();
        assert_eq!(
            turn(&mut unasked, now),
            ManagedAgentState::Idle,
            "its start-up"
        );
        assert_eq!(
            turn(&mut unasked, now + STATE_HOLD),
            ManagedAgentState::Idle,
            "its start-up after its first rest"
        );
        unasked.asked();
        let mut kept = StateTracker::new(
            crate::runtime::catalog::cli_if_valid(Some("fake")),
            now,
            unasked.kept(),
            None,
            None,
        );
        for tracker in [&mut unasked, &mut kept] {
            assert_eq!(
                turn(tracker, now + STATE_HOLD * 2),
                ManagedAgentState::JustDone,
                "working after an Enter"
            );
            tracker.seen();
            assert_eq!(
                turn(tracker, now + STATE_HOLD * 3),
                ManagedAgentState::JustDone,
                "and its working after that"
            );
        }
        let mut answered = start();
        answered.asks(Some(WaitKind::Unknown), now);
        answered.asked();
        answered.asks(None, now);
        assert_eq!(
            turn(&mut answered, now),
            ManagedAgentState::Idle,
            "an Enter that answers the CLI's question"
        );
        answered.asked();
        assert_eq!(
            turn(&mut answered, now + STATE_HOLD),
            ManagedAgentState::JustDone,
            "an Enter once the question went"
        );
        let mut typed_to = start();
        typed_to.take(vec![report("state=working")]);
        state(&mut typed_to, now);
        typed_to.said(Submission {
            text: "go on".into(),
            sender: Sender::person(),
        });
        typed_to.take(vec![report("state=idle")]);
        state(&mut typed_to, now);
        assert_eq!(
            state(&mut typed_to, now + STATE_HOLD).0,
            ManagedAgentState::JustDone,
            "input with Enter while it started"
        );
        let mut resumed = tracker(Some("fake"), now);
        resumed.restarted(now, ToolsGiven::NotInjected);
        assert_eq!(
            turn(&mut resumed, now),
            ManagedAgentState::Idle,
            "a resumed run starts up anew"
        );
    }

    /// OpenCode reports a turn whose model call failed as a turn that ended. The error its screen
    /// shows for that turn makes the state an error, in OpenCode's words, until its next report.
    #[test]
    fn opencode_s_failed_turn_on_its_screen_is_an_error_until_its_next_report() {
        let now = Instant::now();
        let mut opencode = tracker(Some("opencode"), now);
        assert!(
            !opencode.reads_screen(),
            "its screen says nothing while it has not ended a turn"
        );
        opencode.take(vec![report("state=working")]);
        assert!(!opencode.reads_screen());
        opencode.take(vec![report("state=done")]);
        assert!(opencode.reads_screen());
        opencode
            .evidence
            .observe(FrameReading::Correct(Some(ScreenState::Error(
                "stand-in model: recorded, not answered".into(),
            ))));
        let error = Some(StateDetail {
            text: Some("stand-in model: recorded, not answered".into()),
            ..StateDetail::default()
        });
        assert_eq!(state(&mut opencode, now), (ManagedAgentState::Error, error));
        opencode.take(vec![report("state=working")]);
        assert_eq!(
            state(&mut opencode, now).0,
            ManagedAgentState::Working,
            "its next report ends the error"
        );
        opencode.take(vec![report("state=done")]);
        opencode.evidence.observe(FrameReading::Correct(None));
        state(&mut opencode, now);
        assert_eq!(
            state(&mut opencode, now + STATE_HOLD).0,
            ManagedAgentState::JustDone,
            "a turn its screen shows no error for"
        );
    }

    #[test]
    fn codex_s_finished_turn_narrows_its_working_report_until_its_screen_or_report_says_otherwise()
    {
        let now = Instant::now();
        let mut codex = tracker(Some("codex"), now);
        assert!(
            !codex.reads_screen(),
            "the correction reads only while Codex reports working"
        );
        codex.take(vec![report("state=working")]);
        state(&mut codex, now);
        codex
            .evidence
            .observe(FrameReading::Correct(Some(ScreenState::Idle)));
        assert_eq!(state(&mut codex, now).0, ManagedAgentState::Working);
        assert_eq!(
            state(&mut codex, now + STATE_HOLD).0,
            ManagedAgentState::JustDone
        );
        codex.seen();
        assert_eq!(
            state(&mut codex, now + STATE_HOLD).0,
            ManagedAgentState::Idle
        );
        codex.take(vec![report("state=working")]);
        assert_eq!(
            state(&mut codex, now + STATE_HOLD).0,
            ManagedAgentState::Idle,
            "the same report again keeps the correction"
        );
        codex.evidence.observe(FrameReading::Correct(None));
        assert_eq!(
            state(&mut codex, now + STATE_HOLD).0,
            ManagedAgentState::Working,
            "a new turn on the screen ends it"
        );
        assert_eq!(
            codex.kept().reported,
            Some(EvidenceState::Working),
            "the CLI's own report is what is kept"
        );
    }

    #[test]
    fn an_ended_run_says_how_and_a_resumed_one_starts_anew_keeping_what_was_said() {
        let exit = |code: Option<i32>, signal: Option<&str>| ProcessExit {
            code,
            signal: signal.map(Into::into),
            reason: None,
            at: "t".into(),
        };
        let now = Instant::now();
        let mut agent = tracker(None, now);
        let stopper = Stopper::Agent {
            machine_id: "m".into(),
            agent_id: "a7".into(),
        };
        for (exit, stopped, how) in [
            (exit(Some(3), None), false, Some(HowEnded::Crashed)),
            (exit(None, Some("SIGSEGV")), false, Some(HowEnded::Crashed)),
            (exit(Some(0), None), true, Some(HowEnded::Stopped)),
            (exit(None, None), true, Some(HowEnded::Stopped)),
            (exit(None, None), false, None),
        ] {
            agent.ended(&exit, stopped, Some(stopper.clone()));
            let detail = agent.read(now, Viewing::Unwatched).detail;
            assert_eq!(
                detail.as_ref().and_then(|detail| detail.how),
                how,
                "{exit:?}, stopped {stopped}"
            );
            // LIFE-15: only a stop says who asked for it.
            assert_eq!(
                detail.and_then(|detail| detail.stopped_by),
                stopped.then(|| stopper.clone()),
                "{exit:?}, stopped {stopped}"
            );
        }
        // The facts kept beside the screen bring the stopper back to the next daemon; facts an
        // earlier build kept say only that a stop ended the run.
        let hangup = exit(None, Some("SIGHUP"));
        agent.ended(&hangup, true, Some(Stopper::CommandLine));
        let file = serde_json::to_vec(&agent.kept()).unwrap();
        for (kept, stopped_by) in [
            (
                serde_json::from_slice(&file).unwrap(),
                Some(Stopper::CommandLine),
            ),
            (serde_json::from_str(r#"{"stopped":true}"#).unwrap(), None),
        ] {
            let detail = StateTracker::new(None, now, kept, Some(&hangup), None)
                .read(now, Viewing::Unwatched)
                .detail
                .unwrap();
            assert_eq!(
                (detail.how, detail.stopped_by),
                (Some(HowEnded::Stopped), stopped_by)
            );
        }
        let nova = Sender {
            from: "a2".into(),
            from_name: Some("No\u{1b}[2Jva\r\n".into()),
        };
        agent.said(Submission {
            text: "  first\nline\u{200b}  ".into(),
            sender: nova,
        });
        agent.said(Submission {
            text: " \u{200b} ".into(),
            sender: Sender::person(),
        });
        agent.take(vec![report("state=idle")]);
        agent.restarted(now, ToolsGiven::NotInjected);
        assert_eq!(state(&mut agent, now).0, ManagedAgentState::Starting);
        assert_eq!(
            agent.kept().stopped_by,
            None,
            "a resumed run was not stopped"
        );
        let said = agent.said_line().unwrap();
        assert_eq!(
            (
                said.text.as_str(),
                said.from.as_str(),
                said.from_name.as_deref()
            ),
            ("first line", "a2", Some("No [2Jva")),
            "nothing visible is no saying"
        );
    }

    #[test]
    fn kept_facts_bring_back_the_same_state() {
        let now = Instant::now();
        let mut agent = tracker(None, now);
        agent.take(vec![report("state=blocked:kind=question:msg=V2hpY2g/")]);
        state(&mut agent, now);
        agent.said(Submission {
            text: "go on".into(),
            sender: Sender::person(),
        });
        let kept = agent.kept();
        let file = serde_json::to_vec(&kept).unwrap();
        let mut again = StateTracker::new(
            None,
            now - START_TIMEOUT,
            serde_json::from_slice(&file).unwrap(),
            None,
            None,
        );
        assert_eq!(
            state(&mut again, now),
            (
                ManagedAgentState::WaitingForYou,
                detail(Some(WaitKind::Question), Some("Which?"), None, None)
            )
        );
        assert_eq!(again.kept(), kept);
        agent.take(vec![report("state=done")]);
        state(&mut agent, now);
        let mut again = StateTracker::new(None, now, agent.kept(), None, None);
        assert_eq!(state(&mut again, now).0, ManagedAgentState::JustDone);
        again.seen();
        let mut once_more = StateTracker::new(None, now, again.kept(), None, None);
        assert_eq!(
            state(&mut once_more, now).0,
            ManagedAgentState::Idle,
            "a turn seen before is not just done again"
        );
    }

    #[tokio::test]
    async fn the_newest_facts_are_kept_privately_and_an_unreadable_file_starts_anew() {
        let dir = facade_base::test_support::TestFolder::new("state-kept");
        let file = state_file(&dir);
        assert_eq!(Kept::read(&dir), Kept::default(), "no file keeps nothing");
        let (kept, changes) = watch::channel(Kept::default());
        let keeping = tokio::spawn(keep(file.clone(), changes));
        for text in ["one", "two", "three"] {
            kept.send_replace(Kept {
                said: Some(Said {
                    text: text.into(),
                    from: HUMAN.into(),
                    from_name: None,
                    at: "t".into(),
                }),
                ..Kept::default()
            });
            tokio::task::yield_now().await;
        }
        drop(kept);
        keeping.await.unwrap();
        assert_eq!(
            Kept::read(&dir).said.map(|said| said.text).as_deref(),
            Some("three"),
            "the newest change is written last"
        );
        assert!(facade_base::test_support::is_private(&file).unwrap());
        std::fs::write(&file, "{").unwrap();
        assert_eq!(Kept::read(&dir), Kept::default());
        let (kept, changes) = watch::channel(Kept::new_run(ToolsGiven::Injected));
        let keeping = tokio::spawn(keep(file.clone(), changes));
        drop(kept);
        keeping.await.unwrap();
        assert_eq!(
            Kept::read(&dir).tools,
            ToolsGiven::Injected,
            "the facts a run starts with are kept before anything changes"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
