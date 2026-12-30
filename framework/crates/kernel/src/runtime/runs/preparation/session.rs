//! Decides which session a resume continues, and follows the session a run's CLI reports.
//!
//! A report counts once whoever is told says that it is saved; one that was not is made again with
//! the next read. The follower rereads an unchanged file at the next check if the CLI has not yet
//! saved the reported session or the last read failed. Only the first read failure in a series
//! schedules a retry without CLI output.

use std::fs::File;
use std::io::{self, Seek};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use facade_base::model::error::ErrorBody;
use facade_base::program_resume::ProgramResume;
use facade_kernel::interface::Cli;
use facade_kernel::interface::session::{self as cli_session, SessionFile};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::runtime::catalog::catalog;
use crate::runtime::runs::RunRequest;

const READ_INTERVAL: Duration = Duration::from_secs(1);

/// Which session the resume `request` continues, of the one that the agent's record holds. None
/// where the CLI begins a new one: it takes the ID that Facade Framework picks for a new session,
/// and it never saved the one it has, so there is nothing to continue (LIFE-24). `report` is that
/// run's session file. Blocking.
pub(super) fn to_resume<'a>(
    request: &RunRequest<'a>,
    report: Option<&Path>,
) -> Result<Option<&'a str>, ErrorBody> {
    let program = &request.program;
    let Some(cli) = program.cli() else {
        return Ok(request.session);
    };
    // A nonempty, valid report reads as no session only until the CLI saves its session.
    let reported_unsaved = report.is_some_and(|file| {
        std::fs::metadata(file).is_ok_and(|metadata| metadata.len() > 0)
            && cli_session::read_session_file(catalog(), file) == SessionFile::NoSession
    });
    let named = request
        .session
        .and_then(|session| report.and_then(|file| cli_session::reported_path(cli, file, session)));
    let saved = || match request.session {
        Some(session) => program.saved_session(session, report),
        None => Ok(None),
    };
    cli.session_to_resume(request.session, reported_unsaved, named.as_deref(), &saved)
}

/// When following starts: read at once, as a start does, or once the run writes output again, as
/// recovery does, having read the file already.
pub(in crate::runtime) enum FirstRead {
    Now,
    AfterOutput,
}

/// Records the session that a run's CLI names in its output (OSC 7577).
pub(in crate::runtime) struct ResumeReports {
    cli: &'static Cli,
    folder: PathBuf,
    reader: Reader,
}

/// Hooks still work in all three cases. Only a failed read needs another look on later output.
enum Reader {
    // Keep the same file open until the terminal drains. A later failure to open its path
    // must not undo a verified sender or time at the next takeover.
    Ready(ProgramResume, File),
    Unreadable,
    Disabled,
}

impl Reader {
    fn load(folder: &Path, warn: bool) -> Self {
        let read = cli_session::lock_resume_token(folder).and_then(|file| {
            let reader = serde_json::from_reader(&file).map_err(io::Error::from)?;
            file.unlock()?;
            Ok(Self::Ready(reader, file))
        });
        match read {
            Ok(ready) => ready,
            // Earlier versions did not give their runs a token.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::Disabled,
            Err(error) => {
                if warn {
                    // A decoder error may quote private input. Log only the kind of failure.
                    let file = folder.join(cli_session::RESUME_TOKEN);
                    facade_base::log::write(
                        "daemon",
                        "warn",
                        &format!("could not read {}: {}", file.display(), error.kind()),
                    );
                }
                Self::Unreadable
            }
        }
    }
}

impl ResumeReports {
    pub(super) fn new(cli: &'static Cli, folder: PathBuf) -> Self {
        let reader = Reader::load(&folder, true);
        Self {
            cli,
            folder,
            reader,
        }
    }

    /// START-16. Commit the sender before acting on a command, even when the CLI withdraws
    /// its command or the driver cannot extract a session ID. Blocking.
    pub(in crate::runtime) fn take(&mut self, report: &str) {
        if matches!(self.reader, Reader::Unreadable) {
            self.reader = Reader::load(&self.folder, false);
        }
        let Reader::Ready(reader, file) = &mut self.reader else {
            return;
        };
        if let Err(error) = Self::record(self.cli, &self.folder, reader, file, report) {
            // Dropping the handle also releases the lock. Do not reload a failed write.
            self.reader = Reader::Disabled;
            let path = self.folder.join(cli_session::RESUME_TOKEN);
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("could not update {}: {}", path.display(), error.kind()),
            );
        }
    }

    fn record(
        cli: &Cli,
        folder: &Path,
        reader: &mut ProgramResume,
        file: &mut File,
        report: &str,
    ) -> io::Result<()> {
        // Invalidate the old sender before verification. A failure up to this point
        // cannot bind a sender. After it, even an interrupted write cannot restore
        // the previous sender and timestamp at takeover.
        file.lock()?;
        file.rewind()?;
        file.set_len(0)?;
        let command = reader.command(report);
        serde_json::to_writer(&*file, reader).map_err(io::Error::from)?;
        facade_base::files::sync_to_disk(file)?;
        if let Some(id) = command.and_then(|command| cli.resumed_session(&command))
            && let Err(error) = cli_session::write_resumed_session(folder, &id)
        {
            let path = super::folder::session_file(folder);
            facade_base::log::write(
                "daemon",
                "warn",
                &format!("could not write {}: {error}", path.display()),
            );
        }
        file.unlock()
    }
}

