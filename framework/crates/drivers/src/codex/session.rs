//! Codex keeps its sessions in a thread index and in rollout files, some of which the index does not
//! list.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use facade_base::files::{ReadError, directory_entries, metadata, open_database};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use rusqlite::Connection;
use serde_json::Value;

use super::Driver;

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let named = env_var(history.environment, "CODEX_HOME").filter(|dir| !dir.is_empty());
        let root = match named {
            Some(dir) => Some(history.scope.selected.join(dir)),
            None => history.home.map(|home| home.join(".codex")),
        };
        let Some(root) = root else {
            return Ok(Vec::new());
        };
        list(&root, history.scope).map_err(store_error)
    }

    fn read_reported(
        &self,
        file: &Path,
        folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        conversation(file, folder).map_err(store_error)
    }
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let mut indexed = HashSet::new();
    let mut sessions = read_threads(root, scope, &mut indexed)?;
    for year in directory_entries(&root.join("sessions"), |name| digits(name, 4))? {
        for month in directory_entries(&year, |name| digits(name, 2))? {
            for day in directory_entries(&month, |name| digits(name, 2))? {
                for path in directory_entries(&day, rollout_name)? {
                    sessions.extend(read_rollout(&path, scope, &indexed)?);
                }
            }
        }
    }
    Ok(sessions)
}

fn conversation(path: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    let Some(root) = rollout_root(path) else {
        return Ok(None);
    };
    if !saved_file(path)? {
        return Ok(None);
    }
    let mut indexed = HashSet::new();
    let sessions = read_threads(root, scope, &mut indexed)?;
    if let Some(session) = sessions.into_iter().next() {
        return Ok(Some(session));
    }
    read_rollout(path, scope, &indexed)
}

/// Whether `path` is absolute and names a regular file.
fn saved_file(path: &Path) -> Result<bool, ReadError> {
    Ok(path.is_absolute() && metadata(path)?.is_some_and(|meta| meta.is_file()))
}

fn rollout_name(name: &str) -> bool {
    name.starts_with("rollout-") && name.ends_with(".jsonl")
}

/// The Codex home above an existing sessions/YYYY/MM/DD rollout path.
fn rollout_root(path: &Path) -> Option<&Path> {
    if !rollout_name(path.file_name()?.to_str()?) {
        return None;
    }
    let mut dirs = path.ancestors().skip(1);
    for width in [2, 2, 4] {
        if !digits(dirs.next()?.file_name()?.to_str()?, width) {
            return None;
        }
    }
    if dirs.next()?.file_name()?.to_str()? != "sessions" {
        return None;
    }
    dirs.next()
}

fn digits(name: &str, len: usize) -> bool {
    name.len() == len && name.bytes().all(|byte| byte.is_ascii_digit())
}

fn read_threads(
    root: &Path,
    scope: &Folder<'_>,
    indexed: &mut HashSet<String>,
) -> Result<Vec<SavedSession>, ReadError> {
    let path = root.join("state_5.sqlite");
    let Some(db) = open_database(&path)? else {
        return Ok(Vec::new());
    };
    let error = |error| ReadError::new(&path, error);
    let columns = columns(&db).map_err(error)?;
    let mut sessions = Vec::new();
    // Installations without the supported index can still have native rollouts.
    if [
        "id",
        "cwd",
        "title",
        "updated_at",
        "rollout_path",
        "archived",
        "source",
    ]
    .iter()
    .any(|name| !columns.contains(*name))
    {
        return Ok(sessions);
    }
    let at = if columns.contains("recency_at_ms") {
        "COALESCE(recency_at_ms, updated_at * 1000)"
    } else {
        "updated_at * 1000"
    };
    let name = if columns.contains("name") {
        "COALESCE(name, title)"
    } else {
        "title"
    };
    let mode = if columns.contains("history_mode") {
        "history_mode"
    } else {
        "'legacy'"
    };
    let query = format!(
        "SELECT id, cwd, {name}, {at}, rollout_path, {mode}, archived, source FROM threads"
    );
    let mut statement = db.prepare(&query).map_err(error)?;
    let mut rows = statement.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let text = |index: usize| row.get_ref(index).ok()?.as_str().ok();
        let integer = |index: usize| row.get::<_, i64>(index).ok();
        let Some(id) = text(0).and_then(uuid) else {
            continue;
        };
        // A known thread, including an archive, takes precedence over its rollout.
        indexed.insert(id.clone());
        if !scope.includes_id(&id) {
            continue;
        }
        let in_scope = text(1).is_some_and(|cwd| scope.matches(Path::new(cwd)));
        let archived = integer(6).unwrap_or_default() != 0;
        let delegated = text(7).is_some_and(|source| source.contains("subagent"));
        if !in_scope || archived || delegated {
            continue;
        }
        if text(5) != Some("paginated") {
            let Some(rollout) = text(4) else {
                continue;
            };
            if !saved_file(Path::new(rollout))? {
                continue;
            }
        }
        let at = integer(3)
            .and_then(|ms| u64::try_from(ms).ok())
            .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms)));
        sessions.push(scope.session(id, title(text(2), None), at));
    }
    Ok(sessions)
}

