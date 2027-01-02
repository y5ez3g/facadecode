//! Antigravity reports new sessions through the run's plugin and indexes them in SQLite.

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use facade_base::files::{ReadError, file_url, metadata, open_database};
use facade_base::model::error::ErrorBody;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::{Reported, Session, SessionChange};
use rusqlite::Row;
use serde_json::Value;

use super::Driver;

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let Some(home) = history.home else {
            return Ok(Vec::new());
        };
        let root = home.join(".gemini").join("antigravity-cli");
        list(&root, history.scope).map_err(store_error)
    }
}

/// A subagent shares the plugin but cannot become the session that Facade resumes (START-27).
pub(super) fn started(input: &[u8]) -> Option<SessionChange> {
    let input: Value = serde_json::from_slice(input).ok()?;
    let id = input.get("conversationId")?.as_str()?;
    if input.get("rootConversationId")?.as_str()? != id {
        return None;
    }
    Some(SessionChange::Set(Reported::saved(&uuid(id)?)))
}

/// The session change the input of Antigravity's legacy title command asks for. The input's `product` must
/// be `antigravity`; `conversation_id`, or `conversationId` as in Antigravity's hook payloads, names
/// the conversation shown, or is empty before there is one. Antigravity only names saved
/// conversations.
pub(super) fn shown_by_title(input: &[u8]) -> Option<SessionChange> {
    let input: Value = serde_json::from_slice(input).ok()?;
    if input.get("product")?.as_str()? != "antigravity" {
        return None;
    }
    let shown = ["conversation_id", "conversationId"]
        .iter()
        .find_map(|key| input.get(key))?
        .as_str()?;
    if shown.is_empty() {
        return Some(SessionChange::Clear);
    }
    Some(SessionChange::Set(Reported::saved(&uuid(shown)?)))
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let path = root.join("conversation_summaries.db");
    let query = "SELECT conversation_id, title, preview,
                        CAST(ROUND(unixepoch(last_modified_time, 'subsec') * 1000) AS INTEGER),
                        workspace_uris
                 FROM conversation_summaries WHERE parent_conversation_id = ''";
    let Some(db) = open_database(&path)? else {
        return Ok(Vec::new());
    };
    let failed = |error| ReadError::new(&path, error);
    let mut statement = db.prepare(query).map_err(failed)?;
    let mut rows = statement.query([]).map_err(failed)?;
    let mut sessions = Vec::new();
    while let Some(row) = rows.next().map_err(failed)? {
        sessions.extend(saved_session(row, root, scope)?);
    }
    Ok(sessions)
}

/// Returns the session described by `row` in the index under `root` if it falls within `scope`.
fn saved_session(
    row: &Row<'_>,
    root: &Path,
    scope: &Folder<'_>,
) -> Result<Option<SavedSession>, ReadError> {
    let text = |index: usize| row.get_ref(index).ok()?.as_str().ok();
    let Some((native_id, id)) = text(0).and_then(|id| Some((id, uuid(id)?))) else {
        return Ok(None);
    };
    if !scope.includes_id(&id) || !text(4).is_some_and(|uris| contains_folder(uris, scope)) {
        return Ok(None);
    }
    // The index retains rows even after Antigravity has dropped their conversation files.
    if !saved_file(&root.join("conversations").join(format!("{native_id}.db")))? {
        return Ok(None);
    }
    let at = (row.get::<_, i64>(3).ok())
        .and_then(|millis| u64::try_from(millis).ok())
        .and_then(|millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)));
    Ok(Some(scope.session(id, title(text(1), text(2)), at)))
}

