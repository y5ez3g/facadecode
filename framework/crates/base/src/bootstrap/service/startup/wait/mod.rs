//! Waits for changes to startup records between Shell observations.

#[cfg(windows)]
mod windows;

use std::path::Path;
use std::time::{Duration, Instant};

/// The wait between checks of the startup records. On Windows, a change to the records can end the
/// wait early.
pub struct StartupWait {
    #[cfg(windows)]
    changes: Option<windows::DirectoryChanges>,
}

impl StartupWait {
    /// Creates a wait after the first connection attempt needs another observation.
    pub fn open(framework: &Path) -> Self {
        #[cfg(not(windows))]
        let _ = framework;
        Self {
            #[cfg(windows)]
            changes: windows::DirectoryChanges::open(framework).ok(),
        }
    }

    /// Limits the wait until the next check because a service can exit without updating its startup
    /// records.
    pub fn wait(&mut self, deadline: Instant, poll: Duration) {
        #[cfg(windows)]
        if let Some(changes) = &mut self.changes {
            let next = deadline.min(Instant::now() + Duration::from_secs(1));
            if changes.wait(next).is_ok() {
                return;
            }
            self.changes = None;
        }
        std::thread::sleep(poll.min(deadline.saturating_duration_since(Instant::now())));
    }
}
