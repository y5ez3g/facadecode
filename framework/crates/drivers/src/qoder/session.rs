//! Qoder reports its session from hooks in the settings the run gives it, and keeps each session in
//! a JSONL file of its project.

use std::collections::BTreeMap;
use std::path::Path;

use facade_base::files::{ReadError, directory_entries, folder_key};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::time::parse_iso_time;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::hooks::hook_transcript;
use facade_kernel::interface::session::{Reported, Session, SessionChange};
use serde_json::Value;

use super::{Driver, config_dir};

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let (scope, env) = (history.scope, history.environment);
        let Some(root) = config_dir(history.profile, scope.selected, env, history.args) else {
            return Ok(Vec::new());
        };
        list(&root, scope).map_err(store_error)
    }

    fn read_reported(
        &self,
        file: &Path,
        folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        conversation(file, folder).map_err(store_error)
    }
}

/// The hook by which runs that earlier versions started report the session of a submitted prompt.
const PROMPT_HOOK: &str = "UserPromptSubmit";

/// Returns the main conversation's session ID and transcript path from a [`PROMPT_HOOK`] event.
/// Ignores subagent prompts, identified by `agent_id`.
pub(super) fn prompted(input: &[u8]) -> Option<SessionChange> {
    let input: Value = serde_json::from_slice(input).ok()?;
    if input["hook_event_name"] != PROMPT_HOOK || input.get("agent_id").is_some() {
        return None;
    }
    Some(SessionChange::Set(Reported {
        id: input["session_id"].as_str()?.into(),
        saved_in: Some(hook_transcript(&input)?),
    }))
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let project_key = |folder| folder_key(Path::new(&project_name(folder)));
    let projects: Vec<_> = scope.forms().map(project_key).collect();
    let mut sessions = BTreeMap::new();
    for project in directory_entries(&root.join("projects"), |name| {
        projects.contains(&folder_key(Path::new(name)))
    })? {
        for path in directory_entries(&project, |name| name.ends_with(".jsonl"))? {
            if let Some(session) = conversation(&path, scope)? {
                let same = sessions
                    .entry(session.id.clone())
                    .or_insert_with(|| session.clone());
                if same.modified_at < session.modified_at {
                    *same = session;
                }
            }
        }
    }
    Ok(sessions.into_values().collect())
}

/// Qoder replaces each UTF-16 unit outside ASCII alphanumerics with a dash. Long names end
/// with the base-36 form of the absolute value of its signed, wrapping path hash.
fn project_name(path: &Path) -> String {
    let path = path.to_string_lossy();
    let name: String = path
        .encode_utf16()
        .map(|unit| {
            u8::try_from(unit)
                .ok()
                .filter(u8::is_ascii_alphanumeric)
                .map_or('-', char::from)
        })
        .collect();
    if name.len() <= 200 {
        return name;
    }
    let hash = path.encode_utf16().fold(5381_i32, |hash, unit| {
        hash.wrapping_mul(33) ^ i32::from(unit)
    });
    let mut digits = Vec::new();
    let mut number = hash.unsigned_abs();
    loop {
        digits.push(char::from_digit(number % 36, 36).expect("base-36 digit"));
        number /= 36;
        if number == 0 {
            break;
        }
    }
    format!(
        "{}-{}",
        &name[..200],
        digits.iter().rev().collect::<String>()
    )
}