/// What a run's CLI reports of its session.
pub(in crate::runtime) enum SessionReport {
    /// Another session than the one saved, or none any more: to be saved.
    New(Option<String>),
    /// The saved session, for the first time in this run, as a resume does.
    Confirmed,
}

/// Follows one run's session until the run ends.
pub(in crate::runtime) struct Follower {
    ended: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Follower {
    /// Follows the session file of agent `id`'s run. `saved` is the session its record holds.
    /// `output` marks the run's output. `report` says whether a report is saved.
    pub(in crate::runtime) fn start<R, F>(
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
    pub(in crate::runtime) fn run_ended(&self) {
        self.ended.send_replace(true);
    }

    /// Waits for that last read, and for its report.
    pub(in crate::runtime) async fn finished(self) {
        let _ = self.task.await;
    }
}

/// Reads the session file once. Returns `None` if the file is missing or unreadable. The
/// `unreadable` flag suppresses repeated warnings until a read succeeds.
pub(super) async fn read(id: &str, file: PathBuf, unreadable: &mut bool) -> Option<Option<String>> {
    match tokio::task::spawn_blocking(move || cli_session::read_session_file(catalog(), &file))
        .await
        .ok()?
    {
        SessionFile::Session(session) => {
            *unreadable = false;
            Some(Some(session))
        }
        SessionFile::NoSession => {
            *unreadable = false;
            Some(None)
        }
        SessionFile::Missing => None,
        SessionFile::Unreadable(why) => {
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
                facade_base::test_points::gate_for_test("before-last-session-commit");
            }
            if report(SessionReport::New(session.clone())).await {
                saved = session.clone();
                confirmed = true;
            } else {
                soon = true;
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!("could not save the session for {id}"),
                );
            }
        }
        if !confirmed && saved.is_some() && reported.as_ref() == Some(&saved) {
            confirmed = true;
            report(SessionReport::Confirmed).await;
        }
        if last {
            return;
        }
        until_due(&mut ended, &mut output, std::mem::take(&mut soon)).await;
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;
    use tokio::time::timeout;

    use super::super::tests::report_catalog;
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

    /// START-16. A duplicate terminal report cannot remove a hook's transcript path, whether
    /// the existing record is unreadable or the hook and the terminal report arrive together.
    #[test]
    fn start_16_a_duplicate_report_keeps_the_hook_s_transcript() {
        use facade_kernel::interface::hooks::save_session;
        use facade_kernel::interface::session::{Reported, SessionChange};

        let folder = facade_base::test_support::TestFolder::new("session-writers");
        std::fs::write(folder.join(cli_session::SESSION_LOCK), "").unwrap();
        let plain = report_catalog();
        let cli = plain.get("plain").unwrap().unwrap();
        let token = "session-writers";
        let state = serde_json::to_vec(&ProgramResume::new(token.into())).unwrap();
        std::fs::write(folder.join(cli_session::RESUME_TOKEN), state).unwrap();
        let mut reports = ResumeReports::new(cli, folder.to_path_buf());
        let file = folder.join(cli_session::SESSION_FILE);
        let path = folder.join("transcript");
        let change = SessionChange::Set(Reported {
            id: SESSION.into(),
            saved_in: Some(path.clone()),
        });
        let hook = || save_session(cli, &folder, &change).unwrap();
        let report =
            facade_base::test_support::resume_report(token, &["plain", "--resume", SESSION]);
        hook();
        let expected = format!("{SESSION}\n{}\n", path.display());
        let release = hold(&file);
        reports.take(&report);
        release();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);

        let token_file = folder.join(cli_session::RESUME_TOKEN);
        let moved = folder.join("held");
        std::fs::rename(&token_file, &moved).unwrap();
        std::fs::write(&file, "").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(hook);
            reports.take(&report);
        });
        std::fs::rename(moved, token_file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
        assert_eq!(
            cli_session::read_session_file(plain, &file),
            SessionFile::NoSession
        );
    }

    /// START-16. A temporary failure during takeover must not disable later terminal reports.
    #[test]
    fn start_16_an_unreadable_token_can_be_loaded_on_a_later_report() {
        let folder = facade_base::test_support::TestFolder::new("session-token-held");
        std::fs::write(folder.join(cli_session::SESSION_LOCK), "").unwrap();
        let cli = report_catalog().get("plain").unwrap().unwrap();
        let token = "session-token-held";
        let state = folder.join(cli_session::RESUME_TOKEN);
        std::fs::write(
            &state,
            serde_json::to_vec(&ProgramResume::new(token.into())).unwrap(),
        )
        .unwrap();
        let file = folder.join(cli_session::SESSION_FILE);
        std::fs::write(&file, "").unwrap();
        let release = hold(&state);
        let mut reports = ResumeReports::new(cli, folder.to_path_buf());
        let report =
            facade_base::test_support::resume_report(token, &["plain", "--resume", SESSION]);
        reports.take(&report);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        release();
        reports.take(&report);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("{SESSION}\n")
        );
    }

    /// START-16. A run still records the sender through the open handle if the path
    /// becomes unavailable. The next daemon must honor both the sender and the time.
    #[test]
    fn start_16_a_failed_reopen_cannot_roll_back_the_sender_at_takeover() {
        use facade_base::test_support::resume_report_at;
        use std::time::UNIX_EPOCH;

        let folder = facade_base::test_support::TestFolder::new("session-sender-held");
        std::fs::write(folder.join(cli_session::SESSION_LOCK), "").unwrap();
        let cli = report_catalog().get("plain").unwrap().unwrap();
        let token = "session-sender-held";
        let state = folder.join(cli_session::RESUME_TOKEN);
        std::fs::write(
            &state,
            serde_json::to_vec(&ProgramResume::new(token.into())).unwrap(),
        )
        .unwrap();
        let file = folder.join(cli_session::SESSION_FILE);
        std::fs::write(&file, "").unwrap();
        let mut reports = ResumeReports::new(cli, folder.to_path_buf());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        #[cfg(unix)]
        let release = hold(&state);
        // Windows will not grant exclusive access while the reader holds the file open.
        #[cfg(windows)]
        let release = {
            let held = folder.join("held");
            std::fs::rename(&state, &held).unwrap();
            || std::fs::rename(held, &state).unwrap()
        };
        reports.take(&resume_report_at(token, 7, now, &[]));
        drop(reports);
        release();
        let mut replacement = ResumeReports::new(cli, folder.to_path_buf());
        let command = ["plain", "--resume", SESSION];
        replacement.take(&resume_report_at(token, 8, now, &command));
        replacement.take(&resume_report_at(token, 7, now - 1, &command));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        replacement.take(&resume_report_at(token, 7, now, &command));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("{SESSION}\n")
        );
    }

    /// START-16. If the file cannot be truncated, the reader must not bind a new sender
    /// or advance the timestamp. A takeover then continues from the last committed state.
    #[test]
    fn start_16_a_failed_truncate_cannot_advance_the_sender_before_takeover() {
        use facade_base::test_support::resume_report_at;
        use std::time::UNIX_EPOCH;

        let folder = facade_base::test_support::TestFolder::new("session-read-only");
        let cli = report_catalog().get("plain").unwrap().unwrap();
        let state = folder.join(cli_session::RESUME_TOKEN);
        let token = "session-read-only";
        let file = folder.join(cli_session::SESSION_FILE);
        std::fs::write(folder.join(cli_session::SESSION_LOCK), "").unwrap();
        std::fs::write(&file, "").unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut reader = ProgramResume::new(token.into());
        for prior in [None, Some((7, now - 1))] {
            if let Some((pid, time)) = prior {
                let _ = reader.command(&resume_report_at(token, pid, time, &[]));
            }
            std::fs::write(&state, serde_json::to_vec(&reader).unwrap()).unwrap();
            let report = resume_report_at(token, 7, now, &[]);
            let mut read_only = File::open(&state).unwrap();
            assert!(
                ResumeReports::record(cli, &folder, &mut reader, &mut read_only, &report).is_err()
            );
            drop(read_only);
            assert_eq!(reader.sender(), prior);
            let Reader::Ready(restored, _) = Reader::load(&folder, true) else {
                panic!("the last committed state must still be readable");
            };
            assert_eq!(restored.sender(), prior);
        }

        let mut replacement = ResumeReports::new(cli, folder.to_path_buf());
        let command = ["plain", "--resume", SESSION];
        replacement.take(&resume_report_at(token, 8, now, &command));
        replacement.take(&resume_report_at(token, 7, now - 2, &command));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        replacement.take(&resume_report_at(token, 7, now, &command));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("{SESSION}\n")
        );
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
