//! Writes to the keeper's log and prunes old entries.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// Writes a line to the keeper's log.
pub(crate) fn log(level: &str, message: &str) {
    facade_base::log::write("keeper", level, message);
}

/// Maintains the log from the keeper's event loop after it takes its service lock.
pub(crate) fn prune_log_if_due(framework: &Path, now: Instant, next: &mut Instant) {
    const INTERVAL: Duration = Duration::from_secs(60 * 60);

    if now < *next {
        return;
    }
    *next = now + INTERVAL;
    let path = framework.join("logs").join("keeper.log");
    if let Err(err) = facade_base::log::prune(&path, SystemTime::now()) {
        log("warn", &format!("could not prune the keeper's log: {err}"));
    }
}
