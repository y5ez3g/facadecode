//! Delays the person's Enter keystroke until the CLI displays the preceding input or the timeout
//! expires. Tracks the submitted line across later frames.

use facade_base::model::terminal::InputState;
use tokio::time::Instant;

use super::Actor;
use super::keys::KeysFrom;
use crate::runtime::agent::card::Showed;
use crate::runtime::agent::enter::TypedLine;
use crate::runtime::agent::person::{ComposerKey, ENTER_DRAWN_AFTER, ENTER_READ_AGAIN};

impl Actor {
    /// MSG-58. Keys that go into the input after the person's Enter, a tool's or an Escape of the
    /// person's told from a longer key, end what frames can say of that Enter's line, whatever the
    /// keys are: the line is said only where a frame before them showed the box empty. The
    /// person's other keys end it one by one as they go on (`external_keys`).
    pub(super) fn keys_follow_enter(&mut self, keys: &[ComposerKey]) {
        if !keys.is_empty() {
            self.typed_line = None;
        }
    }

    /// MSG-58. Track the person's line until the box clears. If the last keystroke has yet to appear
    /// (`late`), use what the CLI draws after Enter. Ignore Enter on a message we pasted (`ours`) so
    /// the card does not attribute it to the person (MSG-39).
    pub(super) fn card_entered(&mut self, ours: bool, late: bool) {
        let (keyed, card) = self.card.enter();
        if ours {
            self.typed_line = None;
            return;
        }
        self.typed_line = TypedLine::entered(self.typed_line.take(), keyed, card, late);
    }

    /// Through which byte the input is queued.
    pub(super) fn queued_through(&self) -> u64 {
        self.terminal.input_through() + self.terminal.queued() as u64
    }

    /// An Enter, typed or the person's, asks the CLI to do something. One that answers a question
    /// of the CLI's own, which the screen still shows, may let the start's rows go.
    pub(super) fn enters(&mut self) {
        let state = self.read_screen_input().info.state;
        if state == InputState::Interaction {
            self.drop_start_rows();
        }
        if !self.answering(Some(state)) {
            self.state.asked();
        }
        self.state_changed = true;
    }

