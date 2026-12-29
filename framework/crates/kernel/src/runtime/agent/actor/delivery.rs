//! Passes start prompts and messages to the typist, writes the input the typist prepares and
//! reports the outcome of each delivery.

use facade_base::model::terminal::InputState;
use facade_kernel::interface::typing;
use tokio::time::Instant;

use super::keys::KeysFrom;
use super::{Actor, log};
use crate::runtime::agent::enter::SentEnters;
use crate::runtime::agent::reading::InputReading;
use crate::runtime::agent::terminal::{CheckedInput, DeliveryInput, MAX_READ_BYTES, Terminal};
use crate::runtime::agent::typist::input_gate::InputGate;
use crate::runtime::agent::typist::{
    BoxWrites, DeliveryWrite, InputObservation, MessageTyping, Typist,
};
use crate::runtime::agent::{Input, InputRejection, MAX_INPUT_BYTES};

pub(super) struct PendingDelivery {
    pub(super) write: Vec<u8>,
    pub(super) kind: DeliveryWrite,
    deadline: Instant,
    read_through: Option<u64>,
}

impl PendingDelivery {
    fn matches(&self, kind: DeliveryWrite) -> bool {
        std::mem::discriminant(&self.kind) == std::mem::discriminant(&kind)
    }

    pub(super) fn terminal_input(&mut self) -> DeliveryInput<'_> {
        DeliveryInput {
            bytes: &self.write,
            read_through: &mut self.read_through,
            deadline: self.deadline,
            pastes: matches!(self.kind, DeliveryWrite::Paste | DeliveryWrite::Body),
        }
    }
}

pub(super) struct PendingToolWrite {
    write: Vec<u8>,
    pub(super) deadline: Instant,
    read_through: Option<u64>,
}

impl PendingToolWrite {
    pub(super) fn terminal_input(&mut self) -> CheckedInput<'_> {
        CheckedInput::ToolStart {
            bytes: &self.write,
            deadline: self.deadline,
            read_through: &mut self.read_through,
        }
    }
}

