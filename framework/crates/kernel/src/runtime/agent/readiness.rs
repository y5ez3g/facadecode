//! Plans the input used during a run's start. The actor performs every planned press.

use std::time::Duration;

use facade_base::model::terminal::InputState;
use facade_kernel::interface::Cli;
use facade_kernel::interface::input_box::visible;
use facade_kernel::interface::reading::{self, Frame, Pattern, ToolsPanel, TrustQuestion};
use facade_screen::Screen;
use tokio::time::Instant;

use super::startup::START_TIMEOUT;
use super::{ESCAPE_DELAY, typist::QUIET};
use crate::runtime::runs::ToolsGiven;

const SCREEN_STILL: Duration = Duration::from_secs(1);
const SELECTION_TIMEOUT: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// Keys readiness wants pressed, which the actor hands to the typist.
pub(crate) enum Press {
    /// The tools command, pasted before its startup deadline.
    ToolCommand { text: String, deadline: Instant },
    /// A single key for preparing the tools, with the same deadline.
    ToolKey { key: String, deadline: Instant },
    /// Keys in the trust answer.
    Keys(Vec<String>),
}

/// What one step of a run's start sees.
pub(crate) struct StartView<'a> {
    pub(crate) screen: &'a Screen,
    /// What the screen shows, as every reader of this step sees it.
    pub(crate) frame: &'a Frame,
    /// The input as the rule reads the screen now.
    pub(crate) input: InputState,
    /// The CLI works on a turn.
    pub(crate) works: bool,
    /// The start's bound; None while the CLI asks a question of its own.
    pub(crate) start_bound: Option<Instant>,
    /// When the CLI last drew.
    pub(crate) drawn_at: Option<Instant>,
    /// The typist still types calls.
    pub(crate) typing: bool,
}

/// What one step came to.
pub(crate) struct StartStep {
    /// When to look again; the actor also looks whenever the CLI draws.
    pub(crate) wake: Option<Instant>,
    /// Readying the tools failed: they stay unavailable until their server connects.
    pub(crate) tools_not_started: bool,
    /// Facade Framework answered the CLI's trust question.
    pub(crate) answered: bool,
    /// The CLI closed its trust question after taking Facade's answer.
    pub(crate) trust_confirmed: bool,
}

/// What a run's start does first: readying its CLI's tools and answering its trust question when allowed.
pub(crate) struct Readiness {
    agent_id: String,
    panel: Option<&'static ToolsPanel>,
    question: Option<&'static TrustQuestion>,
    tools: Option<ToolStart>,
    trust: Option<TrustStart>,
}

impl Readiness {
    /// Keeps the CLI's start instructions for this agent; does not press keys.
    pub(crate) fn new(cli: Option<&'static Cli>, agent_id: &str) -> Readiness {
        let startup = cli.map(reading::startup);
        Readiness {
            agent_id: agent_id.into(),
            panel: startup.and_then(|startup| startup.tools.as_ref()),
            question: startup.and_then(|startup| startup.trust.as_ref()),
            tools: None,
            trust: None,
        }
    }

    /// Readies tools where the CLI was given them and its rule says how. Answers the rule's trust question
    /// only if `allow_auto_trust` is true. `started` is when its process started. Returns when to look.
    pub(crate) fn begin(
        &mut self,
        started: Instant,
        tools: ToolsGiven,
        allow_auto_trust: bool,
    ) -> Option<Instant> {
        self.end();
        let deadline = started + START_TIMEOUT;
        if tools == ToolsGiven::Injected {
            self.tools = self.panel.map(|panel| ToolStart {
                panel,
                phase: ToolPhase::Input,
                deadline,
                issued: false,
                before: None,
                echo_at: None,
            });
        }
        if allow_auto_trust {
            self.trust = self.question.map(|question| TrustStart {
                question,
                phase: TrustPhase::Question,
                deadline,
            });
        }
        self.is_under_way().then_some(deadline)
    }

    // START-13. A setup sequence or a banner alone says nothing about trust.
    pub(super) fn stop_trust(&mut self) {
        if self
            .trust
            .as_ref()
            .is_some_and(|t| !matches!(t.phase, TrustPhase::Answer { .. }))
        {
            self.trust = None;
        }
    }

