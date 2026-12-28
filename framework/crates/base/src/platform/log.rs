//! Facade Framework's service log lines and their retention.

use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, SystemTime};

const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Writes one log line to standard error: the time, `program` and its process ID, `level` and
/// `message`. The keeper points standard error at a log file. A line that cannot be written, as on
/// a full disk or a closed pipe, is dropped; the program goes on.
pub fn write(program: &str, level: &str, message: &str) {
    let line = line(program, level, message);
    let _ = std::io::stderr().lock().write_all(line.as_bytes());
}

/// Appends one log line to the file `path`, for a program whose standard error is not Facade
/// Framework's. Several programs can write to it. A file over 64 KiB starts again. A line that cannot be
/// written, as where the file's folder is not there, is dropped.
pub fn append(path: &Path, program: &str, level: &str, message: &str) {
    const MOST: u64 = 64 * 1024;
    let full = std::fs::metadata(path).is_ok_and(|file| file.len() > MOST);
    if full {
        let _ = std::fs::remove_file(path);
    }
    let file = (super::files::private_options().append(true).create(true)).open(path);
    if let Ok(mut file) = file {
        let _ = file.write_all(line(program, level, message).as_bytes());
    }
}

fn line(program: &str, level: &str, message: &str) -> String {
    format!(
        "{} {program}[{}] {level}: {message}\n",
        crate::time::iso_now(),
        std::process::id()
    )
}

/// Keep the last 30 days of a service log. The calling process must be its only writer and have
/// standard error directed there. If the file is replaced, use the new file for standard error.
pub fn prune(path: &Path, now: SystemTime) -> io::Result<()> {
    let _stderr = io::stderr().lock();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let since = crate::time::iso_time(now.checked_sub(KEPT_FOR).unwrap_or(SystemTime::UNIX_EPOCH));
    let kept = kept_lines(&text, &since);
    if kept.len() == text.lines().count() {
        return Ok(());
    }

    let pruned = path.with_extension("log.pruned");
    let mut contents = kept.join("\n");
    if !contents.is_empty() {
        contents.push('\n');
    }
    super::files::create_private_file(&pruned)?.write_all(contents.as_bytes())?;
    std::fs::rename(pruned, path)?;
    redirect_stderr(path)
}

/// Points this process's standard error at `file`, appended to and made, private, where it is
/// missing: where a service whose log file was replaced writes from then on. Blocks while it
/// opens the file.
#[cfg(unix)]
fn redirect_stderr(file: &Path) -> io::Result<()> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;

    let log = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(file)?;
    nix::unistd::dup2_stderr(&log)?;
    Ok(())
}

/// Points this process's standard error at `file`, appended to and made where it is missing.
#[cfg(windows)]
fn redirect_stderr(file: &Path) -> io::Result<()> {
    use std::fs::OpenOptions;
    use std::os::windows::io::{AsRawHandle, IntoRawHandle, OwnedHandle};
    use std::sync::Mutex;

    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };

    static REBOUND_STDERR: Mutex<Option<OwnedHandle>> = Mutex::new(None);

    let log = OpenOptions::new().append(true).create(true).open(file)?;
    let _stderr = io::stderr().lock();
    let mut installed = REBOUND_STDERR.lock().unwrap();
    // SAFETY: these queries only read the process's standard handle slots.
    let (stderr, stdout) = unsafe {
        (
            GetStdHandle(STD_ERROR_HANDLE),
            GetStdHandle(STD_OUTPUT_HANDLE),
        )
    };
    // SAFETY: log remains open through the call and is retained on success.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, log.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if let Some(previous) = installed.replace(log.into())
        && (previous.as_raw_handle() != stderr || previous.as_raw_handle() == stdout)
    {
        // The previous handle can still be in use. Close only our displaced stderr-only handle.
        let _ = previous.into_raw_handle();
    }
    Ok(())
}

/// A line without a timestamp belongs to the preceding entry.
fn kept_lines<'a>(text: &'a str, since: &str) -> Vec<&'a str> {
    let mut keep = false;
    text.lines()
        .filter(|line| {
            if let Some(time) = time_of(line) {
                keep = time >= since;
            }
            keep
        })
        .collect()
}

/// The UTC timestamp at the beginning of a line written by `write`.
fn time_of(line: &str) -> Option<&str> {
    let time = line.get(..24)?;
    let shape = time.bytes().enumerate().all(|(at, byte)| match at {
        4 | 7 => byte == b'-',
        10 => byte == b'T',
        13 | 16 => byte == b':',
        19 => byte == b'.',
        23 => byte == b'Z',
        _ => byte.is_ascii_digit(),
    });
    shape.then_some(time)
}

#[cfg(test)]
mod tests {
    /// LIFE-45: a shared log starts again once it is over 64 KiB, and no folder is made for it.
    #[test]
    fn life_45_a_shared_log_grows_to_its_limit_and_starts_again() {
        let folder = crate::test_support::TestFolder::new("shared-log");
        let path = folder.join("hook.log");
        super::append(&path, "hook", "warn", "one");
        super::append(&path, "hook", "warn", "two");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.ends_with(" warn: two\n") && text.lines().count() == 2,
            "{text}"
        );
        std::fs::write(&path, vec![b'x'; 64 * 1024 + 1]).unwrap();
        super::append(&path, "hook", "warn", "three");
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        super::append(&folder.join("none/hook.log"), "hook", "warn", "four");
        assert!(!folder.join("none").exists());
    }

    #[test]
    fn old_lines_go_with_the_lines_that_follow_them() {
        let text = "2026-10-01T00:00:00.000Z daemon[1] info: old\nno time, old\n\
                    2026-11-15T00:00:00.000Z daemon[1] info: new\nno time, new\n";
        assert_eq!(
            super::kept_lines(text, "2026-10-16T00:00:00.000Z"),
            vec![
                "2026-11-15T00:00:00.000Z daemon[1] info: new",
                "no time, new"
            ]
        );
    }

    /// A line written to a pipe nobody reads is dropped, and `write` returns. Runs in a process of
    /// its own, whose standard error is a pipe whose reading end is closed before it starts.
    #[test]
    fn a_line_that_cannot_be_written_is_dropped() {
        const OWN_PROCESS: &str = "FACADE_TEST_OWN_PROCESS";
        if std::env::var_os(OWN_PROCESS).is_none() {
            let (unread, broken) = std::io::pipe().unwrap();
            drop(unread);
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "platform::log::tests::a_line_that_cannot_be_written_is_dropped",
                    "--exact",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(OWN_PROCESS, "1")
                .stderr(broken)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && stdout.contains(" 1 passed"),
                "{stdout}"
            );
            return;
        }
        super::write("test", "warn", "nobody reads this line");
    }
}
