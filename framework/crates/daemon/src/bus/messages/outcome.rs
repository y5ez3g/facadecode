//! The delivery a read records, and by when a delivery must end.

use std::time::{Duration, SystemTime};

use facade_base::model::message::{DeliveredVia, Delivery, DeliveryStatus, TextWritten};
use tokio::time::Instant;

use crate::records::time_limits;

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
pub(in crate::bus) struct Due {
    pub(in crate::bus) instant: Instant,
    pub(in crate::bus) at: String,
}

impl Due {
    /// Caps an inbox wait at the same whole call budget as a send, including its answer grace.
    pub(super) fn inbox_wait(until: Instant) -> Instant {
        until.min(Instant::now() + crate::bus::messages::SEND_TIME)
    }

    /// A whole delivery's time from now.
    pub(in crate::bus) fn now() -> Due {
        Due::within(None)
    }

    /// Projects the caller's bounded deadline to the time kept in the store.
    pub(in crate::bus) fn until(deadline: Instant) -> Due {
        let left = deadline.saturating_duration_since(Instant::now());
        Due {
            instant: deadline,
            at: facade_base::time::iso_time(SystemTime::now() + left),
        }
    }

    /// What is left of a send's 30 seconds, `time_left_ms` as the call reached the daemon, and never
    /// more than [`delivery_limit`](time_limits::delivery_limit): the rest went on the way (MSG-1,
    /// MSG-18 to MSG-21, MSG-23, MCP-11).
    pub(in crate::bus) fn within(time_left_ms: Option<u64>) -> Due {
        let limit = time_limits::delivery_limit();
        let left = time_left_ms.map_or(limit, |ms| limit.min(Duration::from_millis(ms)));
        Due {
            instant: Instant::now() + left,
            at: facade_base::time::iso_time(SystemTime::now() + left),
        }
    }
}