    /// The run ended or a resume began: nothing more is pressed.
    pub(crate) fn end(&mut self) {
        self.tools = None;
        self.trust = None;
    }

    /// Takes the next steps at `now`; each key goes through `press`, which says why it cannot be typed.
    pub(crate) fn step(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
    ) -> StartStep {
        let mut result = StartStep {
            wake: None,
            tools_not_started: false,
            answered: false,
            trust_confirmed: false,
        };
        if let Some(mut tools) = self.tools.take() {
            tools.advance(now, view, press, &mut result, &self.agent_id);
            if !matches!(tools.phase, ToolPhase::Done) {
                result.wake = tools.wake(view);
            }
            if !matches!(tools.phase, ToolPhase::Done) || tools.remains(view) {
                self.tools = Some(tools);
            }
        }
        if let Some(mut trust) = self.trust.take() {
            let answering = matches!(trust.phase, TrustPhase::Answer { .. });
            result.trust_confirmed = trust.advance(now, view, press, &self.agent_id);
            result.answered = !answering && matches!(trust.phase, TrustPhase::Answer { .. });
            if !matches!(trust.phase, TrustPhase::Done) {
                let next = trust.wake(now, view);
                result.wake = Some(result.wake.map_or(next, |wake| wake.min(next)));
                self.trust = Some(trust);
            }
        }
        result
    }

    /// Validates the pending stroke against the actor's current complete frame.
    pub(super) fn tool_write_matches(
        &self,
        frame: &Frame,
        input: InputState,
        composer_allowed: bool,
    ) -> bool {
        let Some(tools) = &self.tools else {
            return false;
        };
        match tools.phase {
            ToolPhase::Text => {
                composer_allowed && input == InputState::Usable && tools.can_type(frame)
            }
            ToolPhase::Panel => {
                composer_allowed && input == InputState::Usable && tools.echoed(frame)
            }
            ToolPhase::Drain => tools.ready_panel(frame),
            _ => false,
        }
    }

    /// Whether the visible panel is one the start has opened and is still observing.
    pub(super) fn in_tool_panel(&self, frame: &Frame) -> bool {
        self.tools.as_ref().is_some_and(|tools| {
            (matches!(tools.phase, ToolPhase::Drain)
                || (matches!(tools.phase, ToolPhase::Panel) && tools.issued))
                && shows(frame, &tools.panel.opened)
        })
    }

    /// Gives a new question to the person, retaining the ordering of a close already issued.
    pub(super) fn interrupt_tools_for_question(&mut self) -> bool {
        let Some(tools) = &mut self.tools else {
            return false;
        };
        if matches!(
            tools.phase,
            ToolPhase::Input | ToolPhase::Pause | ToolPhase::Done
        ) || (matches!(tools.phase, ToolPhase::Drain) && tools.issued)
        {
            return false;
        }
        let mut reason = String::from("its CLI began waiting for a person during tool preparation");
        if tools.before.is_some()
            && (matches!(tools.phase, ToolPhase::Text)
                || (matches!(tools.phase, ToolPhase::Panel) && !tools.issued))
        {
            reason.push_str(&format!(
                ", and some or all of {} may remain in its input",
                tools.panel.text
            ));
        }
        facade_base::log::write(
            "daemon",
            "warn",
            &format!(
                "#{}: {reason}. Its first turn may run without Facade's tools",
                self.agent_id
            ),
        );
        tools.phase = ToolPhase::Done;
        true
    }

    /// The system took the current startup stroke. It must drain in terminal order.
    pub(super) fn tool_write_issued(&mut self, frame: &Frame) {
        if let Some(tools) = &mut self.tools {
            tools.issued = true;
            if matches!(tools.phase, ToolPhase::Text) {
                tools.before = Some(command_row(frame, false));
            }
        }
    }

    /// Starts the panel close interval when the terminal has written the whole close key.
    pub(super) fn tool_write_arrived(&mut self, written_at: Instant) {
        if let Some(tools) = &mut self.tools
            && tools.issued
            && matches!(tools.phase, ToolPhase::Drain)
        {
            tools.wait(ToolPhase::Pause, written_at + ESCAPE_DELAY);
        }
    }

