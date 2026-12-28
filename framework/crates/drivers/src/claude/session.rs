//! Claude Code reports its session from a hook in the settings the run gives it, and keeps each
//! session in a JSONL file of its project.

use std::path::Path;

use facade_base::files::{ReadError, directory_entries, folder_key, if_present};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_base::time::parse_iso_time;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use serde_json::Value;

use super::{Driver, Record};

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let named = env_var(history.environment, "CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty());
        let config = match named {
            Some(dir) => Some(history.scope.selected.join(dir)),
            None => history.home.map(|home| home.join(".claude")),
        };
        let Some(config) = config else {
            return Ok(Vec::new());
        };
        list(&config, history.scope, &self.custom_title).map_err(store_error)
    }

    fn read_reported(
        &self,
        file: &Path,
        folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        conversation(file, folder, &self.custom_title).map_err(store_error)
    }
}

// Claude Code's JSONL transcripts, in a folder for each project.

/// The saved sessions under `config`, each with the title the person gave it in a `custom_title`
/// record.
fn list(
    config: &Path,
    scope: &Folder<'_>,
    custom_title: &Record,
) -> Result<Vec<SavedSession>, ReadError> {
    let project_key = |folder| folder_key(Path::new(&project_name(folder)));
    let projects: Vec<_> = scope.forms().map(project_key).collect();
    let mut sessions = Vec::new();
    for project in directory_entries(&config.join("projects"), |name| {
        projects.contains(&folder_key(Path::new(name)))
    })? {
        for path in directory_entries(&project, |name| name.ends_with(".jsonl"))? {
            sessions.extend(conversation(&path, scope, custom_title)?);
        }
    }
    Ok(sessions)
}

fn project_name(path: &Path) -> String {
    path.to_string_lossy()
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() => char::from(byte),
            _ => '-',
        })
        .collect()
}

/// The session saved in `path`, with the title the person gave it in a `custom_title` record.
fn conversation(
    path: &Path,
    scope: &Folder<'_>,
    custom_title: &Record,
) -> Result<Option<SavedSession>, ReadError> {
    let Some(stem) = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".jsonl"))
    else {
        return Ok(None);
    };
    let (Some(project), Some(id)) = (path.parent(), uuid(stem)) else {
        return Ok(None);
    };
    if !scope.includes_id(&id) {
        return Ok(None);
    }
    let Some(log) = jsonl::read(path, true)? else {
        return Ok(None);
    };
    let head = &log.head;
    let tail = log.tail();
    let cwd = latest(tail, "relocated", "relocatedCwd")
        .or_else(|| head.iter().find_map(|line| line["cwd"].as_str()));
    let owns_id = head.iter().chain(tail).any(|line| {
        line["sessionId"]
            .as_str()
            .is_some_and(|recorded| recorded.eq_ignore_ascii_case(&id))
    });
    if !cwd.is_some_and(|cwd| scope.matches(Path::new(cwd)))
        || !owns_id
        || head.iter().any(is_child)
    {
        return Ok(None);
    }

    // A continuation can supersede the old session once it has saved conversation records.
    if let Some(next) = continuation(tail).filter(|next| !next.eq_ignore_ascii_case(&id)) {
        let successor = project.join(format!("{next}.jsonl"));
        if jsonl::read(&successor, true)?.is_some_and(|log| {
            log.head
                .iter()
                .chain(log.tail())
                .any(|line| line.get("parentUuid").is_some())
        }) {
            return Ok(None);
        }
    }

    let (kind, field) = (custom_title.kind.as_str(), custom_title.field.as_str());
    let mut custom = latest(tail, kind, field);
    let sidecar;
    if custom.is_none() {
        sidecar = json_file(&project.join(stem).join(format!("{kind}.json")))?;
        custom = sidecar
            .as_ref()
            .and_then(|value| value[field].as_str())
            .filter(|text| !text.trim().is_empty());
    }
    let middle;
    if custom.is_none() {
        middle = log.latest_middle(path, kind, field)?;
        custom = middle.as_deref().or_else(|| latest(head, kind, field));
    }
    let ai = latest(tail, "ai-title", "aiTitle").or_else(|| latest(head, "ai-title", "aiTitle"));
    let summary = latest(tail, "summary", "summary").or_else(|| latest(head, "summary", "summary"));
    let native = [custom, ai, summary]
        .into_iter()
        .flatten()
        .find(|text| !text.trim().is_empty());
    let prompt = latest(tail, "last-prompt", "lastPrompt")
        .filter(|text| !text.is_empty())
        .or_else(|| head.iter().chain(tail).find_map(first_prompt));
    let activity = tail
        .iter()
        .rev()
        .filter(|line| line["type"] == "user" || line["type"] == "assistant")
        .find_map(|line| parse_iso_time(line["timestamp"].as_str()?));
    let at = match (activity, log.modified_at) {
        (Some(activity), Some(mtime)) => Some(activity.min(mtime)),
        (activity, mtime) => activity.or(mtime),
    };
    Ok(Some(scope.session(id, title(native, prompt), at)))
}

