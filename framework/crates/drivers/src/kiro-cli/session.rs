//! Kiro reports its session from the hook in the agent profile that the run's folder shares, and keeps
//! each session in a folder of its own.

use std::path::Path;

use facade_base::model::error::ErrorBody;
use facade_base::time::parse_iso_time;
use facade_kernel::interface::history::{Folder, History, SavedSession, metadata, title};
use facade_kernel::interface::session::{Session, SessionRule};

use super::{Driver, config_dir, metadata_in};

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let root = config_dir(history.home, history.environment);
        history.under(root, |root, scope| {
            list(root, scope, &history.profile.session)
        })
    }
}

fn list(
    root: &Path,
    scope: &Folder<'_>,
    ids: &SessionRule,
) -> Result<Vec<SavedSession>, ErrorBody> {
    let mut result = Vec::new();
    for (session, meta) in metadata_in(root, scope, ids)? {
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
    use crate::test_support::{replays, session_ids};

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
