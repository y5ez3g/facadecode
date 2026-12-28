//! Limits how long a CLI or its relay may take to become ready (START-44, START-46). Checks whether
//! the account has reached its `inotify` instance limit when a CLI misses its startup deadline on
//! Linux.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;

/// How long a run may start without evidence of startup progress (START-44, START-46).
pub(super) const START_TIMEOUT: Duration = Duration::from_secs(30);
/// Grace period measured from the first verified relay connection, subject to `MAX_START_TIME`
/// (START-44, START-46).
const RELAY_GRACE: Duration = Duration::from_secs(120);
/// Startup limit with evidence of progress. A relay that connects at the initial deadline still
/// gets the full grace period (START-44, START-46).
pub const MAX_START_TIME: Duration = START_TIMEOUT.saturating_add(RELAY_GRACE);

const STEP: Duration = Duration::from_secs(5);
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
                "its CLI did not finish starting within {} seconds",
                MAX_START_TIME.as_secs()
            ));
        }
        self.last_progress.map(|at| {
            let elapsed = (at - self.since).as_secs();
            format!("its CLI last showed startup progress {elapsed} seconds after it started")
        })
    }

    pub(super) fn tools_timeout_words(&self) -> String {
        let elapsed = (self.expired.unwrap_or(self.deadline) - self.since).as_secs();
        format!("its Facade Framework tools did not connect within {elapsed} seconds of startup")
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

/// One diagnosis for a run whose native startup missed its deadline (START-44, START-46).
#[derive(Default)]
pub(super) enum StartupDiagnostic {
    #[default]
    Unchecked,
    Checking(JoinHandle<Option<String>>),
    Checked(Option<String>),
}

impl StartupDiagnostic {
    pub(super) fn start(&mut self) {
        if cfg!(target_os = "linux") && matches!(self, Self::Unchecked) {
            *self = Self::Checking(tokio::spawn(inotify_hint()));
        }
    }

    pub(super) fn checking(&self) -> bool {
        matches!(self, Self::Checking(_))
    }

    pub(super) async fn finish(&mut self) {
        if let Self::Checking(task) = self {
            *self = Self::Checked(task.await.ok().flatten());
        }
    }

    pub(super) fn hint(&self) -> Option<&str> {
        if let Self::Checked(hint) = self {
            hint.as_deref()
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
async fn inotify_hint() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
async fn inotify_hint() -> Option<String> {
    use facade_base::system;
    use std::time::Instant;
    use tokio::sync::Mutex;
    use tokio::task::spawn_blocking;

    struct Sample {
        limit: u32,
        visible: Option<usize>,
        taken_at: Instant,
    }

    // One scan for this daemon's account when timeouts arrive together. Each failing run still
    // confirms saturation with the kernel before it can use the count.
    static SAMPLE: Mutex<Option<Sample>> = Mutex::const_new(None);
    let limit = spawn_blocking(system::exhausted_inotify_limit)
        .await
        .ok()??;
    let mut sample = SAMPLE.lock().await;
    if let Some(previous) = sample.as_ref()
        && previous.limit == limit
        && previous.taken_at.elapsed() < Duration::from_secs(1)
    {
        return Some(inotify_words(limit, previous.visible));
    }
    let visible = spawn_blocking(system::visible_inotify_descriptors)
        .await
        .ok()
        .flatten();
    *sample = Some(Sample {
        limit,
        visible,
        taken_at: Instant::now(),
    });
    Some(inotify_words(limit, visible))
}

#[cfg(target_os = "linux")]
fn inotify_words(limit: u32, visible: Option<usize>) -> String {
    let usage = visible.map_or_else(
        || "Could not read the account's visible inotify file descriptors from /proc".to_owned(),
        |count| format!("/proc shows {count} inotify file descriptors for this account"),
    );
    let higher = (limit.saturating_mul(2)).clamp(1024, i32::MAX as u32);
    format!(
        "Linux has reached this account's inotify instance limit (fs.inotify.max_user_instances = {limit}). \
         {usage}. This can prevent the CLI from starting. To raise it now, run \
         `sudo sysctl -w fs.inotify.max_user_instances={higher}`. To keep the setting after reboot, \
         run `sudoedit /etc/sysctl.d/90-facade-inotify.conf` and set `fs.inotify.max_user_instances = {higher}`"
    )
}