impl Actor {
    /// Takes the start prompt of run `run` into the room held for it, or says why not.
    pub(super) fn take_prompt(
        &mut self,
        prompt: MessageTyping,
        run: u64,
    ) -> Result<(), InputRejection> {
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

    /// Hands a call or a message to the typist; keys are not its.
    pub(super) fn give_typist(&mut self, input: Input) {
        match input {
            Input::Typed(typing) => self.typist.push(typing),
            Input::Message(message) => self.typist.deliver(message),
            Input::Raw(_) => {}
        }
    }

    /// The room left for input, after queued input and the first prompt's reservation.
    pub(super) fn room(&self) -> usize {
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

    pub(super) fn read_screen_input(&self) -> InputReading {
        let screen = self.screen().screen();
        let pending =
            if screen.synchronized_update_deadline().is_some() || screen.awaiting_sync_end() {
                Some("the CLI is performing a synchronized screen update")
            } else if !screen.output_frame_complete() {
                Some("waiting for a complete screen")
            } else {
                self.undrawn
            };
        InputReading::at(
            self.cli,
            self.ended(),
            pending,
            &self.screen().frame(),
            &self.person.text,
        )
    }

    /// Logs a warning for each message the typist settled as failed, with what the input shows
    /// now and where the screen log has it (MSG-54).
    pub(super) fn log_failed_deliveries(&mut self) {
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
    pub(super) fn type_next(&mut self) {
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
        let interrupted = self.interrupted_delivery.take();
        let previous = self.pending_delivery.take().or(interrupted);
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
            let screen = self.screen().screen();
            let unfinished = !screen.output_frame_complete() || screen.awaiting_sync_end();
            if unfinished && self.typist.pasting() {
                self.interrupted_delivery = previous;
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

    fn box_writes(&self, now: Instant, ready: bool, reading: &InputReading) -> BoxWrites {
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
                || (pasting && !self.sent_enters.is_empty())
                || (self.typist.message_in_input() && self.terminal.draft_is_edited()),
            self.answering(Some(reading.info.state)),
        )
    }

    /// Offers the intent only while the actor's most recent observation still permits it.
    pub(super) fn delivery_can_issue(&mut self) -> bool {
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

    pub(super) fn tool_write_can_issue(&mut self) -> bool {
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
    pub(super) fn take_typed(&mut self) -> bool {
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

    pub(super) fn delivery_blocked(&self) -> bool {
        self.input_gate.blocked() || self.read_screen_input().info.state == InputState::Interaction
    }
}

/// MSG-39. Once no question is open, tells whether the person's keys answered the last one. Runs
/// before another can open and before an automatic write.
pub(super) fn settle_answers(gate: &InputGate, terminal: &mut Terminal) {
    if gate.closed() {
        terminal.settle_draft_edits();
    }
}

pub(super) fn interrupt_enters(
    typist: &mut Typist,
    sent_enters: &mut SentEnters,
    terminal: &mut Terminal,
    evidence: Option<u64>,
) {
    if terminal.has_unsent_text(&typist.paste_closer()) {
        typist.stop_text();
    }
    if let Some(start) = evidence {
        terminal.question_took_draft_edits(start);
    }
    sent_enters.interrupt();
}

pub(super) fn observe_delivery_interaction(typist: &mut Typist, terminal: &Terminal, start: u64) {
    typist.saw_delivery_interaction(
        terminal.output_follows_paste_at(start),
        terminal.output_follows_delivery_write_at(start),
    );
}

#[cfg(test)]
mod tests {
    //! Tests message input (first symbol, paste and Enter) and text and keys from typing calls.
    //!
    //! Tests when the typist can confirm message delivery after sending Enter (MSG-35).

    use std::path::Path;
    use std::time::Duration;

    use facade_base::key_input::{PASTE_END, PASTE_START};
    use facade_base::model::agent::{ManagedAgentState, WaitKind};
    use facade_base::model::message::{DeliveryFailure, DeliveryStatus, Sender, TextWritten};
    use facade_base::process::ProcessState;
    use facade_base::system::{SYSTEM, System};
    use facade_base::terminal::TestCli;
    use tokio::sync::{oneshot, watch};

    use super::*;
    use crate::runtime::agent::actor::tests::{
        BLOCKED, BODY, CLAUDE_PLAIN_HINT, DraftInput, HEADER, Harness, IDLE, MENU, actor_with_cli,
        advance_delivery, after_quiet, answered, assert_delivered, assert_unconfirmed_paste,
        deliver_once_after_the_person, draft_after_its_hold, draw_input, expect_cli_input,
        hold_clock, home, issue_delivery, issue_message, message_settled, next_input_or_output,
        pending_delivery_bytes, pending_paste, pending_paste_in, person_enter, plain_claude_frame,
        queue_a_message, queue_test_delivery, reach_receipt_deadline, read_buffered_frames,
        read_output, read_queued_input, read_to, receive_delivery, record, recorded_output,
        send_body, shown, started_claude, synchronized, test_actor, test_actor_for,
        test_actor_sized, until_offered, waiting_for_the_paste_frame, was_delivered,
        write_automatic_submission, write_composer_keys, write_input, write_person_bytes,
        write_raw_escape,
    };
    use crate::runtime::agent::person::{Enter, PersonKeys};
    use crate::runtime::agent::state::Viewing;
    use crate::runtime::agent::terminal::{TerminalEvent, TerminalWait};
    use crate::runtime::agent::typist::{MessageTyping, Typing};
    use crate::runtime::agent::{AgentCommand, FIRST_RUN, ScreenStart, Submission};
    use crate::runtime::test_support::ledger::{
        Messages, RESPONSE_GRACE, Settled, message, messages, number, post_new,
    };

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

    fn replay_terminal_output(actor: &mut Actor, bytes: &[u8]) {
        let read = actor.terminal.replay_read(bytes);
        actor.take_terminal(read);
    }

    // Muse 1.4.25 on Windows, 120 columns by 30 rows. The composer and its cursor are
    // from the recording. The clock and the CLI's responses to the new keys are controlled.
    const MUSE_WINDOWS_DRAFT: &str = "📨 Message m35 from command line · no reply address: answer in your terminal\n\
         perf-busy-25-11\ncount from 1 to 300, one number per line, no tools";

    fn muse_windows_output() -> Vec<&'static [u8]> {
        recorded_output(include_bytes!(
            "../../../../../drivers/tests/cases/muse/agent/muse-1.4.25-win32-delivery.log"
        ))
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

    async fn muse_windows_first_enter(
        home: &Path,
        messages: &Messages,
        frames: &[&[u8]],
        deadline: Instant,
        text: &str,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_sized(home, messages, "muse", 120, 30).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("muse"));
        // Use Muse's Windows console settings on every host playing the recorded output.
        let console = facade_kernel::interface::typing::ConsoleTyping {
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
            number(&kept),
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
        let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
        // Codex's Windows console settings, on every host playing the recorded output, without the
        // key that ends a paste burst, as recorded.
        let console = facade_kernel::interface::typing::ConsoleTyping {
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
            number(&kept),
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
            "../../../../../drivers/tests/cases/codex/agent/codex-0.174.0-win32-line-break.log"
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
            "../../../../../drivers/tests/cases/codex/agent/codex-0.174.0-win32-line-break.log"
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
            Some(crate::runtime::catalog::cli_if_valid(Some(cli_name)).unwrap()),
            Some(facade_kernel::interface::typing::ConsoleTyping {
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
            number(&kept),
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
            "../../../../../drivers/tests/cases/codex/agent/codex-0.174.0-win32-full-row.log"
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
            "../../../../../drivers/tests/cases/grok/agent/grok-win32-full-row.log"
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

    #[tokio::test]
    async fn copilot_submits_from_an_empty_editor_while_working() {
        let home = facade_base::test_support::TestFolder::new("actor-copilot-working-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "copilot").await;
        actor.links.shared.record.lock().unwrap().status.state = ManagedAgentState::Working;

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
    async fn msg_33_two_ignored_enters_wait_for_a_redraw_or_the_slowest_draw() {
        let (keep, held) = hold_clock();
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
        advance_delivery(&mut actor, 2499).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        advance_delivery(&mut actor, 1).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
        drop(keep);
        held.await.unwrap();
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
        actor.links.shared.record.lock().unwrap().status.state = ManagedAgentState::Working;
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
        let codex = crate::runtime::catalog::cli_if_valid(Some("codex")).unwrap();
        if let Some(key) =
            facade_kernel::interface::typing::console(codex, SYSTEM == System::Windows)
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
        "../../../../../drivers/tests/cases/codex/input/codex-0.171.0-win32-m47-paste.log"
    );
    const CODEX_WINDOWS_M40: &[u8] = include_bytes!(
        "../../../../../drivers/tests/cases/codex/input/codex-0.171.0-win32-m40-paste.log"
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
        let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
        let console = &facade_kernel::interface::typing::rule(program.unwrap()).windows;
        actor.typist = Typist::new(
            program,
            Some(facade_kernel::interface::typing::ConsoleTyping {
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
            number(&kept),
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

    /// MSG-34. The Windows L25 captures for m40 and m47 close six stalled updates before the
    /// literal echo.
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

    /// MSG-38. Checks that a write waits for a split frame to finish. Once the frame is complete,
    /// the daemon issues the write before reading any later output.
    async fn split_frame_does_not_restart_the_wait(
        actor: &mut Actor,
        cli: &mut TestCli,
        frame: &str,
    ) {
        let kind = std::mem::discriminant(&actor.pending_delivery.as_ref().unwrap().kind);
        let split = format!("{}\x1b[?2026h", synchronized(frame));
        cli.write_output(split.as_bytes()).unwrap();
        actor.terminal.wait_for_queued_output(split.len()).await;
        let event = next_input_or_output(actor, TerminalWait::ReadAndWrite).await;
        assert!(matches!(event, TerminalEvent::Read));
        actor.take_terminal(event);
        assert!(
            actor.pending_delivery.is_none(),
            "nothing is written partway through a frame"
        );

        let rest = format!("{frame}\x1b[?2026l");
        read_output(actor, cli, rest.as_bytes()).await;
        until_offered(actor).await;
        let offered = &actor.pending_delivery.as_ref().unwrap().kind;
        assert_eq!(std::mem::discriminant(offered), kind);

        let read = actor.terminal.output_position();
        let later = b"\x1b[?2026h";
        cli.write_output(later).unwrap();
        actor.terminal.wait_for_queued_output(later.len()).await;
        let event = next_input_or_output(actor, TerminalWait::ReadAndWrite).await;
        assert!(
            matches!(event, TerminalEvent::DeliveryIssued { .. }),
            "the write waits for later output again"
        );
        assert_eq!(actor.terminal.output_position(), read);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn msg_38_after_a_split_frame_the_symbol_does_not_wait_for_later_output() {
        let home = facade_base::test_support::TestFolder::new("actor-split-frame-symbol");
        let (mut actor, mut cli, _settled) = pending_paste(&home).await;
        let frame = plain_claude_frame("", "");
        split_frame_does_not_restart_the_wait(&mut actor, &mut cli, &frame).await;
        expect_cli_input(&mut cli, HEADER);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn msg_38_after_a_split_frame_the_body_does_not_wait_for_later_output() {
        let home = facade_base::test_support::TestFolder::new("actor-split-frame-text");
        let (mut actor, mut cli, _settled) = pending_paste(&home).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
        let frame = plain_claude_frame("a", "");
        read_output(&mut actor, &mut cli, frame.as_bytes()).await;
        until_offered(&mut actor).await;
        let pending = actor.pending_delivery.as_ref().unwrap();
        assert!(matches!(pending.kind, DeliveryWrite::Body));
        split_frame_does_not_restart_the_wait(&mut actor, &mut cli, &frame).await;
        expect_cli_input(&mut cli, BODY);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn msg_38_after_a_split_frame_enter_does_not_wait_for_later_output() {
        let home = facade_base::test_support::TestFolder::new("actor-split-frame-enter");
        let (mut actor, mut cli, _settled) = pending_paste(&home).await;
        issue_message(&mut actor, &mut cli).await;
        draw_input(&mut actor, "a message");
        until_offered(&mut actor).await;
        let pending = actor.pending_delivery.as_ref().unwrap();
        assert!(matches!(pending.kind, DeliveryWrite::Submit));
        let frame = plain_claude_frame("a message", "");
        split_frame_does_not_restart_the_wait(&mut actor, &mut cli, &frame).await;
        expect_cli_input(&mut cli, b"\r");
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
        let reserved = original.pending().pop().unwrap();
        assert_eq!(reserved.paste, paste, "the stored reservation");

        let (reply, quiet) = oneshot::channel();
        assert!(actor.take_command(AgentCommand::Quiesce { reply }).await);
        quiet.await.unwrap();
        assert!(original_receipt.borrow().is_none());
        drop(actor);
        drop(original);

        let recovered = Messages::new(store);
        let pending = recovered.pending().pop().unwrap();
        assert_eq!(
            pending.message.delivery.deadline,
            reserved.message.delivery.deadline
        );
        // The next daemon queues the message under its original deadline.
        let time_left = Duration::from_secs(29);
        let receipt = recovered.open(number(&pending.message));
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
        assert!(recovered.pending().is_empty());
    }

    fn omp_recorded_probe_frames() -> [&'static [u8]; 3] {
        let mut frames =
            include_bytes!("../../../../../drivers/tests/cases/omp/agent/omp-load.log")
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
                "../../../../../drivers/tests/cases/omp/agent/omp-soak-prediction.log"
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
        let program = crate::runtime::catalog::cli_if_valid(Some("omp"));
        actor
            .typist
            .set_typing(facade_kernel::interface::typing::key_records(
                program.unwrap(),
                true,
            ));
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
            number(&kept),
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

    /// The person's pastes since their last Enter go with it, the earliest first, up to the input
    /// limit in all: the earliest make room. The next Enter starts with none.
    #[test]
    fn the_pastes_before_an_enter_go_with_it_within_the_input_limit() {
        let pasted = |text: &[u8]| [PASTE_START, text, PASTE_END].concat();
        let mut keys = PersonKeys::default();
        let recorded = |input: crate::runtime::agent::person::PersonInput| {
            let mut line = crate::runtime::agent::person::KeyText::default();
            for key in input.composer {
                line.follow(key);
            }
            line.line().map(str::to_owned)
        };
        let both = keys.read(&[pasted(b"one\rtwo"), b" and ".to_vec(), pasted(b"three")].concat());
        assert_eq!(both.enter, None);
        assert_eq!(recorded(both).as_deref(), Some("one\rtwo and three"));
        assert_eq!(keys.read(b"!\r").enter, Some(Enter { at: 1 }));
        for (size, known) in [(MAX_INPUT_BYTES - 4, true), (MAX_INPUT_BYTES - 3, false)] {
            let long = vec![b'x'; size];
            let packet = [pasted(b"four"), pasted(&long), b"\r".to_vec()].concat();
            let input = keys.read(&packet);
            assert_eq!(
                input.enter,
                Some(Enter {
                    at: packet.len() - 1
                })
            );
            assert_eq!(
                recorded(input),
                known.then(|| String::from_utf8([b"four".to_vec(), long].concat()).unwrap())
            );
        }
        let next = keys.read(b"\r");
        assert_eq!(next.enter, Some(Enter { at: 0 }));
        assert!(next.composer.is_empty());
    }

    /// Input is counted as the CLI's terminal takes it. Codex on Windows takes each line break as a
    /// press of Shift+Enter, two records of 18 bytes, and its paste ends with a press of the right
    /// arrow, two more records of 18 bytes (MSG-33). So a text of 28,338 lines of one character,
    /// 1,048,554 bytes with its paste brackets and that press, fits the 1 MiB that may wait, and
    /// one more line never does: it is refused, not queued (TERM-17). The same text goes to a CLI
    /// that takes it as it is.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    async fn input_that_takes_more_of_a_console_than_all_the_room_is_refused() {
        let lines =
            |count: usize| Typing::text("a\n".repeat(count), false, Sender::person()).unwrap();
        let home = home("consoleroom");
        let codex = Harness::start_by_rule(
            &home,
            record(ProcessState::Running, None, 80, 24),
            b"",
            Some("codex"),
            ScreenStart::New,
        );
        for (count, bytes) in [(30_000, 1_110_048), (28_339, 1_048_591)] {
            let refused = codex.type_call(lines(count)).await.err();
            assert!(
                matches!(refused, Some(InputRejection::TooLarge(taken)) if taken == bytes),
                "{count} lines: {refused:?}"
            );
        }
        assert!(codex.type_call(lines(28_338)).await.is_ok());
        codex.stop().await;

        let home = self::home("plainroom");
        let plain = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        assert!(plain.type_call(lines(30_000)).await.is_ok());
        plain.stop().await;
    }

    /// Text goes in as a terminal pastes it in the CLI's modes, its Enter after a pause; keys go in
    /// the CLI's cursor mode, and the key after an Escape after a pause. Each call is answered once
    /// all of it reached the terminal.
    #[tokio::test(flavor = "multi_thread")]
    async fn text_and_keys_reach_the_cli_as_a_terminal_sends_them_in_its_modes() {
        let home = home("typing");
        let mut harness = Harness::start(
            &home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        let accepted = Instant::now();
        let answer = harness
            .type_call(Typing::text("one\ntwo".into(), true, Sender::person()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            harness.cli_reads(8),
            b"one\ntwo\r",
            "without bracketed paste, the text goes as given, then its Enter"
        );
        assert_eq!(answered(answer).await, Ok(()));
        assert!(
            accepted.elapsed() >= Duration::from_millis(100),
            "the Enter waited after the text: {:?}",
            accepted.elapsed()
        );
        let answer = harness
            .type_call(Typing::keys(&["Up".into(), "Home".into()]).unwrap())
            .await
            .unwrap();
        assert_eq!(harness.cli_reads(6), b"\x1b[A\x1b[H");
        assert_eq!(answered(answer).await, Ok(()));

        harness.cli_sets_modes(b"\x1b[?2004h\x1b[?1h").await;
        let answer = harness
            .type_call(Typing::text("one\r\ntwo".into(), true, Sender::person()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            harness.cli_reads(20),
            b"\x1b[200~one\rtwo\x1b[201~\r",
            "bracketed, with each line break as a carriage return"
        );
        assert_eq!(answered(answer).await, Ok(()));
        let accepted = Instant::now();
        let answer = harness
            .type_call(Typing::keys(&["Esc".into(), "Up".into(), "PageUp".into()]).unwrap())
            .await
            .unwrap();
        assert_eq!(
            harness.cli_reads(1 + 3 + 4),
            b"\x1b\x1bOA\x1b[5~",
            "application cursor keys"
        );
        assert_eq!(answered(answer).await, Ok(()));
        assert!(
            accepted.elapsed() >= Duration::from_millis(50),
            "the key after the Escape waited: {:?}",
            accepted.elapsed()
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// An Enter typed into the agent asks its CLI to do something, also a CLI without a rule, whose
    /// input Facade Framework cannot read: the person's, though not one in a paste or after Escape,
    /// and a call's. Other keys and text without Enter ask nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_enter_typed_into_the_agent_asks_its_cli_to_do_something() {
        let asked = |dir: &Path| {
            let kept = std::fs::read(crate::runtime::agent::state::state_file(dir))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
            kept.is_some_and(|kept| kept["counts_turns"] == true)
        };
        let asked_within = |dir: &Path| {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !asked(dir) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            asked(dir)
        };
        let person_home = home("asked-person");
        let mut person = Harness::start(
            &person_home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        let keys: &[u8] = b"\x1b[200~one\rtwo\x1b[201~\x1b\rkeys";
        person.type_bytes(keys).await.unwrap();
        assert_eq!(person.cli_reads(keys.len()), keys);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !asked(&person.dir),
            "a paste, Alt+Enter and keys ask nothing"
        );
        person.type_bytes(b"\r").await.unwrap();
        assert_eq!(person.cli_reads(1), b"\r");
        assert!(asked_within(&person.dir), "the person's Enter asks");
        person.stop().await;
        std::fs::remove_dir_all(&person_home).unwrap();

        let call_home = home("asked-call");
        let mut call = Harness::start(
            &call_home,
            record(ProcessState::Running, None, 80, 24),
            ScreenStart::New,
        );
        let answer = call
            .type_call(Typing::text("half".into(), false, Sender::person()).unwrap())
            .await
            .unwrap();
        assert_eq!(call.cli_reads(4), b"half");
        assert_eq!(answered(answer).await, Ok(()));
        let answer = call
            .type_call(Typing::keys(&["Up".into()]).unwrap())
            .await
            .unwrap();
        assert_eq!(call.cli_reads(3), b"\x1b[A");
        assert_eq!(answered(answer).await, Ok(()));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!asked(&call.dir), "text without Enter and keys ask nothing");
        let answer = call
            .type_call(Typing::keys(&["Enter".into()]).unwrap())
            .await
            .unwrap();
        assert_eq!(call.cli_reads(1), b"\r");
        assert_eq!(answered(answer).await, Ok(()));
        assert!(asked_within(&call.dir), "a call's Enter asks, alone too");
        call.stop().await;
        std::fs::remove_dir_all(&call_home).unwrap();
    }

    /// A CLI at work draws frame after frame, each in two pieces: the message it shows gets its
    /// Enter all the same, and no Backspace.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_gets_its_enter_while_its_cli_draws_frame_after_frame() {
        for (name, opens, closes) in [
            ("busysync", "\x1b[?2026h", "\x1b[?2026l"),
            ("busyplain", "", ""),
        ] {
            let home = home(name);
            let mut harness = started_claude(&home);
            harness.plain_claude_input("", "");
            let message = harness
                .queue_message("a message", Duration::from_secs(20))
                .await;
            harness.cli_reads_paste("a message");
            let border = "─".repeat(80);
            // With synchronized updates, Enter must arrive while the CLI is still redrawing.
            // Allow more time for the actor to send it on a busy machine.
            let draws = Duration::from_secs(if opens.is_empty() { 3 } else { 15 });
            let until = Instant::now() + draws;
            let mut read = Vec::new();
            let mut frames = 0;
            while read.is_empty() && Instant::now() < until {
                frames += 1;
                let first = format!("{opens}\x1b[2J\x1b[Hworking {frames}");
                harness.cli.write_all(first.as_bytes()).unwrap();
                read.extend(harness.cli_reads_within(1, Duration::from_millis(10)));
                let rest =
                    format!("\r\n{border}\r\n❯\u{a0}a message\r\n{border}\x1b[3;12H{closes}");
                harness.cli.write_all(rest.as_bytes()).unwrap();
                read.extend(harness.cli_reads_within(1, Duration::from_millis(20)));
            }
            if opens.is_empty() && read.is_empty() {
                // Without synchronized updates the terminal exposed a real blank frame
                // every 30 ms. The final complete echo must settle after the redraws.
                read.extend(harness.cli_reads_within(1, Duration::from_secs(5)));
            }
            assert_eq!(read, b"\r", "{name}: {frames} frames drawn");
            harness.plain_claude_input("", "");
            let Settled::Kept(message) = message_settled(message).await else {
                panic!("the message is kept");
            };
            assert_eq!(
                message.delivery.status,
                facade_base::model::message::DeliveryStatus::Success
            );
            harness.stop().await;
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    /// The CLI draws frame after frame, each in two pieces: it clears the screen, then draws its
    /// input. On a busy machine, the empty screen stands long enough to count as still, and the
    /// symbol goes out over it. The CLI is still slow for `slow` frames after each key.
    async fn deliver_between_the_pieces_of_a_frame(slow: usize) {
        let (keep, held) = hold_clock();
        let home = facade_base::test_support::TestFolder::new("frame-pieces");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let deadline = Instant::now() + Duration::from_secs(30);
        let settled = queue_a_message(&mut actor, &messages, deadline);
        let (mut input, mut frames, mut written) = ("", 0, Vec::<Vec<u8>>::new());
        while settled.borrow().is_none() {
            let frame = plain_claude_frame(input, "");
            let (cleared, rest) = frame.split_at(frame.find('─').expect("the input's border"));
            let shown = match written.is_empty() || frames < slow {
                true => [104, 43],
                false => [2, 14],
            };
            frames += 1;
            for (piece, ms) in [cleared, rest].into_iter().zip(shown) {
                read_output(&mut actor, &mut cli, piece.as_bytes()).await;
                advance_delivery(&mut actor, ms).await;
                if actor.pending_delivery.is_some() && actor.delivery_can_issue() {
                    let pending = actor.pending_delivery.as_ref();
                    let keys = pending.expect("the typist's write").write.clone();
                    issue_delivery(&mut actor).await;
                    expect_cli_input(&mut cli, &keys);
                    input = match keys.as_slice() {
                        HEADER => "a",
                        BODY => "a message ",
                        _ => "",
                    };
                    written.push(keys);
                    frames = 0;
                    break;
                }
            }
        }
        let keys: Vec<String> = written
            .iter()
            .map(|keys| keys.escape_ascii().to_string())
            .collect();
        assert_eq!(written, [HEADER, BODY, b"\r"], "{keys:?}, {settled:?}");
        assert!(was_delivered(&settled));
        drop(keep);
        held.await.unwrap();
    }

    /// MSG-33. Windows recorded this on 2026-12-28: a symbol that showed alone in the empty input
    /// was taken back, and its row could not show again what the empty screen had shown there.
    #[tokio::test]
    async fn msg_33_a_symbol_typed_between_the_pieces_of_a_frame_gets_its_message() {
        deliver_between_the_pieces_of_a_frame(0).await;
    }

    /// MSG-33. Windows recorded this on 2026-12-28 too: the symbol was taken back over another empty
    /// screen, and the message got no other.
    #[tokio::test]
    async fn msg_33_a_cli_slow_to_draw_after_each_key_gets_its_message() {
        deliver_between_the_pieces_of_a_frame(4).await;
    }

    /// MSG-33. Claude Code's hint in its box may be a draft: the message probes, and goes in once
    /// its symbol shows alone in the box.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_33_claude_s_hint_takes_a_probe_and_then_the_message() {
        let home = home("claudeprobedhint");
        let mut harness = started_claude(&home);
        let hint = CLAUDE_PLAIN_HINT;
        harness.plain_claude_input("", hint);
        assert!(harness.shows(hint, Duration::from_secs(5)).await);
        let unprobed = harness.inspect().await.input;
        let first = harness
            .queue_message("📨 first message", Duration::from_secs(15))
            .await;
        harness.cli_reads_paste("📨 first message");
        harness.plain_claude_input("📨 first message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", hint);
        assert_delivered(first).await;
        assert_eq!(unprobed.state, InputState::Usable, "{}", unprobed.evidence);
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A report before the first message leaves a fresh run's hint to the probe: nothing was typed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_report_before_the_first_message_does_not_block_delivery() {
        let reports: &[&[&[u8]]] = &[&[b"\x1b[I"], &[b"\x1b", b"[", b"O"]];
        for packets in reports {
            let home = home("reportbeforehint");
            let mut harness = started_claude(&home);
            harness.plain_claude_input("", CLAUDE_PLAIN_HINT);
            for packet in *packets {
                harness.type_bytes(packet).await.unwrap();
                assert_eq!(harness.cli_reads(packet.len()), *packet);
            }
            let message = harness
                .queue_message("📨 a message", Duration::from_secs(20))
                .await;
            harness.cli_reads_paste("📨 a message");
            harness.plain_claude_input("📨 a message", "");
            assert_eq!(harness.cli_reads(1), b"\r");
            harness.plain_claude_input("", CLAUDE_PLAIN_HINT);
            assert_delivered(message).await;
            harness.stop().await;
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    /// A quiet agent types no message, however one reaches it: the next daemon types what is left
    /// of it, from the store.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_quiet_agent_types_no_message() {
        let home = home("quiettypist");
        let mut harness = started_claude(&home);
        harness.claude_input();
        assert!(
            harness.shows("❯", Duration::from_secs(5)).await,
            "{:?}",
            harness.text().await
        );
        let (reply, quiet) = tokio::sync::oneshot::channel();
        harness.send(AgentCommand::Quiesce { reply }).await;
        quiet.await.unwrap();
        let post = harness.messages.clone();
        let number = number(&post_new(&post, message(0, "a1")).0);
        let said = Submission {
            text: "a message".into(),
            sender: Sender::person(),
        };
        let message = MessageTyping::new(
            "a message".into(),
            number,
            Instant::now() + Duration::from_secs(30),
            said,
        );
        let (reply, taken) = tokio::sync::oneshot::channel();
        harness
            .send(AgentCommand::WriteInput {
                input: Input::Message(message),
                run: FIRST_RUN,
                reply,
            })
            .await;
        assert!(taken.await.unwrap().is_ok());
        assert!(
            harness
                .cli_reads_within(1, Duration::from_secs(2))
                .is_empty(),
            "nothing is typed once quiet"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Checks that a partial redraw after Enter cannot trigger a second paste in Claude Code.
    mod claude_queued_m373 {
        use super::*;

        const M373: &str = "📨 Message m373 from flower-1a250d49ac5-5026-seat-063 (a84@build-test-machine)\n\
            FLOWER flower-1a250d49ac5-5026 6";

        /// Claude Code 2.1.337 on macOS, busy, taking m373 into its queue twice: twelve reads
        /// recorded in a 120×30 terminal. The fourth after the draft ends at the pseudo-terminal's
        /// 1024 bytes, with the cursor still behind the hint that the next read parks it before.
        /// The host name is replaced with text of the same width.
        const RECORDED: &[u8] = include_bytes!(
            "../../../../../drivers/tests/cases/claude/agent/claude-queued-m373.log"
        );

        /// The read that ends inside the frame.
        const HALF_FRAME: usize = 4;

        /// The empty input box that the recorded reads redraw.
        fn empty_box() -> String {
            let rule = "─".repeat(120);
            format!(
                "\x1b[?25l\x1b[?2004h\x1b[27;1H{rule}\x1b[28;1H❯\u{a0}\x1b[7m \x1b[27m\x1b[29;1H{rule}\x1b[28;3H"
            )
        }

        async fn collect_writes(actor: &mut Actor, cli: &mut TestCli, writes: &mut Vec<Vec<u8>>) {
            while let Some(intent) = &actor.pending_delivery {
                let write = intent.write.clone();
                issue_delivery(actor).await;
                expect_cli_input(cli, &write);
                writes.push(write);
            }
        }

        // FW-325. A busy CLI queues the message and draws its hint; a read that ends inside that
        // frame must not make Facade erase the box and send the message again.
        async fn start_m373(
            home: &Path,
            messages: &Messages,
        ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
            let (mut actor, mut cli) = test_actor_sized(home, messages, "claude", 120, 30).await;
            read_output(&mut actor, &mut cli, empty_box().as_bytes()).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

            let (kept, settled) = post_new(messages, message(0, "a1"));
            actor
                .take_input(
                    Input::Message(MessageTyping::new(
                        M373.into(),
                        number(&kept),
                        Instant::now() + Duration::from_secs(20),
                        Submission {
                            text: M373.into(),
                            sender: Sender::person(),
                        },
                    )),
                    actor.run,
                )
                .unwrap();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
            read_output(&mut actor, &mut cli, "\x1b[28;3H📨".as_bytes()).await;
            // The rest of the message goes once the symbol's rows are still (MSG-33).
            until_offered(&mut actor).await;
            (actor, cli, settled)
        }

        #[tokio::test]
        async fn a_half_drawn_frame_after_enter_sends_the_message_once() {
            let paste = format!(
                "\x1b[200~{} \x1b[201~",
                M373.strip_prefix('📨').unwrap().replace('\n', "\r")
            )
            .into_bytes();
            // The read after the half frame can come before or after what Facade wrote on that
            // frame.
            for next_read_waits in [true, false] {
                let home = facade_base::test_support::TestFolder::new("claude-queued-m373");
                let (messages, _) = messages();
                let (mut actor, mut cli, settled) = start_m373(&home, &messages).await;
                let mut writes = Vec::new();
                collect_writes(&mut actor, &mut cli, &mut writes).await;
                for (read, record) in recorded_output(RECORDED).into_iter().enumerate() {
                    let event = actor.terminal.replay_read(record);
                    actor.take_terminal(event);
                    if read == 2 {
                        advance_delivery(&mut actor, 200).await;
                    }
                    if !(next_read_waits && read == HALF_FRAME) {
                        collect_writes(&mut actor, &mut cli, &mut writes).await;
                    }
                }

                assert_eq!(
                    writes,
                    [paste.clone(), b"\r".to_vec()],
                    "next read waits: {next_read_waits}"
                );
                advance_delivery(&mut actor, 200).await;
                assert!(was_delivered(&settled));
            }
        }

        /// `bytes` as Claude Code draws them in a terminal without focus: no cursor of its own, and
        /// its hint dim from the first letter. Made from the recording; no unfocused terminal was
        /// recorded.
        fn unfocused(bytes: &[u8]) -> Vec<u8> {
            let replace = |bytes: Vec<u8>, from: &[u8], to: &[u8]| {
                let (mut out, mut at) = (Vec::new(), 0);
                while at < bytes.len() {
                    if bytes[at..].starts_with(from) {
                        out.extend_from_slice(to);
                        at += from.len();
                    } else {
                        out.push(bytes[at]);
                        at += 1;
                    }
                }
                out
            };
            let bytes = replace(bytes.to_vec(), b"\x1b[7mP\x1b[27m\x1b[2m", b"\x1b[2mP");
            let bytes = replace(bytes, b"\x1b[7m", b"");
            replace(bytes, b"\x1b[27m", b"")
        }

        // FW-325. Wherever a read ends inside the frames that follow the Enter, and however long
        // the rest takes, the message is not pasted again.
        #[tokio::test]
        async fn no_read_that_ends_inside_a_frame_pastes_the_message_again() {
            let records = recorded_output(RECORDED);
            for focused in [true, false] {
                let edit = |bytes: Vec<u8>| if focused { bytes } else { unfocused(&bytes) };
                let all = edit(records.concat());
                let end_of = |read: usize| edit(records[..read].concat()).len();
                for cut in (end_of(HALF_FRAME - 1) + 1..end_of(HALF_FRAME + 2)).step_by(53) {
                    let home = facade_base::test_support::TestFolder::new("claude-queued-cut");
                    let (messages, _) = messages();
                    let (mut actor, mut cli, settled) = start_m373(&home, &messages).await;
                    let mut writes = Vec::new();
                    collect_writes(&mut actor, &mut cli, &mut writes).await;
                    let mut at = 0;
                    for end in [end_of(1), end_of(2), end_of(3), cut] {
                        while at < end {
                            let next = end.min(at + 1024);
                            let event = actor.terminal.replay_read(&all[at..next]);
                            actor.take_terminal(event);
                            if next == end_of(3) {
                                advance_delivery(&mut actor, 200).await;
                            }
                            collect_writes(&mut actor, &mut cli, &mut writes).await;
                            at = next;
                        }
                    }

                    tokio::time::pause();
                    // An unfinished frame never starts MSG-35's five-second release.
                    // A complete intermediate frame can. Finish that read just before the release.
                    let screen = actor.screen().screen();
                    let pause = if screen.output_frame_complete() && !screen.awaiting_sync_end() {
                        4900
                    } else {
                        5000
                    };
                    tokio::time::advance(Duration::from_millis(pause)).await;
                    actor.type_next();
                    tokio::time::resume();
                    collect_writes(&mut actor, &mut cli, &mut writes).await;
                    // Only the initial body may contain a paste.
                    let body = writes[0].clone();
                    assert!(body.starts_with(b"\x1b[200~ Message m373"));
                    assert_eq!(writes.len(), 2);
                    assert!(writes[1..].iter().all(|w| w == b"\r"));

                    let event = actor
                        .terminal
                        .replay_read(&all[cut..end_of(HALF_FRAME + 2)]);
                    actor.take_terminal(event);
                    collect_writes(&mut actor, &mut cli, &mut writes).await;
                    assert!(writes[1..].iter().all(|w| w == b"\r"));
                    assert_eq!(writes.len(), 2);
                    advance_delivery(&mut actor, 200).await;
                    assert!(was_delivered(&settled), "focused {focused}, cut {cut}");
                }
            }
        }
    }

    /// Checks submission when ConPTY leaves part of the Codex draft undrawn.
    mod codex_m307 {
        use super::*;

        /// m307 as the orchestrator sent it to the smoke test's driver. Codex shows it in rows 24
        /// to 27, its body wrapped at the screen's width.
        const M307: &str = "📨 Message m307 from command line\n\
            PHASE2: Send \"What is 1+1?\" with send_message to EVERY agent you started in PHASE 1 (all \
            100 agents, in order, in batches of 10; you may make 10 calls in one response). Do NOT reply \
            to their 📨 messages; keep count of replies and notices. When all have replied or I tell you \
            time is up, print \"PHASE2_DONE replies=R\" and wait for PHASE3.";
        /// The journal's last complete frame before m307's paste, and the record that closes the
        /// frame drawing all of m307.
        const BEFORE_PASTE: usize = 6994;
        const DRAWN: usize = 7006;

        /// The Windows console journal of the smoke test's driver, Codex with a DeepSeek model, at
        /// 120×30 in the signed build ae3afa990, from its start through the frame that draws m307.
        /// The working folder's name is replaced with equal-width text.
        fn journal() -> Vec<Option<&'static [u8]>> {
            let log: &'static [u8] =
                include_bytes!("../../../../../drivers/tests/cases/codex/agent/codex-m307.log");
            let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
            let mut records = Vec::new();
            while !bytes.is_empty() {
                let (head, tail) =
                    bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
                bytes = &tail[1..];
                if head == b"sync_end" {
                    records.push(None);
                    continue;
                }
                let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                    .unwrap()
                    .parse()
                    .unwrap();
                let (output, tail) = bytes.split_at(size);
                bytes = tail.strip_prefix(b"\n").unwrap();
                records.push(Some(output));
            }
            assert_eq!(records.len(), DRAWN);
            records
        }

        fn replay(actor: &mut Actor, record: Option<&[u8]>) {
            match record {
                Some(bytes) => {
                    let event = actor.terminal.replay_read(bytes);
                    actor.take_terminal(event);
                }
                None => actor.end_sync(),
            }
        }

        // MSG-34. Codex drew m307's first row over a history row that held the same letters in
        // columns 12 and 29, and ConPTY moved over those two cells without printing them. The rest
        // of the row and the draft's last glyph were printed after the paste, so the draft shows
        // the paste's end and the Enter follows it.
        #[tokio::test]
        async fn msg_34_codex_m307_gets_its_enter_over_letters_conpty_left_unprinted() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("codex-m307-replay");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 120, 30).await;
            let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
            // Codex's Windows console typing, on every host playing the recorded output.
            let console = facade_kernel::interface::typing::ConsoleTyping {
                per_char: Duration::from_millis(3),
                records_above_bmp: true,
                line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
                burst_end_key: Some(facade_base::terminal::KeyRecord::RIGHT),
                key_records: false,
            };
            actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
            for record in &records[..BEFORE_PASTE] {
                replay(&mut actor, *record);
                read_queued_input(&mut actor, &mut cli).await;
            }
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

            let (kept, settled) = post_new(&messages, message(0, "a1"));
            actor.typist.deliver(MessageTyping::new(
                M307.into(),
                number(&kept),
                Instant::now() + Duration::from_secs(30),
                Submission {
                    text: M307.into(),
                    sender: Sender::person(),
                },
            ));
            until_offered(&mut actor).await;
            let paste = actor.pending_delivery.as_ref().expect("m307's paste");
            assert!(matches!(paste.kind, DeliveryWrite::Paste));
            let bytes = paste.write.clone();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &bytes);
            replay_header(&mut actor, &mut cli, M307.chars().next().unwrap()).await;
            for record in &records[BEFORE_PASTE..] {
                replay(&mut actor, *record);
            }
            assert!(actor.typist.owns_draft(), "{}", shown(&actor));

            for _ in 0..400 {
                actor.type_next();
                if actor.pending_delivery.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let enter = actor
                .pending_delivery
                .as_ref()
                .expect("the Enter over m307's draft");
            assert!(matches!(enter.kind, DeliveryWrite::Submit));
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            assert!(
                settled.borrow().is_none(),
                "delivered only once Codex shows it"
            );
        }
    }

    /// Checks when Codex can submit a wrapped draft and when an edit must stop submission.
    mod codex_w264_a1 {
        use super::*;

        /// The opening message the W264-75 run's driver sent to seat 2: one line of 633 characters,
        /// under Facade's header, with the run's token replaced by text of equal length. Codex
        /// shows the header in row 21 and wraps the body at its own word breaks over rows 22 to 27.
        const M2: &str = "📨 Message m2 from command line\n\
            Facade flower test flower-0000e000000-0000. The rule: whenever a message arrives whose \
            text is exactly `FLOWER flower-0000e000000-0000 <number>`, choose one agent at random \
            from your list_agents answer, never yourself, and call send_message with its address and \
            exactly the same text. Pass on only the flowers you receive: never start one or change \
            its number. Do nothing else: do not reply to the sender, run commands or edit files. \
            Each message arrives by itself as your next input once your turn has ended, so never \
            wait or poll for one. Now call list_agents once, send no message, and end your turn by \
            writing the one word ready.";
        /// An opening message in Chinese with no space in it, longer than a row of Codex's input.
        const M2_HAN: &str = "📨 Message m2 from command line\n\
            请把这条消息当成一次中文开场消息的测试：它比输入框的一行还长，命令行会在两个汉字之间自己折行，\
            那里原文既没有空格也没有换行。读完以后不用做任何事，只回复一个字：好。";
        /// The journal's last frame before m2's paste, with the input empty, and the record that
        /// closes the frame the daemon read when m2's deadline passed.
        const BEFORE_PASTE: usize = 100;
        const DRAWN: usize = 319;

        /// The Windows console journal of seat 2 in the W264-75 run, Codex 0.174.0 with a DeepSeek
        /// model, at 120×30 in the build b6c4f1d59 while 75 agents started, from its start through
        /// the frame the daemon read when m2's deadline passed. The working folder's name and the
        /// run's token are replaced with equal-width text.
        fn journal() -> Vec<Option<&'static [u8]>> {
            let records = records_of(include_bytes!(
                "../../../../../drivers/tests/cases/codex/agent/codex-w264-a1.log"
            ));
            assert_eq!(records.len(), DRAWN);
            records
        }

        /// The records of a Windows console journal: each terminal output, or None where a
        /// synchronized update ended.
        fn records_of(log: &'static [u8]) -> Vec<Option<&'static [u8]>> {
            let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
            let mut records = Vec::new();
            while !bytes.is_empty() {
                let (head, tail) =
                    bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
                bytes = &tail[1..];
                if head == b"sync_end" {
                    records.push(None);
                    continue;
                }
                let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                    .unwrap()
                    .parse()
                    .unwrap();
                let (output, tail) = bytes.split_at(size);
                bytes = tail.strip_prefix(b"\n").unwrap();
                records.push(Some(output));
            }
            records
        }

        fn replay(actor: &mut Actor, record: Option<&[u8]>) {
            match record {
                Some(bytes) => {
                    let event = actor.terminal.replay_read(bytes);
                    actor.take_terminal(event);
                }
                None => actor.end_sync(),
            }
        }

        /// Plays the journal until Codex waits with its input empty, then types `text` as m2 with
        /// Codex's Windows console typing, on every host playing the recorded output, and reads the
        /// paste from the CLI's input.
        async fn paste_m2(
            home: &Path,
            messages: &Messages,
            records: &[Option<&'static [u8]>],
            text: &str,
        ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
            let deadline = Instant::now() + Duration::from_secs(30);
            paste_after(home, messages, &records[..BEFORE_PASTE], text, deadline).await
        }

        /// Plays `before` from a journal's start, which ends with Codex waiting with its input
        /// empty, then types `text` with Codex's Windows console typing, due by `deadline`, on
        /// every host playing the recorded output, and reads the paste from the CLI's input.
        async fn paste_after(
            home: &Path,
            messages: &Messages,
            before: &[Option<&'static [u8]>],
            text: &str,
            deadline: Instant,
        ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
            let (actor, cli, settled, _) =
                paste_numbered(home, messages, before, text, deadline).await;
            (actor, cli, settled)
        }

        /// As `paste_after`, and also the number of the message it pastes.
        async fn paste_numbered(
            home: &Path,
            messages: &Messages,
            before: &[Option<&'static [u8]>],
            text: &str,
            deadline: Instant,
        ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>, u64) {
            let (mut actor, mut cli) = test_actor_sized(home, messages, "codex", 120, 30).await;
            let program = crate::runtime::catalog::cli_if_valid(Some("codex"));
            let console = facade_kernel::interface::typing::ConsoleTyping {
                per_char: Duration::from_millis(3),
                records_above_bmp: true,
                line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
                burst_end_key: Some(facade_base::terminal::KeyRecord::RIGHT),
                key_records: false,
            };
            actor.typist = Typist::new(program, Some(console), messages.delivery_handle());
            for record in before {
                replay(&mut actor, *record);
                read_queued_input(&mut actor, &mut cli).await;
            }
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

            let (kept, settled) = post_new(messages, message(0, "a1"));
            let number = number(&kept);
            actor.typist.deliver(MessageTyping::new(
                text.into(),
                number,
                deadline,
                Submission {
                    text: text.into(),
                    sender: Sender::person(),
                },
            ));
            until_offered(&mut actor).await;
            let paste = actor.pending_delivery.as_ref().expect("m2's paste");
            assert!(matches!(paste.kind, DeliveryWrite::Paste));
            let bytes = paste.write.clone();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &bytes);
            replay_header(&mut actor, &mut cli, text.chars().next().unwrap()).await;
            (actor, cli, settled, number)
        }

        /// Whether the typist's next write, within two seconds, is Enter.
        async fn enter_follows(actor: &mut Actor) -> bool {
            for _ in 0..400 {
                actor.type_next();
                if let Some(write) = &actor.pending_delivery {
                    return matches!(write.kind, DeliveryWrite::Submit);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            false
        }

        // MSG-34. While Codex drew m2 under load, its synchronized updates outlasted their timeout
        // 15 times. Even without any paint since the paste, the last frame shows the whole paste,
        // its body wrapped at Codex's word breaks, with the caret after the typed space, and the
        // paste is the terminal's last input, so Enter follows.
        #[tokio::test]
        async fn msg_34_codex_gets_its_enter_over_a_wrapped_draft_without_paint() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("codex-w264-a1-replay");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2).await;
            for record in &records[BEFORE_PASTE..] {
                replay(&mut actor, *record);
            }

            assert!(enter_follows(&mut actor).await, "the Enter over m2's draft");
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            assert!(
                settled.borrow().is_none(),
                "delivered only once Codex shows it"
            );
        }

        // MSG-34. Codex wraps a Chinese message between two characters, where the text has no
        // space, and the update that draws it outlasts its timeout. The literal draft still shows
        // the whole paste, so Enter follows.
        #[tokio::test]
        async fn msg_34_codex_gets_its_enter_over_a_chinese_draft_wrapped_between_two_characters() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("codex-w264-a1-chinese");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2_HAN).await;
            let body = M2_HAN.split_once('\n').unwrap().1;
            let (first, second) = body.split_at(body.char_indices().nth(57).unwrap().0);
            // After the prompt, each character takes two cells and the typed space one.
            let caret = 4 + 2 * second.chars().count();
            let frame = format!(
                "\x1b[?2026h\x1b[24;1H\x1b[2K{rule}\x1b[25;1H\x1b[2K› 📨 Message m2 from command line\
                 \x1b[26;1H\x1b[2K  {first}\x1b[27;1H\x1b[2K  {second}\x1b[27;{caret}H",
                rule = "─".repeat(120),
            );
            replay(&mut actor, Some(frame.as_bytes()));
            replay(&mut actor, None);
            let caret_only = format!("\x1b[?2026h\x1b[27;{caret}H\x1b[?25h\x1b[?2026l");
            replay(&mut actor, Some(caret_only.as_bytes()));

            assert!(enter_follows(&mut actor).await, "the Enter over m2's draft");
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            assert!(
                settled.borrow().is_none(),
                "delivered only once Codex shows it"
            );
        }

        // MSG-34, MSG-39. A person's keys after the paste leave the draft as it was, but the paste
        // is no longer the terminal's last input, the typist no longer owns the draft, and the
        // delivery now needs a frame drawn after its own keys, so its literal draft gets no Enter.
        // Each of these holds it back alone; the typist's tests check the first two one at a time.
        #[tokio::test]
        async fn msg_34_codex_gets_no_enter_over_a_literal_draft_after_a_person_s_keys() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("codex-w264-a1-person-keys");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = paste_m2(&home, &messages, &records, M2).await;
            write_person_bytes(&mut actor, &mut cli, b"x\x7f").await;
            for record in &records[BEFORE_PASTE..] {
                replay(&mut actor, *record);
            }
            assert!(shown(&actor).contains("📨 Message m2"));
            assert_unconfirmed_paste(&settled, false);
            assert!(!enter_follows(&mut actor).await);
        }

        // MSG-34. A person's Backspaces after the paste take its final period and typed space away,
        // and the draft no longer shows the paste, so it gets no Enter.
        #[tokio::test]
        async fn msg_34_codex_gets_no_enter_over_a_draft_a_person_edited() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("codex-w264-a1-person-edit");
            let (messages, _) = messages();
            let (mut actor, mut cli, _settled) = paste_m2(&home, &messages, &records, M2).await;
            write_person_bytes(&mut actor, &mut cli, b"\x7f\x7f").await;
            for record in &records[BEFORE_PASTE..] {
                replay(&mut actor, *record);
            }
            replay(
                &mut actor,
                Some(b"\x1b[?2026h\x1b[27;59H \x1b[27;59H\x1b[?2026l"),
            );
            assert!(shown(&actor).contains(" word ready"));

            assert!(!enter_follows(&mut actor).await);
        }

        /// Five Codex seats of the two W264-75 runs whose opening message failed. Codex took the
        /// message's keys so slowly under load that its draft was still growing when the deadline
        /// passed, and it first showed the whole message in the frame the daemon read then, each
        /// journal's last record. Each agent had its own message number. The working folders and
        /// the runs' tokens are replaced with equal-width text, so each body is M2's.
        const SLOW_SEATS: [(&str, u32, &[u8]); 5] = [
            (
                "W264-75 a42",
                42,
                include_bytes!(
                    "../../../../../drivers/tests/cases/codex/agent/codex-w264-75-a42.log"
                ),
            ),
            (
                "W264-75 a46",
                46,
                include_bytes!(
                    "../../../../../drivers/tests/cases/codex/agent/codex-w264-75-a46.log"
                ),
            ),
            (
                "W264-75-b a42",
                42,
                include_bytes!(
                    "../../../../../drivers/tests/cases/codex/agent/codex-w264-75b-a42.log"
                ),
            ),
            (
                "W264-75-b a49",
                50,
                include_bytes!(
                    "../../../../../drivers/tests/cases/codex/agent/codex-w264-75b-a49.log"
                ),
            ),
            (
                "W264-75-b a74",
                54,
                include_bytes!(
                    "../../../../../drivers/tests/cases/codex/agent/codex-w264-75b-a74.log"
                ),
            ),
        ];

        /// How many of `records` Codex had drawn when it last waited with its input empty before it
        /// showed any of `text`: where the typist pasted it.
        fn paste_point(records: &[Option<&[u8]>], text: &str) -> usize {
            let mut screen = facade_screen::Screen::new(120, 30, 0);
            let mut empty = None;
            for (index, record) in records.iter().enumerate() {
                let _ = match record {
                    Some(bytes) => screen.feed(bytes),
                    None => screen.end_synchronized_update(),
                };
                if crate::runtime::agent::reading::visible(&screen)
                    .contains(text.chars().next().unwrap())
                {
                    return empty.expect("a complete frame before the draft");
                }
                if screen.output_frame_complete() {
                    empty = Some(index + 1);
                }
            }
            panic!("no frame shows the message")
        }

        // MSG-55. Codex first showed the complete message after the original deadline. Replay each
        // seat in order. The deadline set at paste start must cover the final frame and Enter.
        // Pause the clock after writing the paste so that host load cannot change the test.
        #[tokio::test]
        async fn msg_55_codex_gets_its_enter_over_a_draft_that_grew_past_its_deadline() {
            let body = M2.split_once('\n').unwrap().1;
            let mut missed = Vec::new();
            for (seat, number, log) in SLOW_SEATS {
                let records = records_of(log);
                let text = format!("📨 Message m{number} from command line\n{body}");
                let pasted = paste_point(&records, &text);
                let home = facade_base::test_support::TestFolder::new("codex-w264-slow-draft");
                let (messages, _) = messages();
                let deadline = Instant::now() + Duration::from_secs(10);
                let (mut actor, mut cli, settled) =
                    paste_after(&home, &messages, &records[..pasted], &text, deadline).await;
                tokio::time::pause();
                let (last, growing) = records[pasted..].split_last().unwrap();
                for record in growing {
                    replay(&mut actor, *record);
                    actor.type_next();
                    assert!(
                        actor.pending_delivery.is_none(),
                        "{seat}: no key over part of it"
                    );
                }
                assert!(
                    Instant::now() < deadline,
                    "{seat}: the draft grew before the deadline"
                );
                tokio::time::sleep_until(deadline + Duration::from_millis(100)).await;
                replay(&mut actor, *last);
                if !enter_follows(&mut actor).await {
                    missed.push(seat);
                    tokio::time::resume();
                    continue;
                }
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, b"\r");
                assert!(
                    settled.borrow().is_none(),
                    "{seat}: delivered once Codex shows it"
                );
                tokio::time::resume();
            }
            assert!(
                missed.is_empty(),
                "no Enter over the whole draft: {missed:?}"
            );
        }

        // MSG-55. The slow seat finishes drawing after the initial deadline and both grace periods.
        // The sender still waits for the transfer allowance set at paste start.
        #[tokio::test]
        async fn msg_55_a_waiting_send_is_delivered_after_its_draft_grew_past_its_deadline() {
            let body = M2.split_once('\n').unwrap().1;
            let (seat, number, log) = SLOW_SEATS[0];
            let records = records_of(log);
            let text = format!("📨 Message m{number} from command line\n{body}");
            let pasted = paste_point(&records, &text);
            let home = facade_base::test_support::TestFolder::new("codex-w264-slow-send");
            let (messages, _) = messages();
            let deadline = Instant::now() + Duration::from_secs(10);
            let (mut actor, mut cli, settled, kept) =
                paste_numbered(&home, &messages, &records[..pasted], &text, deadline).await;
            tokio::time::pause();
            let backstop = tokio::spawn({
                let messages = messages.clone();
                let mut settled = settled.clone();
                async move {
                    messages
                        .settle_by_deadline(kept, &mut settled, deadline)
                        .await
                }
            });
            let (last, growing) = records[pasted..].split_last().unwrap();
            for record in growing {
                replay(&mut actor, *record);
                actor.type_next();
                assert!(
                    actor.pending_delivery.is_none(),
                    "{seat}: no key over part of it"
                );
            }
            assert!(
                Instant::now() < deadline,
                "{seat}: the draft grew before the deadline"
            );
            let graces = RESPONSE_GRACE * 2;
            tokio::time::sleep_until(deadline + graces + Duration::from_millis(250)).await;
            assert!(
                settled.borrow().is_none(),
                "{seat}: the backstop waits for the moved deadline"
            );

            replay(&mut actor, *last);
            assert!(
                enter_follows(&mut actor).await,
                "{seat}: Enter over the whole draft"
            );
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            // Restore this seat's actual recorded prompt and neighboring lines, which
            // differ from the prompt in the separate Windows L25 recording.
            let mut original = facade_screen::Screen::new(120, 30, 0);
            for output in records[..pasted].iter().flatten() {
                original.feed(output);
            }
            let previous = crate::runtime::agent::reading::visible(&original);
            let empty = synchronized(&format!(
                "\x1b[2J\x1b[H{}",
                previous.trim_end().replace('\n', "\r\n")
            ));
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            actor.type_next();
            tokio::time::advance(Duration::from_millis(200)).await;
            actor.type_next();
            assert!(was_delivered(&settled), "{seat}: delivered");
            backstop.await.unwrap();
        }
    }

    /// Checks that Devin's startup redraws do not trigger an input probe.
    mod devin_moved_probe {
        use super::*;

        /// Devin's idle frame before the probe, the probe space's echo, and the last frame: a late
        /// startup line has pushed the input two rows down, where the Backspace brought the hint
        /// back.
        const IDLE: usize = 16;
        const ECHO: usize = 17;
        const BACK: usize = 29;

        /// The Windows console journal of Devin 3000.15.14 (a79, build d803c7b39), from its start
        /// at 200×50. The test folder, the hook's path and the account's plan are replaced with
        /// equal-width text.
        fn journal() -> Vec<Option<&'static [u8]>> {
            let log: &'static [u8] = include_bytes!(
                "../../../../../drivers/tests/cases/devin/agent/devin-moved-probe.log"
            );
            let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
            let mut records = Vec::new();
            while !bytes.is_empty() {
                let (head, tail) =
                    bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
                bytes = &tail[1..];
                if head == b"sync_end" {
                    records.push(None);
                    continue;
                }
                let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                    .unwrap()
                    .parse()
                    .unwrap();
                let (output, tail) = bytes.split_at(size);
                bytes = tail.strip_prefix(b"\n").unwrap();
                records.push(Some(output));
            }
            records
        }

        fn replay(actor: &mut Actor, record: Option<&[u8]>) {
            match record {
                Some(bytes) => {
                    let event = actor.terminal.replay_read(bytes);
                    actor.take_terminal(event);
                }
                None => actor.end_sync(),
            }
        }

        #[tokio::test]
        async fn msg_33_devin_startup_redraws_do_not_trigger_a_probe() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("devin-moved-probe");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 200, 50).await;
            for record in &records[..=IDLE] {
                replay(&mut actor, *record);
                read_queued_input(&mut actor, &mut cli).await;
            }
            assert!(records[ECHO].is_some());
            for record in &records[IDLE + 1..=BACK] {
                replay(&mut actor, *record);
                actor.type_next();
                assert!(actor.pending_delivery.is_none());
                assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
            }
            let settled = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(20),
            );
            // The first character goes once the input was still for 200 ms (MSG-33).
            until_offered(&mut actor).await;
            let header = actor
                .pending_delivery
                .as_ref()
                .expect("first character")
                .write
                .clone();
            assert!(header == b"a" || header == b"\x1b[200~a\x1b[201~");
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &header);
            assert!(settled.borrow().is_none());
        }
    }

    /// Checks that Kiro's startup redraws on Windows do not trigger an input probe.
    mod kiro_windows_probe {
        use super::*;

        /// Kiro's last idle frame before the probe, the probe space's echo, and Kiro's cursor move
        /// after the echo.
        const IDLE: usize = 753;
        const ECHO: usize = 758;
        const CURSOR_MOVE: usize = 759;

        /// The Windows console journal of Kiro CLI V3 (a10, build ae3afa990), from its start at
        /// 120×30 to the two reads after the probe space's echo, each read with its original
        /// boundary. The test folder in its status bar is replaced with equal-width text.
        fn journal() -> Vec<&'static [u8]> {
            let log: &'static [u8] = include_bytes!(
                "../../../../../drivers/tests/cases/kiro-cli/agent/kiro-windows-probe.log"
            );
            let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
            let mut records = Vec::new();
            while !bytes.is_empty() {
                let (head, tail) =
                    bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
                let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                    .unwrap()
                    .parse()
                    .unwrap();
                let (output, tail) = tail[1..].split_at(size);
                bytes = tail.strip_prefix(b"\n").unwrap();
                records.push(output);
            }
            assert_eq!(records.len(), 761);
            records
        }

        fn replay(actor: &mut Actor, bytes: &[u8]) {
            let event = actor.terminal.replay_read(bytes);
            actor.take_terminal(event);
        }

        #[tokio::test]
        async fn msg_33_kiro_startup_redraws_do_not_trigger_a_probe() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("kiro-windows-probe");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                test_actor_sized(&home, &messages, "kiro-cli", 120, 30).await;
            // As for a CLI that Facade Framework started, as it started this one.
            actor.untouched_input = true;
            actor.before_input_box = true;
            for record in &records[..=IDLE] {
                replay(&mut actor, record);
                read_queued_input(&mut actor, &mut cli).await;
            }
            assert!(!records[ECHO].is_empty());
            for record in &records[IDLE + 1..=CURSOR_MOVE] {
                replay(&mut actor, record);
                actor.type_next();
                assert!(actor.pending_delivery.is_none());
                assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"");
            }
            let settled = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(20),
            );
            // The first character goes once the input was still for 200 ms (MSG-33).
            until_offered(&mut actor).await;
            let header = actor
                .pending_delivery
                .as_ref()
                .expect("first character")
                .write
                .clone();
            assert!(header == b"a" || header == b"\x1b[200~a\x1b[201~");
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &header);
            assert!(settled.borrow().is_none());
        }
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
    async fn devin_confirms_an_enter_while_the_working_hint_is_visible() {
        let home = facade_base::test_support::TestFolder::new("actor-devin-working-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
        actor.links.shared.record.lock().unwrap().status.state = ManagedAgentState::Working;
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

    /// Checks delivery confirmation as Devin finishes a synchronized update.
    mod devin_m121 {
        use super::*;

        const M121: &str = "📨 Message m121 from command line · no reply address: answer in your terminal\n\
            perf-many-50-12: reply with the single word ok";
        /// The journal's record that draws m121's draft, and the first record after its Enter.
        const DRAFT: usize = 163;
        const ENTER_AFTER: usize = 166;
        /// The display timeout inside Devin's first update after the Enter, the composer row it
        /// paints after that timeout, and the end of the same update.
        const TIMEOUT: usize = 171;
        const COMPOSER: usize = 172;
        const CLOSE: usize = 173;

        /// The Windows console L50 journal of Devin 3000.15.14 (a18, signed build 31da8cb63), from
        /// its start at 120×30. The hook path's user folder is replaced with equal-width text.
        fn journal() -> Vec<Option<&'static [u8]>> {
            let log: &'static [u8] =
                include_bytes!("../../../../../drivers/tests/cases/devin/agent/devin-m121.log");
            let mut bytes = log.strip_prefix(b"facade screen log\n").unwrap();
            let mut records = Vec::new();
            while !bytes.is_empty() {
                let (head, tail) =
                    bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
                bytes = &tail[1..];
                if head == b"sync_end" {
                    records.push(None);
                    continue;
                }
                let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                    .unwrap()
                    .parse()
                    .unwrap();
                let (output, tail) = bytes.split_at(size);
                bytes = tail.strip_prefix(b"\n").unwrap();
                records.push(Some(output));
            }
            assert_eq!(records.len(), 210);
            assert!(records[TIMEOUT].is_none());
            records
        }

        fn replay(actor: &mut Actor, record: Option<&[u8]>) {
            match record {
                Some(bytes) => {
                    let event = actor.terminal.replay_read(bytes);
                    actor.take_terminal(event);
                }
                None => actor.end_sync(),
            }
        }

        /// Replays the journal up to m121's draft, pastes m121, replays its draft and writes the
        /// Enter.
        async fn entered(
            home: &Path,
            messages: &Messages,
            records: &[Option<&[u8]>],
        ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
            let (mut actor, mut cli) = test_actor_sized(home, messages, "devin", 120, 30).await;
            for record in &records[..DRAFT] {
                replay(&mut actor, *record);
                read_queued_input(&mut actor, &mut cli).await;
            }
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

            let (kept, settled) = post_new(messages, message(0, "a1"));
            actor
                .take_input(
                    Input::Message(MessageTyping::new(
                        M121.into(),
                        number(&kept),
                        Instant::now() + Duration::from_secs(20),
                        Submission {
                            text: M121.into(),
                            sender: Sender::person(),
                        },
                    )),
                    actor.run,
                )
                .unwrap();
            until_offered(&mut actor).await;
            let bytes = actor.pending_delivery.as_ref().unwrap().write.clone();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &bytes);
            replay_header(&mut actor, &mut cli, '📨').await;
            for record in &records[DRAFT..ENTER_AFTER] {
                replay(&mut actor, *record);
            }
            assert!(actor.typist.owns_draft(), "{}", shown(&actor));
            advance_delivery(&mut actor, 200).await;
            assert_eq!(pending_delivery_bytes(&actor), 1, "Enter over the draft");
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            (actor, cli, settled)
        }

        // MSG-35 and TERM-57. Devin's first update after the Enter clears the composer and echoes
        // the prompt. The display timeout comes before Devin paints its native submission hint,
        // "Guide Devin while it works", in the composer row and closes the same update.
        #[tokio::test]
        async fn devin_m121_confirms_at_the_close_of_the_timed_out_update() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("devin-m121-replay");
            let (messages, _) = messages();
            let (mut actor, _cli, settled) = entered(&home, &messages, &records).await;
            for record in &records[ENTER_AFTER..CLOSE] {
                replay(&mut actor, *record);
            }
            assert!(settled.borrow().is_none(), "not before the update closes");
            replay(&mut actor, records[CLOSE]);
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&settled));
        }

        // MSG-35. Text that Devin draws after the cursor at the start of its emptied composer is no
        // draft: other words there confirm the message as its own hint does.
        #[tokio::test]
        async fn msg_35_devin_m121_other_text_at_the_start_of_the_emptied_composer_confirms() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("devin-m121-other-text");
            let (messages, _) = messages();
            let (mut actor, _cli, settled) = entered(&home, &messages, &records).await;
            let hint = b"Guide Devin while it works";
            let composer = records[COMPOSER].unwrap();
            let at = composer
                .windows(hint.len())
                .position(|window| window == hint)
                .unwrap();
            let other = [
                &composer[..at],
                b"Guide Devin while it waits",
                &composer[at + hint.len()..],
            ]
            .concat();
            for (index, record) in records.iter().enumerate().take(CLOSE + 1).skip(ENTER_AFTER) {
                let record = if index == COMPOSER {
                    Some(other.as_slice())
                } else {
                    *record
                };
                replay(&mut actor, record);
            }
            assert!(was_delivered(&settled));
        }
    }

    /// Checks when OpenCode confirms a folded paste and releases the next message.
    mod m129 {
        use super::*;

        const M129: &str = "📨 Message m129 from command line · no reply address: answer in your terminal\n\
            perf-busy-50-30\ncount from 1 to 300, one number per line, no tools";
        const END_SYNC: &[u8] = b"\x1b[?2026l";

        /// The signed Windows L50 journal through m129's first submitted frame, starting at its
        /// blank 120×30 checkpoint. The workspace label is replaced with equal-width text.
        fn journal() -> [Option<&'static [u8]>; 27] {
            let mut bytes = include_bytes!(
                "../../../../../drivers/tests/cases/opencode/agent/opencode-m129.log"
            )
            .strip_prefix(b"facade screen log\n")
            .unwrap();
            let records = std::array::from_fn(|_| {
                let (head, tail) =
                    bytes.split_at(bytes.iter().position(|&byte| byte == b'\n').unwrap());
                bytes = &tail[1..];
                if head == b"sync_end" {
                    return None;
                }
                let size = std::str::from_utf8(head.strip_prefix(b"output ").unwrap())
                    .unwrap()
                    .parse()
                    .unwrap();
                let (output, tail) = bytes.split_at(size);
                bytes = tail.strip_prefix(b"\n").unwrap();
                Some(output)
            });
            assert!(bytes.is_empty());
            records
        }

        fn replay_read(actor: &mut Actor, bytes: &[u8]) {
            let event = actor.terminal.replay_read(bytes);
            actor.take_terminal(event);
        }

        async fn enter_ready(
            home: &Path,
            messages: &Messages,
            records: &[Option<&[u8]>; 27],
        ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
            let (mut actor, mut cli) = test_actor_sized(home, messages, "opencode", 120, 30).await;
            for record in &records[..17] {
                match record {
                    Some(bytes) => replay_read(&mut actor, bytes),
                    None => actor.end_sync(),
                }
                read_queued_input(&mut actor, &mut cli).await;
            }
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);

            let (kept, settled) = post_new(messages, message(0, "a1"));
            actor
                .take_input(
                    Input::Message(MessageTyping::new(
                        M129.into(),
                        number(&kept),
                        Instant::now() + Duration::from_secs(20),
                        Submission {
                            text: M129.into(),
                            sender: Sender::person(),
                        },
                    )),
                    actor.run,
                )
                .unwrap();
            until_offered(&mut actor).await;
            let bytes = actor.pending_delivery.as_ref().unwrap().write.clone();
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, &bytes);
            replay_header(&mut actor, &mut cli, '📨').await;
            // OpenCode replaced the paste, its symbol too, with its label: the screen moved after
            // the paste, and Enter follows once it is still, whatever it shows (MSG-36).
            replay_read(&mut actor, records[17].unwrap());
            until_offered(&mut actor).await;
            assert!(settled.borrow().is_none());
            assert_eq!(
                pending_delivery_bytes(&actor),
                1,
                "Enter over the paste marker"
            );
            (actor, cli, settled)
        }

        async fn replay_through_open_clear(
            actor: &mut Actor,
            cli: &mut TestCli,
            records: &[Option<&[u8]>; 27],
        ) {
            issue_delivery(actor).await;
            expect_cli_input(cli, b"\r");
            for record in &records[18..25] {
                replay_read(actor, record.unwrap());
            }
            assert!(actor.screen().screen().is_drawing());
        }

        // MSG-35 and TERM-57. The timeout split the cleared composer from its restored cursor.
        #[tokio::test]
        async fn m129_confirms_after_the_native_close_and_releases_the_next_message() {
            let records = journal();
            for keep_timeout in [true, false] {
                let home = facade_base::test_support::TestFolder::new("opencode-m129-replay");
                let (messages, _) = messages();
                let (mut actor, mut cli, first) = enter_ready(&home, &messages, &records).await;
                let next = queue_a_message(
                    &mut actor,
                    &messages,
                    Instant::now() + Duration::from_secs(20),
                );
                replay_through_open_clear(&mut actor, &mut cli, &records).await;
                assert!(records[25].is_none());
                if keep_timeout {
                    actor.end_sync();
                }
                // Records 18–23 already report working before the open update in record 24.
                assert!(actor.state.native_working() && was_delivered(&first));
                assert!(next.borrow().is_none());
                if !keep_timeout {
                    assert!(actor.pending_delivery.is_none());
                }

                replay_read(&mut actor, records[26].unwrap());
                advance_delivery(&mut actor, 200).await;
                assert!(was_delivered(&first), "timeout present: {keep_timeout}");
                actor.type_next();
                issue_delivery(&mut actor).await;
                send_body(&mut actor, &mut cli, &synchronized("\x1b[25;6Ha")).await;
                expect_cli_input(&mut cli, BODY);
                read_output(
                    &mut actor,
                    &mut cli,
                    synchronized("\x1b[25;6Ha message \x1b[25;16H").as_bytes(),
                )
                .await;
                write_automatic_submission(&mut actor, &mut cli).await;
                read_output(
                    &mut actor,
                    &mut cli,
                    synchronized("\x1b[25;6H\x1b[10X").as_bytes(),
                )
                .await;
                advance_delivery(&mut actor, 200).await;
                assert!(was_delivered(&next));
            }
        }

        // MSG-35 and TERM-57. A later display timeout leaves the earlier native proof intact.
        #[tokio::test]
        async fn m129_a_native_turn_before_a_timed_out_update_stays_confirmed() {
            let records = journal();
            let r26_open = records[26].unwrap().strip_suffix(END_SYNC).unwrap();
            let report = b"\x1b]7501;state=working:app=opencode\x1b\\".as_slice();
            for (name, after) in [
                ("nothing", Vec::new()),
                ("close", END_SYNC.to_vec()),
                ("report then close", [report, END_SYNC].concat()),
                (
                    "new update without close",
                    b"\x1b[?2026h\x1b[1;1H\x1b[?2026l".to_vec(),
                ),
            ] {
                let home = facade_base::test_support::TestFolder::new("opencode-m129-whole-frame");
                let (messages, _) = messages();
                let (mut actor, mut cli, settled) = enter_ready(&home, &messages, &records).await;
                replay_through_open_clear(&mut actor, &mut cli, &records).await;
                assert!(
                    actor.state.native_working() && was_delivered(&settled),
                    "{name}"
                );
                replay_read(&mut actor, r26_open);
                actor.end_sync();
                advance_delivery(&mut actor, 200).await;
                assert!(was_delivered(&settled), "{name}");
                if !after.is_empty() {
                    replay_read(&mut actor, &after);
                }
                assert!(was_delivered(&settled), "{name}");
            }
        }

        #[tokio::test]
        async fn m129_a_timed_out_repaint_before_enter_cannot_confirm_it() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("opencode-m129-before-enter");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = enter_ready(&home, &messages, &records).await;

            // This output reached the PTY after the actor sampled its ready prefix, before Enter
            // issued.
            actor.pending_delivery.as_mut().unwrap().read_through =
                Some(actor.terminal.output_position());
            let open = b"\x1b[?2026h\x1b[?25l\x1b[17;27H\x1b[19X";
            cli.write_output(open).unwrap();
            actor.terminal.wait_for_queued_output(open.len()).await;
            let before = actor.terminal.written();
            read_buffered_frames(&mut actor, open.len()).await;
            assert!(!actor.delivery_can_issue());
            actor.end_sync();
            advance_delivery(&mut actor, 500).await;
            assert!(!actor.delivery_can_issue());
            assert_eq!(actor.terminal.written(), before);
            read_output(&mut actor, &mut cli, b"\x1b[17;27H\x1b[?25h\x1b[?2026l").await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
            assert!(settled.borrow().is_none());
        }

        #[tokio::test]
        async fn m129_a_restored_draft_displaces_the_timed_out_clear() {
            let records = journal();
            let home = facade_base::test_support::TestFolder::new("opencode-m129-restored-draft");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = enter_ready(&home, &messages, &records).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            // Isolate restoration from the native acknowledgement in records 18–23.
            replay_read(&mut actor, records[24].unwrap());
            actor.end_sync();
            let restored = synchronized("\x1b[25;6H📨[Pasted ~3 lines]\x1b[25;23H");
            replay_read(
                &mut actor,
                &[records[26].unwrap(), restored.as_bytes()].concat(),
            );
            advance_delivery(&mut actor, 201).await;
            // MSG-37. This label moved from row 17 to row 25. The old site is no longer
            // occupied. Neither its disappearance nor the reappearing fold confirms delivery.
            assert!(
                shown(&actor)
                    .lines()
                    .nth(24)
                    .unwrap()
                    .contains("📨[Pasted ~3 lines]")
            );
            assert!(actor.pending_delivery.is_none());
            assert!(settled.borrow().is_none());
        }
    }
}