    /// Whether keys and calls wait now, `input` being the input as read now.
    pub(crate) fn holds_input(&self, input: InputState) -> bool {
        self.tools.as_ref().is_some_and(|tools| {
            !matches!(tools.phase, ToolPhase::Done)
                && (!matches!(tools.phase, ToolPhase::Input) || input != InputState::Interaction)
        })
    }

    /// Whether the tool startup is still watching for the composer, before typing anything.
    pub(super) fn waiting_for_input(&self) -> bool {
        self.tools
            .as_ref()
            .is_some_and(|tools| matches!(tools.phase, ToolPhase::Input))
    }

    /// Lets the person type when the probe is only watching. A confirmed native question
    /// already allows keys and can still be followed by the tool probe.
    pub(super) fn yield_to_input(&mut self, input: InputState) -> bool {
        if self.waiting_for_input() && input != InputState::Interaction {
            self.tools = None;
            return true;
        }
        false
    }

    pub(crate) fn readies_tools(&self) -> bool {
        self.tools
            .as_ref()
            .is_some_and(|tools| !matches!(tools.phase, ToolPhase::Done))
    }

    /// A timeout releases human input but cannot authorize appending a message.
    pub(super) fn holds_delivery(&self) -> bool {
        self.tools.is_some()
    }

    /// Whether anything is under way: the actor steps it each time the CLI draws.
    pub(crate) fn is_under_way(&self) -> bool {
        self.holds_delivery() || self.trust.is_some()
    }
}

/// Opens the CLI's MCP panel during startup to check that Facade Framework's server is ready before
/// the first turn (START-47).
///
/// The command must produce a fresh `typed` match on the cursor row for `QUIET` before Enter. A
/// completion or an old command elsewhere is insufficient. The echo and panel share the startup
/// deadline. Send the close key only when the same complete frame matches both `opened` and
/// `ready`.
///
/// The pause starts when the terminal finishes writing the close key. Even after a timeout, if the
/// daemon has tried to type the command, hold messages while the frame is incomplete, a dialog or
/// the panel is visible, or the cursor row still contains the command.
struct ToolStart {
    panel: &'static ToolsPanel,
    phase: ToolPhase,
    deadline: Instant,
    /// Whether the system has already taken the most recent stroke.
    issued: bool,
    /// The row at the instant the startup command went to the terminal.
    before: Option<String>,
    echo_at: Option<Instant>,
}

enum ToolPhase {
    Input,
    Text,
    Panel,
    Drain,
    Pause,
    Done,
}

impl ToolStart {
    fn wait(&mut self, phase: ToolPhase, deadline: Instant) {
        self.phase = phase;
        self.deadline = deadline;
        self.issued = false;
    }

    fn wake(&self, view: &StartView<'_>) -> Option<Instant> {
        match self.phase {
            ToolPhase::Input
                if view.start_bound.is_none() || view.input == InputState::Interaction =>
            {
                None
            }
            ToolPhase::Text => Some(
                self.echo_at
                    .map_or(self.deadline, |at| self.deadline.min(at + QUIET)),
            ),
            ToolPhase::Drain if self.issued => None,
            _ => Some(self.deadline),
        }
    }

    fn advance(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
        result: &mut StartStep,
        agent_id: &str,
    ) {
        let outcome = match self.phase {
            ToolPhase::Input => self.input(now, view, press),
            ToolPhase::Text => self.text(now, view, press),
            ToolPhase::Panel => self.panel(now, view, press),
            ToolPhase::Drain if !self.issued && now >= self.deadline => {
                self.phase = ToolPhase::Done;
                Some(Err(
                    "its startup deadline passed before it could close the panel".into(),
                ))
            }
            ToolPhase::Drain if self.issued && !view.typing => {
                self.phase = ToolPhase::Done;
                Some(Err(
                    "its tool panel close key failed to reach the terminal".into()
                ))
            }
            ToolPhase::Drain => None,
            ToolPhase::Pause => {
                if now >= self.deadline {
                    self.phase = ToolPhase::Done;
                }
                None
            }
            ToolPhase::Done => None,
        };
        if let Some(outcome) = outcome {
            let (level, message) = match outcome {
                Ok(done) => ("info", format!("#{agent_id}: before its first turn {done}")),
                Err(why) => {
                    result.tools_not_started = true;
                    (
                        "warn",
                        format!(
                            "#{agent_id}: {why}. Its first turn may run without Facade's tools"
                        ),
                    )
                }
            };
            facade_base::log::write("daemon", level, &message);
        }
    }