    /// A held Enter goes now: an agent that reads its terminal no more cannot see the input drawn.
    pub(super) fn let_enter_go(&mut self) {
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
    pub(super) fn enter_wake(&self) -> Option<Instant> {
        let now = Instant::now();
        let held = self.held_enter.as_ref().map(|enter| {
            let quiet = self
                .drawn_since(enter.sent_through)
                .map(|drawn| (drawn + ENTER_DRAWN_AFTER).max(now + ENTER_READ_AGAIN));
            quiet.map_or(enter.release_at, |at| at.min(enter.release_at))
        });
        let submitted = self.sent_enters.wake(&self.terminal, now);
        held.into_iter().chain(submitted).min()
    }

    pub(super) fn follow_enter(&mut self) {
        let now = Instant::now();
        self.finish_escape(now);
        let finished = self.follow_submitted_enters(now);
        let released = self.follow_held_enter(now);
        if (finished || (released && self.sent_enters.is_empty())) && self.typist.reads_input() {
            self.typist_at = Some(now);
        }
    }

    /// Retires Enter evidence in the order its output became readable.
    pub(super) fn follow_submitted_enters(&mut self, now: Instant) -> bool {
        if self.terminal.delivery_output_pending() {
            return false;
        }
        let count = self.sent_enters.len();
        while !self.sent_enters.is_empty() {
            // Give the typist the chance to settle using this Enter and the ready output before
            // removing it. That output may contain a redraw that withdraws confirmation.
            if self.sent_enters.oldest_is_confirmed(&self.terminal) && self.typist.pasting() {
                self.type_next();
                if self.terminal.delivery_output_pending() {
                    break;
                }
            }
            let Some(enter) = self.sent_enters.settle_oldest(&self.terminal, now) else {
                break;
            };
            self.terminal.finish_observing_submission(enter.through);
            if !enter.taken || self.typed_line.is_some() {
                facade_base::test_points::mark_for_test("submission-untaken");
            }
        }
        self.sent_enters.len() != count
    }

    /// MSG-60. Reads the message box of the frame on the screen, if it is complete and no
    /// synchronized update may still change it.
    pub(super) fn card_follow_frame(&mut self, question: bool) -> Showed {
        if !self
            .card
            .reads(self.typist.stored.is_some(), self.typed_line.is_some())
        {
            return Showed::Nothing;
        }
        let logged = self.screen.as_ref().expect("attached");
        let showed = self.card.frame(
            self.typist.stored.as_ref(),
            &logged.frame(),
            self.typed_line.is_some(),
            question,
        );
        TypedLine::saw(&mut self.typed_line, &showed);
        showed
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
        if whole && complete {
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
            self.sent_enters.sent(over_draft, through);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    //! A line a person types and enters is said, as the message box shows it, once the CLI shows
    //! that it took the line (MSG-58, MSG-60): also when the Enter goes on before the CLI drew the
    //! keys or while it draws a frame, when the terminal reported a key let go, the mouse moving or
    //! the focus changing after the CLI drew the line, and when one read holds several frames the
    //! CLI drew after the Enter, also one that ends in the middle of a character. The tests replay
    //! screen records from the owner's own test, with the person's keys put back before the frames
    //! that drew them and the Enter placed as each test says. The Enter waits out its hold with no
    //! new frame.

    use std::ops::Range;
    use std::time::Duration;

    use facade_base::model::message::Sender;
    use facade_base::terminal::TestCli;
    use facade_base::test_support::TestFolder;
    use facade_kernel::interface::input_box::Shape;

    use super::*;
    use crate::runtime::agent::actor::replay::{Record, feed, recorded_output, records};
    use crate::runtime::agent::actor::tests::{
        advance_delivery, assert_unconfirmed_paste, draw_input, expect_cli_input, issue_delivery,
        next_run, plain_claude_frame, queue_a_message, read_output, read_queued_input, shown,
        store_box, synchronized, test_actor, test_actor_for, test_actor_sized, until_offered,
        write_input, write_person_bytes,
    };
    use crate::runtime::agent::card::CARD_CHARS;
    use crate::runtime::agent::state::state_file;
    use crate::runtime::agent::terminal::TerminalEvent;
    use crate::runtime::agent::typist::{DeliveryWrite, MessageTyping, Typing};
    use crate::runtime::agent::{Input, Submission};
    use crate::runtime::test_support::ledger::{message, messages, number, post_new};

    /// Devin 3000.17.16 on macOS, from its start at 108×57 until it shows its working hint after
    /// `hi`. The plan's remaining share is replaced with equal-width text.
    const DEVIN: &[u8] = include_bytes!(
        "../../../../../drivers/src/devin/cases/agent/devin-3000.17.16-macos-fast-enter.log"
    );
    /// After this record Devin asks whether to switch its theme, and the person answers with Enter.
    const DEVIN_THEME: usize = 6;
    /// After this record the person types `hi` and presses Enter. Devin draws `hi` in the next one.
    const DEVIN_TYPED: usize = 15;
    /// The records Devin wrote after the Enter.
    const DEVIN_AFTER: Range<usize> = 16..19;
    /// The record that draws `hi`, and the next one, which ends in the middle of a character.
    const DEVIN_SPLIT: Range<usize> = 16..18;

    /// Devin 3000.17.16 on macOS in VS Code's dark terminal, from its start at 108×57 until it
    /// shows its working hint after `say ok 6`. Devin asks whether to switch to the dark theme it
    /// detected, and the person keeps its light one. The plan's reset time is replaced with
    /// equal-width text.
    const DEVIN_LIGHT: &[u8] = include_bytes!(
        "../../../../../drivers/src/devin/cases/agent/devin-3000.17.16-macos-light-theme.log"
    );
    /// After this record the person presses Down to `No, keep current`.
    const DEVIN_LIGHT_ASKS: usize = 4;
    /// After this record the person presses Enter on it.
    const DEVIN_LIGHT_KEPT: usize = 11;
    /// From the record after this one, Devin draws each key of the line in a record of its own.
    const DEVIN_LIGHT_TYPED: usize = 21;

    /// Codex 0.173.0 on Linux, from its start at 94×45 until it clears its input after `hi`.
    const CODEX: &[u8] = include_bytes!(
        "../../../../../drivers/src/codex/cases/agent/codex-0.173.0-linux-fast-enter.log"
    );
    /// Codex draws the `h` in the record after `CODEX_H`, and the `i` in the record after
    /// `CODEX_I`.
    const CODEX_H: usize = 28;
    const CODEX_I: usize = 39;
    /// In this record Codex draws `hi` in a complete frame.
    const CODEX_DRAWN: usize = 47;
    /// Codex begins a frame in this record, a synchronized update that the next one ends.
    const CODEX_DRAWING: usize = 48;
    /// The records Codex wrote after the Enter.
    const CODEX_AFTER: Range<usize> = 49..61;

    /// What VS Code's terminal writes between the drawn line and the Enter: the `i` let go, once
    /// the CLI pushes the kitty keyboard flags 7 as Codex does; a mouse motion, for its any-motion
    /// tracking (1003); and the focus coming back, for its focus reports (1004).
    const REPORTS: [(&str, &[u8]); 3] = [
        ("key release", b"\x1b[105;1:3u"),
        ("mouse motion", b"\x1b[<35;40;2M"),
        ("focus in", b"\x1b[I"),
    ];

    /// The log's records as the actor reads them, each with the index of its last record. The
    /// records in `together` come in one read, as they do when the actor reads them late.
    fn reads(log: &'static [u8], together: Range<usize>) -> Vec<(usize, Vec<u8>)> {
        let mut reads: Vec<(usize, Vec<u8>)> = Vec::new();
        for (index, output) in recorded_output(log).into_iter().enumerate() {
            match reads.last_mut() {
                Some((last, read)) if together.contains(last) && together.contains(&index) => {
                    read.extend_from_slice(output);
                    *last = index;
                }
                _ => reads.push((index, output.to_vec())),
            }
        }
        reads
    }

    async fn replay(actor: &mut Actor, cli: &mut TestCli, read: &[u8]) {
        feed(actor, Record::Output(read));
        read_queued_input(actor, cli).await;
    }

    async fn advance(by: Duration) {
        tokio::time::pause();
        tokio::time::advance(by).await;
        tokio::time::resume();
    }

    /// The person types `keys` a key at a time, quickly.
    async fn person_types(actor: &mut Actor, cli: &mut TestCli, keys: &str) {
        for key in keys.as_bytes().chunks(1) {
            write_person_bytes(actor, cli, key).await;
            advance(Duration::from_millis(60)).await;
        }
    }

    /// The person presses Enter: the actor's loop follows the held Enter each time it wakes, with
    /// no new frame from the CLI, until the Enter reaches the CLI.
    async fn person_enters(actor: &mut Actor, cli: &mut TestCli) {
        actor
            .take_input(Input::Raw(b"\r".to_vec()), actor.run)
            .unwrap();
        while actor.held_enter.is_some() {
            let wake = actor.enter_wake().expect("a held Enter wakes the actor");
            advance(wake.saturating_duration_since(Instant::now())).await;
            actor.follow_enter();
        }
        actor.release_held();
        write_input(actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(cli, b"\r");
    }

    fn said(actor: &Actor) -> Option<(&str, &str)> {
        actor
            .state
            .said_line()
            .map(|said| (said.text.as_str(), said.from.as_str()))
    }

    /// In the owner's test, Devin on macOS drew `hi` only after the Enter's hold ended.
    #[tokio::test]
    async fn devin_on_macos_says_a_line_entered_before_it_drew_it() {
        let mut wrong = Vec::new();
        for together in [0..0, DEVIN_AFTER, DEVIN_SPLIT] {
            let home = facade_base::test_support::TestFolder::new("typed-line-devin");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 108, 57).await;
            for (index, read) in reads(DEVIN, together.clone()) {
                replay(&mut actor, &mut cli, &read).await;
                if index == DEVIN_THEME {
                    assert_eq!(
                        actor.read_screen_input().info.state,
                        InputState::Interaction
                    );
                    person_enters(&mut actor, &mut cli).await;
                }
                if index == DEVIN_TYPED {
                    person_types(&mut actor, &mut cli, "hi").await;
                    person_enters(&mut actor, &mut cli).await;
                }
            }
            if said(&actor) != Some(("hi", "human")) {
                wrong.push((
                    together,
                    said(&actor).map(|(text, from)| format!("{from}: {text}")),
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// In the owner's test, Devin on macOS asked whether to switch to the dark theme it detected,
    /// and the person kept its light one. Its input then shows a hint no probe has read, and the
    /// line the person typed after it is said.
    #[tokio::test]
    async fn devin_on_macos_says_a_line_typed_after_its_theme_question() {
        let home = facade_base::test_support::TestFolder::new("typed-line-devin-light");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 108, 57).await;
        let line = b"say ok 6";
        for (index, read) in reads(DEVIN_LIGHT, 0..0) {
            replay(&mut actor, &mut cli, &read).await;
            if index == DEVIN_LIGHT_ASKS {
                write_person_bytes(&mut actor, &mut cli, b"\x1b[B").await;
            }
            if index == DEVIN_LIGHT_KEPT {
                person_enters(&mut actor, &mut cli).await;
            }
            if let Some(key) = index
                .checked_sub(DEVIN_LIGHT_TYPED)
                .and_then(|at| line.get(at..at + 1))
            {
                advance(Duration::from_millis(60)).await;
                write_person_bytes(&mut actor, &mut cli, key).await;
            }
            if index == DEVIN_LIGHT_TYPED + line.len() {
                advance(Duration::from_millis(60)).await;
                person_enters(&mut actor, &mut cli).await;
            }
        }
        assert_eq!(said(&actor), Some(("say ok 6", "human")));
    }

    /// An Escape whose wait for the rest of a sequence ends is a key that edits the input, also
    /// where the actor's own timer ends that wait: the line no frame showed before it is not said.
    #[tokio::test]
    async fn an_escape_after_the_enter_ends_the_line_no_frame_showed() {
        let home = facade_base::test_support::TestFolder::new("typed-line-escape");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 108, 57).await;
        for (index, read) in reads(DEVIN, 0..0) {
            replay(&mut actor, &mut cli, &read).await;
            if index == DEVIN_THEME {
                person_enters(&mut actor, &mut cli).await;
            }
            if index == DEVIN_TYPED {
                person_types(&mut actor, &mut cli, "hi").await;
                person_enters(&mut actor, &mut cli).await;
                write_person_bytes(&mut actor, &mut cli, b"\x1b").await;
                let due = actor.person.pending_escape_deadline().unwrap();
                advance(due.saturating_duration_since(Instant::now())).await;
                actor.finish_escape(Instant::now());
            }
        }
        assert_eq!(said(&actor), None);
    }

    /// A CLI that draws the line, then in the same read clears it in a synchronized update, has the
    /// line said: the frame before the update is whole, as Muse Code draws its input around an
    /// Enter.
    #[tokio::test]
    async fn a_line_drawn_just_before_an_update_that_clears_it_is_said() {
        let home = facade_base::test_support::TestFolder::new("typed-line-before-update");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        person_types(&mut actor, &mut cli, "ship it").await;
        person_enters(&mut actor, &mut cli).await;
        let read = plain_claude_frame("ship it", "") + &synchronized(&plain_claude_frame("", ""));
        replay(&mut actor, &mut cli, read.as_bytes()).await;
        assert_eq!(said(&actor), Some(("ship it", "human")));
    }

    /// Another Enter over a line the CLI did not take, pressed 6 seconds later as a person does,
    /// says the line as the box shows it, with its paste's placeholder (MSG-58).
    #[tokio::test]
    async fn an_enter_again_long_after_one_the_cli_did_not_take_says_its_paste() {
        let home = facade_base::test_support::TestFolder::new("typed-line-enter-again-late");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let first = "[Pasted text #1 +1 lines]";
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(first, "").as_bytes(),
        )
        .await;
        person_enters(&mut actor, &mut cli).await;
        // The CLI does not take the line, and draws it again after the person waited.
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(first, "").as_bytes(),
        )
        .await;
        advance(Duration::from_secs(6)).await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame(first, "").as_bytes(),
        )
        .await;
        person_enters(&mut actor, &mut cli).await;
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        assert_eq!(said(&actor), Some((first, "human")));
    }

    /// A line the CLI shows as taken only 6 seconds after the person's Enter, past the 4 seconds in
    /// which a frame says it, is not said. The next line, which the CLI shows with the same
    /// placeholder for a new paste of the same size, is said as the box shows it (MSG-58).
    #[tokio::test]
    async fn a_line_taken_after_4_seconds_is_not_said_nor_kept_for_the_next_line() {
        for (hidden, late, enter_first, wait_last) in [
            (false, true, false, false),
            (true, true, false, false),
            (true, false, false, false),
            (true, false, true, false),
            (true, false, false, true),
        ] {
            let home = facade_base::test_support::TestFolder::new("typed-line-disappears");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            let placeholder = "[Pasted text #1 +1 lines]";
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"\x1b[200~a\rb\x1b[201~").await;
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame(placeholder, "").as_bytes(),
            )
            .await;
            person_enters(&mut actor, &mut cli).await;
            if !hidden {
                replay(
                    &mut actor,
                    &mut cli,
                    plain_claude_frame(placeholder, "").as_bytes(),
                )
                .await;
            }
            if late {
                advance(Duration::from_secs(6)).await;
            }
            if hidden {
                replay(&mut actor, &mut cli, b"\x1b[2J\x1b[HWorking").await;
            } else {
                replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            }
            if late {
                assert_eq!(said(&actor), None);
            } else if !wait_last {
                advance(Duration::from_secs(6)).await;
            }
            write_person_bytes(&mut actor, &mut cli, b"\x1b[200~c\rd\x1b[201~ new").await;
            let next = format!("{placeholder} new");
            if enter_first {
                person_enters(&mut actor, &mut cli).await;
                replay(
                    &mut actor,
                    &mut cli,
                    plain_claude_frame(&next, "").as_bytes(),
                )
                .await;
            } else {
                replay(
                    &mut actor,
                    &mut cli,
                    plain_claude_frame(&next, "").as_bytes(),
                )
                .await;
                if wait_last {
                    advance(Duration::from_secs(6)).await;
                }
                person_enters(&mut actor, &mut cli).await;
            }
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            assert_eq!(
                said(&actor),
                Some((next.as_str(), "human")),
                "enter first: {enter_first}, wait last: {wait_last}"
            );
        }
    }

    /// MSG-58. A key after an Enter the CLI did not take ends the line, whatever the key: a cursor
    /// move, text or a key that may empty the input, whether the person presses it, also as the
    /// kitty keyboard protocol sends it, or an agent sends it. The box after it says nothing of
    /// that line, also where the CLI draws it before the person's Escape is known to be a key of
    /// its own.
    #[tokio::test]
    async fn msg_58_a_key_after_the_enter_ends_the_line() {
        let mut wrong = Vec::new();
        for (name, bytes, agent) in [
            ("Backspace", b"\x7f".as_slice(), false),
            ("Backspace", b"\x7f", true),
            ("Ctrl+W", b"\x17", false),
            ("Ctrl+W", b"\x17", true),
            ("Tab", b"\t", false),
            ("Tab", b"\t", true),
            ("Ctrl+C", b"\x03", false),
            ("Ctrl+C", b"\x03", true),
            ("Esc", b"\x1b", false),
            ("Esc", b"\x1b", true),
            ("Shift+Tab", b"\x1b[Z", false),
            ("Shift+Tab", b"\x1b[Z", true),
            ("Left", b"\x1b[D", false),
            ("Left", b"\x1b[D", true),
            ("Ctrl+A", b"\x01", false),
            ("Ctrl+A", b"\x01", true),
            ("Ctrl+A", b"\x1b[97;5u", false),
            ("x", b"x", false),
        ] {
            let home = facade_base::test_support::TestFolder::new("typed-line-key-ends");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            person_types(&mut actor, &mut cli, "hi").await;
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame("hi", "").as_bytes(),
            )
            .await;
            person_enters(&mut actor, &mut cli).await;
            // The CLI does not take the line.
            replay(
                &mut actor,
                &mut cli,
                plain_claude_frame("hi", "").as_bytes(),
            )
            .await;
            if agent {
                let typing = Typing::keys(&[name.into()]).unwrap();
                actor.take_input(Input::Typed(typing), actor.run).unwrap();
                write_input(&mut actor).await;
                actor.take_terminal(TerminalEvent::Wrote);
                expect_cli_input(&mut cli, bytes);
            } else {
                write_person_bytes(&mut actor, &mut cli, bytes).await;
            }
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            if let Some((text, _)) = said(&actor) {
                wrong.push((name, bytes, agent, text.to_owned()));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");

        // MSG-58. A key in the same write can also end the line.
        let mut wrong = Vec::new();
        for enter in [b"\x1b[13u".as_slice(), b"\x1b[13;28;13;1;0;1_"] {
            for (next, report) in [
                (b"x".as_slice(), false),
                (b"\x1b[D", false),
                (b"\x1b[I", true),
                (b"\x1b[13;1:3u", true),
            ] {
                for together in [false, true] {
                    let home =
                        facade_base::test_support::TestFolder::new("typed-line-key-with-enter");
                    let (messages, _) = messages();
                    let (mut actor, mut cli) = test_actor(&home, &messages).await;
                    store_box(&mut actor);
                    write_person_bytes(&mut actor, &mut cli, b"x").await;
                    draw_input(&mut actor, "one");
                    if together {
                        write_person_bytes(&mut actor, &mut cli, &[enter, next].concat()).await;
                    } else {
                        write_person_bytes(&mut actor, &mut cli, enter).await;
                        write_person_bytes(&mut actor, &mut cli, next).await;
                    }
                    draw_input(&mut actor, "");
                    if said(&actor) != report.then_some(("one", "human")) {
                        let got = said(&actor).map(|(text, _)| text.to_owned());
                        wrong.push((enter, next, together, got));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");

        // A following key may start the next line in that same write.
        let mut wrong = Vec::new();
        for (keys, then, line) in [
            (b"x\x1b[13un".as_slice(), b"".as_slice(), None),
            (b"x\x1b[13;28;13;1;0;1_n", b"", None),
            (b"x\x1b[13u", b"n", None),
            (b"x\x1b[13u", b"", Some("next")),
        ] {
            let home = facade_base::test_support::TestFolder::new("typed-line-keys-in-one-write");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            store_box(&mut actor);
            write_person_bytes(&mut actor, &mut cli, keys).await;
            if !then.is_empty() {
                write_person_bytes(&mut actor, &mut cli, then).await;
            }
            draw_input(&mut actor, "next");
            draw_input(&mut actor, "");
            if said(&actor) != line.map(|text| (text, "human")) {
                wrong.push((keys, then, said(&actor).map(|(text, _)| text.to_owned())));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// Codex draws in synchronized updates, and the Enter's hold can end while one is open, as it
    /// did in the owner's test on Linux: the frame that update ends with shows the line.
    #[tokio::test]
    async fn codex_on_linux_says_a_line_entered_while_it_draws_a_frame() {
        let mut wrong = Vec::new();
        for together in [0..0, CODEX_AFTER] {
            let home = facade_base::test_support::TestFolder::new("typed-line-codex-drawing");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 94, 45).await;
            for (index, read) in reads(CODEX, together.clone()) {
                replay(&mut actor, &mut cli, &read).await;
                match index {
                    CODEX_H => person_types(&mut actor, &mut cli, "h").await,
                    CODEX_I => person_types(&mut actor, &mut cli, "i").await,
                    CODEX_DRAWING => {
                        assert!(actor.screen().screen().is_drawing());
                        person_enters(&mut actor, &mut cli).await;
                    }
                    _ => {}
                }
            }
            if said(&actor) != Some(("hi", "human")) {
                wrong.push((
                    together,
                    said(&actor).map(|(text, from)| format!("{from}: {text}")),
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// A report after Codex drew `hi` edits nothing, so the drawn line is what the Enter submits.
    #[tokio::test]
    async fn codex_on_linux_says_a_line_entered_after_a_terminal_report() {
        let mut wrong = Vec::new();
        for (name, report) in REPORTS {
            let home = facade_base::test_support::TestFolder::new("typed-line-codex-report");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "codex", 94, 45).await;
            for (index, read) in reads(CODEX, 0..0) {
                replay(&mut actor, &mut cli, &read).await;
                match index {
                    CODEX_H => person_types(&mut actor, &mut cli, "h").await,
                    CODEX_I => person_types(&mut actor, &mut cli, "i").await,
                    CODEX_DRAWN => {
                        assert_eq!(actor.person.text.line(), Some("hi"));
                        write_person_bytes(&mut actor, &mut cli, report).await;
                        person_enters(&mut actor, &mut cli).await;
                    }
                    _ => {}
                }
            }
            if said(&actor) != Some(("hi", "human")) {
                wrong.push((
                    name,
                    said(&actor).map(|(text, from)| format!("{from}: {text}")),
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// Keys typed and entered while the CLI shows no message box, as while it works, are not said,
    /// also where the CLI shows an empty box after the Enter: the card reads the box, not the keys.
    /// The agent's state, its public record and its saved state hold none of them (MSG-58).
    #[tokio::test]
    async fn msg_58_keys_no_box_showed_are_not_said() {
        const WORDS: &str = "fictional words";
        let paste = format!("\x1b[200~{WORDS}\x1b[201~");
        let mut wrong = Vec::new();
        for keys in [WORDS.to_owned(), paste.clone(), format!("{paste} and more")] {
            let home = facade_base::test_support::TestFolder::new("typed-line-no-box");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            actor.start_keeping();
            replay(&mut actor, &mut cli, b"\x1b[2J\x1b[HWorking").await;
            write_person_bytes(&mut actor, &mut cli, keys.as_bytes()).await;
            person_enters(&mut actor, &mut cli).await;
            replay(&mut actor, &mut cli, b"\r\ndone\r\n").await;
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            actor.publish_state();
            let public = actor
                .links
                .shared
                .record
                .lock()
                .unwrap()
                .status
                .said
                .clone();
            actor.stop_keeping().await;
            let saved = std::fs::read_to_string(state_file(&actor.folder)).unwrap();
            if said(&actor).is_some() || public.is_some() || saved.contains(WORDS) {
                wrong.push(keys);
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// MSG-60. Claude Code's input on an 80 by 24 screen, made up for the tests of long lines, with
    /// `rows` of a draft between two borders above a footer. Where `room` rows are fewer, the input
    /// shows its last `room` rows, the first of them without the prompt; rows the screen has no
    /// room for push the top border and the first rows off it. The cursor stands after the last
    /// row.
    fn long_frame(rows: &[String], room: usize) -> String {
        let scrolled = rows.len() > room;
        let shown = &rows[rows.len().saturating_sub(room)..];
        let mut lines = vec!["earlier output".to_owned(), "─".repeat(80)];
        for (index, row) in shown.iter().enumerate() {
            let prompt = if index == 0 && !scrolled {
                "❯\u{a0}"
            } else {
                "  "
            };
            lines.push(format!("{prompt}{row}"));
        }
        lines.push("─".repeat(80));
        lines.push("  ? for shortcuts".to_owned());
        let lines = &lines[lines.len().saturating_sub(24)..];
        let mut frame = String::from("\x1b[?2004h\x1b[2J");
        for (index, line) in lines.iter().enumerate() {
            frame.push_str(&format!("\x1b[{};1H{line}", index + 1));
        }
        let last = shown.last().map_or(0, |row| width(row));
        frame.push_str(&format!("\x1b[{};{}H", lines.len() - 2, 3 + last));
        frame
    }

    fn width(text: &str) -> usize {
        text.chars()
            .map(|c| {
                if ('\u{2e80}'..='\u{9fff}').contains(&c) {
                    2
                } else {
                    1
                }
            })
            .sum()
    }

    /// A draft wrapped into rows of 78 columns, as the input above draws it.
    fn wrapped(text: &str) -> Vec<String> {
        let mut rows = vec![String::new()];
        for c in text.chars() {
            if width(rows.last().unwrap()) + width(&c.to_string()) > 78 {
                rows.push(String::new());
            }
            rows.last_mut().unwrap().push(c);
        }
        rows
    }

    /// The first `count` characters of `text`.
    fn first(text: &str, count: usize) -> String {
        text.chars().take(count).collect()
    }

    /// `text` typed `step` characters at a time: each draft, wrapped as the input draws it.
    fn growing(text: &str, step: usize) -> Vec<Vec<String>> {
        let chars: Vec<char> = text.chars().collect();
        (1..=chars.len().div_ceil(step))
            .map(|n| {
                wrapped(
                    &chars[..(n * step).min(chars.len())]
                        .iter()
                        .collect::<String>(),
                )
            })
            .collect()
    }

    /// MSG-60. A long line is said as its first 256 characters and "…", each a code point whatever
    /// its width, with no box stored, the box learned from the first key (MSG-61): typed over
    /// several rows, joined where a row reaches the box's edge; in one whose start went off the
    /// screen once 256 showed; edited at its start while the start shows; in Chinese. A line of 256
    /// characters is said whole. A paste the CLI folds is said as the box shows it. Where the start
    /// goes off the screen sooner, as in an input that shows only its last rows or at a long paste,
    /// the line is said as what the box showed last with its start and "…".
    #[tokio::test]
    async fn msg_60_a_long_line_is_said_as_its_first_256_characters() {
        let typed = "The quick brown fox jumps over the old dog. ".repeat(8);
        let typed = typed.trim_end();
        let chinese = "看一下这个文件里的函数为什么会在启动时卡住然后告诉我怎么修。".repeat(9);
        let edited = format!("One{}", &typed[3..300]);
        let kept = |text: &str| format!("{}…", first(text, CARD_CHARS));
        let mut log: Vec<String> = (1..=100).map(|n| format!("line {n} of the log")).collect();
        log[0] = format!("see this: {}", log[0]);
        let mut edits = growing(&typed[..300], 15);
        edits.push(wrapped(&edited));
        let cases: Vec<(&str, Vec<Vec<String>>, usize, String)> = vec![
            (
                "a folded paste after typed words",
                vec![
                    wrapped("看一下这个 "),
                    wrapped("看一下这个 [Pasted text #1 +20 lines]"),
                ],
                100,
                "看一下这个 [Pasted text #1 +20 lines]".into(),
            ),
            (
                "256 characters",
                growing(&first(typed, CARD_CHARS), 16),
                100,
                first(typed, CARD_CHARS),
            ),
            (
                "257 characters",
                growing(&first(typed, CARD_CHARS + 1), 16),
                100,
                kept(typed),
            ),
            ("typed over 5 rows", growing(typed, 15), 100, kept(typed)),
            (
                "an input that shows its last 3 rows",
                growing(typed, 15),
                3,
                format!("{}…", first(typed, 225)),
            ),
            (
                "typed over 30 rows, the top off the screen",
                growing(&typed.repeat(8), 78),
                100,
                kept(typed),
            ),
            (
                "100 lines pasted after typed words, not folded",
                vec![wrapped("see this: "), log.clone()],
                100,
                "see this:…".into(),
            ),
            (
                "empty rows after the start went off the screen",
                vec![
                    wrapped("see this"),
                    ["see this", "", "", ""].map(String::from).to_vec(),
                ],
                3,
                "see this…".into(),
            ),
            (
                "typed on after such empty rows",
                vec![
                    wrapped("see this"),
                    ["see this", "", "", ""].map(String::from).to_vec(),
                    ["see this", "", "", "end"].map(String::from).to_vec(),
                ],
                3,
                "see this…".into(),
            ),
            (
                "Chinese over 7 rows",
                growing(&chinese, 10),
                100,
                kept(&chinese),
            ),
            (
                "300 typed, then the start edited",
                edits,
                100,
                kept(&edited),
            ),
        ];
        let mut wrong = Vec::new();
        for (name, frames, room, line) in cases {
            let home = facade_base::test_support::TestFolder::new("typed-line-long");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            replay(
                &mut actor,
                &mut cli,
                long_frame(&[String::new()], room).as_bytes(),
            )
            .await;
            for rows in &frames {
                write_person_bytes(&mut actor, &mut cli, b"x").await;
                replay(&mut actor, &mut cli, long_frame(rows, room).as_bytes()).await;
            }
            person_enters(&mut actor, &mut cli).await;
            replay(
                &mut actor,
                &mut cli,
                long_frame(&[String::new()], room).as_bytes(),
            )
            .await;
            if said(&actor) != Some((line.as_str(), "human")) {
                wrong.push((name, said(&actor).map(|(text, _)| text.to_owned())));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// MSG-58. Text another agent types into a stored box, which the person then only enters, is no
    /// line of the person's: nothing is said once the box empties.
    #[tokio::test]
    async fn msg_58_text_a_tool_types_starts_no_line() {
        let home = facade_base::test_support::TestFolder::new("typed-line-tool-text");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        store_box(&mut actor);
        let (typing, mut answer) = Typing::text(
            "tool words".into(),
            false,
            Sender {
                from: "a9@desk".into(),
                from_name: Some("Other".into()),
            },
        )
        .unwrap()
        .with_answer();
        actor.take_input(Input::Typed(typing), actor.run).unwrap();
        actor.type_next();
        write_input(&mut actor).await;
        actor.take_terminal(TerminalEvent::Wrote);
        expect_cli_input(&mut cli, b"\x1b[200~tool words\x1b[201~");
        advance_delivery(&mut actor, 500).await;
        answer.try_recv().unwrap().unwrap();
        draw_input(&mut actor, "tool words");
        person_enters(&mut actor, &mut cli).await;
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        assert_eq!(said(&actor), None);
    }

    /// MSG-58. A message's paste ends the person's line so far: where its Enter left the message in
    /// the box and the delivery failed, the person's own Enter, which sends it, says no line, also
    /// after a key of theirs before the message came.
    #[tokio::test]
    async fn msg_58_an_enter_that_sends_a_message_left_in_the_box_says_no_line() {
        let mut wrong = Vec::new();
        for key_before in [true, false] {
            let home = facade_base::test_support::TestFolder::new("typed-line-failed-paste");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            store_box(&mut actor);
            if key_before {
                write_person_bytes(&mut actor, &mut cli, b"\x1b[C").await;
            }
            draw_input(&mut actor, "");
            let text = "📨 Message m1 from Other (a9@desk)\nreceived";
            let (kept, settled) = post_new(&messages, message(0, "a1"));
            actor.typist.deliver(MessageTyping::new(
                text.into(),
                number(&kept),
                Instant::now() + Duration::from_secs(30),
                Submission {
                    text: "received".into(),
                    sender: Sender {
                        from: "a9@desk".into(),
                        from_name: Some("Other".into()),
                    },
                },
            ));
            advance_delivery(&mut actor, 3000).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, "\x1b[200~📨\x1b[201~".as_bytes());
            draw_input(&mut actor, "📨");
            issue_delivery(&mut actor).await;
            let body = text.trim_start_matches('📨').replace('\n', "\r");
            expect_cli_input(&mut cli, format!("\x1b[200~{body} \x1b[201~").as_bytes());
            let shown = "\x1b[?2004h\x1b[2J\x1b[H─\x1b[79b\r\n❯\u{a0}📨 Message m1 from Other \
                         (a9@desk)\r\n  received \r\n─\x1b[79b\x1b[3;12H";
            replay(&mut actor, &mut cli, shown.as_bytes()).await;
            advance_delivery(&mut actor, 300).await;
            issue_delivery(&mut actor).await;
            expect_cli_input(&mut cli, b"\r");
            // The CLI does not take the message, and its delivery fails.
            advance_delivery(&mut actor, 35_000).await;
            assert_unconfirmed_paste(&settled, true);
            replay(&mut actor, &mut cli, shown.as_bytes()).await;
            person_enters(&mut actor, &mut cli).await;
            replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            if let Some((text, from)) = said(&actor) {
                wrong.push((key_before, text.to_owned(), from.to_owned()));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// MSG-58. A menu that shows in the box's place after a late Enter gives the line no text, nor
    /// does the box once the menu goes: nothing is said.
    #[tokio::test]
    async fn msg_58_a_menu_after_a_late_enter_gives_the_line_no_text() {
        let home = facade_base::test_support::TestFolder::new("typed-line-late-menu");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        store_box(&mut actor);
        write_person_bytes(&mut actor, &mut cli, b"hidden").await;
        person_enters(&mut actor, &mut cli).await;
        let menu = format!(
            "{}\x1b[4;1H  Enter to confirm · Esc to cancel\x1b[2;3H",
            plain_claude_frame("", "1. Approve now")
        );
        replay(&mut actor, &mut cli, synchronized(&menu).as_bytes()).await;
        assert_eq!(
            actor.read_screen_input().info.state,
            InputState::Interaction
        );
        replay(
            &mut actor,
            &mut cli,
            synchronized(&plain_claude_frame("", "")).as_bytes(),
        )
        .await;
        assert_eq!(said(&actor), None);
    }

    /// MSG-58. A frame that shows no box does not show that the CLI took the line: the line the box
    /// showed after a late Enter is not said where the box then goes.
    #[tokio::test]
    async fn msg_58_a_frame_with_no_box_does_not_show_the_line_taken() {
        let home = facade_base::test_support::TestFolder::new("typed-line-box-gone");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        store_box(&mut actor);
        write_person_bytes(&mut actor, &mut cli, b"secret").await;
        person_enters(&mut actor, &mut cli).await;
        replay(
            &mut actor,
            &mut cli,
            plain_claude_frame("prefix", "").as_bytes(),
        )
        .await;
        replay(&mut actor, &mut cli, b"\x1b[2J\x1b[Hbusy").await;
        assert_eq!(said(&actor), None);
    }

    /// MSG-58. Where the box still shows the line after an Enter the CLI did not take, a frame in
    /// which only another row changes says nothing, whether a message stored the box or the
    /// person's typing taught it.
    #[tokio::test]
    async fn msg_58_an_enter_the_cli_ignores_says_nothing_where_only_another_row_changes() {
        let mut wrong = Vec::new();
        for stored in [true, false] {
            let home = facade_base::test_support::TestFolder::new("typed-line-footer");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            if stored {
                store_box(&mut actor);
            }
            draw_input(&mut actor, "");
            write_person_bytes(&mut actor, &mut cli, b"mine").await;
            draw_input(&mut actor, "mine");
            person_enters(&mut actor, &mut cli).await;
            let mut frame = plain_claude_frame("mine", "");
            frame.push_str("\x1b[5;1Hprogress\x1b[2;7H");
            read_output(&mut actor, &mut cli, frame.as_bytes()).await;
            actor.follow_enter();
            if let Some((text, _)) = said(&actor) {
                wrong.push((stored, text.to_owned()));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// MSG-61. Where the cursor shows, the box is learned only from its row: a frame in which first
    /// another row changes, as output, teaches nothing, and the next frame is still compared with
    /// the one before the first key. The line typed is said, whether the box shows it in the frame
    /// after the output's or in the same one.
    #[tokio::test]
    async fn msg_61_a_box_is_learned_from_the_cursor_s_row_not_from_output_that_changed_first() {
        let mut wrong = Vec::new();
        for together in [false, true] {
            let home = facade_base::test_support::TestFolder::new("typed-line-learn-cursor-row");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            let frame = |output: &str, draft: &str| {
                format!(
                    "\x1b[?2004h\x1b[2J\x1b[Hhistory\r\n• {output}\r\n────────\r\n❯ {draft}\r\n\
                     ────────\x1b[4;{}H",
                    3 + draft.len()
                )
            };
            replay(&mut actor, &mut cli, frame("", "").as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"mine").await;
            let first = if together { "mine" } else { "" };
            replay(
                &mut actor,
                &mut cli,
                frame("other output", first).as_bytes(),
            )
            .await;
            if !together {
                replay(
                    &mut actor,
                    &mut cli,
                    frame("other output", "mine").as_bytes(),
                )
                .await;
            }
            person_enters(&mut actor, &mut cli).await;
            replay(&mut actor, &mut cli, frame("other output", "").as_bytes()).await;
            assert!(actor.typist.stored.is_none());
            if said(&actor) != Some(("mine", "human")) {
                wrong.push((together, said(&actor).map(|(text, _)| text.to_owned())));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// MSG-61. A box belongs to its run: the CLI of the next run draws its box in another way, and
    /// the person's first line there has it learned anew.
    #[tokio::test]
    async fn msg_61_a_new_run_learns_its_box_anew() {
        let home = facade_base::test_support::TestFolder::new("box-learned-anew");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        for (prompt, line) in [("❯", "mine"), (">", "yours")] {
            let frame = |draft: &str| {
                let edge = if prompt == ">" { "=" } else { "─" }.repeat(8);
                format!(
                    "\x1b[?2004h\x1b[2J\x1b[Hhistory\r\n{edge}\r\n{prompt} {draft}\r\n{edge}\x1b[3;{}H",
                    3 + draft.len()
                )
            };
            if prompt == ">" {
                cli = next_run(&mut actor).await;
            }
            replay(&mut actor, &mut cli, frame("").as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, line.as_bytes()).await;
            replay(&mut actor, &mut cli, frame(line).as_bytes()).await;
            person_enters(&mut actor, &mut cli).await;
            replay(&mut actor, &mut cli, frame("").as_bytes()).await;
            assert_eq!(said(&actor), Some((line, "human")));
        }
    }

    /// MSG-60, a limit. Where the row above a stored box no longer looks like its upper edge, the
    /// box is not found; while the cursor shows right above a row like its lower edge, the rows
    /// from the screen's top down to the cursor's are read as the box whose start is off the
    /// screen, other text among them.
    #[tokio::test]
    async fn msg_60_a_box_whose_upper_edge_changed_is_read_from_the_screen_s_top() {
        let home = facade_base::test_support::TestFolder::new("typed-line-upper-edge");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        store_box(&mut actor);
        write_person_bytes(&mut actor, &mut cli, b"mine").await;
        let frame =
            plain_claude_frame("mine", "").replacen("─\x1b[79b", "another agent replied", 1);
        replay(&mut actor, &mut cli, frame.as_bytes()).await;
        person_enters(&mut actor, &mut cli).await;
        replay(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
        assert_eq!(said(&actor), Some(("…another agent replied mine", "human")));
    }

    /// MSG-58. A trailing backslash does not change when the card records the line. Use the text
    /// the box shows, even if it omits the backslash or the start has scrolled out of view.
    #[tokio::test]
    async fn msg_58_a_line_that_ends_in_a_backslash_is_said_once_the_box_empties() {
        let mut said_lines = Vec::new();
        for (keys, shown) in [("one", "one"), ("one\\", "one\\"), ("\\", "shown")] {
            let home = facade_base::test_support::TestFolder::new("typed-line-backslash");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            store_box(&mut actor);
            write_person_bytes(&mut actor, &mut cli, keys.as_bytes()).await;
            draw_input(&mut actor, shown);
            person_enters(&mut actor, &mut cli).await;
            read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            said_lines.push(said(&actor).map(|(text, _)| text.to_owned()));
        }
        let expected = ["one", "one\\", "shown"].map(|text| Some(text.to_owned()));
        assert_eq!(said_lines, expected);

        let typed = "The quick brown fox jumps over the old dog. ".repeat(6);
        let home = facade_base::test_support::TestFolder::new("typed-line-scrolled-backslash");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        let empty = long_frame(&[String::new()], 3);
        replay(&mut actor, &mut cli, empty.as_bytes()).await;
        for rows in [wrapped("The quick"), wrapped(&format!("{typed}end\\"))] {
            write_person_bytes(&mut actor, &mut cli, b"x").await;
            replay(&mut actor, &mut cli, long_frame(&rows, 3).as_bytes()).await;
        }
        person_enters(&mut actor, &mut cli).await;
        replay(&mut actor, &mut cli, empty.as_bytes()).await;
        assert_eq!(said(&actor), Some(("The quick…", "human")));
    }

    /// MSG-58. If backslash and Enter insert a line break, the box still holds the draft. The card
    /// records the full line only after a later Enter clears the box.
    #[tokio::test]
    async fn msg_58_an_enter_that_leaves_the_line_in_the_box_says_nothing() {
        let home = facade_base::test_support::TestFolder::new("typed-line-line-break");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        replay(
            &mut actor,
            &mut cli,
            long_frame(&[String::new()], 3).as_bytes(),
        )
        .await;
        write_person_bytes(&mut actor, &mut cli, b"one\\").await;
        let line = [String::from("one\\")];
        replay(&mut actor, &mut cli, long_frame(&line, 3).as_bytes()).await;
        person_enters(&mut actor, &mut cli).await;
        let broken = [String::from("one"), String::new()];
        replay(&mut actor, &mut cli, long_frame(&broken, 3).as_bytes()).await;
        assert_eq!(said(&actor), None);
        write_person_bytes(&mut actor, &mut cli, b"two").await;
        let whole = [String::from("one"), String::from("two")];
        replay(&mut actor, &mut cli, long_frame(&whole, 3).as_bytes()).await;
        person_enters(&mut actor, &mut cli).await;
        replay(
            &mut actor,
            &mut cli,
            long_frame(&[String::new()], 3).as_bytes(),
        )
        .await;
        assert_eq!(said(&actor), Some(("one two", "human")));
    }

    /// MSG-49, MSG-58. In every supported encoding, Enter can count as a request before
    /// the card confirms the line.
    /// The terminal can send Enter as a carriage return,
    /// as the kitty keyboard protocol sends it, as the Windows input mode sends it, and from the
    /// keypad, as the kitty keyboard protocol sends it and in application keypad mode.
    #[tokio::test]
    async fn msg_58_an_enter_in_each_encoding_ends_the_line() {
        let mut wrong = Vec::new();
        for enter in [
            &b"\r"[..],
            b"\x1b[13u",
            b"\x1b[13;28;13;1;0;1_",
            b"\x1b[57414u",
            b"\x1bOM",
        ] {
            let home = facade_base::test_support::TestFolder::new("typed-line-enter-encodings");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor(&home, &messages).await;
            store_box(&mut actor);
            write_person_bytes(&mut actor, &mut cli, b"shown").await;
            draw_input(&mut actor, "shown");
            if enter == b"\r" {
                person_enters(&mut actor, &mut cli).await;
            } else {
                write_person_bytes(&mut actor, &mut cli, enter).await;
            }
            let facts = serde_json::to_value(actor.state.kept()).unwrap();
            assert_eq!(facts["counts_turns"], true, "{enter:?}");
            read_output(&mut actor, &mut cli, plain_claude_frame("", "").as_bytes()).await;
            if said(&actor) != Some(("shown", "human")) {
                wrong.push((enter, said(&actor).map(|(text, _)| text.to_owned())));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// The person's Enter: a carriage return, which the actor holds, or another encoding of it.
    async fn person_enters_as(actor: &mut Actor, cli: &mut TestCli, enter: &[u8]) {
        if enter == b"\r" {
            person_enters(actor, cli).await;
        } else {
            write_person_bytes(actor, cli, enter).await;
        }
    }

    /// MSG-58. With no intervening key, a second Enter retries the same draft. Check combinations
    /// of Enter encodings and writes. The card records the line once the box clears.
    #[tokio::test]
    async fn msg_58_another_enter_in_any_encoding_goes_on_over_the_line_the_cli_did_not_take() {
        let mut wrong = Vec::new();
        for first in [b"\r".as_slice(), b"\x1b[13u"] {
            for second in [b"\r".as_slice(), b"\x1b[13u", b"\x1b[13;28;13;1;0;1_"] {
                let home = facade_base::test_support::TestFolder::new("typed-line-enter-again");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                store_box(&mut actor);
                write_person_bytes(&mut actor, &mut cli, b"x").await;
                draw_input(&mut actor, "one");
                person_enters_as(&mut actor, &mut cli, first).await;
                // The CLI does not take the line.
                draw_input(&mut actor, "one");
                assert!(said(&actor).is_none() && actor.typed_line.is_some());
                person_enters_as(&mut actor, &mut cli, second).await;
                draw_input(&mut actor, "");
                if said(&actor) != Some(("one", "human")) {
                    wrong.push((first, second, said(&actor).map(|(text, _)| text.to_owned())));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// MSG-58. An Enter after a complete frame that shows no box takes no line, though the box
    /// showed one before, in each encoding and with a stored or a learned box: the box shown empty
    /// after it says nothing.
    #[tokio::test]
    async fn msg_58_an_enter_after_a_frame_with_no_box_takes_no_line() {
        let mut wrong = Vec::new();
        for stored in [true, false] {
            for enter in [b"\r".as_slice(), b"\x1b[13u"] {
                let home = facade_base::test_support::TestFolder::new("typed-line-no-box-at-enter");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor(&home, &messages).await;
                if stored {
                    store_box(&mut actor);
                } else {
                    draw_input(&mut actor, "");
                }
                write_person_bytes(&mut actor, &mut cli, b"x").await;
                draw_input(&mut actor, "stale");
                replay(&mut actor, &mut cli, b"\x1b[2J\x1b[Hbusy").await;
                assert_ne!(
                    actor.read_screen_input().info.state,
                    InputState::Interaction
                );
                assert!(actor.whole_frame() && actor.keys_drawn());
                person_enters_as(&mut actor, &mut cli, enter).await;
                draw_input(&mut actor, "");
                if let Some((text, _)) = said(&actor) {
                    wrong.push((stored, enter, text.to_owned()));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// The person's text, a hint and a completion of a made-up CLI, each in a color of its own.
    const TEXT: &str = "\x1b[38;5;11m";
    const HINT: &str = "\x1b[38;5;12m";
    const COMPLETION: &str = "\x1b[38;5;13m";

    /// A frame of a made-up CLI: a row over the box, the box, and the cursor `column` columns after
    /// its prompt, shown or hidden.
    fn box_frame(over: &str, input: &str, column: usize, shown: bool) -> String {
        let cursor = if shown { 'h' } else { 'l' };
        format!(
            "\x1b[?2004h\x1b[2J\x1b[H{over}\r\n────────\r\n> {input}\x1b[m\r\n────────\r\nfooter\
             \x1b[3;{}H\x1b[?25{cursor}",
            3 + column
        )
    }

    /// An actor whose CLI drew `frame`, with that box stored or still to learn.
    async fn boxed_actor(folder: &str, stored: bool, frame: &str) -> (TestFolder, Actor, TestCli) {
        let home = TestFolder::new(folder);
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor(&home, &messages).await;
        actor.typist.stored = stored.then(|| Shape {
            left: "> ".into(),
            above: "────────".into(),
            below: "────────".into(),
        });
        replay(&mut actor, &mut cli, frame.as_bytes()).await;
        (home, actor, cli)
    }

    /// MSG-61. With the cursor hidden, a first key that replaces a hint teaches the box, whatever
    /// other rows change with it, also where the hint wrapped and the rows under it move up.
    /// Without a hint at the cursor, rows under the box may lose faint or colored text. Where one
    /// loses other text, gains text or moves it, the card learns nothing.
    #[tokio::test]
    async fn msg_61_a_key_that_replaces_a_hint_teaches_the_box_though_other_rows_change() {
        let line = Some(("ok", "human"));
        let faint = box_frame("", "", 0, false).replace("footer", "\x1b[2mfooter\x1b[m");
        let tips = |hint: &str| box_frame("tips", hint, 0, false);
        let row = |row: &str| box_frame("", "", 0, false).replace("footer", row);
        for (before, footer, line) in [
            (tips(&format!("{HINT}Write here")), "footer", line),
            (
                tips(&format!("{HINT}Write\r\n  here or\r\n  there")),
                "footer",
                line,
            ),
            (faint, "", line),
            (row("footer\x1b[2m tip\x1b[m"), "footer", line),
            (row("footer\x1b[36m tip\x1b[m"), "footer", line),
            (row("footer\x1b[2m tip\x1b[m"), "footer new", None),
            (row("\x1b[2mtip \x1b[mfooter"), "footer", None),
            (row("footer tip"), "footer", None),
            (tips(""), "footer", None),
        ] {
            let (_home, mut actor, mut cli) = boxed_actor("learn-over-hint", false, &before).await;
            write_person_bytes(&mut actor, &mut cli, b"ok").await;
            let typed = box_frame("", "ok", 2, false).replace("footer", footer);
            replay(&mut actor, &mut cli, typed.as_bytes()).await;
            person_enters(&mut actor, &mut cli).await;
            replay(&mut actor, &mut cli, before.as_bytes()).await;
            assert_eq!(said(&actor), line, "{before:?}");
        }
    }

    /// MSG-60. With the cursor hidden, text in a color is the person's where the hint before their
    /// key had another one, in a learned box and in a stored one. A frame that ends in the middle
    /// of the hint reads empty, and the color stays known for a line that starts at such a frame.
    /// While no hint has shown its color, colored text is left out.
    #[tokio::test]
    async fn msg_60_with_the_cursor_hidden_only_the_hint_s_color_is_left_out() {
        for stored in [false, true] {
            let hint = box_frame("tips", &format!("{HINT}Write here"), 0, false);
            let half = box_frame("tips", &format!("{HINT}Wri"), 3, false);
            let (_home, mut actor, mut cli) = boxed_actor("hint-color", stored, &hint).await;
            for line in ["one", "two"] {
                write_person_bytes(&mut actor, &mut cli, line.as_bytes()).await;
                let typed = box_frame("", &format!("{TEXT}{line}"), 3, false);
                replay(&mut actor, &mut cli, typed.as_bytes()).await;
                person_enters(&mut actor, &mut cli).await;
                replay(&mut actor, &mut cli, half.as_bytes()).await;
                assert_eq!(said(&actor), Some((line, "human")), "stored {stored}");
            }
        }
        let empty = box_frame("tips", "", 0, false);
        let (_home, mut actor, mut cli) = boxed_actor("no-hint-color", true, &empty).await;
        write_person_bytes(&mut actor, &mut cli, b"one").await;
        let typed = box_frame("", &format!("{TEXT}one"), 3, false);
        replay(&mut actor, &mut cli, typed.as_bytes()).await;
        person_enters(&mut actor, &mut cli).await;
        replay(&mut actor, &mut cli, empty.as_bytes()).await;
        assert_eq!(said(&actor), None);
    }

    /// MSG-60. A completion the CLI draws after the shown cursor in a color of its own is not the
    /// person's text. Text after a cursor the person moved back stays where any of it has the color
    /// of the text before it, also a word that the CLI gives a color of its own, and where only
    /// spaces stand before the cursor.
    #[tokio::test]
    async fn msg_60_a_completion_after_the_cursor_is_left_out() {
        for (input, column, line) in [
            (format!("{TEXT}say hi{COMPLETION} there"), 6, "say hi"),
            (format!("say hi{COMPLETION} there"), 6, "say hi"),
            (format!("{TEXT}say hi"), 3, "say hi"),
            (format!("say {COMPLETION}hi\x1b[m now"), 4, "say hi now"),
            (format!("{TEXT}  fix it"), 1, "fix it"),
        ] {
            let empty = box_frame("", "", 0, true);
            let (_home, mut actor, mut cli) = boxed_actor("completion", false, &empty).await;
            write_person_bytes(&mut actor, &mut cli, b"s").await;
            let first = box_frame("", "s", 1, true);
            replay(&mut actor, &mut cli, first.as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"ay hi").await;
            let typed = box_frame("", &input, column, true);
            replay(&mut actor, &mut cli, typed.as_bytes()).await;
            person_enters(&mut actor, &mut cli).await;
            replay(&mut actor, &mut cli, empty.as_bytes()).await;
            assert_eq!(said(&actor), Some((line, "human")), "{input:?}");
        }
    }

    /// MSG-58. After the Enter, text in the default color is the CLI's if the cursor is at the
    /// start of the box and the text does not start with the line. The line is then said, whether
    /// the cursor shows, and whether the CLI shows the hint from before the line or another. While
    /// the box shows the line itself with the cursor at its start, the line waits.
    #[tokio::test]
    async fn msg_58_a_hint_in_the_default_color_after_the_enter_says_the_line() {
        for shown in [true, false] {
            for hint in ["Write here", "Wait or write on"] {
                for stored in [false, true] {
                    let before = box_frame("", "Write here", 0, shown);
                    let (_home, mut actor, mut cli) =
                        boxed_actor("default-hint", stored, &before).await;
                    write_person_bytes(&mut actor, &mut cli, b"ok").await;
                    let typed = box_frame("", "ok", 2, shown);
                    replay(&mut actor, &mut cli, typed.as_bytes()).await;
                    write_person_bytes(&mut actor, &mut cli, b"\x01").await;
                    let start = box_frame("", "ok", 0, shown);
                    replay(&mut actor, &mut cli, start.as_bytes()).await;
                    person_enters(&mut actor, &mut cli).await;
                    let waits = box_frame("other output", "ok", 0, shown);
                    replay(&mut actor, &mut cli, waits.as_bytes()).await;
                    assert_eq!(said(&actor), None, "{shown} {hint} {stored}");
                    let after = box_frame("", hint, 0, shown);
                    replay(&mut actor, &mut cli, after.as_bytes()).await;
                    let line = Some(("ok", "human"));
                    assert_eq!(said(&actor), line, "{shown} {hint} {stored}");
                }
            }
        }
    }

    /// MSG-58. A key or a paste of the person's after the Enter ends the line: a hint in the box
    /// then says nothing. This held before text at the cursor could say a line, and guards that it
    /// still does.
    #[tokio::test]
    async fn msg_58_a_hint_after_another_key_or_a_paste_says_nothing() {
        for next in [b"x".as_slice(), b"\x1b[200~more\x1b[201~"] {
            let before = box_frame("", "Write here", 0, true);
            let (_home, mut actor, mut cli) = boxed_actor("hint-after-key", true, &before).await;
            write_person_bytes(&mut actor, &mut cli, b"ok").await;
            let typed = box_frame("", "ok", 2, true);
            replay(&mut actor, &mut cli, typed.as_bytes()).await;
            person_enters(&mut actor, &mut cli).await;
            write_person_bytes(&mut actor, &mut cli, next).await;
            let after = box_frame("", "Wait or write on", 0, true);
            replay(&mut actor, &mut cli, after.as_bytes()).await;
            assert_eq!(said(&actor), None, "{next:?}");
        }
    }

    /// MSG-58. A line that no frame showed before its Enter takes no text from a box whose cursor
    /// is at the start, as that can be a hint. It waits for the frame that shows the line.
    #[tokio::test]
    async fn msg_58_a_line_still_being_drawn_takes_no_text_from_a_hint() {
        let hint = |over| box_frame(over, "Write here", 0, true);
        let (_home, mut actor, mut cli) = boxed_actor("hint-before-line", true, &hint("")).await;
        write_person_bytes(&mut actor, &mut cli, b"ok").await;
        person_enters(&mut actor, &mut cli).await;
        let other = box_frame("", "Wait or write on", 0, true);
        replay(&mut actor, &mut cli, other.as_bytes()).await;
        replay(&mut actor, &mut cli, hint("output").as_bytes()).await;
        assert_eq!(said(&actor), None);
        let typed = box_frame("", "ok", 2, true);
        replay(&mut actor, &mut cli, typed.as_bytes()).await;
        replay(&mut actor, &mut cli, hint("").as_bytes()).await;
        assert_eq!(said(&actor), Some(("ok", "human")));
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

    /// What a person submitted to a CLI whose emptied input shows its submission hint.
    mod said_hint {
        use super::*;

        /// The records of the Devin journal: the one that draws the person's draft, and the first
        /// after their Enter.
        const DRAFT: usize = 16;
        const ENTER_AFTER: usize = 17;
        const WORKING_HINT: &[u8] = b"Guide Devin while it works";

        /// The Windows console journal of Devin 3000.15.14 from its start at 120×30 until the turn
        /// the person began with `1+1` ended. The working folder and the plan's remaining share are
        /// replaced with equal-width text.
        fn journal() -> Vec<Record<'static>> {
            let records = records(include_bytes!(
                "../../../../../drivers/src/devin/cases/agent/devin-said.log"
            ));
            assert_eq!(records.len(), 50);
            records
        }

        async fn person_enters(actor: &mut Actor, cli: &mut TestCli) {
            actor
                .take_input(Input::Raw(b"\r".to_vec()), actor.run)
                .unwrap();
            actor.let_enter_go();
            write_input(actor).await;
            actor.take_terminal(TerminalEvent::Wrote);
            expect_cli_input(cli, b"\r");
        }

        fn said(actor: &Actor) -> Option<(&str, &str)> {
            actor
                .state
                .said_line()
                .map(|said| (said.text.as_str(), said.from.as_str()))
        }

        /// Replays the Devin journal with the person typing `1+1` and pressing Enter, its working
        /// hint replaced by `hint`.
        async fn devin_journal(folder: &str, hint: &[u8]) -> Actor {
            assert_eq!(hint.len(), WORKING_HINT.len());
            let records = journal();
            let home = facade_base::test_support::TestFolder::new(folder);
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_sized(&home, &messages, "devin", 120, 30).await;
            for record in &records[..DRAFT] {
                feed(&mut actor, *record);
                read_queued_input(&mut actor, &mut cli).await;
            }
            write_person_bytes(&mut actor, &mut cli, b"1+1").await;
            feed(&mut actor, records[DRAFT]);
            assert_eq!(actor.person.text.line(), Some("1+1"));
            person_enters(&mut actor, &mut cli).await;
            let mut replaced = 0;
            for record in &records[ENTER_AFTER..] {
                let mut bytes = Vec::new();
                if let Record::Output(output) = record {
                    bytes.extend_from_slice(output);
                    while let Some(at) = bytes
                        .windows(WORKING_HINT.len())
                        .position(|window| window == WORKING_HINT && window != hint)
                    {
                        bytes[at..at + hint.len()].copy_from_slice(hint);
                        replaced += 1;
                    }
                    feed(&mut actor, Record::Output(&bytes));
                } else {
                    feed(&mut actor, *record);
                }
                actor.follow_enter();
            }
            assert_eq!(replaced > 0, hint != WORKING_HINT);
            actor
        }

        // Devin never leaves its input blank: it draws its working hint there while it works.
        #[tokio::test]
        async fn devin_says_what_the_person_submitted() {
            let actor = devin_journal("said-devin", WORKING_HINT).await;
            assert_eq!(said(&actor), Some(("1+1", "human")));
        }

        #[tokio::test]
        async fn devin_says_only_the_typed_text_when_the_hint_changes() {
            let actor = devin_journal("said-devin-other", b"Guide Devin while it waits").await;
            assert_eq!(said(&actor), Some(("1+1", "human")));
        }

        /// A person types `1+1` into `rule`'s composer, drawn by `frame` with the cursor at the
        /// given column, and presses Enter; the CLI then draws `after` there.
        async fn synthetic(
            rule: &str,
            folder: &str,
            frame: impl Fn(&str, usize) -> String,
            after: &str,
        ) -> Actor {
            let home = facade_base::test_support::TestFolder::new(folder);
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_for(&home, &messages, rule).await;
            read_output(&mut actor, &mut cli, frame("", 0).as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"1+1").await;
            read_output(&mut actor, &mut cli, frame("1+1", 3).as_bytes()).await;
            assert_eq!(actor.person.text.line(), Some("1+1"));
            person_enters(&mut actor, &mut cli).await;
            read_output(&mut actor, &mut cli, frame(after, 0).as_bytes()).await;
            assert_eq!(actor.read_screen_input().info.state, InputState::Usable);
            actor.follow_enter();
            actor
        }

        /// Kiro draws its own cursor, one inverse cell, and hides the terminal's.
        fn kiro_frame(input: &str, cursor: usize) -> String {
            let caret = "\x1b[7m \x1b[0m";
            let row = match cursor {
                0 => format!("{caret}{input}"),
                _ => format!("{input}{caret}"),
            };
            synchronized(&format!("\x1b[?25l\x1b[?2004h\x1b[2J\x1b[18;1H› {row}"))
        }

        #[tokio::test]
        async fn kiro_says_what_the_person_submitted() {
            let hint =
                "\x1b[38;5;245mKiro is working · 4s · Type to steer · Ctrl+S to queue\x1b[0m";
            let actor = synthetic("kiro-cli", "said-kiro", kiro_frame, hint).await;
            assert_eq!(said(&actor), Some(("1+1", "human")));
        }

        fn qoder_frame(input: &str, cursor: usize) -> String {
            let border = "─".repeat(80);
            synchronized(&format!(
                "\x1b[?25h\x1b[?2004h\x1b[2J\x1b[21;1H{border}\x1b[22;1H > {input}\x1b[23;1H{border}\x1b[22;{}H",
                4 + cursor,
            ))
        }

        #[tokio::test]
        async fn qoder_says_what_the_person_submitted() {
            let hint = "\x1b[38;2;107;107;107mType your message or @path/to/file\x1b[0m";
            let actor = synthetic("qoder", "said-qoder", qoder_frame, hint).await;
            assert_eq!(said(&actor), Some(("1+1", "human")));
        }

        const DEVIN_HINT: &str = "\x1b[38;2;107;107;107mGuide Devin while it works\x1b[0m";

        fn devin_frame(input: &str, cursor: usize) -> String {
            let border = "─".repeat(80);
            synchronized(&format!(
                "\x1b[?25h\x1b[?2004h\x1b[2J\x1b[21;1H{border}\x1b[22;1H❭ {input}\x1b[23;1H{border}\x1b[22;{}H",
                3 + cursor,
            ))
        }

        // MSG-35. The hint after a person's Enter over Facade's own paste settles nothing and
        // records nothing, whether Devin draws the message's text or its placeholder for it.
        #[tokio::test]
        async fn msg_35_a_hint_after_the_person_s_enter_over_a_paste_records_nothing() {
            for (text, shown) in [
                ("a message".to_string(), "a message "),
                ("a".repeat(801), "[Pasted text #1 (802 chars)]"),
            ] {
                let home = facade_base::test_support::TestFolder::new("said-devin-paste");
                let (messages, _) = messages();
                let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
                read_output(&mut actor, &mut cli, devin_frame("", 0).as_bytes()).await;
                let (kept, settled) = post_new(&messages, message(0, "a1"));
                actor.typist.deliver(MessageTyping::new(
                    text.clone(),
                    number(&kept),
                    Instant::now() + Duration::from_secs(15),
                    Submission {
                        text: text.clone(),
                        sender: Sender::person(),
                    },
                ));
                actor.type_next();
                paste_into(&mut actor, &mut cli, &text, &devin_frame("a", 1)).await;
                // The person's Enter waits out the paste's hold and goes before the paste shows, so
                // it goes before Facade's own.
                actor
                    .take_input(Input::Raw(b"\r".to_vec()), actor.run)
                    .unwrap();
                let hold = actor.typist.paste_hold_until().unwrap();
                tokio::time::pause();
                tokio::time::advance(hold.saturating_duration_since(Instant::now())).await;
                tokio::time::resume();
                actor.release_held();
                let draft = devin_frame(shown, shown.len());
                read_output(&mut actor, &mut cli, draft.as_bytes()).await;
                assert!(super::shown(&actor).contains(shown.trim_end()));
                actor.let_enter_go();
                assert_eq!(actor.terminal.queued(), 1, "{shown}: one manual Enter");
                write_input(&mut actor).await;
                actor.take_terminal(TerminalEvent::Wrote);
                expect_cli_input(&mut cli, b"\r");
                read_output(&mut actor, &mut cli, devin_frame(DEVIN_HINT, 0).as_bytes()).await;
                actor.follow_enter();
                actor.type_next();
                assert_unconfirmed_paste(&settled, false);
                assert_eq!(said(&actor), None, "{shown}");
            }
        }

        // A message that waits for the person's draft to leave has put nothing into the input.
        #[tokio::test]
        async fn devin_says_the_person_s_line_while_a_message_waits() {
            let home = facade_base::test_support::TestFolder::new("said-devin-waiting");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_for(&home, &messages, "devin").await;
            read_output(&mut actor, &mut cli, devin_frame("", 0).as_bytes()).await;
            write_person_bytes(&mut actor, &mut cli, b"1+1").await;
            read_output(&mut actor, &mut cli, devin_frame("1+1", 3).as_bytes()).await;
            let _settled = queue_a_message(
                &mut actor,
                &messages,
                Instant::now() + Duration::from_secs(15),
            );
            actor.type_next();
            person_enters(&mut actor, &mut cli).await;
            read_output(&mut actor, &mut cli, devin_frame(DEVIN_HINT, 0).as_bytes()).await;
            actor.follow_enter();
            assert_eq!(said(&actor), Some(("1+1", "human")));
        }
    }
}
