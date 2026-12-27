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
