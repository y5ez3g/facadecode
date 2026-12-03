//! START-44, START-46: time for a CLI or its Facade relay to become ready.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use super::{MAX_START_TIME, START_TIMEOUT};

const STEP: Duration = Duration::from_secs(5);
const RELAY_GRACE: Duration = Duration::from_secs(120);
const CPU_PROGRESS: Duration = Duration::from_millis(100);
const OUTPUT_PROGRESS: usize = 64;

/// Only enough recent PTY output to establish progress in one window.
#[derive(Default)]
pub(super) struct StartupOutput {
    reads: VecDeque<(Instant, usize)>,
    bytes: usize,
}

impl StartupOutput {
    pub(super) fn wrote(&mut self, at: Instant, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let bytes = bytes.min(OUTPUT_PROGRESS);
        self.reads.push_back((at, bytes));
        self.bytes += bytes;
        while let Some(&(_, first)) = self.reads.front() {
            if self.bytes - first < OUTPUT_PROGRESS {
                break;
            }
            self.reads.pop_front();
            self.bytes -= first;
        }
    }

    fn latest_progress(&self, first: Instant, last: Instant) -> Option<Instant> {
        let mut bytes = 0;
        let reads = self.reads.iter().rev().filter(|(at, _)| *at <= last);
        let mut latest = None;
        for &(at, count) in reads.take_while(|(at, _)| *at > first) {
            latest.get_or_insert(at);
            bytes += count;
            if bytes >= OUTPUT_PROGRESS {
                return latest;
            }
        }
        None
    }
}

pub(super) struct StartupWindow {
    since: Instant,
    deadline: Instant,
    // The outer option records that sampling was attempted even if the OS returned no counter.
    cpu_at_window_start: Option<Option<Duration>>,
    last_progress: Option<Instant>,
    expired: Option<Instant>,
}

impl StartupWindow {
    pub(super) fn new(since: Instant) -> Self {
        Self {
            since,
            deadline: since + START_TIMEOUT,
            cpu_at_window_start: None,
            last_progress: None,
            expired: None,
        }
    }

    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(super) fn pending(&self) -> bool {
        self.expired.is_none()
    }

    pub(super) fn native_timeout_words(&self) -> Option<String> {
        if self.deadline == self.since + MAX_START_TIME {
            return Some(format!(
                "its CLI did not finish starting within {} seconds of its start",
                MAX_START_TIME.as_secs()
            ));
        }
        self.last_progress.map(|at| {
            let elapsed = (at - self.since).as_secs();
            format!("its CLI stopped showing what it is doing {elapsed} seconds after its start")
        })
    }

    pub(super) fn tools_timeout_words(&self) -> String {
        let elapsed = (self.expired.unwrap_or(self.deadline) - self.since).as_secs();
        format!("its Facade tools did not connect within {elapsed} seconds of its start")
    }

    /// A first, verified relay is a startup milestone even if the CLI's screen stays still.
    pub(super) fn relay_connected(&mut self, at: Instant) {
        if self.pending() && self.since <= at && at <= self.deadline {
            let until = (at + RELAY_GRACE).min(self.since + MAX_START_TIME);
            if until > self.deadline {
                self.deadline = until;
                self.cpu_at_window_start = None;
                self.last_progress = Some(at);
            }
        }
    }

    /// Samples when the last five seconds begin and end. Missing samples supply no CPU evidence.
    pub(super) fn advance(
        &mut self,
        now: Instant,
        output: &StartupOutput,
        can_sample_cpu: bool,
        cpu: &mut impl FnMut() -> Option<Duration>,
    ) -> Option<Instant> {
        if !self.pending() {
            return None;
        }
        let cap = self.since + MAX_START_TIME;
        if self.deadline == cap {
            if now >= cap {
                self.expired = Some(now);
                return None;
            }
            return Some(cap);
        }
        let first = self.deadline - STEP;
        if now < self.deadline {
            if can_sample_cpu && now < first {
                return Some(first);
            }
            if can_sample_cpu && self.cpu_at_window_start.is_none() {
                self.cpu_at_window_start = Some(cpu());
            }
            return Some(self.deadline);
        }

        if now >= self.deadline + STEP {
            self.expired = Some(now);
            return None;
        }
        let cpu_now = can_sample_cpu.then(cpu);
        let used_cpu = self
            .cpu_at_window_start
            .flatten()
            .zip(cpu_now.flatten())
            .is_some_and(|(before, after)| after.saturating_sub(before) >= CPU_PROGRESS);
        let progress = if used_cpu {
            Some(self.deadline)
        } else {
            output.latest_progress(first, self.deadline)
        };
        let Some(at) = progress else {
            self.expired = Some(now);
            return None;
        };
        self.last_progress = Some(at);
        self.deadline = (self.deadline + STEP).min(cap);
        self.cpu_at_window_start = cpu_now;
        Some(self.deadline)
    }
}
