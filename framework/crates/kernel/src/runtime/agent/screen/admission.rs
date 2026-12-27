//! Admission for checkpoint preparation through publication (TERM-48).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

const OPTIONAL_LIMIT: usize = 2;

pub(super) struct Writers {
    active: AtomicUsize,
    waiting: Mutex<Option<VecDeque<Arc<Notify>>>>,
}

impl Writers {
    pub(super) const fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
            waiting: Mutex::new(Some(VecDeque::new())),
        }
    }

    pub(super) fn active(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    pub(super) fn request(&'static self) -> Option<Admission> {
        let mut waiting = self.waiting.lock().unwrap();
        let queue = waiting.as_mut()?;
        let wake = Arc::new(Notify::new());
        queue.push_back(Arc::clone(&wake));
        Some(Admission {
            writers: self,
            wake: Some(wake),
        })
    }

    pub(super) fn stop_optional(&self) {
        self.waiting.lock().unwrap().take();
    }

    pub(super) fn force(&'static self) -> Writing {
        self.active.fetch_add(1, Ordering::SeqCst);
        Writing(self)
    }

    fn wake_first(&self, waiting: &VecDeque<Arc<Notify>>) {
        if self.active() < OPTIONAL_LIMIT
            && let Some(first) = waiting.front()
        {
            first.notify_one();
        }
    }
}

/// One place in the queue. Dropping a waiting screen lets the next screen proceed.
pub(super) struct Admission {
    writers: &'static Writers,
    wake: Option<Arc<Notify>>,
}

impl Admission {
    pub(super) fn try_admit(&mut self) -> Option<Writing> {
        let wake = self.wake.as_ref()?;
        let mut waiting = self.writers.waiting.lock().unwrap();
        let queue = waiting.as_mut()?;
        if !queue.front().is_some_and(|first| Arc::ptr_eq(first, wake)) {
            return None;
        }
        self.writers
            .active
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |active| {
                (active < OPTIONAL_LIMIT).then_some(active + 1)
            })
            .ok()?;
        queue.pop_front();
        self.wake = None;
        self.writers.wake_first(queue);
        Some(Writing(self.writers))
    }

    pub(super) async fn admitted(&mut self) -> Writing {
        loop {
            if let Some(writing) = self.try_admit() {
                return writing;
            }
            // A notification sent before the actor polls is kept as a permit.
            self.wake
                .as_ref()
                .expect("waiting admission")
                .notified()
                .await;
        }
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        let Some(wake) = self.wake.as_ref() else {
            return;
        };
        let mut waiting = self.writers.waiting.lock().unwrap();
        if let Some(queue) = waiting.as_mut() {
            if let Some(at) = queue.iter().position(|entry| Arc::ptr_eq(entry, wake)) {
                queue.remove(at);
            }
            self.writers.wake_first(queue);
        }
    }
}

