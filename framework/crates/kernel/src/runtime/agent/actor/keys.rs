//! Forwards the person's keystrokes and other external input to the terminal in order. Queues input
//! that must wait and tracks how it may affect the input box.

use std::sync::Arc;

use facade_base::model::terminal::InputState;
use facade_kernel::interface::input_box::Hint;
use tokio::time::Instant;

use super::Actor;
use crate::runtime::agent::enter::SentEnters;
use crate::runtime::agent::person::{ComposerKey, HeldEnter, KeyOffset, PersonInput, PersonKeys};
use crate::runtime::agent::{Input, InputRejection, MAX_INPUT_BYTES};

/// How far a measurement build followed the person's last key input.
#[cfg(feature = "perf")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyEcho {
    Queued,
    Written,
    Read,
    Shown,
}

pub(super) struct HeldInput {
    came: Instant,
    pub(super) input: Input,
    startup_menu_keys: bool,
}

impl Actor {
    /// Takes input for run `run`, or says why not.
    pub(super) fn take_input(&mut self, input: Input, run: u64) -> Result<(), InputRejection> {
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
                    && self.sent_enters.is_empty()
                    && match &external {
                        Input::Raw(keys) => crate::runtime::agent::person::menu_keys(keys),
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

    /// The CLI wrote: into the log and the screen, then to everyone who follows it.
    /// Marks the person's last key input reaching `next` from `from`.
    #[cfg(feature = "perf")]
    pub(super) fn key_echo_reached(&mut self, from: KeyEcho, next: KeyEcho, stage: &'static str) {
        if self.key_echo.1 == Some(from) {
            self.key_echo.1 = (next != KeyEcho::Shown).then_some(next);
            facade_base::perf_mark!(stage, self.id, self.key_echo.0);
        }
    }

    pub(super) fn person_first(&self, now: Instant) -> bool {
        self.held_enter.is_some() || self.person.is_writing(now)
    }

    /// Lets external input go on in the order it came, up to what has to wait.
    pub(super) fn release_held(&mut self) {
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
    pub(super) fn paste_holds_keys(&self) -> bool {
        let until = self.typist.paste_hold_until();
        until.is_some_and(|until| Instant::now() < until) && !self.delivery_blocked()
    }

    /// When the first held input may go though nothing else happens.
    pub(super) fn held_wake(&self) -> Option<Instant> {
        let came = self.held.front()?.came;
        let now = Instant::now();
        [Some(self.person.due(came)), self.typist.paste_hold_until()]
            .into_iter()
            .flatten()
            .filter(|at| *at > now)
            .min()
    }

    /// Drops queued input and fails the typist's calls: `why`, a whole sentence, typing stopped.
    pub(super) fn stop_input(&mut self, why: &str) {
        self.pending_delivery = None;
        self.interrupted_delivery = None;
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
        self.sent_enters = SentEnters::default();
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
    pub(super) fn take_keys(&mut self, came: Instant, mut keys: Vec<u8>, startup_menu_keys: bool) {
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
            self.readiness.stop_answering();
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

        // MSG-49. Only a plain Enter can be held. Encoded Enters already appear in composer.
        if enter.is_some() || composer.contains(&ComposerKey::Enter) {
            self.enters();
        }
        let mut hold_enter = false;
        if let Some(enter) = enter {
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
        if self.sent_enters.is_empty() && !self.terminal.observes_delivery_write() {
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
    pub(super) fn finish_escape(&mut self, now: Instant) {
        if let Some(key) = self.person.finish_escape(now) {
            let lone_escape = key == ComposerKey::Escape;
            self.readiness.stop_answering();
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

    pub(super) fn complete_input_state(&self) -> Option<InputState> {
        self.screen()
            .screen()
            .output_frame_complete()
            .then(|| self.read_screen_input().info.state)
    }

    /// Whether the CLI reports a question or shows one in a whole frame.
    pub(super) fn asks(&self) -> bool {
        self.state.native_wait().is_some()
            || self.whole_frame() && self.read_screen_input().info.state == InputState::Interaction
    }

    // MSG-30. The question still owns Enter until the ordinary screen returns.
    pub(super) fn answering(&self, state: Option<InputState>) -> bool {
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
                        let learns = self.card.learns() && self.typist.stored.is_none();
                        let before = self.whole_frame().then(|| {
                            let view = self.screen().frame();
                            view.input_pane().map(Arc::new).unwrap_or(view)
                        });
                        self.typist.before_line = before.as_deref().and_then(Hint::read);
                        self.card.start(before.filter(|_| learns));
                    }
                }
                alone = false;
                self.person.text.follow(key)
            });
        }
    }

    pub(super) fn write_external_input(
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
    pub(super) fn keys_drawn(&self) -> bool {
        self.terminal.queued() == 0
            && self
                .input_drawn_at
                .is_some_and(|drawn| self.person.last_key().is_none_or(|key| drawn >= key))
    }

    /// Whether the frame on the screen is complete and no synchronized update may still change it.
    pub(super) fn whole_frame(&self) -> bool {
        let screen = self.screen().screen();
        screen.output_frame_complete() && !screen.is_drawing() && !screen.awaiting_sync_end()
    }
}

/// Whose keys go into the input, as the card tells the person's lines (MSG-58).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeysFrom {
    /// The person's: a key other than an Enter starts a line, and an Enter ends it.
    Person,
    /// The person's plain Enter that `follow_held_enter` let go, which ends the line itself.
    HeldEnter,
    /// A write of Facade's own, for a tool or a start: it starts no line.
    Other,
}

#[cfg(test)]
mod tests {
    //! A message never goes into text a person left in the input (MSG-29, MSG-33, MSG-39). With no
    //! box stored, its first character probes the input once the person's last key is 2.5 seconds
    //! old and the input was still for 200 ms. Beside text, a Backspace takes it back, and the
    //! message goes again only once the box changed and shows empty.
    //!
    //! Tests when an unfinished escape sequence delays a reply and how Esc affects a pasted
    //! message.

    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use facade_base::model::message::{DeliveryFailure, TextWritten};
    use facade_base::model::terminal::TerminalColors;
    use facade_base::terminal::TestCli;
    use tokio::sync::{mpsc, oneshot, watch};

    use super::*;
    use crate::runtime::agent::actor::Begins;
    use crate::runtime::agent::actor::replay::{Record, feed, recorded_output};
    use crate::runtime::agent::actor::tests::{
        BODY, CLAUDE_PLAIN_HINT, DraftInput, HEADER, Harness, MENU, advance_delivery, after_quiet,
        answered, assert_delivered, assert_unconfirmed_paste, claude_trust_frame,
        deliver_once_after_the_person, draft_after_its_hold, draw_input, expect_cli_input,
        hold_clock, home, issue_delivery, issue_message, message_settled, next_input_or_output,
        pending_delivery_bytes, pending_paste_in, person_enter, plain_claude_frame, press,
        queue_a_message, raw_terminal, reach_receipt_deadline, read_buffered_frames, read_output,
        read_queued_input, receive_delivery, shown, started_claude, store_box, synchronized,
        test_actor, test_actor_for, test_actor_sized, test_actor_unstarted, type_after, typing_at,
        until_offered, was_delivered, write_automatic_submission, write_composer_keys, write_input,
        write_person_bytes, write_raw_escape,
    };
    use crate::runtime::agent::terminal::{TerminalEvent, TerminalWait};
    use crate::runtime::agent::typist::{DeliveryWrite, Typing};
    use crate::runtime::agent::{AgentCommand, FIRST_RUN, SLOWEST_DRAW, ScreenStart};
    use crate::runtime::test_support::ledger::{Messages, Settled, messages};

    /// The person's `keys` reach the CLI, which then draws `shown` in its input.
    async fn type_keys(actor: &mut Actor, cli: &mut TestCli, keys: &[u8], shown: &str) {
        write_person_bytes(actor, cli, keys).await;
        // A lone Escape is told apart after its delay.
        advance_delivery(actor, 100).await;
        read_output(actor, cli, plain_claude_frame(shown, "").as_bytes()).await;
    }

    /// Runs delivery up to `deadline` and checks that no byte is ever offered.
    async fn hold_until(actor: &mut Actor, deadline: Instant) {
        while Instant::now() + Duration::from_millis(500) < deadline {
            advance_delivery(actor, 500).await;
            assert_eq!(
                pending_delivery_bytes(actor),
                0,
                "a byte went toward the draft"
            );
        }
        reach_receipt_deadline(actor, deadline).await;
        assert_eq!(
            pending_delivery_bytes(actor),
            0,
            "a byte went toward the draft"
        );
    }

    fn withdrawn_as(settled: &watch::Receiver<Option<Settled>>, reason: DeliveryFailure) -> bool {
        matches!(
            settled.borrow().as_ref(),
            Some(Settled::Withdrawn(message)) if message.delivery.reason == Some(reason)
                && message.delivery.text_written == TextWritten::None
        )
    }

    /// The message's first character goes in and shows after the person's `text`, and a Backspace
    /// takes it back (MSG-33).
    async fn take_back(actor: &mut Actor, cli: &mut TestCli, text: &str) {
        issue_delivery(actor).await;
        expect_cli_input(cli, HEADER);
        let landed = format!("{text}a");
        read_output(actor, cli, plain_claude_frame(&landed, "").as_bytes()).await;
        issue_delivery(actor).await;
        expect_cli_input(cli, b"\x7f");
        read_output(actor, cli, plain_claude_frame(text, "").as_bytes()).await;
    }

    // MSG-29, MSG-33. The person sends a line and starts the next one at once. A message that comes
    // later, with no box stored, probes once: its first character lands beside their text, and a
    // Backspace takes it back. Nothing else goes, however long the person leaves the text, and the
    // message fails as a draft.
    #[tokio::test]
    async fn msg_29_a_first_message_takes_its_symbol_back_from_text_typed_after_enter() {
        let home = facade_base::test_support::TestFolder::new("draft-after-enter");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        type_keys(&mut actor, &mut cli, b"first", "first").await;
        person_enter(&mut actor, &mut cli).await;
        read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        advance_delivery(&mut actor, 500).await;
        type_keys(&mut actor, &mut cli, b"second", "second").await;
        nothing_before(&mut actor, Instant::now() + Duration::from_secs(5), 500).await;
        let deadline = Instant::now() + Duration::from_secs(30);
        let settled = queue_a_message(&mut actor, &messages, deadline);
        take_back(&mut actor, &mut cli, "second").await;
        hold_until(&mut actor, deadline).await;
        assert!(
            withdrawn_as(&settled, DeliveryFailure::InputDraft),
            "{:?}",
            settled.borrow()
        );
    }

    // MSG-29, MSG-33. Keys of 0.1.1's incidents that leave the input empty: `?` opens the help and
    // Escape closes it, and Up brings back an earlier line that Down takes away again. No box was
    // stored, so the first character checks the row 2.5 seconds after the last key. No 30-second
    // wait comes first.
    #[tokio::test]
    async fn msg_33_after_keys_that_leave_the_input_empty_the_message_goes_in_soon() {
        for (first, shown, second) in [
            (&b"?"[..], "", &b"\x1b"[..]),
            (b"\x1b[A", "an earlier line", b"\x1b[B"),
        ] {
            let home = facade_base::test_support::TestFolder::new("keys-left-it-empty");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            draw_input(&mut actor, "");
            type_keys(&mut actor, &mut cli, first, shown).await;
            type_keys(&mut actor, &mut cli, second, "").await;
            let settled = receive_delivery(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(30),
                "a message",
            );
            let end = typing_at(&mut actor);
            assert!(
                end <= Instant::now() + SLOWEST_DRAW,
                "{first:?}: no 30-second wait"
            );
            nothing_before(&mut actor, end, 20).await;
            type_after(&mut actor, end.saturating_duration_since(Instant::now())).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{first:?}");
            submit_over(&mut actor, &mut cli, &settled, "a message ").await;
        }
    }

    // MSG-33. An uncertain key the CLI does not draw: the check waits for the slowest draw.
    #[tokio::test]
    async fn msg_33_an_uncertain_key_without_a_frame_is_checked_after_the_slowest_draw() {
        let home = facade_base::test_support::TestFolder::new("uncertain-undrawn");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        draw_input(&mut actor, "");
        write_person_bytes(&mut actor, &mut cli, b"\x15").await;
        // The key's time as the actor took it: the check is due the slowest draw after it.
        let went = actor.person.last_key().expect("the key went on");
        let _settled = queue_a_message(&mut actor, &messages, went + Duration::from_secs(30));
        nothing_before(&mut actor, went + SLOWEST_DRAW, 100).await;
        advance_delivery(&mut actor, 100).await;
        advance_delivery(&mut actor, 1).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
    }

    /// A rating prompt of the CLI above its empty input, with the cursor after the input's sign.
    fn rating_prompt() -> String {
        let border = "─\x1b[79b";
        format!(
            "\x1b[?2004h\x1b[2J\x1b[H How did it go? [1] Good  [2] Bad  [0] Skip\r\n\
             {border}\r\n❯\u{a0}\r\n{border}\x1b[3;3H"
        )
    }

    // MSG-29, MSG-33, MSG-39. A prompt of the CLI's own takes a key the person meant for it, and
    // the cursor still follows the sign the empty input showed before the key. Once the screen is
    // quiet, the message's first character checks the line, finds nothing else on it, and the
    // message goes in once.
    #[tokio::test]
    async fn msg_29_a_key_a_prompt_above_the_input_took_lets_the_symbol_check_the_line() {
        let home = facade_base::test_support::TestFolder::new("prompt-took-key");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        read_output(&mut actor, &mut cli, rating_prompt().as_bytes()).await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
        type_keys(&mut actor, &mut cli, b"0", "").await;
        assert_eq!(actor.read_screen_input().info.state, InputState::Draft);
        let deadline = Instant::now() + Duration::from_secs(30);
        let settled = receive_delivery(&mut actor, &messages, deadline, "a message");
        let end = typing_at(&mut actor);
        nothing_before(&mut actor, end, 20).await;
        advance_delivery(&mut actor, 20).await;
        assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
        submit_over(&mut actor, &mut cli, &settled, "a message ").await;
    }

    /// OpenCode 2.5.1 on macOS at 125×30: its start screen, a first message there, the session it
    /// opens beside a sidebar, and a person's line with two line breaks after it. The folder is
    /// replaced with equal-width text, and most frames of the working animation are left out.
    const OPENCODE: &[u8] =
        include_bytes!("../../../../../drivers/src/opencode/cases/agent/opencode-m8.log");

    /// Where in that recording the first message's symbol shows, then its text, the session, the
    /// person's line, each line break after it, and a symbol at the start of the session's input.
    const FIRST: usize = 12;
    const FIRST_TEXT: usize = 13;
    const SESSION: usize = 19;
    const LINE: usize = 34;
    const BREAKS: usize = 52;
    const NEXT: usize = 54;

    async fn replay_records(actor: &mut Actor, cli: &mut TestCli, records: &[&[u8]]) {
        for record in records {
            feed(actor, Record::Output(record));
            read_queued_input(actor, cli).await;
        }
    }

    /// The message's next write reaches the CLI, which then draws `records`. Returns what was
    /// written.
    async fn write_and_replay(actor: &mut Actor, cli: &mut TestCli, records: &[&[u8]]) -> Vec<u8> {
        advance_delivery(actor, 200).await;
        until_offered(actor).await;
        let pending = actor.pending_delivery.as_ref();
        let bytes = pending.expect("the typist's next write").write.clone();
        issue_delivery(actor).await;
        expect_cli_input(cli, &bytes);
        replay_records(actor, cli, records).await;
        bytes
    }

    // MSG-29, MSG-33, MSG-54. OpenCode draws its left border on every row of its box, so an empty
    // line of a draft looks like an empty box between the box's edges. The box that a first message
    // stored on the start screen does not show in the session, as if none was stored. Either way,
    // no byte goes into the draft, and the message fails as a draft at its deadline. The next one
    // goes in once the person cleared the box, and stores the session's box.
    #[tokio::test]
    async fn msg_29_opencode_takes_no_message_on_an_empty_line_of_a_draft() {
        const TEXT: &str = "half line: 这句我还没写完";
        let records = recorded_output(OPENCODE);
        // The text on this row, under an empty first line that the cursor stands on.
        let below = |row: u16| {
            synchronized(&format!(
                "\x1b[48;2;32;32;32m\x1b[23;6H\x1b[26X\x1b[{row};6H{TEXT}\x1b[m\x1b[23;6H"
            ))
        };
        let (next_line, after_a_blank) = (below(24), below(25));
        let [one, two] = [records[BREAKS], records[BREAKS + 1]];
        for (at, draft) in [
            vec![one],
            vec![one, two],
            vec![one, two, next_line.as_bytes()],
            vec![one, two, after_a_blank.as_bytes()],
        ]
        .iter()
        .enumerate()
        {
            for first_message in [true, false] {
                let case = format!("draft {at}, a first message: {first_message}");
                let home = facade_base::test_support::TestFolder::new("opencode-draft");
                let (messages, _) = messages();
                let (mut actor, mut cli) =
                    test_actor_sized(&home, &messages, "opencode", 125, 30).await;
                let in_time = || Instant::now() + Duration::from_secs(30);
                replay_records(&mut actor, &mut cli, &records[..FIRST]).await;
                if first_message {
                    let first =
                        receive_delivery(&mut actor, &messages, in_time(), "📨 A first one");
                    for shown in [FIRST..FIRST_TEXT, FIRST_TEXT..SESSION, SESSION..LINE] {
                        write_and_replay(&mut actor, &mut cli, &records[shown]).await;
                    }
                    assert!(was_delivered(&first), "{case}");
                    let stored = actor.typist.stored.as_ref().unwrap();
                    assert_eq!(stored.left, format!("{:25}┃  ", ""));
                } else {
                    replay_records(&mut actor, &mut cli, &records[FIRST..LINE]).await;
                    assert_eq!(actor.typist.stored, None);
                }
                write_person_bytes(&mut actor, &mut cli, TEXT.as_bytes()).await;
                replay_records(&mut actor, &mut cli, &records[LINE..BREAKS]).await;
                for shown in draft {
                    write_person_bytes(&mut actor, &mut cli, b"\n").await;
                    replay_records(&mut actor, &mut cli, &[shown]).await;
                }

                let deadline = in_time();
                let held = receive_delivery(&mut actor, &messages, deadline, "📨 A message");
                hold_until(&mut actor, deadline).await;
                let told = held.borrow().clone();
                assert!(
                    withdrawn_as(&held, DeliveryFailure::InputDraft),
                    "{case}: {told:?}"
                );

                let next = receive_delivery(&mut actor, &messages, in_time(), "📨 A message");
                advance_delivery(&mut actor, 5_000).await;
                assert_eq!(pending_delivery_bytes(&actor), 0, "{case}");
                write_person_bytes(&mut actor, &mut cli, b"\x15").await;
                // The box is back to one line, on the row that both line breaks left the cursor on.
                let empty = synchronized(
                    "\x1b[m\x1b[22;3H\x1b[79X\x1b[23;3H\x1b[79X\x1b[48;2;32;32;32m\x1b[24;4H\x1b[78X\
                     \x1b[25;4H\x1b[78X\x1b[m\x1b[25;6H",
                );
                let text = synchronized("\x1b[25;6H📨 A message\x1b[25;18H");
                replay_records(&mut actor, &mut cli, &[empty.as_bytes()]).await;
                advance_delivery(&mut actor, 2_500).await;
                for shown in [records[NEXT], text.as_bytes(), empty.as_bytes()] {
                    write_and_replay(&mut actor, &mut cli, &[shown]).await;
                }
                assert!(was_delivered(&next), "{case}");
                assert_eq!(actor.typist.stored.as_ref().unwrap().left, "  ┃  ");
            }
        }
    }

    /// A recording that starts when the CLI opens in a terminal 20 columns wide and 30 rows high.
    /// The recording first shows an empty box with a wrapped hint. The person types a draft. The
    /// typist writes the symbol beside the draft and takes it back. The person clears the draft.
    /// The typist writes the symbol in the empty box and takes it back. Each folder name has been
    /// replaced with text of the same width.
    struct WrappedHint {
        cli: &'static str,
        log: &'static [u8],
        /// The cumulative number of records at the end of each of the seven stages.
        ends: [usize; 7],
    }

    /// In these macOS recordings, the hint spans two rows in Kiro CLI V3 and three in Qoder CLI
    /// 1.1.112.
    const WRAPPED_HINTS: [WrappedHint; 2] = [
        WrappedHint {
            cli: "kiro-cli",
            log: include_bytes!(
                "../../../../../drivers/src/kiro-cli/cases/agent/kiro-20-columns.log"
            ),
            ends: [47, 110, 112, 114, 180, 183, 185],
        },
        WrappedHint {
            cli: "qoder",
            log: include_bytes!(
                "../../../../../drivers/src/qoder/cases/agent/qoder-20-columns.log"
            ),
            ends: [26, 46, 47, 48, 79, 81, 84],
        },
    ];

    const SYMBOL_PASTE: &[u8] = "\x1b[200~📨\x1b[201~".as_bytes();

    // MSG-29, MSG-33. The box shrinks when the symbol replaces a wrapped hint. Check that the first
    // message goes in at startup. Also check the case where the symbol lands beside a draft and the
    // message goes in after the person clears it. In both cases, the next message goes into the
    // stored box.
    #[tokio::test]
    async fn msg_33_a_message_goes_into_a_box_whose_hint_wraps() {
        for WrappedHint {
            cli: name,
            log,
            ends,
        } in WRAPPED_HINTS
        {
            let records = recorded_output(log);
            let [empty, line, beside, back, erased, alone, cleared] = ends;
            for after_a_line in [false, true] {
                let case = format!("{name}, after a line: {after_a_line}");
                let home = facade_base::test_support::TestFolder::new("wrapped-hint");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor_sized(&home, &messages, name, 20, 30).await;
                let in_time = || Instant::now() + Duration::from_secs(30);
                replay_records(&mut actor, &mut cli, &records[..empty]).await;
                let mut message = None;
                if after_a_line {
                    write_person_bytes(&mut actor, &mut cli, b"half line I am still typing").await;
                    replay_records(&mut actor, &mut cli, &records[empty..line]).await;
                    message = Some(receive_delivery(
                        &mut actor,
                        &messages,
                        in_time(),
                        "📨 A message",
                    ));
                    advance_delivery(&mut actor, 2_500).await;
                    let shown = &records[line..beside];
                    let symbol = write_and_replay(&mut actor, &mut cli, shown).await;
                    assert_eq!(symbol, SYMBOL_PASTE, "{case}");
                    let shown = &records[beside..back];
                    let taken_back = write_and_replay(&mut actor, &mut cli, shown).await;
                    assert_eq!(taken_back, b"\x7f", "{case}");
                    advance_delivery(&mut actor, 200).await;
                    write_person_bytes(&mut actor, &mut cli, b"\x15").await;
                    replay_records(&mut actor, &mut cli, &records[back..erased]).await;
                    advance_delivery(&mut actor, 2_500).await;
                }
                for number in 1..=2 {
                    let message = message.take().unwrap_or_else(|| {
                        receive_delivery(&mut actor, &messages, in_time(), "📨 A message")
                    });
                    let text = synchronized("\x1b[m A message");
                    for (wanted, shown) in [
                        (SYMBOL_PASTE, &records[erased..alone]),
                        (b"\x1b[200~ A message \x1b[201~", &[text.as_bytes()]),
                        (b"\r", &records[alone..cleared]),
                    ] {
                        let written = write_and_replay(&mut actor, &mut cli, shown).await;
                        let written = String::from_utf8_lossy(&written).into_owned();
                        assert_eq!(written, String::from_utf8_lossy(wanted), "{case}, {number}");
                    }
                    assert!(was_delivered(&message), "{case}, message {number}");
                    assert!(actor.typist.stored.is_some(), "{case}, message {number}");
                }
            }
        }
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
        let (keep, held) = hold_clock();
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
                if redraw {
                    read_output(
                        &mut actor,
                        &mut cli,
                        plain_claude_frame("mine", "").as_bytes(),
                    )
                    .await;
                }
                // After this redraw, the input rows must stay unchanged for 200 ms. Without a
                // redraw, only 100 ms remain of the 2.5-second wait after Enter.
                let left = if redraw { 200 } else { 100 };
                advance_delivery(&mut actor, left - 1).await;
                assert_eq!(
                    pending_delivery_bytes(&actor),
                    0,
                    "the input has not been drawn"
                );
                advance_delivery(&mut actor, 1).await;
                assert_eq!(pending_delivery_bytes(&actor), HEADER.len());
            }
        }
        drop(keep);
        held.await.unwrap();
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

    const DELAYED_DRAFT: &str = "my own draft";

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

    /// The keys of a key call for `name`.
    fn key_call(name: &str) -> Input {
        Input::Typed(Typing::keys(&[name.into()]).unwrap())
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
                    crate::runtime::agent::reading::visible(actor.screen().screen())
                        .contains(shown),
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

    const SHOW_CURSOR: &[u8] = b"\x1b[?25h";

    fn finish_first_character(harness: &mut Harness, echo: bool) {
        harness.nothing_reaches_the_cli(Duration::from_millis(150), "the signal has not appeared");
        if echo {
            harness.cli_reads_body("📨 a message");
            harness.plain_claude_input("📨 a message", "");
            assert_eq!(harness.cli_reads(1), b"\r");
            harness.plain_claude_input("", "");
        }
        assert_eq!(harness.cli_reads(1), b"x", "signal echoed: {echo}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_key_during_the_first_character_waits_for_the_message_or_the_bound() {
        for echo in [true, false] {
            let home = home("claudehintpersonkey");
            let mut harness = started_claude(&home);
            harness.plain_claude_input("", CLAUDE_PLAIN_HINT);
            let message = harness
                .queue_message("📨 a message", Duration::from_secs(5))
                .await;
            harness.cli_reads_header("📨 a message");

            harness.type_bytes(b"x").await.unwrap();
            finish_first_character(&mut harness, echo);
            harness.plain_claude_input("x", "");
            if echo {
                assert_delivered(message).await;
            } else {
                harness.nothing_reaches_the_cli(
                    Duration::from_millis(200),
                    "no automatic key on the person's text",
                );
            }
            harness.stop().await;
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_during_the_first_character_waits_and_replies() {
        for echo in [true] {
            let home = home("claudehintcall");
            let mut harness = started_claude(&home);
            harness.plain_claude_input("", CLAUDE_PLAIN_HINT);
            let message = harness
                .queue_message("📨 a message", Duration::from_secs(10))
                .await;
            harness.cli_reads_header("📨 a message");

            let answer = harness
                .type_call(Typing::keys(&["x".into()]).unwrap())
                .await
                .unwrap();
            finish_first_character(&mut harness, echo);
            answered(answer).await.unwrap();
            assert_delivered(message).await;
            harness.stop().await;
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    /// MSG-33. A focus report while the first character draws does not edit the message.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_focus_report_during_the_first_character_does_not_cancel_the_message() {
        let home = home("claudehintfocus");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", CLAUDE_PLAIN_HINT);
        let message = harness
            .queue_message("📨 a message", Duration::from_secs(10))
            .await;
        harness.cli_reads_header("📨 a message");

        harness.type_bytes(b"\x1b[I").await.unwrap();
        assert_eq!(harness.cli_reads(3), b"\x1b[I");
        harness
            .nothing_reaches_the_cli(Duration::from_millis(2500), "still waiting for the signal");
        harness.cli_reads_body("📨 a message");
        drop(message);
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// What a terminal reports with nothing typed: the wheel, a move and a click of the mouse, the
    /// older mouse report, the focus, a key let go and a modifier alone, as win32-input-mode and as
    /// the kitty keyboard encoding report them.
    const REPORTS: [&[u8]; 10] = [
        b"\x1b[<64;20;8M",
        b"\x1b[<35;20;8M",
        b"\x1b[<0;20;8M\x1b[<0;20;8m",
        b"\x1b[M #(",
        b"\x1b[I",
        b"\x1b[O",
        b"\x1b[13;28;13;0;0;1_",
        b"\x1b[16;42;0;1;16;1_\x1b[16;42;0;0;0;1_",
        b"\x1b[97;1:3u",
        b"\x1b[57441;2u",
    ];

    /// A message waits while the person's paste has only begun: the CLI has part of its start, and
    /// a paste of the message's would go into the middle of it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_waits_while_the_person_s_paste_has_only_begun() {
        let home = home("splitstart");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let begun = b"\x1b[20";
        harness.type_bytes(begun).await.unwrap();
        assert_eq!(harness.cli_reads(begun.len()), begun);
        let _message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        harness.nothing_reaches_the_cli(
            Duration::from_millis(500),
            "the rest of the paste's start is on its way",
        );
        harness.stop().await;
    }

    /// Keys after a person's Enter over a message wait no longer than for the message's paste,
    /// though it is not known yet whether the CLI took what the Enter went over.
    #[tokio::test(flavor = "multi_thread")]
    async fn keys_after_a_person_s_enter_over_a_message_wait_no_longer_than_for_its_paste() {
        let home = home("enterbound");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let _message = harness.message_pasted("a message").await;
        harness.type_bytes(b"!").await.unwrap();
        assert_eq!(
            harness.cli_reads(1),
            b"!",
            "the paste holds keys up to its bound"
        );
        harness.plain_claude_input("a message!", "");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.type_bytes(b"y").await.unwrap();
        let next = harness.cli_reads_within(1, Duration::from_millis(3000));
        assert_eq!(next, b"y", "no key waits past the paste's bound");
        harness.stop().await;
    }

    /// An Enter of the person's over a message delivers nothing where a key of theirs that may
    /// empty the input went after it before the CLI showed the input empty.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_enter_over_a_message_and_then_ctrl_c_deliver_nothing() {
        let home = home("enterctrlc");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let message = harness.message_pasted("a message").await;
        harness.type_bytes(b"!").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"!");
        harness.plain_claude_input("a message!", "");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.type_bytes(b"\x03").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\x03");
        harness.plain_claude_input("", "");
        let settled = message_settled(message).await;
        let (Settled::Kept(message) | Settled::Withdrawn(message)) = settled;
        assert_eq!(
            (message.delivery.status, message.delivery.reason),
            (
                facade_base::model::message::DeliveryStatus::Failure,
                Some(facade_base::model::message::DeliveryFailure::SubmissionUnconfirmed)
            ),
            "{message:?}"
        );
        harness.stop().await;
    }

    /// What the person's terminal reports by itself goes through at once while a message goes in,
    /// and the message is submitted all the same.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_terminal_s_own_reports_neither_wait_for_a_message_nor_stop_it() {
        let home = home("reports");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        for (number, report) in REPORTS.into_iter().enumerate() {
            let text = format!("message {number}");
            let message = harness.message_pasted(&text).await;
            harness.type_bytes(report).await.unwrap();
            assert_eq!(harness.cli_reads(report.len()), report);
            harness.plain_claude_input(&text, "");
            assert_eq!(
                harness.cli_reads(1),
                b"\r",
                "Enter after {:?}",
                String::from_utf8_lossy(report)
            );
            harness.plain_claude_input("", "");
            assert_delivered(message).await;
        }
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// What the person types while a message goes in waits until the CLI took the message, so that
    /// Enter submits the message alone, and then follows it in the order it came.
    #[tokio::test(flavor = "multi_thread")]
    async fn keys_typed_while_a_message_goes_in_follow_it_once_the_cli_took_it() {
        let home = home("keysfollow");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let message = harness.message_pasted("a message").await;
        for keys in [&b"x"[..], b"\x1b[<64;20;8M", b"y"] {
            harness.type_bytes(keys).await.unwrap();
        }
        harness.plain_claude_input("a message", "");
        assert_eq!(
            harness.cli_reads(1),
            b"\r",
            "Enter goes over the message alone"
        );
        harness.type_bytes(b"z").await.unwrap();
        harness.nothing_reaches_the_cli(
            Duration::from_millis(200),
            "the input still shows the message, so the CLI may not have read its Enter",
        );
        harness.plain_claude_input("", "");
        assert_eq!(harness.cli_reads(14), b"x\x1b[<64;20;8Myz");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// The keys held for one message go before the next one's paste, which waits until the person's
    /// own draft is gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn keys_held_for_a_message_go_before_the_message_behind_it() {
        let home = home("keysbetween");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let first = harness.message_pasted("first").await;
        let second = harness
            .queue_message("second", Duration::from_secs(20))
            .await;
        harness.type_bytes(b"x").await.unwrap();
        harness.plain_claude_input("first", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_eq!(harness.cli_reads(1), b"x");
        harness.nothing_reaches_the_cli(
            Duration::from_millis(100),
            "the input does not show the person's key yet",
        );
        harness.plain_claude_input("x", "");
        harness.nothing_reaches_the_cli(Duration::from_millis(600), "the person's draft");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        harness.cli_reads_paste("second");
        harness.plain_claude_input("second", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(first).await;
        assert_delivered(second).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Held keys go on as separate as they came: an Escape let go with the key after it would reach
    /// the CLI as Alt and that key.
    #[tokio::test]
    async fn held_keys_go_on_as_far_apart_as_they_came() {
        // Advance Tokio's clock explicitly so scheduling delays cannot affect the timing.
        let (keep, held) = hold_clock();
        let home = home("keysapart");
        let (messages, _) = messages();
        let (mut actor, mut cli, settled) = pending_paste_in(&home, &messages).await;
        issue_message(&mut actor, &mut cli).await;
        let keys = [&b"x"[..], b"\x1b", b"\x03", b"y"];
        for key in keys {
            actor
                .take_input(Input::Raw(key.to_vec()), actor.run)
                .unwrap();
            advance_delivery(&mut actor, 120).await;
        }
        let pasted = plain_claude_frame("a message ", "");
        read_output(&mut actor, &mut cli, pasted.as_bytes()).await;
        write_automatic_submission(&mut actor, &mut cli).await;
        let empty = plain_claude_frame("", "");
        read_output(&mut actor, &mut cli, empty.as_bytes()).await;
        advance_delivery(&mut actor, 200).await;
        assert!(was_delivered(&settled));

        actor.release_held();
        for (index, key) in keys.into_iter().enumerate() {
            if index > 0 {
                // Check when the actor is due to wake up for the next held key.
                let wake = actor
                    .held_wake()
                    .expect("another held key needs a wake-up time");
                assert_eq!(wake - Instant::now(), Duration::from_millis(50));
                tokio::time::advance(Duration::from_millis(49)).await;
                actor.release_held();
                assert_eq!(actor.terminal.queued(), 0, "{key:?} was queued too early");
                tokio::time::advance(Duration::from_millis(1)).await;
                actor.release_held();
            }
            let read = read_queued_input(&mut actor, &mut cli).await;
            assert_eq!(read, key, "one key at a time, in the order they came");
        }
        drop(keep);
        held.await.unwrap();
    }

    /// MSG-30. A question that takes the box's place after the paste holds the message's Enter and
    /// gives the person their keys: the key held while the message went in goes on, and so does
    /// their next one. Once the box shows again, the message gets its Enter.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_30_a_question_after_the_paste_holds_enter_and_gives_the_keys_back() {
        let home = home("keysquestion");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let message = harness.message_pasted("a message").await;
        harness.type_bytes(b"x").await.unwrap();
        harness.nothing_reaches_the_cli(Duration::from_millis(50), "the message goes in");
        harness.claude_trust(false);
        assert!(harness.shows("Yes, I trust", Duration::from_secs(5)).await);
        harness.type_bytes(b"\x1b[B").await.unwrap();
        assert_eq!(
            harness.cli_reads(4),
            b"x\x1b[B",
            "the held key, then the new one"
        );
        harness.nothing_reaches_the_cli(Duration::from_millis(400), "no Enter at the question");
        harness.cli.write_all(SHOW_CURSOR).unwrap();
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Keys wait only so long for a message the CLI never shows.
    #[tokio::test(flavor = "multi_thread")]
    async fn keys_wait_a_bounded_time_for_a_message_the_cli_never_shows() {
        let home = home("keysbound");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let _message = harness.message_pasted("a message").await;
        harness.type_bytes(b"x").await.unwrap();
        harness.nothing_reaches_the_cli(Duration::from_secs(1), "the message may still show");
        assert_eq!(harness.cli_reads(1), b"x", "let go at the bound");
        harness.type_bytes(b"y").await.unwrap();
        assert_eq!(
            harness.cli_reads_within(1, Duration::from_secs(1)),
            b"y",
            "nothing waits for this message any more"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A person who restores and submits the original message delivers it
    /// when the CLI draws an empty frame with only Enter between the draft and the empty frame.
    /// An intervening key still goes at the paste's bound, leaving the submission unconfirmed.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_39_an_edit_before_a_person_s_enter_ends_automatic_delivery() {
        for intervening_key in [false, true] {
            let home = home("enterover");
            let mut harness = started_claude(&home);
            harness.plain_claude_input("", "");
            let message = harness.message_pasted("a message").await;
            harness.type_bytes(b"!").await.unwrap();
            assert_eq!(harness.cli_reads(1), b"!", "let go at the bound");
            harness.type_bytes(b"\x7f").await.unwrap();
            assert_eq!(harness.cli_reads(1), b"\x7f");
            harness.plain_claude_input("a message", "");
            harness.type_bytes(b"\r").await.unwrap();
            if intervening_key {
                harness.type_bytes(b"y").await.unwrap();
                assert_eq!(harness.cli_reads(2), b"\ry", "the paste's bound is over");
            } else {
                assert_eq!(harness.cli_reads(1), b"\r");
            }
            harness.plain_claude_input("", "");
            {
                let Settled::Kept(kept) = message_settled(message).await else {
                    panic!("a message whose paste began is kept");
                };
                assert_eq!(
                    kept.delivery.reason,
                    Some(facade_base::model::message::DeliveryFailure::SubmissionUnconfirmed)
                );
                assert_eq!(kept.delivery.enter_written, Some(false));
            }
            harness.nothing_reaches_the_cli(Duration::from_millis(250), "the person took over");
            harness.stop().await;
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    /// A person may submit a draft they edited. The resulting text cannot confirm the original
    /// message.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_person_s_enter_over_an_edited_message_does_not_confirm_the_original() {
        use facade_base::model::message::{DeliveryFailure, DeliveryStatus};

        let home = home("enterover-edited");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let message = harness.message_pasted("a message").await;
        harness.type_bytes(b"!").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"!", "let go at the bound");
        harness.plain_claude_input("a message!", "");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(
            harness.cli_reads(1),
            b"\r",
            "the person can submit their draft"
        );
        harness.plain_claude_input("", "");
        let Settled::Kept(message) = message_settled(message).await else {
            panic!("the edited paste has a receipt");
        };
        assert_eq!(message.delivery.status, DeliveryStatus::Failure);
        assert_eq!(
            message.delivery.reason,
            Some(DeliveryFailure::SubmissionUnconfirmed)
        );
        assert_eq!(message.delivery.text_written, TextWritten::Full);
        assert_eq!(message.delivery.enter_written, Some(false));
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Keys held for a message go with a run that ends, and a run that takes its place gets none.
    #[tokio::test(flavor = "multi_thread")]
    async fn keys_held_for_a_message_end_with_their_run() {
        let home = home("keysend");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let message = harness.message_pasted("a message").await;
        harness.type_bytes(b"x").await.unwrap();
        harness.end_run(FIRST_RUN, 0).await;
        let Settled::Kept(ended) = message_settled(message).await else {
            panic!("a message whose paste began is kept");
        };
        assert_eq!(
            ended.delivery.reason,
            Some(facade_base::model::message::DeliveryFailure::Ended)
        );
        harness.prepare_restart(FIRST_RUN + 1, 80, 24).await;
        let (master, mut next) = raw_terminal(80, 24);
        harness.install(FIRST_RUN + 1, master).await;
        harness.type_for(FIRST_RUN + 1, b"y").await.unwrap();
        assert_eq!(
            next.reads_within(2, Duration::from_millis(500)),
            b"y",
            "the next run gets its own keys alone"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Before a newer Facade takes over, the keys held for a message reach the terminal.
    #[tokio::test(flavor = "multi_thread")]
    async fn held_keys_reach_the_terminal_before_a_takeover() {
        let home = home("keystakeover");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let _message = harness.message_pasted("a message").await;
        for keys in [&b"x"[..], b"\x1b", b"y"] {
            harness.type_bytes(keys).await.unwrap();
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        let (reply, quiet) = oneshot::channel();
        harness.send(AgentCommand::Quiesce { reply }).await;
        tokio::time::timeout(Duration::from_secs(5), quiet)
            .await
            .expect("the agent goes quiet")
            .unwrap();
        assert_eq!(
            harness.cli_reads_within(3, Duration::from_millis(500)),
            b"x\x1by"
        );
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Keys held for a message stay before a size the person gives after them, and keys after the
    /// size stay behind them.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_size_between_held_keys_keeps_their_order() {
        let home = home("keyssize");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let message = harness.message_pasted("a message").await;
        harness.type_bytes(b"x").await.unwrap();
        harness.send(AgentCommand::ResizeTerminal(80, 30)).await;
        harness.type_bytes(b"y").await.unwrap();
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_eq!(harness.cli_reads(2), b"xy");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A message waits for what the person just typed to show: until then the input still reads
    /// empty.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_waits_for_keys_the_cli_has_not_drawn() {
        let home = home("keysundrawn");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        harness.type_bytes(b"x").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"x");
        let message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        harness.nothing_reaches_the_cli(Duration::from_millis(100), "the key is not drawn");
        harness.plain_claude_input("x", "");
        harness.nothing_reaches_the_cli(Duration::from_millis(600), "the person's draft");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        harness.cli_reads_paste("a message");
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// MSG-39. The live actor settles the person's Enter after its read turn, then wakes the
    /// typist to deliver the waiting message once.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_attached_draft_after_a_paste_yields_once_after_its_own_enter() {
        let home = home("attached-draft-after-paste");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let first = harness.message_pasted("first message").await;

        let draft = "my attached draft";
        harness.type_bytes(draft.as_bytes()).await.unwrap();
        harness.nothing_reaches_the_cli(Duration::from_millis(100), "the first paste is held");
        harness.plain_claude_input("first message", " ");
        assert_eq!(harness.cli_reads(1), b"\r", "the first automatic Enter");
        harness.plain_claude_input("", "");
        assert_delivered(first).await;
        assert_eq!(harness.cli_reads(draft.len()), draft.as_bytes());

        let second = harness
            .queue_message("second message", Duration::from_secs(20))
            .await;
        harness.plain_claude_input(draft, "");
        harness.nothing_reaches_the_cli(
            SLOWEST_DRAW + Duration::from_millis(100),
            "the person owns the draft",
        );
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r", "the person's Enter");
        harness.plain_claude_input("", "");

        harness.cli_reads_paste("second message");
        harness.plain_claude_input("second message", " ");
        assert_eq!(harness.cli_reads(1), b"\r", "the second automatic Enter");
        harness.plain_claude_input("", "");
        assert_delivered(second).await;
        harness.nothing_reaches_the_cli(Duration::from_millis(300), "delivery has ended");
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A slow CLI still draws the line the person submitted, and then empties its input for it,
    /// while their next line is on its way: a message waits for that one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_waits_for_a_line_on_its_way_behind_the_one_shown() {
        let home = home("keysonway");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        harness.type_bytes(b"one").await.unwrap();
        assert_eq!(harness.cli_reads(3), b"one");
        harness.plain_claude_input("one", "");
        let message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        harness.nothing_reaches_the_cli(Duration::from_millis(100), "the person's draft");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.type_bytes(b"two").await.unwrap();
        assert_eq!(harness.cli_reads(3), b"two");
        for shown in ["one", ""] {
            harness.plain_claude_input(shown, "");
            harness.nothing_reaches_the_cli(Duration::from_millis(200), "two is on its way");
        }
        harness.plain_claude_input("two", "");
        harness.nothing_reaches_the_cli(Duration::from_millis(200), "the person's draft");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        harness.cli_reads_paste("a message");
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// An Enter of the person's that is held until its draft shows goes before a message's paste.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_waits_for_the_enter_the_person_pressed_with_their_text() {
        let home = home("enterfirst");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        harness.type_bytes(b"abc\r").await.unwrap();
        let message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        assert_eq!(harness.cli_reads(4), b"abc\r");
        harness.plain_claude_input("", "");
        harness.cli_reads_paste("a message");
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A message's paste never lands between the pieces of a paste of the person's.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_waits_for_the_rest_of_the_person_s_paste() {
        let home = home("pastepieces");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        let (first, rest) = (b"\x1b[200~one ", b"two\x1b[201~");
        harness.type_bytes(first).await.unwrap();
        assert_eq!(harness.cli_reads(first.len()), first);
        let message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        harness.nothing_reaches_the_cli(Duration::from_millis(100), "the paste goes on");
        harness.type_bytes(rest).await.unwrap();
        assert_eq!(harness.cli_reads(rest.len()), rest);
        harness.plain_claude_input("one two", "");
        harness.nothing_reaches_the_cli(Duration::from_millis(600), "the person's draft");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        harness.cli_reads_paste("a message");
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// MSG-33. A message waiting behind the person's draft goes in two seconds after the Enter that
    /// submitted it: until then a late redraw could still show the draft.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_33_a_message_waits_two_seconds_after_the_person_s_submission() {
        let home = home("aftersubmission");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", "");
        // MSG-33. Measure the delay after the person's Enter once startup has finished.
        harness.nothing_reaches_the_cli(Duration::from_millis(1600), "initial startup interval");
        harness.type_bytes(b"hi").await.unwrap();
        assert_eq!(harness.cli_reads(2), b"hi");
        harness.plain_claude_input("hi", "");
        let message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        harness.nothing_reaches_the_cli(Duration::from_millis(600), "the person's draft");
        harness.type_bytes(b"\r").await.unwrap();
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        harness.nothing_reaches_the_cli(Duration::from_millis(1600), "a late redraw");
        let paste = b"\x1b[200~a\x1b[201~";
        assert_eq!(
            harness.cli_reads_within(paste.len(), Duration::from_millis(1200)),
            paste,
            "two seconds after Enter the input is still empty"
        );
        harness.cli_reads_body("a message");
        harness.plain_claude_input("a message", "");
        assert_eq!(harness.cli_reads(1), b"\r");
        harness.plain_claude_input("", "");
        assert_delivered(message).await;
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// MSG-39. A key in the same packet as a terminal's report is the person's: the first message
    /// waits for its draw before it probes.
    #[tokio::test(flavor = "multi_thread")]
    async fn msg_39_a_key_in_the_same_packet_as_a_report_is_the_person_s_last_key() {
        let home = home("reportandkeybeforehint");
        let mut harness = started_claude(&home);
        harness.plain_claude_input("", CLAUDE_PLAIN_HINT);
        let input = b"\x1b[Ix";
        harness.type_bytes(input).await.unwrap();
        assert_eq!(harness.cli_reads(input.len()), input);
        harness.plain_claude_input("x", CLAUDE_PLAIN_HINT);
        let _message = harness
            .queue_message("a message", Duration::from_secs(20))
            .await;
        harness
            .nothing_reaches_the_cli(Duration::from_secs(2), "the person's key is drawn by then");
        harness.cli_reads_header("a message");
        harness.stop().await;
        std::fs::remove_dir_all(&home).unwrap();
    }

    // MSG-33, MSG-39, MSG-41. A menu, a view or a search can take the input's place, and only the
    // screen tells it.

    /// A whole frame with the cursor at `row;column`, hidden or shown.
    fn frame(rows: &str, cursor: &str, shown: bool) -> String {
        let show = if shown { 'h' } else { 'l' };
        synchronized(&format!("\x1b[2J\x1b[H{rows}\x1b[{cursor}H\x1b[?25{show}"))
    }

    /// A key can come before the CLI has drawn its input, or while its cursor rests elsewhere. That
    /// says nothing about the input's sign.
    #[tokio::test]
    async fn msg_33_an_empty_row_elsewhere_is_no_input_without_a_sign() {
        let rule = "─".repeat(80);
        for (early, cursor) in [
            (String::new(), "1;1"),
            ("✓ Logged in\r\n".into(), "2;1"),
            (format!("{rule}\r\n\r\nWelcome"), "2;1"),
            (format!("Welcome\r\n\r\n{rule}"), "2;1"),
            (format!("{rule}\r\n❯ \r\n{rule}\r\n"), "4;1"),
            (format!("{rule}\r\n  Search\r\n{rule}"), "2;1"),
            (format!("{rule}\r\n\r\n{rule}"), "2;1"),
        ] {
            for shown in [false, true] {
                let home = facade_base::test_support::TestFolder::new("empty-row-elsewhere");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                let early = frame(&format!("\x1b[?2004h{early}"), cursor, shown);
                read_output(&mut actor, &mut cli, early.as_bytes()).await;
                write_person_bytes(&mut actor, &mut cli, b"a\x7f").await;
                let input = frame(&format!("{rule}\r\n❯ \r\n{rule}"), "2;3", true);
                read_output(&mut actor, &mut cli, input.as_bytes()).await;
                let deadline = Instant::now() + Duration::from_secs(40);
                let _result = queue_a_message(&mut actor, &messages, deadline);
                advance_delivery(&mut actor, 3_000).await;
                assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{early:?}");
            }
        }
    }

    /// MSG-41. A stored box that does not read counts as none: the first message checks the line.
    #[tokio::test]
    async fn msg_41_a_damaged_or_missing_box_counts_as_none() {
        for input_box in [
            serde_json::json!(null),
            serde_json::json!(7),
            serde_json::json!("❯ "),
            serde_json::json!({"left": "❯ "}),
            serde_json::json!({"left": 7, "above": "", "below": ""}),
            serde_json::json!({"sign": "❯ ", "row": null}),
        ] {
            let home = facade_base::test_support::TestFolder::new("damaged-box");
            let (messages, _) = messages();
            let facts = serde_json::json!({"counts_turns": true, "input_box": input_box});
            let file = crate::runtime::agent::state::state_file(&home);
            std::fs::write(file, facts.to_string()).unwrap();
            let input = plain_claude_frame("", "");
            let (mut actor, _cli) = recovered_actor(&home, &messages, &input, None).await;
            assert_eq!(actor.typist.stored, None, "{facts}");
            let others = serde_json::to_value(actor.state.kept()).unwrap();
            assert_eq!(others["counts_turns"], true, "{facts}");
            let deadline = Instant::now() + Duration::from_secs(60);
            let _result = queue_a_message(&mut actor, &messages, deadline);
            advance_delivery(&mut actor, 3_000).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{facts}");
        }
    }

    /// MSG-35, MSG-41. The box that a replaced daemon stored is that of the run it stored it for. A
    /// resume that the new daemon adopts has another one.
    #[tokio::test]
    async fn msg_41_a_stored_box_counts_for_its_run_alone() {
        for resume in [None, Some((80, 24))] {
            let home = facade_base::test_support::TestFolder::new("box-of-its-run");
            let (messages, _) = messages();
            let stored = serde_json::json!({"left": "❯ ", "above": "────", "below": "────"});
            let file = crate::runtime::agent::state::state_file(&home);
            std::fs::write(file, serde_json::json!({"input_box": stored}).to_string()).unwrap();
            let input = plain_claude_frame("", "");
            let (actor, _cli) = recovered_actor(&home, &messages, &input, resume).await;
            assert_eq!(actor.typist.stored.is_some(), resume.is_none());
        }
    }

    /// An agent that a new daemon takes back with `home`'s facts, or its resume, adopted at the
    /// size `resume`. Its CLI draws `shown` again.
    async fn recovered_actor(
        home: &Path,
        messages: &Messages,
        shown: &str,
        resume: Option<(u16, u16)>,
    ) -> (Actor, TestCli) {
        let (mut actor, mut cli) = test_actor_unstarted(home, messages, "claude", 80, 24);
        let mut screen = facade_screen::Screen::new(80, 24, 0);
        screen.feed(shown.as_bytes());
        actor.recovered = true;
        actor.screen_start = Some(ScreenStart::Recovered {
            screen: Box::new(screen),
            log: None,
            restart_size: resume,
        });
        actor
            .begin(Begins::Recovered, TerminalColors::default())
            .await;
        read_output(&mut actor, &mut cli, shown.as_bytes()).await;
        advance_delivery(&mut actor, 400).await;
        (actor, cli)
    }

    /// The actor settles an Escape by itself, with no message, key or output after it.
    #[tokio::test]
    async fn msg_39_an_escape_is_settled_while_nothing_else_happens() {
        let home = facade_base::test_support::TestFolder::new("settled-escape");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_unstarted(&home, &messages, "claude", 80, 24);
        let room = Arc::clone(&actor.links.room);
        let (send, commands) = mpsc::channel(4);
        let actor = tokio::spawn(async move {
            let begins = Begins::New {
                allow_auto_answer: false,
            };
            actor.run(commands, begins, TerminalColors::default()).await;
            actor
        });
        for key in [b"\x12", b"\x1b"] {
            let written = room.notified();
            tokio::pin!(written);
            written.as_mut().enable();
            let (reply, accepted) = oneshot::channel();
            let (input, run) = (Input::Raw(key.to_vec()), FIRST_RUN);
            let command = AgentCommand::WriteInput { input, run, reply };
            send.send(command).await.unwrap();
            accepted.await.unwrap().unwrap();
            let limit = Duration::from_secs(5);
            tokio::time::timeout(limit, written).await.unwrap();
            expect_cli_input(&mut cli, key);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let later = Instant::now();
        let (reply, quiet) = oneshot::channel();
        send.send(AgentCommand::Quiesce { reply }).await.unwrap();
        quiet.await.unwrap();
        drop(send);
        let actor = actor.await.unwrap();
        assert!(!actor.person.lone_escape());
        assert!(!actor.person.text.blocked(), "the search is over");
        // MSG-29. The key counts from then on.
        assert!(actor.person.last_key() < Some(later));
    }

    /// MSG-29, MSG-39. No key holds a message once its quiet time is over and the box reads empty:
    /// not Ctrl+R at the input, nor Ctrl+R let go, pasted or answering a question.
    #[tokio::test]
    async fn msg_29_no_key_holds_a_message_once_the_box_reads_empty() {
        for (keys, menu) in [
            ("\x12", false),
            ("\x1b[114;5:3u", false),
            ("\x1b[200~\x12\x1b[201~", false),
            ("\x12", true),
        ] {
            let home = facade_base::test_support::TestFolder::new("no-ctrl-r");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            draw_input(&mut actor, "");
            if menu {
                read_output(&mut actor, &mut cli, synchronized(MENU).as_bytes()).await;
            }
            write_person_bytes(&mut actor, &mut cli, keys.as_bytes()).await;
            draw_input(&mut actor, "");
            let deadline = Instant::now() + Duration::from_secs(60);
            let _result = queue_a_message(&mut actor, &messages, deadline);
            advance_delivery(&mut actor, 31_000).await;
            assert_eq!(pending_delivery_bytes(&actor), HEADER.len(), "{keys:?}");
        }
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
            let begins = Begins::New {
                allow_auto_answer: false,
            };
            actor.run(commands, begins, TerminalColors::default()).await;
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
        assert!(sent_at.elapsed() >= crate::runtime::agent::SLOWEST_DRAW);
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
        let deadline = Instant::now() + facade_base::api_v1::daemon::QUIET_TIMEOUT;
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
        // Pause the clock so slow terminal I/O cannot use up the 50 ms the actor allows
        // for the rest of the focus report after Escape.
        let (keep, held) = hold_clock();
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

        tokio::time::advance(deadline.saturating_duration_since(Instant::now())).await;
        if menu_between {
            let draft = format!("\x1b[?25h{}", plain_claude_frame("a message", ""));
            read_output(&mut actor, &mut cli, draft.as_bytes()).await;
        }
        assert!(shown(&actor).contains("a message"));
        actor.type_next();
        drop(keep);
        held.await.unwrap();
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
