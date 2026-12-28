//! START-63: launch admission on the daemon that owns the CLI process.

use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use facade_base::model::error::{ErrorBody, Reason};
use tokio::sync::Semaphore;

use crate::records::api::Cancel;
use crate::records::lifecycle::Lifecycle;

/// START-63: each core starts up to two CLIs at once, so that a CLI among many still finishes
/// starting within its 30 seconds (START-44), and a machine starts at most 32.
const STARTS_PER_CORE: u32 = 2;
const START_LIMIT: u32 = 32;
const STOP_LIMIT: u32 = 32;

pub(crate) type StartupNotice = Box<dyn FnOnce(u32) + Send>;

#[derive(Default)]
pub(crate) struct StartupWait {
    pub(crate) cancel: Cancel,
    pub(crate) queued: Option<StartupNotice>,
}

pub(crate) struct StartupSlots {
    available: Semaphore,
    limit: u32,
    /// A previous build may have started more CLIs than this build allows.
    restored_excess: Mutex<usize>,
}

pub(crate) struct StartupSlot(Arc<StartupSlots>);

impl StartupSlots {
    pub(crate) fn for_machine() -> Arc<Self> {
        let limit = limit_for(std::thread::available_parallelism().map_or(1, NonZeroUsize::get));
        #[cfg(debug_assertions)]
        let limit = std::env::var("FACADE_TEST_START_LIMIT")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|limit| (1..=START_LIMIT).contains(limit))
            .unwrap_or(limit);
        Self::new(limit)
    }

    /// LIFE-12: Stops wait in a separate pool of their own.
    pub(crate) fn for_stops() -> Arc<Self> {
        Self::new(STOP_LIMIT)
    }

    fn new(limit: u32) -> Arc<Self> {
        Arc::new(Self {
            available: Semaphore::new(limit as usize),
            limit,
            restored_excess: Mutex::default(),
        })
    }

    pub(crate) async fn acquire(
        self: &Arc<Self>,
        by_model: bool,
        wait: StartupWait,
        lifecycle: &Lifecycle,
    ) -> Result<StartupSlot, ErrorBody> {
        let StartupWait { mut cancel, queued } = wait;
        if let Some(error) = lifecycle.draining() {
            return Err(crate::records::api::received_error(error));
        }
        let cancelled =
            || ErrorBody::new(Reason::Cancelled, "Startup was cancelled before execution");
        if cancel.is_requested() {
            return Err(cancelled());
        }
        let permit = if let Ok(permit) = self.available.try_acquire() {
            permit
        } else if by_model {
            return Err(ErrorBody::new(
                Reason::Unavailable,
                format!(
                    "This machine is already starting {} agents. No agent was started.\nTry again after one of them finishes starting.",
                    self.limit
                ),
            ));
        } else {
            if let Some(queued) = queued {
                queued(self.limit);
            }
            tokio::select! {
                biased;
                () = cancel.requested() => return Err(cancelled()),
                error = lifecycle.wait_until_draining() => return Err(crate::records::api::received_error(error)),
                permit = self.available.acquire() => permit.expect("the startup semaphore stays open"),
            }
        };
        Ok(self.hold(permit))
    }

    pub(crate) async fn acquire_stop(self: &Arc<Self>) -> StartupSlot {
        self.hold(
            self.available
                .acquire()
                .await
                .expect("the slot pool stays open"),
        )
    }

    fn hold(self: &Arc<Self>, permit: tokio::sync::SemaphorePermit<'_>) -> StartupSlot {
        permit.forget();
        StartupSlot(self.clone())
    }

    /// Reclaims a slot for an already launching CLI while the new daemon recovers its agents.
    pub(crate) fn restore(self: &Arc<Self>) -> StartupSlot {
        let mut excess = self.restored_excess.lock().unwrap();
        if self.available.forget_permits(1) == 0 {
            *excess += 1;
        }
        StartupSlot(self.clone())
    }
}

