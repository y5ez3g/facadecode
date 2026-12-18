//! Serializes program input and submits messages over the CLI's own draft.
//! The actor owns terminal I/O; byte receipts anchor every delay to actual writes.

/// How long the watched rows stay still before the typist goes on (MSG-33, MSG-34).
pub(super) const QUIET: Duration = Duration::from_millis(200);
/// Extra time to hold the person's keys beyond the estimated paste time (MSG-39).
/// Allow for a slow redraw and then a quiet interval, up to the delivery deadline.
const KEYS_HELD_TIMEOUT: Duration = SLOWEST_DRAW.saturating_add(QUIET);

pub(super) mod input_gate;
mod plain_box;
mod posting;
use std::collections::VecDeque;
use std::time::Duration;

use super::reading::Reading;
use facade_base::api_v1::daemon::InputStep;
use facade_base::key_input::{Key, MAX_INPUT_BYTES, MAX_KEYS, PASTE_END, PASTE_START};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::terminal::{key_down_records, key_down_records_len};
use facade_base::{
    model::agent::WaitKind,
    model::message::{DeliveryFailure, TextWritten},
    model::terminal::first_control,
};
use facade_rules::input_box::Shape;
use facade_rules::{ConsoleTyping, PasteRule, Rule};
use facade_screen::ScreenView;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::person::{ComposerKey, PersonKeys};
use super::{ESCAPE_DELAY, SLOWEST_DRAW, Submission};
use crate::Sender;
use crate::messages::{DeliveryHandle, Outcome};

const PASTE_DELAY: Duration = Duration::from_millis(100);
const READ_INTERVAL: Duration = Duration::from_millis(500);
const KNOWN_KEYS: &str = "Supported keys: Enter (Return), Escape (Esc), Tab, Shift+Tab, Backspace, \
                          Delete, Up, Down, Left, Right (ArrowUp, ArrowDown, ArrowLeft, \
                          ArrowRight), Home, End, PageUp, PageDown, Space, Ctrl+A to Ctrl+Z, or \
                          one non-control Unicode character. Key names are case-insensitive";

/// Terminal modes and compose controls sampled by the actor.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Modes {
    pub(crate) bracketed_paste: bool,
    pub(crate) application_cursor_keys: bool,
}

/// Calls can proceed while the actor holds automatic input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxWrites {
    Allowed,
    /// Someone else's keys go first: receipts, readings and deadlines are still followed.
    ObserveOnly,
}

/// The input as a step reads it.
pub(crate) struct InputObservation {
    pub(crate) current: Reading,
    /// The CLI's current global report that it needs a person, even with an old composer frame.
    pub(crate) native_wait: Option<WaitKind>,
    /// When the person's last key came (MSG-29).
    pub(crate) person_key: Option<Instant>,
    /// Whether a key of the person's may be in the box with the message (MSG-39).
    pub(crate) box_decides: bool,
}

/// What changes for a delivery once the terminal takes its write.
#[derive(Clone, Copy, Debug)]
pub(super) enum DeliveryWrite {
    Paste,
    /// Backspace for the symbol shown at this row and cell.
    Retract((usize, usize)),
    Body,
    Submit,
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
    pub(super) answer: Option<oneshot::Sender<Result<(), ErrorBody>>>,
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
                answer: Some(answer),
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
    /// Whether the typist may still make the first probe for this message (MSG-33).
    may_probe: bool,
    /// Records when the typist took the symbol back. If the draft disappeared while the typist was
    /// taking the symbol back, the watched rows need not change again (MSG-29).
    retracted: Option<Retracted>,
}

/// What the typist records when it takes back a message's symbol (MSG-33).
#[derive(Clone, Debug)]
struct Retracted {
    at: Instant,
    /// The frame before the write, kept only if the symbol landed beside text.
    beside_text: Option<ScreenView>,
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
            may_probe: true,
            retracted: None,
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
        let (head, body) = posting::split(text);
        paste_size(head, console) + paste_size(body, console) + Key::Enter.most_bytes()
    }
}

/// A byte range already handed to the actor, with stroke boundaries for partial failures.
struct Receipt {
    writer: Writer,
    offset: u64,
    boundaries: Vec<u64>,
    arrived: Option<Instant>,
    delay: Duration,
}

/// Whose write a receipt is for. An answer to a question can go while a message waits for its Enter:
/// what settles the message leaves the answer's receipt to its call (MSG-30, MSG-37).
#[derive(Clone, Copy)]
enum Writer {
    Call,
    /// The one stroke of a call that a start types into a CLI's panel.
    StartupCall(ToolReceipt),
    Delivery,
    /// The delivery's submission key, even if its deadline passes while pending.
    Submission,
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

    fn is_call(&self) -> bool {
        matches!(self.writer, Writer::Call | Writer::StartupCall(_))
    }

    fn complete(&self, written: u64) -> bool {
        match self.writer {
            Writer::StartupCall(tool) => matches!(tool, ToolReceipt::Written(_)),
            _ => self.arrived.is_some() || written >= self.end(),
        }
    }

