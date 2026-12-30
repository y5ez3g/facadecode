//! Devin keeps its sessions in files and a SQLite database of its own.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use facade_base::files::{ReadError, directory_entries, if_present, metadata, open_database};
use facade_base::jsonc;
use facade_base::model::error::ErrorBody;
use facade_base::system::{SYSTEM, System, env_var, home_folder_in};
use facade_base::time::parse_iso_time;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use rusqlite::Connection;
use serde_json::Value;

use super::Driver;

impl Session for Driver {
    fn canonical_id(&self, text: &str) -> Option<String> {
        session_id(text)
    }

    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        list(
            history.scope,
            history.environment,
            self.config_dir(history.environment),
        )
        .map_err(store_error)
    }
}

/// Returns a Devin session ID in canonical form, either a lowercase UUID or two words of lowercase
/// ASCII letters joined by a hyphen. The pair can contain at most 64 characters, including the
/// hyphen.
fn session_id(text: &str) -> Option<String> {
    let word = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase());
    let pair = (text.split_once('-')).is_some_and(|(first, second)| word(first) && word(second));
    uuid(text).or_else(|| (pair && text.len() <= 64).then(|| text.to_owned()))
}

fn list(
    scope: &Folder<'_>,
    environment: &BTreeMap<String, String>,
    config_dir: Option<PathBuf>,
) -> Result<Vec<SavedSession>, ReadError> {
    let var = |key| env_var(environment, key).filter(|value| !value.is_empty());
    let home = home_folder_in(environment);
    let home = home.as_deref();
    let data = match SYSTEM {
        System::Unix => var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".local/share"))),
        System::Windows => var("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| home.map(|home| home.join("AppData/Local"))),
    };
    let root = var("DEVIN_SESSIONS_DIR")
        .map(PathBuf::from)
        .or_else(|| data.map(|data| data.join("devin")));
    // Devin 3000 keeps its database in `cli/`; earlier versions kept it in the root.
    let db = var("CHISEL_SESSION_DB")
        .map(|path| scope.selected.join(path))
        .or_else(|| {
            let root = scope.selected.join(root.as_ref()?);
            let current = root.join("cli").join("sessions.db");
            Some(if current.is_file() {
                current
            } else {
                root.join("sessions.db")
            })
        });
    let configured = config_dir
        .and_then(|path| {
            std::fs::read_to_string(scope.selected.join(path).join("config.json")).ok()
        })
        .and_then(|text| jsonc::parse(&text).ok());
    let backend =
        var("DEVIN_SESSION_STORE").or_else(|| configured.as_ref()?.get("session_store")?.as_str());
    let mut sessions = BTreeMap::new();
    if backend != Some("files")
        && let Some(db) = db
    {
        for session in database(&db, scope)? {
            sessions.insert(session.id.clone(), session);
        }
    }
    if var("DEVIN_SESSION_STORE") != Some("sqlite")
        && let Some(root) = root
    {
        let root = scope.selected.join(root).join("sessions");
        for folder in directory_entries(&root, |name| {
            uuid(name).is_some_and(|id| id == name && scope.includes_id(&id))
        })? {
            let Some(id) = folder.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let meta = folder.join("meta.json");
            if let Some(session) = file_session(&meta, id, scope)? {
                sessions.insert(session.id.clone(), session);
            }
        }
    }
    Ok(sessions.into_values().collect())
}

fn activity(value: i64) -> Option<SystemTime> {
    let value = u64::try_from(value).ok()?;
    // Different store generations serialize timestamps in seconds or milliseconds.
    let since = if value >= 100_000_000_000 {
        Duration::from_millis(value)
    } else {
        Duration::from_secs(value)
    };
    UNIX_EPOCH.checked_add(since)
}

fn file_session(
    meta: &Path,
    id: &str,
    scope: &Folder<'_>,
) -> Result<Option<SavedSession>, ReadError> {
    let Some(record) = json_file(meta)? else {
        return Ok(None);
    };
    if record["id"] != id
        || record["hidden"] == true
        || !record["working_directory"]
            .as_str()
            .is_some_and(|cwd| scope.matches(Path::new(cwd)))
    {
        return Ok(None);
    }
    let modified = record["last_activity_at"]
        .as_i64()
        .and_then(activity)
        .or_else(|| record["last_activity_at"].as_str().and_then(parse_iso_time))
        .or(metadata(meta)?.and_then(|meta| meta.modified().ok()));
    Ok(Some(scope.session(
        id.to_owned(),
        title(record["title"].as_str(), None),
        modified,
    )))
}

/// Reads JSON from `path`. Returns `None` if the file is missing or contains invalid JSON.
fn json_file(path: &Path) -> Result<Option<Value>, ReadError> {
    let bytes = if_present(path, std::fs::read(path))?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

fn database(path: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let Some(db) = open_database(path)? else {
        return Ok(Vec::new());
    };
    let error = |why| ReadError::new(path, why);
    let columns = columns(&db).map_err(error)?;
    if !["id", "working_directory", "last_activity_at"]
        .iter()
        .all(|name| columns.contains(*name))
    {
        return Ok(Vec::new());
    }
    let name = if columns.contains("title") {
        "title"
    } else {
        "NULL"
    };
    let visible = if columns.contains("hidden") {
        "hidden = 0"
    } else {
        "1"
    };
    let sql = format!(
        "SELECT id, working_directory, {name}, last_activity_at FROM sessions WHERE {visible} AND (?1 IS NULL OR id = ?1)"
    );
    let mut query = db.prepare(&sql).map_err(error)?;
    let rows = query
        .query_map([scope.id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .map_err(error)?;
    let mut found = Vec::new();
    for row in rows {
        let (id, cwd, name, modified) = row.map_err(error)?;
        if session_id(&id).as_deref() == Some(&id) && scope.matches(Path::new(&cwd)) {
            found.push(scope.session(id, title(name.as_deref(), None), activity(modified)));
        }
    }
    Ok(found)
}

/// Returns the column names in the `sessions` table. They vary by Devin version.
fn columns(db: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut statement = db.prepare("PRAGMA table_info(sessions)")?;
    statement.query_map([], |row| row.get(1))?.collect()
}

#[cfg(test)]
mod tests {
    use crate::test_support::{replays, resumed, session_ids};

    #[test]
    fn it_takes_only_the_session_ids_of_its_own_forms() {
        let forms = [
            "86da4482-2bae-4a45-b193-a5664c19826a",
            "sess_86da4482-2bae-4a45-b193-a5664c19826a",
            "ses_1F2e3D",
            "pickled-fighter",
        ];
        assert_eq!(
            session_ids("devin", &forms),
            ["86da4482-2bae-4a45-b193-a5664c19826a", "pickled-fighter"]
        );
        let longest = format!("quiet-{}", "a".repeat(58));
        let longer = format!("{longest}a");
        let forms = [
            &*longest,
            &longer,
            "Quiet-harbor",
            "quiet-",
            "a-quiet-harbor",
        ];
        assert_eq!(session_ids("devin", &forms), [&longest]);
    }

    /// START-16: the command that the CLI reports in the terminal names its session.
    #[test]
    fn the_command_it_reports_names_its_session() {
        let session = resumed("devin", &["devin", "-r", "pickled-fighter"]);
        assert_eq!(session.as_deref(), Some("pickled-fighter"));
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays("devin", &[(&["-r", "--model", "m"], &["--model", "m"])]);
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, those after the end of
    /// the options, as the words before it are paths.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays("devin", &[(&["src", "--", "Fix the bug"], &["src"])]);
    }
}