    fn input(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        let input = if !view.screen.output_frame_complete() {
            InputState::Unknown
        } else if view.input == InputState::Usable && !self.can_type(view.frame) {
            InputState::Draft
        } else {
            view.input
        };
        let deadline = view.start_bound?;
        if input == InputState::Interaction {
            return None;
        }
        if input == InputState::Unknown && now < deadline {
            self.deadline = deadline;
            return None;
        }
        // A draft read while the CLI still draws may be half of a redraw: judged once the screen is
        // still, or once the start's time is up.
        if input == InputState::Draft && now < still_at(now, view) && now < deadline {
            self.deadline = bounded(view, still_at(now, view));
            return None;
        }
        let failure = match input {
            InputState::Unknown => {
                "its input showed nothing it could read before its startup deadline".into()
            }
            InputState::Usable if view.works => {
                "it was working when its input first showed empty".into()
            }
            InputState::Usable if now >= deadline => {
                "its input first showed empty at the startup deadline".into()
            }
            InputState::Usable => match press(Press::ToolCommand {
                text: self.panel.text.clone(),
                deadline,
            }) {
                Ok(()) => {
                    self.wait(ToolPhase::Text, deadline);
                    return None;
                }
                Err(why) => why,
            },
            input => format!("its input first read {}", input.as_str()),
        };
        self.phase = ToolPhase::Done;
        Some(Err(failure))
    }

    fn text(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        if now < self.deadline {
            if !view.typing
                && view.screen.output_frame_complete()
                && view.input == InputState::Usable
                && self.echoed(view.frame)
            {
                if now < *self.echo_at.get_or_insert(now) + QUIET {
                    return None;
                }
                if let Err(why) = press(Press::ToolKey {
                    key: "Enter".into(),
                    deadline: self.deadline,
                }) {
                    self.phase = ToolPhase::Done;
                    return Some(Err(why));
                }
                self.wait(ToolPhase::Panel, self.deadline);
            } else {
                self.echo_at = None;
            }
            return None;
        }
        Some(Err(self.unsubmitted_command()))
    }

    // START-47. The command has its own insertion site. An identical item in
    // a completion list can neither authorize Enter nor hide the real echo.
    fn can_type(&self, frame: &Frame) -> bool {
        let mut prefix = command_row(frame, true);
        prefix.push_str(&self.panel.text);
        self.panel.typed.is_match(&prefix)
    }

    fn echoed(&self, frame: &Frame) -> bool {
        let row = command_row(frame, false);
        self.panel.typed.is_match(row.trim_end())
            && self
                .before
                .as_ref()
                .is_some_and(|before| typed_over(before, &row, &self.panel.text))
    }

    fn remains(&self, view: &StartView<'_>) -> bool {
        self.before.is_some()
            && (!view.screen.output_frame_complete()
                || view.input == InputState::Interaction
                || shows(view.frame, &self.panel.opened)
                || command_row(view.frame, false).contains(&self.panel.text))
    }

    fn ready_panel(&self, frame: &Frame) -> bool {
        shows(frame, &self.panel.opened) && shows(frame, &self.panel.ready)
    }

    fn unsubmitted_command(&mut self) -> String {
        self.phase = ToolPhase::Done;
        let text = &self.panel.text;
        let mut reason = format!("the startup deadline passed before {text} was submitted");
        if self.before.is_some() {
            reason.push_str(&format!(
                ", and some or all of {text} may remain in its input"
            ));
        }
        reason
    }

    fn panel(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
    ) -> Option<Result<String, String>> {
        if now >= self.deadline {
            if !self.issued {
                return Some(Err(self.unsubmitted_command()));
            }
            self.phase = ToolPhase::Done;
            return Some(Err(
                "its panel did not show its tools ready by the startup deadline".into(),
            ));
        }
        if view.typing || !view.screen.output_frame_complete() || !self.ready_panel(view.frame) {
            return None;
        }
        Some(Ok(
            match press(Press::ToolKey {
                key: self.panel.close.clone(),
                deadline: self.deadline,
            }) {
                Ok(()) => {
                    self.wait(ToolPhase::Drain, self.deadline);
                    "its tools showed ready".into()
                }
                Err(why) => {
                    self.phase = ToolPhase::Done;
                    format!("its tools showed ready, and its panel could not be closed: {why}")
                }
            },
        ))
    }
}

