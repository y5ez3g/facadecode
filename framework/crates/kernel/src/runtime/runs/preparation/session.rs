//! Follows the session a run's CLI reports. A report counts once whoever is told says that it is
//! saved; one that was not is made again with the next read. The follower rereads an unchanged file
//! at the next check if the CLI has not yet saved the reported session or the last read failed. Only
//! the first read failure in a series schedules a retry without CLI output.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use tokio::sync::watch;
use tokio::task::JoinHandle;

const READ_INTERVAL: Duration = Duration::from_secs(1);

/// When following starts: read at once, as a start does, or once the run writes output again, as
/// recovery does, having read the file already.
pub(crate) enum FirstRead {
    Now,
    AfterOutput,
}

/// What a run's CLI reports of its session.
pub(crate) enum SessionReport {
    /// Another session than the one saved, or none any more: to be saved.
    New(Option<String>),
    /// The saved session, for the first time in this run, as a resume does.
    Confirmed(Option<String>),
}

/// Follows one run's session until the run ends.
pub(crate) struct Follower {
    ended: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Follower {
    /// Follows the session file of agent `id`'s run. `saved` is the session its record holds.
    /// `output` marks the run's output. `report` says whether a report is saved.
    pub(crate) fn start<R, F>(
        id: String,
        file: PathBuf,
        saved: Option<String>,
        output: watch::Receiver<()>,
        first: FirstRead,
        report: R,
    ) -> Follower
    where
        R: Fn(SessionReport) -> F + Send + Sync + 'static,
        F: Future<Output = bool> + Send + 'static,
    {
        let (ended, end) = watch::channel(false);
        let task = tokio::spawn(track(id, file, saved, end, output, first, report));
        Follower { ended, task }
    }

    /// The run ended: its session is read a last time.
    pub(crate) fn run_ended(&self) {
        self.ended.send_replace(true);
    }

    /// Waits for that last read, and for its report.
    pub(crate) async fn finished(self) {
        let _ = self.task.await;
    }
}

/// Reads the session file once. Returns `None` if the file is missing or unreadable. The
/// `unreadable` flag suppresses repeated warnings until a read succeeds.
pub(super) async fn read(id: &str, file: PathBuf, unreadable: &mut bool) -> Option<Option<String>> {
    match tokio::task::spawn_blocking(move || {
        facade_kernel::session::read_session_file(crate::catalog::catalog(), &file)
    })
    .await
    .ok()?
    {
        facade_kernel::session::SessionFile::Session(session) => {
            *unreadable = false;
            Some(Some(session))
        }
        facade_kernel::session::SessionFile::NoSession => {
            *unreadable = false;
            Some(None)
        }
        facade_kernel::session::SessionFile::Missing => None,
        facade_kernel::session::SessionFile::Unreadable(why) => {
            if !*unreadable {
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "could not read the session file of {id}: {why}; keeping its last session"
                    ),
                );
                *unreadable = true;
            }
            None
        }
    }
}

