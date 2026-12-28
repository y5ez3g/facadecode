//! Defines request and delivery deadlines and how long the store keeps records.

use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

/// How long a request ID answers again.
pub(crate) const REQUEST_HOUR: Duration = Duration::from_secs(60 * 60);

/// The time an hour before now, as request IDs look back to.
pub(crate) fn an_hour_ago() -> String {
    facade_base::time::iso_time(
        SystemTime::now()
            .checked_sub(REQUEST_HOUR)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    )
}

/// The origin sets a route before the receiver dates its receipt. Keep the route for the
/// one-hour receipt window plus the maximum time a send can spend getting there.
pub(crate) fn send_route_cutoff() -> String {
    let age = REQUEST_HOUR.saturating_add(delivery_ceiling());
    facade_base::time::iso_time(
        SystemTime::now()
            .checked_sub(age)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    )
}

/// Default time to deliver a message after the daemon saves it (MSG-18). MCP has the same time to
/// accept a send after the call arrives. Starting a paste can extend the delivery deadline (MSG-55).
pub(crate) const DELIVERY_TIME: Duration = SEND_TIMEOUT.saturating_sub(ANSWER_GRACE);

/// The budget to accept a send into the recipient's inbox.
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// Time kept for the daemon's delivery receipt to reach the relay.
const ANSWER_GRACE: Duration = Duration::from_millis(500);

pub(crate) const MAX_TERMINAL_SEND: Duration = Duration::from_secs(300);

/// The default delivery time, [`DELIVERY_TIME`]. A debug build reads a longer one from
/// `FACADE_TEST_DELIVERY_MS`, once.
pub(crate) fn delivery_limit() -> Duration {
    static LIMIT: OnceLock<Duration> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        #[cfg(debug_assertions)]
        if let Some(ms) = std::env::var("FACADE_TEST_DELIVERY_MS")
            .ok()
            .and_then(|ms| ms.parse::<u64>().ok())
        {
            return Duration::from_millis(ms);
        }
        DELIVERY_TIME
    })
}

/// The largest persisted delivery window this daemon can admit.
pub(crate) fn delivery_ceiling() -> Duration {
    delivery_limit().max(MAX_TERMINAL_SEND)
}

/// How long messages are kept (MSG-9, STORE-12).
pub(crate) const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub(crate) fn kept_since(now: SystemTime) -> String {
    facade_base::time::iso_time(now.checked_sub(KEPT_FOR).unwrap_or(SystemTime::UNIX_EPOCH))
}