/// Whether `path` is absolute and names a regular file.
fn saved_file(path: &Path) -> Result<bool, ReadError> {
    Ok(path.is_absolute() && metadata(path)?.is_some_and(|meta| meta.is_file()))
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
    use facade_kernel::interface::hooks::{Hook, HookOutcome};
    use serde_json::json;

    use super::*;
    use crate::test_support::{
        ID, built_in, native_mcp_evidence, needs_a_canonical_id, on_hook, replays, resumes_with,
        scratch, write,
    };

    /// Checks that the hook returns the empty JSON object Antigravity expects when no instructions
    /// are available.
    #[test]
    fn antigravity_s_hooks_answer_in_its_own_format() {
        let folder = scratch("agy-instructions-hook");
        let output = |instructions: Option<&str>| {
            match instructions {
                Some(text) => write(folder.join("instructions.md"), text),
                None => {
                    let _ = std::fs::remove_file(folder.join("instructions.md"));
                }
            }
            let hook = Hook {
                event: "instructions",
                arguments: &[],
                input: b"",
                env: &Default::default(),
                folder: Some(&folder),
            };
            let HookOutcome { session, output } = built_in("agy").on_hook(&hook);
            assert_eq!(session, SessionChange::Ignore);
            output.unwrap()
        };
        let steps = json!({ "injectSteps": [{ "ephemeralMessage": "hi" }] });
        assert_eq!(output(Some("hi")), steps.to_string());
        assert_eq!(output(None), "{}");
    }

    /// START-27. A missing root ID cannot distinguish a subagent from its parent.
    #[test]
    fn start_27_only_a_root_session_start_can_replace_the_saved_id() {
        let start = |id: &str, root: Value| {
            let input = json!({
                "hookEventName":"SessionStart", "conversationId":id, "rootConversationId":root,
            });
            on_hook("agy", "session-start", &input.to_string(), &[]).session
        };
        assert_eq!(
            start(ID, json!(ID)),
            SessionChange::Set(Reported::saved(ID))
        );
        assert_eq!(
            start(ID, json!("6789abcd-1234-4099-9256-123456789abc")),
            SessionChange::Ignore
        );
        assert_eq!(start(ID, Value::Null), SessionChange::Ignore);
        for invalid in ["", "x"] {
            assert_eq!(start(invalid, json!(invalid)), SessionChange::Ignore);
        }
        for input in ["{", "{}", &json!({"conversationId":ID}).to_string()] {
            assert_eq!(
                on_hook("agy", "session-start", input, &[]).session,
                SessionChange::Ignore
            );
        }
    }

    /// Antigravity's title input names the conversation it shows, or none before it has one; other
    /// input changes nothing.
    #[test]
    fn antigravity_s_title_names_the_conversation_it_shows() {
        let title = |input: &str| on_hook("agy", "title", input, &[]).session;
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

    /// The person's own title command finds the session already saved, however long it takes. After
    /// it nothing is left to save, because a later title can have named another conversation.
    #[test]
    fn the_session_is_saved_before_the_person_s_title_command_runs() {
        let folder = scratch("agy-title-order");
        let (file, seen) = (folder.join("session"), folder.join("seen"));
        let read = if cfg!(windows) { "type" } else { "cat" };
        let command = format!("{read} {} > {}", file.display(), seen.display());
        let input = format!(r#"{{"product":"antigravity","conversation_id":"{ID}"}}"#);
        let outcome = built_in("agy").on_hook(&Hook {
            event: "title",
            arguments: &[file.to_str().unwrap(), &command],
            input: input.as_bytes(),
            env: &Default::default(),
            folder: Some(&folder),
        });
        assert_eq!(std::fs::read_to_string(seen).unwrap(), format!("{ID}\n"));
        assert_eq!(outcome, HookOutcome::default());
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
        native_mcp_evidence("agy", &[], "antigravity.google/root_conversation_id", ID);
    }

    /// Checks that a relay without a run credential cannot match the run if the recorded session ID
    /// is not a canonical UUID (SEC-25).
    #[test]
    fn native_mcp_evidence_needs_a_canonical_recorded_session() {
        for id in ["ses_abc", &ID.to_uppercase()] {
            needs_a_canonical_id("agy", &[], "antigravity.google/root_conversation_id", id);
        }
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("agy", &["--conversation", ID]);
    }
}