fn stamp(file: &std::path::Path) -> Option<(SystemTime, u64)> {
    let metadata = std::fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// Waits until the next check is due, or the run ends. A check is due a second after the run's
/// output: at most once a second while output goes on, and once more a quiet second after the
/// last of it, as a CLI saves its session while it works. `soon` makes one due a second from now
/// without output. Without output nothing wakes the follower.
async fn until_due(
    ended: &mut watch::Receiver<bool>,
    output: &mut watch::Receiver<()>,
    soon: bool,
) {
    if !soon && !output.has_changed().unwrap_or(false) {
        let actor_ended = tokio::select! {
            changed = output.changed() => changed.is_err(),
            _ = ended.wait_for(|ended| *ended) => return,
        };
        if actor_ended {
            // The agent's actor ended: only the run's end is left to wait for.
            let _ = ended.wait_for(|ended| *ended).await;
            return;
        }
    }
    // Output after this point makes the check after this one due too.
    output.borrow_and_update();
    tokio::select! {
        _ = tokio::time::sleep(READ_INTERVAL) => {},
        _ = ended.wait_for(|ended| *ended) => {},
    }
}

async fn track<R, F>(
    id: String,
    file: PathBuf,
    mut saved: Option<String>,
    mut ended: watch::Receiver<bool>,
    mut output: watch::Receiver<()>,
    first: FirstRead,
    report: R,
) where
    R: Fn(SessionReport) -> F,
    F: Future<Output = bool>,
{
    let mut previous = None;
    let mut reported = None;
    let mut unreadable = false;
    let mut confirmed = false;
    // A start reads at once and once more a second later; a recovery read the file already.
    let mut soon = matches!(first, FirstRead::Now);
    if !soon {
        until_due(&mut ended, &mut output, false).await;
    }
    loop {
        let last = *ended.borrow();
        let current = stamp(&file);
        // A file that names a session reads as no session until the CLI saves that session; only a
        // read sees it saved, as the file itself does not change then.
        let unsaved = reported == Some(None) && current.is_some_and(|(_, size)| size > 0);
        if last || unsaved || previous.as_ref() != Some(&current) {
            let first_failure = !unreadable;
            reported = read(&id, file.clone(), &mut unreadable).await;
            // START-16. A temporary lock can clear without changing the file's modification time or
            // size. Retry once without output so a persistently unreadable file does not keep
            // waking an idle run.
            previous = (!unreadable).then_some(current);
            soon |= unreadable && first_failure;
        }
        if let Some(session) = &reported
            && session != &saved
        {
            if last {
                facade_base::service::gate_for_test("before-last-session-commit");
            }
            if report(SessionReport::New(session.clone())).await {
                saved = session.clone();
                confirmed = true;
            } else {
                soon = true;
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!("could not save the session of {id}; trying again on the next read"),
                );
            }
        }
        if !confirmed && saved.is_some() && reported.as_ref() == Some(&saved) {
            confirmed = true;
            report(SessionReport::Confirmed(saved.clone())).await;
        }
        if last {
            return;
        }
        until_due(&mut ended, &mut output, std::mem::take(&mut soon)).await;
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tokio::sync::mpsc;
    use tokio::time::timeout;

    use super::*;

    const SESSION: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    /// Blocks reads of `file` until the caller invokes the returned closure. The file's
    /// modification time and size stay the same.
    #[cfg(unix)]
    fn hold(file: &Path) -> impl FnOnce() + use<> {
        use std::os::unix::fs::PermissionsExt;
        let file = file.to_owned();
        let set = move |mode| {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        set(0o000);
        move || set(0o600)
    }

    #[cfg(windows)]
    fn hold(file: &Path) -> impl FnOnce() + use<> {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = std::fs::OpenOptions::new();
        let held = options.read(true).share_mode(0).open(file).unwrap();
        move || drop(held)
    }

    /// START-16. After a failed read, the follower retries one second later even without CLI output.
    /// If that retry fails, the next output triggers another check. The file stays unchanged
    /// throughout.
    #[tokio::test(start_paused = true)]
    async fn start_16_a_session_file_that_could_not_be_read_is_read_again() {
        for (failures, comes_by_itself) in [(1, true), (2, false)] {
            let folder = facade_base::test_support::TestFolder::new("session-held");
            let file = folder.join("session");
            std::fs::write(&file, format!("{SESSION}\n")).unwrap();
            let let_go = hold(&file);
            let (reports, mut reported) = mpsc::unbounded_channel();
            let report = move |report: SessionReport| {
                if let SessionReport::New(session) = report {
                    reports.send(session).unwrap();
                }
                std::future::ready(true)
            };
            let (output, changes) = watch::channel(());
            let first = FirstRead::AfterOutput;
            let follower = Follower::start("a1".into(), file, None, changes, first, report);
            output.send_replace(());
            // Restore access halfway between the last failed read and the next possible retry.
            tokio::time::sleep(READ_INTERVAL * failures + READ_INTERVAL / 2).await;
            let_go();
            let mut session = timeout(READ_INTERVAL * 60, reported.recv()).await;
            assert_eq!(
                session.is_ok(),
                comes_by_itself,
                "after {failures} failed reads"
            );
            if session.is_err() {
                output.send_replace(());
                session = timeout(READ_INTERVAL * 2, reported.recv()).await;
            }
            let session = session.expect("a report after the next output").flatten();
            assert_eq!(session.as_deref(), Some(SESSION));
            follower.run_ended();
            follower.finished().await;
        }
    }
}
