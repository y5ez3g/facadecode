//! START-73. The keys that a driver has pressed after its CLI starts and before the first message.
//! The driver says what to press, what to wait for on the screen and when it is done. The actor
//! owns the terminal, checks each request against the screen and presses nothing of its own. A
//! person who types first takes over, and a question of the CLI interrupts the plan.

use std::time::{Duration, Instant};

use facade_base::model::terminal::InputState;

use crate::interface::reading::Frame;

/// One run's start keys, planned by its driver. The actor owns the plan and all terminal I/O.
/// Requests can expire before issue.
pub trait StartKeys: Send + Sync {
    /// Read a frame or timer and request input through the actor's queue.
    /// The actor rejects a second request while the first is pending.
    fn step(
        &mut self,
        now: Instant,
        view: &KeyView<'_>,
        press: &mut dyn FnMut(KeyPress) -> Result<(), String>,
    ) -> KeyStep;
    /// Whether a person's key can take over or has to wait.
    fn status(&self) -> KeyStatus;
    /// Distinguish a dialog opened by this plan from a question for the person.
    fn owns_dialog(&self, frame: &Frame) -> bool;
    /// The actor cancels pending requests when a question appears. Return a warning, if any.
    fn interrupt(&mut self) -> Option<String>;
    /// Recheck a queued request against the latest complete frame before issue.
    fn can_write(&self, frame: &Frame) -> bool;
    /// Capture what was on screen when the terminal took the request.
    fn issued(&mut self, frame: &Frame);
    /// Start any key interval at the actual completion time, even for a late receipt.
    fn written(&mut self, at: Instant, pause: Duration);
}

/// What one step of a plan sees. A driver can wait for a quiet frame or a fresh echo without
/// reading a clock or the terminal itself.
pub struct KeyView<'a> {
    /// The same screen the actor used to read the input.
    pub frame: &'a Frame,
    /// Whether the terminal finished drawing this frame.
    pub complete: bool,
    /// What the actor can use the input box for.
    pub input: InputState,
    /// Whether a turn is already under way.
    pub works: bool,
    /// Suspended while the CLI asks its own question.
    pub start_bound: Option<Instant>,
    /// When the current drawing counts as still.
    pub still_at: Instant,
    /// How long to observe unchanged input.
    pub quiet: Duration,
    /// Whether the typist still has calls to finish.
    pub typing: bool,
}

/// Where a requested key goes, as the driver names it. The actor checks the target against the
/// current frame before it writes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KeyTarget {
    /// To the message input.
    Input,
    /// To a dialog that the plan opened.
    Dialog,
}

/// A key a plan asks the actor to press.
pub enum KeyPress {
    /// Paste the text without submitting it. Text goes to the message input only.
    Text {
        /// The text to paste.
        text: String,
        /// The request expires at this instant.
        deadline: Instant,
    },
    /// Request one key.
    Key {
        /// Key name accepted by the typist.
        key: String,
        /// The request expires at this instant.
        deadline: Instant,
        /// Where the key goes.
        target: KeyTarget,
    },
}

impl KeyPress {
    /// Where this request goes.
    pub fn target(&self) -> KeyTarget {
        match self {
            KeyPress::Text { .. } => KeyTarget::Input,
            KeyPress::Key { target, .. } => *target,
        }
    }
}

/// A plan can yield to the person before requesting any input.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KeyStatus {
    /// A key from the person can take over.
    Watching,
    /// Keep other input queued.
    Active,
    /// The actor has sent the final key. Wait for the write receipt and the pause after the write.
    Finishing,
    /// Release keys and calls even if delivery must still wait.
    Done,
}

/// What one step of a plan came to. Output also wakes the actor.
pub struct KeyStep {
    /// Next timer, if needed.
    pub wake: Option<Instant>,
    /// A success or failure to log on this call, as a whole sentence.
    pub outcome: Option<Result<String, String>>,
    /// Keep the plan and hold messages until another observation.
    pub keep: bool,
}
