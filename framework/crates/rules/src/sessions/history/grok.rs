//! Grok Build keeps its sessions in its home folder, `GROK_HOME` or `~/.grok`, in one of two
//! layouts. The unified build keeps each in `agent-host/sessions/<id>/`, its folder in
//! `meta.json`; the stable build keeps each in `sessions/<folder>/<id>/`, the folder
//! percent-encoded in the name. Both keep the prompts sent in a folder in
//! `sessions/<folder>/prompt_history.jsonl`. A session is saved once a prompt was sent in it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use serde::Deserialize;

use super::{
    Folder, SavedSession, entries, metadata, read_metadata, read_metadata_bytes, title, unix_time,
    uuid,
};

/// Grok Build's home folder in `environment`, for a launch in `folder`.
pub(super) fn home_root(
    folder: &Path,
    home: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    env_var(environment, "GROK_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(|path| folder.join(path))
        .or_else(|| home.map(|home| home.join(".grok")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    #[serde(default)]
    workspace_paths: Vec<PathBuf>,
    title: Option<String>,
    created_at_ms: Option<i64>,
    updated_at_ms: Option<i64>,
    #[serde(default)]
    is_archived: bool,
}

#[derive(Deserialize)]
struct Prompt {
    session_id: String,
    prompt: String,
}

pub(super) fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ErrorBody> {
    let folders = folder_stores(root, scope)?;
    let mut prompts = BTreeMap::new();
    for store in &folders {
        first_prompts(&store.join("prompt_history.jsonl"), &mut prompts)?;
    }
    let mut result = unified(root, scope, &prompts)?;
    for store in &folders {
        for session in entries(store, |name| {
            uuid(name).is_some_and(|id| scope.includes_id(&id))
        })? {
            let Some(id) = session.file_name().and_then(|name| uuid(name.to_str()?)) else {
                continue;
            };
            if result.iter().any(|saved| saved.id == id) {
                continue;
            }
            let Some(history) = metadata(&session.join("chat_history.jsonl"))?
                .filter(|history| history.is_file() && history.len() > 0)
            else {
                continue;
            };
            let prompt = prompts.get(&id).map(String::as_str);
            result.push(scope.session(id, title(None, prompt), history.modified().ok()));
        }
    }
    Ok(result)
}

/// The unified build's sessions in `scope`.
fn unified(
    root: &Path,
    scope: &Folder<'_>,
    prompts: &BTreeMap<String, String>,
) -> Result<Vec<SavedSession>, ErrorBody> {
    let mut result = Vec::new();
    let sessions = root.join("agent-host").join("sessions");
    for session in entries(&sessions, |name| {
        uuid(name).is_some_and(|id| scope.includes_id(&id))
    })? {
        let Some(id) = session.file_name().and_then(|name| uuid(name.to_str()?)) else {
            continue;
        };
        let Some(meta): Option<Meta> = read_metadata(&session.join("meta.json"))? else {
            continue;
        };
        let prompt = prompts.get(&id).map(String::as_str);
        // A session no prompt was sent in has neither a title nor an update.
        let sent = meta.updated_at_ms.is_some() || meta.title.is_some() || prompt.is_some();
        if meta.is_archived || !sent || !meta.workspace_paths.iter().any(|path| scope.matches(path))
        {
            continue;
        }
        let Some(store) =
            metadata(&session.join("session.sqlite"))?.filter(|store| store.is_file())
        else {
            continue;
        };
        let at = unix_time(meta.updated_at_ms, Duration::from_millis)
            .or_else(|| store.modified().ok())
            .or_else(|| unix_time(meta.created_at_ms, Duration::from_millis));
        result.push(scope.session(id, title(meta.title.as_deref(), prompt), at));
    }
    Ok(result)
}

/// The folders of `sessions/` that hold what Grok Build keeps for a folder of `scope`.
fn folder_stores(root: &Path, scope: &Folder<'_>) -> Result<Vec<PathBuf>, ErrorBody> {
    entries(&root.join("sessions"), |name| {
        decoded(name).is_some_and(|folder| scope.matches(Path::new(&folder)))
    })
}

/// A percent-encoded folder name's text.
fn decoded(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Adds each session's first prompt in `file` to `prompts`.
fn first_prompts(file: &Path, prompts: &mut BTreeMap<String, String>) -> Result<(), ErrorBody> {
    let Some(bytes) = read_metadata_bytes(file, 16 * 1024 * 1024)? else {
        return Ok(());
    };
    for line in bytes.split(|byte| *byte == b'\n') {
        let Ok(prompt) = serde_json::from_slice::<Prompt>(line) else {
            continue;
        };
        if let Some(id) = uuid(&prompt.session_id) {
            prompts.entry(id).or_insert(prompt.prompt);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;
    use serde_json::json;
    use std::fs;

    const UNIFIED: &str = "d800a3ad-be2d-444d-aa27-ab4a86429fdc";
    const STABLE: &str = "32381e23-b039-43f1-b825-ebbecefeddc6";
    const EMPTY: &str = "5ce425dd-e276-475e-8cbe-e306c9e575e4";
    const ELSEWHERE: &str = "8cc13997-e73b-43cb-b91c-fac9b7f33a08";

    fn encoded(folder: &Path) -> String {
        folder
            .to_string_lossy()
            .bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (byte as char).to_string()
                }
                _ => format!("%{byte:02X}"),
            })
            .collect()
    }

    fn unified_session(root: &Path, id: &str, meta: serde_json::Value) {
        let session = root.join("agent-host/sessions").join(id);
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("meta.json"), meta.to_string()).unwrap();
        fs::write(session.join("session.sqlite"), "db").unwrap();
    }

    /// Both layouts' sessions in the folder are listed, with their titles or first prompts; a
    /// session no prompt was sent in, an archived one and another folder's are not.
    #[test]
    fn both_layouts_list_the_folder_s_saved_sessions() {
        let test = TestFolder::new("rules-grok-history");
        let root = test.join("grok home");
        let cwd = test.join("my project");
        let other = test.join("other");
        fs::create_dir_all(&cwd).unwrap();
        let path = cwd.to_string_lossy().into_owned();
        unified_session(
            &root,
            UNIFIED,
            json!({ "sessionId": UNIFIED, "createdAtMs": 1, "updatedAtMs": 2_000,
                    "title": "Remember the code word", "isArchived": false,
                    "workspacePaths": [path] }),
        );
        unified_session(
            &root,
            EMPTY,
            json!({ "sessionId": EMPTY, "createdAtMs": 1, "isArchived": false,
                    "workspacePaths": [path] }),
        );
        unified_session(
            &root,
            ELSEWHERE,
            json!({ "sessionId": ELSEWHERE, "updatedAtMs": 2, "title": "x",
                    "workspacePaths": [other.to_string_lossy()] }),
        );
        let store = root.join("sessions").join(encoded(&cwd));
        fs::create_dir_all(store.join(STABLE)).unwrap();
        fs::write(store.join(STABLE).join("chat_history.jsonl"), "{}\n").unwrap();
        let history = [
            json!({ "session_id": STABLE, "prompt": "Fix the build\nplease" }),
            json!({ "session_id": STABLE, "prompt": "later" }),
        ];
        let history: Vec<String> = history.iter().map(ToString::to_string).collect();
        fs::write(store.join("prompt_history.jsonl"), history.join("\n")).unwrap();

        let mut listed = list(&root, &Folder::new(&cwd, None)).unwrap();
        listed.sort_by(|one, other| one.id.cmp(&other.id));
        let found: Vec<(&str, Option<&str>)> = listed
            .iter()
            .map(|saved| (saved.id.as_str(), saved.title.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                (STABLE, Some("Fix the build")),
                (UNIFIED, Some("Remember the code word")),
            ]
        );
        assert_eq!(
            listed[1].modified_at,
            unix_time(Some(2_000), Duration::from_millis)
        );
        let one = list(&root, &Folder::new(&cwd, Some(UNIFIED))).unwrap();
        assert_eq!(one.len(), 1);
        assert!(
            list(&root, &Folder::new(&other, Some(UNIFIED)))
                .unwrap()
                .is_empty()
        );
    }

    /// A session is listed only once Grok Build saved it: in the newer layout with its
    /// `session.sqlite` and not archived, in the older with a `chat_history.jsonl` that holds
    /// something. Each session here has a title or a prompt, so only that check leaves it out.
    #[test]
    fn unsaved_and_archived_sessions_are_not_listed() {
        let test = TestFolder::new("rules-grok-history-filters");
        let root = test.join("home");
        let cwd = test.join("project");
        fs::create_dir_all(&cwd).unwrap();
        let path = cwd.to_string_lossy().into_owned();
        let listed = || {
            let mut ids: Vec<String> = list(&root, &Folder::new(&cwd, None))
                .unwrap()
                .into_iter()
                .map(|saved| saved.id)
                .collect();
            ids.sort();
            ids
        };
        let meta = |id: &str, archived: bool| {
            json!({ "sessionId": id, "updatedAtMs": 2, "title": "t", "isArchived": archived,
                    "workspacePaths": [path] })
        };
        unified_session(&root, UNIFIED, meta(UNIFIED, false));
        assert_eq!(listed(), [UNIFIED]);
        fs::remove_file(
            root.join("agent-host/sessions")
                .join(UNIFIED)
                .join("session.sqlite"),
        )
        .unwrap();
        assert!(listed().is_empty(), "no session.sqlite");

        unified_session(&root, EMPTY, meta(EMPTY, true));
        assert!(listed().is_empty(), "archived");

        let store = root.join("sessions").join(encoded(&cwd));
        fs::create_dir_all(store.join(STABLE)).unwrap();
        let history = store.join(STABLE).join("chat_history.jsonl");
        fs::write(&history, "").unwrap();
        let prompt = json!({ "session_id": STABLE, "prompt": "hello" });
        fs::write(store.join("prompt_history.jsonl"), prompt.to_string()).unwrap();
        assert!(listed().is_empty(), "an empty chat history");
        fs::write(&history, "{}\n").unwrap();
        assert_eq!(listed(), [STABLE]);
    }

    #[test]
    fn grok_home_comes_from_its_variable_or_the_home_folder() {
        let folder = Path::new("/work");
        let home = Path::new("/home/me");
        let none = BTreeMap::new();
        assert_eq!(
            home_root(folder, Some(home), &none),
            Some(home.join(".grok"))
        );
        let set = BTreeMap::from([("GROK_HOME".to_string(), "/elsewhere".to_string())]);
        assert_eq!(
            home_root(folder, Some(home), &set),
            Some(PathBuf::from("/elsewhere"))
        );
    }
}
