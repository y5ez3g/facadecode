//! Logs the CLI's output before parsing it. Passes reports and complete frames to the actor's other
//! components in the order the CLI produced them.

use facade_base::model::agent::WaitKind;
use facade_base::model::terminal::InputState;
use facade_screen::{CursorRowWrites, FeedEvent, ParsedOutput, StatusEvent};
use tokio::time::Instant;

use super::delivery::{interrupt_enters, observe_delivery_interaction, settle_answers};
#[cfg(feature = "perf")]
use super::keys::KeyEcho;
use super::{Actor, MAX_DRAIN_BYTES, SCREEN_STATUS_DELAY, log};
use crate::runtime::agent::card::Showed;
use crate::runtime::agent::enter::{EnterFrame, SentEnters, TypedLine};
use crate::runtime::agent::reading::InputReading;
use crate::runtime::agent::screen::Frames;
use crate::runtime::agent::terminal::{Terminal, TerminalEvent};
use crate::runtime::agent::typist::input_gate::InputGate;
use crate::runtime::agent::typist::{DeliveryWrite, Typist};

impl Actor {
    /// Queues the CLI's replies to terminal queries, dropping a batch that does not fit.
    pub(super) fn queue_replies(&mut self, replies: Vec<u8>) {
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

    pub(super) fn release_replies(&mut self) {
        if !self.deferred_replies.is_empty() && self.person.pending_escape_deadline().is_none() {
            let replies = std::mem::take(&mut self.deferred_replies);
            self.terminal.push_input(&replies);
        }
    }

    /// What the terminal did.
    pub(super) fn take_terminal(&mut self, event: TerminalEvent) {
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
                    self.screen_mut().mark_input_boundary();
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
                    "Could not write to agent {}'s terminal: {err}.",
                    self.id
                ));
            }
        }
    }

    pub(super) fn confirm_input_drained(&mut self) {
        // Replies awaiting classification can still follow a tail sent before handover ends.
        if self.terminal.queued() == 0
            && let Some(reply) = self.quieting.take()
        {
            let _ = reply.send(());
        }
    }

    pub(super) fn terminal_read_failed(&mut self, error: std::io::Error) {
        if self.terminal.is_open() {
            self.terminal.detach();
        }
        self.stop_input(&format!(
            "Could not read from agent {}'s terminal: {error}.",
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

    pub(super) fn apply_output(&mut self) {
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
            self.screen_mut().mark_input_boundary();
        }
        let (fed, drew_input) = self.feed_cli_output(&output);
        self.observe_input_view(received);
        let screen = self.screen().screen();
        if self.undrawn.is_some()
            && screen.output_frame_complete()
            && !screen.awaiting_sync_end()
            && !crate::runtime::agent::reading::visible(screen)
                .trim()
                .is_empty()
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

    fn follow_output(&mut self) {
        // A quiet agent starts and types nothing more: the next daemon does.
        if self.quiet {
            return;
        }
        if self.readiness.is_under_way()
            && (self.state.native_working() || self.typist.owns_draft())
        {
            self.readiness.stop_answering();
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
        let observes_enter = self.sent_enters.watch_frames(&self.terminal);
        let state_changed = &mut self.state_changed;
        let escape_pending = self.person.lone_escape();
        let keys = &self.person.text;
        let (typed_line, quiet) = (&mut self.typed_line, self.quiet);
        let card = &mut self.card;
        let (state, gate, typist, sent_enters, terminal) = (
            &mut self.state,
            &mut self.input_gate,
            &mut self.typist,
            &mut self.sent_enters,
            &mut self.terminal,
        );
        let mut drew_input = None;
        let mut observe = |event: FeedEvent<'_>, frames: &Frames| match event {
            FeedEvent::Status {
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
                    interrupt_enters(typist, sent_enters, terminal, evidence);
                }
            }
            FeedEvent::Frame(screen, terminal_writes) => {
                let whole = !screen.is_drawing() && !screen.awaiting_sync_end();
                let watch = gate.blocks_delivery()
                    || typist.reads_input()
                    || observes_enter
                    || before_next
                    || state.watches_question_composer();
                if watch {
                    let frame_closed = screen.synchronized_update_deadline().is_none();
                    let frame_follows_write = screen.frame_follows_input_boundary();
                    let complete = frame_closed && frame_follows_write;
                    let frame = frames.of(screen);
                    let reading = InputReading::at(cli, ended, None, &frame, keys);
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
                        sent_enters,
                        terminal,
                        state.native_wait(),
                        &reading,
                        (writes, redrawn, frame_follows_write, whole),
                    );
                    if !gate.blocks_delivery() && (observes_enter || before_next) {
                        let frame = EnterFrame {
                            writes,
                            after_paste,
                            empty_at: (after_enter && writes == CursorRowWrites::Current)
                                .then_some(position),
                            before_next,
                            message_in_input: typist.message_in_input(),
                        };
                        sent_enters.observe(&reading, frame);
                    }
                }
                // MSG-60. The card reads the message box of each complete frame that no
                // synchronized update may still change, and says a line by the same frames. It
                // reads after the gate, which this frame can open.
                let mut showed = Showed::Nothing;
                if whole && card.reads(typist.stored.is_some(), typed_line.is_some()) {
                    let question = gate.blocked()
                        || state.native_wait().is_some()
                        || InputReading::at(cli, ended, None, &frames.of(screen), keys)
                            .info
                            .state
                            == InputState::Interaction;
                    showed = card.frame(
                        typist.stored.as_ref(),
                        &frames.of(screen),
                        typed_line.is_some(),
                        question,
                    );
                    TypedLine::saw(typed_line, &showed);
                }
                if !quiet
                    && whole
                    && let Some(said) = TypedLine::follow(
                        typed_line,
                        typist.occupies_input(),
                        escape_pending,
                        &showed,
                    )
                {
                    state.said(said);
                    *state_changed = true;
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

    /// The replies and status the screen found in output.
    fn take_parsed(&mut self, fed: ParsedOutput) {
        if fed.title_change.is_some() {
            self.record_title();
        }
        self.queue_replies(fed.query_replies);
        self.state_changed |= !fed.status.is_empty();
        if self.cli.is_some() {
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
    pub(super) fn feed_own(&mut self, bytes: &[u8]) {
        let fed = self.screen_mut().feed(bytes);
        if fed.title_change.is_some() {
            self.record_title();
        }
        self.viewers.show(&fed);
        self.screen_mut().checkpoint_if_due();
    }

    /// The CLI did not end its synchronized update in time: the log ends it at the same point.
    pub(super) fn end_sync(&mut self) {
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
                &mut self.sent_enters,
                &mut self.terminal,
                self.state.native_wait(),
                &reading,
                (writes, menu_redrawn, frame_follows_write, whole),
            );
        }
        let before_next = self.terminal.output_between_submissions();
        let observes_enter = self.sent_enters.watch_frames(&self.terminal);
        if !self.input_gate.blocks_delivery() && (observes_enter || before_next) {
            let frame = EnterFrame {
                writes,
                after_paste: self.terminal.output_follows_paste(),
                empty_at: (drew_input && self.terminal.output_follows_first_submission())
                    .then(|| self.terminal.output_position()),
                before_next,
                message_in_input: self.typist.message_in_input(),
            };
            self.sent_enters.observe(&reading, frame);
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
                self.typed_line.is_some(),
                question,
            );
            TypedLine::saw(&mut self.typed_line, &showed);
        }
        if whole
            && !self.quiet
            && let Some(said) = TypedLine::follow(
                &mut self.typed_line,
                self.typist.occupies_input(),
                self.person.lone_escape(),
                &showed,
            )
        {
            self.state.said(said);
            self.state_changed = true;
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

    pub(super) fn record_title(&mut self) {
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
    pub(super) fn read_unread_output(&mut self) -> usize {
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
}

fn observe_gate_frame(
    gate: &mut InputGate,
    typist: &mut Typist,
    sent_enters: &mut SentEnters,
    terminal: &mut Terminal,
    native_wait: Option<WaitKind>,
    reading: &InputReading,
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
        interrupt_enters(typist, sent_enters, terminal, redrawn.then_some(read_start));
        return;
    }
    if input_was_written {
        gate.frame(state, native_wait);
    } else if whole && native_wait.is_none() {
        gate.ordinary_screen(state);
    }
}

#[cfg(test)]
mod tests {
    //! MSG-30, MSG-59. A reply belongs to the question the person could see.

    use std::path::Path;
    use std::time::Duration;

    use facade_base::api_v1::daemon::InputStep;
    use facade_base::model::agent::ManagedAgentState;
    use facade_base::model::error::Reason;
    use facade_base::model::message::{DeliveryFailure, Sender, TextWritten};
    use facade_base::model::terminal::TerminalColors;
    use facade_base::system::{SYSTEM, System};
    use facade_base::terminal::TestCli;
    use tokio::sync::{oneshot, watch};

    use super::*;
    use crate::runtime::agent::actor::Begins;
    use crate::runtime::agent::actor::tests::{
        BLOCKED, BODY, DraftInput, HEADER, IDLE, MENU, actor_with_cli, advance_delivery,
        after_quiet, assert_unconfirmed_paste, claude_trust_frame, draft_after_its_hold,
        draw_input, expect_cli_input, hold_clock, issue_delivery, next_input_or_output, next_run,
        pending_delivery_bytes, pending_paste, person_enter, plain_claude_frame, press,
        queue_a_message, reach_receipt_deadline, read_output, read_queued_input, read_to,
        receive_delivery, synchronized, test_actor, test_actor_for, test_actor_sized, type_after,
        until_offered, waiting_for_the_paste_frame, waiting_for_the_paste_frame_in, was_delivered,
        write_automatic_submission, write_composer_keys, write_input, write_person_bytes,
    };
    use crate::runtime::agent::state::{Kept, StateTracker, Viewing};
    use crate::runtime::agent::terminal::TerminalWait;
    use crate::runtime::agent::typist::{MessageTyping, Typing, TypingAnswer};
    use crate::runtime::agent::{
        AgentCommand, Input, InputRejection, MAX_INPUT_BYTES, ScreenStart, Submission,
    };
    use crate::runtime::test_support::ledger::{
        Messages, Settled, message, messages, number, post_new,
    };

    /// MSG-30. A question after the paste holds Enter until it ends, and Enter waits for the box's
    /// rows to be still for 200 ms (MSG-34).
    #[tokio::test]
    async fn msg_30_after_a_question_before_enter_the_box_rows_must_be_still() {
        let (keep, held) = hold_clock();
        for wait in [MENU.as_bytes(), PERMISSION] {
            let home = facade_base::test_support::TestFolder::new("before-enter");
            let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
            expect_cli_input(&mut cli, BODY);
            draw_input(&mut actor, "a message");
            advance_delivery(&mut actor, 150).await;
            read_output(&mut actor, &mut cli, wait).await;
            advance_delivery(&mut actor, 500).await;
            assert!(settled.borrow().is_none());
            assert_eq!(pending_delivery_bytes(&actor), 0);
            write_person_bytes(&mut actor, &mut cli, b"1").await;
            read_output(&mut actor, &mut cli, IDLE.as_bytes()).await;
            draw_input(&mut actor, "a message");
            actor.type_next();
            if wait == MENU.as_bytes() {
                // The menu took the box's rows: they must be still for 200 ms again.
                advance_delivery(&mut actor, 199).await;
                assert_eq!(pending_delivery_bytes(&actor), 0);
                advance_delivery(&mut actor, 1).await;
            }
            // A native question left the box's rows alone, and they were still long enough.
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            assert_eq!(pending_delivery_bytes(&actor), 0);
        }
        drop(keep);
        held.await.unwrap();
    }

    /// The person presses `keys` in an attached terminal, one after another.
    async fn person_presses(actor: &mut Actor, cli: &mut TestCli, keys: &str) {
        for key in keys.bytes() {
            if key == b'\r' {
                person_enter(actor, cli).await;
            } else {
                write_person_bytes(actor, cli, &[key]).await;
            }
        }
    }

    /// The message in the box gets no Enter of its own by its deadline, and says so.
    async fn expect_no_enter(actor: &mut Actor, settled: &watch::Receiver<Option<Settled>>) {
        let written = actor.terminal.written();
        for ms in [250, 1_000, 31_000] {
            advance_delivery(actor, ms).await;
            assert_eq!(pending_delivery_bytes(actor), 0);
        }
        assert_unconfirmed_paste(settled, false);
        assert_eq!(actor.terminal.written(), written);
    }

    /// MSG-30, MSG-34, MSG-39. The person answers questions with a plain Enter in an attached
    /// terminal, over a message that waits for its own. The answers prove nothing and hold nothing
    /// back: once no question is open the message gets its one Enter, and the box shown without it
    /// then confirms it.
    #[tokio::test]
    async fn msg_39_an_enter_that_answers_a_question_leaves_the_message_its_own() {
        let (keep, held) = hold_clock();
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let empty = synchronized(&plain_claude_frame("", ""));
        let menu = synchronized(MENU);
        let next = menu.replace("Accessing workspace", "Another workspace");
        let report = std::str::from_utf8(PERMISSION).unwrap();
        let ordinary = format!("{IDLE}{draft}");
        let (menu, next, ordinary) = (menu.as_str(), next.as_str(), ordinary.as_str());
        for (answers, after) in [
            (vec![(menu, "\r")], ordinary),
            (vec![(menu, "\r"), (next, "\r")], ordinary),
            // The menu shows what the Space did before the Enter.
            (vec![(menu, " "), (menu, "\r")], ordinary),
            (vec![(report, "\r")], ordinary),
            // The box showed all along, and the CLI draws nothing as the wait ends.
            (vec![(report, "\r")], IDLE),
        ] {
            let home = facade_base::test_support::TestFolder::new("enter-answers");
            let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
            expect_cli_input(&mut cli, BODY);
            read_output(&mut actor, &mut cli, draft.as_bytes()).await;
            let written = actor.terminal.written();
            for (question, key) in &answers {
                read_output(&mut actor, &mut cli, question.as_bytes()).await;
                advance_delivery(&mut actor, 500).await;
                assert_eq!(pending_delivery_bytes(&actor), 0);
                person_presses(&mut actor, &mut cli, key).await;
            }
            read_output(&mut actor, &mut cli, after.as_bytes()).await;
            if answers[0].0 != report {
                // The menu took the box's rows: they must be still for 200 ms again.
                advance_delivery(&mut actor, 199).await;
                assert_eq!(pending_delivery_bytes(&actor), 0);
            }
            advance_delivery(&mut actor, 210).await;
            assert!(settled.borrow().is_none());
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            advance_delivery(&mut actor, 3_000).await;
            assert_eq!(pending_delivery_bytes(&actor), 0);
            let keys = answers.len() as u64;
            assert_eq!(actor.terminal.written(), written + keys + 1);
            assert!(settled.borrow().is_none());
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            advance_delivery(&mut actor, 200).await;
            assert!(was_delivered(&settled));
        }
        drop(keep);
        held.await.unwrap();
    }

    /// MSG-39. A key whose bytes come in two packets is one key, so it answers the question alone
    /// and the message keeps its Enter.
    #[tokio::test]
    async fn msg_39_an_answer_that_comes_in_two_packets_is_one_key() {
        let home = facade_base::test_support::TestFolder::new("answer-in-two-packets");
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        expect_cli_input(&mut cli, BODY);
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        read_output(&mut actor, &mut cli, PERMISSION).await;
        advance_delivery(&mut actor, 500).await;
        for packet in ["\x1b", "[B"] {
            actor.take_keys(Instant::now(), packet.into(), false);
        }
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, b"\x1b[B");
        read_output(&mut actor, &mut cli, format!("{IDLE}{draft}").as_bytes()).await;
        advance_delivery(&mut actor, 210).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        assert!(settled.borrow().is_none());
    }

    /// MSG-39. A key answers a question only if the question was open in all that the CLI had
    /// written when the key went to it. A key that went after the question closed is in the box,
    /// though what the actor had read by then still showed the question: the message gets no Enter.
    #[tokio::test]
    async fn msg_39_a_key_that_went_after_the_question_closed_stops_the_submission() {
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let ordinary = format!("{IDLE}{draft}");
        let menu = synchronized(MENU);
        for question in [menu.as_bytes(), PERMISSION] {
            for (key, shown) in [
                ("\r", "a message"),
                ("x", "a messagex"),
                ("\x7f", "a messag"),
            ] {
                let home = facade_base::test_support::TestFolder::new("key-after-question");
                let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
                expect_cli_input(&mut cli, BODY);
                read_output(&mut actor, &mut cli, draft.as_bytes()).await;
                read_output(&mut actor, &mut cli, question).await;
                advance_delivery(&mut actor, 500).await;
                let end = actor.terminal.output_position() + ordinary.len() as u64;
                cli.write_output(ordinary.as_bytes()).unwrap();
                actor.terminal.wait_for_queued_output(ordinary.len()).await;
                person_presses(&mut actor, &mut cli, key).await;
                read_to(&mut actor, end).await;
                let shown = synchronized(&plain_claude_frame(shown, ""));
                read_output(&mut actor, &mut cli, shown.as_bytes()).await;
                expect_no_enter(&mut actor, &settled).await;
            }
        }
    }

    /// MSG-39. A question closed after two keys, and nothing it drew tells that it took the first.
    /// It may have taken that one alone, with the other in the box: the message gets its Enter only
    /// where the box shows it whole and nothing else.
    #[tokio::test]
    async fn msg_39_after_two_keys_for_one_question_the_box_tells() {
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let menu = synchronized(MENU);
        for question in [menu.as_bytes(), PERMISSION] {
            for (keys, shown) in [
                ("1x", "a messagex"),
                ("\rx", "a messagex"),
                ("\r\x7f", "a messag"),
                // The second Enter sent the message.
                ("\r\r", ""),
                // A folded paste does not show whether the box holds a key.
                ("x\r", "[Pasted text #1 +3 lines]"),
                ("\r\r", "a message"),
                ("x\r", "a message"),
            ] {
                let home = facade_base::test_support::TestFolder::new("two-keys");
                let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
                expect_cli_input(&mut cli, BODY);
                read_output(&mut actor, &mut cli, draft.as_bytes()).await;
                read_output(&mut actor, &mut cli, question).await;
                advance_delivery(&mut actor, 500).await;
                person_presses(&mut actor, &mut cli, keys).await;
                let after = synchronized(&plain_claude_frame(shown, ""));
                read_output(&mut actor, &mut cli, format!("{IDLE}{after}").as_bytes()).await;
                if shown == "a message" {
                    advance_delivery(&mut actor, 210).await;
                    issue_delivery(&mut actor).await;
                    expect_cli_input(&mut cli, b"\r");
                    assert!(settled.borrow().is_none());
                } else {
                    expect_no_enter(&mut actor, &settled).await;
                }
            }
        }
    }

    /// MSG-30, MSG-59. Controls in a message being typed read as a dialog: a message whose last
    /// rows hold a row of key hints gets no Enter once it is in the box, stays there and fails as
    /// `submission_unconfirmed` at its deadline.
    #[tokio::test]
    async fn msg_30_controls_in_the_message_being_typed_read_as_a_dialog() {
        let home = facade_base::test_support::TestFolder::new("quoted-controls");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let text = "📨 Message m1 from command line\nIt shows\n ❯ 1. Yes\n   2. No\n\nEnter to confirm · Esc to cancel";
        // The box's text between Claude Code's rules, with the cursor after it.
        let frame = |s: &str| {
            let body = s.replace('\n', "\r\n  ");
            format!("\x1b[?2004h\x1b[2J\x1b[H────────\r\n❯ {body}\x1b7\r\n────────\x1b8")
        };
        read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        actor.type_next();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        read_output(&mut actor, &mut cli, frame("📨").as_bytes()).await;
        actor.type_next();
        issue_delivery(&mut actor).await;
        let body = text.trim_start_matches('📨').replace('\n', "\r");
        expect_cli_input(&mut cli, format!("\x1b[200~{body} \x1b[201~").as_bytes());
        read_output(&mut actor, &mut cli, frame(text).as_bytes()).await;
        let written = actor.terminal.written();
        assert!(actor.delivery_blocked());
        advance_delivery(&mut actor, 500).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        assert!(settled.borrow().is_none());
        advance_delivery(&mut actor, 30_000).await;
        let receipt = settled.borrow();
        let Some(Settled::Kept(message)) = receipt.as_ref() else {
            panic!("{receipt:?}");
        };
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
        assert_eq!(message.delivery.text_written, TextWritten::Full);
        assert_eq!(message.delivery.enter_written, Some(false));
        // The message stays in the box: nothing more goes to the terminal, neither Enter nor an
        // erase.
        assert_eq!(actor.terminal.written(), written);
    }

    /// MSG-33, MSG-36. OpenCode draws the left border on every row, so two trailing blank lines can
    /// look like an empty box below the message. The test replays two versions of the message from
    /// recorded OpenCode screens. One retains both final line breaks. The other omits them, as the
    /// typist does on Windows.
    #[tokio::test]
    async fn msg_36_opencode_takes_a_message_that_ends_in_line_breaks() {
        let cases = std::fs::read("../drivers/tests/cases/opencode/input_box.json").unwrap();
        let cases: Vec<serde_json::Value> = serde_json::from_slice(&cases).unwrap();
        let field = |name: &str| cases[0][name].as_str().unwrap();
        // The cursor's row and column, counted from 1.
        let frame = |name: &str, row: u16, column: u16| {
            let rows = field(name).replace('\n', "\r\n");
            synchronized(&format!(
                "\x1b[?2004h\x1b[2J\x1b[H{rows}\x1b[{row};{column}H"
            ))
        };
        let empty = frame("before", 8, 6);
        for whole in [frame("newline", 11, 6), frame("now", 9, 54)] {
            let home = facade_base::test_support::TestFolder::new("opencode-final-breaks");
            let (messages, _) = messages();
            let (mut actor, mut cli) =
                test_actor_sized(&home, &messages, "opencode", 128, 35).await;
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            let (kept, settled) = post_new(&messages, message(0, "a1"));
            actor.typist.deliver(MessageTyping::new(
                field("text").into(),
                number(&kept),
                Instant::now() + Duration::from_secs(30),
                Submission {
                    text: field("text").into(),
                    sender: Sender::person(),
                },
            ));
            for shown in [frame("first", 8, 8), whole] {
                until_offered(&mut actor).await;
                let bytes = actor.pending_delivery.as_ref().unwrap().write.clone();
                issue_delivery(&mut actor).await;
                expect_cli_input(&mut cli, &bytes);
                read_output(&mut actor, &mut cli, shown.as_bytes()).await;
            }
            write_automatic_submission(&mut actor, &mut cli).await;
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            actor.type_next();
            assert!(was_delivered(&settled));
        }
    }

    // MSG-30. A new answer takes its turn while the complete body stays in place.
    #[tokio::test]
    async fn msg_30_an_answer_can_pass_a_draft_waiting_for_a_question() {
        let (keep, held) = hold_clock();
        for wait in [MENU.as_bytes(), PERMISSION] {
            let home = facade_base::test_support::TestFolder::new("new-answer");
            let (mut actor, mut cli, _settled) = waiting_for_the_paste_frame(&home).await;
            expect_cli_input(&mut cli, BODY);
            draw_input(&mut actor, "a message");
            advance_delivery(&mut actor, 150).await;
            read_output(&mut actor, &mut cli, wait).await;
            let (answer, mut result) = Typing::keys(&["Enter".into()]).unwrap().with_answer();
            actor.take_input(Input::Typed(answer), actor.run).unwrap();
            assert_eq!(actor.terminal.queued(), 1);
            write_input(&mut actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
            expect_cli_input(&mut cli, b"\r");
            actor.type_next();
            result.try_recv().unwrap().unwrap();
            read_output(&mut actor, &mut cli, IDLE.as_bytes()).await;
            draw_input(&mut actor, "a message");
            advance_delivery(&mut actor, 199).await;
            assert_eq!(pending_delivery_bytes(&actor), 0);
            advance_delivery(&mut actor, 1).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            advance_delivery(&mut actor, 500).await;
            assert_eq!(pending_delivery_bytes(&actor), 0);
            assert_eq!(actor.terminal.queued(), 0);
        }
        drop(keep);
        held.await.unwrap();
    }

    /// `press_keys` answers a question over a message that waits for its Enter. The answer is
    /// queued, and the terminal has yet to take it.
    async fn answer_on_its_way(
        home: &Path,
        messages: &Messages,
    ) -> (
        Actor,
        TestCli,
        watch::Receiver<Option<Settled>>,
        TypingAnswer,
    ) {
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame_in(home, messages).await;
        expect_cli_input(&mut cli, BODY);
        draw_input(&mut actor, "a message");
        advance_delivery(&mut actor, 150).await;
        read_output(&mut actor, &mut cli, PERMISSION).await;
        let (answer, result) = Typing::keys(&["Enter".into()]).unwrap().with_answer();
        actor.take_input(Input::Typed(answer), actor.run).unwrap();
        assert_eq!(actor.terminal.queued(), 1);
        (actor, cli, settled, result)
    }

    /// MSG-30, MSG-37. An answer's write is its call's, not the message's under the question. While
    /// the terminal has yet to take it, a step settles neither. The call then ends as its write
    /// does.
    #[tokio::test]
    async fn msg_37_a_step_for_a_message_leaves_an_answer_on_its_way_to_its_call() {
        for fails in [true, false] {
            let home = facade_base::test_support::TestFolder::new("answer-on-its-way");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled, mut result) =
                answer_on_its_way(&home, &messages).await;
            // Each message that comes has the typist take a step.
            for _ in 0..2 {
                let deadline = Instant::now() + Duration::from_secs(20);
                receive_delivery(&mut actor, &messages, deadline, "another message");
            }
            assert_eq!(actor.terminal.queued(), 1);
            assert!(result.try_recv().is_err(), "nothing of the answer went");
            assert!(
                settled.borrow().is_none(),
                "the message waits for its Enter"
            );
            if fails {
                let written = actor.terminal.written();
                let error = std::io::ErrorKind::BrokenPipe.into();
                actor.take_terminal(TerminalEvent::WriteFailed(error));
                let answer = result.try_recv().unwrap().unwrap_err();
                assert_eq!(answer.data.reason, Reason::Ended);
                assert_eq!(
                    answer.message,
                    "Could not write to agent a1's terminal: broken pipe. Nothing was typed."
                );
                assert_eq!(actor.terminal.written(), written);
                let receipt = settled.borrow();
                let Some(Settled::Kept(message)) = receipt.as_ref() else {
                    panic!("{receipt:?}");
                };
                assert_eq!(message.delivery.reason, Some(DeliveryFailure::Ended));
                assert_eq!(message.delivery.text_written, TextWritten::Full);
                assert_eq!(message.delivery.enter_written, Some(false));
                continue;
            }
            write_input(&mut actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
            expect_cli_input(&mut cli, b"\r");
            actor.type_next();
            result.try_recv().unwrap().unwrap();
            assert!(settled.borrow().is_none());
        }
    }

    /// MSG-30, MSG-37. The message's deadline passes while the terminal has yet to take the answer:
    /// the message reports its whole text and no Enter, and the answer stays its call's.
    #[tokio::test]
    async fn msg_37_a_deadline_before_an_answer_s_write_leaves_the_answer_to_its_call() {
        let home = facade_base::test_support::TestFolder::new("answer-after-deadline");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled, mut result) = answer_on_its_way(&home, &messages).await;
        let deadline = actor.typist.draft_deadline().unwrap();
        reach_receipt_deadline(&mut actor, deadline).await;
        assert_unconfirmed_paste(&settled, false);
        actor.type_next();
        assert!(result.try_recv().is_err(), "nothing of the answer went");
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, b"\r");
        actor.type_next();
        result.try_recv().unwrap().unwrap();
    }

    /// Follows the actor's own timer until it offers Enter. A quiet terminal brings no other
    /// wake-up.
    async fn wait_for_enter(actor: &mut Actor) {
        let start = Instant::now();
        actor.type_next();
        while pending_delivery_bytes(actor) == 0 {
            let wake = actor.typist_at.expect("the delivery has a timer");
            let end = wake.duration_since(start);
            assert!(end < Duration::from_secs(1), "Enter comes in {end:?}");
            let ms = wake.saturating_duration_since(Instant::now()).as_millis();
            advance_delivery(actor, ms as u64 + 1).await;
        }
    }

    // MSG-30. The pause after a pasted answer can be the last thing that happens.
    #[tokio::test]
    async fn msg_30_enter_follows_a_pasted_answer_without_more_output() {
        let home = facade_base::test_support::TestFolder::new("pasted-answer");
        let (mut actor, mut cli, _settled) = waiting_for_the_paste_frame(&home).await;
        expect_cli_input(&mut cli, BODY);
        draw_input(&mut actor, "a message");
        advance_delivery(&mut actor, 150).await;
        read_output(&mut actor, &mut cli, PERMISSION).await;
        let answer = Typing::text("1".into(), false, Sender::person()).unwrap();
        let answer = (Input::Typed(answer), &b"\x1b[200~1\x1b[201~"[..]);
        press(&mut actor, &mut cli, answer, Some(IDLE)).await;
        draw_input(&mut actor, "a message");
        wait_for_enter(&mut actor).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
    }

    /// MSG-33. A paste of `text` into this CLI. Where the rule has the whole paste go as key-down
    /// records, as Oh My Pi's does on Windows, the CLI reads those.
    fn pasted(cli_name: &str, text: &str) -> Vec<u8> {
        let paste = format!("\x1b[200~{text}\x1b[201~");
        let cli = crate::runtime::catalog::cli_if_valid(Some(cli_name)).unwrap();
        match facade_kernel::interface::typing::key_records(cli, SYSTEM == System::Windows) {
            Some(_) => facade_base::terminal::key_down_records(&paste),
            None => paste.into_bytes(),
        }
    }

    // MSG-30. Recorded in Oh My Pi. Its approval opens above the input and leaves the cursor there.
    // Only the CLI's report tells it. The folder and the figures are replaced, and the message
    // stands in the empty input.
    #[tokio::test]
    async fn msg_30_oh_my_pi_reports_an_approval_above_our_draft() {
        let home = facade_base::test_support::TestFolder::new("omp-approval");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "omp").await;
        let text = "📨 Message m1 from command line\nRun the tests.";
        let frame = |above: &str, draft: &str| {
            let draft = draft.replace('\n', "\r\n   ");
            synchronized(&format!(
                "\x1b[?2004h\x1b[2J\x1b[H{above} π > ◒ model > 📁 /work > ◫ 11K/? ⟲ ▶─────\r\n╰─ {draft}"
            ))
        };
        read_output(&mut actor, &mut cli, frame("", "").as_bytes()).await;
        let (kept, _receipt) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        actor.type_next();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, &pasted("omp", "📨"));
        read_output(&mut actor, &mut cli, frame("", "📨").as_bytes()).await;
        actor.type_next();
        issue_delivery(&mut actor).await;
        let body = text.trim_start_matches('📨').replace('\n', "\r");
        expect_cli_input(&mut cli, &pasted("omp", &format!("{body} ")));
        read_output(&mut actor, &mut cli, frame("", text).as_bytes()).await;
        advance_delivery(&mut actor, 150).await;
        let line = "─".repeat(78);
        let rows = [
            "Command: touch a.txt",
            "❯ Approve",
            "  Approve bash for this session",
            "  Deny",
        ];
        let mut above = format!("╭─ Allow tool: bash {}╮\r\n", "─".repeat(59));
        for row in rows {
            above += &format!("│ {row:<77}│\r\n");
        }
        above += &format!(
            "├{line}┤\r\n│ ↑/↓ choose · ⏎ select · Ctrl+⏎/Ctrl+Q approve · ⎋ deny · Ctrl+O details · t… │\r\n\
             ╰{line}╯\r\n"
        );
        let asks = "\x1b]7501;state=blocked:kind=permission:app=omp\x07".to_owned();
        let asks = asks + &frame(&above, text);
        read_output(&mut actor, &mut cli, asks.as_bytes()).await;
        advance_delivery(&mut actor, 500).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        let works = "\x1b]7501;state=working:app=omp\x07".to_owned() + &frame("", text);
        read_output(&mut actor, &mut cli, works.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
    }

    /// MSG-36. A question after the paste that leaves the box empty when it goes took the message
    /// with it: no Enter follows, not even once the message shows again, as a person's keys no
    /// longer wait by then. The deadline leaves the message unconfirmed.
    #[tokio::test]
    async fn msg_36_a_box_read_empty_after_the_paste_takes_no_enter() {
        let home = facade_base::test_support::TestFolder::new("empty-before-enter");
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        expect_cli_input(&mut cli, BODY);
        let draft = synchronized(&plain_claude_frame("a message", ""));
        let empty = synchronized(&plain_claude_frame("", ""));
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        read_output(&mut actor, &mut cli, MENU.as_bytes()).await;
        read_output(&mut actor, &mut cli, format!("{IDLE}{empty}").as_bytes()).await;
        advance_delivery(&mut actor, 250).await;
        assert_eq!(
            pending_delivery_bytes(&actor),
            0,
            "no Enter into the empty box"
        );
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        advance_delivery(&mut actor, 250).await;
        assert_eq!(
            pending_delivery_bytes(&actor),
            0,
            "nor once the message shows again"
        );
        advance_delivery(&mut actor, 31_000).await;
        assert_unconfirmed_paste(&settled, false);
    }

    /// A screen recorded from a CLI in `drivers/tests/cases/<rule>/input/<rule>.json`, with text
    /// written at its cursor.
    fn recorded(rule: &str, label: &str, draft: &str) -> String {
        let data =
            std::fs::read(format!("../drivers/tests/cases/{rule}/input/{rule}.json")).unwrap();
        let cases: Vec<serde_json::Value> = serde_json::from_slice(&data).unwrap();
        let case = cases.iter().find(|c| c["label"] == label).unwrap();
        let mut frame = String::from("\x1b[?2004h\x1b[2J");
        for (i, row) in case["rows"].as_array().unwrap().iter().enumerate() {
            frame.push_str(&format!(
                "\x1b[{};1H{}",
                i + 1,
                row["cells"].as_str().unwrap()
            ));
        }
        let [x, y] = ["x", "y"].map(|at| case["cursor"][at].as_u64().unwrap() + 1);
        frame.push_str(&format!("\x1b[{y};{x}H\x1b[?25h{draft}"));
        synchronized(&frame)
    }

    /// MSG-30, MSG-34. OpenCode draws its permission question in the box's place with the box's
    /// left border, so that a row of it looks like the box: the question is read, and Enter waits
    /// until it closed and the box shows the message again.
    #[tokio::test]
    async fn msg_30_a_question_drawn_like_the_box_holds_enter() {
        let home = facade_base::test_support::TestFolder::new("box-like-question");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "opencode", 120, 40).await;
        let working = |draft| recorded("opencode", "opencode-2.1.4/working", draft);
        read_output(&mut actor, &mut cli, working("").as_bytes()).await;
        let text = "📨 Message m1 from command line\nhello";
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        read_output(&mut actor, &mut cli, working("📨").as_bytes()).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(
            &mut cli,
            b"\x1b[200~ Message m1 from command line\rhello \x1b[201~",
        );
        let pasted = working("📨[Pasted ~2 lines]");
        read_output(&mut actor, &mut cli, pasted.as_bytes()).await;
        advance_delivery(&mut actor, 80).await;
        let question = recorded("opencode", "opencode-2.1.4/permission", "");
        read_output(&mut actor, &mut cli, question.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        advance_delivery(&mut actor, 500).await;
        assert!(actor.delivery_blocked());
        assert_eq!(pending_delivery_bytes(&actor), 0);
        assert!(settled.borrow().is_none());
        // The question closed and the box shows the message again: Enter goes once it stood still.
        read_output(&mut actor, &mut cli, pasted.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, working("").as_bytes()).await;
        actor.type_next();
        assert!(was_delivered(&settled));
    }

    /// MSG-30. One complete frame puts a menu in the box's place with the box's own lower edge,
    /// under an older message, while the message waits for Enter: the menu is read and holds Enter.
    #[tokio::test]
    async fn msg_30_a_menu_with_the_box_s_lower_edge_holds_enter() {
        const OLDER: &str = "📨 Message m0 from Bob\r\n";
        let home = facade_base::test_support::TestFolder::new("box-edge-menu");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let text = "📨 Message m1 from command line\nhello";
        let frame = |s: &str| {
            let body = s.replace('\n', " │\r\n│   ");
            format!(
                "\x1b[?2004h\x1b[2J\x1b[H{OLDER}╭────────╮\r\n│ ❯ {body}\x1b7 │\r\n╰────────╯\x1b8"
            )
        };
        read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        actor.type_next();
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        read_output(&mut actor, &mut cli, frame("📨").as_bytes()).await;
        actor.type_next();
        issue_delivery(&mut actor).await;
        let body = text.trim_start_matches('📨').replace('\n', "\r");
        expect_cli_input(&mut cli, format!("\x1b[200~{body} \x1b[201~").as_bytes());
        read_output(&mut actor, &mut cli, frame(text).as_bytes()).await;
        advance_delivery(&mut actor, 80).await;
        let menu = format!(
            "\x1b[?2004h\x1b[2J\x1b[H{OLDER}╭────────╮\r\n  Allow this action?\r\n  1. Yes\r\n   2. No\r\n  Enter to confirm · Esc to cancel\r\n╰────────╯\x1b[4;3H"
        );
        read_output(&mut actor, &mut cli, menu.as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        advance_delivery(&mut actor, 500).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        assert!(settled.borrow().is_none());
    }

    /// MSG-36. A question after the paste that the person answers, after which the box the symbol
    /// showed in shows only the CLI's hint, took the message with it: no Enter goes into the hint,
    /// and the deadline leaves the message unconfirmed.
    #[tokio::test]
    async fn msg_36_a_box_showing_only_a_hint_after_a_question_takes_no_enter() {
        let home = facade_base::test_support::TestFolder::new("hint-before-enter");
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame(&home).await;
        expect_cli_input(&mut cli, BODY);
        draw_input(&mut actor, "a message");
        advance_delivery(&mut actor, 80).await;
        read_output(&mut actor, &mut cli, MENU.as_bytes()).await;
        assert!(actor.delivery_blocked());
        write_person_bytes(&mut actor, &mut cli, b"1").await;
        let hint = synchronized(&format!(
            "\x1b[?25h{}",
            plain_claude_frame("", "Try \"fix lint errors\"")
        ));
        read_output(&mut actor, &mut cli, hint.as_bytes()).await;
        advance_delivery(&mut actor, 250).await;
        assert_eq!(
            pending_delivery_bytes(&actor),
            0,
            "no Enter into the box that shows only a hint"
        );
        advance_delivery(&mut actor, 31_000).await;
        assert_unconfirmed_paste(&settled, false);
    }

    /// MSG-34, MSG-36. OpenCode folds the message into a label after its symbol, and the cursor is
    /// hidden: the box the symbol showed in still shows the message's symbol, so the message did
    /// not get lost there and gets its Enter.
    #[tokio::test]
    async fn msg_36_a_message_folded_after_its_symbol_with_the_cursor_hidden_takes_its_enter() {
        let home = facade_base::test_support::TestFolder::new("folded-hidden-cursor");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "opencode", 120, 40).await;
        let working = |draft| recorded("opencode", "opencode-2.1.4/working", draft);
        read_output(&mut actor, &mut cli, working("").as_bytes()).await;
        let text = "📨 Message m1 from command line\nhello";
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        read_output(&mut actor, &mut cli, working("📨").as_bytes()).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(
            &mut cli,
            b"\x1b[200~ Message m1 from command line\rhello \x1b[201~",
        );
        let folded = working("📨[Pasted ~2 lines]\x1b[?25l");
        read_output(&mut actor, &mut cli, folded.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, working("").as_bytes()).await;
        actor.type_next();
        assert!(was_delivered(&settled));
    }

    /// MSG-35. Qoder is already reporting work at Enter, so only the screen can confirm delivery.
    /// The original hint confirms it even though both the hint and the message contain "your
    /// message".
    #[tokio::test]
    async fn msg_35_the_hint_shown_before_a_message_confirms_it_while_the_cli_works() {
        let home = facade_base::test_support::TestFolder::new("hint-like-the-message");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "qoder").await;
        let rule = "─".repeat(80);
        // Qoder draws the hint and what is typed in a color, and hides the cursor.
        let working = |input: &str| {
            synchronized(&format!(
                "\x1b[?2004h\x1b[?25l\x1b[2J\x1b[H\r\n ⠸ Generating... (esc to cancel, 2s)\r\n{rule}\r\n \
                 \x1b[35m*\x1b[39m \x1b[36m{input}\x1b[39m\r\n{rule}\r\n Model · ctx 0%\x1b[4;4H"
            ))
        };
        let hint = working("  Type your message or @path/to/file");
        read_output(&mut actor, &mut cli, b"\x1b]7501;state=working\x07").await;
        read_output(&mut actor, &mut cli, hint.as_bytes()).await;
        let text = "📨 Message m1 from command line\nIs your message ready?";
        let (kept, settled) = post_new(&messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.into(),
            number(&kept),
            Instant::now() + Duration::from_secs(30),
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        ));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        read_output(&mut actor, &mut cli, working("📨").as_bytes()).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(
            &mut cli,
            b"\x1b[200~ Message m1 from command line\rIs your message ready? \x1b[201~",
        );
        let shown = working("📨 Message m1 from command line\r\n   Is your message ready?");
        read_output(&mut actor, &mut cli, shown.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, shown.as_bytes()).await;
        actor.type_next();
        assert!(settled.borrow().is_none(), "the message is in the box");
        read_output(&mut actor, &mut cli, hint.as_bytes()).await;
        actor.type_next();
        assert!(was_delivered(&settled));
    }

    /// MSG-30, MSG-38. A permission screen that only the rule's status patterns recognize holds a
    /// message like a dialog, whether or not the CLI sent reports, and shows Waiting for you. The
    /// message goes once the composer is back.
    #[tokio::test]
    async fn msg_30_a_blocked_screen_holds_delivery_until_the_composer_returns() {
        const WORKING: &[u8] = b"\x1b]7501;state=working\x07";
        for report in [b"".as_slice(), WORKING] {
            let home = facade_base::test_support::TestFolder::new("blocked-screen");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_for(&home, &messages, "qoder").await;
            actor.state.shown_for_test();
            if !report.is_empty() {
                read_output(&mut actor, &mut cli, report).await;
            }
            let blocked = synchronized("\x1b[?2004h\x1b[2J\x1b[H Waiting for user confirmation...");
            read_output(&mut actor, &mut cli, blocked.as_bytes()).await;
            let reading = actor.read_screen_input();
            assert_eq!(reading.info.state, InputState::Interaction);
            assert_eq!(reading.wait_kind, Some(WaitKind::Permission));
            actor.read_screen_status();
            assert_eq!(
                actor.state.read(Instant::now(), Viewing::Unwatched).state,
                ManagedAgentState::WaitingForYou
            );
            let settled = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(20),
            );
            advance_delivery(&mut actor, 3_000).await;
            assert!(actor.delivery_blocked());
            assert_eq!(pending_delivery_bytes(&actor), 0);
            assert_eq!(actor.terminal.written(), 0, "nothing was typed");
            assert!(settled.borrow().is_none());

            let composer =
                synchronized("\x1b[2J\x1b[H conversation\r\n\r\n > \r\n status\x1b[3;4H");
            read_output(&mut actor, &mut cli, composer.as_bytes()).await;
            assert!(!actor.delivery_blocked());
            advance_delivery(&mut actor, 250).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");
        }
    }

    /// MSG-30. A complete ordinary frame ends a blocked screen's hold also where it wrote nothing
    /// on the cursor's row: the message goes, and the person's keys are no answer.
    #[tokio::test]
    async fn msg_30_an_ordinary_frame_ends_a_wait_whatever_rows_it_wrote() {
        let home = facade_base::test_support::TestFolder::new("blocked-other-row");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "qoder").await;
        actor.state.shown_for_test();
        let blocked = synchronized("\x1b[?2004h\x1b[2J\x1b[H Waiting for user confirmation...");
        read_output(&mut actor, &mut cli, blocked.as_bytes()).await;
        let settled = queue_a_message(
            &mut actor,
            &messages,
            Instant::now() + Duration::from_secs(20),
        );
        advance_delivery(&mut actor, 500).await;
        assert!(actor.delivery_blocked());

        let composer = synchronized("\x1b[1;1H > \x1b[K\x1b[2;4H");
        read_output(&mut actor, &mut cli, composer.as_bytes()).await;
        assert_ne!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        assert!(!actor.delivery_blocked());
        assert!(!actor.answering(actor.complete_input_state()));
        advance_delivery(&mut actor, 250).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");
        assert!(settled.borrow().is_none());
    }

    /// Qoder's permission screen, which only its status patterns recognize.
    fn blocked_screen() -> String {
        synchronized("\x1b[2J\x1b[H Waiting for user confirmation...")
    }

    /// Qoder's composer with `draft` in it and the cursor after it.
    fn blocked_screen_s_composer(draft: &str) -> String {
        let column = 4 + draft
            .chars()
            .map(|c| if c == '📨' { 2 } else { 1 })
            .sum::<usize>();
        synchronized(&format!(
            "\x1b[?2004h\x1b[2J\x1b[H conversation\r\n\r\n > {draft}\r\n status\x1b[3;{column}H"
        ))
    }

    /// A Qoder run whose composer is empty, with "a message" offered as far as its symbol.
    async fn offered_to_qoder(
        folder: &Path,
        messages: &Messages,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_for(folder, messages, "qoder").await;
        actor.state.shown_for_test();
        let empty = blocked_screen_s_composer("");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        let settled = queue_a_message(
            &mut actor,
            messages,
            Instant::now() + Duration::from_secs(20),
        );
        until_offered(&mut actor).await;
        assert!(actor.pending_delivery.is_some());
        (actor, cli, settled)
    }

    /// MSG-30. What is offered but not written yet is checked against the frame just read, with no
    /// step of the typist and no reading of the state in between.
    #[tokio::test]
    async fn msg_30_a_blocked_screen_revokes_an_offered_write_at_once() {
        let home = facade_base::test_support::TestFolder::new("blocked-offer");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = offered_to_qoder(&home, &messages).await;
        assert!(actor.delivery_can_issue());
        read_output(&mut actor, &mut cli, blocked_screen().as_bytes()).await;
        assert!(!actor.delivery_can_issue(), "the symbol");
        assert_eq!(actor.terminal.written(), 0);
        let empty = blocked_screen_s_composer("");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        advance_delivery(&mut actor, 250).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");

        let symbol = blocked_screen_s_composer("a");
        read_output(&mut actor, &mut cli, symbol.as_bytes()).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, BODY);
        let draft = blocked_screen_s_composer("a message");
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        advance_delivery(&mut actor, 201).await;
        assert_eq!(pending_delivery_bytes(&actor), 1);
        read_output(&mut actor, &mut cli, blocked_screen().as_bytes()).await;
        assert!(!actor.delivery_can_issue(), "Enter");
        advance_delivery(&mut actor, 1_000).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        // The person's answer goes on at once.
        assert!(!actor.paste_holds_keys());
        write_person_bytes(&mut actor, &mut cli, b"1").await;
        read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        advance_delivery(&mut actor, 250).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\r");
        assert!(settled.borrow().is_none());
    }

    /// MSG-30. A question or a blocked screen that comes and goes within one read counts as in two:
    /// after the symbol it ends the delivery, and nothing more is typed.
    #[tokio::test]
    async fn msg_30_a_wait_gone_within_one_read_still_ends_the_delivery() {
        let dialog = synchronized(
            "\x1b[2J\x1b[H Select one\r\n ❯ 1. Yes\r\n   2. No\r\n\r\n ↑/↓ navigate · Enter select · Esc back",
        );
        for wait in [dialog, blocked_screen()] {
            let home = facade_base::test_support::TestFolder::new("blocked-one-read");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = offered_to_qoder(&home, &messages).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");
            let written = actor.terminal.written();
            let output = format!("{wait}{}", blocked_screen_s_composer("a"));
            read_output(&mut actor, &mut cli, output.as_bytes()).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
            advance_delivery(&mut actor, 1_000).await;
            assert_partly_typed(&settled, DeliveryFailure::InteractionAfterWrite);
            assert_eq!(actor.terminal.written(), written);
        }
    }

    fn assert_partly_typed(settled: &watch::Receiver<Option<Settled>>, reason: DeliveryFailure) {
        let receipt = settled.borrow();
        let Some(Settled::Kept(message)) = receipt.as_ref() else {
            panic!("{receipt:?}");
        };
        assert_eq!(message.delivery.reason, Some(reason));
        assert_eq!(message.delivery.text_written, TextWritten::Partial);
        assert_eq!(message.delivery.enter_written, Some(false));
    }

    /// A Qoder run that took only the first part of a long message's text, with the rest of the
    /// text still to go.
    async fn partly_pasted_to_qoder(
        folder: &Path,
        messages: &Messages,
    ) -> (Actor, TestCli, watch::Receiver<Option<Settled>>) {
        let (mut actor, mut cli) = test_actor_for(folder, messages, "qoder").await;
        actor.state.shown_for_test();
        let empty = blocked_screen_s_composer("");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        let text = format!("📨{}", "x".repeat(6_000));
        let (kept, settled) = post_new(messages, message(0, "a1"));
        actor.typist.deliver(MessageTyping::new(
            text.clone(),
            number(&kept),
            Instant::now() + Duration::from_secs(60),
            Submission {
                text,
                sender: Sender::person(),
            },
        ));
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
        let before = actor.terminal.written();
        let symbol = blocked_screen_s_composer("📨");
        read_output(&mut actor, &mut cli, symbol.as_bytes()).await;
        issue_delivery(&mut actor).await;
        assert!(actor.terminal.has_tail());
        let written = actor.terminal.written();
        // The CLI takes what was written, so that the terminal has room again.
        let mut taken = vec![0; (written - before) as usize];
        let mut read = 0;
        while read < taken.len() {
            read += cli.read_input(&mut taken[read..]).unwrap();
        }
        (actor, cli, settled)
    }

    /// MSG-30, MSG-37. A blocked screen over a paste that the terminal took only in part ends the
    /// delivery. The rest of the text never goes, and the marker that closes the paste waits until
    /// the screen has gone.
    #[tokio::test]
    async fn msg_30_a_blocked_screen_stops_the_rest_of_a_paste() {
        let home = facade_base::test_support::TestFolder::new("blocked-tail");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = partly_pasted_to_qoder(&home, &messages).await;
        let written = actor.terminal.written();
        let symbol = blocked_screen_s_composer("📨");
        read_output(&mut actor, &mut cli, blocked_screen().as_bytes()).await;
        actor.type_next();
        assert_partly_typed(&settled, DeliveryFailure::SubmissionUnconfirmed);
        let held = tokio::time::timeout(
            Duration::from_millis(300),
            next_input_or_output(&mut actor, TerminalWait::ReadAndWrite),
        )
        .await;
        assert!(held.is_err(), "nothing is written over the blocked screen");
        assert_eq!(actor.terminal.written(), written);

        read_output(&mut actor, &mut cli, symbol.as_bytes()).await;
        expect_the_paste_closed(&mut actor, &mut cli).await;
    }

    /// MSG-30, MSG-37. A blocked screen or a dialog that comes and goes within one read ends a
    /// partly written paste too: only the marker that closes it follows.
    #[tokio::test]
    async fn msg_30_a_wait_gone_within_one_read_stops_the_rest_of_a_paste() {
        let dialog = synchronized(
            "\x1b[2J\x1b[H Select one\r\n ❯ 1. Yes\r\n   2. No\r\n\r\n ↑/↓ navigate · Enter select · Esc back",
        );
        for wait in [dialog, blocked_screen()] {
            let home = facade_base::test_support::TestFolder::new("blocked-tail-one-read");
            let (messages, _) = messages();
            let (mut actor, mut cli, settled) = partly_pasted_to_qoder(&home, &messages).await;
            let output = format!("{wait}{}", blocked_screen_s_composer("📨"));
            read_output(&mut actor, &mut cli, output.as_bytes()).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
            expect_the_paste_closed(&mut actor, &mut cli).await;
            assert_partly_typed(&settled, DeliveryFailure::SubmissionUnconfirmed);
            advance_delivery(&mut actor, 1_000).await;
            assert_eq!(pending_delivery_bytes(&actor), 0);
        }
    }

    /// MSG-38. The actor reads the output available when it first tries to write the next part of a
    /// paste and checks the input box again. If the box still accepts the write, another redraw
    /// must not delay it.
    #[tokio::test]
    async fn msg_38_a_cli_that_keeps_drawing_does_not_hold_the_rest_of_a_message() {
        let home = facade_base::test_support::TestFolder::new("drawing-tail");
        let (messages, _) = messages();
        let (mut actor, mut cli, _settled) = partly_pasted_to_qoder(&home, &messages).await;
        let written = actor.terminal.written();
        let frame = blocked_screen_s_composer("📨");
        for wrote in [false, true] {
            cli.write_output(frame.as_bytes()).unwrap();
            actor.terminal.wait_for_queued_output(frame.len()).await;
            let event = next_input_or_output(&mut actor, TerminalWait::ReadAndWrite).await;
            assert_eq!(matches!(event, TerminalEvent::Wrote), wrote);
            actor.take_terminal(event);
        }
        assert!(actor.terminal.written() > written);
    }

    /// MSG-37, MSG-42. The daemon hands over with part of a paste written, under a question or not.
    /// The rest of the text never goes. The marker that closes the paste goes at once, before the
    /// person's keys, whether they came before the handover or during it: the next daemon has
    /// neither.
    #[tokio::test]
    async fn msg_37_a_handover_closes_a_partly_written_paste_before_the_person_s_keys() {
        for (question, key_first) in [(true, false), (true, true), (false, false), (false, true)] {
            let home = facade_base::test_support::TestFolder::new("handover-tail");
            let (messages, _) = messages();
            let (mut actor, mut cli, _settled) = partly_pasted_to_qoder(&home, &messages).await;
            if question {
                read_output(&mut actor, &mut cli, blocked_screen().as_bytes()).await;
                actor.type_next();
            }
            let person = |actor: &mut Actor| {
                let run = actor.run;
                actor.take_input(Input::Raw(b"1".to_vec()), run).unwrap();
            };
            if key_first {
                person(&mut actor);
            }
            let (reply, mut quiet) = oneshot::channel();
            assert!(actor.take_command(AgentCommand::Quiesce { reply }).await);
            if !key_first {
                person(&mut actor);
            }
            assert!(quiet.try_recv().is_err(), "the marker has yet to go");
            let went = read_queued_input(&mut actor, &mut cli).await;
            assert_eq!(went, b"\x1b[201~1", "{question} {key_first}");
            quiet.try_recv().expect("nothing is left to write");
        }
    }

    /// The next write is the marker that closes the paste, and nothing is left to go after it.
    async fn expect_the_paste_closed(actor: &mut Actor, cli: &mut TestCli) {
        let event = tokio::time::timeout(
            Duration::from_secs(4),
            next_input_or_output(actor, TerminalWait::ReadAndWrite),
        )
        .await
        .expect("the paste is closed");
        assert!(matches!(event, TerminalEvent::Wrote));
        actor.take_terminal(event);
        expect_cli_input(cli, b"\x1b[201~");
        assert!(!actor.terminal.has_tail());
    }

    /// MSG-30, MSG-48. The wait is what the screen shows now, whatever the reports said: it goes
    /// with its screen, a report that withdraws the state does not end it, and a new one counts
    /// after reports.
    #[tokio::test]
    async fn msg_30_a_blocked_screen_is_read_anew_around_reports() {
        const REPORTS: [&[u8]; 3] = [
            b"\x1b]7501;state=working\x07",
            b"\x1b]7501;state=clear\x07",
            b"\x1b]7501;state=idle\x07",
        ];
        let home = facade_base::test_support::TestFolder::new("blocked-reports");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "qoder").await;
        let waits = |actor: &mut Actor| {
            actor.read_screen_status();
            actor.state.read(Instant::now(), Viewing::Unwatched).state
                == ManagedAgentState::WaitingForYou
        };
        let empty = blocked_screen_s_composer("");
        // The state reader itself read this one, before any report.
        read_output(&mut actor, &mut cli, blocked_screen().as_bytes()).await;
        assert!(waits(&mut actor));
        for report in REPORTS {
            read_output(&mut actor, &mut cli, report).await;
            assert!(
                actor.delivery_blocked(),
                "a report leaves the screen's wait"
            );
            assert!(waits(&mut actor));
            read_output(&mut actor, &mut cli, empty.as_bytes()).await;
            advance_delivery(&mut actor, 250).await;
            assert!(!actor.delivery_blocked(), "the wait went with its screen");
            assert!(!waits(&mut actor));
            read_output(&mut actor, &mut cli, blocked_screen().as_bytes()).await;
            assert!(actor.delivery_blocked(), "a new screen after a report");
            assert!(waits(&mut actor));
        }
    }

    /// MSG-28, MSG-54. Pi downloads its missing tools as it starts, with its input drawn and Idle
    /// reported, and an Enter then only puts the line back. No message is typed meanwhile: one
    /// whose deadline comes first fails with nothing typed, as `input_unknown` while no box is
    /// stored, and a later one goes once the tools are there.
    #[tokio::test]
    async fn msg_28_no_message_goes_in_while_pi_downloads_its_tools() {
        let home = facade_base::test_support::TestFolder::new("pi-downloads");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "pi", 120, 30).await;
        read_output(&mut actor, &mut cli, b"\x1b]7501;state=idle:app=pi\x1b\\").await;
        let downloads = recorded("pi", "pi-1.5.1/provisioning", "");
        // The recording holds no colors. Pi draws the notice dim.
        let notice = "fd not found. Downloading...";
        assert!(downloads.contains(notice));
        let downloads = downloads.replace(notice, &format!("\x1b[2m{notice}\x1b[22m"));
        read_output(&mut actor, &mut cli, downloads.as_bytes()).await;
        let deadline = Instant::now() + Duration::from_secs(20);
        let settled = queue_a_message(&mut actor, &messages, deadline);
        advance_delivery(&mut actor, 3_000).await;
        assert_eq!(pending_delivery_bytes(&actor), 0);
        assert!(settled.borrow().is_none());
        advance_delivery(&mut actor, 20_000).await;
        {
            let receipt = settled.borrow();
            let Some(Settled::Withdrawn(message)) = receipt.as_ref() else {
                panic!("{receipt:?}");
            };
            assert_eq!(message.delivery.reason, Some(DeliveryFailure::InputUnknown));
            assert_eq!(message.delivery.text_written, TextWritten::None);
        }
        assert_eq!(actor.terminal.written(), 0, "nothing was typed");

        let deadline = Instant::now() + Duration::from_secs(20);
        let _settled = queue_a_message(&mut actor, &messages, deadline);
        let done = "\x1b7\x1b[15;1H \x1b[2mfd installed to /work/bin/fd\x1b[22m\x1b8";
        read_output(&mut actor, &mut cli, synchronized(done).as_bytes()).await;
        advance_delivery(&mut actor, 250).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, b"\x1b[200~a\x1b[201~");
    }

    /// MSG-29, MSG-30. A CLI in its shell mode runs what it takes as a command. No message is typed
    /// there, with the mode's input empty or not, and the agent shows Waiting for you.
    #[tokio::test]
    async fn msg_30_no_message_goes_into_a_cli_in_its_shell_mode() {
        for (rule, size, rows) in [
            ("claude", "2.1.358-macos-125x30/shell", 30),
            ("claude", "2.1.358-macos-125x16/shell", 16),
            ("copilot", "1.0.125-macos-125/shell", 30),
            ("copilot", "1.0.125-macos-48/shell", 30),
            ("copilot", "1.0.125-macos-40/shell", 30),
            ("opencode", "2.5.1-macos-193/shell-sidebar", 30),
        ] {
            let cols = size.split_once("-macos-").unwrap().1;
            let cols = cols.split(['x', '/']).next().unwrap().parse().unwrap();
            for draft in ["", "-draft"] {
                let label = format!("{rule}-{size}{draft}");
                let home = facade_base::test_support::TestFolder::new("shell-mode");
                let (messages, _) = messages();
                let (mut actor, mut cli) =
                    test_actor_sized(&home, &messages, rule, cols, rows).await;
                actor.state.shown_for_test();
                let screen = recorded(rule, &label, "");
                read_output(&mut actor, &mut cli, screen.as_bytes()).await;
                actor.read_screen_status();
                assert_eq!(
                    actor.state.read(Instant::now(), Viewing::Unwatched).state,
                    ManagedAgentState::WaitingForYou,
                    "{label}"
                );
                let deadline = Instant::now() + Duration::from_secs(20);
                let settled = queue_a_message(&mut actor, &messages, deadline);
                advance_delivery(&mut actor, 3_000).await;
                assert_eq!(pending_delivery_bytes(&actor), 0, "{label}");
                advance_delivery(&mut actor, 20_000).await;
                assert_eq!(actor.terminal.written(), 0, "{label}");
                let receipt = settled.borrow();
                let Some(Settled::Withdrawn(message)) = receipt.as_ref() else {
                    panic!("{label}: {receipt:?}");
                };
                assert_eq!(
                    message.delivery.reason,
                    Some(DeliveryFailure::InputInteraction),
                    "{label}"
                );
            }
        }
    }

    /// DAPI-34, TERM-17. What has yet to go of a message keeps its room, at the most bytes its
    /// terminal takes for it, until the terminal has it, and counts once: typing that does not fit
    /// beside it is refused.
    #[tokio::test]
    async fn term_17_the_rest_of_a_message_keeps_its_room_until_the_terminal_has_it() {
        use facade_kernel::interface::typing::TypedInput::{Body, Paste, Submit, Symbol};
        let program = crate::runtime::catalog::cli_if_valid(Some("omp")).unwrap();
        for encoding in [
            None,
            facade_kernel::interface::typing::key_records(program, true),
        ] {
            let size = |input| facade_kernel::interface::typing::most_bytes(encoding, input);
            let used = |actor: &Actor| MAX_INPUT_BYTES - actor.room();
            let home = facade_base::test_support::TestFolder::new("room-for-the-rest");
            let (messages, _) = messages();
            let (mut actor, _cli) = test_actor_for(&home, &messages, "omp").await;
            actor.typist.set_typing(encoding);
            draw_input(&mut actor, "");
            let rest = "x".repeat(8_000);
            let deadline = Instant::now() + Duration::from_secs(60);
            receive_delivery(&mut actor, &messages, deadline, &format!("a{rest}"));
            // The paste ends in a space of its own.
            let body = format!("{rest} ");
            let left = size(Body(&body)) + size(Submit);
            assert_eq!(used(&actor), size(Symbol("a")) + left);

            issue_delivery(&mut actor).await;
            assert_eq!(actor.terminal.queued(), 0);
            assert_eq!(used(&actor), left, "the symbol alone went");
            // Typing that would fit beside an Enter alone, by half of the text that is left.
            let letter = size(Paste("xx")) - size(Paste("x"));
            let around = size(Paste("x")) - letter;
            let letters = (MAX_INPUT_BYTES - left / 2 - around) / letter;
            let text = "x".repeat(letters);
            let call = Typing::sequence(vec![InputStep::Text { text }]).unwrap();
            let refused = actor.take_input(Input::Typed(call), actor.run);
            assert!(matches!(refused, Err(InputRejection::Backpressured(_))));

            draw_input(&mut actor, "a");
            until_offered(&mut actor).await;
            assert!(actor.pending_delivery.is_some());
            assert_eq!(used(&actor), left, "the rest is offered");
            issue_delivery(&mut actor).await;
            assert!(actor.terminal.queued() > 0);
            let queued = actor.terminal.queued();
            assert_eq!(used(&actor), queued + size(Submit), "the terminal has it");
        }
    }

    /// MSG-35. A box belongs to its run. The CLI of the next run draws its box in another way, high
    /// on the screen with rows under it, as at a start: its first message goes in as into any CLI
    /// that never had one.
    #[tokio::test]
    async fn msg_35_a_new_run_forgets_the_box_of_the_run_before() {
        let home = facade_base::test_support::TestFolder::new("box-of-the-run-before");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = waiting_for_the_paste_frame_in(&home, &messages).await;
        expect_cli_input(&mut cli, BODY);
        draw_input(&mut actor, "a message");
        write_automatic_submission(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));

        let mut cli = next_run(&mut actor).await;
        let frame = |draft: &str| {
            let rows: String = (1..=9).map(|n| format!("\r\n tip {n}")).collect();
            let column = 3 + draft.len();
            format!("\x1b[?2004h\x1b[2J\x1b[H=======\r\n> {draft}\r\n======={rows}\x1b[2;{column}H")
        };
        read_output(&mut actor, &mut cli, frame("").as_bytes()).await;
        let deadline = Instant::now() + Duration::from_secs(20);
        receive_delivery(&mut actor, &messages, deadline, "a message");
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, HEADER);
        read_output(&mut actor, &mut cli, frame("a").as_bytes()).await;
        issue_delivery(&mut actor).await;
        expect_cli_input(&mut cli, BODY);
    }

    /// The bytes written to the CLI since `read` counted them.
    fn read_input_so_far(actor: &Actor, cli: &mut TestCli, read: &mut u64) -> Vec<u8> {
        let mut bytes = vec![0; (actor.terminal.written() - *read) as usize];
        let mut at = 0;
        while at < bytes.len() {
            at += cli.read_input(&mut bytes[at..]).unwrap();
        }
        *read = actor.terminal.written();
        bytes
    }

    /// What goes to the CLI while a message waits for 31 seconds, longer than its deadline, and why
    /// it was not delivered.
    async fn typed_until_it_expires(
        actor: &mut Actor,
        cli: &mut TestCli,
        messages: &Messages,
    ) -> (String, Option<DeliveryFailure>) {
        let deadline = Instant::now() + Duration::from_secs(29);
        let settled = queue_a_message(actor, messages, deadline);
        let mut typed = Vec::new();
        // The terminal's own answers to what the CLI asked of it.
        let mut read = 0;
        read_input_so_far(actor, cli, &mut read);
        for _ in 0..62 {
            advance_delivery(actor, 500).await;
            if pending_delivery_bytes(actor) > 0 {
                issue_delivery(actor).await;
            }
            typed.extend(read_input_so_far(actor, cli, &mut read));
        }
        let receipt = settled.borrow();
        let reason = match receipt.as_ref() {
            Some(Settled::Withdrawn(message)) => message.delivery.reason,
            _ => None,
        };
        (String::from_utf8_lossy(&typed).into_owned(), reason)
    }

    /// The state that `cli_name` shows over `recording` after its start window, what a message
    /// types there and why it fails.
    async fn delivery_over(
        cli_name: &str,
        recording: &str,
    ) -> (ManagedAgentState, String, Option<DeliveryFailure>) {
        let recording: serde_json::Value = serde_json::from_str(recording).unwrap();
        let size = |side: &str| u16::try_from(recording[side].as_u64().unwrap()).unwrap();
        let home = facade_base::test_support::TestFolder::new("over-a-dialog");
        let (messages, _) = messages();
        let (mut actor, mut cli) =
            test_actor_sized(&home, &messages, cli_name, size("cols"), size("rows")).await;
        let output = recording["output"].as_str().unwrap();
        read_output(&mut actor, &mut cli, output.as_bytes()).await;
        advance_delivery(&mut actor, 31_000).await;
        actor.read_screen_status();
        let state = actor.state.read(Instant::now(), Viewing::Unwatched).state;
        let (typed, reason) = typed_until_it_expires(&mut actor, &mut cli, &messages).await;
        (state, typed, reason)
    }

    /// MSG-30, MSG-59. OpenCode runs what its shell mode takes as a command, so nothing is typed
    /// there. Up to 43 columns one space stands before the mode's name, and the footer says `esc
    /// shell`.
    #[tokio::test]
    async fn msg_30_no_message_goes_into_opencode_s_shell_mode_in_a_narrow_terminal() {
        for (cols, recording) in [
            (
                44,
                include_str!(
                    "../../../../../drivers/tests/cases/opencode/dialogs/opencode-2.5.1-shell-44x30.json"
                ),
            ),
            (
                43,
                include_str!(
                    "../../../../../drivers/tests/cases/opencode/dialogs/opencode-2.5.1-shell-43x30.json"
                ),
            ),
            (
                20,
                include_str!(
                    "../../../../../drivers/tests/cases/opencode/dialogs/opencode-2.5.1-shell-20x30.json"
                ),
            ),
        ] {
            let (state, typed, reason) = delivery_over("opencode", recording).await;
            assert_eq!(
                (state, typed.as_str(), reason),
                (
                    ManagedAgentState::WaitingForYou,
                    "",
                    Some(DeliveryFailure::InputInteraction)
                ),
                "{cols}"
            );
        }
    }

    /// A recording in `drivers/tests/cases/<cli>/dialogs/`.
    fn dialog_recording(cli_name: &str, name: &str) -> String {
        let file = format!("../drivers/tests/cases/{cli_name}/dialogs/{name}.json");
        std::fs::read_to_string(&file).unwrap_or_else(|err| panic!("{file}: {err}"))
    }

    /// MSG-30, MSG-59. In its shell mode a CLI runs what it takes as a command, and Kiro and Oh My
    /// Pi hand what they take to a command of the person's that is running. Nothing is typed in
    /// either, in a narrow terminal or a wide one, and the agent shows Waiting for you.
    #[tokio::test]
    async fn msg_30_no_message_goes_to_a_shell_command() {
        for (cli_name, screen) in [
            ("agy", "agy-1.5.30-shell"),
            ("codex", "codex-0.180.0-shell"),
            ("codex", "codex-0.177.4-windows-shell-warnings"),
            ("devin", "devin-3000.18.13-shell"),
            ("grok", "grok-2.0.21-shell"),
            ("kiro-cli", "kiro-cli-v3-shell"),
            ("kiro-cli", "kiro-cli-v3-shell-running"),
            ("muse", "muse-1.4.28-shell"),
            ("omp", "omp-19.6.0-shell"),
            ("omp", "omp-19.6.0-shell-running"),
            ("pi", "pi-1.10.0-shell"),
            ("qoder", "qoder-1.1.112-shell"),
        ] {
            for size in ["20x30", "125x30"] {
                let name = format!("{screen}-{size}");
                let (state, typed, reason) =
                    delivery_over(cli_name, &dialog_recording(cli_name, &name)).await;
                assert_eq!(
                    (state, typed.as_str(), reason),
                    (
                        ManagedAgentState::WaitingForYou,
                        "",
                        Some(DeliveryFailure::InputInteraction)
                    ),
                    "{name}"
                );
            }
        }
    }

    /// MSG-30. A message that waits while a command of the person's runs goes once the command has
    /// ended.
    #[tokio::test]
    async fn msg_30_a_message_goes_once_the_person_s_command_has_ended() {
        for (cli_name, screen) in [
            ("kiro-cli", "kiro-cli-v3-shell"),
            ("omp", "omp-19.6.0-shell"),
        ] {
            let [running, ended] = ["running", "ended"].map(|what| {
                let recording = dialog_recording(cli_name, &format!("{screen}-{what}-125x30"));
                let recording: serde_json::Value = serde_json::from_str(&recording).unwrap();
                recording["output"].as_str().unwrap().to_owned()
            });
            let home = facade_base::test_support::TestFolder::new("command-ended");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, cli_name, 125, 30).await;
            actor.state.shown_for_test();
            read_output(&mut actor, &mut cli, running.as_bytes()).await;
            let deadline = Instant::now() + Duration::from_secs(20);
            let settled = queue_a_message(&mut actor, &messages, deadline);
            advance_delivery(&mut actor, 5_000).await;
            assert_eq!(pending_delivery_bytes(&actor), 0, "{cli_name}");
            let mut read = 0;
            assert_eq!(
                read_input_so_far(&actor, &mut cli, &mut read),
                b"",
                "{cli_name}"
            );
            assert!(settled.borrow().is_none(), "{cli_name}");

            read_output(&mut actor, &mut cli, ended.as_bytes()).await;
            advance_delivery(&mut actor, 500).await;
            issue_delivery(&mut actor).await;
            assert_eq!(
                read_input_so_far(&actor, &mut cli, &mut read),
                pasted(cli_name, "a"),
                "{cli_name}"
            );
        }
    }

    /// Checks that a message types nothing over the recordings of `screen` from 125 to 20 columns
    /// wide, and that the agent shows Waiting for you.
    async fn nothing_goes_into(cli_name: &str, screen: &str, widths: &[u16]) {
        let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("../drivers/tests/cases");
        for cols in widths {
            let file = format!("{cli_name}/dialogs/{cli_name}-{screen}-{cols}x30.json");
            let recording = std::fs::read_to_string(cases.join(&file)).unwrap();
            let (state, typed, reason) = delivery_over(cli_name, &recording).await;
            assert_eq!(
                (state, typed.as_str(), reason),
                (
                    ManagedAgentState::WaitingForYou,
                    "",
                    Some(DeliveryFailure::InputInteraction)
                ),
                "{file}"
            );
        }
    }

    /// MSG-30, MSG-59. An open model menu would take a message as keys, so nothing is typed there,
    /// however wide the terminal is. The recordings start 125 columns wide and get narrower.
    #[tokio::test]
    async fn msg_30_no_message_goes_into_a_model_menu_at_any_width() {
        for cli_name in ["claude", "agy", "muse", "omp", "pi"] {
            nothing_goes_into(cli_name, "model-resized", &[125, 90, 60, 43, 35, 28, 20]).await;
        }
    }

    /// MSG-30, MSG-59. The same for Grok's questions and permission dialogs, where Enter would
    /// answer for the person: a permission dialog opens on "Yes".
    #[tokio::test]
    async fn msg_30_no_message_answers_a_grok_dialog_at_any_width() {
        for screen in ["permission-resized", "question-resized"] {
            nothing_goes_into("grok", screen, &[125, 60, 43, 35, 28, 20]).await;
        }
    }

    /// MSG-30, MSG-59. The same where Claude Code, Antigravity CLI and Kiro ask before they run a
    /// tool.
    #[tokio::test]
    async fn msg_30_no_message_answers_a_request_to_run_a_tool() {
        let widths = [125, 60, 43, 35, 28, 20];
        nothing_goes_into("claude", "permission-resized", &widths).await;
        nothing_goes_into("agy", "permission-resized", &widths).await;
        nothing_goes_into("kiro-cli", "permission", &[125, 20]).await;
    }

    /// MSG-30, MSG-59. A CLI asks for trust as it starts, and an Enter there would trust the
    /// folder. The agent shows Waiting for you, also once the start window has ended, and nothing
    /// is typed. At 20 columns the questions of Grok, Kiro and Muse Code are cut or wrapped.
    #[tokio::test]
    async fn msg_30_no_message_goes_into_a_trust_question() {
        for (cli_name, recording) in [
            (
                "codex",
                include_str!(
                    "../../../../../drivers/tests/cases/codex/dialogs/codex-0.180.0-trust-125x16.json"
                ),
            ),
            (
                "grok",
                include_str!(
                    "../../../../../drivers/tests/cases/grok/dialogs/grok-2.0.21-trust-20x30.json"
                ),
            ),
            (
                "kiro-cli",
                include_str!(
                    "../../../../../drivers/tests/cases/kiro-cli/dialogs/kiro-cli-v3-trust-20x30.json"
                ),
            ),
            (
                "muse",
                include_str!(
                    "../../../../../drivers/tests/cases/muse/dialogs/muse-1.4.28-trust-20x30.json"
                ),
            ),
        ] {
            let (state, typed, reason) = delivery_over(cli_name, recording).await;
            assert_eq!(
                (state, typed.as_str(), reason),
                (
                    ManagedAgentState::WaitingForYou,
                    "",
                    Some(DeliveryFailure::InputInteraction)
                ),
                "{cli_name}"
            );
        }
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

    const PERMISSION: &[u8] = b"\x1b]7501;state=blocked:kind=permission\x07";

    #[tokio::test]
    async fn muse_wait_ignores_paint_elsewhere_on_the_cursor_row() {
        let home = facade_base::test_support::TestFolder::new("actor-muse-old-box-row-write");
        let (messages, _) = messages();
        let (mut actor, mut cli) = actor_with_cli(&home, messages.delivery_handle()).await;
        let program = crate::runtime::catalog::cli_if_valid(Some("muse"));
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
        let program = crate::runtime::catalog::cli_if_valid(Some("muse"));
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
        new.begin(Begins::Recovered, TerminalColors::default())
            .await;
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
        let program = crate::runtime::catalog::cli_if_valid(Some("muse"));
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
        let replayed = crate::runtime::agent::screen::recover_screen(
            &before,
            &old.id,
            None,
            Some((80, 24)),
            true,
            &|| {},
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
        new.begin(Begins::Recovered, TerminalColors::default())
            .await;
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
        let program = crate::runtime::catalog::cli_if_valid(Some("muse"));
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

    /// MSG-30, MSG-38. If a menu is already queued when the daemon reads the end of a split update,
    /// the daemon reads the menu and does not press Enter.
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

        let end = b"\x1b[?2026l";
        let rest = [end.as_slice(), synchronized(MENU).as_bytes()].concat();
        cli.write_output(&rest).unwrap();
        actor.terminal.wait_for_queued_output(rest.len()).await;
        // Read only the end of the update, leaving the menu queued in the terminal.
        let read = actor.terminal.output_position();
        let ended = actor.terminal.try_read_now(end.len()).unwrap();
        assert_eq!(ended, Some(end.len()));
        actor.take_terminal(TerminalEvent::Read);
        assert_eq!(
            actor.terminal.output_position(),
            read + rest.len() as u64,
            "the menu is read before the next write"
        );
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
}
