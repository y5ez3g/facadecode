//! Defines [`SavedSession`] and provides shared functions to match saved sessions by folder and ID,
//! choose their titles and report errors when reading session history.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use facade_base::files::{ReadError, folder_key, real_path};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::terminal::display_line;

use crate::interface::{Env, Profile};

/// A resumable session that its CLI has saved in the selected folder's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedSession {
    /// The CLI's ID for the session.
    pub id: String,
    /// The folder whose history contains the session.
    pub folder: PathBuf,
    /// The session name, or a preview if the session has no name. `None` if neither is available.
    pub title: Option<String>,
    /// The time the session last changed, if known.
    pub modified_at: Option<SystemTime>,
}

/// The folder whose sessions are wanted, and the one session, where only one is.
pub struct Folder<'a> {
    /// The folder the person selected.
    pub selected: &'a Path,
    /// The folder without links, where that is another path.
    pub resolved: Option<PathBuf>,
    /// The requested session ID, if any.
    pub id: Option<&'a str>,
}

impl<'a> Folder<'a> {
    /// Records the selected path and its resolved form when they differ.
    pub fn new(selected: &'a Path, id: Option<&'a str>) -> Self {
        let resolved = real_path(selected)
            .ok()
            .filter(|real| real.as_os_str() != selected.as_os_str());
        Self {
            selected,
            resolved,
            id,
        }
    }

    /// Accepts every ID unless the caller requested one session.
    pub fn includes_id(&self, id: &str) -> bool {
        self.id.is_none_or(|selected| selected == id)
    }

    /// Whether `recorded`, a path in the CLI's history, is this folder.
    pub fn matches(&self, recorded: &Path) -> bool {
        if !recorded.is_absolute() {
            return false;
        }
        let matches = |path: &Path| {
            let key = folder_key(path);
            self.forms()
                .any(|form| path == form || key == folder_key(form))
        };
        matches(recorded) || real_path(recorded).is_ok_and(|real| matches(&real))
    }

    /// The paths that name this folder.
    pub fn forms(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.selected).chain(self.resolved.as_deref())
    }

    /// Builds a saved session using the selected folder path.
    pub fn session(
        &self,
        id: String,
        title: Option<String>,
        modified_at: Option<SystemTime>,
    ) -> SavedSession {
        SavedSession {
            id,
            folder: self.selected.to_path_buf(),
            title,
            modified_at,
        }
    }
}

/// Which sessions a driver reads from its CLI's history, and the launch they would open in.
pub struct History<'a> {
    /// The shared settings for this CLI.
    pub profile: &'a Profile,
    /// The folder and optional session ID to search for.
    pub scope: &'a Folder<'a>,
    /// The launch environment used to locate the CLI's history.
    pub environment: &'a Env,
    /// Launch arguments that affect the history lookup.
    pub args: &'a [String],
    /// The person's home folder in that environment.
    pub home: Option<&'a Path>,
}

/// Reports a history read failure with the affected path.
pub fn store_error(ReadError { path, error }: ReadError) -> ErrorBody {
    ErrorBody::new(
        Reason::Unavailable,
        format!(
            "Could not read session history at {}: {error}",
            path.display()
        ),
    )
}

/// Uses the first line of the saved name if it can be displayed, otherwise the first line of the
/// prompt.
pub fn title(native: Option<&str>, prompt: Option<&str>) -> Option<String> {
    let display = |text: &str| {
        let line = display_line(text.trim().lines().next().unwrap_or_default(), 120);
        (!line.is_empty()).then_some(line)
    };
    native
        .and_then(display)
        .or_else(|| prompt.and_then(display))
}

/// Returns a valid UUID in lowercase.
pub fn uuid(id: &str) -> Option<String> {
    is_uuid(id).then(|| id.to_ascii_lowercase())
}

/// 32 hex digits in groups of 8, 4, 4, 4 and 12, joined by hyphens.
pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}