pub(in crate::runtime::agent) struct Writing(&'static Writers);

impl Drop for Writing {
    fn drop(&mut self) {
        let waiting = self.0.waiting.lock().unwrap();
        self.0.active.fetch_sub(1, Ordering::SeqCst);
        if let Some(queue) = waiting.as_ref() {
            self.0.wake_first(queue);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent::screen::disk::{log_path, published_generation};
    use crate::runtime::agent::screen::recovery::load;
    use crate::runtime::agent::screen::tests::temp_dir;
    use crate::runtime::agent::screen::{CHECKPOINT_AFTER_BYTES, LoggedScreen, MAX_LOG_BYTES};

    #[test]
    fn a_later_checkpoint_cannot_take_the_first_waiters_slot() {
        static WRITERS: Writers = Writers::new();
        let first = WRITERS.request().unwrap().try_admit().unwrap();
        let second = WRITERS.request().unwrap().try_admit().unwrap();
        let mut earlier = WRITERS.request().unwrap();
        let mut later = WRITERS.request().unwrap();
        assert!(earlier.try_admit().is_none());
        drop(first);
        assert!(
            later.try_admit().is_none(),
            "the earlier request keeps its place (TERM-48)"
        );
        let next = earlier.try_admit().unwrap();
        assert!(later.try_admit().is_none());
        drop(second);
        let last = later.try_admit().unwrap();
        drop((next, last));
        assert_eq!(WRITERS.active(), 0);
    }

    #[tokio::test]
    async fn continuous_output_cannot_starve_an_earlier_checkpoint() {
        static WRITERS: Writers = Writers::new();
        let first = WRITERS.request().unwrap().try_admit().unwrap();
        let _second = WRITERS.request().unwrap().try_admit().unwrap();
        let (_folder, dir) = temp_dir("deferred-checkpoint");
        let mut logged = LoggedScreen::create(dir.clone(), "a1", 40, 6).await;
        logged.feed(b"FIRST\r\n");
        assert!(logged.screen().at_clean_point());
        logged.log.as_mut().unwrap().output_since_capture = CHECKPOINT_AFTER_BYTES;

        logged.checkpoint_with_writers(&WRITERS);
        assert!(!logged.checkpoint_running());
        assert!(!log_path(&dir, 2).exists(), "TERM-48: journal setup waits");
        logged.feed(b"SECOND\r\n");
        assert_eq!(
            load(&dir, "a1", false).unwrap().0.text(10),
            ["FIRST", "SECOND"],
            "TERM-47: the current journal already contains both writes"
        );

        let (_other, other_dir) = temp_dir("continuous-output");
        let mut noisy = LoggedScreen::create(other_dir.clone(), "a2", 40, 6).await;
        noisy.log.as_mut().unwrap().output_since_capture = CHECKPOINT_AFTER_BYTES;
        noisy.checkpoint_with_writers(&WRITERS);

        let (parked, waiting) = tokio::sync::oneshot::channel();
        let quiet = tokio::spawn(async move {
            let writing = {
                let mut admission = std::pin::pin!(logged.checkpoint_waits().0);
                std::future::poll_fn(|cx| {
                    assert!(admission.as_mut().poll(cx).is_pending());
                    std::task::Poll::Ready(())
                })
                .await;
                parked.send(()).unwrap();
                admission.await
            };
            logged.admit_checkpoint(writing);
            assert!(logged.checkpoint_running());
            let written = logged.checkpoint_written().await;
            assert_eq!(WRITERS.active(), 1);
            logged.finish_checkpoint(written);
        });
        waiting.await.unwrap();
        drop(first);
        for _ in 0..16 {
            noisy.feed(b"MORE\r\n");
            noisy.checkpoint_with_writers(&WRITERS);
        }
        assert!(
            !log_path(&other_dir, 2).exists(),
            "later output cannot jump the queue (TERM-48)"
        );

        tokio::time::timeout(std::time::Duration::from_secs(5), quiet)
            .await
            .expect("TERM-48: releasing a slot wakes the quiet screen")
            .unwrap();
        assert_eq!(published_generation(&dir).unwrap(), Some(2));
        assert_eq!(
            load(&dir, "a1", false).unwrap().0.text(10),
            ["FIRST", "SECOND"]
        );

        let writing = noisy.checkpoint_waits().0.await;
        noisy.admit_checkpoint(writing);
        let written = noisy.checkpoint_written().await;
        noisy.finish_checkpoint(written);
        assert_eq!(published_generation(&other_dir).unwrap(), Some(2));
    }

    #[test]
    fn the_exit_barrier_revokes_optional_slots_before_counting_writers() {
        static WRITERS: Writers = Writers::new();
        let first = WRITERS.request().unwrap().try_admit().unwrap();
        let second = WRITERS.request().unwrap().try_admit().unwrap();
        let mut waiting = WRITERS.request().unwrap();
        WRITERS.stop_optional();
        assert_eq!(WRITERS.active(), 2);
        drop((first, second));
        assert_eq!(WRITERS.active(), 0);
        assert!(
            waiting.try_admit().is_none(),
            "TERM-48: no new writer after exit starts"
        );
        assert!(WRITERS.request().is_none());
    }

    #[tokio::test]
    async fn a_log_at_its_cap_checkpoints_while_soft_slots_are_busy() {
        static WRITERS: Writers = Writers::new();
        let _first = WRITERS.request().unwrap().try_admit().unwrap();
        let _second = WRITERS.request().unwrap().try_admit().unwrap();
        let (_folder, dir) = temp_dir("forced-with-busy-slots");
        let mut logged = LoggedScreen::create(dir.clone(), "a1", 40, 6).await;
        logged.feed(b"FIRST\r\n");
        assert!(logged.screen().at_clean_point());
        let journal = logged.log.as_mut().unwrap();
        journal.output_since_capture = CHECKPOINT_AFTER_BYTES;
        journal.log_bytes = MAX_LOG_BYTES;

        logged.checkpoint_with_writers(&WRITERS);
        assert!(
            logged.checkpoint_running(),
            "TERM-48: the cap forces even a clean checkpoint"
        );
        let written = logged.checkpoint_written().await;
        logged.finish_checkpoint(written);
        assert_eq!(WRITERS.active(), 2);
        assert_eq!(published_generation(&dir).unwrap(), Some(2));
        assert_eq!(load(&dir, "a1", false).unwrap().0.text(10), ["FIRST"]);
    }
}