fn conversation(path: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    let Some(stem) = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".jsonl"))
    else {
        return Ok(None);
    };
    let Some(id) = uuid(stem).filter(|id| id == stem && scope.includes_id(id)) else {
        return Ok(None);
    };
    let Some(log) = jsonl::read(path, true)? else {
        return Ok(None);
    };
    let head = &log.head;
    let tail = log.tail();
    let records = || {
        head.iter()
            .chain(tail)
            .filter(|row| row["isSidechain"] != true)
    };
    let belongs = |row: &Value| row["sessionId"] == id;
    let cwd = tail
        .iter()
        .rev()
        .chain(head.iter().rev())
        .find_map(|row| {
            (row["type"] == "relocated" && belongs(row))
                .then(|| row["relocatedCwd"].as_str())
                .flatten()
        })
        .or_else(|| records().find_map(|row| row["cwd"].as_str()));
    let matching_folder = cwd.is_some_and(|cwd| scope.matches(Path::new(cwd)));
    if !matching_folder || !records().any(belongs) {
        return Ok(None);
    }

    let resumable = records().any(|row| {
        row["type"] == "assistant"
            || row["isCompactSummary"] == true
            || user_prompt(row).is_some()
            || (row["type"] == "user"
                && row["origin"]["kind"] == "human"
                && row.get("message").is_some())
            || (row["type"] == "active-leaf"
                && belongs(row)
                && row["explicit"] == true
                && row.get("leafUuid").is_some_and(Value::is_null))
    });
    if !resumable {
        return Ok(None);
    }
    let native = |kind, field| {
        tail.iter()
            .rev()
            .chain(head.iter().rev())
            .filter(|row| row["type"] == kind && belongs(row))
            .find_map(|row| row[field].as_str())
    };
    let named = native("custom-title", "customTitle").or_else(|| native("ai-title", "aiTitle"));
    let prompt = native("last-prompt", "lastPrompt").or_else(|| records().find_map(user_prompt));
    let activity = tail
        .iter()
        .rev()
        .filter(|row| row["isSidechain"] != true)
        .find_map(|row| parse_iso_time(row["timestamp"].as_str()?));
    Ok(Some(scope.session(
        id,
        title(named, prompt),
        activity.or(log.modified_at),
    )))
}

fn user_prompt(row: &Value) -> Option<&str> {
    if row["type"] != "user" || row["isMeta"] == true || row["isVisibleInTranscriptOnly"] == true {
        return None;
    }
    prompt_text(&row["message"]["content"])
}

/// Returns the message's `content` if it is a string, or its first text part otherwise. Returns
/// `None` if that text is blank or starts with markup, as Qoder's own messages do.
fn prompt_text(content: &Value) -> Option<&str> {
    let parts = content.as_array().into_iter().flatten();
    let mut texts =
        (parts.filter(|part| part["type"] == "text")).filter_map(|part| part["text"].as_str());
    let text = content.as_str().or_else(|| texts.next())?;
    (!text.trim().is_empty() && !text.trim_start().starts_with('<')).then_some(text)
}

#[cfg(test)]
mod tests {
    use facade_base::system::{SYSTEM, System};
    use facade_kernel::interface::session::{Reported, SessionChange};

    use crate::test_support::{on_hook, replays};

    const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

    #[test]
    fn qoder_reports_the_main_session_from_a_prompt_with_a_transcript() {
        let transcript = match SYSTEM {
            System::Unix => {
                "/home/test/.qoder/projects/-work/86da4482-2bae-4a45-b193-a5664c19826a.jsonl"
            }
            System::Windows => {
                "C:/test/.qoder/projects/-work/86da4482-2bae-4a45-b193-a5664c19826a.jsonl"
            }
        };
        let mut input = serde_json::json!({
            "hook_event_name": "UserPromptSubmit",
            "session_id": ID,
            "transcript_path": transcript,
            "cwd": "/work",
            "workspace_dirs": ["/work"],
            "permission_mode": "yolo",
            "prompt": "Local session capture check.",
        });
        let prompt = |cli, input: &str| on_hook(cli, "session-prompt", input, &[]).session;
        let payload = input.to_string();
        assert_eq!(
            prompt("qoder", &payload),
            SessionChange::Set(Reported {
                id: ID.into(),
                saved_in: Some(transcript.into())
            })
        );
        assert_eq!(
            on_hook("qoder", "session-start", &payload, &[]).session,
            SessionChange::Ignore
        );
        assert_eq!(prompt("claude", &payload), SessionChange::Ignore);
        input["transcript_path"] = serde_json::Value::Null;
        assert_eq!(prompt("qoder", &input.to_string()), SessionChange::Ignore);
        input["transcript_path"] = transcript.into();
        input["agent_id"] = "subagent".into();
        assert_eq!(prompt("qoder", &input.to_string()), SessionChange::Ignore);
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "qoder",
            &[(&["-cr", ID, "--model", "m"], &["--model", "m"])],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays("qoder", &[(&["Fix the bug"], &[])]);
    }
}