/// Returns the column names in the `threads` table. They vary by Codex version.
fn columns(db: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut statement = db.prepare("PRAGMA table_info(threads)")?;
    statement.query_map([], |row| row.get(1))?.collect()
}

fn read_rollout(
    path: &Path,
    scope: &Folder<'_>,
    indexed: &HashSet<String>,
) -> Result<Option<SavedSession>, ReadError> {
    if filename_uuid(path).is_some_and(|id| indexed.contains(&id)) {
        return Ok(None);
    }
    let Some(log) = jsonl::read(path, false)? else {
        return Ok(None);
    };
    let Some((meta, lines)) = log
        .head
        .split_first()
        .filter(|(meta, _)| meta["type"] == "session_meta")
    else {
        return Ok(None);
    };
    let payload = &meta["payload"];
    let (Some(id), Some(cwd)) = (
        payload["id"].as_str().and_then(uuid),
        payload["cwd"].as_str(),
    ) else {
        return Ok(None);
    };
    let source = &payload["source"];
    if !scope.includes_id(&id)
        || indexed.contains(&id)
        || !scope.matches(Path::new(cwd))
        || source
            .as_str()
            .is_some_and(|source| source.contains("subagent"))
        || source.get("subagent").is_some()
    {
        return Ok(None);
    }
    let prompt = lines
        .iter()
        .filter(|line| line["type"] == "response_item" && line["payload"]["role"] == "user")
        .find_map(|line| first_prompt(&line["payload"]["content"]));
    Ok(Some(scope.session(
        id,
        title(None, prompt),
        log.modified_at,
    )))
}

fn first_prompt(content: &Value) -> Option<&str> {
    content
        .as_array()?
        .iter()
        .find_map(|part| part["text"].as_str())
        .filter(|text| !text.trim().is_empty() && !text.trim_start().starts_with('<'))
}

/// Returns the session UUID at the end of the transcript's file stem, if present.
fn filename_uuid(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    uuid(stem.get(stem.len().checked_sub(36)?..)?)
}

#[cfg(test)]
mod tests {
    use crate::test_support::{
        ID, native_mcp_evidence, needs_a_canonical_id, replays, resumes_with,
    };

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "codex",
            &[
                (&["resume", ID], &[]),
                (&["--search", "resume", ID], &["--search"]),
                (&["--yolo", "resume", ID], &["--yolo"]),
                (&["--not-so-yolo", "fork", ID], &["--not-so-yolo"]),
                (
                    &["--search", "fork", "--last", "-m", "gpt-5"],
                    &["--search", "-m", "gpt-5"],
                ),
                (
                    &["-m", "gpt-5", "resume", "--last", "-c", "x=1"],
                    &["-m", "gpt-5", "-c", "x=1"],
                ),
                (&["resume", ID, "Go on"], &[]),
                (&["fork", "--last"], &[]),
                (&["Fix the bug", "resume"], &[]),
                (&["--", "resume", ID], &[]),
            ],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "codex",
            &[
                (&["-m", "gpt-5", "Fix the bug"], &["-m", "gpt-5"]),
                (&["--search", "Fix the bug"], &["--search"]),
                (&["--yolo", "Fix the bug"], &["--yolo"]),
                (&["--not-so-yolo", "Fix the bug"], &["--not-so-yolo"]),
                (&["--", "Fix the bug"], &[]),
            ],
        );
    }

    #[test]
    fn native_mcp_evidence_names_the_recorded_session() {
        native_mcp_evidence("codex", &[], "sessionId", ID);
    }

    /// Checks that a relay without a run credential cannot match the run if the recorded session ID
    /// is not a canonical UUID (SEC-25).
    #[test]
    fn native_mcp_evidence_needs_a_canonical_recorded_session() {
        for id in ["ses_abc", &ID.to_uppercase()] {
            needs_a_canonical_id("codex", &[], "sessionId", id);
        }
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("codex", &["resume", ID]);
    }
}
