//! Checks whether the account has reached its `inotify` instance limit when a CLI misses its
//! startup deadline on Linux.

use tokio::task::JoinHandle;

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
    use std::time::{Duration, Instant};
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
