//! What an agent's typist and the keeper of the messages tell each other about a delivery.

use std::time::Duration;

use facade_base::model::message::{DeliveryFailure, TextWritten};
use tokio::time::Instant;

/// The account of the messages being delivered, which their keeper holds. A typist calls it in its
/// agent's turn and holds no lock. A call may write to a store; it waits for no agent and no network.
pub trait Ledger: Send + Sync {
    /// Whether message `number` is still to be typed: open, its paste not begun, and not read. This
    /// allows no paste: only [`Ledger::begin_paste`] does.
    fn still_to_type(&self, number: u64) -> bool;

    /// Records that the paste of message `number` begins, before any of it is written. Its delivery
    /// ends by `deadline`, or later where writing the text takes `needs` (MSG-55).
    fn begin_paste(
        &self,
        number: u64,
        now: Instant,
        deadline: Instant,
        needs: Duration,
    ) -> PasteDecision;

    /// Gives the recorded paste of message `number` back: nothing of it is in the CLI's input, and
    /// the message is still to be typed. Returns false where that could not be recorded: the paste
    /// stays recorded then.
    fn give_back(&self, number: u64) -> bool;

    /// Ends the deliveries among `numbers` still open, as `outcome` says. The typist notes those
    /// that fail, for its actor to log with what the input showed (MSG-54).
    fn settle(&self, numbers: &[u64], outcome: Outcome) -> Settlement;
}

/// What a settlement found and did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// The deliveries that were open before it.
    pub open_before: Vec<u64>,
    /// Whether to settle them again: they stay open, because the outcome could not be recorded.
    /// False says no more than that this is not needed.
    pub retry: bool,
}

/// Whether a paste may begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteDecision {
    /// The paste may begin.
    Granted {
        /// The deadline for completing delivery.
        until: Instant,
    },
    /// The message is not to be typed any more.
    Gone,
    /// Its beginning could not be recorded: nothing may be typed now, or a restart could type it
    /// again.
    NotNow,
}

/// How a delivery ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The CLI took the submitted message out of its input.
    Typed,
    /// Not delivered: its recorded paste was never issued, so nothing reached the CLI.
    Unissued {
        /// Why the message was not delivered.
        reason: DeliveryFailure,
    },
    /// Delivery failed.
    Failed {
        /// Why the message was not delivered.
        reason: DeliveryFailure,
        /// How much of the text reached the terminal.
        text_written: TextWritten,
        /// Whether the submission key reached the terminal, or `None` if unknown.
        enter_written: Option<bool>,
    },
}

impl Outcome {
    /// Typing began and nobody can say how it ended.
    pub const UNCONFIRMED: Outcome = Outcome::Failed {
        reason: DeliveryFailure::SubmissionUnconfirmed,
        text_written: TextWritten::Unknown,
        enter_written: None,
    };

    /// Not delivered, for `reason`, and none of it typed.
    pub fn untyped(reason: DeliveryFailure) -> Outcome {
        Outcome::Failed {
            reason,
            text_written: TextWritten::None,
            enter_written: Some(false),
        }
    }
}
