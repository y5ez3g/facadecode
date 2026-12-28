//! Reads the sessions Muse Code saves in its data folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use facade_base::files::{ReadError, metadata, open_database};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::system::{env_var, home_folder_in};
use facade_base::time::iso_time;
use facade_kernel::interface::Env;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use rusqlite::{Connection, Row};

use super::Driver;

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let scope = history.scope;
        let Some(root) = data_folder(history.environment, scope.selected) else {
            return Ok(Vec::new());
        };
        list(&root, scope).map_err(store_error)
    }
}

/// Locates Muse Code's data folder for a launch in `folder`. Uses `XDG_DATA_HOME` if it is an
/// absolute path and `.local/share` in the home folder otherwise.
fn data_folder(environment: &Env, folder: &Path) -> Option<PathBuf> {
    let named = env_var(environment, "XDG_DATA_HOME").map(PathBuf::from);
    let data = match named.filter(|data| data.is_absolute()) {
        Some(data) => data,
        None => {
            let home = folder.join(home_folder_in(environment)?);
            home.join(".local/share")
        }
    };
    Some(data.join("muse"))
}

/// Whether the Muse Code process with ID `pid` has `session` open. The process started at `started`
/// in `folder` with environment `env`. The session ID must be a canonical UUID.
pub(super) fn has_session_open(
    folder: &Path,
    env: &Env,
    session: &str,
    pid: u32,
    started: SystemTime,
) -> Result<bool, ErrorBody> {
    if uuid(session).as_deref() != Some(session) {
        return Ok(false);
    }
    let Some(data) = data_folder(env, folder) else {
        return Ok(false);
    };
    let scope = Folder::new(folder, Some(session));
    live_session_matches(&data, &scope, session, pid, started).map_err(store_error)
}

// Muse Code's sessions: its session index, the session logs it records, and whether a session is
// the one a process opened.

/// The sessions Muse Code saved for `scope`.
fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let indexed = indexed(root, scope)?;
    if let Some(id) = scope.id
        && !indexed.iter().any(|session| session.title.is_some())
        && let Some(session) = recorded_session(root, scope, id)?
    {
        return Ok(vec![session]);
    }
    Ok(indexed)
}

fn recorded_session(
    root: &Path,
    scope: &Folder<'_>,
    id: &str,
) -> Result<Option<SavedSession>, ReadError> {
    for path in session_transcripts(root, id) {
        if let Some(session) = conversation(&path, scope, id)? {
            return Ok(Some(session));
        }
    }
    Ok(None)
}

