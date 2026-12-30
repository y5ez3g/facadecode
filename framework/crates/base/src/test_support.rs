//! Shared helpers for checking Facade home isolation and creating temporary test folders. Check the
//! environment before a test creates files or starts services.

use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::protocol::base64;

#[derive(Debug)]
enum Home {
    Missing,
    Isolated,
    Unsafe,
}

fn inherited_home() -> &'static Home {
    static HOME: OnceLock<Home> = OnceLock::new();
    HOME.get_or_init(|| {
        let Some(home) = std::env::var_os("FACADE_HOME") else {
            return Home::Missing;
        };
        if inside_temp(Path::new(&home), &std::env::temp_dir()).unwrap_or(false) {
            Home::Isolated
        } else {
            Home::Unsafe
        }
    })
}

fn inside_temp(home: &Path, temp: &Path) -> io::Result<bool> {
    if !home.is_absolute()
        || home
            .components()
            .any(|component| component == Component::ParentDir)
    {
        return Ok(false);
    }
    let temp = crate::platform::files::real_path(temp)?;
    if temp.parent().is_none() {
        return Ok(false);
    }
    // The isolated home often does not exist until the test starts. Resolve its closest
    // existing ancestor, including any symlink, before accepting the remaining components.
    for ancestor in home.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let home = crate::platform::files::real_path(ancestor)?
                    .join(home.strip_prefix(ancestor).expect("ancestor of the home"));
                return Ok(home != temp && home.starts_with(&temp));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

/// The scenario helper gives each child its own home. Refuse an inherited live home before
/// preparing that child, even where the child would not receive the inherited variable.
pub fn reject_live_home() {
    assert!(
        !matches!(inherited_home(), Home::Unsafe),
        "Refusing to run a Facade test because FACADE_HOME is outside the test's temporary directory. Use scripts/test-all.sh or scripts/test-all.ps1 to create an isolated test home."
    );
}

/// Unit tests use the runner's fallback home when they need one.
pub fn require_isolated_home() {
    reject_live_home();
    assert!(
        matches!(inherited_home(), Home::Isolated),
        "Refusing to run a Facade test without an explicit temporary FACADE_HOME. Use scripts/test-all.sh or scripts/test-all.ps1 to create one."
    );
}

/// An empty folder in the system's temporary directory. Tests that use the same name get separate
/// folders. Dropping `TestFolder` removes the folder and its contents.
pub struct TestFolder(PathBuf);

impl TestFolder {
    /// Creates a temporary test folder with `name` as part of the folder name. Panics if
    /// `FACADE_HOME` does not point to a folder under the system's temporary directory or if the
    /// test folder cannot be created.
    pub fn new(name: &str) -> TestFolder {
        require_isolated_home();
        static NEXT_FOLDER: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir();
        let pid = std::process::id();
        loop {
            let id = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
            let path = temp.join(format!("facade-{name}-{pid}-{id}"));
            match std::fs::create_dir(&path) {
                Ok(()) => return TestFolder(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("could not create a temporary test folder: {error}"),
            }
        }
    }
}

impl std::ops::Deref for TestFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TestFolder {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<OsStr> for TestFolder {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// Test access to internal functions and constants in the base crate.

/// The file names of `facade` and `facade-mcp`, in that order, including the `.exe` suffix on
/// Windows.
pub const PROGRAMS: [&str; 2] = crate::bootstrap::install::PROGRAMS;

/// Append this suffix to the program's file name to find the file that specifies which build to
/// simulate.
pub const TEST_BUILD_SUFFIX: &str = crate::platform::build::TEST_BUILD_SUFFIX;

/// Installs `program`, a `facade` of build `build`, with the `facade-mcp` beside it, and returns
/// the installed `facade`.
pub fn install_program(program: &Path, build: &str) -> anyhow::Result<PathBuf> {
    crate::bootstrap::install::install(program, build)
}

/// Keeps `program` (the installed `facade` for `build`) open along with the `facade-mcp` beside it,
/// if available.
pub fn hold_programs(
    program: &Path,
    build: &str,
) -> io::Result<crate::bootstrap::install::HeldPrograms> {
    crate::bootstrap::install::HeldPrograms::open(program, build)
}

/// On Unix, checks that `path` grants no permissions to the group or others. On Windows, returns
/// `true` if the metadata for `path` can be read.
pub fn is_private(path: &Path) -> io::Result<bool> {
    crate::platform::files::is_private(path)
}

/// Returns the parent PID recorded for `pid`, or `None` if no such process exists.
pub fn parent_process(pid: u32) -> io::Result<Option<u32>> {
    crate::platform::process::parent(pid)
}

/// Returns the PID of the process macOS holds responsible for `pid`, if known.
#[cfg(target_os = "macos")]
pub fn responsible_for(pid: u32) -> Option<u32> {
    crate::bootstrap::service::responsible_for(pid)
}

/// What this program, given `token`, writes after `OSC 7577 ;` to report `command`, or with no
/// command to take the last one back.
pub fn resume_report(token: &str, command: &[&str]) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    resume_report_at(token, std::process::id(), now.as_secs(), command)
}

/// Signs a terminal report with the sender and time a live run supplies across takeover.
pub fn resume_report_at(token: &str, pid: u32, time: u64, command: &[&str]) -> String {
    let words: Vec<_> = (command.iter())
        .map(|word| base64::encode(word.as_bytes()))
        .collect();
    let action = match words.as_slice() {
        [] => "clear=1".to_owned(),
        words => format!("argv={}", words.join(",")),
    };
    let body = format!("pid={pid}:time={time}:{action}");
    let mac = Sha256::digest(format!("{body}:{token}"));
    format!("{body}:mac={mac:x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixture_accepts_a_private_home_and_rejects_a_real_home_or_a_link_outside() {
        let root = crate::test_support::TestFolder::new("isolated-home");
        let (temp, outside) = (root.join("temporary"), root.join("outside"));
        std::fs::create_dir(&temp).unwrap();
        std::fs::create_dir(&outside).unwrap();
        assert!(inside_temp(&temp.join("home/.facade"), &temp).unwrap());
        assert!(!inside_temp(&outside.join(".facade"), &temp).unwrap());
        assert!(!inside_temp(&temp.join("../outside/.facade"), &temp).unwrap());
        assert!(!inside_temp(&temp, &temp).unwrap());
        #[cfg(unix)]
        {
            let alias = temp.join("alias");
            std::os::unix::fs::symlink(&outside, &alias).unwrap();
            assert!(!inside_temp(&alias.join(".facade"), &temp).unwrap());
        }
    }

    #[test]
    fn test_folders_with_the_same_label_are_independent() {
        let first = TestFolder::new("same-label");
        let second = TestFolder::new("same-label");
        assert_ne!(&*first, &*second);
        drop(second);
        assert!(first.is_dir());
    }
}
