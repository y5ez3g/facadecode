//! Antigravity reports its session from the title command in the run's settings, and keeps an index
//! of its conversations in a SQLite database.

use std::path::Path;
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use facade_kernel::rules::history::{
    Folder, History, SavedSession, file_url, integer, read_index, saved_file, text, title,
    unix_time, uuid,
};
use facade_kernel::rules::session::{
    HookEvent, HookOutcome, Reported, Session, SessionChange, picked_id,
};
use serde_json::{Value, json};

use super::Driver;

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let root = history
            .home
            .map(|home| home.join(".gemini").join("antigravity-cli"));
        history.under(root, list)
    }

    fn on_hook(&self, event: &HookEvent) -> HookOutcome {
        match event {
            HookEvent::Instructions(start) => HookOutcome {
                reply: Some(match start.instructions {
                    Some(instructions) => {
                        json!({"injectSteps":[{"ephemeralMessage":instructions}]}).to_string()
                    }
                    None => "{}".into(),
                }),
                ..HookOutcome::default()
            },
            HookEvent::Title { input } => HookOutcome {
                session: session_from_title(input).unwrap_or_default(),
                ..HookOutcome::default()
            },
            HookEvent::Approve { .. } | HookEvent::Prompt { .. } => HookOutcome::default(),
        }
    }
}

/// The session change the input of Antigravity's title command asks for. The input's `product` must
/// be `antigravity`; `conversation_id`, or `conversationId` as in Antigravity's hook payloads, names
/// the conversation shown, or is empty before there is one. Antigravity only names saved
/// conversations.
fn session_from_title(input: &[u8]) -> Option<SessionChange> {
    let input: Value = serde_json::from_slice(input).ok()?;
    if input.get("product")?.as_str()? != "antigravity" {
        return None;
    }
    let shown = ["conversation_id", "conversationId"]
        .iter()
        .find_map(|key| input.get(key))?
        .as_str()?;
    Some(match picked_id(shown, uuid)? {
        Some(id) => SessionChange::Set(Reported::saved(&id)),
        None => SessionChange::Clear,
    })
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ErrorBody> {
    let path = root.join("conversation_summaries.db");
    let query = "SELECT conversation_id, title, preview,
                        CAST(ROUND(unixepoch(last_modified_time, 'subsec') * 1000) AS INTEGER),
                        workspace_uris
                 FROM conversation_summaries WHERE parent_conversation_id = ''";
    read_index(
        &path,
        |_| Ok(Some(query.to_owned())),
        |row| {
            let Some(native_id) = text(row, 0) else {
                return Ok(None);
            };
            let Some(id) = uuid(native_id) else {
                return Ok(None);
            };
            if !scope.includes_id(&id)
                || !text(row, 4).is_some_and(|uris| contains_folder(uris, scope))
            {
                return Ok(None);
            }
            // The index retains rows even after Antigravity has dropped their conversation files.
            if !saved_file(&root.join("conversations").join(format!("{native_id}.db")))? {
                return Ok(None);
            }
            let at = unix_time(integer(row, 3), Duration::from_millis);
            Ok(Some(scope.session(
                id,
                title(text(row, 1), text(row, 2)),
                at,
            )))
        },
    )
}

/// Antigravity also records directories given with --add-dir, without identifying the original
/// cwd. A directory explicitly selected by the caller can match one of those workspace URIs.
fn contains_folder(uris: &str, scope: &Folder<'_>) -> bool {
    serde_json::from_str::<Vec<Value>>(uris).is_ok_and(|uris| {
        uris.iter()
            .filter_map(|uri| file_url(uri.as_str()?))
            .any(|path| scope.matches(&path))
    })
}

#[cfg(test)]
mod tests {
    use facade_kernel::rules::session::{HookRules, RunStart, run_start_reply, title_hook};

    use super::*;
    use crate::test_support::{ID, built_in, native_mcp_evidence, replays, resumes_with};

    #[test]
    fn antigravity_s_hooks_answer_in_its_own_format() {
        let start = RunStart {
            input: None,
            own_session: None,
            instructions: Some("hi"),
        };
        assert_eq!(
            run_start_reply(built_in("agy"), &start),
            Some(json!({ "injectSteps": [{ "ephemeralMessage": "hi" }] }).to_string())
        );
    }

    /// Antigravity's title input names the conversation it shows, or none before it has one; other
    /// input changes nothing.
    #[test]
    fn antigravity_s_title_names_the_conversation_it_shows() {
        let title = |input: &str| title_hook(HookRules::Every(crate::catalog()), input.as_bytes());
        let input = format!(
            r#"{{"product":"antigravity","session_id":"","conversation_id":"{}","agent_state":"idle"}}"#,
            ID.to_uppercase()
        );
        assert_eq!(title(&input), SessionChange::Set(Reported::saved(ID)));
        assert_eq!(
            title(
                r#"{"product":"antigravity","conversation_id":"","agent_state":"authenticating"}"#
            ),
            SessionChange::Clear
        );
        let camel =
            format!(r#"{{"product":"antigravity","conversationId":"{ID}","agentState":"idle"}}"#);
        assert_eq!(
            title(&camel),
            SessionChange::Set(Reported::saved(ID)),
            "named as Antigravity's hook payloads name it"
        );
        for ignored in [
            r#"{"product":"other","conversation_id":""}"#,
            r#"{"product":"antigravity"}"#,
            r#"{"product":"antigravity","conversation_id":"x"}"#,
            r#"{"product":"antigravity","conversation_id":"ses_123"}"#,
            "{",
        ] {
            assert_eq!(title(ignored), SessionChange::Ignore, "{ignored}");
        }
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays("agy", &[(&["-conversation", ID, "-continue"], &[])]);
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the value of its option
    /// in each spelling.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "agy",
            &[
                (&["-prompt-interactive", "Fix the bug"], &[]),
                (&["--prompt-interactive", "Fix the bug"], &[]),
                (&["-i", "Fix the bug"], &[]),
            ],
        );
    }

    #[test]
    fn native_mcp_evidence_names_the_recorded_session() {
        native_mcp_evidence("agy", "antigravity.google/root_conversation_id", ID);
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("agy", &["--conversation", ID]);
    }
}
