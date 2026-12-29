//! Schedules tool setup keystrokes and plans startup answers when allowed
//! (START-47, SEC-4).

use std::time::Duration;

use facade_base::model::terminal::InputState;
use facade_kernel::interface::Cli;
use facade_kernel::interface::reading::{self, Frame, Pattern, StartupQuestion};
use facade_kernel::interface::tools::{ToolPress, ToolStartup, ToolStatus, ToolStep, ToolView};
use facade_screen::Screen;
use tokio::time::Instant;

use super::startup::START_TIMEOUT;
use super::{ESCAPE_DELAY, typist::QUIET};
use crate::runtime::runs::ToolsGiven;

const SCREEN_STILL: Duration = Duration::from_secs(1);
const SELECTION_TIMEOUT: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// Keys readiness wants pressed, which the actor hands to the typist.
pub(super) enum Press {
    /// The tool setup command or a single key, with its startup deadline.
    Tool(ToolPress),
    /// Keys that answer the startup question.
    Keys(Vec<String>),
}

/// What one step of a run's start sees.
pub(super) struct StartView<'a> {
    pub(super) screen: &'a Screen,
    /// What the screen shows, as every reader of this step sees it.
    pub(super) frame: &'a Frame,
    /// The input as the rule reads the screen now.
    pub(super) input: InputState,
    /// The CLI works on a turn.
    pub(super) works: bool,
    /// The start's bound; None while the CLI asks a question of its own.
    pub(super) start_bound: Option<Instant>,
    /// When the CLI last drew.
    pub(super) drawn_at: Option<Instant>,
    /// The typist still types calls.
    pub(super) typing: bool,
}

/// What one step came to.
pub(super) struct StartStep {
    /// When to look again; the actor also looks whenever the CLI draws.
    pub(super) wake: Option<Instant>,
    /// Readying the tools failed: they stay unavailable until their server connects.
    pub(super) tools_not_started: bool,
    /// Facade Framework answered the CLI's startup question.
    pub(super) answered: bool,
}

/// START-47. The actor checks the target of the queued request independently of
/// the driver's check of the screen.
enum ToolTarget {
    Composer,
    CloseDialog,
}

/// What a run's start does first: readying its CLI's tools and answering its startup question when
/// allowed.
pub(super) struct Readiness {
    agent_id: String,
    cli: Option<&'static Cli>,
    question: Option<&'static StartupQuestion>,
    tools: Option<Box<dyn ToolStartup>>,
    pending: Option<ToolTarget>,
    answer: Option<AnswerStart>,
}

impl Readiness {
    /// Keeps the CLI's start instructions for this agent; does not press keys.
    pub(super) fn new(cli: Option<&'static Cli>, agent_id: &str) -> Readiness {
        let startup = cli.map(reading::startup);
        Readiness {
            agent_id: agent_id.into(),
            cli,
            question: startup.and_then(|startup| startup.question.as_ref()),
            tools: None,
            pending: None,
            answer: None,
        }
    }

    /// Readies tools where the CLI was given them and its rule says how. Answers the rule's startup
    /// question only if `allow_auto_answer` is true. `started` is when its process started. Returns
    /// when to look.
    pub(super) fn begin(
        &mut self,
        started: Instant,
        tools: ToolsGiven,
        allow_auto_answer: bool,
    ) -> Option<Instant> {
        self.end();
        let deadline = started + START_TIMEOUT;
        if tools == ToolsGiven::Injected {
            self.tools = self
                .cli
                .and_then(|cli| cli.start_tools(deadline.into_std()));
        }
        if allow_auto_answer {
            self.answer = self.question.map(|question| AnswerStart {
                question,
                phase: AnswerPhase::Question,
                deadline,
            });
        }
        self.is_under_way().then_some(deadline)
    }

    // SEC-4. A setup sequence or a banner alone does not show whether a question will come.
    pub(super) fn stop_answering(&mut self) {
        if self
            .answer
            .as_ref()
            .is_some_and(|answer| !matches!(answer.phase, AnswerPhase::Answer { .. }))
        {
            self.answer = None;
        }
    }

    /// The run ended or a resume began: nothing more is pressed.
    pub(super) fn end(&mut self) {
        self.tools = None;
        self.pending = None;
        self.answer = None;
    }