/// START-47. Whether the cursor's row shows `text` newly typed over the row `before` that it showed
/// before: blanks apart, the row changed, and what stands before the last copy of `text` begins
/// `before`, whose rest holds no `text` and is what follows that copy, unless nothing does.
fn typed_over(before: &str, row: &str, text: &str) -> bool {
    let [old, now, text] = [before, row, text].map(|s| visible(s).collect::<String>());
    if old == now {
        return false;
    }
    let Some((left, right)) = now.rsplit_once(&text) else {
        return false;
    };
    let Some(rest) = old.strip_prefix(left) else {
        return false;
    };
    !rest.contains(&text) && (right.is_empty() || rest == right)
}

fn command_row(frame: &Frame, prefix: bool) -> String {
    let (col, row) = frame.cursor;
    frame
        .rows
        .get(row)
        .into_iter()
        .flatten()
        .take(if prefix { col } else { usize::MAX })
        .map(|cell| cell.text())
        .collect()
}

struct TrustStart {
    question: &'static TrustQuestion,
    phase: TrustPhase,
    deadline: Instant,
}

enum TrustPhase {
    Question,
    Selection,
    Answer { absent_since: Option<Instant> },
    Done,
}

impl TrustStart {
    fn wake(&self, now: Instant, view: &StartView<'_>) -> Instant {
        match self.phase {
            TrustPhase::Answer {
                absent_since: Some(since),
            } => since + SCREEN_STILL,
            TrustPhase::Question | TrustPhase::Selection if now < still_at(now, view) => {
                self.deadline.min(still_at(now, view))
            }
            _ => self.deadline,
        }
    }

    fn advance(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
        agent_id: &str,
    ) -> bool {
        if !view.screen.output_frame_complete() || view.screen.awaiting_sync_end() {
            if now >= self.deadline {
                self.phase = TrustPhase::Done;
            }
            return false;
        }
        let shown = shows(view.frame, &self.question.shown);
        if let TrustPhase::Answer {
            ref mut absent_since,
        } = self.phase
        {
            if shown {
                *absent_since = None;
                if now >= self.deadline {
                    self.leave(agent_id, "it stayed on the screen after its answer");
                }
            } else {
                let since = *absent_since.get_or_insert(now);
                if now >= since + SCREEN_STILL {
                    self.phase = TrustPhase::Done;
                    facade_base::log::write(
                        "daemon",
                        "info",
                        &format!(
                            "#{agent_id}: its CLI's question about trusting the launch's folder was answered, as YOLO is on"
                        ),
                    );
                    return true;
                }
            }
            return false;
        }
        let asked = shown && shows(view.frame, &self.question.answer);
        let selected = asked && shows(view.frame, &self.question.selected);
        if selected && now >= still_at(now, view) {
            match press(Press::Keys(vec![self.question.confirm.clone()])) {
                Ok(()) => {
                    self.phase = TrustPhase::Answer { absent_since: None };
                    self.deadline = now + ANSWER_TIMEOUT;
                }
                Err(why) => self.fail(agent_id, &why),
            }
            return false;
        }
        match self.phase {
            TrustPhase::Question => {
                if asked && now >= still_at(now, view) {
                    match press(Press::Keys(self.question.keys.clone())) {
                        Ok(()) => {
                            self.phase = TrustPhase::Selection;
                            self.deadline = now + SELECTION_TIMEOUT;
                        }
                        Err(why) => self.fail(agent_id, &why),
                    }
                } else if now >= self.deadline {
                    if asked {
                        self.leave(agent_id, "the screen did not stay still while it showed");
                    } else {
                        self.phase = TrustPhase::Done;
                    }
                }
            }
            TrustPhase::Selection if now >= self.deadline => self.leave(agent_id,
                "the selection did not show on the answer that trusts it while the screen was still"),
            _ => {}
        }
        false
    }

