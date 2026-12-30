//! Pi keeps each session in a JSONL file, in a folder for each project or the one its settings name.

use std::path::{Path, PathBuf};

use facade_base::files::{ReadError, directory_entries, file_url, folder_key, if_present};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use serde_json::Value;

use super::Driver;

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        list(history).map_err(store_error)
    }

    fn read_reported(
        &self,
        file: &Path,
        folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        conversation(file, folder).map_err(store_error)
    }
}

fn list(history: &History) -> Result<Vec<SavedSession>, ReadError> {
    let (scope, home, env) = (history.scope, history.home, history.environment);
    let cwd = scope.selected;
    let resolve = |value: &str| resolve_dir(value, cwd, home);
    let value = |name| env_var(env, name).filter(|value| !value.is_empty());
    let agent = value("PI_CODING_AGENT_DIR")
        .and_then(resolve)
        .or_else(|| home.map(|home| home.join(".pi").join("agent")));

    let launch = history
        .profile
        .arguments()
        .found(history.args, "--session-dir")
        .pop();
    let override_dir = launch
        .as_ref()
        .and_then(|option| option.value.as_deref())
        .filter(|value| !value.is_empty())
        .or_else(|| value("PI_CODING_AGENT_SESSION_DIR"))
        .and_then(resolve);
    let folders = if let Some(dir) = override_dir {
        vec![dir]
    } else if let Some(dir) = setting(&cwd.join(".pi").join("settings.json"))?
        .as_deref()
        .and_then(resolve)
    {
        vec![dir]
    } else if let Some(agent) = agent {
        if let Some(dir) = setting(&agent.join("settings.json"))?
            .as_deref()
            .and_then(resolve)
        {
            vec![dir]
        } else {
            let project_key = |folder| folder_key(Path::new(&project_name(folder)));
            let projects: Vec<_> = scope.forms().map(project_key).collect();
            directory_entries(&agent.join("sessions"), |name| {
                projects.contains(&folder_key(Path::new(name)))
            })?
        }
    } else {
        Vec::new()
    };

    let mut sessions = Vec::new();
    for dir in folders {
        for path in directory_entries(&dir, |name| name.ends_with(".jsonl"))? {
            sessions.extend(conversation(&path, scope)?);
        }
    }
    Ok(sessions)
}

/// Returns the nonempty `sessionDir` string from the settings file at `path` if the file contains
/// valid JSON.
fn setting(path: &Path) -> Result<Option<String>, ReadError> {
    let bytes = if_present(path, std::fs::read(path))?;
    let settings: Option<Value> = bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok());
    Ok(settings.and_then(|settings| {
        settings["sessionDir"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    }))
}

fn resolve_dir(value: &str, cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if value == "~" {
        return home.map(Path::to_path_buf);
    }
    let tilde = if SYSTEM == System::Windows {
        ['/', '\\'].as_slice()
    } else {
        ['/'].as_slice()
    };
    if let Some(rest) = value
        .strip_prefix('~')
        .and_then(|rest| rest.strip_prefix(tilde))
    {
        return Some(home?.join(rest));
    }
    if value.starts_with("file://") {
        return file_url(value);
    }
    Some(cwd.join(value))
}

fn project_name(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = path.strip_prefix(['/', '\\']).unwrap_or(&path);
    format!("--{}--", path.replace(['/', '\\', ':'], "-"))
}

fn conversation(path: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    if !path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".jsonl"))
    {
        return Ok(None);
    }
    let Some(log) = jsonl::read(path, true)? else {
        return Ok(None);
    };
    let Some(header) = log.head.first().filter(|line| line["type"] == "session") else {
        return Ok(None);
    };
    let (Some(id), Some(cwd)) = (header["id"].as_str().and_then(uuid), header["cwd"].as_str())
    else {
        return Ok(None);
    };
    if !scope.includes_id(&id) || !scope.matches(Path::new(cwd)) {
        return Ok(None);
    }
    let middle;
    let name = match latest(log.tail(), "session_info", "name") {
        Some(name) => Some(name),
        None => {
            middle = log.latest_middle(path, "session_info", "name")?;
            middle
                .as_deref()
                .or_else(|| latest(&log.head, "session_info", "name"))
        }
    };
    let prompt = first_prompt(&log.head);
    Ok(Some(scope.session(
        id,
        title(name, prompt),
        log.modified_at,
    )))
}

/// Returns the last string value of `field` in records of type `kind`.
fn latest<'a>(records: &'a [Value], kind: &str, field: &str) -> Option<&'a str> {
    (records.iter().rev())
        .filter(|record| record["type"] == kind)
        .find_map(|record| record[field].as_str())
}

fn first_prompt(lines: &[Value]) -> Option<&str> {
    lines
        .iter()
        .filter(|line| line["type"] == "message" && line["message"]["role"] == "user")
        .find_map(|line| first_text(&line["message"]["content"]))
}

/// Returns the first nonblank text in the message's `content`, either the string itself or one of
/// its text parts.
fn first_text(content: &Value) -> Option<&str> {
    let filled = |text: &&str| !text.trim().is_empty();
    let parts = content.as_array().into_iter().flatten();
    let mut texts =
        (parts.filter(|part| part["type"] == "text")).filter_map(|part| part["text"].as_str());
    (content.as_str().filter(filled)).or_else(|| texts.find(filled))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::first_text;
    use crate::test_support::{ID, replays, resumes_with};

    /// The first text is the nonblank `content` string or the first nonblank text part.
    #[test]
    fn the_first_text_of_a_message_is_not_blank() {
        let part = |kind: &str, text: &str| json!({ "type": kind, "text": text });
        let parts = [
            part("image", "x"),
            part("text", " "),
            part("text", "b"),
            part("text", "c"),
        ];
        for (content, first) in [
            (json!("a prompt"), Some("a prompt")),
            (json!("  "), None),
            (json!(parts), Some("b")),
            (json!([]), None),
            (json!(null), None),
        ] {
            assert_eq!(first_text(&content), first, "{content}");
        }
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "pi",
            &[
                (&["--continue", "What did we discuss?"], &[]),
                (&["--session=x"], &["--session=x"]),
            ],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays("pi", &[(&["@notes.md", "Fix the bug"], &[])]);
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("pi", &["--session", ID]);
    }
}
