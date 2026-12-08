//! Serializes program input and submits messages over the CLI's own draft.
//! The actor owns terminal I/O; byte receipts anchor every delay to actual writes.

mod probe;
#[cfg(test)]
mod probe_interleavings;

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use facade_base::api_v1::daemon::InputStep;
use facade_base::key_input::{Key, MAX_INPUT_BYTES, MAX_KEYS, PASTE_END, PASTE_START};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::terminal::{key_down_records, key_down_records_len};
use facade_base::{
    model::agent::WaitKind,
    model::message::{DeliveryFailure, DeliverySeen, TextWritten},
    model::terminal::{HiddenRows, InputInfo, InputState, first_control},
};
use facade_rules::{
    BoxReading, ConsoleTyping, LineCell, PasteRule, ProbeVerdict, Rule, UnknownCause,
};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tokio::time::Instant;

use self::probe::{LateRestoration, Next, PROBE_READ, Probe};
use super::person::{ComposerKey, PersonKeys};
use super::terminal::ProbeKey;
use super::{ESCAPE_DELAY, SLOWEST_DRAW, Submission};
use crate::Sender;
use crate::messages::{DeliveryHandle, Outcome, RESPONSE_GRACE};
use crate::store::{CleanupProgress, DraftDigest, DraftProof};

const MAX_SUBMISSIONS: u8 = 3;
const PASTE_DELAY: Duration = Duration::from_millis(100);
const READ_INTERVAL: Duration = Duration::from_millis(500);
/// How many characters that are not spaces tell that a draft still begins as the paste does.
const START_CHARS: usize = 5;
const KNOWN_KEYS: &str = "Supported keys: Enter (Return), Escape (Esc), Tab, Shift+Tab, Backspace, \
                          Delete, Up, Down, Left, Right (ArrowUp, ArrowDown, ArrowLeft, \
                          ArrowRight), Home, End, PageUp, PageDown, Space, Ctrl+A to Ctrl+Z, or \
                          one non-control Unicode character. Key names are case-insensitive";

/// Terminal modes and compose controls sampled by the actor.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Modes {
    pub(crate) bracketed_paste: bool,
    pub(crate) application_cursor_keys: bool,
    /// The CLI drew after earlier writes, with no person input waiting, earlier submissions
    /// confirmed and room for Tab.
    pub(crate) reveal_ready: bool,
}

/// Whether a step may write into the input by itself, as messages and their probes do. Calls are
/// typed either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxWrites {
    Allowed,
    /// A restored ordinary frame can be probed while delivery still needs an empty box.
    ProbeOnly,
    /// Someone else's keys go first: receipts, readings and deadlines are still followed.
    ObserveOnly,
    /// A later edit still has to draw. It blocks writes, but an older draft can settle.
    SettleOnly,
    /// An escape sequence in the box is unclassified. Probe writes also wait.
    AwaitingEscape,
}

/// The input as a step reads it.
pub(crate) struct InputObservation<'a> {
    pub(crate) current: BoxReading,
    /// The CLI's current global report that it needs a person, even with an old composer frame.
    pub(crate) native_wait: Option<WaitKind>,
    /// A completed ordinary frame is still needed before automatic delivery can resume.
    pub(crate) waits_for_frame: bool,
    /// The menu was redrawn away and the ordinary composer now holds a draft.
    pub(crate) draft_after_menu: bool,
    /// The current frame includes output read after the terminal acknowledged its last write.
    pub(crate) after_write: bool,
    /// A complete current composer frame drawn after the last input byte was written.
    pub(super) original_frame: bool,
    /// The whole paste reached the terminal and still ends its composer input.
    pub(super) untouched_paste: bool,
    /// The CLI has drawn no input since the last submission key was issued, so the input still
    /// shows the frame from before it (MSG-36).
    pub(crate) undrawn_since_write: bool,
    /// When a complete empty frame followed the delivery write and preceded any subsequent edit.
    pub(crate) empty_after_write: Option<Instant>,
    /// Whether the terminal and its latest frame allow starting a probe.
    pub(crate) can_probe: bool,
    /// A draft a person's Enter submitted and when its empty frame was seen. `current` may
    /// already show a subsequent frame.
    pub(crate) submitted: Option<(&'a BoxReading, Instant)>,
    /// An interaction broke the person's proof, which can still be renewed by the deadline.
    pub(crate) awaiting_after_interaction: bool,
}

/// What changes for a delivery once the terminal takes its write.
#[derive(Clone, Copy, Debug)]
pub(super) enum DeliveryWrite {
    Paste,
    Reveal,
    Submit,
    Erase { until: Instant, earlier: u32 },
}

/// A direct call's bytes, or a revocable delivery write, and the next timer.
#[derive(Debug, Default)]
pub(crate) struct Step {
    pub(crate) write: Vec<u8>,
    pub(crate) wake: Option<Instant>,
    pub(super) delivery: Option<DeliveryWrite>,
    pub(super) tool_start_deadline: Option<Instant>,
    pub(super) composer: Vec<ComposerKey>,
}

impl Step {
    fn wait(at: Option<Instant>) -> Self {
        Self {
            wake: at,
            ..Self::default()
        }
    }

    fn delivery(write: Vec<u8>, kind: DeliveryWrite, wake: Option<Instant>) -> Self {
        Self {
            write,
            wake,
            delivery: Some(kind),
            ..Self::default()
        }
    }
}

/// Resolves after terminal writes complete, or describes the input that stopped.
pub(crate) type TypingAnswer = oneshot::Receiver<Result<(), ErrorBody>>;

/// One indivisible program call; constructed without I/O or locks.
#[derive(Debug)]
pub(crate) struct Typing {
    strokes: VecDeque<Stroke>,
    answer: oneshot::Sender<Result<(), ErrorBody>>,
    submission: Option<Box<Submission>>,
    kind: CallKind,
    completed: usize,
    start_by: Option<Instant>,
    tool_start_deadline: Option<Instant>,
}

#[derive(Debug)]
enum CallKind {
    Text,
    Keys(usize),
    Sequence(usize),
}

impl Typing {
    /// Validates text and optionally appends Enter; does not wait or take locks.
    pub(crate) fn text(
        text: String,
        enter: bool,
        sender: Sender,
    ) -> Result<(Typing, TypingAnswer), String> {
        Self::validate_text(&text)?;
        if text.is_empty() && !enter {
            return Err(
                "text is empty and enter is false; provide text or set enter to true".into(),
            );
        }
        let submission = if enter && !text.is_empty() {
            Some(Box::new(Submission {
                text: text.clone(),
                sender,
            }))
        } else {
            None
        };
        let mut strokes = VecDeque::new();
        if !text.is_empty() {
            strokes.push_back(Stroke::Paste(text));
        }
        if enter {
            strokes.push_back(Stroke::Key(Key::Enter));
        }
        let (mut call, reply) = Self::new(strokes, CallKind::Text);
        call.submission = submission;
        Ok((call, reply))
    }

    /// Resolves names into ordered keys synchronously, without locks.
    pub(crate) fn keys(names: &[String]) -> Result<(Typing, TypingAnswer), String> {
        if names.is_empty() {
            return Err("keys is empty; provide at least one key".into());
        }
        let mut strokes = VecDeque::new();
        let mut unknown = Vec::new();
        for name in names {
            match Key::named(name) {
                Some(key) => strokes.push_back(Stroke::Key(key)),
                None => unknown.push(format!("{name:?}")),
            }
        }
        if unknown.is_empty() {
            Ok(Self::new(strokes, CallKind::Keys(names.len())))
        } else {
            Err(format!(
                "Unknown keys: {}; {KNOWN_KEYS}",
                unknown.join(", ")
            ))
        }
    }

    /// Validates the complete ordered batch before it can be queued.
    pub(crate) fn sequence(steps: Vec<InputStep>) -> Result<(Typing, TypingAnswer), String> {
        if steps.is_empty() {
            return Err("sequence is empty; provide at least one step".into());
        }
        let total = steps.len();
        let mut strokes = VecDeque::new();
        let mut keys = 0;
        for (index, step) in steps.into_iter().enumerate() {
            let stroke = match step {
                InputStep::Text { text } => {
                    let number = index + 1;
                    if text.is_empty() {
                        return Err(format!("sequence step {number} has empty text"));
                    }
                    Self::validate_text(&text)
                        .map_err(|problem| format!("sequence step {number}: {problem}"))?;
                    Stroke::Paste(text)
                }
                InputStep::Key { key } => {
                    let key = Key::named(&key).ok_or_else(|| {
                        format!(
                            "sequence step {}: unknown key {key:?}; {KNOWN_KEYS}",
                            index + 1
                        )
                    })?;
                    keys += 1;
                    Stroke::Key(key)
                }
            };
            strokes.push_back(stroke);
        }
        if keys > MAX_KEYS {
            return Err(format!(
                "sequence accepts at most {MAX_KEYS} keys; received {keys}"
            ));
        }
        let (call, reply) = Self::new(strokes, CallKind::Sequence(total));
        // As the published preflight counts it, whatever the agent's terminal: the actor counts the
        // bytes its terminal takes against the room there is.
        let bytes = call.most_bytes(None);
        if bytes > MAX_INPUT_BYTES {
            return Err(format!(
                "sequence uses {bytes} input bytes; maximum: {MAX_INPUT_BYTES}"
            ));
        }
        Ok((call, reply))
    }

    pub(crate) fn is_sequence(&self) -> bool {
        matches!(self.kind, CallKind::Sequence(_))
    }

    /// Up and Down, with at most one Enter at the end of a key call.
    pub(super) fn menu_keys(&self) -> bool {
        matches!(self.kind, CallKind::Keys(_))
            && self
                .strokes
                .iter()
                .enumerate()
                .all(|(index, stroke)| match stroke {
                    Stroke::Key(Key::Up | Key::Down) => true,
                    Stroke::Key(Key::Enter) => index + 1 == self.strokes.len(),
                    _ => false,
                })
    }

    fn validate_text(text: &str) -> Result<(), String> {
        match first_control(text) {
            Some(problem) => Err(format!(
                "{problem}; pass Escape and other control keys as keys, not text"
            )),
            None => Ok(()),
        }
    }

    fn new(strokes: VecDeque<Stroke>, kind: CallKind) -> (Self, TypingAnswer) {
        let (answer, receiver) = oneshot::channel();
        (
            Self {
                strokes,
                answer,
                submission: None,
                kind,
                completed: 0,
                start_by: None,
                tool_start_deadline: None,
            },
            receiver,
        )
    }

    pub(crate) fn start_by(&mut self, deadline: Option<Instant>) {
        self.start_by = deadline;
    }

    /// Sets the deadline on a single startup stroke through its handoff to the system.
    pub(super) fn start_tools_by(&mut self, deadline: Instant) {
        debug_assert_eq!(self.strokes.len(), 1);
        self.start_by = Some(deadline);
        self.tool_start_deadline = Some(deadline);
    }

    /// Maximum queued bytes in either terminal mode, as the `console` takes them where the CLI
    /// reads console input records; no I/O or locks.
    pub(crate) fn most_bytes(&self, console: Option<ConsoleTyping>) -> usize {
        self.strokes
            .iter()
            .map(|stroke| stroke.most_bytes(console))
            .sum()
    }

    fn interruption(&self, why: &str, partial: bool) -> ErrorBody {
        if self.completed == 0 && !partial {
            return ErrorBody::new(Reason::Ended, format!("{why}; nothing was typed"));
        }
        let done = self.completed;
        let interrupted =
            |detail: &str| ErrorBody::new(Reason::PartialInput, format!("{why}; {detail}"));
        match self.kind {
            CallKind::Text => {
                let (detail, written) = if done == 0 {
                    ("part of the text was typed", TextWritten::Partial)
                } else {
                    (
                        "the text was typed, but Enter was not pressed",
                        TextWritten::Full,
                    )
                };
                let mut error = interrupted(detail);
                error.data.enter_written = Some(false);
                error.data.text_written = Some(written);
                error
            }
            CallKind::Keys(total) => {
                let detail = if partial {
                    format!("{done} of {total} keys were pressed, plus part of the next key")
                } else {
                    format!("{done} of {total} keys were pressed")
                };
                let mut error = interrupted(&detail);
                error.data.keys_sent = Some(done as u32);
                error
            }
            CallKind::Sequence(total) => {
                let detail = if partial {
                    format!("{done} of {total} input steps were written, plus part of the next")
                } else {
                    format!("{done} of {total} input steps were written")
                };
                ErrorBody::new(Reason::PartialInput, format!("{why}. {detail}."))
            }
        }
    }
}

/// A delivery and its submission, owned by the actor's typist.
#[derive(Debug)]
pub(crate) struct MessageTyping {
    number: u64,
    text: String,
    submission: Box<Submission>,
    deadline: Instant,
    prompt: bool,
    pub(super) needs_original_draft: bool,
}

impl MessageTyping {
    /// Keeps a message until its deadline; does not wait or take locks.
    pub(crate) fn new(
        text: String,
        number: u64,
        deadline: Instant,
        submission: Submission,
    ) -> MessageTyping {
        Self {
            number,
            text,
            submission: Box::new(submission),
            deadline,
            prompt: false,
            needs_original_draft: false,
        }
    }

    /// Keeps a first prompt, which goes ahead of waiting messages; no I/O or locks.
    pub(crate) fn start_prompt(
        text: String,
        number: u64,
        deadline: Instant,
        submission: Submission,
    ) -> MessageTyping {
        let mut prompt = Self::new(text, number, deadline, submission);
        prompt.prompt = true;
        prompt
    }

    /// Maximum bytes for the text and its paste brackets, as the `console` takes them where the
    /// CLI reads console input records, and the one-byte submission key.
    pub(crate) fn most_bytes(&self, console: Option<ConsoleTyping>) -> usize {
        let space = match (
            !self.prompt && needs_paste_space(&self.text),
            key_records(console),
        ) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => key_down_records_len(" "),
        };
        Self::bytes_for(&self.text, console) + space
    }

    /// The input to reserve for a message or a start prompt while it waits.
    pub(super) fn bytes_for(text: &str, console: Option<ConsoleTyping>) -> usize {
        paste_size(text, console) + Key::Enter.most_bytes()
    }
}

/// A byte range already handed to the actor, with stroke boundaries for partial failures.
struct Receipt {
    offset: u64,
    boundaries: Vec<u64>,
    arrived: Option<Instant>,
    delay: Duration,
    /// This write is the batch's submission key, even if its deadline passes while pending.
    submits: bool,
    tool_write: Option<ToolReceipt>,
}

#[derive(Clone, Copy)]
enum ToolReceipt {
    AwaitingHandoff,
    Issued,
    Written(Instant),
}

impl Receipt {
    fn end(&self) -> u64 {
        self.boundaries.last().copied().unwrap_or(self.offset)
    }

    fn complete(&self, written: u64) -> bool {
        match self.tool_write {
            Some(tool) => matches!(tool, ToolReceipt::Written(_)),
            None => self.arrived.is_some() || written >= self.end(),
        }
    }

    fn progress(&self, written: u64) -> (usize, bool) {
        if matches!(self.tool_write, Some(ToolReceipt::AwaitingHandoff)) {
            return (0, false);
        }
        let full = self
            .boundaries
            .iter()
            .filter(|&&end| end <= written)
            .count();
        let edge = full
            .checked_sub(1)
            .map_or(self.offset, |i| self.boundaries[i]);
        (full, full < self.boundaries.len() && written > edge)
    }

    fn paused(&self, now: Instant) -> Option<Instant> {
        self.arrived
            .map(|at| at + self.delay)
            .filter(|at| *at > now)
    }
}

/// Messages in one paste, from its beginning until the input holds nothing of it.
struct Batch {
    /// Those whose delivery has not ended.
    messages: Vec<MessageTyping>,
    draft: DraftCheck,
    phase: DeliveryPhase,
    /// Submission keys that reached the terminal. Their effect survives an erase or paste.
    submissions: u8,
    /// External input could have caused the draft to leave after the submission key.
    interrupted: bool,
    evidence: DeliveryEvidence,
    /// The batch already tried to erase a changed draft and paste the original again.
    replaced: bool,
    erase: Option<EraseTail>,
    /// What the input showed after the last Enter while it still held the paste.
    after_enter: Option<DeliverySeen>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeliveryEvidence {
    Pending,
    InteractionAfterWrite,
}

/// The independent erase keys the actor still has to offer through its write gate.
struct EraseTail {
    remaining: usize,
    issued_from: Option<u64>,
    original_draft: String,
}

impl EraseTail {
    fn matches(&self, reading: &BoxReading) -> bool {
        reading.info.state == InputState::Draft
            && reading
                .draft_hidden()
                .is_none_or(|hidden| hidden.above == 0 && hidden.below == 0)
            && reading
                .draft
                .as_deref()
                .is_some_and(|draft| !draft.is_empty() && self.original_draft.starts_with(draft))
    }
}

#[derive(Clone, Copy)]
enum DeliveryPhase {
    /// Persistence allows the paste, but no terminal write was issued.
    AwaitingPaste,
    /// The paste goes in, and its submission key over its draft.
    Draft,
    /// Its submission key goes, and the paste leaves the input.
    Submitting,
    /// Its deadline is over. Follow the draft until it can be accounted for.
    Clearing(Cleanup),
}

#[derive(Clone, Copy)]
struct Cleanup {
    /// The sender's receipt expires independently of the intent to clear the draft.
    report: Option<(Instant, Outcome)>,
    /// Confirmed Backspaces before this actor queued its own cleanup, if it has queued any.
    queued_after: Option<u32>,
    /// Until when a confirmed erase can start one replacement paste.
    replace_until: Option<Instant>,
}

impl Cleanup {
    fn new(until: Instant) -> Self {
        Self {
            report: Some((until, Outcome::UNCONFIRMED)),
            queued_after: None,
            replace_until: None,
        }
    }

    fn report_due(&mut self, now: Instant) -> Option<Outcome> {
        if self.report.is_some_and(|(until, _)| now >= until) {
            self.report.take().map(|(_, outcome)| outcome)
        } else {
            None
        }
    }
}

struct DraftCheck {
    paste: PasteDraft,
    /// The same messages under an older header, where the paste may have that one.
    previous: Option<PasteDraft>,
    /// An earlier daemon began it.
    recovered: bool,
    /// Keys that can change the input went into it since the paste began.
    edited: bool,
    /// A complete frame showed the edit, and the next Backspace can restore the literal draft.
    restoring_literal: bool,
    /// The input showed this paste, or a draft that may hold it.
    observed: bool,
    /// Since when the input shows this paste as `Some` draft, or, once it showed one, nothing.
    stable: Option<(Instant, Option<String>)>,
    /// The draft this paste showed as last, through menus and unread frames since: a placeholder's
    /// number tells it from another paste.
    shown: Option<String>,
    /// The first Enter was offered with the caret at the end of the frame's last text row.
    first_enter_at_text_end: bool,
    /// How long keys wait for the paste at most.
    hold_until: Instant,
    reveal: PasteReveal,
    /// The most bytes from the paste's start that a reading showed typed, once one showed some
    /// (MSG-55).
    typed: Option<usize>,
    /// The latest its deadline may move to: a longest send's time after the paste began (MSG-55).
    latest: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PasteReveal {
    Unavailable,
    Available,
    Offered,
    Attempted,
}

struct PasteDraft {
    text: String,
}

impl PasteDraft {
    fn matches(&self, rule: &PasteRule, reading: &BoxReading, recovered: bool) -> bool {
        reading.info.state == InputState::Draft
            && reading.draft.as_deref().is_some_and(|shown| {
                let owns = if recovered {
                    facade_rules::is_own_recovered_draft
                } else {
                    facade_rules::is_own_draft
                };
                owns(rule, shown, &self.text, reading.draft_hidden())
            })
    }

    /// Recovery can see a paste begun by a daemon that added a terminal-only trailing space.
    fn matches_recovered(&mut self, rule: &PasteRule, reading: &BoxReading) -> bool {
        if self.matches(rule, reading, true) {
            return true;
        }
        if !needs_paste_space(&self.text) {
            return false;
        }
        self.text.push(' ');
        let matches = self.matches(rule, reading, true);
        if !matches {
            self.text.pop();
        }
        matches
    }

    /// The saved observation can establish a transport space that wasn't in the stored body.
    fn proves_recovered(&mut self, reading: &BoxReading, digest: DraftDigest) -> bool {
        if is_saved_draft(reading, &self.text, digest) {
            return true;
        }
        if !needs_paste_space(&self.text) {
            return false;
        }
        self.text.push(' ');
        let proved = is_saved_draft(reading, &self.text, digest);
        if !proved {
            self.text.pop();
        }
        proved
    }

    fn remaining_after_cleanup(
        &mut self,
        rule: &PasteRule,
        reading: &BoxReading,
        proof: DraftProof,
        progress: CleanupProgress,
        recovered: bool,
    ) -> Option<usize> {
        let count = remaining_cleanup(rule, &self.text, reading, proof, progress);
        if count.is_some() || !recovered || !needs_paste_space(&self.text) {
            return count;
        }
        self.text.push(' ');
        let count = remaining_cleanup(rule, &self.text, reading, proof, progress);
        if count.is_none() {
            self.text.pop();
        }
        count
    }
}

impl DraftCheck {
    /// The check of a paste of `text` begun at `began`, which keys wait for until `hold_until`.
    fn new(text: String, began: Instant, hold_until: Instant, can_reveal: bool) -> Self {
        Self {
            paste: PasteDraft { text },
            previous: None,
            recovered: false,
            edited: false,
            restoring_literal: false,
            observed: false,
            stable: None,
            shown: None,
            first_enter_at_text_end: false,
            hold_until,
            reveal: if can_reveal {
                PasteReveal::Available
            } else {
                PasteReveal::Unavailable
            },
            typed: None,
            latest: began + crate::delivery_ceiling(),
        }
    }

    /// Whether the input shows this paste alone. A recovered one can match either header until the
    /// draft distinguishes them. A placeholder that matches both can settle while it still shows
    /// neither header.
    fn matches(&mut self, rule: &PasteRule, reading: &BoxReading) -> bool {
        if !self.recovered {
            return self.paste.matches(rule, reading, false);
        }
        let current = self.paste.matches_recovered(rule, reading);
        if self
            .previous
            .as_mut()
            .is_some_and(|paste| paste.matches_recovered(rule, reading))
        {
            if !current {
                self.paste = self.previous.take().expect("the previous draft matched");
            }
            return true;
        }
        if current {
            self.previous = None;
        }
        current
    }

    /// A full unmarked editor can prove the end of a live paste through its visible suffix.
    /// Keep it clipped so that recovery cannot save it as a complete draft.
    fn recognize_live_tail(&self, seen: &mut InputObservation<'_>) {
        let reading = &mut seen.current;
        if !self.recovered
            && !self.edited
            && seen.after_write
            && reading.info.state == InputState::Unknown
            && let Some(tail) = reading.paste_tail.take_if(|tail| {
                facade_rules::is_own_paste_tail(tail, &self.paste.text)
                    && (!reading.tail_fills_row
                        || facade_rules::is_only_paste_end(tail, &self.paste.text))
            })
        {
            reading.info.state = InputState::Draft;
            reading.info.hidden = Some(HiddenRows { above: 1, below: 0 });
            reading.draft = Some(tail);
        }
    }

    fn person_submitted(&self, seen: &InputObservation<'_>, deadline: Instant) -> bool {
        seen.submitted
            .is_some_and(|(over, at)| at <= deadline && self.is_original_in(over))
    }

    /// Whether `reading` shows the original visible draft by itself.
    fn is_original_in(&self, reading: &BoxReading) -> bool {
        reading.draft.as_deref().is_some_and(|draft| {
            facade_rules::shows_original_text(draft, &self.paste.text, reading.draft_hidden())
        })
    }

    /// A restored draft can also show the same placeholder seen before the submission key.
    fn restored_in(&self, rule: &PasteRule, reading: &BoxReading) -> bool {
        self.is_original_in(reading)
            || (self.shown.is_some()
                && reading
                    .draft_hidden()
                    .is_none_or(|rows| rows.above == 0 && rows.below == 0)
                && self.paste.matches(rule, reading, self.recovered)
                && self.is_same(reading))
    }

    /// Whether `reading`, which shows this paste, shows the draft it showed as last, if it showed one.
    fn is_same(&self, reading: &BoxReading) -> bool {
        match (&self.shown, &reading.draft) {
            (Some(before), Some(shown)) => {
                facade_rules::is_same_draft(shown, before, &self.paste.text, reading.draft_hidden())
            }
            _ => true,
        }
    }

    /// Whether `reading` shows this paste alone, as the draft it showed as last.
    fn shows_own(&mut self, rule: &PasteRule, reading: &BoxReading) -> bool {
        self.matches(rule, reading) && self.is_same(reading)
    }

    /// MSG-36, MSG-37: each written Enter can add one blank row to the same literal draft.
    fn added_final_line_breaks(
        &self,
        rule: &PasteRule,
        reading: &BoxReading,
        enters_written: u8,
    ) -> Option<usize> {
        let rows = reading.trailing_blank_rows?;
        (rows > 0
            && rows <= usize::from(enters_written)
            && self.first_enter_at_text_end
            && self.shown.as_deref().is_some_and(|shown| {
                reading.draft.as_deref() == Some(shown)
                    && !facade_rules::is_paste_placeholder(rule, shown)
            })
            && self.is_original_in(reading))
        .then_some(rows)
    }

    fn cleanup_count(&self, rule: &PasteRule) -> Option<usize> {
        let count = rule.backspace_count(&self.paste.text);
        self.previous
            .as_ref()
            .is_none_or(|previous| rule.backspace_count(&previous.text) == count)
            .then_some(count)
    }

    /// A live paste owns the readable draft in the empty box it took until someone edits it.
    /// A CLI's paste marker also has to match the size and the marker already seen for this paste.
    /// A console CLI folds the keys it takes into its marker, so while `growing` the marker can
    /// change into another one that also counts the paste (MSG-34).
    fn owns_draft(
        &mut self,
        rule: &PasteRule,
        reading: &BoxReading,
        unmeasured_proven: bool,
        growing: bool,
    ) -> bool {
        if self.edited || reading.info.state != InputState::Draft {
            return false;
        }
        if self.recovered {
            return self.shows_own(rule, reading);
        }
        let Some(shown) = reading
            .draft
            .as_deref()
            .filter(|shown| !shown.trim().is_empty())
        else {
            return false;
        };
        let is_marker = facade_rules::is_paste_placeholder(rule, shown);
        let saw_marker = self
            .shown
            .as_deref()
            .is_some_and(|before| facade_rules::is_paste_placeholder(rule, before));
        let counts = facade_rules::shows_paste_placeholder(rule, shown, &self.paste.text)
            || facade_rules::shows_folded_end(
                rule,
                shown,
                &self.paste.text,
                reading.draft_hidden(),
            );
        (!is_marker || unmeasured_proven || counts)
            && (!saw_marker || self.is_same(reading) || (growing && counts))
    }

    /// A read can end while the CLI is printing the same paste marker in an unsynchronized redraw.
    fn redraws_marker_prefix(&self, rule: &PasteRule, reading: &BoxReading) -> bool {
        let Some((_, Some(marker))) = &self.stable else {
            return false;
        };
        let Some((part, (end, 0))) = reading.draft.as_deref().zip(reading.draft_cursor) else {
            return false;
        };
        !self.edited
            && !self.recovered
            && reading.info.state == InputState::Draft
            && reading.draft_hidden().is_none()
            && !part.is_empty()
            && end < marker.len()
            && marker
                .get(..end)
                .is_some_and(|prefix| prefix.trim_end() == part)
            && facade_rules::shows_paste_placeholder(rule, marker, &self.paste.text)
            && !facade_rules::is_paste_placeholder(rule, part)
    }

    fn sees_paste_end(
        &self,
        rule: &PasteRule,
        reading: &BoxReading,
        unmeasured_proven: bool,
    ) -> bool {
        reading.shows_full_row_end(&self.paste.text)
            || (reading.paste_drawing.is_some()
                && reading.draft.as_deref().is_some_and(|shown| {
                    facade_rules::shows_paste_placeholder(rule, shown, &self.paste.text)
                        || (unmeasured_proven && facade_rules::is_paste_placeholder(rule, shown))
                        || facade_rules::shows_paste_end(reading, &self.paste.text)
                        || facade_rules::shows_folded_end(
                            rule,
                            shown,
                            &self.paste.text,
                            reading.draft_hidden(),
                        )
                }))
    }

    /// Bounds the erase by the draft the input actually shows and the CLI's deletion unit.
    fn erase_count(
        &mut self,
        rule: &PasteRule,
        reading: &BoxReading,
        checks_end: bool,
    ) -> Option<usize> {
        if !self.owns_draft(rule, reading, false, false) {
            return None;
        }
        if self.shows_own(rule, reading) {
            return self.cleanup_count(rule);
        }
        if self.recovered
            || (checks_end && self.shown.is_none() && !self.sees_paste_end(rule, reading, false))
        {
            return None;
        }
        let drawn = facade_rules::draft_backspace_count(rule, reading)?;
        Some(rule.backspace_count(&self.paste.text).max(drawn))
    }

    /// MSG-57. Whether a draft that changed after Enter still begins as the paste does. Other text,
    /// such as a CLI's hint or a frame read half drawn, may stand in the box after the CLI took the
    /// message.
    fn keeps_its_start(&self, reading: &BoxReading) -> bool {
        reading.draft.as_deref().is_some_and(|shown| {
            let start: String = shown
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .take(START_CHARS)
                .collect();
            !start.is_empty() && facade_rules::could_be_paste_prefix(&self.paste.text, &start)
        })
    }

    /// How a delivery ends whose submission key did not go.
    fn unsubmitted(&self, enter_written: bool) -> Outcome {
        if self.recovered && !enter_written {
            Outcome::UNCONFIRMED
        } else {
            Typist::uncleared(enter_written)
        }
    }
}

impl Batch {
    fn needs_original_draft(&self) -> bool {
        self.messages
            .iter()
            .any(|message| message.needs_original_draft)
    }

    /// MSG-34, MSG-39. A batch exposed to outside edits needs its own draft before any automatic
    /// Enter. Keep the predicate shared with the actor's write check.
    fn permits_submission(
        &self,
        rule: &PasteRule,
        reading: &BoxReading,
        original_frame: bool,
        untouched_paste: bool,
    ) -> bool {
        if !self.needs_original_draft() {
            return true;
        }
        original_frame
            && reading.info.state == InputState::Draft
            && !reading.unsure
            && !reading.cursor_inferred
            && reading.draft_hidden().is_none()
            && !rule.shows_tab_to_expand(reading)
            && reading.draft_cursor.is_some()
            && if self.draft.edited {
                self.draft.restoring_literal
                    && reading
                        .draft
                        .as_deref()
                        .is_some_and(|shown| !facade_rules::is_paste_placeholder(rule, shown))
                    && reading.matches_literal_draft(&self.draft.paste.text)
            } else {
                reading.matches_delivery_draft(rule, &self.draft.paste.text, untouched_paste)
                    || (self.submissions == 0
                        && !self.draft.recovered
                        && untouched_paste
                        && reading.matches_draft_ignoring_whitespace(rule, &self.draft.paste.text))
            }
    }

    fn confirmed_submission(
        &self,
        seen: &InputObservation<'_>,
        deadline: Instant,
    ) -> Option<Outcome> {
        if seen.empty_after_write.is_some_and(|at| at <= deadline) {
            Some(Outcome::Typed)
        } else {
            self.draft
                .person_submitted(seen, deadline)
                .then(|| self.outcome(Outcome::Typed))
        }
    }

    /// A question before proof leaves the outcome uncertain even if another Enter later takes
    /// the draft. Keep the actual terminal write facts.
    fn outcome(&self, outcome: Outcome) -> Outcome {
        if self.evidence != DeliveryEvidence::InteractionAfterWrite {
            return self.with_after_enter(outcome);
        }
        let (text_written, enter_written) = match outcome {
            Outcome::Typed => (TextWritten::Full, Some(self.submissions > 0)),
            Outcome::Withdrawn {
                text_written,
                enter_written,
                ..
            } => (text_written, enter_written),
            Outcome::Failed {
                text_written,
                enter_written,
                ..
            } => (text_written, enter_written),
        };
        Outcome::Failed {
            reason: DeliveryFailure::InteractionAfterWrite,
            text_written,
            enter_written,
            seen: None,
        }
    }

    /// An Enter that reached the terminal and was not confirmed says what the input showed after
    /// it.
    fn with_after_enter(&self, outcome: Outcome) -> Outcome {
        match outcome {
            Outcome::Failed {
                reason: DeliveryFailure::SubmissionUnconfirmed,
                enter_written: Some(true),
                seen: None,
                ..
            } => outcome.with_seen(self.after_enter),
            _ => outcome,
        }
    }

    /// What the input shows of this paste after an Enter, where it still holds it: the paste and a
    /// line break the Enter added, or the paste as it was.
    fn seen_after_enter(&self, rule: &PasteRule, reading: &BoxReading) -> Option<DeliverySeen> {
        if !self
            .draft
            .paste
            .matches(rule, reading, self.draft.recovered)
        {
            None
        } else if reading.trailing_blank_rows.is_some_and(|rows| rows > 0) {
            Some(DeliverySeen::LineBreak)
        } else {
            Some(DeliverySeen::DraftKept)
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.messages.iter().map(|m| m.deadline).min()
    }

    /// MSG-55: where `reading` shows more of the paste typed than every reading before, and one of
    /// those showed some, moves each message's deadline on to a delivery's time after `now`, never
    /// earlier and at most to the paste's latest. Returns the deadline where one moved.
    fn note_progress(&mut self, reading: &BoxReading, now: Instant) -> Option<Instant> {
        let typed = reading.typed_paste_len(&self.draft.paste.text)?;
        let before = self.draft.typed;
        if typed == 0 || before.is_some_and(|before| typed <= before) {
            return None;
        }
        self.draft.typed = Some(typed);
        before?;
        let until = (now + crate::delivery_limit()).min(self.draft.latest);
        let mut moved = None;
        for message in &mut self.messages {
            if message.deadline < until {
                message.deadline = until;
                moved = Some(until);
            }
        }
        moved
    }

    fn held(&self, console: Option<ConsoleTyping>) -> usize {
        match self.phase {
            DeliveryPhase::AwaitingPaste => self
                .messages
                .iter()
                .map(|message| message.most_bytes(console))
                .sum(),
            DeliveryPhase::Draft => 1,
            _ => 0,
        }
    }
}

/// Serial input state. The actor calls it exclusively; it never writes a PTY or takes a lock.
pub(crate) struct Typist {
    deliveries: DeliveryHandle,
    rule: Option<&'static Rule>,
    /// How the CLI takes typing where it reads console input records.
    console: Option<ConsoleTyping>,
    /// How the typist writes for the CLI: as `console` says, else with its paste as key-down
    /// records where the CLI's rule asks for that on Windows (MSG-33).
    typing: Option<ConsoleTyping>,
    /// Whether the typist runs on Windows, where a rule can ask to see the end of the paste
    /// before Enter. Tests set it to check that path on every host.
    windows: bool,
    calls: VecDeque<Typing>,
    current: Option<Typing>,
    inbox: VecDeque<MessageTyping>,
    batch: Option<Batch>,
    /// An observation persisted before any later edit can be sent to the terminal.
    draft_proof: Option<(u64, DraftProof)>,
    receipt: Option<Receipt>,
    submitted: Option<Submission>,
    entered: bool,
    paste_held: bool,
    /// The agent named in what a probe logs.
    agent: String,
    /// A probe under way: nothing else is typed until it is done.
    probing: Option<Probe>,
    /// The last probe awaiting a late echo, without holding other input.
    late_probe: Option<Probe>,
    /// What each row this run's probes tried was found to be: a row is tried once a run.
    probed: HashMap<Vec<LineCell>, ProbeVerdict>,
    /// The run's start waits on an input a probe may tell.
    probe_wanted: bool,
    /// The wait before Enter of the current delivery, in place of the rule's; only a measurement
    /// build sets it (`facade_rules::perf_enter_ms`).
    enter_ms: Option<u64>,
    /// The per-line wait a measurement build sets for the current delivery.
    #[cfg(feature = "perf")]
    line_ms: Option<u64>,
    /// Messages that failed since the actor last took them, for the daemon's log.
    failed: Vec<FailureNote>,
}

/// A message the typist settled as failed (MSG-54).
pub(crate) struct FailureNote {
    /// Who sent it: an agent ID, or `human`.
    pub(crate) from: String,
    pub(crate) number: u64,
    pub(crate) outcome: Outcome,
}

impl FailureNote {
    /// The daemon's warning for this message, sent to agent `to`: why it failed, what the input
    /// showed, what it showed after an Enter that was not confirmed, the CLI and where in the
    /// screen log to look.
    pub(crate) fn line(
        &self,
        to: &str,
        evidence: &str,
        cli: &str,
        screen: Option<(u64, u64)>,
    ) -> String {
        let (reason, enter_written, seen) = match self.outcome {
            Outcome::Withdrawn {
                reason,
                enter_written,
                seen,
                ..
            }
            | Outcome::Failed {
                reason,
                enter_written,
                seen,
                ..
            } => (reason, enter_written, seen),
            Outcome::Typed => (DeliveryFailure::Unknown, None, None),
        };
        let mut line = format!(
            "{}: {evidence}",
            crate::messages::failure_warning(&self.from, self.number, to, reason)
        );
        if reason == DeliveryFailure::SubmissionUnconfirmed
            && enter_written == Some(true)
            && let Some(after) = seen
        {
            line.push_str(&format!("; after Enter {}", wire_word(after)));
        }
        line.push_str(&format!("; cli {cli}"));
        if let Some((generation, record)) = screen {
            line.push_str(&format!("; screen {to}/{generation}.log record {record}"));
        }
        line
    }
}

/// A value's word on the wire, such as `input_unknown`.
fn wire_word(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|word| word.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Settles `numbers` as `outcome` says, and notes each of them still open that fails.
fn settle_noting(
    deliveries: &DeliveryHandle,
    failed: &mut Vec<FailureNote>,
    numbers: &[u64],
    outcome: Outcome,
) -> bool {
    if outcome != Outcome::Typed {
        failed.extend(
            deliveries
                .open_senders(numbers)
                .into_iter()
                .map(|(number, from)| FailureNote {
                    from,
                    number,
                    outcome,
                }),
        );
    }
    deliveries.settle_noted(numbers, outcome)
}

/// What a sender's reason says of an input read as unknown for `cause`.
fn unknown_seen(cause: UnknownCause) -> DeliverySeen {
    match cause {
        UnknownCause::Redrawing => DeliverySeen::Redrawing,
        UnknownCause::Starting => DeliverySeen::CliStarting,
        UnknownCause::NoCursor => DeliverySeen::NoCursor,
        UnknownCause::HintOrDraft => DeliverySeen::HintOrDraft,
        UnknownCause::Layout => DeliverySeen::UnknownLayout,
    }
}

impl Typist {
    /// Uses the supplied delivery handle; later message operations may synchronously persist data.
    pub(crate) fn new(
        agent: &str,
        rule: Option<&'static Rule>,
        console: Option<ConsoleTyping>,
        deliveries: DeliveryHandle,
    ) -> Typist {
        Self {
            deliveries,
            rule,
            console,
            typing: console.or_else(|| rule.and_then(facade_rules::key_records_typing)),
            windows: cfg!(windows),
            calls: VecDeque::new(),
            current: None,
            inbox: VecDeque::new(),
            batch: None,
            draft_proof: None,
            receipt: None,
            submitted: None,
            entered: false,
            paste_held: false,
            agent: agent.to_string(),
            probing: None,
            late_probe: None,
            probed: HashMap::new(),
            probe_wanted: false,
            enter_ms: None,
            #[cfg(feature = "perf")]
            line_ms: None,
            failed: Vec::new(),
        }
    }

    /// The messages that failed since the last call, for the daemon's log.
    pub(crate) fn take_failures(&mut self) -> Vec<FailureNote> {
        std::mem::take(&mut self.failed)
    }

    /// The name of the CLI whose input this typist types into, where it has a rule.
    pub(crate) fn cli(&self) -> Option<&'static str> {
        self.rule.map(|rule| rule.cli.as_str())
    }

    /// A new run of the CLI starts: what the last run's probes found no longer holds, and a probe
    /// under way stops.
    pub(crate) fn clear_probes(&mut self) {
        self.probed.clear();
        self.probing = None;
        self.late_probe = None;
        self.probe_wanted = false;
    }

    /// Establishes the offset of the actor's one startup stroke at its system handoff.
    pub(super) fn tool_write_issued(&mut self, offset: u64) {
        let receipt = self
            .receipt
            .as_mut()
            .filter(|receipt| matches!(receipt.tool_write, Some(ToolReceipt::AwaitingHandoff)))
            .expect("the startup stroke awaits handoff");
        let [end] = receipt.boundaries.as_mut_slice() else {
            unreachable!("a startup intent offers one stroke");
        };
        *end = offset + (*end - receipt.offset);
        receipt.offset = offset;
        receipt.tool_write = Some(ToolReceipt::Issued);
    }

    /// Returns the terminal's write time once the current startup stroke reaches its full range.
    pub(super) fn note_tool_write(
        &mut self,
        written: u64,
        written_at: Option<Instant>,
    ) -> Option<Instant> {
        let at = written_at?;
        let receipt = self.receipt.as_mut().filter(|receipt| {
            matches!(receipt.tool_write, Some(ToolReceipt::Issued)) && written >= receipt.end()
        })?;
        receipt.tool_write = Some(ToolReceipt::Written(at));
        Some(at)
    }

    /// Withdraws tool startup calls whose strokes were never given to the system.
    pub(super) fn withdraw_tool_writes(
        &mut self,
        revoked_write: bool,
        withdraw: impl Fn(Instant) -> bool,
    ) {
        let revoked = |call: &Typing| call.tool_start_deadline.is_some_and(&withdraw);
        self.calls.retain(|call| !revoked(call));
        if self
            .current
            .take_if(|call| revoked(call) && (revoked_write || !call.strokes.is_empty()))
            .is_some()
            && revoked_write
        {
            self.receipt = None;
        }
    }

    /// MSG-29, MSG-31. The person's keys or a call can change what the same row represents.
    /// A probe space that has not shown may sit before or after them, so no Backspace goes for it.
    pub(crate) fn others_write(&mut self) {
        self.late_probe = None;
        self.probed.clear();
        if let Some(probe) = &mut self.probing {
            probe.followed();
        }
    }

    /// The run's start waits on an input that may hold a hint or a draft: it is probed once no call
    /// is typed and no paste is under way.
    pub(crate) fn want_probe(&mut self) {
        self.probe_wanted = true;
    }

    /// `reading` as its row was probed since the last external edit. A hint reads as an empty
    /// input, a draft as a draft.
    pub(crate) fn recall(&self, mut reading: BoxReading) -> BoxReading {
        if reading.info.state == InputState::Usable
            && self
                .probing
                .as_ref()
                .or(self.late_probe.as_ref())
                .is_some_and(|probe| probe.shows_blank_space(&reading))
        {
            let info = &mut reading.info;
            info.state = InputState::Unknown;
            info.evidence
                .push_str(", waiting for the input to be restored after probing");
            reading.unknown_cause = Some(UnknownCause::Redrawing);
            return reading;
        }
        let verdict = reading
            .line
            .as_ref()
            .filter(|_| reading.unsure)
            .and_then(|line| self.probed.get(&line.cells));
        let (state, what) = match verdict {
            Some(ProbeVerdict::Hint) => (InputState::Usable, "a hint"),
            Some(ProbeVerdict::Draft) => (InputState::Draft, "a draft"),
            _ => return reading,
        };
        BoxReading {
            info: InputInfo {
                state,
                evidence: format!("{}; a probe identified it as {what}", reading.info.evidence),
                ..reading.info
            },
            unsure: false,
            unknown_cause: None,
            ..reading
        }
    }

    /// Records a verdict a probe earlier in a replayed journal reached, as its log line shows.
    #[cfg(test)]
    pub(crate) fn remember_probe(&mut self, cells: Vec<LineCell>, verdict: ProbeVerdict) {
        self.probed.insert(cells, verdict);
    }

    /// Whether `reading` is unsure of a row no probe has tried since the last external edit.
    fn unprobed(&self, reading: &BoxReading) -> bool {
        reading.unsure
            && reading
                .line
                .as_ref()
                .is_some_and(|line| !self.probed.contains_key(&line.cells))
    }

    /// Begins a probe of `reading`'s row with its space; the row counts as tried at once.
    fn begin_probe(&mut self, reading: &BoxReading, now: Instant, offset: u64) -> Step {
        if !self.forget_paste_draft() {
            return Step::wait(Some(now + READ_INTERVAL));
        }
        let line = reading.line.clone().expect("an unprobed reading has a row");
        self.probed.insert(line.cells.clone(), ProbeVerdict::Other);
        self.probing = Some(Probe::new(line, now));
        self.late_probe = None;
        self.record_write(offset, 1);
        Step {
            write: b" ".to_vec(),
            wake: Some(now + PROBE_READ),
            ..Step::default()
        }
    }

    /// One step of the probe under way. A later external edit invalidates its verdict.
    fn continue_probe(
        &mut self,
        mut probe: Probe,
        now: Instant,
        offset: u64,
        read_screen: &dyn Fn() -> BoxReading,
    ) -> Option<Step> {
        match probe.next(&self.agent, now, read_screen) {
            Next::Wait(at) => {
                self.probing = Some(probe);
                Some(Step::wait(Some(at)))
            }
            Next::Backspace => {
                self.probing = Some(probe);
                self.record_write(offset, 1);
                let mut write = Vec::new();
                Key::Backspace.write(false, &mut write);
                Some(Step {
                    write,
                    wake: Some(now + PROBE_READ),
                    ..Step::default()
                })
            }
            Next::Done(verdict) => {
                if probe.can_keep_verdict() {
                    self.probed.insert(probe.row().to_vec(), verdict);
                }
                None
            }
            Next::LateEcho => {
                let read_again = probe.restoration_reread_at().map(|at| at.max(now));
                self.late_probe = Some(probe);
                read_again.map(|at| Step::wait(Some(at)))
            }
        }
    }

    fn observe_late_probe<'a>(
        &mut self,
        now: Instant,
        observe: &dyn Fn() -> InputObservation<'a>,
    ) -> Option<Instant> {
        let mut probe = self.late_probe.take()?;
        let seen = observe();
        let mut read_again = None;
        if seen.can_probe {
            if probe.erasing() {
                match probe.late_restoration(now, &seen.current) {
                    Some(LateRestoration::Confirmed(verdict)) => {
                        self.probed.insert(probe.row().to_vec(), verdict);
                        return None;
                    }
                    Some(LateRestoration::ReadAgain(at)) => read_again = Some(at),
                    None => {}
                }
            } else if probe.echoed_late(now, &seen.current) {
                self.probing = Some(probe);
                return None;
            }
        }
        self.late_probe = Some(probe);
        read_again
    }

    /// Advances receipt accounting, then a probe, one call or delivery; persistence may block, no
    /// typist lock. `observe` reads the input box, where a step needs it.
    pub(crate) fn step<'a>(
        &mut self,
        now: Instant,
        written: u64,
        queued: u64,
        modes: Modes,
        writes: BoxWrites,
        observe: &dyn Fn() -> InputObservation<'a>,
    ) -> Step {
        let read_screen = || observe().current;
        if let Some(receipt) = &mut self.receipt
            && receipt.arrived.is_none()
        {
            if !receipt.complete(written) {
                if self.probing.is_some() {
                    return self.advance_delivery(
                        now,
                        queued,
                        modes,
                        BoxWrites::ObserveOnly,
                        observe,
                        None,
                    );
                }
                return self.stalled(now, written, observe);
            }
            receipt.arrived = Some(match receipt.tool_write {
                Some(ToolReceipt::Written(at)) => at,
                _ => now,
            });
            if let Some(probe) = &mut self.probing {
                probe.wrote_key(now);
            }
            if let Some(call) = &mut self.current {
                call.completed += receipt.boundaries.len();
            } else if let Some(batch) = &mut self.batch
                && receipt.submits
            {
                if matches!(batch.phase, DeliveryPhase::Submitting)
                    && batch.submissions == 0
                    && now < batch.draft.hold_until
                {
                    let draw = self.rule.and_then(|rule| rule.paste.submit_clear_time());
                    batch.draft.hold_until = now + draw.unwrap_or(SLOWEST_DRAW);
                }
                batch.submissions += 1;
                if let Some(message) = batch.messages.first() {
                    facade_base::perf_mark!(
                        "c1.typist.enter",
                        facade_base::perf::MessageKey(message.number),
                        batch.submissions
                    );
                }
                #[cfg(debug_assertions)]
                crate::gate_for_test("message-enter-written");
            }
        }
        if self
            .current
            .as_ref()
            .is_some_and(|call| call.strokes.is_empty())
        {
            let call = self.current.take().expect("completed call");
            if let Some(submission) = call.submission {
                self.submitted = Some(*submission);
            }
            let _ = call.answer.send(Ok(()));
        }
        let pause = self
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.paused(now));
        let mut late_read = None;
        match writes {
            BoxWrites::AwaitingEscape if self.probing.is_some() => {
                return self.advance_delivery(now, queued, modes, writes, observe, pause);
            }
            BoxWrites::AwaitingEscape => {}
            BoxWrites::Allowed
            | BoxWrites::ProbeOnly
            | BoxWrites::ObserveOnly
            | BoxWrites::SettleOnly => {
                if matches!(writes, BoxWrites::Allowed | BoxWrites::ProbeOnly)
                    && pause.is_none()
                    && self.probing.is_none()
                {
                    late_read = self.observe_late_probe(now, observe);
                }
                if let Some(probe) = self.probing.take()
                    && let Some(mut step) = self.continue_probe(probe, now, queued, &read_screen)
                {
                    if step.write.is_empty() {
                        let waiting = self.advance_delivery(
                            now,
                            queued,
                            modes,
                            BoxWrites::ObserveOnly,
                            observe,
                            pause,
                        );
                        step.wake = step.wake.into_iter().chain(waiting.wake).min();
                    }
                    return step;
                }
                if self.probe_wanted
                    && pause.is_none()
                    && self.current.is_none()
                    && self.calls.is_empty()
                    && !self.occupies_input()
                {
                    self.probe_wanted = false;
                    let seen = observe();
                    if seen.can_probe && self.unprobed(&seen.current) {
                        return self.begin_probe(&seen.current, now, queued);
                    }
                }
            }
        }
        if self.current.is_none() && !self.pasting() {
            self.current = self.calls.pop_front();
        }
        let mut step = if self.current.is_some() {
            match pause {
                Some(at) => Step::wait(Some(at)),
                None if !self.forget_paste_draft() => Step::wait(Some(now + READ_INTERVAL)),
                None => self.emit_call(now, queued, modes),
            }
        } else {
            self.advance_delivery(now, queued, modes, writes, observe, pause)
        };
        if let Some(at) = late_read {
            step.wake = Some(step.wake.map_or(at, |wake| at.min(wake)));
        }
        step
    }

    /// Stops every call and delivery with its actual write progress; delivery persistence may block.
    pub(crate) fn fail_all(&mut self, written: u64, why: &str) {
        (self.probing, self.late_probe, self.probe_wanted) = (None, None, false);
        if let Some(mut call) = self.current.take() {
            let mut remaining = call.strokes.len();
            let mut partial = false;
            if let Some(receipt) = &self.receipt
                && receipt.arrived.is_none()
            {
                let (full, part) = receipt.progress(written);
                call.completed += full;
                remaining += receipt.boundaries.len() - full;
                partial = part;
            }
            let response = if remaining == 0 {
                Ok(())
            } else {
                Err(call.interruption(why, partial))
            };
            if remaining == 0
                && let Some(submission) = call.submission
            {
                self.submitted = Some(*submission);
            }
            let _ = call.answer.send(response);
        }
        for call in self.calls.drain(..) {
            let error = ErrorBody::new(Reason::Ended, format!("{why}; nothing was typed"));
            let _ = call.answer.send(Err(error));
        }
        if let Some(batch) = self.batch.take().filter(|batch| !batch.messages.is_empty()) {
            let (text_written, enter_written) = self.delivery_progress(&batch, written);
            let outcome = Outcome::Failed {
                reason: DeliveryFailure::Ended,
                text_written,
                enter_written,
                seen: None,
            };
            self.settle_delivery(&batch.messages, batch.outcome(outcome));
        }
        let pending: Vec<_> = self.inbox.drain(..).collect();
        settle_noting(
            &self.deliveries,
            &mut self.failed,
            &numbers(&pending),
            Outcome::untyped(DeliveryFailure::Ended),
        );
        self.receipt = None;
        self.probing = None;
    }

    /// Restores a persisted paste without retyping; persistence on refusal may block, no typist lock.
    pub(crate) fn finish_paste(
        &mut self,
        messages: Vec<MessageTyping>,
        previous_text: Option<String>,
        observed: Option<DraftProof>,
    ) {
        match (self.rule, self.batch.is_none()) {
            (Some(rule), true) => {
                self.draft_proof = observed
                    .zip(messages.first())
                    .map(|(proof, first)| (first.number, proof));
                let mut text = joined(&messages);
                if self.checks_paste_end(&rule.paste) {
                    text.truncate(without_final_breaks(&text).len());
                }
                self.read_settle_overrides();
                let began = Instant::now();
                let hold_until = self.holds_keys_until(began, &text);
                let mut draft = DraftCheck::new(text, began, hold_until, false);
                draft.previous = previous_text.map(|text| PasteDraft { text });
                draft.recovered = true;
                let phase = if observed.is_some_and(|proof| proof.cleanup.is_some()) {
                    let deadline = messages
                        .iter()
                        .map(|message| message.deadline)
                        .min()
                        .unwrap();
                    DeliveryPhase::Clearing(Cleanup::new(deadline + RESPONSE_GRACE))
                } else {
                    DeliveryPhase::Draft
                };
                self.batch = Some(Batch {
                    messages,
                    draft,
                    phase,
                    submissions: 0,
                    interrupted: false,
                    evidence: DeliveryEvidence::Pending,
                    replaced: false,
                    erase: None,
                    after_enter: None,
                });
            }
            _ => {
                self.deliveries
                    .settle(&numbers(&messages), Outcome::UNCONFIRMED);
            }
        }
    }

    /// Invalidates the old draft before enqueuing keys that could edit it.
    pub(crate) fn forget_paste_draft(&mut self) -> bool {
        if !self.revoke_paste_observation() {
            return false;
        }
        if let Some(batch) = &self.batch
            && let DeliveryPhase::Clearing(cleanup) = &batch.phase
        {
            if let Some((_, outcome)) = cleanup.report {
                settle_noting(
                    &self.deliveries,
                    &mut self.failed,
                    &numbers(&batch.messages),
                    outcome,
                );
            }
            self.batch = None;
        }
        true
    }

    /// The live drain at takeover saw an empty box before the cleanup was attached.
    pub(crate) fn finish_recovered_cleanup(&mut self) -> bool {
        let Some(batch) = &self.batch else {
            return self.revoke_paste_observation();
        };
        let outcome = batch.outcome(self.empty_cleanup_outcome(false, true));
        if !self.complete_cleanup(&numbers(&batch.messages), outcome) {
            return false;
        }
        self.batch = None;
        true
    }

    /// Revokes recovery's authority before a user key. A live cleanup can still prove its tail
    /// from later output when the key went to a menu.
    pub(super) fn revoke_paste_observation(&mut self) -> bool {
        if let Some((number, _)) = self.draft_proof {
            if !self.deliveries.forget_paste_draft(number) {
                return false;
            }
            self.draft_proof = None;
        }
        true
    }

    fn complete_cleanup(&mut self, numbers: &[u64], outcome: Outcome) -> bool {
        if matches!(outcome, Outcome::Withdrawn { .. }) {
            // Settlement stores the confirmed erase together with retiring its saved proof.
            if !settle_noting(&self.deliveries, &mut self.failed, numbers, outcome) {
                return false;
            }
            self.draft_proof = None;
        } else {
            if !self.revoke_paste_observation() {
                return false;
            }
            settle_noting(&self.deliveries, &mut self.failed, numbers, outcome);
        }
        true
    }

    /// Fences a cleanup write before the terminal can give its bytes to the OS.
    pub(crate) fn before_write(&mut self, offset: u64, count: usize) -> bool {
        let Some((number, proof)) = self.draft_proof else {
            return true;
        };
        let Some(progress) = proof.cleanup else {
            return true;
        };
        if self.clearing_write().is_none_or(|(_, receipt)| {
            offset + count as u64 <= receipt.offset
                || offset >= *receipt.boundaries.last().expect("one cleanup write")
        }) || progress.writing
        {
            return true;
        }
        self.keep_cleanup(
            number,
            proof,
            CleanupProgress {
                writing: true,
                ..progress
            },
        )
    }

    /// Fences the revocable portion of a cleanup before offering it to the terminal. Returns
    /// whether this attempt recorded an erase fence, or `None` on failure to persist it.
    pub(super) fn before_actor_write(
        &mut self,
        offset: u64,
        count: usize,
        erase: bool,
    ) -> Option<bool> {
        if !erase {
            return self.before_write(offset, count).then_some(false);
        }
        let Some((number, proof)) = self.draft_proof else {
            return Some(false);
        };
        let Some(progress) = proof.cleanup.filter(|progress| !progress.writing) else {
            return Some(false);
        };
        self.keep_cleanup(
            number,
            proof,
            CleanupProgress {
                writing: true,
                ..progress
            },
        )
        .then_some(true)
    }

    /// A checked offer was withdrawn before any part of it reached the system.
    pub(super) fn cancel_unissued_erase(&mut self) {
        if let Some((number, proof)) = self.draft_proof
            && let Some(progress) = proof.cleanup.filter(|progress| progress.writing)
        {
            self.keep_cleanup(
                number,
                proof,
                CleanupProgress {
                    writing: false,
                    ..progress
                },
            );
        }
    }

    /// Advances cleanup by the bytes the terminal reported written, before looking for a redraw.
    pub(crate) fn wrote(&mut self, written: u64) -> bool {
        if let Some((number, proof)) = self.draft_proof
            && proof.cleanup.is_some_and(|progress| progress.writing)
            && let Some((earlier, receipt)) = self.clearing_write()
        {
            let end = *receipt.boundaries.last().expect("one cleanup write");
            let count = written.min(end).saturating_sub(receipt.offset);
            let written = earlier + u32::try_from(count).expect("bounded cleanup length");
            let saved = self.keep_cleanup(
                number,
                proof,
                CleanupProgress {
                    written,
                    writing: false,
                },
            );
            if saved && count != 0 {
                crate::gate_for_test("after-paste-cleanup-write");
            }
            return count != 0;
        }
        false
    }

    fn clearing_write(&self) -> Option<(u32, &Receipt)> {
        match (&self.batch.as_ref()?.phase, &self.receipt) {
            (DeliveryPhase::Clearing(cleanup), Some(receipt)) => {
                Some((cleanup.queued_after?, receipt))
            }
            _ => None,
        }
    }

    fn keep_cleanup(
        &mut self,
        number: u64,
        mut proof: DraftProof,
        progress: CleanupProgress,
    ) -> bool {
        proof.cleanup = Some(progress);
        if self.deliveries.record_cleanup(number, proof) {
            self.draft_proof = Some((number, proof));
            true
        } else {
            false
        }
    }

    /// Queues the first prompt ahead of unbegun deliveries, synchronously and without locks.
    pub(crate) fn deliver_first(&mut self, prompt: MessageTyping) {
        self.inbox.push_front(prompt);
    }

    /// Settles a prompt the run cannot take; persistence may block, no typist lock. The settle
    /// logs its warning itself (MSG-54).
    pub(super) fn fail_prompt(&self, prompt: MessageTyping, reason: DeliveryFailure) {
        self.deliveries
            .settle(&[prompt.number], Outcome::untyped(reason));
    }

    /// Queues one program call synchronously; no I/O or locks.
    pub(crate) fn push(&mut self, typing: Typing) {
        self.calls.push_back(typing);
    }
    /// Queues one delivery synchronously; no I/O or locks.
    pub(crate) fn deliver(&mut self, message: MessageTyping) {
        self.inbox.push_back(message);
    }
    /// Latches the edit on each delivery already waiting or in a batch, through its retries.
    pub(super) fn guard_waiting_deliveries(&mut self) {
        for message in self
            .inbox
            .iter_mut()
            .chain(self.batch.iter_mut().flat_map(|batch| &mut batch.messages))
        {
            message.needs_original_draft = true;
        }
    }

    pub(super) fn guards_current_delivery(&self) -> bool {
        self.batch.as_ref().is_some_and(Batch::needs_original_draft)
    }

    pub(super) fn shows_draft_before_restore(&self, reading: &BoxReading) -> bool {
        self.batch
            .as_ref()
            .zip(self.paste_rule())
            .is_some_and(|(batch, rule)| {
                batch.needs_original_draft()
                    && batch.draft.edited
                    && !batch.draft.recovered
                    && reading.shows_draft_before_restore(rule, &batch.draft.paste.text)
            })
    }

    pub(super) fn note_paste_restoration(&mut self, restoring: bool) {
        if let Some(batch) = &mut self.batch {
            batch.draft.restoring_literal = restoring;
        }
    }

    pub(super) fn can_submit_original(
        &self,
        reading: &BoxReading,
        original_frame: bool,
        untouched_paste: bool,
    ) -> bool {
        self.batch
            .as_ref()
            .zip(self.paste_rule())
            .is_some_and(|(batch, rule)| {
                batch.permits_submission(rule, reading, original_frame, untouched_paste)
            })
    }

    /// Suspends new pastes during takeover and tells the actor to withdraw an unissued first
    /// paste. Reopens its messages for the next daemon if the reservation can be released.
    pub(crate) fn hold_pastes(&mut self) -> bool {
        self.paste_held = true;
        let Some(batch) = self
            .batch
            .as_ref()
            .filter(|batch| matches!(batch.phase, DeliveryPhase::AwaitingPaste))
        else {
            return false;
        };
        if self
            .deliveries
            .release_unissued_paste(&numbers(&batch.messages))
        {
            let batch = self.batch.take().expect("reserved paste");
            self.inbox.extend(batch.messages);
        }
        true
    }
    /// Reads the rule supplied at construction; no I/O or locks.
    pub(crate) fn paste_rule(&self) -> Option<&'static PasteRule> {
        self.rule.map(|rule| &rule.paste)
    }
    /// How the typist writes for the CLI, which sizes the input it holds.
    pub(crate) fn typing(&self) -> Option<ConsoleTyping> {
        self.typing
    }
    /// Sets how the typist writes for the CLI, as [`Typist::new`] takes it on one system or another,
    /// so that a test checks the same writes on every host (MSG-33).
    #[cfg(test)]
    pub(crate) fn set_typing(&mut self, typing: Option<ConsoleTyping>) {
        self.typing = typing;
    }
    /// Reads queued input's maximum size as the CLI's terminal takes it, excluding bytes already
    /// emitted; no I/O or locks.
    pub(crate) fn held_bytes(&self) -> usize {
        let console = self.typing;
        self.calls
            .iter()
            .map(|call| call.most_bytes(console))
            .sum::<usize>()
            + self
                .current
                .as_ref()
                .map_or(0, |call| call.most_bytes(console))
            + self
                .inbox
                .iter()
                .map(|message| message.most_bytes(console))
                .sum::<usize>()
            + self.batch.as_ref().map_or(0, |batch| batch.held(console))
    }
    /// Takes the last confirmed submission synchronously; no I/O or locks.
    pub(crate) fn take_submitted(&mut self) -> Option<Submission> {
        self.submitted.take()
    }
    /// Takes whether a program Enter was emitted; no I/O or locks.
    pub(crate) fn take_entered(&mut self) -> bool {
        std::mem::take(&mut self.entered)
    }
    /// Reads whether any input work remains; no I/O or locks.
    pub(crate) fn busy(&self) -> bool {
        self.types_calls() || self.reads_input() || self.probing.is_some() || self.probe_wanted
    }
    /// Reads whether a probe is under way; no I/O or locks.
    pub(crate) fn probing(&self) -> bool {
        self.probing.is_some()
    }

    /// Whether a late Backspace can still be confirmed from output after its write.
    pub(super) fn watches_late_probe_restore(&self) -> bool {
        self.late_probe.as_ref().is_some_and(Probe::erasing)
    }

    pub(super) fn has_late_probe(&self) -> bool {
        self.late_probe.is_some()
    }

    pub(super) fn can_keep_probe_restore_frame(&self) -> bool {
        self.probing.as_ref().is_some_and(Probe::can_watch_restore)
            || self.watches_late_probe_restore()
    }

    pub(super) fn probe_is_erasing(&self) -> bool {
        self.probing.as_ref().is_some_and(Probe::erasing)
    }

    pub(super) fn can_write_probe_space(&self, reading: Option<&BoxReading>) -> bool {
        self.probing
            .as_ref()
            .zip(reading)
            .is_some_and(|(probe, reading)| probe.can_write_space(reading))
    }

    /// A probe whose space was never issued didn't try the row.
    pub(super) fn withdraw_probe_space(&mut self) {
        if let Some(probe) = self.probing.take() {
            self.probed.remove(probe.row());
            self.receipt = None;
        }
    }

    pub(super) fn recheck_probe_erase(&mut self, reading: Option<&BoxReading>) -> bool {
        let allowed = self
            .probing
            .as_mut()
            .is_some_and(|probe| probe.recheck_erase(reading));
        if !allowed {
            self.receipt = None;
        }
        allowed
    }

    pub(super) fn observe_probe_frame(
        &mut self,
        key: ProbeKey,
        reading: BoxReading,
        input_written: bool,
        complete: bool,
        synchronized: bool,
    ) {
        let active = self.probing.is_some();
        let probe = self.probing.as_mut().or(self.late_probe.as_mut());
        if let (Some(probe), Some(rule)) = (probe, self.rule) {
            if complete {
                probe.observe_space_evidence(key, &reading, input_written, synchronized);
            }
            if active || probe.erasing() {
                probe.saw_frame(&rule.input, reading, input_written, complete, synchronized);
            }
        }
    }

    /// Reads whether delivery has passed persistence and awaits settlement; no I/O or locks.
    pub(crate) fn pasting(&self) -> bool {
        self.batch.as_ref().is_some_and(|batch| match batch.phase {
            DeliveryPhase::Clearing(cleanup) => cleanup.report.is_some(),
            _ => !batch.messages.is_empty(),
        })
    }

    /// The deadline of the paste whose submission key the typist has yet to write.
    pub(crate) fn draft_deadline(&self) -> Option<Instant> {
        self.batch
            .as_ref()
            .filter(|batch| matches!(batch.phase, DeliveryPhase::Draft))
            .and_then(Batch::deadline)
    }

    /// A plain draft or text under a working footer can still be our text as drawn by the CLI.
    /// A paste marker identifies it only when its size and identity match this paste.
    pub(super) fn redraws_delivery_draft(&self, reading: &BoxReading) -> bool {
        self.paste_rule()
            .zip(self.batch.as_ref())
            .is_some_and(|(rule, batch)| {
                reading.draft.as_deref().is_none_or(|draft| {
                    !facade_rules::is_paste_placeholder(rule, draft)
                        || reading
                            .draft_hidden()
                            .is_some_and(|rows| rows.above != 0 || rows.below != 0)
                        || batch.draft.restored_in(rule, reading)
                })
            })
    }

    /// Whether this batch's Enter was issued and can be confirmed by an empty frame.
    pub(super) fn awaiting_submission_confirmation(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| matches!(batch.phase, DeliveryPhase::Submitting))
    }

    /// Whether the input shows the hint its CLI restores once a submission cleared it.
    pub(super) fn shows_submission_hint(&self, reading: &BoxReading) -> bool {
        self.rule
            .is_some_and(|rule| rule.input.shows_submission_hint(reading))
    }

    /// A redrawn native hint can confirm the Enter already sent for this batch.
    pub(super) fn delivery_frame_state(&self, reading: &BoxReading) -> InputState {
        if reading.unsure
            && self.awaiting_submission_confirmation()
            && self
                .rule
                .is_some_and(|rule| rule.input.shows_submission_hint(reading))
        {
            InputState::Usable
        } else {
            reading.info.state
        }
    }

    /// After an observed empty frame, a different paste marker or a later menu does not put this
    /// paste back in the box. An unread or clipped draft cannot establish that distinction.
    pub(super) fn accepts_empty_evidence(&self, reading: BoxReading) -> bool {
        let reading = self.recall(reading);
        match self.delivery_frame_state(&reading) {
            InputState::Usable | InputState::Interaction => true,
            InputState::Draft => !self.redraws_delivery_draft(&reading),
            InputState::Unknown | InputState::Unrecognized => false,
        }
    }

    /// Whether a complete frame shows the whole message a person may submit for us.
    pub(crate) fn shows_whole_paste(&self, reading: &BoxReading) -> bool {
        reading.info.state == InputState::Draft
            && self.batch.as_ref().is_some_and(|batch| {
                !batch.messages.is_empty() && batch.draft.is_original_in(reading)
            })
    }
    /// Reads whether a paste is or may be in the input, delivered or not; no I/O or locks.
    pub(crate) fn occupies_input(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| !matches!(batch.phase, DeliveryPhase::AwaitingPaste))
    }
    /// Whether a complete frame offers the input back to the same delivery draft.
    pub(crate) fn owns_draft(&self, reading: &BoxReading) -> bool {
        let Some(batch) = self
            .batch
            .as_ref()
            .filter(|batch| !matches!(batch.phase, DeliveryPhase::AwaitingPaste))
        else {
            return false;
        };
        let draft = &batch.draft;
        if draft.edited {
            return draft.is_original_in(reading);
        }
        if matches!(batch.phase, DeliveryPhase::Clearing(_))
            && batch
                .erase
                .as_ref()
                .is_some_and(|erase| erase.matches(reading))
        {
            return true;
        }
        self.paste_rule().is_some_and(|rule| {
            draft.is_same(reading)
                && (draft.paste.matches(rule, reading, draft.recovered)
                    || draft
                        .previous
                        .as_ref()
                        .is_some_and(|paste| paste.matches(rule, reading, draft.recovered)))
        })
    }

    pub(super) fn delivery_batch(&self) -> Option<u64> {
        let batch = self.batch.as_ref()?;
        if matches!(batch.phase, DeliveryPhase::AwaitingPaste) {
            return None;
        }
        batch.messages.first().map(|message| message.number)
    }

    pub(super) fn saw_interaction(&mut self) {
        if let Some(probe) = &mut self.probing {
            probe.interrupt_redraws();
        }
        if let Some(probe) = self.late_probe.as_mut().filter(|p| p.erasing()) {
            probe.interrupt_late_restoration();
        }
        if let Some(batch) = &mut self.batch {
            batch.interrupted |= matches!(batch.phase, DeliveryPhase::Submitting);
        }
    }

    /// Tracks a native question or a complete menu after an actual delivery write.
    pub(super) fn saw_delivery_interaction(&mut self, after_paste: bool, after_write: bool) {
        if let Some(batch) = &mut self.batch
            && !matches!(batch.phase, DeliveryPhase::AwaitingPaste)
            && (after_paste
                || after_write
                    && (matches!(batch.phase, DeliveryPhase::Submitting) || batch.submissions > 0))
        {
            batch.evidence = DeliveryEvidence::InteractionAfterWrite;
        }
    }

    pub(super) fn interaction_after_write(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| batch.evidence == DeliveryEvidence::InteractionAfterWrite)
    }

    /// An interaction before an empty composer cannot become automatic delivery evidence later.
    /// A previously observed empty frame remains available to the current decision.
    pub(super) fn accepts_new_empty_evidence(&self) -> bool {
        self.batch.as_ref().is_none_or(|batch| {
            !matches!(batch.phase, DeliveryPhase::Submitting)
                || batch.evidence != DeliveryEvidence::InteractionAfterWrite
        })
    }

    /// Whether the next step can settle a delivery based on the output it has already seen.
    pub(super) fn needs_ready_delivery_output(
        &self,
        now: Instant,
        drawn_after_write: bool,
    ) -> bool {
        let Some(batch) = self
            .batch
            .as_ref()
            .filter(|batch| !batch.messages.is_empty())
        else {
            return false;
        };
        let due = batch.deadline().is_some_and(|deadline| now >= deadline);
        match batch.phase {
            DeliveryPhase::AwaitingPaste => false,
            DeliveryPhase::Draft => {
                due || batch
                    .draft
                    .stable
                    .as_ref()
                    .is_some_and(|(_, draft)| draft.is_none())
            }
            DeliveryPhase::Submitting => due || drawn_after_write,
            DeliveryPhase::Clearing(_) => true,
        }
    }

    /// Until when keys wait for the paste in the input, so that they do not mix into it; no I/O or
    /// locks.
    pub(crate) fn paste_hold_until(&self) -> Option<Instant> {
        let batch = self.batch.as_ref()?;
        match batch.phase {
            DeliveryPhase::AwaitingPaste | DeliveryPhase::Draft | DeliveryPhase::Submitting => {
                Some(batch.draft.hold_until)
            }
            DeliveryPhase::Clearing(cleanup) if cleanup.replace_until.is_some() => {
                Some(batch.draft.hold_until)
            }
            DeliveryPhase::Clearing(cleanup) => cleanup
                .queued_after
                .and_then(|_| cleanup.report.map(|(until, _)| until)),
        }
    }
    /// A person can now change the input, so do not erase an expired paste.
    pub(crate) fn input_edited(&mut self) {
        if let Some(batch) = &mut self.batch {
            batch.draft.edited = true;
            batch.draft.restoring_literal = false;
            batch.interrupted |= matches!(batch.phase, DeliveryPhase::Submitting);
        }
    }

    /// A live paste's disclosure may change when a person's keys go on.
    pub(super) fn note_reveal_input(&mut self) {
        if let Some(batch) = &mut self.batch
            && matches!(batch.phase, DeliveryPhase::Draft)
            && batch.draft.reveal != PasteReveal::Unavailable
        {
            batch.draft.edited = true;
        }
    }

    pub(super) fn shows_collapsed_paste(&self, reading: &BoxReading) -> bool {
        self.paste_rule()
            .is_some_and(|rule| rule.shows_tab_to_expand(reading))
    }

    pub(super) fn disclosure_text_len(&self, reading: &BoxReading) -> Option<usize> {
        self.shows_collapsed_paste(reading)
            .then_some(self.batch.as_ref()?.draft.paste.text.len())
    }

    /// Whether the typist is still following a proposed or partly issued erase.
    pub(super) fn follows_erase(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| batch.erase.is_some())
    }

    /// Reads whether a program call is pending or active; no I/O or locks.
    pub(crate) fn types_calls(&self) -> bool {
        self.current.is_some() || !self.calls.is_empty()
    }
    /// Reads whether a sequence is queued or still awaiting its final write receipt.
    pub(crate) fn sequence_pending(&self) -> bool {
        self.current.as_ref().is_some_and(Typing::is_sequence)
            || self.calls.iter().any(Typing::is_sequence)
    }
    /// Reads whether message confirmation needs input observations; no I/O or locks.
    pub(crate) fn reads_input(&self) -> bool {
        self.batch.is_some() || !self.inbox.is_empty()
    }

    pub(crate) fn awaiting_cleanup_frame(&self) -> bool {
        self.batch.as_ref().is_some_and(|batch| {
            matches!(batch.phase, DeliveryPhase::Clearing(cleanup)
                if batch.draft.recovered || cleanup.queued_after.is_some())
        }) && self
            .draft_proof
            .and_then(|(_, proof)| proof.cleanup)
            .is_some()
    }

    pub(crate) fn recovering_cleanup(&self) -> bool {
        self.batch.as_ref().is_some_and(|batch|
            batch.draft.recovered &&
                matches!(batch.phase, DeliveryPhase::Clearing(cleanup) if cleanup.queued_after.is_none()))
    }

    /// An expired restored draft needs new paint before the first cleanup step can offer keys.
    pub(super) fn expired_recovered_draft(&self, now: Instant) -> bool {
        self.draft_proof.is_some()
            && self.batch.as_ref().is_some_and(|batch| {
                batch.draft.recovered
                    && matches!(batch.phase, DeliveryPhase::Draft)
                    && batch.deadline().is_some_and(|deadline| now >= deadline)
            })
    }

    /// How long keys wait at most for the submission key of a paste of `text` that begins now: as long
    /// as a slow CLI takes to read and show it.
    fn holds_keys_until(&self, now: Instant, text: &str) -> Instant {
        let settles = self
            .paste_rule()
            .map_or(Duration::ZERO, |rule| self.settle_time(rule, text));
        now + console_time(self.console, text) + settles + SLOWEST_DRAW
    }

    /// How long a delivery's draft of `text` shows before its Enter.
    fn settle_time(&self, rule: &PasteRule, text: &str) -> Duration {
        #[cfg(feature = "perf")]
        let line_ms = self.line_ms;
        #[cfg(not(feature = "perf"))]
        let line_ms = None;
        facade_rules::settle_time_with(rule, text, self.enter_ms, line_ms)
    }

    /// Reads the measurement waits for this delivery.
    fn read_settle_overrides(&mut self) {
        self.enter_ms = self
            .rule
            .and_then(|rule| facade_rules::perf_enter_ms(&rule.cli));
        #[cfg(feature = "perf")]
        {
            self.line_ms = self
                .rule
                .and_then(|rule| facade_rules::perf_line_ms(&rule.cli));
        }
    }

    fn record_write(&mut self, offset: u64, length: usize) -> &mut Receipt {
        self.receipt.insert(Receipt {
            offset,
            boundaries: vec![offset + length as u64],
            arrived: None,
            delay: Duration::ZERO,
            submits: false,
            tool_write: None,
        })
    }

    fn emit_call(&mut self, now: Instant, offset: u64, modes: Modes) -> Step {
        if self
            .current
            .as_ref()
            .and_then(|call| call.start_by)
            .is_some_and(|deadline| deadline <= now)
        {
            let call = self.current.take().expect("active call");
            let _ = call.answer.send(Err(crate::effect_deadline_passed()));
            return Step::wait(Some(now));
        }
        self.others_write();
        let paste_rule = self.paste_rule();
        let call = self.current.as_mut().expect("active call");
        let mut receipt = Receipt {
            offset,
            boundaries: Vec::new(),
            arrived: None,
            delay: Duration::ZERO,
            submits: false,
            tool_write: call
                .tool_start_deadline
                .map(|_| ToolReceipt::AwaitingHandoff),
        };
        let mut result = Step::default();
        while let Some(stroke) = call.strokes.pop_front() {
            let before = result.write.len();
            stroke.write(modes, self.typing, &mut result.write);
            match &stroke {
                Stroke::Paste(text) => {
                    ComposerKey::append_text(&mut result.composer, text.as_bytes())
                }
                Stroke::Key(key) => {
                    // A console can take a logical character as two UTF-16 records.
                    let mut utf8 = [0; 4];
                    let bytes = match key {
                        Key::Character(ch) => ch.encode_utf8(&mut utf8).as_bytes(),
                        _ => &result.write[before..],
                    };
                    for key in PersonKeys::written_key(bytes) {
                        ComposerKey::append(&mut result.composer, key);
                    }
                }
            }
            self.entered |= matches!(stroke, Stroke::Key(Key::Enter));
            receipt.boundaries.push(offset + result.write.len() as u64);
            receipt.delay = stroke.delay(paste_rule, self.console);
            if call.is_sequence() || receipt.delay != Duration::ZERO {
                break;
            }
        }
        if !result.write.is_empty() {
            call.start_by = None;
            result.tool_start_deadline = call.tool_start_deadline;
        }
        if !result.write.is_empty()
            && let Some(batch) = &mut self.batch
        {
            // A program call can edit the box just like keys from the person.
            batch.draft.edited = true;
        }
        self.receipt = Some(receipt);
        result
    }

    fn stalled<'a>(
        &mut self,
        now: Instant,
        written: u64,
        observe: &dyn Fn() -> InputObservation<'a>,
    ) -> Step {
        if let Some(Batch {
            phase: DeliveryPhase::Clearing(cleanup),
            messages,
            ..
        }) = &mut self.batch
        {
            if let Some(outcome) = cleanup.report_due(now) {
                settle_noting(
                    &self.deliveries,
                    &mut self.failed,
                    &numbers(messages),
                    outcome,
                );
            }
            return Step::wait(cleanup.report.map(|(until, _)| until));
        }
        let Some(batch) = &self.batch else {
            return Step::default();
        };
        let Some(deadline) = batch.deadline() else {
            return Step::default();
        };
        if now < deadline {
            return Step::wait(Some(deadline));
        }
        if matches!(batch.phase, DeliveryPhase::Submitting)
            && let Some(outcome) = batch.confirmed_submission(&observe(), deadline)
        {
            let batch = self.batch.take().expect("the confirmed submission's batch");
            return self.settle_delivery(&batch.messages, outcome);
        }
        let outcome = match batch.phase {
            DeliveryPhase::AwaitingPaste => {
                let batch = self.batch.take().expect("the reserved paste");
                return self.expire_reserved_paste(batch, now, DeliveryFailure::Timeout, None);
            }
            DeliveryPhase::Submitting => Outcome::Failed {
                reason: DeliveryFailure::SubmissionUnconfirmed,
                text_written: TextWritten::Full,
                enter_written: (batch.submissions > 0).then_some(true),
                seen: None,
            },
            DeliveryPhase::Draft if batch.draft.reveal == PasteReveal::Attempted => {
                Self::uncleared(false)
            }
            _ if batch.submissions > 0 => Self::uncleared(true),
            _ => Outcome::UNCONFIRMED,
        };
        let outcome = if batch.evidence == DeliveryEvidence::InteractionAfterWrite {
            let (text_written, enter_written) = self.delivery_progress(batch, written);
            Outcome::Failed {
                reason: DeliveryFailure::InteractionAfterWrite,
                text_written,
                enter_written,
                seen: None,
            }
        } else {
            outcome
        };
        if batch.needs_original_draft()
            || (matches!(batch.phase, DeliveryPhase::Draft)
                && batch.draft.reveal == PasteReveal::Attempted)
        {
            let batch = self.batch.take().expect("the unconfirmed reveal's paste");
            return self.settle_delivery(&batch.messages, batch.outcome(outcome));
        }
        let batch = self.batch.as_mut().expect("stalled delivery");
        let outcome = batch.with_after_enter(outcome);
        // Follow the late draft for cleanup without keeping the sender waiting.
        batch.phase = DeliveryPhase::Clearing(Cleanup {
            report: None,
            queued_after: None,
            replace_until: None,
        });
        settle_noting(
            &self.deliveries,
            &mut self.failed,
            &numbers(&batch.messages),
            outcome,
        );
        Step::default()
    }

    fn delivery_progress(&self, batch: &Batch, written: u64) -> (TextWritten, Option<bool>) {
        if batch.submissions > 0 {
            return (TextWritten::Full, Some(true));
        }
        let full = self
            .receipt
            .as_ref()
            .is_some_and(|receipt| receipt.complete(written));
        match batch.phase {
            DeliveryPhase::AwaitingPaste => (TextWritten::None, Some(false)),
            DeliveryPhase::Submitting => (TextWritten::Full, Some(full)),
            DeliveryPhase::Clearing(_) => (TextWritten::Full, Some(false)),
            // The receipt now tracks Tab. The paste completed before Tab was offered.
            DeliveryPhase::Draft if batch.draft.reveal == PasteReveal::Attempted => {
                (TextWritten::Full, Some(false))
            }
            DeliveryPhase::Draft if batch.draft.recovered => (TextWritten::Unknown, None),
            DeliveryPhase::Draft => {
                let text = if full {
                    TextWritten::Full
                } else if self
                    .receipt
                    .as_ref()
                    .is_some_and(|receipt| written > receipt.offset)
                {
                    TextWritten::Partial
                } else {
                    TextWritten::None
                };
                (text, Some(false))
            }
        }
    }

    fn settle_delivery(&mut self, messages: &[MessageTyping], outcome: Outcome) -> Step {
        if outcome == Outcome::Typed
            && let Some(last) = messages.last()
        {
            self.submitted = Some((*last.submission).clone());
        }
        settle_noting(
            &self.deliveries,
            &mut self.failed,
            &numbers(messages),
            outcome,
        );
        self.after_batch()
    }

    fn after_batch(&self) -> Step {
        Step::wait((!self.inbox.is_empty() || !self.calls.is_empty()).then(Instant::now))
    }

    fn advance_delivery<'a>(
        &mut self,
        now: Instant,
        offset: u64,
        modes: Modes,
        writes: BoxWrites,
        observe: &dyn Fn() -> InputObservation<'a>,
        paused: Option<Instant>,
    ) -> Step {
        let Some(rule) = self.paste_rule() else {
            let messages: Vec<_> = self.inbox.drain(..).collect();
            settle_noting(
                &self.deliveries,
                &mut self.failed,
                &numbers(&messages),
                Outcome::untyped(DeliveryFailure::Unsupported),
            );
            return Step::default();
        };
        // MSG-29, MSG-32. The probe has released the person's keys, but its space may still
        // occupy what the input reader calls an empty row.
        let writes = if self.watches_late_probe_restore() {
            BoxWrites::ObserveOnly
        } else {
            writes
        };
        let may_write = writes == BoxWrites::Allowed;
        let mut follows = None;
        if let Some(batch) = self.batch.take() {
            let ended = batch.messages.is_empty()
                || matches!(batch.phase, DeliveryPhase::Clearing(cleanup) if cleanup.report.is_none());
            let mut seen = observe();
            if !matches!(batch.phase, DeliveryPhase::AwaitingPaste) && !self.checks_paste_end(rule)
            {
                batch.draft.recognize_live_tail(&mut seen);
            }
            let step = match batch.phase {
                DeliveryPhase::AwaitingPaste => {
                    let writes = if paused.is_some() {
                        BoxWrites::ObserveOnly
                    } else {
                        writes
                    };
                    self.await_paste(batch, rule, now, offset, writes, seen)
                }
                DeliveryPhase::Draft => {
                    self.check_draft(batch, rule, now, offset, modes, writes, paused, seen)
                }
                DeliveryPhase::Submitting => {
                    self.check_submitted(batch, rule, now, may_write, seen)
                }
                DeliveryPhase::Clearing(cleanup) => {
                    self.check_cleanup(batch, cleanup, rule, seen, now, may_write)
                }
            };
            if !ended || !step.write.is_empty() {
                return step;
            }
            follows = step.wake;
        }
        if self.paste_held || self.inbox.is_empty() {
            return Step::wait(follows);
        }
        let seen = observe();
        let reading = seen.current.clone();
        let info = self.recall(reading.clone()).info;
        let (reason, shown) = self.unpasted_reason(&seen);
        self.expire_inbox(now, reason, shown);
        if self.inbox.is_empty() {
            return Step::wait(follows);
        }
        let deadline = self.inbox.iter().map(|message| message.deadline).min();
        if self.batch.is_some() || writes == BoxWrites::AwaitingEscape {
            return Step::wait(deadline.into_iter().chain(follows).min());
        }
        let may_write = may_write && paused.is_none();
        if (may_write || (writes == BoxWrites::ProbeOnly && paused.is_none()))
            && seen.can_probe
            && self.unprobed(&reading)
        {
            return self.begin_probe(&reading, now, offset);
        }
        if may_write
            && info.state == InputState::Usable
            && !(reading.cursor_inferred && self.checks_paste_end(rule))
        {
            let (index, next) = self
                .inbox
                .iter()
                .enumerate()
                .min_by_key(|(_, message)| (!message.prompt, message.number))
                .expect("at least one message");
            let number = next.number;
            // Retire the previous draft's recovery proof before any new paste bytes (MSG-10, MSG-39).
            let previous_draft = self.draft_proof.map(|(number, _)| number);
            crate::gate_for_test("before-paste-begins");
            if let Some(granted) = self.deliveries.begin_paste(&[number], previous_draft) {
                let next = self.inbox.remove(index).expect("admitted message");
                if granted.is_empty() {
                    return Step::wait((!self.inbox.is_empty()).then_some(now));
                }
                self.draft_proof = None;
                self.read_settle_overrides();
                let mut text = next.text.clone();
                if self.checks_paste_end(rule) {
                    text.truncate(without_final_breaks(&text).len());
                }
                if !next.prompt && needs_paste_space(&text) {
                    text.push(' ');
                }
                let hold_until = self.holds_keys_until(now, &text);
                // Look for the drawing after the paste. A focus report before it can move the
                // cursor without redrawing the empty box.
                let can_reveal = modes.bracketed_paste && rule.tab_to_expand.is_some();
                let draft = DraftCheck::new(text, now, hold_until, can_reveal);
                let batch = Batch {
                    messages: vec![next],
                    draft,
                    phase: DeliveryPhase::AwaitingPaste,
                    submissions: 0,
                    interrupted: false,
                    evidence: DeliveryEvidence::Pending,
                    replaced: false,
                    erase: None,
                    after_enter: None,
                };
                return self.write_delivery_paste(batch, rule, now);
            }
        }
        Step::wait(
            deadline
                .into_iter()
                .chain(paused)
                .min()
                .map(|due| due.min(now + READ_INTERVAL)),
        )
    }

    fn expire_inbox(&mut self, now: Instant, reason: DeliveryFailure, seen: Option<DeliverySeen>) {
        let mut expired = Vec::new();
        self.inbox.retain(|message| {
            if !self.deliveries.still_to_type(message.number) {
                return false;
            }
            if message.deadline <= now {
                expired.push(message.number);
                return false;
            }
            true
        });
        let outcome = Outcome::untyped(reason).with_seen(seen);
        settle_noting(&self.deliveries, &mut self.failed, &expired, outcome);
    }

    /// Why a message whose paste did not begin by its deadline was not delivered, and, for an
    /// input that was not recognized, what the input showed (MSG-54).
    fn unpasted_reason(
        &self,
        seen: &InputObservation<'_>,
    ) -> (DeliveryFailure, Option<DeliverySeen>) {
        let reading = self.recall(seen.current.clone());
        let redrawing = (DeliveryFailure::InputUnknown, Some(DeliverySeen::Redrawing));
        match (seen.native_wait, reading.info.state) {
            (Some(_), _) | (_, InputState::Interaction) => {
                (DeliveryFailure::InputInteraction, None)
            }
            (_, InputState::Draft) if seen.draft_after_menu => (DeliveryFailure::InputDraft, None),
            (_, _) if seen.waits_for_frame => redrawing,
            // MSG-19, MSG-32. Only a usable reading lacks proof while Backspace is pending.
            (_, InputState::Usable) if self.watches_late_probe_restore() => redrawing,
            (_, InputState::Usable) => (DeliveryFailure::Timeout, None),
            (_, InputState::Draft) => (DeliveryFailure::InputDraft, None),
            _ => (
                DeliveryFailure::InputUnknown,
                reading.unknown_cause.map(unknown_seen),
            ),
        }
    }

    fn await_paste(
        &mut self,
        batch: Batch,
        rule: &PasteRule,
        now: Instant,
        offset: u64,
        writes: BoxWrites,
        seen: InputObservation<'_>,
    ) -> Step {
        let may_write = writes == BoxWrites::Allowed;
        let deadline = batch.deadline().expect("reserved paste");
        if now >= deadline {
            let (reason, shown) = self.unpasted_reason(&seen);
            return self.expire_reserved_paste(batch, now, reason, shown);
        }
        // MSG-29, MSG-31. The output checked before a paste can change an empty editor to an
        // unsure one. Probe it under the existing reservation, before any paste bytes go in.
        if !self.paste_held
            && matches!(writes, BoxWrites::Allowed | BoxWrites::ProbeOnly)
            && seen.can_probe
            && self.unprobed(&seen.current)
        {
            self.batch = Some(batch);
            return self.begin_probe(&seen.current, now, offset);
        }
        if may_write
            && !self.paste_held
            && !(seen.current.cursor_inferred && self.checks_paste_end(rule))
            && self.recall(seen.current).info.state == InputState::Usable
        {
            return self.write_delivery_paste(batch, rule, now);
        }
        self.batch = Some(batch);
        Step::wait(Some(deadline.min(now + READ_INTERVAL)))
    }

    fn expire_reserved_paste(
        &mut self,
        batch: Batch,
        now: Instant,
        reason: DeliveryFailure,
        shown: Option<DeliverySeen>,
    ) -> Step {
        // The paste reservation is durable, and AwaitingPaste proves zero bytes went out.
        let outcome = Outcome::Withdrawn {
            reason,
            text_written: TextWritten::None,
            enter_written: Some(false),
            seen: shown,
        };
        if settle_noting(
            &self.deliveries,
            &mut self.failed,
            &numbers(&batch.messages),
            outcome,
        ) {
            self.after_batch()
        } else {
            self.batch = Some(batch);
            Step::wait(Some(now + READ_INTERVAL))
        }
    }

    fn write_delivery_paste(&mut self, batch: Batch, rule: &PasteRule, now: Instant) -> Step {
        let mut write = Vec::new();
        write_paste(
            &batch.draft.paste.text,
            rule.brackets_delivery(),
            self.typing,
            &mut write,
        );
        let wake = (now + READ_INTERVAL).min(batch.deadline().expect("paste to deliver"));
        self.batch = Some(batch);
        Step::delivery(write, DeliveryWrite::Paste, Some(wake))
    }

    pub(super) fn delivery_deadline(&self, kind: DeliveryWrite) -> Instant {
        if let DeliveryWrite::Erase { until, .. } = kind {
            return until;
        }
        let batch = self
            .batch
            .as_ref()
            .expect("the batch owns its delivery write");
        let deadline = batch
            .deadline()
            .expect("the write is for a pending delivery");
        match batch.phase {
            DeliveryPhase::Clearing(cleanup) => cleanup
                .replace_until
                .map_or(deadline, |until| deadline.min(until)),
            _ => deadline,
        }
    }

    /// Records an automatic write that the system accepted.
    pub(super) fn delivery_issued(&mut self, kind: DeliveryWrite, offset: u64, length: usize) {
        let batch = self
            .batch
            .as_mut()
            .expect("the batch owns its delivery write");
        match kind {
            DeliveryWrite::Paste => {
                if let Some(message) = batch.messages.first() {
                    facade_base::perf_mark!(
                        "c1.typist.paste",
                        facade_base::perf::MessageKey(message.number)
                    );
                }
                batch.erase = None;
                batch.draft.stable = None;
                batch.draft.shown = None;
                batch.draft.first_enter_at_text_end = false;
                batch.draft.observed = false;
                batch.phase = DeliveryPhase::Draft;
            }
            DeliveryWrite::Reveal => batch.draft.reveal = PasteReveal::Attempted,
            DeliveryWrite::Submit => batch.phase = DeliveryPhase::Submitting,
            DeliveryWrite::Erase { earlier, .. } => {
                batch
                    .erase
                    .as_mut()
                    .expect("the erase owns its tail")
                    .issued_from = Some(offset);
                let DeliveryPhase::Clearing(cleanup) = &mut batch.phase else {
                    unreachable!("the batch owns the cleanup");
                };
                cleanup.queued_after = Some(earlier);
            }
        }
        self.record_write(offset, length).submits = matches!(kind, DeliveryWrite::Submit);
    }

    /// Keeps only the unwritten portion of an independent erase after a completed write.
    pub(super) fn note_erasure_write(&mut self, written: u64) {
        let Some(batch) = &mut self.batch else { return };
        let Some(erase) = &mut batch.erase else {
            return;
        };
        let Some(offset) = erase.issued_from.filter(|&offset| written > offset) else {
            return;
        };
        let count = (written - offset) as usize;
        erase.remaining = erase.remaining.saturating_sub(count);
        erase.issued_from = None;
        if let Some(receipt) = &mut self.receipt {
            receipt.boundaries[0] = written;
        }
    }

    pub(super) fn watches_paste_paint(&self) -> bool {
        self.pasting()
            && self
                .paste_rule()
                .is_some_and(|rule| self.checks_paste_end(rule))
    }

    fn checks_paste_end(&self, rule: &PasteRule) -> bool {
        self.console.is_some() || rule.checks_paste_end_on(self.windows)
    }

    /// One step of a paste whose submission key has not gone. Only an allowed write can send
    /// it over the paste's own draft. At the deadline none goes any more.
    #[allow(clippy::too_many_arguments)]
    fn check_draft(
        &mut self,
        mut batch: Batch,
        rule: &PasteRule,
        now: Instant,
        queued: u64,
        modes: Modes,
        writes: BoxWrites,
        paused: Option<Instant>,
        seen: InputObservation<'_>,
    ) -> Step {
        let may_write = writes == BoxWrites::Allowed;
        let reading = &seen.current;
        let awaiting_after_interaction = seen.awaiting_after_interaction;
        if let Some(until) = batch.note_progress(reading, now) {
            let numbers: Vec<u64> = batch.messages.iter().map(|m| m.number).collect();
            self.deliveries.move_deadline(&numbers, until);
        }
        let deadline = batch.deadline().expect("started paste");
        let guarded = batch.needs_original_draft();
        let unmeasured_proven = guarded && seen.untouched_paste;
        let may_submit =
            batch.permits_submission(rule, reading, seen.original_frame, seen.untouched_paste);
        let draft = &mut batch.draft;
        let restored = may_submit && draft.restoring_literal;
        if draft.person_submitted(&seen, deadline) {
            return self.settle_delivery(&batch.messages, batch.outcome(Outcome::Typed));
        }
        if awaiting_after_interaction && now < deadline {
            self.batch = Some(batch);
            return Step::wait(Some(deadline));
        }
        let collapsed = rule.shows_tab_to_expand(reading);
        let revealed = draft.reveal == PasteReveal::Attempted;
        let may_reveal = modes.reveal_ready && !self.paste_held;
        if now < deadline
            && !draft.edited
            && matches!(draft.reveal, PasteReveal::Available | PasteReveal::Offered)
            && may_reveal
            && may_write
            && paused.is_none()
            && seen.after_write
            && collapsed
        {
            // The completed paste has drawn its collapsed marker. Recheck the frame at Tab's
            // handoff, then require the whole draft in a drawing after that write.
            draft.reveal = PasteReveal::Offered;
            draft.stable = None;
            let mut write = Vec::new();
            Key::Tab.write(false, &mut write);
            self.batch = Some(batch);
            return Step::delivery(
                write,
                DeliveryWrite::Reveal,
                Some((now + READ_INTERVAL).min(deadline)),
            );
        }
        let owns_box = !draft.recovered;
        let owned = may_submit
            && !collapsed
            && (restored
                || draft.owns_draft(rule, reading, unmeasured_proven, self.console.is_some()));
        let own = owned
            && if revealed {
                may_reveal
                    && seen.after_write
                    && reading.draft.as_deref().is_some_and(|shown| {
                        facade_rules::is_full_draft(
                            shown,
                            &draft.paste.text,
                            reading.draft_hidden(),
                        )
                    })
            } else if owns_box {
                restored
                    || !self.checks_paste_end(rule)
                    || draft.sees_paste_end(rule, reading, unmeasured_proven)
            } else {
                self.draft_proof.is_some_and(|(number, proof)| {
                    number == batch.messages[0].number
                        && draft.paste.proves_recovered(reading, proof.digest)
                })
            };
        if own && may_write && owns_box {
            self.observe_live_draft(batch.messages[0].number, reading, &draft.paste.text);
        }
        if now >= deadline {
            if guarded
                || draft.edited
                || collapsed
                || matches!(draft.reveal, PasteReveal::Offered | PasteReveal::Attempted)
                || (draft.recovered && self.draft_proof.is_none())
            {
                let outcome = draft.unsubmitted(batch.submissions > 0);
                return self.settle_delivery(&batch.messages, batch.outcome(outcome));
            }
            let showed = draft.shown.is_some() && matches!(draft.stable, Some((_, Some(_))));
            let until = if may_write && (own || (showed && reading.is_unread())) {
                deadline + RESPONSE_GRACE
            } else {
                now
            };
            let mut cleanup = Cleanup::new(until);
            let outcome = draft.unsubmitted(batch.submissions > 0);
            cleanup.report = Some((until, batch.outcome(outcome)));
            return self.check_cleanup(batch, cleanup, rule, seen, now, may_write);
        }
        // MSG-34: a Windows console delta can reuse literal glyphs or placeholder cells whose
        // paint was lost at a sync timeout. The completed paste must still be the last input sent
        // to the terminal.
        let submit = own
            || (owned
                && owns_box
                && !revealed
                && self.console.is_some()
                && self
                    .receipt
                    .as_ref()
                    .is_some_and(|paste| paste.arrived.is_some() && paste.end() == queued)
                && (reading.shows_literal_paste(rule, &draft.paste.text)
                    || reading.shows_counted_placeholder(rule, &draft.paste.text)));
        let observed = draft.observed;
        draft.observed |= own || (draft.edited && reading.draft.is_some());
        if !observed && draft.observed {
            facade_base::perf_mark!(
                "c1.typist.draft",
                facade_base::perf::MessageKey(batch.messages[0].number)
            );
        }
        // What is left of the paste: its draft, or, once it showed, an empty input.
        let left = if submit {
            Some(reading.draft.clone())
        } else if draft.observed && self.recall(reading.clone()).info.state == InputState::Usable {
            Some(None)
        } else {
            None
        };
        let Some(left) = left else {
            // In the middle of a frame the draft it showed counts on.
            if !reading.is_unread() && !draft.redraws_marker_prefix(rule, reading) {
                draft.stable = None;
            }
            self.batch = Some(batch);
            return Step::wait(Some((now + READ_INTERVAL).min(deadline)));
        };
        let same = match &draft.stable {
            Some((_, before)) if owns_box => before == &left,
            Some((_, before)) => before.is_some() == left.is_some() && draft.is_same(reading),
            None => false,
        };
        if !same {
            draft.stable = Some((now, left));
            facade_base::perf_mark!(
                "c1.typist.wait",
                facade_base::perf::MessageKey(batch.messages[0].number),
                self.settle_time(rule, &draft.paste.text).as_millis()
            );
        }
        if own && (!same || draft.shown.is_none()) {
            draft.shown.clone_from(&reading.draft);
        }
        let since = draft.stable.as_ref().map_or(now, |(since, _)| *since);
        let settled = since + self.settle_time(rule, &draft.paste.text);
        let settled = settled.max(paused.unwrap_or(now));
        // Pending person input can still prove submission (MSG-35, MSG-39). Once its Enter
        // has been considered, settling the disappeared draft does not write another key.
        if now >= settled && !submit && matches!(writes, BoxWrites::Allowed | BoxWrites::SettleOnly)
        {
            let outcome = draft.unsubmitted(batch.submissions > 0);
            return self.settle_delivery(&batch.messages, batch.outcome(outcome));
        }
        if now >= settled && submit && may_write {
            #[cfg(debug_assertions)]
            if crate::store::failing_for_test("hold-message-enter") {
                self.batch = Some(batch);
                return Step::wait(Some((now + READ_INTERVAL).min(deadline)));
            }
            crate::pause_for_test("before-message-enter");
            if batch.submissions == 0 {
                draft.first_enter_at_text_end = reading.trailing_blank_rows == Some(0)
                    && !draft
                        .paste
                        .text
                        .trim_end_matches([' ', '\t'])
                        .ends_with(['\r', '\n']);
            }
            return self.send_submission(batch);
        }
        self.batch = Some(batch);
        // Where someone else's keys go first, the next output or their end looks again.
        let look = if settled > now {
            settled
        } else {
            now + READ_INTERVAL
        };
        Step::wait(Some(look.min(deadline)))
    }

    fn observe_live_draft(&mut self, number: u64, reading: &BoxReading, paste: &str) {
        if self.draft_proof.is_none()
            && let Some(digest) = draft_digest(reading, paste)
            && self.deliveries.observe_paste(number, &digest)
        {
            self.draft_proof = Some((number, DraftProof::observed(digest)));
        }
    }

    fn send_submission(&mut self, batch: Batch) -> Step {
        let mut write = Vec::new();
        Key::Enter.write(false, &mut write);
        self.batch = Some(batch);
        crate::gate_for_test("message-enter");
        Step::delivery(write, DeliveryWrite::Submit, None)
    }

    /// One step after the submission key reached the terminal. A fresh empty frame confirms that
    /// the CLI took the paste, unless external input could have cleared it.
    fn check_submitted(
        &mut self,
        mut batch: Batch,
        rule: &PasteRule,
        now: Instant,
        may_write: bool,
        seen: InputObservation<'_>,
    ) -> Step {
        let deadline = batch.deadline().expect("unconfirmed submission");
        let reading = &seen.current;
        let guarded = batch.needs_original_draft();
        let unmeasured_proven = guarded && seen.untouched_paste;
        let may_submit =
            batch.permits_submission(rule, reading, seen.original_frame, seen.untouched_paste);
        let restored = may_submit && batch.draft.restoring_literal;
        if let Some(outcome) = batch.confirmed_submission(&seen, deadline) {
            if let Some(message) = batch.messages.first() {
                facade_base::perf_mark!(
                    "c1.typist.cleared",
                    facade_base::perf::MessageKey(message.number),
                    batch.submissions
                );
            }
            return self.settle_delivery(&batch.messages, outcome);
        }
        if seen.after_write
            && batch.submissions > 0
            && let Some(shown) = batch.seen_after_enter(rule, reading)
        {
            batch.after_enter = Some(shown);
        }
        if now < deadline
            && seen.after_write
            && (batch.interrupted || batch.evidence == DeliveryEvidence::InteractionAfterWrite)
            && self.recall(reading.clone()).info.state == InputState::Usable
        {
            return self.settle_delivery(&batch.messages, batch.outcome(Self::uncleared(true)));
        }
        if now >= deadline {
            facade_base::perf_count!("typist.submit_failed", 1);
            if guarded || batch.draft.reveal == PasteReveal::Attempted {
                return self.settle_delivery(&batch.messages, batch.outcome(Self::uncleared(true)));
            }
            let until = if reading.is_unread() {
                deadline + RESPONSE_GRACE
            } else {
                now
            };
            let mut cleanup = Cleanup::new(until);
            cleanup.report = Some((until, batch.outcome(Self::uncleared(batch.submissions > 0))));
            return self.check_cleanup(batch, cleanup, rule, seen, now, may_write);
        }
        let retry = if (!batch.draft.edited || restored) && batch.submissions < MAX_SUBMISSIONS {
            self.receipt
                .as_ref()
                .and_then(|receipt| receipt.arrived.zip(rule.retry_submit_time()))
                .map(|(sent, time)| sent + time)
        } else {
            None
        };
        // A CLI whose rule says it can swallow the key without drawing anything still shows the
        // draft from before the key; the retry waits longer than the CLI takes to clear (MSG-36).
        let undrawn = seen.undrawn_since_write && rule.trusts_undrawn_input();
        if may_write
            && may_submit
            && (seen.after_write || !guarded && undrawn)
            && batch.submissions < MAX_SUBMISSIONS
            && !rule.shows_tab_to_expand(reading)
            && (batch.draft.reveal != PasteReveal::Attempted || batch.draft.is_original_in(reading))
            && (restored
                || batch
                    .draft
                    .owns_draft(rule, reading, unmeasured_proven, false))
            && (!batch.draft.recovered
                || self.draft_proof.is_some_and(|(number, proof)| {
                    number == batch.messages[0].number
                        && batch.draft.paste.proves_recovered(reading, proof.digest)
                }))
        {
            if batch.draft.is_same(reading) {
                if retry.is_some_and(|retry| now >= retry)
                    && (restored
                        || !self.checks_paste_end(rule)
                        || batch.draft.sees_paste_end(rule, reading, unmeasured_proven)
                        || (batch.submissions == 1
                            && batch.draft.added_final_line_breaks(
                                rule,
                                reading,
                                batch.submissions,
                            ) == Some(1)))
                {
                    facade_base::perf_count!("typist.retry_submit", 1);
                    return self.send_submission(batch);
                }
            } else if !guarded
                && !batch.replaced
                && seen.after_write
                && batch.draft.keeps_its_start(reading)
            {
                let until = now + RESPONSE_GRACE;
                let text = &batch.draft.paste.text;
                if until + console_time(self.console, text) + self.settle_time(rule, text)
                    < deadline
                    && let Some(count) =
                        batch
                            .draft
                            .erase_count(rule, reading, self.checks_paste_end(rule))
                {
                    batch.replaced = true;
                    let mut cleanup = Cleanup::new(until);
                    cleanup.replace_until = Some(until);
                    return self.offer_cleanup(batch, cleanup, count, 0, now, reading);
                }
            }
        }
        self.batch = Some(batch);
        Step::wait(Some(
            retry
                .filter(|retry| *retry > now)
                .map_or(deadline, |retry| retry.min(deadline)),
        ))
    }

    fn offer_cleanup(
        &mut self,
        mut batch: Batch,
        mut cleanup: Cleanup,
        count: usize,
        earlier: u32,
        now: Instant,
        reading: &BoxReading,
    ) -> Step {
        if reading.cursor_inferred {
            // The box can show our paste without proving where a Backspace will act.
            return self.wait_for_cleanup(batch, cleanup, InputState::Draft, now);
        }
        if let Some((number, proof)) = self.draft_proof
            && proof.cleanup.is_none()
            && !self.keep_cleanup(number, proof, CleanupProgress::default())
        {
            return self.wait_for_cleanup(batch, cleanup, InputState::Draft, now);
        }
        if let Some((until, _)) = cleanup.report {
            cleanup.report = Some((until, batch.outcome(Self::uncleared(batch.submissions > 0))));
        }
        if let Some(outcome) = cleanup.report_due(now) {
            settle_noting(
                &self.deliveries,
                &mut self.failed,
                &numbers(&batch.messages),
                outcome,
            );
        }
        let until = cleanup
            .replace_until
            .or_else(|| cleanup.report.map(|(until, _)| until))
            .unwrap_or(now + RESPONSE_GRACE);
        batch.phase = DeliveryPhase::Clearing(cleanup);
        if count == 0 {
            return self.wait_for_cleanup(batch, cleanup, InputState::Draft, now);
        }
        batch.erase = Some(EraseTail {
            remaining: count,
            issued_from: None,
            original_draft: reading.draft.clone().unwrap_or_default(),
        });
        self.batch = Some(batch);
        crate::gate_for_test("before-paste-cleanup");
        Step::delivery(
            vec![0x7f; count],
            DeliveryWrite::Erase { until, earlier },
            Some(until),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn check_cleanup(
        &mut self,
        mut batch: Batch,
        mut cleanup: Cleanup,
        rule: &PasteRule,
        seen: InputObservation<'_>,
        now: Instant,
        may_write: bool,
    ) -> Step {
        if batch.needs_original_draft() {
            let outcome = batch.outcome(Self::uncleared(batch.submissions > 0));
            return self.settle_delivery(&batch.messages, outcome);
        }
        let reading = &seen.current;
        let state = self.recall(reading.clone()).info.state;
        let number = batch.messages.first().map(|message| message.number);
        let proof = self
            .draft_proof
            .filter(|(owner, _)| Some(*owner) == number)
            .map(|(_, proof)| proof);
        let expired = batch.deadline().is_some_and(|deadline| now >= deadline);
        let draft = &mut batch.draft;
        // After Enter, recovered ownership needs a new frame to authorize cleanup. Where the rule
        // says the CLI can swallow the key without drawing, a live paste it never redrew still
        // shows the same draft, until this cleanup's first erase is handed over (MSG-37).
        let fresh = !seen.waits_for_frame
            && (seen.after_write
                || (cleanup.queued_after.is_none() && batch.submissions == 0)
                || (seen.undrawn_since_write
                    && rule.trusts_undrawn_input()
                    && !draft.recovered
                    && cleanup.queued_after.is_none()
                    && draft.is_same(reading))
                || (batch
                    .erase
                    .as_ref()
                    .is_none_or(|erase| erase.remaining == 0)
                    && proof.is_some_and(|proof| proof.cleanup.is_some() && !reading.is_unread())));
        if cleanup.replace_until.is_some_and(|until| now >= until) || draft.edited {
            cleanup.replace_until = None;
        }

        // MSG-37. A failed delivery whose Enter reached the terminal lets go of an input that a
        // complete reading shows empty, even when the CLI drew nothing after the last write: it
        // writes nothing on this reading, and its receipt stays unconfirmed.
        if !fresh
            && !seen.waits_for_frame
            && !reading.is_unread()
            && state == InputState::Usable
            && batch.submissions > 0
            && expired
            && cleanup.queued_after.is_none()
            && cleanup.replace_until.is_none()
            // A replacement paste still unseen can follow the empty reading.
            && (!batch.replaced || draft.observed)
        {
            let outcome = batch.outcome(Self::uncleared(true));
            if self.complete_cleanup(&numbers(&batch.messages), outcome) {
                return self.after_batch();
            }
            return self.wait_for_cleanup(batch, cleanup, state, now);
        }
        // The first empty reading can predate a still-unseen paste.
        if fresh
            && state == InputState::Usable
            && (draft.observed || draft.recovered || cleanup.queued_after.is_some())
        {
            if cleanup.replace_until.is_some() {
                if may_write && seen.empty_after_write.is_some() && self.forget_paste_draft() {
                    draft.stable = None;
                    draft.shown = None;
                    draft.observed = false;
                    batch.phase = DeliveryPhase::Draft;
                    return self.write_delivery_paste(batch, rule, now);
                }
                return self.wait_for_cleanup(batch, cleanup, state, now);
            }
            let outcome = if batch.submissions > 0 {
                Self::uncleared(true)
            } else if !draft.recovered && cleanup.queued_after.is_none() {
                draft.unsubmitted(false)
            } else {
                self.empty_cleanup_outcome(cleanup.queued_after.is_some(), draft.recovered)
            };
            if self.complete_cleanup(&numbers(&batch.messages), batch.outcome(outcome)) {
                return self.after_batch();
            }
            return self.wait_for_cleanup(batch, cleanup, state, now);
        }
        if !draft.edited
            && !rule.shows_tab_to_expand(reading)
            && let Some(number) = number
        {
            let own = fresh && draft.owns_draft(rule, reading, false, false);
            if may_write && own && !draft.recovered && cleanup.queued_after.is_none() {
                self.observe_live_draft(number, reading, &draft.paste.text);
            }
            let proof = self
                .draft_proof
                .filter(|(owner, _)| *owner == number)
                .map(|(_, proof)| proof);
            let progress = proof.and_then(|proof| proof.cleanup).unwrap_or_default();
            let proved = own
                && (!draft.recovered
                    || proof
                        .is_some_and(|proof| draft.paste.proves_recovered(reading, proof.digest)));
            if may_write
                && fresh
                && let Some(erase) = &batch.erase
                && cleanup.queued_after.is_some()
                && erase.issued_from.is_none()
                && erase.remaining != 0
                && erase.matches(reading)
            {
                let remaining = erase.remaining;
                let earlier = progress.written;
                return self.offer_cleanup(batch, cleanup, remaining, earlier, now, reading);
            }
            if may_write
                && fresh
                && batch
                    .erase
                    .as_ref()
                    .is_none_or(|erase| cleanup.queued_after.is_none() || erase.remaining == 0)
                && cleanup
                    .queued_after
                    .is_none_or(|earlier| rule.rechecks_cleanup() && progress.written > earlier)
            {
                let count = if progress == CleanupProgress::default() && proved {
                    let added_breaks = draft
                        .added_final_line_breaks(rule, reading, batch.submissions)
                        .unwrap_or_default();
                    draft
                        .erase_count(rule, reading, self.checks_paste_end(rule))
                        .map(|count| count + added_breaks)
                } else {
                    proof.and_then(|proof| {
                        draft.paste.remaining_after_cleanup(
                            rule,
                            reading,
                            proof,
                            progress,
                            draft.recovered,
                        )
                    })
                };
                if let Some(count) = count {
                    return self.offer_cleanup(
                        batch,
                        cleanup,
                        count,
                        progress.written,
                        now,
                        reading,
                    );
                }
            }
            if fresh
                && !proved
                && let Some((shown, _)) = reading.logical_draft(&draft.paste.text)
                && !facade_rules::could_be_paste_prefix(&draft.paste.text, &shown)
                && self.forget_paste_draft()
            {
                let outcome = if cleanup.queued_after.is_some()
                    || proof.is_some_and(|proof| proof.cleanup.is_some())
                {
                    Self::uncleared(batch.submissions > 0)
                } else {
                    draft.unsubmitted(batch.submissions > 0)
                };
                return self.settle_delivery(&batch.messages, batch.outcome(outcome));
            }
            if let Some(proof) = proof
                && proof.cleanup.is_none()
                && (draft.recovered
                    || own
                    || reading.is_unread()
                    || state == InputState::Interaction)
            {
                let _ = self.keep_cleanup(number, proof, CleanupProgress::default());
            }
        }
        if draft.edited {
            let outcome = draft.unsubmitted(batch.submissions > 0);
            return self.settle_delivery(&batch.messages, batch.outcome(outcome));
        }
        draft.observed |= fresh && state == InputState::Draft && reading.draft.is_some();
        self.wait_for_cleanup(batch, cleanup, state, now)
    }

    fn empty_cleanup_outcome(&self, queued_here: bool, recovered: bool) -> Outcome {
        let confirmed = self
            .draft_proof
            .and_then(|(_, proof)| proof.cleanup)
            .is_some_and(|progress| progress.written != 0);
        if queued_here || confirmed {
            Outcome::Withdrawn {
                reason: DeliveryFailure::Timeout,
                text_written: TextWritten::Full,
                enter_written: (!recovered).then_some(false),
                seen: None,
            }
        } else {
            Outcome::UNCONFIRMED
        }
    }

    fn wait_for_cleanup(
        &mut self,
        mut batch: Batch,
        mut cleanup: Cleanup,
        state: InputState,
        now: Instant,
    ) -> Step {
        if let Some(outcome) = cleanup.report_due(now) {
            settle_noting(
                &self.deliveries,
                &mut self.failed,
                &numbers(&batch.messages),
                outcome,
            );
        }
        self.expire_inbox(
            now,
            match state {
                InputState::Usable => DeliveryFailure::Timeout,
                InputState::Draft => DeliveryFailure::InputDraft,
                InputState::Interaction => DeliveryFailure::InputInteraction,
                _ => DeliveryFailure::InputUnknown,
            },
            None,
        );
        let ready_for_call = cleanup.report.is_none() && !self.calls.is_empty();
        let wake = cleanup
            .report
            .map(|(until, _)| until)
            .into_iter()
            .chain(self.inbox.iter().map(|message| message.deadline))
            .chain(ready_for_call.then_some(now))
            .min();
        batch.phase = DeliveryPhase::Clearing(cleanup);
        self.batch = Some(batch);
        Step::wait(wake)
    }

    fn uncleared(enter_written: bool) -> Outcome {
        Outcome::Failed {
            reason: DeliveryFailure::SubmissionUnconfirmed,
            text_written: TextWritten::Full,
            enter_written: Some(enter_written),
            seen: None,
        }
    }
}

/// The definite residual of a literal paste under its editor's deletion rule.
/// A placeholder or an outstanding write cannot establish the exact number of keys left.
fn remaining_cleanup(
    rule: &PasteRule,
    paste: &str,
    reading: &BoxReading,
    proof: DraftProof,
    progress: CleanupProgress,
) -> Option<usize> {
    if progress.writing
        || reading.info.state != InputState::Draft
        || !digest_matches(paste, paste.len(), proof.digest)
    {
        return None;
    }
    rule.remaining_cleanup(paste, progress.written as usize, |remaining| {
        draft_digest(reading, remaining) == Some(logical_digest(remaining, remaining.len()))
    })
}

/// The whole visible draft, including a paste placeholder's number, and its logical caret.
fn draft_digest(reading: &BoxReading, paste: &str) -> Option<DraftDigest> {
    let (text, caret) = reading.logical_draft(paste)?;
    Some(logical_digest(&text, caret))
}

fn is_saved_draft(reading: &BoxReading, paste: &str, expected: DraftDigest) -> bool {
    let Some((text, caret)) = reading.logical_draft(paste) else {
        return false;
    };
    let shown = logical_digest(&text, caret);
    shown == expected
        || legacy_logical_digest(&text, caret) == expected
        || (legacy_logical_digest(paste, paste.len()) == expected
            && shown == logical_digest(paste, paste.len()))
}

fn digest_matches(text: &str, caret: usize, expected: DraftDigest) -> bool {
    logical_digest(text, caret) == expected || legacy_logical_digest(text, caret) == expected
}

fn logical_digest(text: &str, caret: usize) -> DraftDigest {
    let text = text.trim_end_matches([' ', '\t']);
    let caret = caret.min(text.len());
    let canonical = facade_rules::canonical_text(text);
    if canonical != text {
        let prefix = facade_rules::canonical_text(&text[..caret]);
        // A caret within text that composes across cells has no equivalent canonical position.
        if canonical.starts_with(prefix.as_ref()) {
            return legacy_logical_digest(&canonical, prefix.len());
        }
    }
    legacy_logical_digest(text, caret)
}

/// The original v7 digest over raw text bytes. A draft already in NFC has the same digest.
fn legacy_logical_digest(text: &str, caret: usize) -> DraftDigest {
    let text = text.trim_end_matches([' ', '\t']);
    let caret = caret.min(text.len());
    let mut hash = Sha256::new();
    hash.update(b"facade paste draft logical\0");
    hash.update((caret as u64).to_le_bytes());
    hash.update(text);
    hash.finalize().into()
}

fn numbers(messages: &[MessageTyping]) -> Vec<u64> {
    messages.iter().map(|message| message.number).collect()
}

/// A terminal-only space keeps a pasted message from leaving a completion active.
fn needs_paste_space(text: &str) -> bool {
    !text.ends_with(char::is_whitespace)
}

/// `text` as typed where Enter waits for the end of the paste on Windows: without the whitespace
/// that ends it where that whitespace holds a line break (MSG-33). A line break typed last leaves
/// the caret on an empty row under the text, which the console host draws by moving the cursor,
/// so the end of the paste never shows and no Enter would go.
fn without_final_breaks(text: &str) -> &str {
    let body = text.trim_end();
    if text[body.len()..].contains(['\n', '\r']) {
        body
    } else {
        text
    }
}

fn joined(messages: &[MessageTyping]) -> String {
    let mut text = String::new();
    for (index, message) in messages.iter().enumerate() {
        if index > 0 {
            text.push_str(crate::PASTE_SEPARATOR);
        }
        text.push_str(&message.text);
    }
    text
}

/// How much longer a CLI that reads console input records takes to read `text` a key at a time:
/// its wait for each UTF-16 code unit.
fn console_time(console: Option<ConsoleTyping>, text: &str) -> Duration {
    console.map_or(Duration::ZERO, |console| {
        console.per_char * text.encode_utf16().count() as u32
    })
}

/// Whether characters above U+FFFF go as key-down records.
fn records_above_bmp(console: Option<ConsoleTyping>) -> bool {
    console.is_some_and(|console| console.records_above_bmp)
}

/// Whether the whole paste goes as key-down records (MSG-33).
fn key_records(console: Option<ConsoleTyping>) -> bool {
    console.is_some_and(|console| console.key_records)
}

/// The characters of a paste of `text` without a console line break key: between the brackets
/// each line break as one return, and without them the text as it is.
fn paste_characters(text: &str, bracketed: bool) -> String {
    if !bracketed {
        return text.to_owned();
    }
    let mut characters = String::from("\x1b[200~");
    for (index, line) in text.replace("\r\n", "\n").split(['\n', '\r']).enumerate() {
        if index > 0 {
            characters.push('\r');
        }
        characters.push_str(line);
    }
    characters.push_str("\x1b[201~");
    characters
}

#[derive(Debug)]
enum Stroke {
    Paste(String),
    Key(Key),
}

impl Stroke {
    /// Its bytes, as the `console` takes them where the CLI reads console input records.
    fn write(&self, modes: Modes, console: Option<ConsoleTyping>, bytes: &mut Vec<u8>) {
        match self {
            Self::Key(Key::Character(c)) => {
                write_text(
                    c.encode_utf8(&mut [0; 4]),
                    records_above_bmp(console),
                    bytes,
                );
            }
            Self::Key(key) => key.write(modes.application_cursor_keys, bytes),
            Self::Paste(text) => write_paste(text, modes.bracketed_paste, console, bytes),
        }
    }

    /// The most bytes [`Stroke::write`] writes in either terminal mode for the `console`.
    fn most_bytes(&self, console: Option<ConsoleTyping>) -> usize {
        match self {
            Self::Paste(text) => paste_size(text, console),
            Self::Key(Key::Character(c)) => {
                text_size(c.encode_utf8(&mut [0; 4]), records_above_bmp(console))
            }
            Self::Key(key) => key.most_bytes(),
        }
    }

    fn delay(&self, rule: Option<&PasteRule>, console: Option<ConsoleTyping>) -> Duration {
        match self {
            Self::Key(Key::Escape) => ESCAPE_DELAY,
            Self::Key(_) => Duration::ZERO,
            Self::Paste(text) => {
                PASTE_DELAY
                    + rule.map_or(Duration::ZERO, |r| facade_rules::settle_time(r, text))
                    + console_time(console, text)
            }
        }
    }
}

/// A paste of `text`, between the paste brackets when `bracketed`. Its line breaks go
/// as the `console`'s line break key where it has one. Otherwise they go as returns between the
/// brackets, and as they are without brackets. The console's burst end key follows the text.
/// Where the `console` types key records, every character of the paste, brackets and line breaks
/// too, goes as a key-down record (MSG-33).
fn write_paste(text: &str, bracketed: bool, console: Option<ConsoleTyping>, bytes: &mut Vec<u8>) {
    write_paste_text(text, bracketed, console, bytes);
    if let Some(key) = console.and_then(|console| console.burst_end_key) {
        key.write_press(bytes);
    }
}

fn write_paste_text(
    text: &str,
    bracketed: bool,
    console: Option<ConsoleTyping>,
    bytes: &mut Vec<u8>,
) {
    if key_records(console) {
        bytes.extend(key_down_records(&paste_characters(text, bracketed)));
        return;
    }
    let records = records_above_bmp(console);
    let line_break = console.and_then(|console| console.line_break);
    if !bracketed && line_break.is_none() {
        write_text(text, records, bytes);
        return;
    }
    if bracketed {
        bytes.extend(PASTE_START);
    }
    for (index, line) in text.replace("\r\n", "\n").split(['\n', '\r']).enumerate() {
        if index > 0 {
            match line_break {
                Some(key) => key.write_press(bytes),
                None => bytes.push(b'\r'),
            }
        }
        write_text(line, records, bytes);
    }
    if bracketed {
        bytes.extend(PASTE_END);
    }
}

/// The most bytes [`write_paste`] writes for `text`, with the paste brackets or without, as the
/// `console` takes it.
fn paste_size(text: &str, console: Option<ConsoleTyping>) -> usize {
    if key_records(console) {
        return key_down_records_len(&paste_characters(text, true)).max(key_down_records_len(text));
    }
    let brackets = PASTE_START.len() + PASTE_END.len();
    let burst_end = console
        .and_then(|console| console.burst_end_key)
        .map_or(0, |key| key.press_len());
    let size = brackets + burst_end + text_size(text, records_above_bmp(console));
    let Some(key) = console.and_then(|console| console.line_break) else {
        // A line break goes as it is, or as one return between the brackets.
        return size;
    };
    // Each line break, a return, a line feed or the two together, goes as a press of the key.
    let ends = text
        .bytes()
        .filter(|byte| matches!(byte, b'\r' | b'\n'))
        .count();
    let breaks = ends - text.matches("\r\n").count();
    size - ends + breaks * key.press_len()
}

/// How many bytes [`write_text`] writes for `text`.
fn text_size(text: &str, records: bool) -> usize {
    if !records {
        return text.len();
    }
    text.chars()
        .map(|c| match c.len_utf8() {
            4 => key_down_records_len(c.encode_utf8(&mut [0; 4])),
            len => len,
        })
        .sum()
}

/// `text` as typed: with `records`, each character above U+FFFF as key-down records, which a
/// Windows console takes whole, and the rest as it is.
fn write_text(text: &str, records: bool, bytes: &mut Vec<u8>) {
    if !records {
        bytes.extend(text.as_bytes());
        return;
    }
    for c in text.chars() {
        let mut utf8 = [0; 4];
        let c = c.encode_utf8(&mut utf8);
        if c.len() == 4 {
            bytes.extend(key_down_records(c));
        } else {
            bytes.extend(c.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use facade_base::key_input::NAMED_KEYS;
    use facade_base::model::message::{DeliveredVia, DeliveryStatus, MessagesWatchArgs};
    use facade_base::model::terminal::HiddenRows;
    use facade_rules::{InputLine, LineCell};

    use super::*;
    use crate::messages::Messages;
    use std::sync::Arc;

    fn test_messages() -> Arc<Messages> {
        crate::messages::tests::messages().0
    }

    const ANY: Modes = Modes {
        bracketed_paste: true,
        application_cursor_keys: false,
        reveal_ready: true,
    };
    const ALIASES: [&str; 6] = [
        "Return",
        "Escape",
        "ArrowUp",
        "ArrowDown",
        "ArrowLeft",
        "ArrowRight",
    ];

    fn names(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    /// The agent's input as the actor keeps it: bytes queued, how many reached the terminal, and
    /// how the screen reads it.
    struct Terminal {
        queued: Vec<u8>,
        written: usize,
        reading: BoxReading,
        after_write: bool,
        /// The frame follows the last actual terminal input byte.
        original_frame: bool,
        /// The CLI drew no input since the last submission key.
        undrawn: bool,
        observed_at: Option<Instant>,
    }

    impl Default for Terminal {
        fn default() -> Self {
            Terminal {
                queued: Vec::new(),
                written: 0,
                reading: input(InputState::Unknown, None),
                after_write: true,
                original_frame: false,
                undrawn: false,
                observed_at: None,
            }
        }
    }

    #[test]
    fn omp_graphical_chip_keeps_normal_live_ownership_and_cannot_prove_recovery() {
        // MSG-29, MSG-39. A live paste in the empty composer can use the readable draft. A
        // recovery still has to identify the original text or a marker with an exact size.
        let rule = facade_rules::find("omp").unwrap().unwrap();
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        screen.feed(include_bytes!(
            "../../../../rules/tests/input/omp-19.2.1-one-preview.vt"
        ));
        let reading = facade_rules::read_box(&rule.input, &screen.view());
        assert!(reading.has_paste_preview());
        let text = (0..11)
            .map(|row| format!("FW{row:04}qqqqqqqq"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut draft = DraftCheck::new(text, Instant::now(), Instant::now(), false);
        assert!(draft.owns_draft(&rule.paste, &reading, false, false));
        draft.recovered = true;
        assert!(!draft.owns_draft(&rule.paste, &reading, false, false));
        draft.recovered = false;
        draft.edited = true;
        assert!(!draft.owns_draft(&rule.paste, &reading, false, false));
    }

    /// An input reading: its state and a draft's text.
    fn input(state: InputState, draft: Option<&str>) -> BoxReading {
        let mut reading = BoxReading::new(
            InputInfo {
                state,
                evidence: String::new(),
                mechanism: None,
                hidden: None,
            },
            draft.map(str::to_string),
        );
        reading.draft_cursor = draft.map(|text| {
            let (rows, last) = text.rsplit_once('\n').map_or((0, text), |(above, last)| {
                (
                    1 + above.bytes().filter(|byte| *byte == b'\n').count(),
                    last,
                )
            });
            (last.len(), rows)
        });
        reading.paste_drawing = Some(facade_rules::PasteDrawing::default());
        reading
    }

    fn save_draft(post: &Messages, number: u64, reading: &BoxReading) -> Option<DraftProof> {
        let digest = draft_digest(reading, reading.draft.as_deref().unwrap()).unwrap();
        assert!(post.delivery_handle().observe_paste(number, &digest));
        let saved = post.paste_messages(number).unwrap().draft;
        assert_eq!(saved, Some(DraftProof::observed(digest)));
        saved
    }

    impl Terminal {
        fn step(&mut self, typist: &mut Typist, now: Instant, modes: Modes) -> Option<Instant> {
            self.step_after(typist, now, modes, BoxWrites::Allowed, None)
        }

        /// A step that may write into the input as `writes` says, after a person's Enter submitted
        /// `submitted`, if any.
        fn step_after(
            &mut self,
            typist: &mut Typist,
            now: Instant,
            modes: Modes,
            writes: BoxWrites,
            submitted: Option<&BoxReading>,
        ) -> Option<Instant> {
            let step = self.offer_step(typist, now, modes, writes, submitted);
            if let Some(intent) = step.delivery {
                typist.delivery_issued(intent, self.queued.len() as u64, step.write.len());
            }
            self.queued.extend(step.write);
            step.wake
        }

        fn offer_step(
            &mut self,
            typist: &mut Typist,
            now: Instant,
            modes: Modes,
            writes: BoxWrites,
            submitted: Option<&BoxReading>,
        ) -> Step {
            typist.wrote(self.written as u64);
            let reading = self.reading.clone();
            if typist
                .receipt
                .as_ref()
                .is_none_or(|receipt| receipt.complete(self.written as u64))
            {
                let key = if typist.probe_is_erasing() {
                    ProbeKey::Backspace
                } else {
                    ProbeKey::Space
                };
                typist.observe_probe_frame(key, reading.clone(), true, true, false);
            }
            let observed_at = self.observed_at.unwrap_or(now);
            let empty_after_write = (self.after_write
                && typist.recall(reading.clone()).info.state == InputState::Usable
                && !typist.batch.as_ref().is_some_and(|batch| batch.interrupted))
            .then_some(observed_at);
            typist.note_erasure_write(self.written as u64);
            typist.step(
                now,
                self.written as u64,
                self.queued.len() as u64,
                modes,
                writes,
                &|| InputObservation {
                    original_frame: self.original_frame,
                    untouched_paste: false,
                    current: reading.clone(),
                    native_wait: None,
                    waits_for_frame: false,
                    draft_after_menu: false,
                    can_probe: true,
                    submitted: submitted.map(|over| (over, observed_at)),
                    after_write: self.after_write,
                    undrawn_since_write: self.undrawn,
                    empty_after_write,
                    awaiting_after_interaction: false,
                },
            )
        }

        /// Writes Enter once the visible draft has settled (MSG-34).
        fn submit_draft(&mut self, typist: &mut Typist, shown: Instant) -> Instant {
            let sent = if let Some(wake) = self.step(typist, shown, ANY) {
                assert!(self.write_all().is_empty());
                self.step(typist, wake, ANY);
                wake
            } else {
                shown
            };
            assert_eq!(self.write_all(), b"\r");
            sent
        }

        /// Writes everything queued to the terminal and returns it.
        fn write_all(&mut self) -> Vec<u8> {
            let new = self.queued[self.written..].to_vec();
            self.written = self.queued.len();
            new
        }
    }

    #[test]
    fn keys_are_named_in_any_letter_case_and_characters_exactly() {
        for (name, key) in [
            ("Enter", Key::Enter),
            ("return", Key::Enter),
            ("ESC", Key::Escape),
            ("escape", Key::Escape),
            ("shift+tab", Key::ShiftTab),
            ("arrowup", Key::Up),
            ("PAGEDOWN", Key::PageDown),
            ("Ctrl+C", Key::Ctrl(3)),
            ("ctrl+a", Key::Ctrl(1)),
            ("CTRL+Z", Key::Ctrl(26)),
            ("y", Key::Character('y')),
            ("Y", Key::Character('Y')),
            (" ", Key::Character(' ')),
            ("é", Key::Character('é')),
            ("界", Key::Character('界')),
        ] {
            assert_eq!(Key::named(name), Some(key), "{name}");
        }
        for name in [
            "", "F13", "Ctrl+1", "Ctrl+", "Ctrl+AB", "Alt+x", "yes", "\u{1b}", "\t", "\u{7f}",
            "\u{85}",
        ] {
            assert_eq!(Key::named(name), None, "{name:?}");
        }
        for name in NAMED_KEYS.into_iter().chain(ALIASES) {
            assert!(
                KNOWN_KEYS.contains(name),
                "the error for an unknown key names {name}"
            );
        }
    }

    #[test]
    fn keys_go_as_a_terminal_sends_them_in_the_cli_s_cursor_mode() {
        let sent = |name: &str, application: bool| {
            let mut out = Vec::new();
            Key::named(name).unwrap().write(application, &mut out);
            out
        };
        assert_eq!(sent("Up", false), b"\x1b[A");
        assert_eq!(sent("Up", true), b"\x1bOA");
        assert_eq!(sent("Home", true), b"\x1bOH");
        assert_eq!(sent("End", false), b"\x1b[F");
        assert_eq!(
            sent("PageUp", true),
            b"\x1b[5~",
            "only cursor keys, Home, and End change"
        );
        assert_eq!(sent("Ctrl+C", false), [3]);
        assert_eq!(sent("Shift+Tab", false), b"\x1b[Z");
        assert_eq!(sent("界", false), "界".as_bytes());
        for name in NAMED_KEYS.into_iter().chain(ALIASES) {
            assert_eq!(
                sent(name, false).len(),
                sent(name, true).len(),
                "{name} counts the same in both modes"
            );
        }
    }

    #[test]
    fn a_paste_is_bracketed_with_carriage_returns_only_when_the_cli_asked_for_bracketed_paste() {
        let pasted = |bracketed: bool| {
            let mut out = Vec::new();
            write_paste("one\ntwo\r\nthree\rfour\tend", bracketed, None, &mut out);
            out
        };
        assert_eq!(
            pasted(true),
            b"\x1b[200~one\rtwo\rthree\rfour\tend\x1b[201~"
        );
        assert_eq!(pasted(false), b"one\ntwo\r\nthree\rfour\tend");
        let (typing, _) = Typing::text("one\ntwo\r\n".into(), true, Sender::person()).unwrap();
        let mut out = Vec::new();
        typing
            .strokes
            .iter()
            .for_each(|stroke| stroke.write(ANY, None, &mut out));
        assert!(
            out.len() <= typing.most_bytes(None),
            "the most bytes cover what is written"
        );
    }

    /// A CLI that reads console input records, whose Enter submits and which puts a line break in
    /// its input for Shift+Enter.
    const CONSOLE: ConsoleTyping = ConsoleTyping {
        per_char: Duration::from_millis(3),
        records_above_bmp: true,
        line_break: Some(facade_base::terminal::KeyRecord::SHIFT_ENTER),
        burst_end_key: None,
        key_records: false,
    };
    #[test]
    fn a_named_non_bmp_key_has_one_composer_character_and_keeps_its_console_receipt() {
        let post = test_messages();
        let now = Instant::now();
        let mut typist = Typist::new(
            "a1",
            Some(facade_rules::find("claude").unwrap().unwrap()),
            Some(CONSOLE),
            post.delivery_handle(),
        );
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let (typing, mut reply) = Typing::keys(&["🙂".into()]).unwrap();
        typist.push(typing);
        let step = terminal.offer_step(&mut typist, now, ANY, BoxWrites::ObserveOnly, None);
        let bytes = key_down_records("🙂");
        assert_eq!(step.write, bytes);
        assert_eq!(
            step.composer,
            [ComposerKey::Text(Some("🙂".as_bytes().to_vec()))]
        );
        assert!(reply.try_recv().is_err());
        terminal.written = bytes.len() - 1;
        terminal.offer_step(&mut typist, now, ANY, BoxWrites::ObserveOnly, None);
        assert!(reply.try_recv().is_err());
        terminal.written = bytes.len();
        terminal.offer_step(&mut typist, now, ANY, BoxWrites::ObserveOnly, None);
        assert!(matches!(reply.try_recv(), Ok(Ok(()))));
    }

    /// Shift+Enter pressed: going down, then up.
    const SHIFT_ENTER: &[u8] = b"\x1b[13;28;13;1;16;1_\x1b[13;28;13;0;16;1_";

    #[test]
    fn a_line_break_of_a_paste_goes_as_the_console_s_line_break_key_and_never_as_a_return() {
        let text = "📨 Message m1 from s01 (a2@desk)\none\r\ntwo\rthree\n\nfour";
        let lines = [
            [
                key_down_records("📨"),
                b" Message m1 from s01 (a2@desk)".to_vec(),
            ]
            .concat(),
            b"one".to_vec(),
            b"two".to_vec(),
            b"three".to_vec(),
            Vec::new(),
            b"four".to_vec(),
        ];
        for bracketed in [true, false] {
            let mut out = Vec::new();
            write_paste(text, bracketed, Some(CONSOLE), &mut out);
            let mut expected = lines.join(SHIFT_ENTER);
            if bracketed {
                expected = [PASTE_START, &expected, PASTE_END].concat();
            }
            assert_eq!(out, expected, "bracketed: {bracketed}");
            assert!(!out.contains(&b'\r') && !out.contains(&b'\n'));
        }
        // A CLI without the key has its line breaks as before.
        let without = ConsoleTyping {
            line_break: None,
            ..CONSOLE
        };
        for (bracketed, expected) in [
            (true, &b"\x1b[200~one\rtwo\x1b[201~"[..]),
            (false, b"one\r\ntwo"),
        ] {
            let mut out = Vec::new();
            write_paste("one\r\ntwo", bracketed, Some(without), &mut out);
            assert_eq!(out, expected, "bracketed: {bracketed}");
        }
    }

    #[test]
    fn a_message_with_lines_is_pasted_with_the_console_s_line_break_key() {
        for body in ["one\ntwo", "one\ntwo "] {
            let post = test_messages();
            let start = Instant::now();
            let (typing, _) = message(&post, body, start + Duration::from_secs(30));
            let mut typist = Typist::new(
                "a1",
                Some(facade_rules::find("codex").unwrap().unwrap()),
                Some(CONSOLE),
                post.delivery_handle(),
            );
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            assert_eq!(
                terminal.write_all(),
                [PASTE_START, b"one", SHIFT_ENTER, b"two ", PASTE_END].concat()
            );
        }
    }

    /// Grok Build 1.0.97 on Windows: console input records, Alt+Enter for a line break (its footer
    /// reads "Alt+Enter:newline"), as `framework/rules/grok.json` names it.
    const GROK_CONSOLE: ConsoleTyping = ConsoleTyping {
        per_char: Duration::from_millis(3),
        records_above_bmp: true,
        line_break: Some(facade_base::terminal::KeyRecord::ALT_ENTER),
        burst_end_key: None,
        key_records: false,
    };
    /// Alt+Enter pressed: going down, then up.
    const ALT_ENTER: &[u8] = b"\x1b[13;28;13;1;2;1_\x1b[13;28;13;0;2;1_";
    /// The Windows L50 message m41 to a51, which Grok Build split at its line breaks.
    const GROK_WINDOWS_M41: &str = "📨 Message m41 from command line · no reply address: answer in your terminal\nperf-busy-50-40\ncount from 1 to 300, one number per line, no tools";

    /// TERM-15 and MSG-33: on its Windows console Grok Build gets keys, not a paste, and takes a
    /// pasted return for its own Enter once it reads keys slowly. Each line break goes as Alt+Enter
    /// and the envelope as key-down records, with no return before the submission key.
    #[test]
    fn a_grok_message_with_lines_goes_with_alt_enter_and_the_envelope_as_records() {
        let post = test_messages();
        let start = Instant::now();
        let (typing, _) = message(&post, GROK_WINDOWS_M41, start + Duration::from_secs(30));
        let mut typist = Typist::new(
            "a1",
            Some(facade_rules::find("grok").unwrap().unwrap()),
            Some(GROK_CONSOLE),
            post.delivery_handle(),
        );
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        let written = terminal.write_all();
        let header =
            " Message m41 from command line \u{b7} no reply address: answer in your terminal";
        assert_eq!(
            written,
            [
                PASTE_START,
                &key_down_records("📨"),
                header.as_bytes(),
                ALT_ENTER,
                b"perf-busy-50-40",
                ALT_ENTER,
                b"count from 1 to 300, one number per line, no tools ",
                PASTE_END,
            ]
            .concat()
        );
        assert!(!written.contains(&b'\r') && !written.contains(&b'\n'));
        assert!(!String::from_utf8_lossy(&written).contains('📨'));
    }

    /// MSG-34: under load Grok Build on Windows drew the message one character a frame (Windows
    /// L50, a51, m41). A draft that shows only part of the message gets no Enter however long it
    /// stays; Enter goes once the whole message shows, as at once on an idle machine (a52, m136).
    #[test]
    fn grok_on_a_windows_console_presses_enter_only_over_the_whole_drawn_message() {
        let post = test_messages();
        let start = Instant::now();
        let (typing, number) = message(&post, GROK_WINDOWS_M41, start + Duration::from_secs(30));
        let mut typist = Typist::new(
            "a1",
            Some(facade_rules::find("grok").unwrap().unwrap()),
            Some(GROK_CONSOLE),
            post.delivery_handle(),
        );
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        let mut terminal = Terminal {
            reading: bordered_input("grok", &mut screen, ""),
            ..Terminal::default()
        };
        assert_eq!(terminal.reading.info.state, InputState::Usable);
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(PASTE_START));
        screen.observe_paint(true);

        let (header, rest) = GROK_WINDOWS_M41.split_once('\n').unwrap();
        let mut at = start;
        for part in [
            "📨 Message m41 from comm".to_string(),
            header.to_string(),
            format!("{header}\nperf-busy-50-4"),
            format!("{header}\n{}", &rest[..rest.len() - 4]),
        ] {
            terminal.reading = bordered_input("grok", &mut screen, &part);
            assert_eq!(
                terminal.reading.info.state,
                InputState::Draft,
                "{part:?}: {:?}",
                terminal.reading
            );
            for _ in 0..3 {
                at += Duration::from_secs(1);
                terminal.step(&mut typist, at, ANY);
            }
            assert!(terminal.write_all().is_empty(), "{part:?} is only part");
            assert_eq!(became(&post, number), PENDING, "{part:?}");
        }

        terminal.reading = bordered_input("grok", &mut screen, &format!("{GROK_WINDOWS_M41} "));
        at += Duration::from_secs(1);
        terminal.step(&mut typist, at, ANY);
        at += Duration::from_secs(1);
        terminal.step(&mut typist, at, ANY);
        assert_eq!(terminal.write_all(), b"\r", "the whole message shows");
    }

    /// MSG-33: on Windows, where Enter waits for the end of the paste (Codex, Grok Build and Muse
    /// Code, typed as keys, and OpenCode's paste), a message whose final whitespace holds a line
    /// break goes as the same keys as the message without that whitespace, the space after its
    /// last visible character included. Line breaks inside it stay, a blank line among them, and
    /// final whitespace with no line break stays. Oh My Pi, Claude Code and Pi on Windows, and
    /// every CLI on another system, keep every line break.
    #[test]
    fn msg_33_a_message_goes_without_its_final_line_breaks_where_the_paste_end_must_show() {
        let typed = |cli: &str, windows: bool, text: &str| {
            let post = test_messages();
            let start = Instant::now();
            let (message, _) = message(&post, text, start + Duration::from_secs(30));
            let rule = facade_rules::find(cli).unwrap().unwrap();
            let console = facade_rules::console_typing_on(rule, windows);
            let mut typist = Typist::new("a1", Some(rule), console, post.delivery_handle());
            typist.windows = windows;
            typist.typing = console.or_else(|| facade_rules::key_records_typing_on(rule, windows));
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            typist.deliver(message);
            terminal.step(&mut typist, start, ANY);
            (terminal.write_all(), typist.typing)
        };
        let paste = |text: &str, typing: Option<ConsoleTyping>| {
            let mut bytes = Vec::new();
            write_paste(text, true, typing, &mut bytes);
            bytes
        };
        for cli in ["codex", "grok", "muse", "opencode"] {
            let (whole, typing) = typed(cli, true, "a\n\nb");
            assert_eq!(whole, paste("a\n\nb ", typing), "{cli}");
            for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
                let text = format!("a\n\nb{ending}");
                assert_eq!(typed(cli, true, &text).0, whole, "{cli}: {ending:?}");
            }
            let spaces = "a\n\nb \t";
            assert_eq!(typed(cli, true, spaces).0, paste(spaces, typing), "{cli}");
        }
        for (cli, windows) in [
            ("omp", true),
            ("claude", true),
            ("pi", true),
            ("codex", false),
            ("grok", false),
            ("muse", false),
            ("opencode", false),
        ] {
            let (pasted, typing) = typed(cli, windows, "a\n\nb\n");
            assert_eq!(
                pasted,
                paste("a\n\nb\n", typing),
                "{cli}, Windows: {windows}"
            );
        }
    }

    /// MSG-33: OpenCode draws a paste of two lines as typed. On Windows a message of two lines
    /// that ends in line breaks goes without them, and Enter goes once the box shows it with the
    /// space after it. No recording shows a paste of two lines that ends in a line break: this
    /// case is included from the code, and the box is synthesized as OpenCode draws two lines.
    #[test]
    fn msg_33_opencode_on_windows_submits_two_lines_that_end_in_line_breaks_in_a_synthesized_box() {
        let shown = "📨 Message m2 from command line\ncheck 1";
        for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
            let post = test_messages();
            let start = Instant::now();
            let text = format!("{shown}{ending}");
            let (typing, _) = message(&post, &text, start + Duration::from_secs(30));
            let rule = facade_rules::find("opencode").unwrap().unwrap();
            let mut typist = Typist::new("a1", Some(rule), None, post.delivery_handle());
            typist.windows = true;
            let mut screen = facade_screen::Screen::new(120, 30, 0);
            let mut terminal = Terminal {
                reading: bordered_input("opencode", &mut screen, ""),
                ..Terminal::default()
            };
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            assert!(terminal.write_all().starts_with(PASTE_START), "{ending:?}");
            screen.observe_paint(true);
            terminal.reading = bordered_input("opencode", &mut screen, &format!("{shown} "));
            let mut at = start;
            for _ in 0..2 {
                at += Duration::from_secs(1);
                terminal.step(&mut typist, at, ANY);
            }
            assert_eq!(terminal.write_all(), b"\r", "{ending:?}");
        }
    }

    /// MSG-33: OpenCode 2.2.4 on Windows drew a paste of three or of five lines that ended in a
    /// line break as `[Pasted ~N lines]`, counting the lines of the paste trimmed, as recorded.
    /// The message goes without its final line breaks, the recorded placeholder is its draft,
    /// and Enter goes.
    #[test]
    fn msg_33_opencode_on_windows_submits_its_recorded_placeholder_of_lines_that_end_in_a_break() {
        let frames = include_str!("../../../../rules/tests/input/opencode.json");
        let recorded: Vec<serde_json::Value> = serde_json::from_str(frames).unwrap();
        for label in [
            "opencode-2.2.4/pasted-3-lines-final-break",
            "opencode-2.2.4/pasted-5-lines-final-break",
        ] {
            let frame = recorded.iter().find(|frame| frame["label"] == label);
            let pasted = frame.unwrap()["paste"].as_str().unwrap();
            let lines = pasted.strip_suffix('\n').unwrap();
            for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
                let post = test_messages();
                let start = Instant::now();
                let text = format!("{lines}{ending}");
                let (typing, _) = message(&post, &text, start + Duration::from_secs(30));
                let rule = facade_rules::find("opencode").unwrap().unwrap();
                let mut typist = Typist::new("a1", Some(rule), None, post.delivery_handle());
                typist.windows = true;
                let mut terminal = Terminal {
                    reading: input(InputState::Usable, None),
                    ..Terminal::default()
                };
                typist.deliver(typing);
                terminal.step(&mut typist, start, ANY);
                assert!(terminal.write_all().starts_with(PASTE_START), "{label}");
                terminal.reading = painted_recording("opencode", frames, label);
                let mut at = start;
                for _ in 0..2 {
                    at += Duration::from_secs(1);
                    terminal.step(&mut typist, at, ANY);
                }
                assert_eq!(terminal.write_all(), b"\r", "{label}: {ending:?}");
            }
        }
    }

    /// MSG-33: Grok Build on a Windows console gets a message that ends in line breaks without
    /// them, and Enter goes once its box shows the message with the space after it.
    #[test]
    fn msg_33_grok_on_a_windows_console_submits_a_message_that_ends_in_line_breaks() {
        for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
            let post = test_messages();
            let start = Instant::now();
            let text = format!("{GROK_WINDOWS_M41}{ending}");
            let (typing, _) = message(&post, &text, start + Duration::from_secs(30));
            let mut typist = Typist::new(
                "a1",
                Some(facade_rules::find("grok").unwrap().unwrap()),
                Some(GROK_CONSOLE),
                post.delivery_handle(),
            );
            let mut screen = facade_screen::Screen::new(120, 30, 0);
            let mut terminal = Terminal {
                reading: bordered_input("grok", &mut screen, ""),
                ..Terminal::default()
            };
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            assert!(terminal.write_all().starts_with(PASTE_START), "{ending:?}");
            screen.observe_paint(true);
            let shown = format!("{GROK_WINDOWS_M41} ");
            terminal.reading = bordered_input("grok", &mut screen, &shown);
            let mut at = start;
            for _ in 0..2 {
                at += Duration::from_secs(1);
                terminal.step(&mut typist, at, ANY);
            }
            assert_eq!(terminal.write_all(), b"\r", "{ending:?}");
        }
    }

    /// MSG-33: an earlier daemon typed a message that ends in line breaks into Grok Build's
    /// Windows console without them, with the space after it, and saw its box show that. After a
    /// restart the paste is compared with the same text, the box shows it, and Enter goes.
    #[test]
    fn msg_33_a_restarted_daemon_submits_a_windows_console_paste_typed_without_its_final_breaks() {
        let typed = format!("{GROK_WINDOWS_M41} ");
        for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
            let post = test_messages();
            let start = Instant::now();
            let text = format!("{GROK_WINDOWS_M41}{ending}");
            let (typing, number) = message(&post, &text, start + Duration::from_secs(30));
            let mut screen = facade_screen::Screen::new(120, 30, 0);
            screen.observe_paint(true);
            let shown = bordered_input("grok", &mut screen, &typed);
            let deliveries = post.delivery_handle();
            deliveries.begin_paste(&[number], None);
            let digest = draft_digest(&shown, &typed).expect("the typed paste's digest");
            assert!(deliveries.observe_paste(number, &digest));
            let saved = post.paste_messages(number).unwrap().draft;
            let mut restarted = Typist::new(
                "a1",
                Some(facade_rules::find("grok").unwrap().unwrap()),
                Some(GROK_CONSOLE),
                post.delivery_handle(),
            );
            restarted.finish_paste(vec![typing], None, saved);
            let mut terminal = Terminal {
                reading: shown,
                ..Terminal::default()
            };
            let mut at = start;
            for _ in 0..2 {
                at += Duration::from_secs(1);
                terminal.step(&mut restarted, at, ANY);
            }
            assert_eq!(terminal.write_all(), b"\r", "{ending:?}");
        }
    }

    /// MSG-33: a console rule's burst end key goes once, pressed, after the whole text and
    /// its paste brackets, so the CLI ends its paste burst before Enter.
    #[test]
    fn the_burst_end_key_follows_the_text_as_one_press() {
        let console = ConsoleTyping {
            burst_end_key: Some(facade_base::terminal::KeyRecord::RIGHT),
            ..CONSOLE
        };
        let right = b"\x1b[39;77;0;1;256;1_\x1b[39;77;0;0;256;1_";
        for bracketed in [true, false] {
            let mut out = Vec::new();
            write_paste("one\ntwo", bracketed, Some(console), &mut out);
            assert!(
                out.ends_with(right),
                "{bracketed}: {:?}",
                String::from_utf8_lossy(&out)
            );
            let mut without = Vec::new();
            write_paste("one\ntwo", bracketed, Some(CONSOLE), &mut without);
            assert_eq!(out[..out.len() - right.len()], without[..], "{bracketed}");
        }
    }

    /// The bytes a paste is counted are never fewer than it writes, with the paste brackets or
    /// without, for a CLI that reads console input records or not: line breaks alone, of each
    /// kind and together, blank lines, characters above U+FFFF alone and among the rest. Where a
    /// key breaks the lines, the count is what a bracketed paste writes.
    #[test]
    fn a_paste_is_counted_as_its_bytes_in_the_terminal_at_most() {
        let records_only = ConsoleTyping {
            line_break: None,
            ..CONSOLE
        };
        let key_only = ConsoleTyping {
            records_above_bmp: false,
            ..CONSOLE
        };
        let burst_end = ConsoleTyping {
            burst_end_key: Some(facade_base::terminal::KeyRecord::RIGHT),
            ..CONSOLE
        };
        let keys =
            facade_rules::key_records_typing_on(facade_rules::find("omp").unwrap().unwrap(), true);
        let texts = [
            String::new(),
            "plain".into(),
            "\n".repeat(1000),
            "\r\n".repeat(1000),
            "\r".repeat(1000),
            "\n\r\n\r\r\n\n\n\r\r".repeat(100),
            "😀".repeat(1000),
            "a😀\r\n\n😀b\r😀\u{ffff}\u{10ffff}\r\n".repeat(100),
        ];
        for text in &texts {
            for console in [
                None,
                Some(CONSOLE),
                Some(records_only),
                Some(key_only),
                Some(burst_end),
                keys,
            ] {
                let counted = paste_size(text, console);
                for bracketed in [true, false] {
                    let mut out = Vec::new();
                    write_paste(text, bracketed, console, &mut out);
                    assert!(
                        out.len() <= counted,
                        "{} > {counted}: {console:?}, bracketed: {bracketed}, {:?}",
                        out.len(),
                        &text[..text.len().min(20)]
                    );
                    if bracketed && console.is_some_and(|console| console.line_break.is_some()) {
                        assert_eq!(out.len(), counted, "{console:?}");
                    }
                }
            }
        }
    }

    /// A call, a sequence and a message are counted as the CLI's terminal takes them: for Codex
    /// on Windows, 30,000 lines of a text of 60,012 bytes as written take 1,110,012 bytes.
    #[test]
    fn a_call_a_sequence_and_a_message_are_counted_as_the_console_takes_them() {
        let text = "a\n".repeat(30_000);
        let (typing, _) = Typing::text(text.clone(), false, Sender::person()).unwrap();
        assert_eq!(
            typing.most_bytes(None),
            60_012,
            "as the published preflight counts"
        );
        let mut out = Vec::new();
        for stroke in &typing.strokes {
            stroke.write(ANY, Some(CONSOLE), &mut out);
        }
        assert_eq!(out.len(), 1_110_012);
        assert_eq!(typing.most_bytes(Some(CONSOLE)), out.len());
        assert!(typing.most_bytes(Some(CONSOLE)) > MAX_INPUT_BYTES);

        let steps = vec![
            InputStep::Text {
                text: "one\r\n\r\ntwo😀".into(),
            },
            InputStep::Key { key: "😀".into() },
            InputStep::Key {
                key: "Enter".into(),
            },
        ];
        let (sequence, _) = Typing::sequence(steps).unwrap();
        let mut out = Vec::new();
        for stroke in &sequence.strokes {
            stroke.write(ANY, Some(CONSOLE), &mut out);
        }
        assert_eq!(sequence.most_bytes(Some(CONSOLE)), out.len());
        assert!(sequence.most_bytes(None) < out.len());

        let post = test_messages();
        let (message, _) = message(&post, &text[..2_000], Instant::now());
        let mut out = Vec::new();
        write_paste(&message.text, true, Some(CONSOLE), &mut out);
        assert_eq!(
            message.most_bytes(Some(CONSOLE)),
            out.len() + Key::Enter.most_bytes()
        );
    }

    #[test]
    fn text_takes_printable_characters_tabs_and_line_breaks_only() {
        assert!(Typing::text("a\tb\nc\r\nd 界".into(), false, Sender::person()).is_ok());
        let escape = Typing::text("ab\u{1b}[A".into(), false, Sender::person()).unwrap_err();
        assert!(
            escape.starts_with("text contains the control character U+001B at character 3;")
                && escape.ends_with("as keys, not text"),
            "{escape}"
        );
        assert!(
            Typing::text("x\u{9b}".into(), false, Sender::person())
                .unwrap_err()
                .contains("U+009B"),
            "C1 controls are refused too"
        );
        assert_eq!(
            Typing::text(String::new(), false, Sender::person()).unwrap_err(),
            "text is empty and enter is false; provide text or set enter to true"
        );
        let (enter_alone, _) = Typing::text(String::new(), true, Sender::person()).unwrap();
        assert!(
            matches!(enter_alone.strokes.as_slices().0, [Stroke::Key(Key::Enter)]),
            "{enter_alone:?}"
        );
        assert_eq!(
            Typing::keys(&[]).unwrap_err(),
            "keys is empty; provide at least one key"
        );
        let unknown = Typing::keys(&names(&["Esc", "F13", "yes"])).unwrap_err();
        assert!(
            unknown.starts_with("Unknown keys: \"F13\", \"yes\"; Supported keys: Enter (Return)"),
            "{unknown}"
        );
    }

    /// The text goes first, alone. Its Enter waits until the whole text reached the terminal and
    /// 0.1 seconds more, then goes in a write of its own. The call is answered once the Enter
    /// reached the terminal.
    #[test]
    fn enter_goes_in_a_write_of_its_own_after_the_text_reached_the_terminal() {
        let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
        let mut terminal = Terminal::default();
        let (typing, mut answer) =
            Typing::text("hello\nworld".into(), true, Sender::person()).unwrap();
        typist.push(typing);
        let start = Instant::now();
        assert_eq!(
            terminal.step(&mut typist, start, ANY),
            None,
            "it waits for the text to reach the terminal"
        );
        // Queued behind other input, the text has not reached the terminal: nothing more goes,
        // however long that takes.
        assert_eq!(
            terminal.step(&mut typist, start + Duration::from_secs(5), ANY),
            None
        );
        assert_eq!(terminal.write_all(), b"\x1b[200~hello\rworld\x1b[201~");
        let reached = start + Duration::from_secs(6);
        assert_eq!(
            terminal.step(&mut typist, reached, ANY),
            Some(reached + PASTE_DELAY),
            "the pause counts from when the text reached the terminal"
        );
        assert_eq!(
            terminal.step(&mut typist, reached + Duration::from_millis(99), ANY),
            Some(reached + PASTE_DELAY)
        );
        assert!(
            terminal.write_all().is_empty(),
            "nothing goes during the pause"
        );
        assert_eq!(terminal.step(&mut typist, reached + PASTE_DELAY, ANY), None);
        assert_eq!(terminal.write_all(), b"\r");
        assert!(
            answer.try_recv().is_err(),
            "the call is answered once its Enter reached the terminal"
        );
        assert_eq!(typist.take_submitted(), None);
        terminal.step(&mut typist, reached + PASTE_DELAY, ANY);
        assert_eq!(answer.try_recv(), Ok(Ok(())));
        let submitted = typist.take_submitted().expect("the text was submitted");
        assert_eq!(
            submitted,
            Submission {
                text: "hello\nworld".into(),
                sender: Sender::person()
            }
        );
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// Text with Enter is submitted once its Enter reached the terminal. Text alone, keys, an Enter
    /// alone, and a call cut off before its Enter reached the terminal submit nothing.
    #[test]
    fn only_text_whose_enter_reached_the_terminal_is_submitted() {
        let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
        let mut terminal = Terminal::default();
        for typing in [
            Typing::text("sent".into(), true, Sender::person()),
            Typing::text("draft".into(), false, Sender::person()),
            Typing::keys(&names(&["Enter"])),
            Typing::text(String::new(), true, Sender::person()),
        ] {
            typist.push(typing.unwrap().0);
        }
        let mut now = Instant::now();
        for _ in 0..12 {
            terminal.step(&mut typist, now, ANY);
            terminal.write_all();
            now += PASTE_DELAY;
        }
        assert!(!typist.busy());
        assert_eq!(
            typist
                .take_submitted()
                .map(|submitted| submitted.text)
                .as_deref(),
            Some("sent")
        );
        assert_eq!(typist.take_submitted(), None, "taken once");
        typist.push(
            Typing::text("cut".into(), true, Sender::person())
                .unwrap()
                .0,
        );
        terminal.step(&mut typist, now, ANY);
        terminal.write_all();
        typist.fail_all(terminal.written as u64, "the agent ended");
        assert_eq!(
            typist.take_submitted(),
            None,
            "its Enter never reached the terminal"
        );
    }

    /// After an Escape, the next key waits 50 ms; keys without an Escape between them go in one
    /// write.
    #[test]
    fn the_key_after_an_escape_waits() {
        let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
        let mut terminal = Terminal::default();
        let (typing, mut answer) = Typing::keys(&names(&[
            "Down", "Down", "Escape", "x", "Esc", "Esc", "Enter",
        ]))
        .unwrap();
        typist.push(typing);
        let start = Instant::now();
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[B\x1b[B\x1b",
            "keys up to and with the first Escape"
        );
        assert_eq!(
            terminal.step(&mut typist, start, ANY),
            Some(start + ESCAPE_DELAY)
        );
        assert_eq!(terminal.step(&mut typist, start + ESCAPE_DELAY, ANY), None);
        assert_eq!(terminal.write_all(), b"x\x1b");
        let second = start + ESCAPE_DELAY * 2;
        assert_eq!(
            terminal.step(&mut typist, second, ANY),
            Some(second + ESCAPE_DELAY)
        );
        terminal.step(&mut typist, second + ESCAPE_DELAY, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b",
            "two Escapes never go in one write"
        );
        let third = second + ESCAPE_DELAY * 2;
        terminal.step(&mut typist, third, ANY);
        terminal.step(&mut typist, third + ESCAPE_DELAY, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, third + ESCAPE_DELAY, ANY);
        assert_eq!(answer.try_recv(), Ok(Ok(())));
    }

    /// The pause after a call's last Escape or paste holds the next call's first stroke too.
    #[test]
    fn the_next_call_waits_for_the_pause_after_the_last_one() {
        let start = Instant::now();
        for (first, pause) in [
            (Typing::keys(&names(&["Escape"])).unwrap(), ESCAPE_DELAY),
            (
                Typing::text("draft".into(), false, Sender::person()).unwrap(),
                PASTE_DELAY,
            ),
        ] {
            let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
            let mut terminal = Terminal::default();
            let (first, mut answered) = first;
            typist.push(first);
            terminal.step(&mut typist, start, ANY);
            terminal.write_all();
            assert_eq!(
                terminal.step(&mut typist, start, ANY),
                None,
                "a call with nothing after it waits for no pause"
            );
            assert_eq!(
                answered.try_recv(),
                Ok(Ok(())),
                "it is answered once it reached the terminal"
            );
            let (enter, mut entered) = Typing::keys(&names(&["Enter"])).unwrap();
            typist.push(enter);
            let later = start + pause / 2;
            assert_eq!(terminal.step(&mut typist, later, ANY), Some(start + pause));
            assert!(terminal.write_all().is_empty());
            terminal.step(&mut typist, start + pause, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            terminal.step(&mut typist, start + pause, ANY);
            assert_eq!(entered.try_recv(), Ok(Ok(())));
        }
    }

    /// Calls are typed one at a time: the next starts once the one before was answered.
    #[test]
    fn calls_are_typed_whole_in_the_order_they_came() {
        let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
        let mut terminal = Terminal::default();
        let (first, mut first_answer) =
            Typing::text("first".into(), true, Sender::person()).unwrap();
        let (second, mut second_answer) = Typing::keys(&names(&["a", "b"])).unwrap();
        typist.push(first);
        typist.push(second);
        let start = Instant::now();
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~first\x1b[201~",
            "only the first call's text"
        );
        let due = terminal.step(&mut typist, start, ANY).unwrap();
        terminal.step(&mut typist, due, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\r",
            "its Enter before anything of the next call"
        );
        terminal.step(&mut typist, due, ANY);
        assert_eq!(first_answer.try_recv(), Ok(Ok(())));
        assert_eq!(
            terminal.write_all(),
            b"ab",
            "the next call follows at once: an Enter needs no pause"
        );
        terminal.step(&mut typist, due, ANY);
        assert_eq!(second_answer.try_recv(), Ok(Ok(())));
    }

    #[test]
    fn the_bytes_of_waiting_calls_count_until_they_are_written() {
        let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
        let (text, _) = Typing::text("12345".into(), true, Sender::person()).unwrap();
        let (keys, _) = Typing::keys(&names(&["Up", "Delete", "界"])).unwrap();
        typist.push(text);
        typist.push(keys);
        assert_eq!(typist.held_bytes(), (6 + 5 + 6 + 1) + (3 + 4 + 3));
        let mut terminal = Terminal::default();
        terminal.step(&mut typist, Instant::now(), ANY);
        assert_eq!(
            typist.held_bytes(),
            1 + 10,
            "the paste moved to the queue; its Enter and the keys wait"
        );
    }

    /// A call that stops says what of it was typed: whole strokes that reached the terminal, and a
    /// stroke cut off partway. A call whose strokes all reached the terminal before typing stopped
    /// succeeds.
    #[test]
    fn a_call_that_stops_says_what_of_it_was_typed() {
        // Types a call, letting each write reach the terminal and each of its first `pauses` pauses
        // pass, then stops typing with the last `short` bytes queued still short of the terminal.
        let stopped =
            |(typing, mut answer): (Typing, TypingAnswer), pauses: usize, short: usize| {
                let mut typist = Typist::new("a1", None, None, test_messages().delivery_handle());
                let (waiting, mut waiting_answer) = Typing::keys(&names(&["z"])).unwrap();
                typist.push(typing);
                typist.push(waiting);
                let mut terminal = Terminal::default();
                let mut now = Instant::now();
                terminal.step(&mut typist, now, ANY);
                for _ in 0..pauses {
                    terminal.write_all();
                    now = terminal.step(&mut typist, now, ANY).expect("a pause");
                    terminal.step(&mut typist, now, ANY);
                }
                typist.fail_all((terminal.queued.len() - short) as u64, "#a3 ended");
                assert_eq!(
                    facts(waiting_answer.try_recv().unwrap()),
                    Err((
                        Reason::Ended,
                        "#a3 ended; nothing was typed".into(),
                        None,
                        None,
                        None
                    ))
                );
                assert!(!typist.busy() && typist.held_bytes() == 0);
                facts(answer.try_recv().unwrap())
            };
        let failed = |typed: &str, text_written: TextWritten| {
            let message = format!("#a3 ended; {typed}");
            Err(match text_written {
                TextWritten::None => (Reason::Ended, message, None, None, None),
                written => (
                    Reason::PartialInput,
                    message,
                    Some(written),
                    Some(false),
                    None,
                ),
            })
        };
        let pressed = |typed: &str, keys_sent: u32| {
            Err((
                Reason::PartialInput,
                format!("#a3 ended; {typed}"),
                None,
                None,
                Some(keys_sent),
            ))
        };
        // The paste is 17 bytes with its brackets; its Enter is 1.
        let text = || Typing::text("hello".into(), true, Sender::person()).unwrap();
        assert_eq!(
            stopped(text(), 0, 17),
            failed("nothing was typed", TextWritten::None)
        );
        assert_eq!(
            stopped(text(), 0, 14),
            failed("part of the text was typed", TextWritten::Partial)
        );
        assert_eq!(
            stopped(text(), 0, 0),
            failed(
                "the text was typed, but Enter was not pressed",
                TextWritten::Full
            )
        );
        assert_eq!(
            stopped(text(), 1, 1),
            failed(
                "the text was typed, but Enter was not pressed",
                TextWritten::Full
            )
        );
        assert_eq!(stopped(text(), 1, 0), Ok(()));
        // Up and Escape go together, then Down and Enter after the pause.
        let keys = || Typing::keys(&names(&["Up", "Escape", "Down", "Enter"])).unwrap();
        assert_eq!(
            stopped(keys(), 0, 4),
            failed("nothing was typed", TextWritten::None)
        );
        assert_eq!(
            stopped(keys(), 0, 2),
            pressed("0 of 4 keys were pressed, plus part of the next key", 0)
        );
        assert_eq!(
            stopped(keys(), 0, 1),
            pressed("1 of 4 keys were pressed", 1)
        );
        assert_eq!(
            stopped(keys(), 0, 0),
            pressed("2 of 4 keys were pressed", 2)
        );
        assert_eq!(
            stopped(keys(), 1, 1),
            pressed("3 of 4 keys were pressed", 3)
        );
    }

    /// An answer's facts: its reason, message, and what went in.
    type Facts = (
        Reason,
        String,
        Option<TextWritten>,
        Option<bool>,
        Option<u32>,
    );

    fn facts(answer: Result<(), ErrorBody>) -> Result<(), Facts> {
        answer.map_err(|error| {
            (
                error.data.reason,
                error.message,
                error.data.text_written,
                error.data.enter_written,
                error.data.keys_sent,
            )
        })
    }

    /// A typist for the CLI of rule `cli`, which settles its messages in `post`.
    fn typist_for(cli: &str, post: &Arc<Messages>) -> Typist {
        Typist::new(
            "a1",
            Some(facade_rules::find(cli).unwrap().unwrap()),
            None,
            post.delivery_handle(),
        )
    }

    /// The bytes that carry `characters` with `typing`: the characters themselves, or one key-down
    /// record for each where the typing sends key records, as Oh My Pi's does on Windows (MSG-33).
    fn typed(characters: &str, typing: Option<ConsoleTyping>) -> Vec<u8> {
        if typing.is_some_and(|typing| typing.key_records) {
            key_down_records(characters)
        } else {
            characters.as_bytes().to_vec()
        }
    }

    /// A message from #a2 Nova to #a1, kept in `post`, as its recipient's terminal shows `text`.
    /// Returns it for the typist, and its number.
    fn message(post: &Messages, text: &str, deadline: Instant) -> (MessageTyping, u64) {
        let (typing, number, _) = message_told(post, text, deadline);
        (typing, number)
    }

    /// Draws a complete input frame using the pen, margins and caret of each recorded layout.
    fn bordered_input(cli: &str, screen: &mut facade_screen::Screen, text: &str) -> BoxReading {
        let cols = usize::from(screen.cols());
        let rule = facade_rules::find(cli).unwrap().unwrap();
        let prompt = match cli {
            "agy" => "> ",
            "claude" => "❯\u{a0}",
            "devin" => "❭ ",
            "grok" => "  │ ❯ ",
            "opencode" => "  ┃  ",
            "pi" => "",
            "qoder" => " > ",
            _ => "❯ ",
        };
        let left = prompt.chars().count();
        let frame = "─".repeat(cols);
        let (upper, lower) = match cli {
            "grok" => (
                format!("  ╭{}╮", "─".repeat(cols - 6)),
                format!("  ╰{} Grok 4.7 ─╯", "─".repeat(cols - 17)),
            ),
            "opencode" => (
                "  ┃".into(),
                format!(
                    "  ┃\r\n  ┃  Build auto · Model\r\n  ╹{}",
                    "▀".repeat(cols - 3)
                ),
            ),
            "copilot" => (
                frame.clone(),
                format!("{frame}\r\n Interactive · Allow All"),
            ),
            "omp" => (
                frame.clone(),
                format!("{frame}\r\n \x1b[38;5;75mπ\x1b[39m · Test model"),
            ),
            _ => (frame.clone(), frame),
        };
        let continuation = match cli {
            "grok" => "  │   ".into(),
            "opencode" => prompt.into(),
            _ => " ".repeat(left),
        };
        let mut drawn = format!("\x1b[H\x1b[2J{upper}");
        let mut row = 1;
        let mut end = 0;
        for line in text.split('\n') {
            let mut wrapped = String::new();
            let mut width = 0;
            // The message's only double-width glyph is its envelope.
            for ch in line.chars().chain(std::iter::once('\n')) {
                let cells = if ch == '📨' { 2 } else { 1 };
                if width + cells > cols - left - 6 || ch == '\n' {
                    let prefix = if row == 1 { prompt } else { &continuation };
                    drawn.push_str(&format!("\r\n{prefix}{wrapped}"));
                    if cli == "grok" {
                        drawn.push_str(&format!("\x1b[{}G│", cols - 2));
                    }
                    row += 1;
                    end = left + width + 1;
                    wrapped.clear();
                    width = 0;
                }
                if ch != '\n' {
                    wrapped.push(ch);
                    width += cells;
                }
            }
        }
        drawn.push_str(&format!("\r\n{lower}\x1b[{row};{end}H"));
        if cli == "pi" {
            drawn.push_str("\x1b[7m \x1b[27m\x1b[D");
        }
        screen.feed(drawn.as_bytes());
        facade_rules::read_box_for_screen(&rule.input, screen, false)
    }

    /// MSG-34 and MSG-35. All bordered input layouts accept the wrapped draft, and the empty
    /// frame after the first Enter settles it.
    #[test]
    fn a_wrapped_message_is_submitted_once_in_each_bordered_input() {
        let address = "a123456@wrapped-screen-regression-host";
        let text = format!(
            "📨 Message m10000 from Wrap Regression Verification Sender ({address}) · only \
             send_message reaches the sender: answer with \
             send_message(to=\"{address}\", reply_to=\"m10000\", text=…)\nWrapped draft test"
        );
        for cli in [
            "agy", "claude", "copilot", "devin", "grok", "muse", "omp", "opencode", "pi", "qoder",
        ] {
            for (cols, windows) in [(80, false), (80, true), (120, false), (120, true)] {
                let post = test_messages();
                let mut typist = typist_for(cli, &post);
                let rule = facade_rules::find(cli).unwrap().unwrap();
                typist.typing = facade_rules::key_records_typing_on(rule, windows);
                let now = Instant::now();
                let (typing, number) = message(&post, &text, now + Duration::from_secs(30));
                typist.deliver(typing);
                let mut screen = facade_screen::Screen::new(cols, 30, 0);
                let mut terminal = Terminal {
                    reading: bordered_input(cli, &mut screen, ""),
                    ..Terminal::default()
                };
                assert_eq!(
                    terminal.reading.info.state,
                    InputState::Usable,
                    "{cli} {cols} windows {windows}: {:?}",
                    terminal.reading
                );
                terminal.step(&mut typist, now, ANY);
                assert!(
                    terminal
                        .write_all()
                        .starts_with(&typed("\x1b[200~", typist.typing)),
                    "{cli} {cols} windows {windows}"
                );

                screen.observe_paint(true);
                terminal.reading = bordered_input(cli, &mut screen, &format!("{text} "));
                assert_eq!(
                    terminal.reading.info.state,
                    InputState::Draft,
                    "{cli} {cols} windows {windows}: {:?}",
                    terminal.reading
                );
                assert!(
                    facade_rules::is_own_draft(
                        &rule.paste,
                        terminal.reading.draft.as_deref().unwrap(),
                        &text,
                        terminal.reading.draft_hidden()
                    ),
                    "{cli} {cols} windows {windows}: {:?}",
                    terminal.reading
                );
                let pressed = terminal.submit_draft(&mut typist, now + Duration::from_millis(20));
                terminal.step(&mut typist, pressed, ANY);
                assert!(
                    terminal.write_all().is_empty(),
                    "{cli} {cols} windows {windows}"
                );
                terminal.reading = bordered_input(cli, &mut screen, "");
                terminal.step(&mut typist, pressed + Duration::from_millis(1), ANY);
                terminal.step(&mut typist, pressed + Duration::from_secs(5), ANY);
                assert!(
                    terminal.write_all().is_empty(),
                    "{cli} {cols} windows {windows}"
                );
                assert_eq!(
                    delivered_via(&post, number),
                    Some(DeliveredVia::TypedIntoInput),
                    "{cli} {cols} windows {windows}"
                );
            }
        }
    }

    #[test]
    fn native_delivery_frames_each_first_and_regular_multiline_paste() {
        let mut unframed = Vec::new();
        for cli in ["copilot", "devin", "grok", "kiro-cli", "omp", "qoder"] {
            for prompt in [false, true] {
                for (bracketed_paste, windows) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let post = test_messages();
                    let mut typist = typist_for(cli, &post);
                    let rule = facade_rules::find(cli).unwrap().unwrap();
                    typist.typing = facade_rules::key_records_typing_on(rule, windows);
                    let mut terminal = Terminal {
                        reading: input(InputState::Usable, None),
                        ..Terminal::default()
                    };
                    let now = Instant::now();
                    let (mut typing, _) = message(
                        &post,
                        "Message header\nline one\nline two",
                        now + Duration::from_secs(30),
                    );
                    if prompt {
                        typing.prompt = true;
                        typist.deliver_first(typing);
                    } else {
                        typist.deliver(typing);
                    }
                    terminal.step(
                        &mut typist,
                        now,
                        Modes {
                            bracketed_paste,
                            ..ANY
                        },
                    );
                    let bytes = terminal.write_all();
                    let expected = typed(
                        if prompt {
                            "\x1b[200~Message header\rline one\rline two\x1b[201~"
                        } else {
                            "\x1b[200~Message header\rline one\rline two \x1b[201~"
                        },
                        typist.typing,
                    );
                    if bytes != expected {
                        let rendered = String::from_utf8_lossy(&bytes);
                        unframed.push(format!(
                            "{cli}, first={prompt}, reported={bracketed_paste}, windows={windows}: {rendered:?}"
                        ));
                    }
                }
            }
        }
        assert!(unframed.is_empty(), "unframed writes: {unframed:#?}");
    }

    /// What its send is told of a message, once it is settled.
    type Told = tokio::sync::watch::Receiver<Option<crate::messages::Settled>>;

    /// A message as [`message`] keeps it, with what its send is told.
    fn message_told(post: &Messages, text: &str, deadline: Instant) -> (MessageTyping, u64, Told) {
        let (posted, told) =
            crate::messages::tests::post_new(post, crate::messages::tests::message(0, "a1"));
        let number = crate::messages::number(&posted);
        let said = Submission {
            text: text.into(),
            sender: Sender {
                from: "a2".into(),
                from_name: Some("Nova".into()),
            },
        };
        (
            MessageTyping::new(text.into(), number, deadline, said),
            number,
            told,
        )
    }

    /// What became of message `number`, which its failure withdrew from its recipient's inbox, as
    /// its send was told.
    fn withdrawn(post: &Messages, number: u64, told: &Told) -> Became {
        assert!(
            post.message(&format!("m{number}")).is_none(),
            "#m{number} is withdrawn"
        );
        let Some(crate::messages::Settled::Withdrawn(message)) = told.borrow().clone() else {
            panic!("#m{number}'s send was told nothing");
        };
        let delivery = message.delivery;
        (
            delivery.status,
            delivery.reason,
            delivery.text_written,
            delivery.enter_written,
            delivery.delivered_via,
        )
    }

    /// What became of a message: its status, why it failed, what of it reached the terminal, and
    /// how it was delivered.
    type Became = (
        DeliveryStatus,
        Option<DeliveryFailure>,
        TextWritten,
        Option<bool>,
        Option<DeliveredVia>,
    );

    /// What became of message `number`, as the post office keeps it.
    fn became(post: &Messages, number: u64) -> Became {
        let delivery = post
            .message(&format!("m{number}"))
            .expect("a kept message")
            .delivery;
        (
            delivery.status,
            delivery.reason,
            delivery.text_written,
            delivery.enter_written,
            delivery.delivered_via,
        )
    }

    /// Still being delivered: nothing settled it.
    const PENDING: Became = (
        DeliveryStatus::Pending,
        None,
        TextWritten::None,
        Some(false),
        None,
    );
    /// Typed and submitted.
    const TYPED: Became = (
        DeliveryStatus::Success,
        None,
        TextWritten::Full,
        Some(true),
        Some(DeliveredVia::TypedIntoInput),
    );
    /// Pasted, and what became of it not known.
    const NOT_KNOWN: Became = (
        DeliveryStatus::Failure,
        Some(DeliveryFailure::SubmissionUnconfirmed),
        TextWritten::Unknown,
        None,
        None,
    );

    /// Not delivered, for `reason`, with what of it reached the terminal.
    fn failed(reason: DeliveryFailure, text_written: TextWritten, enter_written: bool) -> Became {
        (
            DeliveryStatus::Failure,
            Some(reason),
            text_written,
            Some(enter_written),
            None,
        )
    }

    fn kiro_collapsed_paste() -> BoxReading {
        let label = " 3 lines ▸   Press Tab to expand";
        let mut collapsed = input(InputState::Draft, Some(label));
        collapsed.line = Some(facade_rules::InputLine {
            row: 21,
            start: 2,
            cursor: (13, 21),
            rest: false,
            cut: false,
            cells: label
                .chars()
                .map(|cell| facade_rules::LineCell {
                    text: cell.to_string(),
                    dim: false,
                    colored: true,
                })
                .collect(),
        });
        collapsed
    }

    #[test]
    fn kiro_reveals_a_fully_written_paste_once_then_requires_the_whole_draft() {
        let post = test_messages();
        let mut typist = typist_for("kiro-cli", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, number) = message(&post, "first\nsecond", start + Duration::from_secs(8));
        typist.deliver(typing);
        let settling = Modes {
            reveal_ready: false,
            ..ANY
        };
        terminal.step(&mut typist, start, settling);

        terminal.reading = kiro_collapsed_paste();
        assert_eq!(terminal.write_all(), b"\x1b[200~first\rsecond \x1b[201~");
        terminal.step_after(
            &mut typist,
            start + Duration::from_secs(1),
            settling,
            BoxWrites::ObserveOnly,
            None,
        );
        assert!(terminal.write_all().is_empty());
        terminal.step(&mut typist, start + Duration::from_secs(2), ANY);
        terminal.step(&mut typist, start + Duration::from_secs(3), ANY);
        assert_eq!(terminal.write_all(), b"\t");
        terminal.step(&mut typist, start + Duration::from_millis(3100), ANY);
        assert!(terminal.write_all().is_empty());

        terminal.reading = input(InputState::Draft, Some("second"));
        terminal.reading.paste_tail = Some("second".into());
        terminal.step(&mut typist, start + Duration::from_secs(4), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.reading = input(InputState::Draft, Some("first\n    second"));
        let submitted = terminal.submit_draft(&mut typist, start + Duration::from_secs(5));
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, submitted, ANY);
        assert_eq!(became(&post, number), TYPED);
    }

    #[test]
    fn kiro_leaves_person_and_recovered_collapsed_drafts_untouched() {
        for recovered in [false, true] {
            let post = test_messages();
            let mut typist = typist_for("kiro-cli", &post);
            let mut terminal = Terminal {
                reading: kiro_collapsed_paste(),
                ..Terminal::default()
            };
            let start = Instant::now();
            let deadline = start + Duration::from_secs(3);
            let (typing, number, told) = message_told(&post, "first\nsecond", deadline);
            if recovered {
                assert_eq!(
                    post.delivery_handle().begin_paste(&[number], None),
                    Some(vec![number])
                );
                typist.finish_paste(vec![typing], None, None);
            } else {
                typist.deliver(typing);
            }
            terminal.step(&mut typist, start, ANY);
            terminal.step(&mut typist, deadline, ANY);
            assert!(terminal.write_all().is_empty());
            if recovered {
                assert_eq!(became(&post, number), NOT_KNOWN);
            } else {
                assert_eq!(
                    withdrawn(&post, number, &told),
                    failed(DeliveryFailure::InputDraft, TextWritten::None, false),
                );
            }
        }
    }

    #[test]
    fn kiro_keeps_enter_unwritten_on_an_unverified_or_interrupted_reveal() {
        for (reading, before_tab, after_tab, tab_written, fresh_draw) in [
            (input(InputState::Unknown, None), 0, 0, Some(true), true),
            (
                input(InputState::Draft, Some("different")),
                0,
                0,
                Some(true),
                true,
            ),
            (
                input(InputState::Draft, Some("first\nsecond")),
                0,
                1,
                Some(true),
                true,
            ),
            (
                input(InputState::Draft, Some("first\nsecond")),
                0,
                0,
                Some(true),
                false,
            ),
            (kiro_collapsed_paste(), 1, 1, None, true),
            (kiro_collapsed_paste(), 0, 0, Some(false), true),
        ] {
            let post = test_messages();
            let mut typist = typist_for("kiro-cli", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            let start = Instant::now();
            let deadline = start + Duration::from_secs(6);
            let (typing, number) = message(&post, "first\nsecond", deadline);
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~first\rsecond \x1b[201~");
            terminal.reading = kiro_collapsed_paste();
            if before_tab != 0 {
                typist.note_reveal_input();
            }
            terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
            terminal.step(&mut typist, start + Duration::from_secs(2), ANY);
            match tab_written {
                Some(true) => assert_eq!(terminal.write_all(), b"\t"),
                None => assert!(terminal.write_all().is_empty()),
                Some(false) => {}
            }
            // The last case leaves Tab queued and exercises expiry before its write receipt.
            terminal.reading = reading;
            let modes = Modes {
                reveal_ready: fresh_draw,
                ..ANY
            };
            if after_tab != before_tab {
                typist.note_reveal_input();
            }
            terminal.step(&mut typist, start + Duration::from_secs(3), modes);
            terminal.step(&mut typist, deadline, modes);
            assert_eq!(
                terminal.write_all(),
                if tab_written == Some(false) {
                    b"\t".as_slice()
                } else {
                    b"".as_slice()
                },
            );
            assert_eq!(
                became(&post, number),
                failed(
                    DeliveryFailure::SubmissionUnconfirmed,
                    TextWritten::Full,
                    false
                ),
            );
        }
    }

    /// How message `number` was delivered, if it was.
    fn delivered_via(post: &Messages, number: u64) -> Option<DeliveredVia> {
        became(post, number).4
    }

    /// A message waits while a draft holds the input and goes in as one paste once it is empty. Its
    /// Enter goes once the input shows it as its own draft for its CLI's settle time, and it is
    /// delivered once the CLI draws the empty input after the Enter.
    #[test]
    fn a_message_waits_for_an_empty_input_and_gets_its_enter_only_over_its_own_draft() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let (typing, number) = message(&post, "hello there", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.reading = input(InputState::Draft, Some("a person's draft"));
        assert_eq!(
            terminal.step(&mut typist, start, ANY),
            Some(start + READ_INTERVAL),
            "it reads the input again"
        );
        assert!(
            terminal.write_all().is_empty(),
            "nothing is typed over a draft"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~hello there \x1b[201~");
        terminal.step(&mut typist, start + Duration::from_millis(1010), ANY);
        // A readable change restarts the live draft's settle time.
        terminal.reading = input(InputState::Draft, Some("hello there!"));
        terminal.step(&mut typist, start + Duration::from_millis(2950), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.reading = input(InputState::Draft, Some("hello there"));
        let shown = start + Duration::from_secs(3);
        assert_eq!(
            terminal.step(&mut typist, shown, ANY),
            Some(shown + Duration::from_millis(80)),
            "the fake CLI's settle time"
        );
        terminal.step(&mut typist, shown + Duration::from_millis(80), ANY);
        assert_eq!(became(&post, number), PENDING, "Enter is only queued");
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, shown + Duration::from_millis(300), ANY);
        assert_eq!(became(&post, number), PENDING);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, shown + Duration::from_millis(310), ANY);
        assert_eq!(became(&post, number), TYPED);
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// An input the screen does not show, as in the middle of a frame.
    fn unread() -> BoxReading {
        input(InputState::Unknown, None)
    }

    /// The draft of a paste of "first line\nsecond line", as its text, as the CLI's placeholder and
    /// with its first row scrolled out of the input.
    fn drafts_of_two_lines() -> [BoxReading; 3] {
        let mut scrolled = input(InputState::Draft, Some("second line"));
        scrolled.info.hidden = Some(HiddenRows { above: 1, below: 0 });
        [
            input(InputState::Draft, Some("first line\n  second line")),
            input(InputState::Draft, Some("[Pasted text #1 +1 lines]")),
            scrolled,
        ]
    }

    /// A typist with a message of `text` pasted into `terminal` at `start`, its number and what
    /// its send is told.
    fn pasted(
        post: &Arc<Messages>,
        terminal: &mut Terminal,
        text: &str,
        (start, deadline): (Instant, Instant),
    ) -> (Typist, u64, Told) {
        let mut typist = typist_for("fake", post);
        let (typing, number, told) = message_told(post, text, deadline);
        typist.deliver(typing);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        (typist, number, told)
    }

    #[test]
    fn guarded_submission_requires_literal_text_or_one_exact_placeholder() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let text = "first line\nsecond line";
        let (mut typist, number, _) = pasted(&post, &mut terminal, text, (start, deadline));
        typist.guard_waiting_deliveries();
        terminal.original_frame = true;
        let rule = typist.paste_rule().unwrap();
        let [_, placeholder, hidden] = drafts_of_two_lines();
        assert!(facade_rules::shows_paste_placeholder(
            rule,
            placeholder.draft.as_deref().unwrap(),
            text,
        ));
        assert!(hidden.draft_hidden().is_some());
        let mut at = start;
        for reading in [
            hidden,
            input(InputState::Draft, Some("first\nline\nsecond line")),
            input(InputState::Draft, Some("firstline\nsecond line")),
            input(InputState::Draft, Some("[Pasted text #1 +1 lines]x")),
            input(
                InputState::Draft,
                Some("[Pasted text #1 +1 lines]\n[Pasted text #2 +1 lines]"),
            ),
            input(InputState::Draft, Some("[Pasted text #1 +2 lines]")),
        ] {
            terminal.reading = reading;
            for _ in 0..2 {
                at += Duration::from_millis(400);
                terminal.step(&mut typist, at, ANY);
            }
            assert_eq!(terminal.write_all(), b"", "{:?}", terminal.reading);
            assert!(post.paste_messages(number).unwrap().draft.is_none());
        }
        assert!(typist.can_submit_original(&input(InputState::Draft, Some(text)), true, false));
        terminal.original_frame = false;
        terminal.reading = placeholder;
        at += Duration::from_millis(400);
        terminal.step(&mut typist, at, ANY);
        terminal.step(&mut typist, at + Duration::from_millis(400), ANY);
        assert!(terminal.write_all().is_empty());

        terminal.original_frame = true;
        terminal.submit_draft(&mut typist, at + Duration::from_millis(800));
    }

    #[test]
    fn cleanup_waits_for_a_real_caret_in_the_pasted_draft() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(2);
        let (mut typist, _, _) = pasted(&post, &mut terminal, "hello", (start, deadline));
        terminal.reading = BoxReading {
            draft_cursor: None,
            cursor_inferred: true,
            ..input(InputState::Draft, Some("hello"))
        };
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());

        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, deadline + Duration::from_millis(1), ANY);
        assert_eq!(terminal.write_all(), vec![0x7f; 6]);
    }

    #[test]
    fn a_clipped_paste_needs_a_live_unedited_frame_after_its_write() {
        for edited in [false, true] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let (mut typist, number, _) =
                pasted(&post, &mut terminal, "first line\nsecond line", times);
            terminal.reading = unread();
            terminal.reading.paste_tail = Some("second line".into());
            terminal.after_write = false;
            terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
            terminal.step(&mut typist, start + Duration::from_secs(2), ANY);
            assert!(
                terminal.write_all().is_empty(),
                "the old tail cannot submit"
            );

            if edited {
                typist.input_edited();
            }
            terminal.after_write = true;
            let shown = start + Duration::from_secs(3);
            terminal.step(&mut typist, shown, ANY);
            terminal.step(&mut typist, shown + Duration::from_millis(80), ANY);
            let expected: &[u8] = if edited { b"" } else { b"\r" };
            assert_eq!(terminal.write_all(), expected);
            assert!(
                typist.draft_proof.is_none(),
                "a clipped tail cannot be recovered"
            );
            assert_eq!(became(&post, number), PENDING);
        }
    }

    /// A CLI that redraws without a pause is read in the middle of a frame time and again, which
    /// says nothing of the draft it drew: the Enter goes once that has shown for the CLI's settle
    /// time, over a whole frame that shows it.
    #[test]
    fn a_message_gets_its_enter_while_its_cli_redraws_without_a_pause() {
        for own in drafts_of_two_lines() {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let (mut typist, number, _) =
                pasted(&post, &mut terminal, "first line\nsecond line", times);
            // Each frame comes in two pieces, and the next 20 ms after it.
            let shown = start + Duration::from_millis(200);
            let frames = [20, 40, 60, 80].map(Duration::from_millis);
            terminal.reading = own.clone();
            terminal.step(&mut typist, shown, ANY);
            for frame in frames {
                assert!(terminal.write_all().is_empty(), "{own:?} at {frame:?}");
                terminal.reading = unread();
                terminal.step(&mut typist, shown + frame, ANY);
                assert!(
                    terminal.write_all().is_empty(),
                    "no Enter goes while {own:?} is not read"
                );
                terminal.reading = own.clone();
                terminal.step(&mut typist, shown + frame + Duration::from_millis(1), ANY);
            }
            assert_eq!(terminal.write_all(), b"\r", "{own:?}");
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, shown + Duration::from_millis(90), ANY);
            assert_eq!(became(&post, number), TYPED);
        }
    }

    /// Anything else the input shows ends what its draft showed until then, also between two frames
    /// that are not read: its settle time starts again.
    #[test]
    fn another_draft_an_empty_input_or_a_question_restarts_a_message_s_settle_time() {
        for other in [
            input(InputState::Draft, Some("hello there!")),
            input(InputState::Draft, None),
            input(InputState::Usable, None),
            input(InputState::Interaction, None),
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let (mut typist, ..) = pasted(&post, &mut terminal, "hello there", times);
            let shown = start + Duration::from_millis(200);
            let own = input(InputState::Draft, Some("hello there"));
            for (at, reading) in [
                (0, own.clone()),
                (20, unread()),
                (40, other.clone()),
                (60, unread()),
                (70, own.clone()),
                (80, own.clone()),
                (149, own.clone()),
            ] {
                terminal.reading = reading;
                terminal.step(&mut typist, shown + Duration::from_millis(at), ANY);
                assert!(terminal.write_all().is_empty(), "{other:?} at {at} ms");
            }
            terminal.step(&mut typist, shown + Duration::from_millis(150), ANY);
            assert_eq!(terminal.write_all(), b"\r", "{other:?}");
        }
    }

    #[test]
    fn a_split_redraw_of_the_same_paste_marker_keeps_its_settle_time() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let (mut typist, number, _) = pasted(
            &post,
            &mut terminal,
            "message\n5\nof five",
            (start, deadline),
        );
        let rule = facade_rules::find("fake").unwrap().unwrap();
        let mut screen = facade_screen::Screen::new(120, 30, 0);
        let marker = "[Pasted text #5 +2 lines]";
        let (prefix, suffix) = marker.split_at(21);
        let redraw = format!("\x1b[H\x1b[J\x1b[28;1H❯ {prefix}");
        let finish = format!("{suffix}\x1b[30;1H  Enter to send\x1b[28;28H");

        screen.feed(redraw.as_bytes());
        screen.feed(finish.as_bytes());
        terminal.reading = facade_rules::read_box(&rule.input, &screen.view());
        assert_eq!(terminal.reading.draft.as_deref(), Some(marker));
        let shown = start + Duration::from_millis(200);
        terminal.step(&mut typist, shown, ANY);

        for ms in [20, 40, 60, 80] {
            screen.feed(redraw.as_bytes());
            terminal.reading = facade_rules::read_box(&rule.input, &screen.view());
            assert_eq!(terminal.reading.draft.as_deref(), Some(prefix));
            assert_eq!(terminal.reading.draft_cursor, Some((prefix.len(), 0)));
            let at = shown + Duration::from_millis(ms);
            terminal.step(&mut typist, at, ANY);
            assert!(terminal.write_all().is_empty());

            screen.feed(finish.as_bytes());
            terminal.reading = facade_rules::read_box(&rule.input, &screen.view());
            terminal.step(&mut typist, at + Duration::from_millis(1), ANY);
            if ms < 80 {
                assert!(terminal.write_all().is_empty());
            }
        }
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, shown + Duration::from_millis(90), ANY);
        assert_eq!(became(&post, number), TYPED);
    }

    /// A deadline in the middle of a frame waits for the frame, which shows whether the message is
    /// still in the input: it is erased there and withdrawn.
    #[test]
    fn a_deadline_in_the_middle_of_a_frame_waits_for_the_frame() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        for own in drafts_of_two_lines() {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let (mut typist, number, told) = pasted(
                &post,
                &mut terminal,
                "first line\nsecond line",
                (start, deadline),
            );
            terminal.reading = own.clone();
            terminal.step(&mut typist, deadline - Duration::from_millis(10), ANY);
            terminal.reading = unread();
            assert_eq!(
                terminal.step(&mut typist, deadline, ANY),
                Some(deadline + RESPONSE_GRACE)
            );
            assert_eq!(became(&post, number), PENDING, "{own:?}");
            terminal.reading = own.clone();
            terminal.step(&mut typist, deadline + Duration::from_millis(5), ANY);
            assert_eq!(
                terminal.write_all(),
                b"\x7f".repeat("first line\nsecond line ".len()),
                "{own:?}"
            );
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, deadline + Duration::from_millis(30), ANY);
            assert_eq!(
                withdrawn(&post, number, &told),
                failed(DeliveryFailure::Timeout, TextWritten::Full, false)
            );
        }
    }

    /// A message being erased stays its own through a half frame and a frame that shows it as it
    /// was: no Backspace goes twice, and it keeps the input until a frame shows it left.
    #[test]
    fn a_message_being_erased_stays_its_own_through_a_half_frame() {
        let own = || input(InputState::Draft, Some("hello"));
        let mut overdue = overdue("hello");
        assert!(overdue.at(0, unread()).is_empty());
        assert_eq!(overdue.at(100, own()), b"\x7f\x7f\x7f\x7f\x7f\x7f");
        assert!(overdue.at(350, unread()).is_empty());
        assert!(overdue.at(501, own()).is_empty(), "no Backspace goes twice");
        assert!(overdue.typist.occupies_input(), "the input still shows it");
        let next = overdue.at(600, input(InputState::Usable, None));
        assert_eq!(
            next, b"\x1b[200~the next \x1b[201~",
            "a frame showed it left"
        );
    }

    /// A menu before the deadline keeps the number of the placeholder the paste showed as: one of
    /// another paste of the same size is not erased.
    #[test]
    fn a_menu_before_the_deadline_keeps_the_placeholder_s_number() {
        let shown = |s| input(InputState::Draft, Some(s));
        let text = "first line\nsecond line";
        let mut overdue = overdue_as(text, shown("[Pasted text #3 +1 lines]"));
        overdue.terminal.reading = input(InputState::Interaction, None);
        let menu = overdue.deadline - Duration::from_millis(5);
        overdue.terminal.step(&mut overdue.typist, menu, ANY);
        assert!(overdue.terminal.write_all().is_empty());
        assert!(overdue.at(0, unread()).is_empty());
        let changed = overdue.at(501, shown("[Pasted text #4 +1 lines]"));
        assert!(changed.is_empty(), "another placeholder: {changed:?}");
    }

    /// A message keeps the input after its submission key until a whole frame shows the input
    /// empty. A menu, a question or an unread frame leaves its delivery pending.
    #[test]
    fn a_message_keeps_the_input_after_its_enter_until_a_frame_shows_it_empty() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let text = "first line\nsecond line";
        let (mut typist, number, _) = pasted(&post, &mut terminal, text, times);
        terminal.reading = input(InputState::Draft, Some(text));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let pressed = start + Duration::from_millis(280);
        terminal.step(&mut typist, pressed, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.after_write = false;
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, pressed, ANY);
        assert_eq!(became(&post, number), PENDING);
        terminal.after_write = true;
        let mut cropped = input(InputState::Draft, Some("first line"));
        cropped.info.hidden = Some(HiddenRows { above: 0, below: 1 });
        let menu = || input(InputState::Interaction, None);
        for (after, reading) in [
            (10, cropped),
            (100, menu()),
            (200, unread()),
            (5_000, menu()),
        ] {
            terminal.reading = reading;
            terminal.step(&mut typist, pressed + Duration::from_millis(after), ANY);
            assert_eq!(became(&post, number), PENDING);
            assert!(typist.occupies_input(), "{after} ms after its Enter");
        }
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, pressed + Duration::from_millis(5_100), ANY);
        assert_eq!(became(&post, number), TYPED);
        assert!(!typist.occupies_input());
    }

    /// A clear after Facade's Enter can empty the box without the CLI taking the message.
    #[test]
    fn a_persons_clear_after_the_submission_key_ends_the_receipt_unconfirmed() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", times);
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let pressed = start + Duration::from_millis(280);
        terminal.step(&mut typist, pressed, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, pressed, ANY);

        typist.input_edited();
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, pressed + Duration::from_secs(3), ANY);
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            ),
        );
        assert!(!typist.occupies_input());
    }

    /// MSG-37: a blank row needs a written Enter before it can increase the erase count.
    #[test]
    fn cleanup_counts_only_blank_rows_explained_by_written_enters() {
        let rule = facade_rules::find("muse").unwrap().unwrap();
        let mut draft = DraftCheck::new("message".into(), Instant::now(), Instant::now(), false);
        draft.first_enter_at_text_end = true;
        draft.shown = Some("message".into());
        let mut reading = input(InputState::Draft, Some("message"));
        reading.trailing_blank_rows = Some(2);

        assert_eq!(
            draft.added_final_line_breaks(&rule.paste, &reading, 1),
            None
        );
        assert_eq!(
            draft.added_final_line_breaks(&rule.paste, &reading, 2),
            Some(2)
        );
        reading.trailing_blank_rows = None;
        assert_eq!(
            draft.added_final_line_breaks(&rule.paste, &reading, 2),
            None
        );
    }

    /// The retry interval starts with the actual key write. Retries leave the original hold and
    /// deadline in place and stop after three submission keys.
    #[test]
    fn a_message_retries_its_unchanged_draft_at_most_twice() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", times);
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let first = start + Duration::from_millis(280);
        terminal.step(&mut typist, first, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, first, ANY);
        let hold = typist.paste_hold_until();
        for each in 1..=2 {
            let retry = first + Duration::from_millis(each * 600);
            terminal.step(&mut typist, retry - Duration::from_millis(1), ANY);
            assert!(terminal.write_all().is_empty());
            terminal.step(&mut typist, retry, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            terminal.step(&mut typist, retry, ANY);
            assert_eq!(typist.paste_hold_until(), hold);
            assert_eq!(became(&post, number), PENDING);
        }
        terminal.step(&mut typist, first + Duration::from_secs(3), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, first + Duration::from_secs(3), ANY);
        assert_eq!(became(&post, number), TYPED);
    }

    /// MSG-35, MSG-36, MSG-37: after Enter the draft shows a blank row that the reading cannot
    /// prove to be a line break, as Codex 0.174.0 drew one on a Windows console. Nothing removes
    /// it, the message is never recorded as delivered, and at the deadline the typist erases its
    /// own draft and the sender learns that its submission was not confirmed.
    #[test]
    fn an_unproved_blank_row_after_enter_fails_the_delivery_and_never_delivers_it() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let mut typist = typist_for("codex", &post);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let (typing, number) = message(&post, "hello", deadline);
        typist.deliver(typing);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        let mut reading = input(InputState::Draft, Some("hello"));
        reading.trailing_blank_rows = Some(0);
        terminal.reading = reading.clone();
        let entered = terminal.submit_draft(&mut typist, start + Duration::from_millis(200));
        terminal.step(&mut typist, entered, ANY);
        reading.trailing_blank_rows = None;
        terminal.reading = reading;
        let mut now = entered;
        while now + Duration::from_millis(100) < deadline {
            now += Duration::from_millis(100);
            terminal.step(&mut typist, now, ANY);
            let wrote = terminal.write_all();
            assert!(!wrote.contains(&0x7f), "nothing is removed: {wrote:?}");
            assert_eq!(became(&post, number), PENDING);
        }
        terminal.step(&mut typist, deadline, ANY);
        let erase = terminal.write_all();
        assert!(
            !erase.is_empty() && erase.iter().all(|&key| key == 0x7f),
            "{erase:?}"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, deadline + Duration::from_millis(20), ANY);
        let delivery = post.message(&format!("m{number}")).expect("kept").delivery;
        assert_eq!(
            (delivery.status, delivery.reason),
            (
                DeliveryStatus::Failure,
                Some(DeliveryFailure::SubmissionUnconfirmed)
            ),
            "{delivery:?}"
        );
    }

    /// MSG-36, MSG-54: a CLI whose rule sets no retry time, as Oh My Pi's, gets one Enter. Its
    /// draft stays as it was and no other Enter goes; at the deadline the typist erases its own
    /// draft (MSG-37) and the sender learns that the input still showed the message after Enter.
    #[test]
    fn a_rule_without_a_retry_time_presses_enter_once_and_says_the_draft_stayed() {
        let rule = facade_rules::find("omp").unwrap().unwrap();
        assert_eq!(rule.paste.retry_submit_time(), None);
        for windows in [false, true] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let mut typist = typist_for("omp", &post);
            typist.typing = facade_rules::key_records_typing_on(rule, windows);
            let start = Instant::now();
            let deadline = start + Duration::from_secs(30);
            let (typing, number) = message(&post, "hello", deadline);
            typist.deliver(typing);
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, start, ANY);
            assert!(
                terminal
                    .write_all()
                    .starts_with(&typed("\x1b[200~", typist.typing)),
                "windows {windows}"
            );
            terminal.step(&mut typist, start, ANY);
            terminal.reading = input(InputState::Draft, Some("hello"));
            let entered = terminal.submit_draft(&mut typist, start + Duration::from_millis(200));
            terminal.step(&mut typist, entered, ANY);
            let mut now = entered;
            while now + Duration::from_millis(100) < deadline {
                now += Duration::from_millis(100);
                terminal.step(&mut typist, now, ANY);
                let wrote = terminal.write_all();
                assert!(
                    wrote.is_empty(),
                    "{:?} after Enter: {wrote:?}",
                    now - entered
                );
                assert_eq!(became(&post, number), PENDING);
            }
            terminal.step(&mut typist, deadline, ANY);
            let erase = terminal.write_all();
            assert!(
                !erase.is_empty() && erase.iter().all(|&key| key == 0x7f),
                "{erase:?}"
            );
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, deadline + Duration::from_millis(20), ANY);
            let delivery = post.message(&format!("m{number}")).expect("kept").delivery;
            assert_eq!(
                (delivery.status, delivery.reason, delivery.seen),
                (
                    DeliveryStatus::Failure,
                    Some(DeliveryFailure::SubmissionUnconfirmed),
                    Some(DeliverySeen::DraftKept)
                ),
                "{delivery:?}"
            );
        }
    }

    fn qoder_after_first_enter(
        terminal: &mut Terminal,
        post: &Arc<Messages>,
    ) -> (Typist, u64, Instant, Instant) {
        let mut typist = typist_for("qoder", post);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let text = "hello @file";
        let (typing, number) = message(post, text, deadline);
        typist.deliver(typing);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Draft, Some(text));
        let first = terminal.submit_draft(&mut typist, start + Duration::from_millis(200));
        terminal.step(&mut typist, first, ANY);
        (typist, number, first, deadline)
    }

    #[test]
    fn qoder_msg_36_submits_once_and_msg_37_still_clears_a_proved_draft() {
        for fresh in [true, false] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let (mut typist, number, first, deadline) =
                qoder_after_first_enter(&mut terminal, &post);
            terminal.after_write = fresh;
            terminal.undrawn = !fresh;
            terminal.step(&mut typist, first + Duration::from_secs(2), ANY);
            assert!(terminal.write_all().is_empty(), "fresh frame: {fresh}");
            assert_eq!(became(&post, number), PENDING);
            terminal.step(&mut typist, deadline, ANY);
            let erase = terminal.write_all();
            assert!(!erase.is_empty() && erase.iter().all(|key| *key == 0x7f));
            terminal.after_write = true;
            terminal.undrawn = false;
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, deadline + Duration::from_millis(20), ANY);
            reported_unconfirmed(&post, number);
        }
    }

    #[test]
    fn qoder_msg_39_leaves_the_persons_draft_after_a_written_enter() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, first, deadline) = qoder_after_first_enter(&mut terminal, &post);
        typist.guard_waiting_deliveries();
        typist.input_edited();
        terminal.after_write = false;
        terminal.original_frame = false;
        terminal.undrawn = true;
        terminal.step(&mut typist, first + Duration::from_secs(2), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.after_write = true;
        terminal.undrawn = false;
        terminal.original_frame = true;
        terminal.reading = input(InputState::Draft, Some("xhello @file"));
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        reported_unconfirmed(&post, number);
    }

    /// After a key changes the draft, erase the complete changed text and wait for a fresh empty
    /// frame before restoring the original paste. The sender is still waiting for submission.
    #[test]
    fn a_changed_draft_is_erased_and_pasted_again_once() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello @file", times);
        terminal.reading = input(InputState::Draft, Some("hello @file"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let first = start + Duration::from_millis(280);
        terminal.step(&mut typist, first, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, first, ANY);
        let hold = typist.paste_hold_until();
        let changed = "hello src/longer-file";
        terminal.reading = BoxReading {
            line: row(changed, 2 + changed.len(), false).line,
            ..input(InputState::Draft, Some(changed))
        };
        let erase = first + Duration::from_millis(600);
        terminal.step(&mut typist, erase, ANY);
        assert_eq!(terminal.write_all(), vec![b'\x7f'; changed.len()]);
        assert_eq!(typist.paste_hold_until(), hold);

        terminal.after_write = false;
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, erase + Duration::from_millis(5), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.after_write = true;
        terminal.step(&mut typist, erase + Duration::from_millis(10), ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~hello @file \x1b[201~");
        assert_eq!(became(&post, number), PENDING);
        assert_eq!(typist.paste_hold_until(), hold);

        terminal.reading = input(InputState::Draft, Some("hello @file"));
        terminal.step(&mut typist, erase + Duration::from_millis(20), ANY);
        let second = erase + Duration::from_millis(100);
        terminal.step(&mut typist, second, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, second, ANY);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, second + Duration::from_millis(10), ANY);
        assert_eq!(became(&post, number), TYPED);
    }

    /// MSG-37. A replacement paste the CLI has not drawn yet is not released at the deadline by an
    /// empty reading from before it, and a waiting message stays pending. Once the replacement
    /// showed and got its Enter, an empty box releases the failed delivery as before.
    // MSG-57. After Enter, the draft is erased and pasted again only while it is still the message:
    // not over other text, and never over what a person typed.
    #[test]
    fn msg_57_only_the_messages_own_changed_draft_is_replaced() {
        for (changed, person, replaced) in [
            ("hello @\nsrc/path", false, true),
            // A draft that differs only by a line break counts as unchanged: Enter again (MSG-36).
            ("hello @\nfile", false, false),
            ("Press up to edit queued messages", false, false),
            ("@file", false, false),
            ("hello @file and more", true, false),
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let (mut typist, number, _) = pasted(&post, &mut terminal, "hello @file", times);
            terminal.reading = input(InputState::Draft, Some("hello @file"));
            terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
            let first = start + Duration::from_millis(280);
            terminal.step(&mut typist, first, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            terminal.step(&mut typist, first, ANY);
            if person {
                typist.input_edited();
            }
            let last = changed.rsplit('\n').next().unwrap();
            let mut line = row(changed.lines().next().unwrap(), 2, false).line.unwrap();
            // The caret ends the draft's last row.
            line.cursor = (2 + last.len(), line.row + changed.lines().count() - 1);
            terminal.reading = BoxReading {
                line: Some(line),
                ..input(InputState::Draft, Some(changed))
            };
            terminal.step(&mut typist, first + Duration::from_millis(600), ANY);
            let written = terminal.write_all();
            assert_eq!(
                written.contains(&0x7f),
                replaced,
                "{changed:?}: {written:?}"
            );
            assert!(!written.starts_with(b"\x1b[200~"), "{changed:?}");
            assert_eq!(became(&post, number), PENDING, "{changed:?}");
        }
    }

    // MSG-57. A paste placeholder that changed after Enter has no count of Backspaces: it is neither
    // erased nor pasted again, and the delivery ends at its deadline as unconfirmed.
    #[test]
    fn msg_57_a_changed_placeholder_is_not_replaced() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let mut typist = typist_for("claude", &post);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let text = "hello\nsecond\nthird";
        let (message, number, _) = message_told(&post, text, deadline);
        typist.deliver(message);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Draft, Some(text));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let first = start + Duration::from_millis(280);
        terminal.step(&mut typist, first, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, first, ANY);

        let placeholder = "[Pasted text #1 +2 lines]";
        terminal.reading = BoxReading {
            line: row(placeholder, 2 + placeholder.len(), false).line,
            ..input(InputState::Draft, Some(placeholder))
        };
        terminal.step(&mut typist, first + Duration::from_millis(600), ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), PENDING);
        terminal.step(&mut typist, deadline, ANY);
        terminal.step(&mut typist, deadline + RESPONSE_GRACE, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            )
        );
    }

    #[test]
    fn an_undrawn_replacement_paste_is_not_released_as_an_empty_box() {
        for drawn in [false, true] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(30);
            let (mut typist, number, _) =
                pasted(&post, &mut terminal, "hello @file", (start, deadline));
            terminal.reading = input(InputState::Draft, Some("hello @file"));
            terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
            let first = start + Duration::from_millis(280);
            terminal.step(&mut typist, first, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            terminal.step(&mut typist, first, ANY);
            let changed = "hello src/longer-file";
            terminal.reading = BoxReading {
                line: row(changed, 2 + changed.len(), false).line,
                ..input(InputState::Draft, Some(changed))
            };
            let erase = first + Duration::from_millis(600);
            terminal.step(&mut typist, erase, ANY);
            assert_eq!(terminal.write_all(), vec![b'\x7f'; changed.len()]);
            terminal.after_write = false;
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, erase + Duration::from_millis(5), ANY);
            terminal.after_write = true;
            terminal.step(&mut typist, erase + Duration::from_millis(10), ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~hello @file \x1b[201~");
            let (next, next_number) = message(&post, "next", deadline + Duration::from_secs(30));
            typist.deliver(next);
            let mut at = erase + Duration::from_millis(10);
            if drawn {
                terminal.reading = input(InputState::Draft, Some("hello @file"));
                terminal.step(&mut typist, erase + Duration::from_millis(20), ANY);
                let second = erase + Duration::from_millis(100);
                terminal.step(&mut typist, second, ANY);
                assert_eq!(terminal.write_all(), b"\r");
                terminal.step(&mut typist, second, ANY);
                at = second;
            }
            // From here the CLI draws nothing, and the box reads empty as it did before.
            terminal.after_write = false;
            terminal.reading = input(InputState::Usable, None);
            while at < deadline + Duration::from_secs(1) {
                at += Duration::from_millis(100);
                terminal.step(&mut typist, at, ANY);
            }
            let written = terminal.write_all();
            if drawn {
                assert_eq!(
                    became(&post, number),
                    failed(
                        DeliveryFailure::SubmissionUnconfirmed,
                        TextWritten::Full,
                        true
                    )
                );
                assert!(
                    written.starts_with(b"\x1b[200~next "),
                    "the drawn replacement is released: {written:?}"
                );
            } else {
                assert!(
                    written.is_empty(),
                    "nothing over the replacement: {written:?}"
                );
                assert!(typist.occupies_input());
                assert_eq!(became(&post, next_number), PENDING);
            }
        }
    }

    #[test]
    fn an_interaction_holds_the_tail_of_a_short_erase_write() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello @file", times);
        terminal.reading = input(InputState::Draft, Some("hello @file"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let submit = start + Duration::from_millis(280);
        terminal.step(&mut typist, submit, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, submit, ANY);

        let draft = "hello src/longer-file";
        terminal.reading = BoxReading {
            line: row(draft, 2 + draft.len(), false).line,
            ..input(InputState::Draft, Some(draft))
        };
        let erase = submit + Duration::from_millis(600);
        terminal.step(&mut typist, erase, ANY);
        let start_erase = terminal.written;
        assert_eq!(&terminal.queued[start_erase..], vec![b'\x7f'; draft.len()]);
        terminal.queued.truncate(start_erase + 2);
        assert_eq!(terminal.write_all(), b"\x7f\x7f");

        terminal.reading = input(InputState::Interaction, None);
        terminal.step_after(
            &mut typist,
            erase + Duration::from_millis(5),
            ANY,
            BoxWrites::ObserveOnly,
            None,
        );
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), PENDING);

        let (next, next_number) = message(&post, "next", times.1);
        typist.deliver(next);
        let late = erase + RESPONSE_GRACE + Duration::from_millis(1);
        terminal.step_after(&mut typist, late, ANY, BoxWrites::ObserveOnly, None);
        let receipt = failed(
            DeliveryFailure::SubmissionUnconfirmed,
            TextWritten::Full,
            true,
        );
        assert_eq!(became(&post, number), receipt);
        assert!(terminal.write_all().is_empty());

        let rest = &draft[..draft.len() - 2];
        terminal.reading = input(InputState::Draft, Some(rest));
        assert!(typist.owns_draft(&terminal.reading));
        terminal.step(&mut typist, late + Duration::from_millis(10), ANY);
        assert_eq!(terminal.write_all(), vec![b'\x7f'; rest.len()]);
        assert_eq!(became(&post, number), receipt);
        assert_eq!(became(&post, next_number), PENDING);
        terminal.step(&mut typist, late + Duration::from_millis(20), ANY);
        assert!(terminal.write_all().is_empty(), "the residual still shows");

        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, late + Duration::from_millis(30), ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~next \x1b[201~");
        assert_eq!(became(&post, number), receipt);
    }

    /// An Enter that reached the terminal is an input effect. A run that ends with the message
    /// still in its draft has taken no message.
    #[test]
    fn a_run_ending_with_its_message_still_in_the_input_reports_the_effects() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", times);
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let pressed = start + Duration::from_millis(280);
        terminal.step(&mut typist, pressed, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        typist.fail_all(terminal.written as u64, "a1 ended");
        assert_eq!(
            became(&post, number),
            failed(DeliveryFailure::Ended, TextWritten::Full, true),
        );
    }

    /// A single writer can recognize a live paste whose rendered draft lost or changed glyphs.
    #[test]
    fn a_paste_gets_its_enter_when_the_cli_draws_its_text_in_another_shape() {
        let mut missing = Vec::new();
        for (text, drawn) in [
            ("⚠️ ok", "⚠ ok"),
            ("✔️ ok", "✔ ok"),
            ("➡️ ok", "➡ ok"),
            ("❤️ ok", "❤ ok"),
            ("1️⃣ ok", "1⃣ ok"),
            ("👍🏽 ok", "👍 ok"),
            ("👩‍👩‍👧‍👦 ok", "👩‍ ok"),
            ("🧑🏿‍🚀 ok", "🧑 ok"),
            ("🏳️‍🌈 ok", "🏳️‍  ok"),
            ("e\u{301} n\u{303} ok", "é ñ ok"),
            ("a\u{200b}b\u{200d}c\u{2060}d\u{feff}e ok", "abcde ok"),
            ("שלום العربية ok", " ok ةيبرعلا םולש"),
            ("a\u{a0}b　c d\u{ad}e ok", "a b　c de ok"),
            ("क्\u{200d}ष ok", "क् ok"),
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let (mut typist, _, _) = pasted(&post, &mut terminal, text, times);
            terminal.reading = input(InputState::Draft, Some(drawn));
            terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
            terminal.step(&mut typist, start + Duration::from_millis(280), ANY);
            if terminal.write_all() != b"\r" {
                missing.push((text, drawn));
            }
        }
        assert!(
            missing.is_empty(),
            "no Enter over these drafts: {missing:?}"
        );
    }

    #[test]
    fn an_enter_is_never_repeated_over_the_draft_from_before_its_write() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", (start, deadline));
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let first = start + Duration::from_millis(280);
        terminal.step(&mut typist, first, ANY);
        assert_eq!(terminal.write_all(), b"\r");

        terminal.after_write = false;
        // The test rule does not say its CLI swallows keys without drawing (MSG-36).
        terminal.undrawn = true;
        terminal.step(&mut typist, first, ANY);
        let retry = first + Duration::from_millis(600);
        terminal.step(&mut typist, retry, ANY);
        assert!(
            terminal.write_all().is_empty(),
            "only the old frame is visible"
        );
        assert_eq!(became(&post, number), PENDING);

        terminal.after_write = true;
        terminal.step(&mut typist, retry, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\r",
            "the new frame shows the same draft"
        );
    }

    #[test]
    fn another_placeholder_cannot_authorize_an_erase() {
        for changed in ["[Pasted text #4 +1 lines]", "[Pasted text #4 +2 lines]"] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(30);
            let text = "first line\nsecond line";
            let (mut typist, ..) = pasted(&post, &mut terminal, text, (start, deadline));
            terminal.reading = input(InputState::Draft, Some("[Pasted text #3 +1 lines]"));
            terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
            let first = start + Duration::from_millis(280);
            terminal.step(&mut typist, first, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            terminal.step(&mut typist, first, ANY);

            terminal.reading = input(InputState::Interaction, None);
            terminal.step(&mut typist, first + Duration::from_millis(300), ANY);
            terminal.reading = BoxReading {
                line: row(changed, 2 + changed.len(), false).line,
                ..input(InputState::Draft, Some(changed))
            };
            terminal.step(&mut typist, first + Duration::from_millis(600), ANY);
            assert!(
                terminal.write_all().is_empty(),
                "{changed} is another paste"
            );
            terminal.step(&mut typist, deadline, ANY);
            assert!(
                terminal.write_all().is_empty(),
                "{changed} remains another paste"
            );
        }
    }

    #[test]
    fn a_live_display_variant_is_erased_at_the_deadline() {
        let text = "⚠️ ok";
        for (drawn, sent_enter) in [(text, true), ("⚠ ok", true), ("⚠ ok", false)] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let limit = if sent_enter { 500 } else { 240 };
            let deadline = start + Duration::from_millis(limit);
            let (mut typist, _, _) = pasted(&post, &mut terminal, text, (start, deadline));
            let rule = facade_rules::find("fake").unwrap().unwrap();
            let mut screen = facade_screen::Screen::new(80, 24, 0);
            screen.feed(format!("❯ {drawn} ").as_bytes());
            terminal.reading = facade_rules::read_box(&rule.input, &screen.view());
            assert_eq!(terminal.reading.draft.as_deref(), Some(drawn));
            terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
            if sent_enter {
                let first = start + Duration::from_millis(280);
                terminal.step(&mut typist, first, ANY);
                assert_eq!(terminal.write_all(), b"\r");
                terminal.step(&mut typist, first, ANY);
            }
            terminal.step(&mut typist, deadline, ANY);
            assert_eq!(
                terminal.write_all(),
                [0x7f; 5],
                "the box still shows {drawn}, enter={sent_enter}: {:?}",
                terminal.reading
            );
            terminal.reading = input(InputState::Usable, None);

            let next = deadline + Duration::from_millis(40);
            let (message, _, _) = message_told(&post, "next", next + Duration::from_secs(30));
            typist.deliver(message);
            terminal.step(&mut typist, next, ANY);
            terminal.step(&mut typist, next, ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~next \x1b[201~");
        }
    }

    #[cfg(windows)]
    fn console_end_keys(text: &str, padding: bool, output: &str, cols: u16) -> Vec<u8> {
        console_end_keys_from_parts(text, padding, &[output], cols)
    }

    #[cfg(windows)]
    fn console_end_keys_from_parts(
        text: &str,
        padding: bool,
        parts: &[&str],
        cols: u16,
    ) -> Vec<u8> {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let codex = facade_rules::find("codex").unwrap().unwrap();
        let mut typist = Typist::new(
            "a1",
            Some(codex),
            facade_rules::console_typing(codex),
            post.delivery_handle(),
        );
        let start = Instant::now();
        let (message, _, _) = message_told(&post, text, start + Duration::from_secs(30));
        typist.deliver(message);

        let rule = facade_rules::find("fake").unwrap().unwrap();
        let mut screen = facade_screen::Screen::new(cols, 24, 0);
        if padding {
            screen.feed("\u{276f}            \x1b[1;3H".as_bytes());
        } else {
            screen.feed("\u{276f} ".as_bytes());
        }
        terminal.reading = facade_rules::read_box(&rule.input, &screen.view());
        assert_eq!(terminal.reading.info.state, InputState::Usable);
        terminal.step(&mut typist, start, ANY);
        assert!(
            !terminal.write_all().is_empty(),
            "the console received the paste"
        );
        terminal.step(&mut typist, start, ANY);

        screen.observe_paint(true);
        for (index, output) in parts.iter().enumerate() {
            screen.feed(output.as_bytes());
            terminal.reading = facade_rules::read_box_for_screen(&rule.input, &screen, false);
            let first = start + Duration::from_secs(2 * index as u64 + 1);
            terminal.step(&mut typist, first, ANY);
            terminal.step(&mut typist, first + Duration::from_secs(1), ANY);
            if index + 1 < parts.len() {
                assert!(terminal.write_all().is_empty(), "the paste is still going");
            }
        }
        assert_eq!(terminal.reading.info.state, InputState::Draft);
        terminal.write_all()
    }

    #[cfg(windows)]
    #[test]
    fn a_complete_console_paste_can_end_in_unicode_space() {
        for space in [' ', '\u{a0}', '\u{3000}'] {
            let complete = format!("done{space}");
            assert_eq!(
                console_end_keys(&complete, false, &complete, 80),
                b"\r",
                "the CLI has painted the original trailing {space:?}"
            );
        }
        let text = "done\u{a0}";
        assert!(console_end_keys(text, false, "done", 80).is_empty());
        assert!(console_end_keys(text, true, "done\x1b[C", 80).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_console_paste_space_must_be_painted_after_its_last_glyph() {
        let body = "done \u{1f44d}";
        let text = "done \u{1f44d}\u{1f3fd}";
        let padding = "\x1b[1;10H \x1b[1;3H";
        let incomplete = format!("{body}\x1b[C");
        let combined = format!("{padding}{incomplete}");
        for parts in [&[combined.as_str()][..], &[padding, incomplete.as_str()]] {
            assert!(console_end_keys_from_parts(text, false, parts, 80).is_empty());
        }
        assert_eq!(
            console_end_keys(text, false, &format!("{body} "), 80),
            b"\r"
        );
        assert_eq!(
            console_end_keys_from_parts(text, false, &[body, " "], 80),
            b"\r"
        );
    }

    /// MSG-33: a message that ends in a line break goes into a Windows console without it and
    /// with a space after its last glyph, so that space ends the paste and a line break does not.
    #[cfg(windows)]
    #[test]
    fn msg_33_a_console_paste_without_its_final_line_break_ends_at_its_space() {
        let body = "done \u{1f44d}";
        let text = "done \u{1f44d}\u{1f3fd}\n";
        let early = "\r\n\x1b[1;3H";
        let incomplete = format!("{body}\x1b[2;1H");
        let combined = format!("{early}{incomplete}");
        for parts in [&[combined.as_str()][..], &[early, incomplete.as_str()]] {
            assert!(console_end_keys_from_parts(text, false, parts, 80).is_empty());
        }
        assert!(console_end_keys(text, false, &format!("{body}\r\n"), 80).is_empty());
        assert!(console_end_keys_from_parts(text, false, &[body, "\r\n"], 80).is_empty());
        assert_eq!(
            console_end_keys(text, false, &format!("{body} "), 80),
            b"\r"
        );
        assert_eq!(
            console_end_keys_from_parts(text, false, &[body, " "], 80),
            b"\r"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_console_paste_cannot_use_a_space_drawn_before_its_write() {
        let text = "done \u{1f44d}\u{1f3fd}";
        assert!(console_end_keys(text, false, "done \u{1f44d}\x1b[C", 80).is_empty());
        assert!(console_end_keys(text, true, "done \u{1f44d}\x1b[C", 80).is_empty());
        assert_eq!(console_end_keys(text, true, "done \u{1f44d} ", 80), b"\r");
    }

    #[cfg(windows)]
    #[test]
    fn the_space_completing_a_console_paste_can_wrap() {
        let text = "done \u{2764}\u{fe0f}";
        assert!(console_end_keys(text, false, "done \u{2764}\x1b[2;2H", 8).is_empty());
        assert_eq!(console_end_keys(text, false, "done \u{2764} ", 8), b"\r");
        assert_eq!(console_end_keys(text, false, "done \u{2764} ", 9), b"\r");
    }

    /// MSG-33: a drawn final line break cannot complete a Windows console paste, as a message
    /// that ends in one goes without it; the space typed after its last glyph can.
    #[cfg(windows)]
    #[test]
    fn msg_33_a_drawn_final_line_break_cannot_complete_a_console_paste() {
        let text = "done \u{1f44d}\u{1f3fd}\n";
        assert!(console_end_keys(text, false, "done \u{1f44d}\x1b[2;1H", 80).is_empty());
        assert!(console_end_keys(text, false, "done \u{1f44d}\r\n", 80).is_empty());
        assert_eq!(console_end_keys(text, false, "done \u{1f44d} ", 80), b"\r");
    }

    #[cfg(windows)]
    #[test]
    fn a_new_space_can_complete_a_paste_with_an_invisible_final_character() {
        let text = "done\u{200b}";
        assert!(console_end_keys(text, false, "done", 80).is_empty());
        assert_eq!(console_end_keys(text, false, "done ", 80), b"\r");

        let text = "done \u{200b}";
        assert!(console_end_keys(text, false, "done ", 80).is_empty());
        assert_eq!(console_end_keys(text, false, "done  ", 80), b"\r");
    }

    #[cfg(windows)]
    #[test]
    fn a_console_paste_can_show_its_end_after_a_changed_glyph() {
        let cases = [
            ("👍🏽 ok more ok", "👍 ok", "👍 ok more ok"),
            ("👍🏽 go then 👍 go", "👍 go", "👍 go then 👍 go"),
            (
                "sent 👍🏽 ok. This part has to follow 👍 ok.",
                "sent 👍 ok.",
                "sent 👍 ok. This part has to follow 👍 ok.",
            ),
            ("done 👍🏽", "done 👍", "done 👍🏽"),
            ("done ⚠️", "done ⚠", "done ⚠️"),
            ("done 👍🏽", "done 👍", "done 👍 "),
            ("done ❤️", "done ❤", "done ❤ "),
            ("👩‍👩‍👧‍👦 ok", "👩‍", "👩‍ ok"),
            ("🧑🏿‍🚀 ok", "🧑", "🧑 ok"),
            ("a\u{200b}b\u{200d}c\u{2060}d\u{feff}e ok", "ab", "abcde ok"),
            ("a\u{a0}b　c d\u{ad}e ok", "a b", "a b　c de ok"),
        ];
        for name in ["codex", "muse", "opencode"] {
            let rule = facade_rules::find(name).unwrap().unwrap();
            for (text, prefix, drawn) in cases {
                let post = test_messages();
                let mut terminal = Terminal::default();
                let mut typist = Typist::new(
                    "a1",
                    Some(rule),
                    facade_rules::console_typing(rule),
                    post.delivery_handle(),
                );
                let start = Instant::now();
                let (message, number, _) =
                    message_told(&post, text, start + Duration::from_secs(30));
                typist.deliver(message);
                terminal.reading = input(InputState::Usable, None);
                terminal.step(&mut typist, start, ANY);
                assert!(!terminal.write_all().is_empty(), "{name}");
                terminal.step(&mut typist, start, ANY);

                terminal.reading = input(InputState::Draft, Some(prefix));
                terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
                terminal.step(&mut typist, start + Duration::from_secs(2), ANY);
                assert!(
                    terminal.write_all().is_empty(),
                    "{name}: {prefix:?} is only a prefix"
                );

                terminal.reading = if drawn.ends_with(' ') {
                    let rule = facade_rules::find("fake").unwrap().unwrap();
                    let read = |frame: &str| {
                        let mut screen = facade_screen::Screen::new(80, 24, 0);
                        screen.observe_paint(true);
                        screen.feed(format!("❯ {frame}").as_bytes());
                        facade_rules::read_box_for_screen(&rule.input, &screen, false)
                    };
                    terminal.reading = read(&format!("{prefix}\x1b[C"));
                    assert!(
                        terminal
                            .reading
                            .paste_drawing
                            .is_some_and(|drawing| drawing.final_spaces == 0)
                    );
                    terminal.step(&mut typist, start + Duration::from_secs(3), ANY);
                    terminal.step(&mut typist, start + Duration::from_secs(4), ANY);
                    assert!(
                        terminal.write_all().is_empty(),
                        "{name}: cursor motion alone"
                    );
                    let reading = read(drawn);
                    assert!(
                        reading
                            .paste_drawing
                            .is_some_and(|drawing| drawing.final_spaces == 1),
                        "{reading:?}"
                    );
                    assert_eq!(reading.draft.as_deref(), Some(prefix));
                    reading
                } else {
                    input(InputState::Draft, Some(drawn))
                };
                terminal.step(&mut typist, start + Duration::from_secs(5), ANY);
                terminal.step(&mut typist, start + Duration::from_secs(6), ANY);
                assert_eq!(
                    terminal.write_all(),
                    b"\r",
                    "{name}: {drawn:?} shows the end"
                );
                assert_eq!(became(&post, number), PENDING);
            }
        }
    }

    #[test]
    fn a_changed_draft_can_be_replaced_without_permission_to_repeat_enter() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let mut typist = typist_for("muse", &post);
        let start = Instant::now();
        let text = "hello @file";
        let (message, number, _) = message_told(&post, text, start + Duration::from_secs(30));
        typist.deliver(message);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Draft, Some(text));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        let first = start + Duration::from_secs(1);
        terminal.step(&mut typist, first, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, first, ANY);

        let changed = "hello src/path";
        terminal.reading = BoxReading {
            line: row(changed, 2 + changed.len(), false).line,
            ..input(InputState::Draft, Some(changed))
        };
        terminal.step(&mut typist, first + Duration::from_millis(800), ANY);
        assert_eq!(terminal.write_all(), vec![b'\x7f'; changed.len()]);
        assert_eq!(became(&post, number), PENDING);
    }

    #[test]
    fn restoring_the_same_text_after_an_edit_does_not_authorize_an_enter() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let text = "hello";
        let (mut typist, _, _) = pasted(&post, &mut terminal, text, times);
        terminal.reading = input(InputState::Draft, Some(text));
        terminal.step(&mut typist, start + Duration::from_millis(10), ANY);
        typist.input_edited();
        terminal.reading = input(InputState::Draft, Some("hellox"));
        terminal.step(&mut typist, start + Duration::from_millis(30), ANY);
        terminal.reading = input(InputState::Draft, Some(text));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        terminal.step(&mut typist, start + Duration::from_millis(280), ANY);
        let keys = terminal.write_all();
        assert!(keys.is_empty());
    }

    /// A message past its deadline, and what its send is told.
    struct Overdue {
        post: Arc<Messages>,
        typist: Typist,
        terminal: Terminal,
        number: u64,
        told: Told,
        deadline: Instant,
    }

    /// A message of `text` whose draft shows until its deadline, with another one behind it.
    fn overdue(text: &str) -> Overdue {
        overdue_as(text, input(InputState::Draft, Some(text)))
    }

    #[test]
    fn a_placeholder_read_while_settling_keeps_its_number_through_a_menu() {
        let shown = |s| input(InputState::Draft, Some(s));
        let mut overdue = overdue_as(
            "first line\nsecond line",
            shown("[Pasted text #3 +1 lines]"),
        );
        overdue.terminal.reading = input(InputState::Interaction, None);
        overdue.terminal.step(
            &mut overdue.typist,
            overdue.deadline - Duration::from_millis(5),
            ANY,
        );
        assert!(overdue.terminal.write_all().is_empty());
        let other = shown("[Pasted text #4 +1 lines]");
        overdue.terminal.reading = other.clone();
        overdue.terminal.step(
            &mut overdue.typist,
            overdue.deadline - Duration::from_millis(1),
            ANY,
        );
        assert!(overdue.terminal.write_all().is_empty());
        assert!(
            overdue.at(0, other).is_empty(),
            "the other number cannot authorize a key"
        );
    }

    #[test]
    fn a_row_that_may_be_a_draft_or_a_hint_cannot_end_cleanup() {
        let mut overdue = overdue("hello");
        assert!(overdue.at(0, unread()).is_empty());
        assert!(overdue.at(100, row("hint or draft", 2, true)).is_empty());
        assert_eq!(
            overdue.at(501, input(InputState::Draft, Some("hello"))),
            b"\x7f\x7f\x7f\x7f\x7f\x7f",
            "the ambiguous row did not resolve who owns the draft"
        );
    }

    /// As [`overdue`], its draft shown as `own`.
    fn overdue_as(text: &str, own: BoxReading) -> Overdue {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, told) = pasted(&post, &mut terminal, text, (start, deadline));
        let (next, _) = message(&post, "the next", deadline + Duration::from_secs(30));
        typist.deliver(next);
        terminal.reading = own;
        terminal.step(&mut typist, deadline - Duration::from_millis(10), ANY);
        Overdue {
            post,
            typist,
            terminal,
            number,
            told,
            deadline,
        }
    }

    impl Overdue {
        /// The input reads `reading` at `after` milliseconds past the deadline. Returns what goes
        /// into it then.
        fn at(&mut self, after: u64, reading: BoxReading) -> Vec<u8> {
            let at = self.deadline + Duration::from_millis(after);
            self.terminal.reading = reading;
            self.terminal.step(&mut self.typist, at, ANY);
            self.terminal.write_all()
        }

        /// A key of the person's goes into the input.
        fn person_types(&mut self) {
            self.typist.input_edited();
        }

        /// How its send was told it ended, if it was.
        fn receipt(&self) -> Option<Became> {
            let message = match self.told.borrow().clone()? {
                crate::messages::Settled::Kept(message)
                | crate::messages::Settled::Withdrawn(message) => message,
                other => panic!("{other:?}"),
            };
            let delivery = message.delivery;
            Some((
                delivery.status,
                delivery.reason,
                delivery.text_written,
                delivery.enter_written,
                delivery.delivered_via,
            ))
        }
    }

    const UNCLEARED: Became = (
        DeliveryStatus::Failure,
        Some(DeliveryFailure::SubmissionUnconfirmed),
        TextWritten::Full,
        Some(false),
        None,
    );

    /// A frame that comes after the receipt still has the message erased, and the one behind it
    /// goes into the empty input. Its receipt says once what was known by then.
    #[test]
    fn a_message_is_erased_by_a_frame_that_comes_after_its_receipt() {
        let own = || input(InputState::Draft, Some("hello"));
        // The typist looked while nothing showed, and the post had to end the delivery itself.
        for post_ends_it in [false, true] {
            let mut overdue = overdue("hello");
            assert!(overdue.at(0, unread()).is_empty());
            assert_eq!(overdue.receipt(), None);
            if post_ends_it {
                let post = overdue.post.clone();
                post.settle(&[overdue.number], Outcome::UNCONFIRMED);
                assert_eq!(overdue.receipt(), Some(NOT_KNOWN));
            } else {
                assert!(overdue.at(250, unread()).is_empty());
                assert_eq!(overdue.receipt(), Some(UNCLEARED));
                assert!(overdue.at(500, unread()).is_empty());
            }
            assert_eq!(overdue.at(501, own()), b"\x7f".repeat("hello ".len()));
            assert!(overdue.at(510, own()).is_empty(), "it is erased once");
            assert!(overdue.at(520, unread()).is_empty());
            let empty = || input(InputState::Usable, None);
            let mut written = overdue.at(530, empty());
            written.extend(overdue.at(530, empty()));
            assert_eq!(written, b"\x1b[200~the next \x1b[201~");
            let told = if post_ends_it { NOT_KNOWN } else { UNCLEARED };
            assert_eq!(overdue.receipt(), Some(told), "its receipt stays");
        }
    }

    /// MSG-23, MSG-37 and MSG-39. If the first paste never showed in a readable frame, no
    /// cleanup keys go while the input is unknown. Once a complete frame returns, a person's
    /// edits still protect their draft.
    #[test]
    fn unreadable_paste_cleanup_waits_for_its_own_draft() {
        for edited in [false, true] {
            let mut overdue = overdue_as("wrapped message", unread());
            let (blocked, number, told) = message_told(
                &overdue.post,
                "still blocked",
                overdue.deadline + Duration::from_secs(1),
            );
            overdue.typist.deliver(blocked);
            assert!(overdue.at(0, unread()).is_empty());
            assert_eq!(overdue.receipt(), Some(UNCLEARED));
            assert!(overdue.at(1_001, unread()).is_empty());
            assert_eq!(
                withdrawn(&overdue.post, number, &told),
                failed(DeliveryFailure::InputUnknown, TextWritten::None, false)
            );

            let draft = if edited {
                overdue.person_types();
                "wrapped message and the person's text"
            } else {
                "wrapped\nmessage"
            };
            let keys = overdue.at(2_000, input(InputState::Draft, Some(draft)));
            let cleanup = if edited {
                Vec::new()
            } else {
                vec![0x7f; "wrapped message ".len()]
            };
            assert_eq!(keys, cleanup, "{draft}");

            let mut later = overdue.at(2_001, input(InputState::Usable, None));
            later.extend(overdue.at(2_002, input(InputState::Usable, None)));
            assert_eq!(later, b"\x1b[200~the next \x1b[201~");
        }
    }

    /// Nothing is erased that the person typed into, or that the input no longer shows as the
    /// message alone; the message behind it waits for the empty input.
    #[test]
    fn a_frame_after_the_deadline_erases_the_message_alone() {
        let own = || input(InputState::Draft, Some("hello"));
        let paste = b"\x1b[200~the next \x1b[201~";
        for looked in [&[0_u64][..], &[0, 250], &[0, 250, 500]] {
            // The person typed after the deadline.
            let mut overdue = overdue("hello");
            assert!(overdue.at(0, unread()).is_empty());
            overdue.person_types();
            for after in &looked[1..] {
                assert!(overdue.at(*after, unread()).is_empty());
            }
            assert!(overdue.at(501, own()).is_empty(), "{looked:?}");
            assert_eq!(overdue.receipt(), Some(UNCLEARED), "{looked:?}");
            let empty = input(InputState::Usable, None);
            let mut written = overdue.at(600, input(InputState::Draft, Some("hello!")));
            written.extend(overdue.at(700, empty.clone()));
            written.extend(overdue.at(701, empty));
            assert_eq!(written, paste, "{looked:?}");
        }
        for other in [
            input(InputState::Draft, Some("hello, and mine")),
            input(InputState::Usable, None),
        ] {
            for looked in [&[0_u64][..], &[0, 250], &[0, 250, 500]] {
                let mut overdue = overdue("hello");
                for after in looked {
                    assert!(overdue.at(*after, unread()).is_empty());
                }
                let mut written = overdue.at(501, other.clone());
                written.extend(overdue.at(502, input(InputState::Usable, None)));
                written.extend(overdue.at(503, input(InputState::Usable, None)));
                assert_eq!(written, paste, "{other:?} after {looked:?}");
                assert_eq!(overdue.receipt(), Some(UNCLEARED), "{other:?} {looked:?}");
            }
        }
        // A question in place of the input shows neither.
        let mut overdue = overdue("hello");
        assert!(overdue.at(0, unread()).is_empty());
        assert!(overdue.at(250, unread()).is_empty());
        assert!(
            overdue
                .at(501, input(InputState::Interaction, None))
                .is_empty()
        );
        assert_eq!(overdue.at(900, own()), b"\x7f".repeat("hello ".len()));
    }

    /// A person can submit the whole message after editing and restoring its text.
    #[test]
    fn a_person_can_submit_a_draft_after_restoring_its_text() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", times);
        typist.input_edited();
        let shown = start + Duration::from_millis(200);
        terminal.reading = input(InputState::Draft, Some("hello!"));
        terminal.step(&mut typist, shown - Duration::from_millis(50), ANY);
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, shown, ANY);
        terminal.step(&mut typist, shown + Duration::from_millis(79), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.step(&mut typist, shown + Duration::from_millis(80), ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), PENDING);
        let over = terminal.reading.clone();
        terminal.reading = input(InputState::Usable, None);
        let taken = shown + Duration::from_millis(90);
        terminal.step_after(&mut typist, taken, ANY, BoxWrites::ObserveOnly, Some(&over));
        assert_eq!(became(&post, number), TYPED);
        assert!(terminal.write_all().is_empty());
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// A placeholder stands for any paste of its size: in an input somebody edited it is not known to
    /// be the message's, and gets no Enter.
    #[test]
    fn a_placeholder_in_an_input_somebody_edited_gets_no_enter() {
        for edited in [false, true] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let text = "first line\nsecond line";
            let (mut typist, number, _) = pasted(&post, &mut terminal, text, times);
            if edited {
                typist.input_edited();
            }
            terminal.reading = input(InputState::Draft, Some("[Pasted text #1 +1 lines]"));
            for at in [200, 280, 400] {
                terminal.step(&mut typist, start + Duration::from_millis(at), ANY);
            }
            assert_eq!(terminal.write_all().is_empty(), edited);
            assert_eq!(became(&post, number), PENDING);
        }
    }

    /// A person's Enter over a draft that shows exactly the message delivers it once the CLI took
    /// it, and the next message goes in.
    #[test]
    fn a_person_s_enter_over_the_whole_message_delivers_it() {
        for over in ["hello there", "hello\n  there"] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(30);
            let (mut typist, number, _) =
                pasted(&post, &mut terminal, "hello there", (start, deadline));
            let (next, _) = message(&post, "the next", deadline);
            typist.deliver(next);
            let over = input(InputState::Draft, Some(over));
            terminal.reading = over.clone();
            typist.input_edited();
            let sent = start + Duration::from_millis(200);
            terminal.step(&mut typist, sent, ANY);
            assert_eq!(became(&post, number), PENDING);
            terminal.reading = input(InputState::Usable, None);
            let waits = BoxWrites::ObserveOnly;
            let taken = sent + Duration::from_millis(20);
            terminal.step_after(&mut typist, taken, ANY, waits, Some(&over));
            assert_eq!(became(&post, number), TYPED, "{over:?}");
            assert!(terminal.write_all().is_empty());
            terminal.step(&mut typist, taken, ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~the next \x1b[201~");
        }
    }

    /// The person's Enter over a visibly different or incomplete draft leaves the message
    /// unconfirmed and the next one goes in.
    #[test]
    fn a_person_s_enter_over_a_nonmatching_draft_leaves_it_unconfirmed() {
        let mut scrolled = input(InputState::Draft, Some("second line, and mine"));
        scrolled.info.hidden = Some(HiddenRows { above: 1, below: 0 });
        for over in [
            input(InputState::Draft, Some("first line\nsecond")),
            input(InputState::Draft, Some("first line\nsecond line, and mine")),
            input(
                InputState::Draft,
                Some("[Pasted text #1 +1 lines] and mine"),
            ),
            scrolled,
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(30);
            let (mut typist, number, _) = pasted(
                &post,
                &mut terminal,
                "first line\nsecond line",
                (start, deadline),
            );
            let (next, _) = message(&post, "the next", deadline);
            typist.deliver(next);
            terminal.reading = over.clone();
            typist.input_edited();
            let sent = start + Duration::from_millis(200);
            terminal.step(&mut typist, sent, ANY);
            terminal.reading = input(InputState::Usable, None);
            for after in [20, 99] {
                let at = sent + Duration::from_millis(after);
                terminal.step_after(&mut typist, at, ANY, BoxWrites::Allowed, Some(&over));
                assert_eq!(became(&post, number), PENDING, "{over:?}");
            }
            let at = sent + Duration::from_millis(100);
            terminal.step_after(&mut typist, at, ANY, BoxWrites::Allowed, Some(&over));
            assert_eq!(
                became(&post, number),
                failed(
                    DeliveryFailure::SubmissionUnconfirmed,
                    TextWritten::Full,
                    false
                ),
                "{over:?}"
            );
            terminal.step(&mut typist, at, ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~the next \x1b[201~");
        }
    }

    /// A message somebody takes out of the input ends once the input has stayed empty for the CLI's
    /// settle time, and the next one goes in. A question in its place, or a screen without the
    /// input, is no empty input.
    #[test]
    fn a_message_somebody_takes_out_of_the_input_ends_once_that_stays_empty() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", (start, deadline));
        let (next, _) = message(&post, "the next", deadline);
        typist.deliver(next);
        for (at, reading) in [
            // The CLI has not drawn it yet.
            (200, input(InputState::Usable, None)),
            (900, input(InputState::Usable, None)),
            (1000, input(InputState::Draft, Some("hello"))),
            (1010, input(InputState::Usable, None)),
            (1050, input(InputState::Interaction, None)),
            (1500, input(InputState::Interaction, None)),
            (1600, unread()),
            (2100, unread()),
            (2200, input(InputState::Usable, None)),
            (2279, input(InputState::Usable, None)),
        ] {
            terminal.reading = reading;
            terminal.step(&mut typist, start + Duration::from_millis(at), ANY);
            assert_eq!(became(&post, number), PENDING, "at {at} ms");
            assert!(terminal.write_all().is_empty(), "at {at} ms");
        }
        let ended = start + Duration::from_millis(2280);
        terminal.step(&mut typist, ended, ANY);
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                false
            )
        );
        terminal.step(&mut typist, ended, ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~the next \x1b[201~");
    }

    /// A message's submission key goes once its own draft has shown for the CLI's settle time: no
    /// other pause follows its paste.
    #[test]
    fn a_message_gets_its_enter_once_its_draft_showed_for_the_settle_time() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, _, _) = pasted(&post, &mut terminal, "hello", times);
        terminal.reading = input(InputState::Draft, Some("hello"));
        let shown = start + Duration::from_millis(1);
        terminal.step(&mut typist, shown, ANY);
        assert!(
            terminal.write_all().is_empty(),
            "its draft has not stayed yet"
        );
        terminal.step(&mut typist, shown + Duration::from_millis(80), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\r",
            "its settle time is all it waits"
        );
    }

    /// Keys wait for a message until it left the input, and no longer than a slow CLI takes.
    #[test]
    fn keys_wait_for_a_message_until_it_left_the_input() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let own = input(InputState::Draft, Some("hello"));
        let until = start + Duration::from_millis(80) + SLOWEST_DRAW;
        for slow in [false, true] {
            let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", times);
            assert_eq!(typist.paste_hold_until(), Some(until));
            terminal.reading = own.clone();
            terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
            assert_eq!(typist.paste_hold_until(), Some(until));
            let pressed = start + Duration::from_millis(280);
            terminal.step(&mut typist, pressed, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            assert_eq!(typist.paste_hold_until(), Some(until));
            let until = start + Duration::from_millis(290) + SLOWEST_DRAW;
            // The CLI has the Enter and draws its frames before it takes the message.
            for (at, reading) in [(290, own.clone()), (300, unread()), (310, own.clone())] {
                terminal.reading = reading;
                terminal.step(&mut typist, start + Duration::from_millis(at), ANY);
                assert_eq!(became(&post, number), PENDING);
                assert!(typist.pasting());
                assert_eq!(typist.paste_hold_until(), Some(until));
            }
            let left = if slow {
                // At the bound the keys go, and the input stays the message's while it shows it.
                terminal.reading = unread();
                terminal.step(&mut typist, until, ANY);
                assert_eq!(typist.paste_hold_until(), Some(until));
                assert!(typist.occupies_input());
                until + Duration::from_millis(10)
            } else {
                start + Duration::from_millis(320)
            };
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, left, ANY);
            assert_eq!(became(&post, number), TYPED);
            assert_eq!(typist.paste_hold_until(), None);
            assert!(!typist.busy());
        }
    }

    /// The CLI gets its own time to draw the empty input, starting when the key reaches it.
    #[test]
    fn a_message_holds_keys_after_its_enter_for_the_clis_draw_time() {
        let post = test_messages();
        let mut typist = typist_for("claude", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, _) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~hello \x1b[201~");
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, start + Duration::from_millis(200), ANY);
        terminal.step(&mut typist, start + Duration::from_millis(280), ANY);
        terminal.step(&mut typist, start + Duration::from_millis(310), ANY);
        assert_eq!(terminal.write_all(), b"\r");
        let written = start + Duration::from_millis(350);
        terminal.step(&mut typist, written, ANY);
        let until = written + Duration::from_millis(1147);
        assert_eq!(typist.paste_hold_until(), Some(until));
        terminal.reading = unread();
        terminal.step(&mut typist, until, ANY);
        assert_eq!(typist.paste_hold_until(), Some(until));
        assert!(typist.occupies_input());
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, until + Duration::from_millis(10), ANY);
        assert_eq!(typist.paste_hold_until(), None);
    }

    /// While someone else's keys go first, a message neither goes into the input nor is submitted or
    /// erased there. With a usable box, it times out at its deadline.
    #[test]
    fn a_message_waits_while_somebody_else_s_keys_go_first() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let waits = BoxWrites::ObserveOnly;
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let (typing, number, told) = message_told(&post, "hello", deadline);
        typist.deliver(typing);
        terminal.step_after(&mut typist, start, ANY, waits, None);
        terminal.step_after(&mut typist, deadline, ANY, waits, None);
        assert!(terminal.write_all().is_empty());
        assert_eq!(
            withdrawn(&post, number, &told),
            failed(DeliveryFailure::Timeout, TextWritten::None, false)
        );

        let times = (start, start + Duration::from_secs(30));
        let (mut typist, ..) = pasted(&post, &mut terminal, "hello", times);
        terminal.reading = input(InputState::Draft, Some("hello"));
        for at in [200, 280, 400] {
            let at = start + Duration::from_millis(at);
            terminal.step_after(&mut typist, at, ANY, waits, None);
            assert!(terminal.write_all().is_empty());
        }
        terminal.step(&mut typist, start + Duration::from_millis(401), ANY);
        assert_eq!(terminal.write_all(), b"\r");
    }

    /// What a person typed into is theirs to erase: a message they typed into stays at its deadline.
    #[test]
    fn a_message_somebody_typed_into_is_not_erased_at_its_deadline() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", (start, deadline));
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, deadline - Duration::from_millis(10), ANY);
        typist.input_edited();
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                false
            )
        );
    }

    /// A placeholder of another number stands for another paste of the same size: nothing of it is
    /// erased, whether it shows before the receipt or after it.
    #[test]
    fn a_placeholder_of_another_paste_is_not_erased() {
        let placeholder = |number: u8| {
            let shown = format!("[Pasted text #{number} +1 lines]");
            input(InputState::Draft, Some(&shown))
        };
        for looked in [&[][..], &[0_u64], &[0, 250, 500]] {
            let mut overdue = overdue_as("first line\nsecond line", placeholder(3));
            for after in looked {
                assert!(overdue.at(*after, unread()).is_empty());
            }
            let late = if looked.len() > 1 { 501 } else { 5 };
            assert!(overdue.at(late, placeholder(4)).is_empty(), "{looked:?}");
            let empty = || input(InputState::Usable, None);
            let mut written = overdue.at(600, empty());
            written.extend(overdue.at(600, empty()));
            assert_eq!(written, b"\x1b[200~the next \x1b[201~", "{looked:?}");
            assert_eq!(overdue.receipt(), Some(UNCLEARED), "{looked:?}");
        }
    }

    /// A menu or question over the message, before its receipt or after it, hides the message: it is
    /// erased once it shows again.
    #[test]
    fn a_message_behind_a_question_is_erased_once_it_shows_again() {
        let own = || input(InputState::Draft, Some("hello"));
        let menu = || input(InputState::Interaction, None);
        for looked in [
            &[(0, menu())][..],
            &[(0, unread()), (100, menu())],
            &[(0, unread()), (100, menu()), (250, menu())],
            &[(0, unread()), (250, unread()), (300, menu())],
        ] {
            let mut overdue = overdue("hello");
            for (after, reading) in looked {
                assert!(overdue.at(*after, reading.clone()).is_empty(), "{looked:?}");
            }
            assert_eq!(
                overdue.at(501, own()),
                b"\x7f".repeat("hello ".len()),
                "{looked:?}"
            );
            let empty = || input(InputState::Usable, None);
            let mut written = overdue.at(510, empty());
            written.extend(overdue.at(510, empty()));
            assert_eq!(written, b"\x1b[200~the next \x1b[201~", "{looked:?}");
            let receipt = overdue.receipt().expect("a receipt");
            assert_eq!(receipt.0, DeliveryStatus::Failure, "{looked:?}");
        }
    }

    /// A paste an earlier daemon began, which Claude shows as it showed the older header, is known
    /// and erased after its receipt too, and the message behind it goes in.
    #[test]
    fn a_recovered_paste_with_an_old_typed_prefix_is_erased_after_its_receipt() {
        let own = || {
            input(
                InputState::Draft,
                Some("📨 Message [Pasted text #1 +2 lines]"),
            )
        };
        for shown_before in [false, true] {
            let post = test_messages();
            let mut typist = typist_for("claude", &post);
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(10);
            let text = "📨 Message m1 from command line\nhello\nworld";
            let (typing, number, told) = message_told(&post, text, deadline);
            post.delivery_handle().begin_paste(&[number], None);
            typist.finish_paste(vec![typing], None, save_draft(&post, number, &own()));
            let (next, _) = message(&post, "the next", deadline + Duration::from_secs(30));
            typist.deliver(next);
            if shown_before {
                terminal.reading = own();
                terminal.step_after(
                    &mut typist,
                    deadline - Duration::from_millis(10),
                    ANY,
                    BoxWrites::ObserveOnly,
                    None,
                );
            }
            let mut overdue = Overdue {
                post,
                typist,
                terminal,
                number,
                told,
                deadline,
            };
            for after in [0, 250, 500] {
                assert!(overdue.at(after, unread()).is_empty());
            }
            assert_eq!(overdue.receipt(), Some(NOT_KNOWN), "{}", overdue.number);
            assert_eq!(
                overdue.at(501, own()),
                b"\x7f".repeat(text.chars().count()),
                "shown before: {shown_before}"
            );
            let empty = || input(InputState::Usable, None);
            let mut written = overdue.at(510, empty());
            written.extend(overdue.at(510, empty()));
            assert_eq!(written, b"\x1b[200~the next \x1b[201~");
            assert_eq!(overdue.receipt(), Some(NOT_KNOWN), "its receipt stays");
        }
    }

    #[tokio::test]
    async fn a_notice_can_be_read_once_after_its_expired_paste_is_cleared() {
        use crate::messages::{InboxRead, InboxSelection, Settled, tests};

        let (post, store) = tests::messages();
        let notice = facade_base::model::message::Message {
            from: facade_base::model::message::FACADE.into(),
            ..tests::message(0, "a1")
        };
        let (notice, told) = tests::post_new(&post, notice);
        let number = crate::messages::number(&notice);
        let deadline = Instant::now();
        let typing = MessageTyping::new(
            notice.text.clone(),
            number,
            deadline,
            Submission {
                text: notice.text.clone(),
                sender: Sender::person(),
            },
        );
        let deliveries = post.delivery_handle();
        assert_eq!(deliveries.begin_paste(&[number], None), Some(vec![number]));
        let draft = fake_draft(4, &notice.text);
        let mut typist = typist_for("fake", &post);
        typist.finish_paste(vec![typing], None, save_draft(&post, number, &draft));

        let mut terminal = Terminal {
            reading: unread(),
            ..Terminal::default()
        };
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), NOT_KNOWN);
        let original_receipt = told.borrow().clone().unwrap();

        async fn read(post: &Messages) -> Vec<facade_base::model::message::Message> {
            post.read_inbox(
                "a1",
                false,
                InboxRead::default(),
                crate::Cancel::default(),
                |page, _: Option<()>| {
                    Ok(InboxSelection::ready(
                        page.messages.len(),
                        page.messages.clone(),
                    ))
                },
            )
            .await
            .unwrap()
        }
        assert!(
            read(&post).await.is_empty(),
            "the draft may still be submitted"
        );

        // A fresh copy of the owned draft arrives after the receipt has already settled.
        let redrawn = deadline + Duration::from_secs(1);
        terminal.reading = draft;
        terminal.step(&mut typist, redrawn, ANY);
        assert_eq!(terminal.queued, vec![0x7f; notice.text.len()]);
        assert!(
            read(&post).await.is_empty(),
            "queuing erase does not clear the draft"
        );
        assert!(typist.before_write(0, terminal.queued.len()));
        terminal.write_all();
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, redrawn + Duration::from_millis(10), ANY);
        assert!(terminal.write_all().is_empty(), "no second paste or Enter");

        let reopened = Messages::new(store.message_table(), store.test_machine_id());
        let taken = read(&reopened).await;
        assert_eq!(
            taken.len(),
            1,
            "the cleared notice must return to the unread inbox"
        );
        assert_eq!(taken[0].message_id, notice.message_id);
        assert_eq!(taken[0].text, notice.text);
        assert_eq!(
            delivered_via(&reopened, number),
            Some(DeliveredVia::ReadByRecipient),
        );
        assert!(
            read(&reopened).await.is_empty(),
            "the inbox delivers it once"
        );
        assert!(matches!(
            (original_receipt, told.borrow().as_ref()),
            (Settled::Kept(before), Some(Settled::Kept(after))) if &before == after
        ));
    }

    /// A deadline in the middle of a frame waits for none once the person typed: the message is
    /// theirs to submit or erase.
    #[test]
    fn a_deadline_waits_for_no_frame_once_the_person_typed() {
        let mut overdue = overdue("hello");
        overdue.person_types();
        assert!(overdue.at(0, unread()).is_empty());
        assert_eq!(overdue.receipt(), Some(UNCLEARED));
    }

    /// An input whose first row shows `text` with the cursor at `column`: a hint or a draft where
    /// it is `unsure`.
    fn row(text: &str, column: usize, unsure: bool) -> BoxReading {
        BoxReading {
            line: Some(InputLine {
                row: 1,
                start: 2,
                cells: text
                    .chars()
                    .map(|c| LineCell {
                        text: c.into(),
                        dim: false,
                        colored: false,
                    })
                    .collect(),
                rest: false,
                cut: false,
                cursor: (column, 1),
            }),
            unsure,
            ..unread()
        }
    }

    /// A typist that typed the space of its probe at `start`, where the input shows "Try it".
    fn probing(post: &Arc<Messages>, terminal: &mut Terminal, start: Instant) -> Typist {
        let mut typist = typist_for("claude", post);
        let (typing, _) = message(post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.reading = row("Try it", 2, true);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(terminal.write_all(), b" ");
        terminal.step(&mut typist, start, ANY);
        typist
    }

    /// MSG-29, MSG-31. Only the blank at an issued probe's Space is held.
    #[test]
    fn a_probe_waits_for_its_written_space_without_holding_other_empty_boxes() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let mut typist = typist_for("omp", &post);
        let (typing, _) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.reading = row("Try it", 2, true);
        terminal.step(&mut typist, start, ANY);

        let mut space = row("", 3, false);
        space.info.state = InputState::Usable;
        let state = |typist: &Typist, reading| typist.recall(reading).info.state;
        assert_eq!(state(&typist, space.clone()), InputState::Usable);
        assert_eq!(terminal.write_all(), b" ");
        terminal.step(&mut typist, start, ANY);
        assert_eq!(state(&typist, space.clone()), InputState::Unknown);
        assert_eq!(state(&typist, moved(space.clone(), 1)), InputState::Usable);
        let mut restored = space.clone();
        restored.line.as_mut().unwrap().cursor.0 -= 1;
        assert_eq!(state(&typist, restored), InputState::Usable);
        typist.others_write();
        assert_eq!(state(&typist, space), InputState::Usable);
    }

    /// A probe compares whole frames alone: one that the CLI is still drawing takes no part in it.
    #[test]
    fn a_probe_of_a_cli_that_redraws_without_a_pause_takes_its_space_back() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let mut typist = probing(&post, &mut terminal, start);
        let mut wake = Some(start + probe::PROBE_READ);
        // Every other look falls into the middle of a frame.
        for (whole, key) in [
            (row(" ", 3, false), &b"\x7f"[..]),
            (row("Try it", 2, true), b"\x1b[200~hello \x1b[201~"),
        ] {
            let mut written = Vec::new();
            for look in 0..20 {
                terminal.reading = if look % 2 == 0 {
                    unread()
                } else {
                    whole.clone()
                };
                wake = terminal.step(&mut typist, wake.expect("it looks again"), ANY);
                written = terminal.write_all();
                if !written.is_empty() {
                    break;
                }
            }
            assert_eq!(
                String::from_utf8_lossy(&written),
                String::from_utf8_lossy(key)
            );
        }
    }

    /// A probe that runs out of time with an unfinished frame presses nothing over what an earlier
    /// frame showed. A later complete frame that shows its space lets it take the space back.
    #[test]
    fn a_probe_presses_no_key_over_what_an_earlier_frame_showed() {
        let space = || row(" ", 3, false);
        let menu = input(InputState::Interaction, None);
        let gone = row("other", 7, false);
        for (last, key) in [
            (space(), &b"\x7f"[..]),
            (menu, b""),
            (gone, b""),
            (unread(), b""),
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let mut typist = probing(&post, &mut terminal, start);
            let deadline = typist.probing.as_ref().unwrap().echo_deadline();
            terminal.reading = space();
            terminal.step(&mut typist, deadline - PROBE_READ, ANY);
            assert!(terminal.write_all().is_empty());
            terminal.reading = unread();
            terminal.step(&mut typist, deadline, ANY);
            assert!(
                terminal.write_all().is_empty(),
                "the earlier space is not proof"
            );
            assert!(!typist.probing());

            let later = deadline + Duration::from_millis(40);
            terminal.reading = last;
            let mut written = Vec::new();
            let mut wake = Some(later);
            for _ in 0..5 {
                wake = terminal.step(&mut typist, wake.unwrap_or(later), ANY);
                written.extend(terminal.write_all());
            }
            assert_eq!(written, key);
        }
    }

    /// A slow CLI draws the probe space after its echo budget, as Qoder did while its
    /// SessionStart hook ran: the space is taken back, the row is found a hint and the waiting
    /// message goes in.
    #[test]
    fn a_probe_takes_back_a_space_that_shows_after_its_deadline_and_delivers() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let mut typist = probing(&post, &mut terminal, start);
        let deadline = typist.probing.as_ref().unwrap().echo_deadline();
        let hint = row("Try it", 2, true);
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert!(!typist.probing());

        let echoed = deadline + Duration::from_secs(5);
        terminal.reading = row(" ", 3, false);
        let mut wake = terminal.step(&mut typist, echoed, ANY);
        let mut written = terminal.write_all();
        for _ in 0..10 {
            if !written.is_empty() {
                break;
            }
            wake = terminal.step(&mut typist, wake.expect("it reads again"), ANY);
            written = terminal.write_all();
        }
        assert_eq!(written, b"\x7f", "the late space is taken back");

        terminal.reading = hint.clone();
        let mut pasted = Vec::new();
        for _ in 0..20 {
            let at = wake.unwrap_or(echoed + Duration::from_secs(1));
            wake = terminal.step(&mut typist, at, ANY);
            pasted.extend(terminal.write_all());
            if !pasted.is_empty() {
                break;
            }
        }
        assert!(!typist.probing());
        assert_eq!(
            typist.probed.get(&hint.line.unwrap().cells),
            Some(&ProbeVerdict::Hint)
        );
        assert!(
            String::from_utf8_lossy(&pasted).contains("hello"),
            "the message goes in: {:?}",
            String::from_utf8_lossy(&pasted)
        );
    }

    /// Keys that go in after a probe space, the person's or a call's, may sit before or after it
    /// once it shows: a late space is then left as it is, whether the keys went in while the probe
    /// waited or after it gave up.
    #[test]
    fn a_late_probe_space_after_other_keys_gets_no_backspace() {
        for during in [true, false] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let mut typist = probing(&post, &mut terminal, start);
            let deadline = typist.probing.as_ref().unwrap().echo_deadline();
            if during {
                typist.others_write();
                // The person's key still takes priority while its output is pending.
                terminal.step_after(&mut typist, deadline, ANY, BoxWrites::ObserveOnly, None);
            } else {
                terminal.step(&mut typist, deadline, ANY);
            }
            assert!(!typist.probing());
            if !during {
                typist.others_write();
            }
            terminal.reading = row(" ", 3, false);
            let mut wake = Some(deadline + Duration::from_secs(1));
            for _ in 0..10 {
                let at = wake.unwrap_or(deadline + Duration::from_secs(2));
                wake = terminal.step(&mut typist, at, ANY);
                assert!(
                    terminal.write_all().is_empty(),
                    "during the probe: {during}"
                );
            }
            assert!(!typist.probing());
        }
    }

    /// `reading` with its input `by` rows further down, as output above it pushes it.
    fn moved(mut reading: BoxReading, by: usize) -> BoxReading {
        if let Some(line) = &mut reading.line {
            line.row += by;
            line.cursor.1 += by;
        }
        reading
    }

    /// Output above the input pushes it down while a probe waits, as Kiro's turn did: a complete
    /// frame that draws the same input on its new row is followed, the space shows there and is
    /// taken back, the hint drawn there again ends the probe and the message goes in. A redraw
    /// that shows other text there, such as a person's, is not followed, and the space on the new
    /// row gets no key.
    #[test]
    fn a_probe_follows_its_input_down_the_screen() {
        for typed in [false, true] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let mut typist = probing(&post, &mut terminal, start);
            let hint = row("Try it", 2, true);
            terminal.reading = moved(
                match typed {
                    false => hint.clone(),
                    true => row("Try it, said a person", 2, true),
                },
                6,
            );
            terminal.step(&mut typist, start + PROBE_READ, ANY);
            assert!(terminal.write_all().is_empty());
            terminal.reading = moved(row(" ", 3, false), 6);
            let mut wake = Some(start + PROBE_READ * 2);
            let mut written = Vec::new();
            for _ in 0..80 {
                let at = wake.unwrap_or(start + Duration::from_secs(10));
                wake = terminal.step(&mut typist, at, ANY);
                written.extend(terminal.write_all());
                if !written.is_empty() {
                    break;
                }
            }
            if typed {
                assert!(
                    written.is_empty(),
                    "{:?}",
                    String::from_utf8_lossy(&written)
                );
                assert!(!typist.probing());
                continue;
            }
            assert_eq!(written, b"\x7f", "the space is taken back on the new row");

            terminal.reading = moved(hint.clone(), 6);
            let mut pasted = Vec::new();
            for _ in 0..40 {
                let at = wake.unwrap_or(start + Duration::from_secs(5));
                wake = terminal.step(&mut typist, at, ANY);
                pasted.extend(terminal.write_all());
                if !pasted.is_empty() {
                    break;
                }
            }
            assert_eq!(
                typist.probed.get(&hint.line.as_ref().unwrap().cells),
                Some(&ProbeVerdict::Hint)
            );
            assert!(
                String::from_utf8_lossy(&pasted).contains("hello"),
                "the message goes in: {:?}",
                String::from_utf8_lossy(&pasted)
            );
        }
    }

    /// A probe space that never shows gets no Backspace, and no later message presses another
    /// space: the CLI may have taken it without drawing it. The row reads unknown.
    #[test]
    fn a_probe_space_that_never_shows_gets_no_key_from_later_messages() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let mut typist = probing(&post, &mut terminal, start);
        let deadline = typist.probing.as_ref().unwrap().echo_deadline();
        terminal.step(&mut typist, deadline, ANY);
        assert!(!typist.probing());
        let now = deadline + Duration::from_secs(1);
        let (next, _) = message(&post, "next", now + Duration::from_secs(30));
        typist.deliver(next);
        for later in [0, 1, 10, 25] {
            terminal.step(&mut typist, now + Duration::from_secs(later), ANY);
            assert!(terminal.write_all().is_empty(), "no second space");
        }
        assert!(!typist.probing());
        assert_eq!(
            typist.recall(row("Try it", 2, true)).info.state,
            InputState::Unknown
        );
    }

    /// A run's start prompt goes first, ahead of every waiting message.
    #[test]
    fn a_start_prompt_goes_before_the_messages_waiting_and_in_a_paste_of_its_own() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("held")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (first, first_number) = message(&post, "first", start + Duration::from_secs(30));
        let (second, second_number) = message(&post, "second", start + Duration::from_secs(30));
        typist.deliver(first);
        terminal.step(&mut typist, start, ANY);
        typist.deliver(second);
        terminal.step(&mut typist, start + Duration::from_millis(500), ANY);
        let (posted, _) =
            crate::messages::tests::post_new(&post, crate::messages::tests::message(0, "a1"));
        let prompt_number = crate::messages::number(&posted);
        let said = Submission {
            text: "fix it".into(),
            sender: Sender::person(),
        };
        typist.deliver_first(MessageTyping::start_prompt(
            "fix it".into(),
            prompt_number,
            start + Duration::from_secs(30),
            said,
        ));
        let (third, third_number) = message(&post, "third", start + Duration::from_secs(30));
        typist.deliver(third);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~fix it\x1b[201~",
            "the prompt alone, first"
        );
        terminal.step(&mut typist, start + Duration::from_millis(1010), ANY);
        terminal.reading = input(InputState::Draft, Some("fix it"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(2), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(3), ANY);
        assert_eq!(became(&post, prompt_number), TYPED);
        assert_eq!(
            typist.take_submitted().map(|said| said.text),
            Some("fix it".into())
        );
        terminal.step(&mut typist, start + Duration::from_millis(3200), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~first \x1b[201~",
            "the first of the waiting messages follows"
        );
        for number in [first_number, second_number, third_number] {
            assert_eq!(became(&post, number), PENDING);
        }
    }

    /// A message fails at its deadline, saying what held the input, with nothing typed.
    #[test]
    fn a_message_fails_at_its_deadline_saying_what_held_the_input() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let post = test_messages();
        for (state, draft, reason) in [
            (InputState::Draft, Some("hold"), DeliveryFailure::InputDraft),
            (
                InputState::Interaction,
                None,
                DeliveryFailure::InputInteraction,
            ),
            (InputState::Unknown, None, DeliveryFailure::InputUnknown),
        ] {
            let mut typist = typist_for("fake", &post);
            let mut terminal = Terminal::default();
            let (typing, number, told) = message_told(&post, "hello", deadline);
            typist.deliver(typing);
            terminal.reading = input(state, draft);
            assert_eq!(
                terminal.step(&mut typist, deadline - Duration::from_millis(100), ANY),
                Some(deadline)
            );
            assert_eq!(became(&post, number), PENDING);
            terminal.step(&mut typist, deadline, ANY);
            assert!(terminal.write_all().is_empty());
            assert_eq!(
                withdrawn(&post, number, &told),
                failed(reason, TextWritten::None, false),
                "{state:?}"
            );
        }
    }

    /// MSG-54: a message that failed because the input read unknown says why it read so, and the
    /// typist notes it for its actor's warning.
    #[test]
    fn an_unrecognized_input_s_failure_says_what_facade_saw() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let post = test_messages();
        for (cause, seen) in [
            (UnknownCause::Redrawing, DeliverySeen::Redrawing),
            (UnknownCause::Starting, DeliverySeen::CliStarting),
            (UnknownCause::NoCursor, DeliverySeen::NoCursor),
            (UnknownCause::HintOrDraft, DeliverySeen::HintOrDraft),
            (UnknownCause::Layout, DeliverySeen::UnknownLayout),
        ] {
            let mut typist = typist_for("fake", &post);
            let mut terminal = Terminal::default();
            let (typing, number, told) = message_told(&post, "hello", deadline);
            typist.deliver(typing);
            terminal.reading = input(InputState::Unknown, None);
            terminal.reading.unknown_cause = Some(cause);
            terminal.step(&mut typist, deadline - Duration::from_millis(100), ANY);
            assert!(typist.take_failures().is_empty());
            terminal.step(&mut typist, deadline, ANY);
            assert!(terminal.write_all().is_empty());
            let Some(crate::messages::Settled::Withdrawn(message)) = told.borrow().clone() else {
                panic!("#m{number}'s send was told nothing");
            };
            assert_eq!(
                (message.delivery.reason, message.delivery.seen),
                (Some(DeliveryFailure::InputUnknown), Some(seen)),
                "{cause:?}"
            );
            let failures = typist.take_failures();
            assert_eq!(failures.len(), 1, "{cause:?}");
            assert_eq!(
                failures[0].line("a1", "no cursor", "fake", Some((1, 7))),
                format!(
                    "#a1 m{number} to #a1 failed (input_unknown): no cursor; cli fake; \
                     screen a1/1.log record 7"
                )
            );
        }
    }

    #[test]
    fn a_message_read_before_its_paste_is_never_typed() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hold")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            post.read("a1", &Default::default()).unwrap().messages.len(),
            1,
            "a read takes it before its paste"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(
            delivered_via(&post, number),
            Some(DeliveredVia::ReadByRecipient),
            "its read answered its sender"
        );
        assert!(!typist.busy() && typist.held_bytes() == 0);

        // A read that takes it at the last moment, while the typist reads the input before its
        // paste.
        let mut typist = typist_for("fake", &post);
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        let read_by_the_agent = || {
            post.read("a1", &Default::default()).unwrap();
            InputObservation {
                original_frame: false,
                untouched_paste: false,
                current: input(InputState::Usable, None),
                native_wait: None,
                waits_for_frame: false,
                draft_after_menu: false,
                can_probe: true,
                submitted: None,
                after_write: true,
                undrawn_since_write: false,
                empty_after_write: None,
                awaiting_after_interaction: false,
            }
        };
        assert!(
            typist
                .step(start, 0, 0, ANY, BoxWrites::Allowed, &read_by_the_agent)
                .write
                .is_empty()
        );
        assert_eq!(
            delivered_via(&post, number),
            Some(DeliveredVia::ReadByRecipient)
        );
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// Calls go before messages waiting for the input, so keys can answer a menu a message waits
    /// on. While a message's text is in the input, nothing else is typed until it is confirmed.
    #[test]
    fn calls_go_before_waiting_messages_and_wait_for_one_in_the_input() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Interaction, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, number) = message(&post, "note", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        let (keys, mut pressed) = Typing::keys(&names(&["Down", "Enter"])).unwrap();
        typist.push(keys);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[B\r",
            "the keys answer the menu while the message waits"
        );
        terminal.step(&mut typist, start, ANY);
        assert_eq!(pressed.try_recv(), Ok(Ok(())));
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~note \x1b[201~");
        let (text, mut typed) = Typing::text("later".into(), false, Sender::person()).unwrap();
        typist.push(text);
        terminal.step(&mut typist, start + Duration::from_secs(2), ANY);
        assert!(
            terminal.write_all().is_empty(),
            "the call waits while the message's text is in the input"
        );
        terminal.reading = input(InputState::Draft, Some("note"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(3), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        let now = start + Duration::from_secs(4);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(became(&post, number), TYPED);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~later\x1b[201~",
            "then the call goes"
        );
        terminal.step(&mut typist, now, ANY);
        assert_eq!(typed.try_recv(), Ok(Ok(())));
    }

    #[test]
    fn waiting_messages_each_get_their_own_paste_and_enter() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hold")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (first, first_number) = message(&post, "first", start + Duration::from_secs(30));
        let (second, second_number) = message(&post, "second", start + Duration::from_secs(30));
        typist.deliver(first);
        terminal.step(&mut typist, start, ANY);
        typist.deliver(second);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~first \x1b[201~",
            "the first message uses the input alone"
        );
        terminal.step(&mut typist, start + Duration::from_millis(1010), ANY);
        terminal.reading = input(InputState::Draft, Some("first"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(2), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, start + Duration::from_secs(3), ANY);
        assert_eq!(became(&post, first_number), PENDING);
        assert_eq!(became(&post, second_number), PENDING);
        assert!(typist.take_submitted().is_none());
        terminal.step(&mut typist, start + Duration::from_secs(3), ANY);
        assert!(
            terminal.write_all().is_empty(),
            "the second waits for empty input"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(4), ANY);
        assert_eq!(became(&post, first_number), TYPED);
        assert_eq!(typist.take_submitted().unwrap().text, "first");
        terminal.step(&mut typist, start + Duration::from_secs(4), ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~second \x1b[201~");
        terminal.step(&mut typist, start + Duration::from_millis(4010), ANY);
        terminal.reading = input(InputState::Draft, Some("second"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(5), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(
            (became(&post, first_number), became(&post, second_number)),
            (TYPED, TYPED)
        );
        let said = typist.take_submitted().expect("the messages were said");
        assert_eq!(
            (said.text.as_str(), said.sender.from.as_str()),
            ("second", "a2"),
            "the last of them is what was said last"
        );
    }

    /// Waiting messages go in the order they were sent, regardless of when they reached the typist.
    #[test]
    fn messages_go_in_the_order_they_were_sent() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hold")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (first, _) = message(&post, "first", start + Duration::from_secs(30));
        let (second, _) = message(&post, "second", start + Duration::from_secs(30));
        typist.deliver(second);
        typist.deliver(first);
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~first \x1b[201~");
    }

    #[test]
    fn claude_gets_the_header_and_body_in_one_paste() {
        let post = test_messages();
        let mut typist = typist_for("claude", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, number) = message(
            &post,
            "📨 Message m5 from command line\nhi",
            start + Duration::from_secs(30),
        );
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            terminal.write_all(),
            "\x1b[200~📨 Message m5 from command line\rhi \x1b[201~".as_bytes()
        );
        terminal.step(&mut typist, start + Duration::from_millis(10), ANY);
        terminal.reading = input(InputState::Draft, Some("[Pasted text #1 +1 lines]"));
        terminal.submit_draft(&mut typist, start + Duration::from_secs(1));
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(2), ANY);
        assert_eq!(became(&post, number), TYPED);
    }

    /// A paste that never shows its draft fails. A complete empty frame after Enter settles
    /// delivery once.
    #[test]
    fn a_paste_with_no_visible_draft_fails_and_a_written_enter_settles_once() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let (typing, number) = message(&post, "hello", deadline);
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        terminal.write_all();
        terminal.step(&mut typist, start + Duration::from_millis(10), ANY);
        terminal.step(&mut typist, deadline, ANY);
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                false
            ),
            "its own draft never showed"
        );
        let second_deadline = deadline + Duration::from_secs(1);
        let (second, number_behind, told) = message_told(&post, "behind", second_deadline);
        typist.deliver(second);
        let wake = terminal.step(&mut typist, deadline, ANY);
        assert_eq!(wake, Some(second_deadline));
        assert!(
            terminal.write_all().is_empty(),
            "the old empty box admits no paste"
        );
        terminal.step(&mut typist, second_deadline, ANY);
        assert_eq!(
            withdrawn(&post, number_behind, &told),
            failed(DeliveryFailure::Timeout, TextWritten::None, false)
        );
        terminal.reading = input(InputState::Draft, Some("hello"));
        terminal.step(&mut typist, second_deadline, ANY);
        assert_eq!(terminal.write_all(), b"\x7f\x7f\x7f\x7f\x7f\x7f");
        assert!(!typist.pasting() && typist.held_bytes() == 0);

        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let (typing, number) = message(&post, "hello", deadline);
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        terminal.write_all();
        terminal.step(&mut typist, start + Duration::from_millis(10), ANY);
        terminal.reading = input(InputState::Draft, Some("hello"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(1), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, wake + Duration::from_secs(1), ANY);
        assert_eq!(became(&post, number), TYPED);
        terminal.step(&mut typist, deadline, ANY);
        assert!(
            terminal.write_all().is_empty(),
            "Enter is never sent a second time"
        );
        assert_eq!(became(&post, number), TYPED);
    }

    /// No Enter goes at or after a message's deadline: a draft that first shows just before it gets
    /// none, as its settle time would end after it. Its draft is removed and it is withdrawn.
    #[test]
    fn no_enter_goes_at_or_after_a_message_s_deadline() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let (typing, number, told) = message_told(&post, "hello", deadline);
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        terminal.write_all();
        terminal.step(&mut typist, start + Duration::from_millis(10), ANY);
        // A CLI busy with its turn draws the paste 10 ms before the deadline.
        terminal.reading = input(InputState::Draft, Some("hello"));
        assert_eq!(
            terminal.step(&mut typist, deadline - Duration::from_millis(10), ANY),
            Some(deadline),
            "it wakes at the deadline, not after"
        );
        terminal.step(&mut typist, deadline, ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x7f\x7f\x7f\x7f\x7f\x7f",
            "only its own draft is erased"
        );
        assert_eq!(
            became(&post, number),
            PENDING,
            "the withdrawal awaits the redraw"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, deadline + Duration::from_millis(10), ANY);
        assert_eq!(
            withdrawn(&post, number, &told),
            failed(DeliveryFailure::Timeout, TextWritten::Full, false)
        );
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// A first message of 633 characters, as long as the one Codex took slowly while 75 agents
    /// started. Like a sentence, it ends with a character that no part of it ends with.
    fn long_message() -> String {
        let mut text: String = (0..632)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        text.push('.');
        text
    }

    /// The deadline the typist holds its paste to.
    fn paste_deadline(typist: &Typist) -> Option<Instant> {
        typist.batch.as_ref().and_then(Batch::deadline)
    }

    /// Whether the typist ended the paste at its deadline: it clears the draft, or settled it.
    fn ended_at_deadline(typist: &Typist, post: &Messages, number: u64) -> bool {
        let clearing = typist
            .batch
            .as_ref()
            .is_some_and(|batch| matches!(batch.phase, DeliveryPhase::Clearing(_)));
        clearing || became(post, number) != PENDING
    }

    /// MSG-34. Codex folds console keys into its placeholder as it takes them, so on a Windows
    /// console the placeholder that counted the paste without its trailing space can grow into the
    /// one that also counts the space, and the grown one gets the Enter. A paste without console
    /// typing keeps the placeholder it showed first, so a changed one gets none.
    #[test]
    fn msg_34_only_a_console_paste_s_placeholder_can_grow() {
        let mut entered = Vec::new();
        for console in [true, false] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let mut typist = if console {
                console_pasted(&post, &mut terminal, "hello\nworld", times).0
            } else {
                let mut typist = typist_for("codex", &post);
                let (typing, _) = message(&post, "hello\nworld", times.1);
                typist.deliver(typing);
                terminal.reading = input(InputState::Usable, None);
                terminal.step(&mut typist, start, ANY);
                assert!(!terminal.write_all().is_empty(), "the paste");
                terminal.step(&mut typist, start, ANY);
                typist
            };
            terminal.reading = input(InputState::Draft, Some("[Pasted Content 11 chars]"));
            // Read while the typist may not write yet, as while the CLI takes the console keys.
            let at = start + Duration::from_millis(10);
            terminal.step_after(&mut typist, at, ANY, BoxWrites::ObserveOnly, None);
            let mut written = terminal.write_all();
            terminal.reading = input(InputState::Draft, Some("[Pasted Content 12 chars]"));
            for step in 1..=20 {
                terminal.step(&mut typist, start + Duration::from_millis(100 * step), ANY);
                written.extend(terminal.write_all());
            }
            if written.contains(&b'\r') {
                entered.push(console);
            }
        }
        assert_eq!(entered, [true]);
    }

    /// MSG-34. While console keys go in, a marker already seen for the paste can change only into
    /// another marker that also counts the paste. Without console typing it cannot change at all,
    /// and other text is never the message's own draft once a marker showed.
    #[test]
    fn msg_34_a_seen_marker_changes_only_into_one_that_counts_the_paste() {
        let rule = facade_rules::find("codex").unwrap().unwrap();
        let text = "hello\nworld ".to_string();
        let mut draft = DraftCheck::new(text, Instant::now(), Instant::now(), false);
        draft.shown = Some("[Pasted Content 11 chars]".into());
        let mut owns = |shown: &str, growing: bool| {
            let reading = input(InputState::Draft, Some(shown));
            draft.owns_draft(&rule.paste, &reading, false, growing)
        };
        assert!(owns("[Pasted Content 11 chars]", false), "the same marker");
        assert!(owns("[Pasted Content 12 chars]", true), "a grown marker");
        assert!(
            !owns("[Pasted Content 12 chars]", false),
            "a grown marker without console typing"
        );
        assert!(
            !owns("[Pasted Content 5 chars]", true),
            "a marker that does not count the paste"
        );
        assert!(!owns("something else", true), "other text");
    }

    /// MSG-34. Enter went over a console placeholder that grew after the typist last saw the draft
    /// painted, and the input still shows it. Checking the submission still needs the marker the
    /// typist saw, so it neither erases the grown one nor pastes again.
    #[test]
    fn msg_34_after_enter_a_marker_that_grew_unseen_is_neither_erased_nor_pasted_again() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let times = (start, start + Duration::from_secs(30));
        let (mut typist, _) = console_pasted(&post, &mut terminal, "hello\nworld", times);
        // The placeholder before the final space, painted, while the CLI takes the console keys.
        terminal.reading = input(InputState::Draft, Some("[Pasted Content 11 chars]"));
        let at = start + Duration::from_millis(10);
        terminal.step_after(&mut typist, at, ANY, BoxWrites::ObserveOnly, None);
        assert!(terminal.write_all().is_empty());
        // The grown one, after a synchronized update lost its paint.
        let mut grown = input(InputState::Draft, Some("[Pasted Content 12 chars]"));
        grown.paste_drawing = None;
        terminal.reading = grown;
        let mut written = Vec::new();
        for step in 1..=40 {
            terminal.step(&mut typist, start + Duration::from_millis(100 * step), ANY);
            written.extend(terminal.write_all());
        }
        let enter = written.iter().position(|&byte| byte == b'\r');
        assert_eq!(
            enter.map(|at| &written[at..]),
            Some(&b"\r"[..]),
            "{written:?}"
        );
    }

    /// MSG-34. The deadline passes while the input shows a console placeholder that grew after the
    /// typist last saw the draft painted, and input queued after the paste held its Enter back.
    /// Cleaning up still needs the marker the typist saw: the delivery fails as unconfirmed with
    /// its text written, and the typist keeps no proof of the grown placeholder and is free for the
    /// next message.
    #[test]
    fn msg_34_cleanup_lets_go_of_a_marker_that_grew_unseen() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let (mut typist, number) =
            console_pasted(&post, &mut terminal, "hello\nworld", (start, deadline));
        terminal.reading = input(InputState::Draft, Some("[Pasted Content 11 chars]"));
        let at = start + Duration::from_millis(10);
        terminal.step_after(&mut typist, at, ANY, BoxWrites::ObserveOnly, None);
        assert!(terminal.write_all().is_empty());
        let mut grown = input(InputState::Draft, Some("[Pasted Content 12 chars]"));
        grown.paste_drawing = None;
        terminal.reading = grown;
        terminal.queued.extend(b"\x1b[I");
        let mut written = Vec::new();
        for step in 1..=310 {
            terminal.step(&mut typist, start + Duration::from_millis(100 * step), ANY);
            written.extend(terminal.write_all());
        }
        assert_eq!(written, b"\x1b[I", "only the report queued after the paste");
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                false
            )
        );
        assert!(
            typist.draft_proof.is_none(),
            "a proof of the grown placeholder"
        );
        assert!(!typist.busy(), "still cleaning up");
    }

    /// Codex typing `text` as Windows console input into an empty input at `start`, due by
    /// `deadline`. Its Enter waits for a drawing of the paste's end, so a part of the draft never gets
    /// one.
    fn console_pasted(
        post: &Arc<Messages>,
        terminal: &mut Terminal,
        text: &str,
        (start, deadline): (Instant, Instant),
    ) -> (Typist, u64) {
        let rule = facade_rules::find("codex").unwrap().unwrap();
        let mut typist = Typist::new("a1", Some(rule), Some(CONSOLE), post.delivery_handle());
        let (typing, number) = message(post, text, deadline);
        typist.deliver(typing);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start, ANY);
        assert!(!terminal.write_all().is_empty(), "the paste");
        terminal.step(&mut typist, start, ANY);
        (typist, number)
    }

    /// Codex's draft of the paste on Windows as the literal fallback reads it (MSG-34): plain text
    /// whose paint since the paste is gone, with the caret after the paste's typed spaces.
    fn literal_draft(typist: &Typist) -> BoxReading {
        let text = &typist.batch.as_ref().expect("a paste").draft.paste.text;
        let mut reading = input(InputState::Draft, Some(text.trim_end_matches(' ')));
        reading.paste_drawing = None;
        reading.plain_draft = true;
        reading.draft_cursor = Some((text.len(), 0));
        reading
    }

    /// Codex's placeholder for the whole paste on Windows as the fallback reads it (MSG-34): its
    /// paint since the paste is gone, and the caret stands right after it.
    fn placeholder_draft(typist: &Typist) -> BoxReading {
        let text = &typist.batch.as_ref().expect("a paste").draft.paste.text;
        let placeholder = format!("[Pasted Content {} chars]", text.chars().count());
        let mut reading = input(InputState::Draft, Some(&placeholder));
        reading.paste_drawing = None;
        reading.draft_cursor = Some((placeholder.len(), 0));
        reading
    }

    /// Codex's first character typed alone and its placeholder for the rest of the paste on
    /// Windows, as the fallback reads them (MSG-34): their paint since the paste is gone, and the
    /// caret stands right after them.
    fn typed_and_placeholder_draft(typist: &Typist) -> BoxReading {
        let text = &typist.batch.as_ref().expect("a paste").draft.paste.text;
        let first = text.chars().next().expect("a text");
        let rest = text.chars().count() - 1;
        let draft = format!("{first}[Pasted Content {rest} chars]");
        let mut reading = input(InputState::Draft, Some(&draft));
        reading.paste_drawing = None;
        reading.draft_cursor = Some((draft.len(), 0));
        reading
    }

    /// The cases of a console paste of `text` whose fallback draft `draft` gets its Enter: the
    /// paste as the terminal's last input, input such as a terminal's report queued after the
    /// paste, and a person who can now edit the input.
    fn fallback_enters(text: &str, draft: fn(&Typist) -> BoxReading) -> Vec<&'static str> {
        let mut entered = Vec::new();
        for case in [
            "the paste last",
            "input after the paste",
            "a person can edit",
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let times = (start, start + Duration::from_secs(30));
            let (mut typist, _) = console_pasted(&post, &mut terminal, text, times);
            match case {
                "input after the paste" => terminal.queued.extend(b"\x1b[I"),
                "a person can edit" => typist.input_edited(),
                _ => {}
            }
            terminal.reading = draft(&typist);
            let mut written = Vec::new();
            for step in 1..=20 {
                terminal.step(&mut typist, start + Duration::from_millis(100 * step), ANY);
                written.extend(terminal.write_all());
            }
            if written.contains(&b'\r') {
                entered.push(case);
            }
        }
        entered
    }

    /// MSG-34. The literal fallback sends Enter over the whole draft only while the paste is the
    /// terminal's last input and the typist still owns the draft. Input queued after the paste, such
    /// as a terminal's report, holds the Enter back alone, and so does a person who can now edit
    /// the input.
    #[test]
    fn msg_34_a_literal_draft_gets_its_enter_only_as_the_last_input_and_while_owned() {
        assert_eq!(
            fallback_enters("hello world", literal_draft),
            ["the paste last"]
        );
    }

    /// MSG-34. The same holds for a placeholder that counts the whole paste: input queued after
    /// the paste holds its Enter back alone, and so does a person who can now edit the input.
    #[test]
    fn msg_34_a_placeholder_gets_its_enter_only_as_the_last_input_and_while_owned() {
        assert_eq!(
            fallback_enters("hello\nworld", placeholder_draft),
            ["the paste last"]
        );
    }

    /// MSG-34. Typed text with a placeholder that counts the rest of the paste shows the whole
    /// paste too, under the same conditions.
    #[test]
    fn msg_34_typed_text_and_a_placeholder_get_their_enter_only_as_the_last_input_and_while_owned()
    {
        assert_eq!(
            fallback_enters("hello\nworld", typed_and_placeholder_draft),
            ["the paste last"]
        );
    }

    /// Shows `text`'s draft growing at 25 characters a second from `start`, read every 200 ms, up to
    /// `shown` bytes. Returns when that much showed, and every byte written meanwhile.
    fn grow_draft(
        typist: &mut Typist,
        terminal: &mut Terminal,
        text: &str,
        start: Instant,
        shown: usize,
    ) -> (Instant, Vec<u8>) {
        let (mut at, mut part, mut written) = (start, 0, Vec::new());
        while part < shown {
            at += Duration::from_millis(200);
            part = shown.min(at.duration_since(start).as_millis() as usize / 40);
            terminal.reading = input(InputState::Draft, Some(&text[..part]));
            terminal.step(typist, at, ANY);
            written.extend(terminal.write_all());
        }
        (at, written)
    }

    /// MSG-55. Codex under load takes a 633-character paste at 25 characters a second, so its whole
    /// draft shows 25.3 s after the paste began. The message waited 4.5 s for the input, so its
    /// deadline was 25 s after the paste. Each reading that shows more of the draft moves the
    /// deadline on, and the whole draft gets its Enter.
    #[test]
    fn msg_55_a_draft_that_keeps_growing_past_its_deadline_gets_its_enter() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(25);
        let text = long_message();
        let (mut typist, number) = console_pasted(&post, &mut terminal, &text, (start, deadline));
        let (whole, written) = grow_draft(&mut typist, &mut terminal, &text, start, text.len());
        assert!(
            whole > deadline,
            "the whole draft shows after the first deadline"
        );
        assert_eq!(
            String::from_utf8_lossy(&written),
            "\r",
            "the Enter over the whole draft, and nothing over a part"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, whole + Duration::from_millis(100), ANY);
        assert_eq!(became(&post, number), TYPED);
    }

    /// MSG-55. A draft that shows no more of the paste than its first reading did fails at its
    /// deadline: redrawing the same part, a shorter part, an unread frame, or text that is not the
    /// paste's beginning moves nothing.
    #[test]
    fn msg_55_a_draft_that_never_grows_fails_at_its_deadline() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + crate::delivery_limit();
        let text = long_message();
        let (mut typist, number) = console_pasted(&post, &mut terminal, &text, (start, deadline));
        terminal.reading = input(InputState::Draft, Some(&text[..100]));
        terminal.step(&mut typist, start, ANY);
        let animation = format!("{}…", &text[..100]);
        let readings = [
            input(InputState::Draft, Some(&text[..100])),
            input(InputState::Draft, Some(&text[..60])),
            unread(),
            input(InputState::Draft, Some(&text[100..300])),
            input(InputState::Draft, Some(&animation)),
        ];
        let mut at = start;
        for reading in readings.iter().cycle() {
            at += Duration::from_millis(200);
            if at >= deadline {
                break;
            }
            terminal.reading = reading.clone();
            terminal.step(&mut typist, at, ANY);
            assert_eq!(paste_deadline(&typist), Some(deadline), "{reading:?}");
            assert_eq!(became(&post, number), PENDING);
        }
        terminal.reading = input(InputState::Draft, Some(&text[..100]));
        terminal.step(&mut typist, deadline, ANY);
        assert!(ended_at_deadline(&typist, &post, number));
        let written = terminal.write_all();
        assert!(
            !written.contains(&b'\r'),
            "{}",
            String::from_utf8_lossy(&written)
        );
    }

    /// MSG-55. A waiting send can give its paste a deadline well past a delivery's time. Its draft
    /// growing early moves that deadline only later, never sooner, so the paste keeps it.
    #[test]
    fn msg_55_a_draft_that_grows_early_keeps_a_later_deadline() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(120);
        let text = long_message();
        let (mut typist, number) = console_pasted(&post, &mut terminal, &text, (start, deadline));
        let half = text.len() / 2;
        let (stopped, _) = grow_draft(&mut typist, &mut terminal, &text, start, half);
        assert!(stopped + crate::delivery_limit() < deadline);
        assert_eq!(paste_deadline(&typist), Some(deadline));
        let mut at = stopped;
        while at < stopped + crate::delivery_limit() + Duration::from_secs(1) {
            at += Duration::from_millis(200);
            terminal.step(&mut typist, at, ANY);
            terminal.write_all();
            assert_eq!(
                became(&post, number),
                PENDING,
                "{:?} after it stopped",
                at - stopped
            );
        }
        assert_eq!(paste_deadline(&typist), Some(deadline));
    }

    /// MSG-55. A draft that grows to half the paste and stops there fails a delivery's time after
    /// it last grew, and never gets its Enter.
    #[test]
    fn msg_55_a_draft_that_stops_growing_fails_a_delivery_s_time_after_it_last_grew() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let deadline = start + crate::delivery_limit();
        let text = long_message();
        let (mut typist, number) = console_pasted(&post, &mut terminal, &text, (start, deadline));
        let half = text.len() / 2;
        let (stopped, mut written) = grow_draft(&mut typist, &mut terminal, &text, start, half);
        let moved = stopped + crate::delivery_limit();
        assert_eq!(paste_deadline(&typist), Some(moved));
        let mut at = stopped;
        while at + Duration::from_millis(200) < moved {
            at += Duration::from_millis(200);
            terminal.step(&mut typist, at, ANY);
            written.extend(terminal.write_all());
            assert_eq!(
                became(&post, number),
                PENDING,
                "{:?} after it stopped",
                at - stopped
            );
        }
        assert!(
            at > deadline,
            "it outlasts the deadline its paste began with"
        );
        terminal.step(&mut typist, moved, ANY);
        assert!(ended_at_deadline(&typist, &post, number));
        written.extend(terminal.write_all());
        assert!(
            !written.contains(&b'\r'),
            "no Enter over half a draft: {}",
            String::from_utf8_lossy(&written)
        );
    }

    /// MSG-55. A growing draft moves its deadline no further than a longest send's time after its
    /// paste began, and at that deadline no Enter goes, even over a draft that first showed whole
    /// just before it.
    #[test]
    fn msg_55_a_growing_draft_moves_its_deadline_no_later_than_a_longest_send() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let latest = start + crate::delivery_ceiling();
        let deadline = latest - Duration::from_secs(10);
        let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", (start, deadline));
        terminal.reading = input(InputState::Draft, Some(""));
        terminal.step(&mut typist, deadline - Duration::from_secs(3), ANY);
        terminal.reading = input(InputState::Draft, Some("he"));
        terminal.step(&mut typist, deadline - Duration::from_secs(2), ANY);
        assert_eq!(
            paste_deadline(&typist),
            Some(deadline),
            "its first part moves nothing, after an empty draft too"
        );
        terminal.reading = input(InputState::Draft, Some("hell"));
        terminal.step(&mut typist, deadline - Duration::from_secs(1), ANY);
        assert_eq!(paste_deadline(&typist), Some(latest));
        terminal.reading = input(InputState::Draft, Some("hello"));
        assert_eq!(
            terminal.step(&mut typist, latest - Duration::from_millis(10), ANY),
            Some(latest),
            "it wakes at the latest deadline"
        );
        terminal.step(&mut typist, latest, ANY);
        assert!(ended_at_deadline(&typist, &post, number));
        assert!(!terminal.write_all().contains(&b'\r'));
    }

    /// A paste the terminal has not taken by the deadline, as a CLI that reads no input leaves it,
    /// still ends then. What is still queued goes in once the CLI reads, so what of it reaches the
    /// terminal is not known. When the CLI reads it later and shows it as its draft, no Enter
    /// follows: it is erased.
    #[test]
    fn a_paste_the_terminal_has_not_taken_ends_at_the_deadline_and_never_gets_its_enter() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        for reached in [0, 4] {
            let mut typist = typist_for("fake", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            let (typing, number) = message(&post, "hello", deadline);
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            terminal.written = reached;
            assert_eq!(
                terminal.step(&mut typist, start + Duration::from_secs(1), ANY),
                Some(deadline),
                "it wakes at the deadline"
            );
            assert_eq!(became(&post, number), PENDING);
            terminal.step(&mut typist, deadline, ANY);
            assert_eq!(
                became(&post, number),
                NOT_KNOWN,
                "{reached} bytes reached it, and the rest goes on"
            );
            terminal.write_all();
            terminal.reading = input(InputState::Draft, Some("hello"));
            let later = deadline + Duration::from_secs(110);
            terminal.step(&mut typist, later, ANY);
            assert_eq!(
                terminal.write_all(),
                b"\x7f".repeat("hello ".len()),
                "no Enter after the deadline"
            );
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, later, ANY);
            assert!(terminal.write_all().is_empty());
            assert_eq!(became(&post, number), NOT_KNOWN, "its receipt stays");
            assert!(!typist.busy() && typist.held_bytes() == 0);
        }
    }

    /// The time left limits submission, without imposing a separate paste-rate length limit.
    #[test]
    fn a_message_can_start_before_its_deadline_without_a_paste_rate_limit() {
        let start = Instant::now();
        let post = test_messages();
        for (left, pasted) in [(0, false), (4900, true)] {
            let mut typist = typist_for("fake", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            let (typing, number, told) =
                message_told(&post, "hello", start + Duration::from_millis(left));
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            assert_eq!(!terminal.write_all().is_empty(), pasted, "{left} ms left");
            if !pasted {
                assert_eq!(
                    withdrawn(&post, number, &told),
                    failed(DeliveryFailure::Timeout, TextWritten::None, false)
                );
            }
        }
    }

    /// A short message is delivered separately when a longer one waits after it.
    #[test]
    fn a_short_message_is_delivered_before_a_longer_waiting_one() {
        let post = test_messages();
        let mut typist = typist_for("agy", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hold")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let long = vec!["line"; 300].join("\n");
        let (short, short_number) = message(&post, "short", start + Duration::from_secs(9));
        let (long_message, long_number) = message(&post, &long, start + Duration::from_secs(30));
        typist.deliver(short);
        typist.deliver(long_message);
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_millis(500), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~short \x1b[201~",
            "the short message goes alone"
        );
        terminal.step(&mut typist, start + Duration::from_millis(510), ANY);
        terminal.reading = input(InputState::Draft, Some("short"));
        terminal.submit_draft(&mut typist, start + Duration::from_secs(1));
        terminal.reading = input(InputState::Usable, None);
        let now = start + Duration::from_secs(2);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(became(&post, short_number), TYPED);
        terminal.step(&mut typist, now, ANY);
        let pasted = terminal.write_all();
        assert!(
            pasted.starts_with(b"\x1b[200~line\rline") && pasted.ends_with(b"line \x1b[201~"),
            "then the long one"
        );
        assert_eq!(became(&post, long_number), PENDING, "it is being delivered");
    }

    /// A message waiting for the input while a call's paste is stuck, behind a CLI that reads
    /// nothing, is not the typist's to fail at its deadline: nothing of it was typed, so the post
    /// office settles it as `timeout` for its send.
    #[test]
    fn a_waiting_message_is_left_to_its_send_while_a_call_s_paste_is_stuck() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hold")),
            ..Terminal::default()
        };
        let (typing, number) = message(&post, "hello", deadline);
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        let (call, _) = Typing::new(
            VecDeque::from([Stroke::Paste("never read".into())]),
            CallKind::Text,
        );
        typist.push(call);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert!(
            !terminal.queued.is_empty() && terminal.written == 0,
            "the call's paste waits for the terminal"
        );
        terminal.step(&mut typist, deadline, ANY);
        terminal.step(&mut typist, deadline + Duration::from_secs(1), ANY);
        assert_eq!(
            became(&post, number),
            PENDING,
            "the typist does not settle it"
        );
        assert!(
            post.delivery_handle().still_to_type(number),
            "nothing typed it, so its send can still settle it as timeout"
        );
    }

    /// Once the first and its Enter are written, the second uses the next empty input.
    #[test]
    fn the_second_waiting_message_precedes_the_third() {
        let post = test_messages();
        let mut typist = typist_for("agy", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hold")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let long = vec!["line"; 300].join("\n");
        let (first, first_number) = message(&post, "first", start + Duration::from_secs(9));
        let (second, _) = message(&post, &long, start + Duration::from_secs(30));
        let (third, _) = message(&post, "third", start + Duration::from_secs(30));
        for delivery in [first, second, third] {
            typist.deliver(delivery);
        }
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_millis(500), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\x1b[200~first \x1b[201~",
            "the first goes alone"
        );
        terminal.step(&mut typist, start + Duration::from_millis(510), ANY);
        terminal.reading = input(InputState::Draft, Some("first"));
        terminal.submit_draft(&mut typist, start + Duration::from_secs(1));
        terminal.reading = input(InputState::Usable, None);
        let now = start + Duration::from_secs(2);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(became(&post, first_number), TYPED);
        terminal.step(&mut typist, now, ANY);
        let pasted = terminal.write_all();
        assert!(
            pasted.starts_with(b"\x1b[200~line\rline") && pasted.ends_with(b"line \x1b[201~"),
            "the second uses its own paste while the third waits"
        );
    }

    /// A text call waits 100 ms plus the CLI's settle time (MSG-34) after its paste reaches
    /// the terminal before pressing Enter.
    #[test]
    fn the_enter_after_a_text_waits_for_its_cli_s_settle_time() {
        let post = test_messages();
        for (cli, text, pause) in [
            ("muse", "one line", 100 + 120),
            ("agy", "three\nshort\nlines", 100),
        ] {
            let mut typist = typist_for(cli, &post);
            let mut terminal = Terminal::default();
            let (typing, _) = Typing::new(
                VecDeque::from([Stroke::Paste(text.into()), Stroke::Key(Key::Enter)]),
                CallKind::Text,
            );
            typist.push(typing);
            let start = Instant::now();
            terminal.step(&mut typist, start, ANY);
            terminal.write_all();
            let due = start + Duration::from_millis(pause);
            assert_eq!(terminal.step(&mut typist, start, ANY), Some(due), "{cli}");
            terminal.step(&mut typist, due - Duration::from_millis(1), ANY);
            assert!(
                terminal.write_all().is_empty(),
                "{cli}: no Enter before its settle time"
            );
            terminal.step(&mut typist, due, ANY);
            assert_eq!(terminal.write_all(), b"\r", "{cli}");
        }
    }

    #[test]
    fn a_message_to_a_cli_without_a_rule_fails_at_once() {
        let post = test_messages();
        let mut typist = Typist::new("a1", None, None, post.delivery_handle());
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let (typing, number) = message(&post, "hello", Instant::now() + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.step(&mut typist, Instant::now(), ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(
            became(&post, number),
            failed(DeliveryFailure::Unsupported, TextWritten::None, false)
        );
    }

    /// When typing stops, a message whose paste reached the terminal fails as ended with its text
    /// written; waiting ones with nothing.
    #[test]
    fn messages_cut_off_by_the_agent_s_end_say_what_was_written() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (pasted, pasted_number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(pasted);
        terminal.step(&mut typist, start, ANY);
        let (waiting, waiting_number) = message(&post, "later", start + Duration::from_secs(30));
        typist.deliver(waiting);
        terminal.write_all();
        typist.fail_all(terminal.written as u64, "#a3 ended");
        assert_eq!(
            became(&post, pasted_number),
            failed(DeliveryFailure::Ended, TextWritten::Full, false)
        );
        assert_eq!(
            became(&post, waiting_number),
            failed(DeliveryFailure::Ended, TextWritten::None, false)
        );
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// A typist settles a paste before it begins the next: the next paste's beginning is recorded
    /// only once the last one's outcome is, so a restart finds at most one paste of an agent begun
    /// and not settled.
    #[test]
    fn a_paste_is_settled_before_the_next_one_begins() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (first, first_number) = message(&post, "first", start + Duration::from_secs(30));
        typist.deliver(first);
        terminal.step(&mut typist, start, ANY);
        terminal.write_all();
        let (second, _) = message(&post, "second", start + Duration::from_secs(30));
        typist.deliver(second);
        terminal.reading = input(InputState::Draft, Some("first"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(1), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        let now = start + Duration::from_secs(2);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(
            became(&post, first_number),
            TYPED,
            "settled as soon as Enter reached the terminal"
        );
        let begun: Vec<Option<u64>> = post
            .pending()
            .unwrap()
            .into_iter()
            .map(|kept| kept.paste)
            .collect();
        assert_eq!(begun, [None], "the second paste has not begun");
        terminal.step(&mut typist, now, ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~second \x1b[201~");
    }

    /// A paste whose beginning cannot be recorded is not typed: the typist tries again at its next
    /// step, and pastes once the beginning is recorded.
    #[test]
    fn a_paste_whose_beginning_cannot_be_recorded_waits_and_is_tried_again() {
        let (post, store) = crate::messages::tests::messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        store.set_read_only(true);
        assert_eq!(
            terminal.step(&mut typist, start, ANY),
            Some(start + READ_INTERVAL),
            "it tries again"
        );
        assert!(terminal.write_all().is_empty(), "nothing is typed");
        assert_eq!(became(&post, number), PENDING);
        store.set_read_only(false);
        terminal.step(&mut typist, start + READ_INTERVAL, ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~hello \x1b[201~");
    }

    /// A paste the daemon before this one began is never typed again. An empty input confirms
    /// nothing: the old daemon may have pressed Enter, or its paste may never have reached the
    /// terminal. Once the input shows the paste whole as its own draft for the CLI's settle time,
    /// Enter goes, and writing it confirms the message.
    #[test]
    fn a_paste_begun_before_a_restart_is_never_typed_again_and_gets_enter_only_over_its_own_draft()
    {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal::default();
        let start = Instant::now();
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(20));
        assert_eq!(
            post.delivery_handle().begin_paste(&[number], None),
            Some(vec![number]),
            "the daemon before began its paste"
        );
        typist.finish_paste(
            vec![typing],
            None,
            save_draft(&post, number, &input(InputState::Draft, Some("hello"))),
        );
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        terminal.step(&mut typist, start + Duration::from_secs(5), ANY);
        assert!(
            terminal.write_all().is_empty(),
            "nothing is typed into an empty input"
        );
        assert_eq!(
            became(&post, number),
            PENDING,
            "an empty input confirms nothing"
        );
        terminal.reading = input(InputState::Draft, Some("hello"));
        let shown = start + Duration::from_secs(6);
        assert_eq!(
            terminal.step(&mut typist, shown, ANY),
            Some(shown + Duration::from_millis(80)),
            "the fake CLI's settle time"
        );
        terminal.step(&mut typist, shown + Duration::from_millis(80), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\r",
            "Enter alone, over its own draft"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, shown + Duration::from_millis(300), ANY);
        assert_eq!(became(&post, number), TYPED);
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    #[test]
    fn a_claude_paste_with_an_old_typed_prefix_gets_its_enter_after_recovery() {
        for shown in [
            "📨 Message from [Pasted text #1 +1 lines]",
            "📨 Message [Pasted text #1 +1 lines]",
        ] {
            let post = test_messages();
            let mut typist = typist_for("claude", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Draft, Some(shown)),
                ..Terminal::default()
            };
            let start = Instant::now();
            let (typing, number) = message(
                &post,
                "📨 Message m1 from command line\nhello",
                start + Duration::from_secs(20),
            );
            post.delivery_handle().begin_paste(&[number], None);
            typist.finish_paste(
                vec![typing],
                Some("📨 Message from the command line · m1\nhello".to_owned()),
                save_draft(&post, number, &terminal.reading),
            );
            terminal.submit_draft(&mut typist, start);
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
            assert_eq!(became(&post, number), TYPED);
            assert!(!typist.busy());
        }
    }

    #[test]
    fn a_split_paste_placeholder_is_owned_only_by_a_recovered_claude_paste() {
        let post = test_messages();
        let mut typist = typist_for("opencode", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("📨 Message [Pasted ~3 lines]")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let deadline = start + Duration::from_secs(20);
        let (typing, number) = message(
            &post,
            "📨 Message m1 from command line\nhello\nworld",
            deadline,
        );
        post.delivery_handle().begin_paste(&[number], None);
        typist.finish_paste(vec![typing], None, None);
        let wake = terminal.step(&mut typist, start, ANY).unwrap();
        terminal.step(&mut typist, wake, ANY);
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), NOT_KNOWN);
        assert!(!typist.busy());
    }

    #[test]
    fn a_recovered_placeholder_can_reveal_the_previous_header() {
        let post = test_messages();
        let mut typist = typist_for("opencode", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("[Pasted ~3 lines]")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let previous = "📨 Message from the command line · m1\nhello\nworld";
        let (typing, number) = message(
            &post,
            "📨 Message m1 from command line\nhello\nworld",
            start + Duration::from_secs(20),
        );
        post.delivery_handle().begin_paste(&[number], None);
        typist.finish_paste(
            vec![typing],
            Some(previous.into()),
            save_draft(&post, number, &input(InputState::Draft, Some(previous))),
        );
        let wake = terminal.step(&mut typist, start, ANY).unwrap();
        assert!(terminal.write_all().is_empty());
        terminal.reading = input(InputState::Draft, Some(previous));
        terminal.submit_draft(&mut typist, wake);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(became(&post, number), TYPED);
        assert!(!typist.busy());
    }

    #[test]
    fn an_ambiguous_recovered_draft_keeps_its_text_after_the_deadline() {
        let post = test_messages();
        let mut typist = typist_for("codex", &post);
        let mut reading = input(InputState::Draft, Some("last two\nlast one"));
        reading.info.hidden = Some(facade_base::model::terminal::HiddenRows { above: 2, below: 0 });
        let mut terminal = Terminal {
            reading,
            ..Terminal::default()
        };
        let deadline = Instant::now() + Duration::from_secs(1);
        let (typing, number) = message(
            &post,
            "📨 Message m1 from command line\nfirst\nlast two\nlast one",
            deadline,
        );
        let previous = "📨 Message from the command line · m1\nfirst\nlast two\nlast one";
        post.delivery_handle().begin_paste(&[number], None);
        typist.finish_paste(vec![typing], Some(previous.into()), None);
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), NOT_KNOWN);
        assert!(!typist.busy());
    }

    /// A paste begun before a restart whose own draft never shows fails at its deadline as
    /// unconfirmed, with what of it reached the terminal and whether an Enter followed unknown.
    #[test]
    fn a_paste_begun_before_a_restart_fails_unconfirmed_at_its_deadline() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let (typing, number) = message(&post, "hello", deadline);
        post.delivery_handle().begin_paste(&[number], None);
        typist.finish_paste(vec![typing], None, None);
        assert_eq!(
            terminal.step(&mut typist, start, ANY),
            Some(start + READ_INTERVAL)
        );
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), NOT_KNOWN);
        assert!(!typist.busy() && typist.held_bytes() == 0);
    }

    /// A joined paste begun before a restart is recognized whole, and messages given after it wait
    /// behind it. One of its messages that a read delivered stays delivered.
    #[test]
    fn a_joined_paste_begun_before_a_restart_is_recognized_whole_and_holds_later_messages() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (first, first_number) = message(&post, "first", start + Duration::from_secs(20));
        let (second, second_number) = message(&post, "second", start + Duration::from_secs(20));
        let (later, later_number) = message(&post, "later", start + Duration::from_secs(25));
        post.delivery_handle()
            .begin_paste(&[first_number, second_number], None);
        post.read(
            "a1",
            &MessagesWatchArgs {
                ids: Some(vec![format!("m{second_number}")]),
                ..Default::default()
            },
        )
        .unwrap();
        typist.finish_paste(
            vec![first, second],
            None,
            save_draft(
                &post,
                first_number,
                &input(InputState::Draft, Some("[Pasted text #1 +2 lines]")),
            ),
        );
        typist.deliver(later);
        terminal.step(&mut typist, start, ANY);
        assert!(
            terminal.write_all().is_empty(),
            "the later message waits behind the paste"
        );
        terminal.reading = input(InputState::Draft, Some("[Pasted text #1 +2 lines]"));
        let wake = terminal
            .step(&mut typist, start + Duration::from_secs(1), ANY)
            .unwrap();
        terminal.step(&mut typist, wake, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.reading = input(InputState::Usable, None);
        let now = start + Duration::from_secs(2);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(became(&post, first_number), TYPED);
        assert_eq!(
            delivered_via(&post, second_number),
            Some(DeliveredVia::ReadByRecipient),
            "the read's delivery stays"
        );
        terminal.step(&mut typist, now, ANY);
        assert_eq!(terminal.write_all(), b"\x1b[200~later \x1b[201~");
        assert_eq!(became(&post, later_number), PENDING);
    }

    /// Messages that have not begun wait for a recovered paste and then go in sending order.
    #[test]
    fn a_paste_begun_before_a_restart_goes_ahead_of_messages_not_pasted_yet() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hello")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (earlier, later) = ("a".repeat(4000), "b".repeat(4000));
        let due = start + Duration::from_secs(20);
        let (first, first_number) = message(&post, &earlier, due);
        let (second, second_number) = message(&post, &later, due);
        typist.deliver(first);
        typist.deliver(second);
        terminal.step(&mut typist, start, ANY);
        let (begun, begun_number) = message(&post, "hello", start + Duration::from_secs(20));
        post.delivery_handle().begin_paste(&[begun_number], None);
        typist.finish_paste(
            vec![begun],
            None,
            save_draft(&post, begun_number, &terminal.reading),
        );
        let shown = start + Duration::from_millis(100);
        assert_eq!(
            terminal.step(&mut typist, shown, ANY),
            Some(shown + Duration::from_millis(80)),
            "the paste's own draft shows"
        );
        terminal.step(&mut typist, shown + Duration::from_millis(80), ANY);
        assert_eq!(
            terminal.write_all(),
            b"\r",
            "Enter over the begun paste's own draft"
        );
        terminal.reading = input(InputState::Usable, None);
        let now = start + Duration::from_secs(1);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(became(&post, begun_number), TYPED);
        terminal.step(&mut typist, now, ANY);
        assert_eq!(
            terminal.write_all(),
            format!("\x1b[200~{earlier} \x1b[201~").as_bytes(),
            "then the first of the messages that came first"
        );
        assert_eq!(
            (became(&post, first_number), became(&post, second_number)),
            (PENDING, PENDING)
        );
    }

    #[test]
    fn a_recovered_paste_counts_a_transport_space_where_the_cli_draws_it() {
        for size in [5, 6] {
            let post = test_messages();
            let mut typist = typist_for("muse", &post);
            let drawn = format!("[Pasted Content {size} chars]");
            let mut terminal = Terminal {
                reading: input(InputState::Draft, Some(&drawn)),
                ..Terminal::default()
            };
            let now = Instant::now();
            let (typing, number) = message(&post, "hello", now + Duration::from_secs(30));
            post.delivery_handle().begin_paste(&[number], None);
            let proof = save_draft(&post, number, &terminal.reading);
            typist.finish_paste(vec![typing], None, proof);
            let settled = now + Duration::from_millis(120);
            assert_eq!(terminal.step(&mut typist, now, ANY), Some(settled));
            assert!(terminal.write_all().is_empty());
            terminal.step(&mut typist, settled, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, settled + Duration::from_millis(10), ANY);
            assert_eq!(became(&post, number), TYPED);
        }
    }

    /// A typist without a rule cannot read the input to finish a paste begun before a restart: it
    /// fails at once as unconfirmed.
    #[test]
    fn a_paste_begun_before_a_restart_that_no_rule_can_finish_fails_at_once() {
        let post = test_messages();
        let mut typist = Typist::new("a1", None, None, post.delivery_handle());
        let (typing, number) = message(&post, "hello", Instant::now() + Duration::from_secs(20));
        post.delivery_handle().begin_paste(&[number], None);
        typist.finish_paste(vec![typing], None, None);
        assert_eq!(became(&post, number), NOT_KNOWN);
        assert!(!typist.busy());
    }

    #[test]
    fn consecutive_pastes_each_save_their_own_draft() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let mut start = Instant::now();
        for text in ["first", "second"] {
            let (typing, number) = message(&post, text, start + Duration::from_secs(10));
            typist.deliver(typing);
            terminal.step(&mut typist, start, ANY);
            assert_eq!(
                terminal.write_all(),
                format!("\x1b[200~{text} \x1b[201~").as_bytes()
            );
            terminal.reading = fake_draft(4, text);
            let shown = start + Duration::from_millis(1);
            terminal.step(&mut typist, shown, ANY);
            assert_eq!(
                post.paste_messages(number)
                    .unwrap()
                    .draft
                    .map(|proof| proof.digest),
                draft_digest(&terminal.reading, text)
            );
            start = shown + Duration::from_secs(1);
            terminal.step(&mut typist, start, ANY);
            assert_eq!(terminal.write_all(), b"\r");
            start += Duration::from_secs(1);
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut typist, start, ANY);
            assert_eq!(became(&post, number), TYPED);
        }
    }

    #[test]
    fn a_legacy_claude_paste_without_a_saved_observation_is_left_alone() {
        for shown in [
            "📨 Message from [Pasted text #1 +1 lines]",
            "📨 Message [Pasted text #1 +1 lines]",
        ] {
            let post = test_messages();
            let mut typist = typist_for("claude", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Draft, Some(shown)),
                ..Terminal::default()
            };
            let start = Instant::now();
            let deadline = start + Duration::from_secs(20);
            let (typing, number) =
                message(&post, "📨 Message m1 from command line\nhello", deadline);
            post.delivery_handle().begin_paste(&[number], None);
            typist.finish_paste(
                vec![typing],
                Some("📨 Message from the command line · m1\nhello".to_owned()),
                None,
            );
            let wake = terminal.step(&mut typist, start, ANY).unwrap();
            assert!(terminal.write_all().is_empty());
            terminal.step(&mut typist, wake, ANY);
            terminal.step(&mut typist, deadline, ANY);
            assert!(terminal.write_all().is_empty(), "{shown}");
            assert_eq!(became(&post, number), NOT_KNOWN);
            assert!(!typist.busy());
        }
    }

    #[test]
    fn a_split_paste_placeholder_is_recognized_only_by_the_claude_rule() {
        let post = test_messages();
        let mut typist = typist_for("opencode", &post);
        let mut terminal = Terminal {
            reading: fake_draft(4, "📨 Message [Pasted ~3 lines]"),
            ..Terminal::default()
        };
        let start = Instant::now();
        let deadline = start + Duration::from_secs(20);
        let (typing, number) = message(
            &post,
            "📨 Message m1 from command line\nhello\nworld",
            deadline,
        );
        post.delivery_handle().begin_paste(&[number], None);
        typist.finish_paste(
            vec![typing],
            None,
            save_draft(&post, number, &terminal.reading),
        );
        let wake = terminal.step(&mut typist, start, ANY).unwrap();
        terminal.step(&mut typist, wake, ANY);
        terminal.step(&mut typist, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), NOT_KNOWN);
        assert!(!typist.busy());
    }

    #[test]
    fn a_recovered_placeholder_can_reveal_a_previously_observed_header() {
        let post = test_messages();
        let mut typist = typist_for("opencode", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("[Pasted ~3 lines]")),
            ..Terminal::default()
        };
        let start = Instant::now();
        let previous = "📨 Message from the command line · m1\nhello\nworld";
        let (typing, number) = message(
            &post,
            "📨 Message m1 from command line\nhello\nworld",
            start + Duration::from_secs(20),
        );
        post.delivery_handle().begin_paste(&[number], None);
        let mut reading = input(InputState::Draft, Some(previous));
        reading.draft_cursor = Some((5, 2));
        typist.finish_paste(
            vec![typing],
            Some(previous.into()),
            save_draft(&post, number, &reading),
        );
        let wake = terminal.step(&mut typist, start, ANY).unwrap();
        assert!(terminal.write_all().is_empty());
        terminal.reading = reading;
        terminal.submit_draft(&mut typist, wake);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, start + Duration::from_secs(1), ANY);
        assert_eq!(became(&post, number), TYPED);
        assert!(!typist.busy());
    }

    #[test]
    fn an_expired_notice_cannot_erase_a_same_size_human_paste_after_restart() {
        let draw = |shown: &str, column| {
            let mut reading = input(InputState::Draft, Some(shown));
            reading.draft_cursor = Some((column, 0));
            reading
        };
        let original = "[Pasted text #1 +1 lines]";
        let proof = draft_digest(&draw(original, original.len()), original).unwrap();
        for (shown, column) in [("[Pasted text #2 +1 lines]", original.len()), (original, 4)] {
            let post = test_messages();
            let mut typist = typist_for("fake", &post);
            let deadline = Instant::now();
            let (typing, number) = message(
                &post,
                "🔔 child ended\nThe creator can read the terminal.",
                deadline,
            );
            post.delivery_handle().begin_paste(&[number], None);
            assert!(post.delivery_handle().observe_paste(number, &proof));
            let mut terminal = Terminal {
                reading: draw(shown, column),
                ..Terminal::default()
            };
            let saved = post.paste_messages(number).unwrap().draft;
            assert_eq!(saved, Some(DraftProof::observed(proof)));
            typist.finish_paste(vec![typing], None, saved);
            terminal.step(&mut typist, deadline, ANY);
            assert_eq!(
                terminal.write_all(),
                b"",
                "a person's paste and cursor must remain untouched"
            );
            assert_eq!(became(&post, number), NOT_KNOWN);
        }
    }

    #[test]
    fn recovery_cannot_submit_a_human_paste_after_the_observation_was_revoked() {
        let post = test_messages();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let text = "🔔 child ended\nThe creator can read the terminal.";
        let (typing, number) = message(&post, text, deadline);
        let deliveries = post.delivery_handle();
        deliveries.begin_paste(&[number], None);
        let original = fake_draft(4, "[Pasted text #1 +1 lines]");
        save_draft(&post, number, &original);
        assert!(deliveries.forget_paste_draft(number));
        let saved = post.paste_messages(number).unwrap();
        assert_eq!(saved.draft, None);

        let mut restarted = typist_for("fake", &post);
        restarted.finish_paste(vec![typing], None, saved.draft);
        let mut terminal = Terminal {
            reading: fake_draft(4, "[Pasted text #2 +1 lines]"),
            ..Terminal::default()
        };
        let wake = terminal.step(&mut restarted, start, ANY).unwrap();
        assert!(wake < deadline);
        terminal.step(&mut restarted, wake, ANY);
        assert!(terminal.write_all().is_empty(), "the person owns the draft");
        terminal.step(&mut restarted, deadline, ANY);
        assert!(terminal.write_all().is_empty());
        assert_eq!(became(&post, number), NOT_KNOWN);
    }

    #[test]
    fn a_raw_v7_combining_proof_survives_canonical_redraw() {
        let paste = "he\u{301}llo";
        let proof = legacy_logical_digest(paste, paste.len());
        let mut drawn = fake_draft(4, "h\u{e9}llo");
        assert!(is_saved_draft(&drawn, paste, proof));
        assert!(!is_saved_draft(&fake_draft(4, "hello"), paste, proof));
        drawn.draft_cursor = Some((1, 0));
        assert!(!is_saved_draft(&drawn, paste, proof));
    }

    #[test]
    fn codex_clears_an_expired_combining_draft_before_the_next_delivery() {
        for text in ["hello\u{e9}!", "helloe\u{301}!"] {
            let post = test_messages();
            let rule = facade_rules::find("codex").unwrap().unwrap();
            let draw = |text: &str| {
                let mut screen = facade_screen::Screen::new(80, 24, 0);
                screen.feed(
                    format!("\x1b[8;1H  GPT-6-Astra max · /work/probe\x1b[6;1H› {text}").as_bytes(),
                );
                facade_rules::read_box(&rule.input, &screen.view())
            };
            let deadline = Instant::now();
            let (typing, number, told) = message_told(&post, text, deadline);
            post.delivery_handle().begin_paste(&[number], None);
            let proof = save_draft(&post, number, &draw(text));
            let mut typist = typist_for("codex", &post);
            typist.finish_paste(vec![typing], None, proof);
            let mut terminal = Terminal {
                reading: draw(text),
                ..Terminal::default()
            };
            terminal.step(&mut typist, deadline, ANY);
            let keys = terminal.queued.len();
            if keys != 0 {
                assert!(typist.before_write(0, keys));
                assert_eq!(terminal.write_all(), vec![0x7f; keys]);
                assert!(typist.wrote(terminal.written as u64));
                terminal.reading = draw("");
            }
            let now = deadline + Duration::from_millis(420);
            terminal.step(&mut typist, now, ANY);
            assert!(told.borrow().is_some());
            let (next, _, next_receipt) =
                message_told(&post, "next", now + Duration::from_millis(29_500));
            typist.deliver(next);
            terminal.step(&mut typist, now, ANY);
            let bytes = terminal.write_all();
            if bytes.is_empty() {
                terminal.step(&mut typist, now + Duration::from_millis(29_500), ANY);
            }
            assert_eq!(
                bytes,
                b"\x1b[200~next \x1b[201~",
                "{text:?}, wrote {keys} Backspaces, receipt {:?}",
                next_receipt.borrow()
            );
        }
    }

    #[test]
    fn a_redrawn_own_draft_remains_erasable_after_restart() {
        for row in [4, 6] {
            let post = test_messages();
            let text = "hello";
            let start = Instant::now();
            let deadline = start + Duration::from_secs(10);
            let (typing, number) = message(&post, text, deadline);
            let mut before = typist_for("fake", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            before.deliver(typing);
            terminal.step(&mut before, start, ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~hello \x1b[201~");
            terminal.reading = fake_draft(4, "hello ");
            terminal.step(&mut before, start + Duration::from_millis(1), ANY);
            assert!(post.paste_messages(number).unwrap().draft.is_some());
            terminal.reading = fake_draft(row, "hello ");
            terminal.step(&mut before, start + Duration::from_millis(2), ANY);
            assert_eq!(terminal.queued.len(), terminal.written);
            drop(before);

            let typing = MessageTyping::new(
                text.into(),
                number,
                deadline,
                Submission {
                    text: text.into(),
                    sender: Sender::person(),
                },
            );
            let mut after = typist_for("fake", &post);
            after.finish_paste(
                vec![typing],
                None,
                post.paste_messages(number).unwrap().draft,
            );
            terminal.step(&mut after, deadline, ANY);
            assert_eq!(
                terminal.write_all(),
                [0x7f; 6],
                "the composer redrew at row {row}"
            );
        }
    }

    #[test]
    fn a_recovered_draft_needs_a_new_frame_before_cleanup_after_enter() {
        for after_write in [false, true] {
            let post = test_messages();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(2);
            let (typing, number) = message(&post, "hello", deadline);
            post.delivery_handle().begin_paste(&[number], None);
            let mut terminal = Terminal {
                reading: input(InputState::Draft, Some("hello")),
                ..Terminal::default()
            };
            let saved = save_draft(&post, number, &terminal.reading);
            let mut typist = typist_for("fake", &post);
            typist.finish_paste(vec![typing], None, saved);
            let enter = terminal.step(&mut typist, start, ANY).unwrap();
            terminal.step(&mut typist, enter, ANY);
            assert_eq!(terminal.write_all(), b"\r");

            terminal.after_write = after_write;
            terminal.step(&mut typist, deadline, ANY);
            let keys = terminal.write_all();
            if after_write {
                assert_eq!(
                    keys,
                    vec![0x7f; 5],
                    "the new frame shows the same owned draft"
                );
            } else {
                assert!(
                    keys.is_empty(),
                    "the frame from before Enter cannot authorize cleanup: {keys:?}"
                );
                assert_eq!(
                    became(&post, number),
                    failed(
                        DeliveryFailure::SubmissionUnconfirmed,
                        TextWritten::Full,
                        true
                    ),
                );
            }
        }
    }

    #[test]
    fn a_recovered_enter_confirmed_after_the_deadline_cannot_erase_from_an_old_frame() {
        let post = test_messages();
        let start = Instant::now();
        let deadline = start + Duration::from_secs(2);
        let (typing, number) = message(&post, "hello", deadline);
        post.delivery_handle().begin_paste(&[number], None);
        let mut terminal = Terminal {
            reading: input(InputState::Draft, Some("hello")),
            ..Terminal::default()
        };
        let saved = save_draft(&post, number, &terminal.reading);
        let mut typist = typist_for("fake", &post);
        typist.finish_paste(vec![typing], None, saved);
        let enter = terminal.step(&mut typist, start, ANY).unwrap();
        terminal.step(&mut typist, enter, ANY);
        assert_eq!(terminal.queued, b"\r");
        terminal.after_write = false;

        terminal.step(&mut typist, deadline, ANY);
        let settled = (
            DeliveryStatus::Failure,
            Some(DeliveryFailure::SubmissionUnconfirmed),
            TextWritten::Full,
            None,
            None,
        );
        assert_eq!(became(&post, number), settled);
        assert_eq!(terminal.write_all(), b"\r");

        terminal.step(&mut typist, deadline + Duration::from_millis(1), ANY);
        assert_eq!(
            terminal.write_all(),
            b"",
            "the old draft is still on screen"
        );
        assert_eq!(became(&post, number), settled);

        terminal.after_write = true;
        terminal.step(&mut typist, deadline + Duration::from_millis(2), ANY);
        assert_eq!(
            terminal.write_all(),
            vec![0x7f; 5],
            "the draft redrew after Enter"
        );
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut typist, deadline + Duration::from_millis(3), ANY);
        assert_eq!(
            became(&post, number),
            settled,
            "the deadline receipt stays final"
        );
    }

    #[test]
    fn an_empty_frame_confirms_submission_only_if_seen_by_the_deadline() {
        for (acknowledged, frame_delay) in [
            (false, 0),
            (true, 0),
            (false, 50),
            (true, 50),
            (false, 501),
            (true, 501),
        ] {
            let post = test_messages();
            let mut terminal = Terminal::default();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(2);
            let (mut typist, number, _) = pasted(&post, &mut terminal, "hello", (start, deadline));
            terminal.reading = input(InputState::Draft, Some("hello"));
            let enter = terminal
                .step(&mut typist, start + Duration::from_millis(10), ANY)
                .unwrap();
            terminal.step(&mut typist, enter, ANY);
            assert_eq!(&terminal.queued[terminal.written..], b"\r");
            if acknowledged {
                assert_eq!(terminal.write_all(), b"\r");
                terminal.after_write = false;
                terminal.step(&mut typist, enter + Duration::from_millis(1), ANY);
                assert_eq!(became(&post, number), PENDING);
            }

            terminal.after_write = true;
            terminal.reading = input(InputState::Usable, None);
            let observed = deadline + Duration::from_millis(frame_delay);
            terminal.observed_at = Some(observed);
            let checked = observed.max(deadline + Duration::from_millis(50));
            let expected = if frame_delay == 0 {
                TYPED
            } else {
                (
                    DeliveryStatus::Failure,
                    Some(DeliveryFailure::SubmissionUnconfirmed),
                    TextWritten::Full,
                    acknowledged.then_some(true),
                    None,
                )
            };
            terminal.step(&mut typist, checked, ANY);
            assert_eq!(
                became(&post, number),
                expected,
                "Wrote before check: {acknowledged}, empty frame delay: {frame_delay}ms"
            );
            assert_eq!(
                terminal.write_all(),
                if acknowledged { b"".as_slice() } else { b"\r" }
            );
            terminal.step(&mut typist, checked + Duration::from_millis(1), ANY);
            assert!(terminal.write_all().is_empty());
            assert_eq!(became(&post, number), expected);
        }
    }

    #[test]
    fn a_wrapped_transport_space_preserves_the_draft_across_restart() {
        let rule = facade_rules::find("fake").unwrap().unwrap();
        for (text, wire) in [("abcdef", "abcdef "), ("abcdef   ", "abcdef   ")] {
            let post = test_messages();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(10);
            let (typing, number) = message(&post, text, deadline);
            let mut before = typist_for("fake", &post);
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            before.deliver(typing);
            terminal.step(&mut before, start, ANY);
            assert_eq!(
                terminal.write_all(),
                format!("\x1b[200~{wire}\x1b[201~").as_bytes()
            );

            let draw = format!("❯ {wire}");
            let mut screen = facade_screen::Screen::new(8, 3, 0);
            screen.observe_paint(true);
            screen.feed(draw.as_bytes());
            let view = screen.view();
            assert!(view.continues[1]);
            assert_eq!(view.cursor, (wire.len() - 6, 1));
            terminal.reading = facade_rules::read_box_for_screen(&rule.input, &screen, false);
            assert_eq!(terminal.reading.draft.as_deref(), Some("abcdef"));
            terminal.step(&mut before, start + Duration::from_millis(1), ANY);
            assert!(terminal.write_all().is_empty(), "restart before Enter");
            let proof = post
                .paste_messages(number)
                .unwrap()
                .draft
                .expect("the wrapped transport tail has a persisted draft proof");
            drop(before);

            let mut screen = facade_screen::Screen::new(8, 3, 0);
            screen.feed(draw.as_bytes());
            terminal.reading = facade_rules::read_box(&rule.input, &screen.view());
            let typing = MessageTyping::new(
                text.into(),
                number,
                deadline,
                Submission {
                    text: text.into(),
                    sender: Sender::person(),
                },
            );
            let mut after = typist_for("fake", &post);
            after.finish_paste(vec![typing], None, Some(proof));
            let now = start + Duration::from_millis(10);
            let wake = terminal
                .step(&mut after, now, ANY)
                .expect("a known draft can settle");
            assert_eq!(wake, now + Duration::from_millis(80));
            assert!(terminal.write_all().is_empty());
            terminal.step(&mut after, wake, ANY);
            assert_eq!(terminal.write_all(), b"\r", "submit only the saved draft");
            terminal.reading = input(InputState::Usable, None);
            terminal.step(&mut after, wake + Duration::from_millis(1), ANY);
            assert_eq!(became(&post, number), TYPED);
        }
    }

    #[test]
    fn only_a_blank_soft_continuation_can_prove_a_wrapped_transport_tail() {
        let rule = facade_rules::find("fake").unwrap().unwrap();
        for output in ["\x1b[2;2H", "\r\n ", " x", "        x\x1b[2;2H"] {
            let mut screen = facade_screen::Screen::new(8, 3, 0);
            screen.feed(format!("❯ abcdef{output}").as_bytes());
            let reading = facade_rules::read_box(&rule.input, &screen.view());
            assert_eq!(reading.draft.as_deref(), Some("abcdef"));
            assert!(
                reading.logical_draft("abcdef ").is_none(),
                "cursor movement, a hard line, or a continuation with other text cannot prove the tail: {output:?}"
            );
        }
    }

    #[test]
    fn a_draft_rewrapped_by_resize_remains_erasable_after_restart() {
        recover_rewrapped_draft(&"abcdefghij".repeat(6), 36);
        recover_rewrapped_draft(&format!("{} {}", "a".repeat(36), "b".repeat(23)), 36);
    }

    #[test]
    fn a_draft_keeps_its_proof_when_the_cli_preserves_or_hides_a_trailing_space() {
        let text = "hello ";
        let rule = facade_rules::find("fake").unwrap().unwrap();
        let read = |output: &str| {
            let mut screen = facade_screen::Screen::new(80, 24, 0);
            screen.feed(format!("❯ {output}").as_bytes());
            facade_rules::read_box(&rule.input, &screen.view())
        };
        for (before, after) in [("hello ", "hello"), ("hello", "hello ")] {
            let post = test_messages();
            let start = Instant::now();
            let deadline = start + Duration::from_secs(10);
            let (typing, number) = message(&post, text, deadline);
            let mut terminal = Terminal {
                reading: input(InputState::Usable, None),
                ..Terminal::default()
            };
            let mut original = typist_for("fake", &post);
            original.deliver(typing);
            terminal.step(&mut original, start, ANY);
            assert_eq!(terminal.write_all(), b"\x1b[200~hello \x1b[201~");
            terminal.reading = read(before);
            terminal.step(&mut original, start + Duration::from_millis(1), ANY);
            let proof = post.paste_messages(number).unwrap().draft;
            assert!(proof.is_some(), "the CLI drew {before:?}");
            assert_ne!(
                draft_digest(&read("hello\x1b[D\x1b[D"), text),
                proof.map(|p| p.digest)
            );

            let mut restarted = typist_for("fake", &post);
            restarted.finish_paste(
                vec![MessageTyping::new(
                    text.into(),
                    number,
                    deadline,
                    Submission {
                        text: text.into(),
                        sender: Sender::person(),
                    },
                )],
                None,
                proof,
            );
            terminal.reading = read(after);
            terminal.step(&mut restarted, deadline, ANY);
            assert_eq!(
                terminal.write_all(),
                vec![0x7f; text.len()],
                "the CLI redrew {after:?}"
            );
        }
    }

    #[test]
    fn an_expired_draft_can_be_erased_after_an_unissued_cleanup_crashes() {
        recover_interrupted_cleanup(0, false);
    }

    #[test]
    fn recovery_does_not_repeat_backspaces_already_written() {
        recover_interrupted_cleanup(2, false);
        recover_interrupted_cleanup(5, false);
    }

    #[test]
    fn a_confirmed_partial_cleanup_survives_the_receipt_grace() {
        recover_interrupted_cleanup(2, true);
    }

    fn fake_draft(row: usize, text: &str) -> BoxReading {
        let mut screen = facade_screen::Screen::new(80, 24, 0);
        screen.feed(format!("\x1b[{row};1H❯ {text}").as_bytes());
        let rule = facade_rules::find("fake").unwrap().unwrap();
        let reading = facade_rules::read_box(&rule.input, &screen.view());
        assert_eq!(reading.draft.as_deref(), Some(text.trim_end()));
        reading
    }

    fn recover_rewrapped_draft(text: &str, split_at: usize) {
        let rule = facade_rules::find("claude").unwrap().unwrap();
        let draw = |cols: u16, split: usize| {
            let mut screen = facade_screen::Screen::new(cols, 24, 0);
            let border = "─".repeat(cols as usize);
            let (tail, row, column) = if split < text.len() {
                let rest = text[split..].trim_start();
                (format!("\r\n  {rest}"), 3, 3 + rest.len())
            } else {
                (String::new(), 2, 3 + split)
            };
            screen.feed(
                format!(
                    "{border}\r\n❯\u{a0}{}{tail}\r\n{border}\x1b[{row};{column}H",
                    &text[..split]
                )
                .as_bytes(),
            );
            let reading = facade_rules::read_box(&rule.input, &screen.view());
            assert!(reading.draft_hidden().is_none());
            assert!(facade_rules::is_own_draft(
                &rule.paste,
                reading.draft.as_deref().unwrap(),
                text,
                None
            ));
            reading
        };
        let post = test_messages();
        let mut original = typist_for("claude", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let (typing, number) = message(&post, text, deadline);
        original.deliver(typing);
        terminal.step(&mut original, start, ANY);
        assert!(!terminal.write_all().is_empty());
        // Leave any proposed Enter unissued across the redraw and restart.
        terminal.reading = draw(80, text.len());
        terminal.offer_step(
            &mut original,
            start + Duration::from_millis(1),
            ANY,
            BoxWrites::Allowed,
            None,
        );
        assert!(post.paste_messages(number).unwrap().draft.is_some());
        terminal.reading = draw(40, split_at);
        terminal.offer_step(
            &mut original,
            start + Duration::from_millis(2),
            ANY,
            BoxWrites::Allowed,
            None,
        );
        assert!(terminal.write_all().is_empty());
        drop(original);

        let mut restarted = typist_for("claude", &post);
        restarted.finish_paste(
            vec![MessageTyping::new(
                text.into(),
                number,
                deadline,
                Submission {
                    text: text.into(),
                    sender: Sender::person(),
                },
            )],
            None,
            post.paste_messages(number).unwrap().draft,
        );
        terminal.step(&mut restarted, deadline, ANY);
        assert_eq!(terminal.write_all(), vec![0x7f; text.len()]);
    }

    fn recover_interrupted_cleanup(written: usize, redraw_after_grace: bool) {
        let post = test_messages();
        let text = "hello";
        let deadline = Instant::now();
        let (typing, number) = message(&post, text, deadline);
        let deliveries = post.delivery_handle();
        deliveries.begin_paste(&[number], None);
        let mut terminal = Terminal {
            reading: fake_draft(4, text),
            ..Terminal::default()
        };
        let mut first = typist_for("fake", &post);
        first.finish_paste(
            vec![typing],
            None,
            save_draft(&post, number, &terminal.reading),
        );
        terminal.step(&mut first, deadline, ANY);
        assert_eq!(terminal.queued, [0x7f; 5]);
        assert_eq!(terminal.written, 0);
        if written != 0 {
            assert!(first.before_write(0, written));
            first.wrote(written as u64);
        }
        terminal.written = written;
        let redrawn = if written == text.len() {
            input(InputState::Usable, None)
        } else {
            fake_draft(4, &text[..text.len() - written])
        };
        assert_eq!(became(&post, number), PENDING);
        drop(first);
        terminal.queued.clear();
        terminal.written = 0;

        let typing = MessageTyping::new(
            text.into(),
            number,
            deadline,
            Submission {
                text: text.into(),
                sender: Sender::person(),
            },
        );
        let mut second = typist_for("fake", &post);
        second.finish_paste(
            vec![typing],
            None,
            post.paste_messages(number).unwrap().draft,
        );
        let receipt_at = deadline + RESPONSE_GRACE;
        let redraw_at = if redraw_after_grace {
            // MSG-37. Without a new composer frame, the receipt can settle while cleanup waits.
            terminal.reading = input(InputState::Unknown, None);
            let before_receipt = receipt_at - Duration::from_millis(1);
            assert_eq!(
                terminal.step(&mut second, before_receipt, ANY),
                Some(receipt_at)
            );
            assert_eq!(became(&post, number), PENDING);
            assert!(terminal.write_all().is_empty());

            terminal.step(&mut second, receipt_at, ANY);
            assert_eq!(became(&post, number), NOT_KNOWN);
            assert!(terminal.write_all().is_empty());
            receipt_at
        } else {
            deadline
        };
        terminal.reading = redrawn;
        terminal.step(&mut second, redraw_at, ANY);
        assert_eq!(terminal.write_all(), vec![0x7f; text.len() - written]);
        terminal.reading = input(InputState::Usable, None);
        terminal.step(&mut second, receipt_at, ANY);
        assert!(post.paste_messages(number).unwrap().draft.is_none());
        if redraw_after_grace {
            assert_eq!(became(&post, number), NOT_KNOWN);
        } else {
            assert!(post.message(&format!("m{number}")).is_none());
        }
        assert!(!second.busy());
    }

    /// Message m24 of the Windows stress run whose Enter Grok Build 1.0.97 swallowed.
    const GROK_M24: &str = "📨 Message m24 from command line · no reply address: answer in your terminal\nperf-busy-10-3\ncount from 1 to 300, one number per line, no tools";

    /// A Grok Build screen recorded in the rules' tests, as the typist reads it.
    fn grok_recorded(label: &str) -> BoxReading {
        grok_recorded_as(label, "", "")
    }

    /// A recorded Grok Build screen with the first `from` in its rows changed to `to`.
    fn grok_recorded_as(label: &str, from: &str, to: &str) -> BoxReading {
        let frames = include_str!("../../../../rules/tests/input/grok.json");
        recorded_reading("grok", frames, label, from, to)
    }

    /// A screen recorded in the rules' tests for `cli`, from `frames`, with the first `from` in its
    /// rows changed to `to`, as the typist reads it.
    fn recorded_reading(cli: &str, frames: &str, label: &str, from: &str, to: &str) -> BoxReading {
        let frames: Vec<serde_json::Value> = serde_json::from_str(frames).unwrap();
        let frame = frames.iter().find(|frame| frame["label"] == label).unwrap();
        let rows = frame["rows"].as_array().unwrap();
        let cols = frame["cols"].as_u64().unwrap() as u16;
        let mut screen = facade_screen::Screen::new(cols, rows.len() as u16, 0);
        let mut drawn = String::from("\x1b[H\x1b[2J");
        let mut changed = from.is_empty();
        for (y, row) in rows.iter().enumerate() {
            let mut cells = row["cells"].as_str().unwrap().to_string();
            if !changed && cells.contains(from) {
                cells = cells.replacen(from, to, 1);
                changed = true;
            }
            drawn.push_str(&format!("\x1b[{};1H{cells}", y + 1));
        }
        assert!(changed, "{from} is in {label}");
        let (x, y) = (frame["cursor"]["x"].as_u64(), frame["cursor"]["y"].as_u64());
        drawn.push_str(&format!("\x1b[{};{}H", y.unwrap() + 1, x.unwrap() + 1));
        screen.feed(drawn.as_bytes());
        let rule = facade_rules::find(cli).unwrap().unwrap();
        facade_rules::read_box(&rule.input, &screen.view())
    }

    /// The screen `label` recorded in the rules' tests for `cli`, all of it drawn after a paste,
    /// as the typist reads it.
    fn painted_recording(cli: &str, frames: &str, label: &str) -> BoxReading {
        let frames: Vec<serde_json::Value> = serde_json::from_str(frames).unwrap();
        let frame = frames.iter().find(|frame| frame["label"] == label).unwrap();
        let rows = frame["rows"].as_array().unwrap();
        let cols = frame["cols"].as_u64().unwrap() as u16;
        let mut screen = facade_screen::Screen::new(cols, rows.len() as u16, 0);
        screen.observe_paint(true);
        let mut drawn = String::from("\x1b[H\x1b[2J");
        for (y, row) in rows.iter().enumerate() {
            let cells = row["cells"].as_str().unwrap();
            drawn.push_str(&format!("\x1b[{};1H{cells}", y + 1));
        }
        let (x, y) = (frame["cursor"]["x"].as_u64(), frame["cursor"]["y"].as_u64());
        drawn.push_str(&format!("\x1b[{};{}H", y.unwrap() + 1, x.unwrap() + 1));
        screen.feed(drawn.as_bytes());
        let rule = facade_rules::find(cli).unwrap().unwrap();
        facade_rules::read_box_for_screen(&rule.input, &screen, false)
    }

    /// An OpenCode 2.1.4 screen recorded in the rules' tests, as the typist reads it.
    fn opencode_recorded(label: &str) -> BoxReading {
        let frames = include_str!("../../../../rules/tests/input/opencode.json");
        recorded_reading("opencode", frames, label, "", "")
    }

    /// A Grok Build typist that pasted m24 into its empty box and pressed Enter over the draft the
    /// Windows run recorded. Returns it with its message's number and when the Enter went.
    fn grok_m24_entered(
        post: &Arc<Messages>,
        terminal: &mut Terminal,
    ) -> (Typist, u64, Instant, Told) {
        let mut typist = typist_for("grok", post);
        let start = Instant::now();
        let (typing, number, told) = message_told(post, GROK_M24, start + Duration::from_secs(300));
        typist.deliver(typing);
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        terminal.reading = grok_recorded("grok-1.0.97-windows/swallowed-enter");
        // Stable Grok Build drew no envelope: the rest of the draft is the paste exactly.
        assert_eq!(
            terminal.reading.draft.as_deref(),
            Some(&GROK_M24.replacen("📨", "", 1)[..])
        );
        let first = terminal.submit_draft(&mut typist, start + Duration::from_millis(20));
        terminal.step(&mut typist, first, ANY);
        (typist, number, first, told)
    }

    /// MSG-36. Grok Build 1.0.97 on Windows swallowed the Enter under load and drew nothing after
    /// it: after the rule's retry interval the unchanged draft gets one more Enter, which takes it.
    #[test]
    fn grok_presses_enter_again_over_the_draft_a_swallowed_enter_left() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, first, _) = grok_m24_entered(&post, &mut terminal);
        let retry = facade_rules::find("grok").unwrap().unwrap();
        let retry = retry.paste.retry_submit_time().expect("Grok Build retries");
        terminal.after_write = false;
        terminal.undrawn = true;
        terminal.step(&mut typist, first + retry - Duration::from_millis(1), ANY);
        assert!(terminal.write_all().is_empty());
        terminal.step(&mut typist, first + retry, ANY);
        assert_eq!(terminal.write_all(), b"\r");
        terminal.step(&mut typist, first + retry, ANY);

        terminal.after_write = true;
        terminal.undrawn = false;
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(&mut typist, first + retry + Duration::from_millis(50), ANY);
        assert_eq!(became(&post, number), TYPED);
        terminal.step(&mut typist, first + retry * 3, ANY);
        assert!(terminal.write_all().is_empty(), "one submission");
    }

    /// MSG-36. An Enter that Grok Build took clears its box: no second Enter follows.
    #[test]
    fn grok_presses_enter_once_when_its_box_clears() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, first, _) = grok_m24_entered(&post, &mut terminal);
        let rule = facade_rules::find("grok").unwrap().unwrap();
        let retry = rule.paste.retry_submit_time().unwrap();
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(&mut typist, first + Duration::from_millis(30), ANY);
        assert_eq!(became(&post, number), TYPED);
        for each in 1..=3 {
            terminal.step(&mut typist, first + retry * each, ANY);
            assert!(terminal.write_all().is_empty());
        }
    }

    /// MSG-36 and MSG-37. A draft the person changed by one character after the Enter is never
    /// pressed again or erased, and the message stays in the inbox.
    #[test]
    fn grok_never_retries_or_clears_a_draft_the_person_changed() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, first, _) = grok_m24_entered(&post, &mut terminal);
        typist.input_edited();
        terminal.reading = grok_recorded_as("grok-1.0.97-windows/swallowed-enter", "300", "301");
        let mut at = first;
        while at < first + Duration::from_secs(302) {
            at += Duration::from_millis(250);
            terminal.step(&mut typist, at, ANY);
            assert!(
                terminal.write_all().is_empty(),
                "nothing at {:?}",
                at - first
            );
        }
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            )
        );
    }

    /// A Grok Build typist whose three Enters over m24 were swallowed with nothing drawn, stepped
    /// to its deadline. Returns it with its message's number, its deadline and what its send is told.
    fn grok_m24_before_its_deadline(
        post: &Arc<Messages>,
        terminal: &mut Terminal,
    ) -> (Typist, u64, Instant, Told) {
        let (mut typist, number, first, told) = grok_m24_entered(post, terminal);
        terminal.after_write = false;
        terminal.undrawn = true;
        let deadline = first + Duration::from_secs(300);
        let mut enters = 1;
        let mut at = first;
        // The message's deadline is 300 s after its paste, a little before this one.
        while at + Duration::from_millis(100) < first + Duration::from_secs(299) {
            at += Duration::from_millis(100);
            terminal.step(&mut typist, at, ANY);
            for key in terminal.write_all() {
                assert_eq!(key, b'\r', "only Enters before the deadline");
                enters += 1;
            }
        }
        assert_eq!(enters, MAX_SUBMISSIONS);
        assert_eq!(became(post, number), PENDING);
        (typist, number, deadline, told)
    }

    /// The next message goes into the empty box and is submitted as usual.
    fn delivers_the_next_message(
        post: &Arc<Messages>,
        terminal: &mut Terminal,
        typist: &mut Typist,
        at: Instant,
    ) {
        let next = "perf-fan-10-3: reply with the single word ok";
        let (typing, number) = message(post, next, at + Duration::from_secs(300));
        typist.deliver(typing);
        terminal.after_write = true;
        terminal.undrawn = false;
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(typist, at, ANY);
        assert_eq!(
            terminal.write_all(),
            format!("\x1b[200~{next} \x1b[201~").as_bytes()
        );
        terminal.step(typist, at, ANY);
        terminal.reading = input(InputState::Draft, Some(next));
        let pressed = terminal.submit_draft(typist, at + Duration::from_millis(50));
        terminal.step(typist, pressed, ANY);
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(typist, pressed + Duration::from_millis(20), ANY);
        assert_eq!(became(post, number), TYPED);
    }

    /// What became of m24 after its deadline: not confirmed, its text and Enter written, and kept
    /// in the inbox. Its sender reads only what is known.
    fn reported_unconfirmed(post: &Messages, number: u64) {
        assert_eq!(
            became(post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            )
        );
        let delivery = post
            .message(&format!("m{number}"))
            .expect("kept, not withdrawn")
            .delivery;
        let said = facade_base::model::message::send_failure_text("m24", "#a1", &delivery, false);
        let facts = "The full message was entered. The submission key was pressed.";
        // MSG-54: what the input showed after Enter, where it is known, makes the reason.
        match delivery.seen.and_then(DeliverySeen::words) {
            Some(seen) => assert_eq!(
                said,
                format!(
                    "Message m24 to #a1 failed.\n{facts} Submission to #a1's CLI was not confirmed \
                     before the deadline ({seen}). Check the recipient's terminal before resending."
                )
            ),
            None => assert_eq!(
                said,
                format!(
                    "Message m24 to #a1 failed.\n{facts} Facade Framework could not confirm that \
                     the message was submitted. Check the recipient's terminal before resending."
                )
            ),
        }
    }

    /// MSG-37. When every Enter was swallowed and Grok Build drew nothing since, the deadline
    /// erases the unchanged paste it still shows, and the next message is delivered.
    #[test]
    fn grok_clears_its_own_draft_that_no_enter_took_and_delivers_the_next_message() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, deadline, _) = grok_m24_before_its_deadline(&post, &mut terminal);
        terminal.step(&mut typist, deadline, ANY);
        let erase = terminal.write_all();
        assert!(erase.len() >= GROK_M24.chars().count() && erase.iter().all(|key| *key == 0x7f));
        terminal.after_write = true;
        terminal.undrawn = false;
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(&mut typist, deadline + Duration::from_millis(20), ANY);
        reported_unconfirmed(&post, number);
        delivers_the_next_message(
            &post,
            &mut terminal,
            &mut typist,
            deadline + Duration::from_millis(40),
        );
    }

    /// MSG-37. A second check between the offer of the deadline's erase and its issue, as a new
    /// delivery or output elsewhere on the screen starts, offers the same erase again.
    #[test]
    fn grok_keeps_its_deadline_erase_through_a_second_check_before_its_issue() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, deadline, _) = grok_m24_before_its_deadline(&post, &mut terminal);
        let offered = terminal.offer_step(&mut typist, deadline, ANY, BoxWrites::Allowed, None);
        assert!(!offered.write.is_empty() && offered.write.iter().all(|key| *key == 0x7f));
        let again = terminal.offer_step(
            &mut typist,
            deadline + Duration::from_millis(1),
            ANY,
            BoxWrites::Allowed,
            None,
        );
        assert_eq!(
            again.write, offered.write,
            "the second check keeps the erase"
        );
        typist.delivery_issued(
            again.delivery.expect("an erase"),
            terminal.queued.len() as u64,
            again.write.len(),
        );
        terminal.queued.extend(again.write);
        terminal.write_all();
        terminal.after_write = true;
        terminal.undrawn = false;
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(&mut typist, deadline + Duration::from_millis(20), ANY);
        reported_unconfirmed(&post, number);
        delivers_the_next_message(
            &post,
            &mut terminal,
            &mut typist,
            deadline + Duration::from_millis(40),
        );
    }

    /// MSG-37. An empty box painted after the erase was offered but before it was issued may come
    /// from a late Enter that took the message: it is reported unconfirmed, never withdrawn, and
    /// the next message is delivered.
    #[test]
    fn grok_reports_a_box_emptied_before_its_erase_as_unconfirmed() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let (mut typist, number, deadline, _) = grok_m24_before_its_deadline(&post, &mut terminal);
        let offered = terminal.offer_step(&mut typist, deadline, ANY, BoxWrites::Allowed, None);
        assert!(!offered.write.is_empty() && offered.write.iter().all(|key| *key == 0x7f));
        terminal.after_write = true;
        terminal.undrawn = false;
        terminal.reading = grok_recorded("grok-1.0.97-windows/cleared");
        terminal.step(&mut typist, deadline + Duration::from_millis(1), ANY);
        assert!(
            terminal.write_all().is_empty(),
            "no Backspace into the empty box"
        );
        reported_unconfirmed(&post, number);
        delivers_the_next_message(
            &post,
            &mut terminal,
            &mut typist,
            deadline + Duration::from_millis(40),
        );
    }

    /// W OpenCode m129: the message got its Enter, OpenCode took it and cleared its composer, and
    /// the typist could not tie that empty frame to the Enter, so the deadline found the box empty
    /// with no frame drawn after the last write. Returns the typist past that deadline, the
    /// message's number and when the deadline passed. With `waiting`, another message was queued
    /// while the first was pending; its number comes back too.
    fn opencode_m129_past_its_deadline(
        post: &Arc<Messages>,
        terminal: &mut Terminal,
        waiting: bool,
        left: BoxReading,
    ) -> (Typist, u64, Instant, Option<u64>) {
        let mut typist = typist_for("opencode", post);
        let start = Instant::now();
        let text = "perf-busy-50-30\ncount from 1 to 300, one number per line, no tools";
        let (typing, number) = message(post, text, start + Duration::from_secs(300));
        typist.deliver(typing);
        terminal.reading = opencode_recorded("opencode-2.1.4/empty");
        assert_eq!(terminal.reading.info.state, InputState::Usable);
        terminal.step(&mut typist, start, ANY);
        assert!(terminal.write_all().starts_with(b"\x1b[200~"));
        terminal.step(&mut typist, start, ANY);
        terminal.reading = input(InputState::Draft, Some(text));
        let pressed = terminal.submit_draft(&mut typist, start + Duration::from_millis(20));
        terminal.step(&mut typist, pressed, ANY);
        let next = waiting.then(|| {
            let (typing, next) = message(
                post,
                "perf-fan-50-30: reply ok",
                start + Duration::from_secs(600),
            );
            typist.deliver(typing);
            next
        });
        // No frame after the Enter is seen as its own from here on.
        terminal.after_write = false;
        terminal.reading = left;
        let mut at = pressed;
        while at < start + Duration::from_secs(300) {
            at += Duration::from_secs(1);
            terminal.step(&mut typist, at, ANY);
            if at < start + Duration::from_secs(300) {
                assert!(
                    terminal.write_all().is_empty(),
                    "nothing typed at {:?}",
                    at - start
                );
            }
        }
        assert_eq!(
            became(post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            ),
            "never confirmed"
        );
        (typist, number, at, next)
    }

    /// The next message goes into OpenCode's empty box and is submitted as usual.
    fn opencode_delivers(
        post: &Messages,
        terminal: &mut Terminal,
        typist: &mut Typist,
        number: u64,
        text: &str,
        at: Instant,
    ) {
        terminal.after_write = true;
        terminal.reading = opencode_recorded("opencode-2.1.4/empty");
        terminal.step(typist, at, ANY);
        assert_eq!(
            terminal.write_all(),
            format!("\x1b[200~{text} \x1b[201~").as_bytes()
        );
        terminal.step(typist, at, ANY);
        terminal.reading = input(InputState::Draft, Some(text));
        let pressed = terminal.submit_draft(typist, at + Duration::from_millis(20));
        terminal.step(typist, pressed, ANY);
        terminal.reading = opencode_recorded("opencode-2.1.4/empty");
        terminal.step(typist, pressed + Duration::from_millis(20), ANY);
        assert_eq!(became(post, number), TYPED);
    }

    /// MSG-37. After the deadline, a complete empty composer releases the failed delivery even
    /// though the CLI drew nothing after its Enter; the receipt stays unconfirmed, and a message
    /// sent afterwards is pasted, submitted and delivered.
    #[test]
    fn an_empty_composer_releases_a_failed_delivery_for_the_next_message() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let empty = opencode_recorded("opencode-2.1.4/empty");
        let (mut typist, number, at, _) =
            opencode_m129_past_its_deadline(&post, &mut terminal, false, empty);
        assert!(
            !typist.occupies_input(),
            "the failed delivery let go of the input"
        );
        let next = "perf-many-50-30: reply ok";
        let (typing, next_number) = message(&post, next, at + Duration::from_secs(300));
        typist.deliver(typing);
        opencode_delivers(&post, &mut terminal, &mut typist, next_number, next, at);
        assert_eq!(
            became(&post, number),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            )
        );
    }

    /// MSG-37. A message queued while the failed delivery was pending goes in once it lets go.
    #[test]
    fn an_empty_composer_releases_a_failed_delivery_for_a_message_that_waited() {
        let post = test_messages();
        let mut terminal = Terminal::default();
        let empty = opencode_recorded("opencode-2.1.4/empty");
        let (mut typist, _, at, next) =
            opencode_m129_past_its_deadline(&post, &mut terminal, true, empty);
        terminal.step(&mut typist, at + Duration::from_millis(1), ANY);
        assert!(
            terminal.queued[terminal.written..].starts_with(b"\x1b[200~perf-fan-50-30"),
            "the waiting message is pasted on the same empty reading, without a new frame"
        );
        opencode_delivers(
            &post,
            &mut terminal,
            &mut typist,
            next.unwrap(),
            "perf-fan-50-30: reply ok",
            at,
        );
    }

    /// MSG-37. A composer that still shows the draft, or shows a person's text, keeps the failed
    /// delivery waiting for a frame drawn after its write: nothing is erased or typed.
    #[test]
    fn a_composer_with_text_does_not_release_a_failed_delivery() {
        let draft = input(
            InputState::Draft,
            Some("perf-busy-50-30\ncount from 1 to 300, one number per line, no tools"),
        );
        for left in [draft, opencode_recorded("opencode-2.1.4/typed")] {
            assert_eq!(left.info.state, InputState::Draft);
            let post = test_messages();
            let mut terminal = Terminal::default();
            let (mut typist, _, at, next) =
                opencode_m129_past_its_deadline(&post, &mut terminal, true, left);
            assert!(typist.occupies_input());
            terminal.step(&mut typist, at + Duration::from_secs(1), ANY);
            assert!(terminal.write_all().is_empty());
            assert_eq!(became(&post, next.unwrap()), PENDING);
        }
    }

    /// The characters that the console host gives a CLI not in win32-input-mode for key-down
    /// records with virtual key 0: each record's UTF-16 unit (`TerminalInput::HandleKey`).
    fn characters_of_records(bytes: &[u8]) -> Vec<u8> {
        let units: Vec<u16> = std::str::from_utf8(bytes)
            .unwrap()
            .split_terminator('_')
            .map(|record| {
                let fields: Vec<&str> = record.strip_prefix("\x1b[").unwrap().split(';').collect();
                assert_eq!(
                    (fields[0], fields[1], fields[3], fields[4], fields[5]),
                    ("0", "0", "1", "0", "1"),
                    "{record:?}"
                );
                fields[2].parse().unwrap()
            })
            .collect();
        String::from_utf16(&units).unwrap().into_bytes()
    }

    /// MSG-33: on Windows, Oh My Pi's message goes in as key-down records, its paste brackets and
    /// line breaks too. Oh My Pi turns on win32-input-mode itself and keeps a plain paste's content
    /// as it arrives, where the console host has made each return an Enter record.
    #[test]
    fn msg_33_omp_gets_its_message_as_key_records_on_windows() {
        let post = test_messages();
        let mut typist = typist_for("omp", &post);
        typist.typing = facade_rules::key_records_typing_on(typist.rule.unwrap(), true);
        let mut terminal = Terminal {
            reading: input(InputState::Usable, None),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, _) = message(&post, "📨 first\nsecond", start + Duration::from_secs(8));
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        let paste = terminal.write_all();
        assert_eq!(
            paste,
            key_down_records("\x1b[200~📨 first\rsecond \x1b[201~"),
            "{:?}",
            String::from_utf8_lossy(&paste)
        );
    }

    /// MSG-33: on Windows only Oh My Pi's rule asks for key records, and only for its paste. Every
    /// other built-in CLI writes the same bytes as before, and every CLI's keys go as before. Oh My
    /// Pi's records carry the characters of the paste it got before, which the console host gives
    /// it where it is not in win32-input-mode.
    #[test]
    fn msg_33_on_windows_only_omp_pastes_key_records() {
        let text = "📨 Message m35 from command line · no reply address: answer in your \
                    terminal\nperf-busy-25-11\r\ncount from 1 to 3, no tools ";
        for rule in facade_rules::rules().unwrap() {
            let cli = rule.cli.as_str();
            let console = facade_rules::console_typing_on(rule, true);
            let typing = console.or_else(|| facade_rules::key_records_typing_on(rule, true));
            let bytes = |typing: Option<ConsoleTyping>| {
                let mut paste = Vec::new();
                Stroke::Paste(text.into()).write(ANY, typing, &mut paste);
                assert!(
                    paste.len() <= Stroke::Paste(text.into()).most_bytes(typing),
                    "{cli}"
                );
                let mut keys = Vec::new();
                for key in [
                    Key::Character('x'),
                    Key::Character('界'),
                    Key::Character('📨'),
                    Key::Enter,
                ] {
                    Stroke::Key(key).write(ANY, typing, &mut keys);
                }
                (paste, keys)
            };
            let (before, now) = (bytes(console), bytes(typing));
            assert_eq!(before.0 != now.0, cli == "omp", "{cli}");
            assert_eq!(now.1, before.1, "{cli}");
            if cli == "omp" {
                assert_eq!(characters_of_records(&now.0), before.0);
                assert!(before.0.starts_with(b"\x1b[200~\xf0\x9f\x93\xa8"));
            }
        }
    }
}