/// The native runtime records who opened the session before the first prompt or hook report.
fn live_session_matches(
    root: &Path,
    scope: &Folder<'_>,
    id: &str,
    pid: u32,
    started_at: SystemTime,
) -> Result<bool, ReadError> {
    let lifetime = started_at..=SystemTime::now();
    for path in session_transcripts(root, id) {
        let Some(log) = jsonl::read(&path, false)? else {
            continue;
        };
        if log.head.iter().any(|event| {
            let route = &event["payload"]["record"];
            event["payload_type"] == "runtime.session.route_facts"
                && event["stream"]["id"] == id
                && route["pid"] == pid
                && route["cwd"]
                    .as_str()
                    .is_some_and(|cwd| scope.matches(Path::new(cwd)))
                // Muse records event time as Unix microseconds.
                && event["recorded_at"]
                    .as_u64()
                    .and_then(|micros| UNIX_EPOCH.checked_add(Duration::from_micros(micros)))
                    .is_some_and(|at| lifetime.contains(&at))
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn session_transcripts(root: &Path, id: &str) -> Vec<PathBuf> {
    if id.as_bytes().get(14) != Some(&b'7') {
        return Vec::new();
    }
    // The canonical UUIDv7 starts with the 48-bit creation timestamp in milliseconds.
    let Ok(millis) = u64::from_str_radix(&id[..13].replace('-', ""), 16) else {
        return Vec::new();
    };
    let created = Duration::from_millis(millis);
    let day = Duration::from_secs(86_400);
    // Muse uses the local date. The UTC date and its neighbors cover that folder.
    [Some(created), created.checked_sub(day), Some(created + day)]
        .into_iter()
        .flatten()
        .map(|since_epoch| {
            let date = iso_time(UNIX_EPOCH + since_epoch);
            date.split(['-', 'T'])
                .take(3)
                .fold(root.join("sessions"), |folder, part| folder.join(part))
                .join(id)
                .join("session.jsonl")
        })
        .collect()
}

fn conversation(
    path: &Path,
    scope: &Folder<'_>,
    id: &str,
) -> Result<Option<SavedSession>, ReadError> {
    let Some(log) = jsonl::read(path, false)? else {
        return Ok(None);
    };
    let workspace = log
        .head
        .iter()
        .find(|record| record["payload_type"] == "runtime.session.metadata")
        .and_then(|record| record["payload"]["record"]["workspace_root"].as_str());
    if !workspace.is_some_and(|workspace| scope.matches(Path::new(workspace))) {
        return Ok(None);
    }
    let name = log
        .head
        .iter()
        .find(|record| record["payload_type"] == "runtime.user_intent.accepted")
        .and_then(|record| record["payload"]["refill_blocks"].as_array())
        .and_then(|blocks| {
            blocks
                .iter()
                .find_map(|block| title(None, block["text"].as_str()))
        });
    Ok(name.map(|name| scope.session(id.to_owned(), Some(name), log.modified_at)))
}

/// The sessions in Muse Code's session index whose session log is still there.
fn indexed(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let path = root.join("session-index.db");
    let Some(db) = open_database(&path)? else {
        return Ok(Vec::new());
    };
    let failed = |error| ReadError::new(&path, error);
    let query = index_query(&db).map_err(failed)?;
    let mut statement = db.prepare(&query).map_err(failed)?;
    let mut rows = statement.query([]).map_err(failed)?;
    let mut sessions = Vec::new();
    while let Some(row) = rows.next().map_err(failed)? {
        sessions.extend(indexed_session(row, scope)?);
    }
    Ok(sessions)
}

/// Builds a session query for the columns available in this version of the index.
fn index_query(db: &Connection) -> rusqlite::Result<String> {
    let mut table = db.prepare("PRAGMA table_info(sessions)")?;
    let columns = table.query_map([], |row| row.get(1))?;
    let columns: HashSet<String> = columns.collect::<rusqlite::Result<_>>()?;
    let at = if columns.contains("msp_last_activity_at_us") {
        "COALESCE(msp_last_activity_at_us, updated_at_us)"
    } else {
        "updated_at_us"
    };
    let name = if columns.contains("session_name") {
        "session_name"
    } else {
        "NULL"
    };
    let root = if columns.contains("msp_kind") {
        "AND (msp_kind IS NULL OR msp_kind = 'root')"
    } else {
        ""
    };
    Ok(format!(
        "SELECT session_id, workspace_root, first_user_prompt, {name}, {at}, session_log_path
         FROM sessions WHERE status = 'valid' AND prompt_count > 0 {root}"
    ))
}

/// Returns the session described by index entry `row` if it falls within `scope` and its log still
/// exists.
fn indexed_session(row: &Row, scope: &Folder) -> Result<Option<SavedSession>, ReadError> {
    let text = |index: usize| row.get_ref(index).ok()?.as_str().ok();
    let (Some(id), Some(cwd), Some(log)) =
        (text(0).and_then(uuid), text(1), text(5).map(Path::new))
    else {
        return Ok(None);
    };
    if !scope.includes_id(&id)
        || !scope.matches(Path::new(cwd))
        || !log.is_absolute()
        || !metadata(log)?.is_some_and(|log| log.is_file())
    {
        return Ok(None);
    }
    let at = (row.get::<_, i64>(4).ok())
        .and_then(|micros| u64::try_from(micros).ok())
        .and_then(|micros| UNIX_EPOCH.checked_add(Duration::from_micros(micros)));
    Ok(Some(scope.session(id, title(text(3), text(2)), at)))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    use facade_base::test_support::TestFolder;
    use serde_json::json;

    use super::has_session_open;
    use crate::test_support::{ID, replays, resumes_with};

    #[test]
    fn muse_native_mcp_session_matches_its_opening_process_before_the_first_prompt() {
        const ID: &str = "016f64ad-a820-7000-8000-0123456789ab";
        const RECORDED_AT: u64 = 1_577_942_100_028_650;
        let home = TestFolder::new("muse-live-mcp");
        let workspace = home.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let data = home.join("data");
        let session = data.join("muse/sessions/2020/01/01").join(ID);
        std::fs::create_dir_all(&session).unwrap();
        let mut route = json!({
            "stream": { "kind": "session", "id": ID },
            "recorded_at": RECORDED_AT,
            "payload_type": "runtime.session.route_facts",
            "payload": { "record": { "pid": 1001, "cwd": workspace } },
        });
        let transcript = session.join("session.jsonl");
        std::fs::write(&transcript, format!("{route}\n")).unwrap();
        let environment = BTreeMap::from([("XDG_DATA_HOME".into(), data.to_str().unwrap().into())]);
        let matches =
            |cwd, pid, began| has_session_open(cwd, &environment, ID, pid, began).unwrap();
        let before = UNIX_EPOCH + Duration::from_micros(RECORDED_AT - 1);
        let after = UNIX_EPOCH + Duration::from_micros(RECORDED_AT + 1);
        assert!(matches(&workspace, 1001, before));
        assert!(!matches(&workspace, 1002, before));
        assert!(!matches(&home, 1001, before));
        assert!(
            !matches(&workspace, 1001, after),
            "a PID used by an older run"
        );

        route.as_object_mut().unwrap().remove("recorded_at");
        std::fs::write(&transcript, format!("{route}\n")).unwrap();
        assert!(!matches(&workspace, 1001, before));
    }

    #[test]
    fn muse_session_lookup_uses_the_first_prompt_before_the_index_has_it() {
        // Created on November 23 at 05:15 UTC, under November 22 in Muse's local folders.
        const ID: &str = "01a206d4-3420-7000-8000-0123456789ab";
        let home = TestFolder::new("muse-unindexed");
        let workspace = home.join("workspace");
        fs::create_dir(&workspace).unwrap();
        let data = home.join("data");
        let root = data.join("muse");
        let session = root.join("sessions/2026/11/22").join(ID);
        fs::create_dir_all(&session).unwrap();
        let log = session.join("session.jsonl");
        let records = [
            json!({
                "payload_type": "runtime.session.metadata",
                "payload": { "record": { "workspace_root": workspace } }
            }),
            json!({
                "payload_type": "runtime.user_intent.accepted",
                "payload": { "refill_blocks": [{ "text": "Explain a flange\nUse two paragraphs." }] }
            }),
            json!({
                "payload_type": "runtime.user_intent.accepted",
                "payload": { "refill_blocks": [{ "text": "Show an example" }] }
            }),
        ];
        fs::write(&log, records.map(|record| format!("{record}\n")).concat()).unwrap();
        let index = rusqlite::Connection::open(root.join("session-index.db")).unwrap();
        index
            .execute_batch(
                "CREATE TABLE sessions (session_id TEXT, workspace_root TEXT, first_user_prompt TEXT,
             updated_at_us INTEGER, session_log_path TEXT, status TEXT, prompt_count INTEGER);",
            )
            .unwrap();
        let environment = BTreeMap::from([("XDG_DATA_HOME".into(), data.to_str().unwrap().into())]);
        let cli = crate::catalog().get("muse").unwrap().unwrap();

        let found = cli
            .saved_session(&workspace, &environment, &[], ID, None)
            .unwrap()
            .expect("the running session is already in Muse's transcript");
        assert_eq!(found.id, ID);
        assert_eq!(found.folder, workspace);
        assert_eq!(found.title.as_deref(), Some("Explain a flange"));
        assert!(
            cli.saved_session(&home, &environment, &[], ID, None)
                .unwrap()
                .is_none()
        );
        assert!(
            cli.saved_sessions(&workspace, &environment, &[])
                .unwrap()
                .is_empty()
        );

        index
            .execute(
                "INSERT INTO sessions VALUES (?1, ?2, '', 1, ?3, 'valid', 2)",
                [ID, workspace.to_str().unwrap(), log.to_str().unwrap()],
            )
            .unwrap();
        let untitled = cli
            .saved_session(&workspace, &environment, &[], ID, None)
            .unwrap()
            .unwrap();
        assert_eq!(untitled.title.as_deref(), Some("Explain a flange"));

        index
            .execute(
                "UPDATE sessions SET first_user_prompt = 'Indexed prompt'",
                [],
            )
            .unwrap();
        let indexed = cli
            .saved_session(&workspace, &environment, &[], ID, None)
            .unwrap()
            .unwrap();
        assert_eq!(indexed.title.as_deref(), Some("Indexed prompt"));
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "muse",
            &[
                (
                    &["--no-parallel-tool-calls", "resume", ID],
                    &["--no-parallel-tool-calls"],
                ),
                (&["--a-later-flag", "resume", ID], &["--a-later-flag"]),
                (&["--provider", "x", "resume", ID], &["--provider", "x"]),
            ],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "muse",
            &[(
                &["--no-parallel-tool-calls", "Fix the bug"],
                &["--no-parallel-tool-calls"],
            )],
        );
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("muse", &["resume", ID]);
    }
}
