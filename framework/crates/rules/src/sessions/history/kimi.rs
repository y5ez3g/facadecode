//! Kimi Code's sessions under `KIMI_CODE_HOME` or `~/.kimi-code`: `session_index.jsonl` rows point
//! at each session directory's `state.json`, and `sessions/<workDirKey>/<id>/` is scanned when the
//! index file is absent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use serde::Deserialize;

use super::{Folder, SavedSession, entries, if_present, read_metadata, title, unix_time};

pub(super) fn home_root(
    folder: &Path,
    home: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    env_var(environment, "KIMI_CODE_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(|path| folder.join(path))
        .or_else(|| home.map(|home| home.join(".kimi-code")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexRow {
    session_id: String,
    session_dir: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    id: String,
    cwd: PathBuf,
    title: Option<String>,
    last_prompt: Option<String>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
    #[serde(default)]
    archived: bool,
}

pub(super) fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ErrorBody> {
    let index = root.join("session_index.jsonl");
    let candidates = match if_present(&index, std::fs::read_to_string(&index))? {
        Some(text) => indexed_candidates(&text),
        None => scanned_candidates(root)?,
    };
    let mut sessions: BTreeMap<String, SavedSession> = BTreeMap::new();
    for (dir, expected_id) in candidates {
        let Some(session) = read_session(&dir, &expected_id, scope)? else {
            continue;
        };
        match sessions.get_mut(&session.id) {
            Some(existing) if existing.modified_at < session.modified_at => {
                *existing = session;
            }
            None => {
                sessions.insert(session.id.clone(), session);
            }
            _ => {}
        }
    }
    Ok(sessions.into_values().collect())
}

fn indexed_candidates(text: &str) -> Vec<(PathBuf, String)> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<IndexRow>(line).ok())
        .filter(|row| row.session_dir.is_absolute() && !row.session_id.is_empty())
        .map(|row| (row.session_dir, row.session_id))
        .collect()
}

fn scanned_candidates(root: &Path) -> Result<Vec<(PathBuf, String)>, ErrorBody> {
    let mut candidates = Vec::new();
    let stores = root.join("sessions");
    for workdir in entries(&stores, |name| !name.starts_with('.'))? {
        if !workdir.is_dir() {
            continue;
        }
        for dir in entries(&workdir, |name| name.starts_with("session_"))? {
            if !dir.is_dir() {
                continue;
            }
            if let Some(name) = dir.file_name().and_then(|name| name.to_str()) {
                let name = name.to_string();
                candidates.push((dir, name));
            }
        }
    }
    Ok(candidates)
}

fn read_session(
    dir: &Path,
    expected_id: &str,
    scope: &Folder<'_>,
) -> Result<Option<SavedSession>, ErrorBody> {
    let Some(state): Option<State> = read_metadata(&dir.join("state.json"))? else {
        return Ok(None);
    };
    let Some(id) = super::super::parse_session_id(&state.id)
        .filter(|id| id.starts_with("session_") && id == expected_id && id == &state.id)
    else {
        return Ok(None);
    };
    if !scope.includes_id(&id) || state.archived || !scope.matches(&state.cwd) {
        return Ok(None);
    }
    let modified_at = unix_time(state.updated_at, Duration::from_millis)
        .or_else(|| unix_time(state.created_at, Duration::from_millis));
    Ok(Some(scope.session(
        id,
        title(state.title.as_deref(), state.last_prompt.as_deref()),
        modified_at,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    use crate::test_folder::TestFolder;
    use crate::{Rule, list_sessions, session_for_id};

    const S1: &str = "session_2a6078f8-5507-4aa8-beb1-ee7d7ad2fdce";
    const S2: &str = "session_15cf782b-f01d-4725-ae82-acbc533080b3";
    const S_OTHER: &str = "session_34341646-5797-4a84-9ad9-e204f5635096";
    const S_ARCHIVED: &str = "session_84f581e4-4e02-4195-a759-00f59b5422ec";

    struct Store {
        root: TestFolder,
        workspace: PathBuf,
        other: PathBuf,
        kimi_home: PathBuf,
        environment: BTreeMap<String, String>,
        rule: Rule,
    }

    fn store(test: &str) -> Store {
        let root = TestFolder::new(test);
        let workspace = root.join("workspace");
        let other = root.join("other");
        let os_home = root.join("os-home");
        let kimi_home = root.join("kimi-home");
        for dir in [&workspace, &other, &os_home, &kimi_home] {
            fs::create_dir_all(dir).unwrap();
        }
        let environment = BTreeMap::from([
            (
                "KIMI_CODE_HOME".to_string(),
                kimi_home.to_string_lossy().into_owned(),
            ),
            ("HOME".to_string(), os_home.to_string_lossy().into_owned()),
            (
                "USERPROFILE".to_string(),
                os_home.to_string_lossy().into_owned(),
            ),
        ]);
        let mut rule: Rule =
            serde_json::from_str(include_str!("../../../../../rules/devin.json")).unwrap();
        rule.cli = "kimi".into();
        Store {
            root,
            workspace,
            other,
            kimi_home,
            environment,
            rule,
        }
    }

    fn forward(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    fn write_state(kimi_home: &Path, workdir_key: &str, id: &str, state: &Value) -> PathBuf {
        let dir = kimi_home.join("sessions").join(workdir_key).join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("state.json"), state.to_string()).unwrap();
        dir
    }

    fn state(id: &str, cwd: &Path) -> Value {
        json!({
            "id": id,
            "version": 2,
            "cwd": forward(cwd),
            "archived": false,
            "title": "A title",
            "titleKind": "replaceable",
            "lastPrompt": "A prompt",
            "createdAt": 1_797_919_712_621_i64,
            "updatedAt": 1_797_919_719_364_i64,
            "clientKind": "cli",
        })
    }

    fn index_row(id: &str, dir: &Path, cwd: &Path) -> Value {
        json!({
            "sessionId": id,
            "sessionDir": forward(dir),
            "workDir": forward(cwd),
            "clientKind": "cli",
            "visibility": ["cli"],
        })
    }

    fn write_index(kimi_home: &Path, lines: &[String]) {
        fs::write(
            kimi_home.join("session_index.jsonl"),
            format!("{}\n", lines.join("\n")),
        )
        .unwrap();
    }

    fn ids(sessions: &[SavedSession]) -> Vec<&str> {
        let mut ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn kimi_history_reads_index_and_state_with_folder_filter() {
        let store = store("kimi-history-index");
        let s1_dir = write_state(
            &store.kimi_home,
            "wd_workspace_aaa",
            S1,
            &state(S1, &store.workspace),
        );
        let mut s2_state = state(S2, &store.workspace);
        s2_state["title"] = json!("");
        s2_state["lastPrompt"] = json!("Fallback prompt\nsecond line");
        s2_state.as_object_mut().unwrap().remove("updatedAt");
        let s2_dir = write_state(&store.kimi_home, "wd_workspace_aaa", S2, &s2_state);

        let other_dir = write_state(
            &store.kimi_home,
            "wd_other_bbb",
            S_OTHER,
            &state(S_OTHER, &store.other),
        );
        let mut archived_state = state(S_ARCHIVED, &store.workspace);
        archived_state["archived"] = json!(true);
        let archived_dir = write_state(
            &store.kimi_home,
            "wd_workspace_aaa",
            S_ARCHIVED,
            &archived_state,
        );

        // Mismatch between the index ID and state.json's ID.
        let mismatch_id = "session_00000000-0000-4000-8000-000000000001";
        let mismatch_dir = write_state(
            &store.kimi_home,
            "wd_workspace_aaa",
            mismatch_id,
            &state(S1, &store.workspace),
        );
        // Non-canonical uppercase ID.
        let upper_id = "session_00000000-0000-4000-8000-000000000002";
        let upper_dir = write_state(
            &store.kimi_home,
            "wd_workspace_aaa",
            upper_id,
            &state(&upper_id.to_ascii_uppercase(), &store.workspace),
        );
        // A state.json still being written (not valid JSON yet).
        let partial_id = "session_00000000-0000-4000-8000-000000000003";
        let partial_dir = write_state(
            &store.kimi_home,
            "wd_workspace_aaa",
            partial_id,
            &state(partial_id, &store.workspace),
        );
        fs::write(partial_dir.join("state.json"), "{\"id\":").unwrap();

        let lines = vec![
            index_row(S1, &s1_dir, &store.workspace).to_string(),
            "{not json".into(),
            String::new(),
            json!({"sessionId": 7}).to_string(),
            index_row(
                "session_00000000-0000-4000-8000-000000000099",
                &store.kimi_home.join("sessions/missing"),
                &store.workspace,
            )
            .to_string(),
            index_row(mismatch_id, &mismatch_dir, &store.workspace).to_string(),
            index_row(&upper_id.to_ascii_uppercase(), &upper_dir, &store.workspace).to_string(),
            index_row(partial_id, &partial_dir, &store.workspace).to_string(),
            index_row(S2, &s2_dir, &store.workspace).to_string(),
            index_row(S_OTHER, &other_dir, &store.other).to_string(),
            index_row(S_ARCHIVED, &archived_dir, &store.workspace).to_string(),
        ];
        write_index(&store.kimi_home, &lines);

        let listed = list_sessions(&store.rule, &store.workspace, &store.environment, &[]).unwrap();
        assert_eq!(ids(&listed), [S2, S1]);
        let first = listed.iter().find(|s| s.id == S1).unwrap();
        assert_eq!(first.folder, store.workspace);
        assert_eq!(first.title.as_deref(), Some("A title"));
        assert_eq!(
            first.modified_at,
            UNIX_EPOCH.checked_add(Duration::from_millis(1_797_919_719_364))
        );
        let second = listed.iter().find(|s| s.id == S2).unwrap();
        assert_eq!(second.title.as_deref(), Some("Fallback prompt"));
        assert_eq!(
            second.modified_at,
            UNIX_EPOCH.checked_add(Duration::from_millis(1_797_919_712_621)),
            "createdAt stands in when updatedAt is missing"
        );

        let other_listed =
            list_sessions(&store.rule, &store.other, &store.environment, &[]).unwrap();
        assert_eq!(ids(&other_listed), [S_OTHER]);

        let found = session_for_id(
            &store.rule,
            &store.workspace,
            &store.environment,
            &[],
            S1,
            None,
        )
        .unwrap();
        assert_eq!(found, Some(first.clone()));
        let s1_upper = S1.to_ascii_uppercase();
        for missing in [S_OTHER, S_ARCHIVED, s1_upper.as_str(), "session_bad"] {
            assert!(
                session_for_id(
                    &store.rule,
                    &store.workspace,
                    &store.environment,
                    &[],
                    missing,
                    None,
                )
                .unwrap()
                .is_none(),
                "{missing}"
            );
        }
    }

    #[test]
    fn kimi_history_scans_sessions_when_the_index_is_absent() {
        let mut store = store("kimi-history-scan");
        store.environment.remove("KIMI_CODE_HOME");
        let default_home = store.root.join("os-home/.kimi-code");
        write_state(
            &default_home,
            "wd_workspace_aaa",
            S1,
            &state(S1, &store.workspace),
        );
        let mut untitled = state(S2, &store.workspace);
        untitled["title"] = json!("  Fork: first line\nsecond line  ");
        untitled["updatedAt"] = json!(null);
        write_state(&default_home, "wd_workspace_zzz", S2, &untitled);
        write_state(
            &default_home,
            "wd_other_bbb",
            S_OTHER,
            &state(S_OTHER, &store.other),
        );
        fs::create_dir_all(default_home.join("sessions/.index-cache")).unwrap();
        fs::write(default_home.join("sessions/.index-cache/scan.json"), "{}").unwrap();

        assert!(!default_home.join("session_index.jsonl").exists());
        let listed = list_sessions(&store.rule, &store.workspace, &store.environment, &[]).unwrap();
        assert_eq!(ids(&listed), [S2, S1]);
        assert_eq!(
            listed.iter().find(|s| s.id == S2).unwrap().title.as_deref(),
            Some("Fork: first line")
        );
        assert!(
            session_for_id(&store.rule, &store.other, &store.environment, &[], S1, None,)
                .unwrap()
                .is_none()
        );

        // The store also resolves with KIMI_CODE_HOME set and an empty (but present) index file.
        store.environment.insert(
            "KIMI_CODE_HOME".into(),
            default_home.to_string_lossy().into_owned(),
        );
        write_index(&default_home, &[]);
        assert_eq!(
            list_sessions(&store.rule, &store.workspace, &store.environment, &[])
                .unwrap()
                .len(),
            0,
            "an existing index is used as the catalog"
        );
    }
}
