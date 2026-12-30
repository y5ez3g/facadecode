//! OpenCode reports its session from a plugin of the run's, and keeps its sessions in a SQLite
//! database in its data folder, or the one `OPENCODE_DB` names.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use facade_base::files::{ReadError, open_database};
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title};
use facade_kernel::interface::session::Session;
use rusqlite::{Connection, Row};

use super::Driver;

/// A canonical OpenCode session ID consists of `ses_` followed by 1 to 64 ASCII letters or digits.
pub(super) fn session_id(text: &str) -> Option<String> {
    let id = text.strip_prefix("ses_")?;
    let plain = id.bytes().all(|byte| byte.is_ascii_alphanumeric());
    (plain && (1..=64).contains(&id.len())).then(|| text.to_owned())
}

impl Session for Driver {
    fn canonical_id(&self, text: &str) -> Option<String> {
        session_id(text)
    }

    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let file = env_var(history.environment, "OPENCODE_DB")
            .filter(|name| !name.is_empty())
            .unwrap_or("opencode.db");
        if file == ":memory:" {
            return Ok(Vec::new());
        }
        let path = Path::new(file);
        let file = if path.is_absolute() {
            path.to_owned()
        } else {
            let Some(data) = data_folder(history) else {
                return Ok(Vec::new());
            };
            data.join("opencode").join(file)
        };
        list(&file, history.scope).map_err(store_error)
    }
}

/// Returns `XDG_DATA_HOME` if it is an absolute path, or `.local/share` in the home folder
/// otherwise.
fn data_folder(history: &History) -> Option<PathBuf> {
    let named = env_var(history.environment, "XDG_DATA_HOME").map(PathBuf::from);
    (named.filter(|folder| folder.is_absolute()))
        .or_else(|| Some(history.home?.join(".local/share")))
}

// OpenCode's sessions, in the SQLite database it keeps them in.

/// Lists the sessions in OpenCode's database at `path` that fall within `scope`.
fn list(path: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let Some(db) = open_database(path)? else {
        return Ok(Vec::new());
    };
    let failed = |error| ReadError::new(path, error);
    let Some(query) = sessions_query(&db).map_err(failed)? else {
        return Ok(Vec::new());
    };
    let mut statement = db.prepare(&query).map_err(failed)?;
    let mut rows = statement.query([]).map_err(failed)?;
    let mut sessions = Vec::new();
    while let Some(row) = rows.next().map_err(failed)? {
        sessions.extend(saved_session(row, scope));
    }
    Ok(sessions)
}

/// Builds a query for unarchived sessions in `db` that the person started. Returns `None` if the
/// database has no session table.
fn sessions_query(db: &Connection) -> rusqlite::Result<Option<String>> {
    let has = |table| -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?)",
            [table],
            |row| row.get(0),
        )
    };
    let table = if has("session_v2")? {
        "session_v2"
    } else if has("session")? {
        "session"
    } else {
        return Ok(None);
    };
    let mut info = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = info.query_map([], |row| row.get(1))?;
    let columns: HashSet<String> = columns.collect::<rusqlite::Result<_>>()?;
    let archive = if columns.contains("time_archived") {
        "AND time_archived IS NULL"
    } else {
        ""
    };
    Ok(Some(format!(
        "SELECT id, directory, title, time_updated FROM {table} WHERE parent_id IS NULL {archive}"
    )))
}

/// Returns the session described by query result `row` if it falls within `scope`.
fn saved_session(row: &Row<'_>, scope: &Folder<'_>) -> Option<SavedSession> {
    let text = |index: usize| row.get_ref(index).ok()?.as_str().ok();
    let id = session_id(text(0)?)?;
    if !scope.includes_id(&id) || !scope.matches(Path::new(text(1)?)) {
        return None;
    }
    let at = (row.get::<_, i64>(3).ok())
        .and_then(|millis| u64::try_from(millis).ok())
        .and_then(|millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)));
    Some(scope.session(id, title(text(2), None), at))
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::tools::RelayOwner;

    use crate::test_support::{
        ID, native_mcp_evidence, needs_a_canonical_id, own_process, relay_owner, replays,
        resumes_with, session_ids,
    };

    #[test]
    fn it_takes_only_the_session_ids_of_its_own_forms() {
        let forms = [
            "86da4482-2bae-4a45-b193-a5664c19826a",
            "sess_86da4482-2bae-4a45-b193-a5664c19826a",
            "ses_1F2e3D",
            "pickled-fighter",
        ];
        assert_eq!(session_ids("opencode", &forms), ["ses_1F2e3D"]);
        let longest = format!("ses_{}", "a".repeat(64));
        let longer = format!("{longest}a");
        let forms = [&*longest, &longer, "ses_", "SES_7aB", "ses_7-a"];
        assert_eq!(session_ids("opencode", &forms), [&longest]);
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays("opencode", &[(&[&format!("-s{ID}"), "-c"], &[])]);
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the value of its option
    /// in each spelling, and its folder stays.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "opencode",
            &[
                (&["--prompt", "Fix the bug"], &[]),
                (&["src", "--prompt=Fix the bug"], &["src"]),
            ],
        );
    }

    /// Checks that the relay must have exactly one OpenCode helper process and that the call
    /// metadata must identify the run's recorded session (SEC-25).
    #[test]
    fn native_mcp_evidence_names_the_recorded_session() {
        let own = own_process();
        let (key, id) = ("ai.opencode/sessionID", "ses_1F2e3D");
        native_mcp_evidence("opencode", std::slice::from_ref(&own), key, id);
        let call = serde_json::json!({ key: id });
        for helpers in [&[][..], &[own.clone(), own]] {
            let owner = relay_owner("opencode", helpers, Some(id), Some(&call));
            assert_eq!(owner, RelayOwner::Other, "{helpers:?}");
        }
    }

    /// Checks that a relay without a run credential cannot match the run if the recorded session ID
    /// is not a canonical OpenCode ID (SEC-25).
    #[test]
    fn native_mcp_evidence_needs_a_canonical_recorded_session() {
        for id in [ID, "ses_", "SES_1F2e3D", "ses_1F2e-3D"] {
            needs_a_canonical_id("opencode", &[own_process()], "ai.opencode/sessionID", id);
        }
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("opencode", &["--session", ID]);
    }
}
