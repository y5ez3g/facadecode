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

pub(super) struct PendingKeyWrite {
    write: Vec<u8>,
    pub(super) deadline: Instant,
    read_through: Option<u64>,
}

impl PendingKeyWrite {
    pub(super) fn terminal_input(&mut self) -> CheckedInput<'_> {
        CheckedInput::StartKey {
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
            Input::Typed(typing) => {
                // SEC-4. A confirmation key now could submit what the call types.
                self.readiness.stop_answering();
                self.typist.push(typing);
            }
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
        let escape = if self.holds_console_escape() {
            facade_base::terminal::KeyRecord::ESCAPE.press_len()
        } else {
            0
        };
        let used = self.terminal.queued()
            + escape
            + self.deferred_replies.len()
            + self.typist.held_bytes()
            + self
                .pending_key_write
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
        if self.holds_console_escape() {
            // A call must not get ahead of the person's pending key (TERM-17).
            self.typist_at = self.person.pending_escape_deadline();
            return;
        }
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
        let native_wait = self.state.reported_wait();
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
        if let Some(deadline) = step.start_key_deadline {
            self.pending_key_write = Some(PendingKeyWrite {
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

    pub(super) fn key_write_can_issue(&mut self) -> bool {
        if self.pending_key_write.is_none() || self.quiet || self.state.reported_wait().is_some() {
            return false;
        }
        if !self.terminal_ready() {
            return false;
        }
        let reading = self.read_screen_input();
        self.readiness.key_write_matches(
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
pub(super) mod tests {
    //! Tests message input (first symbol, paste and Enter) and text and keys from typing calls.
    //!
    //! Tests when the typist can confirm message delivery after sending Enter (MSG-35).

    use std::path::Path;
    use std::time::Duration;

    use facade_base::key_input::{PASTE_END, PASTE_START};
    use facade_base::model::agent::ManagedAgentState;
    use facade_base::model::message::{DeliveryFailure, DeliveryStatus, Sender, TextWritten};
    use facade_base::process::ProcessState;
    use facade_base::terminal::TestCli;
    use tokio::sync::{oneshot, watch};

    use super::*;
    use crate::runtime::agent::actor::replay::{Record, feed, recorded_output, records};
    #[cfg(windows)]
    use crate::runtime::agent::actor::tests::MENU;
    use crate::runtime::agent::actor::tests::{
        BLOCKED, BODY, CLAUDE_PLAIN_HINT, DraftInput, HEADER, Harness, IDLE, advance_delivery,
        after_quiet, answered, assert_delivered, assert_unconfirmed_paste,
        deliver_once_after_the_person, draft_after_its_hold, draw_input, expect_cli_input,
        hold_clock, home, issue_delivery, issue_message, message_settled, next_input_or_output,
        pending_delivery_bytes, pending_paste, pending_paste_in, person_enter, plain_claude_frame,
        queue_a_message, queue_test_delivery, reach_receipt_deadline, read_buffered_frames,
        read_output, read_queued_input, read_to, receive_delivery, record, send_body, shown,
        started_claude, synchronized, test_actor, test_actor_for, test_actor_sized, until_offered,
        waiting_for_the_paste_frame, was_delivered, write_automatic_submission,
        write_composer_keys, write_input, write_person_bytes,
    };
    use crate::runtime::agent::person::{Enter, PersonKeys};
    use crate::runtime::agent::state::Viewing;
    use crate::runtime::agent::terminal::{TerminalEvent, TerminalWait};
    use crate::runtime::agent::typist::{MessageTyping, Typing};
    use crate::runtime::agent::{AgentCommand, FIRST_RUN, ScreenStart, Submission};
    use crate::runtime::test_support::ledger::{
        DELIVERY_LIMIT, Messages, RESPONSE_GRACE, Settled, message, messages, number, post_new,
    };

    // MSG-33. Journals made before split pastes lack the intermediate echo. Add
    // just that frame at the recorded insertion point and replay the rest unchanged.
    async fn replay_header(actor: &mut Actor, cli: &mut TestCli, first: char) {
        let (col, row) = actor.screen().screen().cursor();
        let frame = synchronized(&format!("\x1b[K{first}\x1b[{};{}H", row + 1, col + 1));
        feed(actor, Record::Output(frame.as_bytes()));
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

    async fn replay_output(actor: &mut Actor, cli: &mut TestCli, frames: &[&[u8]]) {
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
                key_records: false,
            }),
            messages.delivery_handle(),
        );
        for bytes in &frames[..begins] {
            feed(&mut actor, Record::Output(bytes));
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
        replay_output(&mut actor, &mut cli, &frames[begins..]).await;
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

    /// MSG-33, MSG-39, TERM-16. A shell inside Qwen Code has the keyboard. A focus report cannot
    /// bring back the cursor, but the person and a typing call must still reach the shell.
    #[tokio::test(start_paused = true)]
    async fn msg_33_before_typing_leaves_the_keyboard_to_the_shell() {
        let home = home("shell-input");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "qwen").await;
        let (_clock, _task) = hold_clock();
        feed(&mut actor, Record::Output(b"\x1b[?25lshell\r\n$ ab"));
        let deadline = Instant::now() + DELIVERY_LIMIT;
        let settled = receive_delivery(&mut actor, &messages, deadline, "📨 Message m1\nhello");
        advance_delivery(&mut actor, 200).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\x1b[I");
        advance_delivery(&mut actor, 500).await;
        actor
            .take_input(Input::Raw(b"c".to_vec()), FIRST_RUN)
            .unwrap();
        let attached = read_queued_input(&mut actor, &mut cli).await;
        let call = Typing::text("d".into(), false, Sender::person()).unwrap();
        actor.take_input(Input::Typed(call), FIRST_RUN).unwrap();
        let typed = read_queued_input(&mut actor, &mut cli).await;
        assert_eq!((attached, typed), (b"c".to_vec(), b"d".to_vec()));
        tokio::time::advance(deadline - Instant::now()).await;
        actor.type_next();
        let result = settled.borrow();
        let Some(Settled::Withdrawn(message)) = result.as_ref() else {
            panic!("expected the unwritten message back at its deadline, got {result:?}");
        };
        assert_eq!(message.delivery.reason, Some(DeliveryFailure::InputUnknown));
        assert_eq!(message.delivery.text_written, TextWritten::None);
        assert_eq!(message.delivery.enter_written, Some(false));
        assert_eq!(actor.terminal.written(), 5);
        assert!(actor.pending_delivery.is_none());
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
        send_body(&mut actor, &mut cli, &frame("a")).await;
        expect_cli_input(&mut cli, BODY);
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

    #[test]
    fn a_submission_intent_waits_for_reading_and_can_be_revoked_before_issue() {
        for check in [
            unwritten_enter as fn(),
            unwritten_first_character,
            super::super::keys::tests::draft_or_menu_before_issue,
            super::super::output::tests::queued_block_before_paste,
            super::super::output::tests::blocked_symbol_and_enter,
            crate::runtime::agent::typist::tests::symbol_before_draft_or_dialog,
        ] {
            check();
        }
    }

    #[tokio::main(flavor = "multi_thread")]
    async fn unwritten_enter() {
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

    #[tokio::main(flavor = "current_thread")]
    async fn unwritten_first_character() {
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
    /// press of Shift+Enter, two records of 18 bytes (MSG-33). So a text of 28,339 lines of one
    /// character, 1,048,555 bytes with its paste brackets, fits the 1 MiB that may wait, and one
    /// more line never does: it is refused, not queued (TERM-17). The same text goes to a CLI that
    /// takes it as it is.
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
        for (count, bytes) in [(30_000, 1_110_012), (28_340, 1_048_592)] {
            let refused = codex.type_call(lines(count)).await.err();
            assert!(
                matches!(refused, Some(InputRejection::TooLarge(taken)) if taken == bytes),
                "{count} lines: {refused:?}"
            );
        }
        assert!(codex.type_call(lines(28_339)).await.is_ok());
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

    #[cfg(windows)]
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

    #[cfg(windows)]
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

    #[tokio::main(flavor = "current_thread")]
    pub(in crate::runtime::agent::actor) async fn frames_around_person_enter() {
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

    #[tokio::main(flavor = "current_thread")]
    pub(in crate::runtime::agent::actor) async fn the_earlier_draft_cannot_confirm_the_next_one(
        source: DraftInput,
        same_write: bool,
    ) {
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

    // The tests over one CLI's recordings are in that CLI's folder.
    facade_drivers::agent_tests!(delivery);
}
