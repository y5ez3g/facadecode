//! The idle deadline for one machine session.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use facade_base::test_points::time_for_test;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::network::wire::{self, SessionWork};

/// How long a machine session stays open once its last work ends, on each end: ten minutes, so a
/// reply from the other machine still comes back over a connection only this one can open. The
/// open session counts as its daemon's work, so the daemon stays for it.
const IDLE_DELAY: Duration = Duration::from_secs(10 * 60);

/// The idle delay, which a debug build lets a test set through `FACADE_TEST_SESSION_IDLE_MS`.
pub(super) fn idle_delay() -> Duration {
    static DELAY: LazyLock<Duration> =
        LazyLock::new(|| time_for_test("FACADE_TEST_SESSION_IDLE_MS").unwrap_or(IDLE_DELAY));
    *DELAY
}

pub(super) type SessionHold = Box<dyn Send>;

pub(super) type BeginSessionWork = dyn Fn(SessionWork) -> Option<SessionHold> + Send + Sync;

#[derive(Default)]
pub(super) struct Activity {
    head: Mutex<Head>,
    changed: Notify,
}

#[derive(Default)]
struct Head {
    count: usize,
    deadline: wire::Deadline,
    reaped: bool,
}

pub(super) struct SessionActivity {
    activity: Arc<Activity>,
    _work: Option<SessionHold>,
}

impl Activity {
    pub(super) fn start(&self) {
        let mut head = self.head.lock().unwrap();
        if head.count == 0 {
            head.deadline = Some(Instant::now() + idle_delay());
            self.changed.notify_one();
        }
    }

    pub(super) fn hold(self: &Arc<Self>, work: Option<SessionHold>) -> Option<SessionActivity> {
        let mut head = self.head.lock().unwrap();
        if head.reaped {
            return None;
        }
        head.count += 1;
        if head.deadline.take().is_some() {
            self.changed.notify_one();
        }
        Some(SessionActivity {
            activity: self.clone(),
            _work: work,
        })
    }

    pub(super) async fn reap(&self) {
        loop {
            let deadline = {
                let mut head = self.head.lock().unwrap();
                if head
                    .deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    head.reaped = true;
                    return;
                }
                head.deadline
            };
            tokio::select! {
                () = self.changed.notified() => {}
                () = wire::expires(deadline) => {}
            }
        }
    }
}

impl Drop for SessionActivity {
    fn drop(&mut self) {
        let mut head = self.activity.head.lock().unwrap();
        head.count -= 1;
        if head.count == 0 {
            head.deadline = Some(Instant::now() + idle_delay());
            self.activity.changed.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session outlives the daemon's own 30 idle seconds by far, and keeps its daemon until it
    /// closes, so a reply over a one-way connection has ten minutes to come back.
    #[test]
    fn a_session_stays_open_ten_minutes_after_its_last_work() {
        assert_eq!(IDLE_DELAY, Duration::from_secs(600));
    }
}
