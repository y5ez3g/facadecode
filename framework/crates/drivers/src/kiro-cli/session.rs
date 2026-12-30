//! Kiro reports its session in the terminal (OSC 7577) and from the hook in the agent profile that the
//! run's folder shares. It keeps each session in a folder of its own.

use std::path::Path;

use facade_base::files::{ReadError, metadata};
use facade_base::model::error::ErrorBody;
use facade_base::time::parse_iso_time;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;

use super::{Driver, config_dir, metadata_in};

impl Session for Driver {
    fn canonical_id(&self, text: &str) -> Option<String> {
        session_id(text)
    }

    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let Some(root) = config_dir(history.home, history.environment) else {
            return Ok(Vec::new());
        };
        list(&root, history.scope).map_err(store_error)
    }
}

/// Returns a Kiro session ID in canonical form, with `sess_` followed by a lowercase UUID.
pub(super) fn session_id(text: &str) -> Option<String> {
    let id = uuid(text.strip_prefix("sess_")?)?;
    Some(format!("sess_{id}"))
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let mut result = Vec::new();
    for (session, meta) in metadata_in(root, scope)? {
        let Some(log) =
            metadata(&session.join("messages.jsonl"))?.filter(|log| log.is_file() && log.len() > 0)
        else {
            continue;
        };
        let at = meta
            .last_modified_at
            .as_deref()
            .and_then(parse_iso_time)
            .or_else(|| log.modified().ok())
            .or_else(|| meta.created_at.as_deref().and_then(parse_iso_time));
        result.push(scope.session(meta.id, title(meta.title.as_deref(), None), at));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::test_support::{ID, built_in, replays, resumed, session_ids};

    #[test]
    fn it_takes_only_the_session_ids_of_its_own_forms() {
        let forms = [
            "86da4482-2bae-4a45-b193-a5664c19826a",
            "sess_86da4482-2bae-4a45-b193-a5664c19826a",
            "ses_1F2e3D",
            "pickled-fighter",
        ];
        assert_eq!(
            session_ids("kiro-cli", &forms),
            ["sess_86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        let upper = format!("sess_{}", ID.to_uppercase());
        let kiro = built_in("kiro-cli");
        assert_eq!(
            kiro.canonical_session_id(&upper),
            Some(format!("sess_{ID}"))
        );
    }

    /// START-16: the command that the CLI reports in the terminal names its session.
    #[test]
    fn the_command_it_reports_names_its_session() {
        let id = format!("sess_{ID}");
        let command = ["kiro-cli", "chat", "--agent-engine=v3", "--resume-id", &id];
        assert_eq!(resumed("kiro-cli", &command), Some(id));
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "kiro-cli",
            &[(&["--resume", "--agent", "mine"], &["--agent", "mine"])],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "kiro-cli",
            &[(&["--agent", "mine", "Fix the bug"], &["--agent", "mine"])],
        );
    }
}
