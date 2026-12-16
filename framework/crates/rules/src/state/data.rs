//! Data used to read the state of a CLI (MSG-48).
use crate::{InputRule, Pattern};
use serde::Deserialize;

/// How Facade Framework reads the CLI's state from its screen or a report's words.
/// Screen patterns match a whole logical line (the rows a soft wrap joins), without its trailing spaces.
#[derive(Debug, Deserialize)]
#[serde(tag = "mechanism", rename_all = "snake_case", deny_unknown_fields)]
pub enum StateRule {
    /// The message input, a working line on its edge or above it, and the questions that take its
    /// place.
    Composer(ComposerStatus),
    /// For a CLI that may send no state reports, read until it reports, around its input frame:
    /// working while its working line stands above the frame, idle in its known resting layout,
    /// waiting for the person while a sign-in or trust question stands in place of the frame.
    FrameTranscript(Box<FrameTranscript>),
    /// For a CLI that reports `working` while commands it left in the background outlive its turn:
    /// a finished turn above its input prompt narrows that report to idle.
    BackgroundCorrection(Box<BackgroundCorrection>),
    /// For a CLI that reports `working` while work it left in the background outlives its turn, and names that work
    /// in the report's words: such a report reads as `idle`.
    BackgroundReport(Box<BackgroundReport>),
    /// For a CLI that reports a turn whose model call failed as a turn that ended: the error drawn
    /// right above the turn's summary, at the end of the conversation over the input box, turns
    /// the report into an error with the error's words. The patterns guard every version: a
    /// layout drawn otherwise stops matching and reads nothing.
    TurnError(Box<TurnError>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComposerStatus {
    /// Whether the CLI draws a frame around its message input. For an unframed input, the reader
    /// searches for the prompt starting at the cursor's line (MSG-48).
    #[serde(default)]
    pub framed: bool,
    /// A pattern that matches a line on the startup screen. While it matches, the reader treats the
    /// message input as absent.
    pub starting: Option<Pattern>,
    /// A line shown on the message input's edge or above it while the CLI works.
    #[serde(default)]
    pub working: Vec<Pattern>,
    /// Shown where the message input is not, while the CLI waits for a sign-in.
    #[serde(default)]
    pub authentication: Vec<Pattern>,
    /// Shown where the message input is not, while the CLI waits for an approval.
    #[serde(default)]
    pub permission: Vec<Pattern>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnError {
    /// The line that begins the error; its one capture starts the error's words.
    pub error: Pattern,
    /// The summary under a turn that produced nothing (one that produced words shows a rate).
    pub summary: Pattern,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameTranscript {
    /// The one line under the frame, which completes it.
    pub footer: Pattern,
    /// The line above the frame while a turn goes on, whole or cut short after its time. A line
    /// that starts with `answer` drawn bold is an answer, not this line.
    pub working: Pattern,
    /// The working line with its mark squeezed out, which the CLI draws where the line is wider
    /// than the screen. It counts only where it reaches the screen's right edge.
    pub squeezed_working: Option<Pattern>,
    /// A usage warning, which may stand between the working line and the frame.
    pub usage: Pattern,
    /// Queued input, which may stand there too; its continuation lines are indented or start with
    /// `queue_continuation`.
    pub queued: Pattern,
    /// Also starts a detail row right under the working line, which may stand between it and the
    /// frame with indented rows under it.
    pub queue_continuation: String,
    /// The CLI's header, above the frame of a new conversation.
    pub header: Pattern,
    /// What starts the line above an idle frame, past the indented lines of an earlier answer.
    pub idle_marks: Vec<String>,
    /// What starts an answer, drawn bold; not bold, the same mark is a working line's.
    pub answer: String,
    /// The sign-in choices, all of which show while the CLI waits for the person to sign in.
    pub sign_in: Vec<Pattern>,
    /// The question whether the person trusts the workspace.
    pub trust: Pattern,
    /// The CLI reports an answer that asks the person something as a question, though its turn has
    /// ended and its input is there. The report then reads as `done`.
    #[serde(default)]
    pub answers_ask: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundCorrection {
    /// A line the CLI may draw under its model line.
    pub hints: Pattern,
    /// The dim line above the prompt that counts the commands running in the background; its one
    /// capture is the count.
    pub background: Pattern,
    /// That line in full, `${count}` for the count and `${s}` for a plural's ending. The CLI crops
    /// it at the screen's right edge.
    pub footer: String,
    /// The dim summary of the finished turn, above that line.
    pub worked: Pattern,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundReport {
    /// The words of a `working` report sent while only background work runs.
    pub background: Pattern,
}

impl FrameTranscript {
    pub(crate) fn check(&self, input: &InputRule) -> Result<(), String> {
        if !matches!(input, InputRule::Frame(_)) {
            return Err("status frame_transcript reads around an input frame".into());
        }
        let mut marks = self
            .idle_marks
            .iter()
            .chain([&self.answer, &self.queue_continuation]);
        if self.sign_in.is_empty() || marks.any(String::is_empty) {
            return Err(
                "status frame_transcript needs sign-in choices and marks that are not empty".into(),
            );
        }
        Ok(())
    }
}

impl BackgroundCorrection {
    pub(crate) fn check(&self, input: &InputRule) -> Result<(), String> {
        if !matches!(input, InputRule::Prompt(_)) {
            return Err("status background_correction reads above an input prompt".into());
        }
        if self.background.captures_len() != 2 {
            return Err("status background must have exactly one capture, the count".into());
        }
        let (count, plural) = (super::COUNT, super::PLURAL);
        let named_once = self.footer.matches(count).count() == 1;
        let rest = self.footer.replace(count, "").replace(plural, "");
        if named_once && !rest.contains("${") {
            return Ok(());
        }
        Err(format!(
            "status footer must name {count} exactly once and nothing else to fill in but {plural}"
        ))
    }
}

impl TurnError {
    pub(crate) fn check(&self, input: &InputRule) -> Result<(), String> {
        if !matches!(input, InputRule::Box(_)) {
            return Err("status turn_error reads above an input box".into());
        }
        if self.error.captures_len() != 2 {
            return Err(
                "status error must have exactly one capture, the start of the error's words".into(),
            );
        }
        Ok(())
    }
}
