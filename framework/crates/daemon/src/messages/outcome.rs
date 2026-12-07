//! How a delivery ends, and by when it must.

use std::time::{Duration, SystemTime};

use facade_base::model::message::{
    DeliveredVia, Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus, TextWritten,
};
use tokio::time::Instant;

use crate::delivery_limit;

/// How a delivery ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The CLI took the submitted message out of its input.
    Typed,
    /// A reserved paste was never issued, or the terminal cleared its unconsumed draft.
    /// An earlier daemon's Enter can be unknown after cleanup.
    Withdrawn {
        reason: DeliveryFailure,
        text_written: TextWritten,
        enter_written: Option<bool>,
        seen: Option<DeliverySeen>,
    },
    /// Not delivered. `text_written` tracks the text that reached the terminal.
    /// `enter_written` tracks the submission key and is None when the write outcome is unknown.
    /// `seen` is what the input showed, where the reason can say more.
    Failed {
        reason: DeliveryFailure,
        text_written: TextWritten,
        enter_written: Option<bool>,
        seen: Option<DeliverySeen>,
    },
}

impl Outcome {
    /// Typing began and nobody can say how it ended.
    pub(crate) const UNCONFIRMED: Outcome = Outcome::Failed {
        reason: DeliveryFailure::SubmissionUnconfirmed,
        text_written: TextWritten::Unknown,
        enter_written: None,
        seen: None,
    };

    /// Not delivered, for `reason`, and none of it typed.
    pub(crate) fn untyped(reason: DeliveryFailure) -> Outcome {
        Outcome::Failed {
            reason,
            text_written: TextWritten::None,
            enter_written: Some(false),
            seen: None,
        }
    }

    /// The same outcome, saying what the input showed. A delivery that was typed has nothing to
    /// add.
    pub(crate) fn with_seen(self, what: Option<DeliverySeen>) -> Outcome {
        match self {
            Outcome::Typed => Outcome::Typed,
            Outcome::Withdrawn {
                reason,
                text_written,
                enter_written,
                ..
            } => Outcome::Withdrawn {
                reason,
                text_written,
                enter_written,
                seen: what,
            },
            Outcome::Failed {
                reason,
                text_written,
                enter_written,
                ..
            } => Outcome::Failed {
                reason,
                text_written,
                enter_written,
                seen: what,
            },
        }
    }

    /// Takes a message out of its inbox when it expired before pasting or the terminal confirmed
    /// clearing its paste before submission.
    pub(super) fn withdraws(self, pasted: bool) -> bool {
        match self {
            Outcome::Withdrawn { .. } => pasted,
            Outcome::Failed {
                reason:
                    DeliveryFailure::Timeout
                    | DeliveryFailure::InputDraft
                    | DeliveryFailure::InputInteraction
                    | DeliveryFailure::InputUnknown,
                text_written: TextWritten::None,
                ..
            } => !pasted,
            _ => false,
        }
    }

    /// The delivery this outcome records, ending at `at`.
    pub(super) fn delivery(self, at: &str) -> Delivery {
        let (reason, text_written, enter_written, seen) = match self {
            Outcome::Typed => {
                return Delivery {
                    status: DeliveryStatus::Success,
                    reason: None,
                    seen: None,
                    text_written: TextWritten::Full,
                    enter_written: Some(true),
                    deadline: None,
                    delivered_via: Some(DeliveredVia::TypedIntoInput),
                    delivered_at: Some(at.to_string()),
                };
            }
            Outcome::Withdrawn {
                reason,
                text_written,
                enter_written,
                seen,
            }
            | Outcome::Failed {
                reason,
                text_written,
                enter_written,
                seen,
            } => (reason, text_written, enter_written, seen),
        };
        Delivery {
            status: DeliveryStatus::Failure,
            reason: Some(reason),
            seen,
            text_written,
            enter_written,
            deadline: None,
            delivered_via: None,
            delivered_at: None,
        }
    }
}

/// The delivery a read gives a message at `at`. Where its typist had begun pasting it, nobody knows
/// how much of it reached the terminal.
pub(super) fn read_delivery(before: &Delivery, typing: bool, at: &str) -> Delivery {
    let (text_written, enter_written) = if typing {
        (TextWritten::Unknown, None)
    } else {
        (before.text_written, before.enter_written)
    };
    Delivery {
        status: DeliveryStatus::Success,
        reason: None,
        seen: None,
        text_written,
        enter_written,
        deadline: None,
        delivered_via: Some(DeliveredVia::ReadByRecipient),
        delivered_at: Some(at.to_string()),
    }
}

/// When a delivery beginning now must end: on the daemon's clock, and as the store writes it.
pub(crate) struct Due {
    pub(crate) instant: Instant,
    pub(crate) at: String,
}

impl Due {
    /// Caps an inbox wait at the same whole call budget as a send, including its answer grace.
    pub(super) fn inbox_wait(until: Instant) -> Instant {
        until.min(Instant::now() + super::SEND_TIME)
    }

    /// A whole delivery's time from now.
    pub(crate) fn now() -> Due {
        Due::within(None)
    }

    /// Projects the caller's bounded deadline to the time kept in the store.
    pub(crate) fn until(deadline: Instant) -> Due {
        let left = deadline.saturating_duration_since(Instant::now());
        Due {
            instant: deadline,
            at: facade_base::time::iso_time(SystemTime::now() + left),
        }
    }

    /// What is left of a send's 30 seconds, `time_left_ms` as the call reached the daemon, and never
    /// more than [`delivery_limit`]: the rest went on the way (MSG-1, MSG-18 to MSG-21, MSG-23, MCP-11).
    pub(crate) fn within(time_left_ms: Option<u64>) -> Due {
        let limit = delivery_limit();
        let left = time_left_ms.map_or(limit, |ms| limit.min(Duration::from_millis(ms)));
        Due {
            instant: Instant::now() + left,
            at: facade_base::time::iso_time(SystemTime::now() + left),
        }
    }
}
