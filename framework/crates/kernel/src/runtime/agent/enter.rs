//! Checks subsequent screen frames to see whether the CLI accepted the text the person submitted
//! with Enter.
//!
//! This module queries the terminal's input and output positions without performing any terminal
//! I/O. The actor selects the frames to check and acts on the results.

use std::collections::VecDeque;
use std::time::Duration;

use facade_base::model::message::Sender;
use facade_base::model::terminal::InputState;
use facade_screen::CursorRowWrites;
use tokio::time::Instant;

use super::Submission;
use super::card::Showed;
use super::reading::InputReading;
use super::terminal::Terminal;

/// How long the CLI may take to take what an Enter submitted.
const SUBMISSION_TAKEN_TIMEOUT: Duration = Duration::from_secs(4);

/// The person's Enter keystrokes awaiting confirmation, in the order sent to the terminal.
#[derive(Default)]
pub(super) struct SentEnters(VecDeque<SentEnter>);

/// What a person's issued Enter submits, while its output frames are still being read.
struct SentEnter {
    /// Whether a complete draft showed under it.
    over_draft: bool,
    /// The input position of the last byte of the Enter keystroke.
    through: u64,
    until: Instant,
    /// The output position of the frame that first showed the draft was gone.
    cleared_at: Option<u64>,
}

/// The outcome of an Enter keystroke.
pub(super) struct Settled {
    pub(super) through: u64,
    /// Whether the CLI accepted the draft submitted with Enter.
    pub(super) taken: bool,
}

/// The information the actor collects about a frame while an Enter awaits confirmation.
#[derive(Clone, Copy)]
pub(super) struct EnterFrame {
    pub(super) writes: CursorRowWrites,
    /// Whether the frame follows the paste of the message being delivered.
    pub(super) after_paste: bool,
    /// The frame's output position, or `None` if the frame cannot show whether the oldest pending
    /// Enter cleared the input box.
    pub(super) empty_at: Option<u64>,
    /// Whether the CLI drew the frame between the oldest pending Enter and the next one. Such a
    /// frame can show the draft submitted by the second Enter.
    pub(super) before_next: bool,
    /// Whether the input holds a message from Facade Framework.
    pub(super) message_in_input: bool,
}

impl SentEnters {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    /// Records an Enter whose last byte is at input position `through`. `over_draft` indicates
    /// whether the input box showed a complete draft.
    pub(super) fn sent(&mut self, over_draft: bool, through: u64) {
        self.0.push_back(SentEnter {
            over_draft,
            through,
            until: Instant::now() + SUBMISSION_TAKEN_TIMEOUT,
            cleared_at: None,
        });
    }

    /// Whether the next frame can still show the outcome of the oldest pending Enter.
    pub(super) fn watch_frames(&self, terminal: &Terminal) -> bool {
        let before_edit = terminal
            .output_before_following_edit()
            .is_none_or(|before| terminal.output_position() <= before);
        self.0.front().is_some_and(|enter| {
            enter.cleared_at.is_none() && (before_edit || terminal.next_edit_is_provisional())
        })
    }

    /// Uses `reading` to update the oldest pending Enter. If the CLI drew the frame between that
    /// Enter and the next one, also checks the frame for the second draft.
    pub(super) fn observe(&mut self, reading: &InputReading, frame: EnterFrame) {
        if let Some(first) = self.0.front_mut() {
            let after_paste = frame.after_paste && frame.writes != CursorRowWrites::None;
            first.observe(reading, after_paste, frame.message_in_input, frame.empty_at);
        }
        if frame.before_next
            && let Some(next) = self.0.get_mut(1)
        {
            let after_paste = frame.after_paste && frame.writes == CursorRowWrites::Current;
            next.observe(reading, after_paste, frame.message_in_input, None);
        }
    }

    /// Discards evidence of unconfirmed drafts when the CLI asks a question.
    pub(super) fn interrupt(&mut self) {
        for enter in self.0.iter_mut().filter(|enter| enter.cleared_at.is_none()) {
            enter.over_draft = false;
        }
    }