    /// Takes the next steps at `now`; each key goes through `press`, which says why it cannot be typed.
    pub(super) fn step(
        &mut self,
        now: Instant,
        view: &StartView<'_>,
        press: &mut dyn FnMut(Press) -> Result<(), String>,
    ) -> StartStep {
        let mut result = StartStep {
            wake: None,
            tools_not_started: false,
            answered: false,
        };
        if let Some(tools) = &mut self.tools {
            let facts = ToolView {
                frame: view.frame,
                complete: view.screen.output_frame_complete(),
                input: view.input,
                works: view.works,
                start_bound: view.start_bound.map(Instant::into_std),
                still_at: still_at(now, view).into_std(),
                quiet: QUIET,
                typing: view.typing,
            };
            let step: ToolStep = tools.step(now.into_std(), &facts, &mut |request| {
                if self.pending.is_some() {
                    return Err(std::io::ErrorKind::WouldBlock.to_string());
                }
                let close = self
                    .cli
                    .and_then(|cli| reading::startup(cli).tools.as_ref());
                let target = match (&request, close) {
                    (ToolPress::Key { key, .. }, Some(panel)) if key == &panel.close => {
                        ToolTarget::CloseDialog
                    }
                    _ => ToolTarget::Composer,
                };
                press(Press::Tool(request))?;
                self.pending = Some(target);
                Ok(())
            });
            result.wake = step.wake.map(Instant::from_std);
            if !step.keep || tools.status() == ToolStatus::Done {
                self.pending = None;
            }
            if let Some(outcome) = step.outcome {
                result.tools_not_started = outcome.is_err();
                self.log_tools(outcome);
            }
            if !step.keep {
                self.tools = None;
            }
        }
        if let Some(mut answer) = self.answer.take() {
            let answering = matches!(answer.phase, AnswerPhase::Answer { .. });
            answer.advance(now, view, press, &self.agent_id);
            result.answered = !answering && matches!(answer.phase, AnswerPhase::Answer { .. });
            if !matches!(answer.phase, AnswerPhase::Done) {
                let next = answer.wake(now, view);
                result.wake = Some(result.wake.map_or(next, |wake| wake.min(next)));
                self.answer = Some(answer);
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
        let allowed = match self.pending {
            Some(ToolTarget::Composer) => composer_allowed && input == InputState::Usable,
            Some(ToolTarget::CloseDialog) => tools.owns_dialog(frame),
            None => false,
        };
        allowed && tools.can_write(frame)
    }

    /// Whether the driver recognizes a dialog it opened.
    pub(super) fn in_tool_panel(&self, frame: &Frame) -> bool {
        self.tools
            .as_ref()
            .is_some_and(|tools| tools.owns_dialog(frame))
    }

    /// Withdraw unissued requests when a question needs the person's attention.
    pub(super) fn interrupt_tools_for_question(&mut self) -> bool {
        let Some(tools) = &mut self.tools else {
            return false;
        };
        if self.pending.take().is_none() && tools.status() != ToolStatus::Active {
            return false;
        }
        if let Some(reason) = tools.interrupt() {
            self.log_tools(Err(reason));
        }
        true
    }

    fn log_tools(&self, outcome: Result<String, String>) {
        let agent_id = &self.agent_id;
        let (level, message) = match outcome {
            Ok(done) => ("info", format!("#{agent_id}: before its first turn {done}")),
            Err(why) => (
                "warn",
                format!("#{agent_id}: {why}. Its first turn may run without Facade's tools"),
            ),
        };
        facade_base::log::write("daemon", level, &message);
    }

    /// The system took the current startup stroke. It must drain in terminal order.
    pub(super) fn tool_write_issued(&mut self, frame: &Frame) {
        self.pending = None;
        if let Some(tools) = &mut self.tools {
            tools.issued(frame);
        }
    }

    /// Report when the terminal wrote the whole stroke.
    pub(super) fn tool_write_arrived(&mut self, written_at: Instant) {
        if let Some(tools) = &mut self.tools {
            tools.written(written_at.into_std(), ESCAPE_DELAY);
        }
    }

    /// Whether keys and calls wait now, `input` being the input as read now.
    pub(super) fn holds_input(&self, input: InputState) -> bool {
        self.readies_tools() && (!self.waiting_for_input() || input != InputState::Interaction)
    }

    /// Whether the plan is still watching before it takes the input.
    pub(super) fn waiting_for_input(&self) -> bool {
        self.tools
            .as_ref()
            .is_some_and(|tools| tools.status() == ToolStatus::Watching)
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

    pub(super) fn readies_tools(&self) -> bool {
        self.tools
            .as_ref()
            .is_some_and(|tools| tools.status() != ToolStatus::Done)
    }

    /// A timeout releases human input but cannot authorize appending a message.
    pub(super) fn holds_delivery(&self) -> bool {
        self.tools.is_some()
    }

    /// Whether anything is under way: the actor steps it each time the CLI draws.
    pub(super) fn is_under_way(&self) -> bool {
        self.holds_delivery() || self.answer.is_some()
    }
}

struct AnswerStart {
    question: &'static StartupQuestion,
    phase: AnswerPhase,
    deadline: Instant,
}

enum AnswerPhase {
    Question,
    Selection,
    Answer { absent_since: Option<Instant> },
    Done,
}

impl AnswerStart {
    fn wake(&self, now: Instant, view: &StartView<'_>) -> Instant {
        match self.phase {
            AnswerPhase::Answer {
                absent_since: Some(since),
            } => since + SCREEN_STILL,
            AnswerPhase::Question | AnswerPhase::Selection if now < still_at(now, view) => {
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
    ) {
        if !view.screen.output_frame_complete() || view.screen.awaiting_sync_end() {
            if now >= self.deadline {
                self.phase = AnswerPhase::Done;
            }
            return;
        }
        let shown = shows(view.frame, &self.question.shown);
        if let AnswerPhase::Answer {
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
                    self.phase = AnswerPhase::Done;
                    Self::log(agent_id, "info", "answered because YOLO is on");
                }
            }
            return;
        }
        let asked = shown && shows(view.frame, &self.question.answer);
        let selected = asked && shows(view.frame, &self.question.selected);
        if selected && now >= still_at(now, view) {
            match press(Press::Keys(vec![self.question.confirm.clone()])) {
                Ok(()) => {
                    self.phase = AnswerPhase::Answer { absent_since: None };
                    self.deadline = now + ANSWER_TIMEOUT;
                }
                Err(why) => self.fail(agent_id, &why),
            }
            return;
        }
        match self.phase {
            AnswerPhase::Question => {
                if asked && now >= still_at(now, view) {
                    match press(Press::Keys(self.question.keys.clone())) {
                        Ok(()) => {
                            self.phase = AnswerPhase::Selection;
                            self.deadline = now + SELECTION_TIMEOUT;
                        }
                        Err(why) => self.fail(agent_id, &why),
                    }
                } else if now >= self.deadline {
                    if asked {
                        self.leave(agent_id, "the screen did not stay still while it showed");
                    } else {
                        self.phase = AnswerPhase::Done;
                    }
                }
            }
            AnswerPhase::Selection if now >= self.deadline => self.leave(
                agent_id,
                "the expected answer was never shown as selected on a still screen",
            ),
            _ => {}
        }
    }

    fn leave(&mut self, agent_id: &str, why: &str) {
        self.fail(agent_id, &format!("{why}, so it was left to the person"));
    }

    fn fail(&mut self, agent_id: &str, why: &str) {
        self.phase = AnswerPhase::Done;
        Self::log(agent_id, "warn", &format!("not answered: {why}"));
    }

    fn log(agent_id: &str, level: &str, outcome: &str) {
        let line = format!("#{agent_id}: its CLI's startup question was {outcome}");
        facade_base::log::write("daemon", level, &line);
    }
}

fn still_at(now: Instant, view: &StartView<'_>) -> Instant {
    view.drawn_at.map_or(now, |drawn| drawn + SCREEN_STILL)
}

fn shows(frame: &Frame, pattern: &Pattern) -> bool {
    (frame.lines().iter()).any(|line| pattern.is_match(line.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_4_a_split_read_cannot_end_the_trust_watch() {
        let sample: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../drivers/src/copilot/cases/dialogs/copilot-1.0.125-trust-129x16.json"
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
                readiness.step(now + elapsed, &view, &mut |press| {
                    let Press::Keys(chosen) = press else {
                        panic!("Copilot's trust question asks for a key");
                    };
                    keys.extend(chosen);
                    Ok(())
                });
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
            readiness.step(now + SCREEN_STILL * 3, &view, &mut no_more_keys);
            assert_eq!(readiness.is_under_way(), allowed);
            // Once the prompt stays closed after an answer, the daemon stops watching for another
            // trust prompt during startup.
            readiness.step(now + SCREEN_STILL * 4, &view, &mut no_more_keys);
            assert_eq!(readiness.is_under_way(), allowed && expected == 0);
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
                let Press::Tool(ToolPress::Text { text, deadline }) = press else {
                    panic!("the tool command is the first startup stroke");
                };
                assert_eq!(text, "/mcp");
                assert_eq!(deadline, resumed.into_std());
                strokes += 1;
                Ok(())
            });
            assert!(!step.tools_not_started);
            assert_eq!(strokes, 1);
        }
    }

    /// START-47. The driver accepts the frame and returns no warning when interrupted.
    /// The kernel must still block a write that would overwrite a draft and cancel
    /// pending requests when a question appears.
    #[test]
    fn start_47_the_kernel_vetoes_a_write_and_cancels_it_even_without_a_warning() {
        use std::time::Instant as Time;
        struct Plan {
            close: String,
        }
        impl ToolStartup for Plan {
            fn step(
                &mut self,
                _: Time,
                view: &ToolView<'_>,
                press: &mut dyn FnMut(ToolPress) -> Result<(), String>,
            ) -> ToolStep {
                let deadline = view.start_bound.unwrap();
                press(ToolPress::Key {
                    key: "Enter".into(),
                    deadline,
                })
                .unwrap();
                assert!(
                    press(ToolPress::Key {
                        key: self.close.clone(),
                        deadline
                    })
                    .is_err()
                );
                ToolStep {
                    wake: None,
                    outcome: None,
                    keep: true,
                }
            }
            fn status(&self) -> ToolStatus {
                ToolStatus::Active
            }
            fn owns_dialog(&self, _: &Frame) -> bool {
                false
            }
            fn interrupt(&mut self) -> Option<String> {
                None
            }
            fn can_write(&self, _: &Frame) -> bool {
                true
            }
            fn issued(&mut self, _: &Frame) {
                unreachable!()
            }
            fn written(&mut self, _: Time, _: Duration) {
                unreachable!()
            }
        }
        let cli = crate::runtime::catalog::cli_if_valid(Some("agy")).unwrap();
        let close = reading::startup(cli).tools.as_ref().unwrap().close.clone();
        let mut readiness = Readiness::new(Some(cli), "a1");
        readiness.tools = Some(Box::new(Plan { close }));
        let screen = Screen::new(80, 24, 0);
        let frame = Frame::from(screen.view());
        let now = Instant::now();
        let view = StartView {
            screen: &screen,
            frame: &frame,
            input: InputState::Usable,
            works: false,
            start_bound: Some(now + START_TIMEOUT),
            drawn_at: None,
            typing: false,
        };
        let mut queued = Vec::new();
        readiness.step(now, &view, &mut |press| {
            let Press::Tool(ToolPress::Key { key, .. }) = press else {
                panic!()
            };
            queued.push(key);
            Ok(())
        });
        assert_eq!(queued, ["Enter"]);
        assert!(readiness.tool_write_matches(&frame, InputState::Usable, true));
        assert!(!readiness.tool_write_matches(&frame, InputState::Usable, false));
        assert!(!readiness.tool_write_matches(&frame, InputState::Draft, true));
        assert!(!readiness.tool_write_matches(&frame, InputState::Interaction, true));
        assert!(readiness.interrupt_tools_for_question());
        assert!(!readiness.tool_write_matches(&frame, InputState::Usable, true));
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
                    Press::Tool(ToolPress::Text { text, .. }) => text,
                    Press::Tool(ToolPress::Key { key, .. }) => key,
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

    /// START-47. Antigravity shows no input while it checks the saved sign-in. The start waits for
    /// the check, also while the screen is still, and then types the command.
    #[test]
    fn start_47_a_sign_in_check_does_not_end_the_tool_start() {
        let cli = crate::runtime::catalog::cli_if_valid(Some("agy"));
        let started = Instant::now();
        let mut readiness = Readiness::new(cli, "a1");
        readiness.begin(started, ToolsGiven::Injected, false);
        let mut screen = Screen::new(80, 24, 0);
        for (output, elapsed, typed) in [
            (
                " You are currently not signed in.\r\n\n ⣷  Signing in...",
                0,
                None,
            ),
            ("", 3, None),
            ("\x1b[2J\x1b[H> ", 4, Some("/mcp")),
        ] {
            screen.feed(output.as_bytes());
            let view = StartView {
                screen: &screen,
                frame: &screen.view().into(),
                input: InputState::Usable,
                works: false,
                start_bound: Some(started + START_TIMEOUT),
                drawn_at: Some(started),
                typing: false,
            };
            let mut stroke = None;
            let now = started + Duration::from_secs(elapsed);
            let step = readiness.step(now, &view, &mut |press| {
                let Press::Tool(ToolPress::Text { text, .. }) = press else {
                    panic!("the tool command is the first startup stroke");
                };
                stroke = Some(text);
                Ok(())
            });
            assert!(!step.tools_not_started, "after {elapsed} s");
            assert_eq!(stroke.as_deref(), typed, "after {elapsed} s");
        }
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
                        Press::Tool(ToolPress::Text { text, deadline }) => {
                            assert_eq!(deadline, (started + START_TIMEOUT).into_std());
                            presses.push(text);
                        }
                        Press::Tool(ToolPress::Key { key, deadline }) => {
                            assert_eq!(deadline, (started + START_TIMEOUT).into_std());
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