/// Reads JSON from `path`. Returns `None` if the file is missing or contains invalid JSON.
fn json_file(path: &Path) -> Result<Option<Value>, ReadError> {
    let bytes = if_present(path, std::fs::read(path))?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// Returns the last string value of `field` in records of type `kind`.
fn latest<'a>(records: &'a [Value], kind: &str, field: &str) -> Option<&'a str> {
    (records.iter().rev())
        .filter(|record| record["type"] == kind)
        .find_map(|record| record[field].as_str())
}

fn is_child(line: &Value) -> bool {
    line["isSidechain"] == true
        || line["teamName"]
            .as_str()
            .is_some_and(|team| !team.is_empty())
        || matches!(
            line["sessionKind"].as_str(),
            Some("daemon" | "daemon-worker")
        )
}

fn first_prompt(line: &Value) -> Option<&str> {
    if line["type"] != "user" || line["isMeta"] == true || line["isCompactSummary"] == true {
        return None;
    }
    let content = &line["message"]["content"];
    if content
        .as_array()
        .is_some_and(|parts| parts.iter().any(|part| part["type"] == "tool_result"))
    {
        return None;
    }
    prompt_text(content)
}

/// Returns the message's `content` if it is a string, or its first text part otherwise. Returns
/// `None` if that text is blank or starts with markup, as Claude Code's own messages do.
fn prompt_text(content: &Value) -> Option<&str> {
    let parts = content.as_array().into_iter().flatten();
    let mut texts =
        (parts.filter(|part| part["type"] == "text")).filter_map(|part| part["text"].as_str());
    let text = content.as_str().or_else(|| texts.next())?;
    (!text.trim().is_empty() && !text.trim_start().starts_with('<')).then_some(text)
}

fn continuation(lines: &[Value]) -> Option<&str> {
    for line in lines.iter().rev() {
        if line["type"] == "continued-in"
            && let Some(next) = line["continuedInSessionId"].as_str()
            && uuid(next).is_some()
        {
            return Some(next);
        }
        if first_prompt(line).is_some()
            || (line["type"] == "assistant"
                && line["isApiErrorMessage"] != true
                && line["message"]["stop_reason"].is_string())
        {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::test_support::{ID, replays, resumes_with};

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "claude",
            &[
                (&["--continue", "What did we discuss?"], &[]),
                (&["--resume", ID, "--model", "opus"], &["--model", "opus"]),
                (&["--resume", "--model", "opus"], &["--model", "opus"]),
                (&[&format!("-r{ID}")], &[]),
                (&["--fork-session", "--session-id", ID], &[]),
            ],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "claude",
            &[(&["--model", "opus", "Fix the bug"], &["--model", "opus"])],
        );
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("claude", &["--resume", ID]);
    }
}