    /// Whether a frame confirmed the oldest pending Enter.
    pub(super) fn oldest_is_confirmed(&self, terminal: &Terminal) -> bool {
        (self.0.front()).is_some_and(|enter| enter.is_confirmed(terminal))
    }

    /// Removes the oldest pending Enter and returns its outcome once a frame confirms it, its
    /// deadline passes or a later edit ends the wait.
    pub(super) fn settle_oldest(&mut self, terminal: &Terminal, now: Instant) -> Option<Settled> {
        let enter = self.0.front()?;
        let confirmed = enter.is_confirmed(terminal);
        if !confirmed && now < enter.until && !is_cut_off(terminal) {
            return None;
        }
        let enter = self.0.pop_front()?;
        Some(Settled {
            through: enter.through,
            taken: confirmed && enter.over_draft,
        })
    }

    /// Returns the time to settle the oldest pending Enter if no more output arrives.
    pub(super) fn wake(&self, terminal: &Terminal, now: Instant) -> Option<Instant> {
        let oldest = self.0.front()?;
        if terminal.delivery_output_pending() {
            return None;
        }
        Some(if is_cut_off(terminal) {
            now
        } else {
            oldest.until
        })
    }
}

impl SentEnter {
    /// The paste and its empty frame may already be waiting together when reads resume. Only a
    /// complete draft and the Enter's empty frame with no interaction between them count.
    fn observe(
        &mut self,
        reading: &InputReading,
        after_paste: bool,
        message_in_input: bool,
        empty_at: Option<u64>,
    ) {
        if self.cleared_at.is_some() || !after_paste && !self.over_draft {
            return;
        }
        if reading.info.state == InputState::Interaction {
            self.over_draft = false;
        } else if after_paste && reading.info.state == InputState::Draft && message_in_input {
            self.over_draft = true;
        } else if self.over_draft && shows_taken(reading) {
            self.cleared_at = empty_at;
        }
    }

    fn is_confirmed(&self, terminal: &Terminal) -> bool {
        self.cleared_at.is_some_and(|frame| {
            terminal.submission_issued_before(self.through, frame)
                && terminal
                    .output_before_following_edit()
                    .is_none_or(|before| frame <= before)
        })
    }
}

/// Whether the actor has read all the output that preceded the next confirmed edit. Later frames
/// may reflect that edit.
fn is_cut_off(terminal: &Terminal) -> bool {
    !terminal.next_edit_is_provisional()
        && terminal
            .output_before_following_edit()
            .is_some_and(|before| terminal.output_position() >= before)
}

/// Whether `reading`, a whole frame the CLI drew after a sent Enter reached it, shows that the CLI
/// took the draft the Enter went over: the input reads empty. A menu, a question or a row that may
/// be a hint shows nothing of it by itself.
fn shows_taken(reading: &InputReading) -> bool {
    reading.info.state == InputState::Usable
}

/// A line awaiting confirmation after the person presses Enter. An empty box confirms it. Another
/// key can end the wait (MSG-58).
pub(super) struct TypedLine {
    /// The draft the input showed when the Enter went, if it showed one.
    draft: Option<String>,
    /// The frame at the Enter may not show the person's last keys: a draft the CLI draws after it,
    /// before it takes the line, is the line.
    drawing: bool,
    /// Until when a frame that shows the CLI took the line says it. After that, the line stays for
    /// another Enter only while `drafted` holds.
    until: Instant,
    /// Whether the Enter's frame showed the line's draft and every complete frame since showed a
    /// draft.
    drafted: bool,
}

impl TypedLine {
    /// Returns the line awaiting confirmation after Enter. `keyed` indicates whether the person
    /// pressed a key since the previous Enter. If no key intervened, the previous draft can stay
    /// pending. `card` holds the text the box showed. If `late` is true, the CLI may still be
    /// drawing the last keystroke.
    pub(super) fn entered(
        earlier: Option<TypedLine>,
        keyed: bool,
        card: Option<String>,
        late: bool,
    ) -> Option<TypedLine> {
        let starts = keyed && (card.is_some() || late);
        if !starts && earlier.is_none() {
            return None;
        }
        let draft = match earlier.filter(TypedLine::goes_on) {
            Some(earlier) if !keyed => earlier.draft,
            _ => card.filter(|_| !late),
        };
        Some(TypedLine {
            drafted: draft.is_some(),
            draft,
            drawing: late,
            until: Instant::now() + SUBMISSION_TAKEN_TIMEOUT,
        })
    }

