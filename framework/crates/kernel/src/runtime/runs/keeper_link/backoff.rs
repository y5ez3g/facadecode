//! The delay before the keeper is started again.

use std::time::{Duration, Instant};

/// When to start the keeper again. Losing the lock to another process leaves it as it is; a minute
/// of healthy running starts it over.
#[derive(Clone, Debug)]
pub(super) struct RestartBackoff {
    /// The delay for the next call to [`RestartBackoff::schedule`].
    pub(super) delay: Duration,
    /// The time of the next scheduled restart, if any.
    pub(super) at: Option<Instant>,
}

impl RestartBackoff {
    const FIRST_DELAY: Duration = Duration::from_millis(500);
    const MAX_DELAY: Duration = Duration::from_secs(30);
    /// How long the keeper runs before its delay starts over.
    const HEALTHY_AFTER: Duration = Duration::from_secs(60);
    /// How long a start waits for the keeper's report.
    pub(super) const STARTUP_REPORT_TIMEOUT: Duration = Duration::from_secs(10);

    /// Sets the next start at `now` plus the delay, and returns that delay; each one doubles the
    /// next, up to `MAX_DELAY`.
    pub(super) fn schedule(&mut self, now: Instant) -> Duration {
        let next = (self.delay * 2).min(Self::MAX_DELAY);
        let delay = std::mem::replace(&mut self.delay, next);
        self.at = Some(now + delay);
        delay
    }

    /// Starts the delay over where the keeper has run since `since` for `HEALTHY_AFTER`.
    pub(super) fn healthy(&mut self, since: Instant, now: Instant) {
        if now.saturating_duration_since(since) < Self::HEALTHY_AFTER {
            return;
        }
        self.delay = Self::FIRST_DELAY;
    }
}

impl Default for RestartBackoff {
    fn default() -> RestartBackoff {
        RestartBackoff {
            delay: RestartBackoff::FIRST_DELAY,
            at: None,
        }
    }
}