    fn progress(&self, written: u64) -> (usize, bool) {
        if matches!(
            self.writer,
            Writer::StartupCall(ToolReceipt::AwaitingHandoff)
        ) {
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
    posting: posting::Posting,
    /// Those whose delivery has not ended.
    messages: Vec<MessageTyping>,
    text: String,
    began: Instant,
    paste_deadline: Instant,
    hold_until: Instant,
    edited: bool,
    phase: DeliveryPhase,
    /// The terminal acknowledged the single Enter (MSG-36).
    enter_written: bool,
    evidence: DeliveryEvidence,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeliveryEvidence {
    Pending,
    InteractionAfterWrite,
}

#[derive(Clone, Copy)]
enum DeliveryPhase {
    /// Persistence allows the paste, but no terminal write was issued.
    AwaitingPaste,
    /// The paste goes in, and its submission key over its draft.
    Draft,
    /// Its submission key goes, and the paste leaves the input.
    Submitting,
    /// The delivery was reported failed. What it typed stays, and keeps the input until a
    /// reading shows that it left or a person edits it.
    Failed,
}

impl Batch {
    fn trace(&self, stage: &'static str, n: u64) {
        for message in &self.messages {
            facade_base::perf_mark!(stage, facade_base::perf::MessageKey(message.number), n);
        }
    }

    /// A question before proof leaves the outcome uncertain even if another Enter later takes
    /// the draft. Keep the actual terminal write facts.
    fn outcome(&self, outcome: Outcome) -> Outcome {
        if self.evidence != DeliveryEvidence::InteractionAfterWrite {
            return outcome;
        }
        let (text_written, enter_written) = match outcome {
            Outcome::Typed => (TextWritten::Full, Some(self.enter_written)),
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

    fn deadline(&self) -> Option<Instant> {
        (!self.messages.is_empty()).then_some(self.paste_deadline)
    }

    /// The most bytes that have yet to go to the terminal, which counts those it has (DAPI-34,
    /// TERM-17).
    fn held(&self, console: Option<ConsoleTyping>) -> usize {
        let (_, body) = posting::split(&self.text);
        let submit = Key::Enter.most_bytes();
        match self.phase {
            DeliveryPhase::Draft if self.posting.body_sent => submit,
            DeliveryPhase::Draft if self.posting.taken_back.is_none() => {
                paste_size(body, console) + submit
            }
            // A symbol taken back goes again, with the rest (MSG-33).
            DeliveryPhase::AwaitingPaste | DeliveryPhase::Draft => {
                MessageTyping::bytes_for(&self.text, console)
            }
            DeliveryPhase::Submitting | DeliveryPhase::Failed => 0,
        }
    }
}

/// Serial input state. The actor calls it exclusively; it never writes a PTY or takes a lock.
pub(crate) struct Typist {
    /// MSG-33. The complete frame the last read of the CLI's output ended in.
    view: Option<ScreenView>,
    /// How many complete frames the typist read, and how many of them changed the rows it
    /// watches: a delivery's writes are compared with what was read after them.
    frames: u64,
    changes: u64,
    watch: posting::Watch,
    /// MSG-33. The box of the last message delivered, which the next one looks for.
    pub(in crate::agent) stored: Option<Shape>,
    /// What the input showed when last read (MSG-54).
    seen: posting::Seen,
    pub(super) native_working: bool,
    deliveries: DeliveryHandle,
    rule: Option<&'static Rule>,
    /// How the CLI takes typing where it reads console input records.
    console: Option<ConsoleTyping>,
    /// How the typist writes for the CLI: as `console` says, else with its paste as key-down
    /// records where the CLI's rule asks for that on Windows (MSG-33).
    typing: Option<ConsoleTyping>,
    /// Whether to remove all trailing whitespace from a message if that whitespace includes a line
    /// break (MSG-33).
    drops_final_breaks: bool,
    pub(super) calls: VecDeque<Typing>,
    current: Option<Typing>,
    inbox: VecDeque<MessageTyping>,
    batch: Option<Batch>,
    receipt: Option<Receipt>,
    submitted: Option<Submission>,
    entered: bool,
    paste_held: bool,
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
    /// Adds the current input reading, the CLI and any available screen log position to the failure
    /// warning (MSG-54).
    pub(crate) fn line(
        &self,
        to: &str,
        evidence: &str,
        cli: &str,
        screen: Option<(u64, u64)>,
    ) -> String {
        let reason = match self.outcome {
            Outcome::Withdrawn { reason, .. } | Outcome::Failed { reason, .. } => reason,
            Outcome::Typed => DeliveryFailure::Unknown,
        };
        let mut line = format!(
            "{}: {evidence}",
            crate::messages::failure_warning(&self.from, self.number, to, reason)
        );
        line.push_str(&format!("; cli {cli}"));
        if let Some((generation, record)) = screen {
            line.push_str(&format!("; screen {to}/{generation}.log record {record}"));
        }
        line
    }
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

impl Typist {
    /// Uses the supplied delivery handle; later message operations may synchronously persist data.
    pub(crate) fn new(
        rule: Option<&'static Rule>,
        console: Option<ConsoleTyping>,
        deliveries: DeliveryHandle,
    ) -> Typist {
        Self {
            view: None,
            frames: 0,
            changes: 0,
            watch: posting::Watch::default(),
            stored: None,
            seen: posting::Seen::default(),
            native_working: false,
            deliveries,
            rule,
            console,
            typing: console.or_else(|| rule.and_then(facade_rules::key_records_typing)),
            drops_final_breaks: rule.is_some_and(facade_rules::drops_final_breaks),
            calls: VecDeque::new(),
            current: None,
            inbox: VecDeque::new(),
            batch: None,
            receipt: None,
            submitted: None,
            entered: false,
            paste_held: false,
            failed: Vec::new(),
        }
    }

    /// MSG-41. The box that a replaced daemon stored for this run (MSG-33).
    pub(crate) fn with_stored(mut self, stored: Option<Shape>) -> Typist {
        self.stored = stored;
        self
    }

    /// The messages that failed since the last call, for the daemon's log.
    pub(crate) fn take_failures(&mut self) -> Vec<FailureNote> {
        std::mem::take(&mut self.failed)
    }

    /// The name of the CLI whose input this typist types into, where it has a rule.
    pub(crate) fn cli(&self) -> Option<&'static str> {
        self.rule.map(|rule| rule.cli.as_str())
    }

    /// Establishes the offset of the actor's one startup stroke at its system handoff.
    pub(super) fn tool_write_issued(&mut self, offset: u64) {
        let receipt = self
            .receipt
            .as_mut()
            .filter(|receipt| {
                matches!(
                    receipt.writer,
                    Writer::StartupCall(ToolReceipt::AwaitingHandoff)
                )
            })
            .expect("the startup stroke awaits handoff");
        let [end] = receipt.boundaries.as_mut_slice() else {
            unreachable!("a startup intent offers one stroke");
        };
        *end = offset + (*end - receipt.offset);
        receipt.offset = offset;
        receipt.writer = Writer::StartupCall(ToolReceipt::Issued);
    }

    /// Returns the terminal's write time once the current startup stroke reaches its full range.
    pub(super) fn note_tool_write(
        &mut self,
        written: u64,
        written_at: Option<Instant>,
    ) -> Option<Instant> {
        let at = written_at?;
        let receipt = self.receipt.as_mut().filter(|receipt| {
            matches!(receipt.writer, Writer::StartupCall(ToolReceipt::Issued))
                && written >= receipt.end()
        })?;
        receipt.writer = Writer::StartupCall(ToolReceipt::Written(at));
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

    /// Account for completed writes before stepping a call or a delivery.
    pub(crate) fn step(
        &mut self,
        now: Instant,
        written: u64,
        queued: u64,
        modes: Modes,
        writes: BoxWrites,
        observe: &dyn Fn() -> InputObservation,
    ) -> Step {
        if let Some(receipt) = &mut self.receipt
            && receipt.arrived.is_none()
        {
            if !receipt.complete(written) {
                return self.stalled(now, written, observe);
            }
            let arrived = match receipt.writer {
                Writer::StartupCall(ToolReceipt::Written(at)) => at,
                _ => now,
            };
            receipt.arrived = Some(arrived);
            // MSG-33. Stillness counts from the last key the typist wrote.
            self.watch.wrote(arrived);
            if let Some(call) = &mut self.current {
                call.completed += receipt.boundaries.len();
            } else if let Some(batch) = &mut self.batch
                && matches!(receipt.writer, Writer::Submission)
            {
                batch.enter_written = true;
                batch.trace("c1.typist.enter", 1);
                #[cfg(debug_assertions)]
                crate::gate_for_test("message-enter-written");
            }
        }
        if let Some(call) = self.current.take_if(|c| c.strokes.is_empty()) {
            if let Some(submission) = call.submission {
                self.submitted = Some(*submission);
            }
            let _ = call.answer.map(|a| a.send(Ok(())));
        }
        let pause = self
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.paused(now));
        if self.current.is_none()
            && (self.calls.is_empty() || self.pasting() && !observe().waiting())
        {
            return self.advance_delivery(now, modes, writes, observe, pause);
        }
        if let Some(at) = pause {
            return Step::wait(Some(at));
        }
        self.current = self.current.take().or_else(|| self.calls.pop_front());
        self.take_over();
        let step = self.emit_call(now, queued, modes);
        if !step.write.is_empty() && self.batch.is_some() && !observe().waiting() {
            self.input_edited();
        }
        step
    }

    /// Stops every call and delivery with its actual write progress; delivery persistence may block.
    pub(crate) fn fail_all(&mut self, written: u64, why: &str) {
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
            let _ = call.answer.map(|a| a.send(response));
        }
        for call in self.calls.drain(..) {
            let error = ErrorBody::new(Reason::Ended, format!("{why}; nothing was typed"));
            let _ = call.answer.map(|a| a.send(Err(error)));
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
    }

    pub(super) fn take_over(&mut self) {
        self.batch
            .take_if(|batch| matches!(batch.phase, DeliveryPhase::Failed));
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
    /// Suspends new pastes during takeover and tells the actor to withdraw an unissued first
    /// paste. Reopens its messages for the next daemon if the reservation can be released.
    pub(crate) fn hold_pastes(&mut self) -> bool {
        self.paste_held = true;
        let reserved = self
            .batch
            .take_if(|batch| matches!(batch.phase, DeliveryPhase::AwaitingPaste));
        let Some(batch) = reserved else {
            return false;
        };
        self.give_back(batch);
        true
    }
    /// Releases the reservation and returns the unwritten message to the queue with its original
    /// deadline. The attempt does not count as a probe (MSG-33). If the release fails, the typist
    /// keeps the batch and its reservation for another attempt.
    fn give_back(&mut self, batch: Batch) -> bool {
        let released = self
            .deliveries
            .release_unissued_paste(&numbers(&batch.messages));
        if released {
            self.inbox.extend(batch.messages);
        } else {
            self.batch = Some(batch);
        }
        released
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
        self.types_calls() || self.reads_input()
    }
    /// Reads whether delivery has passed persistence and awaits settlement; no I/O or locks.
    pub(crate) fn pasting(&self) -> bool {
        self.batch.as_ref().is_some_and(|batch| match batch.phase {
            DeliveryPhase::Failed => false,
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

    /// Whether this batch's Enter was issued and can be confirmed by an empty frame.
    pub(super) fn awaiting_submission_confirmation(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| matches!(batch.phase, DeliveryPhase::Submitting))
    }

    /// Reads whether a paste is or may be in the input, delivered or not; no I/O or locks.
    pub(crate) fn occupies_input(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| !matches!(batch.phase, DeliveryPhase::AwaitingPaste))
    }
    /// Whether a message the typist began may be in the input and no person edited it since.
    pub(crate) fn owns_draft(&self) -> bool {
        self.batch.as_ref().is_some_and(|batch| {
            !batch.edited && !matches!(batch.phase, DeliveryPhase::AwaitingPaste)
        })
    }

    /// Whether a message whose delivery has not ended is in the input, all of it or a part.
    pub(super) fn message_in_input(&self) -> bool {
        self.pasting() && self.occupies_input()
    }

    /// Tracks a native question or a complete menu after an actual delivery write.
    pub(super) fn saw_delivery_interaction(&mut self, after_paste: bool, after_write: bool) {
        if let Some(batch) = &mut self.batch
            && !matches!(batch.phase, DeliveryPhase::AwaitingPaste)
            && !(batch.posting.body_sent && matches!(batch.phase, DeliveryPhase::Draft))
            && (after_paste
                || after_write
                    && (matches!(batch.phase, DeliveryPhase::Submitting) || batch.enter_written))
        {
            batch.evidence = DeliveryEvidence::InteractionAfterWrite;
        }
    }

    /// MSG-30, MSG-37. A question showed while some of the message's text was still to go: the
    /// rest of it stays out, also where the question is gone by the end of the same read.
    pub(super) fn stop_text(&mut self) {
        if let Some(batch) = &mut self.batch
            && matches!(batch.phase, DeliveryPhase::Draft)
        {
            batch.posting.stopped = true;
        }
    }

    /// Whether what is left of the message's text may still go.
    pub(super) fn text_goes_on(&self) -> bool {
        self.batch
            .as_ref()
            .is_none_or(|batch| !batch.posting.stopped)
    }

    /// Until when keys wait for the paste in the input, so that they do not mix into it; no I/O or
    /// locks.
    pub(crate) fn paste_hold_until(&self) -> Option<Instant> {
        let batch = self.batch.as_ref()?;
        match batch.phase {
            DeliveryPhase::AwaitingPaste | DeliveryPhase::Draft | DeliveryPhase::Submitting => {
                Some(batch.hold_until)
            }
            DeliveryPhase::Failed => None,
        }
    }
    /// A person can now change the input.
    pub(crate) fn input_edited(&mut self) {
        if let Some(batch) = &mut self.batch {
            batch.edited = true;
        }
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

    fn emit_call(&mut self, now: Instant, offset: u64, modes: Modes) -> Step {
        let expired = |c: &mut Typing| c.start_by.is_some_and(|at| at <= now);
        if let Some(call) = self.current.take_if(expired) {
            let error = crate::effect_deadline_passed();
            let _ = call.answer.map(|a| a.send(Err(error)));
            return Step::wait(Some(now));
        }
        let paste_rule = self.paste_rule();
        let call = self.current.as_mut().expect("active call");
        let mut receipt = Receipt {
            writer: match call.tool_start_deadline {
                Some(_) => Writer::StartupCall(ToolReceipt::AwaitingHandoff),
                None => Writer::Call,
            },
            offset,
            boundaries: Vec::new(),
            arrived: None,
            delay: Duration::ZERO,
        };
        let mut result = Step::default();
        while let Some(stroke) = call.strokes.pop_front() {
            let before = result.write.len();
            stroke.write(modes, self.typing, &mut result.write);
            match &stroke {
                Stroke::Paste(text) => {
                    result.composer.push(ComposerKey::Paste);
                    ComposerKey::append(
                        &mut result.composer,
                        ComposerKey::Text(Some(text.as_bytes().to_vec())),
                    );
                    result.composer.push(ComposerKey::PasteEnd);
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
        self.receipt = Some(receipt);
        result
    }

    /// MSG-37. The marker that closes a paste, written as the paste was: as key-down records where
    /// the typist writes them, such as for Oh My Pi on Windows, else as it is.
    pub(super) fn paste_closer(&self) -> Vec<u8> {
        if key_records(self.typing) {
            key_down_records("\x1b[201~")
        } else {
            PASTE_END.to_vec()
        }
    }

    fn stalled(
        &mut self,
        now: Instant,
        written: u64,
        observe: &dyn Fn() -> InputObservation,
    ) -> Step {
        let Some(batch) = self
            .batch
            .as_ref()
            .filter(|b| !matches!(b.phase, DeliveryPhase::Failed))
        else {
            return Step::default();
        };
        let Some(deadline) = batch.deadline() else {
            return Step::default();
        };
        // The receipt of a call that answers a question is the call's: the delivery wrote nothing
        // since, and only its deadline ends it here (MSG-37).
        let draft = matches!(batch.phase, DeliveryPhase::Draft)
            && self.receipt.as_ref().is_some_and(|r| !r.is_call());
        if now < deadline
            && !(draft
                && (batch.edited
                    || batch.posting.stopped
                    || batch.evidence == DeliveryEvidence::InteractionAfterWrite
                    || observe().waiting()))
        {
            return Step::wait(Some(deadline));
        }
        if matches!(batch.phase, DeliveryPhase::AwaitingPaste) {
            let batch = self.batch.take().expect("the reserved paste");
            if observe().waiting() {
                self.seen = posting::Seen::Dialog;
            }
            let reason = self.seen.reason();
            return self.expire_reserved_paste(batch, now, reason);
        }
        let (text_written, enter_written) = self.delivery_progress(batch, written);
        let outcome = batch.outcome(Outcome::Failed {
            reason: DeliveryFailure::SubmissionUnconfirmed,
            text_written,
            enter_written,
            seen: None,
        });
        let batch = self.batch.as_mut().expect("stalled delivery");
        // The sender does not wait for the writes still without a receipt.
        batch.phase = DeliveryPhase::Failed;
        if draft {
            self.receipt = None;
        }
        settle_noting(
            &self.deliveries,
            &mut self.failed,
            &numbers(&batch.messages),
            outcome,
        );
        Step::default()
    }

    fn delivery_progress(&self, batch: &Batch, written: u64) -> (TextWritten, Option<bool>) {
        if batch.enter_written {
            return (TextWritten::Full, Some(true));
        }
        // A call writes only once all the delivery wrote before arrived.
        let full = self
            .receipt
            .as_ref()
            .is_some_and(|receipt| receipt.is_call() || receipt.complete(written));
        match batch.phase {
            DeliveryPhase::AwaitingPaste => (TextWritten::None, Some(false)),
            DeliveryPhase::Submitting => (TextWritten::Full, full.then_some(true)),
            DeliveryPhase::Failed => (TextWritten::Full, Some(false)),
            DeliveryPhase::Draft => {
                let body = batch.posting.body_sent;
                let begun = self.receipt.as_ref().is_some_and(|r| written > r.offset);
                let text = if body && full {
                    TextWritten::Full
                } else if body || full || begun {
                    TextWritten::Partial
                } else {
                    TextWritten::Unknown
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

    fn advance_delivery(
        &mut self,
        now: Instant,
        modes: Modes,
        writes: BoxWrites,
        observe: &dyn Fn() -> InputObservation,
        paused: Option<Instant>,
    ) -> Step {
        if self.paste_rule().is_none() {
            let messages: Vec<_> = self.inbox.drain(..).collect();
            settle_noting(
                &self.deliveries,
                &mut self.failed,
                &numbers(&messages),
                Outcome::untyped(DeliveryFailure::Unsupported),
            );
            return Step::default();
        };
        let seen = observe();
        let may_write = writes == BoxWrites::Allowed && paused.is_none();
        if let Some(batch) = self.batch.take() {
            if !matches!(batch.phase, DeliveryPhase::Failed) {
                let step = self.post(batch, now, modes, may_write, &seen);
                // The pause after a pasted answer also holds Enter. Look again at its end.
                let wake = step.wake.into_iter().chain(paused).min();
                return Step { wake, ..step };
            }
            // What a failed delivery typed stays until the next message reads the box.
            self.batch = Some(batch);
        }
        if self.inbox.is_empty() {
            return Step::default();
        }
        if seen.waiting() {
            self.seen = posting::Seen::Dialog;
        }
        let reason = self.seen.reason();
        self.expire_inbox(now, reason);
        let deadline = self.inbox.iter().map(|message| message.deadline).min();
        let mut wake = deadline.map(|due| due.min(now + READ_INTERVAL));
        if !self.inbox.is_empty() && !self.paste_held {
            let (index, next) = self
                .inbox
                .iter()
                .enumerate()
                .min_by_key(|(_, message)| (!message.prompt, message.number))
                .expect("at least one message");
            let (number, may_probe) = (next.number, next.may_probe);
            let retracted = next.retracted.clone();
            // MSG-54. The box is read even while nothing may be written, for the deadline's report.
            match self.begin(now, &seen, may_probe, retracted.as_ref()) {
                Err(at) => wake = wake.into_iter().chain(at).min(),
                Ok(()) if !may_write => {}
                Ok(()) => {
                    crate::gate_for_test("before-paste-begins");
                    if let Some(granted) = self.deliveries.begin_paste(&[number]) {
                        let next = self.inbox.remove(index).expect("admitted message");
                        if granted.is_empty() {
                            return Step::wait((!self.inbox.is_empty()).then_some(now));
                        }
                        let batch = self.batch_for(next, now);
                        return self.post(batch, now, modes, may_write, &seen);
                    }
                }
            }
        }
        Step::wait(wake.into_iter().chain(paused).min())
    }

    /// The batch that types `next`, with its deadline moved for the time its paste takes.
    fn batch_for(&mut self, next: MessageTyping, now: Instant) -> Batch {
        let mut text = next.text.clone();
        if self.drops_final_breaks {
            text.truncate(without_final_breaks(&text).len());
        }
        if !next.prompt && needs_paste_space(&text) {
            text.push(' ');
        }
        let estimate = console_time(self.console, &text);
        let until = next
            .deadline
            .max(now + estimate + crate::delivery_limit())
            .min(now + crate::MAX_TERMINAL_SEND);
        if until != next.deadline {
            self.deliveries.move_deadline(&[next.number], until);
        }
        let hold_until = until.min(now + estimate + KEYS_HELD_TIMEOUT);
        Batch {
            posting: posting::Posting::default(),
            messages: vec![next],
            text,
            began: now,
            paste_deadline: until,
            hold_until,
            edited: false,
            phase: DeliveryPhase::AwaitingPaste,
            enter_written: false,
            evidence: DeliveryEvidence::Pending,
        }
    }

    fn expire_inbox(&mut self, now: Instant, reason: DeliveryFailure) {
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
        let outcome = Outcome::untyped(reason);
        settle_noting(&self.deliveries, &mut self.failed, &expired, outcome);
    }

    fn expire_reserved_paste(
        &mut self,
        batch: Batch,
        now: Instant,
        reason: DeliveryFailure,
    ) -> Step {
        // The paste reservation is durable, and AwaitingPaste proves zero bytes went out.
        let outcome = Outcome::Withdrawn {
            reason,
            text_written: TextWritten::None,
            enter_written: Some(false),
            seen: None,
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

    pub(super) fn delivery_deadline(&self) -> Instant {
        self.batch
            .as_ref()
            .expect("the batch owns its delivery write")
            .deadline()
            .expect("the write is for a pending delivery")
    }

    /// Records an automatic write that the system accepted.
    pub(super) fn delivery_issued(&mut self, kind: DeliveryWrite, offset: u64, length: usize) {
        let (changes, frames) = (self.changes, self.frames);
        let batch = self
            .batch
            .as_mut()
            .expect("the batch owns its delivery write");
        match kind {
            DeliveryWrite::Paste => {
                batch.trace("c1.typist.paste", 0);
                batch.phase = DeliveryPhase::Draft;
            }
            DeliveryWrite::Body => {
                batch.posting.body_sent = true;
                batch.posting.body_changes = Some(changes);
            }
            DeliveryWrite::Retract(spot) => batch.posting.taken_back = Some(spot),
            DeliveryWrite::Submit => {
                batch.phase = DeliveryPhase::Submitting;
                batch.posting.entered_frames = Some(frames);
            }
        }
        self.rewatch();
        self.receipt = Some(Receipt {
            writer: match kind {
                DeliveryWrite::Submit => Writer::Submission,
                _ => Writer::Delivery,
            },
            offset,
            boundaries: vec![offset + length as u64],
            arrived: None,
            delay: Duration::ZERO,
        });
    }

    fn send_submission(&mut self, batch: Batch) -> Step {
        let mut write = Vec::new();
        Key::Enter.write(false, &mut write);
        self.batch = Some(batch);
        crate::gate_for_test("message-enter");
        Step::delivery(write, DeliveryWrite::Submit, None)
    }
}

fn numbers(messages: &[MessageTyping]) -> Vec<u64> {
    messages.iter().map(|message| message.number).collect()
}

/// A terminal-only space keeps a pasted message from leaving a completion active.
fn needs_paste_space(text: &str) -> bool {
    !text.ends_with(char::is_whitespace)
}

/// Returns `text` unchanged unless its trailing whitespace includes `\r` or `\n`. In that case, it
/// removes all trailing whitespace (MSG-33). A final line break can leave the caret on an empty row
/// that the Windows console host draws by moving the cursor without sending a line feed.
fn without_final_breaks(text: &str) -> &str {
    let body = text.trim_end();
    if text[body.len()..].contains(['\n', '\r']) {
        body
    } else {
        text
    }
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
    use facade_base::model::message::{DeliveredVia, DeliveryStatus};
    use facade_base::model::terminal::InputState;
    use facade_rules::input_box::new_symbol;

    use super::*;
    use crate::messages::Messages;
    use std::sync::Arc;

    fn test_messages() -> Arc<Messages> {
        crate::messages::tests::messages().0
    }

    const ANY: Modes = Modes {
        bracketed_paste: true,
        application_cursor_keys: false,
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

    /// The agent's input as the actor keeps it: bytes queued, how many reached the terminal, how
    /// the screen reads it, and when the person's last key came.
    struct Terminal {
        queued: Vec<u8>,
        written: usize,
        reading: Reading,
        native_wait: Option<WaitKind>,
        person_key: Option<Instant>,
    }

    impl Default for Terminal {
        fn default() -> Self {
            Self {
                queued: Vec::new(),
                written: 0,
                reading: input(InputState::Usable),
                native_wait: None,
                person_key: None,
            }
        }
    }

    fn input(state: InputState) -> Reading {
        Reading::sample(state)
    }

    /// A 120×12 screen that shows `rows`, with the cursor where `‸` stands, else after the last
    /// character.
    fn view_of(rows: &str) -> ScreenView {
        let mut screen = facade_screen::Screen::new(120, 12, 0);
        let lines: Vec<&str> = rows.split('\n').collect();
        screen.feed(lines.join("\r\n").replace('‸', "").as_bytes());
        if let Some((row, line)) = lines.iter().enumerate().find(|(_, l)| l.contains('‸')) {
            let before = &line[..line.find('‸').expect("the cursor")];
            screen.feed(format!("\x1b[{};1H{before}", row + 1).as_bytes());
        }
        screen.view()
    }

    /// A CLI's screen around its input box, which shows `text` with the cursor after it.
    fn input_box(text: &str) -> String {
        marked_box("> ", text)
    }

    fn marked_box(mark: &str, text: &str) -> String {
        format!("conversation\n{mark}{text}‸\nstatus")
    }

    impl Terminal {
        fn offer_step(
            &self,
            typist: &mut Typist,
            now: Instant,
            modes: Modes,
            writes: BoxWrites,
        ) -> Step {
            typist.step(
                now,
                self.written as u64,
                self.queued.len() as u64,
                modes,
                writes,
                &|| InputObservation {
                    current: self.reading.clone(),
                    native_wait: self.native_wait,
                    person_key: self.person_key,
                    box_decides: false,
                },
            )
        }

        fn writes(&self) -> BoxWrites {
            match self.reading.info.state {
                InputState::Usable | InputState::Draft => BoxWrites::Allowed,
                _ => BoxWrites::ObserveOnly,
            }
        }

        fn step(&mut self, typist: &mut Typist, now: Instant, modes: Modes) -> Option<Instant> {
            let step = self.offer_step(typist, now, modes, self.writes());
            if let Some(intent) = step.delivery {
                typist.delivery_issued(intent, self.queued.len() as u64, step.write.len());
            }
            self.queued.extend(step.write);
            step.wake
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
            Some(facade_rules::find("claude").unwrap().unwrap()),
            Some(CONSOLE),
            post.delivery_handle(),
        );
        let mut terminal = Terminal {
            reading: input(InputState::Usable),
            ..Terminal::default()
        };
        let (typing, mut reply) = Typing::keys(&["🙂".into()]).unwrap();
        typist.push(typing);
        let step = terminal.offer_step(&mut typist, now, ANY, BoxWrites::ObserveOnly);
        let bytes = key_down_records("🙂");
        assert_eq!(step.write, bytes);
        assert_eq!(
            step.composer,
            [ComposerKey::Text(Some("🙂".as_bytes().to_vec()))]
        );
        assert!(reply.try_recv().is_err());
        terminal.written = bytes.len() - 1;
        terminal.offer_step(&mut typist, now, ANY, BoxWrites::ObserveOnly);
        assert!(reply.try_recv().is_err());
        terminal.written = bytes.len();
        terminal.offer_step(&mut typist, now, ANY, BoxWrites::ObserveOnly);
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
        let (first, rest) = posting::split(&message.text);
        write_paste_text(first, true, Some(CONSOLE), &mut out);
        write_paste(rest, true, Some(CONSOLE), &mut out);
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
        let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
        let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
        let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
            let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
        let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
        let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
                let mut typist = Typist::new(None, None, test_messages().delivery_handle());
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
    /// How message `number` was delivered, if it was.
    fn delivered_via(post: &Messages, number: u64) -> Option<DeliveredVia> {
        became(post, number).4
    }

    /// The box of [`input_box`], as a delivery into it stores it (MSG-33).
    fn stored_box() -> Shape {
        box_after("> ")
    }

    /// Returns the box the typist would store for an input with this prompt mark.
    fn box_after(mark: &str) -> Shape {
        let (before, after) = (
            view_of(&marked_box(mark, "")),
            view_of(&marked_box(mark, "📨")),
        );
        let (row, cell) = new_symbol(&before, &after, "📨").expect("the symbol");
        Shape::learn(&after, row, cell)
    }

    /// MSG-54. A message fails at its deadline with nothing typed, saying what the input last
    /// showed: text in the stored box, a dialog, an empty box it could not write to, or nothing it
    /// could read. The box is read also while the person's keys hold the message.
    #[test]
    fn a_message_fails_at_its_deadline_saying_what_held_the_input() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(5);
        let post = test_messages();
        for (state, text, keys, reason) in [
            (
                InputState::Usable,
                Some("hello"),
                false,
                DeliveryFailure::InputDraft,
            ),
            (
                InputState::Usable,
                Some("hello"),
                true,
                DeliveryFailure::InputDraft,
            ),
            (InputState::Usable, Some(""), true, DeliveryFailure::Timeout),
            (
                InputState::Interaction,
                Some(""),
                false,
                DeliveryFailure::InputInteraction,
            ),
            (
                InputState::Unknown,
                Some(""),
                false,
                DeliveryFailure::Timeout,
            ),
            (
                InputState::Usable,
                None,
                false,
                DeliveryFailure::InputUnknown,
            ),
        ] {
            let mut typist = typist_for("fake", &post);
            typist.stored = Some(stored_box());
            let mut terminal = Terminal {
                person_key: keys.then_some(deadline - Duration::from_millis(200)),
                ..Terminal::default()
            };
            let (typing, number, told) = message_told(&post, "hello", deadline);
            typist.deliver(typing);
            terminal.reading = input(state);
            if let Some(text) = text {
                typist.observe_view(view_of(&input_box(text)), start, start);
            }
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
                "{state:?} {text:?} {keys}"
            );
        }
    }

    #[test]
    fn a_message_read_before_its_paste_is_never_typed() {
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let start = Instant::now();
        let long_ago = start - Duration::from_secs(1);
        // The person's last key holds it (MSG-29).
        let mut terminal = Terminal {
            person_key: Some(start),
            ..Terminal::default()
        };
        typist.observe_view(view_of(&input_box("")), start, long_ago);
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            post.read("a1", &Default::default()).unwrap().messages.len(),
            1,
            "a read takes it before its paste"
        );
        terminal.person_key = None;
        terminal.step(&mut typist, start + Duration::from_secs(3), ANY);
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
        typist.observe_view(view_of(&input_box("")), start, long_ago);
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        let read_by_the_agent = || {
            post.read("a1", &Default::default()).unwrap();
            InputObservation {
                current: input(InputState::Usable),
                native_wait: None,
                person_key: None,
                box_decides: false,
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
        let mut typist = Typist::new(None, None, post.delivery_handle());
        let mut terminal = Terminal {
            reading: input(InputState::Usable),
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

    /// A paste whose beginning cannot be recorded is not typed: the typist tries again at its next
    /// step, and pastes once the beginning is recorded.
    #[test]
    fn a_paste_whose_beginning_cannot_be_recorded_waits_and_is_tried_again() {
        let (post, store) = crate::messages::tests::messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Usable),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, number) = message(&post, "hello", start + Duration::from_secs(30));
        typist.deliver(typing);
        let long_ago = start - Duration::from_secs(1);
        typist.observe_view(view_of(&input_box("")), start, long_ago);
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
        assert_eq!(terminal.write_all(), b"\x1b[200~h\x1b[201~");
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
        typist.set_typing(facade_rules::key_records_typing_on(
            typist.rule.unwrap(),
            true,
        ));
        let mut terminal = Terminal {
            reading: input(InputState::Usable),
            ..Terminal::default()
        };
        let start = Instant::now();
        let (typing, _) = message(&post, "📨 first\nsecond", start + Duration::from_secs(8));
        typist.deliver(typing);
        let long_ago = start - Duration::from_secs(1);
        typist.observe_view(view_of(&input_box("")), start, long_ago);
        terminal.step(&mut typist, start, ANY);
        assert_eq!(
            terminal.write_all(),
            key_down_records("\x1b[200~📨\x1b[201~")
        );
        terminal.step(&mut typist, start, ANY);
        let shown = start + Duration::from_millis(10);
        typist.observe_view(view_of(&input_box("📨")), shown, shown);
        terminal.step(&mut typist, shown + QUIET, ANY);
        let paste = terminal.write_all();
        assert_eq!(
            paste,
            key_down_records("\x1b[200~ first\rsecond \x1b[201~"),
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
    const LETTER: &str = "📨 Message m1\nhello";
    const SYMBOL: &[u8] = "\x1b[200~📨\x1b[201~".as_bytes();
    const BODY: &[u8] = b"\x1b[200~ Message m1\rhello \x1b[201~";

    /// Drive the real serial writer and message store. A step writes bytes, and the actor's next
    /// step at the same time takes their receipt. Frames are read at times of their own.
    struct Send {
        post: Arc<Messages>,
        typist: Typist,
        term: Terminal,
        number: u64,
        told: Told,
        start: Instant,
    }
    impl Send {
        /// A message for `cli`, whose empty input box was drawn a second before it came.
        fn new(cli: &str, console: Option<ConsoleTyping>, text: &str) -> Self {
            let post = test_messages();
            let start = Instant::now();
            let mut typist = Typist::new(
                facade_rules::find(cli).unwrap(),
                console,
                post.delivery_handle(),
            );
            let (item, number, told) = message_told(&post, text, start + Duration::from_secs(30));
            typist.deliver(item);
            let long_ago = start - Duration::from_secs(1);
            typist.observe_view(view_of(&input_box("")), start, long_ago);
            Self {
                post,
                typist,
                term: Terminal::default(),
                number,
                told,
                start,
            }
        }
        /// Like [`Send::new`], but `windows` selects the typing rules for `cli` independently of
        /// the host running the test.
        fn on(cli: &str, windows: bool, text: &str) -> Self {
            let rule = facade_rules::find(cli).unwrap().unwrap();
            let console = facade_rules::console_typing_on(rule, windows);
            let mut send = Self::new(cli, console, text);
            send.typist.typing =
                console.or_else(|| facade_rules::key_records_typing_on(rule, windows));
            send.typist.drops_final_breaks = facade_rules::drops_final_breaks_on(rule, windows);
            send
        }
        fn time(&self, ms: u64) -> Instant {
            self.start + Duration::from_millis(ms)
        }
        fn at(&mut self, ms: u64) -> Vec<u8> {
            self.at_with(ms, ANY)
        }
        /// What a step at `ms` writes. The actor takes a write's receipt at once.
        fn at_with(&mut self, ms: u64, modes: Modes) -> Vec<u8> {
            let now = self.time(ms);
            self.term.step(&mut self.typist, now, modes);
            let mut bytes = self.term.write_all();
            if !bytes.is_empty() {
                self.term.step(&mut self.typist, now, modes);
                bytes.extend(self.term.write_all());
            }
            bytes
        }
        /// Returns the bytes the typist offers at `ms` without letting the terminal accept them.
        fn offered(&mut self, ms: u64) -> Vec<u8> {
            let (now, writes) = (self.time(ms), self.term.writes());
            self.term
                .offer_step(&mut self.typist, now, ANY, writes)
                .write
        }
        /// The CLI shows `text` in its input box, read at `ms`.
        fn see(&mut self, ms: u64, text: &str) {
            self.show(ms, &input_box(text));
        }
        /// The CLI shows the screen `rows`, read at `ms`.
        fn show(&mut self, ms: u64, rows: &str) {
            let at = self.time(ms);
            self.typist.observe_view(view_of(rows), at, at);
        }
        /// Simulates a CLI that redraws `text` every 10 ms from `from` up to but excluding `to`.
        /// The first read ends before the input box appears. Returns the time and bytes of the
        /// first write after a complete frame, or `None` if the typist writes nothing.
        fn redrawn(&mut self, from: u64, to: u64, text: &str) -> Option<(u64, Vec<u8>)> {
            (from..to).step_by(10).find_map(|ms| {
                self.show(ms, "conversation‸");
                assert!(self.at(ms).is_empty(), "a key over half a frame at {ms} ms");
                self.see(ms + 2, text);
                let bytes = self.at(ms + 2);
                (!bytes.is_empty()).then_some((ms + 2, bytes))
            })
        }
        fn result(&self) -> Became {
            became(&self.post, self.number)
        }
        /// The outcome of a message taken out of the inbox (MSG-19).
        fn withdrawn(&self) -> Became {
            withdrawn(&self.post, self.number, &self.told)
        }
        /// The symbol went at 0 ms and showed at 10 ms, and the rest went 200 ms later.
        fn posted() -> Self {
            let mut send = Self::new("fake", None, LETTER);
            assert_eq!(send.at(0), SYMBOL);
            send.see(10, "📨");
            assert!(send.at(209).is_empty());
            assert_eq!(send.at(210), BODY);
            send
        }
        /// The paste showed `shown` at 220 ms, and Enter went 200 ms later.
        fn submitted(shown: &str) -> Self {
            let mut send = Self::posted();
            send.see(220, shown);
            assert!(send.at(419).is_empty());
            assert_eq!(send.at(420), b"\r");
            assert!(send.at(421).is_empty());
            assert_eq!(send.result(), PENDING);
            send
        }
    }

    #[test]
    fn native_delivery_frames_each_first_and_regular_multiline_paste() {
        for cli in ["copilot", "devin", "grok", "kiro-cli", "omp", "qoder"] {
            for prompt in [false, true] {
                for (bracketed_paste, windows) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let rule = facade_rules::find(cli).unwrap().unwrap();
                    let mut s = Send::new(cli, None, "📨 Message header\nline one\nline two");
                    let typing = facade_rules::key_records_typing_on(rule, windows);
                    s.typist.typing = typing;
                    s.typist.inbox[0].prompt = prompt;
                    let modes = Modes {
                        bracketed_paste,
                        ..ANY
                    };
                    let head = if bracketed_paste {
                        "\x1b[200~📨\x1b[201~"
                    } else {
                        "📨"
                    };
                    assert_eq!(s.at_with(0, modes), typed(head, typing), "{cli}");
                    s.see(10, "📨");
                    let expected = if prompt {
                        "\x1b[200~ Message header\rline one\rline two\x1b[201~"
                    } else {
                        "\x1b[200~ Message header\rline one\rline two \x1b[201~"
                    };
                    assert_eq!(s.at_with(210, modes), typed(expected, typing), "{cli}");
                }
            }
        }
    }

    #[test]
    fn msg_33_only_the_body_gets_the_console_burst_end_key() {
        let right = b"\x1b[39;77;0;1;256;1_\x1b[39;77;0;0;256;1_";
        for ending in ["", " ", "\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
            let mut s = Send::on("codex", true, &format!("{LETTER}{ending}"));
            assert_eq!(
                s.at(0),
                [PASTE_START, &key_down_records("📨"), PASTE_END].concat()
            );
            s.see(10, "📨");
            assert_eq!(
                s.at(210),
                [
                    PASTE_START,
                    b" Message m1",
                    SHIFT_ENTER,
                    b"hello ",
                    PASTE_END,
                    right
                ]
                .concat()
            );
            s.see(220, LETTER);
            assert!(s.at(221).is_empty());
            assert_eq!(s.at(1000), b"\r");
        }
    }

    /// MSG-33. On Windows, if a message to Codex, Grok Build, Muse Code or OpenCode ends in
    /// whitespace that includes a line break, the typist sends the same bytes as for the trimmed
    /// message, including one space after the last visible character. It preserves internal line
    /// breaks and trailing whitespace without a line break. The other CLIs tested on Windows and
    /// all four CLIs on other systems keep the final line break.
    #[test]
    fn msg_33_a_message_goes_without_its_final_line_breaks_where_its_rule_says_so() {
        let body = |cli: &str, windows: bool, text: &str| {
            let mut s = Send::on(cli, windows, &format!("📨 {text}"));
            assert!(!s.at(0).is_empty(), "{cli}");
            s.see(10, "📨");
            (s.at(210), s.typist.typing)
        };
        let encoded = |text: &str, typing: Option<ConsoleTyping>| {
            let mut bytes = Vec::new();
            write_paste(text, true, typing, &mut bytes);
            bytes
        };
        assert_eq!(
            body("opencode", true, "check 1\n").0,
            b"\x1b[200~ check 1 \x1b[201~"
        );
        for cli in ["codex", "grok", "muse", "opencode"] {
            let (whole, typing) = body(cli, true, "a\n\nb");
            assert_eq!(whole, encoded(" a\n\nb ", typing), "{cli}");
            for ending in ["\n", "\r\n", "\r", "\n\n\n", " \n\t"] {
                let text = format!("a\n\nb{ending}");
                assert_eq!(body(cli, true, &text).0, whole, "{cli}: {ending:?}");
            }
            let (spaces, typing) = body(cli, true, "a\n\nb \t");
            assert_eq!(spaces, encoded(" a\n\nb \t", typing), "{cli}");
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
            let (kept, typing) = body(cli, windows, "a\n\nb\n");
            assert_eq!(
                kept,
                encoded(" a\n\nb\n", typing),
                "{cli}, Windows: {windows}"
            );
        }
    }

    #[test]
    fn a_grok_message_with_lines_goes_with_alt_enter_and_the_envelope_as_records() {
        let mut s = Send::new("grok", Some(GROK_CONSOLE), GROK_WINDOWS_M41);
        assert_eq!(
            s.at(0),
            [PASTE_START, &key_down_records("📨"), PASTE_END].concat()
        );
        s.see(10, "📨");
        let written = s.at(210);
        assert_eq!(
            written,
            [
                PASTE_START,
                " Message m41 from command line · no reply address: answer in your terminal"
                    .as_bytes(),
                ALT_ENTER,
                b"perf-busy-50-40",
                ALT_ENTER,
                b"count from 1 to 300, one number per line, no tools ",
                PASTE_END
            ]
            .concat()
        );
        assert!(!written.contains(&b'\r') && !written.contains(&b'\n'));
        assert!(!String::from_utf8_lossy(&written).contains('📨'));
        // The paste shows a little at a time: Enter waits for the box to stand still.
        for (i, _) in GROK_WINDOWS_M41.char_indices().skip(1) {
            let ms = 500 + i as u64 * 100;
            s.see(ms, &GROK_WINDOWS_M41[..i]);
            assert!(s.at(ms + 50).is_empty(), "{i}");
        }
        let at = 600 + GROK_WINDOWS_M41.len() as u64 * 100;
        s.see(at, GROK_WINDOWS_M41);
        assert!(s.at(at + 199).is_empty());
        assert_eq!(s.at(at + 200), b"\r");
    }

    const UNPLACED: Became = (
        DeliveryStatus::Failure,
        Some(DeliveryFailure::SubmissionUnconfirmed),
        TextWritten::Partial,
        Some(false),
        None,
    );

    /// MSG-33, MSG-35, MSG-36. A first message: with no box stored, its symbol shows alone
    /// between the rows that stood above and below the cursor, the rest follows, one Enter
    /// follows the paste, and the box shown again without the message confirms it and is stored.
    /// The next message finds that box empty and goes the same way.
    #[test]
    fn msg_33_a_first_message_goes_where_its_symbol_shows_alone_between_steady_rows() {
        let mut s = Send::submitted(LETTER);
        assert!(s.typist.stored.is_none());
        s.see(430, "");
        assert!(s.at(431).is_empty());
        assert_eq!(s.result(), TYPED);
        assert_eq!(s.typist.stored, Some(stored_box()));

        let (item, number) = message(&s.post, "📨 again", s.time(30_000));
        s.typist.deliver(item);
        assert_eq!(s.at(1000), SYMBOL);
        s.see(1010, "📨");
        assert!(s.at(1209).is_empty());
        assert_eq!(s.at(1210), b"\x1b[200~ again \x1b[201~");
        s.see(1220, "📨 again");
        assert_eq!(s.at(1420), b"\r");
        s.see(1430, "");
        assert!(s.at(1431).is_empty());
        assert_eq!(became(&s.post, number), TYPED);
    }

    /// MSG-29, MSG-33. A stored box that shows text holds the message: nothing is typed, and it
    /// reports a draft at its deadline.
    #[test]
    fn msg_29_a_stored_box_with_text_holds_the_message() {
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        s.see(0, "half a line");
        assert!(s.at(1000).is_empty());
        assert!(s.at(29_999).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.withdrawn(),
            failed(DeliveryFailure::InputDraft, TextWritten::None, false)
        );
    }

    /// MSG-29, MSG-33. With no box stored, the symbol must appear alone on its row, either at the
    /// start or after a blank. If the symbol lands beside text or immediately after a mark, the
    /// typist takes it back with one Backspace. Once the row is restored, the typist waits for it
    /// to change before probing again. A draft of marks followed by a blank can look like a prompt,
    /// so the typist can append the message to it.
    #[test]
    fn msg_29_a_symbol_beside_text_is_taken_back_and_the_message_waits() {
        for (left, right, text) in [
            ("❯ /model", "", true),
            ("$ code", "", true),
            ("❯ pre", "文字", true),
            ("hello!", "", true),
            ("❯ done! ", "", true),
            ("$price ", " │", true),
            ("❯ ~/.bashrc 坏了", "", true),
            ("│ ./run.sh 报错", " │", true),
            ("│ ~word /later", " │", true),
            ("❯ $", "", true),
            ("❯ /", "", true),
            ("❯ ", "", false),
            ("  ┃  ", "", false),
            ("│ ❯ ", " │", false),
            ("╰─ ", "", false),
            ("> ~ ", " ⏎", false),
            ("! ", "", false),
            ("  ┃  ? ", "", false),
        ] {
            let mut s = Send::new("fake", None, LETTER);
            let row = |middle: &str| format!("top\n{left}{middle}‸{right}\nbottom");
            s.show(0, &row(""));
            assert!(s.at(199).is_empty());
            assert_eq!(s.at(200), SYMBOL, "{left:?}");
            s.show(210, &row("📨"));
            let bytes = s.at(410);
            if !text {
                assert_eq!(bytes, BODY, "{left:?}{right:?}");
                continue;
            }
            assert_eq!(bytes, b"\x7f", "{left:?}{right:?}");
            s.show(420, &row("different text"));
            assert!(s.at(1000).is_empty());
            assert!(s.typist.pasting(), "{left:?}: the row did not show again");
            // Progress above and below the input may never repeat.
            s.show(1010, &format!("progress 12%\n{left}‸{right}\n3s"));
            assert!(s.at(1209).is_empty());
            assert!(s.typist.pasting());
            assert!(s.at(1210).is_empty());
            assert!(!s.typist.pasting(), "{left:?}: the message waits again");
            assert_eq!(s.result(), PENDING);
            assert!(s.at(29_999).is_empty(), "{left:?}: the text stays");
            assert!(s.at(30_000).is_empty());
            assert_eq!(
                s.withdrawn(),
                failed(DeliveryFailure::InputDraft, TextWritten::None, false)
            );
        }
    }

    /// MSG-29, MSG-33. In a box with a left border on every row, text on another row than the
    /// cursor's is a draft: nothing is typed. Where the cursor is hidden, the symbol lands on the
    /// draft's empty line and is taken back. Either way, the message goes in once the box is empty.
    #[test]
    fn msg_29_text_on_another_row_of_a_bordered_box_holds_the_message() {
        let screen = |draft: &str, last: &str| {
            format!("answer\n\n┃\n{draft}┃ {last}‸\n┃\n┃ Build · model\n╹▀▀▀▀▀▀▀▀")
        };
        let draft = "┃ half a line\n";
        for hidden in [false, true] {
            let cursor = if hidden { "\x1b[?25l" } else { "" };
            let shown = |draft: &str, last: &str| format!("{cursor}{}", screen(draft, last));
            let mut s = Send::new("fake", None, LETTER);
            s.show(0, &shown(draft, ""));
            if hidden {
                assert_eq!(s.at(200), SYMBOL);
                s.show(210, &shown(draft, "📨"));
                assert_eq!(s.at(410), b"\x7f");
                s.show(420, &shown(draft, ""));
            }
            assert!(s.at(1_000).is_empty(), "hidden: {hidden}");
            assert!(!s.typist.pasting(), "hidden: {hidden}");
            assert!(s.at(20_000).is_empty(), "hidden: {hidden}");
            s.show(20_010, &shown("", ""));
            assert!(s.at(20_209).is_empty(), "hidden: {hidden}");
            assert_eq!(s.at(20_210), SYMBOL, "hidden: {hidden}");
            s.show(20_220, &shown("", "📨"));
            assert_eq!(s.at(20_420), BODY, "hidden: {hidden}");
        }
        for last in ["", "and more"] {
            let mut s = Send::new("fake", None, LETTER);
            s.show(0, &screen(draft, last));
            assert!(s.at(29_999).is_empty(), "{last:?}");
            assert!(s.at(30_000).is_empty(), "{last:?}");
            assert_eq!(
                s.withdrawn(),
                failed(DeliveryFailure::InputDraft, TextWritten::None, false)
            );
        }
    }

    /// MSG-33. With a box stored, the symbol goes on only right after the box's left part: after
    /// marks it is a draft's, even where the cursor is hidden and the box may show a hint.
    #[test]
    fn msg_33_a_symbol_after_marks_in_a_stored_box_is_taken_back() {
        let hidden = |text: &str| format!("\x1b[?25l{}", input_box(text));
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        s.show(0, &hidden("/"));
        assert_eq!(s.at(200), SYMBOL);
        s.show(210, &hidden("/📨"));
        assert_eq!(s.at(410), b"\x7f");
        s.show(420, &hidden("/"));
        assert!(s.at(620).is_empty());
        assert!(!s.typist.pasting());
        assert!(s.at(29_999).is_empty(), "the marks stay");
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.withdrawn(),
            failed(DeliveryFailure::InputDraft, TextWritten::None, false)
        );
    }

    /// MSG-33. Where the stored box shows, a symbol outside it goes back, even alone between rows
    /// that stood as before, as in the search row of a menu under the empty box. No paste and no
    /// Enter follow.
    #[test]
    fn msg_33_a_symbol_outside_a_shown_stored_box_is_taken_back() {
        let menu = |search: &str| {
            format!("conversation\n> \nstatus\nPick a model\n › {search}‸\n   alpha\n   beta")
        };
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        s.show(0, &menu(""));
        assert_eq!(s.at(200), SYMBOL);
        s.show(210, &menu("📨"));
        assert_eq!(s.at(410), b"\x7f");
        s.show(420, &menu(""));
        assert!(s.at(620).is_empty());
        assert!(!s.typist.pasting());
        assert!(s.at(29_999).is_empty(), "no paste and no Enter");
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.withdrawn(),
            failed(DeliveryFailure::InputUnknown, TextWritten::None, false)
        );
    }

    /// MSG-29, MSG-33. A message whose symbol was taken back goes again only once the box changed
    /// and reads empty. A box behind a hidden cursor with spaces alone reads empty: the message
    /// takes no second symbol while it stays as it was, and reports a draft at its deadline.
    #[test]
    fn msg_29_a_symbol_taken_back_goes_again_only_after_the_box_changed() {
        let hidden = |text: &str| format!("\x1b[?25l{}", input_box(text));
        for changed in [false, true] {
            let mut s = Send::new("fake", None, LETTER);
            s.typist.stored = Some(stored_box());
            s.show(0, &hidden("  "));
            assert_eq!(s.at(200), SYMBOL);
            s.show(210, &hidden("  📨"));
            assert_eq!(s.at(410), b"\x7f");
            s.show(420, &hidden("  "));
            assert!(s.at(620).is_empty());
            assert!(!s.typist.pasting());
            assert!(
                s.at(5000).is_empty(),
                "the box reads empty but did not change"
            );
            if !changed {
                assert!(s.at(30_000).is_empty());
                assert_eq!(
                    s.withdrawn(),
                    failed(DeliveryFailure::InputDraft, TextWritten::None, false)
                );
                continue;
            }
            s.show(6000, &hidden("x"));
            s.show(6100, &hidden(""));
            assert!(s.at(6299).is_empty());
            assert_eq!(s.at(6300), SYMBOL);
            s.show(6310, &hidden("📨"));
            assert_eq!(s.at(6510), BODY);
        }
    }

    /// The edge above or below an input box.
    const EDGE: &str = "────────────────────────────";

    /// Returns the test state after the typist takes back a symbol that landed beside a draft. In
    /// `rows`, `‸` marks the cursor.
    fn beside_a_draft(rows: &str) -> Send {
        let mut s = Send::new("fake", None, LETTER);
        s.show(0, rows);
        assert_eq!(s.at(200), SYMBOL, "{rows}");
        s.show(210, &rows.replace('‸', "📨‸"));
        assert_eq!(s.at(410), b"\x7f", "{rows}");
        s.show(420, rows);
        assert!(s.at(620).is_empty());
        assert!(!s.typist.pasting(), "{rows}");
        s
    }

    /// MSG-29, MSG-33. Even without a stored box, the typist can probe again after the person sends
    /// or clears a draft and the same box reads empty. The examples include CLIs that show a faint
    /// hint in an empty box.
    #[test]
    fn msg_33_a_symbol_beside_a_draft_goes_again_once_its_box_is_empty() {
        let ruled = |rows: &str| format!("{EDGE}\n{rows}\n{EDGE}\n  footer");
        let codex = |row: &str| format!("answer\n\n{row}\n\n  model · /work");
        let copilot = |row: &str| format!("╻▄▄▄▄▄▄▄▄▄▄▄▄▄▄\n{row}\n╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀\n / commands");
        let muse = |row: &str| format!("── Voice input (⌥ + v) ─────\n{row}\n{EDGE}");
        let grok = |rows: &str| format!("  ╭──────────────╮\n{rows}\n  ╰── Grok 4.7 ──╯");
        let omp = |rows: &str| format!(" π > model > work ▶─────\n{rows}");
        let opencode = |left: &str, row: &str| {
            format!("top\n\n{left}┃\n{left}┃  {row}\n{left}┃\n{left}┃  Build · model")
        };
        for (cli, draft, empty, hint) in [
            (
                "Claude Code",
                ruled("❯\u{a0}one line\n  and a half‸"),
                ruled("❯\u{a0}‸"),
                "Try \"fix lint errors\"",
            ),
            (
                "Codex",
                codex("› half a line‸"),
                codex("› ‸"),
                "Ask Codex to do anything",
            ),
            (
                "GitHub Copilot",
                copilot("┃ half a line‸"),
                copilot("┃ ‸"),
                "",
            ),
            ("Muse Code", muse("❯ half a line‸"), muse("❯ ‸"), ""),
            (
                "Grok Build",
                grok("  │ ❯ one line‸  │"),
                grok("  │ ❯ ‸          │"),
                "",
            ),
            (
                "Oh My Pi",
                omp("╰─ one line\n   and a half‸"),
                omp("╰─ ‸"),
                "",
            ),
            (
                "OpenCode, from its first page to a conversation",
                opencode("        ", "half a line‸"),
                opencode("  ", "‸"),
                "",
            ),
            ("Pi", ruled("one line\nand a half‸"), ruled("‸"), ""),
            (
                "Pi at work",
                ruled("half a line‸"),
                format!("── ⠴ Working ───────────────\n‸\n{EDGE}\n  footer"),
                "",
            ),
        ] {
            let mut s = beside_a_draft(&draft);
            assert!(s.at(15_000).is_empty(), "{cli}: the draft is there");
            s.show(
                15_010,
                &empty.replace('‸', &format!("‸\x1b[2m{hint}\x1b[0m")),
            );
            assert!(s.at(15_209).is_empty(), "{cli}");
            assert_eq!(s.at(15_210), SYMBOL, "{cli}");
            s.show(15_220, &empty.replace('‸', "📨‸"));
            assert_eq!(s.at(15_420), BODY, "{cli}");
        }
    }

    /// MSG-33. In the Windows recordings, Kiro CLI and Qoder hide the terminal's cursor and draw
    /// their own just before the hint. After the person clears the draft, a colored hint lets the
    /// typist recognize the empty box and probe again, with or without a stored box. With
    /// `NO_COLOR` set, the hint looks like typed text. The typist writes nothing more. When the
    /// message expires, Facade Framework reports that a draft blocked delivery.
    #[test]
    fn msg_33_a_hint_without_color_after_a_draft_keeps_the_message_out() {
        type Rows<'a> = &'a dyn Fn(&str) -> String;
        let kiro = |row: &str| format!("\x1b[?25l{EDGE}\nauto · 1%\n\n› {row}\n");
        let qoder = |row: &str| {
            format!("\x1b[?25l{EDGE}\n \x1b[31m*\x1b[39m {row}\n{EDGE}\n model · 200K context")
        };
        for (cli, rows, left, edge, colored, plain) in [
            (
                "Kiro CLI",
                &kiro as Rows,
                "› ",
                "",
                "‸\x1b[7m \x1b[0m\x1b[38;2;158;158;158mask a question or describe a task ↵\x1b[39m",
                "‸\x1b[7m \x1b[0mask a question or describe a task ↵",
            ),
            (
                "Qoder",
                &qoder as Rows,
                " * ",
                EDGE,
                "‸\x1b[48;2;149;149;143m \x1b[49m\x1b[38;2;149;149;143m Type your message\x1b[39m",
                "‸\x1b[7m \x1b[27m Type your message",
            ),
        ] {
            let draft =
                |more: &str| rows(&format!("half line: 这句我还没写完{more}‸\x1b[7m \x1b[0m"));
            let shape = Shape {
                left: left.into(),
                above: edge.into(),
                below: edge.into(),
            };
            for (stored, hint) in [
                (None, colored),
                (Some(&shape), colored),
                (None, plain),
                (Some(&shape), plain),
            ] {
                let case = format!("{cli}, stored: {}, {hint:?}", stored.is_some());
                let mut s = Send::new("fake", None, LETTER);
                s.typist.stored = stored.cloned();
                s.show(0, &draft(""));
                assert_eq!(s.at(200), SYMBOL, "{case}");
                s.show(210, &draft("📨"));
                assert_eq!(s.at(410), b"\x7f", "{case}");
                s.show(420, &draft(""));
                assert!(s.at(620).is_empty(), "{case}");
                s.show(5_000, &rows(hint));
                if hint == colored {
                    assert_eq!(s.at(5_200), SYMBOL, "{case}");
                    s.show(5_210, &rows("📨‸"));
                    assert_eq!(s.at(5_410), BODY, "{case}");
                    continue;
                }
                assert!(s.at(5_200).is_empty(), "{case}");
                assert!(s.at(29_999).is_empty(), "{case}");
                assert!(s.at(30_000).is_empty(), "{case}");
                assert_eq!(
                    s.withdrawn(),
                    failed(DeliveryFailure::InputDraft, TextWritten::None, false),
                    "{case}"
                );
            }
        }
    }

    /// MSG-33. With the cursor at the start of a draft, an entirely colored first line can make the
    /// box look empty. With or without a stored box, the typist probes again, finds the symbol
    /// beside the draft and takes it back. It does not write the body while the draft remains.
    /// After the person clears the draft, the message goes in only if a stored box is visible and
    /// reads empty, with no hint. Otherwise, the message expires with `input_draft`.
    #[test]
    fn msg_33_a_draft_with_a_colored_first_line_takes_only_the_symbol_again() {
        let ruled = |rows: &str| format!("{EDGE}\n{rows}\n{EDGE}\n  footer");
        let colored = ruled("❯ ‸\x1b[36m/review\x1b[m\n  the parser");
        for stored in [false, true] {
            let mut s = beside_a_draft(&ruled("❯ half a line‸"));
            s.typist.stored = stored.then(|| Shape {
                left: "❯ ".into(),
                above: EDGE.into(),
                below: EDGE.into(),
            });
            s.show(5_000, &colored);
            assert_eq!(s.at(5_200), SYMBOL, "stored: {stored}");
            s.show(5_210, &colored.replace('‸', "📨‸"));
            assert_eq!(s.at(5_410), b"\x7f", "stored: {stored}");
            s.show(5_420, &colored);
            assert!(s.at(15_000).is_empty(), "stored: {stored}");
            s.show(15_010, &ruled("❯ ‸"));
            if stored {
                assert_eq!(s.at(15_210), SYMBOL);
                s.show(15_220, &ruled("❯ 📨‸"));
                assert_eq!(s.at(15_420), BODY);
                continue;
            }
            assert!(s.at(29_999).is_empty());
            assert!(s.at(30_000).is_empty());
            assert_eq!(
                s.withdrawn(),
                failed(DeliveryFailure::InputDraft, TextWritten::None, false)
            );
        }
    }

    /// MSG-29, MSG-33. The person sends or clears the draft while the typist is taking the symbol
    /// back. The same box reads empty and no new symbol is visible. Once the watched rows have been
    /// still for 200 ms, the typist can write the symbol again without waiting for another change.
    /// In the last case, the hidden cursor is outside the box, so the typist must use the stored
    /// box to tell that the draft is gone.
    #[test]
    fn msg_33_a_draft_that_goes_while_its_symbol_is_taken_back_lets_the_message_in() {
        let ruled = |above: &str, row: &str| format!("{above}\n{EDGE}\n❯ {row}‸\n{EDGE}\n  footer");
        let hidden = |above: &str, row: &str| format!("\x1b[?25l{above}\n> {row}\nstatus‸");
        let above = "conversation";
        let (draft, more) = ((above, "half a line"), (above, "half a line, and"));
        let (cleared, sent) = ((above, ""), ("> half a line", ""));
        for (stored, frames) in [
            (None, vec![cleared]),
            (None, vec![draft, sent]),
            (None, vec![more, sent]),
            (Some(stored_box()), vec![cleared]),
        ] {
            let in_stored = stored.is_some();
            let case = format!("stored: {in_stored}, {frames:?}");
            let rows = |(above, row): (&str, &str)| match in_stored {
                true => hidden(above, row),
                false => ruled(above, row),
            };
            let mut s = Send::new("fake", None, LETTER);
            s.typist.stored = stored;
            s.show(0, &rows(draft));
            assert_eq!(s.at(200), SYMBOL, "{case}");
            s.show(210, &rows((above, "half a line📨")));
            assert_eq!(s.at(410), b"\x7f", "{case}");
            let mut at = 410;
            for frame in &frames {
                at += 50;
                s.show(at, &rows(*frame));
                assert!(s.at(at).is_empty(), "{case}");
            }
            assert!(s.at(at + 199).is_empty(), "{case}");
            assert!(s.typist.pasting(), "{case}: the rows are not still yet");
            assert!(s.at(at + 200).is_empty(), "{case}");
            assert!(!s.typist.pasting(), "{case}: the message waits again");
            assert_eq!(s.at(at + 200), SYMBOL, "{case}");
            s.show(at + 210, &rows((frames[frames.len() - 1].0, "📨")));
            assert_eq!(s.at(at + 410), BODY, "{case}");
        }
    }

    /// MSG-33. The person sends the draft with the symbol still in it. The box reads empty, but the
    /// symbol is visible above it. The typist does not probe again and reports a partial write at
    /// the deadline.
    #[test]
    fn msg_33_a_symbol_sent_with_its_draft_is_a_partial_write() {
        let rows = |above: &str, row: &str| format!("{above}\n{EDGE}\n❯ {row}‸\n{EDGE}\n  footer");
        let mut s = Send::new("fake", None, LETTER);
        s.show(0, &rows("answer", "half a line"));
        assert_eq!(s.at(200), SYMBOL);
        s.show(210, &rows("answer", "half a line📨"));
        assert_eq!(s.at(410), b"\x7f");
        s.show(420, &rows("> half a line📨", ""));
        assert!(s.at(29_999).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.result(),
            failed(DeliveryFailure::InputDraft, TextWritten::Partial, false)
        );
    }

    /// MSG-29, MSG-33. Clearing one line of a multiline draft, shortening the draft or opening a
    /// menu with a search field in place of the box does not show that the original box is empty.
    /// The typist waits and reports a draft at the deadline.
    #[test]
    fn msg_33_a_symbol_beside_a_draft_stays_out_of_its_empty_lines_and_other_boxes() {
        let claude = |rows: &str| format!("{EDGE}\n{rows}\n{EDGE}\n  footer");
        let grok = |rows: &str| format!("  ╭──────╮\n{rows}\n  ╰──────╯");
        let opencode = |rows: &str| format!("  ┃\n{rows}\n  ┃\n  ┃  Build · model");
        for (draft, now) in [
            (claude("❯ one‸"), claude("❯ one\n  ‸")),
            (claude("❯ one‸"), claude("❯ one\n  ```\n  ‸")),
            (claude("❯ one‸"), claude("❯ one\n  ────\n  ‸")),
            (claude("❯ one‸\n  two"), claude("❯ ‸\n  two")),
            (claude("❯ one‸\n  ---"), claude("❯ ‸\n  ---")),
            (
                claude("❯ one‸\n  \x1b[36mtwo\x1b[m"),
                claude("❯ ‸\n  \x1b[36mtwo\x1b[m"),
            ),
            (claude("❯ one‸"), claude("❯ on‸")),
            (claude("❯ one‸"), claude("❯ ‸one")),
            (claude("❯ one‸"), claude("/ ‸\x1b[2mType to search\x1b[0m")),
            (grok("  │ ❯ one‸ │"), grok("  │ ❯ one │\n  │   ‸    │")),
            (grok("  │ ❯ ```‸ │"), grok("  │ ❯ ``` │\n  │   ‸    │")),
            (
                grok("  │ ❯ one‸ │\n  │   two │"),
                grok("  │ ❯ ‸ │\n  │   two │"),
            ),
            (opencode("  ┃  one‸"), opencode("  ┃  one\n  ┃  ‸")),
            (opencode("  ┃  one‸"), opencode("  ┃  one\n  ┃\n  ┃  ‸")),
            (claude("one‸"), claude("one\n‸")),
            (claude("one‸"), claude("one\n────\n‸")),
            (claude("one‸"), claude("one\n\n‸")),
        ] {
            let mut s = beside_a_draft(&draft);
            s.show(5000, &now);
            assert!(s.at(29_999).is_empty(), "{now}");
            assert!(s.at(30_000).is_empty());
            assert_eq!(
                s.withdrawn(),
                failed(DeliveryFailure::InputDraft, TextWritten::None, false),
                "{now}"
            );
        }
    }

    /// MSG-33. If the symbol lands outside the box in a menu's search field, the typist never
    /// probes again for that message, even if the field later looks like an empty box.
    #[test]
    fn msg_33_a_symbol_outside_a_box_takes_no_other_probe() {
        let menu = |hint: &str, search: &str, list: &str| {
            format!("conversation\n> {hint}\nstatus\nPick a model\n › {search}‸\n   {list}")
        };
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        s.show(0, &menu("first hint", "", "alpha"));
        assert_eq!(s.at(200), SYMBOL);
        s.show(210, &menu("first hint", "📨", "alpha"));
        assert_eq!(s.at(410), b"\x7f");
        s.show(420, &menu("first hint", "", "alpha"));
        assert!(s.at(620).is_empty());
        assert!(!s.typist.pasting());
        s.show(5000, &menu("another hint", "", ""));
        assert!(s.at(29_999).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.withdrawn(),
            failed(DeliveryFailure::InputUnknown, TextWritten::None, false)
        );
    }

    /// MSG-33. The box already reads empty before the first probe, but faint text remains beside
    /// the symbol. Changes to that text alone cannot show that a draft has disappeared, so the
    /// typist probes only once.
    #[test]
    fn msg_33_a_box_that_reads_empty_beside_its_symbol_takes_one_probe() {
        let row = |text: &str, count: u32| {
            format!("{EDGE}\n❯ {text}‸  \x1b[2msend with Enter · {count}\x1b[0m\n{EDGE}")
        };
        let mut s = beside_a_draft(&row("", 0));
        for at in 1..20 {
            s.show(u64::from(at) * 1000, &row("", at));
            assert!(s.at(u64::from(at) * 1000 + 500).is_empty(), "{at}");
        }
    }

    /// MSG-33, MSG-54. The draft disappears 100 ms before the deadline. The box now reads empty,
    /// but the watched rows have too little time to settle, so the typist reports `timeout`.
    #[test]
    fn msg_54_a_draft_gone_before_the_deadline_is_not_reported() {
        let mut s = beside_a_draft(&format!("{EDGE}\n❯ half a line‸\n{EDGE}"));
        s.show(29_900, &format!("{EDGE}\n❯ ‸\n{EDGE}"));
        assert!(s.at(29_950).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.withdrawn(),
            failed(DeliveryFailure::Timeout, TextWritten::None, false)
        );
    }

    /// MSG-33. Even with the cursor hidden, the typist can tell that the draft to its left is gone.
    /// Only a colored hint remains to the right, so the typist probes the same stored box again.
    #[test]
    fn msg_33_a_stored_box_with_a_hint_takes_the_symbol_again_once_its_draft_is_gone() {
        let hidden = |text: &str| format!("\x1b[?25l{}", input_box(text));
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        s.show(0, &hidden("/model"));
        assert_eq!(s.at(200), SYMBOL);
        s.show(210, &hidden("/model📨"));
        assert_eq!(s.at(410), b"\x7f");
        s.show(420, &hidden("/model"));
        assert!(s.at(620).is_empty());
        s.show(
            6000,
            &hidden("").replace('‸', "‸\x1b[36mType to steer\x1b[0m"),
        );
        assert!(s.at(6199).is_empty());
        assert_eq!(s.at(6200), SYMBOL);
        s.show(6210, &hidden("📨"));
        assert_eq!(s.at(6410), BODY);
    }

    /// MSG-30, MSG-33. A question after the Backspace, before the box showed the symbol gone, ends
    /// the message with what went, also where the question came and went within one read: the symbol
    /// does not go again once the box changed and reads empty.
    #[test]
    fn msg_30_a_question_after_the_backspace_ends_the_message() {
        let hidden = |text: &str| format!("\x1b[?25l{}", input_box(text));
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        s.show(0, &hidden("  "));
        assert_eq!(s.at(200), SYMBOL);
        s.show(210, &hidden("  📨"));
        assert_eq!(s.at(410), b"\x7f");
        s.typist.saw_delivery_interaction(true, false);
        s.show(420, &hidden("  "));
        assert!(s.at(620).is_empty());
        assert_eq!(
            s.result(),
            failed(
                DeliveryFailure::InteractionAfterWrite,
                TextWritten::Partial,
                false
            )
        );
        s.show(6000, &hidden("x"));
        s.show(6100, &hidden(""));
        assert!(s.at(6300).is_empty());
        assert!(s.at(30_000).is_empty());
    }

    /// MSG-33. A symbol that does not show is never typed again: the message waits, and fails at
    /// its deadline as partly written.
    #[test]
    fn msg_33_a_symbol_that_never_shows_is_not_typed_again() {
        let mut s = Send::new("fake", None, LETTER);
        assert_eq!(s.at(0), SYMBOL);
        s.see(10, "");
        assert!(s.at(5000).is_empty());
        assert!(s.at(29_999).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(s.result(), UNPLACED);
    }

    /// MSG-29, MSG-33. A change to the sender's name in an earlier message must not trigger
    /// Backspace, which could erase part of the draft. Once the new symbol appears beside the
    /// draft, the typist takes it back with one Backspace even if the earlier message changes
    /// again.
    #[test]
    fn msg_33_an_older_symbol_allows_no_backspace() {
        let rows = |sender: &str, draft: &str| {
            format!("📨 Message m0 from {sender}\n{EDGE}\n❯ {draft}‸\n{EDGE}\n  footer")
        };
        let probed = || {
            let mut s = Send::new("fake", None, LETTER);
            s.show(0, &rows("A", "draft"));
            assert_eq!(s.at(200), SYMBOL);
            s.show(210, &rows("Alice", "draft"));
            assert!(s.at(410).is_empty(), "the new symbol does not show");
            s
        };
        let mut s = probed();
        assert!(s.at(29_999).is_empty());
        assert!(s.at(30_200).is_empty());
        assert_eq!(s.result(), UNPLACED);

        let mut s = probed();
        s.show(420, &rows("Alice", "draft📨"));
        assert_eq!(s.at(620), b"\x7f");
        s.show(630, &rows("Alice B", "draft"));
        assert!(s.at(830).is_empty());
        assert!(!s.typist.pasting(), "the message waits again");
        assert_eq!(s.result(), PENDING);
    }

    /// MSG-33. A change of prompt alone does not block delivery. For example, Codex shows `»` when
    /// the effort level is Ultra and `›` otherwise.
    #[test]
    fn msg_33_a_message_goes_into_a_box_whose_prompt_changed() {
        for (cli, was, is) in [
            ("codex", "› ", "» "),
            ("codex", "» ", "› "),
            ("qoder", " > ", " * "),
            ("qoder", " * ", " > "),
            ("claude", "❯ ", "> "),
        ] {
            let mut s = Send::new(cli, None, LETTER);
            s.typist.stored = Some(box_after(was));
            s.show(0, &marked_box(is, ""));
            assert_eq!(s.at(200), SYMBOL, "{cli} {is:?}");
            s.show(210, &marked_box(is, "📨"));
            assert_eq!(s.at(410), BODY, "{cli} {is:?}");
            s.show(420, &marked_box(is, "📨 Message m1 hello"));
            assert_eq!(s.at(620), b"\r", "{cli} {is:?}");
            s.show(630, &marked_box(is, ""));
            assert!(s.at(830).is_empty());
            assert_eq!(s.typist.stored, Some(box_after(is)), "the box to find next");
        }
    }

    /// MSG-33. A symbol taken back is gone once its row shows again what it showed. Until then,
    /// and at the deadline, the message is partly written, and no second Backspace goes.
    #[test]
    fn msg_33_a_symbol_that_stays_after_its_backspace_is_a_partial_write() {
        let mut s = Send::new("fake", None, LETTER);
        s.see(0, "/model");
        assert_eq!(s.at(200), SYMBOL);
        s.see(210, "/model📨");
        assert_eq!(s.at(410), b"\x7f");
        s.see(420, "/model📨 ");
        assert!(s.at(29_999).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.result(),
            failed(DeliveryFailure::InputDraft, TextWritten::Partial, false)
        );
    }

    /// MSG-29, MSG-33. A message begins 2.5 seconds after the person's last key at the earliest,
    /// once the cursor's row stood still for 200 ms. The rows beside it do not count.
    #[test]
    fn msg_33_a_message_waits_for_the_person_s_last_key_and_a_still_input() {
        let mut s = Send::new("fake", None, LETTER);
        s.term.person_key = Some(s.time(0));
        assert!(s.at(0).is_empty());
        assert!(s.at(2499).is_empty());
        s.show(2450, "conversation\n> x‸\nstatus");
        s.see(2550, "");
        assert!(s.at(2749).is_empty(), "the cursor's row changed at 2550 ms");
        s.show(2600, "conversation 2\n> ‸\nstatus 2");
        assert_eq!(s.at(2750), SYMBOL);
    }

    /// MSG-29, MSG-33, MSG-54. A draft or dialog appears after the typist offers the symbol but
    /// before the terminal accepts it. The typist writes nothing and returns the message to the
    /// queue. At the deadline, it reports what last blocked delivery.
    #[test]
    fn msg_33_a_symbol_still_to_go_stays_out_of_a_draft_and_a_dialog() {
        let draft: fn(&mut Send) = |s| s.see(10, "half a line");
        let dialog: fn(&mut Send) = |s| s.term.reading = input(InputState::Interaction);
        for (shows, reason) in [
            (draft, DeliveryFailure::InputDraft),
            (dialog, DeliveryFailure::InputInteraction),
        ] {
            let mut s = Send::new("fake", None, LETTER);
            s.typist.stored = Some(stored_box());
            assert_eq!(s.offered(0), SYMBOL, "{reason:?}");
            shows(&mut s);
            assert!(s.offered(10).is_empty(), "{reason:?}");
            assert!(!s.typist.pasting(), "{reason:?}: the message waits again");
            assert!(s.typist.paste_hold_until().is_none(), "{reason:?}");
            let (up, _answer) = Typing::keys(&names(&["Up"])).unwrap();
            s.typist.push(up);
            assert_eq!(s.at(20), b"\x1b[A", "{reason:?}: a tool's key goes on");
            assert!(s.at(29_999).is_empty(), "{reason:?}");
            assert_eq!(s.result(), PENDING, "{reason:?}");
            assert!(s.at(30_000).is_empty(), "{reason:?}");
            assert_eq!(s.withdrawn(), failed(reason, TextWritten::None, false));
        }
    }

    /// MSG-54. If the deadline passes before the terminal accepts a tool's reply to a dialog, the
    /// typist still reports the dialog as the reason delivery failed.
    #[test]
    fn msg_54_a_dialog_being_answered_at_the_deadline_is_reported() {
        let mut s = Send::new("fake", None, LETTER);
        s.typist.stored = Some(stored_box());
        assert_eq!(s.offered(0), SYMBOL);
        s.term.reading = input(InputState::Interaction);
        let (enter, _answer) = Typing::keys(&names(&["Enter"])).unwrap();
        s.typist.push(enter);
        assert_eq!(s.offered(10), b"\r");
        assert!(s.offered(29_999).is_empty());
        assert_eq!(s.result(), PENDING);
        assert!(s.offered(30_000).is_empty());
        assert_eq!(
            s.withdrawn(),
            failed(DeliveryFailure::InputInteraction, TextWritten::None, false)
        );
    }

    /// MSG-29, MSG-33. If the store cannot release the reservation, the typist writes nothing and
    /// retries the release. Once it succeeds, the recipient can read the message without the typist
    /// ever writing it.
    #[test]
    fn msg_33_a_reservation_that_cannot_be_released_writes_nothing() {
        let (post, store) = crate::messages::tests::messages();
        let mut typist = typist_for("fake", &post);
        typist.stored = Some(stored_box());
        let terminal = Terminal::default();
        let start = Instant::now();
        let (typing, number) = message(&post, LETTER, start + Duration::from_secs(30));
        typist.deliver(typing);
        let long_ago = start - Duration::from_secs(1);
        typist.observe_view(view_of(&input_box("")), start, long_ago);
        let step =
            |typist: &mut Typist, now| terminal.offer_step(typist, now, ANY, BoxWrites::Allowed);
        assert_eq!(step(&mut typist, start).write, SYMBOL);

        store.set_read_only(true);
        typist.observe_view(view_of(&input_box("half a line")), start, start);
        let kept = step(&mut typist, start);
        assert!(kept.write.is_empty() && typist.pasting());
        assert_eq!(kept.wake, Some(start + READ_INTERVAL), "it tries again");
        store.set_read_only(false);
        let released = step(&mut typist, start + READ_INTERVAL);
        assert!(released.write.is_empty() && !typist.pasting());
        assert_eq!(
            post.read("a1", &Default::default()).unwrap().messages.len(),
            1
        );
        assert!(
            step(&mut typist, start + 2 * READ_INTERVAL)
                .write
                .is_empty()
        );
        assert_eq!(
            delivered_via(&post, number),
            Some(DeliveredVia::ReadByRecipient)
        );
        assert!(!typist.busy());
    }

    /// MSG-29, MSG-33. Offering a symbol that the terminal never accepts does not use up the
    /// message's probe. The typist waits until the watched rows have been still for 200 ms and at
    /// least 2.5 seconds have passed since the person's last key, if any. It then writes the symbol
    /// and the body once each.
    #[test]
    fn msg_33_a_symbol_that_never_left_uses_up_no_probe() {
        let hinted = |hint: &str| format!("conversation\n> ‸\x1b[2m{hint}\x1b[0m\nstatus");
        for stored in [None, Some(stored_box())] {
            for (key, again) in [(None, 410), (Some(210), 2710)] {
                let case = format!("stored: {}, key: {key:?}", stored.is_some());
                let mut s = Send::new("fake", None, LETTER);
                s.typist.stored.clone_from(&stored);
                s.show(0, &hinted("Try one"));
                assert_eq!(s.offered(200), SYMBOL, "{case}");
                s.show(210, &hinted("Try another"));
                s.term.person_key = key.map(|ms| s.time(ms));
                assert!(s.offered(210).is_empty(), "{case}");
                assert!(s.offered(again - 1).is_empty(), "{case}");
                assert_eq!(s.at(again), SYMBOL, "{case}");
                s.see(again + 10, "📨");
                assert_eq!(s.at(again + 210), BODY, "{case}");
            }
        }
    }

    /// MSG-36. One Enter goes after the rows of the box changed after the paste and then stood
    /// still for 200 ms, whatever they show.
    #[test]
    fn msg_36_enter_waits_for_the_paste_to_show_and_the_box_to_stand_still() {
        let mut s = Send::posted();
        assert!(s.at(5000).is_empty(), "the paste never showed");
        s.see(5010, "📨 Message m1");
        s.see(5150, LETTER);
        assert!(s.at(5209).is_empty());
        assert!(s.at(5349).is_empty());
        assert_eq!(s.at(5350), b"\r");
        s.see(5360, "📨 Message m1\nhello again");
        assert!(s.at(29_999).is_empty(), "one Enter only");
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.result(),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                true
            )
        );
    }

    /// MSG-33, MSG-34. Repeated redraws of the same box count as still even when each frame takes
    /// two reads. The typist neither writes a key nor confirms a paste on a partial frame.
    #[test]
    fn msg_33_frames_read_in_two_parts_leave_the_box_still() {
        let mut s = Send::new("fake", None, LETTER);
        // The first read of this CLI ends in the middle of a frame.
        s.typist.forget_view();
        assert_eq!(s.redrawn(0, 1000, ""), Some((202, SYMBOL.to_vec())));
        assert_eq!(s.redrawn(210, 1000, "📨"), Some((412, BODY.to_vec())));
        assert_eq!(s.redrawn(420, 2000, "📨"), None, "the paste never showed");
        assert_eq!(s.redrawn(2000, 3000, LETTER), Some((2202, b"\r".to_vec())));
        assert_eq!(s.redrawn(2210, 2300, LETTER), None);
        assert_eq!(s.result(), PENDING);
        s.show(2300, "conversation‸");
        assert!(s.at(2300).is_empty());
        assert_eq!(
            s.result(),
            PENDING,
            "half a frame does not show the box empty"
        );
        s.see(2302, "");
        assert!(s.at(2302).is_empty());
        assert_eq!(s.result(), TYPED);
    }

    /// MSG-33. If the box alternates between two views and shows each for a total of 100 ms in the
    /// last 200 ms, neither counts as still.
    #[test]
    fn msg_33_a_box_that_shows_something_else_half_of_the_time_is_not_still() {
        let mut s = Send::new("fake", None, LETTER);
        s.typist.forget_view();
        for ms in (0..2000).step_by(20) {
            s.see(ms, "");
            assert!(s.at(ms).is_empty(), "at {ms} ms");
            s.see(ms + 10, "a hint");
            assert!(s.at(ms + 10).is_empty(), "at {} ms", ms + 10);
        }
        assert!(s.at(2009).is_empty());
        assert_eq!(s.at(2010), SYMBOL, "it showed for 110 of the last 200 ms");
    }

    /// MSG-30. A question after the symbol takes no more of the message: it stops, partly
    /// written. After the paste, a dialog holds Enter until the deadline.
    #[test]
    fn msg_30_a_dialog_after_a_write_holds_the_rest_of_the_message() {
        let mut s = Send::new("fake", None, LETTER);
        assert_eq!(s.at(0), SYMBOL);
        s.see(10, "📨");
        s.term.native_wait = Some(WaitKind::Question);
        assert!(s.at(210).is_empty());
        assert_eq!(
            s.result(),
            failed(
                DeliveryFailure::InteractionAfterWrite,
                TextWritten::Partial,
                false
            )
        );

        let mut s = Send::posted();
        s.see(220, LETTER);
        s.term.reading = input(InputState::Interaction);
        assert!(s.at(420).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.result(),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                false
            )
        );
    }

    /// MSG-35. Only a report of work new after Enter, or a frame read after Enter that shows the
    /// box without the message, confirms it.
    #[test]
    fn msg_35_only_work_reported_after_enter_or_the_box_shown_empty_after_it_confirms() {
        let mut s = Send::posted();
        s.typist.native_working = true;
        s.see(220, LETTER);
        assert_eq!(s.at(420), b"\r");
        assert!(s.at(1000).is_empty());
        assert_eq!(s.result(), PENDING, "the report came before Enter");
        s.see(1010, "");
        assert!(s.at(1011).is_empty());
        assert_eq!(s.result(), TYPED);

        let mut s = Send::submitted(LETTER);
        s.typist.native_working = true;
        assert!(s.at(500).is_empty());
        assert_eq!(s.result(), TYPED, "the message still shows");
    }

    /// MSG-36. A box that reads empty when Enter is due lost the message some other way: it gets no
    /// Enter, not even once it shows again, and stays unconfirmed.
    #[test]
    fn msg_36_a_box_read_empty_before_enter_takes_no_enter() {
        let mut s = Send::posted();
        s.see(220, LETTER);
        s.see(300, "");
        assert!(s.at(500).is_empty());
        assert_eq!(s.result(), PENDING);
        s.see(510, LETTER);
        assert!(s.at(711).is_empty());
        assert!(s.at(30_000).is_empty());
        assert_eq!(
            s.result(),
            failed(
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
                false
            )
        );
    }

    #[test]
    fn msg_42_a_takeover_drains_the_body_and_enter_of_a_started_paste() {
        let mut s = Send::new("fake", None, LETTER);
        assert_eq!(s.at(0), SYMBOL);
        assert!(!s.typist.hold_pastes());
        s.see(10, "📨");
        assert_eq!(s.at(210), BODY);
        s.see(220, LETTER);
        assert_eq!(s.at(420), b"\r");
        assert!(s.at(421).is_empty());
        s.see(430, "");
        assert!(s.at(431).is_empty());
        assert_eq!(s.result(), TYPED);
    }

    #[test]
    fn msg_57_a_changed_draft_is_left_alone() {
        for changed in [
            "📨 Message m1\nhello!",
            "📨 Message m1\nhello\nadded",
            "📨[fold]",
        ] {
            let mut s = Send::submitted(LETTER);
            s.see(500, changed);
            assert!(s.at(501).is_empty(), "{changed}");
            s.see(600, LETTER);
            assert!(s.at(1700).is_empty(), "{changed}");
            assert!(s.at(30000).is_empty());
            assert_eq!(
                s.result(),
                failed(
                    DeliveryFailure::SubmissionUnconfirmed,
                    TextWritten::Full,
                    true
                )
            );
        }
    }

    // MSG-33, MSG-35. The initial prompt leads even if the inbox arrived out of order.
    #[test]
    fn a_paste_is_settled_before_the_next_one_begins() {
        let mut s = Send::new("fake", None, "📨 first");
        let enqueue = |text: &str| message(&s.post, text, s.start + Duration::from_secs(30));
        let (two, second) = enqueue("📨 second");
        let (three, third) = enqueue("📨 third");
        let (mut prompt, startup) = enqueue("📨 start");
        s.typist.deliver(three);
        s.typist.deliver(two);
        prompt.prompt = true;
        s.typist.deliver_first(prompt);
        for (i, (id, body)) in [
            (startup, "start"),
            (s.number, "first"),
            (second, "second"),
            (third, "third"),
        ]
        .into_iter()
        .enumerate()
        {
            let ms = i as u64 * 1000;
            assert_eq!(s.at(ms), SYMBOL);
            assert_eq!(
                s.post
                    .pending()
                    .unwrap()
                    .iter()
                    .filter(|p| p.paste.is_some())
                    .count(),
                1
            );
            s.see(ms + 10, "📨");
            let space = if id == startup { "" } else { " " };
            assert_eq!(
                s.at(ms + 210),
                format!("\x1b[200~ {body}{space}\x1b[201~").as_bytes()
            );
            s.see(ms + 220, &format!("📨 {body}"));
            assert_eq!(s.at(ms + 420), b"\r");
            assert!(s.at(ms + 421).is_empty());
            assert_eq!(became(&s.post, id), PENDING);
            s.see(ms + 430, "");
            assert!(s.at(ms + 431).is_empty());
            assert_eq!(became(&s.post, id), TYPED);
            assert!(s.post.pending().unwrap().iter().all(|p| p.paste.is_none()));
        }
    }

    #[test]
    fn calls_go_before_waiting_messages_and_wait_for_one_in_the_input() {
        let mut s = Send::new("fake", None, LETTER);
        s.term.reading = input(InputState::Interaction);
        assert!(s.at(0).is_empty());
        let (keys, mut pressed) = Typing::keys(&names(&["Down", "Enter"])).unwrap();
        s.typist.push(keys);
        assert_eq!(s.at(1), b"\x1b[B\r");
        assert!(s.at(2).is_empty());
        assert_eq!(pressed.try_recv(), Ok(Ok(())));
        s.term.reading = input(InputState::Usable);
        assert_eq!(s.at(1000), SYMBOL);
        let (text, mut typed) = Typing::text("later".into(), false, Sender::person()).unwrap();
        s.typist.push(text);
        assert!(s.at(1001).is_empty());
        s.see(1010, "📨");
        assert_eq!(s.at(1210), BODY);
        s.see(1220, LETTER);
        assert!(s.at(1221).is_empty());
        assert_eq!(s.at(1420), b"\r");
        assert!(s.at(1421).is_empty());
        s.see(1430, "");
        assert!(s.at(1431).is_empty());
        assert_eq!(s.result(), TYPED);
        assert_eq!(s.at(1500), b"\x1b[200~later\x1b[201~");
        assert!(s.at(1501).is_empty());
        assert_eq!(typed.try_recv(), Ok(Ok(())));
    }

    #[test]
    fn messages_cut_off_by_the_agent_s_end_say_what_was_written() {
        for (mut s, amount, enter) in [
            (Send::new("fake", None, LETTER), TextWritten::Partial, false),
            (Send::posted(), TextWritten::Full, false),
            (Send::submitted(LETTER), TextWritten::Full, true),
        ] {
            if amount == TextWritten::Partial {
                assert_eq!(s.at(0), SYMBOL);
            }
            let (item, id) = message(&s.post, "📨 later", s.start + Duration::from_secs(30));
            s.typist.deliver(item);
            s.typist.fail_all(s.term.written as u64, "#a3 ended");
            assert_eq!(s.result(), failed(DeliveryFailure::Ended, amount, enter));
            assert_eq!(
                became(&s.post, id),
                failed(DeliveryFailure::Ended, TextWritten::None, false)
            );
            assert!(!s.typist.busy() && s.typist.held_bytes() == 0);
        }
    }

    #[test]
    fn msg_55_transfer_estimate_moves_the_deadline_once_and_never_past_the_ceiling() {
        for (length, deadline) in [(0, 10), (1500, 100), (2000, 30), (100000, 30)] {
            let text = format!("📨 {}", "a".repeat(length));
            let mut s = Send::new("codex", Some(CONSOLE), &text);
            let limit = Duration::from_secs(deadline);
            s.typist.inbox[0].deadline = s.start + limit;
            // Two UTF-16 units for the symbol and one separator. The empty body already ends in a space.
            let transfer = CONSOLE.per_char * (length as u32 + 3 + u32::from(length != 0));
            let begin = s.start + Duration::from_secs(9);
            let end = (s.start + limit)
                .max(begin + transfer + crate::delivery_limit())
                .min(begin + Duration::from_secs(300));
            assert!(!s.at(9000).is_empty());
            assert_eq!(s.typist.delivery_deadline(), end);
            s.see(9010, "📨");
            assert!(!s.at(9210).is_empty());
            for ms in [9300, 9500, 10000, 29000] {
                s.see(ms, &format!("📨 [fold {ms}]"));
                assert!(s.at(ms).is_empty());
                assert_eq!(s.typist.delivery_deadline(), end);
            }
            assert!(s.at((end - s.start).as_millis() as u64).is_empty());
            assert_eq!(
                s.result(),
                failed(
                    DeliveryFailure::SubmissionUnconfirmed,
                    TextWritten::Full,
                    false
                )
            );
        }
    }

    #[test]
    fn a_waiting_message_is_left_to_its_send_while_a_call_s_paste_is_stuck() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let post = test_messages();
        let mut typist = typist_for("fake", &post);
        let mut terminal = Terminal {
            reading: input(InputState::Interaction),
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
}
