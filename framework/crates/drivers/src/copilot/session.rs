//! Copilot keeps its sessions in its configuration folder, each with its workspace's metadata.

use std::fs::{File, Metadata};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use facade_base::files::{ReadError, directory_entries, if_present, metadata, read_small};
use facade_base::model::error::ErrorBody;
use facade_base::time::parse_iso_time;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::{LastSession, Resume, Session};
use serde::Deserialize;
use serde_json::Value;
use serde_saphyr::{DuplicateKeyPolicy, MergeKeyPolicy, budget, from_slice_with_options, options};

use super::{Driver, config_dir};

impl Session for Driver {
    /// Chooses a new session on resume if Copilot never saved the previous session.
    fn session_to_resume<'a>(&self, last: &LastSession<'a, '_>) -> Result<Resume<'a>, ErrorBody> {
        Ok(match last.id {
            _ if last.reported_unsaved => Resume::New,
            None => Resume::NoSession,
            Some(id) if (last.saved)()? => Resume::Continue(id),
            Some(_) => Resume::New,
        })
    }

    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let grammar = history.profile.arguments();
        let (folder, environment) = (history.scope.selected, history.environment);
        let Some(config) = config_dir(grammar, folder, environment, history.args) else {
            return Ok(Vec::new());
        };
        list(&config, history.scope).map_err(store_error)
    }
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let store = root.join("session-state");
    if let Some(id) = scope.id {
        return Ok(conversation(&store.join(id), scope)?.into_iter().collect());
    }
    let mut sessions = Vec::new();
    for directory in directory_entries(&store, |name| uuid(name).as_deref() == Some(name))? {
        sessions.extend(conversation(&directory, scope)?);
    }
    Ok(sessions)
}

fn conversation(directory: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    let Some(workspace) = read_workspace(directory, scope)? else {
        return Ok(None);
    };
    let Some(log) = user_message_log(directory)? else {
        return Ok(None);
    };
    let modified_at = workspace
        .updated_at
        .or(workspace.created_at)
        .or_else(|| log.modified().ok());
    Ok(Some(scope.session(
        workspace.id,
        workspace.title,
        modified_at,
    )))
}

#[derive(Deserialize)]
struct Workspace {
    id: String,
    cwd: PathBuf,
    name: Option<String>,
    updated_at: Option<String>,
    created_at: Option<String>,
}

struct WorkspaceMetadata {
    id: String,
    title: Option<String>,
    updated_at: Option<SystemTime>,
    created_at: Option<SystemTime>,
}

fn read_workspace(
    directory: &Path,
    scope: &Folder<'_>,
) -> Result<Option<WorkspaceMetadata>, ReadError> {
    const LIMIT: u64 = 64 * 1024;

    let Some(id) = directory.file_name().and_then(|name| name.to_str()) else {
        return Ok(None);
    };
    if uuid(id).as_deref() != Some(id) || !scope.includes_id(id) {
        return Ok(None);
    }
    let Some(bytes) = read_small(&directory.join("workspace.yaml"), LIMIT)? else {
        return Ok(None);
    };
    let options = options! {
        budget: budget! {
            max_depth: 16,
            max_documents: 1,
            max_events: 4096,
            max_nodes: 4096,
            max_total_scalar_bytes: LIMIT as usize,
            max_aliases: 0,
            max_anchors: 0,
            max_merge_keys: 0,
        },
        duplicate_keys: DuplicateKeyPolicy::Error,
        merge_keys: MergeKeyPolicy::Error,
        with_snippet: false,
    };
    Ok(from_slice_with_options::<Workspace>(&bytes, options)
        .ok()
        .filter(|workspace| {
            workspace.id == id && scope.matches(&workspace.cwd) && workspace.cwd.is_dir()
        })
        .map(|workspace| WorkspaceMetadata {
            id: workspace.id,
            title: title(workspace.name.as_deref(), None),
            updated_at: workspace.updated_at.as_deref().and_then(parse_iso_time),
            created_at: workspace.created_at.as_deref().and_then(parse_iso_time),
        }))
}

/// The native journal's metadata once a visible, primary user message with text is found.
fn user_message_log(directory: &Path) -> Result<Option<Metadata>, ReadError> {
    let path = directory.join("events.jsonl");
    let Some(meta) = metadata(&path)?.filter(|meta| meta.is_file()) else {
        return Ok(None);
    };
    let Some(file) = if_present(&path, File::open(&path))? else {
        return Ok(None);
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let nonempty_string = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    loop {
        line.clear();
        reader
            .read_until(b'\n', &mut line)
            .map_err(|error| ReadError::new(&path, error))?;
        if !line.ends_with(b"\n") {
            return Ok(None);
        }
        let Ok(event) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if event["type"] != "user.message"
            || !nonempty_string(&event["id"])
            || !nonempty_string(&event["timestamp"])
            || !event
                .get("parentId")
                .is_some_and(|id| id.is_null() || id.is_string())
            || !matches!(event.get("ephemeral"), None | Some(Value::Bool(false)))
        {
            continue;
        }
        let data = &event["data"];
        let visible_origin = match data.get("source") {
            None => true,
            Some(Value::String(source)) => {
                source.is_empty()
                    || source == "user"
                    || ["command-", "schedule-", "autopilot-"]
                        .iter()
                        .any(|prefix| source.starts_with(prefix))
            }
            _ => false,
        };
        if visible_origin
            && !nonempty_string(&event["agentId"])
            && !nonempty_string(&data["agentId"])
            && !nonempty_string(&data["parentToolCallId"])
            && data["content"]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
        {
            return Ok(Some(meta));
        }
    }
}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::session::Resume;

    use crate::test_support::{ID, replays, resumed_after};

    /// Copilot starts a new session if it never saved the previous one (LIFE-24, START-51).
    #[test]
    fn a_resume_starts_a_new_session_where_the_last_was_never_saved() {
        let (continued, new) = (Some(Resume::Continue(ID)), Some(Resume::New));
        assert_eq!(
            resumed_after("copilot", None, false),
            [Some(Resume::NoSession); 3]
        );
        assert_eq!(resumed_after("copilot", None, true), [new; 3]);
        assert_eq!(resumed_after("copilot", Some(ID), true), [new; 3]);
        assert_eq!(
            resumed_after("copilot", Some(ID), false),
            [continued, new, None]
        );
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays("copilot", &[(&[&format!("--resume={ID}")], &[])]);
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the value of its option
    /// in each spelling.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "copilot",
            &[
                (&["-i", "Fix the bug"], &[]),
                (&["--interactive", "Fix the bug"], &[]),
            ],
        );
    }
}