    fn leave(&mut self, agent_id: &str, why: &str) {
        self.fail(agent_id, &format!("{why}, so it was left to the person"));
    }

    fn fail(&mut self, agent_id: &str, why: &str) {
        self.phase = TrustPhase::Done;
        facade_base::log::write(
            "daemon",
            "warn",
            &format!(
                "#{agent_id}: its CLI's question about trusting the launch's folder was not answered: {why}"
            ),
        );
    }
}

fn still_at(now: Instant, view: &StartView<'_>) -> Instant {
    view.drawn_at.map_or(now, |drawn| drawn + SCREEN_STILL)
}

fn bounded(view: &StartView<'_>, deadline: Instant) -> Instant {
    view.start_bound
        .map_or(deadline, |bound| deadline.min(bound))
}

fn shows(frame: &Frame, pattern: &Pattern) -> bool {
    (frame.lines().iter()).any(|line| pattern.is_match(line.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_13_a_split_read_cannot_end_the_trust_watch() {
        let sample: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../drivers/tests/cases/copilot/dialogs/copilot-1.0.125-trust-129x16.json"
        ))
        .unwrap();
        let bytes = sample["output"].as_str().unwrap().as_bytes();
        let cli = crate::runtime::catalog::cli_if_valid(Some("copilot"));
        for cut in 0..=bytes.len() {
            let mut screen = Screen::new(129, 16, 0);
            let now = Instant::now();
            let mut readiness = Readiness::new(cli, "a1");
            readiness.begin(now, ToolsGiven::Injected, true);
            let mut keys = Vec::new();
            for (chunk, delay) in [
                (&bytes[..cut], Duration::ZERO),
                (&bytes[cut..], Duration::ZERO),
                (&[][..], SCREEN_STILL),
            ] {
                if chunk.is_empty() && delay.is_zero() {
                    continue;
                }
                screen.feed(chunk);
                let input = super::super::reading::InputReading::at(
                    cli,
                    false,
                    None,
                    &screen.view().into(),
                    &Default::default(),
                );
                let view = StartView {
                    screen: &screen,
                    frame: &screen.view().into(),
                    input: input.info.state,
                    works: false,
                    start_bound: None,
                    drawn_at: Some(now),
                    typing: false,
                };
                readiness.step(now + delay, &view, &mut |press| {
                    let Press::Keys(answer) = press else { panic!() };
                    keys.extend(answer);
                    Ok(())
                });
            }
            assert_eq!(keys, ["Enter"], "split at byte {cut}");
        }
    }

    #[test]
    fn copilot_startup_confirms_only_the_selected_one_time_trust() {
        let cli = crate::runtime::catalog::cli_if_valid(Some("copilot"));
        for (allowed, selected, expected) in [(true, 1, 1), (true, 2, 0), (false, 1, 0)] {
            let mut screen = Screen::new(120, 30, 0);
            let first = if selected == 1 { '❯' } else { ' ' };
            let second = if selected == 2 { '❯' } else { ' ' };
            screen.feed(
                format!(
                    "│ Do you trust the files in this folder? │\r\n\
                     │ {first} 1. Yes │\r\n\
                     │ {second} 2. Yes, and remember this folder for future sessions │\r\n\
                     │   3. No (Esc) │"
                )
                .as_bytes(),
            );
            let now = Instant::now();
            let mut readiness = Readiness::new(cli, "a1");
            readiness.begin(now, ToolsGiven::Injected, allowed);
            let view = StartView {
                screen: &screen,
                frame: &screen.view().into(),
                input: InputState::Interaction,
                works: false,
                start_bound: None,
                drawn_at: Some(now),
                typing: false,
            };
            let mut keys = Vec::new();
            for elapsed in [Duration::ZERO, SCREEN_STILL, SCREEN_STILL * 2] {
                let step = readiness.step(now + elapsed, &view, &mut |press| {
                    let Press::Keys(chosen) = press else {
                        panic!("Copilot's trust question asks for a key");
                    };
                    keys.extend(chosen);
                    Ok(())
                });
                assert!(!step.trust_confirmed);
            }
            assert_eq!(keys, vec!["Enter"; expected]);
            let settled = Screen::new(120, 30, 0);
            let view = StartView {
                screen: &settled,
                frame: &settled.view().into(),
                input: InputState::Usable,
                ..view
            };
            let mut no_more_keys = |_| panic!("Copilot's prompt has already closed");
            assert!(
                !readiness
                    .step(now + SCREEN_STILL * 3, &view, &mut no_more_keys)
                    .trust_confirmed
            );
            let step = readiness.step(now + SCREEN_STILL * 4, &view, &mut no_more_keys);
            assert_eq!(step.trust_confirmed, expected == 1);
            assert!(
                !readiness
                    .step(now + SCREEN_STILL * 5, &view, &mut no_more_keys)
                    .trust_confirmed
            );
        }
    }

    #[test]
    fn a_composer_after_a_question_uses_the_resumed_startup_bound() {
        let started = Instant::now();
        let cli = crate::runtime::catalog::cli_if_valid(Some("agy"));
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(b"> ");
        for delay in [Duration::from_secs(1), START_TIMEOUT * 2] {
            let answered = started + delay;
            let mut readiness = Readiness::new(cli, "a1");
            readiness.begin(started, ToolsGiven::Injected, false);
            let mut view = StartView {
                screen: &screen,
                frame: &screen.view().into(),
                input: InputState::Usable,
                works: false,
                start_bound: None,
                drawn_at: Some(answered),
                typing: false,
            };
            let paused = readiness.step(answered, &view, &mut |_| {
                panic!("the composer can redraw before the actor settles the question")
            });
            assert!(!paused.tools_not_started);
            assert_eq!(paused.wake, None);

            let resumed = answered + START_TIMEOUT;
            view.start_bound = Some(resumed);
            let mut strokes = 0;
            let step = readiness.step(answered, &view, &mut |press| {
                let Press::ToolCommand { text, deadline } = press else {
                    panic!("the tool command is the first startup stroke");
                };
                assert_eq!(text, "/mcp");
                assert_eq!(deadline, resumed);
                strokes += 1;
                Ok(())
            });
            assert!(!step.tools_not_started);
            assert_eq!(strokes, 1);
        }
    }

    /// START-47. A command shows on the cursor's row typed over what the row showed before: in
    /// place of a hint, after a partial copy, or inside earlier text, but not where the row did
    /// not change, does not show it, or already held it.
    #[test]
    fn start_47_a_command_counts_only_typed_over_the_row_it_changed() {
        for (before, row, typed) in [
            ("> ", "> /mcp", true),
            ("> type a command", "> /mcp", true),
            ("> /mc", "> /mcp", true),
            ("> ab", "> a/mcpb", true),
            ("> /mcp", "> /mcp", false),
            ("> ", "> /mc", false),
            ("> ab", "> x/mcp", false),
            ("> /mcpx", "> /mcp", false),
        ] {
            assert_eq!(typed_over(before, row, "/mcp"), typed, "{before:?} {row:?}");
        }
    }

    #[test]
    fn start_47_only_a_new_stable_command_echo_authorizes_enter() {
        let cli = crate::runtime::catalog::cli_if_valid(Some("agy"));
        let mut readiness = Readiness::new(cli, "a1");
        let mut screen = Screen::new(80, 24, 0);
        let start = Instant::now();
        readiness.begin(start, ToolsGiven::Injected, false);
        let mut draw = |ms, frame: &str| {
            let now = start + Duration::from_millis(ms);
            screen.feed(format!("\x1b[2J\x1b[H{frame}").as_bytes());
            let mut stroke = None;
            let view = StartView {
                screen: &screen,
                frame: &screen.view().into(),
                input: InputState::Usable,
                works: false,
                start_bound: Some(start + START_TIMEOUT),
                drawn_at: Some(now),
                typing: false,
            };
            readiness.step(now, &view, &mut |press| {
                assert!(stroke.is_none());
                stroke = Some(match press {
                    Press::ToolCommand { text, .. } => text,
                    Press::ToolKey { key, .. } => key,
                    _ => panic!("unexpected startup stroke"),
                });
                Ok(())
            });
            if stroke.is_some() {
                readiness.tool_write_issued(&screen.view().into());
                readiness.tool_write_arrived(now);
            }
            stroke
        };
        let list = "> \r\n> /mcp\x1b[1;3H";
        let both = "> /mcp\r\n> /mcp\x1b[1;7H";
        assert_eq!(draw(0, "> ").as_deref(), Some("/mcp"));
        assert_eq!(draw(1, list), None);
        assert_eq!(draw(350, list), None);
        assert_eq!(draw(400, both), None);
        assert_eq!(draw(550, list), None);
        assert_eq!(draw(600, both), None);
        assert_eq!(draw(799, both), None);
        // An unrelated line can appear above the unchanged command.
        let shifted = format!("output\r\n{}", both.replace("[1;7H", "[2;7H"));
        assert_eq!(draw(800, &shifted).as_deref(), Some("Enter"));
    }

    #[test]
    fn a_late_tool_panel_keeps_the_persons_keys_until_it_is_ready_or_the_start_ends() {
        let cli = crate::runtime::catalog::cli_if_valid(Some("agy"));
        for (echoes, finishes) in [(true, true), (true, false), (false, false)] {
            let mut readiness = Readiness::new(cli, "a1");
            let mut screen = Screen::new(80, 24, 0);
            let mut presses = Vec::new();
            let started = Instant::now();
            readiness.begin(started, ToolsGiven::Injected, false);
            let mut step = |elapsed, input, frame: &str| {
                screen.feed(format!("\x1b[2J\x1b[H{frame}").as_bytes());
                let now = started + Duration::from_secs(elapsed);
                let view = StartView {
                    screen: &screen,
                    frame: &screen.view().into(),
                    input,
                    works: false,
                    start_bound: (input != InputState::Interaction)
                        .then_some(started + START_TIMEOUT),
                    drawn_at: Some(now),
                    typing: false,
                };
                let before = presses.len();
                let result = readiness.step(now, &view, &mut |press| {
                    match press {
                        Press::ToolCommand { text, deadline } => {
                            assert_eq!(deadline, started + START_TIMEOUT);
                            presses.push(text);
                        }
                        Press::ToolKey { key, deadline } => {
                            assert_eq!(deadline, started + START_TIMEOUT);
                            presses.push(key);
                        }
                        Press::Keys(keys) => presses.extend(keys),
                    }
                    Ok(())
                });
                if presses.len() != before {
                    readiness.tool_write_issued(&screen.view().into());
                    readiness.tool_write_arrived(now);
                }
                (result, readiness.holds_input(input))
            };

            step(1, InputState::Usable, "> ");
            let (echo, holds) = step(4, InputState::Usable, "> ");
            assert!(
                !echo.tools_not_started,
                "the command can still echo by the bound"
            );
            assert!(holds);
            if !echoes {
                let (expired, holds) = step(START_TIMEOUT.as_secs(), InputState::Usable, "> ");
                assert!(expired.tools_not_started);
                assert!(!holds, "a missing command releases the person at the bound");
                assert_eq!(presses, ["/mcp"]);
                continue;
            }
            step(5, InputState::Usable, "> /mcp");
            step(6, InputState::Usable, "> /mcp");
            step(
                6,
                InputState::Interaction,
                "MCP Servers\r\n  ⋯ facade_facade",
            );
            let (waiting, holds) = step(
                16,
                InputState::Interaction,
                "MCP Servers\r\n  ⋯ facade_facade",
            );
            assert!(
                !waiting.tools_not_started,
                "the panel is still starting its tools"
            );
            assert!(holds, "the person's first turn still waits");
            assert_eq!(waiting.wake, Some(started + START_TIMEOUT));
            let (elapsed, row) = if finishes {
                (18, "  ✓ facade_facade")
            } else {
                (START_TIMEOUT.as_secs(), "  ⋯ facade_facade")
            };
            let (settled, _) = step(
                elapsed,
                InputState::Interaction,
                &format!("MCP Servers\r\n{row}"),
            );
            assert_eq!(settled.tools_not_started, !finishes);
            if !finishes {
                assert_eq!(
                    presses,
                    ["/mcp", "Enter"],
                    "leave an unready panel to the person"
                );
                continue;
            }
            step(elapsed, InputState::Usable, "> ");
            let (_, holds) = step(elapsed + 1, InputState::Usable, "> ");
            assert!(!holds, "the held keys can follow the panel's close");
            assert_eq!(presses, ["/mcp", "Enter", "Escape"]);
        }
    }
}