    /// Whether another Enter can still go on over the line: before its deadline, or while every
    /// frame since its Enter showed a draft.
    fn goes_on(&self) -> bool {
        self.drafted || Instant::now() < self.until
    }

    /// Updates the pending line from a later frame if the CLI may not have finished drawing it
    /// before Enter. Text in a box whose cursor is at the start can be a hint, so the line takes
    /// none.
    pub(super) fn saw(line: &mut Option<TypedLine>, showed: &Showed) {
        if let (Some(line), Showed::Line(Some(draft))) = (line, showed)
            && line.drawing
        {
            line.draft = Some(draft.clone());
            line.drafted = true;
        }
    }

    /// MSG-58. Returns the person's submission when the box reads empty before the deadline. No key
    /// followed the Enter, so text in a box whose cursor is at the start is the CLI's unless it
    /// starts with the line, and the box then reads empty too. A missing box, a question or an
    /// ambiguous Escape cannot confirm submission. After the deadline, another Enter can resubmit
    /// the line only if every frame has continued to show a draft. Discards the pending line if a
    /// message may occupy the input box (`delivering`).
    pub(super) fn follow(
        line: &mut Option<TypedLine>,
        delivering: bool,
        escape_pending: bool,
        showed: &Showed,
    ) -> Option<Submission> {
        let pending = line.as_mut()?;
        if delivering {
            *line = None;
            return None;
        }
        if escape_pending {
            return None;
        }
        pending.drafted &= matches!(showed, Showed::Line(_) | Showed::MaybeHint(_));
        if Instant::now() >= pending.until {
            if !pending.drafted {
                *line = None;
            }
            return None;
        }
        let taken = match showed {
            Showed::Empty => true,
            Showed::MaybeHint(text) => {
                (pending.draft.as_ref()).is_some_and(|d| !text.starts_with(d))
            }
            Showed::Nothing | Showed::Line(_) => false,
        };
        if !taken {
            return None;
        }
        // MSG-58. The first frame that shows the box empty after the Enter ends the line: the CLI
        // took what the box showed of it, if it showed any.
        let text = line.take()?.draft?;
        Some(Submission {
            text,
            sender: Sender::person(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG_ENOUGH: Duration = SUBMISSION_TAKEN_TIMEOUT;

    fn line(text: &str) -> Option<TypedLine> {
        TypedLine::entered(None, true, Some(text.to_owned()), false)
    }

    fn follow(line: &mut Option<TypedLine>, showed: Showed) -> Option<String> {
        TypedLine::follow(line, false, false, &showed).map(|said| said.text)
    }

    /// The CLI took a draft once a frame reads the input empty: a menu, a question, another draft, a
    /// frame under way or a row that may be a hint shows nothing of it.
    #[test]
    fn a_draft_is_taken_once_the_input_reads_empty() {
        for (state, taken) in [
            (InputState::Usable, true),
            (InputState::Interaction, false),
            (InputState::Draft, false),
            (InputState::Unknown, false),
        ] {
            let now = InputReading::sample(state);
            assert_eq!(shows_taken(&now), taken, "{now:?}");
        }
    }

    /// MSG-58. The line is reported once, and only when the box is empty.
    #[tokio::test(start_paused = true)]
    async fn msg_58_the_first_empty_box_says_the_line_once() {
        let mut typed = line("fix it");
        assert_eq!(follow(&mut typed, Showed::Line(None)), None);
        assert_eq!(follow(&mut typed, Showed::Nothing), None);
        assert_eq!(follow(&mut typed, Showed::Empty).as_deref(), Some("fix it"));
        assert!(typed.is_none());
        assert_eq!(follow(&mut typed, Showed::Empty), None);
    }

    /// MSG-58. An empty box after the deadline cannot confirm the line. Another Enter can resubmit
    /// it only if every frame since the first Enter has shown a draft.
    #[tokio::test(start_paused = true)]
    async fn msg_58_a_line_past_its_deadline_waits_only_while_the_box_shows_it() {
        let mut shown = line("still there");
        assert_eq!(follow(&mut shown, Showed::Line(None)), None);
        tokio::time::advance(LONG_ENOUGH).await;
        assert_eq!(follow(&mut shown, Showed::Line(None)), None);
        let mut again = TypedLine::entered(shown, false, None, false);
        let said = follow(&mut again, Showed::Empty);
        assert_eq!(said.as_deref(), Some("still there"));

        let mut hidden = line("gone");
        assert_eq!(follow(&mut hidden, Showed::Nothing), None);
        tokio::time::advance(LONG_ENOUGH).await;
        assert_eq!(follow(&mut hidden, Showed::Empty), None);
        assert!(hidden.is_none());
    }

    /// MSG-39, MSG-58. Message delivery cancels the pending line. An Escape that might begin a
    /// longer key sequence leaves the line intact.
    #[tokio::test(start_paused = true)]
    async fn msg_58_a_delivery_ends_the_line_and_a_lone_escape_keeps_it() {
        let mut typed = line("mine");
        assert!(TypedLine::follow(&mut typed, false, true, &Showed::Empty).is_none());
        assert!(typed.is_some());
        assert!(TypedLine::follow(&mut typed, true, false, &Showed::Empty).is_none());
        assert!(typed.is_none());
    }

    /// MSG-58. If the CLI finishes drawing the line after Enter, `follow` returns the completed
    /// line. Otherwise, it returns the line as it appeared when the person pressed Enter.
    #[tokio::test(start_paused = true)]
    async fn msg_58_a_line_drawn_after_its_enter_is_said_as_drawn() {
        let drawn = Showed::Line(Some("fix it".to_owned()));
        let mut late = TypedLine::entered(None, true, Some("fix i".to_owned()), true);
        TypedLine::saw(&mut late, &Showed::Line(None));
        TypedLine::saw(&mut late, &drawn);
        assert_eq!(follow(&mut late, Showed::Empty).as_deref(), Some("fix it"));
        let mut shown = line("fix");
        TypedLine::saw(&mut shown, &drawn);
        assert_eq!(follow(&mut shown, Showed::Empty).as_deref(), Some("fix"));
    }

    /// MSG-58. Text in a box whose cursor is at the start says the line unless it starts with it. A
    /// line still being drawn takes no text from it.
    #[tokio::test(start_paused = true)]
    async fn msg_58_text_the_cursor_stands_before_is_a_hint_unless_it_starts_with_the_line() {
        let hint = |text: &str| Showed::MaybeHint(text.to_owned());
        let mut typed = line("fix it");
        assert_eq!(follow(&mut typed, hint("fix it")), None);
        assert_eq!(follow(&mut typed, hint("fix it now")), None);
        let said = follow(&mut typed, hint("write here"));
        assert_eq!(said.as_deref(), Some("fix it"));
        let mut late = TypedLine::entered(None, true, None, true);
        TypedLine::saw(&mut late, &hint("write here"));
        assert_eq!(follow(&mut late, hint("write here")), None);
        assert!(late.is_some_and(|line| line.draft.is_none()));
    }

    /// MSG-35. If no frame confirms an Enter by its deadline, `settle_oldest` returns an outcome
    /// with `taken` set to `false`.
    #[tokio::test(start_paused = true)]
    async fn msg_35_an_enter_without_an_answer_is_retired_untaken() {
        let terminal = Terminal::new(None).unwrap();
        let mut enters = SentEnters::default();
        enters.sent(true, 1);
        assert!(enters.watch_frames(&terminal));
        assert!(!enters.oldest_is_confirmed(&terminal));
        assert!(enters.settle_oldest(&terminal, Instant::now()).is_none());
        let deadline = enters.wake(&terminal, Instant::now()).unwrap();
        assert_eq!(deadline, Instant::now() + LONG_ENOUGH);
        let settled = enters.settle_oldest(&terminal, deadline).unwrap();
        assert!(settled.through == 1 && !settled.taken && enters.is_empty());
    }
}
