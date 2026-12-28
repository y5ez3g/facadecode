//! OpenCode reports its session from a plugin of the run's, and keeps its sessions in a SQLite
//! database in its data folder, or the one `OPENCODE_DB` names.

use std::path::Path;
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::history::{
    Folder, History, SavedSession, columns, integer, read_index, text, title, unix_time,
};
use facade_kernel::interface::session::{Session, SessionRule};

use super::Driver;

/// A canonical OpenCode session ID consists of `ses_` followed by 1 to 64 ASCII letters or digits.
pub(super) fn session_id(text: &str) -> Option<String> {
    let id = text.strip_prefix("ses_")?;
    let plain = id.bytes().all(|byte| byte.is_ascii_alphanumeric());
    (plain && (1..=64).contains(&id.len())).then(|| text.to_owned())
}

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let file = env_var(history.environment, "OPENCODE_DB")
            .filter(|name| !name.is_empty())
            .unwrap_or("opencode.db");
        if file == ":memory:" {
            return Ok(Vec::new());
        }
        let path = Path::new(file);
        let file = if path.is_absolute() {
            Some(path.to_owned())
        } else {
            history.data().map(|data| data.join("opencode").join(file))
        };
        history.under(file, |path, scope| {
            list(path, scope, &history.profile.session)
        })
    }
}

// OpenCode's sessions, in the SQLite database it keeps them in.

/// The sessions OpenCode saved for `scope` in its database at `path`, whose IDs have the forms
/// that `ids` gives.
fn list(
    path: &Path,
    scope: &Folder<'_>,
    ids: &SessionRule,
) -> Result<Vec<SavedSession>, ErrorBody> {
    read_index(
        path,
        |db| {
            let table = |name| -> rusqlite::Result<bool> {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?)",
                    [name],
                    |row| row.get(0),
                )
            };
            let table = if table("session_v2")? {
                "session_v2"
            } else if table("session")? {
                "session"
            } else {
                return Ok(None);
            };
            let columns = columns(db, table)?;
            let archive = if columns.contains("time_archived") {
                "AND time_archived IS NULL"
            } else {
                ""
            };
            Ok(Some(format!(
                "SELECT id, directory, title, time_updated FROM {table} WHERE parent_id IS NULL {archive}"
            )))
        },
        |row| {
            let (Some(id), Some(cwd)) = (text(row, 0), text(row, 1)) else {
                return Ok(None);
            };
            let Some(id) = ids.canonical_id(id) else {
                return Ok(None);
            };
            if !scope.includes_id(&id) || !scope.matches(Path::new(cwd)) {
                return Ok(None);
            }
            let at = unix_time(integer(row, 3), Duration::from_millis);
            Ok(Some(scope.session(id, title(text(row, 2), None), at)))
        },
    )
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
