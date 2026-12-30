//! Kimi Code reports its session in the terminal (OSC 7577) once the conversation has a message. It
//! keeps each session's state in a folder named by the session's ID, inside its project's folder.

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use facade_base::files::{ReadError, directory_entries, read_small};
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use serde_json::Value;

use super::Driver;

impl Session for Driver {
    fn canonical_id(&self, text: &str) -> Option<String> {
        session_id(text)
    }

    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let root = env_var(history.environment, "KIMI_CODE_HOME")
            .filter(|path| !path.is_empty())
            .map(|path| history.scope.selected.join(path))
            .or_else(|| history.home.map(|home| home.join(".kimi-code")));
        let Some(root) = root else {
            return Ok(Vec::new());
        };
        list(&root.join("sessions"), history.scope).map_err(store_error)
    }
}

fn session_id(text: &str) -> Option<String> {
    let id = uuid(text.strip_prefix("session_")?)?;
    Some(format!("session_{id}"))
}

fn list(store: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let mut sessions = Vec::new();
    // Beside the projects, Kimi Code keeps caches whose names start with a dot.
    for project in directory_entries(store, |name| !name.starts_with('.'))? {
        for folder in directory_entries(&project, |name| scope.includes_id(name))? {
            sessions.extend(saved_session(&folder, scope)?);
        }
    }
    // A session can stand in two projects. Its last change counts.
    sessions.sort_by(|a, b| (&a.id, b.modified_at).cmp(&(&b.id, a.modified_at)));
    sessions.dedup_by(|a, b| a.id == b.id);
    Ok(sessions)
}

/// The session kept in `folder`, if the person did not archive it and it belongs to `scope`.
fn saved_session(folder: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    let name = folder.file_name().and_then(|name| name.to_str());
    let Some(id) = name.filter(|name| session_id(name).as_deref() == Some(name)) else {
        return Ok(None);
    };
    let Some(state) = read_small(&folder.join("state.json"), 1024 * 1024)? else {
        return Ok(None);
    };
    let state: Value = serde_json::from_slice(&state).unwrap_or_default();
    let text = |key: &str| state[key].as_str();
    let here = text("cwd").is_some_and(|cwd| scope.matches(Path::new(cwd)));
    if !here || state["archived"] == true {
        return Ok(None);
    }
    let modified_at = (state["updatedAt"].as_u64())
        .and_then(|millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)));
    let title = title(text("title"), text("lastPrompt"));
    Ok(Some(scope.session(id.to_owned(), title, modified_at)))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::{ID, built_in, resumed, scratch};
    use serde_json::json;

    /// START-16: the command that the CLI reports in the terminal names its session.
    #[test]
    fn the_command_it_reports_names_its_session() {
        let id = format!("session_{ID}");
        assert_eq!(resumed("kimi", &["kimi", "-r", &id]), Some(id));
    }

    #[test]
    fn only_the_uuid_of_an_id_is_case_insensitive() {
        let cli = built_in("kimi");
        let id = format!("session_{ID}");
        let upper = format!("session_{}", ID.to_uppercase());
        assert_eq!(cli.canonical_session_id(&upper), Some(id.clone()));
        for bad in [ID, &id.to_uppercase(), "session_bad", "../session_"] {
            assert_eq!(cli.canonical_session_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_history_holds_each_session_of_the_folder_once() {
        let scratch = scratch("kimi-history");
        let store = scratch.join(".kimi-code/sessions");
        let other = "session_15cf782b-f01d-4725-ae82-acbc533080b3";
        let id = format!("session_{ID}");
        let save = |project: &str, id: &str, state: Value| {
            let folder = store.join(project).join(id);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("state.json"), state.to_string()).unwrap();
        };
        let here = &*scratch;
        save(
            "wd_a",
            &id,
            json!({ "cwd": here, "title": "Old", "updatedAt": 1 }),
        );
        save(
            "wd_b",
            &id,
            json!({ "cwd": here, "title": "New\nline", "updatedAt": 7 }),
        );
        save("wd_c", &id, json!({ "cwd": here, "title": "Older" }));
        save(
            "wd_a",
            other,
            json!({ "cwd": here, "title": " ", "lastPrompt": "Asked" }),
        );
        // Another folder's session, an archived one, half a file, a cache and a name that is no ID.
        let third = "session_00000000-0000-4000-8000-000000000003";
        save("wd_a", third, json!({ "cwd": here.join("other") }));
        save("wd_b", third, json!({ "cwd": here, "archived": true }));
        save("wd_c", third, Value::Null);
        save("wd_a", "session_bad", json!({ "cwd": here }));
        fs::write(store.join(".DS_Store"), "").unwrap();

        let cli = built_in("kimi");
        let home = store.parent().unwrap().display().to_string();
        let found = |env| {
            let found = cli.saved_sessions(here, &env, &[]).unwrap();
            let time = |at| UNIX_EPOCH + Duration::from_millis(at);
            let mut expected = [
                (other, Some("Asked"), None),
                (&*id, Some("New"), Some(time(7))),
            ];
            expected.sort();
            let mut found: Vec<_> = (found.iter())
                .map(|session| (&*session.id, session.title.as_deref(), session.modified_at))
                .collect();
            found.sort();
            assert_eq!(found, expected);
        };
        found([("KIMI_CODE_HOME".into(), home)].into());
        found([("KIMI_CODE_HOME".into(), ".kimi-code".into())].into());
        let person = scratch.display().to_string();
        found(
            ["HOME", "USERPROFILE"]
                .map(|name| (name.into(), person.clone()))
                .into(),
        );
    }
}