/// START-63: how many CLI starts and resumes a machine with these cores runs at once.
fn limit_for(cores: usize) -> u32 {
    u32::try_from(cores)
        .unwrap_or(u32::MAX)
        .saturating_mul(STARTS_PER_CORE)
        .min(START_LIMIT)
}

impl Drop for StartupSlot {
    fn drop(&mut self) {
        let mut excess = self.0.restored_excess.lock().unwrap();
        if *excess == 0 {
            self.0.available.add_permits(1);
        } else {
            *excess -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::poll_fn, task::Poll};
    use tokio::sync::watch;

    #[tokio::test]
    async fn life_12_at_most_thirty_two_stops_hold_a_place() {
        let stops = StartupSlots::for_stops();
        let mut held = Vec::new();
        for _ in 0..32 {
            held.push(stops.acquire_stop().await);
        }
        let extra = stops.acquire_stop();
        tokio::pin!(extra);
        poll_fn(|cx| {
            assert!(extra.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let launch_slots = StartupSlots::for_machine();
        let launch = launch_slots
            .acquire(true, StartupWait::default(), &Lifecycle::new())
            .await;
        assert!(launch.is_ok(), "the start pool is independent");
        drop(held.pop());
        let _granted = extra.await;
    }

    #[test]
    fn start_63_a_machine_starts_two_clis_a_core_and_at_most_32() {
        assert_eq!(limit_for(1), 2);
        assert_eq!(limit_for(6), 12);
        assert_eq!(limit_for(16), 32);
        assert_eq!(limit_for(64), 32);
    }

    #[tokio::test]
    async fn a_model_is_refused_and_people_wait_in_order() {
        let lifecycle = Lifecycle::new();
        let slots = StartupSlots::new(1);
        let slot = slots
            .acquire(true, StartupWait::default(), &lifecycle)
            .await
            .unwrap();
        let refused = slots
            .acquire(true, StartupWait::default(), &lifecycle)
            .await;
        let Err(refused) = refused else {
            panic!("a full machine must refuse a model")
        };
        assert_eq!(refused.data.reason, Reason::Unavailable);
        assert_eq!(
            refused.message,
            "This machine is already starting 1 agents. No agent was started.\nTry again after one of them finishes starting."
        );

        let (cancel, signal) = watch::channel(false);
        let (queued, noticed) = tokio::sync::oneshot::channel();
        let first = slots.acquire(
            false,
            StartupWait {
                cancel: Cancel::of(signal),
                queued: Some(Box::new(move |limit| {
                    let _ = queued.send(limit);
                })),
            },
            &lifecycle,
        );
        let second = slots.acquire(false, StartupWait::default(), &lifecycle);
        let third = slots.acquire(false, StartupWait::default(), &lifecycle);
        tokio::pin!(first, second, third);
        poll_fn(|cx| {
            assert!(first.as_mut().poll(cx).is_pending());
            assert!(second.as_mut().poll(cx).is_pending());
            assert!(third.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;

        assert_eq!(noticed.await.unwrap(), 1);
        cancel.send_replace(true);
        assert!(matches!(first.await, Err(error) if error.data.reason == Reason::Cancelled));
        drop(slot);
        poll_fn(|cx| {
            assert!(third.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let granted = second.await.unwrap();
        drop(granted);
        assert!(third.await.is_ok());
    }

    #[tokio::test]
    async fn a_takeover_waits_for_excess_recovered_starts_to_settle() {
        let lifecycle = Lifecycle::new();
        let slots = StartupSlots::new(1);
        let first = slots.restore();
        let second = slots.restore();
        drop(first);
        assert!(
            slots
                .acquire(true, StartupWait::default(), &lifecycle)
                .await
                .is_err()
        );
        drop(second);
        assert!(
            slots
                .acquire(true, StartupWait::default(), &lifecycle)
                .await
                .is_ok()
        );
    }
}
